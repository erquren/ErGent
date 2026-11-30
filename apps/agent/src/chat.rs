use anyhow::{bail, ensure, Context, Result};
mod cli;
mod files;
mod inference;
mod library;
mod providers;
use ergent_protocol::{
    AgentEvent, ChatCommand, ChatEvent, ChatModel, ChatProvider, ChatQuestion, ChatSettings,
    PermissionMode,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    path::Path,
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::mpsc,
    task::JoinSet,
    time::timeout,
};
use uuid::Uuid;

const RPC_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_RPC_LINE: usize = 16 * 1024 * 1024;
const DELTA_BYTES: usize = 6 * 1024;

// The socket owns this set. Dropping it aborts its workers and kills their stdio children.
// Codex persists native threads and the next Turn can resume them on another connection.
#[derive(Default)]
pub struct ChatWorkers {
    tasks: JoinSet<()>,
    controls: HashMap<String, TurnControl>,
}

struct TurnControl {
    sender: mpsc::Sender<ChatCommand>,
    interrupted: bool,
}

impl ChatWorkers {
    pub fn idle(&mut self) -> bool {
        while self.tasks.try_join_next().is_some() {}
        self.tasks.is_empty()
    }

    pub fn dispatch(
        &mut self,
        chat_id: String,
        command: ChatCommand,
        events: mpsc::Sender<AgentEvent>,
    ) -> Option<AgentEvent> {
        while self.tasks.try_join_next().is_some() {}
        self.controls.retain(|_, tx| !tx.sender.is_closed());
        if matches!(
            command,
            ChatCommand::Approval { .. }
                | ChatCommand::Interrupt
                | ChatCommand::Steer { .. }
                | ChatCommand::Answer { .. }
        ) {
            if let Some(control) = self.controls.get_mut(&chat_id) {
                let interrupt = matches!(command, ChatCommand::Interrupt);
                if matches!(command, ChatCommand::Steer { .. }) && control.sender.capacity() < 5 {
                    return undelivered(chat_id, command);
                }
                if !interrupt || !control.interrupted {
                    // At most one approval is exposed, and its ID is consumed by the server.
                    match control.sender.try_send(command) {
                        Ok(()) => control.interrupted |= interrupt,
                        Err(e) => return undelivered(chat_id, e.into_inner()),
                    }
                }
            } else {
                return undelivered(chat_id, command);
            }
            return None;
        }
        if self.controls.contains_key(&chat_id) {
            // The server serializes turns. Ignore a duplicate command for an active run.
            return None;
        }
        if self.controls.len() >= 16 {
            return Some(AgentEvent::Chat {
                chat_id,
                event: ChatEvent::Failed {
                    message: "此设备的并发 AI 会话已满".into(),
                },
            });
        }
        let (tx, rx) = mpsc::channel(16);
        self.controls.insert(
            chat_id.clone(),
            TurnControl {
                sender: tx,
                interrupted: false,
            },
        );
        self.tasks.spawn(async move {
            let output = Output { chat_id, events };
            let result = run(command, &output, rx).await;
            let final_event = result.unwrap_or_else(|error| ChatEvent::Failed {
                message: short(&format!("{error:#}"), 1800),
            });
            let _ = output.send(final_event).await;
        });
        None
    }
}

fn undelivered(chat_id: String, command: ChatCommand) -> Option<AgentEvent> {
    if let ChatCommand::Steer { request_id, .. } = command {
        return Some(AgentEvent::Chat {
            chat_id,
            event: ChatEvent::SteerResult {
                request_id,
                error: Some("当前任务已结束或控制队列已满".into()),
            },
        });
    }
    None
}

struct Output {
    chat_id: String,
    events: mpsc::Sender<AgentEvent>,
}

impl Output {
    async fn send(&self, event: ChatEvent) -> Result<()> {
        self.events
            .send(AgentEvent::Chat {
                chat_id: self.chat_id.clone(),
                event,
            })
            .await?;
        Ok(())
    }

    async fn assistant(&self, mut text: &str) -> Result<()> {
        while !text.is_empty() {
            let end = text.floor_char_boundary(DELTA_BYTES.min(text.len()));
            self.send(ChatEvent::AssistantDelta {
                text: text[..end].into(),
            })
            .await?;
            text = &text[end..];
        }
        Ok(())
    }
}

fn short(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.into();
    }
    format!("{}…", &text[..text.floor_char_boundary(limit)])
}

struct Rpc<R, W> {
    input: W,
    output: BufReader<R>,
    buffer: Vec<u8>,
    jsonrpc: bool,
}

fn launch(
    provider: ChatProvider,
    cwd: &str,
    interactive: bool,
) -> Result<(Child, Rpc<ChildStdout, ChildStdin>)> {
    let mut args = Vec::new();
    if interactive {
        args.extend(["--enable", "default_mode_request_user_input"]);
    }
    args.extend(["app-server", "--listen", "stdio://"]);
    match provider {
        ChatProvider::Codex => launch_stdio(cwd, "codex", &args)
            .context("无法启动 codex app-server，请确认设备已安装 Codex CLI 且 PATH 可用"),
        ChatProvider::Ercode => {
            if let Some(path) = std::env::var_os("ERGENT_ERCODE_BIN").filter(|p| !p.is_empty()) {
                ensure!(
                    Path::new(&path).is_absolute(),
                    "ERGENT_ERCODE_BIN 需要指定可执行文件的绝对路径"
                );
                return launch_stdio(cwd, path, &args);
            }
            // The standalone Windows installer puts only er.cmd on PATH.
            for program in [
                "er",
                #[cfg(windows)]
                "er.cmd",
                "ercode",
            ] {
                match launch_stdio(cwd, program, &args) {
                    Err(e)
                        if e.downcast_ref::<std::io::Error>()
                            .is_some_and(|err| err.kind() == std::io::ErrorKind::NotFound) =>
                    {
                        continue
                    }
                    result => return result,
                }
            }
            bail!("无法启动 er 或 ercode，请检查 ErCode 安装目录和 Agent 的 PATH")
        }
        _ => bail!("此工具不支持 app-server"),
    }
}

fn launch_stdio(
    cwd: &str,
    program: impl AsRef<std::ffi::OsStr>,
    args: &[&str],
) -> Result<(Child, Rpc<ChildStdout, ChildStdin>)> {
    ensure!(
        Path::new(cwd).is_absolute() && Path::new(cwd).is_dir(),
        "请选择设备上存在的绝对目录"
    );
    let program = Path::new(program.as_ref());
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    let mut child = cmd
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| {
            format!(
                "无法启动 {}，请确认设备已安装对应 CLI 且路径可用",
                program.display()
            )
        })?;
    let input = child.stdin.take().context("CLI stdin")?;
    let output = child.stdout.take().context("CLI stdout")?;
    Ok((child, Rpc::new(output, input)))
}

