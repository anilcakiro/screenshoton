//! Small safe wrappers around the Windows registry APIs used by the app.
//!
//! Three features live on top of these helpers: settings/theme in
//! `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes`, PrintScreen ownership
//! in `HKCU\Control Panel\Keyboard`, autostart in `...\CurrentVersion\Run`, and the
//! theme watcher that blocks on `RegNotifyChangeKeyValue`.

use windows::core::PCWSTR;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegNotifyChangeKeyValue, RegOpenKeyExW,
    RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, REG_DWORD,
    REG_NOTIFY_CHANGE_LAST_SET, REG_OPTION_NON_VOLATILE, REG_SAM_FLAGS, REG_SZ, REG_VALUE_TYPE,
};

/// Encodes a Rust string as a NUL terminated UTF-16 buffer for Win32 calls.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Builds a `PCWSTR` pointing at a NUL terminated UTF-16 buffer.
fn pcwstr(buffer: &[u16]) -> PCWSTR {
    PCWSTR::from_raw(buffer.as_ptr())
}

/// Formats a failed `WIN32_ERROR` with the operation that produced it.
fn win32_error(operation: &str, error: WIN32_ERROR) -> String {
    format!("{operation} failed (win32 {})", error.0)
}

/// An open handle to a `HKEY_CURRENT_USER` subkey. Closed on drop.
pub struct RegKey(HKEY);

// Registry handles are only used synchronously on the thread that opened them.
impl RegKey {
    /// Opens an existing subkey under `HKEY_CURRENT_USER`.
    pub fn open(subkey: &str, access: REG_SAM_FLAGS) -> Result<Self, String> {
        let path = wide(subkey);
        let mut handle = HKEY::default();
        let error =
            unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, pcwstr(&path), None, access, &mut handle) };
        if error == ERROR_SUCCESS {
            Ok(Self(handle))
        } else {
            Err(win32_error(&format!("RegOpenKeyExW({subkey})"), error))
        }
    }

    /// Opens a subkey under `HKEY_CURRENT_USER`, creating it when missing.
    pub fn create(subkey: &str, access: REG_SAM_FLAGS) -> Result<Self, String> {
        let path = wide(subkey);
        let mut handle = HKEY::default();
        let error = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                pcwstr(&path),
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                access,
                None,
                &mut handle,
                None,
            )
        };
        if error == ERROR_SUCCESS {
            Ok(Self(handle))
        } else {
            Err(win32_error(&format!("RegCreateKeyExW({subkey})"), error))
        }
    }

    /// Writes a `REG_DWORD` value.
    pub fn set_dword(&self, name: &str, value: u32) -> Result<(), String> {
        let value_name = wide(name);
        let bytes = value.to_le_bytes();
        let error =
            unsafe { RegSetValueExW(self.0, pcwstr(&value_name), None, REG_DWORD, Some(&bytes)) };
        if error == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(win32_error(&format!("RegSetValueExW({name})"), error))
        }
    }

    /// Writes a `REG_SZ` value (UTF-16, including the terminating NUL).
    pub fn set_string(&self, name: &str, value: &str) -> Result<(), String> {
        let value_name = wide(name);
        let data = wide(value);
        // SAFETY: `data` is a live UTF-16 buffer for the duration of the call.
        let bytes = unsafe {
            std::slice::from_raw_parts(data.as_ptr() as *const u8, data.len() * size_of::<u16>())
        };
        let error =
            unsafe { RegSetValueExW(self.0, pcwstr(&value_name), None, REG_SZ, Some(bytes)) };
        if error == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(win32_error(&format!("RegSetValueExW({name})"), error))
        }
    }

    /// Deletes a value. A value that is already missing counts as success.
    pub fn delete_value(&self, name: &str) -> Result<(), String> {
        let value_name = wide(name);
        let error = unsafe { RegDeleteValueW(self.0, pcwstr(&value_name)) };
        if error == ERROR_SUCCESS || error == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            Err(win32_error(&format!("RegDeleteValueW({name})"), error))
        }
    }

    /// Reads a `REG_DWORD` value; returns `None` when missing or of another type.
    pub fn query_dword(&self, name: &str) -> Option<u32> {
        let value_name = wide(name);
        let mut kind = REG_VALUE_TYPE::default();
        let mut data = [0u8; 4];
        let mut length = data.len() as u32;
        let error = unsafe {
            RegQueryValueExW(
                self.0,
                pcwstr(&value_name),
                None,
                Some(&mut kind),
                Some(data.as_mut_ptr()),
                Some(&mut length),
            )
        };
        if error == ERROR_SUCCESS && kind == REG_DWORD && length >= 4 {
            Some(u32::from_le_bytes(data))
        } else {
            None
        }
    }

    /// Blocks until a value under this key is modified.
    ///
    /// Used by the theme watcher; the call is synchronous and has no timeout.
    pub fn notify_last_set_change(&self) -> Result<(), String> {
        let error = unsafe {
            RegNotifyChangeKeyValue(self.0, false, REG_NOTIFY_CHANGE_LAST_SET, None, false)
        };
        if error == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(win32_error("RegNotifyChangeKeyValue", error))
        }
    }
}

impl Drop for RegKey {
    /// Closes the registry handle.
    fn drop(&mut self) {
        // SAFETY: `self.0` is a handle returned by RegOpenKeyExW/RegCreateKeyExW.
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}
