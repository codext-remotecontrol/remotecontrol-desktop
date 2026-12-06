use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde_json::Value;
use tauri::ipc::{Channel, InvokeResponseBody};

use super::MockBackend;
use crate::backend::{AppEvent, Backend, SessionSink, Shell};
use crate::types::*;

#[derive(Default)]
struct RecordingShell {
    events: Mutex<Vec<AppEvent>>,
}

impl Shell for RecordingShell {
    fn emit(&self, event: AppEvent) {
        self.events.lock().push(event);
    }
}

#[derive(Default)]
struct Recorded {
    events: Mutex<Vec<Value>>,
    frames: Mutex<Vec<Vec<u8>>>,
}

impl Recorded {
    fn sink(self: &Arc<Self>) -> SessionSink {
        let rec = self.clone();
        let events = Channel::<InvokeResponseBody>::new(move |body| {
            if let InvokeResponseBody::Json(json) = body {
                rec.events.lock().push(serde_json::from_str(&json).unwrap());
            }
            Ok(())
        });
        let rec = self.clone();
        let video = Channel::<InvokeResponseBody>::new(move |body| {
            if let InvokeResponseBody::Raw(bytes) = body {
                rec.frames.lock().push(bytes);
            }
            Ok(())
        });
        SessionSink::new(events, video)
    }

    fn statuses(&self) -> Vec<String> {
        self.events
            .lock()
            .iter()
            .filter(|e| e["type"] == "status")
            .map(|e| match e.get("code") {
                Some(code) => format!("closed:{}", code.as_str().unwrap()),
                None => e["status"].as_str().unwrap().to_string(),
            })
            .collect()
    }

    fn has(&self, kind: &str) -> bool {
        self.events.lock().iter().any(|e| e["type"] == kind)
    }
}

fn setup() -> (MockBackend, Arc<RecordingShell>) {
    let shell = Arc::new(RecordingShell::default());
    (MockBackend::new(shell.clone(), None), shell)
}

async fn wait_for(rec: &Recorded, status: &str, timeout_ms: u64) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(timeout_ms) {
        if rec.statuses().iter().any(|s| s == status) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("status {status} not reached, got {:?}", rec.statuses());
}

async fn open(backend: &MockBackend, id: &str, password: Option<&str>) -> (String, Arc<Recorded>) {
    let sid = backend
        .connect(id.into(), password.map(str::to_string), false)
        .await
        .unwrap();
    let rec = Arc::new(Recorded::default());
    let snapshot = backend
        .session_attach(sid.clone(), rec.sink())
        .await
        .unwrap();
    assert_eq!(snapshot.session_id, sid);
    (sid, rec)
}

#[test]
fn approval_flow_streams_video_and_disconnects() {
    tauri::async_runtime::block_on(async {
        let (backend, shell) = setup();
        let (sid, rec) = open(&backend, "123 456 785", None).await;
        wait_for(&rec, "awaiting-approval", 2000).await;
        let sas = rec
            .events
            .lock()
            .iter()
            .find_map(|e| e["sas"].as_str().map(str::to_string))
            .unwrap();
        assert_eq!(sas.len(), 6);
        wait_for(&rec, "connected", 4000).await;
        assert!(
            rec.has("host")
                && rec.has("video-config")
                && rec.has("cursor-shape")
                && rec.has("permissions")
        );
        let state = backend.app_state().await.unwrap();
        assert_eq!(state.viewer_sessions.len(), 1);
        assert_eq!(state.viewer_sessions[0].device_id, "123456785");

        tokio::time::sleep(Duration::from_millis(1300)).await;
        let frames = rec.frames.lock().clone();
        assert!(frames.len() >= 5, "only {} frames", frames.len());
        assert_eq!(frames[0][4] & 1, 1);
        assert_eq!(&frames[0][16..21], &[0, 0, 0, 1, 0x67]);
        assert!(rec.has("stats"));

        let snapshot = backend
            .session_attach(sid.clone(), rec.sink())
            .await
            .unwrap();
        assert_eq!(snapshot.status, SessionStatus::Connected);
        assert_eq!(snapshot.video.unwrap().width, 1920);

        backend
            .session_input(sid.clone(), vec![InputEvent::Move { x: 0.25, y: 0.5 }])
            .await
            .unwrap();
        assert!(
            rec.events
                .lock()
                .iter()
                .any(|e| e["type"] == "cursor-pos" && e["x"] == 0.25)
        );

        backend
            .session_command(
                sid.clone(),
                SessionCommand::Chat {
                    text: "hello".into(),
                },
            )
            .await
            .unwrap();
        backend
            .session_command(
                sid.clone(),
                SessionCommand::ListDir {
                    req: 7,
                    path: String::new(),
                },
            )
            .await
            .unwrap();
        backend
            .session_command(sid.clone(), SessionCommand::SelectDisplay { id: 2 })
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(1700)).await;
        let events = rec.events.lock().clone();
        assert!(
            events
                .iter()
                .any(|e| e["type"] == "chat" && e["from"] == "peer")
        );
        assert!(events.iter().any(|e| e["type"] == "dir-listing"
            && e["req"] == 7
            && e["entries"].as_array().unwrap().len() > 3));
        assert!(
            events
                .iter()
                .any(|e| e["type"] == "video-config" && e["width"] == 1280)
        );

        backend
            .session_command(sid.clone(), SessionCommand::Disconnect)
            .await
            .unwrap();
        assert_eq!(rec.statuses().last().unwrap(), "closed:closed-by-me");
        assert!(
            backend
                .app_state()
                .await
                .unwrap()
                .viewer_sessions
                .is_empty()
        );
        backend
            .session_command(sid.clone(), SessionCommand::Disconnect)
            .await
            .unwrap();
        assert!(
            backend
                .session_command(sid, SessionCommand::Disconnect)
                .await
                .is_err()
        );
        assert!(
            shell
                .events
                .lock()
                .iter()
                .any(|e| matches!(e, AppEvent::AppState(_)))
        );
        let devices = backend.list_devices().await.unwrap();
        assert!(
            devices
                .iter()
                .any(|d| d.id == "123456785" && d.last_connected.is_some())
        );
    });
}

