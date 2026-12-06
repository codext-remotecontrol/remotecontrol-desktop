//! Loopback latency bench: host and viewer in one process, a local relay, the direct link over 127.0.0.1, the real
//! screen capture, encoder and (native, OpenH264) decoder. Prints per-stage times of every frame as JSON.
//!
//! ```text
//! cargo run --release -p rc-engine --example loopback -- [--seconds 20] [--warmup 3] [--quality balanced]
//!     [--fps 0] [--synthetic] [--label TEXT] [--out FILE]
//! cargo run --release -p rc-engine --example loopback -- --serve 47800 [--seconds 600]
//! ```
//!
//! The screen must change for frames to flow (SCK sends nothing for a static screen): run something that animates,
//! e.g. `scripts/bench/clock.swift --window 400x300`. `--synthetic` serves a 1920 x 1080 test pattern at 120 Hz
//! instead of the screen (real encoder and decoder). Stages, per frame (`rc_engine::trace`):
//!
//! * `glass_to_captured`: from the capture timestamp (macOS: when the frame was on the glass) until the capture
//!   thread has it (capture delivery, waiting for the window, pacing).
//! * `encode`, `send_queue` (encoded until sealed for the link), `network` (until the viewer session has it),
//!   `decode` (queue to the decoder thread and decoding), `total` (capture timestamp until decoded).
//!
//! `--serve PORT` only runs the relay (on 127.0.0.1:PORT) and the host, for an app on this Mac to connect to (the
//! app bench in docs/PERFORMANCE.md): it prints `serving <id> <password> <relay url>`, ignores input and clipboard
//! from the viewer (it would move this Mac's own pointer) and offers 127.0.0.1 for the direct link.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rc_engine::trace::{self, Stage};
use rc_engine::*;
use serde_json::json;

struct Args {
    seconds: u64,
    warmup: u64,
    quality: Quality,
    fps: u32,
    synthetic: bool,
    label: String,
    out: Option<String>,
    serve: Option<u16>,
}

fn args() -> Args {
    let mut a = Args {
        seconds: 20,
        warmup: 3,
        quality: Quality::Balanced,
        fps: 0,
        synthetic: false,
        label: String::new(),
        out: None,
        serve: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        let mut v = || it.next().unwrap_or_else(|| panic!("{k} needs a value"));
        match k.as_str() {
            "--seconds" => a.seconds = v().parse().expect("--seconds"),
            "--warmup" => a.warmup = v().parse().expect("--warmup"),
            "--fps" => a.fps = v().parse().expect("--fps"),
            "--quality" => {
                a.quality = match v().as_str() {
                    "speed" => Quality::Speed,
                    "quality" => Quality::Quality,
                    _ => Quality::Balanced,
                }
            }
            "--synthetic" => a.synthetic = true,
            "--label" => a.label = v(),
            "--out" => a.out = Some(v()),
            "--serve" => a.serve = Some(v().parse().expect("--serve")),
            other => panic!("unknown argument {other}"),
        }
    }
    a
}

fn ms(d: Duration) -> f64 {
    (d.as_secs_f64() * 1e5).round() / 100.0
}

fn summary(mut v: Vec<f64>) -> serde_json::Value {
    if v.is_empty() {
        return json!(null);
    }
    v.sort_by(f64::total_cmp);
    let at = |q: f64| v[((v.len() - 1) as f64 * q).round() as usize];
    let r = |x: f64| (x * 100.0).round() / 100.0;
    json!({
        "median_ms": r(at(0.5)),
        "p95_ms": r(at(0.95)),
        "p99_ms": r(at(0.99)),
        "min_ms": r(v[0]),
        "mean_ms": r(v.iter().sum::<f64>() / v.len() as f64),
    })
}

