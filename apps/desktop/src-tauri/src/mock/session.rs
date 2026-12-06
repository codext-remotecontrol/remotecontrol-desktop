//! One simulated viewer session: connection flow, host events, video thread, chat, files.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use rand::Rng;
use tauri::async_runtime::JoinHandle;

use super::scene::{Dot, Scene, SceneInput};
use super::{Inner, files, spawn};
use crate::backend::{BackendError, BackendResult, SessionSink};
use crate::h264::{H264TestEncoder, I420};
use crate::types::*;
use crate::video;

#[derive(Clone, Debug)]
pub struct HostProfile {
    pub name: String,
    pub os: Os,
    pub hostname: String,
}

impl HostProfile {
    pub fn encoder(&self) -> &'static str {
        match self.os {
            Os::Macos => "VideoToolbox H.264",
            Os::Windows => "Media Foundation H.264",
            _ => "OpenH264",
        }
    }

    pub fn displays(&self) -> Vec<DisplayInfo> {
        let (first, second) = match self.os {
            Os::Macos => ("Built-in Display", "LG UltraFine"),
            Os::Windows => ("Generic PnP Monitor", "DELL P2419H"),
            _ => ("eDP-1", "HDMI-1"),
        };
        vec![
            DisplayInfo {
                id: 1,
                name: first.into(),
                width: 1920,
                height: 1080,
                scale: 1.0,
                x: 0,
                y: 0,
                primary: true,
            },
            DisplayInfo {
                id: 2,
                name: second.into(),
                width: 1280,
                height: 800,
                scale: 1.0,
                x: 1920,
                y: 0,
                primary: false,
            },
        ]
    }
}

pub struct SessionConfig {
    pub password: Option<String>,
    pub stored_password: bool,
    pub remember: bool,
    pub quality: Quality,
    pub direct_connections: bool,
}

struct Transfer {
    state: FileTransfer,
    task: Option<JoinHandle<()>>,
}

struct Recording {
    info: RecordingInfo,
    ticker: JoinHandle<()>,
}

#[derive(Clone)]
struct RecordingInfo {
    path: String,
    started_at: u64,
    since: Instant,
}

impl RecordingInfo {
    fn event(&self, active: bool, path: bool) -> SessionEvent {
        let ms = self.since.elapsed().as_millis() as u64;
        SessionEvent::Recording {
            active,
            path: path.then(|| self.path.clone()),
            started_at: self.started_at,
            duration_ms: ms,
            bytes: ms * 310,
            error: None,
        }
    }
}

struct State {
    status: SessionStatus,
    sas: Option<String>,
    code: Option<CloseCode>,
    reason: Option<String>,
    host: Option<HostEvent>,
    video: Option<VideoConfig>,
    password: Option<String>,
    stored_password: bool,
    remember: bool,
    wrong_tries: u32,
    flow: Option<JoinHandle<()>>,
    tasks: Vec<JoinHandle<()>>,
    video_stop: Option<Arc<AtomicBool>>,
    transfers: HashMap<u32, Transfer>,
    next_transfer: u32,
    auth_mode: AuthMode,
    permissions: Permissions,
    replies: usize,
    direct_connections: bool,
    recording: Option<Recording>,
}

struct VideoCtl {
    display: DisplayInfo,
    force_key: bool,
    native: bool,
    quality: Quality,
    fps: u32,
    cursor: (f64, f64),
    last_input: Instant,
    dots: Vec<Dot>,
    typed: usize,
    connected_at: Instant,
    lan_after: Option<Instant>,
}

struct Shared {
    sink: Mutex<Option<SessionSink>>,
    ctl: Mutex<VideoCtl>,
    seq: AtomicU32,
    started: Instant,
}

impl Shared {
    fn emit(&self, event: SessionEvent) {
        let sink = self.sink.lock().clone();
        if let Some(sink) = sink {
            sink.event(event);
        }
    }

    fn video(&self, packet: Vec<u8>) {
        let sink = self.sink.lock().clone();
        if let Some(sink) = sink {
            sink.video(packet);
        }
    }
}

pub struct Session {
    pub id: String,
    pub device_id: String,
    pub profile: HostProfile,
    pub created: Instant,
    inner: Weak<Inner>,
    st: Mutex<State>,
    shared: Arc<Shared>,
}

const REPLIES: [&str; 5] = [
    "Sure, go ahead.",
    "Got it, thanks!",
    "One moment, I'm switching windows.",
    "I can see your cursor moving.",
    "Perfect, that worked.",
];

