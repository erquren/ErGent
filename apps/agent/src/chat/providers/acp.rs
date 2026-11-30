use super::*;
use ergent_protocol::ChatPermissionOption;

struct ModeSetting {
    config_id: Option<String>,
    current: String,
    options: Vec<ChatPermissionOption>,
}

impl ModeSetting {
    fn from_session(session: &Value) -> Result<Option<Self>> {
        let config = session["configOptions"].as_array().and_then(|items| {
            items
                .iter()
                .find(|c| c["category"] == "mode" && c["type"] == "select")
        });
        let (config_id, current, options, value_key) = if let Some(config) = config {
            let id = config["id"]
                .as_str()
                .context("Antigravity 权限配置缺少 ID")?;
            (
                Some(id.to_owned()),
                &config["currentValue"],
                &config["options"],
                "value",
            )
        } else if session["modes"].is_object() {
            let modes = &session["modes"];
            (
                None,
                &modes["currentModeId"],
                &modes["availableModes"],
                "id",
            )
        } else {
            return Ok(None);
        };
        let current = current
            .as_str()
            .filter(|id| !id.is_empty())
            .context("Antigravity 未返回当前权限模式")?;
        let mut choices = Vec::new();
        for item in options.as_array().context("Antigravity 权限模式列表无效")? {
            let items = item["options"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_else(|| std::slice::from_ref(item));
            for choice in items {
                let id = choice[value_key]
                    .as_str()
                    .filter(|id| !id.is_empty())
                    .context("Antigravity 权限选项缺少 ID")?;
                choices.push(ChatPermissionOption {
                    id: id.to_owned(),
                    label: choice["name"].as_str().unwrap_or(id).to_owned(),
                    description: choice["description"].as_str().map(str::to_owned),
                });
            }
        }
        Ok(Some(Self {
            config_id,
            current: current.to_owned(),
            options: choices,
        }))
    }

    async fn apply<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
        &self,
        rpc: &mut Rpc<R, W>,
        session: &str,
        requested: &str,
    ) -> Result<()> {
        ensure!(
            self.options.iter().any(|o| o.id == requested),
            "设备上的 Antigravity 不支持权限模式 {requested}"
        );
        if let Some(config_id) = &self.config_id {
            let result = rpc
                .setup_call(
                    6,
                    "session/set_config_option",
                    json!({"sessionId":session,"configId":config_id,"value":requested}),
                )
                .await?;
            let confirmed = result["configOptions"].as_array().and_then(|entries| {
                entries
                    .iter()
                    .find(|opt| opt["id"].as_str() == Some(config_id.as_str()))
            });
            ensure!(
                confirmed.and_then(|opt| opt["currentValue"].as_str()) == Some(requested),
                "Antigravity 未确认切换到权限模式 {requested}"
            );
        } else {
            // Legacy ACP acknowledges session/set_mode with an empty result object.
            let result = rpc
                .setup_call(
                    6,
                    "session/set_mode",
                    json!({"sessionId":session,"modeId":requested}),
                )
                .await?;
            ensure!(
                result.is_object() && result.get("currentModeId").is_none_or(|id| id == requested),
                "Antigravity 未确认切换到权限模式 {requested}"
            );
        }
        Ok(())
    }
}

pub(super) async fn start(
    cwd: &str,
    thread: &str,
    turn: Option<Vec<Value>>,
    out: &Output,
    mode: Option<&str>,
) -> Result<Started> {
    let (child, mut rpc) = launch_stdio(cwd, "agy", &["acp"])?;
    let session = connect(&mut rpc, cwd, thread, turn, out, mode).await?;
    Ok((child, rpc, session))
}

async fn initialize<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    rpc: &mut Rpc<R, W>,
) -> Result<Value> {
    rpc.jsonrpc = true;
    let init = rpc
        .setup_call(
            1,
            "initialize",
            json!({
                "protocolVersion":1, "clientCapabilities":{},
                "clientInfo":{"name":"ergent","version":env!("CARGO_PKG_VERSION")}
            }),
        )
        .await?;
    ensure!(
        init["protocolVersion"] == 1,
        "不兼容的 Antigravity ACP 版本"
    );
    Ok(init["agentCapabilities"].clone())
}

fn session_id(session: &Value) -> Result<&str> {
    session["sessionId"]
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= 256)
        .context("Antigravity 未返回有效的会话 ID")
}

fn advertised_commands(msg: &Value) -> Option<(&str, &Value)> {
    let params = &msg["params"];
    if msg["method"] != "session/update"
        || params["update"]["sessionUpdate"] != "available_commands_update"
    {
        return None;
    }
    Some((
        params["sessionId"].as_str()?,
        &params["update"]["availableCommands"],
    ))
}

