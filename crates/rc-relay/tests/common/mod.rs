//! Test client for the relay protocol. Runs against an in-process `rc_relay` server, or against any relay
//! when `RC_RELAY_URL` is set (e.g. `RC_RELAY_URL=wss://rc-relay.codext.de`).

#![allow(dead_code)]

use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use bytes::Bytes;
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use http_body_util::{BodyExt, Empty};
use hyper_util::rt::TokioIo;
use rc_proto::IdentityKey;
use rc_proto::keys::{relay_accept_message, relay_auth_message};
use rc_proto::relay::{ClientMsg, ServerMsg};
use rustls::pki_types::{CertificateDer, ServerName};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::{Connector, MaybeTlsStream, WebSocketStream};

pub const MAX_FRAME: usize = 256 * 1024;
pub const WAIT: Duration = Duration::from_secs(30);

pub struct Relay {
    pub url: String,
    /// In-process server: timeouts are short and `X-Forwarded-For` is trusted.
    pub local: Option<rc_relay::RelayHandle>,
    pub auth_timeout: Duration,
    pub session_timeout: Duration,
    tls: Arc<rustls::ClientConfig>,
}

impl Relay {
    pub fn is_local(&self) -> bool {
        self.local.is_some()
    }
}

pub fn client_tls(extra_root: Option<CertificateDer<'static>>) -> Arc<rustls::ClientConfig> {
    let mut roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    if let Some(root) = extra_root {
        roots.add(root).unwrap();
    }
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    Arc::new(
        rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth(),
    )
}

/// The in-process relay: production limits, short timeouts and linger, `X-Forwarded-For` trusted.
pub fn local_config() -> rc_relay::Config {
    rc_relay::Config {
        trust_proxy: true,
        auth_timeout: Duration::from_millis(1500),
        session_timeout: Duration::from_millis(2000),
        limits: rc_relay::Limits {
            linger: Duration::from_millis(50),
            ..rc_relay::Limits::default()
        },
        ..rc_relay::Config::ephemeral()
    }
}

/// The relay under test: `RC_RELAY_URL`, or a fresh in-process server.
pub async fn relay() -> Relay {
    match std::env::var("RC_RELAY_URL").ok().filter(|u| !u.is_empty()) {
        Some(url) => Relay {
            url: url.trim_end_matches('/').to_owned(),
            local: None,
            auth_timeout: Duration::from_secs(10),
            session_timeout: Duration::from_secs(20),
            tls: client_tls(None),
        },
        None => start(local_config(), None).await,
    }
}

pub async fn start(config: rc_relay::Config, root: Option<CertificateDer<'static>>) -> Relay {
    let (auth_timeout, session_timeout) = (config.auth_timeout, config.session_timeout);
    let handle = rc_relay::start(config).await.expect("relay starts");
    Relay {
        url: handle.url(),
        local: Some(handle),
        auth_timeout,
        session_timeout,
        tls: client_tls(root),
    }
}

pub fn new_id() -> String {
    rc_proto::id::generate_id()
}

type Stream = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub struct Client {
    pub ws: Stream,
}

pub struct Closed {
    pub code: u16,
    pub reason: String,
}

impl Client {
    pub async fn open(relay: &Relay, path: &str) -> Client {
        Self::open_with(relay, path, None).await
    }

    /// Opens a socket as if from `ip` (only honoured by the in-process relay, which trusts `X-Forwarded-For`).
    pub async fn open_with(relay: &Relay, path: &str, ip: Option<&str>) -> Client {
        let headers: Vec<(&str, &str)> = ip.map(|ip| ("x-forwarded-for", ip)).into_iter().collect();
        match Self::try_open(relay, path, &headers).await {
            Ok(c) => c,
            Err(status) => panic!("upgrade refused with {status}"),
        }
    }

