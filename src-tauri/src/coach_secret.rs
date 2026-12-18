//! User-scoped native credential storage. No plaintext fallback.
const UNAVAILABLE: &str = "Системное хранилище ключей недоступно.";
const MAX_SECRET: usize = 2048;

pub(crate) fn available() -> bool {
    cfg!(windows)
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::{fmt::Write, ptr, slice};
    use windows_sys::Win32::{
        Foundation::ERROR_NOT_FOUND,
        Security::Credentials::{
            CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE,
            CRED_TYPE_GENERIC,
        },
    };

    // Credential Manager compares target names case-insensitively. Hex preserves
    // case-sensitive endpoint paths and keeps subcomponents isolated.
    fn target(scope: &str) -> Vec<u16> {
        let mut id = String::from("osu-replay-studio:");
        for b in scope.bytes() {
            let _ = write!(id, "{b:02x}");
        }
        id.encode_utf16().chain([0]).collect()
    }

    fn missing() -> bool {
        std::io::Error::last_os_error().raw_os_error() == Some(ERROR_NOT_FOUND as i32)
    }

    pub(super) fn read(scope: &str) -> Result<Option<String>, String> {
        let target = target(scope);
        let mut credential: *mut CREDENTIALW = ptr::null_mut();
        // SAFETY: NUL terminated target and valid output pointer. CredReadW
        // allocates a single block owned until CredFree.
        if unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut credential) } == 0 {
            return if missing() {
                Ok(None)
            } else {
                Err(UNAVAILABLE.into())
            };
        }
        if credential.is_null() {
            return Err(UNAVAILABLE.into());
        }
        let result = unsafe {
            let entry = &*credential;
            let len = entry.CredentialBlobSize as usize;
            if entry.CredentialBlob.is_null() || len == 0 || len > MAX_SECRET {
                Err(UNAVAILABLE.into())
            } else {
                std::str::from_utf8(slice::from_raw_parts(entry.CredentialBlob, len))
                    .map(|s| Some(s.to_owned()))
                    .map_err(|_| UNAVAILABLE.into())
            }
        };
        unsafe {
            CredFree(credential.cast());
        }
        result
    }

    pub(super) fn write(scope: &str, secret: &str) -> Result<(), String> {
        let mut target = target(scope);
        let mut key = secret.as_bytes().to_vec();
        let entry = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: target.as_mut_ptr(),
            CredentialBlobSize: key.len() as u32,
            CredentialBlob: key.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..CREDENTIALW::default()
        };
        // SAFETY: both mutable buffers outlive this synchronous copy, and
        // the size describes only the actual credential bytes.
        let written = unsafe { CredWriteW(&entry, 0) };
        key.fill(0);
        if written == 0 {
            Err(UNAVAILABLE.into())
        } else {
            Ok(())
        }
    }

    pub(super) fn clear(scope: &str) -> Result<(), String> {
        let target = target(scope);
        // SAFETY: NUL terminated target, documented type and flags.
        if unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) } != 0 || missing() {
            Ok(())
        } else {
            Err(UNAVAILABLE.into())
        }
    }
}

pub(crate) fn read(scope: &str) -> Result<Option<String>, String> {
    #[cfg(windows)]
    {
        platform::read(scope)
    }
    #[cfg(not(windows))]
    {
        let _ = scope;
        Err(UNAVAILABLE.into())
    }
}
pub(crate) fn write(scope: &str, secret: &str) -> Result<(), String> {
    if secret.is_empty() || secret.len() > MAX_SECRET {
        return Err("Недопустимый размер секрета.".into());
    }
    #[cfg(windows)]
    {
        platform::write(scope, secret)
    }
    #[cfg(not(windows))]
    {
        let _ = scope;
        Err(UNAVAILABLE.into())
    }
}
pub(crate) fn clear(scope: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        platform::clear(scope)
    }
    #[cfg(not(windows))]
    {
        let _ = scope;
        Err(UNAVAILABLE.into())
    }
}
