use super::*;
use std::{collections::BTreeMap, time::Duration};

pub(super) async fn chat_support(app: &App, machine: &str, user: &str) -> ChatSupport {
    app.hub
        .lock()
        .await
        .agents
        .get(machine)
        .filter(|a| a.ready && a.owner == user)
        .map_or(ChatSupport::None, |a| a.chat_support)
}
pub(super) fn tier_string(tier: Option<&ChatServiceTier>) -> Option<&'static str> {
    tier.map(|t| match t {
        ChatServiceTier::Default => "default",
        ChatServiceTier::Fast => "fast",
    })
}
pub(super) fn stored_settings(row: &SqliteRow) -> Result<ChatSettings, ApiError> {
    let mode = serde_json::from_value(Value::String(row.get::<String, _>("permission_mode")))
        .map_err(|_| ApiError::internal())?;
    Ok(ChatSettings {
        provider_mode: row.get("provider_mode"),
        model: row.get("model"),
        permission_mode: mode,
        reasoning_effort: row.get("reasoning_effort"),
        service_tier: row
            .get::<Option<String>, _>("service_tier")
            .map(|tier| serde_json::from_value(Value::String(tier)))
            .transpose()
            .map_err(|_| ApiError::internal())?,
    })
}
pub(super) fn stored_provider(row: &SqliteRow) -> Result<ChatProvider, ApiError> {
    serde_json::from_value(json!(row.get::<&str, _>("provider"))).map_err(|_| ApiError::internal())
}
pub(super) fn validate_provider_settings(
    provider: ChatProvider,
    s: &ChatSettings,
) -> Result<ChatSupport, ApiError> {
    validate_settings(s)?;
    if provider.uses_app_server() {
        if s.provider_mode.is_some() {
            return Err(invalid("此工具使用执行权限预设"));
        }
        let minimum = if provider.is_codex() {
            ChatSupport::Basic
        } else {
            ChatSupport::Providers
        };
        return Ok(required_support(s).max(minimum));
    }
    if s.model.is_some()
        || s.permission_mode != PermissionMode::Default
        || s.reasoning_effort.is_some()
        || s.service_tier.is_some()
    {
        return Err(invalid("此工具使用设备上的模型及原生权限模式"));
    }
    match s.provider_mode.as_deref() {
        None => Ok(ChatSupport::Providers),
        Some(mode)
            if !mode.trim().is_empty()
                && mode.len() <= 256
                && !mode.chars().any(char::is_control) =>
        {
            Ok(ChatSupport::Permissions)
        }
        _ => Err(invalid("无效权限模式")),
    }
}
pub(super) fn required_support(s: &ChatSettings) -> ChatSupport {
    if s.permission_mode == PermissionMode::FullAccess {
        ChatSupport::Permissions
    } else if s.reasoning_effort.is_some() || s.service_tier.is_some() {
        ChatSupport::Inference
    } else if s.model.is_some() || !matches!(s.permission_mode, PermissionMode::Default) {
        ChatSupport::Controls
    } else {
        ChatSupport::Basic
    }
}
pub(super) fn validate_settings(s: &ChatSettings) -> Result<(), ApiError> {
    if s.model
        .as_deref()
        .is_some_and(|m| m.trim().is_empty() || m.len() > 256 || m.chars().any(char::is_control))
    {
        return Err(invalid("模型名称无效"));
    }
    if s.reasoning_effort.as_deref().is_some_and(|effort| {
        effort.trim().is_empty() || effort.len() > 256 || effort.chars().any(char::is_control)
    }) {
        return Err(invalid("推理强度无效"));
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Update {
    title: Option<String>,
    archived: Option<bool>,
    // Omitting a setting preserves it. Null restores the device default.
    #[serde(default, deserialize_with = "nullable_setting")]
    model: Option<Option<String>>,
    #[serde(default, deserialize_with = "nullable_setting")]
    reasoning_effort: Option<Option<String>>,
    #[serde(default, deserialize_with = "nullable_setting")]
    service_tier: Option<Option<ChatServiceTier>>,
    permission_mode: Option<PermissionMode>,
    #[serde(default, deserialize_with = "nullable_setting")]
    provider_mode: Option<Option<String>>,
}
fn nullable_setting<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}
pub(super) async fn update(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(input): Json<Update>,
) -> Reply {
    let user = auth::identity(&app, &headers, true).await?.user;
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let row = owned_chat(&mut tx, &id, &user).await?;
    let changing_settings = input.model.is_some()
        || input.provider_mode.is_some()
        || input.permission_mode.is_some()
        || input.reasoning_effort.is_some()
        || input.service_tier.is_some();
    if (changing_settings || input.archived.is_some())
        && row.get::<Option<&str>, _>("connection_id").is_some()
    {
        return Err(conflict("请先结束当前任务"));
    }
    let support = chat_support(&app, row.get("machine_id"), &user).await;
    let mut settings = stored_settings(&row)?;
    if let Some(mode) = input.provider_mode {
        settings.provider_mode = mode;
    }
    if let Some(m) = input.model {
        settings.model = m;
    }
    if let Some(m) = input.permission_mode {
        settings.permission_mode = m;
    }
    if let Some(effort) = input.reasoning_effort {
        settings.reasoning_effort = effort;
    }
    if let Some(tier) = input.service_tier {
        settings.service_tier = tier;
    }
    let required = validate_provider_settings(stored_provider(&row)?, &settings)?;
    if changing_settings && required > ChatSupport::Basic && support < required {
        return Err(conflict("请连接已更新的设备 Agent 后再更改会话设置"));
    }
    let title = normalize_name(input.title.as_deref().unwrap_or_else(|| row.get("title")))
        .map_err(invalid)?;
    let row = sqlx::query(
        "UPDATE chats SET title=?, archived=?, model=?, permission_mode=?, provider_mode=?,
                          reasoning_effort=?, service_tier=?, updated_at=? WHERE id=? RETURNING *",
    )
    .bind(title)
    .bind(input.archived.unwrap_or_else(|| row.get("archived")))
    .bind(settings.model)
    .bind(settings.permission_mode.as_str())
    .bind(settings.provider_mode)
    .bind(settings.reasoning_effort)
    .bind(tier_string(settings.service_tier.as_ref()))
    .bind(storage::now())
    .bind(&id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"data":summary(&row,support)})))
}