impl<R: AsyncRead + Unpin, W: AsyncWrite + Unpin> Rpc<R, W> {
    fn new(output: R, input: W) -> Self {
        Self {
            input,
            output: BufReader::new(output),
            buffer: Vec::new(),
            jsonrpc: false,
        }
    }

    async fn write(&mut self, mut value: Value) -> Result<()> {
        if self.jsonrpc {
            value["jsonrpc"] = json!("2.0");
        }
        let mut line = serde_json::to_vec(&value)?;
        line.push(b'\n');
        timeout(RPC_TIMEOUT, self.input.write_all(&line))
            .await
            .context("写入 CLI 超时")??;
        Ok(())
    }

    // read_until retains partially received bytes if a control command wins select!.
    async fn read(&mut self) -> Result<Value> {
        let remaining = MAX_RPC_LINE - self.buffer.len();
        let read = (&mut self.output)
            .take(remaining as u64)
            .read_until(b'\n', &mut self.buffer)
            .await?;
        ensure!(read > 0, "CLI 已退出");
        ensure!(
            self.buffer.last() == Some(&b'\n'),
            "CLI 消息超过大小限制或未完整接收"
        );
        let msg = serde_json::from_slice(&self.buffer).context("CLI 返回了无效 JSON")?;
        self.buffer.clear();
        Ok(msg)
    }

    async fn setup_call(&mut self, id: u64, method: &str, params: Value) -> Result<Value> {
        self.setup_call_observing(id, method, params, |_| {}).await
    }

    async fn setup_call_observing(
        &mut self,
        id: u64,
        method: &str,
        params: Value,
        mut observe: impl FnMut(&Value),
    ) -> Result<Value> {
        self.write(json!({"id":id,"method":method,"params":params}))
            .await?;
        timeout(RPC_TIMEOUT, async {
            loop {
                let msg = self.read().await?;
                if msg.get("method").is_none() && msg["id"] == id {
                    return rpc_result(&msg);
                }
                if msg.get("method").is_some() && msg.get("id").is_some() {
                    self.unsupported(&msg["id"]).await?;
                } else {
                    observe(&msg);
                }
            }
        })
        .await
        .with_context(|| format!("{method} 超时"))?
    }

    async fn unsupported(&mut self, id: &Value) -> Result<()> {
        self.write(
            json!({"id":id,"error":{"code":-32601,"message":"Unsupported request in ErGent"}}),
        )
        .await
    }
}

async fn initialized(
    provider: ChatProvider,
    cwd: &str,
    interactive: bool,
) -> Result<(Child, Rpc<ChildStdout, ChildStdin>)> {
    let (child, mut codex) = launch(provider, cwd, interactive)?;
    codex
        .setup_call(
            1,
            "initialize",
            json!({
                "clientInfo":{"name":"ergent","version":env!("CARGO_PKG_VERSION")},
                "capabilities":{"experimentalApi":interactive}
            }),
        )
        .await?;
    codex.write(json!({"method":"initialized"})).await?;
    Ok((child, codex))
}

fn rpc_result(msg: &Value) -> Result<Value> {
    if let Some(error) = msg.get("error") {
        bail!("{}", error["message"].as_str().unwrap_or("CLI 请求失败"));
    }
    msg.get("result").cloned().context("CLI 响应缺少 result")
}

async fn app_server_permissions(provider: ChatProvider, cwd: &str) -> Result<ChatEvent> {
    let (_child, mut rpc) = initialized(provider, cwd, true).await?;
    let effective = rpc
        .setup_call(2, "thread/start", json!({"cwd":cwd,"ephemeral":true}))
        .await?;
    let requirements = rpc
        .setup_call(4, "configRequirements/read", json!({}))
        .await;
    permission_summary(&effective, requirements.as_ref().ok())
}

fn permission_summary(effective: &Value, response: Option<&Value>) -> Result<ChatEvent> {
    let sandbox = &effective["sandbox"];
    let kind = sandbox["type"]
        .as_str()
        .context("CLI 未返回生效的沙箱策略")?;
    let policy = &effective["approvalPolicy"];
    let approval = if let Some(name) = policy.as_str() {
        name.to_owned()
    } else if policy["granular"].is_object() {
        policy.to_string()
    } else {
        bail!("CLI 未返回生效的审批策略")
    };
    let mut details = Vec::new();
    if let Some(profile) = effective["activePermissionProfile"]["id"].as_str() {
        details.push(format!("profile={profile}"));
    }
    if let Some(reviewer) = effective["approvalsReviewer"].as_str() {
        details.push(format!("reviewer={reviewer}"));
    }
    if let Some(network) = sandbox.get("networkAccess") {
        let value = network
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| network.to_string());
        details.push(format!("networkAccess={value}"));
    }
    let mut modes = Vec::new();
    if let Some(requirements) = response.and_then(|r| r.get("requirements")) {
        for (mode, label) in [
            (PermissionMode::Default, "设备默认"),
            (PermissionMode::OnRequest, "按需审批"),
            (PermissionMode::AlwaysAllow, "工作区内总是允许"),
            (PermissionMode::FullAccess, "完全访问（Full access）"),
        ] {
            let params = settings_params(
                "",
                Some(&ChatSettings {
                    permission_mode: mode,
                    ..Default::default()
                }),
            );
            let allowed = |key: &str, value: &Value| {
                requirements[key].is_null()
                    || requirements[key]
                        .as_array()
                        .is_some_and(|items| items.contains(value))
            };
            if mode == PermissionMode::Default
                || (allowed("allowedSandboxModes", &params["sandbox"])
                    && allowed("allowedApprovalPolicies", &params["approvalPolicy"]))
            {
                modes.push(ergent_protocol::ChatPermissionOption {
                    id: mode.as_str().to_owned(),
                    label: label.into(),
                    description: None,
                });
            }
        }
    } else {
        details.push("CLI 未报告可用预设的策略限制".into());
    }
    Ok(ChatEvent::Permissions {
        current_mode: Some(format!("sandbox={kind} · approval={approval}")),
        modes,
        details: (!details.is_empty()).then(|| details.join(" · ")),
    })
}

fn turn_input(text: String, images: Vec<String>) -> Vec<Value> {
    let mut parts = Vec::with_capacity(images.len() + 1);
    if !text.trim().is_empty() {
        parts.push(json!({"type":"text","text":text}));
    }
    parts.extend(
        images
            .into_iter()
            .map(|url| json!({"type":"image","url":url})),
    );
    parts
}

