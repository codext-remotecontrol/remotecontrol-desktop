//! Device identity (id + Ed25519 key) and the viewer's pinned host keys, persisted in the app's data directory.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use parking_lot::Mutex;
use rc_proto::IdentityKey;
use serde::{Deserialize, Serialize};

const IDENTITY_FILE: &str = "identity.json";
const KNOWN_HOSTS_FILE: &str = "known_hosts.json";

#[derive(Serialize, Deserialize)]
struct IdentityFile {
    id: String,
    key: String,
}

/// This device's 9-digit id and long-term identity key. Cheap to clone; the id can change (see
/// [`Identity::regenerate_id`]) and every clone sees the change.
#[derive(Clone)]
pub struct Identity {
    inner: Arc<Mutex<IdentityState>>,
    path: Option<PathBuf>,
}

struct IdentityState {
    id: String,
    key: IdentityKey,
}

impl std::fmt::Debug for Identity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = self.inner.lock();
        write!(f, "Identity({}, {:?})", s.id, s.key)
    }
}

impl Identity {
    /// Loads `identity.json` from `data_dir`, or creates a fresh id and key and saves them (mode 0600 on Unix).
    pub fn load_or_create(data_dir: &Path) -> std::io::Result<Self> {
        std::fs::create_dir_all(data_dir)?;
        let path = data_dir.join(IDENTITY_FILE);
        if let Ok(bytes) = std::fs::read(&path) {
            match Self::parse(&bytes) {
                Some((id, key)) => {
                    return Ok(Self {
                        inner: Arc::new(Mutex::new(IdentityState { id, key })),
                        path: Some(path),
                    });
                }
                None => {
                    tracing::warn!(path = %path.display(), "identity file unreadable, creating a new identity")
                }
            }
        }
        let me = Self {
            inner: Arc::new(Mutex::new(IdentityState {
                id: rc_proto::id::generate_id(),
                key: IdentityKey::generate(),
            })),
            path: Some(path),
        };
        me.save()?;
        Ok(me)
    }

    /// An identity that lives only in memory (tests, `rc-cli` without `--data`).
    pub fn ephemeral() -> Self {
        Self {
            inner: Arc::new(Mutex::new(IdentityState {
                id: rc_proto::id::generate_id(),
                key: IdentityKey::generate(),
            })),
            path: None,
        }
    }

    /// An in-memory identity with a given id and key.
    pub fn from_parts(id: String, key: IdentityKey) -> Self {
        Self {
            inner: Arc::new(Mutex::new(IdentityState { id, key })),
            path: None,
        }
    }

    fn parse(bytes: &[u8]) -> Option<(String, IdentityKey)> {
        let f: IdentityFile = serde_json::from_slice(bytes).ok()?;
        let id = rc_proto::id::normalize_id(&f.id)?;
        let key: [u8; 32] = B64.decode(f.key.trim()).ok()?.try_into().ok()?;
        Some((id, IdentityKey::from_bytes(&key)))
    }

    pub fn id(&self) -> String {
        self.inner.lock().id.clone()
    }

    /// The folder the identity is saved in (`None` for an in-memory identity).
    pub fn data_dir(&self) -> Option<&Path> {
        self.path.as_deref().and_then(Path::parent)
    }

    pub fn key(&self) -> IdentityKey {
        self.inner.lock().key.clone()
    }

    pub fn public_key(&self) -> [u8; 32] {
        self.inner.lock().key.public()
    }

    pub fn fingerprint(&self) -> String {
        rc_proto::keys::fingerprint(&self.public_key())
    }

    /// Picks a new random id (keeping the key) and saves it. Used when the relay answers `id_taken`.
    pub fn regenerate_id(&self) -> std::io::Result<String> {
        let id = {
            let mut s = self.inner.lock();
            let mut id = rc_proto::id::generate_id();
            while id == s.id {
                id = rc_proto::id::generate_id();
            }
            s.id = id.clone();
            id
        };
        self.save()?;
        Ok(id)
    }

    fn save(&self) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let body = {
            let s = self.inner.lock();
            serde_json::to_vec_pretty(&IdentityFile {
                id: s.id.clone(),
                key: B64.encode(s.key.to_bytes()),
            })
            .map_err(std::io::Error::other)?
        };
        write_private(path, &body)
    }
}

