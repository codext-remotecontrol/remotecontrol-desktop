//! End-to-end handshake between a viewer and a host (protocol version 2).
//!
//! ```text
//! viewer -> host   ClientHello { info, commit = H(eph_v, spake A msgs), password: bool }
//! host   -> viewer ServerHello { info, host_key, eph_h, spake: [B_onetime, B_permanent], sig }
//! viewer -> host   ClientAuth  { eph_v, spake A msgs (revealed), proofs, viewer_key, viewer_sig }
//! host   -> viewer first sealed message (Msg::AuthOk or Msg::AwaitingApproval) or Handshake::Error
//! ```
//!
//! * The viewer commits to its ephemeral key and SPAKE2 messages before it sees the host's, and the host's are
//!   signed before it sees the viewer's. Neither side (nor a relay in the middle) can choose its values after
//!   seeing the other's, so a man in the middle can't grind the 6 digit approval code (SAS) into matching.
//! * `th` = hash of both hellos (the host signs it); `th2` = hash of `th` and the revealed viewer values.
//! * `dh` = X25519 of the ephemeral keys (forward secrecy for every session).
//! * With a password, slot i yields `prk_i = HKDF-Extract(th2, dh || spake_key_i)`; the viewer proves knowledge
//!   with `HKDF-Expand(prk_i, "proof")`. SPAKE2 keeps the password safe from the relay: a man in the middle gets
//!   one online guess per connection, never an offline dictionary attack. A viewer that gave a password accepts
//!   only password keys, so the relay can't downgrade the session to approval.
//! * Without a password the session key is `HKDF-Extract(th2, dh)` and the host must approve the session by hand.
//!   Both sides show the SAS derived from it (it depends on both sides' ephemeral keys).
//! * The viewer signs `th2` and its proofs with its own identity key, so the host knows which device asks.
//! * Slot 0 = one-time password (compared lowercase), slot 1 = permanent password (exact).

use hkdf::Hkdf;
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use spake2::{Ed25519Group, Identity, Password, Spake2};
use x25519_dalek::{PublicKey, StaticSecret};

use crate::cipher::SessionKeys;
use crate::keys::{self, IdentityKey};
use crate::wire::{self, Packet};
use crate::{Error, PROTO_VERSION, Result};

const SLOTS: usize = 2;
const SPAKE_ID_VIEWER: &[u8] = b"rc/v2/viewer";
const SPAKE_ID_HOST: &[u8] = b"rc/v2/host";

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
    /// Device name the user sees, e.g. "Daniel's MacBook Pro". Unverified: sanitize before showing it.
    pub name: String,
    pub os: Os,
    pub app_version: String,
    /// The peer's own 9-digit id, if it has one (viewers that also host). Unverified.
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
    /// `SHA256("rc/v2/commit" || eph || spake messages)`, revealed in [`ClientAuth`].
    pub commit: [u8; 32],
    /// The viewer authenticates with a password (the host prepares SPAKE2 for its slots).
    pub password: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ServerHello {
    pub proto: u16,
    pub info: PeerInfo,
    pub host_key: [u8; 32],
    pub eph: [u8; 32],
    /// One SPAKE2 message per slot when the viewer has a password; an empty entry means the slot is disabled.
    pub spake: Vec<Vec<u8>>,
    /// Ed25519 signature of `"rc/v2/server-sig" || th`.
    pub sig: Vec<u8>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClientAuth {
    /// The values committed to in [`ClientHello::commit`].
    pub eph: [u8; 32],
    pub spake: Vec<Vec<u8>>,
    pub proofs: Vec<[u8; 32]>,
    /// The viewer's long-term identity key and its signature of `"rc/v2/client-sig" || th2 || proofs`.
    pub viewer_key: [u8; 32],
    pub sig: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HandshakeError {
    WrongPassword,
    /// Too many wrong passwords; try again after this many seconds.
    LockedOut {
        secs: u32,
    },
    /// The host user declined.
    Denied,
    /// The host doesn't accept sessions without a password.
    PasswordRequired,
    Busy,
    Version {
        min: u16,
        max: u16,
    },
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
    if slot == PasswordSlot::OneTime as usize {
        p.to_lowercase().into_bytes()
    } else {
        p.as_bytes().to_vec()
    }
}

fn commitment(eph: &[u8; 32], spake: &[Vec<u8>]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"rc/v2/commit");
    h.update(eph);
    h.update((spake.len() as u64).to_le_bytes());
    for m in spake {
        h.update((m.len() as u64).to_le_bytes());
        h.update(m);
    }
    h.finalize().into()
}

fn transcript(client_hello: &[u8], server_hello_unsigned: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"rc/v2/transcript");
    h.update((client_hello.len() as u64).to_le_bytes());
    h.update(client_hello);
    h.update((server_hello_unsigned.len() as u64).to_le_bytes());
    h.update(server_hello_unsigned);
    h.finalize().into()
}

