//! Connection history: sessions on this computer (incoming) and from it (outgoing), newest first, kept in
//! `history.json` in the app data folder.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::types::{AuthMode, CloseCode, Os, SessionStatus};

pub const HISTORY_FILE: &str = "history.json";
pub const MAX_ENTRIES: usize = 500;

/// `outcome` of a session that was established.
pub const CONNECTED: &str = "connected";
/// `endReason` of a session that was still open when the app stopped without saying goodbye.
pub const INTERRUPTED: &str = "interrupted";
/// `endReason` of an incoming session that was open when the app quit.
pub const CLOSED_BY_HOST: &str = "closed-by-host";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Direction {
    Incoming,
    Outgoing,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    /// The session id; one entry per session, however often it reconnected.
    pub id: String,
    pub direction: Direction,
    /// Outgoing: the remote computer. Incoming: the id the viewer claimed (trust it only when `known_device`).
    #[serde(default)]
    pub device_id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub os: Option<Os>,
    /// Incoming: this viewer (id + key) was approved on this computer before.
    #[serde(default)]
    pub known_device: bool,
    /// Incoming: the viewer's key. Outgoing: the remote computer's key.
    #[serde(default)]
    pub fingerprint: Option<String>,
    #[serde(default)]
    pub auth_mode: Option<AuthMode>,
    pub started_at: u64,
    #[serde(default)]
    pub ended_at: Option<u64>,
    /// `connected`, or the close code of an outgoing session that never connected; `None` while connecting.
    #[serde(default)]
    pub outcome: Option<String>,
    /// Why a session ended (incoming: the engine's reason, outgoing: the close code).
    #[serde(default)]
    pub end_reason: Option<String>,
}

impl HistoryEntry {
    pub fn is_open(&self) -> bool {
        self.ended_at.is_none() && self.end_reason.is_none()
    }
}

/// What the host knows about a viewer when its session starts.
pub struct IncomingSession {
    pub id: String,
    pub name: String,
    pub os: Option<Os>,
    pub device_id: Option<String>,
    pub known_device: bool,
    pub fingerprint: String,
    pub auth_mode: AuthMode,
    pub started_at: u64,
}

