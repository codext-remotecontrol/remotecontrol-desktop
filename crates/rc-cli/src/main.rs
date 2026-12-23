//! `rc-cli`: headless RemoteControl host and viewer.
//!
//! ```text
//! rc-cli host [--synthetic] [--relay URL] [--password PW] [--data DIR]
//! rc-cli connect <id> [--password PW] [--relay URL] [--frames N] [--fps N] [--synthetic] [--json]
//!                     [--secure-attention] [--click X,Y] [--type TEXT] [--send-file F] [--fetch-file F]
//!                     [--clipboard TEXT] ...
//! rc-cli relay-check [--relay URL]
//! ```

mod connect;
mod script;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use clap::{Parser, Subcommand};
use rc_engine::*;
use tokio::sync::mpsc;

use connect::ConnectArgs;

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
#[allow(clippy::large_enum_variant)]
enum Cmd {
    /// Share this computer until Ctrl+C. Only sessions with a password are accepted.
    Host {
        /// Serve a test pattern (real H.264) instead of the real screen (no input is injected).
        #[arg(long)]
        synthetic: bool,
        #[arg(long, env = "RC_RELAY", default_value = rc_proto::DEFAULT_RELAY)]
        relay: String,
        /// Permanent password (in addition to the printed one-time password).
        #[arg(long, env = "RC_PASSWORD", hide_env_values = true)]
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
        #[arg(long, env = "RC_PASSWORD", hide_env_values = true)]
        password: Option<String>,
        /// Code from the authenticator app, if the host asks for one.
        #[arg(long)]
        code: Option<String>,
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
        /// Connect again after network failures and when someone logs in or out there.
        #[arg(long)]
        reconnect: bool,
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
        /// Wait up to this many seconds for the host to come online before connecting.
        #[arg(long, default_value_t = 0)]
        wait_online: u64,
        /// Send Ctrl+Alt+Del once the picture arrives, before the clicks (Windows sign-in and lock screens).
        #[arg(long)]
        secure_attention: bool,
        /// Once the picture arrives, click at x,y (fractions of the screen, 0..1), optionally `,right` or
        /// `,middle`. Repeatable.
        #[arg(long, value_name = "X,Y[,BUTTON]", value_parser = script::parse_click)]
        click: Vec<script::Click>,
        /// Type this text after the clicks (US keyboard keys, other characters as text input).
        #[arg(long, value_name = "TEXT")]
        r#type: Option<String>,
        /// Send this file to the host's Downloads folder. Repeatable.
        #[arg(long, value_name = "FILE")]
        send_file: Vec<PathBuf>,
        /// Fetch this file from the host; relative paths start in the host's home folder. Repeatable.
        #[arg(long, value_name = "PATH")]
        fetch_file: Vec<String>,
        /// Where fetched files go (default: Downloads).
        #[arg(long, value_name = "DIR")]
        save_dir: Option<PathBuf>,
        /// Put this text on the clipboard once connected (turns clipboard sync on, also with --synthetic).
        #[arg(long, value_name = "TEXT")]
        clipboard: Option<String>,
        /// Wait until the host puts exactly this text on the clipboard.
        #[arg(long, value_name = "TEXT")]
        expect_clipboard: Option<String>,
        /// Save the last picture as PNG (decodes in Rust).
        #[arg(long, value_name = "FILE")]
        screenshot: Option<PathBuf>,
        /// Print the result as one JSON line (also when something failed).
        #[arg(long)]
        json: bool,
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
            code,
            reconnect,
            native,
            timeout,
            data,
            quality,
            wait_online,
            secure_attention,
            click,
            r#type,
            send_file,
            fetch_file,
            save_dir,
            clipboard,
            expect_clipboard,
            screenshot,
            json,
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
                code,
                relay,
                frames,
                synthetic,
                no_direct,
                reconnect,
                native,
                timeout,
                data,
                quality,
                wait_online,
                secure_attention,
                clicks: click,
                type_text: r#type,
                send_files: send_file,
                fetch_files: fetch_file,
                save_dir,
                clipboard,
                expect_clipboard,
                screenshot,
                json,
                fps,
            };
            connect::connect(opts).await
        }
        Cmd::RelayCheck { relay } => relay_check(relay).await,
    }
}

/// `--synthetic`: a test pattern instead of the screen and no real input or clipboard, but real H.264 (hardware
/// encoder, else OpenH264) so any viewer can show the picture.
pub(crate) fn platform(synthetic: bool) -> Platform {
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
