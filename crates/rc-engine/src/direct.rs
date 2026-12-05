//! Direct path (LAN, Tailscale): the host's TCP listener shared by all sessions, candidate addresses, the
//! viewer's parallel dialing, and path classification.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures_util::StreamExt;
use futures_util::stream::FuturesUnordered;
use parking_lot::Mutex;
use rc_proto::wire::{DIRECT_MAGIC, direct_proof, direct_route_id, verify_direct_proof};
use socket2::{Domain, Protocol, Socket, Type};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, mpsc};
use tokio::task::JoinHandle;

use crate::api::PathKind;

pub(crate) const DIAL_TIMEOUT: Duration = Duration::from_millis(1500);
/// Time a new connection has to prove which session it belongs to.
const TAG_TIMEOUT: Duration = Duration::from_secs(2);
/// Connections still proving their session, at most; more are closed right away.
const MAX_UNPROVEN: usize = 32;
const MAX_CANDIDATES: usize = 16;

/// A direct connection handed to a session, with the kind of path it is.
pub(crate) type DirectRoute = mpsc::UnboundedSender<(TcpStream, PathKind)>;

fn unmap(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6
            .to_ipv4_mapped()
            .map(IpAddr::V4)
            .unwrap_or(IpAddr::V6(v6)),
        v4 => v4,
    }
}

pub(crate) fn is_tailscale(ip: IpAddr) -> bool {
    match unmap(ip) {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            o[0] == 100 && (64..128).contains(&o[1])
        }
        IpAddr::V6(v6) => {
            let s = v6.segments();
            s[0] == 0xfd7a && s[1] == 0x115c && s[2] == 0xa1e0
        }
    }
}

fn is_lan(ip: IpAddr) -> bool {
    match unmap(ip) {
        IpAddr::V4(v4) => v4.is_private() || v4.is_loopback() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            let s0 = v6.segments()[0];
            v6.is_loopback() || (s0 & 0xfe00) == 0xfc00 || (s0 & 0xffc0) == 0xfe80
        }
    }
}

/// What kind of direct path an address gives.
pub(crate) fn classify(ip: IpAddr) -> PathKind {
    if is_tailscale(ip) {
        PathKind::Tailscale
    } else if is_lan(ip) {
        PathKind::Lan
    } else {
        PathKind::Direct
    }
}

fn usable(ip: IpAddr, loopback: bool) -> bool {
    if ip.is_unspecified() || ip.is_multicast() {
        return false;
    }
    if ip.is_loopback() {
        return loopback;
    }
    match ip {
        IpAddr::V4(v4) => !v4.is_link_local() && !v4.is_broadcast() && !v4.is_documentation(),
        IpAddr::V6(v6) => {
            let s0 = v6.segments()[0];
            (s0 & 0xffc0) != 0xfe80 && v6.to_ipv4_mapped().is_none()
        }
    }
}

/// Addresses of this computer worth offering as direct candidates: LAN and Tailscale only (the listener is never
/// exposed on a public address).
pub(crate) fn local_ips() -> Vec<IpAddr> {
    let mut ips: Vec<IpAddr> = match if_addrs::get_if_addrs() {
        Ok(list) => list
            .into_iter()
            .filter(|i| i.oper_status != if_addrs::IfOperStatus::Down)
            .map(|i| i.ip())
            .filter(|ip| usable(*ip, false) && classify(*ip) != PathKind::Direct)
            .collect(),
        Err(e) => {
            tracing::warn!("listing network interfaces failed: {e}");
            Vec::new()
        }
    };
    ips.sort_by_key(|ip| {
        let rank = match (classify(*ip), ip.is_ipv4()) {
            (PathKind::Lan, true) => 0,
            (PathKind::Tailscale, true) => 1,
            (PathKind::Tailscale, false) => 2,
            (PathKind::Lan, false) => 3,
            (_, true) => 4,
            _ => 5,
        };
        (rank, *ip)
    });
    ips.dedup();
    ips.truncate(MAX_CANDIDATES);
    ips
}

fn bind(addr: SocketAddr) -> std::io::Result<TcpListener> {
    let domain = if addr.is_ipv4() {
        Domain::IPV4
    } else {
        Domain::IPV6
    };
    let s = Socket::new(domain, Type::STREAM, Some(Protocol::TCP))?;
    if addr.is_ipv6() {
        s.set_only_v6(true)?;
    }
    #[cfg(unix)]
    s.set_reuse_address(true)?;
    s.bind(&addr.into())?;
    s.listen(128)?;
    s.set_nonblocking(true)?;
    TcpListener::from_std(s.into())
}