#[derive(Deserialize)]
pub(super) struct ModelQuery {
    cwd: Option<String>,
    #[serde(default)]
    provider: ChatProvider,
}
pub(super) async fn models(
    State(app): State<App>,
    Path(machine): Path<String>,
    Query(query): Query<ModelQuery>,
    headers: HeaderMap,
) -> Reply {
    let user = auth::identity(&app, &headers, false).await?.user;
    let cwd = lookup_cwd(&app, &machine, &user, query.cwd).await?;
    if !query.provider.uses_app_server() {
        return Err(invalid("此工具使用设备上的模型"));
    }
    let (event, support) = lookup(
        &app,
        &machine,
        &user,
        if query.provider.is_codex() {
            ChatSupport::Controls
        } else {
            ChatSupport::Providers
        },
        "models",
        ChatCommand::ListModels {
            provider: query.provider,
            cwd,
        },
    )
    .await?;
    let ChatEvent::Models { models, defaults } = event else {
        return Err(conflict("设备返回无效模型列表"));
    };
    let models: Vec<_> = models
        .into_iter()
        .map(|m| {
            json!({
                "id": m.id,
                "displayName": m.label,
                "supportedReasoningEfforts": m.supported_reasoning_efforts,
                "defaultReasoningEffort": m.default_reasoning_effort,
                "supportsFast": m.supports_fast,
                "isDefault": m.is_default,
            })
        })
        .collect();
    Ok(Json(
        json!({"data":{"advanced":true,"inferenceControls":support >= ChatSupport::Inference,"models":models,"defaults":defaults}}),
    ))
}
async fn lookup_cwd(
    app: &App,
    machine: &str,
    user: &str,
    requested: Option<String>,
) -> Result<String, ApiError> {
    let default: String = sqlx::query_scalar(
        "SELECT default_cwd FROM machines WHERE id=? AND owner_id=? AND revoked=0",
    )
    .bind(machine)
    .bind(user)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(ApiError::not_found)?;
    let cwd = requested.unwrap_or(default);
    if cwd.trim().is_empty() || cwd.len() > 4096 || cwd.contains('\0') {
        return Err(invalid("无效工作目录"));
    }
    Ok(cwd)
}

