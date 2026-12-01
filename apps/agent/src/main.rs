mod chat;
mod close_requests;
mod tls;
mod tool_events;
use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use ergent_protocol::{
    inventory::{chunks, encode_message, TRANSFER_TIMEOUT_SECS},
    AgentCommand, AgentEvent, Event, MAX_CHAT_COMMAND, MAX_MESSAGE, SUBPROTOCOL,
};
use ergent_terminal::TerminalManager;
use fs4::fs_std::FileExt;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    io::Write,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio_tungstenite::tungstenite::{
    client::IntoClientRequest, protocol::WebSocketConfig, Message,
};
use uuid::Uuid;

#[derive(Parser)]
#[command(
    about = "ErGent 原生客户端 / Native Agent",
    after_help = "注册 / Enroll: ergent-client enroll --server https://example.com\n运行 / Run: ergent-client run\n私有 CA / Private CA: add --ca-cert /path/ca.pem at enrollment; its path is saved.\n令牌隐藏输入，回车结束 / Token input is hidden; press Enter. Pipes keep bounded EOF input."
)]
struct Cli {
    #[arg(long, default_value = ".local/agent.json", global = true)]
    /// 配置路径，注册和运行保持一致 / Same config path for enroll and run.
    config: PathBuf,
    /// HTTPS/WSS 的 PEM CA；注册保存路径 / PEM CA for HTTPS/WSS; enroll saves path.
    /// run 临时覆盖；仍验证主机名/IP / Run override only; hostname/IP checks stay enabled.
    #[arg(long, value_name = "PATH", global = true)]
    ca_cert: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    /// 注册设备：隐藏令牌，回车结束 / Enroll: hidden token, Enter to submit.
    Enroll {
        #[arg(long)]
        /// Server 来源：HTTPS 或本机 HTTP / Server origin: HTTPS or loopback HTTP.
        server: String,
        #[arg(long, default_value = "My development machine")]
        /// 设备名称 / Device name.
        name: String,
    },
    /// 连接服务并运行 / Connect and run.
    Run {
        #[arg(long, hide = true)]
        update_control: Option<PathBuf>,
    },
    /// 检查运行环境 / Check runtime environment.
    Doctor,
    /// 启动 Codex 并接收完成通知 / Launch Codex with completion notifications.
    Codex {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// 安装 Codex hooks / Install Codex lifecycle hooks.
    SetupCodex,
    /// 从 stdin 读取工具事件 JSON / Read tool-event JSON from stdin.
    ToolEvent,
    #[command(hide = true)]
    CodexHook,
    #[command(hide = true)]
    CodexNotify { payload: String },
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Config {
    server: String,
    machine_id: String,
    secret: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ca_cert: Option<PathBuf>,
}
fn server_url(server: &str) -> Result<url::Url> {
    let u = url::Url::parse(server)?;
    anyhow::ensure!(
        u.origin().ascii_serialization() == server,
        "server 必须是没有路径的 origin"
    );
    anyhow::ensure!(
        u.scheme() == "https"
            || (u.scheme() == "http"
                && u.host_str()
                    .is_some_and(|h| h == "127.0.0.1" || h == "localhost" || h == "[::1]")),
        "公网 Agent 连接必须使用 HTTPS"
    );
    Ok(u)
}
#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let cli = Cli::parse();
    let service = matches!(cli.command, Command::Run { .. });
    if !matches!(
        cli.command,
        Command::Run {
            update_control: Some(_),
            ..
        }
    ) {
        if let Some(code) =
            ergent_updater::dispatch(ergent_updater::Role::Agent, &cli.config, service).await?
        {
            std::process::exit(code);
        }
    }
    match cli.command {
        Command::Codex { args } => {
            tool_events::launch_codex(args).await?;
        }
        Command::SetupCodex => {
            tool_events::setup_codex()?;
        }
        Command::ToolEvent => {
            tool_events::generic_report().await?;
        }
        Command::CodexHook => {
            tool_events::codex_hook(None).await;
        }
        Command::CodexNotify { payload } => {
            tool_events::codex_hook(Some(payload)).await;
        }
        Command::Enroll { server, name } => {
            server_url(&server)?;
            anyhow::ensure!(
                !cli.config.exists(),
                "配置文件已存在；请使用不同 --config 路径注册其他设备"
            );
            // Validate explicit trust before reading or transmitting the enrollment token.
            let tls = tls::AgentTls::new(cli.ca_cert.as_deref())?;
            let client = tls.http_client()?;
            let token = ergent_cli_input::read_enrollment_token()?;
            let response=client.post(format!("{server}/api/v1/agent/enroll")).json(&json!({"enrollmentToken":token,"name":name,"os":std::env::consts::OS,"arch":std::env::consts::ARCH})).send().await?;
            if !response.status().is_success() {
                bail!("注册失败：HTTP {}", response.status());
            }
            let value: Value = response.json().await?;
            let config = Config {
                server,
                machine_id: value["data"]["machineId"]
                    .as_str()
                    .context("missing machineId")?
                    .into(),
                secret: value["data"]["secret"]
                    .as_str()
                    .context("missing credential")?
                    .into(),
                ca_cert: tls.ca_cert().map(PathBuf::from),
            };
            if let Some(parent) = cli.config.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&cli.config)?;
            file.write_all(serde_json::to_string_pretty(&config)?.as_bytes())?;
            file.sync_all()?;
            println!(
                "已注册设备 {}，配置已保存至 {}",
                config.machine_id,
                cli.config.display()
            );
        }
        Command::Doctor => {
            let config: Config = serde_json::from_slice(&std::fs::read(&cli.config)?)?;
            server_url(&config.server)?;
            println!(
                "Agent {}\nOS: {} / {}\nServer: {}\nMachine: {}\nDefault cwd: {}",
                env!("CARGO_PKG_VERSION"),
                std::env::consts::OS,
                std::env::consts::ARCH,
                config.server,
                config.machine_id,
                std::env::current_dir()?.display()
            );
        }
        Command::Run { update_control } => {
            let config: Config =
                serde_json::from_slice(&std::fs::read(&cli.config).context("请先 enroll")?)?;
            server_url(&config.server)?;
            // Fail immediately for missing/invalid CA files rather than retrying forever.
            let tls = tls::AgentTls::new(cli.ca_cert.as_deref().or(config.ca_cert.as_deref()))?;
            let lock = std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(cli.config.with_extension("lock"))?;
            anyhow::ensure!(lock.try_lock_exclusive()?, "同一配置的 Agent 已在运行");
            let epoch = Uuid::new_v4().to_string();
            // One manager/epoch for the daemon lifetime, not for an individual network connection.
            let manager = Arc::new(TerminalManager::new(
                config.machine_id.clone(),
                epoch.clone(),
            ));
            let event_listener = tool_events::listen(manager.clone()).await?;
            let close_limit = close_requests::limit();
            let control = ergent_protocol::update::UpdateControl::new(update_control);
            let mut delay = 1;
            loop {
                manager.reset_connections();
                let connection = connect(&config, &tls, &epoch, &manager, &close_limit, &control);
                tokio::select! {
                    result = connection => match result {
                        Ok(()) => {
                            control.mark("idle")?;
                            break;
                        }
                        Err(error) if control.trial_starting() => return Err(error),
                        Err(error) => tracing::warn!(%error,"连接中断，终端继续运行"),
                    },
                    _=tokio::signal::ctrl_c()=>{tracing::info!("停止 Agent，关闭它创建的终端");break;}
                }
                let jitter = (Uuid::new_v4().as_u128() % 500) as u64;
                tokio::select! {_=tokio::time::sleep(Duration::from_millis(delay*1000+jitter))=>{},_=tokio::signal::ctrl_c()=>break}
                delay = (delay * 2).min(30);
            }
            event_listener.abort();
        }
    }
    Ok(())
}
async fn connect(
    config: &Config,
    tls: &tls::AgentTls,
    epoch: &str,
    manager: &Arc<TerminalManager>,
    close_limit: &Arc<tokio::sync::Semaphore>,
    control: &ergent_protocol::update::UpdateControl,
) -> Result<()> {
    let mut url = server_url(&config.server)?;
    url.set_scheme(if config.server.starts_with("https:") {
        "wss"
    } else {
        "ws"
    })
    .map_err(|_| anyhow::anyhow!("URL"))?;
    url.set_path("/api/v1/ws/agent");
    let mut request = url.as_str().into_client_request()?;
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {}", config.secret).parse()?,
    );
    request
        .headers_mut()
        .insert("sec-websocket-protocol", SUBPROTOCOL.parse()?);
    request
        .headers_mut()
        .insert(ergent_protocol::update::CAPABILITY, "1".parse()?);
    request.headers_mut().insert("x-ergent-chat", "1".parse()?);
    request
        .headers_mut()
        .insert("x-ergent-chat-controls", "1".parse()?);
    request
        .headers_mut()
        .insert("x-ergent-chat-inference", "1".parse()?);
    request
        .headers_mut()
        .insert("x-ergent-codex-library", "1".parse()?);
    request
        .headers_mut()
        .insert("x-ergent-chat-providers", "1".parse()?);
    request
        .headers_mut()
        .insert("x-ergent-chat-permissions", "1".parse()?);
    request
        .headers_mut()
        .insert("x-ergent-chat-cli", "1".parse()?);
    request
        .headers_mut()
        .insert("x-ergent-cli-actions", "1".parse()?);
    let ws_config = WebSocketConfig::default()
        .max_message_size(Some(MAX_CHAT_COMMAND))
        .max_frame_size(Some(MAX_CHAT_COMMAND));
    let (mut ws, response) = tokio::time::timeout(
        Duration::from_secs(15),
        tokio_tungstenite::connect_async_tls_with_config(
            request,
            Some(ws_config),
            false,
            Some(tls.websocket_connector()),
        ),
    )
    .await??;
    anyhow::ensure!(
        response
            .headers()
            .get("sec-websocket-protocol")
            .and_then(|v| v.to_str().ok())
            == Some(SUBPROTOCOL),
        "协议不匹配"
    );
    let compatible = response
        .headers()
        .get(ergent_protocol::update::CAPABILITY)
        .is_some_and(|v| v == "1");
    anyhow::ensure!(
        compatible || !control.trial_starting(),
        "Server 未确认空闲升级协议，候选 Agent 暂停接入"
    );
    let mut awaiting_update = false;
    let mut welcomed = false;
    let mut events = manager.events();
    let hello = AgentEvent::Hello {
        epoch: epoch.into(),
        default_cwd: std::env::current_dir()?.to_string_lossy().into(),
        sessions: manager.list(),
    };
    let mut transfer_id = 0;
    send_event(&mut ws, &hello, &mut transfer_id).await?;
    let mut close_requests = tokio::task::JoinSet::new();
    let mut chat_workers = chat::ChatWorkers::default();
    let (chat_tx, mut chat_events) = tokio::sync::mpsc::channel(128);
    let mut last = Instant::now();
    let mut tick = tokio::time::interval(Duration::from_secs(10));
    loop {
        tokio::select! {
            reply=close_requests.join_next(), if !close_requests.is_empty()=>{
                let reply=reply.context("关闭任务队列为空")??;
                send_event(&mut ws,&reply,&mut transfer_id).await?;
            }
            Some(event)=chat_events.recv()=>{send_event(&mut ws,&event,&mut transfer_id).await?;}
            event=events.recv()=>{
                // Lag means the stream has a gap. Reconnect and require a fresh snapshot instead of corrupting the screen.
                let event=event.context("输出队列落后，重新同步")?;
                send_event(&mut ws, &event, &mut transfer_id).await?;
            }
            _=tick.tick()=>{
                if compatible && welcomed && !awaiting_update && control.requested()
                    && idle_for_update(manager, &mut chat_workers, &close_requests, &chat_events, &events) {
                    send_event(&mut ws, &AgentEvent::RequestIdleUpdate, &mut transfer_id).await?;
                    awaiting_update = true;
                }
                manager.expire_leases();if last.elapsed()>Duration::from_secs(45){bail!("服务端心跳超时");}
                tokio::time::timeout(Duration::from_secs(10),ws.send(Message::Ping(vec![].into()))).await??;
            }
            message=ws.next()=>{
                let Some(message)=message else{bail!("连接关闭")};last=Instant::now();
                match message?{
                    Message::Text(data)=>{
                        let command:AgentCommand=serde_json::from_str(&data)?;
                        anyhow::ensure!(data.len() <= MAX_MESSAGE || matches!(&command, AgentCommand::Chat { command: ergent_protocol::ChatCommand::Turn {..} | ergent_protocol::ChatCommand::Steer {..}, .. }), "控制消息超过大小限制");
                        let reply=match command{
                            AgentCommand::Chat{chat_id, command:ergent_protocol::ChatCommand::OpenCli{provider,cwd,thread_id,draft,session_id}}=>{
                                let terminal=manager.clone();
                                let result=tokio::task::spawn_blocking(move||terminal.open_cli(&session_id,provider,&cwd,&thread_id,&draft)).await?;
                                let event=match result {
                                    Ok(session)=>{
                                        send_event(&mut ws,&AgentEvent::Session{session:session.clone()},&mut transfer_id).await?;
                                        ergent_protocol::ChatEvent::CliData{data:ergent_protocol::CliData::Terminal(session)}
                                    }
                                    Err(err)=>ergent_protocol::ChatEvent::Failed{message:err.to_string()}
                                };
                                Some(AgentEvent::Chat{chat_id,event})
                            }
                            AgentCommand::Chat{chat_id,command}=>chat_workers.dispatch(chat_id, command, chat_tx.clone()),
                            AgentCommand::ProbeIdle { nonce } => Some(AgentEvent::IdleStatus {
                                nonce,
                                idle: idle_for_update(manager, &mut chat_workers, &close_requests, &chat_events, &events),
                            }),
                            AgentCommand::IdleUpdateDecision{granted} => {
                                if !awaiting_update { continue; }
                                awaiting_update = false;
                                if granted && control.requested() && idle_for_update(manager, &mut chat_workers, &close_requests, &chat_events, &events) {
                                    return Ok(());
                                }
                                granted.then_some(AgentEvent::IdleUpdateDeferred)
                            }
                            AgentCommand::Welcome => {
                                control.mark("ready")?;
                                welcomed = true;
                                tracing::info!("Agent 已连接，机器 {}", config.machine_id);
                                compatible.then_some(AgentEvent::ReadyForWork)
                            }
                            AgentCommand::Create{operation_id,session_id,config}=>{
                                let m=manager.clone();let result=tokio::task::spawn_blocking(move||m.create(&session_id,config)).await?;
                                Some(match result{Ok(session)=>AgentEvent::Operation{operation_id,session:Some(session),error:None},Err(e)=>AgentEvent::Operation{operation_id,session:None,error:Some(e.to_string())}})
                            }
                            AgentCommand::Close{operation_id,session_id}=>{
                                let m=manager.clone();
                                close_requests::queue(&mut close_requests,operation_id,close_limit,move||m.close(&session_id))
                            }
                            AgentCommand::Browser{viewer_id,command}=>{
                                let m=manager.clone();let v=viewer_id.clone();
                                let result=tokio::task::spawn_blocking(move||m.handle(&v,command)).await?;
                                result.err().map(|e|AgentEvent::Viewer{viewer_id,event:Event::error("TERMINAL_ERROR",e.to_string())})
                            }
                            AgentCommand::ViewerGone{viewer_id}=>{manager.disconnect(&viewer_id);None}
                        };
                        if let Some(reply)=reply{send_event(&mut ws, &reply, &mut transfer_id).await?;}
                    }
                    Message::Close(_)=>bail!("服务器关闭连接"),
                    Message::Binary(_)=>bail!("preview 不接受二进制控制帧"),
                    _=>{}
                }
            }
        }
    }
}

