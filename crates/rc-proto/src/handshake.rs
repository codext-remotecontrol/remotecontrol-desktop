//! End-to-end handshake between a viewer and a host.
//!
//! ```text
//! viewer -> host   ClientHello { eph X25519, spake: [A_onetime, A_permanent] (empty without password) }
//! host   -> viewer ServerHello { host identity key, eph X25519, spake: [B_onetime, B_permanent], sig }
//! viewer -> host   ClientAuth  { proofs: one per slot }
//! host   -> viewer first sealed message (Msg::AuthOk or Msg::AwaitingApproval) or Handshake::Error
//! ```
//!
//! * The transcript hash `th` covers both hellos; the host signs it with its identity key.
//! * `dh` = X25519 of the ephemeral keys (forward secrecy for every session).
//! * With a password, slot i yields `prk_i = HKDF-Extract(th, dh || spake_key_i)`; the viewer proves knowledge
//!   with `HKDF-Expand(prk_i, "proof")`. SPAKE2 keeps the password safe from the relay: a man in the middle gets
//!   one online guess per connection, never an offline dictionary attack.
//! * Without a password the session key is `prk_0 = HKDF-Extract(th, dh)` and the host must approve the
//!   session by hand. Both sides then show the same 6 digit code (SAS) to rule out a man in the middle.
//! * Slot 0 = one-time password (compared lowercase), slot 1 = permanent password (exact).

use hkdf::Hkdf;
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use spake2::{Ed25519Group, Identity, Password, Spake2};
use x25519_dalek::{EphemeralSecret, PublicKey};

use crate::cipher::SessionKeys;
use crate::keys::{self, IdentityKey};
use crate::wire::{self, Packet};
use crate::{Error, PROTO_VERSION, Result};

const SLOTS: usize = 2;
const SPAKE_ID_VIEWER: &[u8] = b"rc/v1/viewer";
const SPAKE_ID_HOST: &[u8] = b"rc/v1/host";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Os {
    Macos,
    Windows,
    Linux,
    Web,
    Other,
}

