//! Tests against the real Windows desktop (the CI runner has an interactive session). Input tests watch the injected
//! events with low-level hooks and swallow them, so nothing reaches other windows.

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ::windows::Win32::Foundation::{
    COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use ::windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateSolidBrush, DeleteDC,
    DeleteObject, EndPaint, FillRect, HGDIOBJ, InvalidateRect, PAINTSTRUCT, SRCCOPY, SelectObject,
};
use ::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use ::windows::Win32::UI::WindowsAndMessaging::*;
use ::windows::core::w;

use super::capture::DxgiCapturer;
use super::cursor;
use crate::*;

static DESKTOP: Mutex<()> = Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
    DESKTOP.lock().unwrap_or_else(|e| e.into_inner())
}

static COLOR: AtomicU32 = AtomicU32::new(0x0000FF);
static ANIMATE: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let brush = CreateSolidBrush(COLORREF(COLOR.load(Ordering::Relaxed)));
                FillRect(dc, &ps.rcPaint, brush);
                let _ = DeleteObject(HGDIOBJ(brush.0));
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_TIMER => {
                if ANIMATE.load(Ordering::Relaxed) {
                    let c = COLOR.load(Ordering::Relaxed);
                    COLOR.store((c.wrapping_add(0x030507)) & 0x00FF_FFFF, Ordering::Relaxed);
                }
                let _ = InvalidateRect(Some(hwnd), None, false);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

const BAR: (i32, i32) = (120, 60);
const BAR_BGRA: [u8; 4] = [0x40, 0xC0, 0xE0, 0xFF];
static BAR_X: AtomicI32 = AtomicI32::new(0);

/// A bar that moves 12 px to the right on every timer tick, painted in one blit like a double-buffered toolkit.
unsafe extern "system" fn bar_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let mem = CreateCompatibleDC(Some(dc));
                let bmp = CreateCompatibleBitmap(dc, rc.right, rc.bottom);
                let old = SelectObject(mem, HGDIOBJ(bmp.0));
                let bg = CreateSolidBrush(COLORREF(0x0020_4010));
                let fg = CreateSolidBrush(COLORREF(u32::from_le_bytes([
                    BAR_BGRA[2],
                    BAR_BGRA[1],
                    BAR_BGRA[0],
                    0,
                ])));
                FillRect(mem, &rc, bg);
                let x = BAR_X.load(Ordering::Relaxed);
                let top = (rc.bottom - BAR.1) / 2;
                let bar = RECT {
                    left: x,
                    top,
                    right: x + BAR.0,
                    bottom: top + BAR.1,
                };
                FillRect(mem, &bar, fg);
                let _ = BitBlt(dc, 0, 0, rc.right, rc.bottom, Some(mem), 0, 0, SRCCOPY);
                SelectObject(mem, old);
                let _ = DeleteObject(HGDIOBJ(bmp.0));
                let _ = DeleteObject(HGDIOBJ(bg.0));
                let _ = DeleteObject(HGDIOBJ(fg.0));
                let _ = DeleteDC(mem);
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_TIMER => {
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let x = BAR_X.load(Ordering::Relaxed);
                BAR_X.store((x + 12) % (rc.right - BAR.0).max(1), Ordering::Relaxed);
                let _ = InvalidateRect(Some(hwnd), None, false);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

/// A topmost popup window filled with `COLOR`, on its own thread.
struct TestWindow {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl TestWindow {
    fn show(rect: RECT) -> Self {
        Self::show_with(rect, w!("rc_media_test_window"), wnd_proc)
    }

    fn show_with(
        rect: RECT,
        class_name: ::windows::core::PCWSTR,
        proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let class_name = class_name.0 as usize;
        let thread = std::thread::spawn(move || unsafe {
            let class_name = ::windows::core::PCWSTR(class_name as *const u16);
            let _dpi = super::DpiScope::enter();
            let inst: HINSTANCE = GetModuleHandleW(None).unwrap().into();
            let class = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: inst,
                lpszClassName: class_name,
                ..Default::default()
            };
            RegisterClassW(&class);
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class_name,
                w!("rc-media test"),
                WS_POPUP | WS_VISIBLE,
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                None,
                None,
                Some(inst),
                None,
            )
            .unwrap();
            SetTimer(Some(hwnd), 1, 8, None);
            tx.send(()).unwrap();
            let mut msg = MSG::default();
            while !s.load(Ordering::Relaxed) {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            let _ = DestroyWindow(hwnd);
        });
        rx.recv().unwrap();
        std::thread::sleep(Duration::from_millis(400));
        Self {
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn primary() -> DisplayInfo {
    displays().unwrap().into_iter().next().unwrap()
}

fn open(max_width: u32) -> Option<DxgiCapturer> {
    let opts = CaptureOptions {
        display: primary().id,
        max_width,
        fps: 0,
        show_cursor: false,
    };
    match DxgiCapturer::new(&opts) {
        Ok(c) => Some(c),
        Err(e) => {
            println!("SKIP: desktop duplication not available on this machine: {e}");
            None
        }
    }
}

/// Waits for the next real frame and returns a copy.
fn grab(c: &mut DxgiCapturer, within: Duration) -> Option<(u32, u32, Vec<u8>)> {
    let end = Instant::now() + within;
    while Instant::now() < end {
        if let Captured::Frame(f) = c.next(Duration::from_millis(100)).unwrap() {
            let mut out = Vec::with_capacity(f.width as usize * f.height as usize * 4);
            for y in 0..f.height as usize {
                out.extend_from_slice(&f.bgra[y * f.stride..][..f.width as usize * 4]);
            }
            return Some((f.width, f.height, out));
        }
    }
    None
}

#[test]
fn windows_displays() {
    let d = displays().unwrap();
    println!("displays: {d:#?}");
    assert!(!d.is_empty());
    assert!(d[0].primary);
    assert!(
        d.iter()
            .all(|m| m.width > 0 && m.height > 0 && m.scale >= 1.0 && m.id != 0)
    );
    let mut ids: Vec<u32> = d.iter().map(|m| m.id).collect();
    ids.dedup();
    assert_eq!(ids.len(), d.len());
    assert_eq!(displays().unwrap(), d, "ids and order are stable");
    assert!(!device_name().is_empty());
    println!("device name: {}", device_name());
}

#[test]
fn windows_capture_sees_window() {
    let _g = lock();
    let d = primary();
    let rect = RECT {
        left: d.x + 100,
        top: d.y + 100,
        right: d.x + 300,
        bottom: d.y + 250,
    };
    ANIMATE.store(false, Ordering::Relaxed);
    COLOR.store(0x0000FF, Ordering::Relaxed);
    let _win = TestWindow::show(rect);
    let Some(mut cap) = open(0) else { return };
    let (w, h, px) = grab(&mut cap, Duration::from_secs(3)).expect("a first frame");
    println!("captured {w}x{h} via {:?}", cap.uses_gpu());
    assert_eq!((w, h), (d.width & !1, d.height & !1));
    let at = |x: u32, y: u32| &px[(y as usize * w as usize + x as usize) * 4..][..4];
    assert_eq!(
        at(200, 175),
        &[0, 0, 255, 255],
        "red test window in the frame"
    );

    COLOR.store(0x00FF00, Ordering::Relaxed);
    ANIMATE.store(false, Ordering::Relaxed);
    let (_, _, px2) = {
        let end = Instant::now() + Duration::from_secs(3);
        loop {
            let f = grab(&mut cap, Duration::from_millis(500));
            if let Some(f) = f
                && f.2[(175 * w as usize + 200) * 4 + 1] == 255
            {
                break f;
            }
            assert!(Instant::now() < end, "the change shows up");
        }
    };
    assert_eq!(&px2[(175 * w as usize + 200) * 4..][..4], &[0, 255, 0, 255]);
}

/// Every captured frame shows the moving bar whole. The desktop image may change once the duplicated frame is
/// released, so a copy that is still queued then mixes two desktop updates: the bar comes out cut short.
#[test]
fn windows_capture_moving_bar_is_whole() {
    let _g = lock();
    let d = primary();
    let (left, top, width, height) = (d.x + 100, d.y + 100, 720, 100);
    let _win = TestWindow::show_with(
        RECT {
            left,
            top,
            right: left + width,
            bottom: top + height,
        },
        w!("rc_media_bar_window"),
        bar_proc,
    );
    let Some(mut cap) = open(0) else { return };
    let (mut frames, mut cut) = (0, Vec::new());
    let end = Instant::now() + Duration::from_secs(4);
    while Instant::now() < end {
        let Some((w, _, px)) = grab(&mut cap, Duration::from_millis(500)) else {
            continue;
        };
        let y = (top - d.y + height / 2) as usize;
        let row = &px[y * w as usize * 4..][..w as usize * 4];
        let x0 = (left - d.x) as usize;
        let bar = row.as_chunks::<4>().0[x0..x0 + width as usize]
            .iter()
            .filter(|p| **p == BAR_BGRA)
            .count();
        frames += 1;
        if bar != BAR.0 as usize {
            cut.push(bar);
        }
    }
    println!(
        "{frames} frames via {:?}, bar widths off: {cut:?}",
        cap.uses_gpu()
    );
    assert!(frames >= 20, "only {frames} frames in 4 s");
    assert!(
        cut.is_empty(),
        "{} of {frames} frames show the bar {cut:?} px wide instead of {}",
        cut.len(),
        BAR.0
    );
}

#[test]
fn windows_capture_scaled_gpu_and_cpu_agree() {
    let _g = lock();
    let d = primary();
    let max_w = (d.width / 2) & !1;
    let rect = RECT {
        left: d.x + 64,
        top: d.y + 64,
        right: d.x + 464,
        bottom: d.y + 364,
    };
    ANIMATE.store(false, Ordering::Relaxed);
    COLOR.store(0x2080F0, Ordering::Relaxed);
    let _win = TestWindow::show(rect);
    let Some(mut gpu) = open(max_w) else { return };
    let a = grab(&mut gpu, Duration::from_secs(3)).expect("gpu frame");
    let used_gpu = gpu.uses_gpu();
    drop(gpu);
    let mut cpu = open(max_w).unwrap();
    cpu.set_gpu(false);
    let b = grab(&mut cpu, Duration::from_secs(3)).expect("cpu frame");
    println!(
        "scaled to {}x{} (video processor: {used_gpu:?}, video device: {})",
        a.0,
        a.1,
        cpu.has_video_device()
    );
    assert_eq!((a.0, a.1), (b.0, b.1));
    assert_eq!(a.0, max_w);
    assert_eq!(a.1 % 2, 0);
    let diff: u64 =
        a.2.iter()
            .zip(&b.2)
            .map(|(x, y)| (*x as i32 - *y as i32).unsigned_abs() as u64)
            .sum();
    let mean = diff as f64 / a.2.len() as f64;
    println!("mean abs difference GPU vs CPU scaling: {mean:.2}");
    assert!(
        mean < 6.0,
        "GPU and CPU scaling differ by {mean:.2} per channel"
    );
    let cx = (264 * a.0 / d.width) as usize;
    let cy = (214 * a.1 / d.height) as usize;
    let p = &b.2[(cy * a.0 as usize + cx) * 4..][..4];
    assert_eq!(
        p,
        &[0x20, 0x80, 0xF0, 255],
        "COLORREF 0x2080F0 is R=F0 G=80 B=20"
    );
}

/// The D3D11 video processor path (scaling and rotation) against the CPU path, on WARP so it runs without a GPU.
#[test]
fn windows_video_processor_matches_cpu() {
    use ::windows::Win32::Foundation::HMODULE;
    use ::windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
    use ::windows::Win32::Graphics::Direct3D11::*;
    use ::windows::Win32::Graphics::Dxgi::Common::*;

    let (sw, sh) = (1920u32, 1080u32);
    let mut src = vec![0u8; (sw * sh * 4) as usize];
    for y in 0..sh {
        for x in 0..sw {
            let i = ((y * sw + x) * 4) as usize;
            let block = if (x / 96 + y / 96) % 2 == 0 { 220 } else { 30 };
            src[i..i + 4].copy_from_slice(&[
                (x * 255 / sw) as u8,
                (y * 255 / sh) as u8,
                block,
                255,
            ]);
        }
    }
    unsafe {
        let (mut device, mut ctx) = (None, None);
        let created = D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_WARP,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut ctx),
        );
        if let Err(e) = created {
            println!("SKIP: WARP device with video support: {e}");
            return;
        }
        let (device, ctx) = (device.unwrap(), ctx.unwrap());
        let desc = D3D11_TEXTURE2D_DESC {
            Width: sw,
            Height: sh,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let init = D3D11_SUBRESOURCE_DATA {
            pSysMem: src.as_ptr().cast(),
            SysMemPitch: sw * 4,
            SysMemSlicePitch: 0,
        };
        let mut tex = None;
        device
            .CreateTexture2D(&desc, Some(&init), Some(&mut tex))
            .unwrap();
        let tex = tex.unwrap();
        for turns in [0u8, 1, 2, 3] {
            let (rw, rh) = if turns % 2 == 1 { (sh, sw) } else { (sw, sh) };
            let (ow, oh) = super::scale::fit(rw, rh, rw / 2);
            let vs = match super::capture::VideoScaler::new(
                &device,
                &ctx,
                sw,
                sh,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                ow,
                oh,
                turns,
            ) {
                Ok(v) => v,
                Err(e) => {
                    println!("SKIP: video processor on WARP (rotation {turns}): {e}");
                    continue;
                }
            };
            let t = Instant::now();
            vs.run(&ctx, &tex).unwrap();
            let st = super::capture::staging(&device, ow, oh).unwrap();
            ctx.CopyResource(&st, &vs.output);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&st, 0, D3D11_MAP_READ, 0, Some(&mut map)).unwrap();
            let gpu_time = t.elapsed();
            let mut gpu = Vec::with_capacity((ow * oh * 4) as usize);
            for y in 0..oh as usize {
                gpu.extend_from_slice(std::slice::from_raw_parts(
                    (map.pData as *const u8).add(y * map.RowPitch as usize),
                    ow as usize * 4,
                ));
            }
            ctx.Unmap(&st, 0);
            let mut rot = Vec::new();
            let (img, stride) = if turns == 0 {
                (&src, sw as usize * 4)
            } else {
                super::capture::rotate(&src, sw as usize * 4, sw, sh, turns, &mut rot);
                (&rot, rw as usize * 4)
            };
            let mut cpu = vec![0u8; (ow * oh * 4) as usize];
            let t = Instant::now();
            super::scale::Scaler::new(rw, rh, ow, oh).scale(img, stride, &mut cpu, ow as usize * 4);
            let cpu_time = t.elapsed();
            let diff: u64 = gpu
                .iter()
                .zip(&cpu)
                .enumerate()
                .filter(|(i, _)| i % 4 != 3)
                .map(|(_, (a, b))| (*a as i32 - *b as i32).unsigned_abs() as u64)
                .sum();
            let mean = diff as f64 / (ow * oh * 3) as f64;
            println!(
                "video processor rotation {turns}: {sw}x{sh} -> {ow}x{oh} in {gpu_time:.2?} (WARP), CPU {cpu_time:.2?}, mean abs diff {mean:.2}"
            );
            assert!(
                mean < 8.0,
                "rotation {turns}: GPU and CPU disagree ({mean:.2})"
            );
        }
    }
}

#[test]
fn windows_capture_timing() {
    let _g = lock();
    let d = primary();
    let rect = RECT {
        left: d.x,
        top: d.y,
        right: d.x + d.width as i32,
        bottom: d.y + d.height as i32,
    };
    ANIMATE.store(true, Ordering::Relaxed);
    let _win = TestWindow::show(rect);
    for (label, max_w, gpu) in [
        ("native", 0, true),
        ("half, gpu", d.width / 2, true),
        ("half, cpu", d.width / 2, false),
    ] {
        let Some(mut cap) = open(max_w) else { return };
        cap.set_gpu(gpu);
        let _ = grab(&mut cap, Duration::from_secs(2));
        let mut times = Vec::new();
        let mut work = Vec::new();
        let mut unchanged = 0;
        let start = Instant::now();
        while times.len() < 60 && start.elapsed() < Duration::from_secs(10) {
            let t = Instant::now();
            match cap.next(Duration::from_millis(200)).unwrap() {
                Captured::Frame(f) => {
                    assert!(f.width > 0 && f.stride >= f.width as usize * 4);
                    times.push(t.elapsed());
                }
                Captured::Unchanged => unchanged += 1,
                Captured::Timeout => {}
            }
            if times.len() > work.len() {
                work.push(cap.process_time());
            }
        }
        let n = times.len().max(1) as u32;
        let avg = times.iter().sum::<Duration>() / n;
        let avg_work = work.iter().sum::<Duration>() / n;
        let (w, h) = cap.size();
        println!(
            "capture {label}: {w}x{h} from {}x{}, {} frames in {:.2?}, {unchanged} unchanged, avg next() {:.2?} \
             (incl. waiting for DWM), copy/scale {avg_work:.2?} per frame, fps {:.1}",
            d.width,
            d.height,
            times.len(),
            start.elapsed(),
            avg,
            times.len() as f64 / start.elapsed().as_secs_f64()
        );
        assert!(
            times.len() >= 10,
            "frames keep coming while the screen changes"
        );
    }
    ANIMATE.store(false, Ordering::Relaxed);
}

#[test]
fn windows_mouse_move_lands_on_pixel() {
    let _g = lock();
    let _dpi = super::DpiScope::enter();
    let mut inj = open_injector().unwrap();
    for d in displays().unwrap() {
        for (x, y) in [
            (0.0, 0.0),
            (0.5, 0.5),
            (0.25, 0.75),
            (0.999, 0.999),
            (1.0, 1.0),
        ] {
            inj.mouse_move(&d, x, y).unwrap();
            std::thread::sleep(Duration::from_millis(20));
            let mut p = POINT::default();
            unsafe { GetCursorPos(&mut p).unwrap() };
            let ex = d.x + ((x * d.width as f32) as i32).min(d.width as i32 - 1);
            let ey = d.y + ((y * d.height as f32) as i32).min(d.height as i32 - 1);
            assert_eq!((p.x, p.y), (ex, ey), "display {} at ({x}, {y})", d.id);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Hooked {
    Key {
        vk: u32,
        scan: u32,
        extended: bool,
        up: bool,
    },
    Mouse {
        msg: u32,
        data: i16,
    },
}

static HOOKED: Mutex<Vec<Hooked>> = Mutex::new(Vec::new());

unsafe extern "system" fn kb_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if code >= 0 {
            let k = &*(lp.0 as *const KBDLLHOOKSTRUCT);
            if k.flags.0 & LLKHF_INJECTED.0 != 0 {
                HOOKED.lock().unwrap().push(Hooked::Key {
                    vk: k.vkCode,
                    scan: k.scanCode,
                    extended: k.flags.0 & LLKHF_EXTENDED.0 != 0,
                    up: wp.0 as u32 == WM_KEYUP || wp.0 as u32 == WM_SYSKEYUP,
                });
                return LRESULT(1);
            }
        }
        CallNextHookEx(None, code, wp, lp)
    }
}

unsafe extern "system" fn mouse_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if code >= 0 {
            let m = &*(lp.0 as *const MSLLHOOKSTRUCT);
            let msg = wp.0 as u32;
            if m.flags & LLMHF_INJECTED != 0 && msg != WM_MOUSEMOVE {
                HOOKED.lock().unwrap().push(Hooked::Mouse {
                    msg,
                    data: (m.mouseData >> 16) as i16,
                });
                return LRESULT(1);
            }
        }
        CallNextHookEx(None, code, wp, lp)
    }
}

/// Runs `f` with low-level hooks installed that record and swallow injected keyboard and mouse events.
fn hooked(f: impl FnOnce()) -> Vec<Hooked> {
    HOOKED.lock().unwrap().clear();
    let stop = Arc::new(AtomicBool::new(false));
    let s = stop.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    let t = std::thread::spawn(move || unsafe {
        let inst: HINSTANCE = GetModuleHandleW(None).unwrap().into();
        let k = SetWindowsHookExW(WH_KEYBOARD_LL, Some(kb_hook), Some(inst), 0).unwrap();
        let m = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), Some(inst), 0).unwrap();
        tx.send(()).unwrap();
        let mut msg = MSG::default();
        while !s.load(Ordering::Relaxed) {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let _ = UnhookWindowsHookEx(k);
        let _ = UnhookWindowsHookEx(m);
    });
    rx.recv().unwrap();
    f();
    std::thread::sleep(Duration::from_millis(300));
    stop.store(true, Ordering::Relaxed);
    t.join().unwrap();
    std::mem::take(&mut *HOOKED.lock().unwrap())
}

#[test]
fn windows_keys_arrive_as_scan_codes() {
    let _g = lock();
    let mut inj = open_injector().unwrap();
    let cases: &[(&str, u32, u32, bool)] = &[
        ("KeyA", 0x41, 0x1E, false),
        ("Digit1", 0x31, 0x02, false),
        ("Enter", 0x0D, 0x1C, false),
        ("NumpadEnter", 0x0D, 0x1C, true),
        ("ArrowUp", 0x26, 0x48, true),
        ("Delete", 0x2E, 0x53, true),
        ("ControlRight", 0xA3, 0x1D, true),
        ("ShiftLeft", 0xA0, 0x2A, false),
        // Low-level hooks flag right shift as extended although its scan code has no E0 prefix.
        ("ShiftRight", 0xA1, 0x36, true),
        ("AltRight", 0xA5, 0x38, true),
        ("F5", 0x74, 0x3F, false),
        ("F13", 0x7C, 0x64, false),
        ("NumpadDivide", 0x6F, 0x35, true),
        ("Pause", 0x13, 0x45, false),
        ("AudioVolumeUp", 0xAF, 0x30, true),
    ];
    let events = hooked(|| {
        for (code, ..) in cases {
            inj.key(code, true).unwrap();
            inj.key(code, false).unwrap();
        }
        inj.key("NoSuchKey", true).unwrap();
    });
    let keys: Vec<Hooked> = events
        .into_iter()
        .filter(|e| matches!(e, Hooked::Key { .. }))
        .collect();
    assert_eq!(keys.len(), cases.len() * 2, "{keys:?}");
    for (i, (code, vk, scan, ext)) in cases.iter().enumerate() {
        for (j, up) in [false, true].into_iter().enumerate() {
            let Hooked::Key {
                vk: v,
                scan: s,
                extended: e,
                up: u,
            } = keys[i * 2 + j]
            else {
                unreachable!()
            };
            assert_eq!((v, s & 0xFF, e, u), (*vk, *scan, *ext, up), "{code}");
        }
    }
}

#[test]
fn windows_text_and_release_all() {
    let _g = lock();
    let mut inj = open_injector().unwrap();
    let events = hooked(|| {
        inj.text("aé😀\n").unwrap();
        inj.key("ShiftLeft", true).unwrap();
        inj.key("KeyB", true).unwrap();
        inj.release_all().unwrap();
    });
    let keys: Vec<(u32, u32, bool)> = events
        .iter()
        .filter_map(|e| match *e {
            Hooked::Key { vk, scan, up, .. } => Some((vk, scan, up)),
            _ => None,
        })
        .collect();
    let packet: Vec<u32> = keys
        .iter()
        .filter(|k| k.0 == 0xE7 && !k.2)
        .map(|k| k.1)
        .collect();
    assert_eq!(packet, vec!['a' as u32, 0xE9, 0xD83D, 0xDE00], "{keys:?}");
    assert!(
        keys.contains(&(0x0D, 0x1C, false)) && keys.contains(&(0x0D, 0x1C, true)),
        "newline as Enter"
    );
    let tail: Vec<(u32, bool)> = keys.iter().rev().take(2).map(|k| (k.0, k.2)).collect();
    assert_eq!(
        tail,
        vec![(0xA0, true), (0x42, true)],
        "release_all lets go of B then Shift"
    );
}

#[test]
fn windows_wheel_and_buttons() {
    let _g = lock();
    let mut inj = open_injector().unwrap();
    let events = hooked(|| {
        inj.wheel(0.0, 100.0).unwrap();
        inj.wheel(0.0, -50.0).unwrap();
        inj.wheel(50.0, 0.0).unwrap();
        inj.mouse_button(MouseButton::Middle, true).unwrap();
        inj.mouse_button(MouseButton::Middle, false).unwrap();
        inj.mouse_button(MouseButton::Back, true).unwrap();
        inj.mouse_button(MouseButton::Forward, true).unwrap();
        inj.release_all().unwrap();
    });
    let mouse: Vec<(u32, i16)> = events
        .iter()
        .filter_map(|e| match *e {
            Hooked::Mouse { msg, data } => Some((msg, data)),
            _ => None,
        })
        .collect();
    assert_eq!(
        mouse,
        vec![
            (WM_MOUSEWHEEL, -120),
            (WM_MOUSEWHEEL, 60),
            (WM_MOUSEHWHEEL, 60),
            (WM_MBUTTONDOWN, 0),
            (WM_MBUTTONUP, 0),
            (WM_XBUTTONDOWN, XBUTTON1 as i16),
            (WM_XBUTTONDOWN, XBUTTON2 as i16),
            (WM_XBUTTONUP, XBUTTON1 as i16),
            (WM_XBUTTONUP, XBUTTON2 as i16),
        ]
    );
}

#[test]
fn windows_cursor_images() {
    for (name, id) in [
        ("arrow", IDC_ARROW),
        ("ibeam", IDC_IBEAM),
        ("wait", IDC_WAIT),
        ("hand", IDC_HAND),
    ] {
        let h = unsafe { LoadCursorW(None, id) }.unwrap();
        let shape = cursor::read_cursor(h).unwrap();
        let opaque = shape
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] > 0)
            .count();
        println!(
            "{name}: {}x{} hot ({}, {}) id {} opaque px {opaque}",
            shape.width, shape.height, shape.hot_x, shape.hot_y, shape.id
        );
        assert!(shape.width >= 16 && shape.height >= 16);
        assert_eq!(
            shape.rgba.len(),
            shape.width as usize * shape.height as usize * 4
        );
        assert!(opaque > 10, "{name} has visible pixels");
        assert!(shape.hot_x < shape.width && shape.hot_y < shape.height);
    }
    let mut t = open_cursor_tracker().unwrap();
    let s = t.poll().unwrap();
    println!("cursor state: {s:?}");
    if s.visible {
        let img = t
            .image(s.shape_id)
            .unwrap()
            .expect("image of the current cursor");
        assert_eq!(img.id, s.shape_id);
    }
}

