mod common;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use rc_engine::*;
use rc_media::openh264_codec::{OpenH264Decoder, OpenH264Encoder};
use rc_media::{EncoderConfig, VideoDecoder, VideoEncoder};

/// The host encodes with OpenH264, so the viewer receives real H.264.
fn real_h264(p: &mut Platform) {
    p.open_encoder = Arc::new(|cfg: &EncoderConfig| {
        let cfg = EncoderConfig {
            hardware: false,
            ..cfg.clone()
        };
        Ok(Box::new(OpenH264Encoder::new(&cfg)?) as Box<dyn VideoEncoder>)
    });
}

fn with_password(o: &mut ViewerOptions) {
    o.password = Some("secret!".into());
}

fn record(v: &Viewer, dir: &std::path::Path) {
    v.session.command(SessionCommand::Record {
        enabled: true,
        dir: Some(dir.to_string_lossy().into_owned()),
    });
}

async fn video_config(v: &mut Viewer, display: u32) -> VideoConfig {
    next_matching(&mut v.events, T, "video config", |e| match e {
        SessionEvent::VideoConfig(c) if c.display == display => Some(*c),
        _ => None,
    })
    .await
}

/// Waits for a recording event with a file other than `not`.
async fn recording_file(v: &mut Viewer, not: Option<&str>) -> String {
    next_matching(&mut v.events, T, "recording file", |e| match e {
        SessionEvent::Recording {
            active: true,
            path: Some(p),
            ..
        } if Some(p.as_str()) != not => Some(p.clone()),
        _ => None,
    })
    .await
}

struct Stopped {
    path: Option<String>,
    duration_ms: u64,
    bytes: u64,
    error: Option<String>,
}

async fn recording_stopped(v: &mut Viewer) -> Stopped {
    next_matching(&mut v.events, T, "recording stopped", |e| match e {
        SessionEvent::Recording {
            active: false,
            path,
            duration_ms,
            bytes,
            error,
            ..
        } => Some(Stopped {
            path: path.clone(),
            duration_ms: *duration_ms,
            bytes: *bytes,
            error: error.clone(),
        }),
        _ => None,
    })
    .await
}

/// Parses the file and decodes every frame; returns the structure.
fn check_file(path: &str, width: u32, height: u32) -> mp4::Mp4Info {
    let file = std::fs::read(path).unwrap();
    let info = mp4::probe(&file).unwrap_or_else(|e| panic!("{path}: {e}"));
    assert_eq!((info.width, info.height), (width, height), "{path}");
    assert_eq!(
        info.sync.first(),
        Some(&1),
        "{path} starts with a key frame"
    );
    let mut dec = OpenH264Decoder::new().unwrap();
    let mut pictures = 0;
    for i in 0..info.sizes.len() {
        if let Some(p) = dec.decode(&info.annex_b(&file, i).unwrap()).unwrap() {
            assert_eq!((p.width, p.height), (width, height));
            pictures += 1;
        }
    }
    assert_eq!(pictures, info.sizes.len(), "{path}: every frame decodes");
    info
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn records_the_session_to_mp4() {
    let relay = TestRelay::start().await;
    let host = start_host_with(&relay, |_, _| {}, real_h264).await;
    let mut v = connect(&relay, &host.id, with_password);
    wait_status(&mut v, SessionStatus::Connected).await;
    let config = video_config(&mut v, 1).await;
    next_frame(&mut v).await;

    let dir = tempfile::tempdir().unwrap();
    record(&v, dir.path());
    let path = recording_file(&mut v, None).await;
    assert!(path.starts_with(&*dir.path().to_string_lossy()));
    let name = std::path::Path::new(&path)
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert!(
        name.starts_with("RemoteControl - Test Host - ") && name.ends_with(".mp4"),
        "{name}"
    );
    tokio::time::sleep(Duration::from_secs(1)).await;
    v.session.command(SessionCommand::Record {
        enabled: false,
        dir: None,
    });
    let stopped = recording_stopped(&mut v).await;
    assert_eq!(stopped.error, None);
    assert_eq!(stopped.path.as_deref(), Some(path.as_str()));
    assert_eq!(stopped.bytes, std::fs::metadata(&path).unwrap().len());

    let info = check_file(&path, config.width, config.height);
    assert!(info.sizes.len() >= 10, "{} frames", info.sizes.len());
    let ms = info.duration * 1000 / info.timescale as u64;
    assert!((800..3000).contains(&ms), "{ms} ms");
    assert!(
        stopped.duration_ms.abs_diff(ms) <= 1,
        "{} vs {ms}",
        stopped.duration_ms
    );

    // The session goes on; a second recording gets its own file.
    record(&v, dir.path());
    let second = recording_file(&mut v, Some(&path)).await;
    v.session.command(SessionCommand::Record {
        enabled: false,
        dir: None,
    });
    assert_eq!(recording_stopped(&mut v).await.path, Some(second.clone()));
    check_file(&second, config.width, config.height);

    v.session.disconnect();
    v.session.wait_ended().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_display_switch_continues_in_a_new_file_and_disconnect_completes_it() {
    let relay = TestRelay::start().await;
    let host = start_host_with(
        &relay,
        |_, s| *s = SyntheticOptions::two_displays(),
        real_h264,
    )
    .await;
    let mut v = connect(&relay, &host.id, with_password);
    wait_status(&mut v, SessionStatus::Connected).await;
    let first = video_config(&mut v, 1).await;
    next_frame(&mut v).await;

    let dir = tempfile::tempdir().unwrap();
    record(&v, dir.path());
    let path1 = recording_file(&mut v, None).await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    v.session.command(SessionCommand::SelectDisplay { id: 2 });
    let second = video_config(&mut v, 2).await;
    assert_ne!((first.width, first.height), (second.width, second.height));
    let path2 = recording_file(&mut v, Some(&path1)).await;
    assert_eq!(path2, format!("{} (2).mp4", path1.trim_end_matches(".mp4")));
    tokio::time::sleep(Duration::from_millis(500)).await;

    // Ending the session completes the file; `wait_ended` returns once it is written.
    v.session.disconnect();
    v.session.wait_ended().await;
    let stopped = recording_stopped(&mut v).await;
    assert_eq!(stopped.error, None);
    assert_eq!(stopped.path.as_deref(), Some(path2.as_str()));

    let a = check_file(&path1, first.width, first.height);
    let b = check_file(&path2, second.width, second.height);
    assert!(a.sizes.len() >= 3 && b.sizes.len() >= 3);
    // The last frame lasts until the disconnect, not until the connection is torn down.
    let b_ms = b.duration * 1000 / b.timescale as u64;
    assert!((400..1500).contains(&b_ms), "{b_ms} ms");
    let total = (a.duration + b.duration) * 1000 / a.timescale as u64;
    assert!(
        stopped.duration_ms.abs_diff(total) <= 2,
        "{} vs {total}",
        stopped.duration_ms
    );
}
