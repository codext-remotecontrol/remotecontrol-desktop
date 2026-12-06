#![allow(dead_code)]

pub mod raw;
pub mod relay;

use std::sync::Arc;
use std::time::Duration;

use rc_engine::*;
use tokio::sync::mpsc;

pub use relay::TestRelay;

/// A relay the tests can point hosts and viewers at: the in-test relay or the real `rc-relay` server.
pub trait RelayUrl {
    fn ws_url(&self) -> String;
}

impl RelayUrl for TestRelay {
    fn ws_url(&self) -> String {
        self.url.clone()
    }
}

impl RelayUrl for rc_relay::RelayHandle {
    fn ws_url(&self) -> String {
        self.url()
    }
}

impl RelayUrl for String {
    fn ws_url(&self) -> String {
        self.clone()
    }
}

pub const T: Duration = Duration::from_secs(10);

/// Direct connections over 127.0.0.1 only.
pub fn loopback_direct(c: &mut HostConfig) {
    c.direct = DirectConfig {
        enabled: true,
        port: 0,
        gather_interfaces: false,
        extra_addrs: vec!["127.0.0.1".parse().unwrap()],
        offer_delay: Duration::ZERO,
    };
}

pub fn init_tracing() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_test_writer()
        .try_init();
}

pub struct Host {
    pub service: HostService,
    pub handles: SyntheticHandles,
    pub events: mpsc::UnboundedReceiver<HostEvent>,
    pub downloads: tempfile::TempDir,
    pub id: String,
}

/// Default test host: synthetic media, password "secret!" as permanent password, direct connections off.
pub async fn start_host(
    relay: &impl RelayUrl,
    f: impl FnOnce(&mut HostConfig, &mut SyntheticOptions),
) -> Host {
    start_host_with(relay, f, |_| {}).await
}

/// [`start_host`] with a change to the synthetic platform.
pub async fn start_host_with(
    relay: &impl RelayUrl,
    f: impl FnOnce(&mut HostConfig, &mut SyntheticOptions),
    p: impl FnOnce(&mut Platform),
) -> Host {
    start_host_as(relay, Identity::ephemeral(), f, p).await
}

/// [`start_host_with`] with a given identity (the same computer again, e.g. after a restart).
pub async fn start_host_as(
    relay: &impl RelayUrl,
    identity: Identity,
    f: impl FnOnce(&mut HostConfig, &mut SyntheticOptions),
    p: impl FnOnce(&mut Platform),
) -> Host {
    init_tracing();
    let downloads = tempfile::tempdir().unwrap();
    let mut synth = SyntheticOptions::default();
    let mut cfg = HostConfig {
        relay_url: relay.ws_url(),
        device_name: "Test Host".into(),
        accept_mode: AcceptMode::Ask,
        one_time_password: true,
        permanent_password: Some("secret!".into()),
        downloads_dir: Some(downloads.path().to_path_buf()),
        direct: DirectConfig {
            enabled: false,
            port: 0,
            gather_interfaces: false,
            extra_addrs: Vec::new(),
            offer_delay: Duration::ZERO,
        },
        ..HostConfig::default()
    };
    f(&mut cfg, &mut synth);
    let (mut platform, handles) = Platform::synthetic_with(synth);
    p(&mut platform);
    let (tx, events) = mpsc::unbounded_channel();
    let service = HostService::start(
        identity,
        platform,
        cfg,
        Arc::new(move |e| {
            let _ = tx.send(e);
        }),
    );
    let s = service.clone();
    wait_until(T, move || s.relay_status().status == RelayState::Online).await;
    let id = service.device_id();
    Host {
        service,
        handles,
        events,
        downloads,
        id,
    }
}

pub struct Viewer {
    pub session: ViewerSession,
    pub events: mpsc::UnboundedReceiver<SessionEvent>,
    pub video: mpsc::UnboundedReceiver<Vec<u8>>,
    pub handles: SyntheticHandles,
}

