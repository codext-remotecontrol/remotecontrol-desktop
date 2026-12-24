//! Input through XTest. Keys go by evdev keycode, so the X keyboard layout decides the character. Text binds each
//! character's keysym to a spare keycode (one without symbols) and types that key, like xdotool does. There are only
//! a few of those, so all sessions share them.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use parking_lot::{Mutex, MutexGuard};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    AtomEnum, BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT, ConnectionExt as _, KEY_PRESS_EVENT,
    KEY_RELEASE_EVENT, MOTION_NOTIFY_EVENT, PropMode,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use super::keymap;
use super::{connect, has_extension, root, x_err};
use crate::*;

/// Pixels of scrolling per wheel click.
const PIXELS_PER_CLICK: f32 = 40.0;
/// Time for clients to pick up a changed keyboard mapping before keys that use it arrive.
const REMAP_SETTLE: Duration = Duration::from_millis(30);
/// Root window property with the keycodes we bound and their keysyms, the longest unused first. It outlives a host
/// that was killed, so the next one finds them.
const BOUND: &[u8] = b"_REMOTECONTROL_KEYCODES";

/// How many sessions this process has. The last one gives the keycodes back.
pub(super) static SESSIONS: AtomicUsize = AtomicUsize::new(0);
/// Held from binding keycodes until they are typed, because the next session may bind the same ones. Holds when that
/// was last.
static TYPED: Mutex<Option<Instant>> = Mutex::new(None);

pub struct XTestInjector {
    conn: RustConnection,
    root: u32,
    keys: Vec<u8>,
    buttons: Vec<u8>,
    wheel: (f32, f32),
    min_keycode: u8,
    max_keycode: u8,
    bound: u32,
}

impl XTestInjector {
    pub fn new() -> Result<Self> {
        let (conn, screen) = connect()?;
        if !has_extension(&conn, b"XTEST") {
            return Err(MediaError::Unsupported(
                "the X server has no XTEST extension",
            ));
        }
        let root = root(&conn, screen);
        let (min_keycode, max_keycode) = (conn.setup().min_keycode, conn.setup().max_keycode);
        let bound = conn
            .intern_atom(false, BOUND)
            .map_err(|e| x_err("InternAtom", e))?
            .reply()
            .map_err(|e| x_err("InternAtom", e))?
            .atom;
        SESSIONS.fetch_add(1, Ordering::Relaxed);
        let inj = Self {
            conn,
            root,
            keys: Vec::new(),
            buttons: Vec::new(),
            wheel: (0.0, 0.0),
            min_keycode,
            max_keycode,
            bound,
        };
        if let Ok((per, syms)) = inj.mapping()
            && syms.get((111 - min_keycode as usize) * per).copied() != Some(0xff52)
        {
            tracing::warn!(
                "X keymap does not look like evdev keycodes; physical keys may come out wrong"
            );
        }
        Ok(inj)
    }

    fn fake(&self, kind: u8, detail: u8, x: i16, y: i16) -> Result<()> {
        self.conn
            .xtest_fake_input(kind, detail, x11rb::CURRENT_TIME, self.root, x, y, 0)
            .map_err(|e| x_err("XTestFakeInput", e))?;
        Ok(())
    }

    fn flush(&self) -> Result<()> {
        self.conn.flush().map_err(|e| x_err("X11 flush", e))
    }

    fn mapping(&self) -> Result<(usize, Vec<u32>)> {
        let count = self.max_keycode - self.min_keycode + 1;
        let r = self
            .conn
            .get_keyboard_mapping(self.min_keycode, count)
            .map_err(|e| x_err("GetKeyboardMapping", e))?
            .reply()
            .map_err(|e| x_err("GetKeyboardMapping", e))?;
        Ok((r.keysyms_per_keycode as usize, r.keysyms))
    }

    fn click(&self, button: u8, times: u32) -> Result<()> {
        for _ in 0..times {
            self.fake(BUTTON_PRESS_EVENT, button, 0, 0)?;
            self.fake(BUTTON_RELEASE_EVENT, button, 0, 0)?;
        }
        Ok(())
    }

