//! `rc-cli`: headless RemoteControl host and viewer.
//!
//! ```text
//! rc-cli host [--synthetic] [--relay URL] [--password PW] [--data DIR]
//! rc-cli connect <id> [--password PW] [--relay URL] [--frames N] [--fps N] [--synthetic]
//! rc-cli relay-check [--relay URL]
//! ```

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand};
use rc_engine::*;
use tokio::sync::mpsc;

#[derive(Parser)]
#[command(
    name = "rc-cli",
    version,
    about = "Headless RemoteControl host and viewer"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Share this computer until Ctrl+C. Only sessions with a password are accepted.
    Host {
        /// Serve a test pattern (real H.264) instead of the real screen (no input is injected).
        #[arg(long)]
        synthetic: bool,
        #[arg(long, env = "RC_RELAY", default_value = rc_proto::DEFAULT_RELAY)]
        relay: String,
        /// Permanent password (in addition to the printed one-time password).
        #[arg(long)]
        password: Option<String>,
        /// Keep the device id and key in this folder (default: a new id every run).
        #[arg(long)]
        data: Option<PathBuf>,
        #[arg(long)]
        name: Option<String>,
        /// Relay only, no LAN / Tailscale links.
        #[arg(long)]
        no_direct: bool,
        /// Where received files go (default: Downloads).
        #[arg(long)]
        downloads: Option<PathBuf>,
    },
    /// Connect to a host, receive video frames and print statistics.
    Connect {
        /// The host's 9-digit id.
        id: String,
        #[arg(long)]
        password: Option<String>,
        #[arg(long, env = "RC_RELAY", default_value = rc_proto::DEFAULT_RELAY)]
        relay: String,
        /// Exit successfully after this many frames.
        #[arg(long, default_value_t = 100)]
        frames: u64,
        /// Do not touch the real clipboard.
        #[arg(long)]
        synthetic: bool,
        #[arg(long)]
        no_direct: bool,
        /// Decode video in Rust (I420) instead of passing H.264 through.
        #[arg(long)]
        native: bool,
        /// Give up after this many seconds.
        #[arg(long, default_value_t = 60)]
        timeout: u64,
        /// Remember host keys in this folder (trust on first use).
        #[arg(long)]
        data: Option<PathBuf>,
        #[arg(long, value_parser = ["speed", "balanced", "quality"], default_value = "balanced")]
        quality: String,
        /// Highest frame rate to ask for (0 = up to the host display's refresh rate).
        #[arg(long, default_value_t = 0)]
        fps: u32,
    },
    /// Check that a relay answers.
    RelayCheck {
        #[arg(long, env = "RC_RELAY", default_value = rc_proto::DEFAULT_RELAY)]
        relay: String,
    },
}

fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_env("RC_LOG")
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn,rc_engine=info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .try_init();
}

#[tokio::main]
async fn main() -> ExitCode {
    init_logging();
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Host {
            synthetic,
            relay,
            password,
            data,
            name,
            no_direct,
            downloads,
        } => host(synthetic, relay, password, data, name, no_direct, downloads).await,
        Cmd::Connect {
            id,
            password,
            relay,
            frames,
            synthetic,
            no_direct,
            native,
            timeout,
            data,
            quality,
            fps,
        } => {
            let quality = match quality.as_str() {
                "speed" => Quality::Speed,
                "quality" => Quality::Quality,
                _ => Quality::Balanced,
            };
            let opts = ConnectArgs {
                id,
                password,
                relay,
                frames,
                synthetic,
                no_direct,
                native,
                timeout,
                data,
                quality,
                fps,
            };
            connect(opts).await
        }
        Cmd::RelayCheck { relay } => relay_check(relay).await,
    }
}

/// `--synthetic`: a test pattern instead of the screen and no real input or clipboard, but real H.264 (hardware
/// encoder, else OpenH264) so any viewer can show the picture.
fn platform(synthetic: bool) -> Platform {
    if !synthetic {
        return Platform::system();
    }
    let system = Platform::system();
    let mut p = Platform::synthetic();
    p.open_encoder = system.open_encoder;
    p.open_decoder = system.open_decoder;
    p
}