pub fn connect(relay: &impl RelayUrl, id: &str, f: impl FnOnce(&mut ViewerOptions)) -> Viewer {
    init_tracing();
    let (platform, handles) = Platform::synthetic_with(SyntheticOptions::default());
    let mut o = ViewerOptions::new(&relay.ws_url(), id);
    o.name = "Test Viewer".into();
    o.direct = false;
    f(&mut o);
    let session = ViewerSession::connect(o, platform);
    let (events, video) = attach(&session);
    Viewer {
        session,
        events,
        video,
        handles,
    }
}

/// Attaches channels to a session. The session runs before it is attached (a refusal from the relay can close it
/// within a millisecond), and what happened until then is only in the snapshot `attach` returns: it is queued
/// first, ahead of every later event, as an app window starts from the snapshot.
pub fn attach(
    session: &ViewerSession,
) -> (
    mpsc::UnboundedReceiver<SessionEvent>,
    mpsc::UnboundedReceiver<Vec<u8>>,
) {
    let (etx, events) = mpsc::unbounded_channel();
    let (vtx, video) = mpsc::unbounded_channel();
    let order = Arc::new(parking_lot::Mutex::new(()));
    let gate = order.clone();
    let snapshot_first = order.lock();
    let tx = etx.clone();
    let snap = session.attach(
        Arc::new(move |e| {
            let _queued_after_snapshot = gate.lock();
            let _ = tx.send(e);
        }),
        Arc::new(move |v| {
            let _ = vtx.send(v);
        }),
    );
    if let Some(h) = snap.host {
        let _ = etx.send(SessionEvent::Host(h));
    }
    let _ = etx.send(SessionEvent::Status {
        status: snap.status,
        sas: snap.sas,
        reason: snap.reason,
        code: snap.code,
    });
    drop(snapshot_first);
    (events, video)
}

pub async fn wait_until(timeout: Duration, cond: impl Fn() -> bool) {
    let deadline = tokio::time::Instant::now() + timeout;
    while !cond() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "condition not met within {timeout:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Waits for the first event for which `f` returns Some, dropping the others.
pub async fn next_matching<E: std::fmt::Debug, R>(
    rx: &mut mpsc::UnboundedReceiver<E>,
    timeout: Duration,
    what: &str,
    mut f: impl FnMut(&E) -> Option<R>,
) -> R {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        match tokio::time::timeout_at(deadline, rx.recv()).await {
            Ok(Some(e)) => {
                if let Some(r) = f(&e) {
                    return r;
                }
            }
            Ok(None) => panic!("event stream ended while waiting for {what}"),
            Err(_) => panic!("timed out waiting for {what}"),
        }
    }
}

pub async fn wait_status(v: &mut Viewer, status: SessionStatus) -> SessionEvent {
    next_matching(
        &mut v.events,
        T,
        &format!("status {status:?}"),
        |e| match e {
            SessionEvent::Status { status: s, .. } if *s == status => Some(e.clone()),
            _ => None,
        },
    )
    .await
}

/// Waits for `closed` and returns its code.
pub async fn wait_closed(v: &mut Viewer) -> (CloseCode, String) {
    match wait_status(v, SessionStatus::Closed).await {
        SessionEvent::Status { code, reason, .. } => {
            (code.expect("closed has a code"), reason.unwrap_or_default())
        }
        _ => unreachable!(),
    }
}

pub async fn next_frame(v: &mut Viewer) -> Vec<u8> {
    tokio::time::timeout(T, v.video.recv())
        .await
        .expect("no video frame in time")
        .expect("video channel ended")
}

pub fn sha256_file(p: &std::path::Path) -> String {
    use sha2::Digest;
    hex::encode(sha2::Sha256::digest(std::fs::read(p).unwrap()))
}

pub fn random_file(dir: &std::path::Path, name: &str, len: usize) -> std::path::PathBuf {
    let mut data = vec![0u8; len];
    let mut x: u64 = 0x9E3779B97F4A7C15 ^ len as u64;
    for b in data.iter_mut() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *b = x as u8;
    }
    let p = dir.join(name);
    std::fs::write(&p, data).unwrap();
    p
}