    /// The spare keycodes we bound that still carry their keysym, the longest unused first. A new keyboard layout
    /// takes them away.
    fn bound(&self, per: usize, map: &[u32]) -> Result<Vec<(u8, u32)>> {
        let r = self
            .conn
            .get_property(false, self.root, self.bound, AtomEnum::CARDINAL, 0, 512)
            .map_err(|e| x_err("GetProperty", e))?
            .reply()
            .map_err(|e| x_err("GetProperty", e))?;
        let values: Vec<u32> = r.value32().map(Iterator::collect).unwrap_or_default();
        Ok(values
            .as_chunks::<2>()
            .0
            .iter()
            .filter_map(|&[k, sym]| {
                let k = u8::try_from(k).ok()?;
                let i = k.checked_sub(self.min_keycode)? as usize * per;
                (sym != 0 && map.get(i) == Some(&sym)).then_some((k, sym))
            })
            .collect())
    }

    /// Binds as many of `syms` as there are spare keycodes (reusing ones that already carry a keysym) and returns
    /// the keycode per keysym.
    fn bind(&self, syms: &[u32], last_typed: Option<Instant>) -> Result<Vec<(u8, u32)>> {
        let (per, map) = self.mapping()?;
        let ours = self.bound(per, &map)?;
        let empty: Vec<u8> = (self.min_keycode..=self.max_keycode)
            .zip(map.chunks(per))
            .rev()
            .filter(|(_, syms)| syms.iter().all(|&s| s == 0))
            .map(|(k, _)| k)
            .collect();
        let syms = &syms[..syms.len().min(ours.len() + empty.len())];
        let (mut out, others): (Vec<_>, Vec<_>) =
            ours.into_iter().partition(|b| syms.contains(&b.1));
        let mut others = VecDeque::from(others);
        let mut empty = empty.into_iter();
        let (mut changed, mut taken) = (Vec::new(), false);
        for &sym in syms {
            if out.iter().any(|b| b.1 == sym) {
                continue;
            }
            let k = if let Some(k) = empty.next() {
                k
            } else if let Some((k, _)) = others.pop_front() {
                taken = true;
                k
            } else {
                break;
            };
            out.push((k, sym));
            changed.push((k, sym));
        }
        if taken {
            wait_until_read(last_typed);
        }
        for &(k, sym) in &changed {
            self.conn
                .change_keyboard_mapping(1, k, 2, &[sym, sym])
                .map_err(|e| x_err("ChangeKeyboardMapping", e))?;
        }
        let all: Vec<u32> = others
            .iter()
            .chain(&out)
            .flat_map(|&(k, sym)| [k as u32, sym])
            .collect();
        self.conn
            .change_property32(
                PropMode::REPLACE,
                self.root,
                self.bound,
                AtomEnum::CARDINAL,
                &all,
            )
            .map_err(|e| x_err("ChangeProperty", e))?;
        if !changed.is_empty() {
            self.conn.sync().map_err(|e| x_err("X11 sync", e))?;
            std::thread::sleep(REMAP_SETTLE);
        }
        Ok(out)
    }

    fn unbind_all(&self) -> Result<()> {
        let (per, map) = self.mapping()?;
        for (k, _) in self.bound(per, &map)? {
            let _ = self.conn.change_keyboard_mapping(1, k, 2, &[0, 0]);
        }
        let _ = self.conn.delete_property(self.root, self.bound);
        self.conn.sync().map_err(|e| x_err("X11 sync", e))
    }

    #[cfg(test)]
    pub fn bound_keys(&self) -> Vec<(u8, u32)> {
        let (per, map) = self.mapping().unwrap();
        self.bound(per, &map).unwrap()
    }
}

/// Clients look up a key when they get to it, so it has to keep its meaning a little longer than it is pressed.
fn wait_until_read(typed: Option<Instant>) {
    if let Some(typed) = typed {
        std::thread::sleep(REMAP_SETTLE.saturating_sub(typed.elapsed()));
    }
}

impl Drop for XTestInjector {
    fn drop(&mut self) {
        let _ = self.release_all();
        SESSIONS.fetch_sub(1, Ordering::Relaxed);
        let typed = TYPED.lock();
        if SESSIONS.load(Ordering::Relaxed) == 0 {
            wait_until_read(*typed);
            let _ = self.unbind_all();
        }
    }
}

/// Whole wheel clicks for `px` pixels, keeping the remainder in `acc`.
pub(super) fn clicks(acc: &mut f32, px: f32) -> i32 {
    *acc += px;
    let q = *acc / PIXELS_PER_CLICK;
    let r = q.round();
    let n = if (q - r).abs() < 1e-3 { r } else { q.trunc() };
    *acc -= n * PIXELS_PER_CLICK;
    n as i32
}

