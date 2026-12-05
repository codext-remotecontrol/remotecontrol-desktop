//! Input injection with CGEvent (needs the Accessibility permission).

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};
use objc2_core_foundation::{CFRetained, CGPoint};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation,
    CGEventType, CGMouseButton, CGScrollEventUnit,
};
use objc2_foundation::NSPoint;

use super::Geometry;
use super::keymap::{self, Key};
use crate::*;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Click {
    button: MouseButton,
    at: Instant,
    pos: (f64, f64),
    count: i64,
}

pub struct MacInjector {
    source: CFRetained<CGEventSource>,
    /// Virtual key codes we pressed and not yet released.
    keys: BTreeSet<u16>,
    /// Device-dependent modifier bits per held modifier key code.
    modifiers: Vec<(u16, u64, u64)>,
    caps_lock: bool,
    buttons: [bool; 5],
    last_click: Option<Click>,
    double_click: Duration,
    scroll_rest: (f64, f64),
}

// SAFETY: CGEventSource is a thread-safe CF object; the injector is used through `&mut self` only.
unsafe impl Send for MacInjector {}

fn button_index(b: MouseButton) -> usize {
    match b {
        MouseButton::Left => 0,
        MouseButton::Right => 1,
        MouseButton::Middle => 2,
        MouseButton::Back => 3,
        MouseButton::Forward => 4,
    }
}

const BUTTONS: [MouseButton; 5] = [
    MouseButton::Left,
    MouseButton::Right,
    MouseButton::Middle,
    MouseButton::Back,
    MouseButton::Forward,
];

fn post(event: Option<CFRetained<CGEvent>>) -> Result<()> {
    let event =
        event.ok_or_else(|| MediaError::Other(anyhow::anyhow!("CGEvent creation failed")))?;
    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
    Ok(())
}

/// Current pointer location in global points.
pub(crate) fn pointer_location() -> CGPoint {
    let event = CGEvent::new(None);
    CGEvent::location(event.as_deref())
}

