//! Packet layout.
//!
//! ```text
//! handshake packet: [0x01][postcard(Handshake)]
//! sealed packet:    [0x02][counter: u64 LE][ChaCha20-Poly1305 ciphertext + 16 byte tag]
//! ```
//!
//! On a direct TCP link every packet is prefixed with its length as u32 big endian. The very first bytes a
//! viewer sends on a direct link are [`DIRECT_MAGIC`] followed by the 16 byte direct tag of the session.

use crate::handshake::Handshake;
use crate::{Error, Result};

pub const KIND_HANDSHAKE: u8 = 0x01;
pub const KIND_SEALED: u8 = 0x02;

/// Largest plaintext carried by one sealed packet. Bigger messages are split into fragments.
pub const MAX_FRAGMENT: usize = 192 * 1024;
/// Largest packet on any transport (one fragment plus header and tag).
pub const MAX_PACKET: usize = MAX_FRAGMENT + 64;
/// Largest reassembled message.
pub const MAX_MESSAGE: usize = 32 * 1024 * 1024;

/// First bytes of a direct TCP connection, followed by the 16 byte direct tag.
pub const DIRECT_MAGIC: &[u8; 4] = b"RCD1";
/// Default TCP port a host listens on for direct (LAN / Tailscale) links; it falls back to a random port.
pub const DIRECT_PORT: u16 = 21118;

pub enum Packet<'a> {
    Handshake(Handshake),
    Sealed { counter: u64, body: &'a [u8] },
}

pub fn encode_handshake(h: &Handshake) -> Vec<u8> {
    let mut out = vec![KIND_HANDSHAKE];
    out.extend_from_slice(&postcard::to_allocvec(h).expect("handshake encodes"));
    out
}

pub fn decode(packet: &[u8]) -> Result<Packet<'_>> {
    if packet.len() > MAX_PACKET {
        return Err(Error::TooLarge);
    }
    match packet.first() {
        Some(&KIND_HANDSHAKE) => Ok(Packet::Handshake(postcard::from_bytes(&packet[1..])?)),
        Some(&KIND_SEALED) => {
            if packet.len() < 1 + 8 + 16 {
                return Err(Error::Malformed("short sealed packet"));
            }
            let counter = u64::from_le_bytes(packet[1..9].try_into().unwrap());
            Ok(Packet::Sealed {
                counter,
                body: &packet[9..],
            })
        }
        _ => Err(Error::Malformed("unknown packet kind")),
    }
}

/// Prefix a packet with its u32 BE length for a stream transport.
pub fn length_prefixed(packet: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(packet.len() + 4);
    out.extend_from_slice(&(packet.len() as u32).to_be_bytes());
    out.extend_from_slice(packet);
    out
}