#[cfg(feature = "openh264")]
#[test]
fn windows_mf_software_encoder_roundtrip() {
    let cfg = EncoderConfig {
        width: 640,
        height: 360,
        fps: 30,
        bitrate_bps: 4_000_000,
        hardware: false,
    };
    let mut enc = match super::encoder::MfEncoder::new(&cfg, false) {
        Ok(e) => e,
        Err(e) => {
            println!("SKIP: no Media Foundation software H.264 encoder: {e}");
            return;
        }
    };
    println!("MFT: {} async={}", enc.friendly, enc.is_async());
    let start = Instant::now();
    let sizes = crate::openh264_codec::tests::roundtrip(&mut enc, 640, 360, 30, &[12]);
    println!("30 frames in {:.2?}: {sizes:?}", start.elapsed());
    assert!(sizes.len() >= 28, "almost every frame comes out right away");
    assert!(sizes[0].0);

    let mut enc = super::encoder::MfEncoder::new(&cfg, false).unwrap();
    let px = crate::openh264_codec::tests::screen_frame(640, 360, 0);
    let out = enc
        .encode(
            &crate::openh264_codec::tests::frame_ref(&px, 640, 360),
            false,
        )
        .unwrap()
        .unwrap();
    let sps = h264::parse_sps(h264::find_nal(&out.data, 7).unwrap()).unwrap();
    println!("MFT SPS: {sps:?}");
    assert_eq!(
        sps.profile_idc, 66,
        "constrained baseline, decodable by the OpenH264 fallback"
    );
    assert_eq!((sps.width, sps.height), (640, 360));
}

