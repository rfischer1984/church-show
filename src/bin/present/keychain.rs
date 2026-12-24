//! The sign-in token, kept in the system's password store (macOS Keychain, Windows
//! Credential Manager), never in a settings file.

const SERVICE: &str = "Church Show sync";

/// Testing: OPENPRESENTER_TEST_KEYCHAIN keeps sign-ins in a file in the app folder
/// instead of the real Keychain.
fn test_file() -> Option<std::path::PathBuf> {
    std::env::var_os("OPENPRESENTER_TEST_KEYCHAIN").map(|_| churchshow::platform::app_dir().join("test-keychain.json"))
}

fn test_get(f: &std::path::Path, account: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(f).ok()?).ok()?;
    v[account].as_str().map(str::to_string)
}

fn test_set(f: &std::path::Path, account: &str, secret: Option<&str>) {
    let mut v: serde_json::Value = std::fs::read(f).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_else(|| serde_json::json!({}));
    match secret {
        Some(s) => v[account] = s.into(),
        None => {
            if let Some(o) = v.as_object_mut() {
                o.remove(account);
            }
        }
    }
    let _ = std::fs::write(f, v.to_string());
}

pub fn get(account: &str) -> Option<String> {
    match test_file() {
        Some(f) => test_get(&f, account),
        None => store::get(account),
    }
}

pub fn set(account: &str, secret: &str) -> Result<(), String> {
    match test_file() {
        Some(f) => {
            test_set(&f, account, Some(secret));
            Ok(())
        }
        None => store::set(account, secret),
    }
}

pub fn delete(account: &str) {
    match test_file() {
        Some(f) => test_set(&f, account, None),
        None => store::delete(account),
    }
}

#[cfg(target_os = "macos")]
mod store {
    use super::SERVICE;

    pub fn get(account: &str) -> Option<String> {
        security_framework::passwords::get_generic_password(SERVICE, account).ok().and_then(|b| String::from_utf8(b).ok())
    }

    pub fn set(account: &str, secret: &str) -> Result<(), String> {
        security_framework::passwords::set_generic_password(SERVICE, account, secret.as_bytes()).map_err(|e| format!("Church Show couldn't save the sign-in in the Keychain ({e})."))
    }

    pub fn delete(account: &str) {
        let _ = security_framework::passwords::delete_generic_password(SERVICE, account);
    }
}

#[cfg(windows)]
mod store {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::Security::Credentials::{CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn target(account: &str) -> Vec<u16> {
        wide(&format!("{}: {account}", super::SERVICE))
    }

    pub fn get(account: &str) -> Option<String> {
        let t = target(account);
        let mut cred: *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: CredReadW fills `cred` with a block we free with CredFree.
        unsafe {
            if CredReadW(t.as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred) == 0 {
                return None;
            }
            let c = &*cred;
            if c.CredentialBlob.is_null() || c.CredentialBlobSize == 0 {
                CredFree(cred as *const _);
                return None;
            }
            let bytes = std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec();
            CredFree(cred as *const _);
            String::from_utf8(bytes).ok()
        }
    }

    pub fn set(account: &str, secret: &str) -> Result<(), String> {
        let t = target(account);
        let user = wide(account);
        let blob = secret.as_bytes();
        let cred = CREDENTIALW {
            Flags: 0,
            Type: CRED_TYPE_GENERIC,
            TargetName: t.as_ptr() as *mut u16,
            Comment: std::ptr::null_mut(),
            LastWritten: FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 },
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_ptr() as *mut u8,
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            AttributeCount: 0,
            Attributes: std::ptr::null_mut(),
            TargetAlias: std::ptr::null_mut(),
            UserName: user.as_ptr() as *mut u16,
        };
        // SAFETY: every pointer in `cred` outlives the call.
        if unsafe { CredWriteW(&cred, 0) } == 0 {
            return Err("Church Show couldn't save the sign-in in Windows Credential Manager.".into());
        }
        Ok(())
    }

    pub fn delete(account: &str) {
        let t = target(account);
        // SAFETY: `t` is a valid wide string for the call.
        unsafe {
            CredDeleteW(t.as_ptr(), CRED_TYPE_GENERIC, 0);
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod store {
    pub fn get(_account: &str) -> Option<String> {
        None
    }
    pub fn set(_account: &str, _secret: &str) -> Result<(), String> {
        Err("Saving the sign-in isn't available on this system.".into())
    }
    pub fn delete(_account: &str) {}
}
