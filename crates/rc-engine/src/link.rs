//! A packet transport between two peers: the paired relay WebSocket (one packet per binary message) or a direct
//! TCP connection (u32 BE length prefix per packet). Each link runs one reader and one writer task; the writer
//! takes groups of packets (all fragments of one message) from a bounded queue.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use rc_proto::relay::ServerMsg;
use rc_proto::wire::MAX_PACKET;
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader, BufWriter};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

use crate::relay::Ws;

pub(crate) type LinkId = u32;
pub(crate) type PacketGroup = Vec<Vec<u8>>;

/// How a link ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LinkEnd {
    /// The relay closed the socket (with its close code, e.g. 4010 `peer_left`) or sent an error.
    Relay {
        code: Option<u16>,
        reason: String,
    },
    Eof,
    Error(String),
}

impl std::fmt::Display for LinkEnd {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LinkEnd::Relay {
                code: Some(c),
                reason,
            } => write!(f, "relay closed ({c} {reason})"),
            LinkEnd::Relay { code: None, reason } => write!(f, "relay closed ({reason})"),
            LinkEnd::Eof => f.write_str("connection closed"),
            LinkEnd::Error(e) => f.write_str(e),
        }
    }
}

pub(crate) enum Link {
    Relay(Box<Ws>),
    Direct(TcpStream),
}

const RELAY_KEEPALIVE: Duration = Duration::from_secs(25);

fn write_timeout(bytes: usize) -> Duration {
    Duration::from_secs(10) + Duration::from_millis((bytes / 64) as u64)
}

impl Link {
    pub fn relay(ws: Ws) -> Self {
        Link::Relay(Box::new(ws))
    }

    pub async fn send(&mut self, packet: Vec<u8>) -> Result<(), LinkEnd> {
        let n = packet.len();
        let fut = async {
            match self {
                Link::Relay(ws) => ws
                    .send(Message::Binary(packet.into()))
                    .await
                    .map_err(|e| LinkEnd::Error(e.to_string())),
                Link::Direct(s) => s
                    .write_all(&rc_proto::wire::length_prefixed(&packet))
                    .await
                    .map_err(|e| LinkEnd::Error(e.to_string())),
            }
        };
        tokio::time::timeout(write_timeout(n), fut)
            .await
            .map_err(|_| LinkEnd::Error("write timed out".into()))?
    }

    /// Next packet, waiting at most `timeout`.
    pub async fn recv(&mut self, timeout: Duration) -> Result<Vec<u8>, LinkEnd> {
        let fut = async {
            match self {
                Link::Relay(ws) => relay_recv(ws).await,
                Link::Direct(s) => direct_recv(s).await,
            }
        };
        tokio::time::timeout(timeout, fut)
            .await
            .map_err(|_| LinkEnd::Error("timed out".into()))?
    }

    pub async fn close(self) {
        match self {
            Link::Relay(mut ws) => {
                let _ = tokio::time::timeout(
                    Duration::from_secs(2),
                    WebSocketStream::close(&mut ws, None),
                )
                .await;
            }
            Link::Direct(mut s) => {
                let _ = tokio::time::timeout(Duration::from_secs(2), s.shutdown()).await;
            }
        }
    }
}

async fn relay_recv<S>(ws: &mut S) -> Result<Vec<u8>, LinkEnd>
where
    S: futures_util::Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    loop {
        match ws.next().await {
            None => return Err(LinkEnd::Eof),
            Some(Err(e)) => return Err(LinkEnd::Error(e.to_string())),
            Some(Ok(Message::Binary(b))) => {
                if b.len() > MAX_PACKET {
                    return Err(LinkEnd::Error("packet too large".into()));
                }
                return Ok(b.to_vec());
            }
            Some(Ok(Message::Text(t))) => {
                if let Ok(ServerMsg::Error { code, message }) =
                    serde_json::from_str::<ServerMsg>(t.as_str())
                {
                    return Err(LinkEnd::Relay {
                        code: None,
                        reason: message.unwrap_or(code),
                    });
                }
            }
            Some(Ok(Message::Close(f))) => {
                return Err(LinkEnd::Relay {
                    code: f.as_ref().map(|f| u16::from(f.code)),
                    reason: f.map(|f| f.reason.to_string()).unwrap_or_default(),
                });
            }
            Some(Ok(_)) => {}
        }
    }
}

async fn direct_recv<R: tokio::io::AsyncRead + Unpin>(r: &mut R) -> Result<Vec<u8>, LinkEnd> {
    let len = match r.read_u32().await {
        Ok(n) => n as usize,
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Err(LinkEnd::Eof),
        Err(e) => return Err(LinkEnd::Error(e.to_string())),
    };
    if len == 0 || len > MAX_PACKET {
        return Err(LinkEnd::Error(format!("bad packet length {len}")));
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf)
        .await
        .map_err(|e| LinkEnd::Error(e.to_string()))?;
    Ok(buf)
}

/// From a link's reader task to the session.
#[derive(Debug)]
pub(crate) enum LinkEvent {
    Packet(LinkId, Vec<u8>),
    Closed(LinkId, LinkEnd),
}

pub(crate) struct LinkTasks {
    pub reader: JoinHandle<()>,
    pub writer: JoinHandle<()>,
}

