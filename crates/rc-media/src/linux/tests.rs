//! Tests against a real X server (CI: Xvfb at 1920x1080). Skipped when DISPLAY is not set.

use std::sync::atomic::Ordering;
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::randr::{ConnectionExt as _, MonitorInfo};
use x11rb::protocol::xproto::*;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use super::capture::X11Capturer;
use super::input::{SESSIONS, XTestInjector};
use super::{Session, keymap, scale, session_from_env};
use crate::*;

static LOCK: Mutex<()> = Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn x() -> Option<(RustConnection, usize)> {
    if std::env::var_os("DISPLAY").is_none() {
        println!("SKIP: no DISPLAY");
        return None;
    }
    Some(super::connect().expect("X11 connection"))
}

fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) << 16 | (g as u32) << 8 | b as u32
}

struct Win<'a> {
    conn: &'a RustConnection,
    id: Window,
}

impl<'a> Win<'a> {
    fn new(
        conn: &'a RustConnection,
        screen: usize,
        rect: (i16, i16, u16, u16),
        color: u32,
    ) -> Self {
        let root = conn.setup().roots[screen].root;
        let id = conn.generate_id().unwrap();
        let mask = EventMask::KEY_PRESS
            | EventMask::KEY_RELEASE
            | EventMask::BUTTON_PRESS
            | EventMask::BUTTON_RELEASE;
        conn.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            id,
            root,
            rect.0,
            rect.1,
            rect.2,
            rect.3,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &CreateWindowAux::new()
                .background_pixel(color)
                .override_redirect(1)
                .event_mask(mask),
        )
        .unwrap();
        conn.map_window(id).unwrap();
        conn.sync().unwrap();
        std::thread::sleep(Duration::from_millis(50));
        Self { conn, id }
    }

    fn fill(&self, color: u32) {
        self.conn
            .change_window_attributes(
                self.id,
                &ChangeWindowAttributesAux::new().background_pixel(color),
            )
            .unwrap();
        self.conn.clear_area(false, self.id, 0, 0, 0, 0).unwrap();
        self.conn.sync().unwrap();
    }

    fn events(&self, wait: Duration) -> Vec<Event> {
        std::thread::sleep(wait);
        let mut out = Vec::new();
        while let Some(e) = self.conn.poll_for_event().unwrap() {
            out.push(e);
        }
        out
    }
}

impl Drop for Win<'_> {
    fn drop(&mut self) {
        let _ = self.conn.destroy_window(self.id);
        let _ = self.conn.sync();
    }
}

fn primary() -> DisplayInfo {
    displays().unwrap().into_iter().next().unwrap()
}

fn opts(display: u32, max_width: u32) -> CaptureOptions {
    CaptureOptions {
        display,
        max_width,
        fps: 0,
        show_cursor: false,
    }
}

/// Next real frame (copied, tightly packed).
fn frame(c: &mut X11Capturer, within: Duration) -> Option<(u32, u32, Vec<u8>)> {
    let end = Instant::now() + within;
    while Instant::now() < end {
        if let Captured::Frame(f) = c.next(Duration::from_millis(100)).unwrap() {
            let mut out = Vec::new();
            for y in 0..f.height as usize {
                out.extend_from_slice(&f.bgra[y * f.stride..][..f.width as usize * 4]);
            }
            return Some((f.width, f.height, out));
        }
    }
    None
}

fn px(f: &(u32, u32, Vec<u8>), x: u32, y: u32) -> [u8; 4] {
    f.2[((y * f.0 + x) * 4) as usize..][..4].try_into().unwrap()
}

#[test]
fn linux_session_detection() {
    assert_eq!(
        session_from_env(Some("x11"), Some(":0"), None),
        Session::X11
    );
    assert_eq!(session_from_env(None, Some(":99"), None), Session::X11);
    assert_eq!(
        session_from_env(Some("wayland"), Some(":0"), Some("wayland-0")),
        Session::Wayland
    );
    assert_eq!(
        session_from_env(Some("wayland"), None, Some("wayland-0")),
        Session::Wayland
    );
    assert_eq!(
        session_from_env(None, None, Some("wayland-0")),
        Session::Wayland
    );
    assert_eq!(session_from_env(Some("tty"), None, None), Session::None);
    assert_eq!(session_from_env(None, Some(""), Some("")), Session::None);
}

