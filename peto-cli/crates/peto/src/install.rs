//! Installing and updating.
//!
//! A release is one program and one engine, and the program knows the id of its engine from the build. An update puts the
//! new engine beside the old one first and then swaps the program, so a window never runs with the wrong engine and an
//! update that stops halfway changes nothing. Programs and engines still in use are removed by a later start.
//!
//! `peto` was the Python CLI before 1.0.0, and this program was tried out as `peto-moi`. Taking the name over keeps the
//! Python CLI as `peto-cu`, with its conversations; `peto-moi` only opens `peto` from then on.
//!
//! ```text
//! %LOCALAPPDATA%\PetoAgent\bin\peto.exe
//!                       \sessions\   conversations of the Python CLI
//! %LOCALAPPDATA%\PetoAgent\next\engine\<id>\   engine.json and the engine
//!                              \engine\<id>.lock   open while a supervisor runs that engine
//!                              \downloads\   unfinished downloads, continued by the next try
//!                              \old\   replaced programs
//! ```
use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use futures_util::StreamExt;
use reqwest::{StatusCode, Url, header::RANGE};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{app::VERSION, engine::data_directory, lang::tr};

/// The engine this program was built with; absent in development builds, which name one with `PETO_ENGINE`.
pub const ENGINE_ID: Option<&str> = option_env!("PETO_ENGINE_ID");
/// The installed command.
const PROGRAM: &str = "peto.exe";
/// The command while 1.0.0 was tried out.
const TRIAL: &str = "peto-moi.exe";
/// The Python CLI after this program took its name.
const PYTHON: &str = "peto-cu.exe";
/// The Python CLI's launcher has about 100 kB, this program more than 10 MB.
const LARGEST_LAUNCHER: u64 = 1_000_000;

const DEFAULT_SERVER: &str = "https://peto.peagy.com";
const RELEASE_PATH: &str = "/api/agent/cli/release";
/// Matches the window the archive was packed with.
const WINDOW_LOG: u32 = 26;
const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
const FILE_SHARE_READ: u32 = 1;

/// The newest release, as the server or a release folder describes it.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Release {
    pub version: String,
    peto: Asset,
    engine: EngineAsset,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct Asset {
    /// Address on the web, or the file's name in a release folder.
    url: String,
    size: u64,
    sha256: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct EngineAsset {
    id: String,
    #[serde(flatten)]
    asset: Asset,
}

pub enum Source {
    Server(Url),
    /// A folder written by `scripts/build-release.mjs`.
    Folder(PathBuf),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Progress {
    Download { engine: bool, done: u64, total: u64 },
    Unpack,
}

impl Progress {
    pub fn text(&self) -> String {
        match self {
            Progress::Download { engine, done, total } => {
                let what = if *engine {
                    tr("Tải engine", "Downloading the engine")
                } else {
                    tr("Tải peto", "Downloading peto")
                };
                let percent = (*done * 100).checked_div(*total).unwrap_or(0);
                format!("{what} · {percent}% / {} MB", total.div_ceil(1_000_000))
            }
            Progress::Unpack => tr("Bung engine", "Unpacking the engine").into(),
        }
    }
}

impl Source {
    /// Peto's server. `PETO_SERVER` names another one, which must use HTTPS unless it runs on this computer.
    pub fn server() -> Result<Source> {
        let address = env::var("PETO_SERVER").unwrap_or_else(|_| DEFAULT_SERVER.into());
        let url = Url::parse(&address).with_context(|| address.clone())?;
        ensure!(allowed(&url), "{} {address}", tr("địa chỉ phải là https:", "the address must use https:"));
        Ok(Source::Server(url))
    }

    /// The newest release, or `None` when none is published.
    pub async fn release(&self) -> Result<Option<Release>> {
        let release: Release = match self {
            Source::Server(server) => {
                let reply = client()?.get(server.join(RELEASE_PATH)?).timeout(Duration::from_secs(20)).send().await?;
                let value: serde_json::Value = reply.error_for_status()?.json().await?;
                if value["available"] != true {
                    return Ok(None);
                }
                serde_json::from_value(value)?
            }
            Source::Folder(folder) => serde_json::from_slice(&fs::read(folder.join("peto-cli.json"))?)?,
        };
        // Both become file names.
        let plain = |text: &str| {
            !text.is_empty()
                && !text.contains("..")
                && text.chars().all(|c| c.is_ascii_alphanumeric() || ".-+_".contains(c))
        };
        ensure!(plain(&release.version) && plain(&release.engine.id), "unexpected release description");
        for asset in [&release.peto, &release.engine.asset] {
            let hexadecimal = asset.sha256.len() == 64 && asset.sha256.chars().all(|c| c.is_ascii_hexdigit());
            ensure!(hexadecimal, "unexpected release description");
        }
        Ok(Some(release))
    }
}

fn allowed(url: &Url) -> bool {
    url.scheme() == "https" || (url.scheme() == "http" && matches!(url.host_str(), Some("127.0.0.1" | "localhost")))
}

fn client() -> Result<reqwest::Client> {
    let redirects = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() > 5 || !allowed(attempt.url()) { attempt.stop() } else { attempt.follow() }
    });
    let builder = reqwest::Client::builder().redirect(redirects).connect_timeout(Duration::from_secs(20));
    // A stalled download fails instead of waiting forever; the next try continues it.
    Ok(builder.read_timeout(Duration::from_secs(60)).user_agent(concat!("peto/", env!("CARGO_PKG_VERSION"))).build()?)
}

