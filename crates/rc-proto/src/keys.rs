//! Long-term device identity (Ed25519).

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use rand::rngs::OsRng;
use sha2::{Digest, Sha256};

/// The device's long-term signing key. The relay binds the device id to its public half, and viewers pin it
/// (trust on first use) so a changed host key is noticed.
#[derive(Clone)]
pub struct IdentityKey(SigningKey);

impl IdentityKey {
    pub fn generate() -> Self {
        Self(SigningKey::generate(&mut OsRng))
    }

    pub fn from_bytes(secret: &[u8; 32]) -> Self {
        Self(SigningKey::from_bytes(secret))
    }

    pub fn to_bytes(&self) -> [u8; 32] {
        self.0.to_bytes()
    }

    pub fn public(&self) -> [u8; 32] {
        self.0.verifying_key().to_bytes()
    }

    pub fn public_b64(&self) -> String {
        B64.encode(self.public())
    }

    pub fn sign(&self, msg: &[u8]) -> [u8; 64] {
        self.0.sign(msg).to_bytes()
    }

    pub fn sign_b64(&self, msg: &[u8]) -> String {
        B64.encode(self.sign(msg))
    }
}

impl std::fmt::Debug for IdentityKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "IdentityKey({})", fingerprint(&self.public()))
    }
}

pub fn verify(public: &[u8; 32], msg: &[u8], sig: &[u8]) -> bool {
    let Ok(key) = VerifyingKey::from_bytes(public) else {
        return false;
    };
    let Ok(sig) = Signature::from_slice(sig) else {
        return false;
    };
    key.verify_strict(msg, &sig).is_ok()
}

/// What the host signs to prove it owns its id on a relay: `rc-relay-auth-v1:<relay-host>:<id>:<nonce>`.
/// `relay_host` names the relay (see [`relay_host`]), so the signature is worthless on any other relay.
pub fn relay_auth_message(relay_host: &str, id: &str, nonce_b64: &str) -> Vec<u8> {
    format!("rc-relay-auth-v1:{relay_host}:{id}:{nonce_b64}").into_bytes()
}

/// What the host signs to join a session socket: `rc-relay-accept-v1:<relay-host>:<id>:<sid>`.
pub fn relay_accept_message(relay_host: &str, id: &str, sid: &str) -> Vec<u8> {
    format!("rc-relay-accept-v1:{relay_host}:{id}:{sid}").into_bytes()
}

/// The `<relay-host>` of the signatures: the host of the relay URL, lowercase, with `:<port>` only when the port
/// isn't the default of the scheme (443 for `wss`, 80 for `ws`). IPv6 hosts keep their brackets.
pub fn relay_host(host: &str, port: Option<u16>, tls: bool) -> String {
    let host = host.to_ascii_lowercase();
    match port {
        Some(p) if p != if tls { 443 } else { 80 } => format!("{host}:{p}"),
        _ => host,
    }
}

/// Short human-readable fingerprint of a public key: 4 groups of 4 hex chars.
pub fn fingerprint(public: &[u8; 32]) -> String {
    let digest = Sha256::digest(public);
    digest[..8]
        .chunks(2)
        .map(|c| format!("{:02X}{:02X}", c[0], c[1]))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_verify() {
        let k = IdentityKey::generate();
        let m = relay_auth_message("rc-relay.codext.de", "123456789", "bm9uY2U=");
        assert_eq!(m, b"rc-relay-auth-v1:rc-relay.codext.de:123456789:bm9uY2U=");
        let s = k.sign(&m);
        assert!(verify(&k.public(), &m, &s));
        assert!(!verify(&k.public(), b"other", &s));
        let k2 = IdentityKey::from_bytes(&k.to_bytes());
        assert_eq!(k.public(), k2.public());
        assert_eq!(fingerprint(&k.public()).len(), 19);
    }

    #[test]
    fn relay_hosts() {
        assert_eq!(
            relay_host("RC-Relay.codext.de", None, true),
            "rc-relay.codext.de"
        );
        assert_eq!(
            relay_host("relay.example.com", Some(443), true),
            "relay.example.com"
        );
        assert_eq!(
            relay_host("relay.example.com", Some(8443), true),
            "relay.example.com:8443"
        );
        assert_eq!(relay_host("127.0.0.1", Some(80), false), "127.0.0.1");
        assert_eq!(relay_host("127.0.0.1", Some(443), false), "127.0.0.1:443");
        assert_eq!(relay_host("[::1]", Some(8080), false), "[::1]:8080");
    }
}
