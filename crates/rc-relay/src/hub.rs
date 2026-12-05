//! Relay state and the three WebSocket roles: host control, viewer session, host session.

use std::collections::HashMap;
use std::future::Future;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::alphabet;
use base64::engine::general_purpose::STANDARD as B64;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use bytes::Bytes;
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use hyper::upgrade::Upgraded;
use hyper_util::rt::TokioIo;
use parking_lot::Mutex;
use rc_proto::keys::{relay_accept_message, relay_auth_message, verify};
use rc_proto::relay::{ClientMsg, ServerMsg, close};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::{Sleep, sleep, timeout, timeout_at};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::{self, Message, Utf8Bytes};

use crate::limits::{Kind, RateLimiter};
use crate::store::{Claim, Store};

pub(crate) type Ws = WebSocketStream<TokioIo<Upgraded>>;
type Outbox = mpsc::Sender<Message>;

/// Largest frame the relay forwards; bigger ones close the socket with 4006.
pub const MAX_FRAME: usize = 256 * 1024;
const MAX_NAME: usize = 64;
const MAX_OS: usize = 32;

/// Viewers waiting for one host at a time.
const MAX_PENDING: usize = 10;
const RATE_WINDOW: Duration = Duration::from_secs(60);
/// Connects from one IP to one id per minute.
const RATE_PER_IP: usize = 10;
/// Bound of the per-id log; when exceeded the oldest entries go.
const RATE_LOG: usize = 200;

/// Frames queued per socket before the sender has to wait (backpressure to the other side).
const OUTBOX: usize = 32;
/// How long a client gets to answer our close frame.
const CLOSE_GRACE: Duration = Duration::from_secs(3);
/// A write that makes no progress for this long drops the connection.
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);

const PING: &str = r#"{"t":"ping"}"#;
const PONG: &str = r#"{"t":"pong"}"#;
const PAIRED: &str = r#"{"t":"paired"}"#;

const B64_ANY: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new()
        .with_decode_padding_mode(DecodePaddingMode::Indifferent)
        .with_decode_allow_trailing_bits(true),
);
const B64URL_ANY: GeneralPurpose = GeneralPurpose::new(
    &alphabet::URL_SAFE,
    GeneralPurposeConfig::new()
        .with_decode_padding_mode(DecodePaddingMode::Indifferent)
        .with_decode_allow_trailing_bits(true),
);

pub(crate) struct Hub {
    store: Arc<Store>,
    limiter: Arc<RateLimiter>,
    auth_timeout: Duration,
    session_timeout: Duration,
    linger: Duration,
    devices: Mutex<HashMap<String, Device>>,
    next_conn: AtomicU64,
    shutdown: watch::Receiver<bool>,
}

#[derive(Default)]
struct Device {
    /// The authenticated control socket: connection number and its outbox.
    control: Option<(u64, Outbox)>,
    pending: HashMap<String, Pending>,
    /// Accepted connects of the last minute, by rate-limit address.
    rate: Vec<(Instant, IpAddr)>,
}

struct Pending {
    viewer: Outbox,
    pair: oneshot::Sender<Outbox>,
    deadline: Instant,
}

impl Device {
    fn admit(&mut self, ip: IpAddr, now: Instant) -> bool {
        self.rate
            .retain(|(t, _)| now.duration_since(*t) < RATE_WINDOW);
        if self.pending.len() >= MAX_PENDING
            || self.rate.iter().filter(|(_, a)| *a == ip).count() >= RATE_PER_IP
        {
            return false;
        }
        if self.rate.len() >= RATE_LOG {
            self.rate.remove(0);
        }
        self.rate.push((now, ip));
        true
    }

    fn idle(&self) -> bool {
        self.control.is_none() && self.pending.is_empty()
    }
}

pub(crate) struct Viewer {
    pub id: String,
    pub name: String,
    pub os: String,
    pub ip: IpAddr,
}

