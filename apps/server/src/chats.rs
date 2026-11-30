use crate::{auth, storage, ApiError, App, ChatSupport};
use axum::{
    extract::{DefaultBodyLimit, FromRequest, Path, Query, Request, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use ergent_protocol::{
    decode_chat_attachments, normalize_name, AgentCommand, ChatCommand, ChatEvent, ChatFile,
    ChatProvider, ChatQuestion, ChatServiceTier, ChatSettings, PermissionMode,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{sqlite::SqliteRow, Row, SqliteConnection, SqlitePool};
use tokio::sync::mpsc;
use uuid::Uuid;

type Reply = Result<Json<Value>, ApiError>;
const PAGE_SIZE: i64 = 96;
const OWNED_CHAT: &str = "SELECT c.* FROM chats c JOIN machines m ON m.id=c.machine_id
                          WHERE c.id=? AND m.owner_id=? AND m.revoked=0";
mod actions;
mod controls;
mod library;
pub(crate) use controls::lookup_response;
use controls::*;

pub fn router() -> Router<App> {
    Router::new()
        .route("/machines/{id}/chats", get(list).post(create))
        .route("/machines/{id}/chat-models", get(models))
        .route("/machines/{id}/chat-permissions", get(permissions))
        .route("/machines/{id}/{provider}/projects", get(library::projects))
        .route("/machines/{id}/{provider}/threads", get(library::threads))
        .route(
            "/machines/{id}/{provider}/threads/{thread}",
            post(library::open),
        )
        .route("/chats/{id}", get(history).patch(update))
        .route("/chats/{id}/cli/{query}", get(cli_data))
        .route("/chats/{id}/native-cli", post(actions::open_cli))
        .route("/chats/{id}/fork", post(actions::fork))
        .route("/chats/{id}/feedback", post(actions::feedback))
        .route(
            "/chats/{id}/share",
            get(actions::share_info)
                .post(actions::share)
                .delete(actions::unshare),
        )
        .route("/shared-chats/{token}", get(actions::snapshot))
        .route("/chats/{id}/images/{image}", get(image))
        .route("/chats/{id}/files/{file}", get(file))
        .route(
            "/chats/{id}/turn",
            post(turn).layer(DefaultBodyLimit::max(ergent_protocol::MAX_CHAT_COMMAND)),
        )
        .route("/chats/{id}/interrupt", post(interrupt))
        .route(
            "/chats/{id}/steer",
            post(steer).layer(DefaultBodyLimit::max(ergent_protocol::MAX_CHAT_COMMAND)),
        )
        .route("/chats/{id}/answer", post(answer))
        .route("/chats/{id}/approval", post(approve))
}

fn invalid(message: impl Into<String>) -> ApiError {
    ApiError::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "INVALID_ARGUMENT",
        message,
    )
}

fn conflict(message: &str) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "CHAT_CONFLICT", message)
}

fn summary(row: &SqliteRow, support: ChatSupport) -> Value {
    let status: &str = row.get("status");
    let provider: &str = row.get("provider");
    let uses_new_permissions = row.get::<bool, _>("requires_permission_controls")
        || row.get::<Option<&str>, _>("provider_mode").is_some()
        || row.get::<&str, _>("permission_mode") == "fullAccess";
    json!({
        "provider":provider,"providerMode":row.get::<Option<&str>,_>("provider_mode"),
        "permissionControls":support >= ChatSupport::Permissions,
        "cliActions":support >= ChatSupport::CliActions,
        "cliCommands":support >= ChatSupport::Cli,
        "cliThreadId":row.get::<Option<&str>,_>("thread_id").filter(|s| !s.is_empty()),
        "contextTokens":row.get::<Option<i64>,_>("context_tokens"),
        "contextWindow":row.get::<Option<i64>,_>("context_window"),
        "id":row.get::<&str,_>("id"), "machineId":row.get::<&str,_>("machine_id"),
        "nativeThreadId":row.get::<Option<&str>,_>("native_checkpoint").and(row.get::<Option<&str>,_>("thread_id")),
        "cwd":row.get::<&str,_>("cwd"), "title":row.get::<&str,_>("title"), "status":status,
        "model":row.get::<Option<&str>,_>("model"),"permissionMode":row.get::<&str,_>("permission_mode"),
        "reasoningEffort":row.get::<Option<&str>,_>("reasoning_effort"),"serviceTier":row.get::<Option<&str>,_>("service_tier"),
        "activeTurnId":row.get::<Option<&str>,_>("active_turn"),"advanced":support >= ChatSupport::Controls,"archived":row.get::<bool,_>("archived"),
        "canSend":(provider == "codex" || support >= ChatSupport::Providers) && (!uses_new_permissions || support >= ChatSupport::Permissions) && !row.get::<bool,_>("archived") && matches!(status,"idle"|"failed"|"interrupted") && row.get::<Option<&str>,_>("thread_id").is_some()
    })
}

