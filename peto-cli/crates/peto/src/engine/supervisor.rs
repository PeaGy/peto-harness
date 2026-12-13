//! The supervisor process behind `peto engine serve`.
use std::{
    collections::BTreeMap,
    fs::File,
    process::Stdio,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::windows::named_pipe::{NamedPipeServer, ServerOptions},
    process::Command,
    sync::{Notify, watch},
    time::{sleep, timeout},
};

use super::{Engine, Reply, Request, Status, data_directory, idle_minutes, windows};
use crate::{install, lang::tr};

const HOST_SCRIPT: &str = include_str!("../../../../engine/host.mjs");
const READY_PREFIX: &str = "PETO_ENGINE ";
/// A slow or busy computer can need most of a minute for a cold start.
const START_LIMIT: Duration = Duration::from_secs(120);
const STOP_LIMIT: Duration = Duration::from_secs(10);

#[derive(Clone)]
enum State {
    Starting,
    Ready { url: String, version: String },
    Failed(String),
}

struct Shared {
    state: watch::Sender<State>,
    windows: AtomicUsize,
    /// The session each window shows, by window number.
    sessions: Mutex<BTreeMap<usize, String>>,
    /// Those sessions without repeats. The engine closes a session that leaves the list, so the app can write to it.
    open: watch::Sender<Vec<String>>,
    numbers: AtomicUsize,
    changed: Notify,
    stop: Notify,
    environment: String,
    started: Instant,
}

/// Runs until the engine stops, nobody used it for the idle time, or a client asks it to stop.
pub async fn serve() -> Result<()> {
    let engine = Engine::locate()?;
    let name = engine.pipe_name()?;
    // Only one supervisor can create the first instance; a second one started in a race leaves here.
    let Ok(first) = ServerOptions::new().first_pipe_instance(true).create(&name) else { return Ok(()) };
    let shared = Arc::new(Shared {
        state: watch::channel(State::Starting).0,
        windows: AtomicUsize::new(0),
        sessions: Mutex::default(),
        open: watch::channel(vec![]).0,
        numbers: AtomicUsize::new(0),
        changed: Notify::new(),
        stop: Notify::new(),
        environment: python_environment(),
        started: Instant::now(),
    });
    let accepting = tokio::spawn(accept(first, name, shared.clone()));
    let outcome = run_engine(&engine, &shared).await;
    if let Err(error) = &outcome {
        shared.state.send_replace(State::Failed(format!("{error:#}")));
        // Give attached windows time to read the reason before the pipe disappears.
        sleep(Duration::from_secs(1)).await;
    }
    accepting.abort();
    outcome
}

/// The Python environment active in this terminal. Commands run with the engine's environment, so a window opened in
/// another one would silently use the wrong interpreter.
pub fn python_environment() -> String {
    let active = |name| std::env::var(name).ok().filter(|value| !value.is_empty());
    active("VIRTUAL_ENV").or_else(|| active("CONDA_PREFIX")).unwrap_or_default()
}

async fn run_engine(engine: &Engine, shared: &Arc<Shared>) -> Result<()> {
    // An update removes engines that nobody holds.
    let _hold = install::hold_engine(&engine.manifest_path);
    let program = program_time();
    let data = data_directory()?;
    let script = data.join("engine-host.mjs");
    std::fs::write(&script, HOST_SCRIPT)?;
    let log = File::create(data.join("engine.log"))?;
    let home = std::env::var_os("USERPROFILE").unwrap_or_default();
    let mut child = Command::new(engine.program())
        .args(&engine.manifest.args)
        .arg(&script)
        .arg(engine.anchor())
        .envs(&engine.manifest.env)
        .env("DSH_HOME", &engine.home)
        // Sessions carry their own directory; the engine itself must not hold a project folder open.
        .current_dir(home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(log)
        .creation_flags(windows::CREATE_NO_WINDOW)
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("{} {}", tr("không mở được", "cannot start"), engine.program().display()))?;
    let _job = windows::KillOnClose::around(&child)?;
    let mut stdin = child.stdin.take().context("no stdin")?;
    let mut lines = BufReader::new(child.stdout.take().context("no stdout")?).lines();

    #[derive(Deserialize)]
    struct Announcement {
        url: String,
        version: String,
    }
    let announcement = timeout(START_LIMIT, async {
        while let Some(line) = lines.next_line().await? {
            if let Some(json) = line.strip_prefix(READY_PREFIX) {
                return Ok::<_, anyhow::Error>(serde_json::from_str::<Announcement>(json)?);
            }
        }
        Err(anyhow!("{}", tr("engine tắt khi đang mở", "the engine exited while starting")))
    })
    .await
    .map_err(|_| anyhow!("{} {}s", tr("engine mở quá", "the engine took longer than"), START_LIMIT.as_secs()))??;
    shared.state.send_replace(State::Ready { url: announcement.url, version: announcement.version });
    // Keep draining stdout: a full pipe would block the engine. Its lines can carry the token, so they go nowhere.
    tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });

    let report = async {
        let mut open = shared.open.subscribe();
        open.mark_changed();
        while open.changed().await.is_ok() {
            let mut line = serde_json::to_vec(&*open.borrow_and_update())?;
            line.push(b'\n');
            stdin.write_all(&line).await?;
        }
        Ok::<_, anyhow::Error>(())
    };
    tokio::select! {
        status = child.wait() => return Err(anyhow!("{} ({})", tr("engine tắt bất ngờ", "the engine stopped unexpectedly"), status?)),
        () = idle(shared, program) => {}
        () = shared.stop.notified() => {}
        // A closed stdin means the engine is leaving; its exit is the better report.
        Err(_) = report => drop(child.wait().await),
    }
    // End of stdin asks the engine to flush its sessions and leave.
    drop(stdin);
    if timeout(STOP_LIMIT, child.wait()).await.is_err() {
        child.kill().await?;
    }
    Ok(())
}

