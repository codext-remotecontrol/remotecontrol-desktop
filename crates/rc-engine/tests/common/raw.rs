//! A viewer speaking the session protocol by hand, for flow-control tests.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use rc_proto::ViewerHandshake;
use rc_proto::cipher::{Opener, Role, Sealer};
use rc_proto::handshake::{Os, PeerInfo};
use rc_proto::msg::Msg;
use tokio_tungstenite::tungstenite::Message;

pub type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

pub struct RawViewer {
    ws: Ws,
    sealer: Sealer,
    opener: Opener,
}

impl RawViewer {
    pub async fn connect(relay_url: &str, id: &str, password: &str) -> (Self, Msg) {
        let (mut ws, _) = tokio_tungstenite::connect_async(format!(
            "{relay_url}/v1/connect?id={id}&name=raw&os=linux"
        ))
        .await
        .unwrap();
        loop {
            match ws.next().await.unwrap().unwrap() {
                Message::Text(t) if t.as_str().contains("paired") => break,
                Message::Text(_) => {}
                m => panic!("unexpected {m:?}"),
            }
        }
        let info = PeerInfo {
            name: "raw".into(),
            os: Os::Linux,
            app_version: "2.0.0".into(),
            device_id: None,
        };
        let (hs, hello) = ViewerHandshake::start(
            info,
            Some(password),
            &rc_proto::keys::IdentityKey::generate(),
        );
        ws.send(Message::Binary(hello.into())).await.unwrap();
        let sh = Self::binary(&mut ws).await;
        let pending = hs.on_server_hello(&sh, None).unwrap();
        ws.send(Message::Binary(pending.packet.clone().into()))
            .await
            .unwrap();
        let first = Self::binary(&mut ws).await;
        let (_, keys) = pending.resolve(&first).unwrap();
        let (sealer, mut opener) = keys.split(Role::Viewer);
        let auth = Msg::decode(&opener.open(&first).unwrap().unwrap()).unwrap();
        (Self { ws, sealer, opener }, auth)
    }

    async fn binary(ws: &mut Ws) -> Vec<u8> {
        loop {
            if let Message::Binary(b) = ws.next().await.unwrap().unwrap() {
                return b.to_vec();
            }
        }
    }

    pub async fn send(&mut self, m: Msg) {
        for p in self.sealer.seal(&m.encode()) {
            self.ws.send(Message::Binary(p.into())).await.unwrap();
        }
    }

    /// Next message other than Ping/Pong (pings are answered), or None after `timeout`.
    pub async fn recv(&mut self, timeout: Duration) -> Option<Msg> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let item = tokio::time::timeout_at(deadline, self.ws.next())
                .await
                .ok()??;
            let Message::Binary(b) = item.ok()? else {
                continue;
            };
            let Some(bytes) = self.opener.open(&b).unwrap() else {
                continue;
            };
            match Msg::decode(&bytes).unwrap() {
                Msg::Ping { t } => self.send(Msg::Pong { t }).await,
                Msg::Pong { .. } => {}
                m => return Some(m),
            }
        }
    }

    /// Collects video frame sequence numbers for `d`, without acknowledging.
    pub async fn frames_for(&mut self, d: Duration) -> Vec<(u32, bool)> {
        let deadline = tokio::time::Instant::now() + d;
        let mut out = Vec::new();
        loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            if left.is_zero() {
                return out;
            }
            match self.recv(left).await {
                Some(Msg::VideoFrame { seq, key, .. }) => out.push((seq, key)),
                Some(_) => {}
                None => return out,
            }
        }
    }
}

/// A host speaking the relay and handshake protocols by hand, to play a misbehaving computer.
pub struct RawHost {
    pub id: String,
    pub key: rc_proto::keys::IdentityKey,
    url: String,
    control: Ws,
}

impl RawHost {
    pub async fn register(relay_url: &str) -> Self {
        use base64::Engine;
        use base64::engine::general_purpose::STANDARD as B64;
        use rc_proto::relay::{ClientMsg, ServerMsg};
        let key = rc_proto::keys::IdentityKey::generate();
        let id = rc_proto::id::generate_id();
        let (mut control, _) =
            tokio_tungstenite::connect_async(format!("{relay_url}/v1/host?id={id}"))
                .await
                .unwrap();
        let nonce = match Self::server_msg(&mut control).await {
            ServerMsg::Challenge { nonce } => nonce,
            m => panic!("unexpected {m:?}"),
        };
        let host = relay_url.trim_start_matches("ws://");
        let sig = key.sign(&rc_proto::keys::relay_auth_message(host, &id, &nonce));
        let auth = ClientMsg::Auth {
            key: B64.encode(key.public()),
            sig: B64.encode(sig),
            name: "raw host".into(),
            os: "linux".into(),
            ver: "2.0.0".into(),
        };
        control
            .send(Message::Text(serde_json::to_string(&auth).unwrap().into()))
            .await
            .unwrap();
        match Self::server_msg(&mut control).await {
            ServerMsg::Ok { .. } => {}
            m => panic!("unexpected {m:?}"),
        }
        Self {
            id,
            key,
            url: relay_url.to_string(),
            control,
        }
    }

    async fn server_msg(ws: &mut Ws) -> rc_proto::relay::ServerMsg {
        loop {
            if let Message::Text(t) = ws.next().await.unwrap().unwrap() {
                return serde_json::from_str(t.as_str()).unwrap();
            }
        }
    }

    /// Waits for the next viewer and joins its session socket.
    pub async fn accept(&mut self) -> Ws {
        use base64::Engine;
        use base64::engine::general_purpose::URL_SAFE_NO_PAD;
        let sid = loop {
            if let rc_proto::relay::ServerMsg::Incoming { sid, .. } =
                Self::server_msg(&mut self.control).await
            {
                break sid;
            }
        };
        let host = self.url.trim_start_matches("ws://");
        let sig = URL_SAFE_NO_PAD.encode(
            self.key
                .sign(&rc_proto::keys::relay_accept_message(host, &self.id, &sid)),
        );
        let (mut ws, _) = tokio_tungstenite::connect_async(format!(
            "{}/v1/accept?id={}&sid={sid}&sig={sig}",
            self.url, self.id
        ))
        .await
        .unwrap();
        loop {
            if let Message::Text(t) = ws.next().await.unwrap().unwrap()
                && t.as_str().contains("paired")
            {
                return ws;
            }
        }
    }

    pub async fn recv(ws: &mut Ws) -> Vec<u8> {
        RawViewer::binary(ws).await
    }

    pub async fn send(ws: &mut Ws, packet: Vec<u8>) {
        ws.send(Message::Binary(packet.into())).await.unwrap();
    }

    pub async fn send_sealed(ws: &mut Ws, sealer: &mut Sealer, m: Msg) {
        for p in sealer.seal(&m.encode()) {
            Self::send(ws, p).await;
        }
    }
}
