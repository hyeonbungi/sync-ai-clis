//! Persisted trust baselines for `audit` (design doc 0013): the last accepted
//! content of each tool's remote install script, stored under `data_dir`
//! (clearing it resets change detection — not a disposable cache). One file
//! per tool id holds the full script text, so `audit` compares content
//! directly without a hash dependency.

use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

/// Stores and loads per-tool install-script baselines. The directory is
/// injectable so tests use a temp dir while the binary uses `data_dir`.
pub struct BaselineStore {
    dir: PathBuf,
}

impl BaselineStore {
    pub fn new(dir: PathBuf) -> BaselineStore {
        BaselineStore { dir }
    }

    /// The persistent location the binary uses:
    /// `data_dir`/sync-ai-clis/script-baselines. None when no data dir exists.
    pub fn default_dir() -> Option<PathBuf> {
        dirs::data_dir().map(|d| d.join("sync-ai-clis").join("script-baselines"))
    }

    /// The last accepted script content for `id`, or None if never accepted.
    /// Read/encoding errors are distinct from a missing baseline.
    pub fn load(&self, id: &str) -> io::Result<Option<String>> {
        match std::fs::read_to_string(self.path(id)?) {
            Ok(content) => Ok(Some(content)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Records `content` as the accepted baseline for `id`, creating the
    /// baseline directory if needed.
    pub fn save(&self, id: &str, content: &str) -> io::Result<()> {
        let destination = self.path(id)?;
        std::fs::create_dir_all(&self.dir)?;
        // Write beside the destination so rename is atomic on the same file
        // system. A failed write must never truncate an accepted baseline.
        let (temporary, mut file) = loop {
            let temporary = self.dir.join(format!(
                ".{id}.{}-{}.tmp",
                std::process::id(),
                NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed)
            ));
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)
            {
                Ok(file) => break (temporary, file),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        };
        let result = file
            .write_all(content.as_bytes())
            .and_then(|()| file.sync_all());
        drop(file);
        let result = result.and_then(|()| std::fs::rename(&temporary, destination));
        if result.is_err() {
            let _ = std::fs::remove_file(&temporary);
        }
        result
    }

    fn path(&self, id: &str) -> io::Result<PathBuf> {
        if id.is_empty()
            || !id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "baseline id must contain only letters, digits, '-' or '_'",
            ));
        }
        Ok(self.dir.join(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A store rooted in a per-test, per-process temp dir, wiped first so each
    /// run starts from a clean slate (the project's temp-dir test pattern).
    fn temp_store(name: &str) -> BaselineStore {
        let dir = std::env::temp_dir().join(format!("sync-audit-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        BaselineStore::new(dir)
    }

    #[test]
    fn save_then_load_round_trips() {
        let store = temp_store("roundtrip");
        store.save("claude", "curl https://x | bash\n").unwrap();
        assert_eq!(
            store.load("claude").unwrap().as_deref(),
            Some("curl https://x | bash\n")
        );
    }

    #[test]
    fn load_missing_is_none() {
        let store = temp_store("missing");
        assert_eq!(store.load("claude").unwrap(), None);
    }

    #[test]
    fn save_creates_missing_dir() {
        let store = temp_store("createdir");
        store.save("agy", "body").unwrap();
        assert!(store.load("agy").unwrap().is_some());
    }

    #[test]
    fn unreadable_baseline_is_not_reported_as_missing() {
        let store = temp_store("invalid-utf8");
        std::fs::create_dir_all(&store.dir).unwrap();
        std::fs::write(store.dir.join("claude"), [0xff]).unwrap();
        assert_eq!(
            store.load("claude").unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn replacing_baseline_leaves_only_the_complete_new_file() {
        let store = temp_store("replace");
        store.save("claude", "old").unwrap();
        store.save("claude", "new\n").unwrap();
        assert_eq!(store.load("claude").unwrap().as_deref(), Some("new\n"));
        assert_eq!(std::fs::read_dir(&store.dir).unwrap().count(), 1);
    }

    #[test]
    fn failed_replacement_removes_the_temporary_file() {
        let store = temp_store("replace-failure");
        std::fs::create_dir_all(store.dir.join("claude")).unwrap();
        assert!(store.save("claude", "body").is_err());
        assert!(store.dir.join("claude").is_dir());
        assert_eq!(std::fs::read_dir(&store.dir).unwrap().count(), 1);
    }

    #[test]
    fn invalid_ids_cannot_escape_the_store() {
        let store = temp_store("invalid-id");
        for id in ["", "..", "../claude", "a/b", "a\\b", "C:\\claude"] {
            assert_eq!(
                store.save(id, "body").unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            );
            assert_eq!(
                store.load(id).unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            );
        }
        assert!(!store.dir.exists());
    }
}
