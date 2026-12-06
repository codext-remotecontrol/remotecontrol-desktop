use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::types::{Os, SavedDevice, Settings, now_ms};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Persisted {
    pub device_id: String,
    pub settings: Settings,
    pub devices: Vec<SavedDevice>,
    pub permanent_password_set: bool,
}

impl Default for Persisted {
    fn default() -> Self {
        Self {
            device_id: rc_proto::id::generate_id(),
            settings: Settings::default(),
            devices: seed_devices(now_ms()),
            permanent_password_set: false,
        }
    }
}

pub struct Store {
    path: Option<PathBuf>,
}

impl Store {
    pub fn new(dir: Option<PathBuf>) -> Self {
        Self {
            path: dir.map(|d| d.join("state.json")),
        }
    }

    pub fn load(&self) -> Persisted {
        let Some(path) = &self.path else {
            return Persisted::default();
        };
        let mut data = match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice::<Persisted>(&bytes).unwrap_or_else(|e| {
                tracing::warn!("ignoring unreadable {}: {e}", path.display());
                Persisted::default()
            }),
            Err(_) => Persisted::default(),
        };
        if rc_proto::id::normalize_id(&data.device_id).as_deref() != Some(data.device_id.as_str()) {
            data.device_id = rc_proto::id::generate_id();
        }
        data.devices
            .retain(|d| rc_proto::id::normalize_id(&d.id).as_deref() == Some(d.id.as_str()));
        data
    }

    pub fn save(&self, data: &Persisted) {
        let Some(path) = &self.path else { return };
        if let Err(e) = write_atomic(path, data) {
            tracing::warn!("could not save {}: {e}", path.display());
        }
    }
}

fn write_atomic(path: &Path, data: &Persisted) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(
        &tmp,
        serde_json::to_vec_pretty(data).map_err(std::io::Error::other)?,
    )?;
    crate::engine_backend::restrict_to_owner(&tmp)?;
    std::fs::rename(&tmp, path)
}

/// A stable fake host key fingerprint for a device id.
pub fn fake_fingerprint(device_id: &str, generation: u32) -> String {
    let key: [u8; 32] = Sha256::digest(format!("rc-mock-host-key:{device_id}:{generation}")).into();
    rc_proto::keys::fingerprint(&key)
}

/// The wake-on-LAN address the simulated host of a device reports (range reserved for documentation, RFC 7042).
pub fn fake_macs(device_id: &str) -> Vec<String> {
    let n = device_id
        .bytes()
        .fold(0u8, |a, b| a.wrapping_mul(31).wrapping_add(b));
    vec![format!("00:00:5e:00:53:{n:02x}")]
}

pub struct SeedDevice {
    pub id: &'static str,
    pub name: &'static str,
    pub os: Os,
    pub hostname: &'static str,
}

pub const SEEDS: [SeedDevice; 5] = [
    SeedDevice {
        id: "482913675",
        name: "Studio iMac",
        os: Os::Macos,
        hostname: "studio-imac.local",
    },
    SeedDevice {
        id: "731204586",
        name: "Office PC",
        os: Os::Windows,
        hostname: "OFFICE-PC",
    },
    SeedDevice {
        id: "915538207",
        name: "Build Server",
        os: Os::Linux,
        hostname: "build-01",
    },
    SeedDevice {
        id: "264810931",
        name: "Mom's Laptop",
        os: Os::Windows,
        hostname: "LAPTOP-7Q2M",
    },
    SeedDevice {
        id: "350672140",
        name: "Design MacBook",
        os: Os::Macos,
        hostname: "design-macbook.local",
    },
];

fn seed_devices(now: u64) -> Vec<SavedDevice> {
    const HOUR: u64 = 3_600_000;
    let last = [
        Some(now - 2 * HOUR),
        Some(now - 26 * HOUR),
        Some(now - 74 * HOUR),
        Some(now - 15 * 24 * HOUR),
        None,
    ];
    SEEDS
        .iter()
        .zip(last)
        .enumerate()
        .map(|(i, (s, last_connected))| SavedDevice {
            id: s.id.to_string(),
            name: s.name.to_string(),
            os: Some(s.os),
            last_connected,
            has_password: i == 1,
            fingerprint: last_connected.map(|_| fake_fingerprint(s.id, 0)),
            pinned: i == 0,
            macs: if (1..=3).contains(&i) {
                fake_macs(s.id)
            } else {
                Vec::new()
            },
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_seed() {
        let dir = std::env::temp_dir().join(format!("rc-store-{}", std::process::id()));
        let store = Store::new(Some(dir.clone()));
        let mut data = store.load();
        assert_eq!(data.devices.len(), 5);
        assert!(data.devices.iter().any(|d| d.pinned));
        assert!(data.devices.iter().any(|d| d.has_password));
        assert!(data.devices.iter().any(|d| !d.macs.is_empty()));
        data.settings.device_name = "Desk".into();
        store.save(&data);
        assert_eq!(store.load(), data);
        let raw = std::fs::read_to_string(dir.join("state.json")).unwrap();
        assert!(!raw.to_lowercase().contains("\"password\""));
        let _ = std::fs::remove_dir_all(dir);
        for s in SEEDS {
            assert_eq!(rc_proto::id::normalize_id(s.id).as_deref(), Some(s.id));
        }
        assert_eq!(fake_fingerprint("482913675", 0).len(), 19);
    }
}