fn settings_params(cwd: &str, settings: Option<&ChatSettings>) -> Value {
    let mut params = json!({"cwd":cwd});
    if let Some(s) = settings {
        if let Some(model) = &s.model {
            params["model"] = json!(model);
        }
        match s.permission_mode {
            PermissionMode::Default => {}
            PermissionMode::OnRequest => {
                params["approvalPolicy"] = json!("on-request");
                params["sandbox"] = json!("workspace-write");
            }
            PermissionMode::AlwaysAllow => {
                params["approvalPolicy"] = json!("never");
                params["sandbox"] = json!("workspace-write");
            }
            PermissionMode::FullAccess => {
                params["approvalPolicy"] = json!("never");
                params["sandbox"] = json!("danger-full-access");
            }
        }
    }
    params
}

const PERMISSION_KEYS: [&str; 4] = [
    "approvalPolicy",
    "approvalsReviewer",
    "sandbox",
    "activePermissionProfile",
];

fn restore_device_permissions(params: &mut Value, effective: &Value) -> Result<()> {
    params["approvalPolicy"] = effective
        .get("approvalPolicy")
        .filter(|v| !v.is_null())
        .context("Codex 未返回默认审批策略")?
        .clone();
    ensure!(effective["sandbox"].is_object(), "Codex 未返回设备沙箱策略");
    if !effective["approvalsReviewer"].is_null() {
        params["approvalsReviewer"] = effective["approvalsReviewer"].clone();
    }
    if let Some(profile) = effective["activePermissionProfile"]["id"].as_str() {
        // A named profile may have path-specific rules the legacy sandbox enum
        // cannot represent. Ask for that exact profile whenever Codex names it.
        params["permissions"] = json!(profile);
    } else if let Some(mode) = match effective["sandbox"]["type"].as_str() {
        Some("readOnly") => Some("read-only"),
        Some("workspaceWrite") => Some("workspace-write"),
        Some("dangerFullAccess") => Some("danger-full-access"),
        _ => None,
    } {
        // Resume may otherwise inherit full access from the preceding turn.
        // The response is compared against the complete device policy below.
        params["sandbox"] = json!(mode);
    }
    Ok(())
}

fn verify_selected_permissions(mode: PermissionMode, effective: &Value) -> Result<()> {
    let kind = &effective["sandbox"]["type"];
    let approval = &effective["approvalPolicy"];
    match mode {
        PermissionMode::FullAccess => ensure!(
            kind == "dangerFullAccess" && approval == "never",
            "设备未允许所选的 Full access 权限"
        ),
        PermissionMode::OnRequest => ensure!(
            kind == "workspaceWrite" && approval == "on-request",
            "设备未允许所选的工作区按需审批权限"
        ),
        PermissionMode::AlwaysAllow => ensure!(
            kind == "workspaceWrite" && approval == "never",
            "设备未允许所选的工作区自动执行权限"
        ),
        PermissionMode::Default => {}
    }
    Ok(())
}

async fn run(
    command: ChatCommand,
    out: &Output,
    control: mpsc::Receiver<ChatCommand>,
) -> Result<ChatEvent> {
    if let ChatCommand::ReadCli {
        provider,
        cwd,
        thread_id,
        query,
    } = command
    {
        return timeout(
            Duration::from_secs(55),
            cli::read(provider, &cwd, &thread_id, query),
        )
        .await
        .context("读取 CLI 数据超时")?;
    }
    if matches!(
        &command,
        ChatCommand::BrowseCodex { .. } | ChatCommand::SyncCodex { .. }
    ) {
        return library::run(command, out).await;
    }
    if let ChatCommand::ListPermissions { provider, cwd } = &command {
        return if provider.uses_app_server() {
            app_server_permissions(*provider, cwd).await
        } else {
            providers::permissions(*provider, cwd).await
        };
    }
    if let ChatCommand::Feedback {
        provider,
        cwd,
        thread_id,
        reason,
    } = &command
    {
        let (_child, mut rpc) = initialized(*provider, cwd, true).await?;
        rpc.setup_call(2, "feedback/upload", json!({"classification":"other","reason":reason,"threadId":thread_id,"includeLogs":false})).await?;
        return Ok(ChatEvent::CliData {
            data: ergent_protocol::CliData::FeedbackSent,
        });
    }
    if let ChatCommand::Fork {
        provider,
        source,
        cwd,
        new_cwd,
    } = &command
    {
        return library::fork(*provider, source, cwd, new_cwd.as_deref(), out).await;
    }
    let action = match &command {
        ChatCommand::Turn { action, .. } => *action,
        _ => None,
    };
    let native = matches!(&command, ChatCommand::Turn { native: true, .. });
    let report_usage = matches!(
        &command,
        ChatCommand::Turn {
            report_usage: true,
            ..
        }
    );
    let model_list = matches!(&command, ChatCommand::ListModels { .. });
    let (provider, cwd, thread_id, turn, mut settings) = match command {
        ChatCommand::ListModels { provider, cwd } => (provider, cwd, String::new(), None, None),
        ChatCommand::Create {
            provider,
            cwd,
            settings,
        } => (provider, cwd, String::new(), None, settings),
        ChatCommand::Turn {
            provider,
            native: _,
            report_usage: _,
            action: _,
            cwd,
            thread_id,
            text,
            images,
            files,
            settings,
        } => (
            provider,
            cwd,
            thread_id,
            Some(files::input(&out.chat_id, if matches!(action, Some(ergent_protocol::CodexTurnAction::Init)) {
                "Inspect this repository and its existing instructions. Create or update AGENTS.md at the project root with concise, project-specific guidance for contributors and coding agents, including verified build and test commands. Preserve existing relevant instructions. Limit edits to AGENTS.md.".into()
            } else { text }, images, files).await?),
            settings,
        ),
        _ => bail!("无效的会话操作"),
    };
    if !provider.uses_app_server() {
        ensure!(!model_list, "此工具使用设备上的模型");
        let mode = settings.as_mut().and_then(|s| s.provider_mode.take());
        ensure!(
            !native
                && settings
                    .as_ref()
                    .is_none_or(|s| *s == ChatSettings::default()),
            "此工具使用设备上的模型及原生权限模式"
        );
        return providers::run(
            provider,
            &cwd,
            &thread_id,
            turn,
            mode.as_deref(),
            out,
            control,
        )
        .await
        .with_context(|| provider.as_str().to_owned());
    }
    let interactive = settings.is_some();
    let (mut child, mut codex) = initialized(provider, &cwd, interactive).await?;
    if native {
        library::check_resume(&mut codex, &thread_id).await?;
    }
    if model_list {
        return inference::list_models(&mut codex, &cwd).await;
    }
    let mut params = settings_params(&cwd, settings.as_ref());
    let mut expected_permissions = None;
    let mut inference = inference::Overrides::default();
    if let Some(s) = &settings {
        let resuming = !thread_id.is_empty();
        let defaults = if inference::needs_defaults(s, resuming) {
            // Native resume may inherit the last turn's overrides. A fresh
            // ephemeral thread resolves the selected model and device profile.
            let mut probe = json!({"cwd":cwd,"ephemeral":true});
            if let Some(model) = &s.model {
                probe["model"] = json!(model);
            }
            Some(codex.setup_call(9, "thread/start", probe).await?)
        } else {
            None
        };
        inference = inference::resolve(&mut codex, s, defaults.as_ref(), resuming).await?;
        inference.apply_thread(&mut params);
        if let Some(effective) = defaults.filter(|_| resuming) {
            if s.model.is_none() {
                params["model"] = json!(effective["model"]
                    .as_str()
                    .context("Codex 未返回默认模型")?);
            }
            if s.permission_mode == PermissionMode::Default {
                restore_device_permissions(&mut params, &effective)?;
                expected_permissions = Some(effective);
            }
        }
    }
    let method = if thread_id.is_empty() {
        params["ephemeral"] = json!(turn.is_none());
        "thread/start"
    } else {
        params["threadId"] = json!(thread_id);
        params["excludeTurns"] = json!(true);
        "thread/resume"
    };
    let result = codex.setup_call(2, method, params).await?;
    if let Some(s) = &settings {
        verify_selected_permissions(s.permission_mode, &result)?;
    }
    if let Some(effective) = expected_permissions {
        ensure!(
            PERMISSION_KEYS
                .iter()
                .all(|key| effective[*key] == result[*key]),
            "Codex 恢复的会话权限与当前设备设置不一致，本轮未启动"
        );
    }
    let id = result["thread"]["id"]
        .as_str()
        .context("Codex 响应缺少 thread ID")?;
    let final_event = if let Some(input) = turn {
        ensure!(
            thread_id.is_empty() || id == thread_id,
            "Codex 恢复了其他会话"
        );
        let mut turn_params = json!({"threadId":id,"input":input});
        inference
            .apply_turn(&mut codex, &result, &mut turn_params)
            .await?;
        use ergent_protocol::CodexTurnAction;
        let request = match action {
            Some(CodexTurnAction::Review) => {
                json!({"id":3,"method":"review/start","params":{"threadId":id,"target":{"type":"uncommittedChanges"},"delivery":"inline"}})
            }
            Some(CodexTurnAction::Compact) => {
                json!({"id":2,"method":"thread/compact/start","params":{"threadId":id}})
            }
            _ => json!({"id":3,"method":"turn/start","params":turn_params}),
        };
        codex.write(request).await?;
        watch_turn(
            &mut codex,
            id,
            thread_id.is_empty(),
            interactive,
            report_usage,
            out,
            control,
        )
        .await?
    } else {
        // Codex cannot resume an empty thread after its process exits. Persist the native ID
        // only after the first real turn is accepted; until then the UI session is a draft.
        ChatEvent::Ready {
            thread_id: String::new(),
        }
    };
    drop(codex.input);
    let _ = timeout(Duration::from_secs(2), child.wait()).await;
    Ok(final_event)
}

