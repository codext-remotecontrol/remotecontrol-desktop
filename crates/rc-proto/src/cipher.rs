//! Session encryption: ChaCha20-Poly1305 with one key per direction and an explicit 64-bit counter.
//!
//! The counter is the nonce (4 zero bytes + counter LE) and is authenticated as associated data. A receiver
//! accepts only counters larger than the last one it accepted, so replayed or reordered packets are dropped.
//! Every sealed plaintext starts with one flag byte: 0 = last fragment of a message, 1 = more follow.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};

use crate::wire::{self, KIND_SEALED, MAX_FRAGMENT, MAX_MESSAGE, Packet};
use crate::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Viewer,
    Host,
}

/// Keys derived from a finished handshake.
#[derive(Clone)]
pub struct SessionKeys {
    pub viewer_to_host: [u8; 32],
    pub host_to_viewer: [u8; 32],
    /// Identifies this session on a host's direct listener.
    pub direct_tag: [u8; 16],
    /// Six digit code both sides show when the host approves a session by hand.
    pub sas: String,
}

impl std::fmt::Debug for SessionKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SessionKeys(..)")
    }
}

impl SessionKeys {
    pub fn split(&self, role: Role) -> (Sealer, Opener) {
        let (send, recv) = match role {
            Role::Viewer => (&self.viewer_to_host, &self.host_to_viewer),
            Role::Host => (&self.host_to_viewer, &self.viewer_to_host),
        };
        (Sealer::new(send), Opener::new(recv))
    }
}

fn nonce(counter: u64) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[4..].copy_from_slice(&counter.to_le_bytes());
    n
}

fn aad(counter: u64) -> [u8; 9] {
    let mut a = [0u8; 9];
    a[0] = KIND_SEALED;
    a[1..].copy_from_slice(&counter.to_le_bytes());
    a
}

pub struct Sealer {
    aead: ChaCha20Poly1305,
    counter: u64,
}

impl Sealer {
    pub fn new(key: &[u8; 32]) -> Self {
        Self {
            aead: ChaCha20Poly1305::new(Key::from_slice(key)),
            counter: 0,
        }
    }

    /// Encrypts one message into one or more packets (fragments). Send them in order on one transport.
    pub fn seal(&mut self, message: &[u8]) -> Vec<Vec<u8>> {
        assert!(message.len() <= MAX_MESSAGE, "message too large");
        let mut packets = Vec::with_capacity(message.len() / MAX_FRAGMENT + 1);
        let mut chunks = message.chunks(MAX_FRAGMENT).peekable();
        if message.is_empty() {
            packets.push(self.seal_fragment(&[], false));
        }
        while let Some(chunk) = chunks.next() {
            let more = chunks.peek().is_some();
            packets.push(self.seal_fragment(chunk, more));
        }
        packets
    }

    fn seal_fragment(&mut self, chunk: &[u8], more: bool) -> Vec<u8> {
        self.counter += 1;
        let counter = self.counter;
        let mut plain = Vec::with_capacity(chunk.len() + 1);
        plain.push(more as u8);
        plain.extend_from_slice(chunk);
        let ct = self
            .aead
            .encrypt(
                Nonce::from_slice(&nonce(counter)),
                Payload {
                    msg: &plain,
                    aad: &aad(counter),
                },
            )
            .expect("encryption does not fail");
        let mut out = Vec::with_capacity(9 + ct.len());
        out.push(KIND_SEALED);
        out.extend_from_slice(&counter.to_le_bytes());
        out.extend_from_slice(&ct);
        out
    }
}

pub struct Opener {
    aead: ChaCha20Poly1305,
    last: u64,
    partial: Vec<u8>,
}

impl Opener {
    pub fn new(key: &[u8; 32]) -> Self {
        Self {
            aead: ChaCha20Poly1305::new(Key::from_slice(key)),
            last: 0,
            partial: Vec::new(),
        }
    }

    /// Decrypts one packet. Returns the whole message once its last fragment arrived.
    pub fn open(&mut self, packet: &[u8]) -> Result<Option<Vec<u8>>> {
        let Packet::Sealed { counter, body } = wire::decode(packet)? else {
            return Err(Error::Unexpected("handshake packet in an open session"));
        };
        let plain = self.decrypt(counter, body)?;
        let (flag, data) = plain
            .split_first()
            .ok_or(Error::Malformed("empty fragment"))?;
        if self.partial.len() + data.len() > MAX_MESSAGE {
            self.partial.clear();
            return Err(Error::TooLarge);
        }
        if *flag == 1 {
            self.partial.extend_from_slice(data);
            return Ok(None);
        }
        if self.partial.is_empty() {
            return Ok(Some(data.to_vec()));
        }
        self.partial.extend_from_slice(data);
        Ok(Some(std::mem::take(&mut self.partial)))
    }

    /// Checks a packet decrypts with this key without changing any state. Used by the viewer to find out
    /// which key the host picked.
    pub fn try_peek(&self, packet: &[u8]) -> bool {
        match wire::decode(packet) {
            Ok(Packet::Sealed { counter, body }) => self
                .aead
                .decrypt(
                    Nonce::from_slice(&nonce(counter)),
                    Payload {
                        msg: body,
                        aad: &aad(counter),
                    },
                )
                .is_ok(),
            _ => false,
        }
    }

    fn decrypt(&mut self, counter: u64, body: &[u8]) -> Result<Vec<u8>> {
        if counter <= self.last {
            return Err(Error::Replay);
        }
        let plain = self
            .aead
            .decrypt(
                Nonce::from_slice(&nonce(counter)),
                Payload {
                    msg: body,
                    aad: &aad(counter),
                },
            )
            .map_err(|_| Error::Decrypt)?;
        self.last = counter;
        Ok(plain)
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
    fn roundtrip_and_fragments() {
        let k = keys();
        let (mut vs, mut vo) = k.split(Role::Viewer);
        let (mut hs, mut ho) = k.split(Role::Host);
        for msg in [
            vec![],
            vec![7u8; 10],
            vec![9u8; MAX_FRAGMENT],
            vec![5u8; MAX_FRAGMENT * 3 + 17],
        ] {
            let packets = vs.seal(&msg);
            let mut got = None;
            for p in &packets {
                assert!(p.len() <= wire::MAX_PACKET);
                got = ho.open(p).unwrap();
            }
            assert_eq!(got.unwrap(), msg);
            let packets = hs.seal(&msg);
            let mut got = None;
            for p in &packets {
                got = vo.open(p).unwrap();
            }
            assert_eq!(got.unwrap(), msg);
        }
    }

    #[test]
    fn replay_and_tamper() {
        let k = keys();
        let (mut vs, _) = k.split(Role::Viewer);
        let (_, mut ho) = k.split(Role::Host);
        let p1 = vs.seal(b"one").remove(0);
        let p2 = vs.seal(b"two").remove(0);
        assert_eq!(ho.open(&p2).unwrap().unwrap(), b"two");
        assert!(matches!(ho.open(&p1), Err(Error::Replay)));
        let mut p3 = vs.seal(b"three").remove(0);
        let last = p3.len() - 1;
        p3[last] ^= 1;
        assert!(matches!(ho.open(&p3), Err(Error::Decrypt)));
        // the wrong direction's key never opens
        let (_, mut vo) = k.split(Role::Viewer);
        let p4 = vs.seal(b"four").remove(0);
        assert!(vo.open(&p4).is_err());
    }
}
