//! Passwords in the OS credential store (macOS Keychain, Windows Credential Manager, Secret Service on Linux).
//! Linux desktops without a running Secret Service fall back to a file only this user can read.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::Mutex;

const SERVICE: &str = "de.codext.remotecontrol";
pub const PERMANENT_PASSWORD: &str = "permanent-password";
/// TOTP secret of the second factor, base64.
pub const SECOND_FACTOR: &str = "second-factor";

pub fn device_account(device_id: &str) -> String {
    format!("device:{device_id}")
}

pub struct Secrets {
    fallback_path: PathBuf,
    use_fallback: AtomicBool,
    lock: Mutex<()>,
}

impl Secrets {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            fallback_path: data_dir.join("secrets.json"),
            // A bench build runs next to the installed app and must not touch its keychain items.
            use_fallback: AtomicBool::new(cfg!(feature = "bench")),
            lock: Mutex::new(()),
        }
    }

    pub fn get(&self, account: &str) -> Option<String> {
        self.read(account).unwrap_or_else(|e| {
            tracing::warn!("credential store: {e}");
            None
        })
    }

    /// Like [`Self::get`], but tells "not stored" (`Ok(None)`) apart from "stored but unreadable" (`Err`).
    pub fn read(&self, account: &str) -> Result<Option<String>, String> {
        if !self.use_fallback.load(Ordering::Relaxed) {
            match keyring::Entry::new(SERVICE, account).and_then(|e| e.get_password()) {
                Ok(v) => return Ok(Some(v)),
                Err(keyring::Error::NoEntry) => return Ok(self.read_fallback().remove(account)),
                Err(e) if fallback_allowed(&e) => self.use_fallback.store(true, Ordering::Relaxed),
                Err(e) => return Err(e.to_string()),
            }
        }
        Ok(self.read_fallback().remove(account))
    }

    pub fn set(&self, account: &str, value: &str) -> Result<(), String> {
        if !self.use_fallback.load(Ordering::Relaxed) {
            match keyring::Entry::new(SERVICE, account).and_then(|e| e.set_password(value)) {
                Ok(()) => return Ok(()),
                Err(e) if fallback_allowed(&e) => self.use_fallback.store(true, Ordering::Relaxed),
                Err(e) => return Err(e.to_string()),
            }
        }
        let _guard = self.lock.lock();
        let mut map = self.read_fallback();
        map.insert(account.to_string(), value.to_string());
        self.write_fallback(&map).map_err(|e| e.to_string())
    }

    pub fn delete(&self, account: &str) {
        if let Ok(entry) = keyring::Entry::new(SERVICE, account) {
            match entry.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => {}
                Err(e) => tracing::debug!("credential store delete: {e}"),
            }
        }
        let _guard = self.lock.lock();
        let mut map = self.read_fallback();
        if map.remove(account).is_some() {
            let _ = self.write_fallback(&map);
        }
    }

    fn read_fallback(&self) -> BTreeMap<String, String> {
        std::fs::read(&self.fallback_path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn write_fallback(&self, map: &BTreeMap<String, String>) -> std::io::Result<()> {
        if let Some(dir) = self.fallback_path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.fallback_path.with_extension("json.tmp");
        std::fs::write(
            &tmp,
            serde_json::to_vec(map).map_err(std::io::Error::other)?,
        )?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        }
        std::fs::rename(&tmp, &self.fallback_path)
    }
}

/// Only Linux may fall back to the file (no Secret Service daemon, locked collection without a prompt).
fn fallback_allowed(e: &keyring::Error) -> bool {
    cfg!(target_os = "linux")
        && matches!(
            e,
            keyring::Error::NoStorageAccess(_) | keyring::Error::PlatformFailure(_)
        )
}
