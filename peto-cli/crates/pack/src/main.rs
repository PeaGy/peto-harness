//! Compresses an engine folder into the archive that `peto` downloads.
//!
//! `cargo run --release -p pack -- <folder> <archive.tar.zst>`, or `-- --syntaxes` for the licences of the syntax definitions.
//!
//! Entries are sorted and carry no times or owners, so the same folder always gives the same bytes.
use std::{
    env,
    fs::{self, File},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};

/// Slow to write once, and as fast to read as any other level.
const LEVEL: i32 = 19;
/// 64 MB: what `peto` allows the archive to need while unpacking.
const WINDOW_LOG: u32 = 26;

fn main() -> Result<()> {
    let arguments: Vec<PathBuf> = env::args_os().skip(1).map(PathBuf::from).collect();
    if arguments == [Path::new("--syntaxes")] {
        println!("{}", two_face::acknowledgement::listing().to_md());
        return Ok(());
    }
    let [folder, archive] = arguments.as_slice() else { bail!("usage: pack <folder> <archive.tar.zst>") };
    let mut encoder = zstd::Encoder::new(File::create(archive)?, LEVEL)?;
    encoder.window_log(WINDOW_LOG)?;
    encoder.long_distance_matching(true)?;
    encoder.include_checksum(true)?;
    encoder.multithread(std::thread::available_parallelism().map_or(1, |count| count.get() as u32 / 2 + 1))?;
    let mut tar = tar::Builder::new(encoder);
    add(&mut tar, folder, Path::new(""))?;
    tar.into_inner()?.finish()?;
    println!("{:.1} MB", fs::metadata(archive)?.len() as f64 / 1e6);
    Ok(())
}

fn add<W: std::io::Write>(tar: &mut tar::Builder<W>, root: &Path, relative: &Path) -> Result<()> {
    let mut entries = fs::read_dir(root.join(relative))?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = relative.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            add(tar, root, &path)?;
            continue;
        }
        let file = File::open(entry.path()).with_context(|| path.display().to_string())?;
        let mut header = tar::Header::new_gnu();
        header.set_size(file.metadata()?.len());
        header.set_mode(0o644);
        // `append_data` writes forward slashes and the checksum.
        tar.append_data(&mut header, &path, file)?;
    }
    Ok(())
}
