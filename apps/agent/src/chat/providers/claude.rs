use super::*;
use ergent_protocol::ChatPermissionOption;

const STDIO_ARGS: &[&str] = &[
    "-p",
    "--input-format",
    "stream-json",
    "--output-format",
    "stream-json",
    "--verbose",
    "--permission-prompt-tool",
    "stdio",
];
const BYPASS: &str = "bypassPermissions";
// These are candidate SDK identifiers. The installed CLI must confirm each one.
const MODES: &[(&str, &str)] = &[
    ("default", "手动审批"),
    ("acceptEdits", "自动接受编辑"),
    ("plan", "计划模式"),
    ("dontAsk", "拒绝需要审批的请求"),
    ("auto", "自动审批"),
    (BYPASS, "跳过工具权限审批"),
];

type ClaudeRpc = Rpc<ChildStdout, ChildStdin>;

pub(super) fn control_request(subtype: &str) -> Value {
    json!({"type":"control_request","request_id":Uuid::new_v4().to_string(),"request":{"subtype":subtype}})
}

async fn control(rpc: &mut ClaudeRpc, request: Value) -> Result<Value> {
    let id = request["request_id"].clone();
    rpc.write(request).await?;
    timeout(RPC_TIMEOUT, async {
        loop {
            let msg = rpc.read().await?;
            if msg["type"] == "control_response" && msg["response"]["request_id"] == id {
                return Ok(msg["response"].clone());
            }
            if msg["type"] == "control_request" {
                rpc.write(json!({"type":"control_response","response":{
                    "subtype":"error","request_id":msg["request_id"],"error":"Unsupported during setup"
                }})).await?;
            }
        }
    })
    .await
    .context("Claude Code 控制请求超时")?
}

async fn initialized_cli(cwd: &str, extra: &[&str]) -> Result<(Child, ClaudeRpc)> {
    let mut args = STDIO_ARGS.to_vec();
    args.extend_from_slice(extra);
    let (child, mut rpc) = launch_stdio(cwd, "claude", &args)?;
    initialize(&mut rpc).await?;
    Ok((child, rpc))
}

async fn initialize(rpc: &mut ClaudeRpc) -> Result<Value> {
    let response = control(rpc, control_request("initialize")).await?;
    ensure!(
        response["subtype"] == "success",
        "Claude Code 初始化失败：{}",
        response["error"]
    );
    Ok(response)
}

pub(super) async fn commands(cwd: &str) -> Result<Vec<ergent_protocol::CliCommand>> {
    let mut args = STDIO_ARGS.to_vec();
    args.push("--no-session-persistence");
    let (_child, mut rpc) = launch_stdio(cwd, "claude", &args)?;
    let init = initialize(&mut rpc).await?;
    super::super::cli::commands(&init["response"]["commands"])
}

async fn set_mode(rpc: &mut ClaudeRpc, mode: &str) -> Result<Value> {
    let mut request = control_request("set_permission_mode");
    request["request"]["mode"] = json!(mode);
    control(rpc, request).await
}

fn confirmed_mode(response: &Value, mode: &str) -> bool {
    response["subtype"] == "success" && response["response"]["mode"] == mode
}

async fn read_initial_mode(rpc: &mut ClaudeRpc) -> Result<Option<String>> {
    // Only use this on a --safe-mode worker: a workspace skill named /cost
    // could otherwise shadow the built-in local command and invoke a model.
    rpc.write(
        json!({"type":"user","session_id":"","parent_tool_use_id":null,
        "message":{"role":"user","content":"/cost"}}),
    )
    .await?;
    timeout(RPC_TIMEOUT, async {
        let mut mode = None;
        loop {
            let msg = rpc.read().await?;
            match msg["type"].as_str() {
                Some("system") if msg["subtype"] == "init" => {
                    mode = msg["permissionMode"].as_str().map(str::to_owned);
                }
                Some("result") => return Ok(mode),
                Some("control_request") => bail!("读取 Claude Code 模式遇到意外的交互请求"),
                _ => {}
            }
        }
    })
    .await
    .context("读取 Claude Code 当前模式超时")?
}