impl MacInjector {
    pub fn new() -> Result<Self> {
        let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState)
            .ok_or_else(|| MediaError::Other(anyhow::anyhow!("CGEventSourceCreate failed")))?;
        let interval = NSEvent::doubleClickInterval();
        let double_click = if interval > 0.05 && interval < 5.0 {
            interval
        } else {
            0.5
        };
        Ok(Self {
            source,
            keys: BTreeSet::new(),
            modifiers: Vec::new(),
            caps_lock: false,
            buttons: [false; 5],
            last_click: None,
            double_click: Duration::from_secs_f64(double_click),
            scroll_rest: (0.0, 0.0),
        })
    }

    /// Event flags for the modifiers we hold (plus extra key-specific flags).
    fn flags(&self, extra: u64) -> CGEventFlags {
        let mut bits = extra | 0x100; // kCGEventFlagMaskNonCoalesced, as on real events
        for &(_, mask, side) in &self.modifiers {
            bits |= mask | side;
        }
        if self.caps_lock {
            bits |= keymap::ALPHA_SHIFT;
        }
        CGEventFlags::from_bits_retain(bits)
    }

    fn mouse_types(button: MouseButton) -> (CGEventType, CGEventType, CGEventType, CGMouseButton) {
        match button {
            MouseButton::Left => (
                CGEventType::LeftMouseDown,
                CGEventType::LeftMouseUp,
                CGEventType::LeftMouseDragged,
                CGMouseButton::Left,
            ),
            MouseButton::Right => (
                CGEventType::RightMouseDown,
                CGEventType::RightMouseUp,
                CGEventType::RightMouseDragged,
                CGMouseButton::Right,
            ),
            _ => (
                CGEventType::OtherMouseDown,
                CGEventType::OtherMouseUp,
                CGEventType::OtherMouseDragged,
                CGMouseButton(button_index(button) as u32),
            ),
        }
    }

    fn mouse_event(
        &self,
        kind: CGEventType,
        at: CGPoint,
        button: MouseButton,
    ) -> Option<CFRetained<CGEvent>> {
        let (.., cg_button) = Self::mouse_types(button);
        let event = CGEvent::new_mouse_event(Some(&self.source), kind, at, cg_button)?;
        CGEvent::set_flags(Some(&event), self.flags(0));
        if button_index(button) >= 2 {
            CGEvent::set_integer_value_field(
                Some(&event),
                CGEventField::MouseEventButtonNumber,
                button_index(button) as i64,
            );
        }
        Some(event)
    }

    fn move_to(&mut self, at: CGPoint) -> Result<()> {
        let held = BUTTONS.into_iter().find(|&b| self.buttons[button_index(b)]);
        let (kind, button) = match held {
            Some(b) => (Self::mouse_types(b).2, b),
            None => (CGEventType::MouseMoved, MouseButton::Left),
        };
        post(self.mouse_event(kind, at, button))
    }

    fn key_event(&self, code: u16, down: bool, flags: CGEventFlags) -> Option<CFRetained<CGEvent>> {
        let event = CGEvent::new_keyboard_event(Some(&self.source), code, down)?;
        CGEvent::set_flags(Some(&event), flags);
        Some(event)
    }

    fn modifier_event(&self, code: u16) -> Result<()> {
        let event = self.key_event(code, true, self.flags(0));
        if let Some(e) = &event {
            CGEvent::set_type(Some(e), CGEventType::FlagsChanged);
        }
        post(event)
    }

    fn media_key(&self, key: u32, down: bool) -> Result<()> {
        autoreleasepool(|_| {
            let data1 = ((key << 16) | (if down { 0xA00 } else { 0xB00 })) as isize;
            let event = NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
                NSEventType::SystemDefined,
                NSPoint::new(0.0, 0.0),
                NSEventModifierFlags(0xA00),
                0.0,
                0,
                None,
                8,
                data1,
                -1,
            );
            let cg = event.and_then(|e| e.CGEvent());
            match cg {
                Some(cg) => {
                    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&cg));
                    Ok(())
                }
                None => Err(MediaError::Other(anyhow::anyhow!(
                    "media key event creation failed"
                ))),
            }
        })
    }

    /// Location and click count for a button press at the current pointer position.
    fn click_count(&mut self, button: MouseButton, at: CGPoint) -> i64 {
        let now = Instant::now();
        let count = match self.last_click {
            Some(c)
                if c.button == button
                    && now.duration_since(c.at) <= self.double_click
                    && (c.pos.0 - at.x).abs() <= 4.0
                    && (c.pos.1 - at.y).abs() <= 4.0 =>
            {
                c.count + 1
            }
            _ => 1,
        };
        self.last_click = Some(Click {
            button,
            at: now,
            pos: (at.x, at.y),
            count,
        });
        count
    }
}

impl InputInjector for MacInjector {
    fn mouse_move(&mut self, display: &DisplayInfo, x: f32, y: f32) -> Result<()> {
        let at = match Geometry::of(display.id) {
            Some(g) => g.point_at(x, y),
            None => {
                let s = display.scale.max(1.0) as f64;
                CGPoint::new(
                    (display.x as f64 + x.clamp(0.0, 1.0) as f64 * display.width as f64) / s,
                    (display.y as f64 + y.clamp(0.0, 1.0) as f64 * display.height as f64) / s,
                )
            }
        };
        self.move_to(at)
    }

    fn mouse_button(&mut self, button: MouseButton, down: bool) -> Result<()> {
        let at = pointer_location();
        let (down_type, up_type, ..) = Self::mouse_types(button);
        let i = button_index(button);
        if !down && !self.buttons[i] {
            return Ok(());
        }
        let count = if down {
            self.click_count(button, at)
        } else {
            self.last_click
                .filter(|c| c.button == button)
                .map_or(1, |c| c.count)
        };
        self.buttons[i] = down;
        let event = self.mouse_event(if down { down_type } else { up_type }, at, button);
        if let Some(e) = &event {
            CGEvent::set_integer_value_field(Some(e), CGEventField::MouseEventClickState, count);
        }
        post(event)
    }

    fn wheel(&mut self, dx: f32, dy: f32) -> Result<()> {
        // CG wheel values are positive for "content moves down/right" (scroll up), DOM deltas the opposite.
        let fx = self.scroll_rest.0 - dx as f64;
        let fy = self.scroll_rest.1 - dy as f64;
        let (ix, iy) = (fx.trunc(), fy.trunc());
        self.scroll_rest = (fx - ix, fy - iy);
        if ix == 0.0 && iy == 0.0 {
            return Ok(());
        }
        let event = CGEvent::new_scroll_wheel_event2(
            Some(&self.source),
            CGScrollEventUnit::Pixel,
            2,
            iy as i32,
            ix as i32,
            0,
        );
        if let Some(e) = &event {
            CGEvent::set_flags(Some(e), self.flags(0));
        }
        post(event)
    }

