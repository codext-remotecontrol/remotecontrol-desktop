//! Monitors from RandR 1.5 (one per active monitor; falls back to the whole screen).

use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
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
    let root = root(conn, screen);
    let scr = &conn.setup().roots[screen];
    let scale = xft_scale(conn, root);
    let mut out: Vec<DisplayInfo> = Vec::new();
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
            out.push(DisplayInfo {
                id: 0,
                name,
                width: m.width as u32,
                height: m.height as u32,
                scale,
                x: m.x as i32,
                y: m.y as i32,
                primary: m.primary,
            });
        }
    }
    if out.is_empty() {
        out.push(DisplayInfo {
            id: 0,
            name: "Screen".into(),
            width: scr.width_in_pixels as u32,
            height: scr.height_in_pixels as u32,
            scale,
            x: 0,
            y: 0,
            primary: true,
        });
    }
    out.sort_by_key(|m| (!m.primary, m.x, m.y));
    if !out.iter().any(|m| m.primary) {
        out[0].primary = true;
    }
    let mut ids: Vec<u32> = Vec::new();
    for m in &mut out {
        let mut id = (fnv1a(m.name.as_bytes()) as u32).max(1);
        while ids.contains(&id) {
            id = id.wrapping_add(1).max(1);
        }
        ids.push(id);
        m.id = id;
    }
    Ok(out)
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