struct Approval {
    id: String,
    rpc_id: Value,
    text: String,
    permissions: Option<Value>,
}

impl Approval {
    fn from(msg: &Value) -> Option<Self> {
        let p = &msg["params"];
        let (label, permissions) = match msg["method"].as_str()? {
            "item/commandExecution/requestApproval" => ("执行命令", None),
            "item/fileChange/requestApproval" => ("修改文件", None),
            "item/permissions/requestApproval" => {
                ("申请本轮权限", Some(p.get("permissions")?.clone()))
            }
            _ => return None,
        };
        let mut text = label.to_string();
        for key in [
            "cwd",
            "command",
            "grantRoot",
            "networkApprovalContext",
            "permissions",
            "reason",
        ] {
            if let Some(v) = p.get(key).filter(|v| !v.is_null()) {
                text.push_str(&format!(
                    "\n{key}: {}",
                    v.as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| v.to_string())
                ));
            }
        }
        Some(Self {
            id: Uuid::new_v4().to_string(),
            rpc_id: msg["id"].clone(),
            text,
            permissions,
        })
    }

    fn answer(&self, allow: bool) -> Value {
        if let Some(permissions) = &self.permissions {
            json!({"permissions":if allow { permissions.clone() } else { json!({}) }, "scope":"turn"})
        } else {
            json!({"decision": if allow { "accept" } else { "decline" }})
        }
    }

    async fn present(&self, out: &Output) -> Result<()> {
        out.send(ChatEvent::ApprovalRequested {
            request_id: self.id.clone(),
            text: self.text.clone(),
        })
        .await
    }
}

fn activity(item: &Value) -> Option<String> {
    let text = match item["type"].as_str()? {
        "commandExecution" => format!("运行命令  {}", item["command"].as_str()?),
        "mcpToolCall" | "dynamicToolCall" => format!("调用工具  {}", item["tool"].as_str()?),
        "webSearch" => format!("搜索  {}", item["query"].as_str().unwrap_or("")),
        "fileChange" => {
            let paths: Vec<_> = item["changes"]
                .as_array()?
                .iter()
                .filter_map(|c| c["path"].as_str())
                .take(12)
                .collect();
            format!("修改文件  {}", paths.join(", "))
        }
        _ => return None,
    };
    Some(short(&text, 1000))
}

enum TurnInput {
    Command(ChatCommand),
    Message(Value),
}

struct Question {
    request_id: String,
    rpc_id: Value,
    questions: Vec<ChatQuestion>,
}

impl Question {
    fn parse(msg: &Value) -> Result<Self> {
        let rows = msg["params"]["questions"]
            .as_array()
            .context("Codex 问题格式无效")?;
        ensure!(!rows.is_empty() && rows.len() <= 16, "Codex 问题数量无效");
        let mut ids = HashSet::new();
        let mut questions = Vec::new();
        for row in rows {
            let mut row = row.clone();
            if row["options"].is_null() {
                row["options"] = json!([]);
            }
            for key in ["isOther", "isSecret"] {
                if row.get(key).is_none() {
                    row[key] = json!(false);
                }
            }
            let q: ChatQuestion = serde_json::from_value(row)?;
            ensure!(
                !q.id.is_empty() && ids.insert(q.id.clone()),
                "Codex 问题 ID 无效"
            );
            questions.push(q);
        }
        ensure!(
            serde_json::to_vec(&questions)?.len() <= 48 * 1024,
            "Codex 问题超过大小限制"
        );
        Ok(Self {
            request_id: Uuid::new_v4().to_string(),
            rpc_id: msg["id"].clone(),
            questions,
        })
    }

