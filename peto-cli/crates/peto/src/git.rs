//! Uncommitted changes of a project, read with the user's own `git`.
use std::{path::Path, process::Stdio};

use anyhow::{Context, Result, bail};
use tokio::{io::AsyncReadExt, process::Command};

use crate::lang::tr;

/// Enough for any diff a person reads; a generated file can be far larger.
const MAX_DIFF: u64 = 4 * 1024 * 1024;
const MAX_NEW_FILE: u64 = 256 * 1024;
const MAX_NEW_FILES: usize = 200;
/// The tree of an empty commit, for a repository without commits.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Change {
    pub path: String,
    pub new: bool,
    pub added: usize,
    pub removed: usize,
    pub lines: Vec<Line>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    /// Line number in the new file.
    Context(usize, String),
    Added(usize, String),
    /// Line number in the old file.
    Removed(usize, String),
    /// Lines were left out here.
    Gap,
    Note(String),
}

/// Changes since the last commit, staged or not, then files git does not track yet.
pub async fn changes(cwd: &str) -> Result<Vec<Change>> {
    let top = match git(cwd, &["rev-parse", "--show-toplevel"]).await {
        Ok(top) => top,
        Err(error) if error.root_cause().is::<std::io::Error>() => return Err(error),
        Err(_) => bail!("{}", tr("Thư mục này không nằm trong kho git.", "This folder is not in a git repository.")),
    };
    let top = top.trim();
    let base = if git(top, &["rev-parse", "--verify", "-q", "HEAD"]).await.is_ok() { "HEAD" } else { EMPTY_TREE };
    // A repository's own settings can name programs to run for a diff; looking at changes must not start them.
    let diff = ["-c", "core.fsmonitor=false", "-c", "core.quotepath=false", "diff", "--no-color", "--no-ext-diff"];
    let diff = git(top, &[&diff[..], &["--no-textconv", base, "--"]].concat()).await?;
    let mut changes = parse(&diff);
    let untracked = git(top, &["ls-files", "--others", "--exclude-standard", "-z"]).await?;
    let untracked: Vec<&str> = untracked.split('\0').filter(|path| !path.is_empty()).collect();
    for path in untracked.iter().take(MAX_NEW_FILES) {
        changes.push(new_file(top, path).await);
    }
    if untracked.len() > MAX_NEW_FILES {
        let text = format!("{} {}", untracked.len() - MAX_NEW_FILES, tr("tệp mới nữa", "more new files"));
        changes.push(Change { path: text, new: true, ..Change::default() });
    }
    Ok(changes)
}

async fn in_repository(cwd: &str) -> Result<()> {
    match git(cwd, &["rev-parse", "--show-toplevel"]).await {
        Ok(_) => Ok(()),
        Err(error) if error.root_cause().is::<std::io::Error>() => Err(error),
        Err(_) => bail!("{}", tr("Thư mục này không nằm trong kho git.", "This folder is not in a git repository.")),
    }
}

/// The installed git, such as `git version 2.47.1.windows.1`.
pub async fn version() -> Result<String> {
    Ok(git(".", &["--version"]).await?.trim().to_string())
}

/// Local branches other than the current one, to compare it with.
pub async fn branches(cwd: &str) -> Result<Vec<String>> {
    in_repository(cwd).await?;
    let listed = git(cwd, &["branch", "--format=%(HEAD) %(refname:short)"]).await?;
    Ok(listed
        .lines()
        .filter(|line| !line.starts_with('*'))
        .filter_map(|line| line.get(2..))
        .map(str::trim)
        .filter(|name| !name.is_empty() && !name.starts_with('('))
        .map(str::to_string)
        .collect())
}

/// The newest commits: short hash and subject.
pub async fn commits(cwd: &str) -> Result<Vec<(String, String)>> {
    in_repository(cwd).await?;
    let listed = git(cwd, &["log", "-n", "50", "--format=%h%x09%s"]).await?;
    Ok(listed
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .map(|(hash, subject)| (hash.to_string(), subject.to_string()))
        .collect())
}

async fn git(folder: &str, arguments: &[&str]) -> Result<String> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut child = Command::new("git")
        .args(["--no-optional-locks", "-C", folder])
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .kill_on_drop(true)
        .spawn()
        .context(tr("Máy chưa có git.", "git is not installed."))?;
    let mut output = vec![];
    child.stdout.take().context("no stdout")?.take(MAX_DIFF).read_to_end(&mut output).await?;
    // A longer output is cut; git then fails on the closed pipe, which is not an error here.
    let cut = output.len() as u64 == MAX_DIFF;
    if !child.wait().await?.success() && !cut {
        bail!("git {}", arguments.join(" "));
    }
    Ok(String::from_utf8_lossy(&output).into_owned())
}

async fn new_file(top: &str, path: &str) -> Change {
    let mut change = Change { path: path.into(), new: true, ..Change::default() };
    let file = Path::new(top).join(path);
    let size = tokio::fs::metadata(&file).await.map_or(0, |data| data.len());
    let bytes = if size > MAX_NEW_FILE { vec![] } else { tokio::fs::read(&file).await.unwrap_or_default() };
    if size > MAX_NEW_FILE || bytes.contains(&0) {
        let text = format!("{} KB, {}", size.div_ceil(1024), tr("không hiện nội dung", "not shown"));
        change.lines.push(Line::Note(text));
        return change;
    }
    let text = String::from_utf8_lossy(&bytes);
    change.lines = text.lines().enumerate().map(|(index, line)| Line::Added(index + 1, line.into())).collect();
    change.added = change.lines.len();
    change
}

