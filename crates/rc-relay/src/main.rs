use std::path::PathBuf;
use std::process::ExitCode;

use rc_relay::{Config, TlsFiles};

const USAGE: &str = "\
rc-relay: RemoteControl relay server

Usage: rc-relay [options]

Options:
  --bind <addr>       Listen address [default: 0.0.0.0:8080] (env RC_RELAY_BIND)
  --data <dir>        Directory for relay.json (id -> public key, last seen) (env RC_RELAY_DATA)
  --ephemeral         Keep ids in memory only, instead of --data: after a restart anyone can claim
                      them again. For tests (env RC_RELAY_EPHEMERAL=1)
  --tls-cert <file>   PEM certificate chain, serves wss:// directly (env RC_RELAY_TLS_CERT)
  --tls-key <file>    PEM private key (env RC_RELAY_TLS_KEY)
  --trust-proxy       Take the client IP from the last X-Forwarded-For entry (only behind a
                      reverse proxy that sets it) (env RC_RELAY_TRUST_PROXY=1)
  --public-host <h>   host[:port] clients connect to, when a proxy rewrites the Host header
                      (env RC_RELAY_PUBLIC_HOST)
  --healthcheck       Check that the relay on --bind answers /v1/health (plain HTTP), then exit
  -h, --help          Show this help
  -V, --version       Show the version

Logging: RUST_LOG (default: info)";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let healthcheck = args.iter().any(|a| a == "--healthcheck");
    let config = match parse(args.into_iter().filter(|a| a != "--healthcheck")) {
        Ok(Some(c)) if healthcheck => return check_health(c.bind, c.tls.is_some()),
        Ok(Some(c)) if c.data_dir.is_none() && !c.ephemeral => {
            eprintln!("rc-relay: --data <dir> is required (or --ephemeral for tests)\n\n{USAGE}");
            return ExitCode::from(2);
        }
        Ok(Some(c)) => c,
        Ok(None) => return ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("rc-relay: {e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stdout()))
        .init();
    if config.data_dir.is_none() {
        tracing::warn!(
            "EPHEMERAL MODE: ids are kept in memory only. After a restart every id is free again and anyone can \
             claim it. Use --data <dir> in production."
        );
    }
    let rt = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("rc-relay: {e}");
            return ExitCode::FAILURE;
        }
    };
    match rt.block_on(rc_relay::serve(config)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("rc-relay: {e}");
            ExitCode::FAILURE
        }
    }
}

fn parse(mut args: impl Iterator<Item = String>) -> Result<Option<Config>, String> {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let mut config = Config::default();
    let mut bind = env("RC_RELAY_BIND");
    let mut data = env("RC_RELAY_DATA");
    let mut cert = env("RC_RELAY_TLS_CERT");
    let mut key = env("RC_RELAY_TLS_KEY");
    let mut public_host = env("RC_RELAY_PUBLIC_HOST");
    let flag = |k: &str| env(k).is_some_and(|v| v == "1" || v == "true");
    config.ephemeral = flag("RC_RELAY_EPHEMERAL");
    config.trust_proxy = flag("RC_RELAY_TRUST_PROXY");

    while let Some(arg) = args.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n.to_owned(), Some(v.to_owned())),
            _ => (arg.clone(), None),
        };
        let mut value = || {
            inline
                .clone()
                .or_else(|| args.next())
                .ok_or(format!("{name} needs a value"))
        };
        match name.as_str() {
            "--bind" => bind = Some(value()?),
            "--data" => data = Some(value()?),
            "--tls-cert" => cert = Some(value()?),
            "--tls-key" => key = Some(value()?),
            "--trust-proxy" => config.trust_proxy = true,
            "--ephemeral" => config.ephemeral = true,
            "--public-host" => public_host = Some(value()?),
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(None);
            }
            "-V" | "--version" => {
                println!("rc-relay {}", rc_relay::VERSION);
                return Ok(None);
            }
            _ => return Err(format!("unknown option {arg}")),
        }
    }

    if let Some(b) = bind {
        config.bind = b.parse().map_err(|_| format!("invalid address {b}"))?;
    }
    config.data_dir = data.map(PathBuf::from);
    config.public_host = public_host;
    config.tls = match (cert, key) {
        (Some(cert), Some(key)) => Some(TlsFiles {
            cert: cert.into(),
            key: key.into(),
        }),
        (None, None) => None,
        _ => return Err("--tls-cert and --tls-key go together".into()),
    };
    Ok(Some(config))
}

/// For container health checks (the image has no curl). With TLS only the TCP port is checked.
fn check_health(bind: std::net::SocketAddr, tls: bool) -> ExitCode {
    use std::io::{Read, Write};
    use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
    use std::time::Duration;

    let ip = match bind.ip() {
        std::net::IpAddr::V4(ip) if ip.is_unspecified() => Ipv4Addr::LOCALHOST.into(),
        std::net::IpAddr::V6(ip) if ip.is_unspecified() => Ipv6Addr::LOCALHOST.into(),
        ip => ip,
    };
    let check = || -> std::io::Result<bool> {
        let timeout = Duration::from_secs(3);
        let mut s = TcpStream::connect_timeout(&SocketAddr::new(ip, bind.port()), timeout)?;
        if tls {
            return Ok(true);
        }
        s.set_read_timeout(Some(timeout))?;
        s.write_all(b"GET /v1/health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")?;
        let mut head = [0u8; 12];
        s.read_exact(&mut head)?;
        Ok(head.starts_with(b"HTTP/1.1 200"))
    };
    match check() {
        Ok(true) => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}