fn platform(synthetic: bool) -> Platform {
    let system = Platform::system();
    if !synthetic {
        return system;
    }
    let mut d = rc_media::synthetic::display();
    (d.width, d.height) = (1920, 1080);
    let (mut p, _) = Platform::synthetic_with(SyntheticOptions {
        displays: vec![d],
        refresh_rate: Some(120),
        ..SyntheticOptions::default()
    });
    p.open_encoder = system.open_encoder;
    p.open_decoder = system.open_decoder;
    p
}

#[tokio::main(flavor = "multi_thread", worker_threads = 4)]
async fn main() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("RC_LOG")
                .unwrap_or_else(|_| "warn".into()),
        )
        .with_writer(std::io::stderr)
        .try_init();
    let a = args();
    let mut relay_cfg = rc_relay::Config::ephemeral();
    if let Some(port) = a.serve {
        relay_cfg.bind = ([127, 0, 0, 1], port).into();
    }
    let relay = rc_relay::start(relay_cfg).await.expect("local relay");
    let downloads = std::env::temp_dir().join("rc-loopback-bench");
    let cfg = HostConfig {
        relay_url: relay.url(),
        device_name: "Loopback host".into(),
        accept_mode: AcceptMode::PasswordOnly,
        one_time_password: false,
        permanent_password: Some("loopback-bench".into()),
        downloads_dir: Some(downloads),
        direct: DirectConfig {
            enabled: true,
            port: 0,
            gather_interfaces: false,
            extra_addrs: vec!["127.0.0.1".parse().unwrap()],
            offer_delay: Duration::ZERO,
        },
        ..HostConfig::default()
    };
    let mut host_platform = platform(a.synthetic);
    if a.serve.is_some() {
        let (synthetic, _) = Platform::synthetic_with(SyntheticOptions::default());
        host_platform.open_injector = synthetic.open_injector;
        host_platform.clipboard = synthetic.clipboard;
    }
    let host = HostService::start(Identity::ephemeral(), host_platform, cfg, Arc::new(|_| {}));
    let online = Instant::now();
    while host.relay_status().status != RelayState::Online {
        assert!(online.elapsed() < Duration::from_secs(10), "host not online");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    if a.serve.is_some() {
        println!("serving {} loopback-bench {}", host.device_id(), relay.url());
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(a.seconds)) => {}
            _ = tokio::signal::ctrl_c() => {}
        }
        host.shutdown().await;
        relay.shutdown().await;
        return;
    }

    let mut o = ViewerOptions::new(&relay.url(), &host.device_id());
    o.password = Some("loopback-bench".into());
    o.name = "Loopback viewer".into();
    o.direct = true;
    o.allow_loopback = true;
    o.decode_mode = DecodeMode::Native;
    o.clipboard_sync = false;
    o.quality = a.quality;
    o.max_fps = a.fps;
    o.reconnect = false;
    let session = ViewerSession::connect(o, platform(true));
    let (etx, mut events) = tokio::sync::mpsc::unbounded_channel();
    let frames = Arc::new(AtomicU64::new(0));
    let size = Arc::new(parking_lot::Mutex::new(None));
    {
        let (frames, size) = (frames.clone(), size.clone());
        session.attach(
            Arc::new(move |e| drop(etx.send(e))),
            Arc::new(move |buf: Vec<u8>| {
                if let Some(s) = video::parse_header(&buf).and_then(|h| h.size) {
                    *size.lock() = Some(s);
                }
                frames.fetch_add(1, Ordering::Relaxed);
            }),
        );
    }

    let deadline = Instant::now() + Duration::from_secs(20);
    let mut stats = loop {
        let e = tokio::time::timeout_at(deadline.into(), events.recv())
            .await
            .expect("no direct loopback path within 20 s")
            .expect("session ended");
        if let SessionEvent::Stats { path, encoder, .. } = &e
            && *path != PathKind::Relay
            && !encoder.is_empty()
        {
            break Some(e);
        }
    };
    tokio::time::sleep(Duration::from_secs(a.warmup)).await;
    trace::enable(true);
    let start = Instant::now();
    let frames_before = frames.load(Ordering::Relaxed);
    let mut rtt = Vec::new();
    while start.elapsed() < Duration::from_secs(a.seconds) {
        if let Ok(Some(e)) = tokio::time::timeout(Duration::from_millis(200), events.recv()).await
            && let SessionEvent::Stats { rtt_ms, .. } = &e
        {
            rtt.push(*rtt_ms as f64);
            stats = Some(e);
        }
    }
    let span = start.elapsed();
    trace::enable(false);
    let shown = frames.load(Ordering::Relaxed) - frames_before;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let marks = trace::take();
    session.disconnect();
    host.shutdown().await;

    let mut per: HashMap<u32, BTreeMap<Stage, Instant>> = HashMap::new();
    for (seq, stage, at) in marks {
        per.entry(seq).or_default().insert(stage, at);
    }
    let between = |m: &BTreeMap<Stage, Instant>, a: Stage, b: Stage| {
        Some(ms(m.get(&b)?.saturating_duration_since(*m.get(&a)?)))
    };
    let mut cols: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
    let mut waiting_before_glass = 0usize;
    let mut complete = 0usize;
    for m in per.values() {
        if !m.contains_key(&Stage::Decoded) || !m.contains_key(&Stage::Glass) {
            continue;
        }
        complete += 1;
        let parts = [
            ("glass_to_captured", Stage::Glass, Stage::Captured),
            ("encode", Stage::Captured, Stage::Encoded),
            ("send_queue", Stage::Encoded, Stage::Sent),
            ("network", Stage::Sent, Stage::Received),
            ("decode", Stage::Received, Stage::Decoded),
            ("total", Stage::Glass, Stage::Decoded),
        ];
        for (name, a, b) in parts {
            if let Some(v) = between(m, a, b) {
                cols.entry(name).or_default().push(v);
            }
        }
        if let (Some(asked), Some(glass)) = (m.get(&Stage::Asked), m.get(&Stage::Glass)) {
            if asked <= glass {
                waiting_before_glass += 1;
            } else {
                cols.entry("frame_age_when_asked")
                    .or_default()
                    .push(ms(asked.duration_since(*glass)));
            }
        }
    }
    let sent = per
        .values()
        .filter(|m| m.contains_key(&Stage::Sent))
        .count();
    let (encoder, path) = match &stats {
        Some(SessionEvent::Stats { encoder, path, .. }) => (encoder.clone(), format!("{path:?}")),
        _ => (String::new(), String::new()),
    };
    rtt.sort_by(f64::total_cmp);
    let out = json!({
        "label": a.label,
        "source": if a.synthetic { "synthetic 1920x1080 test pattern, 120 Hz" } else { "screen (ScreenCaptureKit on macOS)" },
        "quality": format!("{:?}", a.quality),
        "encoder": encoder,
        "decoder": "openh264 (native)",
        "path": path,
        "video": size.lock().map(|(w, h)| format!("{w}x{h}")),
        "span_s": (span.as_secs_f64() * 10.0).round() / 10.0,
        "frames_sent": sent,
        "frames_decoded": shown,
        "fps_decoded": (shown as f64 / span.as_secs_f64() * 10.0).round() / 10.0,
        "frames_traced": complete,
        "asked_before_glass_share": if complete > 0 { (waiting_before_glass as f64 / complete as f64 * 1000.0).round() / 1000.0 } else { 0.0 },
        "rtt_ms_median": rtt.get(rtt.len() / 2),
        "stages": cols.into_iter().map(|(k, v)| (k.to_string(), summary(v))).collect::<serde_json::Map<_, _>>(),
    });
    let text = serde_json::to_string_pretty(&out).unwrap();
    println!("{text}");
    if let Some(path) = a.out {
        std::fs::write(&path, text + "\n").expect("write --out");
    }
    relay.shutdown().await;
}
