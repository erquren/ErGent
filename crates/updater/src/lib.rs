//! Idle updates for native release packages. Only the worker can grant a handoff.
mod archive;
mod release;
#[cfg(test)]
mod tests;

use anyhow::{Context, Result};
use release::{Candidate, Github, Releases};
use rusqlite::{backup::Backup, Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    fs,
    future::Future,
    io,
    path::{Path, PathBuf},
    pin::Pin,
    process::ExitStatus,
    time::Duration,
};
use tokio::{
    process::{Child, Command},
    time::sleep,
};

#[derive(clap::Args)]
pub struct RunOptions {
    /// 启用原生包空闲自动升级 / Check for updates and switch only when idle.
    #[arg(long)]
    autoupdate: bool,
    #[arg(hide = true, value_enum)]
    mode: Option<RunMode>,
    #[arg(long, hide = true)]
    pub update_control: Option<PathBuf>,
}

#[derive(Clone, clap::ValueEnum)]
enum RunMode {
    Autoupdate,
}

impl RunOptions {
    fn enabled(&self) -> bool {
        self.autoupdate || self.mode.is_some()
    }
}

#[derive(Default)]
pub struct Installation {
    pub directory: Option<PathBuf>,
    // Exclude a plain run throughout a supervised handoff, including backup and rollback.
    _launch_lock: Option<fs::File>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Server,
    Agent,
}

impl Role {
    fn binary(self) -> &'static str {
        match (self, cfg!(windows)) {
            (Self::Server, true) => "ergent-server.exe",
            (Self::Agent, true) => "ergent-client.exe",
            (Self::Server, false) => "ergent-server",
            (Self::Agent, false) => "ergent-client",
        }
    }
}

fn suffix(path: &Path, tail: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(tail);
    name.into()
}

fn lock(path: &Path, exclusive: bool) -> Result<fs::File> {
    let file = fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    if exclusive {
        file.try_lock()
    } else {
        file.try_lock_shared()
    }
    .with_context(|| format!("cannot acquire {}", path.display()))?;
    Ok(file)
}