    fn response(&self, answers: BTreeMap<String, Vec<String>>) -> Result<Value> {
        // Empty answers explicitly dismiss the form. Never log or echo its text.
        if answers.is_empty() {
            return Ok(json!({"id":self.rpc_id,"result":{"answers":{}}}));
        }
        ensure!(answers.len() == self.questions.len(), "请回答全部问题");
        for q in &self.questions {
            let values = answers.get(&q.id).context("缺少问题答案")?;
            ensure!(
                !values.is_empty()
                    && values.len() <= 16
                    && values
                        .iter()
                        .all(|v| !v.trim().is_empty() && v.len() <= 16 * 1024),
                "问题答案无效"
            );
        }
        let native: BTreeMap<_, _> = answers
            .into_iter()
            .map(|(id, values)| (id, json!({"answers":values})))
            .collect();
        Ok(json!({"id":self.rpc_id,"result":{"answers":native}}))
    }

    async fn present(&self, out: &Output) -> Result<()> {
        out.send(ChatEvent::QuestionRequested {
            request_id: self.request_id.clone(),
            questions: self.questions.clone(),
        })
        .await
    }
}

async fn started(
    out: &Output,
    thread: &str,
    turn_id: &str,
    first_turn: bool,
    interactive: bool,
) -> Result<()> {
    if first_turn {
        out.send(ChatEvent::Ready {
            thread_id: thread.to_owned(),
        })
        .await?;
    }
    if interactive {
        out.send(ChatEvent::TurnStarted {
            turn_id: turn_id.to_owned(),
        })
        .await?;
    }
    Ok(())
}

