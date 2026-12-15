//! Reuse of an unused session.
//!
//! The engine needs a session before a prompt can mention files or change permissions, so every window opens one. A window
//! that closes without a message would leave an empty session behind each time. The last unused one per folder is
//! remembered and offered again; a lock file keeps two open windows from sharing it.
use std::{
    fs::{self, File, OpenOptions},
    hash::{DefaultHasher, Hash, Hasher},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

use crate::engine::data_directory;

#[derive(Default)]
pub struct Blank {
    /// Open while this window owns the folder's unused session.
    lock: Option<File>,
    record: Option<PathBuf>,
}

impl Blank {
    /// The unused session of this folder, when no other window has it.
    pub fn claim(&mut self, cwd: &str) -> Option<String> {
        self.claim_in(&data_directory().ok()?.join("blank"), cwd)
    }

    fn claim_in(&mut self, directory: &Path, cwd: &str) -> Option<String> {
        self.lock = None;
        self.record = None;
        fs::create_dir_all(directory).ok()?;
        let mut hasher = DefaultHasher::new();
        cwd.to_lowercase().hash(&mut hasher);
        let record = directory.join(format!("{:016x}", hasher.finish()));
        // No sharing: a second window fails to open the file until this one closes it.
        let lock = record.with_extension("lock");
        self.lock = OpenOptions::new().write(true).create(true).truncate(false).share_mode(0).open(lock).ok();
        self.lock.as_ref()?;
        let id = fs::read_to_string(&record).ok().filter(|id| !id.is_empty());
        self.record = Some(record);
        id
    }

    /// Remembers the session this window opened for the folder.
    pub fn hold(&mut self, id: &str) {
        if let Some(record) = &self.record {
            let _ = fs::write(record, id);
        }
    }

    /// Whether the open session is still this folder's unused one.
    pub fn holds(&self) -> bool {
        self.record.is_some()
    }

    /// The session has a message now, or another was opened.
    pub fn release(&mut self) {
        if let Some(record) = self.record.take() {
            let _ = fs::remove_file(record);
        }
        self.lock = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_window_at_a_time_reuses_the_unused_session() {
        let directory = std::env::temp_dir().join(format!("peto-blank-{}", std::process::id()));
        let mut first = Blank::default();
        assert_eq!(first.claim_in(&directory, "C:\\a"), None);
        first.hold("s1");

        let mut second = Blank::default();
        assert_eq!(second.claim_in(&directory, "C:\\a"), None);
        second.hold("s2");

        drop(first);
        assert_eq!(second.claim_in(&directory, "c:\\A"), Some("s1".into()));
        second.release();
        assert_eq!(second.claim_in(&directory, "C:\\a"), None);
        drop(second);
        fs::remove_dir_all(directory).unwrap();
    }
}
