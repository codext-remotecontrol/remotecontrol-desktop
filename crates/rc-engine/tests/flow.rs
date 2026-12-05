//! Video flow control over shaped links: the window grows with the RTT, and the byte limit keeps a slow uplink
//! from building a queue.

mod common;

use std::time::{Duration, Instant};

use common::relay::LinkShape;
use common::*;
use rc_engine::*;

/// The two tests measure timing: run them one after the other.
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// A small display, so the synthetic capturer itself easily makes 60 fps even in debug builds on slow runners.
fn small_display(s: &mut SyntheticOptions) {
    let mut d = rc_media::synthetic::display();
    d.width = 160;
    d.height = 90;
    s.displays = vec![d];
}

struct Run {
    fps: f64,
    p50: Duration,
    p95: Duration,
    max: Duration,
    window_frames: usize,
    window_bytes: usize,
    captured_fps: f64,
}

async fn run(relay: &TestRelay, host: &Host, warmup: Duration, measure: Duration) -> Run {
    let mut v = connect(relay, &host.id, |o| o.password = Some("secret!".into()));
    wait_status(&mut v, SessionStatus::Connected).await;
    let warm_until = Instant::now() + warmup;
    while Instant::now() < warm_until {
        let _ = tokio::time::timeout(Duration::from_millis(100), v.video.recv()).await;
    }
    let start = Instant::now();
    let captured_before = *host.handles.frames_captured.lock();
    let mut ages = Vec::new();
    while start.elapsed() < measure {
        let f = next_frame(&mut v).await;
        let h = video::parse_header(&f).unwrap();
        ages.push(synthetic_frame_info(&f[h.payload_offset..]).unwrap().age);
    }
    let secs = start.elapsed().as_secs_f64();
    let fps = ages.len() as f64 / secs;
    let captured_fps = (*host.handles.frames_captured.lock() - captured_before) as f64 / secs;
    let sid = host.service.sessions()[0].session_id.clone();
    let stats = host.service.video_stats(&sid).await.unwrap();
    v.session.disconnect();
    wait_closed(&mut v).await;
    ages.sort();
    Run {
        fps,
        p50: ages[ages.len() / 2],
        p95: ages[ages.len() * 95 / 100],
        max: *ages.last().unwrap(),
        window_frames: stats.window_frames,
        window_bytes: stats.window_bytes,
        captured_fps,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn long_rtt_still_reaches_full_frame_rate() {
    let _serial = SERIAL.lock().await;
    // What this machine makes without any delay (some CI runners can't do 60 fps at all).
    let plain = TestRelay::start().await;
    let host = start_host(&plain, |_, s| small_display(s)).await;
    let base = run(
        &plain,
        &host,
        Duration::from_secs(1),
        Duration::from_secs(2),
    )
    .await;
    host.service.shutdown().await;

    let one_way = Duration::from_millis(75);
    let relay = TestRelay::start_shaped(LinkShape {
        one_way,
        rate_bps: None,
    })
    .await;
    let host = start_host(&relay, |_, s| small_display(s)).await;
    let r = run(
        &relay,
        &host,
        Duration::from_secs(2),
        Duration::from_secs(3),
    )
    .await;
    eprintln!(
        "150 ms RTT: {:.1} fps ({:.1} captured, {:.1} without delay), window {} frames / {} bytes, capture->viewer p50 {:?} p95 {:?} max {:?}",
        r.fps, r.captured_fps, base.fps, r.window_frames, r.window_bytes, r.p50, r.p95, r.max
    );
    // A fixed window of 3 would allow 3 / 0.15 s = 20 fps.
    // Below 30 fps without delay the runner itself is the limit and the comparison says nothing.
    if base.fps >= 30.0 {
        let want = (base.fps * 0.85).min(50.0);
        assert!(
            r.fps >= want,
            "{:.1} fps, {:.1} without delay",
            r.fps,
            base.fps
        );
    }
    assert!(r.window_frames >= 10, "window {}", r.window_frames);
    // Frames are tiny: the delay is the link's one-way delay plus little queueing.
    assert!(
        r.p95 < one_way + Duration::from_millis(60),
        "p95 {:?}",
        r.p95
    );
    host.service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn slow_uplink_does_not_build_a_queue() {
    let _serial = SERIAL.lock().await;
    // 4 Mbit/s with 100 ms RTT; the host offers 50 KB frames at 60 fps (24 Mbit/s).
    let one_way = Duration::from_millis(50);
    let relay = TestRelay::start_shaped(LinkShape {
        one_way,
        rate_bps: Some(4_000_000),
    })
    .await;
    let host = start_host(&relay, |_, s| {
        small_display(s);
        s.frame_bytes = 50_000;
    })
    .await;
    let r = run(
        &relay,
        &host,
        Duration::from_secs(2),
        Duration::from_secs(4),
    )
    .await;
    eprintln!(
        "4 Mbit/s uplink: {:.1} fps ({:.1} captured), window {} frames / {} bytes, capture->viewer p50 {:?} p95 {:?} max {:?}",
        r.fps, r.captured_fps, r.window_frames, r.window_bytes, r.p50, r.p95, r.max
    );
    // The link carries 10 frames per second; the stream uses it.
    assert!(r.fps >= 7.0 && r.fps <= 11.0, "{:.1} fps", r.fps);
    // One frame takes 100 ms on the wire. Without the byte limit 12 frames would queue (1.2 s of delay).
    assert!(r.p95 < Duration::from_millis(600), "p95 {:?}", r.p95);
    assert!(r.max < Duration::from_millis(900), "max {:?}", r.max);
    host.service.shutdown().await;
}
