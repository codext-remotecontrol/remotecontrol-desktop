//! One authorized viewer on this computer: video pipeline, cursor, input, clipboard, files, chat, permissions.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use rc_media::DisplayInfo;
use rc_proto::cipher::SessionKeys;
use rc_proto::msg::{Codec, DirEntry, FileDest, Msg, Permissions, feature};
use tokio::sync::{mpsc, oneshot};

use crate::api::{ChatFrom, HostEvent, HostSession, Quality};
use crate::channel::{ChannelEvent, ChannelEvents, ChannelHandle, CloseCause, Outbox};
use crate::clipsync::ClipSync;
use crate::files::{self, Files};
use crate::fsaccess::FileAccess;
use crate::host::{HostInner, SessionEntry, chat_event};
use crate::pipeline::{Aimd, Pipeline, PipelineStats};
use crate::platform::Platform;

const MAX_CHAT: usize = 16 * 1024;
const MAX_DIR_ENTRIES: usize = 20_000;
const MAX_CURSOR: u16 = 256;

/// `Bye` reason when the app and the login screen host take turns; the viewer connects again by itself.
pub(crate) const HANDOVER: &str = "handover";

pub(crate) enum SessionCmd {
    Permissions(Permissions),
    Disconnect,
    /// This computer goes on with another host process (see [`HANDOVER`]).
    Handover,
    Chat(String),
    Stats(oneshot::Sender<PipelineStats>),
    KillDirect,
}

/// State the worker threads read.
struct Shared {
    stop: AtomicBool,
    display: Mutex<Option<DisplayInfo>>,
    /// Bounds concurrent folder listings per session.
    listings: Arc<tokio::sync::Semaphore>,
    /// What the files permission gives access to.
    access: FileAccess,
}

impl Shared {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn display(&self) -> Option<DisplayInfo> {
        self.display.lock().clone()
    }
}

enum InputCmd {
    Move(f32, f32),
    Button(rc_media::MouseButton, bool),
    Wheel(f32, f32),
    Key(String, bool),
    Text(String),
    ReleaseAll,
    SecureAttention,
}

/// How long a key waits for the viewer's clipboard, a large picture takes a moment to decode.
const PASTE_WAIT: Duration = Duration::from_secs(2);

/// Input injection on its own thread so slow OS calls never block the session.
struct InputWorker {
    tx: std::sync::mpsc::Sender<InputCmd>,
}

impl InputWorker {
    fn spawn(platform: &Platform, shared: Arc<Shared>, clip: Arc<ClipSync>) -> Self {
        let (tx, rx) = std::sync::mpsc::channel::<InputCmd>();
        let open = platform.open_injector.clone();
        let r = std::thread::Builder::new()
            .name("rc-input".into())
            .spawn(move || {
                let mut inj = match open() {
                    Ok(i) => i,
                    Err(e) => {
                        tracing::warn!("input injection unavailable: {e}");
                        for _ in rx {}
                        return;
                    }
                };
                let mut errors = 0u64;
                for cmd in rx {
                    let r = match cmd {
                        InputCmd::Move(x, y) => match shared.display() {
                            Some(d) => inj.mouse_move(&d, x, y),
                            None => Ok(()),
                        },
                        InputCmd::Button(b, down) => inj.mouse_button(b, down),
                        InputCmd::Wheel(dx, dy) => inj.wheel(dx, dy),
                        InputCmd::Key(code, down) => {
                            clip.wait_written(PASTE_WAIT);
                            inj.key(&code, down)
                        }
                        InputCmd::Text(t) => inj.text(&t),
                        InputCmd::ReleaseAll => inj.release_all(),
                        InputCmd::SecureAttention => inj.secure_attention(),
                    };
                    if let Err(e) = r {
                        errors += 1;
                        if errors <= 5 || errors.is_power_of_two() {
                            tracing::warn!(errors, "input injection failed: {e}");
                        }
                    }
                }
                let _ = inj.release_all();
            });
        if let Err(e) = r {
            tracing::error!("input thread failed to start: {e}");
        }
        Self { tx }
    }

