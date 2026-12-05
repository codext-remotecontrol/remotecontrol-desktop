//! Input injection with SendInput: keys as scan codes (layout independent), absolute mouse over the whole virtual
//! desktop, wheel in WHEEL_DELTA units, text as UTF-16 KEYEVENTF_UNICODE.

use ::windows::Win32::Foundation::{CloseHandle, HANDLE};
use ::windows::Win32::Security::{
    GetTokenInformation, IsWellKnownSid, TOKEN_QUERY, TOKEN_USER, TokenUser, WinLocalSystemSid,
};
use ::windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use ::windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW};
use ::windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use ::windows::Win32::UI::Input::KeyboardAndMouse::*;
use ::windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_SWAPBUTTON, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN, XBUTTON1, XBUTTON2,
};
use ::windows::core::{BOOL, s, w};

use super::DpiScope;
use super::keymap::{self, EXTENDED, Key};
use crate::*;

/// WHEEL_DELTA units per pixel: one notch (120) is about 100 px of scrolling in browsers.
const WHEEL_PER_PIXEL: f32 = 1.2;

#[derive(Default)]
pub struct SendInputInjector {
    keys: Vec<Key>,
    buttons: Vec<MouseButton>,
    wheel: (f32, f32),
}

impl SendInputInjector {
    pub fn new() -> Self {
        Self::default()
    }
}

fn send(inputs: &[INPUT]) -> Result<()> {
    if inputs.is_empty() {
        return Ok(());
    }
    let size = size_of::<INPUT>() as i32;
    let mut done = unsafe { SendInput(inputs, size) } as usize;
    if done < inputs.len() && super::attach_input_desktop() {
        done += unsafe { SendInput(&inputs[done..], size) } as usize;
    }
    if done < inputs.len() {
        let err = ::windows::core::Error::from_thread();
        return Err(MediaError::Other(anyhow::anyhow!("SendInput: {err}")));
    }
    Ok(())
}

