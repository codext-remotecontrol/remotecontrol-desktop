//! `rc-cli connect`: a viewer that receives video, prints statistics and optionally clicks, types, moves files and
//! syncs the clipboard once the picture arrives.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use rc_engine::*;
use serde::Serialize;
use tokio::sync::{mpsc, watch};

use crate::script::{self, Click};

pub struct ConnectArgs {
    pub id: String,
    pub password: Option<String>,
    pub code: Option<String>,
    pub relay: String,
    pub frames: u64,
    pub synthetic: bool,
    pub no_direct: bool,
    pub reconnect: bool,
    pub native: bool,
    pub timeout: u64,
    pub data: Option<PathBuf>,
    pub quality: Quality,
    pub fps: u32,
    pub wait_online: u64,
    pub secure_attention: bool,
    pub clicks: Vec<Click>,
    pub type_text: Option<String>,
    pub send_files: Vec<PathBuf>,
    pub fetch_files: Vec<String>,
    pub save_dir: Option<PathBuf>,
    pub clipboard: Option<String>,
    pub expect_clipboard: Option<String>,
    pub screenshot: Option<PathBuf>,
    pub json: bool,
}

#[derive(Serialize, Default)]
struct Summary {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    id: String,
    connected: bool,
    host: Option<HostSummary>,
    frames: u64,
    fps: f64,
    kbps: u32,
    rtt_ms: f32,
    path: &'static str,
    encoder: String,
    video: Option<[u32; 2]>,
    decoded: Option<[u32; 2]>,
    first_frame_ms: Option<f64>,
    clicks: usize,
    typed: Option<String>,
    files: Vec<FileSummary>,
    clipboard_sent: Option<String>,
    clipboard_received: Option<String>,
    screenshot: Option<String>,
}

#[derive(Serialize)]
struct HostSummary {
    name: String,
    os: Os,
    displays: Vec<[u32; 2]>,
}

#[derive(Serialize)]
struct FileSummary {
    name: String,
    direction: TransferDirection,
    status: TransferStatus,
    size: u64,
    path: Option<String>,
    sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

const LIST_HOME: u32 = 1;

/// Polls the relay's presence endpoint until `id` is online (30 requests per minute are allowed per IP).
async fn wait_online(relay: &str, id: &str, max: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + max;
    let ids = [id.to_string()];
    let mut said = false;
    loop {
        match rc_engine::relay::presence(relay, &ids).await {
            Ok(p) if p.get(id).is_some_and(|p| p.online) => return true,
            Ok(_) if !said => {
                eprintln!("waiting for {} to come online", rc_proto::id::format_id(id));
                said = true;
            }
            Ok(_) => {}
            Err(e) => tracing::debug!("presence: {e}"),
        }
        let now = tokio::time::Instant::now();
        if now >= deadline {
            return false;
        }
        tokio::time::sleep((deadline - now).min(Duration::from_secs(5))).await;
    }
}

/// Clipboard, then Ctrl+Alt+Del, clicks and typing, with pauses a person would make.
async fn run_script(
    session: ViewerSession,
    clipboard: Arc<dyn ClipboardAccess>,
    text: Option<String>,
    mut clip_sent: watch::Receiver<bool>,
    secure_attention: bool,
    clicks: Vec<Click>,
    typing: Vec<Vec<InputEvent>>,
) -> Result<(), String> {
    let pause = |ms| tokio::time::sleep(Duration::from_millis(ms));
    pause(1000).await;
    if let Some(text) = text {
        let mut sent = false;
        for attempt in 0..3 {
            if attempt > 0 {
                // Same text again would not count as a change: clear it first.
                let _ = clipboard.set_text("");
                pause(1200).await;
            }
            clipboard.set_text(&text)?;
            sent = tokio::time::timeout(Duration::from_secs(5), clip_sent.wait_for(|s| *s))
                .await
                .is_ok_and(|r| r.is_ok());
            if sent {
                break;
            }
        }
        if !sent {
            return Err("the clipboard was not sent".into());
        }
    }
    if secure_attention {
        session.input(vec![InputEvent::SecureAttention]);
        pause(2500).await;
    }
    for c in clicks {
        session.input(vec![InputEvent::Move { x: c.x, y: c.y }]);
        pause(200).await;
        for down in [true, false] {
            session.input(vec![InputEvent::Button {
                button: c.button,
                down,
            }]);
            pause(80).await;
        }
        pause(400).await;
    }
    for batch in typing {
        session.input(batch);
        pause(40).await;
    }
    pause(800).await;
    Ok(())
}

fn path_name(p: PathKind) -> &'static str {
    match p {
        PathKind::Relay => "relay",
        PathKind::Lan => "lan",
        PathKind::Tailscale => "tailscale",
        PathKind::Direct => "direct",
    }
}

