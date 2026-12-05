//! Standalone RemoteControl relay: the same protocol as the Cloudflare Worker in `relay/`
//! (`docs/PROTOCOL.md`, section 1), for self-hosting.
//!
//! ```no_run
//! # async fn run() -> std::io::Result<()> {
//! let relay = rc_relay::start(rc_relay::Config::ephemeral()).await?;
//! println!("relay at {}", relay.url());
//! relay.shutdown().await;
//! # Ok(()) }
//! ```

mod hub;
mod limits;
mod store;

pub use limits::Limits;

use std::collections::HashSet;
use std::convert::Infallible;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::header::{self, HeaderMap, HeaderValue};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use rc_proto::relay::{PATH_ACCEPT, PATH_CONNECT, PATH_HEALTH, PATH_HOST, PATH_PRESENCE};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};
use tokio::task::JoinHandle;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};

use crate::hub::{Hub, MAX_FRAME, Viewer};
use crate::limits::{IpSlots, Kind, RateLimiter, Slot, rate_key};
use crate::store::Store;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const MAX_IDS: usize = 100;

#[derive(Clone, Debug)]
pub struct Config {
    /// Address to listen on. Port 0 picks a free port (see [`RelayHandle::local_addr`]).
    pub bind: SocketAddr,
    /// Directory for `relay.json` (id -> public key, last_seen). Required unless `ephemeral`.
    pub data_dir: Option<PathBuf>,
    /// Keep ids in memory only. After a restart anyone can claim them again, so this is for tests.
    pub ephemeral: bool,
    /// PEM certificate chain and private key; serves `wss://` directly when set.
    pub tls: Option<TlsFiles>,
    /// Rate-limit by the last `X-Forwarded-For` entry instead of the TCP peer. Only enable behind a reverse
    /// proxy that sets it.
    pub trust_proxy: bool,
    /// The `<relay-host>` signatures are checked against, when a proxy changes the `Host` header. Default: the
    /// `Host` header, lowercase, without `:80`/`:443`.
    pub public_host: Option<String>,
    /// Time a host control socket has to authenticate (protocol: 10 s).
    pub auth_timeout: Duration,
    /// Time a host has to accept a viewer (protocol: 20 s).
    pub session_timeout: Duration,
    pub limits: Limits,
}

#[derive(Clone, Debug)]
pub struct TlsFiles {
    pub cert: PathBuf,
    pub key: PathBuf,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            bind: SocketAddr::from(([0, 0, 0, 0], 8080)),
            data_dir: None,
            ephemeral: false,
            tls: None,
            trust_proxy: false,
            public_host: None,
            auth_timeout: Duration::from_secs(10),
            session_timeout: Duration::from_secs(20),
            limits: Limits::default(),
        }
    }
}

impl Config {
    /// In-memory relay on 127.0.0.1 with a free port and [`Limits::relaxed`], for tests.
    pub fn ephemeral() -> Self {
        Self {
            bind: SocketAddr::from(([127, 0, 0, 1], 0)),
            ephemeral: true,
            limits: Limits::relaxed(),
            ..Self::default()
        }
    }
}

/// A running relay. Dropping it stops the relay.
pub struct RelayHandle {
    addr: SocketAddr,
    tls: bool,
    stop: watch::Sender<bool>,
    task: Option<JoinHandle<()>>,
    background: [JoinHandle<()>; 2],
    store: Arc<Store>,
}

impl RelayHandle {
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// `ws://127.0.0.1:<port>` (or `wss://`), usable as the relay URL of a client.
    pub fn url(&self) -> String {
        let ip = match self.addr.ip() {
            IpAddr::V4(ip) if ip.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
            IpAddr::V6(ip) if ip.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
            ip => ip,
        };
        let scheme = if self.tls { "wss" } else { "ws" };
        format!("{scheme}://{}", SocketAddr::new(ip, self.addr.port()))
    }

