mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::raw::RawViewer;
use common::*;
use rc_engine::*;
use rc_media::synthetic::InputEvent as Rec;
use rc_proto::msg::Msg;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn in_flight_cap_holds_without_acks() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, |_, _| {}).await;
    let (mut raw, auth) = RawViewer::connect(&relay.url, &host.id, "secret!").await;
    assert!(matches!(auth, Msg::AuthOk { .. }));
    // the synthetic screen changes 60 times a second, but without acks only 3 frames may be in flight
    let frames = raw.frames_for(Duration::from_millis(1500)).await;
    assert_eq!(frames.len(), 3, "{frames:?}");
    assert!(frames[0].1, "first frame is a key frame");
    assert_eq!(frames.iter().map(|f| f.0).collect::<Vec<_>>(), [1, 2, 3]);
    // A viewer that stalled for 1.5 s also measured a tiny delivery rate: after a cumulative ack only the two
    // frames that may always fly are sent until prompt acks raise the estimate.
    raw.send(Msg::VideoAck { seq: 3 }).await;
    let more = raw.frames_for(Duration::from_millis(800)).await;
    assert_eq!(
        more.iter().map(|f| f.0).collect::<Vec<_>>(),
        [4, 5],
        "{more:?}"
    );
    let sid = host.service.sessions()[0].session_id.clone();
    let stats = host.service.video_stats(&sid).await.unwrap();
    assert_eq!(stats.max_in_flight, 3);
    assert_eq!(stats.frames, 5);
    assert_eq!(
        stats.window_frames, 3,
        "loopback RTT keeps the minimum window"
    );
    // acking everything keeps frames flowing
    raw.send(Msg::VideoAck { seq: 5 }).await;
    let start = Instant::now();
    let mut n = 0;
    let captured_before = *host.handles.frames_captured.lock();
    while start.elapsed() < Duration::from_secs(1) {
        if let Some(Msg::VideoFrame { seq, .. }) = raw.recv(Duration::from_millis(500)).await {
            raw.send(Msg::VideoAck { seq }).await;
            n += 1;
        }
    }
    // The synthetic capturer's speed depends on the machine; with prompt acks every captured frame is sent.
    let captured = *host.handles.frames_captured.lock() - captured_before;
    assert!(
        n >= 10 && n as f64 >= captured as f64 * 0.8,
        "{n} frames sent of {captured} captured"
    );
    host.service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unchanged_screen_sends_nothing() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, |_, s| s.static_screen = true).await;
    let (mut raw, _) = RawViewer::connect(&relay.url, &host.id, "secret!").await;
    let mut got = Vec::new();
    let deadline = Instant::now() + Duration::from_millis(1500);
    while let Some(m) = raw
        .recv(deadline.saturating_duration_since(Instant::now()))
        .await
    {
        if let Msg::VideoFrame { seq, key, .. } = m {
            raw.send(Msg::VideoAck { seq }).await;
            got.push((seq, key));
        }
    }
    assert_eq!(
        got,
        [(1, true)],
        "a static screen yields one key frame and then nothing"
    );
    let sid = host.service.sessions()[0].session_id.clone();
    let stats = host.service.video_stats(&sid).await.unwrap();
    assert_eq!(stats.frames, 1);
    assert!(stats.unchanged > 10, "{stats:?}");
    // a key frame request on a static screen still produces a fresh key frame
    raw.send(Msg::RequestKeyframe).await;
    let frames = raw.frames_for(Duration::from_millis(1500)).await;
    assert_eq!(frames, [(2, true)]);
    host.service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn video_flows_and_displays_switch() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, |_, s| *s = SyntheticOptions::two_displays()).await;
    let mut v = connect(&relay, &host.id, |o| o.password = Some("secret!".into()));
    wait_status(&mut v, SessionStatus::Connected).await;
    let cfg = next_matching(&mut v.events, T, "video config", |e| match e {
        SessionEvent::VideoConfig(c) => Some(*c),
        _ => None,
    })
    .await;
    assert_eq!((cfg.display, cfg.width, cfg.height), (1, 640, 360));
    // frames arrive continuously, in order, with acks keeping the window open
    let start = Instant::now();
    let mut last = 0;
    let mut n = 0;
    let captured_before = *host.handles.frames_captured.lock();
    while start.elapsed() < Duration::from_secs(1) {
        let f = next_frame(&mut v).await;
        let h = video::parse_header(&f).unwrap();
        assert!(h.seq > last);
        last = h.seq;
        n += 1;
    }
    let captured = *host.handles.frames_captured.lock() - captured_before;
    assert!(
        n >= 10 && n as f64 >= captured as f64 * 0.8,
        "{n} frames delivered of {captured} captured"
    );
    let stats = next_matching(&mut v.events, T, "stats", |e| match e {
        SessionEvent::Stats {
            fps,
            kbps,
            path,
            encoder,
            ..
        } => Some((*fps, *kbps, *path, encoder.clone())),
        _ => None,
    })
    .await;
    assert!(stats.0 > 5.0, "{stats:?}");
    assert!(stats.1 > 0);
    assert_eq!(stats.2, PathKind::Relay);
    assert_eq!(stats.3, "synthetic");

    v.session.command(SessionCommand::SelectDisplay { id: 2 });
    let cfg = next_matching(&mut v.events, T, "video config of display 2", |e| match e {
        SessionEvent::VideoConfig(c) if c.display == 2 => Some(*c),
        _ => None,
    })
    .await;
    assert_eq!((cfg.width, cfg.height), (800, 600));
    // the first frame of the new display is a key frame of the new size
    loop {
        let f = next_frame(&mut v).await;
        let h = video::parse_header(&f).unwrap();
        let info = synthetic_frame_info(&f[h.payload_offset..]).unwrap();
        if info.width == 800 {
            assert!(h.key);
            break;
        }
    }
    assert_eq!(v.session.snapshot().host.unwrap().active_display, 2);

    // quality change reopens the capture with the preset's limits
    v.session.command(SessionCommand::Quality {
        quality: Quality::Speed,
        max_fps: 30,
    });
    let h = host.handles.clone();
    wait_until(T, move || {
        h.capturers_opened
            .lock()
            .iter()
            .any(|o| o.fps == 30 && o.max_width == 0)
    })
    .await;
    host.service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn native_decode_mode_delivers_i420() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, |_, _| {}).await;
    let mut v = connect(&relay, &host.id, |o| {
        o.password = Some("secret!".into());
        o.decode_mode = DecodeMode::Native;
    });
    wait_status(&mut v, SessionStatus::Connected).await;
    let mut seen = 0;
    while seen < 10 {
        let f = next_frame(&mut v).await;
        let h = video::parse_header(&f).unwrap();
        if !h.i420 {
            continue;
        }
        assert_eq!(h.size, Some((640, 360)));
        assert_eq!(f.len() - h.payload_offset, 640 * 360 * 3 / 2);
        seen += 1;
    }
    // back to webcodecs: Annex B with a key frame first
    v.session.command(SessionCommand::DecodeMode {
        mode: DecodeMode::Webcodecs,
    });
    loop {
        let f = next_frame(&mut v).await;
        let h = video::parse_header(&f).unwrap();
        if !h.i420 {
            assert!(h.key);
            assert_eq!(&f[h.payload_offset..h.payload_offset + 4], &[0, 0, 0, 1]);
            break;
        }
    }
    host.service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn input_needs_control_and_permissions_change_live() {
    let relay = TestRelay::start().await;
    let mut host = start_host(&relay, |_, _| {}).await;
    let mut v = connect(&relay, &host.id, |o| o.password = Some("secret!".into()));
    wait_status(&mut v, SessionStatus::Connected).await;
    next_matching(&mut v.events, T, "host details", |e| {
        matches!(e, SessionEvent::Host(_)).then_some(())
    })
    .await;
    v.session.input(vec![
        InputEvent::Move { x: 0.1, y: 0.1 },
        InputEvent::Move { x: 0.25, y: 0.5 },
        InputEvent::Button {
            button: MouseButton::Left,
            down: true,
        },
        InputEvent::Button {
            button: MouseButton::Left,
            down: false,
        },
        InputEvent::Wheel { dx: 0.0, dy: 120.0 },
        InputEvent::Key {
            code: "KeyA".into(),
            down: true,
        },
        InputEvent::Key {
            code: "KeyA".into(),
            down: false,
        },
        InputEvent::Text {
            text: "ö€".into()
        },
        InputEvent::Move {
            x: f32::NAN,
            y: 0.5,
        },
        InputEvent::Move { x: 2.0, y: -1.0 },
    ]);
    let h = host.handles.clone();
    wait_until(T, move || h.input_events().len() >= 8).await;
    let got = host.handles.input_events();
    assert_eq!(
        got[..8],
        [
            Rec::Move { x: 0.25, y: 0.5 },
            Rec::Button {
                button: rc_media::MouseButton::Left,
                down: true
            },
            Rec::Button {
                button: rc_media::MouseButton::Left,
                down: false
            },
            Rec::Wheel { dx: 0.0, dy: 120.0 },
            Rec::Key {
                code: "KeyA".into(),
                down: true
            },
            Rec::Key {
                code: "KeyA".into(),
                down: false
            },
            Rec::Text("ö€".into()),
            Rec::Move { x: 1.0, y: 0.0 },
        ],
        "consecutive moves are coalesced, NaN dropped, coordinates clamped"
    );

    // revoke control: the viewer is told, input stops, pressed keys are released
    let sid = host.service.sessions()[0].session_id.clone();
    let perms = Permissions {
        control: false,
        clipboard: true,
        files: true,
        audio: true,
    };
    assert!(host.service.set_permissions(&sid, perms));
    let p = next_matching(&mut v.events, T, "permissions", |e| match e {
        SessionEvent::Permissions { permissions } => Some(*permissions),
        _ => None,
    })
    .await;
    assert_eq!(p, perms);
    next_matching(&mut host.events, T, "session changed", |e| match e {
        HostEvent::SessionChanged(s) if !s.permissions.control => Some(()),
        _ => None,
    })
    .await;
    let h = host.handles.clone();
    wait_until(T, move || h.input_events().last() == Some(&Rec::ReleaseAll)).await;
    let before = host.handles.input_events().len();
    v.session.input(vec![
        InputEvent::Key {
            code: "KeyB".into(),
            down: true,
        },
        InputEvent::Move { x: 0.5, y: 0.5 },
    ]);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        host.handles.input_events().len(),
        before,
        "no input without the control permission"
    );

    // a viewer that sends input anyway (raw protocol) is ignored too
    let (mut raw, _) = RawViewer::connect(&relay.url, &host.id, "secret!").await;
    let sid2 = host
        .service
        .sessions()
        .iter()
        .find(|s| s.session_id != sid)
        .unwrap()
        .session_id
        .clone();
    host.service.set_permissions(&sid2, perms);
    while !matches!(raw.recv(T).await, Some(Msg::PermissionsChanged(_))) {}
    raw.send(Msg::Key {
        code: "KeyC".into(),
        down: true,
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!host.handles.input_events().contains(&Rec::Key {
        code: "KeyC".into(),
        down: true
    }));

    // control back on
    host.service.set_permissions(&sid, Permissions::default());
    next_matching(&mut v.events, T, "permissions", |e| match e {
        SessionEvent::Permissions { permissions } if permissions.control => Some(()),
        _ => None,
    })
    .await;
    v.session.input(vec![InputEvent::Key {
        code: "KeyD".into(),
        down: true,
    }]);
    let h = host.handles.clone();
    wait_until(T, move || {
        h.input_events().contains(&Rec::Key {
            code: "KeyD".into(),
            down: true,
        })
    })
    .await;
    // ending the session releases everything
    v.session.disconnect();
    wait_closed(&mut v).await;
    let h = host.handles.clone();
    wait_until(T, move || h.input_events().last() == Some(&Rec::ReleaseAll)).await;
    host.service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cursor_position_and_shape() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, |_, _| {}).await;
    let mut v = connect(&relay, &host.id, |o| o.password = Some("secret!".into()));
    wait_status(&mut v, SessionStatus::Connected).await;
    let mut shape = None;
    let mut xs = Vec::new();
    while shape.is_none() || xs.len() < 10 {
        match tokio::time::timeout(T, v.events.recv())
            .await
            .unwrap()
            .unwrap()
        {
            SessionEvent::CursorShape {
                id,
                width,
                height,
                png,
                ..
            } => shape = Some((id, width, height, png)),
            SessionEvent::CursorPos { x, y, visible } => {
                assert!((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y) && visible);
                xs.push(x);
            }
            _ => {}
        }
    }
    let (id, w, h, png) = shape.unwrap();
    assert_eq!((id, w, h), (1, 2, 2));
    assert!(png.starts_with("data:image/png;base64,"));
    xs.dedup();
    assert!(
        xs.len() > 5,
        "only changes are sent and the synthetic cursor moves"
    );
    host.service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unsupported_screen_capture_is_reported_to_both_sides() {
    let relay = TestRelay::start().await;
    let msg = "Wayland sessions are not supported yet, log in with X11";
    let mut host = start_host(&relay, |_, s| s.capture_unsupported = Some(msg)).await;
    let mut v = connect(&relay, &host.id, |o| o.password = Some("secret!".into()));
    let (code, reason) = wait_closed(&mut v).await;
    assert_eq!(code, CloseCode::ClosedByHost);
    assert!(reason.contains(msg), "{reason}");
    let err = next_matching(&mut host.events, T, "session error", |e| match e {
        HostEvent::SessionError { message, .. } => Some(message.clone()),
        _ => None,
    })
    .await;
    assert!(err.contains(msg), "{err}");
    host.service.shutdown().await;
}