impl Hub {
    pub fn new(
        store: Arc<Store>,
        limiter: Arc<RateLimiter>,
        auth_timeout: Duration,
        session_timeout: Duration,
        linger: Duration,
        shutdown: watch::Receiver<bool>,
    ) -> Self {
        Self {
            store,
            limiter,
            auth_timeout,
            session_timeout,
            linger,
            devices: Mutex::new(HashMap::new()),
            next_conn: AtomicU64::new(1),
            shutdown,
        }
    }

    pub fn presence(&self, id: &str) -> rc_proto::relay::Presence {
        let online = self
            .devices
            .lock()
            .get(id)
            .is_some_and(|d| d.control.is_some());
        let last_seen = self.store.last_seen(id);
        rc_proto::relay::Presence { online, last_seen }
    }

    fn conn(&self, ws: Ws) -> Conn {
        Conn::new(ws, self.shutdown.clone())
    }

    /// Refuses a request before it got anywhere: waits [`Limits::linger`](crate::Limits), sends the error, closes.
    pub async fn refuse(&self, ws: Ws, code: &str, close_code: u16) {
        self.conn(ws).refuse(self.linger, code, close_code).await;
    }

    /// `/v1/host`: challenge, auth, then keep the control socket registered until it closes.
    pub async fn host(&self, ws: Ws, id: String, ip: IpAddr, relay_host: String) {
        let mut conn = self.conn(ws);
        let nonce = B64.encode(rand::random::<[u8; 32]>());
        conn.push(server_msg(&ServerMsg::Challenge {
            nonce: nonce.clone(),
        }));

        let deadline = tokio::time::Instant::now() + self.auth_timeout;
        let (key, sig) = loop {
            let msg = match timeout_at(deadline, conn.recv()).await {
                Err(_) => return conn.fail("bad_auth", close::BAD_AUTH).await,
                Ok(None) => return,
                Ok(Some(m)) => m,
            };
            match msg {
                In::TooLarge => return conn.close(close::BAD_REQUEST, "too_large").await,
                In::Binary(_) => {}
                In::Text(t) => match serde_json::from_str::<ClientMsg>(&t) {
                    Ok(ClientMsg::Auth { key, sig, .. }) => break (key, sig),
                    _ if is_ping(&t) => conn.push(Message::text(PONG)),
                    _ => return conn.refuse(self.linger, "bad_auth", close::BAD_AUTH).await,
                },
            }
        };

        let key = B64_ANY
            .decode(key)
            .ok()
            .and_then(|k| <[u8; 32]>::try_from(k).ok());
        let sig = B64_ANY.decode(sig).ok();
        let (Some(key), Some(sig)) = (key, sig) else {
            return conn.refuse(self.linger, "bad_auth", close::BAD_AUTH).await;
        };
        if !verify(&key, &relay_auth_message(&relay_host, &id, &nonce), &sig) {
            return conn.refuse(self.linger, "bad_auth", close::BAD_AUTH).await;
        }
        if self.store.get(&id).is_none() && !self.limiter.take(Kind::Claim, ip) {
            return conn
                .refuse(self.linger, "rate_limited", close::RATE_LIMITED)
                .await;
        }
        let claimed = match self.store.claim(&id, &B64.encode(key), now_ms()) {
            Claim::Taken => return conn.refuse(self.linger, "id_taken", close::ID_TAKEN).await,
            Claim::Known => false,
            Claim::Claimed(version) => {
                self.store.committed(version).await;
                true
            }
        };

        let me = self.next_conn.fetch_add(1, Ordering::Relaxed);
        {
            let mut devices = self.devices.lock();
            let dev = devices.entry(id.clone()).or_default();
            if let Some((_, old)) = dev.control.replace((me, conn.tx.clone())) {
                tokio::spawn(async move {
                    let _ = old.send(close_frame(close::REPLACED, "replaced")).await;
                });
            }
            // Under the lock, so `ok` is queued before any `incoming`.
            conn.push(server_msg(&ServerMsg::Ok { claimed }));
        }
        tracing::debug!(id, claimed, "host online");

        let end = loop {
            match conn.recv().await {
                None => break None,
                Some(In::TooLarge) => break Some((close::BAD_REQUEST, "too_large")),
                Some(In::Text(t)) if is_ping(&t) => conn.push(Message::text(PONG)),
                Some(_) => {}
            }
        };

        {
            let mut devices = self.devices.lock();
            if let Some(dev) = devices.get_mut(&id) {
                if dev.control.as_ref().is_some_and(|(c, _)| *c == me) {
                    dev.control = None;
                    dev.rate.clear();
                }
                if dev.idle() {
                    devices.remove(&id);
                }
            }
        }
        self.store.touch(&id, now_ms());
        tracing::debug!(id, "host offline");
        if let Some((code, reason)) = end {
            conn.close(code, reason).await;
        }
    }