    fn send(&self, c: InputCmd) {
        let _ = self.tx.send(c);
    }
}

fn spawn_cursor(platform: &Platform, outbox: Outbox, shared: Arc<Shared>) {
    let open = platform.open_cursor_tracker.clone();
    let r = std::thread::Builder::new()
        .name("rc-cursor".into())
        .spawn(move || {
            let mut tracker = match open() {
                Ok(t) => t,
                Err(e) => {
                    tracing::warn!("cursor tracking unavailable: {e}");
                    return;
                }
            };
            let mut last_pos: Option<(f32, f32, bool)> = None;
            let mut last_shape: Option<u64> = None;
            let mut sent_shapes: HashSet<u64> = HashSet::new();
            let mut errors = 0u32;
            while !shared.stopped() && !outbox.is_closed() {
                std::thread::sleep(Duration::from_millis(16));
                let Some(d) = shared.display() else { continue };
                let st = match tracker.poll() {
                    Ok(s) => s,
                    Err(e) => {
                        errors += 1;
                        if errors == 1 {
                            tracing::warn!("cursor poll failed: {e}");
                        }
                        std::thread::sleep(Duration::from_millis(500));
                        continue;
                    }
                };
                let x = (st.x as i64 - d.x as i64) as f32 / d.width.max(1) as f32;
                let y = (st.y as i64 - d.y as i64) as f32 / d.height.max(1) as f32;
                let inside = (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y);
                let pos = (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0), st.visible && inside);
                if last_pos != Some(pos)
                    && outbox.try_send(Msg::CursorPos {
                        x: pos.0,
                        y: pos.1,
                        visible: pos.2,
                    })
                {
                    last_pos = Some(pos);
                }
                if !st.visible || last_shape == Some(st.shape_id) {
                    continue;
                }
                if sent_shapes.contains(&st.shape_id) {
                    if outbox.try_send(Msg::CursorRef { id: st.shape_id }) {
                        last_shape = Some(st.shape_id);
                    }
                    continue;
                }
                match tracker.image(st.shape_id) {
                    Ok(Some(img))
                        if img.width <= MAX_CURSOR
                            && img.height <= MAX_CURSOR
                            && img.rgba.len() == img.width as usize * img.height as usize * 4 =>
                    {
                        let id = img.id;
                        let msg = Msg::CursorShape {
                            id,
                            width: img.width,
                            height: img.height,
                            hot_x: img.hot_x.min(img.width.saturating_sub(1)),
                            hot_y: img.hot_y.min(img.height.saturating_sub(1)),
                            rgba: img.rgba,
                        };
                        if !outbox.send_blocking(msg) {
                            return;
                        }
                        sent_shapes.insert(id);
                        last_shape = Some(id);
                    }
                    Ok(_) => last_shape = Some(st.shape_id),
                    Err(e) => {
                        tracing::debug!("cursor image failed: {e}");
                        last_shape = Some(st.shape_id);
                    }
                }
            }
        });
    if let Err(e) = r {
        tracing::error!("cursor thread failed to start: {e}");
    }
}

fn sync_audio(
    audio: &mut Option<crate::audio::AudioStream>,
    want: bool,
    platform: &Platform,
    outbox: &Outbox,
    epoch: Instant,
) {
    if want && audio.is_none() {
        *audio = Some(crate::audio::start(platform, outbox.clone(), epoch));
    } else if !want {
        *audio = None;
    }
}

fn finite01(v: f32) -> Option<f32> {
    v.is_finite().then(|| v.clamp(0.0, 1.0))
}

fn hostname() -> String {
    gethostname::gethostname().to_string_lossy().into_owned()
}

