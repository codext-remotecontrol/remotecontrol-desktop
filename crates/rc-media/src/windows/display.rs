//! Monitors: GDI enumeration for geometry, DisplayConfig for friendly names and stable ids.

use std::collections::HashMap;

use ::windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME, DisplayConfigGetDeviceInfo,
    GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
};
use ::windows::Win32::Foundation::{ERROR_SUCCESS, LPARAM, RECT, TRUE};
use ::windows::Win32::Graphics::Gdi::{
    DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplayMonitors, EnumDisplaySettingsW, GetMonitorInfoW,
    HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use ::windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use ::windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;
use ::windows::core::{BOOL, PCWSTR};

use super::{DpiScope, fnv1a, wide_to_string};
use crate::*;

#[derive(Clone, Debug)]
pub struct Monitor {
    pub info: DisplayInfo,
    /// GDI device name, e.g. `\\.\DISPLAY1`; matches `DXGI_OUTPUT_DESC::DeviceName`.
    pub gdi_name: String,
    /// Refresh rate of the current mode in Hz.
    pub refresh: Option<u32>,
}

struct Target {
    friendly: String,
    path: String,
}

/// GDI device name -> monitor name and device path, from the active DisplayConfig paths.
fn targets() -> HashMap<String, Target> {
    let mut out = HashMap::new();
    unsafe {
        let (mut np, mut nm) = (0u32, 0u32);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm) != ERROR_SUCCESS {
            return out;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut np,
            paths.as_mut_ptr(),
            &mut nm,
            modes.as_mut_ptr(),
            None,
        ) != ERROR_SUCCESS
        {
            return out;
        }
        for p in &paths[..np as usize] {
            let mut src = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                    adapterId: p.sourceInfo.adapterId,
                    id: p.sourceInfo.id,
                },
                ..Default::default()
            };
            if DisplayConfigGetDeviceInfo(&mut src.header) != 0 {
                continue;
            }
            let mut tgt = DISPLAYCONFIG_TARGET_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                    size: size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
                    adapterId: p.targetInfo.adapterId,
                    id: p.targetInfo.id,
                },
                ..Default::default()
            };
            if DisplayConfigGetDeviceInfo(&mut tgt.header) != 0 {
                continue;
            }
            out.entry(wide_to_string(&src.viewGdiDeviceName))
                .or_insert(Target {
                    friendly: wide_to_string(&tgt.monitorFriendlyDeviceName),
                    path: wide_to_string(&tgt.monitorDevicePath),
                });
        }
    }
    out
}

unsafe extern "system" fn collect(h: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
    let v = unsafe { &mut *(data.0 as *mut Vec<HMONITOR>) };
    v.push(h);
    TRUE
}

/// All monitors, primary first, then left to right, top to bottom.
pub fn monitors() -> Result<Vec<Monitor>> {
    let _dpi = DpiScope::enter();
    let mut handles: Vec<HMONITOR> = Vec::new();
    unsafe {
        if !EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM(&mut handles as *mut _ as isize),
        )
        .as_bool()
        {
            return Err(MediaError::Other(anyhow::anyhow!(
                "EnumDisplayMonitors failed"
            )));
        }
    }
    let names = targets();
    let mut out: Vec<Monitor> = Vec::new();
    for h in handles {
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if !unsafe { GetMonitorInfoW(h, &mut mi as *mut MONITORINFOEXW as *mut MONITORINFO) }
            .as_bool()
        {
            continue;
        }
        let gdi_name = wide_to_string(&mi.szDevice);
        let rc = mi.monitorInfo.rcMonitor;
        let (mut x, mut y, mut w, mut hgt) = (
            rc.left,
            rc.top,
            (rc.right - rc.left) as u32,
            (rc.bottom - rc.top) as u32,
        );
        let mut dm = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        let mut refresh = None;
        if unsafe {
            EnumDisplaySettingsW(PCWSTR(mi.szDevice.as_ptr()), ENUM_CURRENT_SETTINGS, &mut dm)
        }
        .as_bool()
            && dm.dmPelsWidth > 0
            && dm.dmPelsHeight > 0
        {
            w = dm.dmPelsWidth;
            hgt = dm.dmPelsHeight;
            let pos = unsafe { dm.Anonymous1.Anonymous2.dmPosition };
            x = pos.x;
            y = pos.y;
            // 0 and 1 stand for the hardware's default rate.
            refresh = (dm.dmDisplayFrequency > 1).then_some(dm.dmDisplayFrequency);
        }
        let (mut dx, mut dy) = (0u32, 0u32);
        let scale = match unsafe { GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) } {
            Ok(()) if dx > 0 => dx as f32 / 96.0,
            _ => 1.0,
        };
        let target = names.get(&gdi_name);
        let number = gdi_name
            .trim_start_matches(r"\\.\DISPLAY")
            .parse::<u32>()
            .ok();
        let name = match (target.map(|t| t.friendly.as_str()), number) {
            (Some(f), _) if !f.is_empty() => f.to_string(),
            (_, Some(n)) => format!("Display {n}"),
            _ => gdi_name.clone(),
        };
        let key = target
            .map(|t| t.path.as_str())
            .filter(|p| !p.is_empty())
            .unwrap_or(&gdi_name);
        let mut id = (fnv1a(key.bytes()) as u32).max(1);
        while out.iter().any(|m| m.info.id == id) {
            id = id.wrapping_add(1).max(1);
        }
        out.push(Monitor {
            info: DisplayInfo {
                id,
                name,
                width: w,
                height: hgt,
                scale,
                x,
                y,
                primary: mi.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
            },
            gdi_name,
            refresh,
        });
    }
    out.sort_by_key(|m| (!m.info.primary, m.info.x, m.info.y));
    Ok(out)
}

/// The monitor with `id`; 0 picks the primary one.
pub fn find(id: u32) -> Result<Monitor> {
    let all = monitors()?;
    if id == 0 {
        return all.into_iter().next().ok_or(MediaError::NoDisplay(0));
    }
    all.into_iter()
        .find(|m| m.info.id == id)
        .ok_or(MediaError::NoDisplay(id))
}
