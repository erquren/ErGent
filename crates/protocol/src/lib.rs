//! Shared preview protocol. It is deliberately distinct from the planned v1 wire contract.
mod chat_input;
pub mod inventory;
pub mod update;
pub use chat_input::{decode_chat_attachments, decode_chat_input, validate_chat_input};
use inventory::InventoryChunk;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub const SUBPROTOCOL: &str = "ergent.preview.v3";
pub const MAX_MESSAGE: usize = 64 * 1024;
/// Only server-to-agent turn and steer commands carry inline attachments. Terminal messages
/// and all agent-to-server events keep the ordinary preview transport limit.
pub const MAX_CHAT_COMMAND: usize = 29 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, TS, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub id: String,
    pub machine_id: String,
    pub agent_epoch: String,
    pub title: String,
    #[serde(default)]
    pub terminal_theme: Option<String>,
    pub cwd: String,
    pub shell: String,
    // running, terminating (close accepted), exited (child wait completed), or lost.
    pub lifecycle: String,
    pub cols: u16,
    pub rows: u16,
    pub exit_code: Option<u32>,
    // Durable indication that the reader could not finish draining at process exit.
    #[serde(default)]
    pub output_truncated: bool,
    #[serde(default)]
    pub tool_status: Option<Box<ToolStatus>>,
}