async fn host(
    synthetic: bool,
    relay: String,
    password: Option<String>,
    data: Option<PathBuf>,
    name: Option<String>,
    no_direct: bool,
    downloads: Option<PathBuf>,
) -> ExitCode {
    let identity = match &data {
        Some(dir) => match Identity::load_or_create(dir) {
            Ok(i) => i,
            Err(e) => {
                eprintln!("cannot use {}: {e}", dir.display());
                return ExitCode::from(1);
            }
        },
        None => Identity::ephemeral(),
    };
    let platform = platform(synthetic);
    let device_name = name.unwrap_or_else(|| (platform.device_name)());
    let cfg = HostConfig {
        relay_url: relay.clone(),
        device_name,
        accept_mode: AcceptMode::PasswordOnly,
        one_time_password: true,
        permanent_password: password,
        direct: DirectConfig {
            enabled: !no_direct,
            ..DirectConfig::default()
        },
        downloads_dir: downloads,
        ..HostConfig::default()
    };
    let (tx, mut events) = mpsc::unbounded_channel();
    let service = HostService::start(identity, platform, cfg, Arc::new(move |e| drop(tx.send(e))));
    println!("ID: {}", rc_proto::id::format_id(&service.device_id()));
    println!(
        "One-time password: {}",
        service.one_time_password().unwrap_or_default()
    );
    println!("Relay: {relay}");
    let mut last_status = None;
    let mut last_otp = service.one_time_password();
    loop {
        tokio::select! {
            e = events.recv() => match e {
                Some(HostEvent::StateChanged) => {
                    let otp = service.one_time_password();
                    if otp != last_otp {
                        println!("One-time password: {}", otp.clone().unwrap_or_default());
                        last_otp = otp;
                    }
                    let s = service.relay_status();
                    if last_status != Some(s.status) {
                        last_status = Some(s.status);
                        match &s.error {
                            Some(err) => eprintln!("relay: {:?} ({err})", s.status),
                            None => eprintln!("relay: {:?}", s.status),
                        }
                    }
                }
                Some(HostEvent::IdChanged { id }) => println!("ID: {}", rc_proto::id::format_id(&id)),
                Some(HostEvent::SessionStarted(s)) => {
                    println!("session {} started: {} ({:?}, {:?})", s.session_id, s.viewer_name, s.viewer_os, s.auth_mode)
                }
                Some(HostEvent::SessionChanged(s)) => println!("session {} path {:?}", s.session_id, s.path),
                Some(HostEvent::SessionEnded { session_id, reason }) => println!("session {session_id} ended: {reason}"),
                Some(HostEvent::Chat { session_id, text, .. }) => println!("chat from {session_id}: {text}"),
                Some(HostEvent::SessionError { session_id, message }) => eprintln!("session {session_id}: {message}"),
                Some(HostEvent::File { transfer, .. }) if transfer.status.is_final() => {
                    println!("file {}: {:?} {}", transfer.name, transfer.status, transfer.path.unwrap_or_default())
                }
                Some(_) => {}
                None => break,
            },
            _ = tokio::signal::ctrl_c() => break,
        }
    }
    service.shutdown().await;
    ExitCode::SUCCESS
}

struct ConnectArgs {
    id: String,
    password: Option<String>,
    relay: String,
    frames: u64,
    synthetic: bool,
    no_direct: bool,
    native: bool,
    timeout: u64,
    data: Option<PathBuf>,
    quality: Quality,
    fps: u32,
}