/// Run with DISPLAY unset (and XDG_SESSION_TYPE=wayland) to see the error the UI gets.
#[test]
fn linux_no_display_reports_reason() {
    if std::env::var_os("DISPLAY").is_some() {
        return;
    }
    for r in [
        displays().map(|_| ()),
        open_capturer(&opts(0, 0)).map(|_| ()),
        open_injector().map(|_| ()),
        open_cursor_tracker().map(|_| ()),
    ] {
        match r {
            Err(MediaError::Unsupported(msg)) => {
                println!("unsupported: {msg}");
                if std::env::var("XDG_SESSION_TYPE").is_ok_and(|t| t == "wayland") {
                    assert_eq!(msg, super::WAYLAND);
                } else {
                    assert_eq!(msg, super::NO_DISPLAY);
                }
            }
            Err(e) => panic!("expected Unsupported, got {e}"),
            Ok(()) => panic!("expected Unsupported"),
        }
    }
}

#[test]
fn linux_displays() {
    let Some(_) = x() else { return };
    let d = displays().unwrap();
    println!("displays: {d:#?}, device name {}", device_name());
    assert!(!d.is_empty() && d[0].primary);
    assert!(
        d.iter()
            .all(|m| m.width > 0 && m.height > 0 && m.id != 0 && m.scale >= 1.0)
    );
    assert_eq!(displays().unwrap(), d);
    assert!(!device_name().is_empty());
}

#[test]
fn linux_capture_sees_drawing() {
    let _g = lock();
    let Some((conn, screen)) = x() else { return };
    let d = primary();
    let win = Win::new(
        &conn,
        screen,
        (d.x as i16 + 100, d.y as i16 + 100, 200, 150),
        rgb(255, 0, 0),
    );
    let mut cap = X11Capturer::new(&opts(d.id, 0)).unwrap();
    println!("shm: {}, damage: {}", cap.uses_shm(), cap.uses_damage());
    assert_eq!(cap.size(), (d.width & !1, d.height & !1));
    let f = frame(&mut cap, Duration::from_secs(2)).expect("first frame");
    assert_eq!((f.0, f.1), (d.width & !1, d.height & !1));
    assert_eq!(px(&f, 200, 175), [0, 0, 255, 255]);

    // Nothing changes: no frame.
    let quiet = cap.next(Duration::from_millis(200)).unwrap();
    assert!(
        !matches!(quiet, Captured::Frame(_)),
        "no frame without damage"
    );

    win.fill(rgb(0, 255, 0));
    let f = frame(&mut cap, Duration::from_secs(2)).expect("frame after drawing");
    assert_eq!(px(&f, 200, 175), [0, 255, 0, 255]);
    assert_eq!(px(&f, 50, 50)[3], 255, "alpha forced to 255");

    cap.set_shm(false);
    let f = frame(&mut cap, Duration::from_secs(2)).expect("frame without SHM");
    assert!(!cap.uses_shm());
    assert_eq!(px(&f, 200, 175), [0, 255, 0, 255]);
}

#[test]
fn linux_capture_scaled() {
    let _g = lock();
    let Some((conn, screen)) = x() else { return };
    let d = primary();
    let _win = Win::new(
        &conn,
        screen,
        (
            d.x as i16,
            d.y as i16,
            (d.width / 2) as u16,
            (d.height / 2) as u16,
        ),
        rgb(10, 20, 250),
    );
    let mut cap = X11Capturer::new(&opts(d.id, d.width / 2)).unwrap();
    let f = frame(&mut cap, Duration::from_secs(2)).expect("frame");
    assert_eq!(f.0, (d.width / 2) & !1);
    assert_eq!(f.1, scale::fit(d.width, d.height, d.width / 2).1);
    assert_eq!(px(&f, f.0 / 8, f.1 / 8), [250, 20, 10, 255]);
}