/// Writes a file atomically (temp file + rename), readable only by the current user on Unix.
pub(crate) fn write_private(path: &Path, body: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        f.write_all(body)?;
        f.sync_all()?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::rename(&tmp, path)
}

/// Host keys the viewer pinned per device id (trust on first use).
#[derive(Clone, Default)]
pub struct KnownHosts {
    inner: Arc<Mutex<BTreeMap<String, String>>>,
    path: Option<PathBuf>,
}

impl KnownHosts {
    /// Loads `known_hosts.json` from `data_dir` (empty when missing).
    pub fn load(data_dir: &Path) -> Self {
        let path = data_dir.join(KNOWN_HOSTS_FILE);
        let map = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<BTreeMap<String, String>>(&b).ok())
            .unwrap_or_default();
        Self {
            inner: Arc::new(Mutex::new(map)),
            path: Some(path),
        }
    }

    /// Not persisted.
    pub fn in_memory() -> Self {
        Self::default()
    }

    pub fn get(&self, device_id: &str) -> Option<[u8; 32]> {
        let m = self.inner.lock();
        B64.decode(m.get(device_id)?).ok()?.try_into().ok()
    }

    pub fn fingerprint(&self, device_id: &str) -> Option<String> {
        self.get(device_id).map(|k| rc_proto::keys::fingerprint(&k))
    }

    pub fn pin(&self, device_id: &str, key: [u8; 32]) {
        let body = {
            let mut m = self.inner.lock();
            m.insert(device_id.to_string(), B64.encode(key));
            serde_json::to_vec_pretty(&*m).unwrap_or_default()
        };
        self.persist(&body);
    }

    pub fn forget(&self, device_id: &str) {
        let body = {
            let mut m = self.inner.lock();
            m.remove(device_id);
            serde_json::to_vec_pretty(&*m).unwrap_or_default()
        };
        self.persist(&body);
    }

    fn persist(&self, body: &[u8]) {
        if let Some(path) = &self.path {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Err(e) = write_private(path, body) {
                tracing::warn!("saving known hosts failed: {e}");
            }
        }
    }
}

const KNOWN_VIEWERS_FILE: &str = "known_viewers.json";

/// Viewer devices (claimed id + identity key) the host user approved before, to tell them apart from strangers.
#[derive(Clone, Default)]
pub struct KnownViewers {
    inner: Arc<Mutex<BTreeMap<String, KnownViewer>>>,
    path: Option<PathBuf>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct KnownViewer {
    /// Device ids the key claimed when it was approved ("" = none).
    ids: Vec<String>,
    #[serde(default)]
    name: String,
    /// Unix ms of the first approval (0 = approved before names were kept).
    #[serde(default)]
    approved_at: u64,
}

/// 2.0 kept only the claimed ids per key.
#[derive(Deserialize)]
#[serde(untagged)]
enum StoredViewer {
    Full(KnownViewer),
    Ids(Vec<String>),
}

/// An approved viewer device, for the host's settings (`list_approved_devices`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovedDevice {
    pub fingerprint: String,
    /// The device ids it claimed (unverified, but bound to its key).
    pub device_ids: Vec<String>,
    pub name: String,
    pub approved_at: u64,
}

