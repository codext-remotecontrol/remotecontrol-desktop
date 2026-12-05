//! Cursor position and image: GetCursorInfo, GetIconInfo and GetDIBits. Monochrome and XOR cursors (I-beam in
//! many themes) have no RGBA equivalent; inverted pixels become black with a white outline so they stay visible on
//! any background.

use std::collections::HashMap;

use ::windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDIBits, GetObjectW, HBITMAP, HDC, HGDIOBJ,
};
use ::windows::Win32::UI::WindowsAndMessaging::{
    CURSOR_SHOWING, CURSORINFO, GetCursorInfo, GetIconInfo, HCURSOR, HICON, ICONINFO,
};

use super::{DpiScope, fnv1a};
use crate::*;

pub(super) struct Shape {
    pub id: u64,
    pub width: u16,
    pub height: u16,
    pub hot_x: u16,
    pub hot_y: u16,
    pub rgba: Vec<u8>,
}

pub struct WinCursor {
    last_handle: isize,
    current: u64,
    shapes: HashMap<isize, Shape>,
    last_pos: (i32, i32),
}

// SAFETY: cursor handles are process-independent values; the cache is only touched through `&mut self`.
unsafe impl Send for WinCursor {}

impl Default for WinCursor {
    fn default() -> Self {
        Self::new()
    }
}

impl WinCursor {
    pub fn new() -> Self {
        Self {
            last_handle: 0,
            current: 0,
            shapes: HashMap::new(),
            last_pos: (0, 0),
        }
    }
}

impl CursorTracker for WinCursor {
    fn poll(&mut self) -> Result<CursorState> {
        let _dpi = DpiScope::enter();
        let mut ci = CURSORINFO {
            cbSize: size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetCursorInfo(&mut ci) }.is_err() {
            // Secure desktop or no interactive session: nothing to show.
            return Ok(CursorState {
                x: self.last_pos.0,
                y: self.last_pos.1,
                visible: false,
                shape_id: self.current,
            });
        }
        self.last_pos = (ci.ptScreenPos.x, ci.ptScreenPos.y);
        let handle = ci.hCursor.0 as isize;
        let showing = ci.flags.0 & CURSOR_SHOWING.0 != 0 && handle != 0;
        if showing && handle != self.last_handle {
            self.last_handle = handle;
            if !self.shapes.contains_key(&handle) {
                match read_cursor(ci.hCursor) {
                    Ok(shape) => {
                        if self.shapes.len() >= 64 {
                            self.shapes.clear();
                        }
                        self.shapes.insert(handle, shape);
                    }
                    Err(e) => tracing::debug!("cursor image: {e}"),
                }
            }
            if let Some(s) = self.shapes.get(&handle) {
                self.current = s.id;
            }
        }
        Ok(CursorState {
            x: ci.ptScreenPos.x,
            y: ci.ptScreenPos.y,
            visible: showing,
            shape_id: self.current,
        })
    }

    fn image(&mut self, id: u64) -> Result<Option<CursorImage>> {
        Ok(self
            .shapes
            .values()
            .find(|s| s.id == id)
            .map(|s| CursorImage {
                id: s.id,
                width: s.width,
                height: s.height,
                hot_x: s.hot_x,
                hot_y: s.hot_y,
                rgba: s.rgba.clone(),
            }))
    }
}

struct Dc(HDC);

impl Drop for Dc {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.0);
        }
    }
}

struct Bitmap(HBITMAP);

impl Drop for Bitmap {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(self.0.0));
            }
        }
    }
}

fn bitmap_size(hbm: HBITMAP) -> Option<(usize, usize)> {
    let mut bm = BITMAP::default();
    let n = unsafe {
        GetObjectW(
            HGDIOBJ(hbm.0),
            size_of::<BITMAP>() as i32,
            Some((&mut bm as *mut BITMAP).cast()),
        )
    };
    (n > 0 && bm.bmWidth > 0 && bm.bmHeight > 0)
        .then_some((bm.bmWidth as usize, bm.bmHeight as usize))
}