async fn connect(a: ConnectArgs) -> ExitCode {
    let Some(id) = rc_proto::id::normalize_id(&a.id) else {
        eprintln!("not a valid id: {}", a.id);
        return ExitCode::from(1);
    };
    let mut o = ViewerOptions::new(&a.relay, &id);
    o.password = a.password;
    o.name = format!("rc-cli on {}", (platform(true).device_name)());
    o.direct = !a.no_direct;
    o.decode_mode = if a.native {
        DecodeMode::Native
    } else {
        DecodeMode::Webcodecs
    };
    o.clipboard_sync = !a.synthetic;
    o.quality = a.quality;
    o.max_fps = a.fps;
    o.reconnect = false;
    if let Some(dir) = &a.data {
        o.known_hosts = KnownHosts::load(dir);
        match Identity::load_or_create(dir) {
            Ok(i) => o.identity = Some(i),
            Err(e) => eprintln!("cannot use {}: {e}", dir.display()),
        }
    }
    let session = ViewerSession::connect(o, platform(a.synthetic));
    let (etx, mut events) = mpsc::unbounded_channel();
    let frames = Arc::new(AtomicU64::new(0));
    let bytes = Arc::new(AtomicU64::new(0));
    let first = Arc::new(OnceLock::<Instant>::new());
    let decoded = Arc::new(parking_lot::Mutex::new(None::<(u32, u32)>));
    let (ftx, mut frame_rx) = mpsc::unbounded_channel::<()>();
    {
        let frames = frames.clone();
        let bytes = bytes.clone();
        let first = first.clone();
        let decoded = decoded.clone();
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
                let _ = first.set(Instant::now());
                if let Some(size) = video::parse_header(&buf).and_then(|h| h.size) {
                    *decoded.lock() = Some(size);
                }
                frames.fetch_add(1, Ordering::Relaxed);
                bytes.fetch_add(buf.len() as u64, Ordering::Relaxed);
                let _ = ftx.send(());
            }),
        );
        let _ = etx.send(SessionEvent::Status {
            status: snap.status,
            sas: snap.sas,
            reason: snap.reason,
            code: snap.code,
        });
        drop(snapshot_first);
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(a.timeout);
    let mut stats: Option<(f32, u32, f32, PathKind, String)> = None;
    let mut done_at: Option<Instant> = None;
    let mut video_size = None;
    let mut connected_at: Option<Instant> = None;
    let code = loop {
        if let Some(t) = done_at {
            let have_rtt = stats.as_ref().is_some_and(|s| s.2 > 0.0);
            if have_rtt || t.elapsed() > Duration::from_secs(3) {
                break 0;
            }
        }
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => {
                eprintln!("timed out after {} s ({} frames)", a.timeout, frames.load(Ordering::Relaxed));
                break 3;
            }
            Some(()) = frame_rx.recv() => {
                if done_at.is_none() && frames.load(Ordering::Relaxed) >= a.frames {
                    done_at = Some(Instant::now());
                }
            }
            e = events.recv() => match e {
                Some(SessionEvent::Status { status, sas, reason, code }) => {
                    match status {
                        SessionStatus::AwaitingApproval => eprintln!("waiting for approval, code {}", sas.unwrap_or_default()),
                        SessionStatus::Closed => {
                            eprintln!("closed: {} ({})", code.map(|c| format!("{c:?}")).unwrap_or_default(), reason.unwrap_or_default());
                            break 2;
                        }
                        s => {
                            if s == SessionStatus::Connected {
                                connected_at.get_or_insert_with(Instant::now);
                            }
                            eprintln!("status: {s:?}")
                        }
                    }
                }
                Some(SessionEvent::Host(h)) => {
                    eprintln!("host: {} ({:?}), {} display(s), fingerprint {}", h.name, h.os, h.displays.len(), h.fingerprint)
                }
                Some(SessionEvent::Stats { fps, kbps, rtt_ms, path, encoder }) => stats = Some((fps, kbps, rtt_ms, path, encoder)),
                Some(SessionEvent::VideoConfig(c)) => video_size = Some((c.width, c.height)),
                Some(_) => {}
                None => break 2,
            }
        }
    };
    if code == 0 {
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
        let size = |s: Option<(u32, u32)>| {
            s.map(|(w, h)| format!("{w}x{h}"))
                .unwrap_or_else(|| "?".into())
        };
        let mut line = format!(
            "frames={n} fps={:.1} kbps={kbps} rtt_ms={rtt:.2} path={} encoder={encoder} video={}",
            n as f64 / secs,
            serde_path(path),
            size(video_size),
        );
        if a.native {
            line.push_str(&format!(" decoded={}", size(*decoded.lock())));
        }
        if let (Some(c), Some(f)) = (connected_at, first.get()) {
            let ms = f.saturating_duration_since(c).as_secs_f64() * 1000.0;
            line.push_str(&format!(" first_frame_ms={ms:.0}"));
        }
        println!("{line}");
    }
    session.disconnect();
    let _ = tokio::time::timeout(Duration::from_secs(3), session.wait_ended()).await;
    ExitCode::from(code)
}

fn serde_path(p: PathKind) -> &'static str {
    match p {
        PathKind::Relay => "relay",
        PathKind::Lan => "lan",
        PathKind::Tailscale => "tailscale",
        PathKind::Direct => "direct",
    }
}

async fn relay_check(relay: String) -> ExitCode {
    let r = rc_engine::relay::check(&relay).await;
    if r.ok {
        println!(
            "ok: {relay} answered in {} ms (version {})",
            r.latency_ms.unwrap_or(0),
            r.version.unwrap_or_else(|| "?".into())
        );
        ExitCode::SUCCESS
    } else {
        println!("failed: {relay}: {}", r.error.unwrap_or_default());
        ExitCode::from(1)
    }
}