impl KnownViewers {
    pub fn load(data_dir: &Path) -> Self {
        let path = data_dir.join(KNOWN_VIEWERS_FILE);
        let map = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<BTreeMap<String, StoredViewer>>(&b).ok())
            .unwrap_or_default()
            .into_iter()
            .map(|(fp, v)| {
                let v = match v {
                    StoredViewer::Full(v) => v,
                    StoredViewer::Ids(ids) => KnownViewer {
                        ids,
                        ..KnownViewer::default()
                    },
                };
                (fp, v)
            })
            .collect();
        Self {
            inner: Arc::new(Mutex::new(map)),
            path: Some(path),
        }
    }

    pub fn in_memory() -> Self {
        Self::default()
    }

    /// Keyed by the viewer's key fingerprint; known when this key was approved with this claimed id.
    pub fn is_known(&self, key: &[u8; 32], device_id: Option<&str>) -> bool {
        let fp = rc_proto::keys::fingerprint(key);
        let id = device_id.unwrap_or("");
        self.inner
            .lock()
            .get(&fp)
            .is_some_and(|v| v.ids.iter().any(|i| i == id))
    }

    pub fn remember(&self, key: &[u8; 32], device_id: Option<&str>, name: &str) {
        let fp = rc_proto::keys::fingerprint(key);
        self.change(|m| {
            let v = m.entry(fp).or_default();
            let id = device_id.unwrap_or("").to_string();
            if !v.ids.contains(&id) {
                v.ids.push(id);
            }
            if !name.is_empty() {
                v.name = name.to_string();
            }
            if v.approved_at == 0 {
                v.approved_at = crate::api::now_ms();
            }
        });
    }

    /// Approved devices, most recently approved first.
    pub fn list(&self) -> Vec<ApprovedDevice> {
        let mut v: Vec<ApprovedDevice> = self
            .inner
            .lock()
            .iter()
            .map(|(fp, v)| ApprovedDevice {
                fingerprint: fp.clone(),
                device_ids: v.ids.iter().filter(|i| !i.is_empty()).cloned().collect(),
                name: v.name.clone(),
                approved_at: v.approved_at,
            })
            .collect();
        v.sort_by(|a, b| b.approved_at.cmp(&a.approved_at).then(a.name.cmp(&b.name)));
        v
    }

    /// Returns false when no device has this fingerprint.
    pub fn forget(&self, fingerprint: &str) -> bool {
        let mut found = false;
        self.change(|m| found = m.remove(fingerprint).is_some());
        found
    }

    fn change(&self, f: impl FnOnce(&mut BTreeMap<String, KnownViewer>)) {
        let body = {
            let mut m = self.inner.lock();
            f(&mut m);
            serde_json::to_vec_pretty(&*m).unwrap_or_default()
        };
        if let Some(path) = &self.path {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Err(e) = write_private(path, &body) {
                tracing::warn!("saving known viewers failed: {e}");
            }
        }
    }
}

/// A name from the other side, made safe to show: no control or bidirectional override characters, trimmed,
/// at most 64 characters.
pub fn display_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(*c as u32, 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2069 | 0x061C | 0xFEFF)
        })
        .collect();
    cleaned
        .trim()
        .chars()
        .take(64)
        .collect::<String>()
        .trim()
        .to_string()
}

const TRUSTED_VIEWERS_FILE: &str = "trusted_viewers.json";

/// Viewer keys that passed the second factor and asked to be trusted, with the time (Unix ms) the trust ends.
#[derive(Clone, Default)]
pub struct TrustedViewers {
    inner: Arc<Mutex<BTreeMap<String, u64>>>,
    path: Option<PathBuf>,
}

impl TrustedViewers {
    pub fn load(data_dir: &Path) -> Self {
        let path = data_dir.join(TRUSTED_VIEWERS_FILE);
        let map = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<BTreeMap<String, u64>>(&b).ok())
            .unwrap_or_default();
        Self {
            inner: Arc::new(Mutex::new(map)),
            path: Some(path),
        }
    }

    pub fn in_memory() -> Self {
        Self::default()
    }

    pub fn is_trusted(&self, key: &[u8; 32], now_ms: u64) -> bool {
        let fp = rc_proto::keys::fingerprint(key);
        self.inner
            .lock()
            .get(&fp)
            .is_some_and(|until| *until > now_ms)
    }

    pub fn trust(&self, key: &[u8; 32], until_ms: u64) {
        let fp = rc_proto::keys::fingerprint(key);
        self.change(|m| {
            m.insert(fp, until_ms);
        });
    }

    /// Trusted keys whose trust has not ended.
    pub fn count(&self, now_ms: u64) -> usize {
        self.inner.lock().values().filter(|u| **u > now_ms).count()
    }

    pub fn clear(&self) {
        self.change(|m| m.clear());
    }

    fn change(&self, f: impl FnOnce(&mut BTreeMap<String, u64>)) {
        let body = {
            let mut m = self.inner.lock();
            f(&mut m);
            serde_json::to_vec_pretty(&*m).unwrap_or_default()
        };
        if let Some(path) = &self.path {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Err(e) = write_private(path, &body) {
                tracing::warn!("saving trusted viewers failed: {e}");
            }
        }
    }
}

const LAST_CODE_FILE: &str = "last_code_step";

/// Time step of the last accepted authenticator code. Kept on disk, so a code seen before a restart of the app or
/// the computer can't be used again within its window.
#[derive(Default)]
pub struct UsedCodes {
    last: Mutex<u64>,
    path: Option<PathBuf>,
}