pub(super) async fn permissions(cwd: &str) -> Result<ChatEvent> {
    let probe = async {
        let (child, mut rpc) =
            initialized_cli(cwd, &["--no-session-persistence", "--safe-mode"]).await?;
        let current = read_initial_mode(&mut rpc).await?;
        Ok::<_, anyhow::Error>((child, rpc, current))
    };
    let (_child, mut rpc, current_mode) = match probe.await {
        Ok(result) => result,
        Err(_) => {
            // Older versions may lack safe mode. Control-only discovery never
            // submits a user message, and leaves the current mode unknown.
            let (child, rpc) = initialized_cli(cwd, &["--no-session-persistence"]).await?;
            (child, rpc, None)
        }
    };
    let mut modes = Vec::new();
    for &(id, label) in MODES {
        // The bypass opt-in can cause the CLI itself to reject startup (e.g.
        // under root). Isolate it from the ordinary mode discovery worker.
        let response = if id == BYPASS {
            let Ok((_child, mut probe)) = initialized_cli(
                cwd,
                &[
                    "--no-session-persistence",
                    "--allow-dangerously-skip-permissions",
                ],
            )
            .await
            else {
                continue;
            };
            let Ok(response) = set_mode(&mut probe, id).await else {
                continue;
            };
            response
        } else {
            set_mode(&mut rpc, id).await?
        };
        if confirmed_mode(&response, id) {
            modes.push(ChatPermissionOption {
                id: id.into(),
                label: label.into(),
                description: Some(id.into()),
            });
        }
    }
    let details = current_mode
        .is_none()
        .then(|| "Claude Code 未报告当前权限模式".into());
    Ok(ChatEvent::Permissions {
        current_mode,
        modes,
        details,
    })
}

pub(super) async fn start(
    cwd: &str,
    thread: &str,
    turn: Option<Vec<Value>>,
    mode: Option<&str>,
) -> Result<Started> {
    let id = if thread.is_empty() {
        Uuid::new_v4().to_string()
    } else {
        Uuid::parse_str(thread)
            .context("无效的 Claude Code 会话 ID")?
            .to_string()
    };
    let mut args = vec![
        "--include-partial-messages",
        if thread.is_empty() {
            "--session-id"
        } else {
            "--resume"
        },
        &id,
    ];
    if let Some(mode) = mode {
        ensure!(
            MODES.iter().any(|&(id, _)| id == mode),
            "未知的 Claude Code 权限模式"
        );
        if mode == BYPASS {
            args.push("--allow-dangerously-skip-permissions");
        }
    }
    let (child, mut rpc) = initialized_cli(cwd, &args).await?;
    if let Some(mode) = mode {
        let response = set_mode(&mut rpc, mode).await?;
        ensure!(
            confirmed_mode(&response, mode),
            "Claude Code 未确认请求的权限模式 {mode}：{}",
            response["error"]
                .as_str()
                .or_else(|| response["response"]["mode"].as_str())
                .unwrap_or("CLI 未返回实际模式")
        );
    }
    let Some(parts) = turn else {
        return Ok((child, rpc, None));
    };
    let mut content = Vec::with_capacity(parts.len());
    for part in parts {
        if part["type"] == "image" {
            let (mime, data) = image_data(&part)?;
            content.push(
                json!({"type":"image","source":{"type":"base64","media_type":mime,"data":data}}),
            );
        } else {
            content.push(part);
        }
    }
    // Claude dispatches slash commands from a string prompt. Keep multipart
    // messages intact when the user includes attachments.
    let content = if content.len() == 1
        && content[0]["text"]
            .as_str()
            .is_some_and(|s| s.starts_with('/'))
    {
        content[0]["text"].take()
    } else {
        Value::Array(content)
    };
    rpc.write(json!({"type":"user","session_id":id,"parent_tool_use_id":null,"message":{"role":"user","content":content}})).await?;
    let mut stream = Stream::new(id, thread.is_empty());
    stream.expected_mode = mode.map(str::to_owned);
    Ok((child, rpc, Some(Session::Claude(stream))))
}

pub(super) struct Stream {
    id: String,
    first: bool,
    expected_mode: Option<String>,
    // A finalized content block repeats the partial text already on screen.
    partial: String,
    sent_text: bool,
}

impl Stream {
    pub(super) fn new(id: String, first: bool) -> Self {
        Self {
            id,
            first,
            expected_mode: None,
            partial: String::new(),
            sent_text: false,
        }
    }

