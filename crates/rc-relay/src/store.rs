//! Persistent id -> public key + last_seen (UTC day), one JSON file written atomically by a background
//! flusher that commits all changes since its last write together.

use std::collections::HashMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, watch};

const FILE: &str = "relay.json";
/// Changes that arrive within this window go into the same write.
const GROUP_WINDOW: Duration = Duration::from_millis(100);
/// How long a new claim waits for its write before it is answered anyway.
const COMMIT_WAIT: Duration = Duration::from_secs(5);
const DAY_MS: u64 = 86_400_000;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Record {
    /// Base64 (standard, padded) Ed25519 public key that claimed the id.
    pub key: String,
    /// Unix ms of the start of the UTC day the host was last connected.
    pub last_seen: Option<u64>,
}

#[derive(Default, Serialize, Deserialize)]
struct File {
    ids: HashMap<String, Record>,
}

struct Data {
    file: File,
    /// Bumped on every change; the flusher publishes the version it wrote.
    version: u64,
}

pub(crate) enum Claim {
    /// Newly claimed; durable once [`Store::committed`] returns for this version.
    Claimed(u64),
    Known,
    Taken,
}

pub(crate) struct Store {
    path: Option<PathBuf>,
    data: Mutex<Data>,
    dirty: Notify,
    written: watch::Sender<u64>,
    write: tokio::sync::Mutex<()>,
}

/// Start of the UTC day of `ms`.
pub(crate) fn day(ms: u64) -> u64 {
    ms - ms % DAY_MS
}

impl Store {
    /// Opens `<dir>/relay.json`, or keeps everything in memory when `dir` is `None`.
    pub fn open(dir: Option<&Path>) -> io::Result<Arc<Self>> {
        let (path, file) = match dir {
            Some(dir) => {
                std::fs::create_dir_all(dir)?;
                let path = dir.join(FILE);
                let file = match std::fs::read(&path) {
                    Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| {
                        io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!("{}: {e}", path.display()),
                        )
                    })?,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => File::default(),
                    Err(e) => return Err(e),
                };
                (Some(path), file)
            }
            None => (None, File::default()),
        };
        Ok(Arc::new(Self {
            path,
            data: Mutex::new(Data { file, version: 0 }),
            dirty: Notify::new(),
            written: watch::channel(0).0,
            write: tokio::sync::Mutex::new(()),
        }))
    }

    pub fn get(&self, id: &str) -> Option<Record> {
        self.data.lock().file.ids.get(id).cloned()
    }

    pub fn last_seen(&self, id: &str) -> Option<u64> {
        self.data
            .lock()
            .file
            .ids
            .get(id)
            .and_then(|r| r.last_seen)
            .map(day)
    }

    /// Binds `id` to `key` if it is free. Sets last_seen on success.
    pub fn claim(&self, id: &str, key: &str, now_ms: u64) -> Claim {
        let today = Some(day(now_ms));
        let mut data = self.data.lock();
        let claim = match data.file.ids.get_mut(id) {
            Some(r) if r.key != key => return Claim::Taken,
            Some(r) if r.last_seen == today => return Claim::Known,
            Some(r) => {
                r.last_seen = today;
                Claim::Known
            }
            None => {
                data.file.ids.insert(
                    id.to_owned(),
                    Record {
                        key: key.to_owned(),
                        last_seen: today,
                    },
                );
                Claim::Claimed(0)
            }
        };
        data.version += 1;
        let version = data.version;
        drop(data);
        self.dirty.notify_one();
        match claim {
            Claim::Claimed(_) => Claim::Claimed(version),
            other => other,
        }
    }

    pub fn touch(&self, id: &str, now_ms: u64) {
        let today = Some(day(now_ms));
        let mut data = self.data.lock();
        match data.file.ids.get_mut(id) {
            Some(r) if r.last_seen != today => r.last_seen = today,
            _ => return,
        }
        data.version += 1;
        drop(data);
        self.dirty.notify_one();
    }

    /// Waits until the flusher has written `version` (at most a few seconds; in memory mode at once).
    pub async fn committed(&self, version: u64) {
        if self.path.is_none() {
            return;
        }
        let mut rx = self.written.subscribe();
        let _ = tokio::time::timeout(COMMIT_WAIT, rx.wait_for(|v| *v >= version)).await;
    }

    /// Writes the current state to disk (no-op in memory mode).
    pub async fn flush(&self) -> io::Result<()> {
        let Some(path) = self.path.clone() else {
            return Ok(());
        };
        let _guard = self.write.lock().await;
        let (snapshot, version) = {
            let data = self.data.lock();
            (data.file.ids.clone(), data.version)
        };
        tokio::task::spawn_blocking(move || {
            let bytes = serde_json::to_vec(&File { ids: snapshot }).map_err(io::Error::other)?;
            write_atomic(&path, &bytes)
        })
        .await
        .map_err(io::Error::other)??;
        self.written.send_if_modified(|v| {
            let newer = version > *v;
            if newer {
                *v = version;
            }
            newer
        });
        Ok(())
    }

    /// Writes changes in the background, grouping everything that arrives within [`GROUP_WINDOW`].
    pub async fn run_flusher(self: Arc<Self>) {
        if self.path.is_none() {
            return;
        }
        loop {
            self.dirty.notified().await;
            tokio::time::sleep(GROUP_WINDOW).await;
            if let Err(e) = self.flush().await {
                tracing::error!("writing the relay store failed: {e}");
                tokio::time::sleep(Duration::from_secs(1)).await;
                self.dirty.notify_one();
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

    const T: u64 = 1_796_498_338_085;

    #[tokio::test]
    async fn persists_atomically_with_group_commit() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(Some(dir.path())).unwrap();
        tokio::spawn(store.clone().run_flusher());
        let Claim::Claimed(v) = store.claim("123456789", "a", T) else {
            panic!()
        };
        let Claim::Claimed(w) = store.claim("223456789", "b", T) else {
            panic!()
        };
        assert!(matches!(store.claim("123456789", "a", T + 5), Claim::Known));
        assert!(matches!(store.claim("123456789", "b", T), Claim::Taken));
        store.committed(v.max(w)).await;
        assert!(!dir.path().join("relay.json.tmp").exists());

        let again = Store::open(Some(dir.path())).unwrap();
        let r = again.get("123456789").unwrap();
        assert_eq!(r.key, "a");
        assert_eq!(r.last_seen, Some(day(T)));
        assert_eq!(again.get("223456789").unwrap().key, "b");
        assert!(again.get("987654321").is_none());

        store.touch("123456789", T + DAY_MS);
        store.flush().await.unwrap();
        let again = Store::open(Some(dir.path())).unwrap();
        assert_eq!(again.last_seen("123456789"), Some(day(T + DAY_MS)));
    }

    #[test]
    fn last_seen_is_a_day() {
        let store = Store::open(None).unwrap();
        store.claim("123456789", "a", T);
        assert_eq!(store.last_seen("123456789"), Some(day(T)));
        assert_eq!(day(T) % DAY_MS, 0);
        assert!(T - day(T) < DAY_MS);
    }

    #[test]
    fn refuses_corrupt_file() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE), b"{not json").unwrap();
        assert!(Store::open(Some(dir.path())).is_err());
    }
}