#[cfg(feature = "openh264")]
#[test]
fn windows_open_encoder_works_without_gpu_encoder() {
    let cfg = EncoderConfig {
        width: 1280,
        height: 720,
        fps: 30,
        bitrate_bps: 3_000_000,
        hardware: true,
    };
    let mut enc = open_encoder(&cfg).unwrap();
    println!("open_encoder(hardware) -> {}", enc.name());
    let sizes = crate::openh264_codec::tests::roundtrip(enc.as_mut(), 1280, 720, 5, &[3]);
    assert!(sizes[0].0);
}

#[test]
fn windows_capture_draws_cursor_when_asked() {
    let _g = lock();
    let d = primary();
    let rect = RECT {
        left: d.x + 100,
        top: d.y + 100,
        right: d.x + 400,
        bottom: d.y + 400,
    };
    ANIMATE.store(false, Ordering::Relaxed);
    COLOR.store(0x00FF00, Ordering::Relaxed);
    let _win = TestWindow::show(rect);
    let mut inj = open_injector().unwrap();
    inj.mouse_move(&d, 250.0 / d.width as f32, 250.0 / d.height as f32)
        .unwrap();
    std::thread::sleep(Duration::from_millis(100));
    let state = open_cursor_tracker().unwrap().poll().unwrap();
    if !state.visible {
        println!("SKIP: no visible cursor on this machine ({state:?})");
        return;
    }
    let opts = CaptureOptions {
        display: d.id,
        max_width: 0,
        fps: 0,
        show_cursor: true,
    };
    let Ok(mut cap) = DxgiCapturer::new(&opts) else {
        return;
    };
    let (w, _, px) = grab(&mut cap, Duration::from_secs(3)).expect("frame");
    assert_eq!(
        &px[(350 * w as usize + 350) * 4..][..4],
        &[0, 255, 0, 255],
        "window away from the cursor"
    );
    let differs = (250..266)
        .flat_map(|y| (250..266).map(move |x| (x, y)))
        .filter(|&(x, y)| px[(y * w as usize + x) * 4..][..3] != [0, 255, 0])
        .count();
    println!("{differs} cursor pixels drawn over the green window");
    assert!(differs > 10);
}