pub fn code_str(code: CloseCode) -> String {
    serde_json::to_value(code)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

/// Entries that can't be read (a newer format, a damaged line) are skipped; an unreadable file is an empty history.
fn read_entries(path: &Path) -> Vec<HistoryEntry> {
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    match serde_json::from_slice::<Vec<serde_json::Value>>(&bytes) {
        Ok(values) => values
            .into_iter()
            .filter_map(|v| serde_json::from_value(v).ok())
            .collect(),
        Err(e) => {
            tracing::warn!("ignoring unreadable {}: {e}", path.display());
            Vec::new()
        }
    }
}

pub struct History {
    path: Option<PathBuf>,
    entries: Vec<HistoryEntry>,
}

impl History {
    /// `path: None` keeps the history in memory only.
    pub fn load(path: Option<PathBuf>) -> Self {
        let mut entries = path.as_deref().map(read_entries).unwrap_or_default();
        entries.sort_by_key(|e| std::cmp::Reverse(e.started_at));
        entries.truncate(MAX_ENTRIES);
        let mut interrupted = false;
        for e in entries.iter_mut().filter(|e| e.is_open()) {
            e.end_reason = Some(INTERRUPTED.into());
            interrupted = true;
        }
        let history = Self { path, entries };
        if interrupted {
            history.save();
        }
        history
    }

    pub fn entries(&self) -> Vec<HistoryEntry> {
        self.entries.clone()
    }

    fn save(&self) {
        if let Some(path) = &self.path {
            crate::engine_backend::write_json(path, &self.entries);
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.save();
    }

    pub fn insert(&mut self, entry: HistoryEntry) {
        self.entries.retain(|e| e.id != entry.id);
        let at = self
            .entries
            .iter()
            .position(|e| e.started_at <= entry.started_at)
            .unwrap_or(self.entries.len());
        self.entries.insert(at, entry);
        self.entries.truncate(MAX_ENTRIES);
        self.save();
    }

    /// Applies `f` to the entry `id`; saves when it reports a change.
    fn update(&mut self, id: &str, f: impl FnOnce(&mut HistoryEntry) -> bool) -> bool {
        let changed = self.entries.iter_mut().find(|e| e.id == id).is_some_and(f);
        if changed {
            self.save();
        }
        changed
    }

    pub fn incoming_started(&mut self, s: IncomingSession) {
        self.insert(HistoryEntry {
            id: s.id,
            direction: Direction::Incoming,
            device_id: s.device_id.and_then(|d| rc_proto::id::normalize_id(&d)),
            name: s.name,
            os: s.os,
            known_device: s.known_device,
            fingerprint: Some(s.fingerprint),
            auth_mode: Some(s.auth_mode),
            started_at: s.started_at,
            ended_at: None,
            outcome: Some(CONNECTED.into()),
            end_reason: None,
        });
    }

    pub fn incoming_ended(&mut self, id: &str, reason: &str, now: u64) -> bool {
        self.update(id, |e| {
            if e.ended_at.is_some() {
                return false;
            }
            e.ended_at = Some(now);
            e.end_reason = Some(reason.to_string());
            true
        })
    }

    pub fn outgoing_started(&mut self, id: &str, device_id: &str, name: &str, now: u64) {
        self.insert(HistoryEntry {
            id: id.to_string(),
            direction: Direction::Outgoing,
            device_id: Some(device_id.to_string()),
            name: name.to_string(),
            os: None,
            known_device: false,
            fingerprint: None,
            auth_mode: None,
            started_at: now,
            ended_at: None,
            outcome: None,
            end_reason: None,
        });
    }

    /// What the remote computer told us about itself once the session was set up.
    pub fn outgoing_details(
        &mut self,
        id: &str,
        name: Option<&str>,
        os: Option<Os>,
        auth_mode: AuthMode,
        fingerprint: &str,
    ) -> bool {
        self.update(id, |e| {
            let before = e.clone();
            if let Some(name) = name {
                e.name = name.to_string();
            }
            if os.is_some() {
                e.os = os;
            }
            e.auth_mode = Some(auth_mode);
            e.fingerprint = Some(fingerprint.to_string());
            *e != before
        })
    }

    /// One viewer window is one entry: reconnects keep it open, a retry after it closed reopens it.
    pub fn outgoing_status(
        &mut self,
        id: &str,
        status: SessionStatus,
        code: Option<CloseCode>,
        now: u64,
    ) -> bool {
        self.update(id, |e| match status {
            SessionStatus::Connected => {
                let reopened = !e.is_open();
                let first = e.outcome.as_deref() != Some(CONNECTED);
                if reopened {
                    e.ended_at = None;
                    e.end_reason = None;
                }
                if first {
                    e.outcome = Some(CONNECTED.into());
                }
                reopened || first
            }
            SessionStatus::Connecting
            | SessionStatus::Handshaking
            | SessionStatus::AwaitingApproval
            | SessionStatus::AwaitingCode
            | SessionStatus::Reconnecting
            | SessionStatus::Restarting
            | SessionStatus::Switching => {
                if e.is_open() {
                    return false;
                }
                e.ended_at = None;
                e.end_reason = None;
                if e.outcome.as_deref() != Some(CONNECTED) {
                    e.outcome = None;
                }
                true
            }
            SessionStatus::Closed => {
                if !e.is_open() {
                    return false;
                }
                let code = code_str(code.unwrap_or(CloseCode::ClosedByMe));
                e.ended_at = Some(now);
                if e.outcome.as_deref() == Some(CONNECTED) {
                    e.end_reason = Some(code);
                } else {
                    e.outcome = Some(code);
                }
                true
            }
        })
    }

    /// The app quits: whatever is still open ends now.
    pub fn finish_open(&mut self, now: u64) -> bool {
        let mut changed = false;
        for e in self.entries.iter_mut().filter(|e| e.is_open()) {
            e.ended_at = Some(now);
            match e.direction {
                Direction::Incoming => e.end_reason = Some(CLOSED_BY_HOST.into()),
                Direction::Outgoing => {
                    let code = code_str(CloseCode::ClosedByMe);
                    if e.outcome.as_deref() == Some(CONNECTED) {
                        e.end_reason = Some(code);
                    } else {
                        e.outcome = Some(code);
                    }
                }
            }
            changed = true;
        }
        if changed {
            self.save();
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rc-history-{name}-{}-{}",
            std::process::id(),
            crate::types::now_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn incoming(id: &str, started_at: u64) -> IncomingSession {
        IncomingSession {
            id: id.into(),
            name: "Support Desk".into(),
            os: Some(Os::Windows),
            device_id: Some("204718593".into()),
            known_device: false,
            fingerprint: "AB12 CD34 EF56 7890".into(),
            auth_mode: AuthMode::OneTimePassword,
            started_at,
        }
    }

    #[test]
    fn newest_first_and_capped() {
        let mut h = History::load(None);
        for i in 0..(MAX_ENTRIES as u64 + 20) {
            h.outgoing_started(&format!("s{i}"), "318204576", "Studio iMac", 1_000 + i);
        }
        let list = h.entries();
        assert_eq!(list.len(), MAX_ENTRIES);
        assert_eq!(list[0].id, format!("s{}", MAX_ENTRIES + 19));
        assert!(list.windows(2).all(|w| w[0].started_at >= w[1].started_at));
        assert!(!list.iter().any(|e| e.id == "s0"));

        h.incoming_started(incoming("late", 500));
        assert!(!h.entries().iter().any(|e| e.id == "late"));
        h.incoming_started(incoming("now", 9_999));
        assert_eq!(h.entries()[0].id, "now");
    }

    #[test]
    fn persists_round_trip_and_clears() {
        let dir = temp_dir("roundtrip");
        let path = dir.join(HISTORY_FILE);
        let mut h = History::load(Some(path.clone()));
        assert!(h.entries().is_empty());
        h.incoming_started(incoming("in1", 1_000));
        assert!(h.incoming_ended("in1", "closed-by-viewer", 61_000));
        assert!(!h.incoming_ended("in1", "network", 70_000));
        h.outgoing_started("out1", "318204576", "Studio iMac", 2_000);
        h.outgoing_status("out1", SessionStatus::Connected, None, 3_000);
        h.outgoing_status(
            "out1",
            SessionStatus::Closed,
            Some(CloseCode::ClosedByMe),
            9_000,
        );

        let loaded = History::load(Some(path.clone()));
        assert_eq!(loaded.entries(), h.entries());
        let first = &loaded.entries()[0];
        assert_eq!(first.id, "out1");
        assert_eq!(first.end_reason.as_deref(), Some("closed-by-me"));
        let second = &loaded.entries()[1];
        assert_eq!(second.direction, Direction::Incoming);
        assert_eq!(second.ended_at, Some(61_000));
        assert_eq!(second.end_reason.as_deref(), Some("closed-by-viewer"));

        let raw: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(raw[1]["authMode"], json!("one-time-password"));
        assert_eq!(raw[1]["knownDevice"], json!(false));
        assert_eq!(raw[1]["fingerprint"], json!("AB12 CD34 EF56 7890"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        h.clear();
        assert!(h.entries().is_empty());
        assert!(History::load(Some(path)).entries().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn corrupted_file_is_an_empty_history() {
        let dir = temp_dir("corrupt");
        let path = dir.join(HISTORY_FILE);
        std::fs::write(&path, b"{ not json").unwrap();
        let mut h = History::load(Some(path.clone()));
        assert!(h.entries().is_empty());
        h.outgoing_started("s1", "318204576", "Studio iMac", 1);
        assert_eq!(History::load(Some(path.clone())).entries().len(), 1);

        let mixed = json!([
            { "id": "ok", "direction": "incoming", "name": "A", "startedAt": 5, "endedAt": 6, "endReason": "closed" },
            { "id": "bad", "direction": "sideways", "name": "B", "startedAt": 4 },
            42
        ]);
        std::fs::write(&path, serde_json::to_vec(&mixed).unwrap()).unwrap();
        let h = History::load(Some(path));
        assert_eq!(h.entries().len(), 1);
        assert_eq!(h.entries()[0].id, "ok");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn open_entries_from_a_previous_run_are_interrupted() {
        let dir = temp_dir("interrupted");
        let path = dir.join(HISTORY_FILE);
        let mut h = History::load(Some(path.clone()));
        h.incoming_started(incoming("in1", 1_000));
        let loaded = History::load(Some(path));
        let e = &loaded.entries()[0];
        assert!(!e.is_open());
        assert_eq!(e.ended_at, None);
        assert_eq!(e.end_reason.as_deref(), Some(INTERRUPTED));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn reconnects_and_retries_stay_one_entry() {
        let mut h = History::load(None);
        h.outgoing_started("s1", "731204581", "731 204 581", 1_000);
        assert!(!h.outgoing_status("s1", SessionStatus::Connecting, None, 1_000));
        assert!(h.outgoing_status(
            "s1",
            SessionStatus::Closed,
            Some(CloseCode::WrongPassword),
            2_000
        ));
        let e = &h.entries()[0];
        assert_eq!(e.outcome.as_deref(), Some("wrong-password"));
        assert_eq!(e.ended_at, Some(2_000));

        assert!(h.outgoing_status("s1", SessionStatus::Connecting, None, 3_000));
        assert!(h.entries()[0].is_open());
        assert_eq!(h.entries()[0].outcome, None);
        assert!(h.outgoing_status("s1", SessionStatus::Connected, None, 4_000));
        assert!(h.outgoing_details(
            "s1",
            Some("Office PC"),
            Some(Os::Windows),
            AuthMode::PermanentPassword,
            "A0C4 5E19 77B2 3D60"
        ));
        assert!(!h.outgoing_details(
            "s1",
            None,
            Some(Os::Windows),
            AuthMode::PermanentPassword,
            "A0C4 5E19 77B2 3D60"
        ));
        assert!(!h.outgoing_status("s1", SessionStatus::Reconnecting, None, 5_000));
        assert!(!h.outgoing_status("s1", SessionStatus::Restarting, None, 6_000));
        assert!(!h.outgoing_status("s1", SessionStatus::Connected, None, 7_000));
        assert!(h.outgoing_status(
            "s1",
            SessionStatus::Closed,
            Some(CloseCode::PeerLeft),
            8_000
        ));
        assert!(!h.outgoing_status(
            "s1",
            SessionStatus::Closed,
            Some(CloseCode::ClosedByMe),
            9_000
        ));
        let before = h.entries();

        assert!(h.outgoing_status("s1", SessionStatus::Reconnecting, None, 10_000));
        assert!(h.entries()[0].is_open());
        assert_eq!(h.entries()[0].outcome.as_deref(), Some(CONNECTED));
        assert!(h.outgoing_status(
            "s1",
            SessionStatus::Closed,
            Some(CloseCode::PeerLeft),
            8_000
        ));
        assert_eq!(h.entries(), before);

        let list = h.entries();
        assert_eq!(list.len(), 1);
        let e = &list[0];
        assert_eq!(e.name, "Office PC");
        assert_eq!(e.outcome.as_deref(), Some(CONNECTED));
        assert_eq!(e.end_reason.as_deref(), Some("peer-left"));
        assert_eq!(e.ended_at, Some(8_000));
        assert_eq!(e.auth_mode, Some(AuthMode::PermanentPassword));
    }

    #[test]
    fn claimed_ids_are_normalized_or_dropped() {
        let mut h = History::load(None);
        let mut spaced = incoming("a", 1);
        spaced.device_id = Some("204 718 593".into());
        h.incoming_started(spaced);
        let mut junk = incoming("b", 2);
        junk.device_id = Some("<script>".into());
        h.incoming_started(junk);
        let list = h.entries();
        assert_eq!(list[1].device_id.as_deref(), Some("204718593"));
        assert_eq!(list[0].device_id, None);
    }

    #[test]
    fn quitting_ends_open_sessions() {
        let mut h = History::load(None);
        h.incoming_started(incoming("in1", 1_000));
        h.outgoing_started("connecting", "915538207", "Build Server", 2_000);
        h.outgoing_started("connected", "482913675", "Studio iMac", 3_000);
        h.outgoing_status("connected", SessionStatus::Connected, None, 3_500);
        assert!(h.finish_open(10_000));
        assert!(!h.finish_open(11_000));
        let list = h.entries();
        assert!(list.iter().all(|e| e.ended_at == Some(10_000)));
        let by_id = |id: &str| list.iter().find(|e| e.id == id).unwrap().clone();
        assert_eq!(by_id("in1").end_reason.as_deref(), Some(CLOSED_BY_HOST));
        assert_eq!(by_id("connecting").outcome.as_deref(), Some("closed-by-me"));
        assert_eq!(
            by_id("connected").end_reason.as_deref(),
            Some("closed-by-me")
        );
    }

    #[test]
    fn json_shape_matches_app_api() {
        let mut h = History::load(None);
        h.outgoing_started("s1", "318204576", "Studio iMac", 1_000);
        assert_eq!(
            serde_json::to_value(&h.entries()[0]).unwrap(),
            json!({
                "id": "s1", "direction": "outgoing", "deviceId": "318204576", "name": "Studio iMac", "os": null,
                "knownDevice": false, "fingerprint": null, "authMode": null, "startedAt": 1000, "endedAt": null,
                "outcome": null, "endReason": null
            })
        );
    }
}
