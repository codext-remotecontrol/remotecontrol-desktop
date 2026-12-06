//! Sockets to the relay: pre-resolved addresses, rustls, WebSocket upgrade, a minimal HTTP/1.1 GET.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use rc_proto::relay::ServerMsg;
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::{Connector, MaybeTlsStream, WebSocketStream};
use url::Url;

pub type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
pub const MSG_TIMEOUT: Duration = Duration::from_secs(15);

pub fn tls_config() -> Arc<rustls::ClientConfig> {
    let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    Arc::new(
        rustls::ClientConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()
            .expect("ring supports the default protocol versions")
            .with_root_certificates(roots)
            .with_no_client_auth(),
    )
}

/// Where and how to reach one server.
pub struct Target {
    pub url: Url,
    pub host: String,
    pub tls: bool,
    pub addrs: Vec<SocketAddr>,
}

impl Target {
    /// Resolves `url` (IPv4 first; GitHub runners have no IPv6), or uses `addrs` when given.
    pub async fn resolve(url: &Url, addrs: &[std::net::IpAddr]) -> anyhow::Result<Target> {
        let host = url
            .host_str()
            .ok_or_else(|| anyhow::anyhow!("no host in {url}"))?
            .to_owned();
        let tls = matches!(url.scheme(), "wss" | "https");
        let port = url
            .port_or_known_default()
            .unwrap_or(if tls { 443 } else { 80 });
        let mut resolved: Vec<SocketAddr> = if addrs.is_empty() {
            tokio::net::lookup_host((host.trim_matches(['[', ']']), port))
                .await?
                .collect()
        } else {
            addrs.iter().map(|ip| SocketAddr::new(*ip, port)).collect()
        };
        if resolved.iter().any(|a| a.is_ipv4()) {
            resolved.retain(|a| a.is_ipv4());
        }
        resolved.sort();
        resolved.dedup();
        anyhow::ensure!(!resolved.is_empty(), "{host} did not resolve");
        Ok(Target {
            url: url.clone(),
            host,
            tls,
            addrs: resolved,
        })
    }

    pub fn addr(&self, n: usize) -> SocketAddr {
        self.addrs[n % self.addrs.len()]
    }

    /// The `<relay-host>` signatures are bound to.
    pub fn relay_host(&self) -> String {
        rc_proto::keys::relay_host(&self.host, self.url.port(), self.tls)
    }
}

/// Why something failed, as a short metric key.
pub fn ws_error_kind(e: &tungstenite::Error) -> String {
    match e {
        tungstenite::Error::Http(resp) => format!("http{}", resp.status().as_u16()),
        tungstenite::Error::Io(io) => format!("io.{:?}", io.kind()),
        tungstenite::Error::Tls(_) => "tls".into(),
        tungstenite::Error::Protocol(p) => {
            let variant: String = format!("{p:?}")
                .chars()
                .take_while(|c| c.is_alphanumeric())
                .collect();
            format!("protocol.{variant}")
        }
        tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed => "eof".into(),
        tungstenite::Error::Capacity(_) => "capacity".into(),
        _ => "ws".into(),
    }
}

pub struct Opened {
    pub ws: Ws,
    pub tcp_ms: f64,
    pub upgrade_ms: f64,
}

/// TCP connect, TLS, WebSocket upgrade. `small` keeps buffers small for idle control sockets.
pub async fn open_ws(
    target: &Target,
    tls: &Arc<rustls::ClientConfig>,
    n: usize,
    path: &str,
    small: bool,
) -> Result<Opened, String> {
    let t0 = Instant::now();
    let tcp = match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(target.addr(n))).await
    {
        Err(_) => return Err("timeout.tcp".into()),
        Ok(Err(e)) => return Err(format!("tcp.{:?}", e.kind())),
        Ok(Ok(s)) => s,
    };
    let _ = tcp.set_nodelay(true);
    let tcp_ms = ms(t0.elapsed());
    let mut url = target.url.clone();
    url.set_path("");
    let req = format!("{}{path}", url.as_str().trim_end_matches('/'))
        .into_client_request()
        .map_err(|_| "bad_request".to_string())?;
    let config = if small {
        WebSocketConfig::default()
            .read_buffer_size(4096)
            .write_buffer_size(0)
    } else {
        WebSocketConfig::default()
    };
    let connector = if target.tls {
        Connector::Rustls(tls.clone())
    } else {
        Connector::Plain
    };
    let left = CONNECT_TIMEOUT.saturating_sub(t0.elapsed());
    match tokio::time::timeout(
        left,
        tokio_tungstenite::client_async_tls_with_config(req, tcp, Some(config), Some(connector)),
    )
    .await
    {
        Err(_) => Err("timeout.upgrade".into()),
        Ok(Err(e)) => Err(ws_error_kind(&e)),
        Ok(Ok((ws, _))) => Ok(Opened {
            ws,
            tcp_ms,
            upgrade_ms: ms(t0.elapsed()),
        }),
    }
}

/// What came in on a socket.
pub enum In {
    Msg(ServerMsg),
    Binary(bytes::Bytes),
    /// The relay closed it (`close.<code>`), or it broke (`eof`, `io.*`, ...).
    Gone(String),
}