async fn owned_chat(
    conn: &mut SqliteConnection,
    id: &str,
    user: &str,
) -> Result<SqliteRow, ApiError> {
    sqlx::query(OWNED_CHAT)
        .bind(id)
        .bind(user)
        .fetch_optional(conn)
        .await?
        .ok_or_else(ApiError::not_found)
}

#[derive(Deserialize, Default)]
struct ListQuery {
    #[serde(default)]
    archived: bool,
}
async fn list(
    State(app): State<App>,
    Path(machine): Path<String>,
    Query(query): Query<ListQuery>,
    headers: HeaderMap,
) -> Reply {
    let user = auth::identity(&app, &headers, false).await?.user;
    app.owned_machine(&user, &machine).await?;
    let rows = sqlx::query(
        "SELECT c.* FROM chats c JOIN machines m ON m.id=c.machine_id
         WHERE c.machine_id=? AND m.owner_id=? AND m.revoked=0 AND c.archived=?
         ORDER BY c.updated_at DESC,c.rowid DESC",
    )
    .bind(&machine)
    .bind(&user)
    .bind(query.archived)
    .fetch_all(&app.db)
    .await?;
    let support = chat_support(&app, &machine, &user).await;
    let providers: &[&str] = if support >= ChatSupport::Providers {
        &["codex", "ercode", "antigravity", "claude"]
    } else {
        &["codex"]
    };
    Ok(Json(
        json!({"data":{"providers":providers,"advanced":support >= ChatSupport::Controls,"permissionControls":support >= ChatSupport::Permissions,"codexLibrary":support >= ChatSupport::Library,"items":rows.iter().map(|row|summary(row,support)).collect::<Vec<_>>()}}),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Create {
    provider_mode: Option<String>,
    #[serde(default)]
    provider: ChatProvider,
    title: String,
    cwd: String,
    model: Option<String>,
    reasoning_effort: Option<String>,
    service_tier: Option<ChatServiceTier>,
    #[serde(default)]
    permission_mode: PermissionMode,
}

async fn create(
    State(app): State<App>,
    Path(machine): Path<String>,
    headers: HeaderMap,
    Json(input): Json<Create>,
) -> Reply {
    let user = auth::identity(&app, &headers, true).await?.user;
    let title = normalize_name(&input.title).map_err(invalid)?;
    let settings = ChatSettings {
        provider_mode: input.provider_mode,
        model: input.model,
        permission_mode: input.permission_mode,
        reasoning_effort: input.reasoning_effort,
        service_tier: input.service_tier,
    };
    let required = validate_provider_settings(input.provider, &settings)?;
    let mode = settings.permission_mode.as_str();
    // Keep the original key for retries of requests created before inference settings existed.
    let fingerprint = if !input.provider.is_codex() {
        json!([input.provider, title, input.cwd, settings])
    } else if settings.reasoning_effort.is_some() || settings.service_tier.is_some() {
        json!([
            title,
            input.cwd,
            settings.model,
            mode,
            settings.reasoning_effort,
            settings.service_tier
        ])
    } else {
        json!([title, input.cwd, settings.model, mode])
    };
    let fingerprint = storage::hash(&fingerprint.to_string());
    if input.cwd.trim().is_empty() || input.cwd.len() > 4096 || input.cwd.contains('\0') {
        return Err(invalid("无效工作目录"));
    }
    let key = headers
        .get("idempotency-key")
        .map(|v| {
            v.to_str()
                .ok()
                .and_then(|s| Uuid::parse_str(s).ok())
                .map(|u| u.to_string())
                .ok_or_else(|| invalid("需要 UUID Idempotency-Key"))
        })
        .transpose()?;
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    if sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM machines WHERE id=? AND owner_id=? AND revoked=0",
    )
    .bind(&machine)
    .bind(&user)
    .fetch_one(&mut *tx)
    .await?
        == 0
    {
        return Err(ApiError::not_found());
    }
    if let Some(row) = sqlx::query("SELECT * FROM chats WHERE machine_id=? AND create_key=?")
        .bind(&machine)
        .bind(&key)
        .fetch_optional(&mut *tx)
        .await?
    {
        let same = match row.get::<Option<&str>, _>("create_fingerprint") {
            Some(original) => original == fingerprint,
            None => {
                row.get::<&str, _>("title") == title
                    && row.get::<&str, _>("cwd") == input.cwd
                    && required == ChatSupport::Basic
            }
        };
        if !same {
            return Err(conflict("同一请求已使用不同参数"));
        }
        return Ok(Json(
            json!({"data":summary(&row,chat_support(&app,&machine,&user).await)}),
        ));
    }
    capacity(&mut tx, &machine).await?;
    let (connection, permit, support) = channel(&app, &machine, &user, required).await?;
    let id = Uuid::new_v4().to_string();
    let row = sqlx::query(
        "INSERT INTO chats(id,machine_id,title,cwd,status,connection_id,updated_at,create_key,
                           model,permission_mode,create_fingerprint,reasoning_effort,service_tier,provider,provider_mode)
         VALUES(?,?,?,?,'creating',?,?,?,?,?,?,?,?,?,?) RETURNING *",
    )
    .bind(&id)
    .bind(&machine)
    .bind(title)
    .bind(&input.cwd)
    .bind(connection)
    .bind(storage::now())
    .bind(key)
    .bind(&settings.model)
    .bind(mode)
    .bind(fingerprint)
    .bind(&settings.reasoning_effort)
    .bind(tier_string(settings.service_tier.as_ref()))
    .bind(input.provider.as_str())
    .bind(&settings.provider_mode)
    .fetch_one(&mut *tx)
    .await?;
    commit_command(
        tx,
        permit,
        AgentCommand::Chat {
            chat_id: id,
            command: ChatCommand::Create {
                provider: input.provider,
                cwd: input.cwd,
                settings: (support >= ChatSupport::Controls).then_some(settings),
            },
        },
    )
    .await?;
    Ok(Json(json!({"data":summary(&row,support)})))
}

// Obtain a queue slot before committing the operation. A disconnect after commit
// marks only this connection's in-flight chats interrupted; turns are never replayed.
async fn commit_command(
    tx: sqlx::Transaction<'static, sqlx::Sqlite>,
    permit: mpsc::OwnedPermit<AgentCommand>,
    command: AgentCommand,
) -> Result<(), ApiError> {
    // The device link reserves larger frames only for conversation input.
    if !matches!(
        &command,
        AgentCommand::Chat {
            command: ChatCommand::Turn { .. } | ChatCommand::Steer { .. },
            ..
        }
    ) && serde_json::to_vec(&command)
        .map_err(|_| ApiError::internal())?
        .len()
        > ergent_protocol::MAX_MESSAGE
    {
        return Err(invalid("请求内容过长"));
    }
    // A browser can navigate away while SQLite commits. Complete dispatch even if
    // the HTTP handler is cancelled after SQLite began recording the operation.
    tokio::spawn(async move {
        tx.commit().await?;
        permit.send(command);
        Ok::<_, sqlx::Error>(())
    })
    .await
    .map_err(|_| ApiError::internal())??;
    Ok(())
}

async fn channel(
    app: &App,
    machine: &str,
    owner: &str,
    required: ChatSupport,
) -> Result<(String, mpsc::OwnedPermit<AgentCommand>, ChatSupport), ApiError> {
    let hub = app.hub.lock().await;
    let link = hub
        .agents
        .get(machine)
        .filter(|a| a.ready && a.owner == owner)
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "MACHINE_OFFLINE",
                "设备离线",
            )
        })?;
    if link.chat_support < required {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "CHAT_UNSUPPORTED",
            "请更新设备上的 ErGent Agent 以启用 AI 会话",
        ));
    }
    let permit = link.tx.clone().try_reserve_owned().map_err(|_| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "DEVICE_BUSY",
            "设备连接繁忙",
        )
    })?;
    Ok((link.connection.clone(), permit, link.chat_support))
}