fn modes(gdi: &str) -> Vec<(u32, u32)> {
    use ::windows::Win32::Graphics::Gdi::{
        DEVMODEW, ENUM_DISPLAY_SETTINGS_MODE, EnumDisplaySettingsW,
    };
    let name: Vec<u16> = gdi.encode_utf16().chain([0]).collect();
    let mut out = Vec::new();
    for i in 0.. {
        let mut dm = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        if !unsafe {
            EnumDisplaySettingsW(
                ::windows::core::PCWSTR(name.as_ptr()),
                ENUM_DISPLAY_SETTINGS_MODE(i),
                &mut dm,
            )
        }
        .as_bool()
        {
            break;
        }
        if dm.dmBitsPerPel == 32 && !out.contains(&(dm.dmPelsWidth, dm.dmPelsHeight)) {
            out.push((dm.dmPelsWidth, dm.dmPelsHeight));
        }
    }
    out
}

fn set_mode(gdi: &str, size: Option<(u32, u32)>) -> bool {
    use ::windows::Win32::Graphics::Gdi::{
        CDS_FULLSCREEN, CDS_TYPE, ChangeDisplaySettingsExW, DEVMODEW, DISP_CHANGE_SUCCESSFUL,
        DM_PELSHEIGHT, DM_PELSWIDTH,
    };
    let name: Vec<u16> = gdi.encode_utf16().chain([0]).collect();
    let r = unsafe {
        match size {
            Some((w, h)) => {
                let dm = DEVMODEW {
                    dmSize: size_of::<DEVMODEW>() as u16,
                    dmFields: DM_PELSWIDTH | DM_PELSHEIGHT,
                    dmPelsWidth: w,
                    dmPelsHeight: h,
                    ..Default::default()
                };
                ChangeDisplaySettingsExW(
                    ::windows::core::PCWSTR(name.as_ptr()),
                    Some(&dm),
                    None,
                    CDS_FULLSCREEN,
                    None,
                )
            }
            None => ChangeDisplaySettingsExW(
                ::windows::core::PCWSTR(name.as_ptr()),
                None,
                None,
                CDS_TYPE(0),
                None,
            ),
        }
    };
    r == DISP_CHANGE_SUCCESSFUL
}

