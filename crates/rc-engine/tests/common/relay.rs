//! A small relay implementing docs/PROTOCOL.md section 1 for tests: host control sockets with challenge/auth and
//! id claims, viewer connect + host accept pairing with binary forwarding, `/v1/health` and `/v1/presence`.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::{STANDARD as B64, URL_SAFE_NO_PAD};
use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use rc_proto::relay::{ClientMsg, ServerMsg, close};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_util::sync::CancellationToken;

type Ws = WebSocketStream<TcpStream>;

struct HostConn {
    conn: u64,
    tx: mpsc::UnboundedSender<HostOut>,
}

enum HostOut {
    Text(String),
    Close(u16, &'static str),
}

#[derive(Default)]
struct State {
    keys: HashMap<String, [u8; 32]>,
    hosts: HashMap<String, HostConn>,
    pending: HashMap<String, (String, oneshot::Sender<Ws>)>,
    last_seen: HashMap<String, u64>,
}

/// Shapes the forwarded session traffic: each direction gets `one_way` delay and, optionally, a bandwidth limit
/// with an unbounded queue (like a bufferbloated uplink).
#[derive(Clone, Copy, Debug, Default)]
pub struct LinkShape {
    pub one_way: Duration,
    pub rate_bps: Option<u64>,
}

#[derive(Clone)]
pub struct TestRelay {
    pub url: String,
    pub http_url: String,
    shape: LinkShape,
    state: Arc<Mutex<State>>,
    kill_sessions: Arc<Mutex<CancellationToken>>,
    next_conn: Arc<AtomicU64>,
    pub forwarded_bytes: Arc<AtomicU64>,
    /// Session packets to silently drop (a malicious relay).
    drop_frames: Arc<AtomicU64>,
    shutdown: CancellationToken,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

fn query(uri: &str) -> HashMap<String, String> {
    let q = uri.split_once('?').map(|(_, q)| q).unwrap_or("");
    url::form_urlencoded::parse(q.as_bytes())
        .into_owned()
        .collect()
}

async fn send_json(ws: &mut Ws, m: &ServerMsg) {
    let _ = ws
        .send(Message::Text(serde_json::to_string(m).unwrap().into()))
        .await;
}

async fn close_ws(ws: &mut Ws, code: u16, reason: &'static str) {
    let _ = tokio::time::timeout(
        Duration::from_secs(1),
        WebSocketStream::close(
            ws,
            Some(CloseFrame {
                code: CloseCode::from(code),
                reason: reason.into(),
            }),
        ),
    )
    .await;
}

async fn error_close(ws: &mut Ws, code: &str, close_code: u16) {
    send_json(
        ws,
        &ServerMsg::Error {
            code: code.into(),
            message: None,
        },
    )
    .await;
    close_ws(ws, close_code, "error").await;
}

impl TestRelay {
    pub async fn start() -> Self {
        Self::start_shaped(LinkShape::default()).await
    }

