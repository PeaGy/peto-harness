//! The background engine: one supervised engine process per Harness home, shared by every `peto` window.
//!
//! `peto engine serve` (the supervisor) owns the engine child and a named pipe. A client attaches through the pipe, which
//! hands it the engine's loopback URL and counts it as a user for as long as the connection stays open. The URL carries
//! the engine's launch token, so it is never written to disk or to a log.
mod client;
mod supervisor;
#[cfg(windows)]
mod windows;

use std::{
    env, fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use crate::{install, lang::tr};

pub use client::{Attachment, attach, status, stop};
pub use supervisor::serve;

#[cfg(not(windows))]
compile_error!("peto supports Windows only for now: the background engine uses named pipes and job objects");

/// How long the engine outlives its last window, unless `PETO_ENGINE_IDLE_MINUTES` says otherwise.
const DEFAULT_IDLE_MINUTES: u64 = 30;

/// `engine.json`: how to run one installed engine. Relative paths resolve against the file's directory.
#[derive(Clone, Debug, Deserialize)]
struct Manifest {
    command: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    env: std::collections::BTreeMap<String, String>,
    /// `package.json` of the `@deepseek-ai/dsh` package inside the engine.
    anchor: String,
}

/// One engine installation together with the Harness home it runs on.
#[derive(Clone, Debug)]
pub struct Engine {
    manifest: Manifest,
    directory: PathBuf,
    manifest_path: PathBuf,
    home: PathBuf,
}

/// Request line a client sends after opening the pipe. Low-integrity processes cannot write to it, which keeps commands
/// running in the agent's sandbox from asking for the URL.
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
enum Request {
    Attach {
        environment: String,
    },
    Status,
    Stop,
    /// An attached window now shows this session.
    Session {
        id: String,
    },
}

/// Reply lines of the supervisor. An attached client receives a new line whenever the state changes.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
enum Reply {
    Starting,
    Ready { url: String, version: String, environment_differs: bool },
    Failed { message: String },
    Status(Status),
    Stopping,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Status {
    pub running: bool,
    pub version: String,
    pub windows: usize,
    pub uptime_seconds: u64,
    pub pid: u32,
}

impl Engine {
    /// Finds the engine this `peto` should run: `PETO_ENGINE` names an `engine.json`, otherwise it is the installed engine
    /// this program was built with.
    pub fn locate() -> Result<Engine> {
        let manifest_path = match (env::var_os("PETO_ENGINE"), install::ENGINE_ID) {
            (Some(path), _) => PathBuf::from(path),
            (None, Some(id)) => install::engine_folder(id)?.join("engine.json"),
            (None, None) => bail!("a development build needs PETO_ENGINE, the path of an engine.json"),
        };
        let text = fs::read_to_string(&manifest_path)
            .with_context(|| format!("{} {}", tr("không thấy engine ở", "no engine at"), manifest_path.display()))?;
        let manifest: Manifest = serde_json::from_str(&text)
            .with_context(|| format!("{} {}", tr("không đọc được", "cannot read"), manifest_path.display()))?;
        let directory = manifest_path.parent().unwrap_or(Path::new(".")).to_path_buf();
        Ok(Engine { manifest, directory, manifest_path, home: harness_home()? })
    }

    /// The command as configured: an absolute or relative file beside the manifest, else a program on `PATH`.
    fn program(&self) -> PathBuf {
        let local = self.directory.join(&self.manifest.command);
        if local.is_file() { local } else { PathBuf::from(&self.manifest.command) }
    }

    fn anchor(&self) -> PathBuf {
        self.directory.join(&self.manifest.anchor)
    }

    /// Windows sharing a home, an engine and a `peto` build share one background engine; anything else gets its own.
    fn pipe_name(&self) -> Result<String> {
        let mut hasher = DefaultHasher::new();
        let lower = |path: &Path| path.to_string_lossy().to_lowercase().replace('/', "\\");
        (lower(&self.home), lower(&self.manifest_path), lower(&env::current_exe()?), env!("CARGO_PKG_VERSION"))
            .hash(&mut hasher);
        // A replaced engine is a different engine even at the same path.
        fs::metadata(&self.manifest_path)?.modified()?.hash(&mut hasher);
        Ok(format!(r"\\.\pipe\peto-engine-{:016x}", hasher.finish()))
    }
}

/// The app's home, so both share sign-in, settings and sessions. An explicit `DSH_HOME` wins, as in the app.
pub fn harness_home() -> Result<PathBuf> {
    if let Some(home) = env::var_os("DSH_HOME").filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(home));
    }
    let profile = env::var_os("USERPROFILE")
        .ok_or_else(|| anyhow!("{}", tr("máy chưa đặt USERPROFILE", "USERPROFILE is not set")))?;
    Ok(PathBuf::from(profile).join(".peto-agent"))
}

/// `peto`'s own files, apart from the app's and the Python CLI's. `PETO_DATA_DIR` moves them.
pub fn data_directory() -> Result<PathBuf> {
    let directory = match (env::var_os("PETO_DATA_DIR"), env::var_os("LOCALAPPDATA")) {
        (Some(directory), _) => PathBuf::from(directory),
        (None, Some(local)) => PathBuf::from(local).join("PetoAgent").join("next"),
        (None, None) => bail!("{}", tr("máy chưa đặt LOCALAPPDATA", "LOCALAPPDATA is not set")),
    };
    fs::create_dir_all(&directory)?;
    Ok(directory)
}

fn idle_minutes() -> u64 {
    env::var("PETO_ENGINE_IDLE_MINUTES").ok().and_then(|value| value.parse().ok()).unwrap_or(DEFAULT_IDLE_MINUTES)
}