fn idle_for_update<T: 'static>(
    manager: &TerminalManager,
    workers: &mut chat::ChatWorkers,
    closing: &tokio::task::JoinSet<T>,
    chat_events: &tokio::sync::mpsc::Receiver<AgentEvent>,
    events: &tokio::sync::broadcast::Receiver<AgentEvent>,
) -> bool {
    workers.idle()
        && closing.is_empty()
        && chat_events.is_empty()
        && manager.list().iter().all(|s| s.lifecycle == "exited")
        && events.is_empty()
}

/// Serialize one whole inventory transfer before sending other events on this connection.
async fn send_event<S>(ws: &mut S, event: &AgentEvent, transfer_id: &mut u64) -> Result<()>
where
    S: futures_util::Sink<Message> + Unpin,
    S::Error: std::error::Error + Send + Sync + 'static,
{
    let send = async {
        if matches!(
            event,
            AgentEvent::Hello { .. } | AgentEvent::Inventory { .. }
        ) {
            *transfer_id = transfer_id
                .checked_add(1)
                .context("inventory sequence exhausted")?;
            for chunk in chunks(event, *transfer_id).map_err(anyhow::Error::msg)? {
                let text = encode_message(&AgentEvent::InventoryChunk(chunk))
                    .map_err(anyhow::Error::msg)?;
                tokio::time::timeout(Duration::from_secs(10), ws.send(Message::Text(text.into())))
                    .await??;
            }
        } else {
            let text = encode_message(event).map_err(anyhow::Error::msg)?;
            tokio::time::timeout(Duration::from_secs(10), ws.send(Message::Text(text.into())))
                .await??;
        }
        Ok(())
    };
    tokio::time::timeout(Duration::from_secs(TRANSFER_TIMEOUT_SECS), send).await?
}