fn snapshot(from: &Path, to: &Path) -> Result<()> {
    let source = Connection::open_with_flags(from, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut dest = Connection::open(to)?;
    Backup::new(&source, &mut dest)?.run_to_completion(256, Duration::from_millis(10), None)?;
    let check: String = dest.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    anyhow::ensure!(check == "ok", "SQLite snapshot failed integrity check");
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct Selection {
    active: PathBuf,
    rejected: Option<String>,
}

impl Selection {
    fn save(&self, state: &Path) -> Result<()> {
        let mut temp = tempfile::NamedTempFile::new_in(state)?;
        serde_json::to_writer(&mut temp, self)?;
        temp.as_file().sync_all()?;
        temp.persist(state.join("current.json"))?;
        Ok(())
    }
}

fn marked(control: &Path, name: &str, pid: u32) -> io::Result<bool> {
    match fs::read_to_string(control.join(name)) {
        Ok(value) => Ok(value == pid.to_string()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

async fn request_when_ready(
    releases: &impl Releases,
    active: &Selection,
    state: &Path,
    control: &Path,
    pid: u32,
) -> Candidate {
    loop {
        if marked(control, "ready", pid).unwrap_or(false) {
            break;
        }
        sleep(Duration::from_millis(250)).await;
    }
    loop {
        match releases
            .stage(&active.active, state, active.rejected.as_deref())
            .await
        {
            Ok(Some(next)) => match fs::write(control.join("request"), pid.to_string()) {
                Ok(()) => {
                    eprintln!(
                        "[ErGent update] {} verified; waiting for idle",
                        next.version
                    );
                    return next;
                }
                Err(e) => eprintln!("[ErGent update] cannot request handoff: {e}"),
            },
            Ok(None) => {}
            Err(e) => eprintln!("[ErGent update] check deferred: {e:#}"),
        }
        sleep(Duration::from_secs(3600)).await;
    }
}

enum End {
    Stopped(i32),
    Exited { code: i32, ready: bool },
    Idle(Candidate),
}

fn exit_code(status: ExitStatus) -> i32 {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return 128 + signal;
        }
    }
    status.code().unwrap_or(1)
}

async fn watch(
    mut child: Child,
    active: &Selection,
    state: &Path,
    control: &Path,
    releases: &impl Releases,
    mut stop: Pin<&mut impl Future<Output = ()>>,
) -> Result<End> {
    let pid = child.id().context("worker PID unavailable")?;
    let check = request_when_ready(releases, active, state, control, pid);
    tokio::pin!(check);
    let mut pending = None;
    loop {
        tokio::select! {
            biased;
            _ = &mut stop => {
                // Forward an operator's stop to the owned worker. Console Ctrl+C
                // on Windows already reaches both processes in the console group.
                #[cfg(unix)]
                unsafe { libc::kill(pid as libc::pid_t, libc::SIGINT); }
                return Ok(End::Stopped(exit_code(child.wait().await?)));
            }
            result = child.wait() => {
                let status = result?;
                if status.success() && marked(control, "idle", pid)? {
                    if let Some(candidate) = pending { return Ok(End::Idle(candidate)); }
                }
                return Ok(End::Exited {code: exit_code(status), ready: marked(control, "ready", pid)?});
            }
            next = &mut check, if pending.is_none() => pending = Some(next),
        }
    }
}

async fn supervise(
    role: Role,
    data: &Path,
    state: &Path,
    initial: &Path,
    releases: &impl Releases,
    launch: impl Fn(&Path, &Path) -> Command,
    stop: impl Future<Output = ()>,
) -> Result<i32> {
    let _lock = lock(&state.join("supervisor.lock"), true)?;
    let mut selection: Selection = match fs::File::open(state.join("current.json")) {
        Ok(file) => serde_json::from_reader(file)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => Selection {
            active: initial.into(),
            rejected: None,
        },
        Err(e) => return Err(e.into()),
    };
    let backup = state.join("before-update.db");
    // Only this supervisor knows whether its trial worker admitted any work.
    // After a supervisor crash, keep the selected version and never restore stale data.
    let mut trial: Option<(PathBuf, String)> = None;
    tokio::pin!(stop);
    loop {
        let control = tempfile::Builder::new().prefix("run-").tempdir_in(state)?;
        if trial.is_some() {
            fs::File::create_new(control.path().join("trial"))?;
        }
        let end = match launch(&selection.active, control.path()).spawn() {
            Ok(child) => {
                watch(
                    child,
                    &selection,
                    state,
                    control.path(),
                    releases,
                    stop.as_mut(),
                )
                .await?
            }
            Err(e) if trial.is_some() => {
                eprintln!("[ErGent update] candidate failed to launch: {e}");
                End::Exited {
                    code: 1,
                    ready: false,
                }
            }
            Err(e) => return Err(e.into()),
        };
        match end {
            End::Stopped(code) => return Ok(code),
            End::Exited { code, ready } => {
                let Some((old, failed)) = trial.take().filter(|_| !ready) else {
                    return Ok(code);
                };
                if role == Role::Server {
                    let _exclusive = lock(&suffix(data, ".run.lock"), true)?;
                    snapshot(&backup, data)?;
                }
                selection = Selection {
                    active: old,
                    rejected: Some(failed),
                };
                selection.save(state)?;
                eprintln!(
                    "[ErGent update] startup failed before admission; restoring previous version"
                );
            }
            End::Idle(next) => {
                trial = None;
                let next_selection = Selection {
                    active: next.directory,
                    rejected: None,
                };
                let prepare = || -> Result<()> {
                    if role == Role::Server {
                        snapshot(data, &backup)?;
                    }
                    next_selection.save(state)
                };
                if let Err(e) = prepare() {
                    eprintln!("[ErGent update] handoff deferred: {e:#}");
                    selection.rejected = Some(next.version);
                    continue;
                }
                eprintln!("[ErGent update] idle confirmed; starting {}", next.version);
                trial = Some((selection.active, next.version));
                selection = next_selection;
            }
        }
    }
}

#[cfg(unix)]
fn stop_signal() -> io::Result<impl Future<Output = ()>> {
    use tokio::signal::unix::{signal, SignalKind};
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    Ok(async move {
        tokio::select! { _ = interrupt.recv() => (), _ = terminate.recv() => () }
    })
}

#[cfg(windows)]
fn stop_signal() -> io::Result<impl Future<Output = ()>> {
    let mut interrupt = tokio::signal::windows::ctrl_c()?;
    Ok(async move {
        interrupt.recv().await;
    })
}

fn service_command(
    role: Role,
    initial: &Path,
    bundle: &Path,
    args: &[OsString],
    service: bool,
) -> Command {
    let mut command = Command::new(bundle.join(role.binary()));
    if role != Role::Server || !service {
        command.args(args);
        return command;
    }
    // An explicit pointer to the packaged web UI follows the selected version.
    // Keep genuinely custom paths and the caller's working directory intact.
    let original_web = initial.join("web").canonicalize().ok();
    let web = |path: &std::ffi::OsStr| -> OsString {
        if original_web.is_some() && Path::new(path).canonicalize().ok() == original_web {
            bundle.join("web").into_os_string()
        } else {
            path.to_owned()
        }
    };
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--web" {
            command.arg(arg);
            if let Some(value) = iter.next() {
                command.arg(web(value));
            }
        } else if let Some(value) = arg.to_str().and_then(|a| a.strip_prefix("--web=")) {
            command.arg("--web").arg(web(value.as_ref()));
        } else {
            command.arg(arg);
        }
    }
    let dir = std::env::var_os("ERGENT_WEB")
        .map(|p| web(&p))
        .unwrap_or_else(|| bundle.join("web").into_os_string());
    command.env("ERGENT_WEB", dir);
    command
}

fn package_directory() -> Result<Option<PathBuf>> {
    let exe = std::env::current_exe()?;
    let initial = exe.parent().context("executable directory unavailable")?;
    // Source builds, standalone copied workers and Docker do not carry our release manifest.
    let Ok(file) = fs::File::open(initial.join("manifest.json")) else {
        return Ok(None);
    };
    let manifest: serde_json::Value = serde_json::from_reader(file)?;
    if manifest.get("nativeUpdater").and_then(|v| v.as_bool()) != Some(true) {
        return Ok(None);
    }
    Ok(Some(initial.to_owned()))
}

/// Route to the installed release before opening resources. Only opted-in runs poll GitHub.
pub async fn dispatch(role: Role, data: &Path, run: Option<&RunOptions>) -> Result<Installation> {
    let directory = package_directory()?;
    if run.is_some_and(|options| options.update_control.is_some()) {
        return Ok(Installation {
            directory,
            _launch_lock: None,
        });
    }
    let data = std::path::absolute(data)?;
    let launch_lock =
        if let Some(options) = run.filter(|_| directory.is_some() || role == Role::Server) {
            if let Some(parent) = data.parent() {
                fs::create_dir_all(parent)?;
            }
            // Ordinary servers may share SQLite. All of them must be gone before
            // an updater takes ownership, even when a plain server runs from source.
            let exclusive = role == Role::Agent || (directory.is_some() && options.enabled());
            Some(lock(&suffix(&data, ".launch.lock"), exclusive)?)
        } else {
            None
        };
    let Some(initial) = directory else {
        return Ok(Installation {
            directory: None,
            _launch_lock: launch_lock,
        });
    };
    let state = suffix(&data, ".updates");
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    // A restart through the original install path must also pick up fixes to
    // the supervisor. Direct administrative commands should use the active schema.
    match fs::File::open(state.join("current.json")) {
        Ok(file) => {
            let selected: Selection = serde_json::from_reader(file)?;
            if selected.active.canonicalize()? != initial.canonicalize()? {
                let mut command =
                    service_command(role, &initial, &selected.active, &args, run.is_some());
                // The selected executable repeats selection under the same lock.
                drop(launch_lock);
                #[cfg(unix)]
                {
                    use std::os::unix::process::CommandExt;
                    return Err(command.as_std_mut().exec().into());
                }
                #[cfg(windows)]
                {
                    let _interrupt = tokio::signal::windows::ctrl_c()?;
                    std::process::exit(exit_code(command.status().await?));
                }
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    if !run.is_some_and(RunOptions::enabled) {
        return Ok(Installation {
            directory: Some(initial),
            _launch_lock: launch_lock,
        });
    }
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(&state)?;
    let launch = |bundle: &Path, control: &Path| {
        let mut command = service_command(role, &initial, bundle, &args, true);
        command.arg("--update-control").arg(control);
        command
    };
    std::process::exit(
        supervise(
            role,
            &data,
            &state,
            &initial,
            &Github,
            launch,
            stop_signal()?,
        )
        .await?,
    )
}
