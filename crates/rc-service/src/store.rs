//! The service's folder:
//!
//! | File | Written by | Readable by |
//! |---|---|---|
//! | `install.json` | installer | everyone |
//! | `key` | installer | service |
//! | `inbox/config.sealed` | owner | owner, service (sealed for the service) |
//! | `state/` | service | service |
//! | `status.json` | service | everyone |

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;

use crate::{Error, Handoff, Installed, Report, Result, failed, seal};

const MAX_CONFIG: u64 = 4 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct Layout {
    pub base: PathBuf,
}

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> Error + '_ {
    move |e| Error::Io(path.display().to_string(), e)
}

impl Layout {
    pub fn system() -> Self {
        Self {
            base: crate::os::base_dir(),
        }
    }

    pub fn install_file(&self) -> PathBuf {
        self.base.join("install.json")
    }

    pub fn key_file(&self) -> PathBuf {
        self.base.join("key")
    }

    pub fn inbox(&self) -> PathBuf {
        self.base.join("inbox")
    }

    pub(crate) fn config_file(&self) -> PathBuf {
        self.inbox().join("config.sealed")
    }

    pub fn state(&self) -> PathBuf {
        self.base.join("state")
    }

    fn status_file(&self) -> PathBuf {
        self.base.join("status.json")
    }

    fn code_step_file(&self) -> PathBuf {
        self.base.join("last_code_step")
    }

    pub fn installed(&self) -> Option<Installed> {
        serde_json::from_slice(&std::fs::read(self.install_file()).ok()?).ok()
    }

    pub fn report(&self) -> Option<Report> {
        serde_json::from_slice(&std::fs::read(self.status_file()).ok()?).ok()
    }

    /// Installer: the service's key (kept when there is one, so an update keeps reading the settings) and
    /// `install.json`. The folders with their access rights must exist.
    pub(crate) fn write_install(&self, owner: &str, version: &str) -> Result<Installed> {
        let path = self.key_file();
        let secret: [u8; 32] = match std::fs::read(&path).ok().and_then(|k| k.try_into().ok()) {
            Some(k) => k,
            None => {
                let secret = seal::generate().0;
                write_file(&path, &secret, 0o600)?;
                secret
            }
        };
        let installed = Installed {
            version: version.to_string(),
            owner: owner.to_string(),
            public_key: B64.encode(seal::public_of(&secret)),
        };
        let body = serde_json::to_vec_pretty(&installed).map_err(|e| failed(e.to_string()))?;
        write_file(&self.install_file(), &body, 0o644)?;
        Ok(installed)
    }

    pub(crate) fn publish(&self, handoff: &Handoff, me: &str) -> Result<()> {
        let installed = self
            .installed()
            .ok_or_else(|| failed("the service is not installed"))?;
        if installed.owner != me {
            return Err(failed("the service belongs to another user"));
        }
        let to: [u8; 32] = B64
            .decode(&installed.public_key)
            .ok()
            .and_then(|k| k.try_into().ok())
            .ok_or_else(|| failed("the service's key is damaged"))?;
        let plain = serde_json::to_vec(handoff).map_err(|e| failed(e.to_string()))?;
        let sealed = seal::seal(&to, &plain).ok_or_else(|| failed("sealing failed"))?;
        write_file(&self.config_file(), &sealed, 0o600)
    }

    pub(crate) fn read(&self) -> Result<Handoff> {
        let key_path = self.key_file();
        let key: [u8; 32] = std::fs::read(&key_path)
            .map_err(io(&key_path))?
            .try_into()
            .map_err(|_| failed("the service's key is damaged"))?;
        let path = self.config_file();
        let file = crate::os::open_untrusted(&path).map_err(io(&path))?;
        let sealed = read_limited(file, MAX_CONFIG).map_err(io(&path))?;
        let plain = seal::open(&key, &sealed).ok_or_else(|| failed("unreadable settings"))?;
        serde_json::from_slice(&plain).map_err(|e| failed(format!("unreadable settings: {e}")))
    }
}

/// The service: the settings the app handed over last.
pub fn read_handoff() -> Result<Handoff> {
    Layout::system().read()
}

/// The service: a file of its own state.
pub fn write_state(name: &str, body: &[u8]) -> Result<()> {
    write_file(&Layout::system().state().join(name), body, 0o600)
}