async fn capacity(conn: &mut SqliteConnection, machine: &str) -> Result<(), ApiError> {
    let active: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM chats WHERE machine_id=? AND connection_id IS NOT NULL",
    )
    .bind(machine)
    .fetch_one(conn)
    .await?;
    if active >= 4 {
        return Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "DEVICE_BUSY",
            "设备最多同时运行四个 AI 会话",
        ));
    }
    Ok(())
}

#[derive(Default, Deserialize)]
struct Cursor {
    #[serde(default)]
    after: i64,
}

async fn history(
    State(app): State<App>,
    Path(id): Path<String>,
    Query(cursor): Query<Cursor>,
    headers: HeaderMap,
) -> Reply {
    let user = auth::identity(&app, &headers, false).await?.user;
    let mut tx = app.db.begin().await?;
    let row = owned_chat(&mut tx, &id, &user).await?;
    let mut chat = summary(&row, chat_support(&app, row.get("machine_id"), &user).await);
    if let Some(row)=sqlx::query("SELECT request_id,questions FROM chat_questions WHERE chat_id=? AND sent=0 ORDER BY rowid LIMIT 1")
        .bind(&id).fetch_optional(&mut *tx).await? {
        chat["question"]=json!({"requestId":row.get::<&str,_>("request_id"),"questions":parse_array(row.get("questions"))?});
    }
    let approval = sqlx::query(
        "SELECT request_id,text FROM chat_approvals WHERE chat_id=? AND sent=0 ORDER BY rowid LIMIT 1",
    )
    .bind(&id)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(row) = approval {
        chat["approval"] = json!({
            "requestId": row.get::<&str,_>("request_id"),
            "text": row.get::<&str,_>("text")
        });
    }
    let rows = sqlx::query(
        "SELECT id,kind,text,images,files FROM chat_events WHERE chat_id=? AND id>? ORDER BY id LIMIT ?",
    )
    .bind(id)
    .bind(cursor.after.max(0))
    .bind(PAGE_SIZE + 1)
    .fetch_all(&mut *tx)
    .await?;
    let has_more = rows.len() > PAGE_SIZE as usize;
    let mut events = Vec::with_capacity(rows.len());
    for row in rows.iter().take(PAGE_SIZE as usize) {
        let images: Vec<String> =
            serde_json::from_str(row.get("images")).map_err(|_| ApiError::internal())?;
        events.push(json!({
            "id": row.get::<i64,_>("id"),
            "kind": row.get::<&str,_>("kind"),
            "text": row.get::<&str,_>("text"),
            "images": images,"files":parse_array(row.get("files"))?
        }));
    }
    Ok(Json(
        json!({"data":{"chat":chat,"events":events,"hasMore":has_more}}),
    ))
}

