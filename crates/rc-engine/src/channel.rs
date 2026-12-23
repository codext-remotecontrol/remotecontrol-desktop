//! The encrypted session channel shared by host and viewer sessions.
//!
//! * Sending: three priority lanes (control > video > bulk). One sender task picks the next message only when the
//!   current link's writer has room (queue of one message), seals it there (so counters follow wire order) and
//!   hands it to that link. File chunks therefore never hold up input or video by more than one chunk.
//! * Receiving: one receiver task reads all links, opens packets with a single [`Opener`] (strictly increasing
//!   counters) and forwards messages to the session.
//! * Paths: the relay link stays open all session. A direct link is probed with a sealed `Ping`/`Pong`; once our
//!   probe is answered we send `SwitchPath` as the last message on the old link and continue on the direct one.
//!   The receiver keeps reading the old link until the peer's `SwitchPath` and buffers the new link meanwhile, so
//!   order is kept. If the direct link dies, both sides fall back to the relay (`SwitchPath { to: None }`).
//!
//! Probe packets on a link that is not (yet) the receive path are opened with a separate per-link opener, so they
//! never disturb the main counter sequence; every other packet there is buffered untouched.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use rc_proto::cipher::{Opener, Role, Sealer, SessionKeys};
use rc_proto::msg::Msg;
use rc_proto::wire::{KIND_SEALED, MAX_MESSAGE};
use tokio::net::TcpStream;
use tokio::sync::{Notify, mpsc, oneshot};

use crate::api::PathKind;
use crate::link::{self, Link, LinkEnd, LinkEvent, LinkId, LinkTasks, PacketGroup};
use crate::trace::{self, Stage};

const RELAY: LinkId = 0;
/// Receive path sentinel: the peer switched to a direct link we no longer have.
const GONE: LinkId = LinkId::MAX;

const PING_EVERY: Duration = Duration::from_secs(2);
const MIN_RTT_WINDOW: Duration = Duration::from_secs(10);
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
const DIRECT_SILENCE: Duration = Duration::from_secs(6);
const SESSION_SILENCE: Duration = Duration::from_secs(15);
const MAX_BUFFERED: usize = 64 * 1024 * 1024;
const INBOX_HIGH: usize = 1024;
const INBOX_LOW: usize = 256;
/// The session's queue of received messages is also capped in bytes; reading the links pauses above it.
const INBOX_BYTES_HIGH: usize = 32 * 1024 * 1024;
const INBOX_BYTES_LOW: usize = 8 * 1024 * 1024;

pub(crate) const CONTROL_LANE: usize = 1024;
pub(crate) const VIDEO_LANE: usize = 4;
pub(crate) const BULK_LANE: usize = 8;

/// Why a channel ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CloseCause {
    Local,
    /// The relay reported that the peer left (4010) or the peer closed the last link.
    PeerLeft,
    Network(String),
    Timeout,
}

#[derive(Debug)]
pub(crate) enum ChannelEvent {
    Msg(Msg),
    Path {
        send: PathKind,
        recv: PathKind,
        fallback: bool,
    },
    Closed(CloseCause),
}

/// Send side of the three lanes. Clone freely.
#[derive(Clone)]
pub(crate) struct Outbox {
    control: mpsc::Sender<Msg>,
    video: mpsc::Sender<Msg>,
    bulk: mpsc::Sender<Msg>,
}

impl Outbox {
    pub async fn send(&self, m: Msg) -> bool {
        self.control.send(m).await.is_ok()
    }

    /// Control lane without waiting; false when full or closed.
    pub fn try_send(&self, m: Msg) -> bool {
        self.control.try_send(m).is_ok()
    }

    /// Control lane from a non-async thread.
    pub fn send_blocking(&self, m: Msg) -> bool {
        self.control.blocking_send(m).is_ok()
    }

    pub fn video_blocking(&self, m: Msg) -> bool {
        self.video.blocking_send(m).is_ok()
    }

    pub fn bulk_blocking(&self, m: Msg) -> bool {
        self.bulk.blocking_send(m).is_ok()
    }

    pub async fn bulk(&self, m: Msg) -> bool {
        self.bulk.send(m).await.is_ok()
    }

    pub fn is_closed(&self) -> bool {
        self.control.is_closed()
    }
}

#[derive(Default)]
pub(crate) struct ChannelStats {
    rtt_us: AtomicU64,
    /// Lowest RTT seen on the current path in the last [`MIN_RTT_WINDOW`] (base delay without queueing).
    min_rtt_us: AtomicU64,
    send_path: AtomicU8,
    recv_path: AtomicU8,
    pub bytes_in: AtomicU64,
    pub bytes_out: AtomicU64,
}

impl ChannelStats {
    pub fn rtt(&self) -> Option<Duration> {
        match self.rtt_us.load(Ordering::Relaxed) {
            0 => None,
            us => Some(Duration::from_micros(us)),
        }
    }

    pub fn min_rtt(&self) -> Option<Duration> {
        match self.min_rtt_us.load(Ordering::Relaxed) {
            0 => None,
            us => Some(Duration::from_micros(us)),
        }
    }

    #[cfg(test)]
    pub fn set_rtt(&self, rtt: Duration, min: Duration) {
        self.rtt_us.store(rtt.as_micros() as u64, Ordering::Relaxed);
        self.min_rtt_us
            .store(min.as_micros() as u64, Ordering::Relaxed);
    }
}