    /// `/v1/connect`: tell the host, wait for it to accept, then forward.
    pub async fn viewer(&self, ws: Ws, v: Viewer) {
        let mut conn = self.conn(ws);
        let (pair_tx, mut pair_rx) = oneshot::channel();
        let admitted = {
            let mut devices = self.devices.lock();
            match devices.get_mut(&v.id) {
                Some(dev) if dev.control.is_some() => {
                    if dev.admit(v.ip, Instant::now()) {
                        let sid = loop {
                            let s = rc_proto::id::generate_sid();
                            if !dev.pending.contains_key(&s) {
                                break s;
                            }
                        };
                        let deadline = Instant::now() + self.session_timeout;
                        dev.pending.insert(
                            sid.clone(),
                            Pending {
                                viewer: conn.tx.clone(),
                                pair: pair_tx,
                                deadline,
                            },
                        );
                        conn.push(server_msg(&ServerMsg::Waiting { sid: sid.clone() }));
                        let incoming = ServerMsg::Incoming {
                            sid: sid.clone(),
                            name: truncate(&v.name, MAX_NAME),
                            os: truncate(&v.os, MAX_OS),
                            // Only the Cloudflare relay knows the viewer's country.
                            country: None,
                        };
                        if let Some((_, ctl)) = &dev.control {
                            let _ = ctl.try_send(server_msg(&incoming));
                        }
                        Ok(sid)
                    } else {
                        Err(("rate_limited", close::RATE_LIMITED))
                    }
                }
                _ => Err(("offline", close::OFFLINE)),
            }
        };
        let sid = match admitted {
            Ok(sid) => sid,
            Err(("offline", close_code)) => return conn.fail("offline", close_code).await,
            Err((code, close_code)) => return conn.refuse(self.linger, code, close_code).await,
        };

        let deadline = sleep(self.session_timeout);
        tokio::pin!(deadline);
        let mut expired = false;
        let peer = loop {
            tokio::select! {
                biased;
                r = &mut pair_rx => match r {
                    Ok(peer) => break peer,
                    Err(_) => return conn.fail("timeout", close::TIMEOUT).await,
                },
                _ = &mut deadline, if !expired => {
                    if self.remove_pending(&v.id, &sid) {
                        return conn.fail("timeout", close::TIMEOUT).await;
                    }
                    // An accept took the session just now; the pairing is on its way.
                    expired = true;
                }
                m = conn.recv() => match m {
                    None => {
                        self.remove_pending(&v.id, &sid);
                        return;
                    }
                    Some(In::TooLarge) => {
                        self.remove_pending(&v.id, &sid);
                        return conn.close(close::BAD_REQUEST, "too_large").await;
                    }
                    Some(In::Text(t)) if is_ping(&t) => conn.push(Message::text(PONG)),
                    Some(_) => {}
                },
            }
        };
        forward(conn, peer).await;
    }