#[test]
fn password_scenarios() {
    tauri::async_runtime::block_on(async {
        let (backend, _) = setup();
        let (sid, rec) = open(&backend, "200000001", None).await;
        wait_for(&rec, "closed:password-required", 2000).await;
        backend
            .session_retry_with_password(sid.clone(), "nope".into(), false)
            .await
            .unwrap();
        wait_for(&rec, "closed:wrong-password", 2000).await;
        backend
            .session_retry_with_password(sid.clone(), "demo".into(), true)
            .await
            .unwrap();
        wait_for(&rec, "connected", 2000).await;
        let host = rec
            .events
            .lock()
            .iter()
            .find(|e| e["type"] == "host")
            .cloned()
            .unwrap();
        assert_eq!(host["authMode"], "permanent-password");
        assert!(
            backend
                .list_devices()
                .await
                .unwrap()
                .iter()
                .any(|d| d.id == "200000001" && d.has_password)
        );
        backend
            .session_command(sid, SessionCommand::Disconnect)
            .await
            .unwrap();

        let (sid, rec) = open(&backend, "200000011", Some("x")).await;
        for _ in 0..4 {
            wait_for(&rec, "closed:wrong-password", 2000).await;
            rec.events.lock().clear();
            backend
                .session_retry_with_password(sid.clone(), "x".into(), false)
                .await
                .unwrap();
        }
        wait_for(&rec, "closed:locked-out", 2000).await;
    });
}

#[test]
fn wake_up_needs_known_addresses_and_brings_the_device_online() {
    tauri::async_runtime::block_on(async {
        let (backend, _) = setup();
        let err = backend.wake_device("350672140".into()).await.unwrap_err();
        assert_eq!(err.code, "unsupported");
        let err = backend.wake_device("999888777".into()).await.unwrap_err();
        assert_eq!(err.code, "not-found");

        let (sid, rec) = open(&backend, "300000001", Some("demo")).await;
        wait_for(&rec, "connected", 3000).await;
        // The address book is written right after the connected status; give it a moment.
        let start = Instant::now();
        let (macs, saved) = loop {
            let macs = rec
                .events
                .lock()
                .iter()
                .find(|e| e["type"] == "wake-info")
                .map(|e| e["macs"].clone());
            let saved = backend
                .list_devices()
                .await
                .unwrap()
                .into_iter()
                .find(|d| d.id == "300000001" && !d.macs.is_empty());
            match (macs, saved) {
                (Some(m), Some(d)) => break (m, d),
                _ if start.elapsed() < Duration::from_secs(2) => {
                    tokio::time::sleep(Duration::from_millis(25)).await
                }
                other => panic!("no wake info recorded: {other:?}"),
            }
        };
        assert_eq!(serde_json::to_value(&saved.macs).unwrap(), macs);
        backend.wake_device("300 000 001".into()).await.unwrap();
        backend
            .session_command(sid, SessionCommand::Disconnect)
            .await
            .unwrap();

        let offline = "350672140".to_string();
        backend
            .inner
            .st
            .lock()
            .data
            .devices
            .iter_mut()
            .for_each(|d| {
                if d.id == offline {
                    d.macs = super::store::fake_macs(&offline);
                }
            });
        backend.wake_device(offline.clone()).await.unwrap();
        assert!(!backend.presence(vec![offline.clone()]).await.unwrap()[&offline].online);
        backend.inner.st.lock().woken.insert(offline.clone(), 0);
        assert!(backend.presence(vec![offline.clone()]).await.unwrap()[&offline].online);
    });
}