enum RxCmd {
    AddDirect {
        stream: TcpStream,
        kind: PathKind,
        result: Option<oneshot::Sender<bool>>,
    },
    Close {
        bye: Option<String>,
        done: oneshot::Sender<()>,
    },
    KillDirect,
    SendPath {
        kind: PathKind,
        fallback: bool,
    },
    /// The sender task lost its writer for this link.
    WriterGone(LinkId),
}

enum TxCmd {
    AddLink {
        id: LinkId,
        tx: mpsc::Sender<PacketGroup>,
        kind: PathKind,
    },
    RemoveLink(LinkId),
    SendOn(LinkId, Msg),
    Urgent(Msg),
    SwitchTo(LinkId),
    Close {
        bye: Option<String>,
        done: oneshot::Sender<()>,
    },
}

/// Handle to a running channel. Clone freely; the channel ends on [`ChannelHandle::close`], when the peer
/// leaves, or when every handle and the event receiver are dropped.
#[derive(Clone)]
pub(crate) struct ChannelHandle {
    pub outbox: Outbox,
    ctl: mpsc::UnboundedSender<RxCmd>,
    pub stats: Arc<ChannelStats>,
    /// Identifies this session on the host's direct listener.
    pub direct_tag: [u8; 16],
}

impl ChannelHandle {
    /// Offers a direct link (accepted by the host listener or dialed by the viewer). The result says whether the
    /// probe over it succeeded.
    pub fn add_direct(&self, stream: TcpStream, kind: PathKind) -> oneshot::Receiver<bool> {
        let (tx, rx) = oneshot::channel();
        let _ = self.ctl.send(RxCmd::AddDirect {
            stream,
            kind,
            result: Some(tx),
        });
        rx
    }

    /// Sends `Bye` (if given) as the last message, flushes and closes every link.
    pub async fn close(&self, bye: Option<String>) {
        let (tx, rx) = oneshot::channel();
        if self.ctl.send(RxCmd::Close { bye, done: tx }).is_ok() {
            let _ = tokio::time::timeout(Duration::from_secs(5), rx).await;
        }
    }

    /// Drops the direct link abruptly, as if the network went away (tests, diagnostics).
    pub fn kill_direct(&self) {
        let _ = self.ctl.send(RxCmd::KillDirect);
    }

    pub fn is_closed(&self) -> bool {
        self.ctl.is_closed()
    }
}

/// Session side of the event queue. Reading here lets the receiver resume when it paused for backpressure.
pub(crate) struct ChannelEvents {
    rx: mpsc::UnboundedReceiver<(ChannelEvent, usize)>,
    depth: Arc<AtomicUsize>,
    depth_bytes: Arc<AtomicUsize>,
    drained: Arc<Notify>,
}

impl ChannelEvents {
    pub async fn recv(&mut self) -> Option<ChannelEvent> {
        let (ev, n) = self.rx.recv().await?;
        let count = self.depth.fetch_sub(1, Ordering::AcqRel);
        let bytes = self.depth_bytes.fetch_sub(n, Ordering::AcqRel);
        if count == INBOX_LOW || (bytes >= INBOX_BYTES_LOW && bytes - n < INBOX_BYTES_LOW) {
            self.drained.notify_one();
        }
        Some(ev)
    }
}

/// Starts a channel over the paired relay link. `first_packet` is a sealed packet that was already read (the
/// viewer reads the host's first packet to find out which keys the host picked).
pub(crate) fn spawn(
    role: Role,
    keys: &SessionKeys,
    relay: Link,
    first_packet: Option<Vec<u8>>,
) -> (ChannelHandle, ChannelEvents) {
    let (sealer, opener) = keys.split(role);
    let (send_key, recv_key) = match role {
        Role::Viewer => (keys.viewer_to_host, keys.host_to_viewer),
        Role::Host => (keys.host_to_viewer, keys.viewer_to_host),
    };
    let (control_tx, control_rx) = mpsc::channel(CONTROL_LANE);
    let (video_tx, video_rx) = mpsc::channel(VIDEO_LANE);
    let (bulk_tx, bulk_rx) = mpsc::channel(BULK_LANE);
    let (ctl_tx, ctl_rx) = mpsc::unbounded_channel();
    let (tx_cmd, tx_cmd_rx) = mpsc::unbounded_channel();
    let (events_tx, events_rx) = mpsc::unbounded_channel();
    let (link_tx, link_rx) = mpsc::channel(64);
    let stats = Arc::new(ChannelStats::default());
    let depth = Arc::new(AtomicUsize::new(0));
    let depth_bytes = Arc::new(AtomicUsize::new(0));
    let drained = Arc::new(Notify::new());

    let (relay_tx, relay_tasks) = link::spawn(relay, RELAY, link_tx.clone());
    let _ = tx_cmd.send(TxCmd::AddLink {
        id: RELAY,
        tx: relay_tx,
        kind: PathKind::Relay,
    });
    let mut links = HashMap::new();
    links.insert(RELAY, RxLink::new(PathKind::Relay, relay_tasks, None));

    let sender = Sender {
        sealer,
        probe_sealer: Sealer::new(&probe_key(&send_key)),
        retx: Retransmit::default(),
        links: HashMap::new(),
        cur: RELAY,
        cmd: tx_cmd_rx,
        control: control_rx,
        video: video_rx,
        bulk: bulk_rx,
        lanes_open: [true; 3],
        rx_ctl: ctl_tx.clone(),
        stats: stats.clone(),
    };
    tokio::spawn(sender.run());

    let now = Instant::now();
    let receiver = Receiver {
        main: MainOpener::new(opener, recv_key),
        recv_key,
        links,
        recv: RELAY,
        recv_since: now,
        direct: None,
        next_id: 1,
        relay_alive: true,
        send_path: PathKind::Relay,
        ctl: ctl_rx,
        link_rx,
        link_tx,
        tx: tx_cmd,
        events: events_tx,
        depth: depth.clone(),
        depth_bytes: depth_bytes.clone(),
        drained: drained.clone(),
        stats: stats.clone(),
        started: now,
        last_rx: now,
        last_ping: now.checked_sub(PING_EVERY).unwrap_or(now),
        srtt_us: 0,
        min_rtt: None,
        resend_floor: 0,
        violation: None,
        bad_packets: 0,
        first_packet,
        shut: false,
    };
    tokio::spawn(receiver.run());

    let handle = ChannelHandle {
        outbox: Outbox {
            control: control_tx,
            video: video_tx,
            bulk: bulk_tx,
        },
        ctl: ctl_tx,
        stats,
        direct_tag: keys.direct_tag,
    };
    (
        handle,
        ChannelEvents {
            rx: events_rx,
            depth,
            depth_bytes,
            drained,
        },
    )
}