/// `th` extended with the revealed viewer values.
fn transcript2(th: &[u8; 32], eph: &[u8; 32], spake: &[Vec<u8>]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"rc/v2/transcript2");
    h.update(th);
    h.update(commitment(eph, spake));
    h.finalize().into()
}

fn server_sig_message(th: &[u8; 32]) -> Vec<u8> {
    let mut m = b"rc/v2/server-sig".to_vec();
    m.extend_from_slice(th);
    m
}

fn client_sig_message(th2: &[u8; 32], proofs: &[[u8; 32]]) -> Vec<u8> {
    let mut m = b"rc/v2/client-sig".to_vec();
    m.extend_from_slice(th2);
    for p in proofs {
        m.extend_from_slice(p);
    }
    m
}

fn prk(th2: &[u8; 32], dh: &[u8; 32], spake_key: Option<&[u8]>) -> Hkdf<Sha256> {
    let mut ikm = dh.to_vec();
    if let Some(k) = spake_key {
        ikm.extend_from_slice(k);
    }
    Hkdf::<Sha256>::new(Some(th2), &ikm)
}

fn expand<const N: usize>(hk: &Hkdf<Sha256>, label: &str) -> [u8; N] {
    let mut out = [0u8; N];
    hk.expand(label.as_bytes(), &mut out).expect("hkdf length");
    out
}

fn session_keys(hk: &Hkdf<Sha256>, sas_source: &Hkdf<Sha256>) -> SessionKeys {
    let sas_bytes: [u8; 8] = expand(sas_source, "rc/v2/sas");
    SessionKeys {
        viewer_to_host: expand(hk, "rc/v2/key/v2h"),
        host_to_viewer: expand(hk, "rc/v2/key/h2v"),
        direct_tag: expand(hk, "rc/v2/direct-tag"),
        sas: format!("{:06}", u64::from_le_bytes(sas_bytes) % 1_000_000),
    }
}

fn unsigned_server_hello(sh: &ServerHello) -> Vec<u8> {
    let mut copy = sh.clone();
    copy.sig = Vec::new();
    postcard::to_allocvec(&copy).expect("encodes")
}

fn dh(secret: &StaticSecret, their: &[u8; 32]) -> Result<[u8; 32]> {
    let shared = secret.diffie_hellman(&PublicKey::from(*their));
    if !shared.was_contributory() {
        return Err(Error::AuthFailed);
    }
    Ok(*shared.as_bytes())
}

fn slot_of(i: usize) -> PasswordSlot {
    if i == 0 {
        PasswordSlot::OneTime
    } else {
        PasswordSlot::Permanent
    }
}

// ---------------------------------------------------------------------------------------------- viewer side

pub struct ViewerHandshake {
    eph: StaticSecret,
    spake: Vec<Spake2<Ed25519Group>>,
    spake_msgs: Vec<Vec<u8>>,
    hello_bytes: Vec<u8>,
    identity: IdentityKey,
}

/// The viewer after ServerHello: it sent ClientAuth and waits for the host's first sealed packet.
pub struct ViewerPending {
    /// ClientAuth packet to send now.
    pub packet: Vec<u8>,
    pub host_info: PeerInfo,
    pub host_key: [u8; 32],
    /// Six digit code to show while waiting for the host's approval.
    pub sas: String,
    /// Whether a password was offered (then only password keys are accepted).
    pub with_password: bool,
    candidates: Vec<(AuthMode, SessionKeys)>,
}

