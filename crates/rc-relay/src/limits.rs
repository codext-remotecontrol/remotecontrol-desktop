//! Per-client-IP limits: token buckets per request kind, and open WebSockets per IP.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

/// Abuse limits, per client IP (IPv6: per /48) unless noted. See `docs/PROTOCOL.md`, "Limits".
#[derive(Clone, Debug)]
pub struct Limits {
    /// `/v1/connect` per minute, over all ids.
    pub connects_per_min: u32,
    /// `/v1/host` and `/v1/accept` together, per minute.
    pub sockets_per_min: u32,
    /// `/v1/presence` per minute.
    pub presence_per_min: u32,
    /// Ids one IP may claim per hour.
    pub new_ids_per_hour: u32,
    /// Open WebSockets per IP. Beyond it the upgrade is answered with `429`.
    pub sockets_per_ip: usize,
    /// Open TCP connections overall. Beyond it new connections are dropped.
    pub max_connections: usize,
    /// Delay before refusing an unauthenticated request (bad signature, bad request, rate limited).
    pub linger: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            connects_per_min: 60,
            sockets_per_min: 120,
            presence_per_min: 30,
            new_ids_per_hour: 5,
            sockets_per_ip: 64,
            max_connections: 20_000,
            linger: Duration::from_secs(3),
        }
    }
}

impl Limits {
    /// No per-IP rate limits and no linger; for tests where every client is 127.0.0.1. The per-id limits of
    /// the protocol still apply.
    pub fn relaxed() -> Self {
        Self {
            connects_per_min: u32::MAX,
            sockets_per_min: u32::MAX,
            presence_per_min: u32::MAX,
            new_ids_per_hour: u32::MAX,
            sockets_per_ip: 4096,
            linger: Duration::ZERO,
            ..Self::default()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    Connect,
    Socket,
    Presence,
    Claim,
}

struct Bucket {
    tokens: f64,
    at: Instant,
}

pub(crate) struct RateLimiter {
    limits: Limits,
    buckets: Mutex<HashMap<(Kind, IpAddr), Bucket>>,
}

impl RateLimiter {
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            buckets: Mutex::new(HashMap::new()),
        }
    }

    /// (capacity, tokens per second)
    fn rate(&self, kind: Kind) -> (u32, f64) {
        let l = &self.limits;
        match kind {
            Kind::Connect => (l.connects_per_min, l.connects_per_min as f64 / 60.0),
            Kind::Socket => (l.sockets_per_min, l.sockets_per_min as f64 / 60.0),
            Kind::Presence => (l.presence_per_min, l.presence_per_min as f64 / 60.0),
            Kind::Claim => (l.new_ids_per_hour, l.new_ids_per_hour as f64 / 3600.0),
        }
    }

    /// Takes one token; false when the IP is over the limit.
    pub fn take(&self, kind: Kind, ip: IpAddr) -> bool {
        let (cap, per_sec) = self.rate(kind);
        if cap == u32::MAX {
            return true;
        }
        let now = Instant::now();
        let mut buckets = self.buckets.lock();
        let b = buckets.entry((kind, ip)).or_insert(Bucket {
            tokens: cap as f64,
            at: now,
        });
        b.tokens = (b.tokens + now.duration_since(b.at).as_secs_f64() * per_sec).min(cap as f64);
        b.at = now;
        if b.tokens >= 1.0 {
            b.tokens -= 1.0;
            true
        } else {
            false
        }
    }

    /// Forgets buckets that have refilled completely.
    pub fn sweep(&self) {
        let now = Instant::now();
        self.buckets.lock().retain(|(kind, _), b| {
            let (cap, per_sec) = self.rate(*kind);
            b.tokens + now.duration_since(b.at).as_secs_f64() * per_sec < cap as f64
        });
    }
}

/// Counts open WebSockets per IP.
pub(crate) struct IpSlots {
    max: usize,
    open: Mutex<HashMap<IpAddr, usize>>,
}

pub(crate) struct Slot {
    slots: Arc<IpSlots>,
    ip: IpAddr,
}

impl IpSlots {
    pub fn new(max: usize) -> Arc<Self> {
        Arc::new(Self {
            max,
            open: Mutex::new(HashMap::new()),
        })
    }

    pub fn acquire(self: &Arc<Self>, ip: IpAddr) -> Option<Slot> {
        let mut open = self.open.lock();
        let n = open.entry(ip).or_insert(0);
        if *n >= self.max {
            return None;
        }
        *n += 1;
        Some(Slot {
            slots: self.clone(),
            ip,
        })
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut open = self.slots.open.lock();
        if let Some(n) = open.get_mut(&self.ip) {
            *n -= 1;
            if *n == 0 {
                open.remove(&self.ip);
            }
        }
    }
}

/// The address limits are counted for: IPv4 as is, IPv6 per /48 (one site; a single subscriber often gets a
/// whole /48 or /56).
pub(crate) fn rate_key(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(_) => ip,
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => IpAddr::V6(Ipv6Addr::from(v6.to_bits() & !0u128 << 80)),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_keys() {
        let k = |s: &str| rate_key(s.parse().unwrap()).to_string();
        assert_eq!(k("203.0.113.7"), "203.0.113.7");
        assert_eq!(k("2001:db8:1:2:3:4:5:6"), "2001:db8:1::");
        assert_eq!(k("2001:db8:1:ffff::9"), "2001:db8:1::");
        assert_eq!(k("::ffff:203.0.113.7"), "203.0.113.7");
    }

    #[test]
    fn buckets() {
        let l = RateLimiter::new(Limits {
            connects_per_min: 3,
            ..Limits::default()
        });
        let ip: IpAddr = "203.0.113.1".parse().unwrap();
        let other: IpAddr = "203.0.113.2".parse().unwrap();
        assert!((0..3).all(|_| l.take(Kind::Connect, ip)));
        assert!(!l.take(Kind::Connect, ip));
        assert!(l.take(Kind::Connect, other));
        assert!(l.take(Kind::Socket, ip));
        l.sweep();
        assert!(!l.take(Kind::Connect, ip));
        let relaxed = RateLimiter::new(Limits::relaxed());
        assert!((0..1000).all(|_| relaxed.take(Kind::Claim, ip)));
    }

    #[test]
    fn slots() {
        let s = IpSlots::new(2);
        let ip: IpAddr = "203.0.113.1".parse().unwrap();
        let a = s.acquire(ip).unwrap();
        let _b = s.acquire(ip).unwrap();
        assert!(s.acquire(ip).is_none());
        drop(a);
        assert!(s.acquire(ip).is_some());
    }
}
