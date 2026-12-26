//! Windows UAC Secure Desktop (`Winlogon`) inspection, response, active-user execution,
//! and native window management.
//!
//! When running inside the `LocalSystem` `DeskBridgeService` console session agent, threads
//! attach cleanly to the active input desktop (`Default` or `Winlogon`) to inspect `consent.exe`
//! via UI Automation (with Win32 dialog fallback), capture a fresh PNG of the Secure Desktop, and
//! accept/deny prompts or submit admin credentials via `SendInput`.

use crate::capture::DisplayInfo;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UacButtonRect {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automation_id: Option<String>,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub norm_x: f64,
    pub norm_y: f64,
    pub norm_w: f64,
    pub norm_h: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UacWindowRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub norm_x: f64,
    pub norm_y: f64,
    pub norm_w: f64,
    pub norm_h: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UacScreenshot {
    pub data_base64: String,
    pub mime_type: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UacStatus {
    pub uac_prompt_active: bool,
    pub active_desktop: String,
    pub uac_secure_desktop_enabled: bool,
    pub is_system: bool,
    pub is_elevated: bool,
    pub service_state: String,
    pub can_interact_with_uac: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_console_user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_credential_prompt: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_rect: Option<UacWindowRect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub yes_button: Option<UacButtonRect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_button: Option<UacButtonRect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expand_button: Option<UacButtonRect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username_field: Option<UacButtonRect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password_field: Option<UacButtonRect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detection_method: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screenshot: Option<UacScreenshot>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UacRespondResult {
    pub ok: bool,
    pub action: String,
    pub dismissed: bool,
    pub method: String,
    pub active_desktop: String,
    pub uac_prompt_active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requires_credentials: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screenshot: Option<UacScreenshot>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DesktopStateSnapshot {
    pub active_desktop: String,
    pub uac_prompt_active: bool,
    pub can_interact_with_uac: bool,
    pub is_system: bool,
    pub is_elevated: bool,
    pub service_state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_console_user: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowManageResult {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_id: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub fn service_state_label() -> &'static str {
    match crate::win_service::query_service_state() {
        crate::win_service::ServiceInstallState::Running
        | crate::win_service::ServiceInstallState::Starting => "running",
        crate::win_service::ServiceInstallState::Stopped
        | crate::win_service::ServiceInstallState::Stopping => "stopped",
        crate::win_service::ServiceInstallState::NotInstalled => "not_installed",
        crate::win_service::ServiceInstallState::Unavailable => "unavailable",
    }
}

pub fn compute_can_interact_with_uac(is_system: bool, is_elevated: bool, secure_desktop: bool) -> bool {
    is_system || (is_elevated && !secure_desktop)
}

pub fn normalize_rect_to_display(
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    display: Option<&DisplayInfo>,
) -> (f64, f64, f64, f64) {
    let (dx, dy, dw, dh) = if let Some(d) = display {
        (d.x, d.y, d.width.max(1), d.height.max(1))
    } else {
        (0, 0, 1920, 1080)
    };
    let round4 = |v: f64| (v * 10000.0).round() / 10000.0;
    (
        round4(((x - dx) as f64 / dw as f64).clamp(-1.0, 2.0)),
        round4(((y - dy) as f64 / dh as f64).clamp(-1.0, 2.0)),
        round4((w.max(0) as f64 / dw as f64).clamp(0.0, 2.0)),
        round4((h.max(0) as f64 / dh as f64).clamp(0.0, 2.0)),
    )
}

pub fn is_running_as_system() -> bool {
    #[cfg(target_os = "windows")]
    {
        os::is_running_as_system()
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

#[allow(dead_code)]
pub fn active_console_user_sid() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        os::active_console_user_sid()
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

pub fn active_console_username() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        os::active_console_username()
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

#[allow(dead_code)]
pub fn is_uac_secure_desktop_enabled() -> bool {
    #[cfg(target_os = "windows")]
    {
        os::is_uac_secure_desktop_enabled()
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

pub fn quick_desktop_uac_probe() -> DesktopStateSnapshot {
    #[cfg(target_os = "windows")]
    {
        os::quick_desktop_uac_probe()
    }
    #[cfg(not(target_os = "windows"))]
    {
        DesktopStateSnapshot {
            active_desktop: "Default".into(),
            uac_prompt_active: false,
            can_interact_with_uac: false,
            is_system: false,
            is_elevated: false,
            service_state: "unavailable".into(),
            active_console_user: None,
        }
    }
}

pub fn inspect_uac_state(
    active_display: Option<&DisplayInfo>,
    include_screenshot: bool,
) -> UacStatus {
    #[cfg(target_os = "windows")]
    {
        os::inspect_uac_state(active_display, include_screenshot)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (active_display, include_screenshot);
        UacStatus {
            uac_prompt_active: false,
            active_desktop: "Default".into(),
            uac_secure_desktop_enabled: false,
            is_system: false,
            is_elevated: false,
            service_state: "unavailable".into(),
            can_interact_with_uac: false,
            active_console_user: None,
            prompt_title: None,
            prompt_text: None,
            is_credential_prompt: None,
            window_rect: None,
            yes_button: None,
            no_button: None,
            expand_button: None,
            username_field: None,
            password_field: None,
            detection_method: None,
            note: Some("Windows UAC inspection is only available on Windows Guests.".into()),
            screenshot: None,
        }
    }
}

pub fn respond_uac_prompt(
    action: &str,
    username: Option<&str>,
    password: Option<&str>,
    allow_keyboard_fallback: bool,
    active_display: Option<&DisplayInfo>,
) -> UacRespondResult {
    #[cfg(target_os = "windows")]
    {
        os::respond_uac_prompt(action, username, password, allow_keyboard_fallback, active_display)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (username, password, allow_keyboard_fallback, active_display);
        UacRespondResult {
            ok: false,
            action: action.to_string(),
            dismissed: false,
            method: "unsupported".into(),
            active_desktop: "Default".into(),
            uac_prompt_active: false,
            requires_credentials: None,
            error: Some("Windows UAC interaction is only available on Windows Guests.".into()),
            screenshot: None,
        }
    }
}

pub fn manage_window_native(
    action: &str,
    window_id: Option<u32>,
    title: Option<&str>,
    x: Option<i32>,
    y: Option<i32>,
    width: Option<i32>,
    height: Option<i32>,
) -> WindowManageResult {
    #[cfg(target_os = "windows")]
    {
        os::manage_window_native(action, window_id, title, x, y, width, height)
    }
    #[cfg(target_os = "macos")]
    {
        let _ = (window_id, x, y, width, height);
        let safe_title = title.unwrap_or("").replace('"', "");
        if safe_title.is_empty() {
            return WindowManageResult {
                ok: false,
                window_id,
                title: None,
                error: Some("Provide a window title/app name on macOS.".into()),
            };
        }
        let script = match action {
            "focus" => format!("tell application \"{safe_title}\" to activate"),
            "minimize" => format!(
                "tell application \"System Events\" to tell process \"{safe_title}\" to set value of attribute \"AXMinimized\" of window 1 to true"
            ),
            "restore" => format!(
                "tell application \"System Events\" to tell process \"{safe_title}\" to set value of attribute \"AXMinimized\" of window 1 to false"
            ),
            "close" => format!(
                "tell application \"System Events\" to tell process \"{safe_title}\" to click button 1 of window 1"
            ),
            _ => {
                return WindowManageResult {
                    ok: false,
                    window_id,
                    title: Some(safe_title),
                    error: Some(format!("Action '{action}' is not supported natively on macOS.")),
                };
            }
        };
        match std::process::Command::new("/usr/bin/osascript")
            .args(["-e", &script])
            .output()
        {
            Ok(out) if out.status.success() => WindowManageResult {
                ok: true,
                window_id,
                title: Some(safe_title),
                error: None,
            },
            Ok(out) => WindowManageResult {
                ok: false,
                window_id,
                title: Some(safe_title),
                error: Some(String::from_utf8_lossy(&out.stderr).trim().to_string()),
            },
            Err(e) => WindowManageResult {
                ok: false,
                window_id,
                title: Some(safe_title),
                error: Some(e.to_string()),
            },
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = (action, window_id, title, x, y, width, height);
        WindowManageResult {
            ok: false,
            window_id,
            title: title.map(str::to_string),
            error: Some("Window management unsupported on this OS.".into()),
        }
    }
}

#[cfg(target_os = "windows")]
pub fn run_command_as_active_user(
    command: &str,
    cwd: Option<&str>,
    shell: &str,
    timeout_sec: u64,
) -> crate::system::TerminalOutput {
    os::run_command_as_active_user(command, cwd, shell, timeout_sec)
}

#[cfg(target_os = "windows")]
pub fn enumerate_active_desktop_windows(
    active_display: Option<&DisplayInfo>,
) -> Vec<crate::system::WindowInfo> {
    os::enumerate_active_desktop_windows(active_display)
}

#[cfg(target_os = "windows")]
mod os {
    use super::*;
    use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
    use image::codecs::png::{CompressionType, FilterType as PngFilterType, PngEncoder};
    use image::{ExtendedColorType, ImageEncoder};
    use std::ffi::OsStr;
    use std::mem::size_of;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;
    use std::time::{Duration, Instant};
    use sysinfo::{ProcessesToUpdate, System};
    use windows::Win32::Foundation::{FreeLibrary, HMODULE, HWND as ComHwnd};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::System::LibraryLoader::{
        GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, TreeScope_Descendants, UIA_ButtonControlTypeId,
        UIA_EditControlTypeId, UIA_TextControlTypeId,
    };
    use windows_sys::Win32::Foundation::{
        CloseHandle, LocalFree, SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT, HWND, LPARAM,
        RECT, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{
        DuplicateTokenEx, GetTokenInformation, SecurityImpersonation, TokenPrimary, TokenUser,
        SECURITY_ATTRIBUTES, TOKEN_ALL_ACCESS, TOKEN_DUPLICATE, TOKEN_QUERY, TOKEN_USER,
    };
    use windows_sys::Win32::Storage::FileSystem::ReadFile;
    use windows_sys::Win32::System::Pipes::CreatePipe;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_DWORD,
    };
    use windows_sys::Win32::System::RemoteDesktop::{
        WTSDomainName, WTSFreeMemory, WTSGetActiveConsoleSessionId, WTSQuerySessionInformationW,
        WTSQueryUserToken, WTSUserName,
    };
    use windows_sys::Win32::System::Threading::{
        CreateProcessAsUserW, GetCurrentProcess, GetExitCodeProcess, OpenProcess, OpenProcessToken,
        QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject, CREATE_NO_WINDOW,
        CREATE_UNICODE_ENVIRONMENT, PROCESS_INFORMATION, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOW,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
        KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC,
        MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE,
        MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumChildWindows, EnumWindows, GetClassNameW, GetDlgItem, GetSystemMetrics, GetWindowRect,
        GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, MoveWindow, PostMessageW,
        SetForegroundWindow, ShowWindow, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, WM_CLOSE,
    };

    struct OwnedHandle(HANDLE);
    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    fn sid_from_token(token: HANDLE) -> Option<String> {
        unsafe {
            let mut needed: u32 = 0;
            GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut needed);
            if needed == 0 {
                return None;
            }
            let mut buf = vec![0u8; needed as usize];
            if GetTokenInformation(
                token,
                TokenUser,
                buf.as_mut_ptr().cast(),
                needed,
                &mut needed,
            ) == 0
            {
                return None;
            }
            let tu = &*(buf.as_ptr() as *const TOKEN_USER);
            let mut sid_w: *mut u16 = ptr::null_mut();
            if ConvertSidToStringSidW(tu.User.Sid, &mut sid_w) == 0 || sid_w.is_null() {
                return None;
            }
            let mut len = 0usize;
            while *sid_w.add(len) != 0 {
                len += 1;
            }
            let sid = String::from_utf16_lossy(std::slice::from_raw_parts(sid_w, len));
            LocalFree(sid_w.cast());
            Some(sid)
        }
    }

    pub fn is_running_as_system() -> bool {
        unsafe {
            let mut tok: HANDLE = ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) == 0 || tok.is_null() {
                return false;
            }
            let _guard = OwnedHandle(tok);
            matches!(sid_from_token(tok).as_deref(), Some("S-1-5-18"))
        }
    }

    pub fn active_console_user_sid() -> Option<String> {
        unsafe {
            let sid = WTSGetActiveConsoleSessionId();
            if sid != 0xFFFF_FFFF {
                let mut utok: HANDLE = ptr::null_mut();
                if WTSQueryUserToken(sid, &mut utok) != 0 && !utok.is_null() {
                    let _g = OwnedHandle(utok);
                    if let Some(s) = sid_from_token(utok) {
                        return Some(s);
                    }
                }
            }
        }
        // Fallback: inspect running explorer.exe token
        let mut sys = System::new();
        sys.refresh_processes(ProcessesToUpdate::All, true);
        for (pid, proc_item) in sys.processes() {
            if proc_item
                .name()
                .to_string_lossy()
                .eq_ignore_ascii_case("explorer.exe")
            {
                unsafe {
                    let hproc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid.as_u32());
                    if !hproc.is_null() {
                        let _pg = OwnedHandle(hproc);
                        let mut tok: HANDLE = ptr::null_mut();
                        if OpenProcessToken(hproc, TOKEN_QUERY, &mut tok) != 0 && !tok.is_null() {
                            let _tg = OwnedHandle(tok);
                            if let Some(s) = sid_from_token(tok) {
                                return Some(s);
                            }
                        }
                    }
                }
            }
        }
        None
    }

    pub fn active_console_username() -> Option<String> {
        unsafe {
            let sid = WTSGetActiveConsoleSessionId();
            if sid == 0xFFFF_FFFF {
                return None;
            }
            let query_str = |class: i32| -> Option<String> {
                let mut pbuf: *mut u16 = ptr::null_mut();
                let mut bytes: u32 = 0;
                if WTSQuerySessionInformationW(ptr::null_mut(), sid, class, &mut pbuf, &mut bytes)
                    == 0
                    || pbuf.is_null()
                {
                    return None;
                }
                let mut len = 0usize;
                while *pbuf.add(len) != 0 {
                    len += 1;
                }
                let s = String::from_utf16_lossy(std::slice::from_raw_parts(pbuf, len));
                WTSFreeMemory(pbuf.cast());
                if s.trim().is_empty() {
                    None
                } else {
                    Some(s)
                }
            };
            let user = query_str(WTSUserName)?;
            let dom = query_str(WTSDomainName);
            Some(match dom {
                Some(d) => format!("{d}\\{user}"),
                None => user,
            })
        }
    }

    #[allow(dead_code)]
    pub fn is_uac_secure_desktop_enabled() -> bool {
        let subkey_w = to_wide(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System");
        let val_w = to_wide("PromptOnSecureDesktop");
        unsafe {
            let mut hkey: HKEY = ptr::null_mut();
            if RegOpenKeyExW(HKEY_LOCAL_MACHINE, subkey_w.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
                return true;
            }
            let mut rtype = 0u32;
            let mut val: u32 = 1;
            let mut sz = size_of::<u32>() as u32;
            let rc = RegQueryValueExW(
                hkey,
                val_w.as_ptr(),
                ptr::null(),
                &mut rtype,
                (&mut val as *mut u32).cast(),
                &mut sz,
            );
            RegCloseKey(hkey);
            if rc != 0 || rtype != REG_DWORD {
                true
            } else {
                val != 0
            }
        }
    }

    fn is_consent_process_running() -> bool {
        let mut sys = System::new();
        sys.refresh_processes(ProcessesToUpdate::All, true);
        sys.processes()
            .values()
            .any(|p| p.name().to_string_lossy().eq_ignore_ascii_case("consent.exe"))
    }

    pub fn quick_desktop_uac_probe() -> DesktopStateSnapshot {
        let active_desktop = crate::win_capture::active_input_desktop_name()
            .unwrap_or_else(|| "Unknown".to_string());
        let is_system = is_running_as_system();
        let is_elevated = crate::input::is_process_elevated();
        let secure_desktop = is_uac_secure_desktop_enabled();
        let consent_running = is_consent_process_running();
        let uac_prompt_active = consent_running;
        DesktopStateSnapshot {
            active_desktop,
            uac_prompt_active,
            can_interact_with_uac: compute_can_interact_with_uac(
                is_system,
                is_elevated,
                secure_desktop,
            ),
            is_system,
            is_elevated,
            service_state: service_state_label().to_string(),
            active_console_user: active_console_username(),
        }
    }

    fn process_image_path(pid: u32) -> Option<String> {
        unsafe {
            let hproc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if hproc.is_null() {
                return None;
            }
            let _g = OwnedHandle(hproc);
            let mut buf = [0u16; 1024];
            let mut size = buf.len() as u32;
            if QueryFullProcessImageNameW(hproc, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut size)
                == 0
            {
                return None;
            }
            Some(String::from_utf16_lossy(&buf[..size as usize]))
        }
    }

    fn window_text(hwnd: HWND) -> String {
        let mut buf = [0u16; 512];
        let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        if n <= 0 {
            String::new()
        } else {
            String::from_utf16_lossy(&buf[..n as usize]).trim().to_string()
        }
    }

    fn window_class(hwnd: HWND) -> String {
        let mut buf = [0u16; 256];
        let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        if n <= 0 {
            String::new()
        } else {
            String::from_utf16_lossy(&buf[..n as usize]).trim().to_string()
        }
    }

    unsafe extern "system" fn find_consent_cb(hwnd: HWND, lparam: LPARAM) -> i32 {
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let cls = window_class(hwnd);
        let is_xaml_cred = cls == "Credential Dialog Xaml Host";
        let is_consent_exe = process_image_path(pid)
            .map(|p| p.to_ascii_lowercase().ends_with(r"\consent.exe"))
            .unwrap_or(false);
        if is_consent_exe || is_xaml_cred {
            let slot = &mut *(lparam as *mut Option<(HWND, u32, String)>);
            *slot = Some((hwnd, pid, cls));
            return 0;
        }
        1
    }

    fn find_consent_window_on_current_thread() -> Option<(HWND, u32, String)> {
        let mut found: Option<(HWND, u32, String)> = None;
        unsafe {
            let _ = EnumWindows(
                Some(find_consent_cb),
                &mut found as *mut Option<(HWND, u32, String)> as LPARAM,
            );
        }
        found
    }

    fn make_btn_rect(
        label: String,
        automation_id: Option<String>,
        r: RECT,
        display: Option<&DisplayInfo>,
    ) -> UacButtonRect {
        let w = (r.right - r.left).max(0);
        let h = (r.bottom - r.top).max(0);
        let (nx, ny, nw, nh) = normalize_rect_to_display(r.left, r.top, w, h, display);
        UacButtonRect {
            label,
            automation_id,
            x: r.left,
            y: r.top,
            width: w,
            height: h,
            norm_x: nx,
            norm_y: ny,
            norm_w: nw,
            norm_h: nh,
        }
    }

    struct DetectedUacControls {
        prompt_texts: Vec<String>,
        yes_button: Option<UacButtonRect>,
        no_button: Option<UacButtonRect>,
        expand_button: Option<UacButtonRect>,
        username_field: Option<UacButtonRect>,
        password_field: Option<UacButtonRect>,
        is_credential_prompt: bool,
        method: String,
    }

    fn detect_controls_uia(hwnd: HWND, display: Option<&DisplayInfo>) -> Option<DetectedUacControls> {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            let need_uninit = hr.is_ok();
            let result = (|| -> Option<DetectedUacControls> {
                let automation: IUIAutomation =
                    CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
                let root = automation
                    .ElementFromHandle(ComHwnd(hwnd as *mut core::ffi::c_void))
                    .ok()?;
                let cond = automation.CreateTrueCondition().ok()?;
                let arr = root.FindAll(TreeScope_Descendants, &cond).ok()?;
                let len = arr.Length().ok()?;

                let mut det = DetectedUacControls {
                    prompt_texts: Vec::new(),
                    yes_button: None,
                    no_button: None,
                    expand_button: None,
                    username_field: None,
                    password_field: None,
                    is_credential_prompt: false,
                    method: "uia".into(),
                };

                for i in 0..len.min(120) {
                    let Ok(el) = arr.GetElement(i) else { continue };
                    let Ok(ctype) = el.CurrentControlType() else { continue };
                    let name = el.CurrentName().map(|b| b.to_string()).unwrap_or_default();
                    let aid = el
                        .CurrentAutomationId()
                        .map(|b| b.to_string())
                        .unwrap_or_default();
                    let Ok(rect) = el.CurrentBoundingRectangle() else { continue };
                    let w = rect.right - rect.left;
                    let h = rect.bottom - rect.top;
                    if w <= 0 || h <= 0 {
                        continue;
                    }
                    let wr = RECT {
                        left: rect.left,
                        top: rect.top,
                        right: rect.right,
                        bottom: rect.bottom,
                    };

                    if ctype == UIA_TextControlTypeId {
                        let t = name.trim();
                        if !t.is_empty() && det.prompt_texts.len() < 16 {
                            det.prompt_texts.push(t.to_string());
                        }
                    } else if ctype == UIA_ButtonControlTypeId {
                        let nl = name.trim().to_ascii_lowercase();
                        let al = aid.trim().to_ascii_lowercase();
                        if det.yes_button.is_none()
                            && (al == "commandbutton_6"
                                || al == "yesbutton"
                                || al == "okbutton"
                                || nl == "yes"
                                || nl == "&yes"
                                || nl == "allow"
                                || nl == "ok")
                        {
                            det.yes_button = Some(make_btn_rect(
                                name.trim().to_string(),
                                (!aid.is_empty()).then_some(aid),
                                wr,
                                display,
                            ));
                        } else if det.no_button.is_none()
                            && (al == "commandbutton_7"
                                || al == "nobutton"
                                || al == "cancelbutton"
                                || nl == "no"
                                || nl == "&no"
                                || nl == "cancel")
                        {
                            det.no_button = Some(make_btn_rect(
                                name.trim().to_string(),
                                (!aid.is_empty()).then_some(aid),
                                wr,
                                display,
                            ));
                        } else if det.expand_button.is_none()
                            && (nl.contains("show more details") || nl.contains("more choices"))
                        {
                            det.expand_button = Some(make_btn_rect(
                                name.trim().to_string(),
                                (!aid.is_empty()).then_some(aid),
                                wr,
                                display,
                            ));
                        }
                    } else if ctype == UIA_EditControlTypeId {
                        let is_pw = el.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(false)
                            || name.to_ascii_lowercase().contains("password")
                            || aid.to_ascii_lowercase().contains("password");
                        if is_pw {
                            det.is_credential_prompt = true;
                            if det.password_field.is_none() {
                                det.password_field = Some(make_btn_rect(
                                    name.trim().to_string(),
                                    (!aid.is_empty()).then_some(aid),
                                    wr,
                                    display,
                                ));
                            }
                        } else if det.username_field.is_none() {
                            det.username_field = Some(make_btn_rect(
                                name.trim().to_string(),
                                (!aid.is_empty()).then_some(aid),
                                wr,
                                display,
                            ));
                        }
                    }
                }
                if det.yes_button.is_some()
                    || det.no_button.is_some()
                    || !det.prompt_texts.is_empty()
                {
                    Some(det)
                } else {
                    None
                }
            })();
            if need_uninit {
                CoUninitialize();
            }
            result
        }
    }

    unsafe extern "system" fn enum_dlg_children_cb(hwnd: HWND, lparam: LPARAM) -> i32 {
        let state = &mut *(lparam as *mut (Option<DisplayInfo>, DetectedUacControls));
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let cls = window_class(hwnd).to_ascii_lowercase();
        let txt = window_text(hwnd);
        let mut r = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetWindowRect(hwnd, &mut r) == 0 {
            return 1;
        }
        let disp = state.0.as_ref();
        if cls.contains("button") {
            let tl = txt.to_ascii_lowercase();
            if state.1.yes_button.is_none() && (tl == "yes" || tl == "&yes" || tl == "ok") {
                state.1.yes_button = Some(make_btn_rect(txt, None, r, disp));
            } else if state.1.no_button.is_none() && (tl == "no" || tl == "&no" || tl == "cancel") {
                state.1.no_button = Some(make_btn_rect(txt, None, r, disp));
            }
        } else if !txt.is_empty() && state.1.prompt_texts.len() < 12 {
            state.1.prompt_texts.push(txt);
        }
        1
    }

    fn detect_controls_win32_fallback(
        hwnd: HWND,
        display: Option<&DisplayInfo>,
    ) -> DetectedUacControls {
        let mut det = DetectedUacControls {
            prompt_texts: Vec::new(),
            yes_button: None,
            no_button: None,
            expand_button: None,
            username_field: None,
            password_field: None,
            is_credential_prompt: false,
            method: "win32_fallback".into(),
        };
        unsafe {
            let id_yes = GetDlgItem(hwnd, 6); // IDYES
            if !id_yes.is_null() {
                let mut r = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                if GetWindowRect(id_yes, &mut r) != 0 {
                    det.yes_button = Some(make_btn_rect("Yes".into(), Some("IDYES".into()), r, display));
                }
            }
            let id_no = GetDlgItem(hwnd, 7); // IDNO
            if !id_no.is_null() {
                let mut r = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                if GetWindowRect(id_no, &mut r) != 0 {
                    det.no_button = Some(make_btn_rect("No".into(), Some("IDNO".into()), r, display));
                }
            }
            let mut state = (display.cloned(), det);
            let _ = EnumChildWindows(
                hwnd,
                Some(enum_dlg_children_cb),
                &mut state as *mut (Option<DisplayInfo>, DetectedUacControls) as LPARAM,
            );
            state.1
        }
    }

    fn capture_png_on_current_thread(display_id: &str) -> Option<UacScreenshot> {
        let (_id, w, h, rgba) = crate::win_capture::capture_gdi_active_desktop(display_id, true)?;
        let mut png_bytes = Vec::with_capacity(64 * 1024);
        let enc = PngEncoder::new_with_quality(
            &mut png_bytes,
            CompressionType::Fast,
            PngFilterType::Sub,
        );
        enc.write_image(&rgba, w, h, ExtendedColorType::Rgba8).ok()?;
        Some(UacScreenshot {
            data_base64: B64.encode(&png_bytes),
            mime_type: "image/png".into(),
            width: w,
            height: h,
        })
    }

    pub fn inspect_uac_state(
        active_display: Option<&DisplayInfo>,
        include_screenshot: bool,
    ) -> UacStatus {
        let disp_owned = active_display.cloned();
        let disp_id = disp_owned
            .as_ref()
            .map(|d| d.id.clone())
            .unwrap_or_default();
        let is_system = is_running_as_system();
        let is_elevated = crate::input::is_process_elevated();
        let secure_desktop = is_uac_secure_desktop_enabled();
        let svc_state = service_state_label().to_string();
        let can_interact = compute_can_interact_with_uac(is_system, is_elevated, secure_desktop);
        let console_user = active_console_username();
        let consent_proc = is_consent_process_running();

        let thread_res = std::thread::Builder::new()
            .name("deskbridge-uac-inspect".into())
            .spawn(move || {
                let _ = crate::win_capture::ensure_thread_on_active_input_desktop();
                let active_desktop = crate::win_capture::thread_desktop_name()
                    .or_else(crate::win_capture::active_input_desktop_name)
                    .unwrap_or_else(|| "Unknown".into());
                let found = find_consent_window_on_current_thread();
                let screenshot = if include_screenshot {
                    capture_png_on_current_thread(&disp_id)
                } else {
                    None
                };
                if let Some((hwnd, _pid, _cls)) = found {
                    let title = window_text(hwnd);
                    let mut r = RECT {
                        left: 0,
                        top: 0,
                        right: 0,
                        bottom: 0,
                    };
                    let win_rect = unsafe {
                        if GetWindowRect(hwnd, &mut r) != 0 {
                            let w = (r.right - r.left).max(0);
                            let h = (r.bottom - r.top).max(0);
                            let (nx, ny, nw, nh) =
                                normalize_rect_to_display(r.left, r.top, w, h, disp_owned.as_ref());
                            Some(UacWindowRect {
                                x: r.left,
                                y: r.top,
                                width: w,
                                height: h,
                                norm_x: nx,
                                norm_y: ny,
                                norm_w: nw,
                                norm_h: nh,
                            })
                        } else {
                            None
                        }
                    };
                    let det = detect_controls_uia(hwnd, disp_owned.as_ref())
                        .unwrap_or_else(|| detect_controls_win32_fallback(hwnd, disp_owned.as_ref()));
                    (active_desktop, true, Some(title), win_rect, Some(det), screenshot)
                } else {
                    (active_desktop, false, None, None, None, screenshot)
                }
            })
            .ok()
            .and_then(|h| h.join().ok());

        let (active_desktop, found_win, title, win_rect, det_opt, screenshot) = thread_res
            .unwrap_or_else(|| {
                (
                    crate::win_capture::active_input_desktop_name()
                        .unwrap_or_else(|| "Unknown".into()),
                    false,
                    None,
                    None,
                    None,
                    None,
                )
            });

        let uac_active = found_win || consent_proc;
        let note = if uac_active && !can_interact {
            Some("UAC prompt is active on the Windows Secure Desktop, which requires DeskBridgeSystemService (LocalSystem) to view and click. Call request_elevation(mode=\"service\") first.".into())
        } else {
            None
        };

        UacStatus {
            uac_prompt_active: uac_active,
            active_desktop,
            uac_secure_desktop_enabled: secure_desktop,
            is_system,
            is_elevated,
            service_state: svc_state,
            can_interact_with_uac: can_interact,
            active_console_user: console_user,
            prompt_title: title,
            prompt_text: det_opt
                .as_ref()
                .map(|d| d.prompt_texts.join(" | "))
                .filter(|s| !s.is_empty()),
            is_credential_prompt: det_opt.as_ref().map(|d| d.is_credential_prompt),
            window_rect: win_rect,
            yes_button: det_opt.as_ref().and_then(|d| d.yes_button.clone()),
            no_button: det_opt.as_ref().and_then(|d| d.no_button.clone()),
            expand_button: det_opt.as_ref().and_then(|d| d.expand_button.clone()),
            username_field: det_opt.as_ref().and_then(|d| d.username_field.clone()),
            password_field: det_opt.as_ref().and_then(|d| d.password_field.clone()),
            detection_method: det_opt.map(|d| d.method),
            note,
            screenshot,
        }
    }

    fn send_click_abs(px: i32, py: i32) {
        unsafe {
            let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1);
            let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1);
            let ax = (((px - vx) as f64 + 0.5) * 65536.0 / vw as f64)
                .round()
                .clamp(0.0, 65535.0) as i32;
            let ay = (((py - vy) as f64 + 0.5) * 65536.0 / vh as f64)
                .round()
                .clamp(0.0, 65535.0) as i32;
            let inputs = [
                INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dx: ax,
                            dy: ay,
                            mouseData: 0,
                            dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                },
                INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dx: 0,
                            dy: 0,
                            mouseData: 0,
                            dwFlags: MOUSEEVENTF_LEFTDOWN,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                },
                INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dx: 0,
                            dy: 0,
                            mouseData: 0,
                            dwFlags: MOUSEEVENTF_LEFTUP,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                },
            ];
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                size_of::<INPUT>() as i32,
            );
        }
    }

    fn send_vk_tap(vk: u16, extended: bool) {
        unsafe {
            let scan = MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) as u16;
            let ext = if extended { KEYEVENTF_EXTENDEDKEY } else { 0 };
            let inputs = [
                INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: vk,
                            wScan: scan,
                            dwFlags: ext,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                },
                INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: vk,
                            wScan: scan,
                            dwFlags: ext | KEYEVENTF_KEYUP,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                },
            ];
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                size_of::<INPUT>() as i32,
            );
        }
    }

    fn send_alt_key(vk: u16) {
        unsafe {
            let vk_alt = 0xA4u16; // VK_LMENU
            let inputs = [
                INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: vk_alt,
                            wScan: MapVirtualKeyW(vk_alt as u32, MAPVK_VK_TO_VSC) as u16,
                            dwFlags: 0,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                },
                INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: vk,
                            wScan: MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) as u16,
                            dwFlags: 0,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                },
                INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: vk,
                            wScan: MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) as u16,
                            dwFlags: KEYEVENTF_KEYUP,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                },
                INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: vk_alt,
                            wScan: MapVirtualKeyW(vk_alt as u32, MAPVK_VK_TO_VSC) as u16,
                            dwFlags: KEYEVENTF_KEYUP,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                },
            ];
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                size_of::<INPUT>() as i32,
            );
        }
    }

    fn send_unicode_text(text: &str) {
        let units: Vec<u16> = text.encode_utf16().collect();
        if units.is_empty() {
            return;
        }
        let mut inputs = Vec::with_capacity(units.len() * 2);
        for &ch in &units {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: 0,
                        wScan: ch,
                        dwFlags: KEYEVENTF_UNICODE,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: 0,
                        wScan: ch,
                        dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }
        unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                size_of::<INPUT>() as i32,
            );
        }
    }

    pub fn respond_uac_prompt(
        action: &str,
        username: Option<&str>,
        password: Option<&str>,
        allow_keyboard_fallback: bool,
        active_display: Option<&DisplayInfo>,
    ) -> UacRespondResult {
        let is_system = is_running_as_system();
        let is_elevated = crate::input::is_process_elevated();
        let secure_desktop = is_uac_secure_desktop_enabled();
        let can_interact = compute_can_interact_with_uac(is_system, is_elevated, secure_desktop);
        let action_owned = action.to_string();
        let user_owned = username.map(str::to_string);
        let pass_owned = password.map(str::to_string);
        let disp_owned = active_display.cloned();

        if !can_interact {
            return UacRespondResult {
                ok: false,
                action: action_owned,
                dismissed: false,
                method: "blocked".into(),
                active_desktop: crate::win_capture::active_input_desktop_name()
                    .unwrap_or_else(|| "Unknown".into()),
                uac_prompt_active: is_consent_process_running(),
                requires_credentials: None,
                error: Some(
                    "Cannot interact with UAC Secure Desktop without DeskBridge Windows Service (LocalSystem). Call request_elevation(mode=\"service\") first."
                        .into(),
                ),
                screenshot: None,
            };
        }

        let join = std::thread::Builder::new()
            .name("deskbridge-uac-respond".into())
            .spawn(move || {
                let _ = crate::win_capture::ensure_thread_on_active_input_desktop();
                let active_desktop = crate::win_capture::thread_desktop_name()
                    .or_else(crate::win_capture::active_input_desktop_name)
                    .unwrap_or_else(|| "Unknown".into());
                let Some((hwnd, _pid, _cls)) = find_consent_window_on_current_thread() else {
                    return UacRespondResult {
                        ok: false,
                        action: action_owned,
                        dismissed: false,
                        method: "none".into(),
                        active_desktop,
                        uac_prompt_active: false,
                        requires_credentials: None,
                        error: Some("No active UAC consent window found on the active desktop.".into()),
                        screenshot: None,
                    };
                };

                let det = detect_controls_uia(hwnd, disp_owned.as_ref())
                    .unwrap_or_else(|| detect_controls_win32_fallback(hwnd, disp_owned.as_ref()));

                unsafe {
                    let _ = SetForegroundWindow(hwnd);
                }
                std::thread::sleep(Duration::from_millis(40));

                let method: String;
                match action_owned.as_str() {
                    "accept" => {
                        if det.is_credential_prompt && pass_owned.as_deref().unwrap_or("").is_empty()
                        {
                            return UacRespondResult {
                                ok: false,
                                action: action_owned,
                                dismissed: false,
                                method: "blocked_credentials_required".into(),
                                active_desktop,
                                uac_prompt_active: true,
                                requires_credentials: Some(true),
                                error: Some(
                                    "This UAC prompt requires Administrator credentials (username & password). Call respond_uac_prompt with action=\"credentials\"."
                                        .into(),
                                ),
                                screenshot: None,
                            };
                        }
                        if let Some(ref btn) = det.yes_button {
                            send_click_abs(btn.x + btn.width / 2, btn.y + btn.height / 2);
                            method = format!("{}_click_yes", det.method);
                        } else if allow_keyboard_fallback {
                            send_alt_key(0x59); // Alt+Y
                            method = "keyboard_alt_y".into();
                        } else {
                            return UacRespondResult {
                                ok: false,
                                action: action_owned,
                                dismissed: false,
                                method: "button_not_found".into(),
                                active_desktop,
                                uac_prompt_active: true,
                                requires_credentials: None,
                                error: Some(
                                    "Could not detect UAC Yes button rect and keyboard fallback is disabled."
                                        .into(),
                                ),
                                screenshot: None,
                            };
                        }
                    }
                    "deny" => {
                        if let Some(ref btn) = det.no_button {
                            send_click_abs(btn.x + btn.width / 2, btn.y + btn.height / 2);
                            method = format!("{}_click_no", det.method);
                        } else if allow_keyboard_fallback {
                            send_vk_tap(0x1B, false); // Escape
                            method = "keyboard_escape".into();
                        } else {
                            return UacRespondResult {
                                ok: false,
                                action: action_owned,
                                dismissed: false,
                                method: "button_not_found".into(),
                                active_desktop,
                                uac_prompt_active: true,
                                requires_credentials: None,
                                error: Some(
                                    "Could not detect UAC No button rect and keyboard fallback is disabled."
                                        .into(),
                                ),
                                screenshot: None,
                            };
                        }
                    }
                    "credentials" => {
                        let pw = pass_owned.as_deref().unwrap_or("");
                        if pw.is_empty() {
                            return UacRespondResult {
                                ok: false,
                                action: action_owned,
                                dismissed: false,
                                method: "invalid_args".into(),
                                active_desktop,
                                uac_prompt_active: true,
                                requires_credentials: Some(true),
                                error: Some("Password is required for credentials action.".into()),
                                screenshot: None,
                            };
                        }
                        if let Some(ref u) = user_owned {
                            if !u.trim().is_empty() {
                                if let Some(ref uf) = det.username_field {
                                    send_click_abs(uf.x + uf.width / 2, uf.y + uf.height / 2);
                                    std::thread::sleep(Duration::from_millis(30));
                                    send_unicode_text(u.trim());
                                    std::thread::sleep(Duration::from_millis(30));
                                }
                            }
                        }
                        if let Some(ref pf) = det.password_field {
                            send_click_abs(pf.x + pf.width / 2, pf.y + pf.height / 2);
                            std::thread::sleep(Duration::from_millis(30));
                        } else if user_owned.as_deref().map(|s| !s.is_empty()).unwrap_or(false) {
                            send_vk_tap(0x09, false); // Tab
                            std::thread::sleep(Duration::from_millis(30));
                        }
                        send_unicode_text(pw);
                        std::thread::sleep(Duration::from_millis(40));
                        if let Some(ref btn) = det.yes_button {
                            send_click_abs(btn.x + btn.width / 2, btn.y + btn.height / 2);
                            method = format!("{}_credentials_click_yes", det.method);
                        } else {
                            send_vk_tap(0x0D, false); // Enter
                            method = "credentials_enter".into();
                        }
                    }
                    other => {
                        return UacRespondResult {
                            ok: false,
                            action: other.to_string(),
                            dismissed: false,
                            method: "invalid_action".into(),
                            active_desktop,
                            uac_prompt_active: true,
                            requires_credentials: None,
                            error: Some(format!("Unsupported UAC action '{other}'")),
                            screenshot: None,
                        };
                    }
                }

                // Poll up to 800ms to confirm consent.exe dismissed
                let mut dismissed = false;
                for _ in 0..8 {
                    std::thread::sleep(Duration::from_millis(100));
                    if !is_consent_process_running() {
                        dismissed = true;
                        break;
                    }
                }
                let post_desktop = crate::win_capture::active_input_desktop_name()
                    .unwrap_or(active_desktop);
                UacRespondResult {
                    ok: true,
                    action: action_owned,
                    dismissed,
                    method,
                    active_desktop: post_desktop,
                    uac_prompt_active: !dismissed,
                    requires_credentials: None,
                    error: None,
                    screenshot: None,
                }
            });

        match join.and_then(|h| h.join().map_err(|_| std::io::Error::other("thread panic"))) {
            Ok(res) => res,
            Err(e) => UacRespondResult {
                ok: false,
                action: action.to_string(),
                dismissed: false,
                method: "thread_error".into(),
                active_desktop: "Unknown".into(),
                uac_prompt_active: is_consent_process_running(),
                requires_credentials: None,
                error: Some(e.to_string()),
                screenshot: None,
            },
        }
    }

    pub fn enumerate_active_desktop_windows(
        active_display: Option<&DisplayInfo>,
    ) -> Vec<crate::system::WindowInfo> {
        let disp_owned = active_display.cloned();
        std::thread::Builder::new()
            .name("deskbridge-win-enum".into())
            .spawn(move || {
                let _ = crate::win_capture::ensure_thread_on_active_input_desktop();
                unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> i32 {
                    let state = &mut *(lparam as *mut (Option<DisplayInfo>, Vec<crate::system::WindowInfo>));
                    if IsWindowVisible(hwnd) == 0 {
                        return 1;
                    }
                    let title = window_text(hwnd);
                    let cls = window_class(hwnd);
                    if title.is_empty() && cls != "Credential Dialog Xaml Host" {
                        return 1;
                    }
                    let mut r = RECT {
                        left: 0,
                        top: 0,
                        right: 0,
                        bottom: 0,
                    };
                    if GetWindowRect(hwnd, &mut r) == 0 {
                        return 1;
                    }
                    let w = (r.right - r.left).max(0) as u32;
                    let h = (r.bottom - r.top).max(0) as u32;
                    if w == 0 || h == 0 {
                        return 1;
                    }
                    let mut pid: u32 = 0;
                    GetWindowThreadProcessId(hwnd, &mut pid);
                    let exe_path = process_image_path(pid);
                    let app_name = exe_path
                        .as_deref()
                        .and_then(|p| p.rsplit('\\').next())
                        .unwrap_or(&cls)
                        .to_string();
                    let (nx, ny, nw, nh) =
                        normalize_rect_to_display(r.left, r.top, w as i32, h as i32, state.0.as_ref());
                    state.1.push(crate::system::WindowInfo {
                        id: hwnd as usize as u32,
                        pid,
                        title,
                        app_name,
                        exe_path,
                        x: r.left,
                        y: r.top,
                        width: w,
                        height: h,
                        z: state.1.len() as i32,
                        is_minimized: false,
                        is_maximized: false,
                        is_focused: false,
                        norm_x: Some(nx),
                        norm_y: Some(ny),
                        norm_w: Some(nw),
                        norm_h: Some(nh),
                    });
                    if state.1.len() >= 80 {
                        return 0;
                    }
                    1
                }
                let mut state = (disp_owned, Vec::new());
                unsafe {
                    let _ = EnumWindows(
                        Some(cb),
                        &mut state as *mut (Option<DisplayInfo>, Vec<crate::system::WindowInfo>) as LPARAM,
                    );
                }
                state.1
            })
            .ok()
            .and_then(|h| h.join().ok())
            .unwrap_or_default()
    }

    pub fn manage_window_native(
        action: &str,
        window_id: Option<u32>,
        title: Option<&str>,
        x: Option<i32>,
        y: Option<i32>,
        width: Option<i32>,
        height: Option<i32>,
    ) -> WindowManageResult {
        let act = action.to_string();
        let title_q = title.map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty());
        let res = std::thread::Builder::new()
            .name("deskbridge-win-manage".into())
            .spawn(move || {
                let _ = crate::win_capture::ensure_thread_on_active_input_desktop();
                unsafe extern "system" fn match_cb(hwnd: HWND, lparam: LPARAM) -> i32 {
                    let state =
                        &mut *(lparam as *mut (Option<u32>, Option<String>, Option<(HWND, String)>));
                    if let Some(target_id) = state.0 {
                        if hwnd as usize as u32 == target_id {
                            state.2 = Some((hwnd, window_text(hwnd)));
                            return 0;
                        }
                        return 1;
                    }
                    if IsWindowVisible(hwnd) == 0 {
                        return 1;
                    }
                    if let Some(ref q) = state.1 {
                        let t = window_text(hwnd);
                        if t.to_ascii_lowercase().contains(q) {
                            state.2 = Some((hwnd, t));
                            return 0;
                        }
                    }
                    1
                }
                let mut state: (Option<u32>, Option<String>, Option<(HWND, String)>) =
                    (window_id, title_q, None);
                unsafe {
                    let _ = EnumWindows(
                        Some(match_cb),
                        &mut state as *mut _ as LPARAM,
                    );
                }
                let Some((hwnd, matched_title)) = state.2 else {
                    return WindowManageResult {
                        ok: false,
                        window_id,
                        title: None,
                        error: Some("Matching window not found on active desktop.".into()),
                    };
                };
                unsafe {
                    match act.as_str() {
                        "focus" => {
                            let _ = ShowWindow(hwnd, SW_RESTORE);
                            let _ = SetForegroundWindow(hwnd);
                        }
                        "minimize" => {
                            let _ = ShowWindow(hwnd, SW_MINIMIZE);
                        }
                        "maximize" => {
                            let _ = ShowWindow(hwnd, SW_MAXIMIZE);
                        }
                        "restore" => {
                            let _ = ShowWindow(hwnd, SW_RESTORE);
                        }
                        "close" => {
                            let _ = PostMessageW(hwnd, WM_CLOSE, 0, 0);
                        }
                        "move_resize" => {
                            let mut r = RECT {
                                left: 0,
                                top: 0,
                                right: 0,
                                bottom: 0,
                            };
                            let _ = GetWindowRect(hwnd, &mut r);
                            let nx = x.unwrap_or(r.left);
                            let ny = y.unwrap_or(r.top);
                            let nw = width.unwrap_or((r.right - r.left).max(100));
                            let nh = height.unwrap_or((r.bottom - r.top).max(100));
                            let _ = MoveWindow(hwnd, nx, ny, nw, nh, 1);
                        }
                        other => {
                            return WindowManageResult {
                                ok: false,
                                window_id: Some(hwnd as usize as u32),
                                title: Some(matched_title),
                                error: Some(format!("Unsupported window action '{other}'")),
                            };
                        }
                    }
                }
                WindowManageResult {
                    ok: true,
                    window_id: Some(hwnd as usize as u32),
                    title: Some(matched_title),
                    error: None,
                }
            });

        res.ok()
            .and_then(|h| h.join().ok())
            .unwrap_or_else(|| WindowManageResult {
                ok: false,
                window_id,
                title: title.map(str::to_string),
                error: Some("Failed spawning window management thread".into()),
            })
    }

    pub fn run_command_as_active_user(
        command: &str,
        cwd: Option<&str>,
        shell: &str,
        timeout_sec: u64,
    ) -> crate::system::TerminalOutput {
        use base64::Engine as _;
        let fail = |msg: String| crate::system::TerminalOutput {
            stdout: String::new(),
            stderr: msg,
            exit_code: 1,
            cwd: cwd.unwrap_or("").to_string(),
            shell: Some(shell.to_string()),
            timed_out: None,
        };

        unsafe {
            let sid = WTSGetActiveConsoleSessionId();
            if sid == 0xFFFF_FFFF {
                return fail("No active console user session found.".into());
            }
            let mut utok: HANDLE = ptr::null_mut();
            if WTSQueryUserToken(sid, &mut utok) == 0 || utok.is_null() {
                return fail("WTSQueryUserToken failed (requires LocalSystem service).".into());
            }
            let _utok_guard = OwnedHandle(utok);

            let mut dup_tok: HANDLE = ptr::null_mut();
            if DuplicateTokenEx(
                utok,
                TOKEN_ALL_ACCESS | TOKEN_DUPLICATE | TOKEN_QUERY,
                ptr::null(),
                SecurityImpersonation,
                TokenPrimary,
                &mut dup_tok,
            ) == 0
                || dup_tok.is_null()
            {
                return fail("DuplicateTokenEx failed for active console user.".into());
            }
            let _dup_guard = OwnedHandle(dup_tok);

            struct EnvBlockGuard {
                block: *mut core::ffi::c_void,
                destroy: Option<unsafe extern "system" fn(*mut core::ffi::c_void) -> i32>,
                module: Option<HMODULE>,
            }
            impl Drop for EnvBlockGuard {
                fn drop(&mut self) {
                    unsafe {
                        if !self.block.is_null() {
                            if let Some(destroy) = self.destroy {
                                destroy(self.block);
                            }
                        }
                        if let Some(module) = self.module {
                            let _ = FreeLibrary(module);
                        }
                    }
                }
            }

            let mut env_guard = EnvBlockGuard {
                block: ptr::null_mut(),
                destroy: None,
                module: None,
            };
            if let Ok(userenv) =
                LoadLibraryExW(windows::core::w!("userenv.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
            {
                env_guard.module = Some(userenv);
                if let Some(p_create) = GetProcAddress(userenv, windows::core::s!("CreateEnvironmentBlock")) {
                    type FnCreateEnv = unsafe extern "system" fn(*mut *mut core::ffi::c_void, HANDLE, i32) -> i32;
                    let create_env: FnCreateEnv = std::mem::transmute(p_create);
                    let _ = create_env(&mut env_guard.block, dup_tok, 0);
                }
                if let Some(p_destroy) = GetProcAddress(userenv, windows::core::s!("DestroyEnvironmentBlock")) {
                    env_guard.destroy = Some(std::mem::transmute(p_destroy));
                }
            }

            let sa = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: ptr::null_mut(),
                bInheritHandle: 1,
            };
            let (mut out_r, mut out_w): (HANDLE, HANDLE) = (ptr::null_mut(), ptr::null_mut());
            let (mut err_r, mut err_w): (HANDLE, HANDLE) = (ptr::null_mut(), ptr::null_mut());
            if CreatePipe(&mut out_r, &mut out_w, &sa, 0) == 0 {
                return fail("CreatePipe failed for active_user execution.".into());
            }
            let _out_r_guard = OwnedHandle(out_r);
            let out_w_guard = OwnedHandle(out_w);
            if CreatePipe(&mut err_r, &mut err_w, &sa, 0) == 0 {
                return fail("CreatePipe failed for active_user execution.".into());
            }
            let _err_r_guard = OwnedHandle(err_r);
            let err_w_guard = OwnedHandle(err_w);
            SetHandleInformation(out_r, HANDLE_FLAG_INHERIT, 0);
            SetHandleInformation(err_r, HANDLE_FLAG_INHERIT, 0);

            let sysroot = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
            let cmd_line = if shell.eq_ignore_ascii_case("cmd") {
                format!(
                    r#""{sysroot}\System32\cmd.exe" /D /C "{}""#,
                    command.replace('\r', "").replace('\n', " & ")
                )
            } else {
                let ps_wrap = format!(
                    "$ProgressPreference='SilentlyContinue';[Console]::OutputEncoding=[System.Text.Encoding]::UTF8;$OutputEncoding=[System.Text.Encoding]::UTF8;\n{command}"
                );
                let utf16: Vec<u8> = ps_wrap.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
                let b64 = base64::engine::general_purpose::STANDARD.encode(utf16);
                format!(
                    r#""{sysroot}\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand {b64}"#
                )
            };
            let mut cmd_w = to_wide(&cmd_line);
            let cwd_w = cwd.filter(|s| !s.trim().is_empty()).map(to_wide);

            let mut si: STARTUPINFOW = core::mem::zeroed();
            si.cb = size_of::<STARTUPINFOW>() as u32;
            si.dwFlags = STARTF_USESTDHANDLES;
            si.hStdOutput = out_w;
            si.hStdError = err_w;
            let mut pi: PROCESS_INFORMATION = core::mem::zeroed();

            let ok = CreateProcessAsUserW(
                dup_tok,
                ptr::null(),
                cmd_w.as_mut_ptr(),
                ptr::null(),
                ptr::null(),
                1,
                CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
                env_guard.block as *const core::ffi::c_void,
                cwd_w.as_ref().map(|v| v.as_ptr()).unwrap_or(ptr::null()),
                &si,
                &mut pi,
            );
            drop(out_w_guard);
            drop(err_w_guard);
            drop(env_guard);
            if ok == 0 {
                return fail(format!(
                    "CreateProcessAsUserW failed (win32 {})",
                    windows_sys::Win32::Foundation::GetLastError()
                ));
            }
            let _hproc = OwnedHandle(pi.hProcess);
            let _hthr = OwnedHandle(pi.hThread);

            let read_all = |h: HANDLE| -> Vec<u8> {
                let mut acc = Vec::new();
                let mut buf = [0u8; 4096];
                while acc.len() < 384 * 1024 {
                    let mut n: u32 = 0;
                    if ReadFile(h, buf.as_mut_ptr(), buf.len() as u32, &mut n, ptr::null_mut()) == 0
                        || n == 0
                    {
                        break;
                    }
                    acc.extend_from_slice(&buf[..n as usize]);
                }
                acc
            };

            let out_handle = std::thread::spawn({
                let raw = out_r as usize;
                move || read_all(raw as HANDLE)
            });
            let err_handle = std::thread::spawn({
                let raw = err_r as usize;
                move || read_all(raw as HANDLE)
            });

            let deadline = Instant::now() + Duration::from_secs(timeout_sec.clamp(5, 300));
            let mut timed_out = false;
            loop {
                let wait = WaitForSingleObject(pi.hProcess, 100);
                if wait == WAIT_OBJECT_0 {
                    break;
                }
                if Instant::now() >= deadline {
                    timed_out = true;
                    let _ = TerminateProcess(pi.hProcess, 124);
                    let _ = WaitForSingleObject(pi.hProcess, 1000);
                    break;
                }
            }

            let mut exit_code: u32 = if timed_out { 124 } else { 1 };
            let _ = GetExitCodeProcess(pi.hProcess, &mut exit_code);
            let stdout_bytes = out_handle.join().unwrap_or_default();
            let stderr_bytes = err_handle.join().unwrap_or_default();
            let mut stdout = String::from_utf8_lossy(&stdout_bytes).into_owned();
            let mut stderr = String::from_utf8_lossy(&stderr_bytes).into_owned();
            crate::system::truncate_utf8_bytes(&mut stdout, 256 * 1024);
            crate::system::truncate_utf8_bytes(&mut stderr, 128 * 1024);

            crate::system::TerminalOutput {
                stdout,
                stderr,
                exit_code: exit_code as i32,
                cwd: cwd.unwrap_or("").to_string(),
                shell: Some(if shell.eq_ignore_ascii_case("cmd") {
                    "cmd".into()
                } else {
                    "powershell".into()
                }),
                timed_out: timed_out.then_some(true),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_uac_interaction_capability() {
        assert!(compute_can_interact_with_uac(true, true, true));
        assert!(compute_can_interact_with_uac(true, false, true));
        assert!(compute_can_interact_with_uac(false, true, false));
        assert!(!compute_can_interact_with_uac(false, true, true));
        assert!(!compute_can_interact_with_uac(false, false, false));
    }

    #[test]
    fn normalizes_uac_rects_to_display() {
        let disp = DisplayInfo {
            id: "1".into(),
            source_id: "screen:1:0".into(),
            name: "Primary".into(),
            width: 1920,
            height: 1080,
            x: 0,
            y: 0,
            scale_factor: 1.0,
            is_primary: true,
            hdr: None,
        };
        let (nx, ny, nw, nh) = normalize_rect_to_display(960, 540, 192, 108, Some(&disp));
        assert_eq!((nx, ny, nw, nh), (0.5, 0.5, 0.1, 0.1));
    }
}