#[test]
fn offline_host_key_and_denied() {
    tauri::async_runtime::block_on(async {
        let (backend, _) = setup();
        let (_, offline) = open(&backend, "300000000", None).await;
        let (key_sid, key) = open(&backend, "300000002", Some("pw1234")).await;
        let (_, denied) = open(&backend, "300000003", None).await;
        wait_for(&offline, "closed:offline", 2000).await;
        assert!(!offline.statuses().contains(&"handshaking".to_string()));
        wait_for(&key, "closed:host-key-changed", 2000).await;
        backend.accept_host_key_change(key_sid).await.unwrap();
        wait_for(&key, "connected", 2000).await;
        wait_for(&denied, "awaiting-approval", 2000).await;
        wait_for(&denied, "closed:denied", 6000).await;
        let (_, again) = open(&backend, "300000002", None).await;
        wait_for(&again, "awaiting-approval", 2000).await;
    });
}

#[test]
fn relay_and_settings() {
    tauri::async_runtime::block_on(async {
        let (backend, _) = setup();
        assert_eq!(
            backend.app_state().await.unwrap().relay.status,
            RelayStatus::Connecting
        );
        assert!(
            backend
                .connect("12345678".into(), None, false)
                .await
                .unwrap_err()
                .code
                == "invalid-id"
        );
        tokio::time::sleep(Duration::from_millis(1400)).await;
        assert_eq!(
            backend.app_state().await.unwrap().relay.status,
            RelayStatus::Online
        );

        backend.debug_action("relay-offline").await.unwrap();
        let err = backend
            .connect("123456789".into(), None, false)
            .await
            .unwrap_err();
        assert_eq!(err.code, "offline");
        let state = backend.app_state().await.unwrap();
        assert_eq!(state.relay.error.as_deref(), Some("No internet connection"));
        backend.debug_action("relay-online").await.unwrap();
        tokio::time::sleep(Duration::from_millis(1400)).await;
        assert_eq!(
            backend.app_state().await.unwrap().relay.status,
            RelayStatus::Online
        );

        let patch: SettingsPatch = serde_json::from_value(
            serde_json::json!({ "relayUrl": "http://nope", "oneTimePassword": false }),
        )
        .unwrap();
        let settings = backend.update_settings(patch).await.unwrap();
        assert_eq!(settings.relay_url.as_deref(), Some("http://nope"));
        tokio::time::sleep(Duration::from_millis(1400)).await;
        let state = backend.app_state().await.unwrap();
        assert_eq!(
            (state.relay.status, state.relay.custom),
            (RelayStatus::Error, true)
        );
        assert_eq!(state.one_time_password, None);
        assert!(backend.refresh_one_time_password().await.is_err());

        let patch: SettingsPatch = serde_json::from_value(
            serde_json::json!({ "relayUrl": null, "oneTimePassword": true }),
        )
        .unwrap();
        backend.update_settings(patch).await.unwrap();
        let otp = backend.refresh_one_time_password().await.unwrap();
        assert_eq!(otp.len(), 6);
        assert_eq!(
            backend.app_state().await.unwrap().one_time_password,
            Some(otp)
        );

        assert!(
            backend
                .test_relay("wss://relay.example".into())
                .await
                .unwrap()
                .ok
        );
        assert!(!backend.test_relay("relay.example".into()).await.unwrap().ok);
        assert!(
            backend
                .set_permanent_password(Some("abc".into()))
                .await
                .is_err()
        );
        backend
            .set_permanent_password(Some("secret-pw".into()))
            .await
            .unwrap();
        assert!(backend.app_state().await.unwrap().permanent_password_set);

        let presence = backend
            .presence(vec!["350 672 140".into(), "482913675".into(), "x".into()])
            .await
            .unwrap();
        assert!(!presence["350 672 140"].online && presence["350 672 140"].last_seen.is_some());
        assert!(presence["482913675"].online);
        assert_eq!(presence["x"].last_seen, None);

        let saved = backend
            .save_device(SaveDeviceRequest {
                id: "555 444 333".into(),
                name: Some("Lab".into()),
                password: Some(Some("pw".into())),
                pinned: Some(true),
                group: None,
            })
            .await
            .unwrap();
        assert!(saved.has_password && saved.pinned && saved.name == "Lab");
        let devices = backend.list_devices().await.unwrap();
        assert!(
            devices
                .iter()
                .take_while(|d| d.pinned)
                .any(|d| d.id == "555444333")
        );
        assert!(!devices.last().unwrap().pinned);
        backend.remove_device("555444333".into()).await.unwrap();
        assert!(backend.remove_device("555444333".into()).await.is_err());
    });
}