async fn image(
    State(app): State<App>,
    Path((chat, image)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let user = auth::identity(&app, &headers, false).await?.user;
    let row = sqlx::query(
        "SELECT i.mime,i.bytes FROM chat_images i
         JOIN chats c ON c.id=i.chat_id JOIN machines m ON m.id=c.machine_id
         WHERE i.id=? AND c.id=? AND m.owner_id=? AND m.revoked=0",
    )
    .bind(image)
    .bind(chat)
    .bind(user)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(ApiError::not_found)?;
    Ok((
        [(header::CONTENT_TYPE, row.get::<String, _>("mime"))],
        row.get::<Vec<u8>, _>("bytes"),
    )
        .into_response())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Turn {
    action: Option<ergent_protocol::CodexTurnAction>,
    request_id: String,
    text: String,
    #[serde(default)]
    images: Vec<String>,
    #[serde(default)]
    files: Vec<ChatFile>,
    expected_turn_id: Option<String>,
}
async fn turn(State(app): State<App>, Path(id): Path<String>, request: Request) -> Reply {
    submit(app, id, request, false).await
}
async fn steer(State(app): State<App>, Path(id): Path<String>, request: Request) -> Reply {
    submit(app, id, request, true).await
}
async fn submit(app: App, id: String, request: Request, steer: bool) -> Reply {
    let user = auth::identity(&app, request.headers(), true).await?.user;
    let Json(input) = Json::<Turn>::from_request(request, &app)
        .await
        .map_err(|e| {
            ApiError::new(
                e.status(),
                "INVALID_ARGUMENT",
                "消息或附件格式无效，或内容超过大小限制",
            )
        })?;
    let request_id = Uuid::parse_str(&input.request_id)
        .map_err(|_| invalid("无效消息 ID"))?
        .to_string();
    if steer != input.expected_turn_id.is_some() {
        return Err(invalid("请提供与消息操作相符的轮次 ID"));
    }
    let (blobs, file_blobs) =
        decode_chat_attachments(&input.text, &input.images, &input.files).map_err(invalid)?;
    let mut hasher = Sha256::new();
    for part in std::iter::once(&input.text).chain(&input.images) {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part.as_bytes());
    }
    for file in &input.files {
        hasher.update(b"file");
        for part in [&file.name, &file.mime, &file.data] {
            hasher.update((part.len() as u64).to_le_bytes());
            hasher.update(part.as_bytes());
        }
    }
    if let Some(turn_id) = &input.expected_turn_id {
        hasher.update(b"steer");
        hasher.update(turn_id.as_bytes());
    }
    if let Some(action) = input.action {
        if steer || !input.images.is_empty() || !input.files.is_empty() {
            return Err(invalid("此命令须单独执行"));
        }
        hasher.update(b"codex-action");
        hasher.update(json!(action).to_string());
    }
    let digest = format!("{:x}", hasher.finalize());
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let chat = owned_chat(&mut tx, &id, &user).await?;
    let previous=sqlx::query("SELECT request_hash,kind FROM chat_events WHERE chat_id=? AND request_id=? UNION ALL SELECT request_hash,'queued' FROM chat_steers WHERE chat_id=? AND request_id=?")
        .bind(&id).bind(&request_id).bind(&id).bind(&request_id).fetch_optional(&mut *tx).await?;
    if let Some(row) = previous {
        if row.get::<&str, _>("request_hash") != digest {
            return Err(conflict("同一消息 ID 已使用不同内容"));
        }
        return match row.get::<&str, _>("kind") {
            "steer_failed" => Err(conflict("该条追加输入未获确认，请查看会话记录")),
            "queued" => queued(),
            _ => accepted(),
        };
    }
    if chat.get::<bool, _>("archived") {
        return Err(conflict("请先恢复归档的会话"));
    }
    let machine = chat.get::<&str, _>("machine_id");
    let settings = stored_settings(&chat)?;
    let thread_id = chat
        .get::<Option<String>, _>("thread_id")
        .ok_or_else(|| conflict("会话尚未就绪"))?;
    if let Some(expected) = &input.expected_turn_id {
        if chat.get::<&str, _>("status") != "running"
            || chat.get::<Option<&str>, _>("active_turn") != Some(expected)
        {
            return Err(conflict("当前执行轮次已改变或正在等待操作"));
        }
        if sqlx::query_scalar::<_, i64>("SELECT count(*) FROM chat_steers WHERE chat_id=?")
            .bind(&id)
            .fetch_one(&mut *tx)
            .await?
            >= 1
        {
            return Err(conflict("正在等待上一条追加输入的确认"));
        }
    } else {
        if !matches!(
            chat.get::<&str, _>("status"),
            "idle" | "failed" | "interrupted"
        ) {
            return Err(conflict("请等待当前任务结束"));
        }
        capacity(&mut tx, machine).await?;
    }
    let provider = stored_provider(&chat)?;
    if steer && !provider.uses_app_server() {
        return Err(conflict("请等待当前任务结束后再发送消息"));
    }
    let mut required = validate_provider_settings(provider, &settings)?;
    // Older Agents may inherit a previously selected mode on native resume.
    // Require a capable Agent until it has completed a turn with the new settings.
    let explicit_permissions = required == ChatSupport::Permissions;
    if chat.get::<bool, _>("requires_permission_controls") {
        required = ChatSupport::Permissions;
    }
    let native = chat.get::<Option<&str>, _>("native_checkpoint").is_some();
    if native {
        required = required.max(ChatSupport::Library);
    }
    if let Some(action) = input.action {
        if provider != ChatProvider::Codex {
            return Err(invalid("此命令仅适用于 Codex"));
        }
        if matches!(action, ergent_protocol::CodexTurnAction::Compact) && thread_id.is_empty() {
            return Err(conflict("发送第一条消息后即可压缩上下文"));
        }
        required = ChatSupport::CliActions;
    }
    if steer || !input.files.is_empty() {
        required = required.max(ChatSupport::Controls);
    }
    let (connection, permit, support) = channel(&app, machine, &user, required).await?;
    if steer && chat.get::<Option<&str>, _>("connection_id") != Some(&connection) {
        return Err(conflict("设备已重新连接"));
    }
    let mut urls = Vec::new();
    for (mime, bytes) in blobs {
        let image_id = Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO chat_images(id,chat_id,mime,bytes) VALUES(?,?,?,?)")
            .bind(&image_id)
            .bind(&id)
            .bind(mime)
            .bind(bytes)
            .execute(&mut *tx)
            .await?;
        urls.push(format!("/api/v1/chats/{id}/images/{image_id}"));
    }
    let mut files = Vec::new();
    for (f, bytes) in input.files.iter().zip(file_blobs) {
        let file_id = Uuid::new_v4().to_string();
        files.push(json!({"name":f.name,"mime":f.mime,"size":bytes.len(),"url":format!("/api/v1/chats/{id}/files/{file_id}")}));
        sqlx::query("INSERT INTO chat_files(id,chat_id,name,bytes) VALUES(?,?,?,?)")
            .bind(file_id)
            .bind(&id)
            .bind(&f.name)
            .bind(bytes)
            .execute(&mut *tx)
            .await?;
    }
    let command = if let Some(turn_id) = input.expected_turn_id {
        sqlx::query("INSERT INTO chat_steers(chat_id,request_id,turn_id,request_hash,text,images,files) VALUES(?,?,?,?,?,?,?)")
            .bind(&id).bind(&request_id).bind(&turn_id).bind(digest).bind(&input.text).bind(json!(urls).to_string()).bind(json!(files).to_string()).execute(&mut *tx).await?;
        ChatCommand::Steer {
            request_id,
            turn_id,
            text: input.text,
            images: input.images,
            files: input.files,
        }
    } else {
        sqlx::query("INSERT INTO chat_events(chat_id,kind,text,images,files,request_id,request_hash) VALUES(?,'user',?,?,?,?,?)")
            .bind(&id).bind(&input.text).bind(json!(urls).to_string()).bind(json!(files).to_string()).bind(request_id).bind(digest).execute(&mut *tx).await?;
        sqlx::query(
            "UPDATE chats SET status='running',connection_id=?,active_turn=NULL,updated_at=?,
                     requires_permission_controls=requires_permission_controls OR ? WHERE id=?",
        )
        .bind(connection)
        .bind(storage::now())
        .bind(explicit_permissions)
        .bind(&id)
        .execute(&mut *tx)
        .await?;
        ChatCommand::Turn {
            action: input.action,
            provider,
            native,
            report_usage: provider.uses_app_server() && support >= ChatSupport::Cli,
            cwd: chat.get("cwd"),
            thread_id,
            text: input.text,
            images: input.images,
            files: input.files,
            settings: (support >= ChatSupport::Controls).then_some(settings),
        }
    };
    commit_command(
        tx,
        permit,
        AgentCommand::Chat {
            chat_id: id,
            command,
        },
    )
    .await?;
    if steer {
        queued()
    } else {
        accepted()
    }
}
fn queued() -> Reply {
    Ok(Json(json!({"data":{"queued":true}})))
}

fn accepted() -> Reply {
    Ok(Json(json!({"data":{"accepted":true}})))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Approval {
    request_id: String,
    allow: bool,
}

async fn interrupt(State(app): State<App>, Path(id): Path<String>, headers: HeaderMap) -> Reply {
    control(&app, &id, &headers, None).await
}
async fn approve(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(input): Json<Approval>,
) -> Reply {
    control(&app, &id, &headers, Some(input)).await
}
async fn control(app: &App, id: &str, headers: &HeaderMap, approval: Option<Approval>) -> Reply {
    let user = auth::identity(app, headers, true).await?.user;
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let row = owned_chat(&mut tx, id, &user).await?;
    if !matches!(
        row.get::<&str, _>("status"),
        "running" | "approval" | "question"
    ) {
        return Err(conflict("当前没有运行中的任务"));
    }
    let (connection, permit, _) =
        channel(app, row.get("machine_id"), &user, ChatSupport::Basic).await?;
    if row.get::<Option<&str>, _>("connection_id") != Some(&connection) {
        return Err(conflict("设备已重新连接"));
    }
    let command = if let Some(approval) = approval {
        let result = sqlx::query(
            "UPDATE chat_approvals SET sent=1 WHERE chat_id=? AND request_id=? AND sent=0",
        )
        .bind(id)
        .bind(&approval.request_id)
        .execute(&mut *tx)
        .await?;
        if result.rows_affected() == 0 {
            return Err(conflict("审批请求已过期"));
        }
        ChatCommand::Approval {
            request_id: approval.request_id,
            allow: approval.allow,
        }
    } else {
        ChatCommand::Interrupt
    };
    commit_command(
        tx,
        permit,
        AgentCommand::Chat {
            chat_id: id.to_string(),
            command,
        },
    )
    .await?;
    accepted()
}

pub async fn record(
    db: &SqlitePool,
    machine: &str,
    connection: &str,
    id: &str,
    event: ChatEvent,
) -> Result<(), ApiError> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    // Scope every provider event to the authenticated device and the connection
    // that accepted the operation. Late events cannot resurrect a finished turn.
    let Some(row) =
        sqlx::query("SELECT status,native_checkpoint FROM chats WHERE id=? AND machine_id=? AND connection_id=?")
            .bind(id)
            .bind(machine)
            .bind(connection)
            .fetch_optional(&mut *tx)
            .await?
    else {
        return Ok(());
    };
    let status = row.get::<&str, _>("status");
    let (kind, text, next) = match event {
        ChatEvent::CliData { .. }
        | ChatEvent::Models { .. }
        | ChatEvent::Permissions { .. }
        | ChatEvent::CodexPage { .. } => return Ok(()),
        ChatEvent::CodexMessage {
            turn,
            item,
            part,
            assistant,
            text,
        } => {
            if status == "creating" && row.get::<Option<&str>, _>("native_checkpoint").is_some() {
                // A retry after a disconnect may repeat part of the last turn.
                let kind = match (assistant, part) {
                    (true, 0) => "assistant_message",
                    (true, _) => "assistant_delta",
                    (false, 0) => "user",
                    (false, _) => "user_delta",
                };
                sqlx::query("INSERT OR IGNORE INTO chat_events(chat_id,kind,text,request_id)
                    SELECT ?,?,?,? WHERE NOT EXISTS(SELECT 1 FROM codex_local_turns WHERE chat_id=? AND turn_id=?)")
                    .bind(id).bind(kind)
                    .bind(text).bind(format!("codex/{turn}/{item}/{part}")).bind(id).bind(turn)
                    .execute(&mut *tx).await?;
                tx.commit().await?;
            }
            return Ok(());
        }
        ChatEvent::CodexCheckpoint { turn } => {
            if status == "creating" && row.get::<Option<&str>, _>("native_checkpoint").is_some() {
                sqlx::query("UPDATE chats SET native_checkpoint=? WHERE id=?")
                    .bind(turn)
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
                tx.commit().await?;
            }
            return Ok(());
        }
        ChatEvent::Ready { thread_id } => {
            if thread_id.len() > 256 {
                return Err(invalid("无效 thread ID"));
            }
            sqlx::query("UPDATE chats SET thread_id=? WHERE id=?")
                .bind(thread_id)
                .bind(id)
                .execute(&mut *tx)
                .await?;
            if status != "creating" {
                tx.commit().await?;
                return Ok(());
            }
            ("ready", String::new(), "idle")
        }
        ChatEvent::Failed { message } => ("failed", message, "failed"),
        _ if status == "creating" => return Err(invalid("无效会话状态")),
        ChatEvent::ContextUsage { tokens, window } => {
            if tokens < 0 || window.is_some_and(|n| n <= 0) {
                return Err(invalid("无效上下文用量"));
            }
            sqlx::query("UPDATE chats SET context_tokens=?,context_window=? WHERE id=?")
                .bind(tokens)
                .bind(window)
                .bind(id)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            return Ok(());
        }
        ChatEvent::TurnStarted { turn_id } => {
            if turn_id.is_empty() || turn_id.len() > 256 {
                return Err(invalid("无效轮次 ID"));
            }
            if row.get::<Option<&str>, _>("native_checkpoint").is_some() {
                sqlx::query("INSERT OR IGNORE INTO codex_local_turns(chat_id,turn_id) VALUES(?,?)")
                    .bind(id)
                    .bind(&turn_id)
                    .execute(&mut *tx)
                    .await?;
            }
            sqlx::query("UPDATE chats SET active_turn=? WHERE id=? AND active_turn IS NULL")
                .bind(turn_id)
                .bind(id)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            return Ok(());
        }
        ChatEvent::SteerResult { request_id, error } => {
            settle_steer(&mut tx, id, Some(&request_id), error.as_deref()).await?;
            tx.commit().await?;
            return Ok(());
        }
        ChatEvent::QuestionRequested {
            request_id,
            questions,
        } => {
            if questions.is_empty() || questions.iter().any(|q| q.id.is_empty()) {
                return Err(invalid("无效问题"));
            }
            let text = questions
                .iter()
                .map(|q| q.question.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            sqlx::query("INSERT INTO chat_questions(chat_id,request_id,questions) VALUES(?,?,?) ON CONFLICT DO NOTHING")
                .bind(id).bind(request_id).bind(json!(questions).to_string()).execute(&mut *tx).await?;
            ("question", text, "question")
        }
        ChatEvent::QuestionResolved { request_id } => {
            let response: Option<String> = sqlx::query_scalar(
                "DELETE FROM chat_questions WHERE chat_id=? AND request_id=? RETURNING response",
            )
            .bind(id)
            .bind(request_id)
            .fetch_optional(&mut *tx)
            .await?;
            (
                "question_resolved",
                response.unwrap_or_default(),
                pending_status(&mut tx, id).await?,
            )
        }
        ChatEvent::AssistantDelta { text } => ("assistant_delta", text, status),
        ChatEvent::Activity { text } => ("activity", text, status),
        ChatEvent::ApprovalRequested { request_id, text } => {
            sqlx::query("INSERT INTO chat_approvals(chat_id,request_id,text) VALUES(?,?,?) ON CONFLICT DO NOTHING")
                .bind(id).bind(request_id).bind(&text).execute(&mut *tx).await?;
            ("approval", text, "approval")
        }
        ChatEvent::ApprovalResolved { request_id } => {
            sqlx::query("DELETE FROM chat_approvals WHERE chat_id=? AND request_id=?")
                .bind(id)
                .bind(request_id)
                .execute(&mut *tx)
                .await?;
            (
                "approval_resolved",
                String::new(),
                pending_status(&mut tx, id).await?,
            )
        }
        ChatEvent::Completed => ("completed", String::new(), "idle"),
        ChatEvent::Interrupted => ("interrupted", String::new(), "interrupted"),
    };
    sqlx::query("INSERT INTO chat_events(chat_id,kind,text) VALUES(?,?,?)")
        .bind(id)
        .bind(kind)
        .bind(text)
        .execute(&mut *tx)
        .await?;
    let active = matches!(next, "approval" | "running" | "question");
    if !active {
        settle_steer(&mut tx, id, None, Some("本轮已结束，追加输入未获确认")).await?;
        sqlx::query("DELETE FROM chat_questions WHERE chat_id=?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM chat_approvals WHERE chat_id=?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("UPDATE chats SET status=?,connection_id=?,updated_at=?,active_turn=CASE WHEN ? THEN active_turn END,
        requires_permission_controls=CASE WHEN ? AND provider_mode IS NULL AND permission_mode!='fullAccess'
        THEN 0 ELSE requires_permission_controls END WHERE id=?")
        .bind(next)
        .bind(active.then_some(connection))
        .bind(storage::now())
        .bind(active)
        .bind(kind == "completed")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

async fn pending_status(
    conn: &mut SqliteConnection,
    id: &str,
) -> Result<&'static str, sqlx::Error> {
    let row=sqlx::query("SELECT EXISTS(SELECT 1 FROM chat_questions WHERE chat_id=?) AS question, EXISTS(SELECT 1 FROM chat_approvals WHERE chat_id=?) AS approval")
        .bind(id).bind(id).fetch_one(conn).await?;
    Ok(if row.get::<bool, _>("question") {
        "question"
    } else if row.get::<bool, _>("approval") {
        "approval"
    } else {
        "running"
    })
}

// Publish a fresh cursor only after Codex confirms the additional input.
async fn settle_steer(
    conn: &mut SqliteConnection,
    id: &str,
    request: Option<&str>,
    error: Option<&str>,
) -> Result<(), sqlx::Error> {
    let rows = sqlx::query(
        "DELETE FROM chat_steers WHERE chat_id=? AND (? IS NULL OR request_id=?) RETURNING *",
    )
    .bind(id)
    .bind(request)
    .bind(request)
    .fetch_all(&mut *conn)
    .await?;
    for row in rows {
        let text = row.get::<&str, _>("text");
        let (kind, text) = if let Some(reason) = error {
            ("steer_failed", format!("{reason}\n{text}"))
        } else {
            ("user", text.into())
        };
        sqlx::query("INSERT INTO chat_events(chat_id,kind,text,images,files,request_id,request_hash) VALUES(?,?,?,?,?,?,?)")
            .bind(id).bind(kind).bind(text).bind(row.get::<&str,_>("images")).bind(row.get::<&str,_>("files"))
            .bind(row.get::<&str,_>("request_id")).bind(row.get::<&str,_>("request_hash")).execute(&mut *conn).await?;
    }
    Ok(())
}
pub async fn disconnect(db: &SqlitePool, connection: Option<&str>) -> Result<(), sqlx::Error> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let pending = "connection_id IS NOT NULL AND (? IS NULL OR connection_id=?)";
    let affected: Vec<String> =
        sqlx::query_scalar(&format!("SELECT id FROM chats WHERE {pending}"))
            .bind(connection)
            .bind(connection)
            .fetch_all(&mut *tx)
            .await?;
    for id in affected {
        settle_steer(&mut tx, &id, None, Some("设备连接中断，追加输入未获确认")).await?;
        sqlx::query("DELETE FROM chat_questions WHERE chat_id=?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query(&format!("INSERT INTO chat_events(chat_id,kind,text) SELECT id,'interrupted','设备连接中断，请确认上一轮结果后再继续' FROM chats WHERE {pending}"))
        .bind(connection).bind(connection).execute(&mut *tx).await?;
    sqlx::query(&format!(
        "DELETE FROM chat_approvals WHERE chat_id IN (SELECT id FROM chats WHERE {pending})"
    ))
    .bind(connection)
    .bind(connection)
    .execute(&mut *tx)
    .await?;
    sqlx::query(&format!(
        "UPDATE chats SET status='interrupted',connection_id=NULL,active_turn=NULL,updated_at=? WHERE {pending}"
    ))
    .bind(storage::now())
    .bind(connection)
    .bind(connection)
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

#[cfg(test)]
mod tests;