    /// Opens a socket with extra request headers; `Err(status)` when the relay refuses the upgrade.
    pub async fn try_open(
        relay: &Relay,
        path: &str,
        headers: &[(&str, &str)],
    ) -> Result<Client, u16> {
        let mut req = format!("{}{path}", relay.url)
            .into_client_request()
            .unwrap();
        for (k, v) in headers {
            req.headers_mut().insert(
                tokio_tungstenite::tungstenite::http::HeaderName::from_bytes(k.as_bytes()).unwrap(),
                HeaderValue::from_str(v).unwrap(),
            );
        }
        let config = WebSocketConfig::default()
            .max_message_size(Some(64 << 20))
            .max_frame_size(Some(64 << 20));
        let connector = Connector::Rustls(relay.tls.clone());
        let connected = tokio::time::timeout(
            WAIT,
            tokio_tungstenite::connect_async_tls_with_config(
                req,
                Some(config),
                true,
                Some(connector),
            ),
        )
        .await
        .expect("connect timed out");
        match connected {
            Ok((ws, resp)) => {
                assert_eq!(resp.status(), 101);
                Ok(Client { ws })
            }
            Err(tungstenite::Error::Http(resp)) => Err(resp.status().as_u16()),
            Err(e) => panic!("connect: {e}"),
        }
    }

    /// Next text or binary message. Panics on close, error or timeout.
    pub async fn next(&mut self) -> Message {
        loop {
            match tokio::time::timeout(WAIT, self.ws.next())
                .await
                .expect("no message in time")
            {
                Some(Ok(m @ (Message::Text(_) | Message::Binary(_)))) => return m,
                Some(Ok(Message::Close(c))) => panic!("unexpected close {c:?}"),
                Some(Ok(_)) => {}
                Some(Err(e)) => panic!("socket error {e}"),
                None => panic!("socket ended"),
            }
        }
    }

    pub async fn msg(&mut self) -> ServerMsg {
        match self.next().await {
            Message::Text(t) => {
                serde_json::from_str(&t).unwrap_or_else(|e| panic!("bad server message {t}: {e}"))
            }
            m => panic!("expected text, got {m:?}"),
        }
    }

    pub async fn binary(&mut self) -> Bytes {
        match self.next().await {
            Message::Binary(b) => b,
            m => panic!("expected binary, got {m:?}"),
        }
    }

    /// Reads until the relay closes the socket, skipping other messages.
    pub async fn closed(&mut self) -> Closed {
        loop {
            match tokio::time::timeout(WAIT, self.ws.next())
                .await
                .expect("not closed in time")
            {
                Some(Ok(Message::Close(Some(f)))) => {
                    return Closed {
                        code: f.code.into(),
                        reason: f.reason.to_string(),
                    };
                }
                Some(Ok(Message::Close(None))) => {
                    return Closed {
                        code: 1005,
                        reason: String::new(),
                    };
                }
                Some(Ok(_)) => {}
                Some(Err(tungstenite::Error::ConnectionClosed)) | None => {
                    panic!("closed without a close frame")
                }
                Some(Err(e)) => panic!("socket error {e}"),
            }
        }
    }

    pub async fn expect_error(&mut self, code: &str, close_code: u16) {
        assert_eq!(
            self.msg().await,
            ServerMsg::Error {
                code: code.into(),
                message: None
            }
        );
        let c = self.closed().await;
        assert_eq!(c.code, close_code, "close code (reason {:?})", c.reason);
    }

    pub async fn text(&mut self, s: impl Into<String>) {
        self.ws.send(Message::text(s.into())).await.unwrap();
    }

    pub async fn send(&mut self, m: &ClientMsg) {
        self.text(serde_json::to_string(m).unwrap()).await;
    }

    pub async fn binary_send(&mut self, b: impl Into<Bytes>) {
        self.ws.send(Message::Binary(b.into())).await.unwrap();
    }

    pub async fn close(mut self) {
        let _ = self.ws.close(None).await;
        let _ = tokio::time::timeout(Duration::from_secs(2), async {
            while self.ws.next().await.is_some() {}
        })
        .await;
    }

    pub fn split(self) -> (SplitSink<Stream, Message>, SplitStream<Stream>) {
        self.ws.split()
    }
}

/// The `<relay-host>` of the relay URL, as clients compute it.
pub fn relay_host(relay: &Relay) -> String {
    let u = url::Url::parse(&relay.url).unwrap();
    rc_proto::keys::relay_host(u.host_str().unwrap(), u.port(), u.scheme() == "wss")
}

pub fn auth(relay: &Relay, id: &str, nonce: &str, key: &IdentityKey) -> ClientMsg {
    ClientMsg::Auth {
        key: key.public_b64(),
        sig: key.sign_b64(&relay_auth_message(&relay_host(relay), id, nonce)),
        name: "Test Host".into(),
        os: "linux".into(),
        ver: "2.0.0".into(),
    }
}

