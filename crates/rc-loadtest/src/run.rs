//! One load generator: idle hosts, paired sessions with traffic, presence queries, a health probe.

use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use futures_util::{SinkExt, StreamExt};
use rand::Rng;
use rand::seq::index::sample;
use rc_proto::IdentityKey;
use rc_proto::keys::{relay_accept_message, relay_auth_message};
use rc_proto::relay::{ClientMsg, ServerMsg};
use sha2::{Digest, Sha256};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use tokio_tungstenite::tungstenite::Message;
use url::Url;

use crate::net::{self, In, Target, Ws, ms, next_msg, open_ws, ws_error_kind};
use crate::report::{Metrics, Report, SAMPLE_MS};

const PING: &str = r#"{"t":"ping"}"#;

#[derive(Clone, Debug, clap::Args, serde::Serialize)]
pub struct RunArgs {
    /// Relay URL, e.g. wss://rc-relay-loadtest.example.workers.dev or ws://127.0.0.1:8787.
    #[arg(long)]
    pub url: Url,
    /// Connect to these IPs instead of what the relay host resolves to (comma separated).
    #[arg(long, value_delimiter = ',')]
    pub addrs: Vec<IpAddr>,
    /// Number of this generator; keeps its ids apart from the others.
    #[arg(long, default_value_t = 0)]
    pub shard: u32,
    /// Idle hosts: authenticated control sockets that ping every --ping-secs.
    #[arg(long, default_value_t = 100)]
    pub hosts: usize,
    /// Paired sessions with traffic, each with its own host.
    #[arg(long, default_value_t = 0)]
    pub sessions: usize,
    /// Unix time (s) the ramp starts on all generators; default: now.
    #[arg(long)]
    pub start_at: Option<u64>,
    /// Seconds over which hosts and sessions are opened.
    #[arg(long, default_value_t = 60)]
    pub ramp: u64,
    /// Seconds everything is held open after the ramp.
    #[arg(long, default_value_t = 60)]
    pub hold: u64,
    #[arg(long, default_value_t = 25)]
    pub ping_secs: u64,
    /// Host -> viewer frames per second per session; the viewer answers each with a 16 byte ack.
    #[arg(long, default_value_t = 30)]
    pub fps: u32,
    #[arg(long, default_value_t = 8192)]
    pub frame_bytes: usize,
    /// Seconds between presence queries (100 own ids each); 0 = none.
    #[arg(long, default_value_t = 10)]
    pub presence_every: u64,
    /// A health URL to probe during the run (e.g. the production relay).
    #[arg(long)]
    pub health_url: Option<Url>,
    #[arg(long, default_value_t = 10)]
    pub health_every: u64,
    /// Offset of the id range; ids are 9 digits derived from it, the shard and the slot.
    #[arg(long)]
    pub id_base: Option<u64>,
    /// Mass reconnects of idle hosts, comma separated `<seconds after the hold starts>:<close|silent>`. `close`
    /// shuts the TCP connection, `silent` abandons it (the relay replaces it once the host is back); either way the
    /// host reconnects with the app's backoff.
    #[arg(long, value_delimiter = ',')]
    pub waves: Vec<String>,
    /// Share of the online idle hosts that take part in each wave.
    #[arg(long, default_value_t = 0.2)]
    pub wave_fraction: f64,
    #[arg(long, default_value = "result.json")]
    pub out: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum WaveKind {
    Close,
    Silent,
}

fn parse_waves(specs: &[String]) -> anyhow::Result<Vec<(u64, WaveKind)>> {
    specs
        .iter()
        .map(|w| {
            let (at, kind) = w.split_once(':').unwrap_or((w, "close"));
            let kind = match kind {
                "close" => WaveKind::Close,
                "silent" => WaveKind::Silent,
                k => anyhow::bail!("unknown wave kind {k}"),
            };
            Ok((at.parse()?, kind))
        })
        .collect()
}

/// Whether idle host `slot` takes part in wave `n` (a different random-looking share each wave).
fn in_wave(slot: usize, n: usize, fraction: f64) -> bool {
    let h = ((slot as u64) ^ (n as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15))
        .wrapping_mul(0xBF58_476D_1CE4_E5B9);
    ((h >> 40) as f64 / (1u64 << 24) as f64) < fraction
}

/// Resident memory (MiB) and CPU time (s) of this process; zero where /proc is missing.
fn proc_stats() -> (f64, f64) {
    let rss = std::fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|s| {
            s.split_whitespace()
                .nth(1)
                .and_then(|p| p.parse::<f64>().ok())
        })
        .map_or(0.0, |pages| pages * 4096.0 / 1048576.0);
    let cpu = std::fs::read_to_string("/proc/self/stat")
        .ok()
        .and_then(|s| {
            let rest = s.rsplit_once(')')?.1;
            let f: Vec<&str> = rest.split_whitespace().collect();
            Some((f.get(11)?.parse::<f64>().ok()? + f.get(12)?.parse::<f64>().ok()?) / 100.0)
        })
        .unwrap_or(0.0);
    (rss, cpu)
}