    /// Stops accepting, closes all sockets (1001) and writes the store.
    pub async fn shutdown(mut self) {
        let _ = self.stop.send(true);
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
        self.background.iter().for_each(JoinHandle::abort);
        if let Err(e) = self.store.flush().await {
            tracing::error!("writing the relay store failed: {e}");
        }
    }
}

impl Drop for RelayHandle {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
        self.background.iter().for_each(JoinHandle::abort);
    }
}

/// Binds and starts the relay in the background.
pub async fn start(config: Config) -> io::Result<RelayHandle> {
    if config.data_dir.is_none() && !config.ephemeral {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "no data directory: ids would be lost on restart and could be claimed by anyone (set data_dir, or ephemeral for tests)",
        ));
    }
    let store = Store::open(config.data_dir.as_deref())?;
    let tls = config.tls.as_ref().map(load_tls).transpose()?;
    let listener = TcpListener::bind(config.bind).await?;
    let addr = listener.local_addr()?;
    let (stop, stop_rx) = watch::channel(false);
    let limiter = Arc::new(RateLimiter::new(config.limits.clone()));
    let hub = Arc::new(Hub::new(
        store.clone(),
        limiter.clone(),
        config.auth_timeout,
        config.session_timeout,
        config.limits.linger,
        stop_rx.clone(),
    ));
    let server = Server {
        hub,
        limiter: limiter.clone(),
        slots: IpSlots::new(config.limits.sockets_per_ip),
        trust_proxy: config.trust_proxy,
        public_host: config.public_host.map(|h| h.to_ascii_lowercase()),
    };
    let connections = Arc::new(Semaphore::new(config.limits.max_connections));
    let task = tokio::spawn(accept_loop(
        listener,
        tls.clone(),
        Arc::new(server),
        connections,
        stop_rx,
    ));
    let flusher = tokio::spawn(store.clone().run_flusher());
    let sweeper = tokio::spawn(async move {
        let mut every = tokio::time::interval(Duration::from_secs(60));
        loop {
            every.tick().await;
            limiter.sweep();
        }
    });
    tracing::info!(
        "rc-relay {VERSION} listening on {}://{addr}",
        if tls.is_some() { "wss" } else { "ws" }
    );
    Ok(RelayHandle {
        addr,
        tls: tls.is_some(),
        stop,
        task: Some(task),
        background: [flusher, sweeper],
        store,
    })
}

/// Runs the relay until Ctrl-C or SIGTERM, then shuts down cleanly.
pub async fn serve(config: Config) -> io::Result<()> {
    let relay = start(config).await?;
    shutdown_signal().await;
    tracing::info!("shutting down");
    relay.shutdown().await;
    Ok(())
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = term.recv() => {}
                }
            }
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}

#[cfg(feature = "tls")]
type TlsAcceptor = tokio_rustls::TlsAcceptor;
#[cfg(not(feature = "tls"))]
#[derive(Clone)]
enum TlsAcceptor {}

#[cfg(not(feature = "tls"))]
fn load_tls(_: &TlsFiles) -> io::Result<TlsAcceptor> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "rc-relay was built without the tls feature",
    ))
}

#[cfg(feature = "tls")]
fn load_tls(files: &TlsFiles) -> io::Result<TlsAcceptor> {
    use tokio_rustls::rustls::ServerConfig;
    use tokio_rustls::rustls::crypto::{CryptoProvider, ring};
    use tokio_rustls::rustls::pki_types::pem::PemObject;
    use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer};

    let bad = |what: &str, e: &dyn std::fmt::Display| {
        io::Error::new(io::ErrorKind::InvalidInput, format!("{what}: {e}"))
    };
    let certs = CertificateDer::pem_file_iter(&files.cert)
        .and_then(|it| it.collect::<Result<Vec<_>, _>>())
        .map_err(|e| bad(&files.cert.display().to_string(), &e))?;
    let key = PrivateKeyDer::from_pem_file(&files.key)
        .map_err(|e| bad(&files.key.display().to_string(), &e))?;
    #[allow(deprecated)]
    let provider = CryptoProvider::get_default()
        .cloned()
        .unwrap_or_else(|| Arc::new(ring::default_provider()));
    let mut cfg = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| bad("tls", &e))?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|e| bad("tls", &e))?;
    cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(tokio_rustls::TlsAcceptor::from(Arc::new(cfg)))
}