pub(super) async fn commands(cwd: &str, thread: &str) -> Result<Vec<ergent_protocol::CliCommand>> {
    let (_child, mut rpc) = launch_stdio(cwd, "agy", &["acp"])?;
    read_commands(&mut rpc, cwd, thread).await
}

async fn read_commands<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    rpc: &mut Rpc<R, W>,
    cwd: &str,
    thread: &str,
) -> Result<Vec<ergent_protocol::CliCommand>> {
    let caps = initialize(rpc).await?;
    let mut params = json!({"cwd":cwd, "mcpServers":[]});
    let method = if thread.is_empty() {
        "session/new"
    } else {
        params["sessionId"] = json!(thread);
        if caps["sessionCapabilities"]["resume"].is_object() {
            "session/resume"
        } else {
            "session/load"
        }
    };
    // Agents may advertise before the setup response, or just after it.
    let mut early = None;
    let session = rpc
        .setup_call_observing(2, method, params, |msg| {
            if let Some((id, list)) = advertised_commands(msg) {
                early = Some((id.to_owned(), list.clone()));
            }
        })
        .await?;
    let id = if thread.is_empty() {
        session_id(&session)?
    } else {
        thread
    };
    let commands = if let Some((_, list)) = early.filter(|(source, _)| source == id) {
        super::super::cli::commands(&list)?
    } else {
        // The advertisement is optional in ACP. A silent agent has no suggestions.
        timeout(Duration::from_secs(5), async {
            loop {
                let msg = rpc.read().await?;
                if let Some((_, list)) =
                    advertised_commands(&msg).filter(|(source, _)| *source == id)
                {
                    return super::super::cli::commands(list);
                }
                if msg.get("id").is_some() && msg.get("method").is_some() {
                    rpc.unsupported(&msg["id"]).await?;
                }
            }
        })
        .await
        .unwrap_or_else(|_| Ok(Vec::new()))?
    };
    if thread.is_empty() && caps["sessionCapabilities"]["close"].is_object() {
        rpc.setup_call(3, "session/close", json!({"sessionId":id}))
            .await?;
    }
    Ok(commands)
}

async fn fresh_modes<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    rpc: &mut Rpc<R, W>,
    cwd: &str,
    caps: &Value,
) -> Result<Option<ModeSetting>> {
    let session = rpc
        .setup_call(4, "session/new", json!({"cwd":cwd,"mcpServers":[]}))
        .await
        .context("请确认设备上的 agy 已登录")?;
    let id = session_id(&session)?;
    if caps["sessionCapabilities"]["close"].is_object() {
        rpc.setup_call(5, "session/close", json!({"sessionId":id}))
            .await?;
    }
    ModeSetting::from_session(&session)
}

pub(super) async fn permissions(cwd: &str) -> Result<ChatEvent> {
    let (_child, mut rpc) = launch_stdio(cwd, "agy", &["acp"])?;
    let caps = initialize(&mut rpc).await?;
    let mode = fresh_modes(&mut rpc, cwd, &caps).await?;
    let (current_mode, modes) = match mode {
        Some(mode) => (Some(mode.current), mode.options),
        None => (None, Vec::new()),
    };
    Ok(ChatEvent::Permissions {
        current_mode,
        modes,
        details: None,
    })
}