fn mouse(dx: i32, dy: i32, data: u32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn keybd(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

pub(super) fn key_input(key: Key, down: bool) -> INPUT {
    let up = if down {
        KEYBD_EVENT_FLAGS(0)
    } else {
        KEYEVENTF_KEYUP
    };
    let ext = |scan: u16| {
        if scan & EXTENDED != 0 {
            KEYEVENTF_EXTENDEDKEY
        } else {
            KEYBD_EVENT_FLAGS(0)
        }
    };
    match key {
        Key::Scan(scan) => keybd(0, scan & 0xFF, KEYEVENTF_SCANCODE | ext(scan) | up),
        Key::Vk { vk, scan } => keybd(vk, scan & 0xFF, ext(scan) | up),
    }
}

/// Normalized absolute coordinate (0..=65535 over the virtual desktop) that Windows maps back to pixel `p`.
pub(super) fn absolute(p: i32, origin: i32, size: i32) -> i32 {
    let size = size.max(1) as i64;
    let rel = (p - origin).clamp(0, size as i32 - 1) as i64;
    ((rel * 65536 + size - 1) / size) as i32
}

/// Whole WHEEL_DELTA units to send for `px` pixels, keeping the remainder in `acc`.
pub(super) fn wheel_units(acc: &mut f32, px: f32) -> i32 {
    *acc += px * WHEEL_PER_PIXEL;
    let r = acc.round();
    let n = if (*acc - r).abs() < 1e-3 {
        r
    } else {
        acc.trunc()
    };
    *acc -= n;
    n as i32
}

impl InputInjector for SendInputInjector {
    fn mouse_move(&mut self, display: &DisplayInfo, x: f32, y: f32) -> Result<()> {
        let _dpi = DpiScope::enter();
        let px = display.x
            + ((x.clamp(0.0, 1.0) * display.width as f32) as i32).min(display.width as i32 - 1);
        let py = display.y
            + ((y.clamp(0.0, 1.0) * display.height as f32) as i32).min(display.height as i32 - 1);
        let (vx, vy, vw, vh) = unsafe {
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            )
        };
        let flags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
        send(&[mouse(absolute(px, vx, vw), absolute(py, vy, vh), 0, flags)])
    }

    fn mouse_button(&mut self, button: MouseButton, down: bool) -> Result<()> {
        let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
        let (down_flag, up_flag, data) = match (button, swapped) {
            (MouseButton::Left, false) | (MouseButton::Right, true) => {
                (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, 0)
            }
            (MouseButton::Right, false) | (MouseButton::Left, true) => {
                (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, 0)
            }
            (MouseButton::Middle, _) => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, 0),
            (MouseButton::Back, _) => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, XBUTTON1 as u32),
            (MouseButton::Forward, _) => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, XBUTTON2 as u32),
        };
        send(&[mouse(0, 0, data, if down { down_flag } else { up_flag })])?;
        self.buttons.retain(|b| *b != button);
        if down {
            self.buttons.push(button);
        }
        Ok(())
    }

    fn wheel(&mut self, dx: f32, dy: f32) -> Result<()> {
        let v = wheel_units(&mut self.wheel.1, -dy);
        let h = wheel_units(&mut self.wheel.0, dx);
        let mut inputs = Vec::with_capacity(2);
        if v != 0 {
            inputs.push(mouse(0, 0, v as u32, MOUSEEVENTF_WHEEL));
        }
        if h != 0 {
            inputs.push(mouse(0, 0, h as u32, MOUSEEVENTF_HWHEEL));
        }
        send(&inputs)
    }

    fn key(&mut self, code: &str, down: bool) -> Result<()> {
        let Some(key) = keymap::lookup(code) else {
            tracing::debug!("unknown key code {code}");
            return Ok(());
        };
        send(&[key_input(key, down)])?;
        self.keys.retain(|k| *k != key);
        if down {
            self.keys.push(key);
        }
        Ok(())
    }

    fn text(&mut self, text: &str) -> Result<()> {
        let mut inputs = Vec::with_capacity(text.len() * 2);
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            let named = match c {
                '\r' => {
                    if chars.peek() == Some(&'\n') {
                        continue;
                    }
                    Some(0x1C)
                }
                '\n' => Some(0x1C),
                '\t' => Some(0x0F),
                _ => None,
            };
            if let Some(scan) = named {
                inputs.push(key_input(Key::Scan(scan), true));
                inputs.push(key_input(Key::Scan(scan), false));
                continue;
            }
            let mut units = [0u16; 2];
            for &u in c.encode_utf16(&mut units).iter() {
                inputs.push(keybd(0, u, KEYEVENTF_UNICODE));
                inputs.push(keybd(0, u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
            }
        }
        for chunk in inputs.chunks(256) {
            send(chunk)?;
        }
        Ok(())
    }

    fn release_all(&mut self) -> Result<()> {
        let mut inputs: Vec<INPUT> = self
            .keys
            .drain(..)
            .rev()
            .map(|k| key_input(k, false))
            .collect();
        let buttons = std::mem::take(&mut self.buttons);
        self.wheel = (0.0, 0.0);
        send(&inputs)?;
        inputs.clear();
        for b in buttons {
            self.mouse_button(b, false)?;
        }
        Ok(())
    }

    fn secure_attention(&mut self) -> Result<()> {
        if !running_as_system() {
            return Err(MediaError::Unsupported(
                "Ctrl+Alt+Del needs the RemoteControl service (running as SYSTEM)",
            ));
        }
        if !software_sas_allowed() {
            return Err(MediaError::Unsupported(
                "Ctrl+Alt+Del is blocked by the SoftwareSASGeneration policy (set it to 1 for services)",
            ));
        }
        unsafe {
            let lib = LoadLibraryW(w!("sas.dll")).map_err(|e| super::win_err("sas.dll", e))?;
            let Some(f) = GetProcAddress(lib, s!("SendSAS")) else {
                return Err(MediaError::Unsupported(
                    "SendSAS not available on this Windows edition",
                ));
            };
            let send_sas: unsafe extern "system" fn(BOOL) = std::mem::transmute(f);
            send_sas(BOOL(0));
        }
        Ok(())
    }
}

fn running_as_system() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut buf = [0u8; 256];
        let mut len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            buf.len() as u32,
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        if !ok {
            return false;
        }
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        IsWellKnownSid(user.User.Sid, WinLocalSystemSid).as_bool()
    }
}

/// `SoftwareSASGeneration` must allow services (1) or services and ease of access apps (3).
fn software_sas_allowed() -> bool {
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System"),
            w!("SoftwareSASGeneration"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        )
    };
    r.is_ok() && (value == 1 || value == 3)
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn windows_absolute_coordinates_round_trip() {
        for size in [800, 1024, 1920, 2560, 3840, 5120, 7680] {
            for p in [0, 1, 2, size / 3, size / 2, size - 2, size - 1] {
                let n = absolute(p, 0, size) as i64;
                assert!((0..=65536).contains(&n));
                assert_eq!((n * size as i64 / 65536) as i32, p, "pixel {p} of {size}");
            }
        }
        assert_eq!(absolute(-1920, -1920, 3840), 0);
    }

    #[test]
    fn windows_wheel_accumulates() {
        let mut acc = 0.0;
        assert_eq!(wheel_units(&mut acc, -100.0), -120);
        assert_eq!(wheel_units(&mut acc, 50.0), 60);
        assert_eq!(wheel_units(&mut acc, 0.5), 0);
        assert_eq!(wheel_units(&mut acc, 0.5), 1);
        let mut acc = 0.0;
        let total: i32 = (0..10).map(|_| wheel_units(&mut acc, 3.3)).sum();
        assert_eq!(total, 39);
    }
}