impl LinkTasks {
    pub fn abort(&self) {
        self.reader.abort();
        self.writer.abort();
    }
}

/// Splits a link into a reader task (packets to `events`) and a writer task (groups from the returned queue).
/// The writer queue holds one group so the session decides priorities as late as possible. Dropping the
/// sender closes the link gracefully after the queued data is written.
pub(crate) fn spawn(
    link: Link,
    id: LinkId,
    events: mpsc::Sender<LinkEvent>,
) -> (mpsc::Sender<PacketGroup>, LinkTasks) {
    let (tx, mut rx) = mpsc::channel::<PacketGroup>(1);
    match link {
        Link::Relay(ws) => {
            let (mut sink, mut stream) = ws.split();
            let ev = events.clone();
            let reader = tokio::spawn(async move {
                loop {
                    match relay_recv(&mut stream).await {
                        Ok(p) => {
                            if ev.send(LinkEvent::Packet(id, p)).await.is_err() {
                                return;
                            }
                        }
                        Err(end) => {
                            let _ = ev.send(LinkEvent::Closed(id, end)).await;
                            return;
                        }
                    }
                }
            });
            let writer = tokio::spawn(async move {
                let mut keepalive = tokio::time::interval(RELAY_KEEPALIVE);
                keepalive.tick().await;
                loop {
                    tokio::select! {
                        group = rx.recv() => {
                            let Some(group) = group else { break };
                            let bytes: usize = group.iter().map(|p| p.len()).sum();
                            let fut = async {
                                for p in group {
                                    sink.feed(Message::Binary(p.into())).await?;
                                }
                                sink.flush().await
                            };
                            match tokio::time::timeout(write_timeout(bytes), fut).await {
                                Ok(Ok(())) => {}
                                Ok(Err(e)) => {
                                    let _ = events.send(LinkEvent::Closed(id, LinkEnd::Error(e.to_string()))).await;
                                    return;
                                }
                                Err(_) => {
                                    let _ = events.send(LinkEvent::Closed(id, LinkEnd::Error("write timed out".into()))).await;
                                    return;
                                }
                            }
                        }
                        _ = keepalive.tick() => {
                            let ping = serde_json::to_string(&rc_proto::relay::ClientMsg::Ping).unwrap_or_default();
                            let _ = tokio::time::timeout(Duration::from_secs(5), sink.send(Message::Text(ping.into()))).await;
                        }
                    }
                }
                let _ = tokio::time::timeout(Duration::from_secs(2), sink.close()).await;
            });
            (tx, LinkTasks { reader, writer })
        }
        Link::Direct(stream) => {
            let (r, w) = stream.into_split();
            let ev = events.clone();
            let reader = tokio::spawn(async move {
                let mut r = BufReader::with_capacity(256 * 1024, r);
                loop {
                    match direct_recv(&mut r).await {
                        Ok(p) => {
                            if ev.send(LinkEvent::Packet(id, p)).await.is_err() {
                                return;
                            }
                        }
                        Err(end) => {
                            let _ = ev.send(LinkEvent::Closed(id, end)).await;
                            return;
                        }
                    }
                }
            });
            let writer = tokio::spawn(async move {
                let mut w = BufWriter::with_capacity(256 * 1024, w);
                while let Some(group) = rx.recv().await {
                    let bytes: usize = group.iter().map(|p| p.len()).sum();
                    let fut = async {
                        for p in &group {
                            w.write_all(&(p.len() as u32).to_be_bytes()).await?;
                            w.write_all(p).await?;
                        }
                        w.flush().await
                    };
                    match tokio::time::timeout(write_timeout(bytes), fut).await {
                        Ok(Ok(())) => {}
                        Ok(Err(e)) => {
                            let _ = events
                                .send(LinkEvent::Closed(id, LinkEnd::Error(e.to_string())))
                                .await;
                            return;
                        }
                        Err(_) => {
                            let _ = events
                                .send(LinkEvent::Closed(
                                    id,
                                    LinkEnd::Error("write timed out".into()),
                                ))
                                .await;
                            return;
                        }
                    }
                }
                let _ = tokio::time::timeout(Duration::from_secs(2), w.shutdown()).await;
            });
            (tx, LinkTasks { reader, writer })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn direct_framing_rejects_bad_lengths() {
        let mut data: &[u8] = &[0, 0, 0, 0];
        assert!(matches!(
            direct_recv(&mut data).await,
            Err(LinkEnd::Error(_))
        ));
        let big = ((MAX_PACKET + 1) as u32).to_be_bytes();
        let mut data: &[u8] = &big;
        assert!(matches!(
            direct_recv(&mut data).await,
            Err(LinkEnd::Error(_))
        ));
        let mut data: &[u8] = &[0, 0, 0, 3, 1, 2, 3];
        assert_eq!(direct_recv(&mut data).await.unwrap(), vec![1, 2, 3]);
        let mut data: &[u8] = &[];
        assert_eq!(direct_recv(&mut data).await, Err(LinkEnd::Eof));
        let mut data: &[u8] = &[0, 0, 0, 3, 1];
        assert!(matches!(
            direct_recv(&mut data).await,
            Err(LinkEnd::Error(_))
        ));
    }
}