/// Probes of a new direct link use their own key and counter, so the main sequence stays gapless (see
/// [`MainOpener`]).
fn probe_key(key: &[u8; 32]) -> [u8; 32] {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    h.update(b"rc/v2/probe-key");
    h.update(key);
    h.finalize().into()
}

fn seal(sealer: &mut Sealer, msg: &Msg) -> Option<PacketGroup> {
    let plain = msg.encode();
    if plain.len() > MAX_MESSAGE {
        tracing::warn!(len = plain.len(), "dropping a message above the size limit");
        return None;
    }
    Some(sealer.seal(&plain))
}

/// Messages that must survive a dying direct link. Video, audio and file chunks have their own recovery; cursor
/// positions, acks and pings are superseded by the next one.
fn reliable(m: &Msg) -> bool {
    !matches!(
        m,
        Msg::VideoFrame { .. }
            | Msg::AudioFrame { .. }
            | Msg::FileChunk { .. }
            | Msg::CursorPos { .. }
            | Msg::VideoAck { .. }
            | Msg::Ping { .. }
            | Msg::Pong { .. }
            | Msg::SwitchPath { .. }
            | Msg::Resent { .. }
            | Msg::Bye { .. }
    )
}

const RETX_KEEP: Duration = Duration::from_secs(15);
const RETX_MAX: usize = 4096;

/// Recently sent control messages with the counter of their last packet.
#[derive(Default)]
struct Retransmit {
    kept: VecDeque<(Instant, u64, Msg)>,
}

impl Retransmit {
    fn keep(&mut self, group: &PacketGroup, m: Msg) {
        let Some(counter) = group.last().and_then(|p| packet_counter(p)) else {
            return;
        };
        let now = Instant::now();
        while self
            .kept
            .front()
            .is_some_and(|(t, _, _)| now.duration_since(*t) > RETX_KEEP)
            || self.kept.len() >= RETX_MAX
        {
            self.kept.pop_front();
        }
        self.kept.push_back((now, counter, m));
    }

    fn take(&mut self) -> Vec<(u64, Msg)> {
        self.kept.drain(..).map(|(_, c, m)| (c, m)).collect()
    }
}

// ------------------------------------------------------------------------------------------------- sender

struct Sender {
    sealer: Sealer,
    probe_sealer: Sealer,
    /// Control messages sent on the current direct link, kept to be sent again if it dies.
    retx: Retransmit,
    links: HashMap<LinkId, (mpsc::Sender<PacketGroup>, PathKind)>,
    cur: LinkId,
    cmd: mpsc::UnboundedReceiver<TxCmd>,
    control: mpsc::Receiver<Msg>,
    video: mpsc::Receiver<Msg>,
    bulk: mpsc::Receiver<Msg>,
    lanes_open: [bool; 3],
    rx_ctl: mpsc::UnboundedSender<RxCmd>,
    stats: Arc<ChannelStats>,
}

enum Step {
    Cmd(Option<TxCmd>),
    Permit(Result<mpsc::OwnedPermit<PacketGroup>, mpsc::error::SendError<()>>),
}

enum Next {
    Cmd(Option<TxCmd>),
    Msg(Option<Msg>, usize),
}

