use super::*;
use ergent_protocol::{CodexEntry, CodexQuery};

type Codex = Rpc<ChildStdout, ChildStdin>;

fn data(page: &Value) -> Result<&Vec<Value>> {
    page["data"].as_array().context("Codex 返回了无效列表")
}

fn next(page: &Value) -> Option<String> {
    page["nextCursor"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn thread_query() -> Value {
    json!({"currentAccountOnly":true,"modelProviders":[],"sourceKinds":["cli","vscode","appServer","exec"],"sortKey":"updated_at","limit":8})
}

fn entry(row: &Value, project: bool) -> Result<CodexEntry> {
    let id = row["id"].as_str().context("Codex 列表缺少 ID")?;
    let cwd = if project {
        &row["roots"][0]["path"]
    } else {
        &row["cwd"]
    };
    let cwd = cwd.as_str().unwrap_or("");
    ensure!(
        cwd.len() <= 4096 && id.len() <= 256,
        "Codex 项目路径或 ID 过长"
    );
    let name = row["name"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| row["preview"].as_str())
        .unwrap_or(id);
    let title: String = name
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .take(120)
        .collect();
    Ok(CodexEntry {
        id: id.into(),
        title: if title.is_empty() { id.into() } else { title },
        cwd: cwd.into(),
    })
}

async fn visible_thread<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    codex: &mut Rpc<R, W>,
    id: &str,
) -> Result<CodexEntry> {
    Uuid::parse_str(id).context("无效 thread ID")?;
    let mut params = thread_query();
    params["includedThreadIds"] = json!([id]);
    // ErCode 0.169 ignores includedThreadIds. Keep the same account filters
    // while paging until the requested thread is found.
    params["limit"] = json!(100);
    let mut visited = HashSet::new();
    loop {
        let page = codex.setup_call(2, "thread/list", params.clone()).await?;
        if let Some(row) = data(&page)?.iter().find(|t| t["id"] == id) {
            return entry(row, false);
        }
        let cursor = next(&page).context("当前账号中找不到此会话")?;
        ensure!(visited.insert(cursor.clone()), "会话列表分页未推进");
        params["cursor"] = json!(cursor);
    }
}

pub(super) async fn check_resume(codex: &mut Codex, id: &str) -> Result<()> {
    visible_thread(codex, id).await?;
    let page = codex
        .setup_call(
            3,
            "thread/turns/list",
            json!({"threadId":id,"limit":1,"itemsView":"notLoaded","sortDirection":"desc"}),
        )
        .await?;
    ensure!(
        !data(&page)?
            .first()
            .is_some_and(|turn| turn["status"] == "inProgress"),
        "此会话仍在 Codex 中执行，请等待本轮结束"
    );
    Ok(())
}

async fn threads(
    codex: &mut Codex,
    project: Option<String>,
    cursor: Option<String>,
) -> Result<(Vec<CodexEntry>, Option<String>)> {
    let mut params = thread_query();
    let mut directories = false;
    let mut token = cursor.as_deref();
    if let Some(id) = &project {
        // Desktop threads predating explicit project assignment only carry a cwd.
        directories = token.is_some_and(|s| s.starts_with("cwd/"));
        if directories {
            token = token
                .and_then(|s| s.strip_prefix("cwd/"))
                .filter(|s| !s.is_empty());
            let result = codex
                .setup_call(2, "project/read", json!({"projectId":id}))
                .await?;
            let roots: Vec<_> = result["project"]["roots"]
                .as_array()
                .context("无效的项目目录")?
                .iter()
                .filter_map(|r| r["path"].as_str())
                .collect();
            if roots.is_empty() {
                return Ok((vec![], None));
            }
            params["cwd"] = json!(roots);
            params["projectId"] = Value::Null;
        } else {
            params["projectId"] = json!(id);
        }
    }
    params["cursor"] = json!(token);
    let page = codex.setup_call(3, "thread/list", params).await?;
    let items = data(&page)?
        .iter()
        .map(|v| entry(v, false))
        .collect::<Result<Vec<_>>>()?;
    let cursor = match (project.is_some(), directories, next(&page)) {
        (true, true, cursor) => cursor.map(|s| format!("cwd/{s}")),
        (true, false, None) => Some("cwd/".to_owned()),
        (_, _, cursor) => cursor,
    };
    Ok((items, cursor))
}

async fn browse(codex: &mut Codex, query: CodexQuery) -> Result<ChatEvent> {
    let (entries, cursor) = match query {
        CodexQuery::Projects { cursor } => {
            let page = codex
                .setup_call(2, "project/list", json!({"limit":8,"cursor":cursor}))
                .await?;
            (
                data(&page)?
                    .iter()
                    .map(|v| entry(v, true))
                    .collect::<Result<Vec<_>>>()?,
                next(&page),
            )
        }
        CodexQuery::Threads { project, cursor } => {
            let (entries, cursor) = threads(codex, project.clone(), cursor).await?;
            if entries.is_empty() && cursor.as_deref() == Some("cwd/") {
                threads(codex, project, cursor).await?
            } else {
                (entries, cursor)
            }
        }
        CodexQuery::Thread { id } => (vec![visible_thread(codex, &id).await?], None),
    };
    let event = ChatEvent::CodexPage { entries, cursor };
    ensure!(
        serde_json::to_vec(&event)?.len() + 256 < ergent_protocol::MAX_MESSAGE,
        "Codex 列表超过消息长度限制"
    );
    Ok(event)
}

fn message(item: &Value) -> Option<(bool, String)> {
    match item["type"].as_str()? {
        "agentMessage" => Some((true, item["text"].as_str()?.to_owned())),
        "userMessage" => {
            let parts: Vec<_> = item["content"]
                .as_array()?
                .iter()
                .filter_map(|p| match p["type"].as_str()? {
                    "text" => p["text"].as_str(),
                    "image" | "localImage" => Some("[图片]"),
                    "mention" | "skill" => p["name"].as_str(),
                    _ => None,
                })
                .collect();
            Some((false, parts.join("\n")))
        }
        _ => None,
    }
}

async fn read_turn(codex: &mut Codex, thread: &str, turn: &str, out: &Output) -> Result<()> {
    let mut cursor = None::<String>;
    loop {
        let page = codex.setup_call(5,"thread/items/list",json!({"threadId":thread,"turnId":turn,"cursor":cursor,
            "sortDirection":"asc","limit":8,"deferOutput":{"commandExecution":true,"mcpToolCall":true}})).await?;
        for row in data(&page)? {
            let item = &row["item"];
            if let Some((assistant, text)) = message(item) {
                let id = item["id"].as_str().context("Codex 历史消息缺少 ID")?;
                let mut remaining = text.as_str();
                let mut part = 0;
                while !remaining.is_empty() {
                    let end = remaining.floor_char_boundary(DELTA_BYTES.min(remaining.len()));
                    out.send(ChatEvent::CodexMessage {
                        turn: turn.into(),
                        item: id.into(),
                        part,
                        assistant,
                        text: remaining[..end].into(),
                    })
                    .await?;
                    remaining = &remaining[end..];
                    part += 1;
                }
            }
        }
        let Some(token) = next(&page) else {
            return Ok(());
        };
        ensure!(cursor.as_ref() != Some(&token), "Codex 历史分页未推进");
        cursor = Some(token);
    }
}

async fn sync(
    codex: &mut Codex,
    thread: String,
    checkpoint: &str,
    out: &Output,
) -> Result<ChatEvent> {
    visible_thread(codex, &thread).await?;
    let mut turns = Vec::new();
    let mut cursor = None::<String>;
    'pages: loop {
        let page = codex
            .setup_call(
                4,
                "thread/turns/list",
                json!({"threadId":thread,"limit":64,
            "cursor":cursor,"sortDirection":"desc","itemsView":"notLoaded"}),
            )
            .await?;
        for turn in data(&page)? {
            let id = turn["id"].as_str().context("Codex 历史缺少轮次 ID")?;
            if id == checkpoint {
                break 'pages;
            }
            if turn["status"] != "inProgress" {
                turns.push(id.to_owned());
            }
        }
        let Some(token) = next(&page) else { break };
        ensure!(cursor.as_ref() != Some(&token), "Codex 历史分页未推进");
        cursor = Some(token);
    }
    for turn in turns.into_iter().rev() {
        read_turn(codex, &thread, &turn, out).await?;
        out.send(ChatEvent::CodexCheckpoint { turn }).await?;
    }
    Ok(ChatEvent::Ready { thread_id: thread })
}

