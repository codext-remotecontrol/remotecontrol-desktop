//! Access rights, always set explicitly, and what the installer needs from its token.

use std::ffi::c_void;
use std::fs::File;
use std::path::Path;

use ::windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GENERIC_WRITE, HANDLE, HLOCAL, LUID};
use ::windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
    ConvertStringSidToSidW, SDDL_REVISION_1, SE_FILE_OBJECT, SetNamedSecurityInfoW,
};
use ::windows::Win32::Security::{
    ACL, AdjustTokenPrivileges, CreateWellKnownSid, DACL_SECURITY_INFORMATION,
    GetSecurityDescriptorDacl, GetSecurityDescriptorOwner, GetTokenInformation,
    LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, OWNER_SECURITY_INFORMATION,
    PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SE_PRIVILEGE_ENABLED,
    SECURITY_ATTRIBUTES, SECURITY_MAX_SID_SIZE, SetTokenInformation, TOKEN_ACCESS_MASK,
    TOKEN_ADJUST_DEFAULT, TOKEN_ADJUST_PRIVILEGES, TOKEN_OWNER, TOKEN_PRIVILEGES, TOKEN_QUERY,
    TOKEN_USER, TokenOwner, TokenUser, WinBuiltinAdministratorsSid,
};
use ::windows::Win32::Storage::FileSystem::{
    CREATE_NEW, CreateDirectoryW, CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_NONE,
};
use ::windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use ::windows::core::{BOOL, HSTRING, Owned, PCWSTR, PWSTR, Result};

use super::own;

/// The service's folder: everyone may read it, run the copy and see how the service is doing.
pub const BASE: &str = "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)";
pub const PRIVATE: &str = "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";
const PRIVATE_OBJECT: &str = "D:P(A;;GA;;;SY)(A;;GA;;;BA)";

pub fn inbox(owner: &str) -> String {
    format!("{PRIVATE}(A;OICI;0x1301bf;;;{owner})")
}

struct Descriptor(Owned<HLOCAL>);

impl Descriptor {
    fn parse(sddl: &str) -> Result<Self> {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                &HSTRING::from(sddl),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )?;
            Ok(Self(Owned::new(HLOCAL(sd.0))))
        }
    }

    fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0.0,
            bInheritHandle: BOOL(0),
        }
    }
}

/// Runs `create` with attributes that let only SYSTEM and administrators open the new object.
pub fn private<T>(create: impl FnOnce(&SECURITY_ATTRIBUTES) -> Result<T>) -> Result<T> {
    create(&Descriptor::parse(PRIVATE_OBJECT)?.attributes())
}

pub fn private_file(path: &Path) -> Result<File> {
    let path = HSTRING::from(path.as_os_str());
    private(|attributes| unsafe {
        CreateFileW(
            &path,
            GENERIC_WRITE.0,
            FILE_SHARE_NONE,
            Some(attributes),
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
    })
    .map(|h| own(h).into())
}

/// Creates a folder with these access rights, or gives them to the one that is there.
pub fn folder(path: &Path, sddl: &str) -> Result<()> {
    let name = HSTRING::from(path.as_os_str());
    let descriptor = Descriptor::parse(sddl)?;
    match unsafe { CreateDirectoryW(&name, Some(&descriptor.attributes())) } {
        Err(e) if e.code() == ERROR_ALREADY_EXISTS.to_hresult() => {
            if !std::fs::symlink_metadata(path)?.is_dir() {
                return Err(e);
            }
        }
        created => return created,
    }
    let sd = PSECURITY_DESCRIPTOR(descriptor.0.0);
    let (mut owner, mut dacl) = (PSID::default(), std::ptr::null_mut::<ACL>());
    let (mut present, mut defaulted) = (BOOL(0), BOOL(0));
    unsafe {
        GetSecurityDescriptorOwner(sd, &mut owner, &mut defaulted)?;
        GetSecurityDescriptorDacl(sd, &mut present, &mut dacl, &mut defaulted)?;
        SetNamedSecurityInfoW(
            &name,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION
                | DACL_SECURITY_INFORMATION
                | PROTECTED_DACL_SECURITY_INFORMATION,
            Some(owner),
            None,
            Some(dacl),
            None,
        )
        .ok()
    }
}

fn token(access: TOKEN_ACCESS_MASK) -> Result<Owned<HANDLE>> {
    let mut token = HANDLE::default();
    unsafe {
        OpenProcessToken(GetCurrentProcess(), access, &mut token)?;
        Ok(Owned::new(token))
    }
}

/// Whatever this process creates from here on belongs to the administrators, not to the one who agreed: an owner may
/// always change the access rights. Fails without administrator rights.
pub fn own_as_administrators() -> Result<()> {
    let mut sid = [0u32; SECURITY_MAX_SID_SIZE as usize / 4];
    let mut len = size_of_val(&sid) as u32;
    let owner = TOKEN_OWNER {
        Owner: PSID(sid.as_mut_ptr().cast()),
    };
    unsafe {
        CreateWellKnownSid(
            WinBuiltinAdministratorsSid,
            None,
            Some(owner.Owner),
            &mut len,
        )?;
        SetTokenInformation(
            *token(TOKEN_ADJUST_DEFAULT)?,
            TokenOwner,
            (&raw const owner).cast(),
            size_of::<TOKEN_OWNER>() as u32,
        )
    }
}

pub fn enable_privilege(name: PCWSTR) -> Result<()> {
    let mut luid = LUID::default();
    unsafe {
        LookupPrivilegeValueW(None, name, &mut luid)?;
        let privileges = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: luid,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };
        let token = token(TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY)?;
        AdjustTokenPrivileges(*token, false, Some(&privileges), 0, None, None)
    }
}

unsafe fn sid_string(sid: PSID) -> Result<String> {
    let mut text = PWSTR::null();
    unsafe {
        ConvertSidToStringSidW(sid, &mut text)?;
        let _free = Owned::new(HLOCAL(text.0.cast::<c_void>()));
        Ok(text.to_string()?)
    }
}

/// SID of the user this process runs as.
pub fn user_sid() -> Result<String> {
    let mut buf = [0u64; 32];
    let mut len = 0;
    unsafe {
        GetTokenInformation(
            *token(TOKEN_QUERY)?,
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            size_of_val(&buf) as u32,
            &mut len,
        )?;
        sid_string((*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid)
    }
}

/// The SID of a person's account (local, domain or Entra) in its canonical form; a group could mean everybody.
pub fn account_sid(text: &str) -> Option<String> {
    let mut sid = PSID::default();
    let text = unsafe {
        ConvertStringSidToSidW(&HSTRING::from(text), &mut sid).ok()?;
        let _free = Owned::new(HLOCAL(sid.0));
        sid_string(sid).ok()?
    };
    (text.starts_with("S-1-5-21-") || text.starts_with("S-1-12-1-")).then_some(text)
}