#[test]
fn linux_damage_on_other_monitor_is_not_a_frame() {
    let _g = lock();
    let Some((conn, screen)) = x() else { return };
    let root = conn.setup().roots[screen].root;
    let scr = &conn.setup().roots[screen];
    let (w, h) = (scr.width_in_pixels, scr.height_in_pixels);
    let name = |n: &str| {
        conn.intern_atom(false, n.as_bytes())
            .unwrap()
            .reply()
            .unwrap()
            .atom
    };
    let (left, right) = (name("RC-TEST-LEFT"), name("RC-TEST-RIGHT"));
    let mon = |atom, x: i16| MonitorInfo {
        name: atom,
        primary: false,
        automatic: false,
        x,
        y: 0,
        width: w / 2,
        height: h,
        width_in_millimeters: 300,
        height_in_millimeters: 300,
        outputs: vec![],
    };
    if conn
        .randr_set_monitor(root, mon(left, 0))
        .unwrap()
        .check()
        .is_err()
    {
        println!("SKIP: X server cannot define monitors");
        return;
    }
    conn.randr_set_monitor(root, mon(right, (w / 2) as i16))
        .unwrap()
        .check()
        .unwrap();
    let cleanup = || {
        let _ = conn.randr_delete_monitor(root, left);
        let _ = conn.randr_delete_monitor(root, right);
        let _ = conn.sync();
    };
    let all = displays().unwrap();
    println!(
        "monitors: {:?}",
        all.iter()
            .map(|m| (&m.name, m.x, m.width))
            .collect::<Vec<_>>()
    );
    let Some(l) = all.iter().find(|m| m.name == "RC-TEST-LEFT").cloned() else {
        cleanup();
        panic!("test monitor listed");
    };
    let mut cap = X11Capturer::new(&opts(l.id, 0)).unwrap();
    let first = frame(&mut cap, Duration::from_secs(2)).expect("first frame");
    assert_eq!((first.0, first.1), (l.width & !1, l.height & !1));
    let win = Win::new(
        &conn,
        screen,
        ((w / 2 + 50) as i16, 50, 100, 100),
        rgb(1, 2, 3),
    );
    let mut results = Vec::new();
    for _ in 0..5 {
        results.push(match cap.next(Duration::from_millis(100)).unwrap() {
            Captured::Frame(_) => "frame",
            Captured::Unchanged => "unchanged",
            Captured::Timeout => "timeout",
        });
        win.fill(rgb(9, 9, 9));
    }
    drop(win);
    let _ = frame(&mut cap, Duration::from_millis(300));
    let _w2 = Win::new(&conn, screen, (50, 50, 100, 100), rgb(200, 100, 0));
    let left_frame = frame(&mut cap, Duration::from_secs(2));
    cleanup();
    println!("drawing on the other monitor: {results:?}");
    assert!(!results.contains(&"frame"), "{results:?}");
    assert!(
        results.iter().filter(|r| **r == "unchanged").count() >= 3,
        "{results:?}"
    );
    let f = left_frame.expect("drawing on our monitor gives a frame");
    assert_eq!(px(&f, 100, 100), [0, 100, 200, 255]);
}

/// Cost of one capture (GetImage, alpha / scaling) without waiting for changes.
#[test]
fn linux_capture_timing() {
    let _g = lock();
    let Some((conn, screen)) = x() else { return };
    let d = primary();
    let _win = Win::new(
        &conn,
        screen,
        (d.x as i16 + 200, d.y as i16 + 200, 600, 400),
        rgb(120, 40, 200),
    );
    for (label, max_w, shm) in [
        ("native, shm", 0, true),
        ("native, GetImage", 0, false),
        ("1280, shm", 1280, true),
    ] {
        let mut cap = X11Capturer::new(&opts(d.id, max_w)).unwrap();
        if !shm {
            cap.set_shm(false);
        }
        let _ = frame(&mut cap, Duration::from_secs(1));
        let mut times = Vec::new();
        for _ in 0..60 {
            cap.force_dirty();
            let t = Instant::now();
            let Captured::Frame(f) = cap.next(Duration::from_millis(200)).unwrap() else {
                panic!("frame")
            };
            assert!(f.stride >= f.width as usize * 4);
            times.push(t.elapsed());
        }
        times.sort();
        let avg = times.iter().sum::<Duration>() / times.len() as u32;
        let (w, h) = cap.size();
        println!(
            "capture {label}: {w}x{h} from {}x{}: avg {avg:.2?}, median {:.2?}, p95 {:.2?} per frame",
            d.width,
            d.height,
            times[times.len() / 2],
            times[times.len() * 95 / 100]
        );
    }
}