pub(super) async fn fork(
    provider: ChatProvider,
    source: &str,
    cwd: &str,
    new_cwd: Option<&str>,
    out: &Output,
) -> Result<ChatEvent> {
    let (_child, mut rpc) = initialized(provider, cwd, true).await?;
    if !source.is_empty() {
        check_resume(&mut rpc, source).await?;
    }
    if let Some(path) = new_cwd {
        let git = Command::new("git")
            .current_dir(cwd)
            .kill_on_drop(true)
            .args(["worktree", "add", "--detach", "--", path, "HEAD"])
            .output()
            .await?;
        ensure!(
            git.status.success(),
            "Git worktree: {}",
            short(&String::from_utf8_lossy(&git.stderr), 800)
        );
    }
    if source.is_empty() {
        return Ok(ChatEvent::Ready {
            thread_id: String::new(),
        });
    }
    let result = rpc.setup_call(8, "thread/fork", json!({"threadId":source,"cwd":new_cwd.unwrap_or(cwd),"excludeTurns":true,"deferGoalContinuation":true})).await?;
    let child = result["thread"]["id"]
        .as_str()
        .context("Codex 分支缺少 thread ID")?;
    ensure!(child != source, "Codex 未返回独立分支");
    sync(&mut rpc, child.into(), "", out).await
}

