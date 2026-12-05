//! Test host for end-to-end checks of the app: the synthetic test pattern encoded with the real H.264 encoder,
//! a recording input injector and an in-memory clipboard, so nothing on this computer is shared or touched.
//!
//! cargo run --release -p remotecontrol --example test_host -- --password pw [--relay URL] [--data DIR]
//! `--offer IP` offers only this address for direct links (e.g. the Tailscale one). stdin: `clip <text>` puts text
//! on the host's clipboard, `chat <text>` sends a chat message to every session.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use rc_engine::*;
use tokio::io::AsyncBufReadExt;

fn arg(name: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

#[tokio::main]
async fn main() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::new("warn,rc_engine=info"))
        .with_writer(std::io::stderr)
        .try_init();
    let relay = arg("--relay").unwrap_or_else(|| rc_proto::DEFAULT_RELAY.to_string());
    let mut opts = SyntheticOptions::two_displays();
    for (d, (name, w, h, x)) in opts
        .displays
        .iter_mut()
        .zip([("Display 1", 1920, 1080, 0), ("Display 2", 1280, 800, 1920)])
    {
        d.name = name.into();
        d.width = w;
        d.height = h;
        d.x = x;
    }
    opts.device_name = arg("--name").unwrap_or_else(|| "Test Host".into());
    let (mut platform, handles) = Platform::synthetic_with(opts.clone());
    platform.open_encoder = Arc::new(rc_media::open_encoder);
    let identity = match arg("--data") {
        Some(dir) => Identity::load_or_create(&PathBuf::from(dir)).expect("identity"),
        None => Identity::ephemeral(),
    };
    let downloads = arg("--downloads").map(PathBuf::from);
    let cfg = HostConfig {
        relay_url: relay.clone(),
        device_name: opts.device_name.clone(),
        accept_mode: if std::env::args().any(|a| a == "--ask") {
            AcceptMode::Ask
        } else {
            AcceptMode::PasswordOnly
        },
        permanent_password: arg("--password"),
        direct: match arg("--offer").and_then(|a| a.parse().ok()) {
            Some(ip) => DirectConfig {
                gather_interfaces: false,
                extra_addrs: vec![ip],
                ..Default::default()
            },
            None => DirectConfig {
                enabled: !std::env::args().any(|a| a == "--no-direct"),
                ..Default::default()
            },
        },
        downloads_dir: downloads,
        ..Default::default()
    };
    let host = HostService::start(
        identity,
        platform,
        cfg,
        Arc::new(|e| println!("event: {e:?}")),
    );
    println!("ID: {}", rc_proto::id::format_id(&host.device_id()));
    println!(
        "One-time password: {}",
        host.one_time_password().unwrap_or_default()
    );
    println!("Relay: {relay}");

    let recorded = handles.clone();
    tokio::spawn(async move {
        let mut seen = 0;
        loop {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let events = recorded.input_events();
            for e in events.iter().skip(seen) {
                println!("input: {e:?}");
            }
            seen = events.len();
        }
    });
    let clipboard = handles.clipboard.clone();
    tokio::spawn(async move {
        let mut last = None;
        loop {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let now = clipboard.text();
            if now != last {
                println!("clipboard: {now:?}");
                last = now;
            }
        }
    });
    let clipboard = handles.clipboard.clone();
    let commands = host.clone();
    tokio::spawn(async move {
        let mut lines = tokio::io::BufReader::new(tokio::io::stdin()).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if let Some(text) = line.strip_prefix("clip ") {
                clipboard.set(text);
            } else if let Some(text) = line.strip_prefix("chat ") {
                for s in commands.state().sessions {
                    commands.chat(&s.session_id, text);
                }
            }
        }
    });
    let _ = tokio::signal::ctrl_c().await;
    host.shutdown().await;
}
