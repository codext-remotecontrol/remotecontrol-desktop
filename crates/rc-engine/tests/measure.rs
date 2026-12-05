//! Measures frame rate and capture-to-viewer latency with synthetic media over the in-test relay and over a
//! direct loopback link. Run with `--nocapture` to see the numbers.

mod common;

use std::time::{Duration, Instant};

use common::*;
use rc_engine::*;

struct Numbers {
    fps: f64,
    captured_fps: f64,
    p50: Duration,
    p95: Duration,
    rtt_ms: f32,
}

async fn measure(direct: bool) -> Numbers {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, |c, _| {
        if direct {
            loopback_direct(c);
        }
    })
    .await;
    let mut v = connect(&relay, &host.id, |o| {
        o.password = Some("secret!".into());
        o.direct = direct;
        o.allow_loopback = true;
    });
    wait_status(&mut v, SessionStatus::Connected).await;
    let want = if direct {
        PathKind::Lan
    } else {
        PathKind::Relay
    };
    // settle: wait for the path and an RTT sample
    let rtt_ms = next_matching(
        &mut v.events,
        Duration::from_secs(15),
        "stats",
        |e| match e {
            SessionEvent::Stats { path, rtt_ms, .. } if *path == want && *rtt_ms > 0.0 => {
                Some(*rtt_ms)
            }
            _ => None,
        },
    )
    .await;
    while v.video.try_recv().is_ok() {}
    let captured_before = *host.handles.frames_captured.lock();
    let start = Instant::now();
    let mut ages = Vec::new();
    while start.elapsed() < Duration::from_secs(3) {
        let f = next_frame(&mut v).await;
        let h = video::parse_header(&f).unwrap();
        ages.push(synthetic_frame_info(&f[h.payload_offset..]).unwrap().age);
    }
    let secs = start.elapsed().as_secs_f64();
    let fps = ages.len() as f64 / secs;
    let captured_fps = (*host.handles.frames_captured.lock() - captured_before) as f64 / secs;
    ages.sort();
    host.service.shutdown().await;
    Numbers {
        fps,
        captured_fps,
        p50: ages[ages.len() / 2],
        p95: ages[ages.len() * 95 / 100],
        rtt_ms,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn frame_rate_and_latency() {
    let relay = measure(false).await;
    let direct = measure(true).await;
    for (name, n) in [("relay", &relay), ("direct", &direct)] {
        eprintln!(
            "{name:6}: {:.1} fps delivered ({:.1} captured), capture->viewer p50 {:.2} ms, p95 {:.2} ms, ping rtt {:.2} ms",
            n.fps,
            n.captured_fps,
            n.p50.as_secs_f64() * 1000.0,
            n.p95.as_secs_f64() * 1000.0,
            n.rtt_ms
        );
        // The synthetic capturer's own speed varies by machine; the pipeline must keep up with it.
        assert!(
            n.fps > 10.0 && n.fps >= n.captured_fps * 0.85,
            "{name}: {:.1} of {:.1} fps",
            n.fps,
            n.captured_fps
        );
        assert!(
            n.p50 < Duration::from_millis(100),
            "{name}: p50 {:?}",
            n.p50
        );
    }
    eprintln!(
        "added by the relay hop: {:.2} ms (p50)",
        (relay.p50.as_secs_f64() - direct.p50.as_secs_f64()) * 1000.0
    );
}