#[cfg(feature = "openh264")]
#[test]
fn linux_capture_encode_decode() {
    let _g = lock();
    let Some((conn, screen)) = x() else { return };
    let d = primary();
    let _win = Win::new(
        &conn,
        screen,
        (d.x as i16 + 10, d.y as i16 + 10, 300, 200),
        rgb(30, 160, 90),
    );
    let mut cap = open_capturer(&opts(d.id, 1280)).unwrap();
    let (w, h) = cap.size();
    let mut enc = open_encoder(&EncoderConfig {
        width: w,
        height: h,
        fps: 30,
        bitrate_bps: 4_000_000,
        hardware: true,
    })
    .unwrap();
    let mut dec = open_decoder().unwrap();
    let start = Instant::now();
    let f = loop {
        if let Captured::Frame(f) = cap.next(Duration::from_millis(200)).unwrap() {
            break enc.encode(&f, true).unwrap().expect("encoded");
        }
        assert!(start.elapsed() < Duration::from_secs(2));
    };
    assert!(f.key && h264::nal_types(&f.data).starts_with(&[7, 8]));
    let pic = dec.decode(&f.data).unwrap().expect("decoded");
    assert_eq!((pic.width, pic.height), (w, h));
    println!(
        "{} {}x{} key frame {} bytes",
        enc.name(),
        w,
        h,
        f.data.len()
    );
}

#[test]
fn linux_pointer_and_buttons() {
    let _g = lock();
    let Some((conn, screen)) = x() else { return };
    let root = conn.setup().roots[screen].root;
    let d = primary();
    let mut inj = XTestInjector::new().unwrap();
    for (x, y) in [(0.0, 0.0), (0.5, 0.5), (0.25, 0.75), (1.0, 1.0)] {
        inj.mouse_move(&d, x, y).unwrap();
        conn.sync().unwrap();
        std::thread::sleep(Duration::from_millis(20));
        let p = conn.query_pointer(root).unwrap().reply().unwrap();
        let ex = d.x + ((x * d.width as f32) as i32).min(d.width as i32 - 1);
        let ey = d.y + ((y * d.height as f32) as i32).min(d.height as i32 - 1);
        assert_eq!((p.root_x as i32, p.root_y as i32), (ex, ey));
    }

    let win = Win::new(
        &conn,
        screen,
        (d.x as i16 + 200, d.y as i16 + 200, 300, 300),
        rgb(50, 50, 50),
    );
    inj.mouse_move(&d, 350.0 / d.width as f32, 350.0 / d.height as f32)
        .unwrap();
    inj.mouse_button(MouseButton::Back, true).unwrap();
    inj.mouse_button(MouseButton::Back, false).unwrap();
    inj.mouse_button(MouseButton::Middle, true).unwrap();
    inj.wheel(0.0, 100.0).unwrap();
    inj.wheel(-45.0, 0.0).unwrap();
    inj.release_all().unwrap();
    let got: Vec<(bool, u8)> = win
        .events(Duration::from_millis(200))
        .into_iter()
        .filter_map(|e| match e {
            Event::ButtonPress(b) => Some((true, b.detail)),
            Event::ButtonRelease(b) => Some((false, b.detail)),
            _ => None,
        })
        .collect();
    assert_eq!(
        got,
        vec![
            (true, 8),
            (false, 8),
            (true, 2),
            (true, 5),
            (false, 5),
            (true, 5),
            (false, 5),
            (true, 6),
            (false, 6),
            (false, 2)
        ]
    );
}