pub fn engine_folder(id: &str) -> Result<PathBuf> {
    Ok(data_directory()?.join("engine").join(id))
}

/// Whether the engine this program was built with is on this computer. Development builds bring their own.
pub fn has_engine() -> bool {
    env::var_os("PETO_ENGINE").is_some()
        || ENGINE_ID.is_none_or(|id| engine_folder(id).is_ok_and(|folder| folder.join("engine.json").is_file()))
}

/// Where the installed program lives.
pub fn program_path() -> Result<PathBuf> {
    let data = data_directory()?;
    Ok(data.parent().unwrap_or(&data).join("bin").join(PROGRAM))
}

fn is_python(program: &Path) -> bool {
    fs::metadata(program).is_ok_and(|data| data.len() < LARGEST_LAUNCHER)
}

/// Whether the Python CLI is still here under its new name.
pub fn keeps_python() -> bool {
    program_path().is_ok_and(|program| program.with_file_name(PYTHON).is_file())
}

/// Whether this id names a conversation of the Python CLI. Its `/update` opens the new `peto` with one.
pub fn is_python_conversation(id: &str) -> bool {
    let plain = !id.is_empty() && id.chars().all(|c| c.is_ascii_hexdigit());
    plain && data_directory().is_ok_and(|data| data.with_file_name("sessions").join(id).exists())
}

/// Whether this program runs as the trial command, where the trial's own `/update` puts it. It takes the name `peto`
/// then, and the caller opens that instead: two programs would start two engines.
pub fn runs_as_trial() -> Result<bool> {
    let (own, target) = (env::current_exe()?, program_path()?);
    if !same_file(&own, &target.with_file_name(TRIAL)) {
        return Ok(false);
    }
    if !target.is_file() || is_python(&target) {
        replace(&copied(&own)?, &target)?;
    }
    Ok(true)
}

/// A copy that `replace` can move into place.
fn copied(program: &Path) -> Result<PathBuf> {
    let folder = data_directory()?.join("downloads");
    fs::create_dir_all(&folder)?;
    let copy = folder.join(format!("{}.exe", uuid::Uuid::new_v4()));
    fs::copy(program, &copy)?;
    Ok(copy)
}

/// What an installation did.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Current(String),
    Installed(String),
}

/// Brings the installed program and engine to the newest release, or installs them.
pub async fn install(source: &Source, progress: impl Fn(Progress) + Send + Sync + 'static) -> Result<Outcome> {
    let progress = std::sync::Arc::new(progress);
    let release = source
        .release()
        .await
        .context(tr("Không hỏi được bản mới", "Cannot ask for the newest version"))?
        .ok_or_else(|| anyhow!("{}", tr("Chưa có bản phát hành nào.", "Nothing has been released yet.")))?;
    let target = program_path()?;
    let engine = engine_folder(&release.engine.id)?;
    let placed = target.is_file() && env::current_exe().is_ok_and(|own| same_file(&own, &target));
    let newer = is_newer(&release.version, VERSION);
    if placed && !newer && has_engine() {
        return Ok(Outcome::Current(VERSION.into()));
    }

    let _lock = exclusive(&data_directory()?.join("install.lock"))
        .ok_or_else(|| anyhow!("{}", tr("Đang có một lần cài khác chạy.", "Another installation is running.")))?;
    if !engine.join("engine.json").is_file() {
        let report = progress.clone();
        let archive = fetch(source, &release.engine.asset, move |done, total| {
            report(Progress::Download { engine: true, done, total })
        })
        .await?;
        progress(Progress::Unpack);
        let (from, to, id) = (archive.clone(), engine.clone(), release.engine.id.clone());
        tokio::task::spawn_blocking(move || unpack(&from, &to, &id)).await??;
        let _ = fs::remove_file(archive);
    }
    if !placed || newer {
        let report = progress.clone();
        let program =
            fetch(source, &release.peto, move |done, total| report(Progress::Download { engine: false, done, total }))
                .await?;
        replace(&program, &target)?;
        // A trial left beside it would keep its own version and start a second engine.
        let trial = target.with_file_name(TRIAL);
        if trial.is_file() {
            replace(&copied(&target)?, &trial)?;
        }
    }
    Ok(Outcome::Installed(release.version))
}