impl Sender {
    async fn run(mut self) {
        loop {
            let Some((cur_tx, _)) = self.links.get(&self.cur).cloned() else {
                match self.cmd.recv().await {
                    Some(c) => {
                        if !self.handle(c).await {
                            return;
                        }
                    }
                    None => return,
                }
                continue;
            };
            let step = tokio::select! {
                biased;
                c = self.cmd.recv() => Step::Cmd(c),
                p = cur_tx.reserve_owned() => Step::Permit(p),
            };
            match step {
                Step::Cmd(None) => return,
                Step::Cmd(Some(c)) => {
                    if !self.handle(c).await {
                        return;
                    }
                }
                Step::Permit(Err(_)) => self.writer_gone(self.cur).await,
                Step::Permit(Ok(permit)) => {
                    let [c_open, v_open, b_open] = self.lanes_open;
                    let next = tokio::select! {
                        biased;
                        c = self.cmd.recv() => Next::Cmd(c),
                        m = self.control.recv(), if c_open => Next::Msg(m, 0),
                        m = self.video.recv(), if v_open => Next::Msg(m, 1),
                        m = self.bulk.recv(), if b_open => Next::Msg(m, 2),
                    };
                    match next {
                        Next::Cmd(None) => return,
                        Next::Cmd(Some(TxCmd::Urgent(m))) | Next::Msg(Some(m), _) => {
                            if let Msg::VideoFrame { seq, .. } = &m {
                                trace::mark(*seq, Stage::Sent, Instant::now());
                            }
                            if let Some(group) = seal(&mut self.sealer, &m) {
                                self.count(&group);
                                if self.cur != RELAY && reliable(&m) {
                                    self.retx.keep(&group, m);
                                }
                                permit.send(group);
                            }
                        }
                        Next::Cmd(Some(c)) => {
                            drop(permit);
                            if !self.handle(c).await {
                                return;
                            }
                        }
                        Next::Msg(None, lane) => self.lanes_open[lane] = false,
                    }
                }
            }
        }
    }

    fn count(&self, group: &PacketGroup) {
        let n: usize = group.iter().map(|p| p.len()).sum();
        self.stats.bytes_out.fetch_add(n as u64, Ordering::Relaxed);
    }

    /// Seals `msg` and queues it on `link`, waiting for room at most a few seconds.
    async fn send_on(&mut self, link: LinkId, msg: &Msg) -> bool {
        let Some((tx, _)) = self.links.get(&link).cloned() else {
            return false;
        };
        let Ok(Ok(permit)) = tokio::time::timeout(Duration::from_secs(5), tx.reserve_owned()).await
        else {
            return false;
        };
        match seal(&mut self.sealer, msg) {
            Some(group) => {
                self.count(&group);
                permit.send(group);
                true
            }
            None => false,
        }
    }

    /// A probe ping or pong on a direct link, sealed with the probe key.
    async fn send_probe(&mut self, link: LinkId, msg: &Msg) {
        let Some((tx, _)) = self.links.get(&link).cloned() else {
            return;
        };
        if let Some(group) = seal(&mut self.probe_sealer, msg) {
            let _ = tokio::time::timeout(Duration::from_secs(5), tx.send(group)).await;
        }
    }

    async fn writer_gone(&mut self, link: LinkId) {
        self.links.remove(&link);
        let _ = self.rx_ctl.send(RxCmd::WriterGone(link));
        self.fall_back(link).await;
    }

    /// The current send link is gone: continue on the relay, announcing it there first.
    async fn fall_back(&mut self, dead: LinkId) {
        if self.cur != dead || dead == RELAY {
            return;
        }
        self.cur = RELAY;
        if self.links.contains_key(&RELAY) {
            self.send_on(RELAY, &Msg::SwitchPath { to: None }).await;
            // Whatever the dead link may have swallowed goes again; the receiver drops what it already had.
            let kept = self.retx.take();
            if !kept.is_empty() {
                tracing::debug!(
                    count = kept.len(),
                    "resending control messages on the relay"
                );
            }
            for (counter, msg) in kept {
                self.send_on(
                    RELAY,
                    &Msg::Resent {
                        counter,
                        msg: Box::new(msg),
                    },
                )
                .await;
            }
            self.set_path(PathKind::Relay, true);
        }
    }

    fn set_path(&self, kind: PathKind, fallback: bool) {
        self.stats.send_path.store(kind.code(), Ordering::Relaxed);
        let _ = self.rx_ctl.send(RxCmd::SendPath { kind, fallback });
    }

    /// Returns false when the task should end.
    async fn handle(&mut self, c: TxCmd) -> bool {
        match c {
            TxCmd::AddLink { id, tx, kind } => {
                self.links.insert(id, (tx, kind));
            }
            TxCmd::RemoveLink(id) => {
                self.links.remove(&id);
                self.fall_back(id).await;
            }
            TxCmd::SendOn(id, m) => {
                self.send_probe(id, &m).await;
            }
            TxCmd::Urgent(m) => {
                let cur = self.cur;
                self.send_on(cur, &m).await;
            }
            TxCmd::SwitchTo(id) => {
                if id != self.cur
                    && let Some((_, kind)) = self.links.get(&id).cloned()
                {
                    let old = self.cur;
                    if self.links.contains_key(&old) {
                        self.send_on(
                            old,
                            &Msg::SwitchPath {
                                to: kind.to_proto(),
                            },
                        )
                        .await;
                    }
                    self.cur = id;
                    self.set_path(kind, false);
                    tracing::debug!(?kind, "send path switched");
                }
            }
            TxCmd::Close { bye, done } => {
                if let Some(reason) = bye {
                    let cur = self.cur;
                    let ok = tokio::time::timeout(
                        Duration::from_secs(2),
                        self.send_on(cur, &Msg::Bye { reason }),
                    )
                    .await
                    .unwrap_or(false);
                    if !ok && cur != RELAY {
                        let _ = tokio::time::timeout(
                            Duration::from_secs(2),
                            self.send_on(
                                RELAY,
                                &Msg::Bye {
                                    reason: "closed".into(),
                                },
                            ),
                        )
                        .await;
                    }
                }
                self.links.clear();
                let _ = done.send(());
                return false;
            }
        }
        true
    }
}

