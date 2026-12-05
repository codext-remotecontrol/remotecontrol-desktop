//! X11 capture of one monitor: MIT-SHM GetImage into a shared segment (plain GetImage when SHM is unavailable,
//! e.g. across containers), XDamage to skip work when nothing changed, CPU scaling to `max_width`.

use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::damage::{self, ConnectionExt as _};
use x11rb::protocol::randr::{self, ConnectionExt as _};
use x11rb::protocol::shm::ConnectionExt as _;
use x11rb::protocol::xfixes::ConnectionExt as _;
use x11rb::protocol::xproto::{
    ConnectionExt as _, ImageFormat, ImageOrder, Rectangle, VisualClass,
};
use x11rb::rust_connection::RustConnection;

use super::scale::{self, Scaler};
use super::{connect, display, has_extension, root, x_err};
use crate::*;

struct Shm {
    seg: u32,
    ptr: *mut u8,
    size: usize,
}

impl Shm {
    /// A SysV segment attached to the server, or `None` when the server cannot share memory with us.
    fn open(conn: &RustConnection, size: usize) -> Option<Self> {
        if !has_extension(conn, b"MIT-SHM") || conn.shm_query_version().ok()?.reply().is_err() {
            return None;
        }
        unsafe {
            let id = libc::shmget(libc::IPC_PRIVATE, size, libc::IPC_CREAT | 0o600);
            if id < 0 {
                return None;
            }
            let ptr = libc::shmat(id, std::ptr::null(), 0);
            if ptr as isize == -1 {
                libc::shmctl(id, libc::IPC_RMID, std::ptr::null_mut());
                return None;
            }
            let attached = conn.generate_id().ok().and_then(|seg| {
                conn.shm_attach(seg, id as u32, false)
                    .ok()?
                    .check()
                    .ok()
                    .map(|_| seg)
            });
            libc::shmctl(id, libc::IPC_RMID, std::ptr::null_mut());
            match attached {
                Some(seg) => Some(Self {
                    seg,
                    ptr: ptr.cast(),
                    size,
                }),
                None => {
                    libc::shmdt(ptr);
                    None
                }
            }
        }
    }

    fn close(self, conn: &RustConnection) {
        let _ = conn.shm_detach(self.seg);
        let _ = conn.flush();
        unsafe { libc::shmdt(self.ptr.cast()) };
    }
}

fn check_format(conn: &RustConnection, screen: usize) -> Result<()> {
    let setup = conn.setup();
    let scr = &setup.roots[screen];
    let depth = scr.root_depth;
    let bpp = setup
        .pixmap_formats
        .iter()
        .find(|f| f.depth == depth)
        .map(|f| f.bits_per_pixel);
    let visual = scr
        .allowed_depths
        .iter()
        .flat_map(|d| d.visuals.iter())
        .find(|v| v.visual_id == scr.root_visual);
    let ok = matches!(depth, 24 | 32)
        && bpp == Some(32)
        && setup.image_byte_order == ImageOrder::LSB_FIRST
        && visual.is_some_and(|v| {
            v.class == VisualClass::TRUE_COLOR
                && v.red_mask == 0xff0000
                && v.green_mask == 0x00ff00
                && v.blue_mask == 0x0000ff
        });
    if ok {
        Ok(())
    } else {
        Err(MediaError::Unsupported(
            "X11 screen format (needs 24 bit TrueColor, 32 bpp)",
        ))
    }
}

fn intersects(a: &Rectangle, x: i32, y: i32, w: u32, h: u32) -> bool {
    let (ax, ay) = (a.x as i32, a.y as i32);
    ax < x + w as i32 && ax + a.width as i32 > x && ay < y + h as i32 && ay + a.height as i32 > y
}

pub struct X11Capturer {
    conn: RustConnection,
    screen: usize,
    root: u32,
    display: u32,
    rect: (i32, i32, u32, u32),
    max_width: u32,
    show_cursor: bool,
    shm: Option<Shm>,
    use_shm: bool,
    damage: Option<u32>,
    dirty: bool,
    geometry_changed: bool,
    have_frame: bool,
    out: (u32, u32),
    scaler: Option<Scaler>,
    plain: Vec<u8>,
    buf: Vec<u8>,
    interval: Duration,
    next_at: Instant,
}

// SAFETY: the shared memory segment is owned by this capturer and only touched through `&mut self`.
unsafe impl Send for X11Capturer {}

impl Drop for X11Capturer {
    fn drop(&mut self) {
        if let Some(shm) = self.shm.take() {
            shm.close(&self.conn);
        }
        if let Some(d) = self.damage {
            let _ = self.conn.damage_destroy(d);
            let _ = self.conn.flush();
        }
    }
}