    fn key(&mut self, code: &str, down: bool) -> Result<()> {
        let Some(key) = keymap::keycode(code) else {
            tracing::debug!("unknown key code {code:?}");
            return Ok(());
        };
        match key {
            Key::Code { code, flags } => {
                if !down && !self.keys.contains(&code) {
                    return Ok(());
                }
                if down {
                    self.keys.insert(code);
                } else {
                    self.keys.remove(&code);
                }
                post(self.key_event(code, down, self.flags(flags)))
            }
            Key::Modifier { code, mask, side } => {
                let held = self.modifiers.iter().any(|m| m.0 == code);
                if down == held {
                    return Ok(());
                }
                if down {
                    self.modifiers.push((code, mask, side));
                } else {
                    self.modifiers.retain(|m| m.0 != code);
                }
                self.modifier_event(code)
            }
            Key::CapsLock => {
                if !down {
                    return Ok(());
                }
                self.caps_lock = !self.caps_lock;
                self.modifier_event(0x39)
            }
            Key::Media(k) => self.media_key(k, down),
        }
    }

    fn text(&mut self, text: &str) -> Result<()> {
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut start = 0;
        while start < units.len() {
            let mut end = (start + 20).min(units.len());
            if end < units.len() && (0xD800..0xDC00).contains(&units[end - 1]) {
                end -= 1;
            }
            let chunk = &units[start..end];
            for down in [true, false] {
                let event = self.key_event(0, down, CGEventFlags::from_bits_retain(0x100));
                if let Some(e) = &event {
                    unsafe {
                        CGEvent::keyboard_set_unicode_string(
                            Some(e),
                            chunk.len() as _,
                            chunk.as_ptr(),
                        )
                    };
                }
                post(event)?;
            }
            start = end;
        }
        Ok(())
    }

    fn release_all(&mut self) -> Result<()> {
        let at = pointer_location();
        for b in BUTTONS {
            if self.buttons[button_index(b)] {
                self.buttons[button_index(b)] = false;
                let (_, up, ..) = Self::mouse_types(b);
                post(self.mouse_event(up, at, b))?;
            }
        }
        let keys: Vec<u16> = std::mem::take(&mut self.keys).into_iter().collect();
        for code in keys.into_iter().rev() {
            post(self.key_event(code, false, self.flags(0)))?;
        }
        while let Some((code, ..)) = self.modifiers.pop() {
            self.modifier_event(code)?;
        }
        self.last_click = None;
        self.scroll_rest = (0.0, 0.0);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_track_modifiers_and_click_counts() {
        let mut inj = MacInjector::new().unwrap();
        assert_eq!(inj.flags(0).bits(), 0x100);
        inj.modifiers.push((0x38, keymap::SHIFT, 0x2));
        inj.modifiers.push((0x37, keymap::COMMAND, 0x8));
        inj.caps_lock = true;
        assert_eq!(
            inj.flags(keymap::NUMERIC_PAD).bits(),
            0x100
                | keymap::SHIFT
                | 0x2
                | keymap::COMMAND
                | 0x8
                | keymap::ALPHA_SHIFT
                | keymap::NUMERIC_PAD
        );
        let p = CGPoint::new(100.0, 100.0);
        assert_eq!(inj.click_count(MouseButton::Left, p), 1);
        assert_eq!(inj.click_count(MouseButton::Left, p), 2);
        assert_eq!(
            inj.click_count(MouseButton::Left, CGPoint::new(101.0, 99.0)),
            3
        );
        assert_eq!(
            inj.click_count(MouseButton::Right, p),
            1,
            "another button restarts the count"
        );
        assert_eq!(
            inj.click_count(MouseButton::Right, CGPoint::new(200.0, 100.0)),
            1,
            "moved too far"
        );
        inj.last_click.as_mut().unwrap().at -= Duration::from_secs(6);
        assert_eq!(
            inj.click_count(MouseButton::Right, CGPoint::new(200.0, 100.0)),
            1,
            "too slow"
        );
    }
}
