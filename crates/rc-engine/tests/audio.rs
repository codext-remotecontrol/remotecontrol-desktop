mod common;

use std::time::{Duration, Instant};

use common::*;
use rc_engine::*;

/// Audio packets (header, payload) received on the video channel during `d`.
async fn audio_for(v: &mut Viewer, d: Duration) -> Vec<(video::VideoHeader, Vec<u8>)> {
    let deadline = Instant::now() + d;
    let mut out = Vec::new();
    while let Ok(Some(buf)) = tokio::time::timeout_at(deadline.into(), v.video.recv()).await {
        let h = video::parse_header(&buf).unwrap();
        if h.audio {
            out.push((h, buf[h.payload_offset..].to_vec()));
        }
    }
    out
}

fn rms(pcm: &[f32]) -> f32 {
    (pcm.iter().map(|s| s * s).sum::<f32>() / pcm.len().max(1) as f32).sqrt()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn audio_only_when_enabled_and_permitted() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, |_, _| {}).await;
    let mut v = connect(&relay, &host.id, |o| o.password = Some("secret!".into()));
    wait_status(&mut v, SessionStatus::Connected).await;
    assert!(
        audio_for(&mut v, Duration::from_millis(500))
            .await
            .is_empty(),
        "no audio unless asked for"
    );

    v.session.command(SessionCommand::Audio { enabled: true });
    let cfg = next_matching(&mut v.events, T, "audio config", |e| match e {
        SessionEvent::AudioConfig {
            sample_rate,
            channels,
            codec,
        } => Some((*sample_rate, *channels, *codec)),
        _ => None,
    })
    .await;
    assert_eq!(cfg, (48_000, 2, AudioCodec::Opus));
    let packets = audio_for(&mut v, Duration::from_secs(1)).await;
    assert!(
        (40..=60).contains(&packets.len()),
        "{} packets per second",
        packets.len()
    );
    let seqs: Vec<u32> = packets.iter().map(|(h, _)| h.seq).collect();
    assert!(seqs.windows(2).all(|w| w[1] == w[0] + 1), "{seqs:?}");
    assert!(packets.windows(2).all(|w| w[1].0.ts_us > w[0].0.ts_us));
    // real Opus: decodes to 20 ms of non-silent stereo
    let mut dec = opus::Decoder::new(48_000, opus::Channels::Stereo).unwrap();
    let mut pcm = vec![0f32; 960 * 2];
    let mut loud = 0;
    for (_, p) in &packets {
        assert_eq!(dec.decode_float(p, &mut pcm, false).unwrap(), 960);
        if rms(&pcm) > 0.05 {
            loud += 1;
        }
    }
    assert!(
        loud > packets.len() / 2,
        "the tone comes through ({loud} of {})",
        packets.len()
    );

    // the host revokes the audio permission: sound stops
    let sid = host.service.sessions()[0].session_id.clone();
    let perms = Permissions {
        audio: false,
        ..Permissions::default()
    };
    host.service.set_permissions(&sid, perms);
    tokio::time::sleep(Duration::from_millis(300)).await;
    while v.video.try_recv().is_ok() {}
    assert!(
        audio_for(&mut v, Duration::from_millis(600))
            .await
            .is_empty()
    );
    // granted again: sound resumes (the viewer still wants it)
    host.service.set_permissions(&sid, Permissions::default());
    assert!(
        !audio_for(&mut v, Duration::from_millis(600))
            .await
            .is_empty()
    );
    // the viewer turns it off
    v.session.command(SessionCommand::Audio { enabled: false });
    tokio::time::sleep(Duration::from_millis(300)).await;
    while v.video.try_recv().is_ok() {}
    assert!(
        audio_for(&mut v, Duration::from_millis(600))
            .await
            .is_empty()
    );
    host.service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_audio_without_permission() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, |c, _| c.default_permissions.audio = false).await;
    let mut v = connect(&relay, &host.id, |o| o.password = Some("secret!".into()));
    wait_status(&mut v, SessionStatus::Connected).await;
    v.session.command(SessionCommand::Audio { enabled: true });
    assert!(audio_for(&mut v, Duration::from_secs(1)).await.is_empty());
    host.service.shutdown().await;
}