    /// `/v1/accept`: the host joins a waiting viewer.
    pub async fn accept(&self, ws: Ws, id: String, sid: String, sig: String, relay_host: String) {
        let conn = self.conn(ws);
        let key = self
            .store
            .get(&id)
            .and_then(|r| B64_ANY.decode(r.key).ok())
            .and_then(|k| <[u8; 32]>::try_from(k).ok());
        let sig = B64URL_ANY.decode(sig).ok();
        let valid = match (key, sig) {
            (Some(key), Some(sig)) => {
                is_sid(&sid) && verify(&key, &relay_accept_message(&relay_host, &id, &sid), &sig)
            }
            _ => false,
        };
        if !valid {
            return conn.refuse(self.linger, "bad_auth", close::BAD_AUTH).await;
        }
        let pending = {
            let mut devices = self.devices.lock();
            let p = devices.get_mut(&id).and_then(|d| d.pending.remove(&sid));
            if devices.get(&id).is_some_and(Device::idle) {
                devices.remove(&id);
            }
            p
        };
        let Some(p) = pending else {
            return conn.refuse(self.linger, "bad_auth", close::BAD_AUTH).await;
        };
        // Dropping an expired entry makes the viewer time out.
        if p.deadline <= Instant::now() || p.pair.send(conn.tx.clone()).is_err() {
            return conn.refuse(self.linger, "bad_auth", close::BAD_AUTH).await;
        }
        conn.push(Message::text(PAIRED));
        let _ = p.viewer.send(Message::text(PAIRED)).await;
        forward(conn, p.viewer).await;
    }

    /// Removes a pending session; false if it was already taken by an accept.
    fn remove_pending(&self, id: &str, sid: &str) -> bool {
        let mut devices = self.devices.lock();
        let Some(dev) = devices.get_mut(id) else {
            return false;
        };
        let removed = dev.pending.remove(sid).is_some();
        if dev.idle() {
            devices.remove(id);
        }
        removed
    }
}

/// Forwards binary frames from `conn` to `peer` until either side goes.
async fn forward(mut conn: Conn, peer: Outbox) {
    let end = loop {
        match conn.recv().await {
            Some(In::Binary(b)) => {
                if peer.send(Message::Binary(b)).await.is_err() {
                    break Some((close::PEER_LEFT, "peer_left"));
                }
            }
            Some(In::Text(t)) if is_ping(&t) => conn.push(Message::text(PONG)),
            Some(In::Text(_)) => {}
            Some(In::TooLarge) => break Some((close::BAD_REQUEST, "too_large")),
            None => break None,
        }
    };
    let bye = close_frame(close::PEER_LEFT, "peer_left");
    if let Err(mpsc::error::TrySendError::Full(bye)) = peer.try_send(bye) {
        tokio::spawn(async move {
            let _ = peer.send(bye).await;
        });
    }
    if let Some((code, reason)) = end {
        conn.close(code, reason).await;
    }
}

enum In {
    Text(Utf8Bytes),
    Binary(Bytes),
    TooLarge,
}

/// One accepted WebSocket: the read half, and an outbox drained by its own writer task.
struct Conn {
    stream: SplitStream<Ws>,
    tx: Outbox,
    writer: Option<JoinHandle<()>>,
    grace: Option<Pin<Box<Sleep>>>,
    shutdown: watch::Receiver<bool>,
    /// The stream stopped inside an oversized frame; reading on would only parse its payload as garbage.
    unreadable: bool,
}

impl Conn {
    fn new(ws: Ws, shutdown: watch::Receiver<bool>) -> Self {
        let (sink, stream) = ws.split();
        let (tx, rx) = mpsc::channel(OUTBOX);
        let writer = tokio::spawn(write_loop(sink, rx, shutdown.clone()));
        Self {
            stream,
            tx,
            writer: Some(writer),
            grace: None,
            unreadable: false,
            shutdown,
        }
    }

    /// Queues a small control message; dropped if the client doesn't read.
    fn push(&self, m: Message) {
        let _ = self.tx.try_send(m);
    }