impl ViewerHandshake {
    /// Starts a handshake as the device `identity`. Returns the ClientHello packet to send.
    pub fn start(
        info: PeerInfo,
        password: Option<&str>,
        identity: &IdentityKey,
    ) -> (Self, Vec<u8>) {
        let eph = StaticSecret::random_from_rng(OsRng);
        let eph_pub = PublicKey::from(&eph).to_bytes();
        let mut spake = Vec::new();
        let mut spake_msgs = Vec::new();
        if let Some(pw) = password.filter(|p| !p.trim().is_empty()) {
            for slot in 0..SLOTS {
                let (state, msg) = Spake2::<Ed25519Group>::start_a(
                    &Password::new(slot_password(slot, pw)),
                    &Identity::new(SPAKE_ID_VIEWER),
                    &Identity::new(SPAKE_ID_HOST),
                );
                spake.push(state);
                spake_msgs.push(msg);
            }
        }
        let hello = ClientHello {
            proto: PROTO_VERSION,
            info,
            commit: commitment(&eph_pub, &spake_msgs),
            password: !spake.is_empty(),
        };
        let hello_bytes = postcard::to_allocvec(&hello).expect("encodes");
        let packet = wire::encode_handshake(&Handshake::ClientHello(hello));
        (
            Self {
                eph,
                spake,
                spake_msgs,
                hello_bytes,
                identity: identity.clone(),
            },
            packet,
        )
    }

