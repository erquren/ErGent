use super::*;
use ergent_protocol::{CodexEntry, CodexQuery};

#[derive(Deserialize)]
pub(super) struct Browse {
    cursor: Option<String>,
    project: Option<String>,
}

impl Browse {
    fn validate(&self) -> Result<(), ApiError> {
        if self.cursor.as_ref().is_some_and(|s| s.len() > 8192)
            || self.project.as_ref().is_some_and(|s| s.len() > 256)
        {
            return Err(invalid("无效的 Codex 列表参数"));
        }
        Ok(())
    }
}

async fn browse(
    app: &App,
    machine: &str,
    user: &str,
    provider: ChatProvider,
    query: CodexQuery,
) -> Result<(Vec<CodexEntry>, Option<String>), ApiError> {
    app.owned_machine(user, machine).await?;
    let (event, _) = lookup(
        app,
        machine,
        user,
        library_support(provider)?,
        "codex",
        ChatCommand::BrowseCodex { provider, query },
    )
    .await?;
    match event {
        ChatEvent::CodexPage { entries, cursor } => Ok((entries, cursor)),
        _ => Err(conflict("设备返回无效的 Codex 列表")),
    }
}

fn library_support(provider: ChatProvider) -> Result<ChatSupport, ApiError> {
    match provider {
        ChatProvider::Codex => Ok(ChatSupport::Library),
        ChatProvider::Ercode => Ok(ChatSupport::Providers),
        _ => Err(ApiError::not_found()),
    }
}

pub(super) async fn projects(
    State(app): State<App>,
    Path((machine, provider)): Path<(String, ChatProvider)>,
    Query(q): Query<Browse>,
    headers: HeaderMap,
) -> Reply {
    let user = auth::identity(&app, &headers, false).await?.user;
    q.validate()?;
    let (items, cursor) = browse(
        &app,
        &machine,
        &user,
        provider,
        CodexQuery::Projects { cursor: q.cursor },
    )
    .await?;
    Ok(Json(json!({"data":{"items":items,"cursor":cursor}})))
}

pub(super) async fn threads(
    State(app): State<App>,
    Path((machine, provider)): Path<(String, ChatProvider)>,
    Query(q): Query<Browse>,
    headers: HeaderMap,
) -> Reply {
    let user = auth::identity(&app, &headers, false).await?.user;
    q.validate()?;
    let (items, cursor) = browse(
        &app,
        &machine,
        &user,
        provider,
        CodexQuery::Threads {
            cursor: q.cursor,
            project: q.project,
        },
    )
    .await?;
    Ok(Json(json!({"data":{"items":items,"cursor":cursor}})))
}

pub(super) async fn open(
    State(app): State<App>,
    Path((machine, provider, thread)): Path<(String, ChatProvider, String)>,
    headers: HeaderMap,
) -> Reply {
    let user = auth::identity(&app, &headers, true).await?.user;
    let thread = Uuid::parse_str(&thread)
        .map_err(|_| invalid("无效 thread ID"))?
        .to_string();
    // Resolve title, directory and account visibility on the authenticated device.
    let (entries, _) = browse(
        &app,
        &machine,
        &user,
        provider,
        CodexQuery::Thread { id: thread.clone() },
    )
    .await?;
    let entry = entries
        .into_iter()
        .find(|e| e.id == thread)
        .ok_or_else(ApiError::not_found)?;
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let existing = sqlx::query("SELECT c.* FROM chats c JOIN machines m ON m.id=c.machine_id WHERE c.machine_id=? AND c.provider=? AND c.thread_id=? AND m.owner_id=? AND m.revoked=0")
        .bind(&machine).bind(provider.as_str()).bind(&thread).bind(&user).fetch_optional(&mut *tx).await?;
    let id = if let Some(row) = existing {
        if row.get::<bool, _>("archived") {
            return Err(conflict("请先恢复归档的会话"));
        }
        if row.get::<Option<&str>, _>("native_checkpoint").is_none()
            || row.get::<Option<&str>, _>("connection_id").is_some()
        {
            return Ok(Json(
                json!({"data":summary(&row,library_support(provider)?)}),
            ));
        }
        row.get::<String, _>("id")
    } else {
        Uuid::new_v4().to_string()
    };
    capacity(&mut tx, &machine).await?;
    let (connection, permit, support) =
        channel(&app, &machine, &user, library_support(provider)?).await?;
    let row = sqlx::query("INSERT INTO chats(id,machine_id,thread_id,title,cwd,status,native_checkpoint,connection_id,updated_at,provider)
        SELECT ?,m.id,?,?,?,'creating','',?,?,? FROM machines m WHERE m.id=? AND m.owner_id=? AND m.revoked=0
        ON CONFLICT(id) DO UPDATE SET cwd=excluded.cwd, status='creating',connection_id=excluded.connection_id,updated_at=excluded.updated_at RETURNING *")
        .bind(&id).bind(&thread).bind(entry.title).bind(entry.cwd).bind(connection).bind(storage::now()).bind(provider.as_str()).bind(&machine).bind(&user)
        .fetch_optional(&mut *tx).await?.ok_or_else(ApiError::not_found)?;
    let checkpoint = row.get("native_checkpoint");
    commit_command(
        tx,
        permit,
        AgentCommand::Chat {
            chat_id: id,
            command: ChatCommand::SyncCodex {
                provider,
                thread_id: thread,
                checkpoint,
            },
        },
    )
    .await?;
    Ok(Json(json!({"data":summary(&row,support)})))
}