impl UsedCodes {
    pub fn load(data_dir: &Path) -> Self {
        let path = data_dir.join(LAST_CODE_FILE);
        let last = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0);
        Self {
            last: Mutex::new(last),
            path: Some(path),
        }
    }

    pub fn last(&self) -> u64 {
        *self.last.lock()
    }

    /// Accepts a code's time step once: false when this step or a later one was accepted before.
    pub fn take(&self, step: u64) -> bool {
        let mut last = self.last.lock();
        if step <= *last {
            return false;
        }
        *last = step;
        if let Some(path) = &self.path {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Err(e) = write_private(path, step.to_string().as_bytes()) {
                tracing::warn!("saving the last authenticator code step failed: {e}");
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_persists_and_regenerates() {
        let dir = tempfile::tempdir().unwrap();
        let a = Identity::load_or_create(dir.path()).unwrap();
        let b = Identity::load_or_create(dir.path()).unwrap();
        assert_eq!(a.id(), b.id());
        assert_eq!(a.public_key(), b.public_key());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join(IDENTITY_FILE))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let old = a.id();
        let new = a.regenerate_id().unwrap();
        assert_ne!(old, new);
        assert_eq!(a.id(), new);
        let c = Identity::load_or_create(dir.path()).unwrap();
        assert_eq!(c.id(), new);
        assert_eq!(c.public_key(), a.public_key());

        std::fs::write(dir.path().join(IDENTITY_FILE), b"garbage").unwrap();
        let d = Identity::load_or_create(dir.path()).unwrap();
        assert_ne!(d.public_key(), a.public_key());
    }

    #[test]
    fn names_are_made_safe() {
        assert_eq!(
            display_name("  Dan's Mac\u{202E}txt.exe\n "),
            "Dan's Mactxt.exe"
        );
        assert_eq!(display_name(&"a".repeat(100)).len(), 64);
        assert_eq!(display_name("\u{2066}x\u{2069}"), "x");
    }

    #[test]
    fn known_viewers() {
        let dir = tempfile::tempdir().unwrap();
        let k = KnownViewers::load(dir.path());
        assert!(!k.is_known(&[1; 32], Some("123456789")));
        k.remember(&[1; 32], Some("123456789"), "Dan's Mac");
        let k = KnownViewers::load(dir.path());
        assert!(k.is_known(&[1; 32], Some("123456789")));
        assert!(
            !k.is_known(&[1; 32], Some("987654321")),
            "another claimed id with the same key"
        );
        assert!(
            !k.is_known(&[2; 32], Some("123456789")),
            "another key with the same id"
        );
    }

    #[test]
    fn approved_devices_list_and_forget() {
        let dir = tempfile::tempdir().unwrap();
        // The 2.0 file kept only ids per key.
        let old_fp = rc_proto::keys::fingerprint(&[3; 32]);
        std::fs::write(
            dir.path().join(KNOWN_VIEWERS_FILE),
            serde_json::json!({ old_fp.clone(): ["111222333"] }).to_string(),
        )
        .unwrap();
        let k = KnownViewers::load(dir.path());
        assert!(k.is_known(&[3; 32], Some("111222333")));
        k.remember(&[4; 32], None, "Laptop");
        let list = KnownViewers::load(dir.path()).list();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name, "Laptop");
        assert!(list[0].device_ids.is_empty() && list[0].approved_at > 0);
        assert_eq!(list[1].fingerprint, old_fp);
        assert_eq!(list[1].device_ids, ["111222333"]);
        assert!(k.forget(&old_fp));
        assert!(!k.forget(&old_fp));
        let k = KnownViewers::load(dir.path());
        assert!(!k.is_known(&[3; 32], Some("111222333")));
        assert!(k.is_known(&[4; 32], None));
    }

    #[test]
    fn known_hosts_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let k = KnownHosts::load(dir.path());
        assert!(k.get("123456789").is_none());
        k.pin("123456789", [7; 32]);
        let k2 = KnownHosts::load(dir.path());
        assert_eq!(k2.get("123456789"), Some([7; 32]));
        assert!(k2.fingerprint("123456789").is_some());
        k2.forget("123456789");
        assert!(KnownHosts::load(dir.path()).get("123456789").is_none());
    }
}