pub fn classify(item: Option<Result<Message, tungstenite::Error>>) -> Option<In> {
    match item {
        None => Some(In::Gone("eof".into())),
        Some(Err(e)) => Some(In::Gone(ws_error_kind(&e))),
        Some(Ok(Message::Text(t))) => serde_json::from_str::<ServerMsg>(t.as_str())
            .ok()
            .map(In::Msg),
        Some(Ok(Message::Binary(b))) => Some(In::Binary(b)),
        Some(Ok(Message::Close(f))) => Some(In::Gone(match f {
            Some(f) => format!("close.{}", u16::from(f.code)),
            None => "close.1005".into(),
        })),
        Some(Ok(_)) => None,
    }
}

/// Next relay message within `MSG_TIMEOUT`; a relay error message is returned as `relay.<code>`.
pub async fn next_msg(ws: &mut Ws) -> Result<ServerMsg, String> {
    let deadline = tokio::time::Instant::now() + MSG_TIMEOUT;
    loop {
        let item = tokio::time::timeout_at(deadline, ws.next())
            .await
            .map_err(|_| "timeout.msg".to_string())?;
        match classify(item) {
            Some(In::Msg(ServerMsg::Error { code, .. })) => return Err(format!("relay.{code}")),
            Some(In::Msg(m)) => return Ok(m),
            Some(In::Binary(_)) => return Err("unexpected_binary".into()),
            Some(In::Gone(why)) => return Err(why),
            None => {}
        }
    }
}

pub fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// `GET path` with `Connection: close`; returns status and body.
pub async fn http_get(
    target: &Target,
    tls: &Arc<rustls::ClientConfig>,
    n: usize,
    path: &str,
) -> Result<(u16, Vec<u8>), String> {
    let fut = async {
        let tcp = TcpStream::connect(target.addr(n))
            .await
            .map_err(|e| format!("tcp.{:?}", e.kind()))?;
        let _ = tcp.set_nodelay(true);
        let authority = match target.url.port() {
            Some(p) => format!("{}:{p}", target.host),
            None => target.host.clone(),
        };
        let req = format!(
            "GET {path} HTTP/1.1\r\nHost: {authority}\r\nUser-Agent: rc-loadtest\r\nAccept: application/json\r\nConnection: close\r\n\r\n"
        );
        if target.tls {
            let name =
                ServerName::try_from(target.host.clone()).map_err(|_| "bad_host".to_string())?;
            let stream = tokio_rustls::TlsConnector::from(tls.clone())
                .connect(name, tcp)
                .await
                .map_err(|e| format!("tls.{:?}", e.kind()))?;
            exchange(stream, req.as_bytes()).await
        } else {
            exchange(tcp, req.as_bytes()).await
        }
    };
    tokio::time::timeout(CONNECT_TIMEOUT, fut)
        .await
        .map_err(|_| "timeout".to_string())?
}

async fn exchange<S: AsyncRead + AsyncWrite + Unpin>(
    mut s: S,
    req: &[u8],
) -> Result<(u16, Vec<u8>), String> {
    s.write_all(req)
        .await
        .map_err(|e| format!("io.{:?}", e.kind()))?;
    let mut buf = Vec::with_capacity(8192);
    let mut chunk = [0u8; 8192];
    loop {
        if let Some(done) = parse_response(&buf)? {
            return Ok(done);
        }
        match s.read(&mut chunk).await {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            // Servers often skip TLS close_notify after `Connection: close`.
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(format!("io.{:?}", e.kind())),
        }
    }
    let end = buf
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("short_response")?;
    Ok((status_of(&buf[..end])?, buf[end + 4..].to_vec()))
}

fn status_of(head: &[u8]) -> Result<u16, String> {
    std::str::from_utf8(head)
        .ok()
        .and_then(|h| h.split(' ').nth(1))
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "bad_response".to_string())
}

/// A complete response in `buf` (Content-Length or chunked), if there is one yet.
fn parse_response(buf: &[u8]) -> Result<Option<(u16, Vec<u8>)>, String> {
    let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Ok(None);
    };
    let head = String::from_utf8_lossy(&buf[..end]).to_ascii_lowercase();
    let status = status_of(&buf[..end])?;
    let body = &buf[end + 4..];
    let header = |name: &str| {
        head.lines().find_map(|l| {
            l.strip_prefix(name)
                .and_then(|v| v.strip_prefix(':'))
                .map(|v| v.trim().to_owned())
        })
    };
    if let Some(len) = header("content-length").and_then(|v| v.parse::<usize>().ok()) {
        return Ok((body.len() >= len).then(|| (status, body[..len].to_vec())));
    }
    if header("transfer-encoding").is_some_and(|v| v.contains("chunked")) {
        let mut out = Vec::new();
        let mut rest = body;
        loop {
            let Some(nl) = rest.windows(2).position(|w| w == b"\r\n") else {
                return Ok(None);
            };
            let size = std::str::from_utf8(&rest[..nl])
                .ok()
                .and_then(|s| {
                    usize::from_str_radix(s.split(';').next().unwrap_or("").trim(), 16).ok()
                })
                .ok_or("bad_chunk")?;
            if size == 0 {
                return Ok(Some((status, out)));
            }
            if rest.len() < nl + 2 + size + 2 {
                return Ok(None);
            }
            out.extend_from_slice(&rest[nl + 2..nl + 2 + size]);
            rest = &rest[nl + 2 + size + 2..];
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::parse_response;

    #[test]
    fn parses_length_and_chunked() {
        let r = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}";
        assert_eq!(parse_response(r).unwrap(), Some((200, b"{}".to_vec())));
        assert_eq!(parse_response(&r[..r.len() - 1]).unwrap(), None);
        let c = b"HTTP/1.1 429 Too Many\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n";
        assert_eq!(parse_response(c).unwrap(), Some((429, b"abcde".to_vec())));
    }
}