#[test]
fn linux_keys_and_text() {
    let _g = lock();
    let Some((conn, screen)) = x() else { return };
    let d = primary();
    let win = Win::new(
        &conn,
        screen,
        (d.x as i16 + 300, d.y as i16 + 300, 200, 200),
        rgb(80, 80, 80),
    );
    conn.set_input_focus(InputFocus::PARENT, win.id, x11rb::CURRENT_TIME)
        .unwrap();
    conn.sync().unwrap();
    let mut inj = XTestInjector::new().unwrap();
    for code in ["KeyA", "ArrowUp", "NumpadEnter", "ControlRight", "F5"] {
        inj.key(code, true).unwrap();
        inj.key(code, false).unwrap();
    }
    inj.key("NoSuchKey", true).unwrap();
    inj.key("ShiftLeft", true).unwrap();
    inj.release_all().unwrap();
    let keys: Vec<(bool, u8)> = win
        .events(Duration::from_millis(200))
        .into_iter()
        .filter_map(|e| match e {
            Event::KeyPress(k) => Some((true, k.detail)),
            Event::KeyRelease(k) => Some((false, k.detail)),
            _ => None,
        })
        .collect();
    assert_eq!(
        keys,
        vec![
            (true, 38),
            (false, 38),
            (true, 111),
            (false, 111),
            (true, 104),
            (false, 104),
            (true, 105),
            (false, 105),
            (true, 71),
            (false, 71),
            (true, 50),
            (false, 50)
        ]
    );

    let text = "Hé€😀\n";
    inj.text(text).unwrap();
    let bound: Vec<(u8, u32)> = inj.bound_keys();
    let pressed: Vec<u8> = win
        .events(Duration::from_millis(200))
        .into_iter()
        .filter_map(|e| {
            if let Event::KeyPress(k) = e {
                Some(k.detail)
            } else {
                None
            }
        })
        .collect();
    let syms: Vec<u32> = pressed
        .iter()
        .map(|k| bound.iter().find(|b| b.0 == *k).map(|b| b.1).unwrap_or(0))
        .collect();
    let want: Vec<u32> = text.chars().map(keymap::keysym_for_char).collect();
    assert_eq!(syms, want, "typed {pressed:?} with {bound:?}");
    let min = conn.setup().min_keycode;
    let map = conn
        .get_keyboard_mapping(min, conn.setup().max_keycode - min + 1)
        .unwrap()
        .reply()
        .unwrap();
    let per = map.keysyms_per_keycode as usize;
    for (k, sym) in &bound {
        assert_eq!(
            map.keysyms[(*k - min) as usize * per],
            *sym,
            "keycode {k} carries its keysym"
        );
    }
    drop(inj);
    let map = conn
        .get_keyboard_mapping(min, conn.setup().max_keycode - min + 1)
        .unwrap()
        .reply()
        .unwrap();
    for (k, _) in &bound {
        assert_eq!(
            map.keysyms[(*k - min) as usize * per],
            0,
            "spare keycode {k} restored"
        );
    }
}

/// What an app reads while `typing` runs. Like a toolkit, it keeps its own copy of the keyboard mapping and looks up
/// each key when it gets to it.
fn read(typing: impl FnOnce()) -> Vec<u32> {
    let (ready, wait) = mpsc::channel();
    let app = std::thread::spawn(move || {
        let (conn, screen) = super::connect().unwrap();
        let d = primary();
        let at = (d.x as i16 + 300, d.y as i16 + 300, 200, 200);
        let win = Win::new(&conn, screen, at, rgb(80, 80, 80));
        conn.set_input_focus(InputFocus::PARENT, win.id, x11rb::CURRENT_TIME)
            .unwrap();
        let min = conn.setup().min_keycode;
        let count = conn.setup().max_keycode - min + 1;
        let mapping = || {
            let r = conn.get_keyboard_mapping(min, count).unwrap();
            r.reply().unwrap()
        };
        let mut map = mapping();
        ready.send(()).unwrap();
        let (mut out, mut last) = (Vec::new(), Instant::now());
        while last.elapsed() < Duration::from_millis(500) {
            match conn.poll_for_event().unwrap() {
                Some(Event::MappingNotify(_)) => map = mapping(),
                Some(Event::KeyPress(k)) => {
                    let i = (k.detail - min) as usize * map.keysyms_per_keycode as usize;
                    out.push(map.keysyms[i]);
                    last = Instant::now();
                }
                Some(_) => {}
                None => std::thread::sleep(Duration::from_millis(1)),
            }
        }
        out
    });
    wait.recv().unwrap();
    typing();
    app.join().unwrap()
}

