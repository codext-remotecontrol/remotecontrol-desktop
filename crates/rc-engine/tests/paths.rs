mod common;

use std::time::{Duration, Instant};

use common::*;
use rc_engine::*;

fn chats_from_host(events: &[HostEvent]) -> Vec<u32> {
    events
        .iter()
        .filter_map(|e| match e {
            HostEvent::Chat {
                from: ChatFrom::Peer,
                text,
                ..
            } => text.parse().ok(),
            _ => None,
        })
        .collect()
}

async fn wait_path(v: &mut Viewer, want: PathKind) {
    next_matching(
        &mut v.events,
        T,
        &format!("stats with path {want:?}"),
        |e| match e {
            SessionEvent::Stats { path, .. } if *path == want => Some(()),
            _ => None,
        },
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn direct_switch_keeps_message_order() {
    let relay = TestRelay::start().await;
    let mut host = start_host(&relay, |c, _| {
        loopback_direct(c);
        c.direct.offer_delay = Duration::from_millis(300);
    })
    .await;
    let mut v = connect(&relay, &host.id, |o| {
        o.password = Some("secret!".into());
        o.direct = true;
        o.allow_loopback = true;
    });
    wait_status(&mut v, SessionStatus::Connected).await;
    let sid = next_matching(&mut host.events, T, "session started", |e| match e {
        HostEvent::SessionStarted(s) => Some(s.session_id.clone()),
        _ => None,
    })
    .await;

    // Numbered chat in both directions for 1.2 s; the path switches 300 ms in.
    const N: u32 = 600;
    let session = v.session.clone();
    let svc = host.service.clone();
    let sid2 = sid.clone();
    let sender = tokio::spawn(async move {
        for i in 0..N {
            session.command(SessionCommand::Chat {
                text: i.to_string(),
            });
            svc.chat(&sid2, &i.to_string());
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    });
    let mut host_events = Vec::new();
    let mut viewer_got = Vec::new();
    let mut frames = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(20);
    while (chats_from_host(&host_events).len() < N as usize || viewer_got.len() < N as usize)
        && Instant::now() < deadline
    {
        tokio::select! {
            Some(e) = host.events.recv() => host_events.push(e),
            Some(e) = v.events.recv() => {
                if let SessionEvent::Chat { from: ChatFrom::Peer, text, .. } = e {
                    viewer_got.push(text.parse::<u32>().unwrap());
                }
            }
            Some(f) = v.video.recv() => frames.push(video::parse_header(&f).unwrap().seq),
            _ = tokio::time::sleep(Duration::from_millis(50)) => {}
        }
    }
    sender.await.unwrap();
    let host_got = chats_from_host(&host_events);
    assert_eq!(
        host_got,
        (0..N).collect::<Vec<_>>(),
        "viewer -> host order across the switch"
    );
    assert_eq!(
        viewer_got,
        (0..N).collect::<Vec<_>>(),
        "host -> viewer order across the switch"
    );

    // the switch happened in the middle of the stream
    let switch_at = host_events
        .iter()
        .position(|e| matches!(e, HostEvent::SessionChanged(s) if s.path == PathKind::Lan))
        .expect("host switched to the direct path");
    let chats_before = chats_from_host(&host_events[..switch_at]).len();
    assert!(
        chats_before > 0 && chats_before < N as usize,
        "switch after {chats_before} chats"
    );
    assert_eq!(host.service.sessions()[0].path, PathKind::Lan);
    // no video frame lost or reordered across the switch
    assert!(frames.len() > 5, "{}", frames.len());
    assert!(frames.windows(2).all(|w| w[1] == w[0] + 1), "{frames:?}");
    wait_path(&mut v, PathKind::Lan).await;
    // the listener lives only as long as a session needs it
    assert!(host.service.direct_listening());
    v.session.disconnect();
    wait_closed(&mut v).await;
    let svc = host.service.clone();
    wait_until(T, move || svc.sessions().is_empty()).await;
    let svc = host.service.clone();
    wait_until(T, move || !svc.direct_listening()).await;
    host.service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn falls_back_to_relay_when_direct_dies() {
    let relay = TestRelay::start().await;
    let mut host = start_host(&relay, |c, _| loopback_direct(c)).await;
    let mut v = connect(&relay, &host.id, |o| {
        o.password = Some("secret!".into());
        o.direct = true;
        o.allow_loopback = true;
    });
    wait_status(&mut v, SessionStatus::Connected).await;
    next_matching(&mut host.events, T, "host on lan", |e| match e {
        HostEvent::SessionChanged(s) if s.path == PathKind::Lan => Some(()),
        _ => None,
    })
    .await;
    wait_path(&mut v, PathKind::Lan).await;
    let sid = host.service.sessions()[0].session_id.clone();

    // a large upload in progress while the direct link dies
    let local = tempfile::tempdir().unwrap();
    let src = random_file(local.path(), "across.bin", 24 * 1024 * 1024 + 99);
    v.session.command(SessionCommand::SendFiles {
        paths: vec![src.to_string_lossy().into()],
        dest_dir: None,
    });
    next_matching(&mut v.events, T, "upload progress", |e| match e {
        SessionEvent::File { transfer } if transfer.transferred > 2 * 1024 * 1024 => Some(()),
        _ => None,
    })
    .await;
    let relay_bytes_before = relay
        .forwarded_bytes
        .load(std::sync::atomic::Ordering::Relaxed);
    v.session.kill_direct();

    next_matching(&mut host.events, T, "host back on relay", |e| match e {
        HostEvent::SessionChanged(s) if s.path == PathKind::Relay => Some(()),
        _ => None,
    })
    .await;
    let t = next_matching(
        &mut v.events,
        std::time::Duration::from_secs(60),
        "upload done",
        |e| match e {
            SessionEvent::File { transfer } if transfer.status.is_final() => Some(transfer.clone()),
            _ => None,
        },
    )
    .await;
    assert_eq!(t.status, TransferStatus::Done, "{t:?}");
    let dest = host.downloads.path().join("across.bin");
    let d = dest.clone();
    wait_until(T, move || d.exists()).await;
    assert_eq!(
        sha256_file(&src),
        sha256_file(&dest),
        "file intact across the fallback"
    );
    assert!(
        relay
            .forwarded_bytes
            .load(std::sync::atomic::Ordering::Relaxed)
            > relay_bytes_before + 1024 * 1024
    );

    // chat and video keep working over the relay, in order
    for i in 0..50 {
        v.session.command(SessionCommand::Chat {
            text: format!("after {i}"),
        });
    }
    let mut got = Vec::new();
    while got.len() < 50 {
        let text = next_matching(&mut host.events, T, "chat after fallback", |e| match e {
            HostEvent::Chat {
                from: ChatFrom::Peer,
                text,
                ..
            } => Some(text.clone()),
            _ => None,
        })
        .await;
        got.push(text);
    }
    assert_eq!(
        got,
        (0..50).map(|i| format!("after {i}")).collect::<Vec<_>>()
    );
    while v.video.try_recv().is_ok() {}
    for _ in 0..10 {
        next_frame(&mut v).await;
    }

    // the viewer dials the direct link again (2 s after the fallback, or later if the transfer kept it busy)
    let h = host.service.clone();
    wait_until(Duration::from_secs(20), move || {
        h.sessions()[0].path == PathKind::Lan
    })
    .await;
    wait_path(&mut v, PathKind::Lan).await;

    // killing it from the host side falls back and re-dials again (5 s, the second step)
    let started = Instant::now();
    assert!(host.service.kill_direct(&sid));
    next_matching(
        &mut host.events,
        T,
        "host back on relay again",
        |e| match e {
            HostEvent::SessionChanged(s) if s.path == PathKind::Relay => Some(()),
            _ => None,
        },
    )
    .await;
    let h = host.service.clone();
    wait_until(Duration::from_secs(20), move || {
        h.sessions()[0].path == PathKind::Lan
    })
    .await;
    assert!(
        started.elapsed() >= Duration::from_secs(2),
        "backoff respected: {:?}",
        started.elapsed()
    );
    v.session.command(SessionCommand::Chat {
        text: "still here".into(),
    });
    next_matching(&mut host.events, T, "last chat", |e| match e {
        HostEvent::Chat { text, .. } if text == "still here" => Some(()),
        _ => None,
    })
    .await;
    host.service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn direct_off_stays_on_relay() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, |c, _| loopback_direct(c)).await;
    let mut v = connect(&relay, &host.id, |o| {
        o.password = Some("secret!".into());
        o.direct = false;
        o.allow_loopback = true;
    });
    wait_status(&mut v, SessionStatus::Connected).await;
    wait_path(&mut v, PathKind::Relay).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(host.service.sessions()[0].path, PathKind::Relay);
    host.service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_lost_when_the_direct_link_dies() {
    use rc_media::synthetic::InputEvent as Rec;
    let relay = TestRelay::start().await;
    let mut host = start_host(&relay, |c, _| loopback_direct(c)).await;
    let mut v = connect(&relay, &host.id, |o| {
        o.password = Some("secret!".into());
        o.direct = true;
        o.allow_loopback = true;
    });
    wait_status(&mut v, SessionStatus::Connected).await;
    let sid = next_matching(&mut host.events, T, "host on lan", |e| match e {
        HostEvent::SessionChanged(s) if s.path == PathKind::Lan => Some(s.session_id.clone()),
        _ => None,
    })
    .await;
    wait_path(&mut v, PathKind::Lan).await;

    const N: u32 = 600;
    let (session, svc) = (v.session.clone(), host.service.clone());
    let sender = tokio::spawn(async move {
        for i in 0..N {
            session.command(SessionCommand::Chat {
                text: format!("v{i}"),
            });
            session.input(vec![InputEvent::Text {
                text: i.to_string(),
            }]);
            svc.chat(&sid, &format!("h{i}"));
            if i == N / 3 {
                session.kill_direct();
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    });
    let mut host_got = Vec::new();
    let mut viewer_got = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(30);
    while (host_got.len() < N as usize || viewer_got.len() < N as usize)
        && Instant::now() < deadline
    {
        tokio::select! {
            Some(e) = host.events.recv() => if let HostEvent::Chat { from: ChatFrom::Peer, text, .. } = e {
                host_got.push(text);
            },
            Some(e) = v.events.recv() => if let SessionEvent::Chat { from: ChatFrom::Peer, text, .. } = e {
                viewer_got.push(text);
            },
            _ = tokio::time::sleep(Duration::from_millis(50)) => {}
        }
    }
    sender.await.unwrap();
    assert_eq!(
        host_got,
        (0..N).map(|i| format!("v{i}")).collect::<Vec<_>>(),
        "viewer -> host chat"
    );
    assert_eq!(
        viewer_got,
        (0..N).map(|i| format!("h{i}")).collect::<Vec<_>>(),
        "host -> viewer chat"
    );
    let h = host.handles.clone();
    wait_until(T, move || {
        h.input_events()
            .iter()
            .filter(|e| matches!(e, Rec::Text(_)))
            .count()
            >= N as usize
    })
    .await;
    let typed: Vec<String> = host
        .handles
        .input_events()
        .into_iter()
        .filter_map(|e| match e {
            Rec::Text(t) => Some(t),
            _ => None,
        })
        .collect();
    assert_eq!(
        typed,
        (0..N).map(|i| i.to_string()).collect::<Vec<_>>(),
        "typed text exactly once, in order"
    );
    host.service.shutdown().await;
}