/// 32 bit top-down BGRA copy of a bitmap (monochrome bitmaps come out as black / white).
fn dib_bits(dc: HDC, hbm: HBITMAP, w: usize, h: usize) -> Option<Vec<u8>> {
    let mut bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w as i32,
            biHeight: -(h as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut buf = vec![0u8; w * h * 4];
    let n = unsafe {
        GetDIBits(
            dc,
            hbm,
            0,
            h as u32,
            Some(buf.as_mut_ptr().cast()),
            &mut bmi,
            DIB_RGB_COLORS,
        )
    };
    (n as usize == h).then_some(buf)
}

pub(super) fn read_cursor(cursor: HCURSOR) -> Result<Shape> {
    let mut info = ICONINFO::default();
    unsafe { GetIconInfo(HICON(cursor.0), &mut info) }
        .map_err(|e| super::win_err("GetIconInfo", e))?;
    let mask = Bitmap(info.hbmMask);
    let color = Bitmap(info.hbmColor);
    let dc = Dc(unsafe { CreateCompatibleDC(None) });
    let fail = || MediaError::Other(anyhow::anyhow!("cursor bitmap"));
    let (rgba, w, h) = if !color.0.is_invalid() {
        let (w, h) = bitmap_size(color.0).ok_or_else(fail)?;
        let c = dib_bits(dc.0, color.0, w, h).ok_or_else(fail)?;
        let m = if mask.0.is_invalid() {
            None
        } else {
            dib_bits(dc.0, mask.0, w, h)
        };
        (compose(Some(&c), m.as_deref(), w, h), w, h)
    } else {
        let (w, h2) = bitmap_size(mask.0).ok_or_else(fail)?;
        let m = dib_bits(dc.0, mask.0, w, h2).ok_or_else(fail)?;
        let h = h2 / 2;
        (compose(None, Some(&m), w, h), w, h)
    };
    let (w, h) = (
        w.min(u16::MAX as usize) as u16,
        h.min(u16::MAX as usize) as u16,
    );
    let (hot_x, hot_y) = (
        info.xHotspot.min(w as u32) as u16,
        info.yHotspot.min(h as u32) as u16,
    );
    let id = shape_id(w, h, hot_x, hot_y, &rgba);
    Ok(Shape {
        id,
        width: w,
        height: h,
        hot_x,
        hot_y,
        rgba,
    })
}

/// Content hash; kept below 2^53 so the id survives a trip through JavaScript numbers.
pub(super) fn shape_id(w: u16, h: u16, hot_x: u16, hot_y: u16, rgba: &[u8]) -> u64 {
    let head = [
        w.to_le_bytes(),
        h.to_le_bytes(),
        hot_x.to_le_bytes(),
        hot_y.to_le_bytes(),
    ]
    .concat();
    (fnv1a(head.into_iter().chain(rgba.iter().copied())) & ((1 << 53) - 1)).max(1)
}

/// Builds straight RGBA from a cursor's color bitmap (BGRA, alpha may be all zero) and/or its masks (32 bit
/// black/white; for monochrome cursors AND mask rows followed by XOR mask rows).
pub(super) fn compose(color: Option<&[u8]>, mask: Option<&[u8]>, w: usize, h: usize) -> Vec<u8> {
    let n = w * h;
    let mut out = vec![0u8; n * 4];
    let mut invert = vec![false; n];
    let bit = |m: &[u8], i: usize| m[i * 4] != 0;
    match color {
        Some(c) => {
            let has_alpha = c.as_chunks::<4>().0.iter().any(|p| p[3] != 0);
            for i in 0..n {
                let (b, g, r, a) = (c[i * 4], c[i * 4 + 1], c[i * 4 + 2], c[i * 4 + 3]);
                let px = &mut out[i * 4..i * 4 + 4];
                if has_alpha {
                    px.copy_from_slice(&[r, g, b, a]);
                } else if !mask.is_some_and(|m| bit(m, i)) {
                    px.copy_from_slice(&[r, g, b, 255]);
                } else if r | g | b != 0 {
                    invert[i] = true;
                }
            }
        }
        None => {
            let m = mask.unwrap_or(&[]);
            for i in 0..n.min(m.len() / 8) {
                let px = &mut out[i * 4..i * 4 + 4];
                match (bit(m, i), bit(m, n + i)) {
                    (false, false) => px.copy_from_slice(&[0, 0, 0, 255]),
                    (false, true) => px.copy_from_slice(&[255, 255, 255, 255]),
                    (true, false) => {}
                    (true, true) => invert[i] = true,
                }
            }
        }
    }
    if invert.iter().any(|&v| v) {
        for i in 0..n {
            if invert[i] {
                out[i * 4..i * 4 + 4].copy_from_slice(&[0, 0, 0, 255]);
            }
        }
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                if out[i * 4 + 3] != 0 {
                    continue;
                }
                let near = (y.saturating_sub(1)..=(y + 1).min(h - 1)).any(|yy| {
                    (x.saturating_sub(1)..=(x + 1).min(w - 1)).any(|xx| invert[yy * w + xx])
                });
                if near {
                    out[i * 4..i * 4 + 4].copy_from_slice(&[255, 255, 255, 255]);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod unit {
    use super::*;

    fn px(v: u8) -> [u8; 4] {
        [v, v, v, 0]
    }

    #[test]
    fn windows_cursor_monochrome_masks() {
        // 3x1: black, white, transparent; then a row with one inverted pixel in the middle.
        let (w, h) = (3, 2);
        let and = [px(0), px(0), px(255), px(255), px(255), px(255)].concat();
        let xor = [px(0), px(255), px(0), px(0), px(255), px(0)].concat();
        let mask = [and, xor].concat();
        let out = compose(None, Some(&mask), w, h);
        assert_eq!(&out[0..4], &[0, 0, 0, 255]);
        assert_eq!(&out[4..8], &[255, 255, 255, 255]);
        // Transparent but next to the inverted pixel: outline.
        assert_eq!(&out[8..12], &[255, 255, 255, 255]);
        assert_eq!(&out[16..20], &[0, 0, 0, 255]);
        assert_eq!(&out[12..16], &[255, 255, 255, 255]);
    }

    #[test]
    fn windows_cursor_color_with_alpha_is_straight() {
        let color = [[10, 20, 30, 128], [0, 0, 0, 0]].concat();
        let out = compose(Some(&color), None, 2, 1);
        assert_eq!(&out[0..4], &[30, 20, 10, 128]);
        assert_eq!(&out[4..8], &[0, 0, 0, 0]);
    }

    #[test]
    fn windows_cursor_color_without_alpha_uses_mask() {
        let color = [[10, 20, 30, 0], [0, 0, 0, 0], [9, 9, 9, 0]].concat();
        let mask = [px(0), px(255), px(255)].concat();
        let out = compose(Some(&color), Some(&mask), 3, 1);
        assert_eq!(&out[0..4], &[30, 20, 10, 255]);
        assert_eq!(&out[8..12], &[0, 0, 0, 255]);
        assert_eq!(&out[4..8], &[255, 255, 255, 255]);
    }

    #[test]
    fn windows_cursor_ids_fit_javascript() {
        let id = shape_id(32, 32, 1, 1, &[1, 2, 3, 4]);
        assert!(id > 0 && id < (1 << 53));
        assert_ne!(id, shape_id(32, 32, 1, 2, &[1, 2, 3, 4]));
    }
}