impl X11Capturer {
    pub fn new(opts: &CaptureOptions) -> Result<Self> {
        let (conn, screen) = connect()?;
        check_format(&conn, screen)?;
        let root = root(&conn, screen);
        let mon = display::find(&conn, screen, opts.display)?;
        let damage = (has_extension(&conn, b"DAMAGE")
            && has_extension(&conn, b"XFIXES")
            && conn
                .xfixes_query_version(5, 0)
                .ok()
                .and_then(|c| c.reply().ok())
                .is_some()
            && conn
                .damage_query_version(1, 1)
                .ok()
                .and_then(|c| c.reply().ok())
                .is_some())
        .then(|| {
            let id = conn.generate_id().ok()?;
            conn.damage_create(id, root, damage::ReportLevel::DELTA_RECTANGLES)
                .ok()?
                .check()
                .ok()?;
            Some(id)
        })
        .flatten();
        if has_extension(&conn, b"RANDR") {
            let _ = conn.randr_select_input(root, randr::NotifyMask::SCREEN_CHANGE);
        }
        conn.flush().map_err(|e| x_err("flush", e))?;
        let mut c = Self {
            conn,
            screen,
            root,
            display: mon.id,
            rect: (mon.x, mon.y, mon.width, mon.height),
            max_width: opts.max_width,
            show_cursor: opts.show_cursor,
            shm: None,
            use_shm: std::env::var_os("RC_X11_NO_SHM").is_none(),
            damage,
            dirty: true,
            geometry_changed: false,
            have_frame: false,
            out: (0, 0),
            scaler: None,
            plain: Vec::new(),
            buf: Vec::new(),
            interval: if opts.fps > 0 {
                Duration::from_secs(1) / opts.fps
            } else {
                Duration::ZERO
            },
            next_at: Instant::now(),
        };
        c.configure();
        Ok(c)
    }

    /// Turns MIT-SHM off (tests compare both paths).
    #[cfg(test)]
    pub fn set_shm(&mut self, on: bool) {
        self.use_shm = on;
        if let Some(shm) = self.shm.take() {
            shm.close(&self.conn);
        }
        self.configure();
    }

    #[cfg(test)]
    pub fn force_dirty(&mut self) {
        self.dirty = true;
    }

    #[cfg(test)]
    pub fn uses_shm(&self) -> bool {
        self.shm.is_some()
    }

    #[cfg(test)]
    pub fn uses_damage(&self) -> bool {
        self.damage.is_some()
    }

    fn configure(&mut self) {
        let (_, _, w, h) = self.rect;
        self.out = scale::fit(w, h, self.max_width);
        self.scaler =
            (self.out != scale::fit(w, h, 0)).then(|| Scaler::new(w, h, self.out.0, self.out.1));
        let size = w as usize * h as usize * 4;
        if (self.shm.as_ref().is_some_and(|s| s.size < size) || !self.use_shm)
            && let Some(shm) = self.shm.take()
        {
            shm.close(&self.conn);
        }
        if self.shm.is_none() && self.use_shm {
            self.shm = Shm::open(&self.conn, size);
            if self.shm.is_none() {
                tracing::info!("MIT-SHM not available, capturing with plain GetImage");
            }
        }
        self.dirty = true;
    }

    fn refresh_geometry(&mut self) -> Result<()> {
        let mon = display::find(&self.conn, self.screen, self.display)?;
        let rect = (mon.x, mon.y, mon.width, mon.height);
        if rect != self.rect {
            self.rect = rect;
            self.configure();
        }
        Ok(())
    }

    /// Handles queued events; returns whether there were any.
    fn drain(&mut self) -> Result<bool> {
        let mut any = false;
        let (x, y, w, h) = self.rect;
        while let Some(ev) = self
            .conn
            .poll_for_event()
            .map_err(|e| x_err("X11 connection", e))?
        {
            any = true;
            match ev {
                Event::DamageNotify(n) if intersects(&n.area, x, y, w, h) => self.dirty = true,
                Event::RandrScreenChangeNotify(_) => self.geometry_changed = true,
                _ => {}
            }
        }
        Ok(any)
    }