fn bind_with_fallback(ip: IpAddr, port: u16) -> Option<TcpListener> {
    if port != 0 {
        match bind(SocketAddr::new(ip, port)) {
            Ok(l) => return Some(l),
            Err(e) => tracing::debug!(
                "direct listener {ip}:{port} unavailable ({e}), using a random port"
            ),
        }
    }
    match bind(SocketAddr::new(ip, 0)) {
        Ok(l) => Some(l),
        Err(e) => {
            tracing::debug!("direct listener on {ip} unavailable: {e}");
            None
        }
    }
}

struct Route {
    tag: [u8; 16],
    tx: DirectRoute,
}

type Routes = Arc<Mutex<HashMap<[u8; 16], Route>>>;

/// The direct listener shared by all host sessions. It listens only on the addresses it offers, and routes each
/// connection to its session once the viewer proved it knows the session's direct tag. Dropped (all sockets
/// closed) when the last session holding it ends.
pub(crate) struct DirectListener {
    port: u16,
    routes: Routes,
    unproven: Arc<Semaphore>,
    bound: Mutex<HashMap<IpAddr, (u16, JoinHandle<()>)>>,
    closed: AtomicBool,
}

impl Drop for DirectListener {
    fn drop(&mut self) {
        self.close();
    }
}

impl DirectListener {
    /// A listener that prefers `port` (falling back to a random one per address). Binds nothing yet.
    pub fn new(port: u16) -> Self {
        Self {
            port,
            routes: Arc::default(),
            unproven: Arc::new(Semaphore::new(MAX_UNPROVEN)),
            bound: Mutex::default(),
            closed: AtomicBool::new(false),
        }
    }

    /// Listens on those of `ips` not bound yet. Returns `ip:port` candidates for all of `ips` that are bound.
    pub fn listen_on(&self, ips: &[IpAddr]) -> Vec<String> {
        if self.closed.load(Ordering::Relaxed) {
            return Vec::new();
        }
        let mut bound = self.bound.lock();
        for ip in ips {
            if bound.contains_key(ip) {
                continue;
            }
            let Some(l) = bind_with_fallback(*ip, self.port) else {
                continue;
            };
            let Ok(addr) = l.local_addr() else { continue };
            tracing::info!(%addr, "direct listener ready");
            let task = tokio::spawn(accept_loop(l, self.routes.clone(), self.unproven.clone()));
            bound.insert(*ip, (addr.port(), task));
        }
        ips.iter()
            .filter_map(|ip| {
                let (port, _) = bound.get(ip)?;
                Some(SocketAddr::new(*ip, *port).to_string())
            })
            .collect()
    }

    /// Stops listening on all addresses.
    pub fn close(&self) {
        self.closed.store(true, Ordering::Relaxed);
        for (_, (_, task)) in self.bound.lock().drain() {
            task.abort();
        }
    }

    pub fn register(&self, tag: [u8; 16], tx: DirectRoute) {
        self.routes
            .lock()
            .insert(direct_route_id(&tag), Route { tag, tx });
    }

    pub fn unregister(&self, tag: &[u8; 16]) {
        self.routes.lock().remove(&direct_route_id(tag));
    }
}