async fn watch_turn<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    codex: &mut Rpc<R, W>,
    thread: &str,
    first_turn: bool,
    interactive: bool,
    report_usage: bool,
    out: &Output,
    mut controls: mpsc::Receiver<ChatCommand>,
) -> Result<ChatEvent> {
    let mut turn_id = String::new();
    let mut approvals: VecDeque<Approval> = VecDeque::new();
    let mut questions: VecDeque<Question> = VecDeque::new();
    let mut steers = HashMap::<u64, String>::new();
    let mut next_rpc = 5u64;
    let mut streaming_items = HashSet::new();
    let mut interrupt = false;
    let mut interrupt_sent = false;
    let mut sent_text = false;
    let deadline = tokio::time::sleep(RPC_TIMEOUT);
    tokio::pin!(deadline);
    loop {
        let update = tokio::select! {
            _ = &mut deadline, if turn_id.is_empty() || interrupt_sent => bail!("Codex 启动或中断一轮任务超时"),
            command = controls.recv() => TurnInput::Command(command.context("会话控制连接已关闭")?),
            msg = codex.read() => TurnInput::Message(msg?),
        };
        match update {
            TurnInput::Command(control) => match control {
                ChatCommand::Interrupt => interrupt = true,
                ChatCommand::Steer {
                    request_id,
                    turn_id: expected,
                    text,
                    images,
                    files,
                } => {
                    let error = if expected != turn_id
                        || turn_id.is_empty()
                        || interrupt
                        || steers.len() >= 16
                    {
                        Some("当前任务已变化或追加输入正忙".to_string())
                    } else {
                        match files::input(&out.chat_id, text, images, files).await {
                            Ok(input) => {
                                codex.write(json!({"id":next_rpc,"method":"turn/steer","params":{"threadId":thread,"expectedTurnId":turn_id,"input":input,"clientUserMessageId":request_id}})).await?;
                                steers.insert(next_rpc, request_id.clone());
                                next_rpc += 1;
                                None
                            }
                            Err(e) => Some(short(&e.to_string(), 1800)),
                        }
                    };
                    if error.is_some() {
                        out.send(ChatEvent::SteerResult { request_id, error })
                            .await?;
                    }
                }
                ChatCommand::Answer {
                    request_id,
                    answers,
                } => {
                    if let Some(q) = questions.front().filter(|q| q.request_id == request_id) {
                        match q.response(answers) {
                            Ok(answer) => {
                                codex.write(answer).await?;
                                questions.pop_front();
                                out.send(ChatEvent::QuestionResolved { request_id }).await?;
                                if let Some(next) = questions.front() {
                                    next.present(out).await?;
                                }
                            }
                            Err(_) => {
                                q.present(out).await?;
                            }
                        }
                    }
                }
                ChatCommand::Approval { request_id, allow } => {
                    if let Some(a) = approvals.pop_front_if(|a| a.id == request_id) {
                        codex
                            .write(json!({"id":a.rpc_id,"result":a.answer(allow)}))
                            .await?;
                        out.send(ChatEvent::ApprovalResolved { request_id }).await?;
                        if let Some(next) = approvals.front() {
                            next.present(out).await?;
                        }
                    }
                }
                _ => {}
            },
            TurnInput::Message(msg) => {
                let p = &msg["params"];
                let method = msg["method"].as_str();
                if method.is_none() {
                    if msg["id"] == 3 {
                        let res = rpc_result(&msg)?;
                        if turn_id.is_empty() {
                            turn_id = res["turn"]["id"]
                                .as_str()
                                .context("Codex 响应缺少 turn ID")?
                                .into();
                            started(out, thread, &turn_id, first_turn, interactive).await?;
                        }
                    } else if msg["id"] == 4 || msg["id"] == 2 {
                        rpc_result(&msg)?;
                    } else if let Some(request_id) =
                        msg["id"].as_u64().and_then(|id| steers.remove(&id))
                    {
                        let error = rpc_result(&msg)
                            .and_then(|r| {
                                ensure!(r["turnId"] == turn_id, "Codex 确认了不同的任务");
                                Ok(())
                            })
                            .err()
                            .map(|e| short(&e.to_string(), 1800));
                        out.send(ChatEvent::SteerResult { request_id, error })
                            .await?;
                    }
                } else if msg.get("id").is_some() {
                    // Approvals may originate from a subagent. Only approve the active parent
                    // thread through this client. Unknown request types receive an explicit error.
                    if p["threadId"].as_str() != Some(thread)
                        || (!turn_id.is_empty() && p["turnId"] != turn_id)
                    {
                        codex.unsupported(&msg["id"]).await?;
                    } else if interactive && method == Some("item/tool/requestUserInput") {
                        match Question::parse(&msg) {
                            Ok(q) if questions.len()<16 => {
                                if questions.is_empty(){ q.present(out).await?; }
                                questions.push_back(q);
                            },
                            _ => codex.write(json!({"id":msg["id"],"error":{"code":-32602,"message":"Question form is invalid or too large"}})).await?
                        }
                    } else if let Some(a) = Approval::from(&msg) {
                        if a.text.len() > DELTA_BYTES || approvals.len() >= 16 {
                            codex
                                .write(json!({"id":a.rpc_id,"result":a.answer(false)}))
                                .await?;
                            out.send(ChatEvent::Activity {
                                text: "审批请求过大或等待队列已满，已拒绝".into(),
                            })
                            .await?;
                        } else {
                            if approvals.is_empty() {
                                a.present(out).await?;
                            }
                            approvals.push_back(a);
                        }
                    } else {
                        codex.unsupported(&msg["id"]).await?;
                    }
                } else if p["threadId"].as_str() == Some(thread) {
                    let tid = p["turnId"].as_str().or_else(|| p["turn"]["id"].as_str());
                    if tid.is_some_and(|id| !turn_id.is_empty() && id != turn_id) {
                        continue;
                    }
                    match method {
                        Some("thread/tokenUsage/updated") if report_usage => {
                            let usage = &p["tokenUsage"];
                            if let Some(tokens) =
                                usage["last"]["totalTokens"].as_i64().filter(|n| *n >= 0)
                            {
                                out.send(ChatEvent::ContextUsage {
                                    tokens,
                                    window: usage["modelContextWindow"].as_i64().filter(|n| *n > 0),
                                })
                                .await?;
                            }
                        }
                        Some("turn/started") if turn_id.is_empty() => {
                            turn_id = tid.context("Codex 事件缺少 turn ID")?.into();
                            started(out, thread, &turn_id, first_turn, interactive).await?;
                        }
                        Some("item/agentMessage/delta") => {
                            if let (Some(id), Some(delta)) =
                                (p["itemId"].as_str(), p["delta"].as_str())
                            {
                                if !delta.is_empty() {
                                    if streaming_items.insert(id.to_string()) && sent_text {
                                        out.assistant("\n\n").await?;
                                    }
                                    out.assistant(delta).await?;
                                    sent_text = true;
                                }
                            }
                        }
                        Some("item/completed") if p["item"]["type"] == "exitedReviewMode" => {
                            if let Some(review) =
                                p["item"]["review"].as_str().filter(|s| !s.is_empty())
                            {
                                if sent_text {
                                    out.assistant("\n\n").await?;
                                }
                                out.assistant(review).await?;
                                sent_text = true;
                            }
                        }
                        Some("item/completed") if p["item"]["type"] == "agentMessage" => {
                            let item = &p["item"];
                            if !streaming_items.contains(item["id"].as_str().unwrap_or_default()) {
                                if let Some(text) = item["text"].as_str().filter(|s| !s.is_empty())
                                {
                                    if sent_text {
                                        out.assistant("\n\n").await?;
                                    }
                                    out.assistant(text).await?;
                                    sent_text = true;
                                }
                            }
                        }
                        Some("item/started") => {
                            if let Some(text) = activity(&p["item"]) {
                                out.send(ChatEvent::Activity { text }).await?;
                            }
                        }
                        Some("serverRequest/resolved") => {
                            if let Some(i) =
                                questions.iter().position(|q| q.rpc_id == p["requestId"])
                            {
                                let q = questions.remove(i).unwrap();
                                if i == 0 {
                                    out.send(ChatEvent::QuestionResolved {
                                        request_id: q.request_id,
                                    })
                                    .await?;
                                    if let Some(next) = questions.front() {
                                        next.present(out).await?;
                                    }
                                }
                            }
                            if let Some(i) =
                                approvals.iter().position(|a| a.rpc_id == p["requestId"])
                            {
                                let a = approvals.remove(i).unwrap();
                                if i == 0 {
                                    out.send(ChatEvent::ApprovalResolved { request_id: a.id })
                                        .await?;
                                    if let Some(next) = approvals.front() {
                                        next.present(out).await?;
                                    }
                                }
                            }
                        }
                        Some("turn/completed") => {
                            return Ok(match p["turn"]["status"].as_str() {
                                Some("completed") => ChatEvent::Completed,
                                Some("interrupted") => ChatEvent::Interrupted,
                                _ => ChatEvent::Failed {
                                    message: short(
                                        p["turn"]["error"]["message"]
                                            .as_str()
                                            .unwrap_or("Codex 执行失败"),
                                        1800,
                                    ),
                                },
                            });
                        }
                        _ => {}
                    }
                }
            }
        }
        if interrupt && !interrupt_sent && !turn_id.is_empty() {
            codex.write(json!({"id":4,"method":"turn/interrupt","params":{"threadId":thread,"turnId":turn_id}})).await?;
            deadline
                .as_mut()
                .reset(tokio::time::Instant::now() + RPC_TIMEOUT);
            interrupt_sent = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_only_turn_keeps_inline_image() {
        let url = "data:image/png;base64,iVBORw0KGgo=".to_string();
        assert_eq!(
            turn_input(String::new(), vec![url.clone()]),
            vec![json!({"type":"image","url":url})]
        );
        assert_eq!(
            turn_input("看看这个".into(), vec![url.clone()]),
            vec![
                json!({"type":"text","text":"看看这个"}),
                json!({"type":"image","url":url})
            ]
        );
    }

    #[test]
    fn approval_is_single_request_and_preserves_native_id_type() {
        let msg = json!({"id":17,"method":"item/commandExecution/requestApproval","params":{
            "cwd":"/workspace","command":"cargo test","reason":"run the checks"}});
        let approval = Approval::from(&msg).unwrap();
        assert_eq!(approval.rpc_id, 17);
        assert!(approval.text.contains("cargo test"));
        assert!(approval.text.contains("/workspace"));
        assert_eq!(approval.answer(true), json!({"decision":"accept"}));
        assert_eq!(approval.answer(false), json!({"decision":"decline"}));
        let unknown = json!({"id":22,"method":"item/unknown","params":{}});
        assert!(Approval::from(&unknown).is_none());
    }

    #[test]
    fn full_access_is_an_explicit_sandbox_and_approval_choice() {
        assert_eq!(
            settings_params("/w", Some(&ChatSettings::default())),
            json!({"cwd":"/w"})
        );
        let settings = ChatSettings {
            model: Some("m1".into()),
            permission_mode: PermissionMode::AlwaysAllow,
            ..Default::default()
        };
        assert_eq!(
            settings_params("/w", Some(&settings)),
            json!({"cwd":"/w","model":"m1","approvalPolicy":"never","sandbox":"workspace-write"})
        );
        let ask = ChatSettings {
            permission_mode: PermissionMode::OnRequest,
            ..settings
        };
        assert_eq!(
            settings_params("/w", Some(&ask))["approvalPolicy"],
            "on-request"
        );
        let full = ChatSettings {
            permission_mode: PermissionMode::FullAccess,
            ..ask
        };
        assert_eq!(
            settings_params("/w", Some(&full)),
            json!({"cwd":"/w","model":"m1","approvalPolicy":"never","sandbox":"danger-full-access"})
        );
        let effective = json!({"sandbox":{"type":"dangerFullAccess"},"approvalPolicy":"never"});
        verify_selected_permissions(PermissionMode::FullAccess, &effective).unwrap();
        assert!(verify_selected_permissions(PermissionMode::AlwaysAllow, &effective).is_err());
        assert!(verify_selected_permissions(
            PermissionMode::FullAccess,
            &json!({"sandbox":{"type":"workspaceWrite"},"approvalPolicy":"never"})
        )
        .is_err());
    }

    #[test]
    fn restoring_a_named_device_profile_preserves_reviewer_and_profile_id() {
        let fresh = json!({"approvalPolicy":"on-request","sandbox":{"type":"readOnly"},"approvalsReviewer":"user","activePermissionProfile":{"id":"limited","extends":null}});
        let mut params = json!({"cwd":"/tmp"});
        restore_device_permissions(&mut params, &fresh).unwrap();
        assert_eq!(
            params,
            json!({"cwd":"/tmp","approvalPolicy":"on-request","approvalsReviewer":"user","permissions":"limited"})
        );
        let mut legacy = json!({});
        restore_device_permissions(
            &mut legacy,
            &json!({"approvalPolicy":"on-request","sandbox":{"type":"readOnly"}}),
        )
        .unwrap();
        assert_eq!(
            legacy,
            json!({"approvalPolicy":"on-request","sandbox":"read-only"})
        );
    }

    #[test]
    fn permission_summary_shows_the_effective_policy_without_inferring_it_from_the_model() {
        let effective = json!({"sandbox":{"type":"readOnly","networkAccess":false},
            "approvalPolicy":"on-request","approvalsReviewer":"user","activePermissionProfile":{"id":"limited"}});
        let ChatEvent::Permissions {
            current_mode,
            modes,
            details,
        } = permission_summary(&effective, Some(&json!({"requirements":{"allowedSandboxModes":["workspace-write"],"allowedApprovalPolicies":["on-request"]}}))).unwrap()
        else {
            panic!("expected permissions")
        };
        assert_eq!(
            current_mode.as_deref(),
            Some("sandbox=readOnly · approval=on-request")
        );
        assert_eq!(
            modes.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["default", "onRequest"]
        );
        assert_eq!(
            details.as_deref(),
            Some("profile=limited · reviewer=user · networkAccess=false")
        );
        assert!(permission_summary(&json!({"approvalPolicy":"on-request"}), None).is_err());
    }

    #[tokio::test]
    async fn structured_question_and_steer_use_native_request_and_turn_ids() {
        let (a, b) = tokio::io::duplex(16384);
        let (ar, aw) = tokio::io::split(a);
        let (br, bw) = tokio::io::split(b);
        let mut native = Rpc::new(br, bw);
        let (events, mut rx) = mpsc::channel(16);
        let (tx, controls) = mpsc::channel(8);
        let worker = tokio::spawn(async move {
            let out = Output {
                chat_id: Uuid::new_v4().to_string(),
                events,
            };
            watch_turn(
                &mut Rpc::new(ar, aw),
                "thread",
                false,
                true,
                true,
                &out,
                controls,
            )
            .await
        });
        timeout(Duration::from_secs(4),async {
            native.write(json!({"id":3,"result":{"turn":{"id":"turn-a"}}})).await.unwrap();
            assert!(matches!(rx.recv().await.unwrap(),AgentEvent::Chat{event:ChatEvent::TurnStarted{turn_id},..} if turn_id=="turn-a"));
            native.write(json!({"method":"thread/tokenUsage/updated","params":{"threadId":"thread","turnId":"turn-a","tokenUsage":{"last":{"totalTokens":1200},"total":{"totalTokens":8000},"modelContextWindow":64000}}})).await.unwrap();
            assert!(matches!(rx.recv().await.unwrap(),AgentEvent::Chat{event:ChatEvent::ContextUsage{tokens:1200,window:Some(64000)},..}));
            native.write(json!({"id":"native-q","method":"item/tool/requestUserInput","params":{"threadId":"thread","turnId":"turn-a","questions":[
                {"id":"action","header":"Action","question":"What next?","options":[{"label":"Test","description":"Run tests"}]},
                {"id":"token","header":"Key","question":"Key?","isSecret":true,"options":null}]}})).await.unwrap();
            let AgentEvent::Chat{event:ChatEvent::QuestionRequested{request_id,questions},..}=rx.recv().await.unwrap() else{panic!("missing form")};
            assert_eq!(questions[0].options[0].label,"Test"); assert!(questions[1].is_secret);
            let answers=BTreeMap::from([("action".into(),vec!["Test".into()]),("token".into(),vec!["private".into()])]);
            tx.send(ChatCommand::Answer{request_id:request_id.clone(),answers}).await.unwrap();
            assert_eq!(native.read().await.unwrap(),json!({"id":"native-q","result":{"answers":{"action":{"answers":["Test"]},"token":{"answers":["private"]}}}}));
            assert!(matches!(rx.recv().await.unwrap(),AgentEvent::Chat{event:ChatEvent::QuestionResolved{request_id:r},..} if r==request_id));
            for expected in ["old","turn-a"] {
                tx.send(ChatCommand::Steer{request_id:expected.into(),turn_id:expected.into(),text:"also check mobile".into(),images:vec![],files:vec![]}).await.unwrap();
                if expected=="old" {
                    assert!(matches!(rx.recv().await.unwrap(),AgentEvent::Chat{event:ChatEvent::SteerResult{error:Some(_),..},..}));
                }
            }
            let steer=native.read().await.unwrap();assert_eq!(steer["method"],"turn/steer");assert_eq!(steer["params"]["expectedTurnId"],"turn-a");assert_eq!(steer["params"]["input"][0]["text"],"also check mobile");
            native.write(json!({"id":steer["id"],"result":{"turnId":"turn-a"}})).await.unwrap();
            assert!(matches!(rx.recv().await.unwrap(),AgentEvent::Chat{event:ChatEvent::SteerResult{error:None,request_id},..} if request_id=="turn-a"));
            native.write(json!({"method":"turn/completed","params":{"threadId":"thread","turn":{"id":"turn-a","status":"completed"}}})).await.unwrap();
            assert!(matches!(worker.await.unwrap().unwrap(),ChatEvent::Completed));
        }).await.unwrap();
    }

    #[tokio::test]
    async fn model_catalog_follows_native_pages() {
        let (a, b) = tokio::io::duplex(4096);
        let (ar, aw) = tokio::io::split(a);
        let (br, bw) = tokio::io::split(b);
        let task =
            tokio::spawn(async move { inference::list_models(&mut Rpc::new(ar, aw), "/w").await });
        let mut native = Rpc::new(br, bw);
        for (cursor, next, id) in [(None, Some("p2"), "a"), (Some("p2"), None, "b")] {
            let req = native.read().await.unwrap();
            assert_eq!(req["method"], "model/list");
            assert_eq!(req["params"]["cursor"].as_str(), cursor);
            native.write(json!({"id":req["id"],"result":{"data":[{"model":id,"displayName":"Test model"}],"nextCursor":next}})).await.unwrap();
        }
        let req = native.read().await.unwrap();
        assert_eq!(req["method"], "thread/start");
        assert_eq!(req["params"]["ephemeral"], true);
        assert_eq!(req["params"]["cwd"], "/w");
        native
            .write(json!({"id":req["id"],"result":{"model":"b","reasoningEffort":"ultra","serviceTier":"priority"}}))
            .await
            .unwrap();
        let ChatEvent::Models {
            models: catalog,
            defaults: Some(defaults),
        } = task.await.unwrap().unwrap()
        else {
            panic!("missing catalog defaults");
        };
        assert_eq!(defaults.reasoning_effort.as_deref(), Some("ultra"));
        assert_eq!(defaults.service_tier.as_deref(), Some("priority"));
        assert!(catalog[1].is_default);
        assert_eq!(
            catalog.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
    }

    #[tokio::test]
    async fn assistant_chunks_fit_transport_even_for_json_control_characters() {
        let (tx, mut rx) = mpsc::channel(16);
        let out = Output {
            chat_id: "test".into(),
            events: tx,
        };
        let text = format!("{}{}{}", "\u{0}".repeat(6143), "图".repeat(6144), " end");
        out.assistant(&text).await.unwrap();
        drop(out);
        let mut joined = String::new();
        while let Some(event) = rx.recv().await {
            assert!(ergent_protocol::inventory::encode_message(&event).is_ok());
            let AgentEvent::Chat {
                event: ChatEvent::AssistantDelta { text },
                ..
            } = event
            else {
                panic!("unexpected event")
            };
            joined.push_str(&text);
        }
        assert_eq!(joined, text);
    }

    #[tokio::test]
    async fn codex_stream_routes_only_this_turn_and_round_trips_approval_and_interrupt() {
        let (client, native) = tokio::io::duplex(8192);
        let (client_read, client_write) = tokio::io::split(client);
        let (native_read, native_write) = tokio::io::split(native);
        let mut native = Rpc::new(native_read, native_write);
        let (events, mut messages) = mpsc::channel(16);
        let (control, controls) = mpsc::channel(4);
        let worker = tokio::spawn(async move {
            let mut client = Rpc::new(client_read, client_write);
            let out = Output {
                chat_id: "test".into(),
                events,
            };
            watch_turn(&mut client, "thread", true, false, false, &out, controls)
                .await
                .unwrap()
        });
        let run = async {
            native
                .write(json!({"id":3, "result":{"turn":{"id":"turn"}}}))
                .await
                .unwrap();
            native
                .write(json!({"method":"item/agentMessage/delta","params":{
                    "threadId":"other", "turnId":"turn","itemId":"m1","delta":"other reply"
                }}))
                .await
                .unwrap();
            native
                .write(json!({"method":"item/agentMessage/delta","params":{
                    "threadId":"thread", "turnId":"turn","itemId":"m1","delta":"收到了"
                }}))
                .await
                .unwrap();
            native.write(json!({"method":"item/completed","params":{
                "threadId":"thread", "turnId":"turn","item":{"id":"m1","type":"agentMessage","text":"收到了"}
            }})).await.unwrap();
            native
                .write(
                    json!({"id":8,"method":"item/commandExecution/requestApproval","params":{
                        "threadId":"thread","turnId":"turn","command":"cargo test","cwd":"/project"
                    }}),
                )
                .await
                .unwrap();

            let mut texts = Vec::new();
            let mut ready = false;
            let id = loop {
                match messages.recv().await.unwrap() {
                    AgentEvent::Chat {
                        event: ChatEvent::AssistantDelta { text },
                        ..
                    } => texts.push(text),
                    AgentEvent::Chat {
                        event: ChatEvent::Ready { thread_id },
                        ..
                    } => ready = thread_id == "thread",
                    AgentEvent::Chat {
                        event: ChatEvent::ApprovalRequested { request_id, .. },
                        ..
                    } => break request_id,
                    _ => panic!("unexpected event"),
                }
            };
            assert!(ready);
            assert_eq!(texts, vec!["收到了"]);
            control
                .send(ChatCommand::Approval {
                    request_id: "stale".into(),
                    allow: true,
                })
                .await
                .unwrap();
            control
                .send(ChatCommand::Approval {
                    request_id: id.clone(),
                    allow: false,
                })
                .await
                .unwrap();
            assert_eq!(
                native.read().await.unwrap(),
                json!({"id":8,"result":{"decision":"decline"}})
            );
            assert!(matches!(messages.recv().await.unwrap(), AgentEvent::Chat {
                event:ChatEvent::ApprovalResolved { request_id }, ..} if request_id == id));

            control.send(ChatCommand::Interrupt).await.unwrap();
            assert_eq!(
                native.read().await.unwrap(),
                json!({"id":4,"method":"turn/interrupt","params":{"threadId":"thread","turnId":"turn"}})
            );
            native.write(json!({"id":4,"result":{}})).await.unwrap();
            native.write(json!({"method":"turn/completed","params":{"threadId":"thread","turn":{"id":"turn","status":"interrupted"}}})).await.unwrap();
            assert!(matches!(worker.await.unwrap(), ChatEvent::Interrupted));
        };
        timeout(Duration::from_secs(3), run).await.unwrap();
    }

    #[tokio::test]
    async fn worker_waiting_for_input_blocks_idle_even_without_output() {
        let mut workers = ChatWorkers::default();
        let (reply, answer) = tokio::sync::oneshot::channel();
        workers.tasks.spawn(async move { answer.await.unwrap() });
        assert!(!workers.idle());
        reply.send(()).unwrap();
        timeout(Duration::from_secs(2), async {
            while !workers.idle() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    #[ignore = "requires a locally installed Codex CLI; creates an ephemeral empty thread"]
    async fn installed_codex_creates_draft_without_a_model_turn() {
        let cwd = std::env::temp_dir().to_string_lossy().into_owned();
        let (events, _messages) = mpsc::channel(4);
        let (_control, controls) = mpsc::channel(4);
        let out = Output {
            chat_id: "test-draft".into(),
            events,
        };
        let event = run(
            ChatCommand::Create {
                provider: ChatProvider::Codex,
                cwd,
                settings: Some(ChatSettings::default()),
            },
            &out,
            controls,
        )
        .await
        .unwrap();
        assert!(matches!(event, ChatEvent::Ready {thread_id} if thread_id.is_empty()));
    }
}