/// Changes the resolution while capturing; the capturer must follow. Changes machine state: run explicitly.
#[test]
#[ignore]
fn windows_resolution_change_is_followed() {
    let _g = lock();
    let mon = super::display::find(0).unwrap();
    let all = modes(&mon.gdi_name);
    println!("modes of {}: {all:?}", mon.gdi_name);
    let start = (mon.info.width, mon.info.height);
    let Some(&other) = all.iter().find(|m| **m != start && m.0 >= 800) else {
        println!("SKIP: only one display mode");
        return;
    };
    let Some(mut cap) = open(0) else { return };
    let _ = grab(&mut cap, Duration::from_secs(2)).expect("frame before");
    assert!(set_mode(&mon.gdi_name, Some(other)), "switch to {other:?}");
    let end = Instant::now() + Duration::from_secs(10);
    let mut sizes = Vec::new();
    let mut seen = None;
    while Instant::now() < end {
        match cap.next(Duration::from_millis(200)) {
            Ok(Captured::Frame(f)) => {
                sizes.push((f.width, f.height));
                if (f.width, f.height) == (other.0 & !1, other.1 & !1) {
                    seen = Some(cap.size());
                    break;
                }
            }
            Ok(_) => {}
            Err(e) => {
                set_mode(&mon.gdi_name, None);
                panic!("capture failed after the mode switch: {e}");
            }
        }
    }
    let listed = displays().unwrap()[0].clone();
    set_mode(&mon.gdi_name, None);
    println!(
        "frame sizes after switching to {other:?}: {sizes:?}; displays() then said {}x{}",
        listed.width, listed.height
    );
    assert_eq!(seen, Some((other.0 & !1, other.1 & !1)));
    assert_eq!((listed.width, listed.height), other);
    let back = grab(&mut cap, Duration::from_secs(10)).expect("frame after restoring");
    assert_eq!((back.0, back.1), (start.0 & !1, start.1 & !1));
}

