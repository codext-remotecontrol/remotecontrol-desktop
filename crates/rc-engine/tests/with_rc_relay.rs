//! The main scenarios again, against the real relay server (`crates/rc-relay`) running in-process.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use rc_engine::*;
use tokio::sync::mpsc;

async fn relay() -> rc_relay::RelayHandle {
    init_tracing();
    rc_relay::start(rc_relay::Config::ephemeral())
        .await
        .unwrap()
}

fn http_url(r: &rc_relay::RelayHandle) -> String {
    format!("http://{}", r.local_addr())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn passwords_approval_video_files_chat() {
    let relay = relay().await;
    let mut host = start_host(&relay, |_, _| {}).await;

    // wrong password, then the one-time password
    let mut v = connect(&relay, &host.id, |o| o.password = Some("nope".into()));
    assert_eq!(wait_closed(&mut v).await.0, CloseCode::WrongPassword);
    let otp = host.service.one_time_password().unwrap();
    let mut v = connect(&relay, &host.id, |o| o.password = Some(otp));
    wait_status(&mut v, SessionStatus::Connected).await;
    let f = next_frame(&mut v).await;
    assert!(video::parse_header(&f).unwrap().key);
    for _ in 0..30 {
        next_frame(&mut v).await;
    }
    v.session.disconnect();
    wait_closed(&mut v).await;

    // approval with matching codes
    let mut v = connect(&relay, &host.id, |_| {});
    let sas = match wait_status(&mut v, SessionStatus::AwaitingApproval).await {
        SessionEvent::Status { sas, .. } => sas.unwrap(),
        _ => unreachable!(),
    };
    let rid = next_matching(&mut host.events, T, "request", |e| match e {
        HostEvent::IncomingRequest { request_id } => Some(request_id.clone()),
        _ => None,
    })
    .await;
    assert_eq!(host.service.incoming(&rid).unwrap().sas, sas);
    host.service.respond(&rid, true, None);
    wait_status(&mut v, SessionStatus::Connected).await;
    v.session.disconnect();
    wait_closed(&mut v).await;

    // permanent password: files both ways and chat
    let mut v = connect(&relay, &host.id, |o| o.password = Some("secret!".into()));
    wait_status(&mut v, SessionStatus::Connected).await;
    let local = tempfile::tempdir().unwrap();
    let src = random_file(local.path(), "up.bin", 6 * 1024 * 1024 + 3);
    v.session.command(SessionCommand::SendFiles {
        paths: vec![src.to_string_lossy().into()],
        dest_dir: None,
    });
    let t = next_matching(
        &mut v.events,
        Duration::from_secs(60),
        "upload",
        |e| match e {
            SessionEvent::File { transfer } if transfer.status.is_final() => Some(transfer.clone()),
            _ => None,
        },
    )
    .await;
    assert_eq!(t.status, TransferStatus::Done);
    let dest = host.downloads.path().join("up.bin");
    let d = dest.clone();
    wait_until(T, move || d.exists()).await;
    assert_eq!(sha256_file(&src), sha256_file(&dest));
    let remote = random_file(host.downloads.path(), "down.bin", 3 * 1024 * 1024 + 1);
    v.session.command(SessionCommand::FetchFile {
        path: remote.to_string_lossy().into(),
        save_dir: Some(local.path().to_string_lossy().into()),
    });
    let t = next_matching(
        &mut v.events,
        Duration::from_secs(60),
        "download",
        |e| match e {
            SessionEvent::File { transfer } if transfer.status.is_final() => Some(transfer.clone()),
            _ => None,
        },
    )
    .await;
    assert_eq!(t.status, TransferStatus::Done);
    assert_eq!(
        sha256_file(&remote),
        sha256_file(std::path::Path::new(&t.path.unwrap()))
    );
    v.session.command(SessionCommand::Chat {
        text: "over rc-relay".into(),
    });
    next_matching(&mut host.events, T, "chat", |e| match e {
        HostEvent::Chat { text, .. } if text == "over rc-relay" => Some(()),
        _ => None,
    })
    .await;
    host.service.shutdown().await;
    assert_eq!(wait_closed(&mut v).await.0, CloseCode::ClosedByHost);
    relay.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn direct_switch_and_fallback() {
    let relay = relay().await;
    let mut host = start_host(&relay, |c, _| {
        loopback_direct(c);
        c.direct.offer_delay = Duration::from_millis(200);
    })
    .await;
    let mut v = connect(&relay, &host.id, |o| {
        o.password = Some("secret!".into());
        o.direct = true;
        o.allow_loopback = true;
    });
    wait_status(&mut v, SessionStatus::Connected).await;
    const N: u32 = 300;
    let s = v.session.clone();
    let sender = tokio::spawn(async move {
        for i in 0..N {
            s.command(SessionCommand::Chat {
                text: i.to_string(),
            });
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    });
    let mut got = Vec::new();
    let mut switched_after = None;
    while got.len() < N as usize {
        match tokio::time::timeout(T, host.events.recv())
            .await
            .unwrap()
            .unwrap()
        {
            HostEvent::Chat { text, .. } => got.push(text.parse::<u32>().unwrap()),
            HostEvent::SessionChanged(s) if s.path == PathKind::Lan => {
                switched_after = Some(got.len())
            }
            _ => {}
        }
    }
    sender.await.unwrap();
    assert_eq!(got, (0..N).collect::<Vec<_>>());
    let at = switched_after.expect("switched to the direct path");
    assert!(at > 0 && at < N as usize, "switch after {at} messages");

    v.session.kill_direct();
    next_matching(&mut host.events, T, "back on relay", |e| match e {
        HostEvent::SessionChanged(s) if s.path == PathKind::Relay => Some(()),
        _ => None,
    })
    .await;
    while v.video.try_recv().is_ok() {}
    for _ in 0..10 {
        next_frame(&mut v).await;
    }
    host.service.shutdown().await;
    relay.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ids_presence_offline_and_check() {
    let relay = relay().await;
    // a host whose id belongs to another key gets a new id
    let first = start_host(&relay, |_, _| {}).await;
    let taken = first.id.clone();
    let (tx, mut events) = mpsc::unbounded_channel();
    let identity = Identity::from_parts(taken.clone(), rc_proto::IdentityKey::generate());
    let cfg = HostConfig {
        relay_url: relay.url(),
        direct: DirectConfig {
            enabled: false,
            ..DirectConfig::default()
        },
        ..HostConfig::default()
    };
    let second = HostService::start(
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
    assert_ne!(new_id, taken);
    let s = second.clone();
    wait_until(T, move || s.relay_status().status == RelayState::Online).await;

    let check = rc_engine::relay::check(&http_url(&relay)).await;
    assert!(check.ok, "{check:?}");
    let p = rc_engine::relay::presence(
        &relay.url(),
        &[taken.clone(), new_id.clone(), "999999999".into()],
    )
    .await
    .unwrap();
    assert!(p[&taken].online && p[&new_id].online && !p["999999999"].online);

    let mut v = connect(&relay, "999999999", |o| o.password = Some("x".into()));
    assert_eq!(wait_closed(&mut v).await.0, CloseCode::Offline);
    first.service.shutdown().await;
    second.shutdown().await;
    relay.shutdown().await;
}
