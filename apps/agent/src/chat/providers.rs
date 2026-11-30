use super::*;

mod acp;
mod claude;
#[cfg(test)]
mod tests;

pub(super) async fn commands(
    provider: ChatProvider,
    cwd: &str,
    thread: &str,
) -> Result<Vec<ergent_protocol::CliCommand>> {
    match provider {
        ChatProvider::Claude => claude::commands(cwd).await,
        ChatProvider::Antigravity => acp::commands(cwd, thread).await,
        ChatProvider::Codex | ChatProvider::Ercode => {
            let cwd = cwd.to_owned();
            tokio::task::spawn_blocking(move || {
                ergent_terminal::TerminalManager::cli_menu(provider, &cwd)
            })
            .await?
        }
    }
}

/// A single browser approval applies only to the exact tool call shown.
struct Permission {
    wire_id: Value,
    text: String,
    allow: Option<Value>,
    deny: Value,
}

enum Update {
    Ignore,
    Ready(String),
    Text(String),
    FinalText(String),
    Activity(String),
    Reply(Value),
    Permission(Permission),
    Withdraw(Value),
    Finish(ChatEvent),
}

enum Session {
    Antigravity(String),
    Claude(claude::Stream),
}

impl Session {
    fn update(&mut self, msg: Value) -> Result<Update> {
        match self {
            Self::Antigravity(id) => acp::update(id, msg),
            Self::Claude(stream) => stream.update(msg),
        }
    }

    fn interrupt(&self) -> Value {
        match self {
            Self::Antigravity(id) => json!({"method":"session/cancel","params":{"sessionId":id}}),
            Self::Claude(_) => claude::control_request("interrupt"),
        }
    }

    fn cancel_permission(&self, permission: Permission) -> Value {
        match self {
            Self::Antigravity(_) => {
                json!({"id":permission.wire_id,"result":{"outcome":{"outcome":"cancelled"}}})
            }
            Self::Claude(_) => permission.deny,
        }
    }
}

pub(super) async fn permissions(provider: ChatProvider, cwd: &str) -> Result<ChatEvent> {
    match provider {
        ChatProvider::Antigravity => acp::permissions(cwd).await,
        ChatProvider::Claude => claude::permissions(cwd).await,
        _ => bail!("此工具使用 app-server 权限"),
    }
}

pub(super) async fn run(
    provider: ChatProvider,
    cwd: &str,
    thread: &str,
    turn: Option<Vec<Value>>,
    mode: Option<&str>,
    out: &Output,
    mut controls: mpsc::Receiver<ChatCommand>,
) -> Result<ChatEvent> {
    let start = async {
        match provider {
            ChatProvider::Antigravity => acp::start(cwd, thread, turn, out, mode).await,
            ChatProvider::Claude => claude::start(cwd, thread, turn, mode).await,
            ChatProvider::Codex | ChatProvider::Ercode => unreachable!(),
        }
    };
    tokio::pin!(start);
    let (mut child, mut rpc, session) = loop {
        tokio::select! {
            biased;
            command = controls.recv() => match command.context("会话控制连接已关闭")? {
                ChatCommand::Interrupt => return Ok(ChatEvent::Interrupted),
                _ => continue,
            },
            started = &mut start => break started?,
        }
    };
    let event = if let Some(session) = session {
        watch(&mut rpc, session, out, controls).await?
    } else {
        // Native conversations are created with the first message. Empty drafts
        // have no CLI session to restore when the next worker starts.
        ChatEvent::Ready {
            thread_id: String::new(),
        }
    };
    drop(rpc);
    let _ = timeout(Duration::from_secs(2), child.wait()).await;
    Ok(event)
}

type Started = (Child, Rpc<ChildStdout, ChildStdin>, Option<Session>);

