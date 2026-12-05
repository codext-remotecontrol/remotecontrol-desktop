//! Persistent id -> public key + last_seen, one JSON file written atomically.

use std::collections::HashMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

const FILE: &str = "relay.json";
const DEBOUNCE: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Record {
    /// Base64 (standard, padded) Ed25519 public key that claimed the id.
    pub key: String,
    pub last_seen: Option<u64>,
}

#[derive(Default, Serialize, Deserialize)]
struct File {
    ids: HashMap<String, Record>,
}

pub(crate) enum Claim {
    Claimed,
    Known,
    Taken,
}

pub(crate) struct Store {
    path: Option<PathBuf>,
    data: Mutex<File>,
    dirty: Notify,
    write: tokio::sync::Mutex<()>,
}

impl Store {
    /// Opens `<dir>/relay.json`, or keeps everything in memory when `dir` is `None`.
    pub fn open(dir: Option<&Path>) -> io::Result<Arc<Self>> {
        let (path, data) = match dir {
            Some(dir) => {
                std::fs::create_dir_all(dir)?;
                let path = dir.join(FILE);
                let data = match std::fs::read(&path) {
                    Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| {
                        io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!("{}: {e}", path.display()),
                        )
                    })?,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => File::default(),
                    Err(e) => return Err(e),
                };
                (Some(path), data)
            }
            None => (None, File::default()),
        };
        Ok(Arc::new(Self {
            path,
            data: Mutex::new(data),
            dirty: Notify::new(),
            write: tokio::sync::Mutex::new(()),
        }))
    }

    pub fn get(&self, id: &str) -> Option<Record> {
        self.data.lock().ids.get(id).cloned()
    }

    /// Binds `id` to `key` if it is free. Sets last_seen on success.
    pub fn claim(&self, id: &str, key: &str, now: u64) -> Claim {
        let mut data = self.data.lock();
        let claim = match data.ids.get_mut(id) {
            Some(r) if r.key != key => return Claim::Taken,
            Some(r) => {
                r.last_seen = Some(now);
                Claim::Known
            }
            None => {
                data.ids.insert(
                    id.to_owned(),
                    Record {
                        key: key.to_owned(),
                        last_seen: Some(now),
                    },
                );
                Claim::Claimed
            }
        };
        drop(data);
        self.dirty.notify_one();
        claim
    }

    pub fn touch(&self, id: &str, now: u64) {
        if let Some(r) = self.data.lock().ids.get_mut(id) {
            r.last_seen = Some(now);
        }
        self.dirty.notify_one();
    }

    /// Writes the current state to disk (no-op in memory mode).
    pub async fn flush(&self) -> io::Result<()> {
        let Some(path) = self.path.clone() else {
            return Ok(());
        };
        let _guard = self.write.lock().await;
        let bytes = serde_json::to_vec(&*self.data.lock()).map_err(io::Error::other)?;
        tokio::task::spawn_blocking(move || write_atomic(&path, &bytes))
            .await
            .map_err(io::Error::other)?
    }

    /// Flushes changes in the background, at most once per second.
    pub async fn run_flusher(self: Arc<Self>) {
        if self.path.is_none() {
            return;
        }
        loop {
            self.dirty.notified().await;
            tokio::time::sleep(DEBOUNCE).await;
            if let Err(e) = self.flush().await {
                tracing::error!("writing the relay store failed: {e}");
            }
        }
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)?;
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        std::fs::File::open(dir)?.sync_all()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn persists_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(Some(dir.path())).unwrap();
        assert!(matches!(store.claim("123456789", "a", 1), Claim::Claimed));
        assert!(matches!(store.claim("123456789", "a", 2), Claim::Known));
        assert!(matches!(store.claim("123456789", "b", 3), Claim::Taken));
        store.touch("123456789", 5);
        store.flush().await.unwrap();
        assert!(!dir.path().join("relay.json.tmp").exists());

        let again = Store::open(Some(dir.path())).unwrap();
        let r = again.get("123456789").unwrap();
        assert_eq!(r.key, "a");
        assert_eq!(r.last_seen, Some(5));
        assert!(again.get("987654321").is_none());
    }

    #[test]
    fn refuses_corrupt_file() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE), b"{not json").unwrap();
        assert!(Store::open(Some(dir.path())).is_err());
    }
}