// ----------------------------------------------------------------------------------------------- receiver

/// The session's opener plus our own counter check, so the opener can be reset after a path failure cut a
/// fragmented message in half (its partial buffer would otherwise corrupt the next message).
struct MainOpener {
    opener: Opener,
    key: [u8; 32],
    last: u64,
    mid_message: bool,
    /// One gap is expected after a path failure (packets lost with the dead link).
    gap_ok: bool,
}

enum OpenError {
    Proto(rc_proto::Error),
    /// A packet is missing: the relay (or a broken path) dropped it.
    Gap {
        expected: u64,
        got: u64,
    },
}

impl MainOpener {
    fn new(opener: Opener, key: [u8; 32]) -> Self {
        Self {
            opener,
            key,
            last: 0,
            mid_message: false,
            gap_ok: false,
        }
    }

    fn open(&mut self, packet: &[u8]) -> Result<Option<Vec<u8>>, OpenError> {
        let counter = packet_counter(packet).ok_or(OpenError::Proto(
            rc_proto::Error::Malformed("not a sealed packet"),
        ))?;
        if counter <= self.last {
            return Err(OpenError::Proto(rc_proto::Error::Replay));
        }
        if counter != self.last + 1 {
            if !self.gap_ok {
                return Err(OpenError::Gap {
                    expected: self.last + 1,
                    got: counter,
                });
            }
            if self.mid_message {
                self.opener = Opener::new(&self.key);
                self.mid_message = false;
            }
        }
        let r = self.opener.open(packet).map_err(OpenError::Proto)?;
        self.last = counter;
        self.gap_ok = false;
        self.mid_message = r.is_none();
        Ok(r)
    }
}

fn packet_counter(packet: &[u8]) -> Option<u64> {
    if packet.len() < 9 + 16 || packet[0] != KIND_SEALED {
        return None;
    }
    Some(u64::from_le_bytes(packet[1..9].try_into().ok()?))
}

struct Probe {
    nonce: u64,
    deadline: Instant,
    result: Option<oneshot::Sender<bool>>,
}

struct RxLink {
    kind: PathKind,
    tasks: LinkTasks,
    last_rx: Instant,
    buffer: VecDeque<Vec<u8>>,
    buffered: usize,
    probe_opener: Option<Opener>,
    probe: Option<Probe>,
    probed: bool,
}

impl RxLink {
    fn new(kind: PathKind, tasks: LinkTasks, probe_opener: Option<Opener>) -> Self {
        Self {
            kind,
            tasks,
            last_rx: Instant::now(),
            buffer: VecDeque::new(),
            buffered: 0,
            probe_opener,
            probe: None,
            probed: false,
        }
    }
}

struct Receiver {
    main: MainOpener,
    recv_key: [u8; 32],
    links: HashMap<LinkId, RxLink>,
    recv: LinkId,
    recv_since: Instant,
    direct: Option<LinkId>,
    next_id: LinkId,
    relay_alive: bool,
    send_path: PathKind,
    ctl: mpsc::UnboundedReceiver<RxCmd>,
    link_rx: mpsc::Receiver<LinkEvent>,
    link_tx: mpsc::Sender<LinkEvent>,
    tx: mpsc::UnboundedSender<TxCmd>,
    events: mpsc::UnboundedSender<(ChannelEvent, usize)>,
    depth: Arc<AtomicUsize>,
    depth_bytes: Arc<AtomicUsize>,
    drained: Arc<Notify>,
    stats: Arc<ChannelStats>,
    started: Instant,
    last_rx: Instant,
    last_ping: Instant,
    srtt_us: u64,
    min_rtt: Option<(u64, Instant)>,
    /// Highest counter processed before a direct link died; `Resent` messages at or below it were seen already.
    resend_floor: u64,
    /// Set when the stream lost integrity (a dropped packet); the channel closes.
    violation: Option<String>,
    bad_packets: u64,
    first_packet: Option<Vec<u8>>,
    shut: bool,
}

enum Flow {
    Continue,
    Stop(CloseCause),
}

impl Receiver {
    async fn run(mut self) {
        if let Some(p) = self.first_packet.take() {
            self.on_packet(RELAY, p);
        }
        let mut tick = tokio::time::interval(Duration::from_millis(250));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let cause = loop {
            let paused = self.depth.load(Ordering::Acquire) >= INBOX_HIGH
                || self.depth_bytes.load(Ordering::Acquire) >= INBOX_BYTES_HIGH;
            let flow = tokio::select! {
                biased;
                c = self.ctl.recv() => match c {
                    None => Flow::Stop(CloseCause::Local),
                    Some(RxCmd::Close { bye, done }) => {
                        self.shutdown(bye).await;
                        let _ = done.send(());
                        Flow::Stop(CloseCause::Local)
                    }
                    Some(c) => self.on_cmd(c),
                },
                ev = self.link_rx.recv(), if !paused => match ev {
                    Some(LinkEvent::Packet(id, p)) => {
                        self.stats.bytes_in.fetch_add(p.len() as u64, Ordering::Relaxed);
                        self.on_packet(id, p);
                        match self.violation.take() {
                            Some(v) => Flow::Stop(CloseCause::Network(v)),
                            None => Flow::Continue,
                        }
                    }
                    Some(LinkEvent::Closed(id, end)) => self.on_link_closed(id, end),
                    None => Flow::Stop(CloseCause::Local),
                },
                _ = self.drained.notified(), if paused => Flow::Continue,
                _ = tick.tick() => self.on_tick(),
            };
            if let Flow::Stop(cause) = flow {
                break cause;
            }
        };
        if !self.shut {
            self.shutdown(None).await;
        }
        for l in self.links.values() {
            l.tasks.reader.abort();
        }
        tracing::debug!(?cause, "channel closed");
        self.deliver(ChannelEvent::Closed(cause));
    }

