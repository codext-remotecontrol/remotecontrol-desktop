//! `rc-cli connect` with clicks, typing, files, clipboard and a screenshot against a synthetic host in this process,
//! so the test sees what arrived on the host.

#[path = "../../rc-engine/tests/common/relay.rs"]
#[allow(dead_code)]
mod relay;

use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rc_engine::*;
use rc_media::MouseButton;
use rc_media::synthetic::InputEvent as Recorded;

const BIN: &str = env!("CARGO_BIN_EXE_rc-cli");

async fn run(args: Vec<String>) -> (i32, String, String) {
    tokio::task::spawn_blocking(move || {
        let out = Command::new(BIN)
            .args(&args)
            .env("RC_LOG", "warn")
            .env("RC_PASSWORD", "pw-123")
            .output()
            .unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    })
    .await
    .unwrap()
}

fn bytes(n: usize, seed: u8) -> Vec<u8> {
    (0..n)
        .map(|i| (i as u32).wrapping_mul(2_654_435_761).to_le_bytes()[3] ^ seed)
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn connect_clicks_types_moves_files_and_syncs_the_clipboard() {
    let relay = relay::TestRelay::start().await;
    let downloads = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let (mut platform, handles) = Platform::synthetic_with(SyntheticOptions::default());
    // Real H.264, so the viewer decodes a picture it can save.
    platform.open_encoder = Arc::new(rc_media::open_encoder);
    let cfg = HostConfig {
        relay_url: relay.url.clone(),
        device_name: "Test Host".into(),
        accept_mode: AcceptMode::PasswordOnly,
        one_time_password: false,
        permanent_password: Some("pw-123".into()),
        downloads_dir: Some(downloads.path().to_path_buf()),
        direct: DirectConfig {
            enabled: false,
            ..DirectConfig::default()
        },
        ..HostConfig::default()
    };
    let viewers = Arc::new(parking_lot::Mutex::new(Vec::new()));
    let seen = viewers.clone();
    let service = HostService::start(
        Identity::ephemeral(),
        platform,
        cfg,
        Arc::new(move |e| {
            if let HostEvent::SessionStarted(s) = e {
                seen.lock().push(s.viewer_name);
            }
        }),
    );
    let started = Instant::now();
    while service.relay_status().status != RelayState::Online {
        assert!(started.elapsed() < Duration::from_secs(10), "host offline");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let up = work.path().join("up.bin");
    let up_bytes = bytes(300_001, 7);
    std::fs::write(&up, &up_bytes).unwrap();
    let down_bytes = bytes(200_003, 9);
    let down = downloads.path().join("down.bin");
    std::fs::write(&down, &down_bytes).unwrap();
    let save = work.path().join("save");
    std::fs::create_dir(&save).unwrap();
    let shot = work.path().join("shot.png");

    let clip = handles.clipboard.clone();
    let responder = std::thread::spawn(move || {
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(60) {
            if clip.text().as_deref() == Some("from viewer ✓") {
                clip.set("from host ✓");
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    });

    let path = |p: &std::path::Path| p.to_string_lossy().into_owned();
    let args: Vec<String> = [
        "connect",
        &service.device_id(),
        "--relay",
        &relay.url,
        "--synthetic",
        "--no-direct",
        "--frames",
        "10",
        "--timeout",
        "60",
        "--wait-online",
        "10",
        "--click",
        "0.25,0.5",
        "--click",
        "0.75,0.25,right",
        "--type",
        "Hi 1-x ü",
        "--send-file",
        &path(&up),
        "--fetch-file",
        &path(&down),
        "--save-dir",
        &path(&save),
        "--clipboard",
        "from viewer ✓",
        "--expect-clipboard",
        "from host ✓",
        "--screenshot",
        &path(&shot),
        "--json",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let (code, out, err) = run(args).await;
    assert_eq!(code, 0, "stdout: {out}\nstderr: {err}");
    assert!(responder.join().unwrap(), "the viewer's clipboard arrived");
    let v: serde_json::Value = serde_json::from_str(out.trim().lines().last().unwrap()).unwrap();
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["connected"], true);
    assert!(v["frames"].as_u64().unwrap() >= 10, "{v}");
    assert_eq!(v["path"], "relay");
    assert_eq!(v["host"]["name"], "Test Host");
    assert_eq!(v["decoded"], serde_json::json!([640, 360]));
    assert_eq!(v["video"], v["decoded"]);
    assert_eq!(v["clicks"], 2);
    assert_eq!(v["typed"], "Hi 1-x ü");
    assert_eq!(v["clipboard_sent"], "from viewer ✓");
    assert_eq!(v["clipboard_received"], "from host ✓");
    assert_eq!(
        *viewers.lock(),
        [rc_engine::identity::display_name(&format!(
            "rc-cli on {}",
            rc_media::device_name()
        ))],
        "the viewer names the real computer, also with --synthetic"
    );

    // files arrived intact on both sides, and the summary's checksums are those of the content
    assert_eq!(
        std::fs::read(downloads.path().join("up.bin")).unwrap(),
        up_bytes
    );
    assert_eq!(std::fs::read(save.join("down.bin")).unwrap(), down_bytes);
    let files = v["files"].as_array().unwrap();
    assert_eq!(files.len(), 2, "{v}");
    for f in files {
        assert_eq!(f["status"], "done", "{f}");
        let local = std::path::Path::new(f["path"].as_str().unwrap());
        assert_eq!(
            f["sha256"].as_str().unwrap(),
            sha256(&std::fs::read(local).unwrap())
        );
    }
    let names: Vec<(&str, &str)> = files
        .iter()
        .map(|f| {
            (
                f["name"].as_str().unwrap(),
                f["direction"].as_str().unwrap(),
            )
        })
        .collect();
    assert!(names.contains(&("up.bin", "upload")) && names.contains(&("down.bin", "download")));

    let (w, h, rgba) = rc_media::clipboard::decode_png(&std::fs::read(&shot).unwrap()).unwrap();
    assert_eq!((w, h), (640, 360));
    assert!(
        rgba.chunks(4).any(|p| p[0] != rgba[0]),
        "a picture, not a blank"
    );

    // what the host's input injector got: moves, both clicks, then the typed keys and the text
    let input = handles.input.events.lock().clone();
    let pos = |e: &Recorded| {
        input
            .iter()
            .position(|x| x == e)
            .unwrap_or_else(|| panic!("{e:?} in {input:?}"))
    };
    let m1 = pos(&Recorded::Move { x: 0.25, y: 0.5 });
    let b1 = pos(&Recorded::Button {
        button: MouseButton::Left,
        down: true,
    });
    let m2 = pos(&Recorded::Move { x: 0.75, y: 0.25 });
    let b2 = pos(&Recorded::Button {
        button: MouseButton::Right,
        down: false,
    });
    assert!(m1 < b1 && b1 < m2 && m2 < b2, "{input:?}");
    let downs: Vec<&str> = input
        .iter()
        .filter_map(|e| match e {
            Recorded::Key { code, down: true } => Some(code.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        downs,
        [
            "ShiftLeft",
            "KeyH",
            "KeyI",
            "Space",
            "Digit1",
            "Minus",
            "KeyX",
            "Space"
        ]
    );
    assert_eq!(
        input
            .iter()
            .filter(|e| matches!(e, Recorded::Text(t) if t == "ü"))
            .count(),
        1
    );
    service.shutdown().await;
}

fn sha256(b: &[u8]) -> String {
    use sha2::Digest;
    hex::encode(sha2::Sha256::digest(b))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn waiting_for_a_host_that_stays_offline() {
    let relay = relay::TestRelay::start().await;
    let args = [
        "connect",
        "123456789",
        "--relay",
        &relay.url,
        "--wait-online",
        "1",
        "--json",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let (code, out, err) = run(args).await;
    assert_eq!(code, 2, "stdout: {out}\nstderr: {err}");
    let v: serde_json::Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(v["ok"], false);
    assert_eq!(v["connected"], false);
    assert!(
        v["error"].as_str().unwrap().contains("did not come online"),
        "{v}"
    );
}