/// Runs the session until either side ends it.
pub(crate) async fn run(
    inner: Arc<HostInner>,
    mut info: HostSession,
    mode: rc_proto::AuthMode,
    keys: SessionKeys,
    channel: ChannelHandle,
    mut events: ChannelEvents,
) {
    let sid = info.session_id.clone();
    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel();
    inner.sessions.lock().insert(
        sid.clone(),
        SessionEntry {
            info: info.clone(),
            cmd: cmd_tx.clone(),
        },
    );
    // Paused while this viewer was signing in.
    if inner.is_paused() {
        let _ = cmd_tx.send(SessionCmd::Handover);
    }
    drop(cmd_tx);
    let outbox = channel.outbox.clone();
    let cfg = inner.cfg.lock().clone();
    let platform = inner.platform.clone();
    let started = Instant::now();

    outbox
        .send(Msg::AuthOk {
            mode,
            permissions: info.permissions,
        })
        .await;
    let displays = (platform.displays)().unwrap_or_else(|e| {
        tracing::warn!("listing displays failed: {e}");
        Vec::new()
    });
    let active = displays
        .iter()
        .find(|d| d.primary)
        .or(displays.first())
        .cloned();
    let active_id = active.as_ref().map(|d| d.id).unwrap_or(0);
    outbox
        .send(Msg::HostInfo {
            hostname: hostname(),
            displays: displays.clone(),
            active_display: active_id,
            codecs: vec![Codec::H264],
            audio: false,
        })
        .await;
    outbox
        .send(Msg::Features {
            list: host_features(&cfg),
        })
        .await;
    send_wake_info(&platform, &outbox);
    tracing::info!(session = %sid, viewer = %info.viewer_name, auth = ?info.auth_mode, host_info_ms = started.elapsed().as_millis() as u64, "host session started");
    inner.emit(HostEvent::SessionStarted(info.clone()));
    inner.emit(HostEvent::StateChanged);

    let shared = Arc::new(Shared {
        stop: AtomicBool::new(false),
        display: Mutex::new(active),
        listings: Arc::new(tokio::sync::Semaphore::new(2)),
        access: FileAccess::new(cfg.downloads_dir.as_deref()),
    });
    let pipeline = Pipeline::new(active_id, Quality::Balanced, channel.stats.clone());
    let (fatal_tx, mut fatal_rx) = mpsc::unbounded_channel::<String>();
    let epoch = Instant::now();
    pipeline.spawn(platform.clone(), outbox.clone(), epoch, move |e| {
        let _ = fatal_tx.send(e);
    });
    // Audio runs while the viewer wants it and may have it.
    let mut audio_wanted = false;
    let mut audio: Option<crate::audio::AudioStream> = None;
    spawn_cursor(&platform, outbox.clone(), shared.clone());
    let clip = ClipSync::new(platform.clipboard.clone(), info.permissions.clipboard);
    clip.spawn(outbox.clone(), |_| {}, |_| {});
    let input = InputWorker::spawn(&platform, shared.clone(), clip.clone());
    let mut files = {
        let inner = inner.clone();
        let sid = sid.clone();
        Files::new(
            outbox.clone(),
            Arc::new(move |transfer| {
                inner.emit(HostEvent::File {
                    session_id: sid.clone(),
                    transfer,
                })
            }),
        )
    };
    let downloads = cfg.downloads_dir.clone();

    let (route_tx, mut route_rx) = mpsc::unbounded_channel();
    let mut registered = None;
    if cfg.direct.enabled
        && let Some(listener) = inner.direct_listener()
    {
        listener.register(keys.direct_tag, route_tx);
        let direct = cfg.direct.clone();
        let listener2 = listener.clone();
        let outbox2 = outbox.clone();
        tokio::spawn(async move {
            let mut ips = if direct.gather_interfaces {
                tokio::task::spawn_blocking(crate::direct::local_ips)
                    .await
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            for ip in &direct.extra_addrs {
                if !ips.contains(ip) {
                    ips.push(*ip);
                }
            }
            tokio::time::sleep(direct.offer_delay).await;
            let addrs = listener2.listen_on(&ips);
            if !addrs.is_empty() {
                outbox2.send(Msg::Candidates { addrs }).await;
            }
        });
        registered = Some(listener);
    }

    let mut aimd = Aimd::new();
    let mut tick = tokio::time::interval(Duration::from_millis(500));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut close_with: Option<String> = None;
    let reason: String = loop {
        tokio::select! {
            ev = events.recv() => match ev {
                None => break "closed".into(),
                Some(ChannelEvent::Closed(cause)) => break match cause {
                    CloseCause::Local => "closed".into(),
                    CloseCause::PeerLeft => "peer-left".into(),
                    CloseCause::Network(_) => "network".into(),
                    CloseCause::Timeout => "timeout".into(),
                },
                Some(ChannelEvent::Path { send, fallback, .. }) => {
                    if info.path != send {
                        info.path = send;
                        inner.update_session(&info);
                    }
                    if fallback {
                        // Control messages (input, chat) are resent by the channel; video and files recover here.
                        pipeline.reset_window();
                        files.on_path_failure();
                    }
                }
                Some(ChannelEvent::Msg(Msg::SetAudio { enabled })) => {
                    audio_wanted = enabled;
                    sync_audio(&mut audio, audio_wanted && info.permissions.audio, &platform, &outbox, epoch);
                }
                Some(ChannelEvent::Msg(m)) => {
                    if let Some(r) = handle_msg(m, &info, &platform, &shared, &pipeline, &mut aimd, &input, &clip,
                        &mut files, &outbox, &inner, downloads.as_deref()).await {
                        break r;
                    }
                }
            },
            cmd = cmd_rx.recv() => match cmd {
                None | Some(SessionCmd::Disconnect) => {
                    close_with = Some("closed-by-host".into());
                    break "closed-by-host".into();
                }
                Some(SessionCmd::Handover) => {
                    close_with = Some(HANDOVER.into());
                    break HANDOVER.into();
                }
                Some(SessionCmd::Permissions(p)) => {
                    let old = info.permissions;
                    if p != old {
                        info.permissions = p;
                        outbox.send(Msg::PermissionsChanged(p)).await;
                        if old.control && !p.control {
                            input.send(InputCmd::ReleaseAll);
                        }
                        if old.files && !p.files {
                            files.cancel_all();
                        }
                        clip.set_enabled(p.clipboard);
                        sync_audio(&mut audio, audio_wanted && p.audio, &platform, &outbox, epoch);
                        inner.update_session(&info);
                    }
                }
                Some(SessionCmd::Chat(text)) => {
                    let text: String = text.chars().take(MAX_CHAT).collect();
                    outbox.send(Msg::Chat { text: text.clone() }).await;
                    inner.emit(chat_event(&sid, ChatFrom::Me, text));
                }
                Some(SessionCmd::Stats(tx)) => {
                    let _ = tx.send(pipeline.stats());
                }
                Some(SessionCmd::KillDirect) => channel.kill_direct(),
            },
            Some(message) = fatal_rx.recv() => {
                // The screen can't be shared (no permission, unsupported session): tell both sides why.
                tracing::warn!(session = %sid, "ending the session: {message}");
                inner.emit(HostEvent::SessionError { session_id: sid.clone(), message: message.clone() });
                close_with = Some(format!("error: {message}"));
                break "error".into();
            }
            Some((stream, kind)) = route_rx.recv() => {
                drop(channel.add_direct(stream, kind));
            }
            _ = tick.tick() => {
                let (sent, blocked) = pipeline.take_interval();
                let rate = aimd.tick(pipeline.bitrate(), pipeline.max_bitrate(), sent, blocked);
                pipeline.set_bitrate(rate);
                let st = pipeline.stats();
                tracing::debug!(rate, fps = st.fps, paced = st.paced, frames = st.window_frames, bytes = st.window_bytes,
                    blocked_ms = blocked.as_millis() as u64, sent, "video flow");
            }
        }
    };

    pipeline.stop();
    drop(audio);
    shared.stop.store(true, Ordering::Relaxed);
    clip.stop();
    input.send(InputCmd::ReleaseAll);
    drop(input);
    if let Some(l) = registered {
        l.unregister(&keys.direct_tag);
    }
    files.cancel_all();
    drop(files);
    channel.close(close_with).await;
    let last = {
        let mut sessions = inner.sessions.lock();
        sessions.remove(&sid);
        sessions.is_empty()
    };
    tracing::info!(session = %sid, %reason, "host session ended");
    if last && reason != HANDOVER && inner.cfg.lock().lock_on_session_end {
        let lock = platform.lock_screen.clone();
        match tokio::task::spawn_blocking(move || lock()).await {
            Ok(Ok(())) => tracing::info!("screen locked after the session"),
            Ok(Err(e)) => tracing::warn!("locking the screen after the session failed: {e}"),
            Err(e) => tracing::warn!("locking the screen after the session failed: {e}"),
        }
    }
    inner.emit(HostEvent::SessionEnded {
        session_id: sid,
        reason,
    });
    inner.emit(HostEvent::StateChanged);
}

/// Optional features this host offers ([`Msg::Features`]).
fn host_features(cfg: &crate::host::HostConfig) -> Vec<String> {
    let mut list = vec![
        feature::RESTART.to_string(),
        feature::WAKE_INFO.to_string(),
        match cfg.login_screen {
            true => feature::LOGIN_SCREEN.to_string(),
            false => feature::LOCK.to_string(),
        },
    ];
    if cfg.autostart {
        list.push(feature::AUTOSTART.to_string());
    }
    list
}

/// Tells the viewer this computer's MAC addresses (listed off the session task), so it can wake it later.
fn send_wake_info(platform: &Platform, outbox: &Outbox) {
    let macs = platform.wake_macs.clone();
    let outbox = outbox.clone();
    tokio::spawn(async move {
        match tokio::task::spawn_blocking(move || macs()).await {
            Ok(macs) => {
                outbox.send(Msg::WakeInfo { macs }).await;
            }
            Err(e) => tracing::warn!("listing network adapters failed: {e}"),
        }
    });
}

/// Runs a restart or lock off the session task and reports the outcome to the viewer. A restart is confirmed
/// before it starts, since the connection may not outlive it.
fn power_action(
    action: &'static str,
    run: Arc<dyn Fn() -> rc_media::Result<()> + Send + Sync>,
    outbox: Outbox,
) {
    tokio::spawn(async move {
        if action == "restart" {
            outbox
                .send(Msg::ActionResult {
                    action: action.into(),
                    error: None,
                })
                .await;
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        let result = tokio::task::spawn_blocking(move || run())
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r.map_err(|e| e.to_string()));
        match &result {
            Ok(()) => tracing::info!(action, "done for the viewer"),
            Err(e) => tracing::warn!(action, "failed: {e}"),
        }
        if action != "restart" || result.is_err() {
            outbox
                .send(Msg::ActionResult {
                    action: action.into(),
                    error: result.err(),
                })
                .await;
        }
    });
}

/// Handles one message from the viewer. Returns the end reason when the session should end.
#[allow(clippy::too_many_arguments)]
async fn handle_msg(
    m: Msg,
    info: &HostSession,
    platform: &Platform,
    shared: &Arc<Shared>,
    pipeline: &Arc<Pipeline>,
    aimd: &mut Aimd,
    input: &InputWorker,
    clip: &Arc<ClipSync>,
    files: &mut Files,
    outbox: &Outbox,
    inner: &Arc<HostInner>,
    downloads: Option<&Path>,
) -> Option<String> {
    let perms = info.permissions;
    match m {
        Msg::VideoAck { seq } => {
            if let Some((bytes, delay, clean)) = pipeline.ack(seq) {
                aimd.on_ack(bytes, delay, clean);
            }
        }
        Msg::RequestKeyframe => pipeline.request_key(),
        Msg::SelectDisplay { id } => {
            let displays = (platform.displays)().unwrap_or_default();
            match displays.into_iter().find(|d| d.id == id) {
                Some(d) => {
                    *shared.display.lock() = Some(d);
                    pipeline.select_display(id);
                }
                None => tracing::debug!(id, "viewer selected an unknown display"),
            }
        }
        Msg::SetQuality { quality, max_fps } => {
            pipeline.set_quality(quality.into(), max_fps as u32)
        }
        Msg::SetAudio { .. } => {}
        Msg::MouseMove { x, y } if perms.control => {
            if let (Some(x), Some(y)) = (finite01(x), finite01(y)) {
                input.send(InputCmd::Move(x, y));
            }
        }
        Msg::MouseButton { button, down } if perms.control => {
            input.send(InputCmd::Button(button, down))
        }
        Msg::Wheel { dx, dy } if perms.control => {
            if dx.is_finite() && dy.is_finite() {
                input.send(InputCmd::Wheel(
                    dx.clamp(-10_000.0, 10_000.0),
                    dy.clamp(-10_000.0, 10_000.0),
                ));
            }
        }
        Msg::Key { code, down } if perms.control => {
            if code.len() <= 64 {
                input.send(InputCmd::Key(code, down));
            }
        }
        Msg::Text { text } if perms.control => {
            if text.len() <= 4096 {
                input.send(InputCmd::Text(text));
            }
        }
        Msg::ReleaseAll => input.send(InputCmd::ReleaseAll),
        Msg::SecureAttention if perms.control => input.send(InputCmd::SecureAttention),
        Msg::Restart | Msg::LockScreen if !perms.control => {
            let action = if matches!(m, Msg::Restart) {
                "restart"
            } else {
                "lock"
            };
            outbox
                .send(Msg::ActionResult {
                    action: action.into(),
                    error: Some("permission denied".into()),
                })
                .await;
        }
        Msg::Restart => {
            tracing::info!(session = %info.session_id, "the viewer restarts this computer");
            power_action("restart", platform.restart.clone(), outbox.clone());
        }
        Msg::LockScreen => power_action("lock", platform.lock_screen.clone(), outbox.clone()),
        Msg::Features { list } => tracing::debug!(?list, "viewer features"),
        Msg::MouseMove { .. }
        | Msg::MouseButton { .. }
        | Msg::Wheel { .. }
        | Msg::Key { .. }
        | Msg::Text { .. }
        | Msg::SecureAttention => {}
        Msg::Clipboard(data) => {
            if perms.clipboard {
                clip.push_remote(data);
            }
        }
        Msg::Chat { text } => {
            let text: String = text.chars().take(MAX_CHAT).collect();
            inner.emit(chat_event(&info.session_id, ChatFrom::Peer, text));
        }
        Msg::Bye { reason } => {
            tracing::debug!(%reason, "viewer said bye");
            return Some("closed-by-viewer".into());
        }
        Msg::FileOffer {
            id,
            name,
            size,
            dest,
        } => {
            if !perms.files {
                outbox
                    .send(Msg::FileReject {
                        id,
                        reason: "permission denied".into(),
                    })
                    .await;
            } else if files.is_active(id) {
                outbox
                    .send(Msg::FileReject {
                        id,
                        reason: "duplicate transfer id".into(),
                    })
                    .await;
            } else {
                let dir = match dest {
                    FileDest::Dir(d) => shared.access.check(Path::new(&d)).and_then(|p| {
                        if p.is_dir() {
                            Ok(p)
                        } else {
                            Err("not a folder".to_string())
                        }
                    }),
                    FileDest::Downloads => Ok(downloads
                        .map(Path::to_path_buf)
                        .unwrap_or_else(files::downloads_dir)),
                };
                match dir {
                    Ok(dir) => files.receive(id, name, size, dir),
                    Err(reason) => {
                        outbox.send(Msg::FileReject { id, reason }).await;
                    }
                }
            }
        }
        Msg::FetchFile { id, path } => {
            if !perms.files {
                outbox
                    .send(Msg::FileReject {
                        id,
                        reason: "permission denied".into(),
                    })
                    .await;
            } else if files.is_active(id) {
                outbox
                    .send(Msg::FileReject {
                        id,
                        reason: "duplicate transfer id".into(),
                    })
                    .await;
            } else {
                match shared.access.check(Path::new(&path)) {
                    Ok(p) if p.is_file() => files.send_file(id, p, FileDest::Downloads, true),
                    Ok(_) => {
                        outbox
                            .send(Msg::FileReject {
                                id,
                                reason: "not a file".into(),
                            })
                            .await;
                    }
                    Err(reason) => {
                        outbox.send(Msg::FileReject { id, reason }).await;
                    }
                }
            }
        }
        Msg::ListDir { req, path } => {
            if !perms.files {
                outbox
                    .send(Msg::DirListing {
                        req,
                        path,
                        entries: Vec::new(),
                        error: Some("permission denied".into()),
                    })
                    .await;
            } else if let Ok(permit) = shared.listings.clone().try_acquire_owned() {
                let outbox = outbox.clone();
                let access = shared.access.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    let p = path.clone();
                    let r = tokio::task::spawn_blocking(move || list_dir(&access, &p))
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()));
                    let msg = match r {
                        Ok((path, entries)) => Msg::DirListing {
                            req,
                            path,
                            entries,
                            error: None,
                        },
                        Err(e) => Msg::DirListing {
                            req,
                            path,
                            entries: Vec::new(),
                            error: Some(e),
                        },
                    };
                    outbox.send(msg).await;
                });
            } else {
                outbox
                    .send(Msg::DirListing {
                        req,
                        path,
                        entries: Vec::new(),
                        error: Some("busy, try again".into()),
                    })
                    .await;
            }
        }
        Msg::FileAccept { .. }
        | Msg::FileReject { .. }
        | Msg::FileChunk { .. }
        | Msg::FileAck { .. }
        | Msg::FileEnd { .. }
        | Msg::FileCancel { .. }
            if !perms.files =>
        {
            tracing::debug!("file message without the files permission ignored");
        }
        m => {
            if !files.on_msg(&m) {
                tracing::debug!("ignoring {:?}", std::mem::discriminant(&m));
            }
        }
    }
    None
}

