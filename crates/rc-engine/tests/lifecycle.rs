mod common;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use futures_util::{SinkExt, StreamExt};
use rc_engine::*;
use rc_proto::handshake::{ClientHello, Handshake, HandshakeError, Os as POs, PeerInfo};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn offline_host() {
    let relay = TestRelay::start().await;
    let mut v = connect(&relay, "123456789", |o| o.password = Some("x".into()));
    let (code, _) = wait_closed(&mut v).await;
    assert_eq!(code, CloseCode::Offline);
    assert_eq!(v.session.snapshot().code, Some(CloseCode::Offline));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unreachable_relay_is_a_network_error() {
    init_tracing();
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("ws://{}", l.local_addr().unwrap());
    drop(l);
    let mut o = ViewerOptions::new(&url, "123456789");
    o.password = Some("x".into());
    let s = ViewerSession::connect(o, Platform::synthetic());
    let (tx, mut rx) = mpsc::unbounded_channel();
    s.attach(Arc::new(move |e| drop(tx.send(e))), Arc::new(|_| {}));
    let code = next_matching(&mut rx, T, "closed", |e| match e {
        SessionEvent::Status {
            status: SessionStatus::Closed,
            code,
            ..
        } => *code,
        _ => None,
    })
    .await;
    assert_eq!(code, CloseCode::Network);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn host_regenerates_its_id_when_taken() {
    init_tracing();
    let relay = TestRelay::start().await;
    relay.claim("123456789", rc_proto::IdentityKey::generate().public());
    let dir = tempfile::tempdir().unwrap();
    let identity = Identity::load_or_create(dir.path()).unwrap();
    let key = identity.key();
    // force the taken id into the saved identity
    let identity = {
        std::fs::write(
            dir.path().join("identity.json"),
            serde_json::json!({"id": "123456789", "key": base64_key(&key)}).to_string(),
        )
        .unwrap();
        Identity::load_or_create(dir.path()).unwrap()
    };
    assert_eq!(identity.id(), "123456789");
    let (tx, mut events) = mpsc::unbounded_channel();
    let cfg = HostConfig {
        relay_url: relay.url.clone(),
        direct: DirectConfig {
            enabled: false,
            ..DirectConfig::default()
        },
        ..HostConfig::default()
    };
    let host = HostService::start(
        identity,
        Platform::synthetic(),
        cfg,
        Arc::new(move |e| drop(tx.send(e))),
    );
    let new_id = next_matching(&mut events, T, "id changed", |e| match e {
        HostEvent::IdChanged { id } => Some(id.clone()),
        _ => None,
    })
    .await;
    assert_ne!(new_id, "123456789");
    let h = host.clone();
    let r = relay.clone();
    wait_until(T, move || {
        h.relay_status().status == RelayState::Online && r.host_online(&h.device_id())
    })
    .await;
    assert_eq!(host.device_id(), new_id);
    // the new id was saved with the same key
    let reloaded = Identity::load_or_create(dir.path()).unwrap();
    assert_eq!(reloaded.id(), new_id);
    assert_eq!(reloaded.public_key(), key.public());
    // and it is reachable
    let mut v = connect(&relay, &new_id, |o| {
        o.password = Some(host.one_time_password().unwrap())
    });
    wait_status(&mut v, SessionStatus::Connected).await;
    host.shutdown().await;
}

fn base64_key(k: &rc_proto::IdentityKey) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(k.to_bytes())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn host_key_pinning() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, |_, _| {}).await;
    let known = KnownHosts::in_memory();

    // trust on first use
    let k = known.clone();
    let mut v = connect(&relay, &host.id, move |o| {
        o.password = Some("secret!".into());
        o.known_hosts = k;
    });
    wait_status(&mut v, SessionStatus::Connected).await;
    assert_eq!(
        known.get(&host.id),
        Some(host.service.identity().public_key())
    );
    v.session.disconnect();
    wait_closed(&mut v).await;

    // a different key is refused until the user accepts it
    known.pin(&host.id, [9; 32]);
    let k = known.clone();
    let mut v = connect(&relay, &host.id, move |o| {
        o.password = Some("secret!".into());
        o.known_hosts = k;
    });
    let (code, reason) = wait_closed(&mut v).await;
    assert_eq!(code, CloseCode::HostKeyChanged);
    let fp = host.service.identity().fingerprint();
    assert!(reason.contains(&fp), "{reason}");
    assert_eq!(
        v.session.offered_fingerprint().as_deref(),
        Some(fp.as_str())
    );
    v.session.accept_host_key_change();
    wait_status(&mut v, SessionStatus::Connected).await;
    assert_eq!(
        known.get(&host.id),
        Some(host.service.identity().public_key())
    );
    host.service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn viewer_reconnects_after_network_failure() {
    let relay = TestRelay::start().await;
    let mut host = start_host(&relay, |_, _| {}).await;
    let mut v = connect(&relay, &host.id, |o| o.password = Some("secret!".into()));
    wait_status(&mut v, SessionStatus::Connected).await;
    next_frame(&mut v).await;
    let first = next_matching(&mut host.events, T, "session started", |e| match e {
        HostEvent::SessionStarted(s) => Some(s.session_id.clone()),
        _ => None,
    })
    .await;

    relay.kill_sessions();
    wait_status(&mut v, SessionStatus::Reconnecting).await;
    // the old link is gone: whatever video is queued came from the old session
    while v.video.try_recv().is_ok() {}
    wait_status(&mut v, SessionStatus::Connected).await;
    // The host sees the old session end and the new one start, in either order.
    let (mut ended, mut second) = (None, None);
    let deadline = tokio::time::Instant::now() + T;
    while ended.is_none() || second.is_none() {
        let e = tokio::time::timeout_at(deadline, host.events.recv())
            .await
            .unwrap_or_else(|_| panic!("ended {ended:?}, new session {second:?}"))
            .expect("host events");
        match e {
            HostEvent::SessionEnded { session_id, reason } if session_id == first => {
                ended = Some(reason)
            }
            HostEvent::SessionStarted(s) if s.session_id != first => second = Some(s.session_id),
            _ => {}
        }
    }
    assert_ne!(ended.as_deref(), Some("closed-by-viewer"));
    // video flows again with a key frame first
    let f = next_frame(&mut v).await;
    assert!(video::parse_header(&f).unwrap().key);
    assert_eq!(v.session.snapshot().status, SessionStatus::Connected);

    // the host going away for good ends the session with the host's reason
    host.service.shutdown().await;
    let (code, _) = wait_closed(&mut v).await;
    assert_eq!(code, CloseCode::ClosedByHost);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn approval_session_reconnects_and_asks_again() {
    let relay = TestRelay::start().await;
    let mut host = start_host(&relay, |_, _| {}).await;
    let mut v = connect(&relay, &host.id, |_| {});
    wait_status(&mut v, SessionStatus::AwaitingApproval).await;
    let rid = next_matching(&mut host.events, T, "request", |e| match e {
        HostEvent::IncomingRequest { request_id } => Some(request_id.clone()),
        _ => None,
    })
    .await;
    host.service.respond(&rid, true, None);
    wait_status(&mut v, SessionStatus::Connected).await;
    relay.kill_sessions();
    wait_status(&mut v, SessionStatus::Reconnecting).await;
    // the same window asks again
    let sas = match wait_status(&mut v, SessionStatus::AwaitingApproval).await {
        SessionEvent::Status { sas, .. } => sas.unwrap(),
        _ => unreachable!(),
    };
    let rid = next_matching(&mut host.events, T, "second request", |e| match e {
        HostEvent::IncomingRequest { request_id } => Some(request_id.clone()),
        _ => None,
    })
    .await;
    assert_eq!(host.service.incoming(&rid).unwrap().sas, sas);
    host.service.respond(&rid, true, None);
    wait_status(&mut v, SessionStatus::Connected).await;

    // a one-time password session reconnects by asking too (the password was used up)
    v.session.disconnect();
    wait_closed(&mut v).await;
    let otp = host.service.one_time_password().unwrap();
    let mut v = connect(&relay, &host.id, |o| o.password = Some(otp));
    wait_status(&mut v, SessionStatus::Connected).await;
    relay.kill_sessions();
    wait_status(&mut v, SessionStatus::AwaitingApproval).await;
    let rid = next_matching(&mut host.events, T, "approval after otp", |e| match e {
        HostEvent::IncomingRequest { request_id } => Some(request_id.clone()),
        _ => None,
    })
    .await;
    host.service.respond(&rid, true, None);
    wait_status(&mut v, SessionStatus::Connected).await;
    host.service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn host_reconnects_to_the_relay() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, |_, _| {}).await;
    relay.kick_hosts();
    let h = host.service.clone();
    wait_until(T, move || h.relay_status().status != RelayState::Online).await;
    let h = host.service.clone();
    let r = relay.clone();
    wait_until(Duration::from_secs(15), move || {
        h.relay_status().status == RelayState::Online && r.host_online(&h.device_id())
    })
    .await;
    let mut v = connect(&relay, &host.id, |o| o.password = Some("secret!".into()));
    wait_status(&mut v, SessionStatus::Connected).await;

    // settings change: new relay url reconnects there
    let relay2 = TestRelay::start().await;
    let mut cfg = host.service.config();
    cfg.relay_url = relay2.url.clone();
    host.service.set_config(cfg);
    let h = host.service.clone();
    let r2 = relay2.clone();
    wait_until(T, move || r2.host_online(&h.device_id())).await;
    assert!(host.service.relay_status().custom);
    host.service.shutdown().await;
    assert_eq!(host.service.relay_status().status, RelayState::Offline);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn relay_check_and_presence() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, |_, _| {}).await;
    let c = rc_engine::relay::check(&relay.http_url).await;
    assert!(c.ok, "{c:?}");
    assert_eq!(c.version.as_deref(), Some("2.0.0"));
    assert!(c.latency_ms.is_some());
    let p = rc_engine::relay::presence(&relay.url, &[host.id.clone(), "999999999".into()])
        .await
        .unwrap();
    assert!(p[&host.id].online);
    assert!(p[&host.id].last_seen.is_some());
    assert!(!p["999999999"].online);
    assert!(p["999999999"].last_seen.is_none());
    let bad = rc_engine::relay::check("ws://127.0.0.1:1").await;
    assert!(!bad.ok && bad.error.is_some());
    host.service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn version_mismatch_is_reported() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, |_, _| {}).await;
    let (mut ws, _) = tokio_tungstenite::connect_async(format!(
        "{}/v1/connect?id={}&name=old&os=linux",
        relay.url, host.id
    ))
    .await
    .unwrap();
    loop {
        if let Message::Text(t) = ws.next().await.unwrap().unwrap()
            && t.as_str().contains("paired")
        {
            break;
        }
    }
    let hello = ClientHello {
        proto: 99,
        info: PeerInfo {
            name: "future".into(),
            os: POs::Linux,
            app_version: "9".into(),
            device_id: None,
        },
        commit: [5; 32],
        password: false,
    };
    ws.send(Message::Binary(
        rc_proto::wire::encode_handshake(&Handshake::ClientHello(hello)).into(),
    ))
    .await
    .unwrap();
    let answer = loop {
        if let Message::Binary(b) = ws.next().await.unwrap().unwrap() {
            break b;
        }
    };
    match rc_proto::wire::decode(&answer).unwrap() {
        rc_proto::wire::Packet::Handshake(Handshake::Error(HandshakeError::Version {
            min,
            max,
        })) => {
            assert_eq!(
                (min, max),
                (rc_proto::PROTO_VERSION, rc_proto::PROTO_VERSION)
            )
        }
        _ => panic!("expected a version error"),
    }
    // garbage instead of a hello does not hurt the host
    let (mut ws, _) = tokio_tungstenite::connect_async(format!(
        "{}/v1/connect?id={}&name=x&os=linux",
        relay.url, host.id
    ))
    .await
    .unwrap();
    loop {
        if let Message::Text(t) = ws.next().await.unwrap().unwrap()
            && t.as_str().contains("paired")
        {
            break;
        }
    }
    ws.send(Message::Binary(vec![1, 2, 3, 4].into()))
        .await
        .unwrap();
    ws.send(Message::Binary(vec![2; 64].into())).await.unwrap();
    let mut v = connect(&relay, &host.id, |o| o.password = Some("secret!".into()));
    wait_status(&mut v, SessionStatus::Connected).await;
    host.service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dropping_the_viewer_ends_the_session() {
    let relay = TestRelay::start().await;
    let mut host = start_host(&relay, |_, _| {}).await;
    let mut v = connect(&relay, &host.id, |o| o.password = Some("secret!".into()));
    wait_status(&mut v, SessionStatus::Connected).await;
    next_matching(&mut host.events, T, "started", |e| {
        matches!(e, HostEvent::SessionStarted(_)).then_some(())
    })
    .await;
    drop(v.session);
    let reason = next_matching(&mut host.events, T, "ended", |e| match e {
        HostEvent::SessionEnded { reason, .. } => Some(reason.clone()),
        _ => None,
    })
    .await;
    assert_eq!(reason, "closed-by-viewer");

    // shutting the host down cancels a pending approval prompt
    let mut v = connect(&relay, &host.id, |_| {});
    wait_status(&mut v, SessionStatus::AwaitingApproval).await;
    let rid = next_matching(&mut host.events, T, "request", |e| match e {
        HostEvent::IncomingRequest { request_id } => Some(request_id.clone()),
        _ => None,
    })
    .await;
    host.service.shutdown().await;
    next_matching(&mut host.events, T, "cancelled", |e| match e {
        HostEvent::IncomingCancelled { request_id } if *request_id == rid => Some(()),
        _ => None,
    })
    .await;
    let (code, _) = wait_closed(&mut v).await;
    assert!(
        matches!(
            code,
            CloseCode::PeerLeft | CloseCode::Network | CloseCode::ClosedByHost
        ),
        "{code:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_relay_dropping_a_packet_ends_the_session() {
    let relay = TestRelay::start().await;
    let mut host = start_host(&relay, |_, _| {}).await;
    let mut v = connect(&relay, &host.id, |o| {
        o.password = Some("secret!".into());
        o.reconnect = false;
    });
    wait_status(&mut v, SessionStatus::Connected).await;
    next_frame(&mut v).await;
    relay.drop_next_frames(1);
    v.session.command(SessionCommand::Chat {
        text: "key up".into(),
    });
    v.session.command(SessionCommand::Chat {
        text: "after".into(),
    });
    let reason = next_matching(&mut host.events, T, "session ended", |e| match e {
        HostEvent::SessionEnded { reason, .. } => Some(reason.clone()),
        _ => None,
    })
    .await;
    assert!(
        matches!(reason.as_str(), "network" | "peer-left"),
        "{reason}"
    );
    let (code, _) = wait_closed(&mut v).await;
    assert!(
        matches!(code, CloseCode::Network | CloseCode::PeerLeft),
        "{code:?}"
    );
    host.service.shutdown().await;
}
