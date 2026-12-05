//! Packet layout.
//!
//! ```text
//! handshake packet: [0x01][postcard(Handshake)]
//! sealed packet:    [0x02][counter: u64 LE][ChaCha20-Poly1305 ciphertext + 16 byte tag]
//! ```
//!
//! On a direct TCP link every packet is prefixed with its length as u32 big endian. Before that the viewer proves
//! it belongs to a session without revealing the session's direct tag:
//!
//! ```text
//! viewer -> host: [DIRECT_MAGIC][route id: 16]       route id = direct_route_id(direct tag)
//! host -> viewer: [nonce: 16]
//! viewer -> host: [proof: 32]                         proof = direct_proof(direct tag, nonce)
//! ```

use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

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

/// First bytes of a direct TCP connection, followed by the 16 byte route id.
pub const DIRECT_MAGIC: &[u8; 4] = b"RCD2";

/// Names a session on the host's direct listener; public (it is sent in the clear).
pub fn direct_route_id(direct_tag: &[u8; 16]) -> [u8; 16] {
    let mut h = Sha256::new();
    h.update(b"rc/v2/direct-route");
    h.update(direct_tag);
    h.finalize()[..16].try_into().expect("16 bytes")
}

fn direct_mac(direct_tag: &[u8; 16], nonce: &[u8; 16]) -> Hmac<Sha256> {
    let mut mac = Hmac::<Sha256>::new_from_slice(direct_tag).expect("any key length");
    mac.update(b"rc/v2/direct-proof");
    mac.update(nonce);
    mac
}

/// The viewer's answer to the host's `nonce`: HMAC-SHA256 keyed with the session's (secret) direct tag.
pub fn direct_proof(direct_tag: &[u8; 16], nonce: &[u8; 16]) -> [u8; 32] {
    direct_mac(direct_tag, nonce).finalize().into_bytes().into()
}

/// Checks a proof in constant time.
pub fn verify_direct_proof(direct_tag: &[u8; 16], nonce: &[u8; 16], proof: &[u8; 32]) -> bool {
    direct_mac(direct_tag, nonce).verify_slice(proof).is_ok()
}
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_proof_needs_the_tag() {
        let tag = [9u8; 16];
        let nonce = [4u8; 16];
        let proof = direct_proof(&tag, &nonce);
        assert!(verify_direct_proof(&tag, &nonce, &proof));
        assert!(!verify_direct_proof(&[8; 16], &nonce, &proof));
        assert!(!verify_direct_proof(&tag, &[5; 16], &proof));
        let id = direct_route_id(&tag);
        assert_ne!(&id[..], &tag[..]);
        assert_ne!(direct_route_id(&[8; 16]), id);
    }
}
