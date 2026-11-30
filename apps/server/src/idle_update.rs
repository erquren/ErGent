use super::{AgentCommand, App, Connections};
use axum::{
    extract::{Request, State},
    http::StatusCode,
    middleware::Next,
    response::{IntoResponse, Response},
};
use ergent_protocol::update::UpdateControl;
use std::time::Duration;
use tokio::sync::{oneshot, RwLockWriteGuard};

pub(super) async fn admit(
    State(connections): State<Connections>,
    req: Request,
    next: Next,
) -> Response {
    let guard = connections.admission.read_owned().await;
    if *connections.shutdown.borrow() {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    // A disappearing HTTP client must not release admission in the middle of a DB
    // commit and its subsequent device dispatch.
    tokio::spawn(async move {
        let _guard = guard;
        next.run(req).await
    })
    .await
    .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

pub(super) async fn jobs_idle(app: &App, machine: Option<&str>) -> bool {
    let result = sqlx::query_scalar::<_, bool>(
        "SELECT NOT EXISTS(SELECT 1 FROM chats WHERE (?1 IS NULL OR machine_id=?1)
         AND (connection_id IS NOT NULL OR status IN ('creating','running','approval','question')))
         AND NOT EXISTS(SELECT 1 FROM operations WHERE (?1 IS NULL OR machine_id=?1) AND status='pending')")
        .bind(machine).fetch_one(&app.db).await;
    matches!(result, Ok(true))
}

// Grant travels on the same FIFO as work already accepted for this connection.
// The agent checks its actual processes again upon receiving the grant.
pub(super) async fn grant(app: &App, machine: &str, connection: &str) -> bool {
    let Ok(_guard) = app.connections.admission.try_write() else {
        return false;
    };
    if *app.connections.shutdown.borrow() || !jobs_idle(app, Some(machine)).await {
        return false;
    }
    let mut hub = app.hub.lock().await;
    let Some(link) = hub
        .agents
        .get_mut(machine)
        .filter(|l| l.ready && l.connection == connection && l.lookups.is_empty())
    else {
        return false;
    };
    if link
        .tx
        .try_send(AgentCommand::IdleUpdateDecision { granted: true })
        .is_err()
    {
        return false;
    }
    link.ready = false;
    true
}

async fn all_agents_idle(app: &App) -> bool {
    let mut replies = Vec::new();
    {
        let mut hub = app.hub.lock().await;
        if hub
            .sessions
            .values()
            .any(|s| matches!(s.lifecycle.as_str(), "running" | "terminating"))
        {
            return false;
        }
        for link in hub.agents.values_mut() {
            if !link.idle_updates || !link.ready || !link.lookups.is_empty() {
                return false;
            }
            let nonce = uuid::Uuid::new_v4().to_string();
            let (tx, rx) = oneshot::channel();
            if link
                .tx
                .try_send(AgentCommand::ProbeIdle {
                    nonce: nonce.clone(),
                })
                .is_err()
            {
                return false;
            }
            link.probe = Some((nonce, tx));
            replies.push(rx);
        }
    }
    for rx in replies {
        if rx.await != Ok(true) {
            return false;
        }
    }
    true
}

pub(super) async fn wait<'a>(app: &'a App, control: &UpdateControl) -> RwLockWriteGuard<'a, ()> {
    loop {
        tokio::time::sleep(Duration::from_secs(5)).await;
        if !control.requested() {
            continue;
        }
        let Ok(guard) = app.connections.admission.try_write() else {
            continue;
        };
        if jobs_idle(app, None).await
            && tokio::time::timeout(Duration::from_secs(2), all_agents_idle(app)).await == Ok(true)
        {
            return guard;
        }
    }
}