pub(super) async fn permissions(
    State(app): State<App>,
    Path(machine): Path<String>,
    Query(query): Query<ModelQuery>,
    headers: HeaderMap,
) -> Reply {
    let user = auth::identity(&app, &headers, false).await?.user;
    let cwd = lookup_cwd(&app, &machine, &user, query.cwd).await?;
    let (event, _) = lookup(
        &app,
        &machine,
        &user,
        ChatSupport::Permissions,
        "permissions",
        ChatCommand::ListPermissions {
            provider: query.provider,
            cwd,
        },
    )
    .await?;
    let ChatEvent::Permissions {
        current_mode,
        modes,
        details,
    } = event
    else {
        return Err(conflict("设备返回无效权限信息"));
    };
    Ok(Json(
        json!({"data":{"currentMode":current_mode,"modes":modes,"details":details}}),
    ))
}

pub(super) async fn cli_data(
    State(app): State<App>,
    Path((id, query)): Path<(String, ergent_protocol::CliQuery)>,
    headers: HeaderMap,
) -> Reply {
    let user = auth::identity(&app, &headers, false).await?.user;
    let row = owned_chat(&mut *app.db.acquire().await?, &id, &user).await?;
    let provider = stored_provider(&row)?;
    let supported = match query {
        ergent_protocol::CliQuery::Commands => true,
        ergent_protocol::CliQuery::Picker => !provider.uses_app_server(),
        _ => provider.uses_app_server(),
    };
    if !supported {
        return Err(invalid("此工具不支持该查询"));
    }
    let required = if matches!(query, ergent_protocol::CliQuery::Picker)
        || (provider.uses_app_server() && matches!(query, ergent_protocol::CliQuery::Commands))
    {
        ChatSupport::CliActions
    } else {
        ChatSupport::Cli
    };
    let (event, _) = lookup(
        &app,
        row.get("machine_id"),
        &user,
        required,
        "cli",
        ChatCommand::ReadCli {
            provider,
            cwd: row.get("cwd"),
            thread_id: row
                .get::<Option<String>, _>("thread_id")
                .unwrap_or_default(),
            query,
        },
    )
    .await?;
    match event {
        ChatEvent::CliData { data } => Ok(Json(json!({"data":data}))),
        _ => Err(conflict("设备返回无效命令数据")),
    }
}

pub(super) async fn lookup(
    app: &App,
    machine: &str,
    user: &str,
    required: ChatSupport,
    prefix: &str,
    command: ChatCommand,
) -> Result<(ChatEvent, ChatSupport), ApiError> {
    let (connection, permit, support) = channel(app, machine, user, required).await?;
    let request_id = format!("{prefix}/{}", Uuid::new_v4());
    let (tx, rx) = tokio::sync::oneshot::channel();
    {
        let mut hub = app.hub.lock().await;
        let link = hub
            .agents
            .get_mut(machine)
            .filter(|l| l.connection == connection)
            .ok_or_else(|| conflict("设备已重新连接"))?;
        link.lookups.retain(|_, target| !target.is_closed());
        if link.lookups.len() >= 4 {
            return Err(conflict("设备连接繁忙"));
        }
        link.lookups.insert(request_id.clone(), tx);
        permit.send(AgentCommand::Chat {
            chat_id: request_id,
            command,
        });
    }
    let event = tokio::time::timeout(Duration::from_secs(60), rx)
        .await
        .map_err(|_| conflict("读取设备数据超时"))?
        .map_err(|_| conflict("设备连接中断"))?;
    match event {
        ChatEvent::Failed { message } => Err(conflict(&message)),
        other => Ok((other, support)),
    }
}

