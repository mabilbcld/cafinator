#![cfg(windows)]

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::ptr;
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ,
};

const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "CaffeineRS";

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

/// Returns `true` if `CaffeineRS` is registered in the current user's Windows startup Run key.
pub fn is_enabled() -> bool {
    let subkey = to_wide(RUN_SUBKEY);
    let value_name = to_wide(VALUE_NAME);
    let mut hkey = ptr::null_mut();

    unsafe {
        let status = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_QUERY_VALUE,
            &mut hkey,
        );
        if status != ERROR_SUCCESS {
            return false;
        }

        let mut data_type: u32 = 0;
        let mut data_len: u32 = 0;
        let query_status = RegQueryValueExW(
            hkey,
            value_name.as_ptr(),
            ptr::null(),
            &mut data_type,
            ptr::null_mut(),
            &mut data_len,
        );
        RegCloseKey(hkey);
        query_status == ERROR_SUCCESS && data_len > 0
    }
}

/// Enables or disables starting Caffeine-RS automatically when Windows signs in.
pub fn set_enabled(enable: bool) -> Result<(), String> {
    let subkey = to_wide(RUN_SUBKEY);
    let value_name = to_wide(VALUE_NAME);
    let mut hkey = ptr::null_mut();

    unsafe {
        let status = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        );
        if status != ERROR_SUCCESS {
            return Err(format!("Failed to open Run registry key (code {}).", status));
        }

        let result = if enable {
            let exe_path = std::env::current_exe()
                .map_err(|e| format!("Could not resolve executable path: {}", e))?;
            let quoted = format!("\"{}\"", exe_path.display());
            let wide_val = to_wide(&quoted);
            let byte_len = (wide_val.len() * std::mem::size_of::<u16>()) as u32;

            let set_status = RegSetValueExW(
                hkey,
                value_name.as_ptr(),
                0,
                REG_SZ,
                wide_val.as_ptr() as *const u8,
                byte_len,
            );
            if set_status == ERROR_SUCCESS {
                Ok(())
            } else {
                Err(format!("Failed to write Run registry value (code {}).", set_status))
            }
        } else {
            let del_status = RegDeleteValueW(hkey, value_name.as_ptr());
            if del_status == ERROR_SUCCESS {
                Ok(())
            } else {
                // Ignore if already absent
                Ok(())
            }
        };

        RegCloseKey(hkey);
        result
    }
}
