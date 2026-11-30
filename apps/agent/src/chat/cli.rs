use super::*;
use ergent_protocol::{CliCommand, CliData, CliMcpServer, CliQuery, CliRateLimit, MAX_MESSAGE};

pub(super) fn commands(list: &Value) -> Result<Vec<CliCommand>> {
    let mut seen = HashSet::new();
    Ok(list
        .as_array()
        .context("CLI 未返回命令列表")?
        .iter()
        .filter_map(|item| {
            let name = item["name"].as_str()?.trim_start_matches('/');
            if name.is_empty()
                || name.len() > 256
                || name
                    .chars()
                    .any(|c| c.is_control() || c.is_whitespace() || c == '/')
                || !seen.insert(name)
            {
                return None;
            }
            Some(CliCommand {
                name: format!("/{name}"),
                description: short(item["description"].as_str().unwrap_or_default(), 512),
                argument_hint: item["argumentHint"]
                    .as_str()
                    .or_else(|| item["input"]["hint"].as_str())
                    .filter(|s| !s.is_empty())
                    .map(|s| short(s, 160)),
            })
        })
        .collect())
}

pub(super) async fn read(
    provider: ChatProvider,
    cwd: &str,
    thread: &str,
    query: CliQuery,
) -> Result<ChatEvent> {
    let data = if matches!(query, CliQuery::Picker) {
        let cwd = cwd.to_owned();
        CliData::Commands(
            tokio::task::spawn_blocking(move || {
                ergent_terminal::TerminalManager::cli_menu(provider, &cwd)
            })
            .await??,
        )
    } else if matches!(query, CliQuery::Commands) {
        CliData::Commands(providers::commands(provider, cwd, thread).await?)
    } else {
        let (_child, mut rpc) = initialized(provider, cwd, true).await?;
        match query {
            CliQuery::Mcp => {
                // Resolve project-scoped servers in the same cwd without resuming a running turn.
                let session = rpc
                    .setup_call(2, "thread/start", json!({"cwd":cwd,"ephemeral":true}))
                    .await?;
                let id = session["thread"]["id"]
                    .as_str()
                    .context("CLI 未返回会话 ID")?;
                CliData::Mcp(mcp(&mut rpc, id).await?)
            }
            CliQuery::Usage => {
                let snapshot = rpc
                    .setup_call(2, "account/rateLimits/read", json!({}))
                    .await?;
                CliData::Usage(usage(&snapshot)?)
            }
            CliQuery::Skills => {
                let page = rpc
                    .setup_call(2, "skills/list", json!({"cwds":[cwd]}))
                    .await?;
                let entries = page["data"].as_array().context("CLI 未返回技能列表")?;
                let mut skills = Vec::new();
                for entry in entries {
                    for skill in entry["skills"].as_array().context("CLI 未返回技能列表")? {
                        if skill["enabled"] != false {
                            if let Some(name) = skill["name"].as_str() {
                                skills.push(CliCommand {
                                    name: name.to_owned(),
                                    description: short(
                                        skill["shortDescription"]
                                            .as_str()
                                            .or_else(|| skill["description"].as_str())
                                            .unwrap_or_default(),
                                        240,
                                    ),
                                    argument_hint: None,
                                });
                            }
                        }
                    }
                }
                CliData::Skills(skills)
            }
            CliQuery::Commands | CliQuery::Picker => unreachable!(),
        }
    };
    ensure!(
        serde_json::to_vec(&data)?.len() < MAX_MESSAGE - 1024,
        "CLI 返回的命令数据超过大小限制"
    );
    Ok(ChatEvent::CliData { data })
}

fn usage(snapshot: &Value) -> Result<Vec<CliRateLimit>> {
    let buckets = snapshot["rateLimitsByLimitId"].as_object();
    if let Some(buckets) = buckets.filter(|m| !m.is_empty()) {
        return buckets
            .iter()
            .map(|(name, value)| {
                let mut limit: CliRateLimit = serde_json::from_value(value.clone())?;
                limit.limit_name.get_or_insert_with(|| name.clone());
                Ok(limit)
            })
            .collect();
    }
    Ok(vec![
        serde_json::from_value(snapshot["rateLimits"].clone()).context("CLI 未返回用量信息")?
    ])
}

async fn mcp<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    rpc: &mut Rpc<R, W>,
    thread: &str,
) -> Result<Vec<CliMcpServer>> {
    let mut servers = Vec::new();
    let mut seen = HashSet::new();
    let mut params = json!({"threadId":thread,"limit":8,"detail":"toolsAndAuthOnly"});
    loop {
        let page = rpc
            .setup_call(2, "mcpServerStatus/list", params.clone())
            .await?;
        for server in page["data"]
            .as_array()
            .context("CLI 未返回 MCP 服务器列表")?
        {
            servers.push(CliMcpServer {
                name: server["name"]
                    .as_str()
                    .context("MCP 服务器缺少名称")?
                    .into(),
                runtime_status: server["runtimeStatus"].as_str().map(str::to_owned),
                auth_status: server["authStatus"].as_str().map(str::to_owned),
                tool_count: server["tools"].as_object().map_or(0, |m| m.len()),
            });
        }
        let Some(next) = page["nextCursor"].as_str().filter(|s| !s.is_empty()) else {
            return Ok(servers);
        };
        ensure!(
            seen.insert(next.to_owned()) && servers.len() < 1024,
            "MCP 列表分页无效"
        );
        params["cursor"] = json!(next);
    }
}