/// Versions compare as semantic versions, so `1.0.0-dev.10` follows `1.0.0-dev.9` and `1.0.0` follows both.
fn is_newer(offered: &str, current: &str) -> bool {
    match (semver::Version::parse(offered), semver::Version::parse(current)) {
        (Ok(offered), Ok(current)) => offered > current,
        _ => false,
    }
}

/// Brings one file of the release here and checks it. A download that stopped continues where it ended.
async fn fetch(source: &Source, asset: &Asset, progress: impl Fn(u64, u64)) -> Result<PathBuf> {
    let folder = data_directory()?.join("downloads");
    fs::create_dir_all(&folder)?;
    let path = folder.join(asset.sha256.to_lowercase());
    // The program that installs is usually the one to install.
    if let Ok(own) = env::current_exe()
        && fs::metadata(&own).is_ok_and(|data| data.len() == asset.size)
        && hash(&own)? == asset.sha256.to_lowercase()
    {
        fs::copy(own, &path)?;
        return Ok(path);
    }
    match source {
        Source::Folder(from) => drop(fs::copy(from.join(&asset.url), &path).with_context(|| asset.url.clone())?),
        Source::Server(_) => download(asset, &path, progress).await?,
    }
    let (checked, expected) = (path.clone(), asset.sha256.to_lowercase());
    let actual = tokio::task::spawn_blocking(move || hash(&checked)).await??;
    if actual != expected {
        // Continuing a damaged file would never succeed.
        let _ = fs::remove_file(&path);
        bail!("{}", tr("Tệp tải về không khớp mã kiểm. Thử lại nhé.", "The download is damaged. Try again."));
    }
    Ok(path)
}

async fn download(asset: &Asset, path: &Path, progress: impl Fn(u64, u64)) -> Result<()> {
    let url = Url::parse(&asset.url)?;
    ensure!(allowed(&url), "{} {url}", tr("địa chỉ phải là https:", "the address must use https:"));
    let mut have = fs::metadata(path).map_or(0, |data| data.len());
    if have == asset.size {
        return Ok(());
    }
    if have > asset.size {
        have = 0;
    }
    let mut request = client()?.get(url);
    if have > 0 {
        request = request.header(RANGE, format!("bytes={have}-"));
    }
    let reply = request.send().await?.error_for_status()?;
    if reply.status() != StatusCode::PARTIAL_CONTENT {
        have = 0;
    }
    let mut file = OpenOptions::new().create(true).append(have > 0).write(true).truncate(have == 0).open(path)?;
    let mut body = reply.bytes_stream();
    let mut shown = Instant::now();
    progress(have, asset.size);
    while let Some(bytes) = body.next().await {
        // The cause is only the library's way of saying so.
        let Ok(bytes) = bytes else {
            bail!(
                "{}",
                tr(
                    "Đứt kết nối khi đang tải. Chạy lại sẽ tải tiếp.",
                    "The download stopped; run it again to continue."
                )
            )
        };
        file.write_all(&bytes)?;
        have += bytes.len() as u64;
        ensure!(have <= asset.size, "the server sent more than the release describes");
        if shown.elapsed() > Duration::from_millis(150) {
            progress(have, asset.size);
            shown = Instant::now();
        }
    }
    progress(have, asset.size);
    Ok(())
}

fn hash(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut block = vec![0u8; 1 << 20];
    loop {
        let count = file.read(&mut block)?;
        if count == 0 {
            return Ok(hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect());
        }
        hasher.update(&block[..count]);
    }
}