pub fn accept_sig(relay: &Relay, id: &str, sid: &str, key: &IdentityKey) -> String {
    URL_SAFE_NO_PAD.encode(key.sign(&relay_accept_message(&relay_host(relay), id, sid)))
}

pub async fn challenge(c: &mut Client) -> String {
    match c.msg().await {
        ServerMsg::Challenge { nonce } => nonce,
        m => panic!("expected challenge, got {m:?}"),
    }
}

/// Opens and authenticates a host control socket; returns it and `claimed`.
pub async fn host_online(relay: &Relay, id: &str, key: &IdentityKey) -> (Client, bool) {
    let mut host = Client::open(relay, &format!("/v1/host?id={id}")).await;
    let nonce = challenge(&mut host).await;
    host.send(&auth(relay, id, &nonce, key)).await;
    match host.msg().await {
        ServerMsg::Ok { claimed } => (host, claimed),
        m => panic!("expected ok, got {m:?}"),
    }
}

pub async fn wait_sid(viewer: &mut Client) -> String {
    match viewer.msg().await {
        ServerMsg::Waiting { sid } => sid,
        m => panic!("expected waiting, got {m:?}"),
    }
}

pub async fn incoming(host: &mut Client) -> (String, String, String, Option<String>) {
    match host.msg().await {
        ServerMsg::Incoming {
            sid,
            name,
            os,
            country,
        } => (sid, name, os, country),
        m => panic!("expected incoming, got {m:?}"),
    }
}

/// A viewer connects and the host accepts: returns (viewer, host session).
pub async fn pair(
    relay: &Relay,
    id: &str,
    key: &IdentityKey,
    host: &mut Client,
) -> (Client, Client) {
    let mut viewer = Client::open(
        relay,
        &format!("/v1/connect?id={id}&name=Viewer&os=windows"),
    )
    .await;
    let sid = wait_sid(&mut viewer).await;
    let (sid2, ..) = incoming(host).await;
    assert_eq!(sid, sid2);
    let mut hs = Client::open(
        relay,
        &format!(
            "/v1/accept?id={id}&sid={sid}&sig={}",
            accept_sig(relay, id, &sid, key)
        ),
    )
    .await;
    assert_eq!(hs.msg().await, ServerMsg::Paired);
    assert_eq!(viewer.msg().await, ServerMsg::Paired);
    (viewer, hs)
}

pub struct HttpResponse {
    pub status: u16,
    pub headers: hyper::HeaderMap,
    pub body: Vec<u8>,
}

/// Plain HTTP/1.1 request against the relay (`ws://` -> http, `wss://` -> https).
pub async fn http(relay: &Relay, method: &str, path: &str) -> HttpResponse {
    http_with(relay, method, path, &[]).await
}

pub async fn http_with(
    relay: &Relay,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
) -> HttpResponse {
    let url = url::Url::parse(&relay.url).unwrap();
    let tls = url.scheme() == "wss";
    let host = url.host_str().unwrap().to_owned();
    let port = url.port_or_known_default().unwrap();
    let tcp = TcpStream::connect((host.as_str(), port)).await.unwrap();
    let mut req = hyper::Request::builder()
        .method(method)
        .uri(path)
        .header("host", url.authority());
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let req = req.body(Empty::<Bytes>::new()).unwrap();
    let resp = if tls {
        let name = ServerName::try_from(host.clone()).unwrap();
        let stream = tokio_rustls::TlsConnector::from(relay.tls.clone())
            .connect(name, tcp)
            .await
            .unwrap();
        send(TokioIo::new(stream), req).await
    } else {
        send(TokioIo::new(tcp), req).await
    };
    let status = resp.status().as_u16();
    let headers = resp.headers().clone();
    let body = resp
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .to_vec();
    HttpResponse {
        status,
        headers,
        body,
    }
}

async fn send<T>(io: T, req: hyper::Request<Empty<Bytes>>) -> hyper::Response<hyper::body::Incoming>
where
    T: hyper::rt::Read + hyper::rt::Write + Unpin + Send + 'static,
{
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io).await.unwrap();
    tokio::spawn(conn);
    sender.send_request(req).await.unwrap()
}
