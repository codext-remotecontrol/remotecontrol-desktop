//! Relay client: endpoint URLs, WebSocket connections (rustls, TCP_NODELAY), and the two HTTP endpoints
//! (`/v1/health`, `/v1/presence`).

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use rc_proto::relay::{ClientMsg, ServerMsg};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::{Connector, MaybeTlsStream, WebSocketStream};
use url::Url;

pub(crate) type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, thiserror::Error)]
pub enum RelayError {
    #[error("invalid relay url: {0}")]
    BadUrl(String),
    #[error("relay unreachable: {0}")]
    Unreachable(String),
    #[error("relay error: {0}")]
    Refused(String),
    #[error("relay timed out")]
    Timeout,
    #[error("relay closed the connection ({0})")]
    Closed(String),
}

/// Accepts `wss://host`, `ws://host:port`, `https://...`, `http://...` or a bare host name and returns the
/// WebSocket base URL without a trailing slash.
pub fn normalize_relay_url(input: &str) -> Result<Url, RelayError> {
    let s = input.trim().trim_end_matches('/');
    let s = if s.contains("://") {
        s.to_string()
    } else {
        format!("wss://{s}")
    };
    let mut url = Url::parse(&s).map_err(|e| RelayError::BadUrl(format!("{input}: {e}")))?;
    let scheme = match url.scheme() {
        "wss" | "https" => "wss",
        "ws" | "http" => "ws",
        other => return Err(RelayError::BadUrl(format!("unsupported scheme {other}"))),
    };
    url.set_scheme(scheme)
        .map_err(|_| RelayError::BadUrl(input.into()))?;
    if url.host_str().is_none() {
        return Err(RelayError::BadUrl(input.into()));
    }
    url.set_query(None);
    url.set_fragment(None);
    let path = url.path().trim_end_matches('/').to_string();
    url.set_path(&path);
    Ok(url)
}

/// The `<relay-host>` the relay signatures are bound to.
pub(crate) fn relay_host(base: &Url) -> String {
    rc_proto::keys::relay_host(
        base.host_str().unwrap_or_default(),
        base.port(),
        base.scheme() == "wss",
    )
}

pub(crate) fn endpoint(base: &Url, path: &str, query: &[(&str, &str)]) -> Url {
    let mut u = base.clone();
    let p = format!("{}{}", base.path().trim_end_matches('/'), path);
    u.set_path(&p);
    if !query.is_empty() {
        u.query_pairs_mut().extend_pairs(query.iter().copied());
    }
    u
}

pub(crate) fn tls_config() -> Arc<rustls::ClientConfig> {
    static CFG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    CFG.get_or_init(|| {
        let roots =
            rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        // ring builds everywhere without extra toolchains; the session itself is end-to-end encrypted anyway.
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()
            .expect("ring supports the default protocol versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
        Arc::new(cfg)
    })
    .clone()
}

fn ws_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(rc_proto::wire::MAX_PACKET + 1024))
        .max_frame_size(Some(rc_proto::wire::MAX_PACKET + 1024))
}

/// Opens a WebSocket to the relay with TCP_NODELAY.
pub(crate) async fn ws_connect(url: &Url) -> Result<Ws, RelayError> {
    let connector = if url.scheme() == "wss" {
        Connector::Rustls(tls_config())
    } else {
        Connector::Plain
    };
    let fut = tokio_tungstenite::connect_async_tls_with_config(
        url.as_str(),
        Some(ws_config()),
        true,
        Some(connector),
    );
    match tokio::time::timeout(CONNECT_TIMEOUT, fut).await {
        Err(_) => Err(RelayError::Timeout),
        Ok(Err(e)) => Err(RelayError::Unreachable(e.to_string())),
        Ok(Ok((ws, _))) => Ok(ws),
    }
}

pub(crate) async fn send_json(ws: &mut Ws, msg: &ClientMsg) -> Result<(), RelayError> {
    let text = serde_json::to_string(msg).expect("client message encodes");
    tokio::time::timeout(CONNECT_TIMEOUT, ws.send(Message::Text(text.into())))
        .await
        .map_err(|_| RelayError::Timeout)?
        .map_err(|e| RelayError::Closed(e.to_string()))
}

/// What arrives on a relay socket before pairing.
#[derive(Debug)]
pub(crate) enum RelayIn {
    Msg(ServerMsg),
    Binary,
    Closed { code: Option<u16>, reason: String },
}