/// The service: the time step of the last authenticator code it accepted, so the app refuses that code, too.
pub fn write_code_step(step: u64) {
    let file = Layout::system().code_step_file();
    if let Err(e) = write_file(&file, step.to_string().as_bytes(), 0o644) {
        tracing::warn!("{e}");
    }
}

pub fn last_code_step() -> u64 {
    std::fs::read_to_string(Layout::system().code_step_file())
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0)
}

/// The service: how it is doing, for the app's settings.
pub fn write_report(online: bool, error: Option<String>) {
    let layout = Layout::system();
    let report = Report { online, error };
    let body = serde_json::to_vec(&report).unwrap_or_default();
    if let Err(e) = write_file(&layout.status_file(), &body, 0o644) {
        tracing::warn!("status: {e}");
    }
}

fn read_limited(file: File, max: u64) -> std::io::Result<Vec<u8>> {
    let mut body = Vec::new();
    file.take(max + 1).read_to_end(&mut body)?;
    if body.len() as u64 > max {
        return Err(std::io::Error::other("file too large"));
    }
    Ok(body)
}

/// Writes atomically (new temp file + rename), so a reader never sees half a file.
pub(crate) fn write_file(path: &Path, body: &[u8], mode: u32) -> Result<()> {
    let tmp = path.with_extension(format!("tmp{:08x}", rand::random::<u32>()));
    let write = || -> std::io::Result<()> {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(mode);
        }
        #[cfg(not(unix))]
        let _ = mode;
        let mut f = opts.open(&tmp)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            f.set_permissions(std::fs::Permissions::from_mode(mode))?;
        }
        f.write_all(body)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    };
    write().map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        Error::Io(path.display().to_string(), e)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout() -> (tempfile::TempDir, Layout) {
        let dir = tempfile::tempdir().unwrap();
        let l = Layout {
            base: dir.path().to_path_buf(),
        };
        std::fs::create_dir_all(l.inbox()).unwrap();
        (dir, l)
    }

    fn handoff() -> Handoff {
        Handoff {
            device_id: "123456789".into(),
            permanent_password: Some("correct horse".into()),
            accept: true,
            ..Default::default()
        }
    }

    #[test]
    fn the_service_reads_what_the_owner_published() {
        let (_dir, l) = layout();
        let first = l.write_install("501", "2.1.0").unwrap();
        l.publish(&handoff(), "501").unwrap();
        assert_eq!(l.read().unwrap(), handoff());
        let raw = std::fs::read(l.config_file()).unwrap();
        assert!(!raw.windows(7).any(|w| w == b"correct"));

        let again = l.write_install("501", "2.1.1").unwrap();
        assert_eq!(again.public_key, first.public_key);
        assert_eq!(
            l.read().unwrap(),
            handoff(),
            "an update keeps the settings readable"
        );
    }

    #[test]
    fn other_users_cannot_publish() {
        let (_dir, l) = layout();
        assert!(l.publish(&handoff(), "501").is_err(), "not installed");
        l.write_install("501", "2.1.0").unwrap();
        assert!(l.publish(&handoff(), "502").is_err());
    }

    #[test]
    fn damaged_settings_are_an_error() {
        let (_dir, l) = layout();
        l.write_install("501", "2.1.0").unwrap();
        assert!(l.read().is_err(), "nothing published yet");
        std::fs::write(l.config_file(), b"RCS1 nonsense").unwrap();
        assert!(l.read().is_err());
        let file = File::create(l.config_file()).unwrap();
        file.set_len(MAX_CONFIG + 1).unwrap();
        assert!(l.read().is_err(), "too large");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_the_inbox_is_not_followed() {
        let (dir, l) = layout();
        l.write_install("501", "2.1.0").unwrap();
        l.publish(&handoff(), "501").unwrap();
        let elsewhere = dir.path().join("elsewhere");
        std::fs::rename(l.config_file(), &elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, l.config_file()).unwrap();
        assert!(l.read().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn the_key_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let (_dir, l) = layout();
        l.write_install("501", "2.1.0").unwrap();
        let mode = |p: PathBuf| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(l.key_file()), 0o600);
        assert_eq!(mode(l.install_file()), 0o644);
    }
}