async fn accept_loop(listener: TcpListener, routes: Routes, unproven: Arc<Semaphore>) {
    loop {
        match listener.accept().await {
            Ok((stream, peer)) => {
                let Ok(permit) = unproven.clone().try_acquire_owned() else {
                    tracing::debug!(%peer, "too many unproven direct connections, closing one");
                    continue;
                };
                let routes = routes.clone();
                tokio::spawn(async move {
                    let _ = stream.set_nodelay(true);
                    let proven =
                        tokio::time::timeout(TAG_TIMEOUT, challenge(stream, &routes)).await;
                    drop(permit);
                    match proven {
                        Ok(Some((stream, tx))) => {
                            let _ = tx.send((stream, classify(peer.ip())));
                        }
                        _ => tracing::debug!(%peer, "direct connection did not prove a session"),
                    }
                });
            }
            Err(e) => {
                tracing::debug!("direct accept failed: {e}");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
}

/// Host side of the direct hello: route id, then a nonce the viewer must answer with the session's proof.
async fn challenge(mut stream: TcpStream, routes: &Routes) -> Option<(TcpStream, DirectRoute)> {
    let mut hello = [0u8; 20];
    stream.read_exact(&mut hello).await.ok()?;
    if &hello[..4] != DIRECT_MAGIC {
        return None;
    }
    let id: [u8; 16] = hello[4..].try_into().ok()?;
    let tag = routes.lock().get(&id).map(|r| r.tag)?;
    let nonce: [u8; 16] = rand::random();
    stream.write_all(&nonce).await.ok()?;
    let mut proof = [0u8; 32];
    stream.read_exact(&mut proof).await.ok()?;
    if !verify_direct_proof(&tag, &nonce, &proof) {
        return None;
    }
    let tx = routes.lock().get(&id).map(|r| r.tx.clone())?;
    Some((stream, tx))
}

/// Viewer side of the direct hello.
async fn prove(stream: &mut TcpStream, tag: &[u8; 16]) -> std::io::Result<()> {
    let mut hello = Vec::with_capacity(20);
    hello.extend_from_slice(DIRECT_MAGIC);
    hello.extend_from_slice(&direct_route_id(tag));
    stream.write_all(&hello).await?;
    let mut nonce = [0u8; 16];
    stream.read_exact(&mut nonce).await?;
    stream.write_all(&direct_proof(tag, &nonce)).await
}

/// Parses candidate strings, dropping garbage and addresses we must not dial.
pub(crate) fn parse_candidates(addrs: &[String], allow_loopback: bool) -> Vec<SocketAddr> {
    let mut out: Vec<SocketAddr> = addrs
        .iter()
        .take(MAX_CANDIDATES * 2)
        .filter_map(|a| a.parse::<SocketAddr>().ok())
        .filter(|a| a.port() != 0 && usable(a.ip(), allow_loopback))
        .collect();
    out.dedup();
    out
}

/// Connects to all candidates in parallel; the first that answers and accepts the session's proof wins. The
/// others are dropped.
pub(crate) async fn dial(
    candidates: &[SocketAddr],
    tag: [u8; 16],
) -> Option<(TcpStream, SocketAddr)> {
    let mut pending: FuturesUnordered<_> = candidates
        .iter()
        .map(|addr| async move {
            let r = tokio::time::timeout(DIAL_TIMEOUT, TcpStream::connect(addr)).await;
            (*addr, r)
        })
        .collect();
    while let Some((addr, r)) = pending.next().await {
        match r {
            Ok(Ok(mut stream)) => {
                let _ = stream.set_nodelay(true);
                match tokio::time::timeout(TAG_TIMEOUT, prove(&mut stream, &tag)).await {
                    Ok(Ok(())) => return Some((stream, addr)),
                    Ok(Err(e)) => tracing::debug!(%addr, "direct hello failed: {e}"),
                    Err(_) => tracing::debug!(%addr, "direct hello timed out"),
                }
            }
            Ok(Err(e)) => tracing::debug!(%addr, "direct dial failed: {e}"),
            Err(_) => tracing::debug!(%addr, "direct dial timed out"),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn classification() {
        assert_eq!(classify(ip("100.101.102.103")), PathKind::Tailscale);
        assert_eq!(classify(ip("100.63.0.1")), PathKind::Direct);
        assert_eq!(classify(ip("100.128.0.1")), PathKind::Direct);
        assert_eq!(classify(ip("fd7a:115c:a1e0::1")), PathKind::Tailscale);
        assert_eq!(classify(ip("192.168.1.10")), PathKind::Lan);
        assert_eq!(classify(ip("10.0.0.1")), PathKind::Lan);
        assert_eq!(classify(ip("172.16.5.4")), PathKind::Lan);
        assert_eq!(classify(ip("127.0.0.1")), PathKind::Lan);
        assert_eq!(classify(ip("::ffff:192.168.1.2")), PathKind::Lan);
        assert_eq!(classify(ip("::ffff:100.64.0.1")), PathKind::Tailscale);
        assert_eq!(classify(ip("fd12::1")), PathKind::Lan);
        assert_eq!(classify(ip("8.8.8.8")), PathKind::Direct);
        assert_eq!(classify(ip("2001:db8::1")), PathKind::Direct);
    }

    #[test]
    fn candidate_parsing() {
        let c = parse_candidates(
            &[
                "192.168.1.2:21118".into(),
                "[fd7a:115c:a1e0::5]:21118".into(),
                "127.0.0.1:1".into(),
                "garbage".into(),
                "0.0.0.0:5".into(),
                "224.0.0.1:5".into(),
                "[fe80::1]:5".into(),
                "10.0.0.1:0".into(),
            ],
            false,
        );
        assert_eq!(
            c,
            vec![
                "192.168.1.2:21118".parse().unwrap(),
                "[fd7a:115c:a1e0::5]:21118".parse().unwrap()
            ]
        );
        assert_eq!(parse_candidates(&["127.0.0.1:1".into()], true).len(), 1);
        for ip in local_ips() {
            assert!(!ip.is_loopback());
        }
    }

    fn loopback(port: u16) -> SocketAddr {
        SocketAddr::new(ip("127.0.0.1"), port)
    }

    async fn closed_by_peer(s: &mut TcpStream, within: Duration) -> bool {
        let mut b = [0u8; 64];
        loop {
            match tokio::time::timeout(within, s.read(&mut b)).await {
                Ok(Ok(0)) | Ok(Err(_)) => return true,
                Ok(Ok(_)) => {}
                Err(_) => return false,
            }
        }
    }

    #[tokio::test]
    async fn listener_routes_by_proof() {
        let l = DirectListener::new(0);
        let (tx, mut rx) = mpsc::unbounded_channel();
        l.register([7; 16], tx);
        let cands = l.listen_on(&[ip("127.0.0.1")]);
        assert_eq!(cands.len(), 1);
        let addr: SocketAddr = cands[0].parse().unwrap();
        // unknown session: closed without a challenge
        assert!(dial(&[addr], [1; 16]).await.is_none());
        // the old cleartext tag does not work any more
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(b"RCD1").await.unwrap();
        s.write_all(&[7; 16]).await.unwrap();
        assert!(closed_by_peer(&mut s, Duration::from_secs(3)).await);
        // the route id alone is not enough: a wrong proof is refused
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(DIRECT_MAGIC).await.unwrap();
        s.write_all(&direct_route_id(&[7; 16])).await.unwrap();
        let mut nonce = [0u8; 16];
        s.read_exact(&mut nonce).await.unwrap();
        s.write_all(&direct_proof(&[8; 16], &nonce)).await.unwrap();
        assert!(closed_by_peer(&mut s, Duration::from_secs(3)).await);
        assert!(rx.try_recv().is_err());
        // right session, racing with an unreachable candidate
        let dead = loopback(1);
        let (_s, won) = dial(&[dead, addr], [7; 16]).await.unwrap();
        assert_eq!(won, addr);
        let (_stream, kind) = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(kind, PathKind::Lan);
    }

    #[tokio::test]
    async fn listens_only_where_offered_and_until_dropped() {
        let l = DirectListener::new(0);
        let cands = l.listen_on(&[ip("127.0.0.1")]);
        let addr: SocketAddr = cands[0].parse().unwrap();
        assert!(TcpStream::connect(addr).await.is_ok());
        for other in local_ips().into_iter().filter(|i| i.is_ipv4()).take(2) {
            assert!(
                TcpStream::connect(SocketAddr::new(other, addr.port()))
                    .await
                    .is_err(),
                "not listening on {other}"
            );
        }
        drop(l);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(
            TcpStream::connect(addr).await.is_err(),
            "closed when dropped"
        );
    }

    #[tokio::test]
    async fn silent_connections_are_limited() {
        let l = DirectListener::new(0);
        let (tx, mut rx) = mpsc::unbounded_channel();
        l.register([7; 16], tx);
        let addr: SocketAddr = l.listen_on(&[ip("127.0.0.1")])[0].parse().unwrap();
        let mut idle = Vec::new();
        for _ in 0..MAX_UNPROVEN {
            idle.push(TcpStream::connect(addr).await.unwrap());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        // all slots taken: the next one is closed at once, even with the right proof
        assert!(dial(&[addr], [7; 16]).await.is_none());
        // the silent ones are dropped after TAG_TIMEOUT, then it works again
        let started = std::time::Instant::now();
        assert!(closed_by_peer(&mut idle[0], TAG_TIMEOUT * 2).await);
        assert!(started.elapsed() <= TAG_TIMEOUT + Duration::from_millis(500));
        assert!(dial(&[addr], [7; 16]).await.is_some());
        assert!(
            tokio::time::timeout(Duration::from_secs(2), rx.recv())
                .await
                .unwrap()
                .is_some()
        );
    }
}