pub(super) async fn run(command: ChatCommand, out: &Output) -> Result<ChatEvent> {
    let cwd = std::env::current_dir()?;
    let provider = match &command {
        ChatCommand::BrowseCodex { provider, .. } | ChatCommand::SyncCodex { provider, .. } => {
            *provider
        }
        _ => unreachable!(),
    };
    let (_child, mut codex) =
        initialized(provider, cwd.to_str().context("无效工作目录")?, true).await?;
    match command {
        ChatCommand::BrowseCodex { query, .. } => browse(&mut codex, query).await,
        ChatCommand::SyncCodex {
            provider: _,
            thread_id,
            checkpoint,
        } => sync(&mut codex, thread_id, &checkpoint, out).await,
        _ => unreachable!(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn ercode_finds_older_threads_within_the_current_account() {
        let (client, server) = tokio::io::duplex(8192);
        let (r, w) = tokio::io::split(client);
        let (sr, sw) = tokio::io::split(server);
        let mut client = Rpc::new(r, w);
        let mut server = Rpc::new(sr, sw);
        let target = Uuid::new_v4().to_string();
        let serve = async {
            for (cursor, data, next) in [
                (Value::Null, json!([{"id":"other"}]), json!("p2")),
                (
                    json!("p2"),
                    json!([{"id":target,"cwd":"/work"}]),
                    Value::Null,
                ),
            ] {
                let req = server.read().await.unwrap();
                assert_eq!(req["method"], "thread/list");
                assert_eq!(req["params"]["currentAccountOnly"], true);
                assert_eq!(req["params"]["cursor"], cursor);
                server
                    .write(json!({"id":req["id"],"result":{"data":data,"nextCursor":next}}))
                    .await
                    .unwrap();
            }
        };
        let (found, ()) = tokio::join!(visible_thread(&mut client, &target), serve);
        assert_eq!(found.unwrap().id, target);
    }
}