#[test]
fn incoming_and_host_sessions() {
    tauri::async_runtime::block_on(async {
        let (backend, shell) = setup();
        backend.debug_action("incoming").await.unwrap();
        let request_id = shell
            .events
            .lock()
            .iter()
            .find_map(|e| match e {
                AppEvent::IncomingRequest { request_id } => Some(request_id.clone()),
                _ => None,
            })
            .unwrap();
        let request = backend.incoming_get(request_id.clone()).await.unwrap();
        assert_eq!(request.viewer_name, "Daniel's MacBook Pro");
        assert_eq!(request.sas.len(), 6);
        let limited = Permissions {
            control: false,
            ..Permissions::default()
        };
        backend
            .incoming_respond(request_id.clone(), true, Some(limited))
            .await
            .unwrap();
        assert!(
            backend
                .incoming_respond(request_id, false, None)
                .await
                .is_err()
        );
        let state = backend.app_state().await.unwrap();
        assert_eq!(state.host_sessions.len(), 1);
        assert!(!state.host_sessions[0].permissions.control);
        let sid = state.host_sessions[0].session_id.clone();
        backend.host_chat(sid.clone(), "hi".into()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(2200)).await;
        let chats = shell
            .events
            .lock()
            .iter()
            .filter(|e| matches!(e, AppEvent::HostChat(_)))
            .count();
        assert_eq!(chats, 3);
        backend
            .host_session_update(sid.clone(), Permissions::default())
            .await
            .unwrap();
        backend.host_session_disconnect(sid).await.unwrap();
        assert!(backend.app_state().await.unwrap().host_sessions.is_empty());

        backend.debug_action("incoming").await.unwrap();
        let declined = shell
            .events
            .lock()
            .iter()
            .rev()
            .find_map(|e| match e {
                AppEvent::IncomingRequest { request_id } => Some(request_id.clone()),
                _ => None,
            })
            .unwrap();
        backend
            .incoming_respond(declined, false, None)
            .await
            .unwrap();
        assert!(backend.app_state().await.unwrap().host_sessions.is_empty());
        assert_eq!(
            backend.debug_action("nope").await.unwrap_err().code,
            "unsupported"
        );
    });
}

#[test]
fn history_keeps_one_entry_per_session() {
    tauri::async_runtime::block_on(async {
        let (backend, shell) = setup();
        assert!(!backend.list_history().await.unwrap().is_empty());
        backend.clear_history().await.unwrap();
        assert!(backend.list_history().await.unwrap().is_empty());

        let (sid, rec) = open(&backend, "200000001", None).await;
        wait_for(&rec, "closed:password-required", 2000).await;
        let first = backend.list_history().await.unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].outcome.as_deref(), Some("password-required"));
        backend
            .session_retry_with_password(sid.clone(), "demo".into(), false)
            .await
            .unwrap();
        wait_for(&rec, "connected", 2000).await;
        backend
            .session_command(sid.clone(), SessionCommand::Disconnect)
            .await
            .unwrap();
        wait_for(&rec, "closed:closed-by-me", 2000).await;

        let (_, offline) = open(&backend, "300000000", None).await;
        wait_for(&offline, "closed:offline", 2000).await;

        let list = backend.list_history().await.unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].outcome.as_deref(), Some("offline"));
        assert_eq!(list[0].end_reason, None);
        let e = &list[1];
        assert_eq!(e.id, sid);
        assert_eq!(e.direction, crate::history::Direction::Outgoing);
        assert_eq!(e.device_id.as_deref(), Some("200000001"));
        assert_eq!(e.outcome.as_deref(), Some("connected"));
        assert_eq!(e.end_reason.as_deref(), Some("closed-by-me"));
        assert_eq!(e.auth_mode, Some(AuthMode::PermanentPassword));
        assert!(e.fingerprint.is_some() && e.ended_at.is_some());

        backend.debug_action("host-session").await.unwrap();
        let host = backend.app_state().await.unwrap().host_sessions[0].clone();
        let open_entry = backend.list_history().await.unwrap()[0].clone();
        assert_eq!(open_entry.id, host.session_id);
        assert_eq!(open_entry.direction, crate::history::Direction::Incoming);
        assert!(open_entry.is_open());
        backend
            .host_session_disconnect(host.session_id)
            .await
            .unwrap();
        let ended = backend.list_history().await.unwrap()[0].clone();
        assert_eq!(ended.end_reason.as_deref(), Some("closed-by-host"));
        assert!(
            shell
                .events
                .lock()
                .iter()
                .any(|e| matches!(e, AppEvent::HistoryChanged))
        );
    });
}