impl Os {
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Os::Macos
        } else if cfg!(target_os = "windows") {
            Os::Windows
        } else if cfg!(target_os = "linux") {
            Os::Linux
        } else {
            Os::Other
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerInfo {
    /// Device name the user sees, e.g. "Daniel's MacBook Pro".
    pub name: String,
    pub os: Os,
    pub app_version: String,
    /// The peer's own 9-digit id, if it has one (viewers that also host).
    pub device_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Handshake {
    ClientHello(ClientHello),
    ServerHello(ServerHello),
    ClientAuth(ClientAuth),
    Error(HandshakeError),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClientHello {
    pub proto: u16,
    pub info: PeerInfo,
    pub eph: [u8; 32],
    /// One SPAKE2 message per password slot, or empty when the viewer asks for approval.
    pub spake: Vec<Vec<u8>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ServerHello {
    pub proto: u16,
    pub info: PeerInfo,
    pub host_key: [u8; 32],
    pub eph: [u8; 32],
    /// One SPAKE2 message per slot; an empty entry means that slot is disabled on the host.
    pub spake: Vec<Vec<u8>>,
    /// Ed25519 signature of `"rc/v1/server-sig" || th`.
    pub sig: Vec<u8>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClientAuth {
    pub proofs: Vec<[u8; 32]>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HandshakeError {
    WrongPassword,
    /// Too many wrong passwords; try again after this many seconds.
    LockedOut { secs: u32 },
    /// The host user declined.
    Denied,
    /// The host doesn't accept sessions without a password.
    PasswordRequired,
    Busy,
    Version { min: u16, max: u16 },
    Internal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PasswordSlot {
    OneTime = 0,
    Permanent = 1,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuthMode {
    Password(PasswordSlot),
    Approved,
}

fn slot_password(slot: usize, password: &str) -> Vec<u8> {
    let p = password.trim();
    if slot == PasswordSlot::OneTime as usize { p.to_lowercase().into_bytes() } else { p.as_bytes().to_vec() }
}

fn transcript(client_hello: &[u8], server_hello_unsigned: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"rc/v1/transcript");
    h.update((client_hello.len() as u64).to_le_bytes());
    h.update(client_hello);
    h.update((server_hello_unsigned.len() as u64).to_le_bytes());
    h.update(server_hello_unsigned);
    h.finalize().into()
}

fn sig_message(th: &[u8; 32]) -> Vec<u8> {
    let mut m = b"rc/v1/server-sig".to_vec();
    m.extend_from_slice(th);
    m
}

fn prk(th: &[u8; 32], dh: &[u8; 32], spake_key: Option<&[u8]>) -> Hkdf<Sha256> {
    let mut ikm = dh.to_vec();
    if let Some(k) = spake_key {
        ikm.extend_from_slice(k);
    }
    Hkdf::<Sha256>::new(Some(th), &ikm)
}

fn expand<const N: usize>(hk: &Hkdf<Sha256>, label: &str) -> [u8; N] {
    let mut out = [0u8; N];
    hk.expand(label.as_bytes(), &mut out).expect("hkdf length");
    out
}

fn session_keys(hk: &Hkdf<Sha256>, sas_source: &Hkdf<Sha256>) -> SessionKeys {
    let sas_bytes: [u8; 4] = expand(sas_source, "rc/v1/sas");
    SessionKeys {
        viewer_to_host: expand(hk, "rc/v1/key/v2h"),
        host_to_viewer: expand(hk, "rc/v1/key/h2v"),
        direct_tag: expand(hk, "rc/v1/direct-tag"),
        sas: format!("{:06}", u32::from_le_bytes(sas_bytes) % 1_000_000),
    }
}

fn unsigned_server_hello(sh: &ServerHello) -> Vec<u8> {
    let mut copy = sh.clone();
    copy.sig = Vec::new();
    postcard::to_allocvec(&copy).expect("encodes")
}

fn dh(secret: EphemeralSecret, their: &[u8; 32]) -> Result<[u8; 32]> {
    let shared = secret.diffie_hellman(&PublicKey::from(*their));
    if !shared.was_contributory() {
        return Err(Error::AuthFailed);
    }
    Ok(*shared.as_bytes())
}

// ---------------------------------------------------------------------------------------------- viewer side

pub struct ViewerHandshake {
    eph: EphemeralSecret,
    spake: Vec<Spake2<Ed25519Group>>,
    hello_bytes: Vec<u8>,
}

/// The viewer after ServerHello: it sent ClientAuth and waits for the host's first sealed packet.
pub struct ViewerPending {
    /// ClientAuth packet to send now.
    pub packet: Vec<u8>,
    pub host_info: PeerInfo,
    pub host_key: [u8; 32],
    /// Six digit code to show while waiting for the host's approval.
    pub sas: String,
    candidates: Vec<(AuthMode, SessionKeys)>,
}

impl ViewerHandshake {
    /// Starts a handshake. Returns the ClientHello packet to send.
    pub fn start(info: PeerInfo, password: Option<&str>) -> (Self, Vec<u8>) {
        let eph = EphemeralSecret::random_from_rng(OsRng);
        let eph_pub = PublicKey::from(&eph).to_bytes();
        let mut spake = Vec::new();
        let mut msgs = Vec::new();
        if let Some(pw) = password.filter(|p| !p.trim().is_empty()) {
            for slot in 0..SLOTS {
                let (state, msg) = Spake2::<Ed25519Group>::start_a(
                    &Password::new(slot_password(slot, pw)),
                    &Identity::new(SPAKE_ID_VIEWER),
                    &Identity::new(SPAKE_ID_HOST),
                );
                spake.push(state);
                msgs.push(msg);
            }
        }
        let hello = ClientHello { proto: PROTO_VERSION, info, eph: eph_pub, spake: msgs };
        let hello_bytes = postcard::to_allocvec(&hello).expect("encodes");
        let packet = wire::encode_handshake(&Handshake::ClientHello(hello));
        (Self { eph, spake, hello_bytes }, packet)
    }

    /// Handles the ServerHello. `pinned_host_key` is the key remembered for this device id, if any.
    pub fn on_server_hello(self, packet: &[u8], pinned_host_key: Option<[u8; 32]>) -> Result<ViewerPending> {
        let sh = match wire::decode(packet)? {
            Packet::Handshake(Handshake::ServerHello(sh)) => sh,
            Packet::Handshake(Handshake::Error(e)) => return Err(Error::Rejected(e)),
            _ => return Err(Error::Unexpected("expected ServerHello")),
        };
        if sh.proto != PROTO_VERSION {
            return Err(Error::Version(sh.proto));
        }
        let th = transcript(&self.hello_bytes, &unsigned_server_hello(&sh));
        if !keys::verify(&sh.host_key, &sig_message(&th), &sh.sig) {
            return Err(Error::BadSignature);
        }
        if let Some(pinned) = pinned_host_key {
            if pinned != sh.host_key {
                return Err(Error::HostKeyChanged);
            }
        }
        let dh = dh(self.eph, &sh.eph)?;
        let base = prk(&th, &dh, None);

        let mut candidates = Vec::new();
        let mut proofs = Vec::new();
        if !self.spake.is_empty() {
            if sh.spake.len() != SLOTS {
                return Err(Error::Malformed("spake slot count"));
            }
            for (slot, (state, their)) in self.spake.into_iter().zip(sh.spake.iter()).enumerate() {
                let mode = AuthMode::Password(if slot == 0 { PasswordSlot::OneTime } else { PasswordSlot::Permanent });
                match (!their.is_empty()).then(|| state.finish(their)).and_then(|r| r.ok()) {
                    Some(key) => {
                        let hk = prk(&th, &dh, Some(&key));
                        proofs.push(expand::<32>(&hk, "rc/v1/proof"));
                        candidates.push((mode, session_keys(&hk, &base)));
                    }
                    None => proofs.push(rand::random()),
                }
            }
        }
        candidates.push((AuthMode::Approved, session_keys(&base, &base)));
        let sas = candidates.last().unwrap().1.sas.clone();
        let packet = wire::encode_handshake(&Handshake::ClientAuth(ClientAuth { proofs }));
        Ok(ViewerPending { packet, host_info: sh.info, host_key: sh.host_key, sas, candidates })
    }
}

impl ViewerPending {
    /// Finds the keys the host picked from its first packet. Returns the auth mode and the keys; open the same
    /// packet again with an [`crate::Opener`] made from these keys.
    pub fn resolve(&self, first_packet: &[u8]) -> Result<(AuthMode, SessionKeys)> {
        match wire::decode(first_packet)? {
            Packet::Handshake(Handshake::Error(e)) => return Err(Error::Rejected(e)),
            Packet::Handshake(_) => return Err(Error::Unexpected("handshake after ClientAuth")),
            Packet::Sealed { .. } => {}
        }
        for (mode, keys) in &self.candidates {
            if crate::Opener::new(&keys.host_to_viewer).try_peek(first_packet) {
                return Ok((*mode, keys.clone()));
            }
        }
        Err(Error::AuthFailed)
    }
}

// ------------------------------------------------------------------------------------------------ host side

pub struct HostHandshake;

pub struct HostPending {
    pub viewer_info: PeerInfo,
    /// Whether the viewer supplied a password.
    pub viewer_has_password: bool,
    slots: Vec<Option<SessionKeys>>,
    proofs: Vec<Option<[u8; 32]>>,
    approval: SessionKeys,
}

#[derive(Debug)]
pub enum HostAuthOutcome {
    Password { slot: PasswordSlot, keys: SessionKeys },
    /// No password given: ask the local user. Show `keys.sas`.
    NeedsApproval { keys: SessionKeys },
    /// A password was given and matched no slot. Send [`HostPending::error_packet`] with `WrongPassword`.
    WrongPassword,
}

impl HostHandshake {
    /// Handles a ClientHello. `passwords` = [one-time, permanent]; `None` disables a slot.
    /// Returns the pending state and the ServerHello packet to send.
    pub fn respond(
        identity: &IdentityKey,
        info: PeerInfo,
        client_hello_packet: &[u8],
        passwords: [Option<&str>; 2],
    ) -> Result<(HostPending, Vec<u8>)> {
        let (ch, ch_bytes) = match wire::decode(client_hello_packet)? {
            Packet::Handshake(Handshake::ClientHello(ch)) => {
                let bytes = postcard::to_allocvec(&ch).expect("encodes");
                (ch, bytes)
            }
            _ => return Err(Error::Unexpected("expected ClientHello")),
        };
        if ch.proto != PROTO_VERSION {
            return Err(Error::Version(ch.proto));
        }
        if !ch.spake.is_empty() && ch.spake.len() != SLOTS {
            return Err(Error::Malformed("spake slot count"));
        }
        let eph = EphemeralSecret::random_from_rng(OsRng);
        let eph_pub = PublicKey::from(&eph).to_bytes();

        let mut spake_states = Vec::new();
        let mut spake_msgs = Vec::new();
        if !ch.spake.is_empty() {
            for (slot, pw) in passwords.iter().enumerate() {
                match pw.filter(|p| !p.trim().is_empty()) {
                    Some(pw) => {
                        let (state, msg) = Spake2::<Ed25519Group>::start_b(
                            &Password::new(slot_password(slot, pw)),
                            &Identity::new(SPAKE_ID_VIEWER),
                            &Identity::new(SPAKE_ID_HOST),
                        );
                        spake_states.push(Some(state));
                        spake_msgs.push(msg);
                    }
                    None => {
                        spake_states.push(None);
                        spake_msgs.push(Vec::new());
                    }
                }
            }
        }

        let mut sh = ServerHello {
            proto: PROTO_VERSION,
            info,
            host_key: identity.public(),
            eph: eph_pub,
            spake: spake_msgs,
            sig: Vec::new(),
        };
        let th = transcript(&ch_bytes, &unsigned_server_hello(&sh));
        sh.sig = identity.sign(&sig_message(&th)).to_vec();

        let dh = dh(eph, &ch.eph)?;
        let base = prk(&th, &dh, None);
        let mut slots = Vec::new();
        let mut proofs = Vec::new();
        for (state, their) in spake_states.into_iter().zip(ch.spake.iter()) {
            match state.map(|s| s.finish(their)) {
                Some(Ok(key)) => {
                    let hk = prk(&th, &dh, Some(&key));
                    proofs.push(Some(expand::<32>(&hk, "rc/v1/proof")));
                    slots.push(Some(session_keys(&hk, &base)));
                }
                _ => {
                    proofs.push(None);
                    slots.push(None);
                }
            }
        }
        let pending = HostPending {
            viewer_info: ch.info,
            viewer_has_password: !ch.spake.is_empty(),
            slots,
            proofs,
            approval: session_keys(&base, &base),
        };
        Ok((pending, wire::encode_handshake(&Handshake::ServerHello(sh))))
    }
}

impl HostPending {
    pub fn on_client_auth(&self, packet: &[u8]) -> Result<HostAuthOutcome> {
        let auth = match wire::decode(packet)? {
            Packet::Handshake(Handshake::ClientAuth(a)) => a,
            _ => return Err(Error::Unexpected("expected ClientAuth")),
        };
        if !self.viewer_has_password {
            return Ok(HostAuthOutcome::NeedsApproval { keys: self.approval.clone() });
        }
        for (slot, (expected, keys)) in self.proofs.iter().zip(&self.slots).enumerate() {
            if let (Some(expected), Some(keys), Some(given)) = (expected, keys, auth.proofs.get(slot)) {
                if constant_time_eq(expected, given) {
                    let slot = if slot == 0 { PasswordSlot::OneTime } else { PasswordSlot::Permanent };
                    return Ok(HostAuthOutcome::Password { slot, keys: keys.clone() });
                }
            }
        }
        Ok(HostAuthOutcome::WrongPassword)
    }

    pub fn error_packet(err: HandshakeError) -> Vec<u8> {
        wire::encode_handshake(&Handshake::Error(err))
    }
}

fn constant_time_eq(a: &[u8; 32], b: &[u8; 32]) -> bool {
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cipher::Role;

    fn info(name: &str) -> PeerInfo {
        PeerInfo { name: name.into(), os: Os::current(), app_version: "2.0.0".into(), device_id: None }
    }

    fn run(viewer_pw: Option<&str>, host_pw: [Option<&str>; 2]) -> (Result<ViewerPending>, HostAuthOutcome) {
        let host_id = IdentityKey::generate();
        let (vh, ch) = ViewerHandshake::start(info("viewer"), viewer_pw);
        let (hp, sh) = HostHandshake::respond(&host_id, info("host"), &ch, host_pw).unwrap();
        let vp = vh.on_server_hello(&sh, None).unwrap();
        let outcome = hp.on_client_auth(&vp.packet).unwrap();
        (Ok(vp), outcome)
    }

    fn check_keys(vp: &ViewerPending, keys: &SessionKeys, expect: AuthMode) {
        let (mut hs, _) = keys.split(Role::Host);
        let first = hs.seal(b"auth-ok").remove(0);
        let (mode, vkeys) = vp.resolve(&first).unwrap();
        assert_eq!(mode, expect);
        let (_, mut vo) = vkeys.split(Role::Viewer);
        assert_eq!(vo.open(&first).unwrap().unwrap(), b"auth-ok");
    }

    #[test]
    fn one_time_password() {
        let (vp, out) = run(Some("AbC123 "), [Some("abc123"), Some("Secret!")]);
        let vp = vp.unwrap();
        match out {
            HostAuthOutcome::Password { slot: PasswordSlot::OneTime, keys } => {
                check_keys(&vp, &keys, AuthMode::Password(PasswordSlot::OneTime))
            }
            o => panic!("{o:?}"),
        }
    }

    #[test]
    fn permanent_password() {
        let (vp, out) = run(Some("Secret!"), [Some("abc123"), Some("Secret!")]);
        let vp = vp.unwrap();
        match out {
            HostAuthOutcome::Password { slot: PasswordSlot::Permanent, keys } => {
                check_keys(&vp, &keys, AuthMode::Password(PasswordSlot::Permanent))
            }
            o => panic!("{o:?}"),
        }
    }

    #[test]
    fn permanent_is_case_sensitive() {
        let (_, out) = run(Some("secret!"), [None, Some("Secret!")]);
        assert!(matches!(out, HostAuthOutcome::WrongPassword));
    }

    #[test]
    fn wrong_password() {
        let (_, out) = run(Some("nope"), [Some("abc123"), None]);
        assert!(matches!(out, HostAuthOutcome::WrongPassword));
    }

    #[test]
    fn approval_with_matching_sas() {
        let (vp, out) = run(None, [Some("abc123"), None]);
        let vp = vp.unwrap();
        match out {
            HostAuthOutcome::NeedsApproval { keys } => {
                assert_eq!(keys.sas, vp.sas);
                assert_eq!(keys.sas.len(), 6);
                check_keys(&vp, &keys, AuthMode::Approved);
            }
            o => panic!("{o:?}"),
        }
    }

    #[test]
    fn pinned_key_mismatch_and_tamper() {
        let host_id = IdentityKey::generate();
        let (vh, ch) = ViewerHandshake::start(info("viewer"), Some("x"));
        let (_, sh) = HostHandshake::respond(&host_id, info("host"), &ch, [Some("x"), None]).unwrap();
        assert!(matches!(vh.on_server_hello(&sh, Some([9; 32])), Err(Error::HostKeyChanged)));

        let (vh, ch) = ViewerHandshake::start(info("viewer"), Some("x"));
        let (_, mut sh) = HostHandshake::respond(&host_id, info("host"), &ch, [Some("x"), None]).unwrap();
        let n = sh.len();
        sh[n - 70] ^= 1;
        assert!(vh.on_server_hello(&sh, None).is_err());
    }

    #[test]
    fn rejection_surfaces() {
        let (vh, _) = ViewerHandshake::start(info("viewer"), None);
        let err = HostPending::error_packet(HandshakeError::Denied);
        assert!(matches!(vh.on_server_hello(&err, None), Err(Error::Rejected(HandshakeError::Denied))));
    }
}