    fn wait_readable(&self, timeout: Duration) {
        let mut pfd = libc::pollfd {
            fd: self.conn.stream().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let ms = timeout.as_millis().min(i32::MAX as u128) as i32;
        unsafe { libc::poll(&mut pfd, 1, ms) };
    }

    /// Reads the monitor rectangle; returns the pixels (BGRX) and their stride.
    fn grab(&mut self) -> Result<(*mut u8, usize)> {
        let (x, y, w, h) = self.rect;
        if let Some(d) = self.damage {
            self.conn
                .damage_subtract(d, x11rb::NONE, x11rb::NONE)
                .map_err(|e| x_err("DamageSubtract", e))?;
        }
        if let Some(shm) = &self.shm {
            self.conn
                .shm_get_image(
                    self.root,
                    x as i16,
                    y as i16,
                    w as u16,
                    h as u16,
                    !0,
                    ImageFormat::Z_PIXMAP.into(),
                    shm.seg,
                    0,
                )
                .map_err(|e| x_err("ShmGetImage", e))?
                .reply()
                .map_err(|e| x_err("ShmGetImage", e))?;
            return Ok((shm.ptr, w as usize * 4));
        }
        let reply = self
            .conn
            .get_image(
                ImageFormat::Z_PIXMAP,
                self.root,
                x as i16,
                y as i16,
                w as u16,
                h as u16,
                !0,
            )
            .map_err(|e| x_err("GetImage", e))?
            .reply()
            .map_err(|e| x_err("GetImage", e))?;
        if reply.data.len() < w as usize * h as usize * 4 {
            return Err(MediaError::Other(anyhow::anyhow!(
                "GetImage returned {} bytes",
                reply.data.len()
            )));
        }
        self.plain = reply.data;
        Ok((self.plain.as_mut_ptr(), w as usize * 4))
    }

    fn draw_cursor(&mut self, dst_is_buf: bool, ptr: *mut u8, stride: usize) {
        let Some(img) = self
            .conn
            .xfixes_get_cursor_image()
            .ok()
            .and_then(|c| c.reply().ok())
        else {
            return;
        };
        let rgba = super::cursor::to_rgba(&img.cursor_image);
        let (ow, oh) = self.out;
        let s = ow as f32 / self.rect.2 as f32;
        let x = (img.x as i32 - img.xhot as i32 - self.rect.0) as f32 * s;
        let y = (img.y as i32 - img.yhot as i32 - self.rect.1) as f32 * s;
        let len = stride * (oh as usize - 1) + ow as usize * 4;
        let dst = if dst_is_buf {
            &mut self.buf[..]
        } else {
            unsafe { std::slice::from_raw_parts_mut(ptr, len) }
        };
        scale::blend_rgba(
            dst,
            stride,
            ow,
            oh,
            &rgba,
            img.width as u32,
            img.height as u32,
            x,
            y,
            s,
        );
    }

    fn capture(&mut self) -> Result<Captured<'_>> {
        let captured_at = Instant::now();
        self.dirty = false;
        let (ptr, stride) = match self.grab() {
            Ok(v) => v,
            Err(e) => {
                // A mode switch can make the rectangle invalid before the RandR event arrives.
                self.refresh_geometry()?;
                tracing::debug!("capture retry after geometry refresh: {e}");
                self.grab()?
            }
        };
        let (_, _, w, h) = self.rect;
        let (ow, oh) = self.out;
        let src_len = stride * (h as usize - 1) + w as usize * 4;
        let (out_ptr, out_stride, is_buf) = match &self.scaler {
            Some(s) => {
                let src = unsafe { std::slice::from_raw_parts(ptr, src_len) };
                self.buf.resize(ow as usize * oh as usize * 4, 0);
                s.scale(src, stride, &mut self.buf, ow as usize * 4);
                (self.buf.as_mut_ptr(), ow as usize * 4, true)
            }
            None => {
                let px = unsafe { std::slice::from_raw_parts_mut(ptr, src_len) };
                for a in px.iter_mut().skip(3).step_by(4) {
                    *a = 255;
                }
                (ptr, stride, false)
            }
        };
        if self.show_cursor {
            self.draw_cursor(is_buf, out_ptr, out_stride);
        }
        self.have_frame = true;
        let len = out_stride * (oh as usize - 1) + ow as usize * 4;
        let bgra = unsafe { std::slice::from_raw_parts(out_ptr as *const u8, len) };
        Ok(Captured::Frame(FrameRef {
            width: ow,
            height: oh,
            stride: out_stride,
            bgra,
            captured_at,
        }))
    }
}

impl Capturer for X11Capturer {
    fn display(&self) -> u32 {
        self.display
    }

    fn size(&self) -> (u32, u32) {
        self.out
    }

    fn next(&mut self, timeout: Duration) -> Result<Captured<'_>> {
        let start = Instant::now();
        let deadline = start + timeout;
        if self.next_at > start {
            if self.next_at > deadline {
                std::thread::sleep(deadline - start);
                self.drain()?;
                return Ok(Captured::Timeout);
            }
            std::thread::sleep(self.next_at - start);
        }
        loop {
            let any = self.drain()?;
            if self.geometry_changed {
                self.geometry_changed = false;
                self.refresh_geometry()?;
            }
            if self.dirty || !self.have_frame || self.damage.is_none() {
                let now = Instant::now();
                self.next_at = (self.next_at + self.interval)
                    .clamp(now + self.interval / 2, now + self.interval);
                return self.capture();
            }
            if any {
                // Damage elsewhere: clear it so the next change there is reported again.
                if let Some(d) = self.damage {
                    let _ = self.conn.damage_subtract(d, x11rb::NONE, x11rb::NONE);
                    let _ = self.conn.flush();
                }
                return Ok(Captured::Unchanged);
            }
            let now = Instant::now();
            if now >= deadline {
                return Ok(Captured::Timeout);
            }
            self.wait_readable(deadline - now);
        }
    }
}
