//! Relay latency and throughput through a paired session. Not part of the normal test run:
//!
//! ```sh
//! RC_RELAY_URL=wss://rc-relay.codext.de cargo test -p rc-relay --release --test perf -- --ignored --nocapture
//! ```
//!
//! `RC_PERF_SECS` sets the length of the throughput burst (default 30).

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use bytes::Bytes;
use common::*;
use futures_util::{SinkExt, StreamExt};
use rc_proto::IdentityKey;
use tokio::sync::Notify;
use tokio_tungstenite::tungstenite::Message;

const ECHO_FRAME: usize = 64 * 1024;
const BURST_FRAME: usize = 128 * 1024;
/// Unacknowledged frames in flight, like the app's own flow control (8 MiB).
const WINDOW: u64 = 64;
const ACK_EVERY: u64 = 4;

async fn session(relay: &Relay) -> (Client, Client, Client) {
    let id = new_id();
    let key = IdentityKey::generate();
    let (mut host, _) = host_online(relay, &id, &key).await;
    let (viewer, hs) = pair(relay, &id, &key, &mut host).await;
    (host, viewer, hs)
}

fn stats(name: &str, mut ms: Vec<f64>) {
    ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let at = |q: f64| ms[((ms.len() - 1) as f64 * q).round() as usize];
    println!(
        "{name}: n={} min {:.1} ms, median {:.1} ms, p90 {:.1} ms, max {:.1} ms",
        ms.len(),
        ms[0],
        at(0.5),
        at(0.9),
        ms[ms.len() - 1]
    );
}

async fn echo_rtt(relay: &Relay, size: usize, n: usize) -> Vec<f64> {
    let (_host, viewer, hs) = session(relay).await;
    let (mut htx, mut hrx) = hs.split();
    let echo = tokio::spawn(async move {
        while let Some(Ok(m)) = hrx.next().await {
            if let Message::Binary(b) = m
                && htx.send(Message::Binary(b)).await.is_err()
            {
                break;
            }
        }
    });
    let (mut vtx, mut vrx) = viewer.split();
    let frame = Bytes::from(vec![0x5a; size]);
    let mut out = Vec::new();
    for i in 0..n + 5 {
        let t0 = Instant::now();
        vtx.send(Message::Binary(frame.clone())).await.unwrap();
        loop {
            match tokio::time::timeout(WAIT, vrx.next()).await.unwrap() {
                Some(Ok(Message::Binary(b))) => {
                    assert_eq!(b.len(), size);
                    break;
                }
                Some(Ok(_)) => {}
                m => panic!("echo failed: {m:?}"),
            }
        }
        if i >= 5 {
            out.push(t0.elapsed().as_secs_f64() * 1000.0);
        }
    }
    echo.abort();
    out
}

/// Sends `BURST_FRAME` frames from one side to the other for `secs`; returns (MB/s, frames).
async fn burst(relay: &Relay, secs: u64, host_to_viewer: bool) -> (f64, u64) {
    let (_host, viewer, hs) = session(relay).await;
    let (sender, receiver) = if host_to_viewer {
        (hs, viewer)
    } else {
        (viewer, hs)
    };
    let (mut stx, mut srx) = sender.split();
    let (mut rtx, mut rrx) = receiver.split();

    let acked = Arc::new(AtomicU64::new(0));
    let wake = Arc::new(Notify::new());
    let acks = {
        let (acked, wake) = (acked.clone(), wake.clone());
        tokio::spawn(async move {
            while let Some(Ok(m)) = srx.next().await {
                if let Message::Binary(b) = m {
                    acked.store(
                        u64::from_le_bytes(b[..8].try_into().unwrap()),
                        Ordering::Release,
                    );
                    wake.notify_one();
                }
            }
        })
    };

    let sent_total = Arc::new(AtomicU64::new(u64::MAX));
    let recv = {
        let sent_total = sent_total.clone();
        tokio::spawn(async move {
            let mut frames = 0u64;
            let mut bytes = 0u64;
            let mut first = None;
            loop {
                if frames == sent_total.load(Ordering::Acquire) {
                    break;
                }
                match tokio::time::timeout(Duration::from_secs(1), rrx.next()).await {
                    Ok(Some(Ok(Message::Binary(b)))) => {
                        first.get_or_insert_with(Instant::now);
                        frames += 1;
                        bytes += b.len() as u64;
                        if frames.is_multiple_of(ACK_EVERY) {
                            rtx.send(Message::Binary(Bytes::copy_from_slice(
                                &frames.to_le_bytes(),
                            )))
                            .await
                            .unwrap();
                        }
                    }
                    Ok(Some(Ok(_))) | Err(_) => {}
                    m => panic!("burst receiver: {m:?}"),
                }
            }
            (bytes, first.unwrap().elapsed())
        })
    };

    let frame = Bytes::from(vec![0xa5; BURST_FRAME]);
    let t0 = Instant::now();
    let mut sent = 0u64;
    while t0.elapsed() < Duration::from_secs(secs) {
        while sent - acked.load(Ordering::Acquire) >= WINDOW {
            let _ = tokio::time::timeout(Duration::from_millis(100), wake.notified()).await;
        }
        stx.send(Message::Binary(frame.clone())).await.unwrap();
        sent += 1;
    }
    sent_total.store(sent, Ordering::Release);
    let (bytes, elapsed) = recv.await.unwrap();
    acks.abort();
    (bytes as f64 / elapsed.as_secs_f64() / 1e6, sent)
}

#[tokio::test]
#[ignore = "measurement, run explicitly"]
async fn latency_and_throughput() {
    let relay = relay().await;
    let secs = std::env::var("RC_PERF_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(30);
    println!("relay: {}", relay.url);

    stats("rtt 32 B echo", echo_rtt(&relay, 32, 50).await);
    stats("rtt 64 KiB echo", echo_rtt(&relay, ECHO_FRAME, 50).await);

    let (mbps, frames) = burst(&relay, secs, true).await;
    println!(
        "throughput host->viewer, {secs} s of 128 KiB frames: {mbps:.1} MB/s ({frames} frames)"
    );
    let (mbps, frames) = burst(&relay, secs, false).await;
    println!(
        "throughput viewer->host, {secs} s of 128 KiB frames: {mbps:.1} MB/s ({frames} frames)"
    );
}