    /// Lets the sender flush (and say `Bye`), then waits briefly for both sides to close: a socket closed with
    /// unread data is reset, and that could swallow the `Bye`.
    async fn shutdown(&mut self, bye: Option<String>) {
        self.shut = true;
        let (done_tx, done_rx) = oneshot::channel();
        if self.tx.send(TxCmd::Close { bye, done: done_tx }).is_ok() {
            let _ = tokio::time::timeout(Duration::from_secs(3), done_rx).await;
        }
        // Only the links' tasks hold senders now, so the queue ends with the last of them.
        self.link_tx = mpsc::channel(1).0;
        let closed = async { while self.link_rx.recv().await.is_some() {} };
        let _ = tokio::time::timeout(Duration::from_secs(2), closed).await;
        for l in self.links.values() {
            l.tasks.abort();
        }
    }

    fn deliver(&self, ev: ChannelEvent) {
        self.deliver_sized(ev, 0);
    }

    fn deliver_sized(&self, ev: ChannelEvent, bytes: usize) {
        self.depth.fetch_add(1, Ordering::AcqRel);
        self.depth_bytes.fetch_add(bytes, Ordering::AcqRel);
        let _ = self.events.send((ev, bytes));
    }

    /// Reports a path change; the RTT estimate starts over on the new path.
    fn emit_path(&mut self, fallback: bool) {
        // RTT estimates start over on the new path; ping right away.
        self.srtt_us = 0;
        self.min_rtt = None;
        self.last_ping = Instant::now()
            .checked_sub(PING_EVERY)
            .unwrap_or(self.last_ping);
        let recv = self.recv_kind();
        self.stats.recv_path.store(recv.code(), Ordering::Relaxed);
        self.deliver(ChannelEvent::Path {
            send: self.send_path,
            recv,
            fallback,
        });
    }

    fn recv_kind(&self) -> PathKind {
        self.links
            .get(&self.recv)
            .map(|l| l.kind)
            .unwrap_or(PathKind::Relay)
    }

    fn now_us(&self) -> u64 {
        self.started.elapsed().as_micros() as u64
    }

    fn on_cmd(&mut self, c: RxCmd) -> Flow {
        match c {
            RxCmd::AddDirect {
                stream,
                kind,
                result,
            } => self.add_direct(stream, kind, result),
            RxCmd::KillDirect => {
                if let Some(d) = self.direct {
                    return self.on_link_closed(d, LinkEnd::Error("killed".into()));
                }
            }
            RxCmd::SendPath { kind, fallback } => {
                self.send_path = kind;
                self.emit_path(fallback);
            }
            RxCmd::WriterGone(id) => {
                return self.on_link_closed(id, LinkEnd::Error("write failed".into()));
            }
            RxCmd::Close { .. } => unreachable!("handled in run"),
        }
        Flow::Continue
    }

    fn add_direct(
        &mut self,
        stream: TcpStream,
        kind: PathKind,
        result: Option<oneshot::Sender<bool>>,
    ) {
        if !self.relay_alive {
            if let Some(r) = result {
                let _ = r.send(false);
            }
            return;
        }
        if let Some(old) = self.direct {
            let in_use = self.recv == old || self.send_path != PathKind::Relay;
            if in_use {
                tracing::debug!("ignoring a second direct link while one is in use");
                if let Some(r) = result {
                    let _ = r.send(false);
                }
                return;
            }
            self.drop_link(old);
        }
        let id = self.next_id;
        self.next_id += 1;
        let (tx, tasks) = link::spawn(Link::Direct(stream), id, self.link_tx.clone());
        let _ = self.tx.send(TxCmd::AddLink { id, tx, kind });
        let mut l = RxLink::new(kind, tasks, Some(Opener::new(&probe_key(&self.recv_key))));
        let nonce = rand::random::<u64>() | (1 << 63);
        l.probe = Some(Probe {
            nonce,
            deadline: Instant::now() + PROBE_TIMEOUT,
            result,
        });
        self.links.insert(id, l);
        self.direct = Some(id);
        let _ = self.tx.send(TxCmd::SendOn(id, Msg::Ping { t: nonce }));
        tracing::debug!(?kind, "probing direct link");
    }

