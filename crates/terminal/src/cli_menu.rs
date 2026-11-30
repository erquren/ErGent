use super::*;
use ergent_protocol::{valid_cli_draft, ChatProvider, CliCommand};
use std::{path::PathBuf, thread};

// Use the installed frontend's picker. app-server exposes individual operations,
// but does not publish the frontend's version- and feature-dependent catalogue.
fn executable(provider: ChatProvider) -> Result<PathBuf> {
    let names: &[&str] = match provider {
        ChatProvider::Codex => &["codex"],
        ChatProvider::Ercode => {
            if let Some(path) = std::env::var_os("ERGENT_ERCODE_BIN").filter(|p| !p.is_empty()) {
                let path = PathBuf::from(path);
                anyhow::ensure!(
                    path.is_absolute() && path.is_file(),
                    "无效的 ERGENT_ERCODE_BIN"
                );
                return Ok(path);
            }
            &["er", "ercode"]
        }
        ChatProvider::Claude => &["claude"],
        ChatProvider::Antigravity => &["agy"],
    };
    let search = std::env::var_os("PATH").unwrap_or_default();
    for name in names {
        for folder in std::env::split_paths(&search).filter(|p| p.is_absolute()) {
            #[cfg(windows)]
            let filenames = [
                format!("{name}.exe"),
                format!("{name}.cmd"),
                format!("{name}.bat"),
            ];
            #[cfg(not(windows))]
            let filenames = [name.to_string()];
            for filename in filenames {
                let candidate = folder.join(filename);
                if candidate.is_file() {
                    return Ok(candidate);
                }
            }
        }
    }
    bail!("找不到 {} CLI", provider.as_str())
}

fn launcher(path: &Path) -> Result<CommandBuilder> {
    #[cfg(windows)]
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
    {
        let wrapper = path.to_str().context("无效的 CLI 路径")?;
        anyhow::ensure!(
            !wrapper.contains(['%', '!', '&', '|', '<', '>', '^', '"']),
            "请配置 CLI 可执行文件的绝对路径"
        );
        let mut cmd =
            CommandBuilder::new(std::env::var_os("ComSpec").context("找不到系统命令解释器")?);
        cmd.args(["/d", "/c", wrapper]);
        return Ok(cmd);
    }
    Ok(CommandBuilder::new(path))
}

fn screen(session: &Session) -> Option<String> {
    session.state.lock().parser.as_ref().map(|p| {
        p.screen()
            .rows(0, p.screen().size().1)
            .collect::<Vec<_>>()
            .join("\n")
    })
}

fn write(session: &Session, bytes: &[u8]) -> Result<()> {
    let resources = session.resources.lock().clone().context("CLI 已退出")?;
    let mut writer = resources.writer.lock();
    writer.write_all(bytes)?;
    writer.flush()?;
    Ok(())
}

fn prefill(session: &Session, draft: &str) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(12);
    while Instant::now() < deadline {
        let frame = screen(session).context("CLI 已退出")?;
        if frame.lines().any(|line| {
            let line = line.trim_start();
            line.strip_prefix(['›', '❯', '>'])
                .is_some_and(|text| !text.trim_start().starts_with(|c: char| c.is_ascii_digit()))
        }) {
            return write(session, draft.as_bytes());
        }
        thread::sleep(Duration::from_millis(40));
    }
    bail!("CLI 未显示输入框，请在原生终端检查登录或项目授权")
}

fn options(frame: &str) -> (Option<&str>, Vec<CliCommand>) {
    let mut selected = None;
    let mut entries = Vec::new();
    for line in frame.lines() {
        let trimmed = line.trim();
        let marked = trimmed
            .strip_prefix("› ")
            .or_else(|| trimmed.strip_prefix("❯ "));
        let row = marked.unwrap_or(trimmed).trim_start();
        let Some((name, description)) = row.split_once(char::is_whitespace) else {
            continue;
        };
        if name.len() < 2 || !valid_cli_draft(name) || description.trim().is_empty() {
            continue;
        }
        if marked.is_some() {
            selected = Some(name);
        }
        entries.push(CliCommand {
            name: name.to_owned(),
            description: description.trim().chars().take(512).collect(),
            argument_hint: None,
        });
    }
    (selected, entries)
}