/// Next relay control message (skips WebSocket pings and unparsable text).
pub(crate) async fn next_msg(ws: &mut Ws, timeout: Duration) -> Result<RelayIn, RelayError> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let item = tokio::time::timeout_at(deadline, ws.next())
            .await
            .map_err(|_| RelayError::Timeout)?;
        match item {
            None => {
                return Ok(RelayIn::Closed {
                    code: None,
                    reason: "eof".into(),
                });
            }
            Some(Err(e)) => {
                return Ok(RelayIn::Closed {
                    code: None,
                    reason: e.to_string(),
                });
            }
            Some(Ok(Message::Text(t))) => match serde_json::from_str::<ServerMsg>(t.as_str()) {
                Ok(m) => return Ok(RelayIn::Msg(m)),
                Err(_) => tracing::debug!("ignoring relay text {t}"),
            },
            Some(Ok(Message::Binary(_))) => return Ok(RelayIn::Binary),
            Some(Ok(Message::Close(f))) => {
                return Ok(RelayIn::Closed {
                    code: f.as_ref().map(|f| u16::from(f.code)),
                    reason: f.map(|f| f.reason.to_string()).unwrap_or_default(),
                });
            }
            Some(Ok(_)) => {}
        }
    }
}

// ---------------------------------------------------------------------------------------------------- HTTP

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayCheck {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresenceInfo {
    pub online: bool,
    pub last_seen: Option<u64>,
}

/// `GET /v1/health` (the app's `test_relay`).
pub async fn check(relay_url: &str) -> RelayCheck {
    let fail = |e: String| RelayCheck {
        ok: false,
        latency_ms: None,
        version: None,
        error: Some(e),
    };
    let base = match normalize_relay_url(relay_url) {
        Ok(b) => b,
        Err(e) => return fail(e.to_string()),
    };
    let started = Instant::now();
    match http_get(
        &endpoint(&base, rc_proto::relay::PATH_HEALTH, &[]),
        Duration::from_secs(10),
    )
    .await
    {
        Ok((200, body)) => {
            #[derive(Deserialize)]
            struct Health {
                ok: bool,
                #[serde(default)]
                version: Option<String>,
            }
            match serde_json::from_slice::<Health>(&body) {
                Ok(h) if h.ok => RelayCheck {
                    ok: true,
                    latency_ms: Some(started.elapsed().as_millis() as u32),
                    version: h.version,
                    error: None,
                },
                _ => fail("unexpected health response".into()),
            }
        }
        Ok((status, _)) => fail(format!("HTTP {status}")),
        Err(e) => fail(e.to_string()),
    }
}

/// `GET /v1/presence?ids=...` (max 100 ids per request; more are split into several requests).
pub async fn presence(
    relay_url: &str,
    ids: &[String],
) -> Result<HashMap<String, PresenceInfo>, RelayError> {
    let base = normalize_relay_url(relay_url)?;
    let mut out = HashMap::new();
    for chunk in ids.chunks(100) {
        let joined = chunk.join(",");
        let url = endpoint(&base, rc_proto::relay::PATH_PRESENCE, &[("ids", &joined)]);
        let (status, body) = http_get(&url, Duration::from_secs(10)).await?;
        if status != 200 {
            return Err(RelayError::Refused(format!("HTTP {status}")));
        }
        let map: HashMap<String, rc_proto::relay::Presence> =
            serde_json::from_slice(&body).map_err(|e| RelayError::Refused(e.to_string()))?;
        out.extend(map.into_iter().map(|(k, v)| {
            (
                k,
                PresenceInfo {
                    online: v.online,
                    last_seen: v.last_seen,
                },
            )
        }));
    }
    Ok(out)
}

const MAX_HTTP_BODY: usize = 1024 * 1024;

async fn http_get(url: &Url, timeout: Duration) -> Result<(u16, Vec<u8>), RelayError> {
    tokio::time::timeout(timeout, http_get_inner(url))
        .await
        .map_err(|_| RelayError::Timeout)?
}

async fn http_get_inner(url: &Url) -> Result<(u16, Vec<u8>), RelayError> {
    let tls = matches!(url.scheme(), "wss" | "https");
    let host = url
        .host_str()
        .ok_or_else(|| RelayError::BadUrl(url.to_string()))?
        .to_string();
    let port = url.port().unwrap_or(if tls { 443 } else { 80 });
    let connect_host = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string();
    let tcp = TcpStream::connect((connect_host.as_str(), port))
        .await
        .map_err(|e| RelayError::Unreachable(e.to_string()))?;
    let _ = tcp.set_nodelay(true);
    let host_header = match url.port() {
        Some(p) => format!("{host}:{p}"),
        None => host.clone(),
    };
    let path = match url.query() {
        Some(q) => format!("{}?{}", url.path(), q),
        None => url.path().to_string(),
    };
    let path = if path.is_empty() {
        "/".to_string()
    } else {
        path
    };
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: {host_header}\r\nUser-Agent: rc-engine/{}\r\nAccept: application/json\r\nConnection: close\r\n\r\n",
        env!("CARGO_PKG_VERSION")
    );
    let raw = if tls {
        let name = rustls::pki_types::ServerName::try_from(connect_host.clone())
            .map_err(|e| RelayError::BadUrl(e.to_string()))?;
        let stream = tokio_rustls::TlsConnector::from(tls_config())
            .connect(name, tcp)
            .await
            .map_err(|e| RelayError::Unreachable(e.to_string()))?;
        exchange(stream, req.as_bytes()).await?
    } else {
        exchange(tcp, req.as_bytes()).await?
    };
    parse_http_response(&raw)
}