    fn drop_link(&mut self, id: LinkId) {
        // Everything processed so far came before what the peer may resend from this link.
        self.resend_floor = self.resend_floor.max(self.main.last);
        if let Some(mut l) = self.links.remove(&id) {
            l.tasks.abort();
            if let Some(p) = l.probe.take().and_then(|p| p.result) {
                let _ = p.send(false);
            }
        }
        if self.direct == Some(id) {
            self.direct = None;
        }
        let _ = self.tx.send(TxCmd::RemoveLink(id));
    }

    fn on_packet(&mut self, id: LinkId, p: Vec<u8>) {
        let now = Instant::now();
        self.last_rx = now;
        let Some(link) = self.links.get_mut(&id) else {
            return;
        };
        link.last_rx = now;
        if id == self.recv {
            // A late probe can still arrive right after the switch; it never enters the main sequence.
            if id == RELAY || !self.side_probe(id, &p) {
                self.process(id, &p);
            }
        } else if id == RELAY {
            // While we read a direct link the peer sends nothing on the relay unless it fell back.
            tracing::debug!("peer fell back to the relay");
            if let Some(d) = self.direct {
                self.drop_link(d);
            }
            self.set_recv(RELAY, true);
            self.process(RELAY, &p);
        } else if !self.side_probe(id, &p) {
            let link = self.links.get_mut(&id).expect("checked above");
            link.buffered += p.len();
            link.buffer.push_back(p);
            if link.buffered > MAX_BUFFERED {
                tracing::warn!(
                    "direct link buffered too much while waiting for the peer to switch"
                );
                self.drop_link(id);
            }
        }
        self.drain();
    }

    /// Handles probe pings and pongs on a direct link that is not the receive path. Returns true when consumed.
    fn side_probe(&mut self, id: LinkId, p: &[u8]) -> bool {
        let Some(link) = self.links.get_mut(&id) else {
            return true;
        };
        let Some(opener) = link.probe_opener.as_mut() else {
            return false;
        };
        let msg = match opener.open(p) {
            Ok(Some(bytes)) => Msg::decode(&bytes).ok(),
            _ => None,
        };
        match msg {
            Some(Msg::Ping { t }) => {
                let _ = self.tx.send(TxCmd::SendOn(id, Msg::Pong { t }));
                true
            }
            Some(Msg::Pong { t }) => {
                self.on_pong(id, t);
                true
            }
            _ => false,
        }
    }

    fn on_pong(&mut self, id: LinkId, t: u64) {
        if let Some(link) = self.links.get_mut(&id)
            && link.probe.as_ref().is_some_and(|p| p.nonce == t)
        {
            let probe = link.probe.take().expect("checked");
            link.probed = true;
            if let Some(r) = probe.result {
                let _ = r.send(true);
            }
            tracing::debug!(kind = ?link.kind, "direct link probed");
            let _ = self.tx.send(TxCmd::SwitchTo(id));
            return;
        }
        let now = self.now_us();
        if t <= now && now - t < 60_000_000 {
            let sample = now - t;
            self.srtt_us = if self.srtt_us == 0 {
                sample
            } else {
                (self.srtt_us * 7 + sample) / 8
            };
            self.stats
                .rtt_us
                .store(self.srtt_us.max(1), Ordering::Relaxed);
            let fresh = self
                .min_rtt
                .is_none_or(|(m, at)| sample <= m || at.elapsed() > MIN_RTT_WINDOW);
            if fresh {
                self.min_rtt = Some((sample, Instant::now()));
                self.stats
                    .min_rtt_us
                    .store(sample.max(1), Ordering::Relaxed);
            }
        }
    }

    fn process(&mut self, id: LinkId, p: &[u8]) {
        let bytes = match self.main.open(p) {
            Ok(Some(b)) => b,
            Ok(None) => return,
            Err(OpenError::Gap { expected, got }) => {
                tracing::warn!(expected, got, "packets are missing, closing the session");
                self.violation = Some(format!("packets {expected}..{got} never arrived"));
                return;
            }
            Err(OpenError::Proto(e)) => {
                self.bad_packets += 1;
                if self.bad_packets <= 10 || self.bad_packets.is_power_of_two() {
                    tracing::warn!(
                        count = self.bad_packets,
                        "dropping a packet that does not open: {e}"
                    );
                }
                return;
            }
        };
        let msg = match Msg::decode(&bytes) {
            Ok(m) => m,
            Err(e) => {
                tracing::warn!("dropping an undecodable message: {e}");
                return;
            }
        };
        match msg {
            Msg::SwitchPath { to } => {
                if to.is_some() {
                    let target = self.direct.unwrap_or(GONE);
                    if target != id {
                        self.set_recv(target, false);
                    }
                } else if id != RELAY {
                    self.set_recv(RELAY, false);
                }
            }
            Msg::Ping { t } => {
                let _ = self.tx.send(TxCmd::Urgent(Msg::Pong { t }));
            }
            Msg::Pong { t } => self.on_pong(id, t),
            Msg::Resent { counter, msg } => {
                let internal = matches!(
                    *msg,
                    Msg::Resent { .. }
                        | Msg::SwitchPath { .. }
                        | Msg::Ping { .. }
                        | Msg::Pong { .. }
                );
                if counter > self.resend_floor && !internal {
                    self.deliver_sized(ChannelEvent::Msg(*msg), bytes.len());
                }
            }
            m => self.deliver_sized(ChannelEvent::Msg(m), bytes.len()),
        }
    }