impl TerminalManager {
    fn cli_session(
        &self,
        id: &str,
        provider: ChatProvider,
        cwd: &str,
        thread_id: &str,
    ) -> Result<SessionInfo> {
        let path = executable(provider)?;
        let mut command = launcher(&path)?;
        if provider.uses_app_server() {
            command.arg("--no-alt-screen");
        }
        if !thread_id.is_empty() {
            anyhow::ensure!(
                thread_id.len() <= 256
                    && thread_id
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
                    && !thread_id.starts_with('-'),
                "无效的 CLI 会话 ID"
            );
            let flag = match provider {
                ChatProvider::Codex | ChatProvider::Ercode => "resume",
                ChatProvider::Claude => "--resume",
                ChatProvider::Antigravity => "--conversation",
            };
            command.args([flag, thread_id]);
        }
        self.spawn(
            id,
            CreateTerminal {
                title: format!("{} CLI", provider.as_str()),
                cwd: cwd.into(),
                cols: 200,
                rows: 42,
            },
            path.to_string_lossy().into_owned(),
            command,
        )
    }

    pub fn open_cli(
        &self,
        id: &str,
        provider: ChatProvider,
        cwd: &str,
        thread_id: &str,
        draft: &str,
    ) -> Result<SessionInfo> {
        anyhow::ensure!(valid_cli_draft(draft), "无效的 CLI 命令");
        if let Ok(existing) = self.get(id) {
            return Ok(existing.state.lock().info.clone());
        }
        let info = self.cli_session(id, provider, cwd, thread_id)?;
        let session = self.get(id)?;
        let draft = draft.to_owned();
        // Leave trust/login prompts to the user. Never submit a prefilled command.
        thread::spawn(move || {
            let _ = prefill(&session, &draft);
        });
        Ok(info)
    }

    pub fn cli_menu(provider: ChatProvider, cwd: &str) -> Result<Vec<CliCommand>> {
        let manager = Self::new(String::new(), String::new());
        manager.cli_session("picker", provider, cwd, "")?;
        let session = manager.get("picker")?;
        prefill(&session, "/")?;
        let start = Instant::now();
        let mut seen = HashSet::new();
        let mut visited = HashSet::new();
        let mut commands = Vec::new();
        let mut previous = String::new();
        let mut last_key = Instant::now();
        let mut unmarked_steps = 0;
        let mut steps = 0;
        let mut first_pass = true;
        while start.elapsed() < Duration::from_secs(22) {
            thread::sleep(Duration::from_millis(28));
            let frame = screen(&session).context("CLI 已退出")?;
            let (active, rows) = options(&frame);
            if rows.is_empty() {
                continue;
            }
            let count = seen.len();
            for row in rows {
                if seen.insert(row.name.clone()) {
                    commands.push(row);
                }
            }
            let Some(active) = active else {
                // Some pickers indicate selection only by color. Move across
                // the visible window to reveal subsequent pages.
                if seen.len() > count {
                    unmarked_steps = 0;
                }
                if last_key.elapsed() < Duration::from_millis(85) {
                    continue;
                }
                unmarked_steps += 1;
                if unmarked_steps > session.state.lock().info.rows {
                    break;
                }
                write(&session, b"\x1b[B")?;
                last_key = Instant::now();
                continue;
            };
            if active == previous {
                if last_key.elapsed() > Duration::from_millis(700) {
                    break;
                }
                continue;
            }
            if !visited.insert(active.to_owned()) {
                // Feature-gated rows can appear after the first draw, as account
                // and model information arrive. Read a second pass.
                if !first_pass {
                    break;
                }
                first_pass = false;
                visited.clear();
                visited.insert(active.to_owned());
            }
            previous = active.to_owned();
            steps += 1;
            if steps >= 256 {
                break;
            }
            write(&session, b"\x1b[B")?;
            last_key = Instant::now();
        }
        let _ = write(&session, b"\x1b\x03\x03");
        anyhow::ensure!(
            !commands.is_empty(),
            "未能读取 CLI 的 / 菜单，请打开原生终端"
        );
        Ok(commands)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires a locally installed, initialized Codex CLI"]
    fn installed_codex_picker() {
        let commands = TerminalManager::cli_menu(
            ChatProvider::Codex,
            std::env::current_dir().unwrap().to_str().unwrap(),
        )
        .unwrap();
        eprintln!(
            "{} native rows: {}",
            commands.len(),
            commands
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        );
        assert!(commands.iter().any(|c| c.name == "/model"));
    }

    #[test]
    fn picker_ignores_the_draft_and_preserves_native_descriptions() {
        let (selected, rows) =
            options("  /model   choose a model\n› /presets   run saved prompts\n› /\n  GPT · cwd");
        assert_eq!(selected, Some("/presets"));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].description, "run saved prompts");
    }
}