/// A hardware encoder that fails mid-stream hands over to software within the encoder (rc-media on Windows): the
/// session goes on, the switch comes with a key frame and the viewer learns the new encoder's name.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn encoder_handover_keeps_the_session() {
    struct HandsOver {
        inner: Box<dyn rc_media::VideoEncoder>,
        frames: u32,
    }
    impl rc_media::VideoEncoder for HandsOver {
        fn encode(
            &mut self,
            frame: &rc_media::FrameRef<'_>,
            force_key: bool,
        ) -> rc_media::Result<Option<rc_media::EncodedFrame>> {
            self.frames += 1;
            self.inner.encode(frame, force_key || self.frames == 20)
        }
        fn set_bitrate(&mut self, bps: u32) {
            self.inner.set_bitrate(bps);
        }
        fn name(&self) -> &'static str {
            if self.frames >= 20 {
                "openh264"
            } else {
                "mediafoundation"
            }
        }
    }

    let relay = TestRelay::start().await;
    let host = start_host_with(
        &relay,
        |_, _| {},
        |p| {
            let open = p.open_encoder.clone();
            p.open_encoder = Arc::new(move |cfg| {
                Ok(Box::new(HandsOver {
                    inner: open(cfg)?,
                    frames: 0,
                }) as Box<dyn rc_media::VideoEncoder>)
            });
        },
    )
    .await;
    let mut v = connect(&relay, &host.id, |o| o.password = Some("secret!".into()));
    wait_status(&mut v, SessionStatus::Connected).await;
    let mut keys = Vec::new();
    for i in 0..40 {
        if video::parse_header(&next_frame(&mut v).await).unwrap().key {
            keys.push(i);
        }
    }
    assert_eq!(keys.first(), Some(&0));
    assert!(keys.contains(&19), "key frame at the handover: {keys:?}");
    next_matching(
        &mut v.events,
        T,
        "stats naming the new encoder",
        |e| match e {
            SessionEvent::Status { status, .. } if *status == SessionStatus::Closed => {
                panic!("the session ended")
            }
            SessionEvent::Stats { encoder, .. } if encoder == "openh264" => Some(()),
            _ => None,
        },
    )
    .await;
    host.service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn frame_rate_follows_the_display_refresh_rate_and_the_viewer() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, |_, s| s.refresh_rate = Some(120)).await;
    let mut v = connect(&relay, &host.id, |o| o.password = Some("secret!".into()));
    wait_status(&mut v, SessionStatus::Connected).await;
    let h = host.handles.clone();
    wait_until(T, move || {
        h.capturers_opened.lock().iter().any(|o| o.fps == 120)
    })
    .await;
    // frames keep coming at the higher rate (the synthetic capture paces itself at o.fps)
    let start = Instant::now();
    let mut frames = 0;
    while start.elapsed() < Duration::from_secs(1) {
        next_frame(&mut v).await;
        frames += 1;
    }
    assert!(frames > 70, "{frames} frames in a second");

    v.session.command(SessionCommand::Quality {
        quality: Quality::Balanced,
        max_fps: 60,
    });
    let h = host.handles.clone();
    wait_until(T, move || {
        h.capturers_opened
            .lock()
            .last()
            .is_some_and(|o| o.fps == 60)
    })
    .await;
    v.session.command(SessionCommand::Quality {
        quality: Quality::Quality,
        max_fps: 0,
    });
    let h = host.handles.clone();
    wait_until(T, move || {
        h.capturers_opened
            .lock()
            .last()
            .is_some_and(|o| o.fps == 30)
    })
    .await;
    host.service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unknown_refresh_rate_streams_at_60() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, |_, _| {}).await;
    let mut v = connect(&relay, &host.id, |o| o.password = Some("secret!".into()));
    wait_status(&mut v, SessionStatus::Connected).await;
    next_frame(&mut v).await;
    let opened = host.handles.capturers_opened.lock().clone();
    assert!(opened.iter().all(|o| o.fps == 60), "{opened:?}");
    host.service.shutdown().await;
}