/// When the program file was written. An update puts another file in its place.
fn program_time() -> Option<SystemTime> {
    std::fs::metadata(std::env::current_exe().ok()?).ok()?.modified().ok()
}

/// Returns once no window has been attached for the whole idle time. After an update no new window comes here, so the
/// engine then stops with its last window.
async fn idle(shared: &Shared, program: Option<SystemTime>) {
    let limit = Duration::from_secs(idle_minutes() * 60);
    loop {
        if shared.windows.load(Ordering::SeqCst) > 0 {
            shared.changed.notified().await;
            continue;
        }
        let limit = if program_time() == program { limit } else { Duration::from_secs(1) };
        tokio::select! {
            () = sleep(limit) => return,
            () = shared.changed.notified() => {}
        }
    }
}

async fn accept(mut pipe: NamedPipeServer, name: String, shared: Arc<Shared>) -> Result<()> {
    loop {
        pipe.connect().await?;
        let next = ServerOptions::new().create(&name)?;
        let connected = std::mem::replace(&mut pipe, next);
        let shared = shared.clone();
        tokio::spawn(async move {
            // A client that leaves mid-conversation is ordinary; its count is released either way.
            let _ = converse(connected, &shared).await;
        });
    }
}

/// Counts one attached window, and holds its session open, until dropped.
struct Presence<'a>(&'a Shared, usize);

impl<'a> Presence<'a> {
    fn new(shared: &'a Shared) -> Self {
        shared.windows.fetch_add(1, Ordering::SeqCst);
        shared.changed.notify_waiters();
        shared.changed.notify_one();
        Presence(shared, shared.numbers.fetch_add(1, Ordering::SeqCst))
    }

    fn show(&self, session: Option<String>) {
        let Presence(shared, number) = self;
        let mut sessions = shared.sessions.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        match session {
            Some(id) => sessions.insert(*number, id),
            None => sessions.remove(number),
        };
        let mut open: Vec<String> = sessions.values().cloned().collect();
        open.sort();
        open.dedup();
        shared.open.send_if_modified(|current| {
            let changed = *current != open;
            *current = open;
            changed
        });
    }
}

impl Drop for Presence<'_> {
    fn drop(&mut self) {
        self.show(None);
        self.0.windows.fetch_sub(1, Ordering::SeqCst);
        self.0.changed.notify_one();
    }
}

async fn converse(pipe: NamedPipeServer, shared: &Shared) -> Result<()> {
    let (reader, mut writer) = tokio::io::split(pipe);
    let mut reader = BufReader::new(reader);
    let mut line = String::new();
    timeout(Duration::from_secs(5), (&mut reader).take(65_536).read_line(&mut line)).await??;
    match serde_json::from_str(&line)? {
        Request::Attach { environment } => {
            let presence = Presence::new(shared);
            let environment_differs = !environment.is_empty() && environment != shared.environment;
            let mut state = shared.state.subscribe();
            let mut lines = reader.lines();
            loop {
                let reply = match state.borrow_and_update().clone() {
                    State::Starting => Reply::Starting,
                    State::Ready { url, version } => Reply::Ready { url, version, environment_differs },
                    State::Failed(message) => Reply::Failed { message },
                };
                send(&mut writer, &reply).await?;
                loop {
                    tokio::select! {
                        changed = state.changed() => break changed?,
                        line = lines.next_line() => match line? {
                            Some(line) => match serde_json::from_str(&line)? {
                                Request::Session { id } => presence.show(Some(id)),
                                other => bail!("unexpected request: {other:?}"),
                            },
                            None => return Ok(()),
                        },
                    }
                }
            }
        }
        Request::Status => {
            let (running, version) = match &*shared.state.borrow() {
                State::Ready { version, .. } => (true, version.clone()),
                _ => (false, String::new()),
            };
            let status = Status {
                running,
                version,
                windows: shared.windows.load(Ordering::SeqCst),
                uptime_seconds: shared.started.elapsed().as_secs(),
                pid: std::process::id(),
            };
            send(&mut writer, &Reply::Status(status)).await
        }
        Request::Session { .. } => bail!("not attached"),
        Request::Stop => {
            send(&mut writer, &Reply::Stopping).await?;
            shared.stop.notify_one();
            Ok(())
        }
    }
}

async fn send(writer: &mut (impl AsyncWriteExt + Unpin), reply: &Reply) -> Result<()> {
    let mut line = serde_json::to_vec(reply)?;
    line.push(b'\n');
    writer.write_all(&line).await?;
    writer.flush().await?;
    Ok(())
}
