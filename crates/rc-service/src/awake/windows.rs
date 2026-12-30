//! Windows: a power request against idle sleep (`powercfg /requests` lists it), and "when I close the lid: do
//! nothing" in the power plan. Neither needs an administrator.

use std::path::Path;

use windows::Win32::Foundation::{
    CloseHandle, ERROR_SUCCESS, HANDLE, HLOCAL, LocalFree, WIN32_ERROR,
};
use windows::Win32::System::Power::{
    GetPwrCapabilities, GetSystemPowerStatus, POWER_REQUEST_TYPE, PowerCreateRequest,
    PowerGetActiveScheme, PowerReadACValueIndex, PowerReadDCValueIndex,
    PowerRequestDisplayRequired, PowerRequestExecutionRequired, PowerRequestSystemRequired,
    PowerSetActiveScheme, PowerSetRequest, PowerWriteACValueIndex, PowerWriteDCValueIndex,
    SYSTEM_POWER_CAPABILITIES, SYSTEM_POWER_STATUS,
};
use windows::Win32::System::SystemServices::POWER_REQUEST_CONTEXT_VERSION;
use windows::Win32::System::Threading::{
    POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0,
};
use windows::core::{GUID, PWSTR};

use super::{Hold, Lid, REASON, System};
use crate::{Result, failed};

/// "Power buttons and lid", "Lid close action".
const BUTTONS: GUID = GUID::from_u128(0x4f971e89_eebd_4455_a8de_9e59040e7347);
const LID_ACTION: GUID = GUID::from_u128(0x5ca83367_6e45_459f_a27b_476b1d01c936);
const DO_NOTHING: u32 = 0;

#[derive(Default)]
pub struct Os {
    held: Option<(Hold, Request)>,
}

/// Ends with its handle.
struct Request(HANDLE);

// SAFETY: a kernel handle, valid in the whole process.
unsafe impl Send for Request {}

impl Drop for Request {
    fn drop(&mut self) {
        // SAFETY: ours, closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn request(kinds: &[POWER_REQUEST_TYPE]) -> Result<Request> {
    let refused = |e: windows::core::Error| failed(format!("Windows refused to stay awake: {e}"));
    let mut reason: Vec<u16> = REASON.encode_utf16().chain([0]).collect();
    let context = REASON_CONTEXT {
        Version: POWER_REQUEST_CONTEXT_VERSION,
        Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
        Reason: REASON_CONTEXT_0 {
            SimpleReasonString: PWSTR(reason.as_mut_ptr()),
        },
    };
    // SAFETY: the reason lives until the call returns, which copies it.
    let request = Request(unsafe { PowerCreateRequest(&context) }.map_err(refused)?);
    for kind in kinds {
        // SAFETY: a valid request.
        unsafe { PowerSetRequest(request.0, *kind) }.map_err(refused)?;
    }
    Ok(request)
}

impl System for Os {
    fn hold(&mut self, hold: Hold) -> Result<()> {
        if self.held.as_ref().is_some_and(|(h, _)| *h == hold) {
            return Ok(());
        }
        let kinds = [
            PowerRequestSystemRequired,
            PowerRequestExecutionRequired,
            PowerRequestDisplayRequired,
        ];
        self.held = match hold {
            Hold::Nothing => None,
            Hold::System => Some((hold, request(&kinds[..2])?)),
            Hold::Screen => Some((hold, request(&kinds)?)),
        };
        Ok(())
    }

    fn lid(&mut self) -> Option<Lid> {
        let mut can = SYSTEM_POWER_CAPABILITIES::default();
        // SAFETY: fills the struct.
        if unsafe { GetPwrCapabilities(&mut can) } == 0 || can.LidPresent == 0 {
            return None;
        }
        let plan = active_plan().ok()?;
        let (mains, battery) = lid_action(&plan).ok()?;
        Some(Lid {
            ignored: (mains, battery) == (DO_NOTHING, DO_NOTHING),
            setting: format!("{:032x} {mains} {battery}", plan.to_u128()),
        })
    }

    fn ignore_lid(&mut self) -> Result<()> {
        let plan = active_plan()?;
        set_lid_action(&plan, DO_NOTHING, DO_NOTHING)?;
        apply(&plan)?;
        match lid_action(&plan)? {
            (DO_NOTHING, DO_NOTHING) => Ok(()),
            _ => Err(failed("Windows did not change what closing the lid does")),
        }
    }

    fn restore_lid(&mut self, before: &str) -> Result<()> {
        for (plan, mains, battery) in before.lines().filter_map(parse) {
            // A plan may have been deleted meanwhile, or changed by the user.
            if lid_action(&plan).is_ok_and(|now| now == (DO_NOTHING, DO_NOTHING)) {
                set_lid_action(&plan, mains, battery)?;
            }
        }
        apply(&active_plan()?)
    }