    pub(super) fn update(&mut self, msg: Value) -> Result<Update> {
        match msg["type"].as_str() {
            Some("system") if msg["subtype"] == "init" => {
                ensure!(msg["session_id"] == self.id, "Claude Code 返回了其他会话");
                if let (Some(expected), Some(actual)) =
                    (&self.expected_mode, msg["permissionMode"].as_str())
                {
                    ensure!(
                        actual == expected,
                        "Claude Code 实际权限模式为 {actual}，请求的模式为 {expected}"
                    );
                }
                if std::mem::take(&mut self.first) {
                    return Ok(Update::Ready(self.id.clone()));
                }
            }
            Some("stream_event") if msg["parent_tool_use_id"].is_null() => {
                let event = &msg["event"];
                if event["type"] == "message_start" {
                    self.partial.clear();
                }
                if event["type"] == "content_block_delta" && event["delta"]["type"] == "text_delta"
                {
                    let text = event["delta"]["text"].as_str().context("无效文本消息")?;
                    self.partial.push_str(text);
                    self.sent_text |= !text.is_empty();
                    return Ok(Update::Text(text.into()));
                }
                if event["type"] == "content_block_start"
                    && event["content_block"]["type"] == "tool_use"
                {
                    return Ok(Update::Activity(
                        event["content_block"]["name"]
                            .as_str()
                            .unwrap_or("Claude 工具调用")
                            .into(),
                    ));
                }
            }
            Some("assistant") if msg["parent_tool_use_id"].is_null() => {
                let mut text = String::new();
                for part in msg["message"]["content"].as_array().into_iter().flatten() {
                    if part["type"] == "text" {
                        let block = part["text"].as_str().unwrap_or_default();
                        if self.partial.starts_with(block) {
                            self.partial.drain(..block.len());
                        } else {
                            text.push_str(block.strip_prefix(&self.partial).unwrap_or(block));
                            self.partial.clear();
                        }
                    }
                }
                self.sent_text |= !text.is_empty();
                return Ok(Update::Text(text));
            }
            Some("result") => {
                if msg["is_error"] == true || msg["subtype"] != "success" {
                    let error = msg["result"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .or_else(|| msg["errors"].as_array()?.first()?.as_str())
                        .or_else(|| msg["subtype"].as_str())
                        .unwrap_or("Claude Code 请求失败");
                    return Ok(Update::Finish(ChatEvent::Failed {
                        message: short(error, 1800),
                    }));
                }
                if !self.sent_text {
                    if let Some(text) = msg["result"].as_str().filter(|s| !s.is_empty()) {
                        return Ok(Update::FinalText(text.into()));
                    }
                }
                return Ok(Update::Finish(ChatEvent::Completed));
            }
            Some("control_request") => return permission(&msg),
            Some("control_cancel_request") => {
                return Ok(Update::Withdraw(msg["request_id"].clone()))
            }
            _ => {}
        }
        Ok(Update::Ignore)
    }
}

fn permission(msg: &Value) -> Result<Update> {
    let id = msg["request_id"]
        .as_str()
        .context("无效 Claude Code 请求 ID")?;
    let req = &msg["request"];
    if req["subtype"] != "can_use_tool" {
        return Ok(Update::Reply(json!({"type":"control_response","response":{
            "subtype":"error","request_id":id,"error":"Unsupported request"
        }})));
    }
    let reply = |decision| {
        json!({"type":"control_response","response":{
            "subtype":"success","request_id":id,"response":decision
        }})
    };
    Ok(Update::Permission(Permission {
        wire_id: json!(id),
        text: format!(
            "{}\n{}",
            req["tool_name"].as_str().unwrap_or("Claude 工具请求"),
            req["input"]
        ),
        allow: req["input"]
            .is_object()
            .then(|| reply(json!({"behavior":"allow","updatedInput":req["input"]}))),
        deny: reply(json!({"behavior":"deny","message":"Permission denied"})),
    }))
}

#[cfg(test)]
mod mode_tests {
    use super::*;

    #[test]
    fn explicit_modes_require_the_effective_mode_from_claude() {
        let applied = |mode: &str| json!({"subtype":"success","response":{"mode":mode}});
        assert!(confirmed_mode(&applied(BYPASS), BYPASS));
        assert!(!confirmed_mode(&applied("default"), BYPASS));
        assert!(!confirmed_mode(&json!({"subtype":"success"}), BYPASS));
        assert!(!confirmed_mode(&json!({"subtype":"error"}), BYPASS));
    }

    #[test]
    fn resumed_session_reports_a_changed_mode() {
        let mut stream = Stream::new("session".into(), false);
        stream.expected_mode = Some("plan".into());
        let init = json!({"type":"system","subtype":"init","session_id":"session","permissionMode":"default"});
        assert!(stream.update(init).is_err());
    }
}