    /// The next text or binary message. `None` once the socket is closed or broken, shortly after the writer
    /// sent a close frame, or when the relay shuts down.
    async fn recv(&mut self) -> Option<In> {
        if *self.shutdown.borrow() {
            return None;
        }
        loop {
            tokio::select! {
                // After an oversized frame the socket stays open (unread) until the close frame had time to reach
                // the client; closing it with unread data would reset it and could swallow the close frame.
                m = self.stream.next(), if !self.unreadable => match m {
                    Some(Ok(Message::Binary(b))) if b.len() > MAX_FRAME => return Some(In::TooLarge),
                    Some(Ok(Message::Binary(b))) => return Some(In::Binary(b)),
                    Some(Ok(Message::Text(t))) if t.len() > MAX_FRAME => return Some(In::TooLarge),
                    Some(Ok(Message::Text(t))) => return Some(In::Text(t)),
                    Some(Ok(Message::Close(_))) | None => return None,
                    Some(Err(tungstenite::Error::Capacity(_))) => {
                        self.unreadable = true;
                        return Some(In::TooLarge);
                    }
                    Some(Err(_)) => return None,
                    Some(Ok(_)) => {}
                },
                _ = maybe(&mut self.writer) => {
                    self.writer = None;
                    self.grace = Some(Box::pin(sleep(CLOSE_GRACE)));
                }
                _ = maybe(&mut self.grace) => return None,
                _ = self.shutdown.changed() => return None,
            }
        }
    }

    /// [`Conn::fail`] after `linger`, so refusals can't be used to probe quickly.
    async fn refuse(self, linger: Duration, code: &str, close_code: u16) {
        sleep(linger).await;
        self.fail(code, close_code).await;
    }

    /// Sends `{"t":"error","code":code}`, closes with `close_code` and waits for the client to go.
    async fn fail(self, code: &str, close_code: u16) {
        let _ = self
            .tx
            .send(server_msg(&ServerMsg::Error {
                code: code.to_owned(),
                message: None,
            }))
            .await;
        self.close(close_code, code).await;
    }

    async fn close(mut self, code: u16, reason: &str) {
        let _ = self.tx.send(close_frame(code, reason)).await;
        let _ = timeout(WRITE_TIMEOUT + CLOSE_GRACE, async {
            while self.recv().await.is_some() {}
        })
        .await;
    }
}

async fn maybe<F: Future + Unpin>(f: &mut Option<F>) -> F::Output {
    match f {
        Some(f) => f.await,
        None => std::future::pending().await,
    }
}

async fn write_loop(
    mut sink: SplitSink<Ws, Message>,
    mut rx: mpsc::Receiver<Message>,
    mut shutdown: watch::Receiver<bool>,
) {
    loop {
        let first = tokio::select! {
            m = rx.recv() => m,
            _ = shutdown.changed() => Some(close_frame(1001, "shutdown")),
        };
        let Some(first) = first else { return };
        let mut closing = matches!(first, Message::Close(_));
        let batch = async {
            sink.feed(first).await?;
            while !closing {
                let Ok(m) = rx.try_recv() else { break };
                closing = matches!(m, Message::Close(_));
                sink.feed(m).await?;
            }
            sink.flush().await
        };
        if !matches!(timeout(WRITE_TIMEOUT, batch).await, Ok(Ok(()))) || closing {
            return;
        }
    }
}

fn server_msg(m: &ServerMsg) -> Message {
    Message::text(serde_json::to_string(m).expect("server messages serialize"))
}

fn close_frame(code: u16, reason: &str) -> Message {
    Message::Close(Some(CloseFrame {
        code: code.into(),
        reason: reason.into(),
    }))
}

fn is_ping(text: &str) -> bool {
    text == PING
        || (text.len() <= 64
            && serde_json::from_str::<serde_json::Value>(text)
                .is_ok_and(|v| v.get("t").is_some_and(|t| t == "ping")))
}

fn is_sid(s: &str) -> bool {
    s.len() == 16
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn truncate(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}