impl InputInjector for XTestInjector {
    fn mouse_move(&mut self, display: &DisplayInfo, x: f32, y: f32) -> Result<()> {
        let px = display.x
            + ((x.clamp(0.0, 1.0) * display.width as f32) as i32).min(display.width as i32 - 1);
        let py = display.y
            + ((y.clamp(0.0, 1.0) * display.height as f32) as i32).min(display.height as i32 - 1);
        self.fake(MOTION_NOTIFY_EVENT, 0, px as i16, py as i16)?;
        self.flush()
    }

    fn mouse_button(&mut self, button: MouseButton, down: bool) -> Result<()> {
        let b = match button {
            MouseButton::Left => 1,
            MouseButton::Middle => 2,
            MouseButton::Right => 3,
            MouseButton::Back => 8,
            MouseButton::Forward => 9,
        };
        self.fake(
            if down {
                BUTTON_PRESS_EVENT
            } else {
                BUTTON_RELEASE_EVENT
            },
            b,
            0,
            0,
        )?;
        self.buttons.retain(|&x| x != b);
        if down {
            self.buttons.push(b);
        }
        self.flush()
    }

    fn wheel(&mut self, dx: f32, dy: f32) -> Result<()> {
        let v = clicks(&mut self.wheel.1, dy);
        let h = clicks(&mut self.wheel.0, dx);
        self.click(if v > 0 { 5 } else { 4 }, v.unsigned_abs())?;
        self.click(if h > 0 { 7 } else { 6 }, h.unsigned_abs())?;
        self.flush()
    }

    fn key(&mut self, code: &str, down: bool) -> Result<()> {
        let Some(k) = keymap::x_keycode(code) else {
            tracing::debug!("unknown key code {code}");
            return Ok(());
        };
        if k < self.min_keycode || k > self.max_keycode {
            return Ok(());
        }
        self.fake(
            if down {
                KEY_PRESS_EVENT
            } else {
                KEY_RELEASE_EVENT
            },
            k,
            0,
            0,
        )?;
        self.keys.retain(|&x| x != k);
        if down {
            self.keys.push(k);
        }
        self.flush()
    }

    fn text(&mut self, text: &str) -> Result<()> {
        let chars: Vec<char> = text.replace("\r\n", "\n").chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let mut syms: Vec<u32> = Vec::new();
            let mut end = i;
            while end < chars.len() {
                let s = keymap::keysym_for_char(chars[end]);
                if !syms.contains(&s) {
                    if syms.len() >= 64 {
                        break;
                    }
                    syms.push(s);
                }
                end += 1;
            }
            let mut last_typed = TYPED.lock();
            let bound = self.bind(&syms, *last_typed)?;
            let mut typed = i;
            for &c in &chars[i..end] {
                let s = keymap::keysym_for_char(c);
                let Some(&(k, _)) = bound.iter().find(|b| b.1 == s) else {
                    break;
                };
                self.fake(KEY_PRESS_EVENT, k, 0, 0)?;
                self.fake(KEY_RELEASE_EVENT, k, 0, 0)?;
                typed += 1;
            }
            self.conn.sync().map_err(|e| x_err("X11 sync", e))?;
            *last_typed = Some(Instant::now());
            // Without the fair unlock, a long text would keep the other sessions waiting until its end.
            MutexGuard::unlock_fair(last_typed);
            if typed == i {
                return Err(MediaError::Other(anyhow::anyhow!(
                    "no spare keycode to type text"
                )));
            }
            i = typed;
        }
        Ok(())
    }

    fn release_all(&mut self) -> Result<()> {
        for k in std::mem::take(&mut self.keys).into_iter().rev() {
            self.fake(KEY_RELEASE_EVENT, k, 0, 0)?;
        }
        for b in std::mem::take(&mut self.buttons) {
            self.fake(BUTTON_RELEASE_EVENT, b, 0, 0)?;
        }
        self.wheel = (0.0, 0.0);
        self.flush()
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn linux_wheel_clicks_accumulate() {
        let mut acc = 0.0;
        assert_eq!(clicks(&mut acc, 100.0), 2);
        assert_eq!(clicks(&mut acc, 19.0), 0);
        assert_eq!(clicks(&mut acc, 1.0), 1);
        assert_eq!(clicks(&mut acc, -40.0), -1);
        let mut acc = 0.0;
        let total: i32 = (0..20).map(|_| clicks(&mut acc, -3.0)).sum();
        assert_eq!(total, -1);
    }
}