    fn set_recv(&mut self, id: LinkId, fallback: bool) {
        if self.recv == id {
            return;
        }
        self.recv = id;
        self.recv_since = Instant::now();
        if fallback {
            self.main.gap_ok = true;
        }
        if let Some(l) = self.links.get_mut(&id) {
            l.last_rx = Instant::now();
        }
        tracing::debug!(kind = ?self.recv_kind(), fallback, "receive path switched");
        self.emit_path(fallback);
    }

    /// Processes buffered packets of the receive path (following further switches).
    fn drain(&mut self) {
        loop {
            let id = self.recv;
            let Some(p) = self.links.get_mut(&id).and_then(|l| {
                let p = l.buffer.pop_front()?;
                l.buffered -= p.len();
                Some(p)
            }) else {
                return;
            };
            self.process(id, &p);
        }
    }

    fn on_link_closed(&mut self, id: LinkId, end: LinkEnd) -> Flow {
        if !self.links.contains_key(&id) {
            return Flow::Continue;
        }
        if id == RELAY {
            self.relay_alive = false;
            let direct_ok = self
                .direct
                .is_some_and(|d| self.recv == d && self.links[&d].probed);
            let cause = match &end {
                LinkEnd::Relay {
                    code: Some(rc_proto::relay::close::PEER_LEFT),
                    ..
                } => CloseCause::PeerLeft,
                other => CloseCause::Network(other.to_string()),
            };
            if !direct_ok {
                return Flow::Stop(cause);
            }
            tracing::info!("relay link lost ({end}), continuing on the direct link");
            if let Some(l) = self.links.remove(&RELAY) {
                l.tasks.abort();
            }
            let _ = self.tx.send(TxCmd::RemoveLink(RELAY));
            return Flow::Continue;
        }
        tracing::info!("direct link closed: {end}");
        let was_recv = self.recv == id;
        self.drop_link(id);
        if !self.relay_alive {
            return Flow::Stop(CloseCause::Network(format!("direct link lost: {end}")));
        }
        if was_recv || self.recv == GONE {
            self.set_recv(RELAY, true);
            self.drain();
        }
        Flow::Continue
    }

    fn on_tick(&mut self) -> Flow {
        let now = Instant::now();
        if self.events.is_closed() {
            return Flow::Stop(CloseCause::Local);
        }
        if now.duration_since(self.last_rx) > SESSION_SILENCE {
            return Flow::Stop(CloseCause::Timeout);
        }
        if now.duration_since(self.last_ping) >= PING_EVERY {
            self.last_ping = now;
            let _ = self.tx.send(TxCmd::Urgent(Msg::Ping { t: self.now_us() }));
        }
        let expired: Vec<LinkId> = self
            .links
            .iter()
            .filter(|(_, l)| l.probe.as_ref().is_some_and(|p| now > p.deadline))
            .map(|(id, _)| *id)
            .collect();
        for id in expired {
            tracing::debug!("direct probe timed out");
            self.drop_link(id);
        }
        if self.recv != RELAY
            && now.duration_since(self.recv_since) > Duration::from_secs(5)
            && let Some(l) = self.links.get_mut(&self.recv)
        {
            l.probe_opener = None;
        }
        if self.recv == GONE && now.duration_since(self.recv_since) > DIRECT_SILENCE {
            self.set_recv(RELAY, true);
            self.drain();
        }
        if let Some(d) = self.direct {
            let l = &self.links[&d];
            if l.probed && now.duration_since(l.last_rx) > DIRECT_SILENCE {
                return self.on_link_closed(d, LinkEnd::Error("direct link silent".into()));
            }
        }
        Flow::Continue
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys() -> SessionKeys {
        SessionKeys {
            viewer_to_host: [1; 32],
            host_to_viewer: [2; 32],
            direct_tag: [3; 16],
            sas: "123456".into(),
        }
    }

    #[test]
    fn main_opener_resets_after_a_cut_message() {
        let k = keys();
        let (mut s, _) = k.split(Role::Viewer);
        let (_, o) = k.split(Role::Host);
        let mut m = MainOpener::new(o, k.viewer_to_host);
        let big = s.seal(&vec![7u8; rc_proto::wire::MAX_FRAGMENT * 2 + 5]);
        assert_eq!(big.len(), 3);
        assert!(m.open(&big[0]).ok().unwrap().is_none());
        // the rest of the big message is lost with a dead link; after the fallback the next message opens cleanly
        m.gap_ok = true;
        let small = s.seal(b"after").remove(0);
        assert_eq!(m.open(&small).ok().unwrap().unwrap(), b"after");
        assert!(matches!(
            m.open(&big[1]),
            Err(OpenError::Proto(rc_proto::Error::Replay))
        ));
        assert!(m.open(&[KIND_SEALED, 1, 2]).is_err());
    }

    #[test]
    fn a_dropped_packet_is_detected() {
        let k = keys();
        let (mut s, _) = k.split(Role::Viewer);
        let (_, o) = k.split(Role::Host);
        let mut m = MainOpener::new(o, k.viewer_to_host);
        let a = s.seal(b"key down").remove(0);
        let _dropped = s.seal(b"key up").remove(0);
        let c = s.seal(b"next").remove(0);
        assert!(m.open(&a).is_ok());
        assert!(matches!(
            m.open(&c),
            Err(OpenError::Gap {
                expected: 2,
                got: 3
            })
        ));
    }
}