/// Unpacks beside the final folder and renames, so the folder exists only when it is complete.
fn unpack(archive: &Path, folder: &Path, id: &str) -> Result<()> {
    let partial = folder.with_file_name(format!("{id}.partial"));
    if partial.exists() {
        fs::remove_dir_all(&partial)?;
    }
    fs::create_dir_all(&partial)?;
    let mut decoder = zstd::Decoder::new(File::open(archive)?)?;
    decoder.window_log_max(WINDOW_LOG)?;
    let mut archive = tar::Archive::new(decoder);
    // The archive dates every file 1970 so that it is reproducible; cleaners of old files must not mistake the engine for one.
    archive.set_preserve_mtime(false);
    for entry in archive.entries()? {
        let mut entry = entry?;
        ensure!(entry.header().entry_type().is_file(), "unexpected entry in the engine archive");
        // Refuses paths that leave the folder.
        ensure!(entry.unpack_in(&partial)?, "unexpected path in the engine archive");
    }
    let description: serde_json::Value = serde_json::from_slice(&fs::read(partial.join("engine.json"))?)?;
    ensure!(description["id"] == id, "the engine archive holds another engine");
    if folder.exists() {
        fs::remove_dir_all(folder)?;
    }
    patiently(|| fs::rename(&partial, folder))?;
    Ok(())
}

/// Puts the new program in place. Windows lets a running program be renamed, not overwritten. The Python CLI only makes room.
fn replace(program: &Path, target: &Path) -> Result<()> {
    fs::create_dir_all(target.parent().context("no folder")?)?;
    let python = target.with_file_name(PYTHON);
    let aside = if is_python(target) && !python.exists() {
        python
    } else {
        data_directory()?.join("old").join(format!("{}.exe", uuid::Uuid::new_v4()))
    };
    let existed = target.exists();
    if existed {
        fs::create_dir_all(aside.parent().context("no folder")?)?;
        patiently(|| fs::rename(target, &aside))?;
    }
    if let Err(error) = patiently(|| fs::rename(program, target)) {
        if existed {
            let _ = fs::rename(&aside, target);
        }
        return Err(error).with_context(|| target.display().to_string());
    }
    Ok(())
}

/// Antivirus software opens new files for a moment, and a rename then fails.
fn patiently(work: impl Fn() -> std::io::Result<()>) -> std::io::Result<()> {
    let mut result = work();
    for _ in 0..20 {
        if result.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
        result = work();
    }
    result
}

fn same_file(one: &Path, other: &Path) -> bool {
    matches!((one.canonicalize(), other.canonicalize()), (Ok(one), Ok(other)) if one == other)
}

/// Holds a file that nobody else may open meanwhile.
fn exclusive(path: &Path) -> Option<File> {
    OpenOptions::new().write(true).create(true).truncate(false).share_mode(0).open(path).ok()
}

/// Marks an installed engine as in use. Several supervisors, one per Harness home, can hold it together.
pub fn hold_engine(manifest: &Path) -> Option<File> {
    let folder = manifest.parent()?;
    let lock = folder.with_file_name(format!("{}.lock", folder.file_name()?.to_str()?));
    let installed = folder.parent()? == data_directory().ok()?.join("engine");
    if !installed {
        return None;
    }
    let _ = OpenOptions::new().write(true).create_new(true).open(&lock);
    OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(lock).ok()
}

/// Removes programs and engines that an update replaced and nobody uses any more. Failures wait for the next start.
pub fn clean_up() {
    let (Some(current), Ok(data)) = (ENGINE_ID, data_directory()) else { return };
    let Some(_lock) = exclusive(&data.join("install.lock")) else { return };
    for program in entries(&data.join("old")) {
        let _ = fs::remove_file(program);
    }
    // A download that nobody continued within a month.
    for file in entries(&data.join("downloads")) {
        let age = fs::metadata(&file).and_then(|data| data.modified()).ok().and_then(|time| time.elapsed().ok());
        if age.is_some_and(|age| age > Duration::from_secs(30 * 24 * 60 * 60)) {
            let _ = fs::remove_file(file);
        }
    }
    for folder in entries(&data.join("engine")).into_iter().filter(|path| path.is_dir()) {
        let Some(name) = folder.file_name().and_then(|name| name.to_str()) else { continue };
        if name == current {
            continue;
        }
        let lock = folder.with_file_name(format!("{name}.lock"));
        let Some(held) = exclusive(&lock) else { continue };
        // Renamed first: a half-removed engine must never look installed.
        let removed =
            if name.ends_with(".partial") { folder.clone() } else { folder.with_file_name(format!("{name}.partial")) };
        if removed == folder || fs::rename(&folder, &removed).is_ok() {
            let _ = fs::remove_dir_all(removed);
        }
        drop(held);
        let _ = fs::remove_file(lock);
    }
}

