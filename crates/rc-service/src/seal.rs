//! Anonymous public-key encryption: the app (any process of the owner) can write the service's settings, only the
//! service can read them.

use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use hkdf::Hkdf;
use rand::rngs::OsRng;
use sha2::Sha256;
use x25519_dalek::{PublicKey, StaticSecret};

const MAGIC: &[u8; 4] = b"RCS1";
const HEADER: usize = MAGIC.len() + 32;

pub fn generate() -> ([u8; 32], [u8; 32]) {
    let secret = StaticSecret::random_from_rng(OsRng);
    let public = PublicKey::from(&secret);
    (secret.to_bytes(), public.to_bytes())
}

pub fn public_of(secret: &[u8; 32]) -> [u8; 32] {
    PublicKey::from(&StaticSecret::from(*secret)).to_bytes()
}

pub fn seal(to: &[u8; 32], plain: &[u8]) -> Option<Vec<u8>> {
    let once = StaticSecret::random_from_rng(OsRng);
    let from = PublicKey::from(&once).to_bytes();
    let body = cipher(&once, to, &from, to)?
        .encrypt(&Nonce::default(), plain)
        .ok()?;
    Some([MAGIC.as_slice(), &from, &body].concat())
}

pub fn open(secret: &[u8; 32], sealed: &[u8]) -> Option<Vec<u8>> {
    let (head, body) = sealed.split_at_checked(HEADER)?;
    let from: [u8; 32] = head.strip_prefix(MAGIC)?.try_into().ok()?;
    let secret = StaticSecret::from(*secret);
    let to = PublicKey::from(&secret).to_bytes();
    cipher(&secret, &from, &from, &to)?
        .decrypt(&Nonce::default(), body)
        .ok()
}

/// Every message has its own key (fresh ephemeral secret), so the nonce can stay zero.
fn cipher(
    mine: &StaticSecret,
    theirs: &[u8; 32],
    from: &[u8; 32],
    to: &[u8; 32],
) -> Option<ChaCha20Poly1305> {
    let shared = mine.diffie_hellman(&PublicKey::from(*theirs));
    if !shared.was_contributory() {
        return None;
    }
    let mut key = [0u8; 32];
    Hkdf::<Sha256>::new(Some(&[from.as_slice(), to].concat()), shared.as_bytes())
        .expand(b"rc-service-config-v1", &mut key)
        .ok()?;
    Some(ChaCha20Poly1305::new(Key::from_slice(&key)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_service_key_opens_it() {
        let (secret, public) = generate();
        assert_eq!(public_of(&secret), public);
        let sealed = seal(&public, b"hello").unwrap();
        assert_eq!(open(&secret, &sealed).as_deref(), Some(&b"hello"[..]));
        assert_eq!(open(&generate().0, &sealed), None);
        assert!(!sealed.windows(5).any(|w| w == b"hello"));
    }

    #[test]
    fn damaged_and_foreign_data_is_refused() {
        let (secret, public) = generate();
        let sealed = seal(&public, b"hello").unwrap();
        for i in 0..sealed.len() {
            let mut bad = sealed.clone();
            bad[i] ^= 1;
            assert_eq!(open(&secret, &bad), None, "byte {i}");
        }
        for n in 0..sealed.len() {
            assert_eq!(open(&secret, &sealed[..n]), None);
        }
        assert_eq!(seal(&[0; 32], b"hello"), None, "low order key");
    }
}