async fn connect<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    rpc: &mut Rpc<R, W>,
    cwd: &str,
    thread: &str,
    turn: Option<Vec<Value>>,
    out: &Output,
    mode: Option<&str>,
) -> Result<Option<Session>> {
    let caps = initialize(rpc).await?;
    let resume = if caps["sessionCapabilities"]["resume"].is_object() {
        "session/resume"
    } else if caps["loadSession"] == true {
        "session/load"
    } else {
        bail!("请更新 Antigravity CLI 以恢复多轮对话")
    };
    let Some(parts) = turn else { return Ok(None) };
    let mut prompt = Vec::with_capacity(parts.len());
    for part in parts {
        if part["type"] == "image" {
            ensure!(
                caps["promptCapabilities"]["image"] == true,
                "此 Antigravity CLI 不支持图片"
            );
            let (mime, data) = image_data(&part)?;
            prompt.push(json!({"type":"image","mimeType":mime,"data":data}));
        } else {
            prompt.push(part);
        }
    }
    let mut params = json!({"cwd":cwd,"mcpServers":[]});
    let (id, session) = if thread.is_empty() {
        let session = rpc
            .setup_call(2, "session/new", params)
            .await
            .context("请确认设备上的 agy 已登录")?;
        (session_id(&session)?.to_owned(), session)
    } else {
        params["sessionId"] = json!(thread);
        // setup_call consumes replay notifications from older load-only servers.
        (thread.into(), rpc.setup_call(2, resume, params).await?)
    };
    let session_modes = ModeSetting::from_session(&session)?;
    // A resumed session can retain an earlier explicit mode. Resolve the default
    // for this workspace from a fresh session, including on older load-only agents.
    let fresh = if !thread.is_empty() && (mode.is_none() || session_modes.is_none()) {
        fresh_modes(rpc, cwd, &caps).await?
    } else {
        None
    };
    let desired = mode.or_else(|| fresh.as_ref().map(|s| s.current.as_str()));
    if let Some(requested) = desired {
        let available = session_modes
            .as_ref()
            .or(fresh.as_ref())
            .context("设备上的 Antigravity 未提供可切换的权限模式")?;
        if !session_modes
            .as_ref()
            .is_some_and(|s| s.current == requested)
        {
            available.apply(rpc, &id, requested).await?;
        }
    } else if !thread.is_empty() && session_modes.is_some() {
        bail!("Antigravity 未返回此目录的设备默认权限模式");
    }
    if thread.is_empty() {
        out.send(ChatEvent::Ready {
            thread_id: id.clone(),
        })
        .await?;
    }
    rpc.write(json!({"id":3,"method":"session/prompt","params":{"sessionId":id,"prompt":prompt}}))
        .await?;
    Ok(Some(Session::Antigravity(id)))
}

