use std::env;

pub fn is_msix_packaged() -> bool {
    #[cfg(target_os = "windows")]
    if os::is_msix_packaged() {
        return true;
    }
    if let Ok(exe) = env::current_exe() {
        let lower = exe.to_string_lossy().to_ascii_lowercase();
        return lower.contains("\\windowsapps\\") || lower.contains("/windowsapps/");
    }
    false
}

pub fn is_mas_sandboxed() -> bool {
    #[cfg(target_os = "macos")]
    {
        if cfg!(feature = "mac-app-store") {
            return true;
        }
        if env::var_os("APP_SANDBOX_CONTAINER_ID").is_some() {
            return true;
        }
        if let Ok(exe) = env::current_exe() {
            if exe
                .parent()
                .and_then(|p| p.parent())
                .map(|c| c.join("_MASReceipt").join("receipt").exists())
                .unwrap_or(false)
            {
                return true;
            }
        }
        false
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

pub fn is_store_packaged() -> bool {
    is_msix_packaged() || is_mas_sandboxed()
}

pub fn is_installed_build() -> bool {
    #[cfg(target_os = "windows")]
    {
        return os::is_running_from_installed_dir();
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

pub fn no_register_override() -> bool {
    std::env::var("DESKBRIDGE_NO_REGISTER")
        .ok()
        .map(|v| v.trim() == "1" || v.trim().eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

pub fn can_start_at_login() -> bool {
    !is_store_packaged()
}

pub fn sync_login_item(enabled: bool) {
    if !can_start_at_login() || no_register_override() {
        return;
    }
    os::sync_login_item(enabled);
}

pub fn register_windows_associations() {
    if is_msix_packaged() || no_register_override() {
        return;
    }
    os::register_associations();
}

#[cfg(target_os = "windows")]
mod os {
    use std::env;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr;
    use windows::core::{s, w};
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegEnumKeyExW, RegOpenKeyExW,
        RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_ENUMERATE_SUB_KEYS,
        KEY_READ, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
    };

    pub fn is_msix_packaged() -> bool {
        unsafe {
            let Ok(k32) = GetModuleHandleW(w!("kernel32.dll")) else {
                return false;
            };
            let Some(proc) = GetProcAddress(k32, s!("GetCurrentPackageFullName")) else {
                return false;
            };
            type FnGetCurrentPackageFullName = unsafe extern "system" fn(*mut u32, *mut u16) -> i32;
            let func: FnGetCurrentPackageFullName = std::mem::transmute(proc);
            let mut len: u32 = 0;
            let rc = func(&mut len, ptr::null_mut());
            // ERROR_SUCCESS (0) or ERROR_INSUFFICIENT_BUFFER (122) means packaged; APPMODEL_ERROR_NO_PACKAGE (15700) means unpackaged.
            rc == 0 || rc == 122
        }
    }

    fn read_reg_sz(subkey: &str, value_name: &str) -> Option<String> {
        let subkey_w = to_wide(subkey);
        let val_w = to_wide(value_name);
        let mut hkey: HKEY = ptr::null_mut();
        let rc = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                subkey_w.as_ptr(),
                0,
                KEY_READ,
                &mut hkey,
            )
        };
        if rc != 0 || hkey.is_null() {
            return None;
        }
        let mut reg_type: u32 = 0;
        let mut bytes_len: u32 = 0;
        let q1 = unsafe {
            RegQueryValueExW(
                hkey,
                val_w.as_ptr(),
                ptr::null(),
                &mut reg_type,
                ptr::null_mut(),
                &mut bytes_len,
            )
        };
        if q1 != 0 || reg_type != REG_SZ || bytes_len < 2 {
            unsafe {
                RegCloseKey(hkey);
            }
            return None;
        }
        let mut buf = vec![0u16; (bytes_len as usize + 1) / 2];
        let q2 = unsafe {
            RegQueryValueExW(
                hkey,
                val_w.as_ptr(),
                ptr::null(),
                &mut reg_type,
                buf.as_mut_ptr() as *mut u8,
                &mut bytes_len,
            )
        };
        unsafe {
            RegCloseKey(hkey);
        }
        if q2 != 0 {
            return None;
        }
        let nul = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..nul]))
    }

    fn installed_dir_from_registry() -> Option<String> {
        read_reg_sz("Software\\DeskBridge", "InstallDir")
            .map(|s| {
                let mut trimmed = s.trim().trim_end_matches(['\\', '/']).to_string();
                let b = trimmed.as_bytes();
                if b.len() == 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
                    trimmed.push('\\');
                }
                trimmed
            })
            .filter(|s| !s.is_empty() && Path::new(s).exists())
    }

    pub fn is_running_from_installed_dir() -> bool {
        let Some(install_dir) = installed_dir_from_registry() else {
            return false;
        };
        let Ok(exe) = env::current_exe() else {
            return false;
        };
        let installed_exe = Path::new(&install_dir).join("DeskBridge.exe");
        let cur_canon = std::fs::canonicalize(&exe).unwrap_or(exe);
        let inst_canon = std::fs::canonicalize(&installed_exe).unwrap_or(installed_exe);
        cur_canon
            .to_string_lossy()
            .eq_ignore_ascii_case(&inst_canon.to_string_lossy())
    }

    fn is_msix_package_installed() -> bool {
        let subkey_w = to_wide(
            "Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppModel\\Repository\\Packages",
        );
        let mut hkey: HKEY = ptr::null_mut();
        let rc = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                subkey_w.as_ptr(),
                0,
                KEY_ENUMERATE_SUB_KEYS,
                &mut hkey,
            )
        };
        if rc != 0 || hkey.is_null() {
            return false;
        }
        let mut idx = 0u32;
        let mut found = false;
        let mut name_buf = [0u16; 256];
        loop {
            let mut name_len = name_buf.len() as u32;
            let er = unsafe {
                RegEnumKeyExW(
                    hkey,
                    idx,
                    name_buf.as_mut_ptr(),
                    &mut name_len,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                )
            };
            if er != 0 {
                break;
            }
            let s = String::from_utf16_lossy(&name_buf[..name_len as usize]);
            if s.to_ascii_lowercase().starts_with("kabronkline.deskbridgesupport_") {
                found = true;
                break;
            }
            idx += 1;
        }
        unsafe {
            RegCloseKey(hkey);
        }
        found
    }

    fn should_yield_to_installed_build() -> bool {
        if let Some(install_dir) = installed_dir_from_registry() {
            let installed_exe = Path::new(&install_dir).join("DeskBridge.exe");
            if installed_exe.is_file() && !is_running_from_installed_dir() {
                return true;
            }
        }
        !super::is_msix_packaged() && is_msix_package_installed()
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    fn set_reg_sz(subkey: &str, value_name: Option<&str>, data: &str) {
        let subkey_w = to_wide(subkey);
        let mut hkey: HKEY = ptr::null_mut();
        let rc = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                subkey_w.as_ptr(),
                0,
                ptr::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                ptr::null(),
                &mut hkey,
                ptr::null_mut(),
            )
        };
        if rc != 0 || hkey.is_null() {
            return;
        }
        let val_w = value_name.map(to_wide);
        let data_w = to_wide(data);
        unsafe {
            RegSetValueExW(
                hkey,
                val_w.as_ref().map(|v| v.as_ptr()).unwrap_or(ptr::null()),
                0,
                REG_SZ,
                data_w.as_ptr() as *const u8,
                (data_w.len() * 2) as u32,
            );
            RegCloseKey(hkey);
        }
    }

    fn delete_reg_value(subkey: &str, value_name: &str) {
        let subkey_w = to_wide(subkey);
        let mut hkey: HKEY = ptr::null_mut();
        let rc = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                subkey_w.as_ptr(),
                0,
                ptr::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                ptr::null(),
                &mut hkey,
                ptr::null_mut(),
            )
        };
        if rc != 0 || hkey.is_null() {
            return;
        }
        let val_w = to_wide(value_name);
        unsafe {
            RegDeleteValueW(hkey, val_w.as_ptr());
            RegCloseKey(hkey);
        }
    }

    pub fn sync_login_item(enabled: bool) {
        if should_yield_to_installed_build() {
            return;
        }
        let run_key = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
        if enabled {
            if let Ok(exe) = env::current_exe() {
                let cmd = format!("\"{}\" --standby", exe.to_string_lossy());
                set_reg_sz(run_key, Some("DeskBridge"), &cmd);
            }
        } else {
            delete_reg_value(run_key, "DeskBridge");
        }
    }

    pub fn register_associations() {
        if should_yield_to_installed_build() {
            return;
        }
        let Ok(exe) = env::current_exe() else { return };
        let exe_str = exe.to_string_lossy();
        let open_cmd = format!("\"{exe_str}\" \"%1\"");

        // deskbridge:// URL protocol
        set_reg_sz("Software\\Classes\\deskbridge", None, "URL:DeskBridge Protocol");
        set_reg_sz("Software\\Classes\\deskbridge", Some("URL Protocol"), "");
        set_reg_sz(
            "Software\\Classes\\deskbridge\\shell\\open\\command",
            None,
            &open_cmd,
        );

        // .deskbridge session ticket file association
        set_reg_sz("Software\\Classes\\.deskbridge", None, "DeskBridge.Session");
        set_reg_sz(
            "Software\\Classes\\DeskBridge.Session",
            None,
            "DeskBridge Support Session",
        );
        set_reg_sz(
            "Software\\Classes\\DeskBridge.Session\\shell\\open\\command",
            None,
            &open_cmd,
        );
    }
}

