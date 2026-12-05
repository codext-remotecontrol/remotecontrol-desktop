mod common;

use std::time::Duration;

use common::*;
use rc_engine::*;

async fn connected(relay: &TestRelay, host: &Host) -> Viewer {
    let mut v = connect(relay, &host.id, |o| o.password = Some("secret!".into()));
    wait_status(&mut v, SessionStatus::Connected).await;
    next_matching(&mut v.events, T, "host details", |e| {
        matches!(e, SessionEvent::Host(_)).then_some(())
    })
    .await;
    v
}

async fn transfer_done(
    rx: &mut tokio::sync::mpsc::UnboundedReceiver<SessionEvent>,
    what: &str,
) -> FileTransfer {
    next_matching(rx, Duration::from_secs(60), what, |e| match e {
        SessionEvent::File { transfer } if transfer.status.is_final() => Some(transfer.clone()),
        _ => None,
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn files_both_directions_with_equal_hashes() {
    let relay = TestRelay::start().await;
    let mut host = start_host(&relay, |_, _| {}).await;
    let mut v = connected(&relay, &host).await;
    let local = tempfile::tempdir().unwrap();

    // upload: viewer -> host Downloads, 9 MiB + odd tail
    let src = random_file(local.path(), "big upload.bin", 9 * 1024 * 1024 + 12_345);
    v.session.command(SessionCommand::SendFiles {
        paths: vec![src.to_string_lossy().into()],
        dest_dir: None,
    });
    let t = transfer_done(&mut v.events, "upload done").await;
    assert_eq!(t.status, TransferStatus::Done, "{t:?}");
    assert_eq!(
        (t.direction, t.transferred, t.size),
        (TransferDirection::Upload, t.size, 9 * 1024 * 1024 + 12_345)
    );
    let host_t = next_matching(&mut host.events, T, "host file done", |e| match e {
        HostEvent::File { transfer, .. } if transfer.status.is_final() => Some(transfer.clone()),
        _ => None,
    })
    .await;
    assert_eq!(host_t.status, TransferStatus::Done);
    let dest = std::path::PathBuf::from(host_t.path.unwrap());
    assert_eq!(dest, host.downloads.path().join("big upload.bin"));
    assert_eq!(sha256_file(&src), sha256_file(&dest));

    // same name again: unique name, temp files gone
    v.session.command(SessionCommand::SendFiles {
        paths: vec![src.to_string_lossy().into()],
        dest_dir: None,
    });
    assert_eq!(
        transfer_done(&mut v.events, "second upload").await.status,
        TransferStatus::Done
    );
    let h = host.downloads.path().to_path_buf();
    wait_until(T, move || h.join("big upload (1).bin").exists()).await;
    let names: Vec<String> = std::fs::read_dir(host.downloads.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(names.iter().all(|n| !n.ends_with(".rcpart")), "{names:?}");

    // upload into a chosen folder, and an empty file
    let empty = random_file(local.path(), "empty.txt", 0);
    let target = host.downloads.path().join("inbox");
    std::fs::create_dir(&target).unwrap();
    v.session.command(SessionCommand::SendFiles {
        paths: vec![empty.to_string_lossy().into()],
        dest_dir: Some(target.to_string_lossy().into()),
    });
    assert_eq!(
        transfer_done(&mut v.events, "empty upload").await.status,
        TransferStatus::Done
    );
    assert_eq!(
        std::fs::metadata(target.join("empty.txt")).unwrap().len(),
        0
    );

    // folders that are not shared: outside home/downloads, hidden ones
    let outside = tempfile::tempdir().unwrap();
    let hidden = host.downloads.path().join(".hidden");
    std::fs::create_dir(&hidden).unwrap();
    for dest in [outside.path().to_path_buf(), hidden.clone()] {
        v.session.command(SessionCommand::SendFiles {
            paths: vec![empty.to_string_lossy().into()],
            dest_dir: Some(dest.to_string_lossy().into()),
        });
        let t = transfer_done(&mut v.events, "refused upload").await;
        assert_eq!(t.status, TransferStatus::Failed, "{dest:?}");
    }
    assert!(std::fs::read_dir(outside.path()).unwrap().next().is_none());
    std::fs::write(outside.path().join("secret.txt"), b"s").unwrap();
    std::fs::write(hidden.join("key"), b"k").unwrap();
    for path in [outside.path().join("secret.txt"), hidden.join("key")] {
        v.session.command(SessionCommand::FetchFile {
            path: path.to_string_lossy().into(),
            save_dir: Some(local.path().to_string_lossy().into()),
        });
        let t = transfer_done(&mut v.events, "refused download").await;
        assert_eq!(t.status, TransferStatus::Failed, "{path:?}");
    }
    #[cfg(unix)]
    {
        // a link inside the shared folder that points outside is resolved first
        let link = host.downloads.path().join("link.txt");
        std::os::unix::fs::symlink(outside.path().join("secret.txt"), &link).unwrap();
        v.session.command(SessionCommand::FetchFile {
            path: link.to_string_lossy().into(),
            save_dir: Some(local.path().to_string_lossy().into()),
        });
        assert_eq!(
            transfer_done(&mut v.events, "link").await.status,
            TransferStatus::Failed
        );
        std::fs::remove_file(link).unwrap();
    }

    // download: host -> viewer
    let remote = random_file(host.downloads.path(), "report.pdf", 5 * 1024 * 1024 + 7);
    let save = tempfile::tempdir().unwrap();
    v.session.command(SessionCommand::FetchFile {
        path: remote.to_string_lossy().into(),
        save_dir: Some(save.path().to_string_lossy().into()),
    });
    let t = transfer_done(&mut v.events, "download done").await;
    assert_eq!(t.status, TransferStatus::Done, "{t:?}");
    assert_eq!(t.direction, TransferDirection::Download);
    let got = std::path::PathBuf::from(t.path.unwrap());
    assert_eq!(got, save.path().join("report.pdf"));
    assert_eq!(sha256_file(&remote), sha256_file(&got));

    // missing file: failed with a reason
    v.session.command(SessionCommand::FetchFile {
        path: host.downloads.path().join("nope").to_string_lossy().into(),
        save_dir: Some(save.path().to_string_lossy().into()),
    });
    let t = transfer_done(&mut v.events, "failed download").await;
    assert_eq!(t.status, TransferStatus::Failed);
    assert!(t.error.is_some());

    // without the files permission nothing moves
    let sid = host.service.sessions()[0].session_id.clone();
    host.service.set_permissions(
        &sid,
        Permissions {
            control: true,
            clipboard: true,
            files: false,
            audio: true,
        },
    );
    next_matching(&mut v.events, T, "permissions", |e| match e {
        SessionEvent::Permissions { permissions } if !permissions.files => Some(()),
        _ => None,
    })
    .await;
    v.session.command(SessionCommand::SendFiles {
        paths: vec![src.to_string_lossy().into()],
        dest_dir: None,
    });
    let t = transfer_done(&mut v.events, "refused upload").await;
    assert_eq!(t.status, TransferStatus::Failed);
    v.session.command(SessionCommand::ListDir {
        req: 9,
        path: String::new(),
    });
    let err = next_matching(&mut v.events, T, "dir listing", |e| match e {
        SessionEvent::DirListing { req: 9, error, .. } => Some(error.clone()),
        _ => None,
    })
    .await;
    assert_eq!(err.as_deref(), Some("permission denied"));
    host.service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancel_a_transfer() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, |_, _| {}).await;
    let mut v = connected(&relay, &host).await;
    let local = tempfile::tempdir().unwrap();
    let src = random_file(local.path(), "huge.bin", 64 * 1024 * 1024);
    v.session.command(SessionCommand::SendFiles {
        paths: vec![src.to_string_lossy().into()],
        dest_dir: None,
    });
    let id = next_matching(&mut v.events, T, "active upload", |e| match e {
        SessionEvent::File { transfer } if transfer.status == TransferStatus::Active => {
            Some(transfer.id)
        }
        _ => None,
    })
    .await;
    v.session.command(SessionCommand::CancelFile { id });
    let t = transfer_done(&mut v.events, "cancelled upload").await;
    assert_eq!(t.status, TransferStatus::Cancelled);
    let dir = host.downloads.path().to_path_buf();
    wait_until(T, move || std::fs::read_dir(&dir).unwrap().next().is_none()).await;
    host.service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dir_listing() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, |_, _| {}).await;
    let mut v = connected(&relay, &host).await;
    let d = host.downloads.path();
    std::fs::create_dir(d.join("sub")).unwrap();
    std::fs::write(d.join("b.txt"), b"hello").unwrap();
    std::fs::write(d.join("A.txt"), b"x").unwrap();
    std::fs::write(d.join(".hidden"), b"x").unwrap();
    v.session.command(SessionCommand::ListDir {
        req: 1,
        path: d.to_string_lossy().into(),
    });
    let (path, entries, error) = next_matching(&mut v.events, T, "dir listing", |e| match e {
        SessionEvent::DirListing {
            req: 1,
            path,
            entries,
            error,
        } => Some((path.clone(), entries.clone(), error.clone())),
        _ => None,
    })
    .await;
    assert!(error.is_none(), "{error:?}");
    assert_eq!(
        std::fs::canonicalize(&path).unwrap(),
        std::fs::canonicalize(d).unwrap()
    );
    let names: Vec<_> = entries
        .iter()
        .map(|e| (e.name.as_str(), e.is_dir, e.size))
        .collect();
    assert_eq!(
        names,
        [("sub", true, 0), ("A.txt", false, 1), ("b.txt", false, 5)]
    );
    // '' = home folder
    v.session.command(SessionCommand::ListDir {
        req: 2,
        path: String::new(),
    });
    let error = next_matching(&mut v.events, T, "home listing", |e| match e {
        SessionEvent::DirListing { req: 2, error, .. } => Some(error.clone()),
        _ => None,
    })
    .await;
    assert!(error.is_none());
    v.session.command(SessionCommand::ListDir {
        req: 3,
        path: d.join("missing").to_string_lossy().into(),
    });
    let error = next_matching(&mut v.events, T, "missing listing", |e| match e {
        SessionEvent::DirListing { req: 3, error, .. } => Some(error.clone()),
        _ => None,
    })
    .await;
    assert!(error.is_some());
    // outside the shared folders
    let root = if cfg!(windows) { "C:\\Windows" } else { "/etc" };
    v.session.command(SessionCommand::ListDir {
        req: 4,
        path: root.into(),
    });
    let error = next_matching(&mut v.events, T, "system folder listing", |e| match e {
        SessionEvent::DirListing {
            req: 4,
            error,
            entries,
            ..
        } => {
            assert!(entries.is_empty());
            Some(error.clone())
        }
        _ => None,
    })
    .await;
    assert!(
        error.is_some_and(|e| e.contains("not shared")),
        "listing {root} must be refused"
    );
    host.service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn at_most_four_transfers_at_once() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, |_, _| {}).await;
    let mut v = connected(&relay, &host).await;
    let local = tempfile::tempdir().unwrap();
    let paths: Vec<String> = (0..7)
        .map(|i| {
            random_file(local.path(), &format!("f{i}.bin"), 3 * 1024 * 1024)
                .to_string_lossy()
                .into()
        })
        .collect();
    v.session.command(SessionCommand::SendFiles {
        paths: paths.clone(),
        dest_dir: None,
    });
    let mut active = std::collections::HashSet::new();
    let mut max_active = 0;
    let mut done = 0;
    while done < paths.len() {
        let t = next_matching(
            &mut v.events,
            std::time::Duration::from_secs(60),
            "transfer",
            |e| match e {
                SessionEvent::File { transfer } => Some(transfer.clone()),
                _ => None,
            },
        )
        .await;
        match t.status {
            TransferStatus::Active => {
                active.insert(t.id);
            }
            s if s.is_final() => {
                assert_eq!(s, TransferStatus::Done, "{t:?}");
                active.remove(&t.id);
                done += 1;
            }
            _ => {}
        }
        max_active = max_active.max(active.len());
    }
    assert!(max_active <= 4, "{max_active} transfers ran at once");
    for p in &paths {
        let name = std::path::Path::new(p).file_name().unwrap();
        assert_eq!(
            sha256_file(std::path::Path::new(p)),
            sha256_file(&host.downloads.path().join(name))
        );
    }
    host.service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn clipboard_sync_both_ways_without_echo() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, |_, _| {}).await;
    host.handles.clipboard.set("host had this before");
    let mut v = connected(&relay, &host).await;
    // existing content is not pushed on connect
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert_eq!(v.handles.clipboard.text(), None);

    v.handles.clipboard.set("from the viewer");
    let h = host.handles.clone();
    wait_until(T, move || {
        h.clipboard.text().as_deref() == Some("from the viewer")
    })
    .await;
    next_matching(&mut v.events, T, "clipboard sent", |e| match e {
        SessionEvent::Clipboard {
            direction: ClipboardDirection::Sent,
            kind: ClipboardKind::Text,
        } => Some(()),
        _ => None,
    })
    .await;

    host.handles.clipboard.set("from the host ✓");
    let vh = v.handles.clone();
    wait_until(T, move || {
        vh.clipboard.text().as_deref() == Some("from the host ✓")
    })
    .await;
    next_matching(&mut v.events, T, "clipboard received", |e| match e {
        SessionEvent::Clipboard {
            direction: ClipboardDirection::Received,
            ..
        } => Some(()),
        _ => None,
    })
    .await;
    // no echo: nothing is sent back for text that came from the peer
    tokio::time::sleep(Duration::from_millis(1500)).await;
    while let Ok(e) = v.events.try_recv() {
        assert!(
            !matches!(
                e,
                SessionEvent::Clipboard {
                    direction: ClipboardDirection::Sent,
                    ..
                }
            ),
            "echo: {e:?}"
        );
    }
    assert_eq!(
        host.handles.clipboard.text().as_deref(),
        Some("from the host ✓")
    );

    // images (PNG) travel too
    let png = vec![0x89, b'P', b'N', b'G', 1, 2, 3, 4];
    v.handles.clipboard.set_image(&png);
    let h = host.handles.clone();
    let p2 = png.clone();
    wait_until(T, move || h.clipboard.image() == Some(p2.clone())).await;
    next_matching(&mut v.events, T, "image sent", |e| match e {
        SessionEvent::Clipboard {
            direction: ClipboardDirection::Sent,
            kind: ClipboardKind::Image,
        } => Some(()),
        _ => None,
    })
    .await;
    host.handles.clipboard.set("text again");
    let vh = v.handles.clone();
    wait_until(T, move || {
        vh.clipboard.text().as_deref() == Some("text again")
    })
    .await;

    // turned off by the viewer
    v.session
        .command(SessionCommand::ClipboardSync { enabled: false });
    tokio::time::sleep(Duration::from_millis(100)).await;
    v.handles.clipboard.set("private");
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(host.handles.clipboard.text().as_deref(), Some("text again"));
    v.session
        .command(SessionCommand::ClipboardSync { enabled: true });

    // turned off by the host's permission
    let sid = host.service.sessions()[0].session_id.clone();
    host.service.set_permissions(
        &sid,
        Permissions {
            control: true,
            clipboard: false,
            files: true,
            audio: true,
        },
    );
    next_matching(&mut v.events, T, "permissions", |e| match e {
        SessionEvent::Permissions { permissions } if !permissions.clipboard => Some(()),
        _ => None,
    })
    .await;
    host.handles.clipboard.set("host secret");
    v.handles.clipboard.set("viewer secret");
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(v.handles.clipboard.text().as_deref(), Some("viewer secret"));
    assert_eq!(
        host.handles.clipboard.text().as_deref(),
        Some("host secret")
    );
    host.service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn chat_both_ways() {
    let relay = TestRelay::start().await;
    let mut host = start_host(&relay, |_, _| {}).await;
    let mut v = connected(&relay, &host).await;
    v.session.command(SessionCommand::Chat {
        text: "hi host".into(),
    });
    next_matching(&mut v.events, T, "own chat", |e| match e {
        SessionEvent::Chat {
            from: ChatFrom::Me,
            text,
            ..
        } => {
            let _: () = assert_eq!(text, "hi host");
            Some(())
        }
        _ => None,
    })
    .await;
    let sid = next_matching(&mut host.events, T, "host chat", |e| match e {
        HostEvent::Chat {
            session_id,
            from: ChatFrom::Peer,
            text,
            ts,
        } => {
            assert_eq!(text, "hi host");
            assert!(*ts > 0);
            Some(session_id.clone())
        }
        _ => None,
    })
    .await;
    assert!(host.service.chat(&sid, "hello viewer"));
    next_matching(&mut host.events, T, "host own chat", |e| match e {
        HostEvent::Chat {
            from: ChatFrom::Me,
            text,
            ..
        } => {
            let _: () = assert_eq!(text, "hello viewer");
            Some(())
        }
        _ => None,
    })
    .await;
    next_matching(&mut v.events, T, "viewer chat", |e| match e {
        SessionEvent::Chat {
            from: ChatFrom::Peer,
            text,
            ..
        } => {
            let _: () = assert_eq!(text, "hello viewer");
            Some(())
        }
        _ => None,
    })
    .await;
    assert!(!host.service.chat("unknown", "x"));
    host.service.shutdown().await;
}
