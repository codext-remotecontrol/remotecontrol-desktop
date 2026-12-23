//! Whether a file comes from us, and which version it is.

use std::ffi::c_void;
use std::path::Path;

use ::windows::Win32::Foundation::{HANDLE, HWND, INVALID_HANDLE_VALUE};
use ::windows::Win32::Security::Cryptography::{
    CERT_NAME_ATTR_TYPE, CertGetNameStringW, szOID_COMMON_NAME,
};
use ::windows::Win32::Security::WinTrust::{
    WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO,
    WTD_CHOICE_FILE, WTD_DISABLE_MD2_MD4, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE,
    WTD_STATEACTION_VERIFY, WTD_UI_NONE, WTHelperGetProvCertFromChain,
    WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData, WinVerifyTrust,
};
use ::windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use ::windows::core::{HRESULT, HSTRING, PCWSTR};

use crate::{Result, failed};

/// The file carries a valid Authenticode signature whose certificate has exactly this common name.
pub fn verify(path: &Path, publisher: &str) -> Result<()> {
    let name = HSTRING::from(path.as_os_str());
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(name.as_ptr()),
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut file },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_DISABLE_MD2_MD4,
        ..Default::default()
    };
    let mut check = || unsafe {
        let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let window = HWND(INVALID_HANDLE_VALUE.0);
        let code = WinVerifyTrust(window, &mut action, (&raw mut data).cast());
        let signer = if code == 0 {
            signer(data.hWVTStateData)
        } else {
            None
        };
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(window, &mut action, (&raw mut data).cast());
        (code, signer)
    };
    match check() {
        (0, Some(name)) if name == publisher => Ok(()),
        (0, name) => Err(failed(format!("signed by {}", name.unwrap_or_default()))),
        (code, _) => Err(failed(format!("signature: {}", HRESULT(code).message()))),
    }
}

unsafe fn signer(state: HANDLE) -> Option<String> {
    let mut name = [0u16; 256];
    let len = unsafe {
        let provider = WTHelperProvDataFromStateData(state);
        if provider.is_null() {
            return None;
        }
        let signer = WTHelperGetProvSignerFromChain(provider, 0, false, 0);
        if signer.is_null() {
            return None;
        }
        let leaf = WTHelperGetProvCertFromChain(signer, 0).as_ref()?;
        let attribute = szOID_COMMON_NAME.as_ptr().cast::<c_void>();
        CertGetNameStringW(
            leaf.pCert,
            CERT_NAME_ATTR_TYPE,
            0,
            Some(attribute),
            Some(&mut name),
        )
    };
    String::from_utf16(&name[..(len as usize).checked_sub(1)?]).ok()
}

/// `ProductVersion` as the file's properties show it.
pub fn product_version(path: &Path) -> Option<String> {
    let path = HSTRING::from(path.as_os_str());
    let size = unsafe { GetFileVersionInfoSizeW(&path, None) };
    let mut info = vec![0u32; size.div_ceil(4) as usize];
    unsafe { GetFileVersionInfoW(&path, None, size, info.as_mut_ptr().cast()).ok()? };
    let find = |name: &str| {
        let (mut value, mut len) = (std::ptr::null_mut(), 0);
        let found = unsafe {
            VerQueryValueW(
                info.as_ptr().cast(),
                &HSTRING::from(name),
                &mut value,
                &mut len,
            )
        };
        (found.as_bool() && len > 0).then_some((value, len as usize))
    };
    let (languages, len) = find(r"\VarFileInfo\Translation")?;
    if len < 4 {
        return None;
    }
    let [language, codepage] = unsafe { languages.cast::<[u16; 2]>().read_unaligned() };
    let (text, len) = find(&format!(
        r"\StringFileInfo\{language:04x}{codepage:04x}\ProductVersion"
    ))?;
    let text = unsafe { std::slice::from_raw_parts(text.cast::<u16>(), len) };
    Some(
        String::from_utf16_lossy(text)
            .trim_end_matches('\0')
            .trim()
            .to_string(),
    )
}