#[cfg(target_os = "macos")]
mod os {
    use std::env;
    use std::fs;
    use std::path::PathBuf;

    fn plist_path() -> Option<PathBuf> {
        dirs::home_dir().map(|h| {
            h.join("Library")
                .join("LaunchAgents")
                .join("com.kabronkline.deskbridge.plist")
        })
    }

    pub fn sync_login_item(enabled: bool) {
        let Some(path) = plist_path() else { return };
        if !enabled {
            let _ = fs::remove_file(&path);
            return;
        }
        let Ok(exe) = env::current_exe() else { return };
        let exe_esc = exe
            .to_string_lossy()
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let content = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>com.kabronkline.deskbridge</string>
  <key>ProgramArguments</key>
  <array>
    <string>{exe_esc}</string>
    <string>--standby</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
</dict>
</plist>
"#
        );
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(&path, content);
    }

    pub fn register_associations() {
        // Handled natively via DeskBridge.app/Contents/Info.plist
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
mod os {
    pub fn sync_login_item(_enabled: bool) {}
    pub fn register_associations() {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_packaged_and_login_item_consistency() {
        let store = is_store_packaged();
        assert_eq!(store, is_msix_packaged() || is_mas_sandboxed());
        assert_eq!(can_start_at_login(), !store);
    }
}