pub(super) fn update(session: &str, msg: Value) -> Result<Update> {
    let params = &msg["params"];
    let method = msg["method"].as_str();
    if method.is_none() && msg["id"] == 3 {
        let result = rpc_result(&msg)?;
        return Ok(Update::Finish(match result["stopReason"].as_str() {
            Some("end_turn") => ChatEvent::Completed,
            Some("cancelled") => ChatEvent::Interrupted,
            other => ChatEvent::Failed {
                message: format!(
                    "Antigravity 结束了本轮任务 ({})",
                    other.unwrap_or("unknown")
                ),
            },
        }));
    }
    if msg.get("id").is_some() && method.is_some() {
        let id = &msg["id"];
        if method != Some("session/request_permission") || params["sessionId"] != session {
            return Ok(Update::Reply(
                json!({"id":id,"error":{"code":-32601,"message":"Unsupported request"}}),
            ));
        }
        let option = |kind: &str| {
            params["options"]
                .as_array()?
                .iter()
                .find(|o| o["kind"] == kind)?["optionId"]
                .as_str()
                .map(|id| json!({"outcome":"selected","optionId":id}))
        };
        let reply = |outcome| json!({"id":id,"result":{"outcome":outcome}});
        let call = &params["toolCall"];
        let mut text = call["title"]
            .as_str()
            .unwrap_or("Antigravity 工具请求")
            .to_owned();
        for key in ["rawInput", "locations", "content"] {
            if !call[key].is_null() {
                text.push('\n');
                text.push_str(&call[key].to_string());
            }
        }
        return Ok(Update::Permission(Permission {
            wire_id: id.clone(),
            text,
            allow: option("allow_once").map(reply),
            deny: reply(option("reject_once").unwrap_or_else(|| json!({"outcome":"cancelled"}))),
        }));
    }
    let event = &params["update"];
    if method == Some("session/update") && params["sessionId"] == session {
        match event["sessionUpdate"].as_str() {
            Some("agent_message_chunk") if event["content"]["type"] == "text" => {
                return Ok(Update::Text(
                    event["content"]["text"]
                        .as_str()
                        .context("无效文本消息")?
                        .into(),
                ));
            }
            Some("tool_call") => {
                return Ok(Update::Activity(
                    event["title"]
                        .as_str()
                        .unwrap_or("Antigravity 工具调用")
                        .into(),
                ))
            }
            _ => {}
        }
    }
    Ok(Update::Ignore)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn advertised_commands_can_arrive_on_either_side_of_session_setup() {
        for early in [true, false] {
            let init = json!({"id":1,"result":{"protocolVersion":1,"agentCapabilities":{"sessionCapabilities":{"resume":{}}}}});
            let open = json!({"id":2,"result":{}});
            let update = |id| json!({"method":"session/update","params":{"sessionId":id,"update":{"sessionUpdate":"available_commands_update","availableCommands":[{"name":"project:review","description":"Review changes","input":{"hint":"branch"}}]}}});
            let matching = update("saved");
            let replies = if early {
                [init, matching, open]
            } else {
                [init, open, matching]
            };
            let lines = replies
                .iter()
                .map(|r| r.to_string() + "\n")
                .collect::<String>();
            let mut requests = Vec::new();
            let list = read_commands(
                &mut Rpc::new(lines.as_bytes(), &mut requests),
                "/project",
                "saved",
            )
            .await
            .unwrap();
            assert_eq!(list.len(), 1);
            assert_eq!(list[0].name, "/project:review");
            assert_eq!(list[0].argument_hint.as_deref(), Some("branch"));
            let requests = String::from_utf8(requests).unwrap();
            assert!(requests.contains("session/resume"));
            assert!(!requests.contains("session/prompt"));
        }
    }

    fn options(current: &str) -> Value {
        json!({
            "sessionId":"main",
            "configOptions":[
                {"category":"model","type":"select","id":"model","currentValue":"example","options":[]},
                {"category":"mode","type":"select","id":"permissions","currentValue":current,"options":[
                    {"group":"standard","name":"Standard","options":[
                        {"value":"ask","name":"Ask","description":"Confirm changes"},
                        {"value":"auto","name":"Automatic"}
                    ]}
                ]}
            ],
            "modes":{"currentModeId":"outdated","availableModes":[{"id":"outdated","name":"Legacy"}]}
        })
    }

    fn legacy(current: &str) -> Value {
        json!({"sessionId":"main","modes":{"currentModeId":current,"availableModes":[
            {"id":"ask","name":"Ask"},{"id":"auto","name":"Automatic"}
        ]}})
    }

    async fn scripted(thread: &str, mode: Option<&str>, replies: Vec<Value>) -> (bool, Vec<Value>) {
        let init = json!({"id":1,"result":{"protocolVersion":1,"agentCapabilities":{"sessionCapabilities":{"resume":{},"close":{}}}}});
        let mut input = Vec::new();
        for reply in std::iter::once(init).chain(replies) {
            serde_json::to_writer(&mut input, &reply).unwrap();
            input.push(b'\n');
        }
        let mut sent = Vec::new();
        let (events, _messages) = mpsc::channel(4);
        let result = connect(
            &mut Rpc::new(input.as_slice(), &mut sent),
            "/work",
            thread,
            Some(vec![json!({"type":"text","text":"hello"})]),
            &Output {
                chat_id: "test".into(),
                events,
            },
            mode,
        )
        .await;
        let requests = serde_json::Deserializer::from_slice(&sent)
            .into_iter()
            .map(Result::unwrap)
            .collect();
        (result.is_ok(), requests)
    }

    #[test]
    fn grouped_mode_options_preserve_native_ids_labels_and_descriptions() {
        let setting = ModeSetting::from_session(&options("ask")).unwrap().unwrap();
        assert_eq!(setting.config_id.as_deref(), Some("permissions"));
        assert_eq!(setting.current, "ask");
        assert_eq!(setting.options.len(), 2);
        assert_eq!(setting.options[0].id, "ask");
        assert_eq!(setting.options[0].label, "Ask");
        assert_eq!(
            setting.options[0].description.as_deref(),
            Some("Confirm changes")
        );
        assert_eq!(setting.options[1].id, "auto");
    }

    #[tokio::test]
    async fn config_mode_must_be_confirmed_before_prompting() {
        for (response, success) in [
            (json!({"id":6,"result":options("auto")}), true),
            (json!({"id":6,"result":options("ask")}), false),
            (json!({"id":6,"result":{}}), false),
            (
                json!({"id":6,"error":{"code":-32602,"message":"mode denied"}}),
                false,
            ),
        ] {
            let (ok, requests) = scripted(
                "",
                Some("auto"),
                vec![json!({"id":2,"result":options("ask")}), response],
            )
            .await;
            assert_eq!(ok, success);
            assert_eq!(requests[2]["method"], "session/set_config_option");
            assert_eq!(
                requests[2]["params"],
                json!({"configId":"permissions","sessionId":"main","value":"auto"})
            );
            assert_eq!(
                requests.iter().any(|r| r["method"] == "session/prompt"),
                success
            );
            assert!(!requests.iter().any(|r| r["method"] == "session/set_mode"));
        }
        let (ok, requests) = scripted(
            "",
            Some("unknown"),
            vec![json!({"id":2,"result":options("ask")})],
        )
        .await;
        assert!(!ok);
        assert_eq!(requests.len(), 2);
    }

    #[tokio::test]
    async fn legacy_mode_uses_its_own_acknowledgment() {
        for (reply, success) in [
            (json!({"id":6,"result":{}}), true),
            (
                json!({"id":6,"error":{"code":-32602,"message":"mode denied"}}),
                false,
            ),
        ] {
            let (ok, requests) = scripted(
                "main",
                Some("auto"),
                vec![json!({"id":2,"result":legacy("ask")}), reply],
            )
            .await;
            assert_eq!(ok, success);
            assert_eq!(requests[2]["method"], "session/set_mode");
            assert_eq!(
                requests[2]["params"],
                json!({"modeId":"auto","sessionId":"main"})
            );
            assert_eq!(
                requests.iter().any(|r| r["method"] == "session/prompt"),
                success
            );
        }
    }

    #[tokio::test]
    async fn restoring_device_default_applies_fresh_mode_to_resumed_session() {
        // Some older agents omit all mode metadata on load/resume.
        for resumed in [options("auto"), json!({})] {
            let mut fresh = options("ask");
            fresh["sessionId"] = json!("temporary");
            let (ok, requests) = scripted(
                "main",
                None,
                vec![
                    json!({"id":2,"result":resumed}),
                    json!({"id":4,"result":fresh}),
                    json!({"id":5,"result":{}}),
                    json!({"id":6,"result":options("ask")}),
                ],
            )
            .await;
            assert!(ok);
            assert_eq!(requests[1]["method"], "session/resume");
            assert_eq!(requests[2]["method"], "session/new");
            assert_eq!(requests[3]["method"], "session/close");
            assert_eq!(requests[3]["params"]["sessionId"], "temporary");
            assert_eq!(
                requests[4]["params"],
                json!({"configId":"permissions","sessionId":"main","value":"ask"})
            );
            assert_eq!(requests[5]["method"], "session/prompt");
            assert_eq!(requests[5]["params"]["sessionId"], "main");
        }
    }

    #[tokio::test]
    async fn prompts_target_the_original_session_without_replaying_history() {
        for (thread, method, resume) in [
            ("", "session/new", true),
            ("original", "session/resume", true),
            ("original", "session/load", false),
        ] {
            let (client, agent) = tokio::io::duplex(8192);
            let (cr, cw) = tokio::io::split(client);
            let (ar, aw) = tokio::io::split(agent);
            let (events, mut messages) = mpsc::channel(4);
            let out = Output {
                chat_id: "test".into(),
                events,
            };
            let serve = async {
                let mut peer = Rpc::new(ar, aw);
                let init = peer.read().await.unwrap();
                assert_eq!(init["jsonrpc"], "2.0");
                assert_eq!(init["method"], "initialize");
                let mut caps = json!({"loadSession":true,"promptCapabilities":{"image":true}});
                if resume {
                    caps["sessionCapabilities"] = json!({"resume":{}});
                }
                peer.write(json!({"id":1,"result":{"protocolVersion":1,"agentCapabilities":caps}}))
                    .await
                    .unwrap();
                let open = peer.read().await.unwrap();
                assert_eq!(open["method"], method);
                assert_eq!(open["params"]["cwd"], "/work");
                if !thread.is_empty() {
                    assert_eq!(open["params"]["sessionId"], thread);
                }
                if method == "session/load" {
                    peer.write(json!({"method":"session/update","params":{"sessionId":thread,"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"old"}}}})).await.unwrap();
                }
                let result = if thread.is_empty() {
                    json!({"sessionId":"original"})
                } else {
                    json!({})
                };
                peer.write(json!({"id":2,"result":result})).await.unwrap();
                if !thread.is_empty() {
                    let fresh = peer.read().await.unwrap();
                    assert_eq!(fresh["method"], "session/new");
                    peer.write(json!({"id":fresh["id"],"result":{"sessionId":"temporary"}}))
                        .await
                        .unwrap();
                }
                let prompt = peer.read().await.unwrap();
                assert_eq!(prompt["params"]["sessionId"], "original");
                assert_eq!(
                    prompt["params"]["prompt"],
                    json!([{"type":"text","text":"hello"},{"type":"image","mimeType":"image/png","data":"eA=="}])
                );
            };
            let client = async {
                let parts = turn_input("hello".into(), vec!["data:image/png;base64,eA==".into()]);
                let mut rpc = Rpc::new(cr, cw);
                assert!(connect(&mut rpc, "/work", thread, Some(parts), &out, None)
                    .await
                    .unwrap()
                    .is_some());
            };
            tokio::join!(serve, client);
            if thread.is_empty() {
                assert!(
                    matches!(messages.try_recv(),Ok(AgentEvent::Chat{event:ChatEvent::Ready{thread_id},..}) if thread_id=="original")
                );
            }
            assert!(messages.try_recv().is_err());
        }
    }
}
