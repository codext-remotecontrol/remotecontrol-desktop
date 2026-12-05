//! Cursor position (CGEvent) and shape (`+[NSCursor currentSystemCursor]`).
//!
//! `currentSystemCursor` returns the cursor the window server currently shows, whichever app set it. It does not
//! need the main thread (objc2 marks NSCursor as thread-safe) nor a running NSApplication; every call runs in its own
//! autorelease pool so a polling background thread doesn't leak.
//!
//! Rendering the shape costs ~0.2 ms (a window server round trip), so `poll` only does it when the window server's
//! cursor seed (`CGSCurrentCursorSeed`, looked up at runtime, a few ns) changed, the display scale changed, or once a
//! second as a safety net. Without the seed it renders on every poll.

use std::ffi::{CStr, c_void};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use objc2::rc::autoreleasepool;
use objc2_app_kit::NSCursor;
use objc2_core_foundation::{CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGImageAlphaInfo, CGImageByteOrderInfo, CGMainDisplayID,
    kCGColorSpaceSRGB,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use super::Geometry;
use super::input::pointer_location;
use crate::*;

#[derive(Default)]
pub struct MacCursor {
    last: Option<CursorImage>,
    seed: Option<i32>,
    scale: f64,
    rendered_at: Option<Instant>,
    geometry: Option<(Geometry, Instant)>,
}

unsafe extern "C" {
    fn dlsym(handle: *mut c_void, symbol: *const std::ffi::c_char) -> *mut c_void;
}

type SeedFn = unsafe extern "C" fn() -> i32;

static CURSOR_SEED: LazyLock<Option<SeedFn>> = LazyLock::new(|| {
    const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;
    let name: &CStr = c"CGSCurrentCursorSeed";
    let f = unsafe { dlsym(RTLD_DEFAULT, name.as_ptr()) };
    // SAFETY: `int CGSCurrentCursorSeed(void)`, a stable (if private) CoreGraphics export since 10.x.
    (!f.is_null()).then(|| unsafe { std::mem::transmute::<*mut c_void, SeedFn>(f) })
});

/// A number that changes whenever the system cursor changes, when the OS exposes one.
pub fn cursor_seed() -> Option<i32> {
    CURSOR_SEED.map(|f| unsafe { f() })
}

/// Serializes AppKit cursor/image access between threads.
static APPKIT: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

/// Renders the current system cursor at `scale` pixels per point. RGBA straight alpha, hot spot in pixels.
pub fn current_cursor_image(scale: f64) -> Option<CursorImage> {
    let _guard = APPKIT.lock();
    autoreleasepool(|_| {
        #[allow(deprecated)]
        let cursor = NSCursor::currentSystemCursor()?;
        let image = cursor.image();
        let hot = cursor.hotSpot();
        let size = image.size();
        if !(size.width > 0.0 && size.height > 0.0) {
            return None;
        }
        let scale = scale.clamp(1.0, 4.0);
        let tw = ((size.width * scale).round() as usize).clamp(1, 512);
        let th = ((size.height * scale).round() as usize).clamp(1, 512);
        let mut rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(tw as f64, th as f64));
        let cg = unsafe { image.CGImageForProposedRect_context_hints(&mut rect, None, None) }?;
        let mut rgba = vec![0u8; tw * th * 4];
        let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))?;
        let info = CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::Order32Big.0;
        let ctx = unsafe { CGBitmapContextCreate(rgba.as_mut_ptr().cast(), tw, th, 8, tw * 4, Some(&space), info) }?;
        let dest = CGRect::new(NSPoint::new(0.0, 0.0), CGSize::new(tw as f64, th as f64));
        CGContext::draw_image(Some(&ctx), dest, Some(&cg));
        drop(ctx);
        for px in rgba.as_chunks_mut::<4>().0 {
            let a = px[3] as u32;
            if a != 0 && a != 255 {
                for c in &mut px[..3] {
                    *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        let sx = tw as f64 / size.width;
        let sy = th as f64 / size.height;
        let hot_x = ((hot.x * sx).round() as usize).min(tw - 1) as u16;
        let hot_y = ((hot.y * sy).round() as usize).min(th - 1) as u16;
        let mut h = DefaultHasher::new();
        (tw, th, hot_x, hot_y).hash(&mut h);
        rgba.hash(&mut h);
        let id = h.finish().max(1);
        Some(CursorImage { id, width: tw as u16, height: th as u16, hot_x, hot_y, rgba })
    })
}

impl MacCursor {
    pub fn new() -> Self {
        Self::default()
    }
}

impl CursorTracker for MacCursor {
    fn poll(&mut self) -> Result<CursorState> {
        let p = pointer_location();
        let now = Instant::now();
        let cached = self.geometry.filter(|(g, at)| {
            let b = g.bounds;
            now.duration_since(*at) < Duration::from_secs(2)
                && p.x >= b.origin.x
                && p.y >= b.origin.y
                && p.x < b.origin.x + b.size.width
                && p.y < b.origin.y + b.size.height
        });
        let g = match cached {
            Some((g, _)) => g,
            None => {
                let g = Geometry::at(p)
                    .or_else(|| Geometry::of(CGMainDisplayID()))
                    .ok_or_else(|| MediaError::Other(anyhow::anyhow!("no display")))?;
                self.geometry = Some((g, now));
                g
            }
        };
        let (x, y) = g.pixel_of(p);
        let seed = cursor_seed();
        let stale = self.last.is_none()
            || seed.is_none()
            || seed != self.seed
            || g.scale != self.scale
            || self.rendered_at.is_none_or(|t| now.duration_since(t) > Duration::from_secs(1));
        if stale {
            if let Some(img) = current_cursor_image(g.scale) {
                self.last = Some(img);
            }
            (self.seed, self.scale, self.rendered_at) = (seed, g.scale, Some(now));
        }
        let shape_id = self.last.as_ref().map_or(0, |c| c.id);
        let transparent = self.last.as_ref().is_some_and(|c| c.rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 0));
        #[allow(deprecated)]
        let visible = objc2_core_graphics::CGCursorIsVisible() && !transparent;
        Ok(CursorState { x, y, visible, shape_id })
    }

    fn image(&mut self, id: u64) -> Result<Option<CursorImage>> {
        Ok(self.last.as_ref().filter(|c| c.id == id).cloned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polls_position_and_shape_off_main_thread() {
        std::thread::spawn(|| {
            let mut c = MacCursor::new();
            let s = c.poll().unwrap();
            let ds = displays().unwrap();
            let on_some_display = ds
                .iter()
                .any(|d| s.x >= d.x && s.x <= d.x + d.width as i32 && s.y >= d.y && s.y <= d.y + d.height as i32);
            assert!(on_some_display, "{s:?} not on any of {ds:?}");
            assert_ne!(s.shape_id, 0, "cursor shape available");
            let img = c.image(s.shape_id).unwrap().expect("image for current id");
            assert_eq!(img.rgba.len(), img.width as usize * img.height as usize * 4);
            assert!(img.hot_x < img.width && img.hot_y < img.height);
            assert!(img.rgba.as_chunks::<4>().0.iter().any(|p| p[3] > 0), "cursor has visible pixels");
            assert!(c.image(s.shape_id ^ 1).unwrap().is_none());
            let again = c.poll().unwrap();
            assert_eq!(again.shape_id, s.shape_id, "same cursor, same id");
            assert!(cursor_seed().is_some(), "CGSCurrentCursorSeed available");
            eprintln!("{s:?} {}x{} hot {},{}", img.width, img.height, img.hot_x, img.hot_y);
        })
        .join()
        .unwrap();
    }
}
