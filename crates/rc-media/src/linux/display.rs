//! Monitors from RandR 1.5 (one per active monitor; falls back to the whole screen).

use x11rb::connection::Connection;
use x11rb::protocol::randr::{ConnectionExt as _, ModeFlag};
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};
use x11rb::rust_connection::RustConnection;

use super::{fnv1a, has_extension, root, x_err};
use crate::*;

/// `Xft.dpi / 96` from the root window's resource database, the scale desktops apply on X11.
fn xft_scale(conn: &RustConnection, root: u32) -> f32 {
    let Some(reply) = conn
        .get_property(
            false,
            root,
            AtomEnum::RESOURCE_MANAGER,
            AtomEnum::STRING,
            0,
            1 << 16,
        )
        .ok()
        .and_then(|c| c.reply().ok())
    else {
        return 1.0;
    };
    let text = String::from_utf8_lossy(&reply.value);
    text.lines()
        .find_map(|l| l.strip_prefix("Xft.dpi:"))
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|d| *d >= 48.0)
        .map(|d| (d / 96.0).max(1.0))
        .unwrap_or(1.0)
}

pub fn monitors(conn: &RustConnection, screen: usize) -> Result<Vec<DisplayInfo>> {
    Ok(monitors_with_outputs(conn, screen)?.into_iter().map(|(m, _)| m).collect())
}

/// Monitors with their RandR outputs (none for the whole-screen fallback).
fn monitors_with_outputs(conn: &RustConnection, screen: usize) -> Result<Vec<(DisplayInfo, Vec<u32>)>> {
    let root = root(conn, screen);
    let scr = &conn.setup().roots[screen];
    let scale = xft_scale(conn, root);
    let mut out: Vec<(DisplayInfo, Vec<u32>)> = Vec::new();
    let randr15 = has_extension(conn, b"RANDR")
        && conn
            .randr_query_version(1, 5)
            .ok()
            .and_then(|c| c.reply().ok())
            .is_some_and(|v| v.major_version > 1 || v.minor_version >= 5);
    if randr15 {
        let reply = conn
            .randr_get_monitors(root, true)
            .map_err(|e| x_err("RRGetMonitors", e))?
            .reply()
            .map_err(|e| x_err("RRGetMonitors", e))?;
        for m in reply.monitors {
            if m.width == 0 || m.height == 0 {
                continue;
            }
            let name = conn
                .get_atom_name(m.name)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| String::from_utf8_lossy(&r.name).into_owned())
                .unwrap_or_else(|| format!("Monitor {}", out.len() + 1));
            let info = DisplayInfo {
                id: 0,
                name,
                width: m.width as u32,
                height: m.height as u32,
                scale,
                x: m.x as i32,
                y: m.y as i32,
                primary: m.primary,
            };
            out.push((info, m.outputs));
        }
    }
    if out.is_empty() {
        let info = DisplayInfo {
            id: 0,
            name: "Screen".into(),
            width: scr.width_in_pixels as u32,
            height: scr.height_in_pixels as u32,
            scale,
            x: 0,
            y: 0,
            primary: true,
        };
        out.push((info, Vec::new()));
    }
    out.sort_by_key(|(m, _)| (!m.primary, m.x, m.y));
    if !out.iter().any(|(m, _)| m.primary) {
        out[0].0.primary = true;
    }
    let mut ids: Vec<u32> = Vec::new();
    for (m, _) in &mut out {
        let mut id = (fnv1a(m.name.as_bytes()) as u32).max(1);
        while ids.contains(&id) {
            id = id.wrapping_add(1).max(1);
        }
        ids.push(id);
        m.id = id;
    }
    Ok(out)
}

/// Refresh rate in Hz of the mode on the first output of the monitor with `id` (0 = primary).
pub fn refresh_rate(conn: &RustConnection, screen: usize, id: u32) -> Option<u32> {
    let all = monitors_with_outputs(conn, screen).ok()?;
    let (_, outputs) = all.iter().find(|(m, _)| m.id == id || (id == 0 && m.primary))?;
    let crtc = conn.randr_get_output_info(*outputs.first()?, 0).ok()?.reply().ok()?.crtc;
    if crtc == 0 {
        return None;
    }
    let mode = conn.randr_get_crtc_info(crtc, 0).ok()?.reply().ok()?.mode;
    let res = conn.randr_get_screen_resources_current(root(conn, screen)).ok()?.reply().ok()?;
    let m = res.modes.iter().find(|m| m.id == mode)?;
    mode_refresh(m.dot_clock, m.htotal, m.vtotal, m.mode_flags)
}

/// Refresh rate of a mode line (like xrandr: interlaced modes count fields, double scan halves).
fn mode_refresh(dot_clock: u32, htotal: u16, vtotal: u16, flags: ModeFlag) -> Option<u32> {
    let mut lines = vtotal as f64;
    if flags.contains(ModeFlag::DOUBLE_SCAN) {
        lines *= 2.0;
    }
    if flags.contains(ModeFlag::INTERLACE) {
        lines /= 2.0;
    }
    let hz = dot_clock as f64 / (htotal as f64 * lines);
    (hz.is_finite() && hz >= 1.0).then(|| hz.round() as u32)
}

/// The monitor with `id`; 0 picks the primary one.
pub fn find(conn: &RustConnection, screen: usize, id: u32) -> Result<DisplayInfo> {
    let all = monitors(conn, screen)?;
    if id == 0 {
        return all.into_iter().next().ok_or(MediaError::NoDisplay(0));
    }
    all.into_iter()
        .find(|m| m.id == id)
        .ok_or(MediaError::NoDisplay(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_of_mode_lines() {
        // 1920x1080 at 60 Hz (CEA), 2560x1440 at 143.97 Hz, 1080i
        assert_eq!(mode_refresh(148_500_000, 2200, 1125, ModeFlag::default()), Some(60));
        assert_eq!(mode_refresh(586_590_000, 2720, 1498, ModeFlag::default()), Some(144));
        assert_eq!(mode_refresh(74_250_000, 2200, 1125, ModeFlag::INTERLACE), Some(60));
        assert_eq!(mode_refresh(0, 2200, 1125, ModeFlag::default()), None);
        assert_eq!(mode_refresh(148_500_000, 0, 0, ModeFlag::default()), None);
    }
}
