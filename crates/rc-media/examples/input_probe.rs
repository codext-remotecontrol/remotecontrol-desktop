//! Proves input injection and cursor tracking: moves the pointer 40 px and back, holds Shift for a moment, and reads
//! everything back through the cursor tracker / the system's key state.
//!
//! `cargo run --release -p rc-media --example input_probe` (needs the Accessibility permission on macOS).

use std::thread::sleep;
use std::time::{Duration, Instant};

use rc_media::*;

fn main() -> Result<()> {
    let access = permission(PermissionKind::Accessibility);
    println!("accessibility: {access:?}");
    if access == PermissionState::Denied {
        println!("input injection needs the Accessibility permission; grant it and run again");
        return Ok(());
    }

    let displays = displays()?;
    let mut cursor = open_cursor_tracker()?;
    let mut input = open_injector()?;

    let t = Instant::now();
    let mut start = cursor.poll()?;
    println!("first cursor poll: {:.2} ms (renders the shape)", t.elapsed().as_secs_f64() * 1000.0);
    let t = Instant::now();
    let polls = 1000;
    for _ in 1..polls {
        start = cursor.poll()?;
    }
    println!(
        "cursor poll: {:.1} us each (shape re-rendered only when the cursor seed changes)",
        t.elapsed().as_secs_f64() * 1e6 / polls as f64
    );
    println!("cursor now: {start:?}");
    if let Some(img) = cursor.image(start.shape_id)? {
        println!("cursor shape: {}x{} hot spot ({}, {})", img.width, img.height, img.hot_x, img.hot_y);
    }

    let d = displays
        .iter()
        .find(|d| start.x >= d.x && start.x < d.x + d.width as i32 && start.y >= d.y && start.y < d.y + d.height as i32)
        .unwrap_or(&displays[0]);
    let norm = |x: i32, y: i32| ((x - d.x) as f32 / d.width as f32, (y - d.y) as f32 / d.height as f32);
    let dx = if start.x - d.x > d.width as i32 / 2 { -40 } else { 40 };
    let target = (start.x + dx, start.y);

    let (nx, ny) = norm(target.0, target.1);
    let t = Instant::now();
    input.mouse_move(d, nx, ny)?;
    let mut moved = cursor.poll()?;
    while (moved.x, moved.y) != target && t.elapsed() < Duration::from_millis(500) {
        sleep(Duration::from_millis(1));
        moved = cursor.poll()?;
    }
    let latency = t.elapsed();
    let (ox, oy) = norm(start.x, start.y);
    input.mouse_move(d, ox, oy)?;
    sleep(Duration::from_millis(30));
    let back = cursor.poll()?;
    let ok_move = (moved.x - target.0).abs() <= 1 && (moved.y - target.1).abs() <= 1;
    println!(
        "mouse move to {target:?}: cursor at ({}, {}) after {:.1} ms -> {}; moved back to ({}, {})",
        moved.x,
        moved.y,
        latency.as_secs_f64() * 1000.0,
        if ok_move { "OK" } else { "MISMATCH" },
        back.x,
        back.y
    );

    #[cfg(target_os = "macos")]
    let ok_key = {
        use objc2_core_graphics::{CGEventSource, CGEventSourceStateID};
        let state = || CGEventSource::key_state(CGEventSourceStateID::HIDSystemState, 0x38);
        let wait_for = |want: bool| {
            let t = Instant::now();
            while state() != want && t.elapsed() < Duration::from_millis(200) {
                sleep(Duration::from_millis(1));
            }
            state() == want
        };
        input.key("ShiftLeft", true)?;
        let down = wait_for(true);
        input.release_all()?;
        let up = wait_for(false);
        println!("ShiftLeft down seen: {down}, released by release_all: {up}");
        down && up
    };
    #[cfg(not(target_os = "macos"))]
    let ok_key = true;

    if !(ok_move && ok_key) {
        return Err(MediaError::Other(anyhow::anyhow!("input probe failed")));
    }
    println!("input injection and cursor tracking work");
    Ok(())
}