/// The server has already validated the data URL and the device rechecked it
/// while staging attachments. Both protocols expect bare base64 and a MIME type.
fn image_data(part: &Value) -> Result<(&str, &str)> {
    let (mime, data) = part["url"]
        .as_str()
        .and_then(|url| url.strip_prefix("data:"))
        .and_then(|url| url.split_once(";base64,"))
        .context("无效图片")?;
    Ok((mime, data))
}

async fn watch<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    rpc: &mut Rpc<R, W>,
    mut session: Session,
    out: &Output,
    mut controls: mpsc::Receiver<ChatCommand>,
) -> Result<ChatEvent> {
    let mut pending = HashMap::<String, Permission>::new();
    let mut stopping = false;
    let deadline = tokio::time::sleep(RPC_TIMEOUT);
    tokio::pin!(deadline);
    loop {
        let msg = tokio::select! {
            _ = &mut deadline, if stopping => return Ok(ChatEvent::Interrupted),
            command = controls.recv() => {
                match command.context("会话控制连接已关闭")? {
                    ChatCommand::Interrupt if !stopping => {
                        stopping = true;
                        deadline.as_mut().reset(tokio::time::Instant::now() + RPC_TIMEOUT);
                        rpc.write(session.interrupt()).await?;
                        for (_, permission) in pending.drain() {
                            rpc.write(session.cancel_permission(permission)).await?;
                        }
                    }
                    ChatCommand::Approval {request_id, allow} => {
                        if let Some(p) = pending.remove(&request_id) {
                            let reply = if allow { p.allow.unwrap_or(p.deny) } else { p.deny };
                            rpc.write(reply).await?;
                            out.send(ChatEvent::ApprovalResolved { request_id }).await?;
                        }
                    }
                    ChatCommand::Steer {request_id, ..} => {
                        out.send(ChatEvent::SteerResult {request_id,error:Some("请等待当前任务结束后再发送消息".into())}).await?;
                    }
                    _ => {}
                }
                continue;
            }
            result = rpc.read() => match result {
                Err(_) if stopping => return Ok(ChatEvent::Interrupted),
                other => other?,
            },
        };
        let update = match session.update(msg) {
            Err(_) if stopping => return Ok(ChatEvent::Interrupted),
            result => result?,
        };
        match update {
            Update::Ignore => {}
            Update::Ready(thread_id) => out.send(ChatEvent::Ready { thread_id }).await?,
            Update::Text(text) => out.assistant(&text).await?,
            Update::FinalText(text) => {
                out.assistant(&text).await?;
                return Ok(if stopping {
                    ChatEvent::Interrupted
                } else {
                    ChatEvent::Completed
                });
            }
            Update::Activity(text) => {
                out.send(ChatEvent::Activity {
                    text: short(&text, 1800),
                })
                .await?
            }
            Update::Reply(reply) => rpc.write(reply).await?,
            Update::Permission(p) => {
                if stopping {
                    rpc.write(session.cancel_permission(p)).await?;
                    continue;
                }
                if pending.len() >= 16 || p.allow.is_none() || p.text.len() > DELTA_BYTES {
                    rpc.write(p.deny).await?;
                    out.send(ChatEvent::Activity {
                        text: "无法在网页中完整审批此工具请求，已拒绝。".into(),
                    })
                    .await?;
                    continue;
                }
                let request_id = Uuid::new_v4().to_string();
                out.send(ChatEvent::ApprovalRequested {
                    request_id: request_id.clone(),
                    text: p.text.clone(),
                })
                .await?;
                pending.insert(request_id, p);
            }
            Update::Withdraw(wire_id) => {
                if let Some(key) = pending
                    .iter()
                    .find(|(_, p)| p.wire_id == wire_id)
                    .map(|(k, _)| k.clone())
                {
                    pending.remove(&key);
                    out.send(ChatEvent::ApprovalResolved { request_id: key })
                        .await?;
                }
            }
            Update::Finish(event) => {
                return Ok(if stopping {
                    ChatEvent::Interrupted
                } else {
                    event
                })
            }
        }
    }
}
