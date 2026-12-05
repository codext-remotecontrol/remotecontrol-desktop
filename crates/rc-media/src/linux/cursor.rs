//! Cursor through XFixes: shape changes arrive as CursorNotify events, the image is premultiplied ARGB.

use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xfixes::{ConnectionExt as _, CursorNotifyMask};
use x11rb::protocol::xproto::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

use super::{connect, has_extension, root, x_err};
use crate::*;

pub struct X11Cursor {
    conn: RustConnection,
    root: u32,
    serial: u32,
    pos: (i32, i32),
}

impl X11Cursor {
    pub fn new() -> Result<Self> {
        let (conn, screen) = connect()?;
        if !has_extension(&conn, b"XFIXES") {
            return Err(MediaError::Unsupported(
                "the X server has no XFIXES extension",
            ));
        }
        conn.xfixes_query_version(4, 0)
            .map_err(|e| x_err("XFixesQueryVersion", e))?
            .reply()
            .map_err(|e| x_err("XFixesQueryVersion", e))?;
        let root = root(&conn, screen);
        conn.xfixes_select_cursor_input(root, CursorNotifyMask::DISPLAY_CURSOR)
            .map_err(|e| x_err("XFixesSelectCursorInput", e))?;
        conn.flush().map_err(|e| x_err("flush", e))?;
        let serial = conn
            .xfixes_get_cursor_image()
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.cursor_serial)
            .unwrap_or(0);
        Ok(Self {
            conn,
            root,
            serial,
            pos: (0, 0),
        })
    }
}

/// Premultiplied ARGB (one u32 per pixel) -> straight RGBA bytes.
pub(super) fn to_rgba(argb: &[u32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(argb.len() * 4);
    for &p in argb {
        let a = p >> 24;
        let un = |c: u32| (c * 255 + a / 2).checked_div(a).unwrap_or(0).min(255) as u8;
        out.extend_from_slice(&[
            un((p >> 16) & 0xff),
            un((p >> 8) & 0xff),
            un(p & 0xff),
            a as u8,
        ]);
    }
    out
}

impl CursorTracker for X11Cursor {
    fn poll(&mut self) -> Result<CursorState> {
        while let Some(ev) = self
            .conn
            .poll_for_event()
            .map_err(|e| x_err("X11 connection", e))?
        {
            if let Event::XfixesCursorNotify(n) = ev {
                self.serial = n.cursor_serial;
            }
        }
        let p = self
            .conn
            .query_pointer(self.root)
            .map_err(|e| x_err("QueryPointer", e))?
            .reply()
            .map_err(|e| x_err("QueryPointer", e))?;
        if p.same_screen {
            self.pos = (p.root_x as i32, p.root_y as i32);
        }
        Ok(CursorState {
            x: self.pos.0,
            y: self.pos.1,
            visible: p.same_screen,
            shape_id: self.serial as u64,
        })
    }

    fn image(&mut self, id: u64) -> Result<Option<CursorImage>> {
        let r = self
            .conn
            .xfixes_get_cursor_image()
            .map_err(|e| x_err("XFixesGetCursorImage", e))?
            .reply()
            .map_err(|e| x_err("XFixesGetCursorImage", e))?;
        self.serial = r.cursor_serial;
        if r.cursor_serial as u64 != id || r.width == 0 || r.height == 0 {
            return Ok(None);
        }
        Ok(Some(CursorImage {
            id,
            width: r.width,
            height: r.height,
            hot_x: r.xhot.min(r.width - 1),
            hot_y: r.yhot.min(r.height - 1),
            rgba: to_rgba(&r.cursor_image),
        }))
    }
}

#[cfg(test)]
mod unit {
    #[test]
    fn linux_cursor_unpremultiplies() {
        let px = super::to_rgba(&[0xff10_2030, 0x8040_2000, 0x0000_0000, 0x80ff_ffff]);
        assert_eq!(&px[0..4], &[0x10, 0x20, 0x30, 0xff]);
        assert_eq!(&px[4..8], &[0x80, 0x40, 0x00, 0x80]);
        assert_eq!(&px[8..12], &[0, 0, 0, 0]);
        assert_eq!(&px[12..16], &[255, 255, 255, 0x80]);
    }
}
