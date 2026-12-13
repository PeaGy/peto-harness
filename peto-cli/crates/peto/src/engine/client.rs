//! A window's side of the supervisor pipe.
use std::{
    env,
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines, ReadHalf, WriteHalf},
    net::windows::named_pipe::{ClientOptions, NamedPipeClient},
    sync::mpsc::{UnboundedSender, unbounded_channel},
    time::sleep,
};

use super::{Engine, Reply, Request, Status, supervisor::python_environment, windows};
use crate::lang::tr;

const ERROR_FILE_NOT_FOUND: i32 = 2;
const ERROR_PIPE_BUSY: i32 = 231;
/// Time for a newly spawned supervisor to open its pipe, not for the engine to start.
const PIPE_LIMIT: Duration = Duration::from_secs(20);

/// A window's hold on the background engine; dropping it lets the engine count down to its idle stop.
pub struct Attachment {
    pub url: String,
    /// This terminal has a Python environment that the engine was not started in.
    pub environment_differs: bool,
    /// Sessions shown, for a task that owns the pipe's writing half.
    sessions: UnboundedSender<String>,
    _lines: Lines<BufReader<ReadHalf<NamedPipeClient>>>,
}

impl Attachment {
    /// Tells the supervisor which session this window shows. The engine closes the previous one once it is idle and no
    /// window shows it, which lets the desktop app continue it.
    pub fn show(&self, session: &str) {
        let _ = self.sessions.send(session.into());
    }
}

/// Attaches to the running engine, starting one when there is none, and waits until it is ready.
pub async fn attach(engine: &Engine) -> Result<Attachment> {
    let (mut lines, mut writer) =
        open(engine, true).await?.context(tr("không nối được vào engine", "cannot reach the engine"))?;
    write(&mut writer, &Request::Attach { environment: python_environment() }).await?;
    loop {
        let line = lines
            .next_line()
            .await?
            .context(tr("engine đóng kết nối khi đang mở", "the engine closed the connection while starting"))?;
        match serde_json::from_str(&line)? {
            Reply::Starting => {}
            Reply::Ready { url, environment_differs, .. } => {
                let (sessions, mut shown) = unbounded_channel();
                tokio::spawn(async move {
                    while let Some(id) = shown.recv().await {
                        if write(&mut writer, &Request::Session { id }).await.is_err() {
                            return;
                        }
                    }
                });
                return Ok(Attachment { url, environment_differs, sessions, _lines: lines });
            }
            Reply::Failed { message } => bail!("{message}"),
            other => bail!("unexpected engine reply: {other:?}"),
        }
    }
}

/// The background engine's state, or `None` when none runs.
pub async fn status(engine: &Engine) -> Result<Option<Status>> {
    let Some((mut lines, mut writer)) = open(engine, false).await? else { return Ok(None) };
    write(&mut writer, &Request::Status).await?;
    let line = lines.next_line().await?.context(tr("engine đóng kết nối", "the engine closed the connection"))?;
    match serde_json::from_str(&line)? {
        Reply::Status(status) => Ok(Some(status)),
        other => bail!("unexpected engine reply: {other:?}"),
    }
}

/// Asks the background engine to stop and waits until it is gone. Returns whether one was running.
pub async fn stop(engine: &Engine) -> Result<bool> {
    let Some((mut lines, mut writer)) = open(engine, false).await? else { return Ok(false) };
    write(&mut writer, &Request::Stop).await?;
    while lines.next_line().await.is_ok_and(|line| line.is_some()) {}
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline && open(engine, false).await?.is_some() {
        sleep(Duration::from_millis(100)).await;
    }
    Ok(true)
}

type Connection = (Lines<BufReader<ReadHalf<NamedPipeClient>>>, WriteHalf<NamedPipeClient>);

async fn open(engine: &Engine, start: bool) -> Result<Option<Connection>> {
    let name = engine.pipe_name()?;
    let deadline = Instant::now() + PIPE_LIMIT;
    let mut spawned = false;
    loop {
        match ClientOptions::new().open(&name) {
            Ok(pipe) => {
                let server = windows::server_executable(&pipe)?;
                if !same_file(&server, &env::current_exe()?) {
                    bail!(
                        "{} {}",
                        tr("ống nối engine thuộc về chương trình khác:", "the engine pipe belongs to another program:"),
                        server.display()
                    );
                }
                let (reader, writer) = tokio::io::split(pipe);
                return Ok(Some((BufReader::new(reader).lines(), writer)));
            }
            Err(error) if error.raw_os_error() == Some(ERROR_PIPE_BUSY) => {}
            Err(error) if error.raw_os_error() == Some(ERROR_FILE_NOT_FOUND) => {
                if !start {
                    return Ok(None);
                }
                if !spawned {
                    spawn_supervisor()?;
                    spawned = true;
                }
            }
            Err(error) => return Err(error.into()),
        }
        if Instant::now() > deadline {
            bail!("{} {}s", tr("engine không trả lời sau", "the engine did not answer within"), PIPE_LIMIT.as_secs());
        }
        sleep(Duration::from_millis(30)).await;
    }
}

fn same_file(one: &std::path::Path, other: &std::path::Path) -> bool {
    match (one.canonicalize(), other.canonicalize()) {
        (Ok(one), Ok(other)) => one == other,
        _ => false,
    }
}

fn spawn_supervisor() -> Result<()> {
    windows::keep_standard_handles();
    let spawn = |flags: u32| {
        Command::new(env::current_exe()?)
            .args(["engine", "serve"])
            .current_dir(env::var_os("USERPROFILE").unwrap_or_default())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(flags)
            .spawn()
    };
    let detached = windows::DETACHED_PROCESS | windows::CREATE_NEW_PROCESS_GROUP;
    // Outliving the terminal needs to leave its job object; a terminal that forbids that still gets an engine.
    spawn(detached | windows::CREATE_BREAKAWAY_FROM_JOB)
        .or_else(|_| spawn(detached))
        .context(tr("không mở được engine chạy nền", "cannot start the background engine"))?;
    Ok(())
}

async fn write(writer: &mut WriteHalf<NamedPipeClient>, request: &Request) -> Result<()> {
    let mut line = serde_json::to_vec(request)?;
    line.push(b'\n');
    writer.write_all(&line).await?;
    Ok(())
}
