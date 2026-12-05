//! Relay control messages (JSON text frames). See `docs/PROTOCOL.md`, section "Relay".

use serde::{Deserialize, Serialize};

pub const PATH_HOST: &str = "/v1/host";
pub const PATH_CONNECT: &str = "/v1/connect";
pub const PATH_ACCEPT: &str = "/v1/accept";
pub const PATH_PRESENCE: &str = "/v1/presence";
pub const PATH_HEALTH: &str = "/v1/health";

/// WebSocket close codes the relay uses.
pub mod close {
    pub const ID_TAKEN: u16 = 4001;
    pub const REPLACED: u16 = 4002;
    pub const BAD_AUTH: u16 = 4003;
    pub const OFFLINE: u16 = 4004;
    pub const TIMEOUT: u16 = 4005;
    pub const BAD_REQUEST: u16 = 4006;
    pub const RATE_LIMITED: u16 = 4008;
    pub const PEER_LEFT: u16 = 4010;
}

/// Relay -> client.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ServerMsg {
    /// Sent to a host control socket right after it opens.
    Challenge {
        nonce: String,
    },
    /// Host authenticated. `claimed` = this id was registered to this key just now.
    Ok {
        claimed: bool,
    },
    /// To the host control socket: a viewer wants a session. The host opens `/v1/accept` with this sid.
    Incoming {
        sid: String,
        name: String,
        os: String,
        #[serde(default)]
        country: Option<String>,
    },
    /// To a viewer: the host was told, waiting for it to join.
    Waiting {
        sid: String,
    },
    /// To both session sockets: from now on binary frames are forwarded to the peer.
    Paired,
    Error {
        code: String,
        #[serde(default)]
        message: Option<String>,
    },
    Pong,
}

/// Client -> relay.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ClientMsg {
    /// Answer to `Challenge` on `/v1/host`. `key` and `sig` are base64 (standard, padded).
    Auth {
        key: String,
        sig: String,
        name: String,
        os: String,
        ver: String,
    },
    Ping,
}

/// Body of `GET /v1/presence?ids=a,b,c`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Presence {
    pub online: bool,
    /// Unix ms of the last time the host was connected, if known.
    #[serde(default)]
    pub last_seen: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_shape() {
        let s = serde_json::to_string(&ServerMsg::Incoming {
            sid: "ab".into(),
            name: "Mac".into(),
            os: "macos".into(),
            country: None,
        })
        .unwrap();
        assert_eq!(
            s,
            r#"{"t":"incoming","sid":"ab","name":"Mac","os":"macos","country":null}"#
        );
        let c: ClientMsg = serde_json::from_str(r#"{"t":"ping"}"#).unwrap();
        assert_eq!(c, ClientMsg::Ping);
        let c: ServerMsg = serde_json::from_str(r#"{"t":"error","code":"offline"}"#).unwrap();
        assert_eq!(
            c,
            ServerMsg::Error {
                code: "offline".into(),
                message: None
            }
        );
    }
}