/// Provider-neutral state carried with terminal metadata, not inferred from terminal text.
#[derive(Clone, Debug, Serialize, Deserialize, TS, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ToolState {
    Idle,
    Running,
    WaitingForApproval,
    Completed,
    Interrupted,
    Failed,
    Stopped,
}
#[derive(Clone, Debug, Serialize, Deserialize, TS, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ToolStatus {
    pub provider: String,
    pub run_id: String,
    pub turn_id: Option<String>,
    pub state: ToolState,
    pub event_id: String,
    #[ts(type = "number")]
    pub occurred_at: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize, TS, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ToolEventKind {
    SessionStarted,
    TurnStarted,
    Activity,
    ApprovalRequested,
    TurnCompleted,
    TurnInterrupted,
    SessionStopped,
    SessionFailed,
}
#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ToolEvent {
    pub version: u8,
    pub event_id: String,
    pub provider: String,
    pub run_id: String,
    pub turn_id: Option<String>,
    pub kind: ToolEventKind,
    #[ts(type = "number")]
    pub occurred_at: u64,
}
impl ToolEvent {
    pub fn validate(&self) -> Result<(), &'static str> {
        if (!matches!(
            self.kind,
            ToolEventKind::SessionStarted
                | ToolEventKind::SessionStopped
                | ToolEventKind::SessionFailed
        ) && self.turn_id.is_none())
            || self.version != 1
            || self.provider.is_empty()
            || self.provider.len() > 32
            || !self
                .provider
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            || self.event_id.is_empty()
            || self.event_id.len() > 128
            || self.run_id.is_empty()
            || self.run_id.len() > 128
            || self
                .turn_id
                .as_ref()
                .is_some_and(|s| s.is_empty() || s.len() > 128)
            || self.occurred_at > 9_007_199_254_740_991
        {
            return Err("invalid tool event");
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MachineInfo {
    pub id: String,
    pub name: String,
    pub os: String,
    pub arch: String,
    pub online: bool,
    pub revoked: bool,
    pub default_cwd: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, TS, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateTerminal {
    pub title: String,
    pub cwd: String,
    pub cols: u16,
    pub rows: u16,
}
/// Display names use Unicode scalar values (not UTF-8 bytes or grapheme clusters).
/// Reject controls before trimming so a trailing newline cannot be normalized away.
pub fn normalize_name(value: &str) -> Result<&str, &'static str> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 120 || value.chars().any(char::is_control) {
        return Err("名称须为 1–120 个字符，且不能包含控制字符");
    }
    Ok(trimmed)
}

impl CreateTerminal {
    pub fn validate(&self) -> Result<(), &'static str> {
        normalize_name(&self.title).map_err(|_| "终端名称须为 1–120 个字符，且不能包含控制字符")?;
        if self.cwd.is_empty() || self.cwd.len() > 4096 || self.cwd.contains('\0') {
            return Err("无效工作目录");
        }
        validate_size(self.cols, self.rows)
    }
}
pub fn validate_size(cols: u16, rows: u16) -> Result<(), &'static str> {
    if !(20..=500).contains(&cols) || !(5..=200).contains(&rows) {
        Err("终端尺寸超出范围")
    } else {
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(tag = "type", content = "payload")]
#[serde(deny_unknown_fields)]
pub enum BrowserCommand {
    #[serde(rename = "terminal.attach")]
    Attach {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "requestId")]
        request_id: String,
        epoch: Option<String>,
        seq: Option<String>,
        revision: Option<String>,
        cols: Option<u16>,
        rows: Option<u16>,
    },
    /// One response per pull; the next pull acknowledges that xterm applied it.
    #[serde(rename = "terminal.pull")]
    Pull {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "streamId")]
        stream_id: String,
        seq: String,
    },
    #[serde(rename = "terminal.detach")]
    Detach {
        #[serde(rename = "sessionId")]
        session_id: String,
    },
    #[serde(rename = "terminal.lease.claim")]
    Claim {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "streamId")]
        stream_id: String,
        force: bool,
    },
    #[serde(rename = "terminal.lease.renew")]
    Renew {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "leaseId")]
        lease_id: String,
    },
    #[serde(rename = "terminal.input")]
    Input {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "leaseId")]
        lease_id: String,
        #[serde(rename = "inputId")]
        input_id: String,
        #[serde(rename = "dataBase64")]
        data_base64: String,
    },
    #[serde(rename = "terminal.resize")]
    Resize {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "leaseId")]
        lease_id: String,
        cols: u16,
        rows: u16,
    },
}
impl BrowserCommand {
    pub fn session_id(&self) -> &str {
        match self {
            Self::Attach { session_id, .. }
            | Self::Pull { session_id, .. }
            | Self::Detach { session_id }
            | Self::Claim { session_id, .. }
            | Self::Renew { session_id, .. }
            | Self::Input { session_id, .. }
            | Self::Resize { session_id, .. } => session_id,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(tag = "type", content = "payload")]
pub enum Event {
    #[serde(rename = "inventory.chunk")]
    InventoryChunk(InventoryChunk),
    #[serde(rename = "inventory.sync")]
    Inventory {
        machines: Vec<MachineInfo>,
        sessions: Vec<SessionInfo>,
    },
    #[serde(rename = "terminal.sync")]
    Sync {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "requestId")]
        request_id: String,
        #[serde(rename = "streamId")]
        stream_id: String,
        epoch: String,
        seq: String,
        head: String,
        revision: String,
        cols: u16,
        rows: u16,
        reset: bool,
    },
    #[serde(rename = "terminal.snapshot")]
    Snapshot {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "streamId")]
        stream_id: String,
        epoch: String,
        seq: String,
        index: u32,
        first: bool,
        last: bool,
        #[serde(rename = "dataBase64")]
        data_base64: String,
    },
    #[serde(rename = "terminal.output")]
    Output {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "streamId")]
        stream_id: String,
        epoch: String,
        from: String,
        seq: String,
        #[serde(rename = "dataBase64")]
        data_base64: String,
    },
    #[serde(rename = "terminal.resync")]
    Resync {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "streamId")]
        stream_id: String,
        reason: String,
    },
    #[serde(rename = "terminal.ended")]
    Ended {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "streamId")]
        stream_id: String,
        epoch: String,
        seq: String,
        complete: bool,
        available: bool,
        truncated: bool,
    },
    #[serde(rename = "terminal.unavailable")]
    Unavailable {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "requestId")]
        request_id: String,
    },
    #[serde(rename = "terminal.input.rejected")]
    InputRejected {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "inputId")]
        input_id: String,
        message: String,
    },
    #[serde(rename = "terminal.lease.changed")]
    Lease {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "streamId")]
        stream_id: String,
        #[serde(rename = "leaseId")]
        lease_id: Option<String>,
        writable: bool,
    },
    #[serde(rename = "terminal.input.ack")]
    InputAck {
        #[serde(rename = "inputId")]
        input_id: String,
    },
    #[serde(rename = "session.updated")]
    Session { session: SessionInfo },
    #[serde(rename = "error")]
    Error { code: String, message: String },
}
impl Event {
    pub fn error(code: &str, message: impl Into<String>) -> Self {
        Self::Error {
            code: code.into(),
            message: message.into(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatProvider {
    #[default]
    Codex,
    Ercode,
    Antigravity,
    Claude,
}

pub fn valid_cli_draft(text: &str) -> bool {
    text.starts_with('/')
        && text.len() <= 256
        && text[1..]
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ':' | '.'))
}

impl ChatProvider {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Ercode => "ercode",
            Self::Antigravity => "antigravity",
            Self::Claude => "claude",
        }
    }

