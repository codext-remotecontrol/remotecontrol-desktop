//! A viewer speaking the session protocol by hand, for flow-control tests.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use rc_proto::ViewerHandshake;
use rc_proto::cipher::{Opener, Role, Sealer};
use rc_proto::handshake::{Os, PeerInfo};
use rc_proto::msg::Msg;
use tokio_tungstenite::tungstenite::Message;

type Ws =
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
        let (hs, hello) = ViewerHandshake::start(info, Some(password));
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
            match ws.next().await.unwrap().unwrap() {
                Message::Binary(b) => return b.to_vec(),
                _ => {}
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