fn keysyms(text: &str) -> Vec<u32> {
    text.chars().map(keymap::keysym_for_char).collect()
}

fn spare_keycodes(conn: &RustConnection) -> usize {
    let (min, max) = (conn.setup().min_keycode, conn.setup().max_keycode);
    let map = conn.get_keyboard_mapping(min, max - min + 1).unwrap();
    let map = map.reply().unwrap();
    map.keysyms
        .chunks(map.keysyms_per_keycode as usize)
        .filter(|syms| syms.iter().all(|&s| s == 0))
        .count()
}

const LONG_TEXT: &str = "Hi Jane, thanks for your mail! The quick brown fox jumps over the lazy dog, 1234567890 times \
    (or more?). \"Größe: 5 µm\" & ÄÖÜ ß; QWERTY/ASDFGH - ZXCVBN @ 100 % + 20 € = [ok] {fine} #7 ~ done_^";

#[test]
fn linux_text_with_more_characters_than_spare_keys() {
    let _g = lock();
    let Some((conn, _)) = x() else { return };
    let spare = spare_keycodes(&conn);
    let mut different = keysyms(LONG_TEXT);
    different.sort_unstable();
    different.dedup();
    println!("{} characters, {spare} spare keys", different.len());
    assert!(different.len() > spare);
    let mut inj = XTestInjector::new().unwrap();
    let got = read(|| {
        inj.text(LONG_TEXT).unwrap();
        inj.text(LONG_TEXT).unwrap();
    });
    assert_eq!(got, keysyms(&LONG_TEXT.repeat(2)));
}

#[test]
fn linux_two_sessions_type_at_the_same_time() {
    let _g = lock();
    if x().is_none() {
        return;
    }
    let korean: String = ('\u{ac00}'..).take(200).collect();
    let mut first = XTestInjector::new().unwrap();
    let mut second = XTestInjector::new().unwrap();
    let got = read(|| {
        std::thread::scope(|s| {
            s.spawn(|| first.text(&LONG_TEXT.repeat(3)).unwrap());
            for c in korean.chars() {
                second.text(c.encode_utf8(&mut [0; 4])).unwrap();
            }
        });
    });
    let korean = keysyms(&korean);
    let (b, a): (Vec<u32>, Vec<u32>) = got.into_iter().partition(|s| korean.contains(s));
    assert_eq!(a, keysyms(&LONG_TEXT.repeat(3)));
    assert_eq!(b, korean);
}

#[test]
fn linux_sessions_share_the_spare_keys() {
    let _g = lock();
    let Some((conn, _)) = x() else { return };
    let spare = spare_keycodes(&conn);
    let mut first = XTestInjector::new().unwrap();
    first.text(LONG_TEXT).unwrap();
    assert_eq!(spare_keycodes(&conn), 0, "all spare keys are in use");
    let mut second = XTestInjector::new().unwrap();
    for text in ["日本", "한글", "né"] {
        assert_eq!(read(|| second.text(text).unwrap()), keysyms(text));
        assert_eq!(read(|| first.text(text).unwrap()), keysyms(text));
    }
    let kept: Vec<u32> = second.bound_keys().iter().map(|b| b.1).collect();
    assert!(
        kept.ends_with(&keysyms("日本한글né")),
        "the longest unused key goes first: {kept:x?}"
    );
    drop(first);
    assert_eq!(read(|| second.text("日本").unwrap()), keysyms("日本"));

    // As if the host was killed: nobody cleans up.
    std::mem::forget(second);
    SESSIONS.fetch_sub(1, Ordering::Relaxed);
    assert_eq!(spare_keycodes(&conn), 0);
    let mut next = XTestInjector::new().unwrap();
    assert_eq!(read(|| next.text("你好").unwrap()), keysyms("你好"));
    drop(next);
    assert_eq!(
        spare_keycodes(&conn),
        spare,
        "every spare key is free again"
    );
}

