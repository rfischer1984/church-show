//! The sign-in token, kept in the system's password store (macOS Keychain, Windows
//! Credential Manager), never in a settings file.

use crate::syncserver::ServerName;

#[cfg(all(not(test), any(target_os = "macos", windows)))]
const SERVICE: &str = "Church Show sync";

/// Where sign-ins are kept.
enum Place {
    System,
    /// Test copies (the `sandbox` build feature) with OPENPRESENTER_TEST_KEYCHAIN set.
    File(std::path::PathBuf),
    /// OPENPRESENTER_TEST_KEYCHAIN set in a normal build: nothing is saved in a file, and the
    /// real sign-in stays out of the test.
    Nowhere,
}

fn place() -> Place {
    place_for(std::env::var_os("OPENPRESENTER_TEST_KEYCHAIN").is_some(), cfg!(feature = "sandbox"))
}

fn place_for(testing: bool, sandbox: bool) -> Place {
    match (testing, sandbox) {
        (false, _) => Place::System,
        (true, true) => Place::File(churchshow::platform::app_dir().join("test-keychain.json")),
        (true, false) => Place::Nowhere,
    }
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

/// The sign-in saved for this server. The server's name is the account name.
pub fn get(server: &ServerName) -> Option<String> {
    let account = &server.saved();
    match place() {
        Place::System => store::get(account),
        Place::File(f) => test_get(&f, account),
        Place::Nowhere => None,
    }
}

pub fn set(server: &ServerName, secret: &str) -> Result<(), String> {
    let account = &server.saved();
    match place() {
        Place::System => store::set(account, secret),
        Place::File(f) => {
            test_set(&f, account, Some(secret));
            Ok(())
        }
        Place::Nowhere => Err("OPENPRESENTER_TEST_KEYCHAIN is set, so this copy of Church Show can't save a sign-in. Start Church Show without it.".into()),
    }
}

pub fn delete(server: &ServerName) {
    let account = &server.saved();
    match place() {
        Place::System => store::delete(account),
        Place::File(f) => test_set(&f, account, None),
        Place::Nowhere => {}
    }
}

/// Tests never touch the real sign-ins.
#[cfg(test)]
mod store {
    use std::collections::HashMap;
    use std::sync::Mutex;

    static KEPT: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

    pub fn get(account: &str) -> Option<String> {
        KEPT.lock().unwrap().as_ref()?.get(account).cloned()
    }

    pub fn set(account: &str, secret: &str) -> Result<(), String> {
        KEPT.lock().unwrap().get_or_insert_default().insert(account.into(), secret.into());
        Ok(())
    }

    pub fn delete(account: &str) {
        KEPT.lock().unwrap().get_or_insert_default().remove(account);
    }
}

#[cfg(all(not(test), target_os = "macos"))]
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

#[cfg(all(not(test), windows))]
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

#[cfg(not(any(test, target_os = "macos", windows)))]
mod store {
    pub fn get(_account: &str) -> Option<String> {
        None
    }
    pub fn set(_account: &str, _secret: &str) -> Result<(), String> {
        Err("Saving the sign-in isn't available on this system.".into())
    }
    pub fn delete(_account: &str) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_test_build_puts_sign_ins_in_a_file() {
        assert!(matches!(place_for(false, false), Place::System));
        assert!(matches!(place_for(false, true), Place::System));
        assert!(matches!(place_for(true, true), Place::File(_)));
        assert!(matches!(place_for(true, false), Place::Nowhere));
    }
}