async fn exchange<S: AsyncRead + AsyncWrite + Unpin>(
    mut s: S,
    req: &[u8],
) -> Result<Vec<u8>, RelayError> {
    s.write_all(req)
        .await
        .map_err(|e| RelayError::Closed(e.to_string()))?;
    s.flush()
        .await
        .map_err(|e| RelayError::Closed(e.to_string()))?;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    loop {
        match s.read(&mut chunk).await {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.len() > MAX_HTTP_BODY {
                    return Err(RelayError::Refused("response too large".into()));
                }
            }
            // Servers often drop TLS without close_notify after a complete response.
            Err(_) if !buf.is_empty() => break,
            Err(e) => return Err(RelayError::Closed(e.to_string())),
        }
    }
    Ok(buf)
}

pub(crate) fn parse_http_response(raw: &[u8]) -> Result<(u16, Vec<u8>), RelayError> {
    let bad = || RelayError::Refused("malformed HTTP response".into());
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(bad)?;
    let head = std::str::from_utf8(&raw[..split]).map_err(|_| bad())?;
    let body = &raw[split + 4..];
    let mut lines = head.split("\r\n");
    let status_line = lines.next().ok_or_else(bad)?;
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(bad)?;
    let mut chunked = false;
    let mut length = None;
    for line in lines {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
        if k == "transfer-encoding" && v.to_ascii_lowercase().contains("chunked") {
            chunked = true;
        } else if k == "content-length" {
            length = v.parse::<usize>().ok();
        }
    }
    let body = if chunked {
        dechunk(body).ok_or_else(bad)?
    } else if let Some(n) = length {
        body.get(..n).ok_or_else(bad)?.to_vec()
    } else {
        body.to_vec()
    };
    Ok((status, body))
}

fn dechunk(mut data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let eol = data.windows(2).position(|w| w == b"\r\n")?;
        let size_str = std::str::from_utf8(&data[..eol]).ok()?;
        let size = usize::from_str_radix(size_str.split(';').next()?.trim(), 16).ok()?;
        data = &data[eol + 2..];
        if size == 0 {
            return Some(out);
        }
        out.extend_from_slice(data.get(..size)?);
        data = data.get(size + 2..)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        let b = normalize_relay_url("wss://rc-relay.codext.de/").unwrap();
        assert_eq!(b.as_str(), "wss://rc-relay.codext.de/");
        assert_eq!(
            endpoint(&b, "/v1/host", &[("id", "123456789")]).as_str(),
            "wss://rc-relay.codext.de/v1/host?id=123456789"
        );
        let b = normalize_relay_url("http://127.0.0.1:8080").unwrap();
        assert_eq!(
            endpoint(&b, "/v1/health", &[]).as_str(),
            "ws://127.0.0.1:8080/v1/health"
        );
        let b = normalize_relay_url("relay.example.com/base/").unwrap();
        assert_eq!(
            endpoint(&b, "/v1/connect", &[("id", "1"), ("name", "Dan's Mac")]).as_str(),
            "wss://relay.example.com/base/v1/connect?id=1&name=Dan%27s+Mac"
        );
        assert!(normalize_relay_url("ftp://x").is_err());
    }

    #[test]
    fn http_parsing() {
        let r = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\n\r\n{\"ok\":true}";
        assert_eq!(
            parse_http_response(r).unwrap(),
            (200, b"{\"ok\":true}".to_vec())
        );
        let r = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\n{\"ok\r\n7\r\n\":true}\r\n0\r\n\r\n";
        assert_eq!(
            parse_http_response(r).unwrap(),
            (200, b"{\"ok\":true}".to_vec())
        );
        let r = b"HTTP/1.1 404 Not Found\r\n\r\n";
        assert_eq!(parse_http_response(r).unwrap().0, 404);
        assert!(parse_http_response(b"garbage").is_err());
        assert!(
            parse_http_response(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n")
                .is_err()
        );
    }
}