#[test]
fn linux_cursor_image() {
    let _g = lock();
    let Some((conn, screen)) = x() else { return };
    let root = conn.setup().roots[screen].root;
    // Xvfb's root window has no cursor image of its own until one is set: give it a glyph cursor.
    let font = conn.generate_id().unwrap();
    conn.open_font(font, b"cursor").unwrap();
    let cursor = conn.generate_id().unwrap();
    conn.create_glyph_cursor(cursor, font, font, 68, 69, 0, 0, 0, 0xffff, 0xffff, 0xffff)
        .unwrap();
    conn.change_window_attributes(root, &ChangeWindowAttributesAux::new().cursor(cursor))
        .unwrap();
    conn.sync().unwrap();
    let d = primary();
    let mut inj = XTestInjector::new().unwrap();
    inj.mouse_move(&d, 0.5, 0.5).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let mut t = open_cursor_tracker().unwrap();
    let s = t.poll().unwrap();
    println!("cursor: {s:?}");
    assert_eq!(
        (s.x, s.y),
        (d.x + d.width as i32 / 2, d.y + d.height as i32 / 2)
    );
    assert!(s.visible && s.shape_id != 0);
    let img = t
        .image(s.shape_id)
        .unwrap()
        .expect("image of the current cursor");
    println!(
        "{}x{} hot ({}, {})",
        img.width, img.height, img.hot_x, img.hot_y
    );
    assert_eq!(img.rgba.len(), img.width as usize * img.height as usize * 4);
    assert!(img.rgba.as_chunks::<4>().0.iter().any(|p| p[3] == 255));
    assert!(t.image(s.shape_id + 12345).unwrap().is_none());
    conn.change_window_attributes(root, &ChangeWindowAttributesAux::new().cursor(x11rb::NONE))
        .unwrap();
    conn.free_cursor(cursor).unwrap();
    conn.close_font(font).unwrap();
    conn.sync().unwrap();
}

#[test]
fn linux_capture_draws_cursor_when_asked() {
    let _g = lock();
    let Some((conn, screen)) = x() else { return };
    let font = conn.generate_id().unwrap();
    conn.open_font(font, b"cursor").unwrap();
    let cursor = conn.generate_id().unwrap();
    conn.create_glyph_cursor(cursor, font, font, 68, 69, 0, 0, 0, 0xffff, 0xffff, 0xffff)
        .unwrap();
    let d = primary();
    let win = Win::new(
        &conn,
        screen,
        (d.x as i16 + 100, d.y as i16 + 100, 300, 300),
        rgb(0, 255, 0),
    );
    conn.change_window_attributes(win.id, &ChangeWindowAttributesAux::new().cursor(cursor))
        .unwrap();
    conn.sync().unwrap();
    let mut inj = XTestInjector::new().unwrap();
    inj.mouse_move(&d, 250.0 / d.width as f32, 250.0 / d.height as f32)
        .unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let count = |show_cursor: bool| {
        let mut cap = X11Capturer::new(&CaptureOptions {
            display: d.id,
            max_width: 0,
            fps: 0,
            show_cursor,
        })
        .unwrap();
        let f = frame(&mut cap, Duration::from_secs(2)).unwrap();
        (245..270)
            .flat_map(|y| (245..270).map(move |x| (x, y)))
            .filter(|&(x, y)| px(&f, x, y) != [0, 255, 0, 255])
            .count()
    };
    let (with, without) = (count(true), count(false));
    conn.free_cursor(cursor).unwrap();
    conn.close_font(font).unwrap();
    println!("cursor pixels: {with} with show_cursor, {without} without");
    assert!(with > 10);
    assert_eq!(without, 0);
}

/// Run against an XWayland server (CI starts weston with Xwayland) with RC_EXPECT_XWAYLAND=1.
#[test]
fn linux_xwayland_is_not_x11() {
    if std::env::var_os("RC_EXPECT_XWAYLAND").is_none() {
        return;
    }
    let results = [
        displays().map(|_| ()),
        open_capturer(&opts(0, 0)).map(|_| ()),
        open_injector().map(|_| ()),
        open_cursor_tracker().map(|_| ()),
    ];
    for r in results {
        match r {
            Err(MediaError::Unsupported(msg)) => assert_eq!(msg, super::WAYLAND),
            Err(e) => panic!("expected the Wayland message, got {e}"),
            Ok(()) => panic!("XWayland was taken for an X11 desktop"),
        }
    }
    println!(
        "XWayland on DISPLAY={:?} reported as Wayland",
        std::env::var("DISPLAY")
    );
}
