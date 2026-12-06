//! Wake-on-LAN: magic packets that wake a sleeping computer.
//!
//! The packets are UDP broadcasts, so they only reach computers on the sender's own local network: the viewer has
//! to be on the sleeping computer's network (nothing relays them), and the computer needs wake-on-LAN enabled in its
//! firmware and OS. A host announces its addresses with `Msg::WakeInfo` while it is awake.

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use tokio::net::UdpSocket;

pub use rc_media::net::{format_mac, parse_mac};

/// Ports magic packets go to (discard and echo; the network card ignores the port).
pub const PORTS: [u16; 2] = [9, 7];
/// Rounds of packets [`send`] sends, [`ROUND_GAP`] apart.
pub const ROUNDS: usize = 3;
pub const ROUND_GAP: Duration = Duration::from_millis(150);
/// Most addresses a viewer accepts from a host.
pub const MAX_MACS: usize = 8;

/// 6 x 0xFF followed by the address 16 times.
pub fn magic_packet(mac: [u8; 6]) -> [u8; 102] {
    let mut packet = [0xff; 102];
    for chunk in packet[6..].as_chunks_mut::<6>().0 {
        *chunk = mac;
    }
    packet
}

/// What a viewer keeps of the addresses a host announced: unicast ones, without duplicates, at most [`MAX_MACS`].
pub fn usable_macs(macs: impl IntoIterator<Item = [u8; 6]>) -> Vec<[u8; 6]> {
    let mut out: Vec<[u8; 6]> = Vec::new();
    for mac in macs.into_iter().take(64) {
        if rc_media::net::is_unicast(mac) && !out.contains(&mac) && out.len() < MAX_MACS {
            out.push(mac);
        }
    }
    out
}

/// The directed broadcast address of a local IPv4 network, unless it is loopback, point-to-point or has none.
fn directed_broadcast(iface: &if_addrs::Interface) -> Option<Ipv4Addr> {
    let if_addrs::IfAddr::V4(v4) = &iface.addr else {
        return None;
    };
    if iface.is_loopback()
        || iface.is_p2p()
        || v4.prefixlen >= 31
        || crate::direct::is_tailscale(IpAddr::V4(v4.ip))
    {
        return None;
    }
    let computed = Ipv4Addr::from(u32::from(v4.ip) | !u32::from(v4.netmask));
    Some(v4.broadcast.unwrap_or(computed)).filter(|b| !b.is_unspecified() && !b.is_broadcast())
}

/// Where [`send`] sends: 255.255.255.255 port 9, and the directed broadcast of every local IPv4 network on ports 9
/// and 7 (the limited broadcast leaves only through the default interface).
pub fn targets() -> Vec<SocketAddr> {
    let mut out = vec![SocketAddr::from((Ipv4Addr::BROADCAST, PORTS[0]))];
    match if_addrs::get_if_addrs() {
        Ok(list) => {
            for iface in list
                .iter()
                .filter(|i| i.oper_status != if_addrs::IfOperStatus::Down)
            {
                if let Some(b) = directed_broadcast(iface) {
                    for port in PORTS {
                        let t = SocketAddr::from((b, port));
                        if !out.contains(&t) {
                            out.push(t);
                        }
                    }
                }
            }
        }
        Err(e) => tracing::warn!("listing network interfaces failed: {e}"),
    }
    out
}

/// Sends magic packets for `macs` to [`targets`], [`ROUNDS`] times. Returns how many datagrams went out; fails
/// only when none did.
pub async fn send(macs: &[[u8; 6]]) -> io::Result<usize> {
    send_to(macs, &targets(), ROUNDS, ROUND_GAP).await
}

/// [`send`] to given addresses.
pub async fn send_to(
    macs: &[[u8; 6]],
    targets: &[SocketAddr],
    rounds: usize,
    gap: Duration,
) -> io::Result<usize> {
    if macs.is_empty() || targets.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "nothing to wake",
        ));
    }
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
    socket.set_broadcast(true)?;
    let mut sent = 0;
    let mut last_error = None;
    for round in 0..rounds {
        if round > 0 {
            tokio::time::sleep(gap).await;
        }
        for mac in macs {
            let packet = magic_packet(*mac);
            for target in targets {
                match socket.send_to(&packet, target).await {
                    Ok(_) => sent += 1,
                    Err(e) => {
                        tracing::debug!("magic packet to {target} failed: {e}");
                        last_error = Some(e);
                    }
                }
            }
        }
    }
    match last_error {
        Some(e) if sent == 0 => Err(e),
        _ => Ok(sent),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: [u8; 6] = [0x00, 0x00, 0x5e, 0x00, 0x53, 0x01];
    const B: [u8; 6] = [0x00, 0x00, 0x5e, 0x00, 0x53, 0x02];

    #[test]
    fn packet_format() {
        let p = magic_packet(A);
        assert_eq!(p.len(), 102);
        assert_eq!(&p[..6], &[0xff; 6]);
        for i in 0..16 {
            assert_eq!(&p[6 + i * 6..12 + i * 6], &A, "repetition {i}");
        }
    }

    #[test]
    fn keeps_only_usable_addresses() {
        let multicast = [0x01, 0x00, 0x5e, 0x00, 0x00, 0xfb];
        assert_eq!(
            usable_macs([A, [0; 6], multicast, [0xff; 6], A, B]),
            vec![A, B]
        );
        let many = (0..100u8).map(|i| [0, 0, 0x5e, 0, 0x53, i]);
        assert_eq!(usable_macs(many).len(), MAX_MACS);
    }

    #[test]
    fn targets_start_with_the_limited_broadcast() {
        let t = targets();
        assert_eq!(t[0], SocketAddr::from(([255, 255, 255, 255], 9)));
        assert!(t.iter().all(|a| a.is_ipv4() && PORTS.contains(&a.port())));
        assert!(t.iter().skip(1).all(|a| !a.ip().is_loopback()));
    }

    #[tokio::test]
    async fn sends_every_packet_to_every_target() {
        let rx1 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let rx2 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let targets = [rx1.local_addr().unwrap(), rx2.local_addr().unwrap()];
        let sent = send_to(&[A, B], &targets, 2, Duration::from_millis(5))
            .await
            .unwrap();
        assert_eq!(sent, 8);
        for rx in [rx1, rx2] {
            let mut got = Vec::new();
            for _ in 0..4 {
                let mut buf = [0u8; 200];
                let (n, _) = tokio::time::timeout(Duration::from_secs(5), rx.recv_from(&mut buf))
                    .await
                    .expect("magic packet in time")
                    .unwrap();
                got.push(buf[..n].to_vec());
            }
            let (a, b) = (magic_packet(A).to_vec(), magic_packet(B).to_vec());
            assert_eq!(got, vec![a.clone(), b.clone(), a, b]);
        }
        assert!(
            send_to(&[], &targets, 1, Duration::ZERO).await.is_err(),
            "nothing to send"
        );
    }
}