    /// The power plan stays as it is.
    fn hand_over(&mut self, _marker: Option<&Path>) -> Result<()> {
        Ok(())
    }

    fn on_battery(&mut self) -> Option<u8> {
        let mut now = SYSTEM_POWER_STATUS::default();
        // SAFETY: fills the struct.
        unsafe { GetSystemPowerStatus(&mut now) }.ok()?;
        // 255 is unknown.
        (now.ACLineStatus == 0 && now.BatteryLifePercent <= 100).then_some(now.BatteryLifePercent)
    }
}

fn parse(line: &str) -> Option<(GUID, u32, u32)> {
    let mut parts = line.split(' ');
    let plan = u128::from_str_radix(parts.next()?, 16).ok()?;
    let mut value = || parts.next()?.parse().ok();
    Some((GUID::from_u128(plan), value()?, value()?))
}

fn done(code: WIN32_ERROR) -> Result<()> {
    match code {
        ERROR_SUCCESS => Ok(()),
        code => Err(failed(format!(
            "power plan: {}",
            windows::core::Error::from(code.to_hresult())
        ))),
    }
}

fn active_plan() -> Result<GUID> {
    let mut plan: *mut GUID = std::ptr::null_mut();
    // SAFETY: on success `plan` points to a GUID that we free.
    unsafe {
        done(PowerGetActiveScheme(None, &mut plan))?;
        let guid = *plan;
        LocalFree(Some(HLOCAL(plan.cast())));
        Ok(guid)
    }
}

/// On mains and on battery.
fn lid_action(plan: &GUID) -> Result<(u32, u32)> {
    let (mut mains, mut battery) = (0, 0);
    let at = (
        Some(plan as *const GUID),
        Some(&BUTTONS as *const GUID),
        Some(&LID_ACTION as *const GUID),
    );
    // SAFETY: valid GUIDs and places for the values.
    unsafe {
        done(PowerReadACValueIndex(None, at.0, at.1, at.2, &mut mains))?;
        done(WIN32_ERROR(PowerReadDCValueIndex(
            None,
            at.0,
            at.1,
            at.2,
            &mut battery,
        )))?;
    }
    Ok((mains, battery))
}

fn set_lid_action(plan: &GUID, mains: u32, battery: u32) -> Result<()> {
    let at = (
        Some(&BUTTONS as *const GUID),
        Some(&LID_ACTION as *const GUID),
    );
    // SAFETY: valid GUIDs.
    unsafe {
        done(PowerWriteACValueIndex(None, plan, at.0, at.1, mains))?;
        done(WIN32_ERROR(PowerWriteDCValueIndex(
            None, plan, at.0, at.1, battery,
        )))
    }
}

/// Changes to a plan count once it is made the active one (again).
fn apply(plan: &GUID) -> Result<()> {
    // SAFETY: a valid GUID.
    done(unsafe { PowerSetActiveScheme(None, Some(plan)) })
}

pub fn let_sleep_unless_used(_folder: &Path, _written: &str) -> Result<()> {
    Ok(())
}

pub fn allow(_prompt: &str) -> Result<()> {
    Ok(())
}

pub fn install_permission(_user: u32) -> Result<()> {
    Err(crate::Error::Unsupported(
        "Windows needs no permission for this",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Changes the power plan of this computer and puts it back.
    #[test]
    fn closing_the_lid_does_nothing_and_then_what_it_did() {
        let plan = active_plan().unwrap();
        let first = lid_action(&plan).unwrap();
        set_lid_action(&plan, 1, 2).unwrap();
        let before = format!("{:032x} 1 2\n", plan.to_u128());
        let mut os = Os::default();
        os.ignore_lid().unwrap();
        assert_eq!(lid_action(&plan).unwrap(), (0, 0));
        os.restore_lid(&before).unwrap();
        assert_eq!(lid_action(&plan).unwrap(), (1, 2));

        // Changed by the user since: stays.
        os.restore_lid(&format!("{:032x} 3 3\nnonsense\n", plan.to_u128()))
            .unwrap();
        assert_eq!(lid_action(&plan).unwrap(), (1, 2));
        set_lid_action(&plan, first.0, first.1).unwrap();
        apply(&plan).unwrap();
        println!("lid {:?}, on battery {:?}", os.lid(), os.on_battery());
    }

    #[test]
    fn holds_and_lets_go() {
        let mut os = Os::default();
        for hold in [Hold::System, Hold::Screen, Hold::Screen, Hold::Nothing] {
            os.hold(hold).unwrap();
            assert_eq!(os.held.as_ref().map_or(Hold::Nothing, |(h, _)| *h), hold);
        }
    }
}