struct Server {
    hub: Arc<Hub>,
    limiter: Arc<RateLimiter>,
    slots: Arc<IpSlots>,
    trust_proxy: bool,
    public_host: Option<String>,
}

/// What a connection holds while it is open, including its upgraded WebSocket.
type Permit = Arc<OwnedSemaphorePermit>;

async fn accept_loop(
    listener: TcpListener,
    tls: Option<TlsAcceptor>,
    server: Arc<Server>,
    connections: Arc<Semaphore>,
    mut stop: watch::Receiver<bool>,
) {
    loop {
        let (stream, peer) = tokio::select! {
            r = listener.accept() => match r {
                Ok(c) => c,
                Err(e) => {
                    // Usually out of file descriptors; back off instead of spinning.
                    tracing::warn!("accept failed: {e}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            },
            _ = stop.changed() => return,
        };
        // Over the connection limit: drop it right away.
        let Ok(permit) = connections.clone().try_acquire_owned() else {
            continue;
        };
        let permit = Arc::new(permit);
        tune(&stream);
        let server = server.clone();
        let tls = tls.clone();
        let stop = stop.clone();
        tokio::spawn(async move {
            match tls {
                #[cfg(feature = "tls")]
                Some(tls) => {
                    if let Ok(Ok(s)) =
                        tokio::time::timeout(Duration::from_secs(10), tls.accept(stream)).await
                    {
                        serve_http(s, peer, server, permit, stop).await;
                    }
                }
                #[cfg(not(feature = "tls"))]
                Some(never) => match never {},
                None => serve_http(stream, peer, server, permit, stop).await,
            }
        });
    }
}

fn tune(stream: &TcpStream) {
    let _ = stream.set_nodelay(true);
    let keepalive = socket2::TcpKeepalive::new()
        .with_time(Duration::from_secs(60))
        .with_interval(Duration::from_secs(15));
    let _ = socket2::SockRef::from(stream).set_tcp_keepalive(&keepalive);
}

async fn serve_http<I>(
    io: I,
    peer: SocketAddr,
    server: Arc<Server>,
    permit: Permit,
    mut stop: watch::Receiver<bool>,
) where
    I: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let svc = service_fn(move |req| {
        let server = server.clone();
        let permit = permit.clone();
        async move { Ok::<_, Infallible>(server.handle(req, peer, permit)) }
    });
    let conn = http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(Duration::from_secs(15))
        .serve_connection(TokioIo::new(io), svc)
        .with_upgrades();
    tokio::pin!(conn);
    tokio::select! {
        _ = conn.as_mut() => {}
        _ = stop.changed() => {
            conn.as_mut().graceful_shutdown();
            let _ = tokio::time::timeout(Duration::from_secs(5), conn).await;
        }
    }
}

type Body = Full<Bytes>;

enum Route {
    Host {
        id: String,
        ip: IpAddr,
        relay_host: String,
    },
    Connect(Viewer),
    Accept {
        id: String,
        sid: String,
        sig: String,
        relay_host: String,
    },
    Refuse(&'static str, u16),
}

impl Server {
    fn handle(&self, req: Request<Incoming>, peer: SocketAddr, permit: Permit) -> Response<Body> {
        if req.method() == Method::OPTIONS {
            return cors(Response::builder().status(StatusCode::NO_CONTENT))
                .body(Body::default())
                .unwrap();
        }
        if req.method() != Method::GET {
            return not_found();
        }
        let path = req.uri().path();
        if path == PATH_HEALTH {
            return json(
                StatusCode::OK,
                &serde_json::json!({ "ok": true, "version": VERSION }),
            );
        }
        if ![PATH_PRESENCE, PATH_HOST, PATH_CONNECT, PATH_ACCEPT].contains(&path) {
            return not_found();
        }
        // Native clients send no Origin; refusing it keeps web pages from using their visitors' browsers.
        if req.headers().contains_key(header::ORIGIN) {
            return status(StatusCode::FORBIDDEN);
        }
        let ip = rate_key(self.client_ip(req.headers(), peer));
        if path == PATH_PRESENCE {
            if !self.limiter.take(Kind::Presence, ip) {
                return json(
                    StatusCode::TOO_MANY_REQUESTS,
                    &serde_json::json!({ "error": "rate_limited" }),
                );
            }
            return self.presence(req.uri().query().unwrap_or(""));
        }
        self.websocket(req, ip, permit)
    }

    fn presence(&self, query: &str) -> Response<Body> {
        let raw = param(query, "ids").unwrap_or_default();
        let mut seen = HashSet::new();
        let mut ids: Vec<String> = Vec::new();
        for id in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if seen.insert(id) {
                if ids.len() == MAX_IDS {
                    return json(
                        StatusCode::BAD_REQUEST,
                        &serde_json::json!({ "error": "too_many_ids" }),
                    );
                }
                ids.push(id.to_owned());
            }
        }
        let body: serde_json::Map<String, serde_json::Value> = ids
            .into_iter()
            .map(|id| {
                let p = if rc_proto::id::normalize_id(&id).as_deref() == Some(id.as_str()) {
                    self.hub.presence(&id)
                } else {
                    rc_proto::relay::Presence {
                        online: false,
                        last_seen: None,
                    }
                };
                (id, serde_json::to_value(p).expect("presence serializes"))
            })
            .collect();
        json(StatusCode::OK, &body)
    }

    fn websocket(&self, mut req: Request<Incoming>, ip: IpAddr, permit: Permit) -> Response<Body> {
        let h = req.headers();
        let upgrade = h
            .get(header::UPGRADE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
        let connection = h
            .get(header::CONNECTION)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| {
                v.split(',')
                    .any(|t| t.trim().eq_ignore_ascii_case("upgrade"))
            });
        if !upgrade || !connection {
            return Response::builder()
                .status(StatusCode::UPGRADE_REQUIRED)
                .header(header::UPGRADE, "websocket")
                .body(Body::from("expected a WebSocket upgrade"))
                .unwrap();
        }
        if h.get(header::SEC_WEBSOCKET_VERSION)
            .is_none_or(|v| v != "13")
        {
            return Response::builder()
                .status(StatusCode::UPGRADE_REQUIRED)
                .header(header::SEC_WEBSOCKET_VERSION, "13")
                .body(Body::default())
                .unwrap();
        }
        let Some(key) = h.get(header::SEC_WEBSOCKET_KEY) else {
            return Response::builder()
                .status(StatusCode::BAD_REQUEST)
                .body(Body::default())
                .unwrap();
        };
        let accept = derive_accept_key(key.as_bytes());
        let Some(slot) = self.slots.acquire(ip) else {
            return status(StatusCode::TOO_MANY_REQUESTS);
        };
        let route = self.route(req.uri().path(), req.uri().query().unwrap_or(""), h, ip);

        let on_upgrade = hyper::upgrade::on(&mut req);
        let hub = self.hub.clone();
        tokio::spawn(async move {
            let _held: (Slot, Permit) = (slot, permit);
            let Ok(upgraded) = on_upgrade.await else {
                return;
            };
            let ws = WebSocketStream::from_raw_socket(
                TokioIo::new(upgraded),
                Role::Server,
                Some(ws_config()),
            )
            .await;
            match route {
                Route::Host { id, ip, relay_host } => hub.host(ws, id, ip, relay_host).await,
                Route::Connect(v) => hub.viewer(ws, v).await,
                Route::Accept {
                    id,
                    sid,
                    sig,
                    relay_host,
                } => hub.accept(ws, id, sid, sig, relay_host).await,
                Route::Refuse(code, close_code) => hub.refuse(ws, code, close_code).await,
            }
        });

        Response::builder()
            .status(StatusCode::SWITCHING_PROTOCOLS)
            .header(header::CONNECTION, "upgrade")
            .header(header::UPGRADE, "websocket")
            .header(header::SEC_WEBSOCKET_ACCEPT, accept)
            .body(Body::default())
            .unwrap()
    }

    fn route(&self, path: &str, query: &str, headers: &HeaderMap, ip: IpAddr) -> Route {
        let kind = if path == PATH_CONNECT {
            Kind::Connect
        } else {
            Kind::Socket
        };
        if !self.limiter.take(kind, ip) {
            return Route::Refuse("rate_limited", rc_proto::relay::close::RATE_LIMITED);
        }
        let id = param(query, "id").unwrap_or_default();
        if rc_proto::id::normalize_id(&id).as_deref() != Some(id.as_str()) {
            return Route::Refuse("bad_request", rc_proto::relay::close::BAD_REQUEST);
        }
        match path {
            PATH_HOST => Route::Host {
                id,
                ip,
                relay_host: self.relay_host(headers),
            },
            PATH_CONNECT => Route::Connect(Viewer {
                id,
                name: param(query, "name").unwrap_or_default(),
                os: param(query, "os").unwrap_or_default(),
                ip,
            }),
            _ => Route::Accept {
                id,
                sid: param(query, "sid").unwrap_or_default(),
                sig: param(query, "sig").unwrap_or_default(),
                relay_host: self.relay_host(headers),
            },
        }
    }

    /// The `<relay-host>` signatures are checked against: `public_host`, else the `Host` header, lowercase,
    /// without `:80` / `:443`.
    fn relay_host(&self, headers: &HeaderMap) -> String {
        if let Some(h) = &self.public_host {
            return h.clone();
        }
        let host = headers
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        match host
            .strip_suffix(":443")
            .or_else(|| host.strip_suffix(":80"))
        {
            Some(h) => h.to_owned(),
            None => host,
        }
    }

    /// Behind a trusted reverse proxy: the last `X-Forwarded-For` entry, the address the proxy itself saw.
    /// Entries before it come from the client and can be forged.
    fn client_ip(&self, headers: &HeaderMap, peer: SocketAddr) -> IpAddr {
        if self.trust_proxy {
            let last = headers
                .get_all("x-forwarded-for")
                .iter()
                .filter_map(|v| v.to_str().ok())
                .flat_map(|v| v.split(','))
                .next_back();
            if let Some(ip) = last.and_then(|v| v.trim().parse().ok()) {
                return ip;
            }
        }
        peer.ip()
    }
}

fn ws_config() -> WebSocketConfig {
    // Bigger frames are refused (4006) as soon as their header is read.
    WebSocketConfig::default()
        .max_message_size(Some(MAX_FRAME))
        .max_frame_size(Some(MAX_FRAME))
}

fn param(query: &str, name: &str) -> Option<String> {
    url::form_urlencoded::parse(query.as_bytes())
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.into_owned())
}

fn cors(b: hyper::http::response::Builder) -> hyper::http::response::Builder {
    b.header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(header::ACCESS_CONTROL_ALLOW_METHODS, "GET, OPTIONS")
        .header(header::ACCESS_CONTROL_ALLOW_HEADERS, "*")
        .header(header::ACCESS_CONTROL_MAX_AGE, "86400")
}

fn json(status: StatusCode, body: &impl serde::Serialize) -> Response<Body> {
    cors(Response::builder().status(status))
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))
        .body(Body::from(
            serde_json::to_vec(body).expect("json serializes"),
        ))
        .unwrap()
}

fn not_found() -> Response<Body> {
    status(StatusCode::NOT_FOUND)
}

fn status(code: StatusCode) -> Response<Body> {
    cors(Response::builder().status(code))
        .body(Body::default())
        .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn params() {
        assert_eq!(
            param("id=1&name=Anna%27s+PC", "name").as_deref(),
            Some("Anna's PC")
        );
        assert_eq!(param("id=1", "name"), None);
    }
}