/// Capture cost at 1920x1080 when the display can be switched to it. Changes machine state: run explicitly.
#[test]
#[ignore]
fn windows_capture_timing_1080p() {
    let mon = super::display::find(0).unwrap();
    if (mon.info.width, mon.info.height) != (1920, 1080) {
        if !modes(&mon.gdi_name).contains(&(1920, 1080))
            || !set_mode(&mon.gdi_name, Some((1920, 1080)))
        {
            println!("SKIP: 1920x1080 not available");
            return;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    windows_capture_timing();
    set_mode(&mon.gdi_name, None);
}

/// Locks the session: the capturer has to keep answering (Timeout) instead of failing. Leaves the session locked,
/// so CI runs it last.
#[test]
#[ignore]
fn windows_lock_screen_keeps_capturer_alive() {
    let Some(mut cap) = open(0) else { return };
    let _ = grab(&mut cap, Duration::from_secs(2));
    let status = std::process::Command::new("rundll32.exe")
        .args(["user32.dll,LockWorkStation"])
        .status()
        .unwrap();
    println!("LockWorkStation: {status}");
    let mut seen = Vec::new();
    let end = Instant::now() + Duration::from_secs(6);
    while Instant::now() < end {
        let r = match cap.next(Duration::from_millis(200)) {
            Ok(Captured::Frame(_)) => "frame",
            Ok(Captured::Unchanged) => "unchanged",
            Ok(Captured::Timeout) => "timeout",
            Err(e) => panic!("capture error on the lock screen: {e}"),
        };
        if seen.last() != Some(&r) {
            seen.push(r);
        }
    }
    println!("capture results while locked: {seen:?}");
    let mut inj = open_injector().unwrap();
    let r = inj.mouse_move(&primary(), 0.5, 0.5);
    println!("mouse move on the lock screen: {r:?}");
    let c = open_cursor_tracker().unwrap().poll();
    println!("cursor on the lock screen: {c:?}");
    assert!(c.is_ok());
}

/// Where the time of one DXGI frame goes (and what GDI BitBlt costs for comparison) on this machine.
#[test]
#[ignore]
fn windows_capture_breakdown() {
    use ::windows::Win32::Graphics::Direct3D11::*;
    use ::windows::Win32::Graphics::Dxgi::*;
    use ::windows::Win32::Graphics::Gdi::*;
    use ::windows::core::Interface;

    let _g = lock();
    let _dpi = super::DpiScope::enter();
    let mon = super::display::find(0).unwrap();
    let d = mon.info.clone();
    ANIMATE.store(true, Ordering::Relaxed);
    let _win = TestWindow::show(RECT {
        left: d.x,
        top: d.y,
        right: d.x + d.width as i32,
        bottom: d.y + d.height as i32,
    });
    let dev = super::capture::open_device(&mon.gdi_name).unwrap();
    let staging = super::capture::staging(&dev.device, d.width, d.height).unwrap();
    let dup = unsafe { dev.output.DuplicateOutput(&dev.device) }.unwrap();
    for map_first in [false, true] {
        let (mut wait, mut copy, mut release, mut map) = (
            Duration::ZERO,
            Duration::ZERO,
            Duration::ZERO,
            Duration::ZERO,
        );
        let mut n = 0u32;
        for _ in 0..40 {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut res = None;
            let t0 = Instant::now();
            if unsafe { dup.AcquireNextFrame(500, &mut info, &mut res) }.is_err() {
                continue;
            }
            let t1 = Instant::now();
            let tex: ID3D11Texture2D = res.unwrap().cast().unwrap();
            unsafe { dev.ctx.CopyResource(&staging, &tex) };
            let t2 = Instant::now();
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            let (t3, t4);
            if map_first {
                unsafe {
                    dev.ctx
                        .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut m))
                        .unwrap()
                };
                t3 = Instant::now();
                drop(tex);
                unsafe { dup.ReleaseFrame().unwrap() };
                t4 = Instant::now();
                map += t3 - t2;
                release += t4 - t3;
            } else {
                drop(tex);
                unsafe { dup.ReleaseFrame().unwrap() };
                t3 = Instant::now();
                unsafe {
                    dev.ctx
                        .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut m))
                        .unwrap()
                };
                t4 = Instant::now();
                release += t3 - t2;
                map += t4 - t3;
            }
            unsafe { dev.ctx.Unmap(&staging, 0) };
            if n == 0 {
                (map, release) = (Duration::ZERO, Duration::ZERO);
            } else {
                wait += t1 - t0;
                copy += t2 - t1;
            }
            n += 1;
        }
        let k = (n - 1).max(1);
        println!(
            "DXGI {}x{} ({}) over {k} frames: acquire wait {:.2?}, CopyResource {:.2?}, ReleaseFrame {:.2?}, Map {:.2?}",
            d.width,
            d.height,
            if map_first {
                "map, then release"
            } else {
                "release, then map"
            },
            wait / k,
            copy / k,
            release / k,
            map / k
        );
    }
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: d.width as i32,
                biHeight: -(d.height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let dib = CreateDIBSection(Some(mem), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
        let old = SelectObject(mem, HGDIOBJ(dib.0));
        let t = Instant::now();
        for _ in 0..30 {
            BitBlt(
                mem,
                0,
                0,
                d.width as i32,
                d.height as i32,
                Some(screen),
                d.x,
                d.y,
                SRCCOPY,
            )
            .unwrap();
        }
        println!(
            "GDI BitBlt {}x{}: {:.2?} per frame",
            d.width,
            d.height,
            t.elapsed() / 30
        );
        SelectObject(mem, old);
        let _ = DeleteObject(HGDIOBJ(dib.0));
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
    }
    ANIMATE.store(false, Ordering::Relaxed);
}

#[test]
fn windows_secure_attention_needs_the_service() {
    match open_injector().unwrap().secure_attention() {
        Err(MediaError::Unsupported(msg)) => println!("secure attention: {msg}"),
        other => println!("secure attention as this user: {other:?}"),
    }
}