pub(crate) async fn lookup_response(
    app: &App,
    machine: &str,
    connection: &str,
    id: &str,
    event: ChatEvent,
) {
    if let Some(target) = app
        .hub
        .lock()
        .await
        .agents
        .get_mut(machine)
        .filter(|a| a.connection == connection)
        .and_then(|l| l.lookups.remove(id))
    {
        let _ = target.send(event);
    }
}
pub(super) fn parse_array(json: &str) -> Result<Value, ApiError> {
    serde_json::from_str(json).map_err(|_| ApiError::internal())
}
pub(super) async fn file(
    State(app): State<App>,
    Path((id, file_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let user = auth::identity(&app, &headers, false).await?.user;
    let row=sqlx::query("SELECT f.name,f.bytes FROM chat_files f JOIN chats c ON c.id=f.chat_id JOIN machines m ON m.id=c.machine_id WHERE f.id=? AND c.id=? AND m.owner_id=? AND m.revoked=0")
        .bind(file_id).bind(id).bind(user).fetch_optional(&app.db).await?.ok_or_else(ApiError::not_found)?;
    let name: String =
        url::form_urlencoded::byte_serialize(row.get::<&str, _>("name").as_bytes()).collect();
    let disposition = format!(
        "attachment; filename*=UTF-8''{}",
        name.replace('+', "%20").replace('*', "%2A")
    );
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream"),
            (header::CONTENT_DISPOSITION, &disposition),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "private, no-store"),
        ],
        row.get::<Vec<u8>, _>("bytes"),
    )
        .into_response())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Answer {
    request_id: String,
    answers: BTreeMap<String, Vec<String>>,
}
pub(super) async fn answer(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(input): Json<Answer>,
) -> Reply {
    let user = auth::identity(&app, &headers, true).await?.user;
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let chat = owned_chat(&mut tx, &id, &user).await?;
    let question: String = sqlx::query_scalar(
        "SELECT questions FROM chat_questions WHERE chat_id=? AND request_id=? AND sent=0",
    )
    .bind(&id)
    .bind(&input.request_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| conflict("问题已失效或已经回答"))?;
    let qs: Vec<ChatQuestion> =
        serde_json::from_str(&question).map_err(|_| ApiError::internal())?;
    if input.answers.len() != qs.len()
        || !qs.iter().all(|q| {
            input.answers.get(&q.id).is_some_and(|answers| {
                answers.len() == 1
                    && answers.iter().all(|s| {
                        !s.trim().is_empty()
                            && s.len() <= 8192
                            && (q.options.is_empty()
                                || q.is_other
                                || q.options.iter().any(|o| o.label == *s))
                    })
            })
        })
    {
        return Err(invalid("请逐项提供有效答案"));
    }
    let (connection, permit, _) =
        channel(&app, chat.get("machine_id"), &user, ChatSupport::Controls).await?;
    if chat.get::<Option<&str>, _>("connection_id") != Some(&connection) {
        return Err(conflict("设备已重新连接"));
    }
    let visible = qs
        .iter()
        .filter(|q| !q.is_secret)
        .map(|q| format!("{} — {}", q.question, input.answers[&q.id].join(", ")))
        .collect::<Vec<_>>()
        .join("\n");
    sqlx::query("UPDATE chat_questions SET sent=1,response=? WHERE chat_id=? AND request_id=?")
        .bind(visible)
        .bind(&id)
        .bind(&input.request_id)
        .execute(&mut *tx)
        .await?;
    commit_command(
        tx,
        permit,
        AgentCommand::Chat {
            chat_id: id,
            command: ChatCommand::Answer {
                request_id: input.request_id,
                answers: input.answers,
            },
        },
    )
    .await?;
    accepted()
}