fn display_path(p: &Path) -> String {
    let s = p.to_string_lossy().into_owned();
    #[cfg(windows)]
    {
        if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            return format!(r"\\{rest}");
        }
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            return rest.to_string();
        }
    }
    s
}

/// Lists a shared folder ('' = home): folders first, then files, by name; hidden and blocked entries are left out.
pub(crate) fn list_dir(access: &FileAccess, path: &str) -> Result<(String, Vec<DirEntry>), String> {
    let p = if path.trim().is_empty() {
        access
            .home()
            .map(Path::to_path_buf)
            .ok_or_else(|| "no home folder".to_string())?
    } else {
        PathBuf::from(path)
    };
    let p = access.check(&p)?;
    let rd = std::fs::read_dir(&p).map_err(|e| e.to_string())?;
    let mut entries = Vec::new();
    for entry in rd.flatten().take(MAX_DIR_ENTRIES) {
        if !access.visible(&p, &entry.file_name().to_string_lossy()) {
            continue;
        }
        let meta = std::fs::metadata(entry.path()).or_else(|_| entry.metadata());
        let Ok(meta) = meta else { continue };
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        entries.push(DirEntry {
            name: entry.file_name().to_string_lossy().into_owned(),
            is_dir: meta.is_dir(),
            size: if meta.is_dir() { 0 } else { meta.len() },
            modified,
        });
    }
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok((display_path(&p), entries))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listing() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("zeta")).unwrap();
        std::fs::write(dir.path().join("Alpha.txt"), b"12345").unwrap();
        std::fs::write(dir.path().join("beta.bin"), b"1").unwrap();
        std::fs::write(dir.path().join(".hidden"), b"1").unwrap();
        let access = FileAccess::new(Some(dir.path()));
        let (path, entries) = list_dir(&access, dir.path().to_str().unwrap()).unwrap();
        assert!(!path.is_empty());
        let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["zeta", "Alpha.txt", "beta.bin"]);
        assert!(entries[0].is_dir);
        assert_eq!(entries[1].size, 5);
        assert!(entries[1].modified > 0);
        assert!(list_dir(&access, dir.path().join("missing").to_str().unwrap()).is_err());
        assert!(list_dir(&access, "").is_ok());
        let outside = tempfile::tempdir().unwrap();
        assert!(list_dir(&access, outside.path().to_str().unwrap()).is_err());
    }
}