#[test]
fn devices_move_between_groups() {
    tauri::async_runtime::block_on(async {
        let (backend, _) = setup();
        let save = |group: Option<Option<&str>>| SaveDeviceRequest {
            id: "482 913 675".into(),
            group: group.map(|g| g.map(str::to_string)),
            ..Default::default()
        };
        let d = backend
            .save_device(save(Some(Some("  Lab  "))))
            .await
            .unwrap();
        assert_eq!(d.group.as_deref(), Some("Lab"));
        let d = backend.save_device(save(None)).await.unwrap();
        assert_eq!(d.group.as_deref(), Some("Lab"));
        let d = backend.save_device(save(Some(Some("")))).await.unwrap();
        assert_eq!(d.group, None);
        let long = "x".repeat(41);
        let err = backend
            .save_device(save(Some(Some(&long))))
            .await
            .unwrap_err();
        assert_eq!(err.code, "invalid-argument");
        let groups: Vec<_> = backend
            .list_devices()
            .await
            .unwrap()
            .into_iter()
            .filter_map(|d| d.group)
            .collect();
        assert!(groups.contains(&"Office".to_string()) && groups.contains(&"Family".to_string()));
    });
}

#[test]
fn screenshots_need_a_session_and_a_png() {
    tauri::async_runtime::block_on(async {
        let (backend, _) = setup();
        let (sid, rec) = open(&backend, "200000004", Some("x")).await;
        wait_for(&rec, "connected", 3000).await;
        let png = "iVBORw0KGgoAAAANSUhEUg==".to_string();
        let path = backend
            .save_screenshot(sid.clone(), png.clone())
            .await
            .unwrap();
        assert!(
            path.ends_with(".png") && path.contains("RemoteControl - "),
            "{path}"
        );
        let err = backend
            .save_screenshot(sid, "R0lGODlh".into())
            .await
            .unwrap_err();
        assert_eq!(err.code, "invalid-argument");
        let err = backend
            .save_screenshot("nope".into(), png)
            .await
            .unwrap_err();
        assert_eq!(err.code, "not-found");
    });
}

#[test]
fn recording_reports_its_file_and_ends_with_the_session() {
    tauri::async_runtime::block_on(async {
        let (backend, _) = setup();
        let (sid, rec) = open(&backend, "200000004", Some("x")).await;
        wait_for(&rec, "connected", 3000).await;
        let record = |enabled| SessionCommand::Record {
            enabled,
            dir: Some("/tmp/rc".into()),
        };
        let recordings = |rec: &Recorded| -> Vec<Value> {
            rec.events
                .lock()
                .iter()
                .filter(|e| e["type"] == "recording")
                .cloned()
                .collect()
        };
        backend
            .session_command(sid.clone(), record(true))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        backend
            .session_command(sid.clone(), record(false))
            .await
            .unwrap();
        let events = recordings(&rec);
        assert_eq!(events[0]["active"], true);
        assert_eq!(events[0]["path"], Value::Null);
        let last = events.last().unwrap();
        assert_eq!(last["active"], false);
        let path = std::path::Path::new(last["path"].as_str().unwrap());
        let name = path.file_name().unwrap().to_str().unwrap();
        assert_eq!(path.parent(), Some(std::path::Path::new("/tmp/rc")));
        assert!(
            name.starts_with("RemoteControl - ") && name.ends_with(".mp4"),
            "{name}"
        );
        assert!(last["durationMs"].as_u64().unwrap() >= 400);

        backend
            .session_command(sid.clone(), record(true))
            .await
            .unwrap();
        backend
            .session_command(sid, SessionCommand::Disconnect)
            .await
            .unwrap();
        let events = recordings(&rec);
        assert_eq!(events.last().unwrap()["active"], false);
    });
}