    pub async fn start_shaped(shape: LinkShape) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let relay = Self {
            url: format!("ws://{addr}"),
            http_url: format!("http://{addr}"),
            shape,
            state: Arc::default(),
            kill_sessions: Arc::new(Mutex::new(CancellationToken::new())),
            next_conn: Arc::new(AtomicU64::new(1)),
            forwarded_bytes: Arc::new(AtomicU64::new(0)),
            drop_frames: Arc::new(AtomicU64::new(0)),
            shutdown: CancellationToken::new(),
        };
        let r = relay.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    a = listener.accept() => {
                        let Ok((stream, _)) = a else { continue };
                        let _ = stream.set_nodelay(true);
                        let r = r.clone();
                        tokio::spawn(async move { r.handle(stream).await });
                    }
                    _ = r.shutdown.cancelled() => return,
                }
            }
        });
        relay
    }

    /// Registers `id` to `key`, as if another device had claimed it.
    pub fn claim(&self, id: &str, key: [u8; 32]) {
        self.state.lock().keys.insert(id.into(), key);
    }

    pub fn host_online(&self, id: &str) -> bool {
        self.state.lock().hosts.contains_key(id)
    }

    /// Silently drops the next `n` forwarded session packets.
    pub fn drop_next_frames(&self, n: u64) {
        self.drop_frames.store(n, Ordering::SeqCst);
    }

    /// Drops every paired session socket abruptly (no close frames), like a network failure.
    pub fn kill_sessions(&self) {
        let mut t = self.kill_sessions.lock();
        t.cancel();
        *t = CancellationToken::new();
    }

    /// Closes every host control socket (abruptly).
    pub fn kick_hosts(&self) {
        let hosts: Vec<_> = self.state.lock().hosts.drain().collect();
        for (_, h) in hosts {
            let _ = h.tx.send(HostOut::Close(1011, "kicked"));
        }
    }

    pub fn stop(&self) {
        self.shutdown.cancel();
        self.kill_sessions();
        self.kick_hosts();
    }

    async fn handle(&self, stream: TcpStream) {
        let mut head = vec![0u8; 8192];
        let n;
        loop {
            let Ok(Ok(k)) =
                tokio::time::timeout(Duration::from_secs(5), stream.peek(&mut head[..])).await
            else {
                return;
            };
            if k == 0 {
                return;
            }
            if head[..k].windows(4).any(|w| w == b"\r\n\r\n") || k == head.len() {
                n = k;
                break;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        let text = String::from_utf8_lossy(&head[..n]).to_ascii_lowercase();
        if !text.contains("upgrade: websocket") {
            return self.http(stream).await;
        }
        let uri = Arc::new(Mutex::new(String::new()));
        let u = uri.clone();
        let cb = move |req: &Request, resp: Response| {
            *u.lock() = req.uri().to_string();
            Ok(resp)
        };
        let Ok(ws) = tokio_tungstenite::accept_hdr_async(stream, cb).await else {
            return;
        };
        let uri = uri.lock().clone();
        let path = uri.split('?').next().unwrap_or("").to_string();
        let q = query(&uri);
        match path.as_str() {
            rc_proto::relay::PATH_HOST => self.host(ws, q).await,
            rc_proto::relay::PATH_CONNECT => self.connect(ws, q).await,
            rc_proto::relay::PATH_ACCEPT => self.accept(ws, q).await,
            _ => {
                let mut ws = ws;
                close_ws(&mut ws, close::BAD_REQUEST, "unknown path").await;
            }
        }
    }

    async fn http(&self, mut stream: TcpStream) {
        let mut buf = vec![0u8; 8192];
        let n = stream.read(&mut buf).await.unwrap_or(0);
        let req = String::from_utf8_lossy(&buf[..n]).to_string();
        let target = req.split_whitespace().nth(1).unwrap_or("/").to_string();
        let path = target.split('?').next().unwrap_or("");
        let (status, body) = match path {
            rc_proto::relay::PATH_HEALTH => {
                ("200 OK", r#"{"ok":true,"version":"2.0.0"}"#.to_string())
            }
            rc_proto::relay::PATH_PRESENCE => {
                let q = query(&target);
                let ids = q.get("ids").cloned().unwrap_or_default();
                let st = self.state.lock();
                let map: serde_json::Map<String, serde_json::Value> = ids
                    .split(',')
                    .filter(|s| !s.is_empty())
                    .take(100)
                    .map(|id| {
                        let online = st.hosts.contains_key(id);
                        let last = st.last_seen.get(id).copied();
                        (
                            id.to_string(),
                            serde_json::json!({"online": online, "last_seen": last}),
                        )
                    })
                    .collect();
                ("200 OK", serde_json::Value::Object(map).to_string())
            }
            _ => ("404 Not Found", "{}".to_string()),
        };
        // Chunked, like Cloudflare often answers.
        let resp = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nAccess-Control-Allow-Origin: *\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(resp.as_bytes()).await;
        let _ = stream.shutdown().await;
    }

    async fn host(&self, mut ws: Ws, q: HashMap<String, String>) {
        let id = q.get("id").cloned().unwrap_or_default();
        let nonce = B64.encode(rand::random::<[u8; 32]>());
        send_json(
            &mut ws,
            &ServerMsg::Challenge {
                nonce: nonce.clone(),
            },
        )
        .await;
        let auth = tokio::time::timeout(Duration::from_secs(10), ws.next()).await;
        let (key, sig) = match auth {
            Ok(Some(Ok(Message::Text(t)))) => match serde_json::from_str::<ClientMsg>(t.as_str()) {
                Ok(ClientMsg::Auth { key, sig, .. }) => (key, sig),
                _ => return error_close(&mut ws, "bad_auth", close::BAD_AUTH).await,
            },
            _ => return error_close(&mut ws, "bad_auth", close::BAD_AUTH).await,
        };
        let key: Option<[u8; 32]> = B64.decode(&key).ok().and_then(|k| k.try_into().ok());
        let sig = B64.decode(&sig).unwrap_or_default();
        let Some(key) = key else {
            return error_close(&mut ws, "bad_auth", close::BAD_AUTH).await;
        };
        if rc_proto::id::normalize_id(&id).as_deref() != Some(id.as_str())
            || !rc_proto::keys::verify(
                &key,
                &rc_proto::keys::relay_auth_message(
                    self.url.trim_start_matches("ws://"),
                    &id,
                    &nonce,
                ),
                &sig,
            )
        {
            return error_close(&mut ws, "bad_auth", close::BAD_AUTH).await;
        }
        let claimed = {
            let mut st = self.state.lock();
            match st.keys.get(&id) {
                Some(k) if *k != key => None,
                Some(_) => Some(false),
                None => {
                    st.keys.insert(id.clone(), key);
                    Some(true)
                }
            }
        };
        let Some(claimed) = claimed else {
            return error_close(&mut ws, "id_taken", close::ID_TAKEN).await;
        };
        send_json(&mut ws, &ServerMsg::Ok { claimed }).await;
        let conn = self.next_conn.fetch_add(1, Ordering::Relaxed);
        let (tx, mut rx) = mpsc::unbounded_channel();
        {
            let mut st = self.state.lock();
            if let Some(old) = st.hosts.insert(id.clone(), HostConn { conn, tx }) {
                let _ = old.tx.send(HostOut::Close(close::REPLACED, "replaced"));
            }
            st.last_seen.insert(id.clone(), now_ms());
        }
        loop {
            tokio::select! {
                m = ws.next() => match m {
                    Some(Ok(Message::Text(t))) => {
                        if matches!(serde_json::from_str::<ClientMsg>(t.as_str()), Ok(ClientMsg::Ping)) {
                            send_json(&mut ws, &ServerMsg::Pong).await;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    Some(Ok(_)) => {}
                },
                out = rx.recv() => match out {
                    Some(HostOut::Text(t)) => { let _ = ws.send(Message::Text(t.into())).await; }
                    Some(HostOut::Close(code, reason)) => {
                        if code == 1011 {
                            drop(ws);
                            return self.host_gone(&id, conn);
                        }
                        close_ws(&mut ws, code, reason).await;
                        break;
                    }
                    None => break,
                },
                _ = self.shutdown.cancelled() => break,
            }
        }
        self.host_gone(&id, conn);
    }

    fn host_gone(&self, id: &str, conn: u64) {
        let mut st = self.state.lock();
        if st.hosts.get(id).is_some_and(|h| h.conn == conn) {
            st.hosts.remove(id);
        }
        st.last_seen.insert(id.into(), now_ms());
    }

    async fn connect(&self, mut ws: Ws, q: HashMap<String, String>) {
        let id = q.get("id").cloned().unwrap_or_default();
        let sid = rc_proto::id::generate_sid();
        let (tx, rx) = oneshot::channel();
        let incoming = ServerMsg::Incoming {
            sid: sid.clone(),
            name: q.get("name").cloned().unwrap_or_default(),
            os: q.get("os").cloned().unwrap_or_default(),
            country: None,
        };
        let told = {
            let mut st = self.state.lock();
            match st.hosts.get(&id) {
                Some(h) => {
                    let ok =
                        h.tx.send(HostOut::Text(serde_json::to_string(&incoming).unwrap()))
                            .is_ok();
                    if ok {
                        st.pending.insert(sid.clone(), (id.clone(), tx));
                    }
                    ok
                }
                None => false,
            }
        };
        if !told {
            return error_close(&mut ws, "offline", close::OFFLINE).await;
        }
        send_json(&mut ws, &ServerMsg::Waiting { sid: sid.clone() }).await;
        let host_ws = tokio::select! {
            r = tokio::time::timeout(Duration::from_secs(20), rx) => r,
            _ = async { loop { if ws.next().await.is_none() { return; } } } => {
                self.state.lock().pending.remove(&sid);
                return;
            }
        };
        let mut host_ws = match host_ws {
            Ok(Ok(h)) => h,
            _ => {
                self.state.lock().pending.remove(&sid);
                return error_close(&mut ws, "timeout", close::TIMEOUT).await;
            }
        };
        send_json(&mut ws, &ServerMsg::Paired).await;
        send_json(&mut host_ws, &ServerMsg::Paired).await;
        self.forward(ws, host_ws).await;
    }

    async fn accept(&self, mut ws: Ws, q: HashMap<String, String>) {
        let (id, sid, sig) = (
            q.get("id").cloned().unwrap_or_default(),
            q.get("sid").cloned().unwrap_or_default(),
            q.get("sig").cloned().unwrap_or_default(),
        );
        let ok = {
            let st = self.state.lock();
            let key = st.keys.get(&id).copied();
            let sig = URL_SAFE_NO_PAD.decode(sig.as_bytes()).unwrap_or_default();
            key.is_some_and(|k| {
                rc_proto::keys::verify(
                    &k,
                    &rc_proto::keys::relay_accept_message(
                        self.url.trim_start_matches("ws://"),
                        &id,
                        &sid,
                    ),
                    &sig,
                )
            }) && st.pending.get(&sid).is_some_and(|(pid, _)| *pid == id)
        };
        if !ok {
            return error_close(&mut ws, "bad_auth", close::BAD_AUTH).await;
        }
        let Some((_, tx)) = self.state.lock().pending.remove(&sid) else {
            return error_close(&mut ws, "bad_auth", close::BAD_AUTH).await;
        };
        if let Err(mut ws) = tx.send(ws) {
            error_close(&mut ws, "timeout", close::TIMEOUT).await;
        }
    }

    async fn forward(&self, a: Ws, b: Ws) {
        let kill = self.kill_sessions.lock().clone();
        let (a_sink, a_stream) = a.split();
        let (b_sink, b_stream) = b.split();
        let (to_a, a_rx) = mpsc::unbounded_channel::<Out>();
        let (to_b, b_rx) = mpsc::unbounded_channel::<Out>();
        let tasks = [
            tokio::spawn(pump(
                a_stream,
                to_b.clone(),
                to_a.clone(),
                self.shape,
                self.forwarded_bytes.clone(),
                self.drop_frames.clone(),
            )),
            tokio::spawn(pump(
                b_stream,
                to_a,
                to_b,
                self.shape,
                self.forwarded_bytes.clone(),
                self.drop_frames.clone(),
            )),
            tokio::spawn(drain(a_rx, a_sink)),
            tokio::spawn(drain(b_rx, b_sink)),
        ];
        let aborts: Vec<_> = tasks.iter().map(|t| t.abort_handle()).collect();
        tokio::select! {
            _ = futures_util::future::join_all(tasks) => {}
            _ = kill.cancelled() => {}
            _ = self.shutdown.cancelled() => {}
        }
        for t in aborts {
            t.abort();
        }
    }
}

enum Out {
    Msg(tokio::time::Instant, Message),
    /// Close with 4010 `peer_left` after everything queued before it.
    PeerLeft,
}

/// Reads one socket and queues what it sends for the other side, delayed and rate-limited per `shape`.
async fn pump(
    mut stream: futures_util::stream::SplitStream<Ws>,
    other: mpsc::UnboundedSender<Out>,
    own: mpsc::UnboundedSender<Out>,
    shape: LinkShape,
    counter: Arc<AtomicU64>,
    drop_frames: Arc<AtomicU64>,
) {
    let mut link_free = tokio::time::Instant::now();
    loop {
        match stream.next().await {
            Some(Ok(Message::Binary(d))) => {
                if d.len() > rc_proto::wire::MAX_PACKET {
                    break;
                }
                counter.fetch_add(d.len() as u64, Ordering::Relaxed);
                if drop_frames
                    .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                    .is_ok()
                {
                    continue;
                }
                let now = tokio::time::Instant::now();
                let tx = shape
                    .rate_bps
                    .map(|r| Duration::from_secs_f64(d.len() as f64 * 8.0 / r as f64))
                    .unwrap_or_default();
                link_free = link_free.max(now) + tx;
                let _ = other.send(Out::Msg(link_free + shape.one_way, Message::Binary(d)));
            }
            Some(Ok(Message::Text(t))) => {
                if matches!(
                    serde_json::from_str::<ClientMsg>(t.as_str()),
                    Ok(ClientMsg::Ping)
                ) {
                    let pong = serde_json::to_string(&ServerMsg::Pong).unwrap();
                    let _ = own.send(Out::Msg(
                        tokio::time::Instant::now(),
                        Message::Text(pong.into()),
                    ));
                }
            }
            Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
            Some(Ok(_)) => {}
        }
    }
    let _ = other.send(Out::PeerLeft);
}

/// Writes queued messages to one socket at their delivery time.
async fn drain(
    mut rx: mpsc::UnboundedReceiver<Out>,
    mut sink: futures_util::stream::SplitSink<Ws, Message>,
) {
    while let Some(out) = rx.recv().await {
        match out {
            Out::Msg(at, m) => {
                tokio::time::sleep_until(at).await;
                if sink.send(m).await.is_err() {
                    return;
                }
            }
            Out::PeerLeft => {
                let frame = CloseFrame {
                    code: CloseCode::from(close::PEER_LEFT),
                    reason: "peer_left".into(),
                };
                let _ = tokio::time::timeout(
                    Duration::from_secs(1),
                    sink.send(Message::Close(Some(frame))),
                )
                .await;
                return;
            }
        }
    }
}
