//! RemoteControl wire protocol.
//!
//! Everything two peers exchange travels as *packets*: one WebSocket binary message on the relay, or one
//! length-prefixed frame on a direct TCP link. A packet is either a plaintext handshake message
//! ([`wire::KIND_HANDSHAKE`]) or an encrypted session message ([`wire::KIND_SEALED`]).
//!
//! See `docs/PROTOCOL.md` for the full specification.

pub mod cipher;
pub mod handshake;
pub mod id;
pub mod keys;
pub mod msg;
pub mod relay;
pub mod wire;

pub use cipher::{Opener, Role, Sealer, SessionKeys};
pub use handshake::{
    AuthMode, HostAuth, HostAuthOutcome, HostHandshake, HostPending, PasswordSlot, PeerInfo,
    ViewerHandshake, ViewerPending,
};
pub use keys::IdentityKey;
pub use msg::Msg;

/// Version of the session protocol spoken inside the handshake. Bump on breaking changes.
pub const PROTO_VERSION: u16 = 2;

/// The relay every official build uses unless the user picks their own server.
pub const DEFAULT_RELAY: &str = "wss://rc-relay.codext.de";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("malformed packet: {0}")]
    Malformed(&'static str),
    #[error("decode error: {0}")]
    Decode(#[from] postcard::Error),
    #[error("unexpected message: {0}")]
    Unexpected(&'static str),
    #[error("authentication failed")]
    AuthFailed,
    #[error("the host's identity key changed")]
    HostKeyChanged,
    #[error("bad signature")]
    BadSignature,
    #[error("decryption failed")]
    Decrypt,
    #[error("replayed or reordered packet")]
    Replay,
    #[error("message too large")]
    TooLarge,
    #[error("protocol version {0} is not supported")]
    Version(u16),
    #[error("handshake rejected: {0:?}")]
    Rejected(handshake::HandshakeError),
}

pub type Result<T> = std::result::Result<T, Error>;
