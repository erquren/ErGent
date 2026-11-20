use super::*;
use crate::{routes, storage};
use std::sync::Arc;

const ORIGIN: &str = "https://ergent.example";
const FIRST: &str = "d4b2e0e6-8216-4abc-8614-dab8eb82c6eb";
const SECOND: &str = "7437b6ea-939a-425d-bb55-c54674f27c35";

fn configured(bindings: &str) -> anyhow::Result<Sso> {
    Sso::new(
        ORIGIN,
        "https://id.example",
        "test-client",
        "test-secret",
        bindings,
    )
}

async fn fixture() -> (tempfile::TempDir, App) {
    let directory = tempfile::tempdir().unwrap();
    let app = App {
        db: storage::open(&directory.path().join("database"))
            .await
            .unwrap(),
        sso: None,
        origin: ORIGIN.into(),
        allowed_origins: vec![ORIGIN.into()],
        allow_any_origin: false,
        hub: Default::default(),
        trusted_proxies: vec![],
        login_locks: Arc::new(std::array::from_fn(|_| Mutex::new(()))),
        login_policy: Default::default(),
        connections: Default::default(),
    };
    (directory, app)
}

fn flow(browser: &str, ttl: Duration) -> Pending {
    Pending {
        browser_hash: hash(browser),
        nonce: secret(),
        verifier: secret(),
        previous_session: None,
        expires: Instant::now() + ttl,
    }
}

#[tokio::test]
async fn browser_and_state_are_bound_once_with_a_deadline() {
    let sso = configured(&json!({"first":FIRST}).to_string()).unwrap();
    sso.pending
        .lock()
        .await
        .insert("state".into(), flow("browser", FLOW_TTL));
    assert!(sso.take("other", "browser").await.is_none());
    assert!(sso.take("state", "other browser").await.is_none());
    let (first, second) = tokio::join!(sso.take("state", "browser"), sso.take("state", "browser"));
    assert_ne!(first.is_some(), second.is_some());
    sso.pending
        .lock()
        .await
        .insert("expired".into(), flow("browser", Duration::ZERO));
    assert!(sso.take("expired", "browser").await.is_none());
    assert!(sso.pending.lock().await.is_empty());
}

#[tokio::test]
async fn status_exposes_only_availability_and_failures_return_to_login() {
    let (_directory, mut app) = fixture().await;
    assert_eq!(
        status(State(app.clone())).await.0,
        json!({"data":{"enabled":false}})
    );
    let disabled = start(State(app.clone()), HeaderMap::new()).await;
    assert_eq!(disabled.headers()[header::LOCATION], FAILED);
    let sso = Arc::new(configured(&json!({"first":FIRST}).to_string()).unwrap());
    sso.pending
        .lock()
        .await
        .insert("state".into(), flow("browser", FLOW_TTL));
    app.sso = Some(sso.clone());
    assert_eq!(
        status(State(app.clone())).await.0,
        json!({"data":{"enabled":true}})
    );
    let mut headers = HeaderMap::new();
    headers.insert(
        header::COOKIE,
        "__Host-ergent_oidc=browser".parse().unwrap(),
    );
    let cancelled = Callback {
        state: "state".into(),
        code: None,
        error: Some("private provider message".into()),
    };
    let response = callback(State(app), headers, Ok(Query(cancelled))).await;
    assert_eq!(response.headers()[header::LOCATION], FAILED);
    assert_eq!(response.headers()[header::REFERRER_POLICY], "no-referrer");
    assert_eq!(
        response.headers()[header::SET_COOKIE],
        "__Host-ergent_oidc=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0; Secure"
    );
    assert!(sso.pending.lock().await.is_empty());
}

#[tokio::test]
async fn existing_binding_uses_owned_inventory_and_rotates_session_and_csrf() {
    let (_directory, app) = fixture().await;
    let bindings = json!({"first-sub":FIRST,"missing-user":Uuid::new_v4()}).to_string();
    let sso = configured(&bindings).unwrap();
    for (id, name) in [(FIRST, "first"), (SECOND, "second")] {
        sqlx::query("INSERT INTO users(id,username,password_hash) VALUES(?,?,'unused')")
            .bind(id)
            .bind(name)
            .execute(&app.db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO machines(id,owner_id,name,os,arch,credential_hash) VALUES(?,?,?,'test','test',?)")
            .bind(name).bind(id).bind(name).bind(name).execute(&app.db).await.unwrap();
    }
    assert!(mapped_session(&app, &sso, "first", None).await.is_err());
    assert!(mapped_session(&app, &sso, "missing-user", None)
        .await
        .is_err());
    let counts: (i64, i64) =
        sqlx::query_as("SELECT (SELECT COUNT(*) FROM users),(SELECT COUNT(*) FROM web_sessions)")
            .fetch_one(&app.db)
            .await
            .unwrap();
    assert_eq!(counts, (2, 0));
    let mut tx = app.db.begin().await.unwrap();
    let (old_token, old_csrf) = auth::issue_session(&mut tx, SECOND, None).await.unwrap();
    tx.commit().await.unwrap();
    let old_hash = hash(&old_token);
    let token = mapped_session(&app, &sso, "first-sub", Some(&old_hash))
        .await
        .unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(
        header::COOKIE,
        format!("ergent_session={old_token}").parse().unwrap(),
    );
    assert!(auth::identity(&app, &headers, false).await.is_err());
    headers.insert(
        header::COOKIE,
        format!("ergent_session={token}").parse().unwrap(),
    );
    let Json(inventory) = routes::machines(State(app.clone()), headers.clone())
        .await
        .unwrap();
    let items = inventory["data"]["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["id"], "first");
    headers.insert(header::ORIGIN, ORIGIN.parse().unwrap());
    headers.insert("x-csrf-token", old_csrf.parse().unwrap());
    assert!(auth::identity(&app, &headers, true).await.is_err());
    let response = auth::get_csrf(State(app.clone()), headers.clone())
        .await
        .unwrap();
    let body = axum::body::to_bytes(response.into_body(), 1024)
        .await
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    headers.insert(
        "x-csrf-token",
        body["data"]["csrfToken"].as_str().unwrap().parse().unwrap(),
    );
    assert_eq!(
        auth::identity(&app, &headers, true).await.unwrap().user,
        FIRST
    );
}

#[test]
fn binding_config_requires_nonempty_subjects_and_local_ids() {
    assert!(configured("{}").is_err());
    assert!(configured(&json!({" ":FIRST}).to_string()).is_err());
    assert!(configured(r#"{"subject":"username"}"#).is_err());
}
