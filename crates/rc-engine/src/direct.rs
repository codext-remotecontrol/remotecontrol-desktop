//! Direct path (LAN, Tailscale): the host's TCP listener shared by all sessions, candidate addresses, the
//! viewer's parallel dialing, and path classification.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use futures_util::stream::FuturesUnordered;
use parking_lot::Mutex;
use rc_proto::wire::DIRECT_MAGIC;
use socket2::{Domain, Protocol, Socket, Type};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::api::PathKind;

pub(crate) const DIAL_TIMEOUT: Duration = Duration::from_millis(1500);
const TAG_TIMEOUT: Duration = Duration::from_secs(5);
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

/// Addresses of this computer worth offering as direct candidates (LAN, Tailscale, global IPv6).
pub(crate) fn local_ips() -> Vec<IpAddr> {
    let mut ips: Vec<IpAddr> = match if_addrs::get_if_addrs() {
        Ok(list) => list
            .into_iter()
            .filter(|i| i.oper_status != if_addrs::IfOperStatus::Down)
            .map(|i| i.ip())
            .filter(|ip| usable(*ip, false))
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

/// One TCP listener (IPv4 + IPv6) for all host sessions; routes each connection by its direct tag.
pub(crate) struct DirectListener {
    routes: Arc<Mutex<HashMap<[u8; 16], DirectRoute>>>,
    v4_port: Option<u16>,
    v6_port: Option<u16>,
    tasks: Vec<JoinHandle<()>>,
}

impl Drop for DirectListener {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
    }
}

impl DirectListener {
    /// Binds `port` (falling back to a random port) on all IPv4 and IPv6 addresses.
    pub fn bind(port: u16) -> std::io::Result<Self> {
        let v4 = bind_with_fallback(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port);
        let v4_port = v4
            .as_ref()
            .and_then(|l| l.local_addr().ok())
            .map(|a| a.port());
        let v6 = bind_with_fallback(IpAddr::V6(Ipv6Addr::UNSPECIFIED), v4_port.unwrap_or(port));
        let v6_port = v6
            .as_ref()
            .and_then(|l| l.local_addr().ok())
            .map(|a| a.port());
        if v4.is_none() && v6.is_none() {
            return Err(std::io::Error::other("no direct listener could be bound"));
        }
        let routes: Arc<Mutex<HashMap<[u8; 16], DirectRoute>>> = Arc::default();
        let tasks = [v4, v6]
            .into_iter()
            .flatten()
            .map(|l| tokio::spawn(accept_loop(l, routes.clone())))
            .collect();
        tracing::info!(?v4_port, ?v6_port, "direct listener ready");
        Ok(Self {
            routes,
            v4_port,
            v6_port,
            tasks,
        })
    }

    pub fn register(&self, tag: [u8; 16], route: DirectRoute) {
        self.routes.lock().insert(tag, route);
    }

    pub fn unregister(&self, tag: &[u8; 16]) {
        self.routes.lock().remove(tag);
    }

    /// `ip:port` strings for the given local addresses.
    pub fn candidates(&self, ips: &[IpAddr]) -> Vec<String> {
        ips.iter()
            .filter_map(|ip| {
                let port = if ip.is_ipv4() {
                    self.v4_port
                } else {
                    self.v6_port
                }?;
                Some(SocketAddr::new(*ip, port).to_string())
            })
            .collect()
    }

    #[cfg(test)]
    pub fn ports(&self) -> (Option<u16>, Option<u16>) {
        (self.v4_port, self.v6_port)
    }
}

async fn accept_loop(listener: TcpListener, routes: Arc<Mutex<HashMap<[u8; 16], DirectRoute>>>) {
    loop {
        match listener.accept().await {
            Ok((stream, peer)) => {
                let routes = routes.clone();
                tokio::spawn(async move {
                    let _ = stream.set_nodelay(true);
                    if let Some((stream, tag)) = read_tag(stream).await {
                        let route = routes.lock().get(&tag).cloned();
                        match route {
                            Some(r) => {
                                let _ = r.send((stream, classify(peer.ip())));
                            }
                            None => tracing::debug!(%peer, "direct connection with unknown tag"),
                        }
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

async fn read_tag(mut stream: TcpStream) -> Option<(TcpStream, [u8; 16])> {
    let mut hello = [0u8; 20];
    tokio::time::timeout(TAG_TIMEOUT, stream.read_exact(&mut hello))
        .await
        .ok()?
        .ok()?;
    if &hello[..4] != DIRECT_MAGIC {
        return None;
    }
    Some((stream, hello[4..].try_into().ok()?))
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

/// Connects to all candidates in parallel; the first that answers wins and gets the magic and tag. The others
/// are dropped.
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
                let mut hello = Vec::with_capacity(20);
                hello.extend_from_slice(DIRECT_MAGIC);
                hello.extend_from_slice(&tag);
                if tokio::time::timeout(Duration::from_secs(2), stream.write_all(&hello))
                    .await
                    .is_ok_and(|r| r.is_ok())
                {
                    return Some((stream, addr));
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

    #[tokio::test]
    async fn listener_routes_by_tag() {
        let l = DirectListener::bind(0).unwrap();
        let (tx, mut rx) = mpsc::unbounded_channel();
        l.register([7; 16], tx);
        let port = l.ports().0.unwrap();
        let addr: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
        // wrong tag: dropped
        let (mut s, _) = dial(&[addr], [1; 16]).await.unwrap();
        let mut b = [0u8; 1];
        let n = tokio::time::timeout(Duration::from_secs(2), s.read(&mut b))
            .await
            .unwrap()
            .unwrap_or(0);
        assert_eq!(n, 0);
        // right tag, racing with an unreachable candidate
        let dead: SocketAddr = "127.0.0.1:1".parse().unwrap();
        let (_s, won) = dial(&[dead, addr], [7; 16]).await.unwrap();
        assert_eq!(won, addr);
        let (_stream, kind) = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(kind, PathKind::Lan);
        assert_eq!(
            l.candidates(&[ip("192.168.0.2")]),
            vec![format!("192.168.0.2:{port}")]
        );
    }
}