    /// Handles the ServerHello. `pinned_host_key` is the key remembered for this device id, if any.
    pub fn on_server_hello(
        self,
        packet: &[u8],
        pinned_host_key: Option<[u8; 32]>,
    ) -> Result<ViewerPending> {
        let sh = match wire::decode(packet)? {
            Packet::Handshake(Handshake::ServerHello(sh)) => sh,
            Packet::Handshake(Handshake::Error(e)) => return Err(Error::Rejected(e)),
            _ => return Err(Error::Unexpected("expected ServerHello")),
        };
        if sh.proto != PROTO_VERSION {
            return Err(Error::Version(sh.proto));
        }
        let th = transcript(&self.hello_bytes, &unsigned_server_hello(&sh));
        if !keys::verify(&sh.host_key, &server_sig_message(&th), &sh.sig) {
            return Err(Error::BadSignature);
        }
        if let Some(pinned) = pinned_host_key
            && pinned != sh.host_key
        {
            return Err(Error::HostKeyChanged);
        }
        let eph_pub = PublicKey::from(&self.eph).to_bytes();
        let th2 = transcript2(&th, &eph_pub, &self.spake_msgs);
        let dh = dh(&self.eph, &sh.eph)?;
        let base = prk(&th2, &dh, None);

        let with_password = !self.spake.is_empty();
        let mut candidates = Vec::new();
        let mut proofs = Vec::new();
        if with_password {
            if sh.spake.len() != SLOTS {
                return Err(Error::Malformed("spake slot count"));
            }
            for (slot, (state, their)) in self.spake.into_iter().zip(sh.spake.iter()).enumerate() {
                match (!their.is_empty())
                    .then(|| state.finish(their))
                    .and_then(|r| r.ok())
                {
                    Some(key) => {
                        let hk = prk(&th2, &dh, Some(&key));
                        proofs.push(expand::<32>(&hk, "rc/v2/proof"));
                        candidates
                            .push((AuthMode::Password(slot_of(slot)), session_keys(&hk, &base)));
                    }
                    None => proofs.push(rand::random()),
                }
            }
        } else {
            // Only without a password may the host pick approval: a relay can't downgrade a password session.
            candidates.push((AuthMode::Approved, session_keys(&base, &base)));
        }
        let sas = session_keys(&base, &base).sas;
        let sig = self
            .identity
            .sign(&client_sig_message(&th2, &proofs))
            .to_vec();
        let auth = ClientAuth {
            eph: eph_pub,
            spake: self.spake_msgs,
            proofs,
            viewer_key: self.identity.public(),
            sig,
        };
        let packet = wire::encode_handshake(&Handshake::ClientAuth(auth));
        Ok(ViewerPending {
            packet,
            host_info: sh.info,
            host_key: sh.host_key,
            sas,
            with_password,
            candidates,
        })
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
    /// Whether the viewer said it has a password.
    pub viewer_has_password: bool,
    commit: [u8; 32],
    th: [u8; 32],
    eph: StaticSecret,
    spake: Vec<Option<Spake2<Ed25519Group>>>,
}

#[derive(Debug)]
pub enum HostAuthOutcome {
    Password {
        slot: PasswordSlot,
        keys: SessionKeys,
    },
    /// No password given: ask the local user. Show `keys.sas`.
    NeedsApproval { keys: SessionKeys },
    /// A password was given and matched no slot. Send [`HostPending::error_packet`] with `WrongPassword`.
    WrongPassword,
}

/// A verified ClientAuth: the outcome and the viewer's identity key (it signed the transcript).
#[derive(Debug)]
pub struct HostAuth {
    pub outcome: HostAuthOutcome,
    pub viewer_key: [u8; 32],
}

/// Reads a ClientHello without doing any work (to decide early whether to refuse it).
pub fn peek_client_hello(packet: &[u8]) -> Option<ClientHello> {
    match wire::decode(packet) {
        Ok(Packet::Handshake(Handshake::ClientHello(ch))) => Some(ch),
        _ => None,
    }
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
        let ch = match wire::decode(client_hello_packet)? {
            Packet::Handshake(Handshake::ClientHello(ch)) => ch,
            _ => return Err(Error::Unexpected("expected ClientHello")),
        };
        if ch.proto != PROTO_VERSION {
            return Err(Error::Version(ch.proto));
        }
        let ch_bytes = postcard::to_allocvec(&ch).expect("encodes");
        let eph = StaticSecret::random_from_rng(OsRng);
        let eph_pub = PublicKey::from(&eph).to_bytes();

        let mut spake = Vec::new();
        let mut spake_msgs = Vec::new();
        if ch.password {
            for (slot, pw) in passwords.iter().enumerate() {
                match pw.filter(|p| !p.trim().is_empty()) {
                    Some(pw) => {
                        let (state, msg) = Spake2::<Ed25519Group>::start_b(
                            &Password::new(slot_password(slot, pw)),
                            &Identity::new(SPAKE_ID_VIEWER),
                            &Identity::new(SPAKE_ID_HOST),
                        );
                        spake.push(Some(state));
                        spake_msgs.push(msg);
                    }
                    None => {
                        spake.push(None);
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
        sh.sig = identity.sign(&server_sig_message(&th)).to_vec();
        let pending = HostPending {
            viewer_info: ch.info,
            viewer_has_password: ch.password,
            commit: ch.commit,
            th,
            eph,
            spake,
        };
        Ok((pending, wire::encode_handshake(&Handshake::ServerHello(sh))))
    }
}

impl HostPending {
    /// Checks the viewer's revealed values against its commitment and its signature, then the password proofs.
    pub fn on_client_auth(self, packet: &[u8]) -> Result<HostAuth> {
        let auth = match wire::decode(packet)? {
            Packet::Handshake(Handshake::ClientAuth(a)) => a,
            _ => return Err(Error::Unexpected("expected ClientAuth")),
        };
        if commitment(&auth.eph, &auth.spake) != self.commit {
            return Err(Error::AuthFailed);
        }
        let expect_slots = if self.viewer_has_password { SLOTS } else { 0 };
        if auth.spake.len() != expect_slots || auth.proofs.len() != expect_slots {
            return Err(Error::Malformed("spake slot count"));
        }
        let th2 = transcript2(&self.th, &auth.eph, &auth.spake);
        if !keys::verify(
            &auth.viewer_key,
            &client_sig_message(&th2, &auth.proofs),
            &auth.sig,
        ) {
            return Err(Error::BadSignature);
        }
        let dh = dh(&self.eph, &auth.eph)?;
        let base = prk(&th2, &dh, None);
        let viewer_key = auth.viewer_key;
        if !self.viewer_has_password {
            let outcome = HostAuthOutcome::NeedsApproval {
                keys: session_keys(&base, &base),
            };
            return Ok(HostAuth {
                outcome,
                viewer_key,
            });
        }
        for (slot, ((state, their), given)) in self
            .spake
            .into_iter()
            .zip(&auth.spake)
            .zip(&auth.proofs)
            .enumerate()
        {
            let Some(state) = state else { continue };
            let Ok(key) = state.finish(their) else {
                continue;
            };
            let hk = prk(&th2, &dh, Some(&key));
            let expected = expand::<32>(&hk, "rc/v2/proof");
            if constant_time_eq(&expected, given) {
                let outcome = HostAuthOutcome::Password {
                    slot: slot_of(slot),
                    keys: session_keys(&hk, &base),
                };
                return Ok(HostAuth {
                    outcome,
                    viewer_key,
                });
            }
        }
        Ok(HostAuth {
            outcome: HostAuthOutcome::WrongPassword,
            viewer_key,
        })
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
        PeerInfo {
            name: name.into(),
            os: Os::current(),
            app_version: "2.0.0".into(),
            device_id: None,
        }
    }

    fn run(
        viewer_pw: Option<&str>,
        host_pw: [Option<&str>; 2],
    ) -> (ViewerPending, HostAuth, IdentityKey) {
        let host_id = IdentityKey::generate();
        let viewer_id = IdentityKey::generate();
        let (vh, ch) = ViewerHandshake::start(info("viewer"), viewer_pw, &viewer_id);
        let (hp, sh) = HostHandshake::respond(&host_id, info("host"), &ch, host_pw).unwrap();
        let vp = vh.on_server_hello(&sh, None).unwrap();
        let auth = hp.on_client_auth(&vp.packet).unwrap();
        assert_eq!(
            auth.viewer_key,
            viewer_id.public(),
            "the host learns the viewer's key"
        );
        (vp, auth, viewer_id)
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
        let (vp, auth, _) = run(Some("AbC123 "), [Some("abc123"), Some("Secret!")]);
        match auth.outcome {
            HostAuthOutcome::Password {
                slot: PasswordSlot::OneTime,
                keys,
            } => check_keys(&vp, &keys, AuthMode::Password(PasswordSlot::OneTime)),
            o => panic!("{o:?}"),
        }
    }

    #[test]
    fn permanent_password() {
        let (vp, auth, _) = run(Some("Secret!"), [Some("abc123"), Some("Secret!")]);
        match auth.outcome {
            HostAuthOutcome::Password {
                slot: PasswordSlot::Permanent,
                keys,
            } => check_keys(&vp, &keys, AuthMode::Password(PasswordSlot::Permanent)),
            o => panic!("{o:?}"),
        }
    }

    #[test]
    fn permanent_is_case_sensitive() {
        let (_, auth, _) = run(Some("secret!"), [None, Some("Secret!")]);
        assert!(matches!(auth.outcome, HostAuthOutcome::WrongPassword));
    }

    #[test]
    fn wrong_password() {
        let (_, auth, _) = run(Some("nope"), [Some("abc123"), None]);
        assert!(matches!(auth.outcome, HostAuthOutcome::WrongPassword));
    }

    #[test]
    fn approval_with_matching_sas() {
        let (vp, auth, _) = run(None, [Some("abc123"), None]);
        match auth.outcome {
            HostAuthOutcome::NeedsApproval { keys } => {
                assert_eq!(keys.sas, vp.sas);
                assert_eq!(keys.sas.len(), 6);
                check_keys(&vp, &keys, AuthMode::Approved);
            }
            o => panic!("{o:?}"),
        }
    }

    #[test]
    fn a_password_session_cannot_be_downgraded_to_approval() {
        let host_id = IdentityKey::generate();
        let (vh, ch) = ViewerHandshake::start(info("viewer"), Some("pw"), &IdentityKey::generate());
        let (_, sh) =
            HostHandshake::respond(&host_id, info("host"), &ch, [Some("pw"), None]).unwrap();
        let vp = vh.on_server_hello(&sh, None).unwrap();
        assert!(vp.with_password);
        assert!(
            vp.candidates
                .iter()
                .all(|(m, _)| matches!(m, AuthMode::Password(_)))
        );
        // A relay answering with keys of its own (e.g. approval keys of a second handshake) is not accepted.
        let other = SessionKeys {
            viewer_to_host: [5; 32],
            host_to_viewer: [6; 32],
            direct_tag: [7; 16],
            sas: "0".into(),
        };
        let (mut hs, _) = other.split(Role::Host);
        assert!(matches!(
            vp.resolve(&hs.seal(b"auth-ok").remove(0)),
            Err(Error::AuthFailed)
        ));
    }

    #[test]
    fn reveal_must_match_the_commitment() {
        let host_id = IdentityKey::generate();
        let viewer_id = IdentityKey::generate();
        let (vh, ch) = ViewerHandshake::start(info("viewer"), None, &viewer_id);
        let (hp, sh) = HostHandshake::respond(&host_id, info("host"), &ch, [None, None]).unwrap();
        let vp = vh.on_server_hello(&sh, None).unwrap();
        // a viewer (or relay) that picks another ephemeral key after seeing the host's is refused
        let Packet::Handshake(Handshake::ClientAuth(mut auth)) = wire::decode(&vp.packet).unwrap()
        else {
            panic!()
        };
        auth.eph = PublicKey::from(&StaticSecret::random_from_rng(OsRng)).to_bytes();
        let tampered = wire::encode_handshake(&Handshake::ClientAuth(auth));
        assert!(matches!(
            hp.on_client_auth(&tampered),
            Err(Error::AuthFailed)
        ));
    }

    #[test]
    fn viewer_signature_is_checked() {
        let host_id = IdentityKey::generate();
        let (vh, ch) = ViewerHandshake::start(info("viewer"), None, &IdentityKey::generate());
        let (hp, sh) = HostHandshake::respond(&host_id, info("host"), &ch, [None, None]).unwrap();
        let vp = vh.on_server_hello(&sh, None).unwrap();
        let Packet::Handshake(Handshake::ClientAuth(mut auth)) = wire::decode(&vp.packet).unwrap()
        else {
            panic!()
        };
        auth.viewer_key = IdentityKey::generate().public();
        let tampered = wire::encode_handshake(&Handshake::ClientAuth(auth));
        assert!(matches!(
            hp.on_client_auth(&tampered),
            Err(Error::BadSignature)
        ));
    }

    /// The attack this version fixes: a relay in the middle runs one handshake with the host (learning the
    /// host's code) and grinds its ServerHello towards the viewer until the viewer's code matches. Now the viewer
    /// has committed to its ephemeral key before the ServerHello and reveals it only afterwards, so whatever the
    /// relay computes from the ClientHello can't predict the viewer's code. (Grinding for the last two digits keeps
    /// the test fast; the full code works the same way.)
    #[test]
    fn a_mitm_grinding_server_hellos_cannot_steer_the_viewer_sas() {
        let mitm = IdentityKey::generate();
        let mut hits = 0;
        for _ in 0..30 {
            let (vh, ch) = ViewerHandshake::start(info("viewer"), None, &IdentityKey::generate());
            let Packet::Handshake(Handshake::ClientHello(hello)) = wire::decode(&ch).unwrap()
            else {
                panic!()
            };
            let ch_bytes = postcard::to_allocvec(&hello).unwrap();
            // All the relay knows is the ClientHello; it guesses the viewer's ephemeral key and grinds.
            let guess = PublicKey::from(&StaticSecret::random_from_rng(OsRng)).to_bytes();
            let sh = loop {
                let eph = StaticSecret::random_from_rng(OsRng);
                let mut sh = ServerHello {
                    proto: PROTO_VERSION,
                    info: info("host"),
                    host_key: mitm.public(),
                    eph: PublicKey::from(&eph).to_bytes(),
                    spake: Vec::new(),
                    sig: Vec::new(),
                };
                let th = transcript(&ch_bytes, &unsigned_server_hello(&sh));
                let base = prk(
                    &transcript2(&th, &guess, &[]),
                    &dh(&eph, &guess).unwrap(),
                    None,
                );
                if session_keys(&base, &base).sas.ends_with("42") {
                    sh.sig = mitm.sign(&server_sig_message(&th)).to_vec();
                    break wire::encode_handshake(&Handshake::ServerHello(sh));
                }
            };
            if vh.on_server_hello(&sh, None).unwrap().sas.ends_with("42") {
                hits += 1;
            }
        }
        // By chance 1 in 100; the grind gives the relay no advantage.
        assert!(
            hits <= 3,
            "{hits} of 30 viewer codes followed the relay's choice"
        );
    }

    #[test]
    fn pinned_key_mismatch_and_tamper() {
        let host_id = IdentityKey::generate();
        let vid = IdentityKey::generate();
        let (vh, ch) = ViewerHandshake::start(info("viewer"), Some("x"), &vid);
        let (_, sh) =
            HostHandshake::respond(&host_id, info("host"), &ch, [Some("x"), None]).unwrap();
        assert!(matches!(
            vh.on_server_hello(&sh, Some([9; 32])),
            Err(Error::HostKeyChanged)
        ));

        let (vh, ch) = ViewerHandshake::start(info("viewer"), Some("x"), &vid);
        let (_, mut sh) =
            HostHandshake::respond(&host_id, info("host"), &ch, [Some("x"), None]).unwrap();
        let n = sh.len();
        sh[n - 70] ^= 1;
        assert!(vh.on_server_hello(&sh, None).is_err());
    }

    #[test]
    fn rejection_surfaces() {
        let (vh, _) = ViewerHandshake::start(info("viewer"), None, &IdentityKey::generate());
        let err = HostPending::error_packet(HandshakeError::Denied);
        assert!(matches!(
            vh.on_server_hello(&err, None),
            Err(Error::Rejected(HandshakeError::Denied))
        ));
    }

    #[test]
    fn hello_peek() {
        let (_, ch) = ViewerHandshake::start(info("viewer"), Some("pw"), &IdentityKey::generate());
        let h = peek_client_hello(&ch).unwrap();
        assert!(h.password);
        assert_eq!(h.proto, PROTO_VERSION);
        assert!(peek_client_hello(&[1, 2, 3]).is_none());
    }
}