#[cfg(test)]
mod config_tests {
    use super::*;

    #[test]
    fn existing_config_without_ca_remains_compatible() {
        let config: Config = serde_json::from_str(
            r#"{"server":"https://example.com","machineId":"id","secret":"test"}"#,
        )
        .unwrap();
        assert!(config.ca_cert.is_none());
        assert!(serde_json::to_value(config)
            .unwrap()
            .get("caCert")
            .is_none());
    }

    #[test]
    fn ca_cert_option_is_global_and_overrides_saved_path() {
        for args in [
            vec!["ergent-client", "--ca-cert", "new.pem", "run"],
            vec!["ergent-client", "run", "--ca-cert", "new.pem"],
            vec![
                "ergent-client",
                "enroll",
                "--server",
                "https://example.com",
                "--ca-cert",
                "new.pem",
            ],
        ] {
            let cli = Cli::try_parse_from(args).unwrap();
            assert_eq!(
                cli.ca_cert.as_deref(),
                Some(std::path::Path::new("new.pem"))
            );
        }
        let config: Config = serde_json::from_str(
            r#"{"server":"https://example.com","machineId":"id","secret":"test","caCert":"saved.pem"}"#,
        ).unwrap();
        let cli = Cli::try_parse_from(["ergent-client", "run", "--ca-cert", "new.pem"]).unwrap();
        assert_eq!(
            cli.ca_cert.as_deref().or(config.ca_cert.as_deref()),
            Some(std::path::Path::new("new.pem"))
        );
        assert_eq!(
            config.ca_cert.as_deref(),
            Some(std::path::Path::new("saved.pem"))
        );
    }
}