const MAX_WRONG_TRIES: u32 = 5;

fn sas() -> String {
    format!("{:06}", rand::thread_rng().gen_range(0..1_000_000))
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn target_fps(quality: Quality) -> u32 {
    match quality {
        Quality::Speed => 60,
        Quality::Balanced | Quality::Quality => 30,
    }
}

impl Session {
    pub fn new(
        id: String,
        device_id: String,
        profile: HostProfile,
        inner: Weak<Inner>,
        cfg: SessionConfig,
    ) -> Arc<Self> {
        let display = profile.displays().remove(0);
        let now = Instant::now();
        Arc::new(Self {
            id,
            device_id,
            profile,
            created: now,
            inner,
            st: Mutex::new(State {
                status: SessionStatus::Connecting,
                sas: None,
                code: None,
                reason: None,
                host: None,
                video: None,
                password: cfg.password,
                stored_password: cfg.stored_password,
                remember: cfg.remember,
                wrong_tries: 0,
                flow: None,
                tasks: Vec::new(),
                video_stop: None,
                transfers: HashMap::new(),
                next_transfer: 1,
                auth_mode: AuthMode::Approved,
                permissions: Permissions::default(),
                replies: 0,
                direct_connections: cfg.direct_connections,
                recording: None,
            }),
            shared: Arc::new(Shared {
                sink: Mutex::new(None),
                ctl: Mutex::new(VideoCtl {
                    display,
                    force_key: true,
                    native: false,
                    quality: cfg.quality,
                    fps: target_fps(cfg.quality),
                    cursor: (0.5, 0.5),
                    last_input: now,
                    dots: Vec::new(),
                    typed: 0,
                    connected_at: now,
                    lan_after: None,
                }),
                seq: AtomicU32::new(0),
                started: now,
            }),
        })
    }

    pub fn status(&self) -> SessionStatus {
        self.st.lock().status
    }

    fn emit(&self, event: SessionEvent) {
        self.shared.emit(event);
    }

    fn notify_app(&self) {
        if let Some(inner) = self.inner.upgrade() {
            inner.emit_app_state();
        }
    }

    fn set_status(
        &self,
        status: SessionStatus,
        sas: Option<String>,
        code: Option<CloseCode>,
        reason: Option<&str>,
    ) {
        let stop = {
            let mut st = self.st.lock();
            st.status = status;
            st.sas = sas.clone();
            st.code = code;
            st.reason = reason.map(str::to_string);
            if status != SessionStatus::Connected {
                st.video_stop.take()
            } else {
                None
            }
        };
        if let Some(stop) = stop {
            stop.store(true, Ordering::Relaxed);
        }
        self.emit(SessionEvent::Status {
            status,
            sas,
            reason: reason.map(str::to_string),
            code,
        });
        if let Some(inner) = self.inner.upgrade() {
            inner.history(|h| h.outgoing_status(&self.id, status, code, now_ms()));
        }
        self.notify_app();
    }

    fn close(&self, code: CloseCode) {
        let reason = match code {
            CloseCode::Offline => "The remote computer is offline.",
            CloseCode::WrongPassword => "The password is not correct.",
            CloseCode::LockedOut => "Too many wrong passwords. Try again later.",
            CloseCode::Denied => "The remote user declined the connection.",
            CloseCode::PasswordRequired => {
                "This computer only accepts connections with a password."
            }
            CloseCode::HostKeyChanged => "The identity of the remote computer has changed.",
            CloseCode::ClosedByMe => "You ended the session.",
            CloseCode::ClosedByHost => "The remote user ended the session.",
            _ => "The connection was lost.",
        };
        self.record(false, None);
        self.set_status(SessionStatus::Closed, None, Some(code), Some(reason));
    }

    /// Starts (or restarts) the connection flow.
    pub fn start(self: &Arc<Self>) {
        self.stop_all();
        let this = self.clone();
        let handle = spawn(async move { this.run_flow().await });
        self.st.lock().flow = Some(handle);
    }

    fn stop_all(&self) {
        let (flow, tasks, stop, transfers) = {
            let mut st = self.st.lock();
            let transfers: Vec<_> = st
                .transfers
                .values_mut()
                .filter_map(|t| t.task.take())
                .collect();
            (
                st.flow.take(),
                std::mem::take(&mut st.tasks),
                st.video_stop.take(),
                transfers,
            )
        };
        if let Some(flow) = flow {
            flow.abort();
        }
        for t in tasks.into_iter().chain(transfers) {
            t.abort();
        }
        if let Some(stop) = stop {
            stop.store(true, Ordering::Relaxed);
        }
    }

    /// Stops everything without emitting (the window is gone).
    pub fn shutdown(&self) {
        self.stop_all();
        let recording = {
            let mut st = self.st.lock();
            st.status = SessionStatus::Closed;
            st.recording.take()
        };
        if let Some(rec) = recording {
            rec.ticker.abort();
        }
        *self.shared.sink.lock() = None;
    }

    async fn run_flow(self: Arc<Self>) {
        let digit = self.device_id.bytes().last().map(|b| b - b'0').unwrap_or(9);
        self.set_status(SessionStatus::Connecting, None, None, None);
        if digit == 0 {
            tokio::time::sleep(ms(800)).await;
            self.close(CloseCode::Offline);
            return;
        }
        tokio::time::sleep(ms(600)).await;
        self.set_status(SessionStatus::Handshaking, None, None, None);
        tokio::time::sleep(ms(400)).await;

        let (password, stored, tries) = {
            let st = self.st.lock();
            (st.password.clone(), st.stored_password, st.wrong_tries)
        };
        let key_accepted = self
            .inner
            .upgrade()
            .map(|i| i.host_key_accepted(&self.device_id))
            .unwrap_or(false);
        match digit {
            1 => {
                if tries >= MAX_WRONG_TRIES {
                    self.close(CloseCode::LockedOut);
                    return;
                }
                match password.as_deref() {
                    None if stored => self.enter_connected(AuthMode::PermanentPassword),
                    None => self.close(CloseCode::PasswordRequired),
                    Some("demo") => self.enter_connected(AuthMode::PermanentPassword),
                    Some(_) => {
                        let tries = {
                            let mut st = self.st.lock();
                            st.wrong_tries += 1;
                            st.wrong_tries
                        };
                        self.close(if tries >= MAX_WRONG_TRIES {
                            CloseCode::LockedOut
                        } else {
                            CloseCode::WrongPassword
                        });
                    }
                }
            }
            2 if !key_accepted => self.close(CloseCode::HostKeyChanged),
            3 => {
                self.set_status(SessionStatus::AwaitingApproval, Some(sas()), None, None);
                tokio::time::sleep(ms(4000)).await;
                self.close(CloseCode::Denied);
            }
            _ => {
                if password.is_some() {
                    self.enter_connected(AuthMode::OneTimePassword);
                } else if stored {
                    self.enter_connected(AuthMode::PermanentPassword);
                } else {
                    self.set_status(SessionStatus::AwaitingApproval, Some(sas()), None, None);
                    tokio::time::sleep(ms(2500)).await;
                    self.enter_connected(AuthMode::Approved);
                }
            }
        }
    }

    fn fingerprint(&self) -> String {
        let generation = if self.device_id.ends_with('2') { 1 } else { 0 };
        super::store::fake_fingerprint(&self.device_id, generation)
    }

    fn enter_connected(self: &Arc<Self>, auth_mode: AuthMode) {
        let displays = self.profile.displays();
        let fingerprint = self.fingerprint();
        let remember_password = {
            let mut st = self.st.lock();
            st.auth_mode = auth_mode;
            let display_id = self.shared.ctl.lock().display.id;
            let display = displays
                .iter()
                .find(|d| d.id == display_id)
                .cloned()
                .unwrap_or_else(|| displays[0].clone());
            st.host = Some(HostEvent {
                name: self.profile.name.clone(),
                os: self.profile.os,
                hostname: self.profile.hostname.clone(),
                displays: displays.clone(),
                active_display: display.id,
                permissions: st.permissions,
                auth_mode,
                fingerprint: fingerprint.clone(),
                features: vec![
                    "restart".into(),
                    "lock".into(),
                    "autostart".into(),
                    "wake-info".into(),
                ],
            });
            st.video = Some(VideoConfig {
                display: display.id,
                width: display.width,
                height: display.height,
                codec: VideoCodec::H264,
            });
            st.remember && (st.password.is_some() || st.stored_password)
        };

        self.send_host_events();
        if let Some(inner) = self.inner.upgrade() {
            inner.history(|h| {
                h.outgoing_details(
                    &self.id,
                    None,
                    Some(self.profile.os),
                    auth_mode,
                    &fingerprint,
                )
            });
        }
        self.set_status(SessionStatus::Connected, None, None, None);
        self.emit(SessionEvent::WakeInfo {
            macs: super::store::fake_macs(&self.device_id),
        });
        self.send_cursor_events();
        if let Some(inner) = self.inner.upgrade() {
            inner.record_connection(
                &self.device_id,
                &self.profile,
                &fingerprint,
                remember_password,
            );
        }
        self.start_video();
    }

    fn send_host_events(&self) {
        let (host, video) = {
            let st = self.st.lock();
            (st.host.clone(), st.video.clone())
        };
        if let Some(host) = host {
            self.emit(SessionEvent::Host(host));
        }
        if let Some(video) = video {
            self.emit(SessionEvent::VideoConfig(video));
        }
    }

    fn send_cursor_events(&self) {
        let permissions = self.st.lock().permissions;
        self.emit(SessionEvent::Permissions { permissions });
        let cursor = super::cursor_image();
        self.emit(SessionEvent::CursorShape {
            id: 1,
            width: cursor.width,
            height: cursor.height,
            hot_x: cursor.hot_x,
            hot_y: cursor.hot_y,
            png: cursor.png_data_url.clone(),
        });
        self.emit(SessionEvent::CursorRef { id: 1 });
        let (x, y) = self.shared.ctl.lock().cursor;
        self.emit(SessionEvent::CursorPos {
            x,
            y,
            visible: true,
        });
    }

    fn start_video(&self) {
        let stop = Arc::new(AtomicBool::new(false));
        let direct = {
            let mut st = self.st.lock();
            if let Some(old) = st.video_stop.replace(stop.clone()) {
                old.store(true, Ordering::Relaxed);
            }
            st.direct_connections
        };
        {
            let mut ctl = self.shared.ctl.lock();
            let now = Instant::now();
            ctl.force_key = true;
            ctl.connected_at = now;
            ctl.lan_after = direct.then(|| now + Duration::from_secs(3));
        }
        let shared = self.shared.clone();
        let encoder = self.profile.encoder();
        let spawned = std::thread::Builder::new()
            .name(format!(
                "rc-mock-video-{}",
                &self.id[..6.min(self.id.len())]
            ))
            .spawn(move || video_loop(shared, stop, encoder));
        if let Err(e) = spawned {
            tracing::error!("could not start the video thread: {e}");
        }
    }

    pub fn attach(self: &Arc<Self>, sink: SessionSink) -> SessionSnapshot {
        *self.shared.sink.lock() = Some(sink);
        self.shared.ctl.lock().force_key = true;
        let st = self.st.lock();
        let snapshot = SessionSnapshot {
            session_id: self.id.clone(),
            device_id: self.device_id.clone(),
            status: st.status,
            sas: st.sas.clone(),
            host: st.host.clone(),
            video: st.video.clone(),
            code: st.code,
            reason: st.reason.clone(),
        };
        if st.status == SessionStatus::Connected {
            let this = self.clone();
            drop(st);
            self.track(spawn(async move {
                tokio::time::sleep(ms(50)).await;
                this.send_host_events();
                this.send_cursor_events();
            }));
        }
        snapshot
    }

    fn track(&self, handle: JoinHandle<()>) {
        let mut st = self.st.lock();
        st.tasks.retain(|t| !t.inner().is_finished());
        st.tasks.push(handle);
    }

    pub fn retry(self: &Arc<Self>, password: String, remember: bool) {
        {
            let mut st = self.st.lock();
            let password = password.trim().to_string();
            st.password = (!password.is_empty()).then_some(password);
            st.remember = remember;
        }
        self.start();
    }

    /// The relay went away: connected sessions wait for it.
    pub fn pause_for_relay(&self) {
        if self.status() == SessionStatus::Connected {
            self.set_status(
                SessionStatus::Reconnecting,
                None,
                None,
                Some("Reconnecting to the relay server..."),
            );
        }
    }

    pub fn resume_after_relay(self: &Arc<Self>) {
        if self.status() == SessionStatus::Reconnecting {
            self.set_status(SessionStatus::Connected, None, None, None);
            self.start_video();
        }
    }

    pub fn input(&self, events: Vec<InputEvent>) {
        {
            let st = self.st.lock();
            if st.status != SessionStatus::Connected || !st.permissions.control {
                return;
            }
        }
        let mut moved = None;
        {
            let mut ctl = self.shared.ctl.lock();
            for event in events {
                ctl.last_input = Instant::now();
                match event {
                    InputEvent::Move { x, y } => {
                        if x.is_finite() && y.is_finite() {
                            ctl.cursor = (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
                            moved = Some(ctl.cursor);
                        }
                    }
                    InputEvent::Button {
                        button: MouseButton::Left,
                        down: true,
                    } => {
                        let (x, y) = ctl.cursor;
                        let color = ctl.dots.len() as u8;
                        ctl.dots.push(Dot { x, y, color });
                        if ctl.dots.len() > 64 {
                            ctl.dots.remove(0);
                        }
                    }
                    InputEvent::Key { code, down: true } => match code.as_str() {
                        "Backspace" => ctl.typed = ctl.typed.saturating_sub(1),
                        "Enter" | "NumpadEnter" | "Escape" => ctl.typed = 0,
                        c if printable(c) => ctl.typed += 1,
                        _ => {}
                    },
                    InputEvent::Text { text } => ctl.typed += text.chars().count(),
                    _ => {}
                }
            }
        }
        if let Some((x, y)) = moved {
            self.emit(SessionEvent::CursorPos {
                x,
                y,
                visible: true,
            });
        }
    }

    pub fn command(self: &Arc<Self>, command: SessionCommand) -> BackendResult<()> {
        if let SessionCommand::Record { enabled, dir } = command {
            self.record(enabled, dir);
            return Ok(());
        }
        if let SessionCommand::Disconnect = command {
            if self.status().is_active() {
                self.stop_all();
                self.close(CloseCode::ClosedByMe);
            }
            return Ok(());
        }
        if self.status() != SessionStatus::Connected {
            return Err(BackendError::invalid_argument(
                "The session is not connected",
            ));
        }
        match command {
            SessionCommand::SelectDisplay { id } => self.select_display(id),
            SessionCommand::Quality { quality, max_fps } => {
                let mut ctl = self.shared.ctl.lock();
                ctl.quality = quality;
                ctl.fps = if max_fps == 0 {
                    target_fps(quality)
                } else {
                    max_fps.clamp(1, 60)
                };
                Ok(())
            }
            SessionCommand::Keyframe => {
                self.shared.ctl.lock().force_key = true;
                Ok(())
            }
            SessionCommand::DecodeMode { mode } => {
                let mut ctl = self.shared.ctl.lock();
                ctl.native = mode == DecodeMode::Native;
                ctl.force_key = true;
                Ok(())
            }
            SessionCommand::Audio { .. } => Ok(()),
            SessionCommand::ClipboardSync { enabled } => {
                if enabled {
                    let shared = self.shared.clone();
                    self.track(spawn(async move {
                        tokio::time::sleep(ms(2000)).await;
                        shared.emit(SessionEvent::Clipboard {
                            direction: ClipboardDirection::Received,
                            kind: ClipboardKind::Text,
                        });
                    }));
                }
                Ok(())
            }
            SessionCommand::Chat { text } => self.chat(text),
            SessionCommand::ListDir { req, path } => {
                let shared = self.shared.clone();
                let os = self.profile.os;
                self.track(spawn(async move {
                    tokio::time::sleep(ms(150)).await;
                    let event = match files::list(os, &path) {
                        Ok((path, entries)) => SessionEvent::DirListing {
                            req,
                            path,
                            entries,
                            error: None,
                        },
                        Err(error) => SessionEvent::DirListing {
                            req,
                            path,
                            entries: Vec::new(),
                            error: Some(error),
                        },
                    };
                    shared.emit(event);
                }));
                Ok(())
            }
            SessionCommand::FetchFile { path, save_dir } => {
                self.fetch_file(path, save_dir);
                Ok(())
            }
            SessionCommand::SendFiles { paths, dest_dir } => {
                self.send_files(paths, dest_dir);
                Ok(())
            }
            SessionCommand::CancelFile { id } => {
                self.cancel_file(id);
                Ok(())
            }
            SessionCommand::Restart | SessionCommand::LockScreen => {
                let action = if matches!(command, SessionCommand::Restart) {
                    "restart"
                } else {
                    "lock"
                };
                self.shared.emit(SessionEvent::Action {
                    action: action.into(),
                    error: None,
                });
                Ok(())
            }
            SessionCommand::LockOnDisconnect { .. } | SessionCommand::SecondFactor { .. } => Ok(()),
            SessionCommand::Record { .. } | SessionCommand::Disconnect => Ok(()),
        }
    }

    /// Pretends to record: the file appears after a moment and grows by about 2.5 Mbit/s.
    fn record(&self, enabled: bool, dir: Option<String>) {
        let mut st = self.st.lock();
        if !enabled {
            if let Some(rec) = st.recording.take() {
                drop(st);
                rec.ticker.abort();
                self.emit(rec.info.event(false, true));
            }
            return;
        }
        if st.recording.is_some() {
            return;
        }
        let dir = dir
            .map(std::path::PathBuf::from)
            .or_else(|| dirs::video_dir().map(|d| d.join("RemoteControl")))
            .unwrap_or_default();
        let name = format!(
            "RemoteControl - {} - {}.mp4",
            self.profile.name,
            chrono::Local::now().format("%Y-%m-%d %H.%M")
        );
        let info = RecordingInfo {
            path: dir.join(name).to_string_lossy().into_owned(),
            started_at: now_ms(),
            since: Instant::now(),
        };
        let shared = self.shared.clone();
        let progress = info.clone();
        let ticker = spawn(async move {
            tokio::time::sleep(ms(300)).await;
            loop {
                shared.emit(progress.event(true, true));
                tokio::time::sleep(ms(1000)).await;
            }
        });
        let first = info.event(true, false);
        st.recording = Some(Recording { info, ticker });
        drop(st);
        self.emit(first);
    }

    fn select_display(&self, id: u32) -> BackendResult<()> {
        let display = self
            .profile
            .displays()
            .into_iter()
            .find(|d| d.id == id)
            .ok_or_else(|| BackendError::invalid_argument(format!("Unknown display {id}")))?;
        let config = VideoConfig {
            display: id,
            width: display.width,
            height: display.height,
            codec: VideoCodec::H264,
        };
        {
            let mut st = self.st.lock();
            st.video = Some(config.clone());
            if let Some(host) = &mut st.host {
                host.active_display = id;
            }
        }
        {
            let mut ctl = self.shared.ctl.lock();
            ctl.display = display;
            ctl.force_key = true;
        }
        self.emit(SessionEvent::VideoConfig(config));
        Ok(())
    }

    fn chat(&self, text: String) -> BackendResult<()> {
        let text = text.trim().to_string();
        if text.is_empty() {
            return Err(BackendError::invalid_argument("The message is empty"));
        }
        self.emit(SessionEvent::Chat {
            from: ChatFrom::Me,
            text,
            ts: now_ms(),
        });
        let reply = {
            let mut st = self.st.lock();
            st.replies += 1;
            REPLIES[(st.replies - 1) % REPLIES.len()]
        };
        let shared = self.shared.clone();
        self.track(spawn(async move {
            tokio::time::sleep(ms(1500)).await;
            shared.emit(SessionEvent::Chat {
                from: ChatFrom::Peer,
                text: reply.to_string(),
                ts: now_ms(),
            });
        }));
        Ok(())
    }

    fn new_transfer(
        &self,
        name: String,
        size: u64,
        direction: TransferDirection,
        path: Option<String>,
    ) -> FileTransfer {
        let mut st = self.st.lock();
        let id = st.next_transfer;
        st.next_transfer += 1;
        let transfer = FileTransfer {
            id,
            name,
            size,
            transferred: 0,
            direction,
            status: TransferStatus::Waiting,
            path,
            error: None,
        };
        st.transfers.insert(
            id,
            Transfer {
                state: transfer.clone(),
                task: None,
            },
        );
        transfer
    }

    fn update_transfer(&self, transfer: &FileTransfer) {
        if let Some(t) = self.st.lock().transfers.get_mut(&transfer.id) {
            t.state = transfer.clone();
        }
        self.emit(SessionEvent::File {
            transfer: transfer.clone(),
        });
    }

    fn fail_transfer(&self, mut transfer: FileTransfer, error: String) {
        transfer.status = TransferStatus::Failed;
        transfer.error = Some(error);
        self.update_transfer(&transfer);
    }

    fn files_allowed(&self) -> bool {
        self.st.lock().permissions.files
    }

    fn fetch_file(self: &Arc<Self>, path: String, save_dir: Option<String>) {
        let os = self.profile.os;
        let fallback_name = path
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("file")
            .to_string();
        let info = files::file_info(os, &path);
        let name = info
            .as_ref()
            .map(|(n, _)| n.clone())
            .unwrap_or(fallback_name);
        let dir = save_dir
            .map(std::path::PathBuf::from)
            .or_else(dirs::download_dir)
            .or_else(|| dirs::home_dir().map(|h| h.join("Downloads")))
            .unwrap_or_default();
        let dest = dir.join(&name).to_string_lossy().into_owned();
        let transfer = self.new_transfer(
            name,
            info.as_ref().map(|(_, s)| *s).unwrap_or(0),
            TransferDirection::Download,
            Some(dest),
        );
        if !self.files_allowed() {
            return self.fail_transfer(
                transfer,
                "File transfer is not allowed in this session".into(),
            );
        }
        match info {
            Ok((_, size)) => {
                self.run_transfer(transfer, Duration::from_millis(3000).max(ms(size / 40_000)))
            }
            Err(e) => self.fail_transfer(transfer, e),
        }
    }

    fn send_files(self: &Arc<Self>, paths: Vec<String>, dest_dir: Option<String>) {
        let os = self.profile.os;
        let dest_dir =
            dest_dir.unwrap_or_else(|| files::join(os, &files::home_dir(os), "Downloads"));
        let this = self.clone();
        self.track(spawn(async move {
            for path in paths {
                let name = std::path::Path::new(&path)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.clone());
                let meta = tokio::fs::metadata(&path).await;
                let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
                let transfer = this.new_transfer(
                    name.clone(),
                    size,
                    TransferDirection::Upload,
                    Some(files::join(os, &dest_dir, &name)),
                );
                if !this.files_allowed() {
                    this.fail_transfer(
                        transfer,
                        "File transfer is not allowed in this session".into(),
                    );
                    continue;
                }
                match meta {
                    Ok(m) if m.is_dir() => {
                        this.fail_transfer(transfer, "Folders can't be sent yet".into())
                    }
                    Ok(_) => this.run_transfer(transfer, ms((size / 20_000).max(300))),
                    Err(_) => this.fail_transfer(transfer, "The file could not be read".into()),
                }
            }
        }));
    }

    fn run_transfer(self: &Arc<Self>, mut transfer: FileTransfer, duration: Duration) {
        let this = self.clone();
        let id = transfer.id;
        let handle = spawn(async move {
            let start = Instant::now();
            transfer.status = TransferStatus::Active;
            loop {
                let p = (start.elapsed().as_secs_f64() / duration.as_secs_f64()).min(1.0);
                transfer.transferred = (transfer.size as f64 * p) as u64;
                if p >= 1.0 {
                    transfer.status = TransferStatus::Done;
                    transfer.transferred = transfer.size;
                }
                this.update_transfer(&transfer);
                if p >= 1.0 {
                    break;
                }
                tokio::time::sleep(ms(150)).await;
            }
        });
        if let Some(t) = self.st.lock().transfers.get_mut(&id) {
            t.task = Some(handle);
        }
    }

    fn cancel_file(&self, id: u32) {
        let cancelled = {
            let mut st = self.st.lock();
            st.transfers.get_mut(&id).and_then(|t| {
                if matches!(
                    t.state.status,
                    TransferStatus::Waiting | TransferStatus::Active
                ) {
                    if let Some(task) = t.task.take() {
                        task.abort();
                    }
                    t.state.status = TransferStatus::Cancelled;
                    Some(t.state.clone())
                } else {
                    None
                }
            })
        };
        if let Some(transfer) = cancelled {
            self.emit(SessionEvent::File { transfer });
        }
    }

    pub fn info(&self, saved_name: Option<String>) -> ViewerSessionInfo {
        ViewerSessionInfo {
            session_id: self.id.clone(),
            device_id: self.device_id.clone(),
            name: saved_name.unwrap_or_else(|| self.profile.name.clone()),
        }
    }
}

fn printable(code: &str) -> bool {
    code.starts_with("Key")
        || code.starts_with("Digit")
        || (code.starts_with("Numpad") && code.len() == 7)
        || matches!(
            code,
            "Space"
                | "Minus"
                | "Equal"
                | "BracketLeft"
                | "BracketRight"
                | "Backslash"
                | "Semicolon"
                | "Quote"
                | "Comma"
                | "Period"
                | "Slash"
                | "Backquote"
                | "IntlBackslash"
        )
}

struct StatsWindow {
    since: Instant,
    frames: u32,
    rtt: f64,
}

fn video_loop(shared: Arc<Shared>, stop: Arc<AtomicBool>, encoder_name: &'static str) {
    let mut scene: Option<Scene> = None;
    let mut encoder: Option<H264TestEncoder> = None;
    let mut last_native: Option<(Instant, I420)> = None;
    let mut stats = StatsWindow {
        since: Instant::now(),
        frames: 0,
        rtt: 14.0,
    };
    let mut rng = rand::thread_rng();

    while !stop.load(Ordering::Relaxed) {
        let tick = Instant::now();
        let (
            display,
            force_key,
            native,
            fps,
            quality,
            dots,
            typed,
            idle,
            cursor,
            connected_at,
            lan_after,
        ) = {
            let mut ctl = shared.ctl.lock();
            let force = std::mem::take(&mut ctl.force_key);
            (
                (ctl.display.width as usize, ctl.display.height as usize),
                force,
                ctl.native,
                ctl.fps.clamp(1, 60),
                ctl.quality,
                ctl.dots.clone(),
                ctl.typed,
                ctl.last_input.elapsed(),
                ctl.cursor,
                ctl.connected_at,
                ctl.lan_after,
            )
        };

        if scene.as_ref().map(|s| (s.width(), s.height())) != Some(display) {
            scene = Some(Scene::new(display.0, display.1));
            encoder = Some(H264TestEncoder::new(display.0, display.1));
            last_native = None;
        }
        let (Some(scene), Some(encoder)) = (scene.as_mut(), encoder.as_mut()) else {
            break;
        };

        if idle > Duration::from_secs(5) {
            let t = shared.started.elapsed().as_secs_f64();
            let target = (0.5 + 0.32 * (t * 0.31).sin(), 0.5 + 0.26 * (t * 0.47).sin());
            let next = (
                cursor.0 + (target.0 - cursor.0) * 0.04,
                cursor.1 + (target.1 - cursor.1) * 0.04,
            );
            shared.ctl.lock().cursor = next;
            shared.emit(SessionEvent::CursorPos {
                x: next.0,
                y: next.1,
                visible: true,
            });
        }

        let clock = {
            use chrono::Timelike;
            let now = chrono::Local::now();
            (now.hour(), now.minute(), now.second())
        };
        let t = connected_at.elapsed().as_secs_f64();
        let frame = scene.render(&SceneInput {
            t,
            clock,
            dots: &dots,
            typed,
        });
        let ts_us = shared.started.elapsed().as_micros() as u64;

        if native {
            let due = last_native
                .as_ref()
                .map(|(at, _)| at.elapsed() >= ms(66))
                .unwrap_or(true);
            let changed = last_native
                .as_ref()
                .map(|(_, prev)| prev != frame)
                .unwrap_or(true);
            if due && (changed || force_key) {
                let seq = shared.seq.fetch_add(1, Ordering::Relaxed);
                shared.video(video::i420_packet(seq, ts_us, frame));
                stats.frames += 1;
                match &mut last_native {
                    Some((at, prev)) => {
                        *at = Instant::now();
                        prev.y.copy_from_slice(&frame.y);
                        prev.u.copy_from_slice(&frame.u);
                        prev.v.copy_from_slice(&frame.v);
                    }
                    None => last_native = Some((Instant::now(), frame.clone())),
                }
            }
        } else if let Some(out) = encoder.encode(frame, force_key) {
            let seq = shared.seq.fetch_add(1, Ordering::Relaxed);
            shared.video(video::h264_packet(seq, out.key, ts_us, &out.data));
            stats.frames += 1;
        }

        if stats.since.elapsed() >= Duration::from_secs(1) {
            let elapsed = stats.since.elapsed().as_secs_f64();
            stats.rtt = (stats.rtt + rng.gen_range(-3.0..3.0)).clamp(8.0, 30.0);
            let base: f64 = match quality {
                Quality::Speed => 2200.0,
                Quality::Balanced => 5200.0,
                Quality::Quality => 11500.0,
            };
            let path = match lan_after {
                Some(at) if Instant::now() >= at => PathKind::Lan,
                _ => PathKind::Relay,
            };
            let fps_measured = (stats.frames as f64 / elapsed).min(fps as f64);
            shared.emit(SessionEvent::Stats {
                fps: (fps_measured * 10.0).round() / 10.0,
                kbps: (base * rng.gen_range(0.85..1.15)).round(),
                rtt_ms: stats.rtt.round(),
                path,
                encoder: encoder_name.to_string(),
            });
            stats.since = Instant::now();
            stats.frames = 0;
        }

        let interval = Duration::from_secs_f64(1.0 / fps as f64);
        if let Some(rest) = interval.checked_sub(tick.elapsed()) {
            std::thread::sleep(rest);
        }
    }
}