    pub fn is_codex(&self) -> bool {
        *self == Self::Codex
    }

    pub fn uses_app_server(self) -> bool {
        matches!(self, Self::Codex | Self::Ercode)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PermissionMode {
    #[default]
    Default,
    OnRequest,
    AlwaysAllow,
    FullAccess,
}

impl PermissionMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::OnRequest => "onRequest",
            Self::AlwaysAllow => "alwaysAllow",
            Self::FullAccess => "fullAccess",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatServiceTier {
    Default,
    Fast,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChatSettings {
    pub model: Option<String>,
    #[serde(default)]
    pub permission_mode: PermissionMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_tier: Option<ChatServiceTier>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChatFile {
    pub name: String,
    pub mime: String,
    /// Base64 of the original bytes, without a data URL prefix.
    pub data: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatModel {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub supported_reasoning_efforts: Vec<String>,
    #[serde(default)]
    pub default_reasoning_effort: Option<String>,
    #[serde(default)]
    pub supports_fast: bool,
    #[serde(default)]
    pub is_default: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatModelDefaults {
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
    pub service_tier: Option<String>,
    pub sandbox: Option<String>,
    pub approval_policy: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatOption {
    pub label: String,
    pub description: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChatPermissionOption {
    pub id: String,
    pub label: String,
    pub description: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatQuestion {
    pub id: String,
    pub header: String,
    pub question: String,
    pub is_other: bool,
    pub is_secret: bool,
    pub options: Vec<ChatOption>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum CodexQuery {
    Projects {
        cursor: Option<String>,
    },
    Threads {
        project: Option<String>,
        cursor: Option<String>,
    },
    Thread {
        id: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CodexEntry {
    pub id: String,
    pub title: String,
    pub cwd: String,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CodexTurnAction {
    Review,
    Compact,
    Init,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CliQuery {
    Commands,
    Picker,
    Mcp,
    Usage,
    Skills,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliCommand {
    pub name: String,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub argument_hint: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliMcpServer {
    pub name: String,
    pub runtime_status: Option<String>,
    pub auth_status: Option<String>,
    pub tool_count: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliLimitWindow {
    pub used_percent: f64,
    pub window_duration_mins: Option<i64>,
    pub resets_at: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliRateLimit {
    pub limit_name: Option<String>,
    pub primary: Option<CliLimitWindow>,
    pub secondary: Option<CliLimitWindow>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CliData {
    FeedbackSent,
    Terminal(SessionInfo),
    Commands(Vec<CliCommand>),
    Skills(Vec<CliCommand>),
    Mcp(Vec<CliMcpServer>),
    Usage(Vec<CliRateLimit>),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload")]
pub enum ChatCommand {
    OpenCli {
        provider: ChatProvider,
        cwd: String,
        thread_id: String,
        draft: String,
        session_id: String,
    },
    Fork {
        provider: ChatProvider,
        source: String,
        cwd: String,
        new_cwd: Option<String>,
    },
    Feedback {
        provider: ChatProvider,
        cwd: String,
        thread_id: Option<String>,
        reason: String,
    },
    ReadCli {
        provider: ChatProvider,
        cwd: String,
        thread_id: String,
        query: CliQuery,
    },
    ListPermissions {
        provider: ChatProvider,
        cwd: String,
    },
    BrowseCodex {
        #[serde(default, skip_serializing_if = "ChatProvider::is_codex")]
        provider: ChatProvider,
        query: CodexQuery,
    },
    SyncCodex {
        #[serde(default, skip_serializing_if = "ChatProvider::is_codex")]
        provider: ChatProvider,
        thread_id: String,
        checkpoint: String,
    },
    Create {
        #[serde(default, skip_serializing_if = "ChatProvider::is_codex")]
        provider: ChatProvider,
        cwd: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        settings: Option<ChatSettings>,
    },
    Turn {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<CodexTurnAction>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        report_usage: bool,
        #[serde(default, skip_serializing_if = "ChatProvider::is_codex")]
        provider: ChatProvider,
        cwd: String,
        thread_id: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        native: bool,
        text: String,
        images: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        files: Vec<ChatFile>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        settings: Option<ChatSettings>,
    },
    ListModels {
        #[serde(default, skip_serializing_if = "ChatProvider::is_codex")]
        provider: ChatProvider,
        cwd: String,
    },
    Steer {
        request_id: String,
        turn_id: String,
        text: String,
        images: Vec<String>,
        files: Vec<ChatFile>,
    },
    Answer {
        request_id: String,
        answers: std::collections::BTreeMap<String, Vec<String>>,
    },
    Interrupt,
    Approval {
        request_id: String,
        allow: bool,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload")]
pub enum ChatEvent {
    ContextUsage {
        tokens: i64,
        window: Option<i64>,
    },
    CliData {
        data: CliData,
    },
    Permissions {
        current_mode: Option<String>,
        modes: Vec<ChatPermissionOption>,
        details: Option<String>,
    },
    CodexPage {
        entries: Vec<CodexEntry>,
        cursor: Option<String>,
    },
    CodexMessage {
        turn: String,
        item: String,
        part: usize,
        assistant: bool,
        text: String,
    },
    CodexCheckpoint {
        turn: String,
    },
    Models {
        models: Vec<ChatModel>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        defaults: Option<ChatModelDefaults>,
    },
    TurnStarted {
        turn_id: String,
    },
    SteerResult {
        request_id: String,
        error: Option<String>,
    },
    QuestionRequested {
        request_id: String,
        questions: Vec<ChatQuestion>,
    },
    QuestionResolved {
        request_id: String,
    },
    Ready {
        thread_id: String,
    },
    AssistantDelta {
        text: String,
    },
    Activity {
        text: String,
    },
    ApprovalRequested {
        request_id: String,
        text: String,
    },
    ApprovalResolved {
        request_id: String,
    },
    Completed,
    Interrupted,
    Failed {
        message: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload")]
pub enum AgentCommand {
    Welcome,
    ProbeIdle {
        nonce: String,
    },
    IdleUpdateDecision {
        granted: bool,
    },
    Chat {
        chat_id: String,
        command: ChatCommand,
    },
    Create {
        operation_id: String,
        session_id: String,
        config: CreateTerminal,
    },
    /// Requests termination; the Operation response confirms acceptance, not exit.
    Close {
        operation_id: String,
        session_id: String,
    },
    Browser {
        viewer_id: String,
        command: BrowserCommand,
    },
    ViewerGone {
        viewer_id: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload")]
pub enum AgentEvent {
    ReadyForWork,
    RequestIdleUpdate,
    IdleUpdateDeferred,
    IdleStatus {
        nonce: String,
        idle: bool,
    },
    InventoryChunk(InventoryChunk),
    Chat {
        chat_id: String,
        event: ChatEvent,
    },
    Hello {
        epoch: String,
        default_cwd: String,
        sessions: Vec<SessionInfo>,
    },
    Inventory {
        sessions: Vec<SessionInfo>,
    },
    Operation {
        operation_id: String,
        session: Option<SessionInfo>,
        error: Option<String>,
    },
    Viewer {
        viewer_id: String,
        event: Event,
    },
    Session {
        session: SessionInfo,
    },
}

/// Planned v1 binary codec, separate from the JSON preview transport.
pub mod frame {
    pub const HEADER: usize = 20;
    #[derive(Debug, PartialEq)]
    pub struct Frame<'a> {
        pub kind: u8,
        pub stream_id: u32,
        pub seq: u64,
        pub payload: &'a [u8],
    }
    pub fn decode(data: &[u8]) -> Result<Frame<'_>, &'static str> {
        if data.len() < HEADER || data.len() > super::MAX_MESSAGE {
            return Err("frame size");
        }
        if data[0] != 1 || !matches!(data[1], 1 | 2) || data[2..4] != [0, 0] {
            return Err("frame header");
        }
        let len = u32::from_be_bytes(data[16..20].try_into().unwrap()) as usize;
        if len != data.len() - HEADER {
            return Err("payload length");
        }
        Ok(Frame {
            kind: data[1],
            stream_id: u32::from_be_bytes(data[4..8].try_into().unwrap()),
            seq: u64::from_be_bytes(data[8..16].try_into().unwrap()),
            payload: &data[20..],
        })
    }
    pub fn encode(frame: Frame<'_>) -> Result<Vec<u8>, &'static str> {
        if !matches!(frame.kind, 1 | 2) || frame.payload.len() > super::MAX_MESSAGE - HEADER {
            return Err("invalid frame");
        }
        let mut out = vec![1, frame.kind, 0, 0];
        out.extend(frame.stream_id.to_be_bytes());
        out.extend(frame.seq.to_be_bytes());
        out.extend((frame.payload.len() as u32).to_be_bytes());
        out.extend(frame.payload);
        Ok(out)
    }
}

pub fn typescript() -> String {
    format!("// Generated by cargo run -p ergent-protocol --example export. Do not edit.\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n",
        InventoryChunk::decl(), ToolState::decl(), ToolStatus::decl(), ToolEventKind::decl(), ToolEvent::decl(), SessionInfo::decl(), MachineInfo::decl(), CreateTerminal::decl(), BrowserCommand::decl(), Event::decl())
        .replace("type ", "export type ")
}

#[cfg(test)]
mod tests {
    use super::frame::*;
    #[test]
    fn display_names_match_shared_unicode_fixtures() {
        let cases: Vec<serde_json::Value> =
            serde_json::from_str(include_str!("../../../tests/fixtures/names.json")).unwrap();
        for case in cases {
            let value = case["value"].as_str().unwrap();
            let expected = case["expected"].as_str();
            assert_eq!(
                super::normalize_name(value).ok(),
                expected,
                "{}",
                case["label"]
            );
            let config = super::CreateTerminal {
                title: value.into(),
                cwd: "/tmp".into(),
                cols: 80,
                rows: 24,
            };
            assert_eq!(
                config.validate().is_ok(),
                expected.is_some(),
                "{}",
                case["label"]
            );
        }
    }

    #[test]
    fn frames_preserve_bytes_and_large_sequences() {
        let raw = [0, 0xff, 0xe4, 0xb8];
        let frame = Frame {
            kind: 1,
            stream_id: 42,
            seq: u64::MAX,
            payload: &raw,
        };
        let encoded = encode(frame).unwrap();
        assert_eq!(decode(&encoded).unwrap().seq, u64::MAX);
        assert_eq!(decode(&encoded).unwrap().payload, raw);
        for end in 0..encoded.len() {
            assert!(decode(&encoded[..end]).is_err());
        }
        let mut bad = encoded;
        bad[2] = 1;
        assert!(decode(&bad).is_err());
    }
}