/// Reads the output of `git diff`.
fn parse(diff: &str) -> Vec<Change> {
    let mut changes: Vec<Change> = vec![];
    // Next line numbers of the old and new file, and how many lines of each side the hunk still has.
    let (mut old, mut new) = (0, 0);
    let (mut old_left, mut new_left) = (0, 0);
    for line in diff.lines() {
        if old_left == 0 && new_left == 0 {
            if let Some(paths) = line.strip_prefix("diff --git ") {
                // `a/path b/path`; renames name the new path again below.
                let path = paths.rsplit_once(" b/").map_or(paths, |(_, path)| path);
                changes.push(Change { path: path.trim_end_matches('"').into(), ..Change::default() });
                continue;
            }
            let Some(change) = changes.last_mut() else { continue };
            if let Some(hunk) = line.strip_prefix("@@ -") {
                let (before, rest) = hunk.split_once(" +").unwrap_or_default();
                let after = rest.split_once(" @@").map_or(rest, |(after, _)| after);
                (old, old_left) = range(before);
                (new, new_left) = range(after);
                if !change.lines.is_empty() {
                    change.lines.push(Line::Gap);
                }
            } else if line.starts_with("new file") {
                change.new = true;
            } else if line.starts_with("deleted file") {
                change.lines.push(Line::Note(tr("đã xóa tệp", "file deleted").into()));
            } else if let Some(from) = line.strip_prefix("rename from ") {
                change.lines.push(Line::Note(format!("{} {from}", tr("đổi tên từ", "renamed from"))));
            } else if line.starts_with("Binary files") {
                change.lines.push(Line::Note(tr("tệp nhị phân", "binary file").into()));
            }
            continue;
        }
        let Some(change) = changes.last_mut() else { continue };
        let text = line.get(1..).unwrap_or_default().to_string();
        match line.as_bytes().first() {
            Some(b'+') => {
                change.lines.push(Line::Added(new, text));
                change.added += 1;
                (new, new_left) = (new + 1, new_left.saturating_sub(1));
            }
            Some(b'-') => {
                change.lines.push(Line::Removed(old, text));
                change.removed += 1;
                (old, old_left) = (old + 1, old_left.saturating_sub(1));
            }
            // "\ No newline at end of file"
            Some(b'\\') => {}
            _ => {
                change.lines.push(Line::Context(new, text));
                (old, old_left) = (old + 1, old_left.saturating_sub(1));
                (new, new_left) = (new + 1, new_left.saturating_sub(1));
            }
        }
    }
    changes
}

/// `12,3` is three lines from line 12; `12` is one.
fn range(text: &str) -> (usize, usize) {
    let (start, count) = text.split_once(',').unwrap_or((text, "1"));
    (start.parse().unwrap_or(0), count.parse().unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_hunks_with_line_numbers() {
        let diff = "diff --git a/src/a b.rs b/src/a b.rs\nindex 1..2 100644\n--- a/src/a b.rs\n+++ b/src/a b.rs\n\
                    @@ -3,3 +3,3 @@ fn main\n one\n-- two\n+++ hai\n three\n@@ -20 +20 @@\n-x\n+y\n\\ No newline at end of file\n\
                    diff --git a/old.bin b/old.bin\ndeleted file mode 100644\nBinary files a/old.bin and /dev/null differ\n";
        let changes = parse(diff);
        assert_eq!(changes.len(), 2);
        assert_eq!((changes[0].path.as_str(), changes[0].added, changes[0].removed), ("src/a b.rs", 2, 2));
        assert_eq!(
            changes[0].lines,
            [
                Line::Context(3, "one".into()),
                Line::Removed(4, "- two".into()),
                Line::Added(4, "++ hai".into()),
                Line::Context(5, "three".into()),
                Line::Gap,
                Line::Removed(20, "x".into()),
                Line::Added(20, "y".into()),
            ]
        );
        assert_eq!((changes[1].path.as_str(), changes[1].lines.len()), ("old.bin", 2));
    }

    #[tokio::test]
    async fn lists_changed_and_new_files_of_a_real_repository() {
        let folder = std::env::temp_dir().join(format!("peto-git-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.to_str().unwrap();
        assert!(changes(path).await.is_err());
        git(path, &["init", "-q"]).await.unwrap();
        std::fs::write(folder.join("một.txt"), "a\nb\n").unwrap();
        // No commit yet: everything is new.
        git(path, &["add", "."]).await.unwrap();
        let found = changes(path).await.unwrap();
        assert_eq!((found[0].path.as_str(), found[0].new, found[0].added), ("một.txt", true, 2));
        let author = ["-c", "user.name=a", "-c", "user.email=a@localhost", "-c", "commit.gpgsign=false"];
        git(path, &[&author[..], &["commit", "-qm", "x"]].concat()).await.unwrap();
        assert!(changes(path).await.unwrap().is_empty());
        std::fs::write(folder.join("một.txt"), "a\nc\n").unwrap();
        std::fs::write(folder.join("hai.bin"), [1, 0, 2]).unwrap();
        let found = changes(path).await.unwrap();
        assert_eq!((found[0].added, found[0].removed, found[1].new), (1, 1, true));
        assert!(matches!(&found[1].lines[..], [Line::Note(_)]));
        let _ = std::fs::remove_dir_all(&folder);
    }
}
