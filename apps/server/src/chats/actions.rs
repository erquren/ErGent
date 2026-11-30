use super::*;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Fork {
    request_id: Uuid,
    side: bool,
    new_worktree: bool,
}

pub(super) async fn fork(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(input): Json<Fork>,
) -> Reply {
    let user = auth::identity(&app, &headers, true).await?.user;
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let source = owned_chat(&mut tx, &id, &user).await?;
    let machine = source.get::<&str, _>("machine_id");
    let key = input.request_id.to_string();
    let fingerprint =
        storage::hash(&json!(["fork", id, input.side, input.new_worktree]).to_string());
    if let Some(existing) = sqlx::query("SELECT * FROM chats WHERE machine_id=? AND create_key=?")
        .bind(machine)
        .bind(&key)
        .fetch_optional(&mut *tx)
        .await?
    {
        if existing.get::<Option<&str>, _>("create_fingerprint") != Some(&fingerprint) {
            return Err(conflict("同一请求已使用不同参数"));
        }
        return Ok(Json(
            json!({"data":summary(&existing,chat_support(&app,machine,&user).await)}),
        ));
    }
    let provider = stored_provider(&source)?;
    if provider != ChatProvider::Codex || (input.side && input.new_worktree) {
        return Err(invalid("无效的 Codex 分支操作"));
    }
    if source.get::<bool, _>("archived")
        || !matches!(
            source.get::<&str, _>("status"),
            "idle" | "interrupted" | "failed"
        )
    {
        return Err(conflict("请在当前会话就绪后创建分支"));
    }
    let thread = source
        .get::<Option<String>, _>("thread_id")
        .ok_or_else(|| conflict("会话尚未就绪"))?;
    let cwd = source.get::<String, _>("cwd");
    let child = Uuid::new_v4().to_string();
    let new_cwd = input.new_worktree.then(|| {
        format!(
            "{}-worktree-{}",
            cwd.trim_end_matches(['/', char::from(92)]),
            &child[..8]
        )
    });
    let title = format!(
        "{} · {}",
        if input.side { "侧边聊天" } else { "分支" },
        source.get::<&str, _>("title")
    )
    .chars()
    .take(120)
    .collect::<String>();
    capacity(&mut tx, machine).await?;
    let (connection, permit, support) =
        channel(&app, machine, &user, ChatSupport::CliActions).await?;
    let row = sqlx::query("INSERT INTO chats(id,machine_id,title,cwd,status,connection_id,updated_at,create_key,create_fingerprint,model,permission_mode,reasoning_effort,service_tier,provider,native_checkpoint,requires_permission_controls)
        SELECT ?,machine_id,?,?,'creating',?,?,?,?,model,permission_mode,reasoning_effort,service_tier,provider,?,requires_permission_controls FROM chats WHERE id=? RETURNING *")
        .bind(&child).bind(title).bind(new_cwd.as_ref().unwrap_or(&cwd)).bind(connection).bind(storage::now()).bind(key).bind(fingerprint)
        .bind((!thread.is_empty()).then_some("")).bind(&id).fetch_one(&mut *tx).await?;
    commit_command(
        tx,
        permit,
        AgentCommand::Chat {
            chat_id: child,
            command: ChatCommand::Fork {
                provider,
                source: thread,
                cwd,
                new_cwd,
            },
        },
    )
    .await?;
    Ok(Json(json!({"data":summary(&row,support)})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Feedback {
    reason: String,
}

pub(super) async fn feedback(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(input): Json<Feedback>,
) -> Reply {
    let user = auth::identity(&app, &headers, true).await?.user;
    let row = owned_chat(&mut *app.db.acquire().await?, &id, &user).await?;
    let provider = stored_provider(&row)?;
    let reason = input.reason.trim();
    if provider != ChatProvider::Codex || reason.is_empty() || reason.len() > 8000 {
        return Err(invalid("请输入有效的 Codex 反馈"));
    }
    let (event, _) = lookup(
        &app,
        row.get("machine_id"),
        &user,
        ChatSupport::CliActions,
        "cli",
        ChatCommand::Feedback {
            provider,
            cwd: row.get("cwd"),
            thread_id: row
                .get::<Option<String>, _>("thread_id")
                .filter(|s| !s.is_empty()),
            reason: reason.into(),
        },
    )
    .await?;
    match event {
        ChatEvent::CliData {
            data: ergent_protocol::CliData::FeedbackSent,
        } => accepted(),
        _ => Err(conflict("设备未确认反馈")),
    }
}

pub(super) async fn share_info(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Reply {
    let user = auth::identity(&app, &headers, false).await?.user;
    let mut db = app.db.acquire().await?;
    owned_chat(&mut db, &id, &user).await?;
    let token = sqlx::query_scalar::<_, String>("SELECT token FROM chat_shares WHERE chat_id=?")
        .bind(id)
        .fetch_optional(&mut *db)
        .await?;
    Ok(Json(json!({"data":{"token":token}})))
}

pub(super) async fn share(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Reply {
    let user = auth::identity(&app, &headers, true).await?.user;
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let chat = owned_chat(&mut tx, &id, &user).await?;
    // Limit the public snapshot before materializing a long native history.
    let size = sqlx::query_scalar::<_,i64>("SELECT coalesce(sum(length(cast(text as blob))+32),0) FROM chat_events WHERE chat_id=? AND kind IN ('user','user_delta','assistant_message','assistant_delta')")
        .bind(&id).fetch_one(&mut *tx).await?;
    if size > 4 * 1024 * 1024 {
        return Err(invalid("聊天文字超过快照大小限制"));
    }
    let rows = sqlx::query("SELECT kind,text FROM chat_events WHERE chat_id=? AND kind IN ('user','user_delta','assistant_message','assistant_delta') ORDER BY id")
        .bind(&id).fetch_all(&mut *tx).await?;
    let mut messages: Vec<(&str, String)> = Vec::new();
    for row in rows {
        let kind = row.get::<&str, _>("kind");
        let text = row.get::<&str, _>("text");
        if text.is_empty() {
            continue;
        }
        let role = if kind.starts_with("user") {
            "user"
        } else {
            "assistant"
        };
        if let Some((_, last)) = messages
            .last_mut()
            .filter(|(r, _)| *r == role && kind.ends_with("_delta"))
        {
            last.push_str(text);
        } else {
            messages.push((role, text.into()));
        }
    }
    if messages.is_empty() {
        return Err(conflict("有文字消息后即可创建快照"));
    }
    let snapshot = json!({"title":chat.get::<&str,_>("title"),"messages":messages}).to_string();
    let token = Uuid::new_v4().simple().to_string();
    sqlx::query("INSERT INTO chat_shares(chat_id,token,snapshot) VALUES(?,?,?) ON CONFLICT(chat_id) DO UPDATE SET token=excluded.token,snapshot=excluded.snapshot")
        .bind(id).bind(&token).bind(snapshot).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(json!({"data":{"token":token}})))
}

pub(super) async fn unshare(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Reply {
    let user = auth::identity(&app, &headers, true).await?.user;
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    owned_chat(&mut tx, &id, &user).await?;
    sqlx::query("DELETE FROM chat_shares WHERE chat_id=?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    accepted()
}

pub(super) async fn snapshot(State(app): State<App>, Path(token): Path<String>) -> Reply {
    let data = sqlx::query_scalar::<_,String>("SELECT s.snapshot FROM chat_shares s JOIN chats c ON c.id=s.chat_id JOIN machines m ON m.id=c.machine_id WHERE s.token=? AND m.revoked=0")
        .bind(token).fetch_optional(&app.db).await?.ok_or_else(ApiError::not_found)?;
    Ok(Json(
        json!({"data":serde_json::from_str::<Value>(&data).map_err(|_|ApiError::internal())?}),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct OpenCli {
    request_id: Uuid,
    draft: String,
}

pub(super) async fn open_cli(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(input): Json<OpenCli>,
) -> Reply {
    let user = auth::identity(&app, &headers, true).await?.user;
    let chat = owned_chat(&mut *app.db.acquire().await?, &id, &user).await?;
    let provider = stored_provider(&chat)?;
    if chat.get::<bool, _>("archived")
        || !matches!(
            chat.get::<&str, _>("status"),
            "idle" | "failed" | "interrupted"
        )
    {
        return Err(conflict("会话就绪后可用"));
    }
    if !ergent_protocol::valid_cli_draft(&input.draft) {
        return Err(invalid("无效的 CLI 命令"));
    }
    let session_id = format!("cli-{}-{}", id, input.request_id.simple());
    let (event, _) = lookup(
        &app,
        chat.get("machine_id"),
        &user,
        ChatSupport::CliActions,
        "cli",
        ChatCommand::OpenCli {
            provider,
            cwd: chat.get("cwd"),
            thread_id: chat
                .get::<Option<String>, _>("thread_id")
                .unwrap_or_default(),
            draft: input.draft,
            session_id,
        },
    )
    .await?;
    match event {
        ChatEvent::CliData {
            data: ergent_protocol::CliData::Terminal(session),
        } => Ok(Json(json!({"data":session}))),
        _ => Err(conflict("设备未返回 CLI 终端")),
    }
}