fn entries(folder: &Path) -> Vec<PathBuf> {
    fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()).collect()
}

#[derive(Default, Deserialize, Serialize)]
struct Checked {
    at: u64,
    version: String,
}

/// A version newer than this one, asked from the server a few times a day. Installed programs only.
pub async fn newer_version() -> Option<String> {
    if ENGINE_ID.is_none() || env::var_os("PETO_NO_UPDATE_CHECK").is_some() {
        return None;
    }
    let file = data_directory().ok()?.join("update.json");
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).ok()?.as_secs();
    let mut checked: Checked =
        fs::read(&file).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
    if now.abs_diff(checked.at) > CHECK_EVERY.as_secs() {
        let version = Source::server().ok()?.release().await.ok()?.map(|release| release.version).unwrap_or_default();
        checked = Checked { at: now, version };
        let _ = fs::write(&file, serde_json::to_vec(&checked).ok()?);
    }
    is_newer(&checked.version, VERSION).then_some(checked.version)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        assert!(is_newer("1.0.0-dev.10", "1.0.0-dev.9"));
        assert!(is_newer("1.0.0", "1.0.0-dev.10"));
        assert!(!is_newer("1.0.0-dev.9", "1.0.0-dev.9"));
        assert!(!is_newer("không phải bản", "1.0.0"));
    }

    #[test]
    fn only_https_or_this_computer() {
        let allows = |address: &str| allowed(&Url::parse(address).unwrap());
        assert!(allows("https://peto.peagy.com") && allows("http://127.0.0.1:8000"));
        assert!(!allows("http://peto.peagy.com") && !allows("http://127.0.0.1.evil.vn") && !allows("file:///c:/a"));
    }

    fn archive(folder: &Path, entries: &[(&str, &[u8])]) -> PathBuf {
        let path = folder.join("engine.tar.zst");
        let mut tar = tar::Builder::new(zstd::Encoder::new(File::create(&path).unwrap(), 1).unwrap());
        for (name, bytes) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            // `append_data` refuses `..`, which an attacker's archive would not.
            header.as_gnu_mut().unwrap().name[..name.len()].copy_from_slice(name.as_bytes());
            header.set_cksum();
            tar.append(&header, *bytes).unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap();
        path
    }

    #[test]
    fn unpacks_a_complete_engine_only() {
        let root = env::temp_dir().join(format!("peto-install-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let folder = root.join("e-1");

        let good = archive(&root, &[("engine.json", br#"{"id":"e-1"}"#), ("resources/a.txt", b"a")]);
        unpack(&good, &folder, "e-1").unwrap();
        assert_eq!(fs::read(folder.join("resources/a.txt")).unwrap(), b"a");
        assert!(!root.join("e-1.partial").exists());

        assert!(unpack(&good, &root.join("e-2"), "e-2").is_err(), "another engine");
        let escaping = archive(&root, &[("engine.json", br#"{"id":"e-3"}"#), ("../../outside.txt", b"a")]);
        assert!(unpack(&escaping, &root.join("e-3"), "e-3").is_err());
        assert!(!root.parent().unwrap().join("outside.txt").exists());
        fs::write(&good, &fs::read(&good).unwrap()[..40]).unwrap();
        assert!(unpack(&good, &root.join("e-4"), "e-4").is_err(), "a cut archive");
        assert!(!root.join("e-2").exists() && !root.join("e-3").exists() && !root.join("e-4").exists());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_python_cli_keeps_working_under_another_name() {
        let bin = env::temp_dir().join(format!("peto-bin-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&bin).unwrap();
        let (target, python, new) = (bin.join(PROGRAM), bin.join(PYTHON), bin.join("new.exe"));
        fs::write(&target, b"python").unwrap();
        fs::write(&new, vec![1; LARGEST_LAUNCHER as usize]).unwrap();
        replace(&new, &target).unwrap();
        assert_eq!(fs::read(&python).unwrap(), b"python");
        // So the next update does not put this program there.
        assert!(!is_python(&target));
        fs::remove_dir_all(&bin).unwrap();
    }

    #[test]
    fn an_engine_in_use_cannot_be_taken() {
        let lock = env::temp_dir().join(format!("peto-lock-{}", uuid::Uuid::new_v4()));
        File::create(&lock).unwrap();
        let hold = || OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(&lock);
        let (first, second) = (hold().unwrap(), hold().unwrap());
        assert!(exclusive(&lock).is_none());
        drop((first, second));
        assert!(exclusive(&lock).is_some());
        fs::remove_file(&lock).unwrap();
    }
}