pub async fn connect(a: ConnectArgs) -> ExitCode {
    let Some(id) = rc_proto::id::normalize_id(&a.id) else {
        eprintln!("not a valid id: {}", a.id);
        return ExitCode::from(1);
    };
    let mut sum = Summary {
        id: id.clone(),
        path: "relay",
        ..Summary::default()
    };
    if a.wait_online > 0 && !wait_online(&a.relay, &id, Duration::from_secs(a.wait_online)).await {
        let msg = format!(
            "{} did not come online within {} s",
            rc_proto::id::format_id(&id),
            a.wait_online
        );
        eprintln!("{msg}");
        if a.json {
            sum.error = Some(msg);
            println!("{}", serde_json::to_string(&sum).unwrap_or_default());
        }
        return ExitCode::from(2);
    }
    let platform = crate::platform(a.synthetic);
    let clipboard = platform.clipboard.clone();
    let clip_on = a.clipboard.is_some() || a.expect_clipboard.is_some();
    let mut o = ViewerOptions::new(&a.relay, &id);
    o.password = a.password.clone();
    o.name = format!("rc-cli on {}", rc_media::device_name());
    o.direct = !a.no_direct;
    o.decode_mode = if a.native || a.screenshot.is_some() {
        DecodeMode::Native
    } else {
        DecodeMode::Webcodecs
    };
    o.clipboard_sync = !a.synthetic || clip_on;
    o.quality = a.quality;
    o.max_fps = a.fps;
    o.reconnect = a.reconnect;
    o.downloads_dir = a.save_dir.clone();
    if let Some(dir) = &a.data {
        o.known_hosts = KnownHosts::load(dir);
        match Identity::load_or_create(dir) {
            Ok(i) => o.identity = Some(i),
            Err(e) => eprintln!("cannot use {}: {e}", dir.display()),
        }
    }
    let session = ViewerSession::connect(o, platform);
    let (etx, mut events) = mpsc::unbounded_channel();
    let frames = Arc::new(AtomicU64::new(0));
    let bytes = Arc::new(AtomicU64::new(0));
    let first = Arc::new(OnceLock::<Instant>::new());
    let decoded = Arc::new(parking_lot::Mutex::new(None::<(u32, u32)>));
    let last_picture = Arc::new(parking_lot::Mutex::new(None::<Vec<u8>>));
    let keep_picture = a.screenshot.is_some();
    let (ftx, mut frame_rx) = mpsc::unbounded_channel::<()>();
    {
        let frames = frames.clone();
        let bytes = bytes.clone();
        let first = first.clone();
        let decoded = decoded.clone();
        let last_picture = last_picture.clone();
        // The session runs from `connect` on (a refusal can close it within a millisecond); what happened until
        // `attach` is only in its snapshot, which goes first, ahead of every later event.
        let order = Arc::new(parking_lot::Mutex::new(()));
        let gate = order.clone();
        let snapshot_first = order.lock();
        let tx = etx.clone();
        let snap = session.attach(
            Arc::new(move |e| {
                let _queued_after_snapshot = gate.lock();
                drop(tx.send(e))
            }),
            Arc::new(move |buf: Vec<u8>| {
                let Some(h) = video::parse_header(&buf) else {
                    return;
                };
                if h.audio {
                    return;
                }
                let _ = first.set(Instant::now());
                if let Some(size) = h.size {
                    *decoded.lock() = Some(size);
                }
                frames.fetch_add(1, Ordering::Relaxed);
                bytes.fetch_add(buf.len() as u64, Ordering::Relaxed);
                if keep_picture && h.i420 {
                    *last_picture.lock() = Some(buf);
                }
                let _ = ftx.send(());
            }),
        );
        if let Some(h) = snap.host {
            let _ = etx.send(SessionEvent::Host(h));
        }
        let _ = etx.send(SessionEvent::Status {
            status: snap.status,
            sas: snap.sas,
            reason: snap.reason,
            code: snap.code,
        });
        drop(snapshot_first);
    }

    let typing = a
        .type_text
        .as_deref()
        .map(script::typing)
        .unwrap_or_default();
    let has_script =
        a.clipboard.is_some() || a.secure_attention || !a.clicks.is_empty() || !typing.is_empty();
    let want_files = a.send_files.len() + a.fetch_files.len();
    let (clip_sent_tx, clip_sent_rx) = watch::channel(false);
    let (script_tx, mut script_rx) = mpsc::unbounded_channel::<Result<(), String>>();
    let mut script_done = !has_script;
    let mut started = false;
    let mut transfers: BTreeMap<u32, FileTransfer> = BTreeMap::new();
    let mut sent_paths: BTreeMap<String, PathBuf> = BTreeMap::new();
    let mut errors: Vec<String> = Vec::new();
    let mut host_os = None;

    let mut otp = a.code.clone();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(a.timeout);
    let mut stats: Option<(f32, u32, f32, PathKind, String)> = None;
    let mut done_at: Option<Instant> = None;
    let mut connected_at: Option<Instant> = None;
    let mut tick = tokio::time::interval(Duration::from_millis(200));
    let code = loop {
        let frames_done = done_at.is_some_and(|t| {
            stats.as_ref().is_some_and(|s| s.2 > 0.0) || t.elapsed() > Duration::from_secs(3)
        });
        let files_done = transfers.values().filter(|t| t.status.is_final()).count() >= want_files;
        let clip_done =
            a.expect_clipboard.is_none() || sum.clipboard_received == a.expect_clipboard;
        if frames_done && script_done && files_done && clip_done {
            break 0;
        }
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => {
                let mut waiting = Vec::new();
                if !frames_done { waiting.push(format!("frames ({} of {})", frames.load(Ordering::Relaxed), a.frames)); }
                if !script_done { waiting.push("input".to_string()); }
                if !files_done { waiting.push("files".to_string()); }
                if !clip_done { waiting.push("clipboard".to_string()); }
                errors.push(format!("timed out after {} s waiting for {}", a.timeout, waiting.join(", ")));
                break 3;
            }
            _ = tick.tick() => {}
            Some(()) = frame_rx.recv() => {
                if done_at.is_none() && frames.load(Ordering::Relaxed) >= a.frames {
                    done_at = Some(Instant::now());
                }
                if !started && connected_at.is_some() {
                    started = true;
                    if has_script {
                        let s = session.clone();
                        let tx = script_tx.clone();
                        let fut = run_script(s, clipboard.clone(), a.clipboard.clone(), clip_sent_rx.clone(),
                            a.secure_attention, a.clicks.clone(), typing.clone());
                        tokio::spawn(async move { let _ = tx.send(fut.await); });
                    }
                    if !a.send_files.is_empty() {
                        for p in &a.send_files {
                            if let Some(n) = p.file_name() {
                                sent_paths.insert(n.to_string_lossy().into_owned(), p.clone());
                            }
                        }
                        session.command(SessionCommand::SendFiles {
                            paths: a.send_files.iter().map(|p| p.to_string_lossy().into_owned()).collect(),
                            dest_dir: None,
                        });
                    }
                    let (abs, rel): (Vec<&String>, Vec<&String>) =
                        a.fetch_files.iter().partition(|p| script::is_absolute_remote(p));
                    for p in abs {
                        session.command(SessionCommand::FetchFile { path: p.clone(), save_dir: None });
                    }
                    if !rel.is_empty() {
                        session.command(SessionCommand::ListDir { req: LIST_HOME, path: String::new() });
                    }
                }
            }
            Some(r) = script_rx.recv() => {
                script_done = true;
                if let Some(t) = &a.type_text { sum.typed = Some(t.clone()); }
                sum.clicks = a.clicks.len();
                if let Err(e) = r {
                    errors.push(e);
                    break 4;
                }
                sum.clipboard_sent = a.clipboard.clone();
            }
            e = events.recv() => match e {
                Some(SessionEvent::Status { status, sas, reason, code }) => {
                    match status {
                        SessionStatus::AwaitingApproval => eprintln!("waiting for approval, code {}", sas.unwrap_or_default()),
                        SessionStatus::Closed => {
                            errors.push(format!("closed: {} ({})", code.map(|c| format!("{c:?}")).unwrap_or_default(), reason.unwrap_or_default()));
                            break 2;
                        }
                        s => {
                            if s == SessionStatus::AwaitingCode && let Some(code) = otp.take() {
                                session.command(SessionCommand::SecondFactor { code, trust: false });
                            }
                            if s == SessionStatus::Connected {
                                connected_at.get_or_insert_with(Instant::now);
                                sum.connected = true;
                            }
                            eprintln!("status: {s:?}")
                        }
                    }
                }
                Some(SessionEvent::Host(h)) => {
                    eprintln!("host: {} ({:?}), {} display(s), fingerprint {}", h.name, h.os, h.displays.len(), h.fingerprint);
                    host_os = Some(h.os);
                    sum.host = Some(HostSummary {
                        name: h.name.clone(),
                        os: h.os,
                        displays: h.displays.iter().map(|d| [d.width, d.height]).collect(),
                    });
                }
                Some(SessionEvent::Stats { fps, kbps, rtt_ms, path, encoder }) => stats = Some((fps, kbps, rtt_ms, path, encoder)),
                Some(SessionEvent::VideoConfig(c)) => sum.video = Some([c.width, c.height]),
                Some(SessionEvent::Clipboard { direction, kind }) => {
                    if direction == ClipboardDirection::Sent {
                        let _ = clip_sent_tx.send(true);
                    } else if kind == ClipboardKind::Text {
                        let text = clipboard.get_text();
                        eprintln!("clipboard received: {}", text.as_deref().unwrap_or_default());
                        sum.clipboard_received = text;
                    }
                }
                Some(SessionEvent::DirListing { req: LIST_HOME, path, error, .. }) => match error {
                    Some(e) => {
                        errors.push(format!("cannot list the host's home folder: {e}"));
                        break 4;
                    }
                    None => {
                        let os = host_os.unwrap_or(Os::Other);
                        for rel in a.fetch_files.iter().filter(|p| !script::is_absolute_remote(p)) {
                            let p = script::remote_path(&path, rel, os);
                            session.command(SessionCommand::FetchFile { path: p, save_dir: None });
                        }
                    }
                },
                Some(SessionEvent::File { transfer }) => {
                    if transfer.status.is_final() {
                        eprintln!("file {} ({:?}): {:?}{}", transfer.name, transfer.direction, transfer.status,
                            transfer.error.as_deref().map(|e| format!(" ({e})")).unwrap_or_default());
                        if transfer.status != TransferStatus::Done {
                            errors.push(format!("file {}: {:?} {}", transfer.name, transfer.status, transfer.error.clone().unwrap_or_default()));
                        }
                    }
                    transfers.insert(transfer.id, transfer);
                }
                Some(_) => {}
                None => break 2,
            }
        }
    };

    let n = frames.load(Ordering::Relaxed);
    let secs = first
        .get()
        .map(|t| t.elapsed())
        .unwrap_or_default()
        .as_secs_f64()
        .max(0.001);
    let (kbps, rtt, path, encoder) = match &stats {
        Some(s) => (s.1, s.2, s.3, s.4.clone()),
        None => (
            (bytes.load(Ordering::Relaxed) as f64 * 8.0 / 1000.0 / secs) as u32,
            0.0,
            PathKind::Relay,
            String::new(),
        ),
    };
    sum.frames = n;
    sum.fps = if n > 0 { n as f64 / secs } else { 0.0 };
    sum.kbps = kbps;
    sum.rtt_ms = rtt;
    sum.path = path_name(path);
    sum.encoder = encoder;
    sum.decoded = decoded.lock().map(|(w, h)| [w, h]);
    if let (Some(c), Some(f)) = (connected_at, first.get()) {
        sum.first_frame_ms = Some(f.saturating_duration_since(c).as_secs_f64() * 1000.0);
    }
    for t in transfers.values() {
        let local = match t.direction {
            TransferDirection::Upload => sent_paths.get(&t.name).cloned(),
            TransferDirection::Download => t.path.as_ref().map(PathBuf::from),
        };
        let sha256 = local
            .as_deref()
            .filter(|_| t.status == TransferStatus::Done)
            .and_then(|p| script::sha256_file(p).ok());
        sum.files.push(FileSummary {
            name: t.name.clone(),
            direction: t.direction,
            status: t.status,
            size: t.size,
            path: local.map(|p| p.to_string_lossy().into_owned()),
            sha256,
            error: t.error.clone(),
        });
    }
    let mut code = code;
    if let Some(path) = &a.screenshot {
        let picture = last_picture.lock().take();
        match picture.map(|p| script::save_png(&p, path)) {
            Some(Ok(_)) => sum.screenshot = Some(path.to_string_lossy().into_owned()),
            Some(Err(e)) => errors.push(format!("screenshot: {e}")),
            None => errors.push("screenshot: no picture was decoded".into()),
        }
    }
    if code == 0 && !errors.is_empty() {
        code = 4;
    }
    sum.ok = code == 0;
    if !errors.is_empty() {
        sum.error = Some(errors.join("; "));
    }
    if a.json {
        println!("{}", serde_json::to_string(&sum).unwrap_or_default());
    } else {
        if code == 0 {
            let size = |s: Option<[u32; 2]>| {
                s.map(|[w, h]| format!("{w}x{h}"))
                    .unwrap_or_else(|| "?".into())
            };
            let mut line = format!(
                "frames={n} fps={:.1} kbps={kbps} rtt_ms={rtt:.2} path={} encoder={} video={}",
                sum.fps,
                sum.path,
                sum.encoder,
                size(sum.video),
            );
            if a.native {
                line.push_str(&format!(" decoded={}", size(sum.decoded)));
            }
            if let Some(ms) = sum.first_frame_ms {
                line.push_str(&format!(" first_frame_ms={ms:.0}"));
            }
            println!("{line}");
        }
        for f in &sum.files {
            println!(
                "file {} {}: {:?} sha256={}",
                f.name,
                match f.direction {
                    TransferDirection::Upload => "sent",
                    TransferDirection::Download => "fetched",
                },
                f.status,
                f.sha256.as_deref().unwrap_or("-")
            );
        }
    }
    if let Some(e) = &sum.error {
        eprintln!("{e}");
    }
    session.disconnect();
    let _ = tokio::time::timeout(Duration::from_secs(3), session.wait_ended()).await;
    ExitCode::from(code)
}