struct Ctx {
    target: Target,
    tls: Arc<rustls::ClientConfig>,
    relay_host: String,
    m: Metrics,
    stop: watch::Receiver<bool>,
    ping: Duration,
    fps: u32,
    frame_bytes: usize,
    epoch: Instant,
    next_addr: AtomicUsize,
    host_up: Vec<AtomicU64>,
    /// Since when each idle host is online without a drop it did not plan (waves do not reset it).
    host_stable: Vec<AtomicU64>,
    session_up: Vec<AtomicU64>,
    /// Number of waves started so far.
    wave: watch::Receiver<usize>,
    wave_kinds: Vec<WaveKind>,
    wave_fraction: f64,
}

enum End {
    Stop,
    Gone(String),
    Wave(usize),
}

impl Ctx {
    fn addr_n(&self) -> usize {
        self.next_addr.fetch_add(1, Ordering::Relaxed)
    }
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn instant_at(unix_ms: u64) -> tokio::time::Instant {
    let now = now_ms();
    tokio::time::Instant::now() + Duration::from_millis(unix_ms.saturating_sub(now))
}

pub fn host_id(base: u64, shard: u32, slot: u64) -> String {
    let n = base
        .wrapping_add(u64::from(shard) * 1_000_000)
        .wrapping_add(slot)
        % 900_000_000;
    (100_000_000 + n).to_string()
}

/// Same id, same key: reruns find their ids claimed by the key they use.
pub fn key_for(id: &str) -> IdentityKey {
    IdentityKey::from_bytes(&Sha256::digest(format!("rc-loadtest:{id}")).into())
}

async fn stopped(stop: &mut watch::Receiver<bool>) {
    let _ = stop.wait_for(|s| *s).await;
}

/// Sleeps `d`, or less when the run stops; true when it stopped.
async fn pause(stop: &mut watch::Receiver<bool>, d: Duration) -> bool {
    tokio::select! {
        _ = stopped(stop) => true,
        _ = tokio::time::sleep(d) => *stop.borrow(),
    }
}

/// The app's reconnect delay (rc-engine `control_loop`): 2^attempt s, at most 30 s, times 0.5..1.0. After a drop
/// the attempt is 1, so hosts are back within 1 to 2 s.
fn backoff(attempt: u32) -> Duration {
    let base = Duration::from_secs(1u64 << attempt.min(5)).min(Duration::from_secs(30));
    base.mul_f64(rand::thread_rng().gen_range(0.5..1.0))
}

async fn close(ws: &mut Ws) {
    let _ = tokio::time::timeout(Duration::from_secs(5), ws.close(None)).await;
}

/// Opens `/v1/host` and authenticates (`prefix` names the metrics: `host` or `shost`).
async fn control(ctx: &Ctx, prefix: &str, id: &str, key: &IdentityKey) -> Result<Ws, String> {
    let t0 = Instant::now();
    let o = open_ws(
        &ctx.target,
        &ctx.tls,
        ctx.addr_n(),
        &format!("/v1/host?id={id}"),
        true,
    )
    .await?;
    ctx.m.hist(&format!("{prefix}.tcp_ms"), o.tcp_ms);
    ctx.m.hist(&format!("{prefix}.upgrade_ms"), o.upgrade_ms);
    let mut ws = o.ws;
    let t1 = Instant::now();
    let nonce = match next_msg(&mut ws).await {
        Ok(ServerMsg::Challenge { nonce }) => nonce,
        Ok(_) => return Err("unexpected_msg".into()),
        Err(e) => return Err(e),
    };
    let auth = ClientMsg::Auth {
        key: key.public_b64(),
        sig: key.sign_b64(&relay_auth_message(&ctx.relay_host, id, &nonce)),
        name: "Load Host".into(),
        os: "linux".into(),
        ver: "2.0.0".into(),
    };
    let text = serde_json::to_string(&auth).expect("auth encodes");
    if let Err(e) = ws.send(Message::text(text)).await {
        return Err(ws_error_kind(&e));
    }
    match next_msg(&mut ws).await {
        Ok(ServerMsg::Ok { .. }) => {}
        Ok(_) => return Err("unexpected_msg".into()),
        Err(e) => return Err(e),
    }
    ctx.m.hist(&format!("{prefix}.auth_ms"), ms(t1.elapsed()));
    ctx.m.hist(&format!("{prefix}.online_ms"), ms(t0.elapsed()));
    Ok(ws)
}

/// Keeps an authenticated control socket open with the app's keep-alive until the run stops, the socket is gone,
/// or (idle host `slot`) a wave takes it. Sids of incoming viewers go to `incoming`.
async fn keep_alive(
    ctx: &Ctx,
    ws: &mut Ws,
    stop: &mut watch::Receiver<bool>,
    prefix: &str,
    incoming: Option<&mpsc::Sender<String>>,
    slot: Option<usize>,
) -> End {
    let first = rand::thread_rng().gen_range(0..ctx.ping.as_millis() as u64);
    let mut next_ping = tokio::time::Instant::now() + Duration::from_millis(first);
    let mut sent: Option<Instant> = None;
    let mut wave = ctx.wave.clone();
    // Only waves that start while this socket is up.
    wave.borrow_and_update();
    loop {
        tokio::select! {
            _ = stopped(stop) => {
                close(ws).await;
                return End::Stop;
            }
            Ok(()) = wave.changed(), if slot.is_some() => {
                let n = *wave.borrow_and_update();
                if slot.is_some_and(|s| in_wave(s, n, ctx.wave_fraction)) {
                    return End::Wave(n);
                }
            }
            _ = tokio::time::sleep_until(next_ping) => {
                if sent.is_some() {
                    ctx.m.count(format!("{prefix}.pong_missing"));
                }
                if let Err(e) = ws.send(Message::text(PING)).await {
                    return End::Gone(ws_error_kind(&e));
                }
                sent = Some(Instant::now());
                next_ping += ctx.ping;
            }
            item = ws.next() => match net::classify(item) {
                Some(In::Msg(ServerMsg::Pong)) => {
                    if let Some(t) = sent.take() {
                        ctx.m.hist(&format!("{prefix}.pong_ms"), ms(t.elapsed()));
                    }
                }
                Some(In::Msg(ServerMsg::Incoming { sid, .. })) => {
                    if let Some(tx) = incoming {
                        let _ = tx.try_send(sid);
                    }
                }
                Some(In::Msg(ServerMsg::Error { code, .. })) => ctx.m.count(format!("{prefix}.error.{code}")),
                Some(In::Gone(why)) => return End::Gone(why),
                _ => {}
            }
        }
    }
}

async fn idle_host(ctx: Arc<Ctx>, slot: usize, id: String, at: tokio::time::Instant) {
    let mut stop = ctx.stop.clone();
    tokio::select! {
        _ = stopped(&mut stop) => return,
        _ = tokio::time::sleep_until(at) => {}
    }
    let key = key_for(&id);
    let mut attempt = 0u32;
    let mut first = true;
    // Wave number and the time this host was taken offline by it.
    let mut waved: Option<(usize, u64)> = None;
    loop {
        if *stop.borrow() {
            return;
        }
        ctx.m.count("host.attempt");
        match control(&ctx, "host", &id, &key).await {
            Err(kind) => {
                ctx.m.event(&format!("host.fail.{kind}"));
                attempt += 1;
                first = false;
                if pause(&mut stop, backoff(attempt)).await {
                    return;
                }
            }
            Ok(mut ws) => {
                ctx.m.count("host.ok");
                if first {
                    ctx.m.count("host.ok_first_try");
                }
                first = false;
                let since = now_ms();
                if let Some((n, t)) = waved.take() {
                    ctx.m
                        .hist(&format!("wave{n}.recover_ms"), (since - t) as f64);
                    ctx.m.count(format!("wave{n}.recovered"));
                }
                ctx.host_up[slot].store(since, Ordering::Relaxed);
                let _ = ctx.host_stable[slot].compare_exchange(
                    0,
                    since,
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                );
                ctx.m.hosts.fetch_add(1, Ordering::Relaxed);
                let end = keep_alive(&ctx, &mut ws, &mut stop, "host", None, Some(slot)).await;
                ctx.m.hosts.fetch_sub(1, Ordering::Relaxed);
                ctx.host_up[slot].store(0, Ordering::Relaxed);
                ctx.m.hist("host.uptime_ms", (now_ms() - since) as f64);
                match end {
                    End::Stop => return,
                    End::Gone(why) => {
                        ctx.host_stable[slot].store(0, Ordering::Relaxed);
                        ctx.m.event(&format!("host.drop.{why}"));
                    }
                    End::Wave(n) => {
                        ctx.m.count(format!("wave{n}.dropped"));
                        waved = Some((n, now_ms()));
                        if ctx.wave_kinds[n - 1] == WaveKind::Silent {
                            // Abandoned, not closed: the relay only learns of it when the host is back.
                            tokio::spawn(async move {
                                tokio::time::sleep(Duration::from_secs(120)).await;
                                drop(ws);
                            });
                        }
                    }
                }
                attempt = 1;
                if pause(&mut stop, backoff(attempt)).await {
                    return;
                }
            }
        }
    }
}

/// The host side of a session: keeps its control socket online and forwards incoming sids.
async fn session_control(
    ctx: Arc<Ctx>,
    id: String,
    key: Arc<IdentityKey>,
    tx: mpsc::Sender<String>,
    online: Arc<AtomicBool>,
) {
    let mut stop = ctx.stop.clone();
    let mut attempt = 0u32;
    loop {
        if *stop.borrow() {
            return;
        }
        ctx.m.count("shost.attempt");
        match control(&ctx, "shost", &id, &key).await {
            Err(kind) => {
                ctx.m.event(&format!("shost.fail.{kind}"));
                attempt += 1;
                if pause(&mut stop, backoff(attempt)).await {
                    return;
                }
            }
            Ok(mut ws) => {
                ctx.m.count("shost.ok");
                online.store(true, Ordering::Relaxed);
                ctx.m.session_hosts.fetch_add(1, Ordering::Relaxed);
                let end = keep_alive(&ctx, &mut ws, &mut stop, "shost", Some(&tx), None).await;
                ctx.m.session_hosts.fetch_sub(1, Ordering::Relaxed);
                online.store(false, Ordering::Relaxed);
                match end {
                    End::Stop => return,
                    End::Gone(why) => ctx.m.event(&format!("shost.drop.{why}")),
                    End::Wave(_) => {}
                }
                attempt = 1;
                if pause(&mut stop, backoff(attempt)).await {
                    return;
                }
            }
        }
    }
}

/// Viewer connects, the host accepts: (viewer, host session socket).
async fn pair(
    ctx: &Ctx,
    id: &str,
    key: &IdentityKey,
    rx: &mut mpsc::Receiver<String>,
) -> Result<(Ws, Ws), String> {
    let path = format!("/v1/connect?id={id}&name=Load%20Viewer&os=linux");
    let mut viewer = open_ws(&ctx.target, &ctx.tls, ctx.addr_n(), &path, false)
        .await
        .map_err(|k| format!("connect.{k}"))?
        .ws;
    let sid = match next_msg(&mut viewer).await {
        Ok(ServerMsg::Waiting { sid }) => sid,
        Ok(_) => return Err("waiting.unexpected_msg".into()),
        Err(k) => return Err(format!("waiting.{k}")),
    };
    let deadline = tokio::time::Instant::now() + net::MSG_TIMEOUT;
    loop {
        match tokio::time::timeout_at(deadline, rx.recv()).await {
            Ok(Some(s)) if s == sid => break,
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => {
                close(&mut viewer).await;
                return Err("incoming.timeout".into());
            }
        }
    }
    let sig = URL_SAFE_NO_PAD.encode(key.sign(&relay_accept_message(&ctx.relay_host, id, &sid)));
    let path = format!("/v1/accept?id={id}&sid={sid}&sig={sig}");
    let mut hs = match open_ws(&ctx.target, &ctx.tls, ctx.addr_n(), &path, false).await {
        Ok(o) => o.ws,
        Err(k) => {
            close(&mut viewer).await;
            return Err(format!("accept.{k}"));
        }
    };
    for (side, ws) in [("accept", &mut hs), ("paired", &mut viewer)] {
        match next_msg(ws).await {
            Ok(ServerMsg::Paired) => {}
            Ok(_) => return Err(format!("{side}.unexpected_msg")),
            Err(k) => return Err(format!("{side}.{k}")),
        }
    }
    Ok((viewer, hs))
}

/// Host sends `frame_bytes` frames at `fps` (seq + send time in the first 16 bytes), the viewer acks each with
/// those 16 bytes, the host measures the echo RTT. Runs until the run stops or a socket goes.
async fn traffic(ctx: &Ctx, viewer: Ws, hs: Ws, stop: &mut watch::Receiver<bool>) -> String {
    let (mut htx, mut hrx) = hs.split();
    let (mut vtx, mut vrx) = viewer.split();
    let m = &ctx.m;
    let sender = async {
        let mut tick =
            tokio::time::interval(Duration::from_secs_f64(1.0 / f64::from(ctx.fps.max(1))));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut seq = 0u64;
        loop {
            tick.tick().await;
            let mut f = vec![0x5au8; ctx.frame_bytes.max(16)];
            f[..8].copy_from_slice(&seq.to_le_bytes());
            f[8..16].copy_from_slice(&(ctx.epoch.elapsed().as_micros() as u64).to_le_bytes());
            seq += 1;
            let n = f.len() as u64;
            if let Err(e) = htx.send(Message::Binary(f.into())).await {
                return format!("host.{}", ws_error_kind(&e));
            }
            m.bytes_sent.fetch_add(n, Ordering::Relaxed);
            m.frames_sent.fetch_add(1, Ordering::Relaxed);
        }
    };
    let echo = async {
        loop {
            match net::classify(vrx.next().await) {
                Some(In::Binary(b)) => {
                    m.bytes_recv.fetch_add(b.len() as u64, Ordering::Relaxed);
                    m.frames_recv.fetch_add(1, Ordering::Relaxed);
                    if b.len() >= 16 {
                        if let Err(e) = vtx.send(Message::Binary(b.slice(..16))).await {
                            return format!("viewer.{}", ws_error_kind(&e));
                        }
                        m.bytes_sent.fetch_add(16, Ordering::Relaxed);
                    }
                }
                Some(In::Gone(why)) => return format!("viewer.{why}"),
                _ => {}
            }
        }
    };
    let acks = async {
        loop {
            match net::classify(hrx.next().await) {
                Some(In::Binary(b)) if b.len() >= 16 => {
                    let sent = u64::from_le_bytes(b[8..16].try_into().expect("8 bytes"));
                    let now = ctx.epoch.elapsed().as_micros() as u64;
                    m.hist(
                        "session.echo_rtt_ms",
                        now.saturating_sub(sent) as f64 / 1000.0,
                    );
                    m.bytes_recv.fetch_add(b.len() as u64, Ordering::Relaxed);
                    m.acks_recv.fetch_add(1, Ordering::Relaxed);
                }
                Some(In::Gone(why)) => return format!("host.{why}"),
                _ => {}
            }
        }
    };
    let why = tokio::select! {
        w = sender => w,
        w = echo => w,
        w = acks => w,
        _ = stopped(stop) => "stop".to_string(),
    };
    let _ = tokio::time::timeout(Duration::from_secs(5), async {
        let _ = htx.send(Message::Close(None)).await;
        let _ = vtx.send(Message::Close(None)).await;
    })
    .await;
    why
}

async fn session(ctx: Arc<Ctx>, slot: usize, id: String, at: tokio::time::Instant) {
    let mut stop = ctx.stop.clone();
    tokio::select! {
        _ = stopped(&mut stop) => return,
        _ = tokio::time::sleep_until(at) => {}
    }
    let key = Arc::new(key_for(&id));
    let (tx, mut rx) = mpsc::channel(16);
    let online = Arc::new(AtomicBool::new(false));
    let control = tokio::spawn(session_control(
        ctx.clone(),
        id.clone(),
        key.clone(),
        tx,
        online.clone(),
    ));
    let mut attempt = 0u32;
    loop {
        while !online.load(Ordering::Relaxed) {
            if pause(&mut stop, Duration::from_millis(200)).await {
                let _ = control.await;
                return;
            }
        }
        ctx.m.count("session.attempt");
        let t0 = Instant::now();
        match pair(&ctx, &id, &key, &mut rx).await {
            Err(kind) => {
                ctx.m.event(&format!("session.fail.{kind}"));
                attempt += 1;
                if pause(&mut stop, backoff(attempt)).await {
                    break;
                }
            }
            Ok((viewer, hs)) => {
                ctx.m.hist("session.pair_ms", ms(t0.elapsed()));
                ctx.m.count("session.ok");
                let since = now_ms();
                ctx.session_up[slot].store(since, Ordering::Relaxed);
                ctx.m.sessions.fetch_add(1, Ordering::Relaxed);
                let why = traffic(&ctx, viewer, hs, &mut stop).await;
                ctx.m.sessions.fetch_sub(1, Ordering::Relaxed);
                ctx.session_up[slot].store(0, Ordering::Relaxed);
                ctx.m.hist("session.uptime_ms", (now_ms() - since) as f64);
                if why == "stop" {
                    break;
                }
                ctx.m.event(&format!("session.drop.{why}"));
                attempt = 1;
                if pause(&mut stop, backoff(attempt)).await {
                    break;
                }
            }
        }
    }
    let _ = control.await;
}

/// Asks for 100 of this generator's idle host ids and checks the answer against what it knows.
async fn presence(
    ctx: Arc<Ctx>,
    every: Duration,
    ids: Arc<Vec<String>>,
    from: tokio::time::Instant,
) {
    let mut stop = ctx.stop.clone();
    tokio::select! {
        _ = stopped(&mut stop) => return,
        _ = tokio::time::sleep_until(from) => {}
    }
    let mut tick = tokio::time::interval(every);
    loop {
        tokio::select! {
            _ = stopped(&mut stop) => return,
            _ = tick.tick() => {}
        }
        if ids.is_empty() {
            return;
        }
        let picks = sample(&mut rand::thread_rng(), ids.len(), ids.len().min(100)).into_vec();
        let before: Vec<u64> = picks
            .iter()
            .map(|&i| ctx.host_up[i].load(Ordering::Relaxed))
            .collect();
        let query: Vec<&str> = picks.iter().map(|&i| ids[i].as_str()).collect();
        let t0 = Instant::now();
        let res = net::http_get(
            &ctx.target,
            &ctx.tls,
            ctx.addr_n(),
            &format!("/v1/presence?ids={}", query.join(",")),
        )
        .await;
        let after_ms = now_ms();
        match res {
            Ok((200, body)) => {
                ctx.m.hist("presence_ms", ms(t0.elapsed()));
                let Ok(map) = serde_json::from_slice::<
                    std::collections::HashMap<String, rc_proto::relay::Presence>,
                >(&body) else {
                    ctx.m.event("presence.fail.bad_body");
                    continue;
                };
                ctx.m.count("presence.ok");
                for (k, &i) in picks.iter().enumerate() {
                    let now_up = ctx.host_up[i].load(Ordering::Relaxed);
                    // Only hosts whose state did not change around the query are checked.
                    if now_up != before[k] {
                        continue;
                    }
                    let online = map.get(&ids[i]).is_some_and(|p| p.online);
                    if now_up != 0 && after_ms - now_up > 5000 && !online {
                        ctx.m.count("presence.mismatch.offline");
                    } else if now_up == 0 && online {
                        ctx.m.count("presence.mismatch.online");
                    } else {
                        ctx.m.count("presence.checked");
                    }
                }
            }
            Ok((status, _)) => ctx.m.event(&format!("presence.fail.http{status}")),
            Err(k) => ctx.m.event(&format!("presence.fail.{k}")),
        }
    }
}

/// Probes a health URL (the production relay) and records its latency and failures.
async fn health(ctx: Arc<Ctx>, target: Target, every: Duration) {
    let mut stop = ctx.stop.clone();
    let mut tick = tokio::time::interval(every);
    let path = target.url.path().to_owned();
    let mut n = 0usize;
    loop {
        tokio::select! {
            _ = stopped(&mut stop) => return,
            _ = tick.tick() => {}
        }
        let t0 = Instant::now();
        n += 1;
        match net::http_get(&target, &ctx.tls, n, &path).await {
            Ok((200, body)) if String::from_utf8_lossy(&body).contains("\"ok\":true") => {
                ctx.m.hist("health_ms", ms(t0.elapsed()));
                ctx.m.count("health.ok");
            }
            Ok((status, _)) => ctx.m.event(&format!("health.fail.http{status}")),
            Err(k) => ctx.m.event(&format!("health.fail.{k}")),
        }
    }
}

/// The relay's addresses that answer `/v1/health`. Resolvers may still hand out an old record for a fresh host
/// name for a few minutes, so this re-resolves until one answers.
async fn healthy_target(
    url: &Url,
    addrs: &[IpAddr],
    tls: &Arc<rustls::ClientConfig>,
) -> anyhow::Result<Target> {
    let deadline = Instant::now() + Duration::from_secs(300);
    loop {
        let mut target = Target::resolve(url, addrs).await?;
        let mut good = Vec::new();
        for (n, addr) in target.addrs.clone().into_iter().enumerate() {
            match net::http_get(&target, tls, n, "/v1/health").await {
                Ok((200, _)) => good.push(addr),
                other => eprintln!("{addr}: no health ({:?})", other.map(|(s, _)| s)),
            }
        }
        if !good.is_empty() {
            target.addrs = good;
            return Ok(target);
        }
        anyhow::ensure!(
            Instant::now() < deadline,
            "{url} is not healthy at {:?}",
            target.addrs
        );
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

pub async fn run(args: RunArgs) -> anyhow::Result<()> {
    let started = now_ms();
    let tls = net::tls_config();
    let target = healthy_target(&args.url, &args.addrs, &tls).await?;
    let mut trace = Vec::new();
    for (n, addr) in target.addrs.iter().enumerate() {
        if let Ok((200, body)) = net::http_get(&target, &tls, n, "/cdn-cgi/trace").await {
            let body = String::from_utf8_lossy(&body);
            let field = |k: &str| {
                body.lines()
                    .find_map(|l| l.strip_prefix(k))
                    .unwrap_or("")
                    .to_owned()
            };
            trace.push((addr.ip().to_string(), field("ip="), field("colo=")));
        }
    }
    let health_target = match &args.health_url {
        Some(u) => Some(Target::resolve(u, &[]).await?),
        None => None,
    };
    let relay_host = target.relay_host();
    eprintln!(
        "shard {}: {} hosts, {} sessions against {} ({:?})",
        args.shard, args.hosts, args.sessions, args.url, target.addrs
    );

    let ramp_start = args.start_at.map(|s| s * 1000).unwrap_or(started);
    let hold_start = ramp_start + args.ramp * 1000;
    let hold_end = hold_start + args.hold * 1000;
    let waves = parse_waves(&args.waves)?;
    anyhow::ensure!(
        waves.iter().all(|(at, _)| *at < args.hold),
        "waves must be inside the hold window"
    );
    let local_start = ramp_start.max(now_ms());
    // Opens everything in the first 90 % of the ramp, so sockets are up when the hold window starts; a late
    // generator ramps faster.
    let ramp_end = hold_start.max(local_start + args.ramp * 250);
    let span = (ramp_end - local_start) * 9 / 10;

    let (stop_tx, stop) = watch::channel(false);
    let (wave_tx, wave) = watch::channel(0usize);
    let ctx = Arc::new(Ctx {
        target,
        tls,
        relay_host,
        m: Metrics::default(),
        stop,
        ping: Duration::from_secs(args.ping_secs.max(1)),
        fps: args.fps,
        frame_bytes: args.frame_bytes,
        epoch: Instant::now(),
        next_addr: AtomicUsize::new(0),
        host_up: (0..args.hosts).map(|_| AtomicU64::new(0)).collect(),
        host_stable: (0..args.hosts).map(|_| AtomicU64::new(0)).collect(),
        session_up: (0..args.sessions).map(|_| AtomicU64::new(0)).collect(),
        wave,
        wave_kinds: waves.iter().map(|w| w.1).collect(),
        wave_fraction: args.wave_fraction,
    });
    let id_base = args
        .id_base
        .unwrap_or_else(|| rand::thread_rng().gen_range(0..900_000_000));
    let ids: Arc<Vec<String>> = Arc::new(
        (0..args.hosts as u64)
            .map(|i| host_id(id_base, args.shard, i))
            .collect(),
    );

    let mut tasks = JoinSet::new();
    for (slot, id) in ids.iter().enumerate() {
        let at = instant_at(local_start + span * slot as u64 / args.hosts.max(1) as u64);
        tasks.spawn(idle_host(ctx.clone(), slot, id.clone(), at));
    }
    for slot in 0..args.sessions {
        let id = host_id(id_base, args.shard, 900_000 + slot as u64);
        let at =
            instant_at(local_start + span * (2 * slot as u64 + 1) / (2 * args.sessions as u64));
        tasks.spawn(session(ctx.clone(), slot, id, at));
    }
    if args.presence_every > 0 {
        let from = instant_at(local_start + span / 4);
        tasks.spawn(presence(
            ctx.clone(),
            Duration::from_secs(args.presence_every),
            ids.clone(),
            from,
        ));
    }
    if let Some(t) = health_target {
        tasks.spawn(health(
            ctx.clone(),
            t,
            Duration::from_secs(args.health_every.max(1)),
        ));
    }

    let wave_times: Vec<(u64, String)> = waves
        .iter()
        .map(|(at, kind)| (hold_start + at * 1000, format!("{kind:?}").to_lowercase()))
        .collect();
    for (n, (at, kind)) in wave_times.iter().enumerate() {
        let (at, kind, wave_tx, ctx) = (*at, kind.clone(), wave_tx.clone(), ctx.clone());
        tasks.spawn(async move {
            let mut stop = ctx.stop.clone();
            tokio::select! {
                _ = stopped(&mut stop) => {}
                _ = tokio::time::sleep_until(instant_at(at)) => {
                    let _ = wave_tx.send(n + 1);
                    eprintln!("wave {} ({kind}) at {at}", n + 1);
                }
            }
        });
    }

    let mut timeline = Vec::new();
    let mut next = (now_ms() / SAMPLE_MS + 1) * SAMPLE_MS;
    let up_through = |v: &Vec<AtomicU64>, online: &Vec<AtomicU64>| {
        v.iter()
            .zip(online)
            .filter(|(a, o)| {
                let s = a.load(Ordering::Relaxed);
                s != 0 && s <= hold_start && o.load(Ordering::Relaxed) != 0
            })
            .count() as u64
    };
    let survived = loop {
        if next > hold_end {
            tokio::time::sleep_until(instant_at(hold_end)).await;
            break (
                up_through(&ctx.host_stable, &ctx.host_up),
                up_through(&ctx.session_up, &ctx.session_up),
            );
        }
        tokio::time::sleep_until(instant_at(next)).await;
        let mut s = ctx.m.sample(next);
        (s.rss_mb, s.cpu_s) = proc_stats();
        timeline.push(s);
        if next.is_multiple_of(30_000) {
            let counts = ctx.m.counts();
            let sum = |part: &str| {
                counts
                    .iter()
                    .filter(|(k, _)| k.contains(part))
                    .map(|(_, v)| v)
                    .sum::<u64>()
            };
            eprintln!(
                "t{:+}s hosts {} shosts {} sessions {} fails {} drops {} sent {} MB rss {:.0} MiB cpu {:.0} s",
                (next as i64 - hold_start as i64) / 1000,
                s.hosts,
                s.session_hosts,
                s.sessions,
                sum(".fail."),
                sum(".drop."),
                s.bytes_sent / 1_000_000,
                s.rss_mb,
                s.cpu_s
            );
        }
        next += SAMPLE_MS;
    };
    let _ = stop_tx.send(true);
    let drained = tokio::time::timeout(Duration::from_secs(30), async {
        while tasks.join_next().await.is_some() {}
    })
    .await;
    if drained.is_err() {
        ctx.m.count("generator.close_timeout");
        tasks.abort_all();
    }

    let report = Report {
        shard: args.shard,
        url: args.url.to_string(),
        config: serde_json::to_value(&args)?,
        trace,
        started_ms: started,
        ramp_start_ms: ramp_start,
        hold_start_ms: hold_start,
        hold_end_ms: hold_end,
        ended_ms: now_ms(),
        target_hosts: args.hosts as u64,
        target_sessions: args.sessions as u64,
        hosts_survived_hold: survived.0,
        sessions_survived_hold: survived.1,
        counts: ctx.m.counts(),
        hists: ctx.m.hists(),
        timeline,
        events: ctx.m.events(),
        waves: wave_times,
    };
    std::fs::write(&args.out, serde_json::to_vec(&report)?)?;
    eprintln!(
        "shard {}: hosts ok {} / attempts {}, survived hold {} / {}, sessions ok {} survived {} / {}; wrote {}",
        args.shard,
        ctx.m.count_of("host.ok"),
        ctx.m.count_of("host.attempt"),
        survived.0,
        args.hosts,
        ctx.m.count_of("session.ok"),
        survived.1,
        args.sessions,
        args.out.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waves_take_their_share() {
        for n in 1..=3 {
            let k = (0..100_000).filter(|&s| in_wave(s, n, 0.2)).count();
            assert!((19_000..21_000).contains(&k), "wave {n}: {k}");
        }
        let both = (0..100_000)
            .filter(|&s| in_wave(s, 1, 0.2) && in_wave(s, 2, 0.2))
            .count();
        assert!((3_000..5_000).contains(&both), "overlap {both}");
        assert_eq!(
            parse_waves(&["60:silent".into(), "120".into()]).unwrap(),
            vec![(60, WaveKind::Silent), (120, WaveKind::Close)]
        );
    }

    #[test]
    fn ids_are_valid_and_apart() {
        let a = host_id(899_999_999, 0, 1);
        assert_eq!(a, "100000000");
        let ids: std::collections::HashSet<String> = (0..20)
            .flat_map(|s| (0..1000).map(move |i| host_id(12_345, s, i)))
            .collect();
        assert_eq!(ids.len(), 20_000);
        assert!(
            ids.iter()
                .all(|id| rc_proto::id::normalize_id(id).as_deref() == Some(id.as_str()))
        );
    }
}
