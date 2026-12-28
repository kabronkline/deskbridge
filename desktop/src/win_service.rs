//! Windows Session 0 `LocalSystem` Service + Active Console Session Agent Supervisor.
//!
//! Enables true Unattended Access on Windows before sign-in, across Fast User Switching,
//! on lock screens, during UAC Secure Desktop prompts, and with real `Ctrl+Alt+Del` (`SendSAS`).

use crate::errors::AppError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceInstallState {
    NotInstalled,
    Stopped,
    Starting,
    Running,
    Stopping,
    Unavailable,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceAction {
    Install,
    Uninstall,
    SyncConfig,
}

pub fn is_service_supported() -> bool {
    cfg!(target_os = "windows") && !crate::autostart::is_msix_packaged()
}

pub fn service_setup_log_path() -> std::path::PathBuf {
    crate::config::machine_data_dir().join("service-setup.log")
}

pub fn query_service_state() -> ServiceInstallState {
    #[cfg(target_os = "windows")]
    {
        if !is_service_supported() {
            return ServiceInstallState::Unavailable;
        }
        os::query_service_state()
    }
    #[cfg(not(target_os = "windows"))]
    {
        ServiceInstallState::Unavailable
    }
}

pub fn is_service_running() -> bool {
    matches!(
        query_service_state(),
        ServiceInstallState::Running | ServiceInstallState::Starting
    )
}

#[allow(dead_code)]
pub fn request_elevated_service_action(
    action: ServiceAction,
    seed_json: Option<String>,
) -> Result<(), AppError> {
    #[cfg(target_os = "windows")]
    {
        if !is_service_supported() {
            return Err(AppError::by_code("DB-5005").with_technical(
                "Windows System Service is only available in the standard Windows Desktop build (not MSIX).",
            ));
        }
        os::request_elevated_service_action(action, seed_json)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (action, seed_json);
        Err(AppError::by_code("DB-5005").with_technical("Windows Service is unsupported on this OS"))
    }
}

pub fn request_service_send_sas() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        os::send_admin_pipe_command("SEND_SAS")
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err("Not running on Windows".into())
    }
}

#[allow(dead_code)]
pub fn request_service_reload_config() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        os::send_admin_pipe_command("RELOAD_CONFIG")
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err("Not running on Windows".into())
    }
}

#[allow(dead_code)]
pub fn active_console_session_id() -> u32 {
    #[cfg(target_os = "windows")]
    {
        os::active_console_session_id()
    }
    #[cfg(not(target_os = "windows"))]
    {
        0
    }
}

pub fn run_install_service_cli(seed_pipe: Option<&str>) -> i32 {
    #[cfg(target_os = "windows")]
    {
        os::run_install_service_cli(seed_pipe)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = seed_pipe;
        1
    }
}

pub fn run_uninstall_service_cli() -> i32 {
    #[cfg(target_os = "windows")]
    {
        os::run_uninstall_service_cli()
    }
    #[cfg(not(target_os = "windows"))]
    {
        1
    }
}

pub fn run_sync_service_config_cli(seed_pipe: Option<&str>) -> i32 {
    #[cfg(target_os = "windows")]
    {
        os::run_sync_service_config_cli(seed_pipe)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = seed_pipe;
        1
    }
}

pub fn run_upgrade_to_service_cli(handoff_pipe: Option<&str>) -> i32 {
    #[cfg(target_os = "windows")]
    {
        os::run_upgrade_to_service_cli(handoff_pipe)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = handoff_pipe;
        1
    }
}

#[cfg(target_os = "windows")]
pub fn start_session_agent_ipc_listener<F>(on_join: F)
where
    F: Fn(String) + Send + 'static,
{
    os::start_session_agent_ipc_listener(on_join);
}

pub fn run_service_dispatcher() -> i32 {
    #[cfg(target_os = "windows")]
    {
        os::run_service_dispatcher()
    }
    #[cfg(not(target_os = "windows"))]
    {
        1
    }
}

#[cfg(target_os = "windows")]
mod os {
    use super::{service_setup_log_path, ServiceAction, ServiceInstallState};
    use crate::config::{
        machine_config_path, machine_secure_dir, machine_status_path,
        read_service_status, write_service_status, ConfigPatch, ConfigStore, ServiceSeedPayload,
    };
    use crate::errors::AppError;
    use std::ffi::OsStr;
    use std::fs;
    use std::mem::size_of;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;
    use std::process::Command;
    use std::ptr;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex, OnceLock,
    };
    use std::time::{Duration, Instant};
    use windows::core::{s, w};
    use windows::Win32::Foundation::FreeLibrary;
    use windows::Win32::System::LibraryLoader::{
        GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, LocalFree, ERROR_FILE_NOT_FOUND, ERROR_PIPE_CONNECTED,
        ERROR_SERVICE_DOES_NOT_EXIST, ERROR_SERVICE_EXISTS, HANDLE, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
    use windows_sys::Win32::Security::{
        DuplicateTokenEx, SecurityImpersonation, SetTokenInformation, TokenPrimary,
        TokenSessionId, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FlushFileBuffers, ReadFile, WriteFile, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
        OPEN_EXISTING,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, WaitNamedPipeW,
        PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
    };
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegSetValueExW, HKEY, HKEY_LOCAL_MACHINE,
        KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ,
    };
    use windows_sys::Win32::System::RemoteDesktop::WTSGetActiveConsoleSessionId;
    use windows_sys::Win32::System::Services::{
        ChangeServiceConfig2W, ChangeServiceConfigW, CloseServiceHandle, ControlService,
        CreateServiceW, DeleteService, OpenSCManagerW, OpenServiceW, QueryServiceStatusEx,
        RegisterServiceCtrlHandlerExW, SetServiceStatus, StartServiceCtrlDispatcherW,
        StartServiceW, SC_ACTION, SC_ACTION_RESTART, SC_HANDLE, SC_MANAGER_ALL_ACCESS,
        SC_MANAGER_CONNECT, SC_STATUS_PROCESS_INFO, SERVICE_ACCEPT_SESSIONCHANGE,
        SERVICE_ACCEPT_SHUTDOWN, SERVICE_ACCEPT_STOP, SERVICE_ALL_ACCESS, SERVICE_AUTO_START,
        SERVICE_CONFIG_DESCRIPTION, SERVICE_CONFIG_FAILURE_ACTIONS,
        SERVICE_CONTROL_INTERROGATE, SERVICE_CONTROL_SESSIONCHANGE, SERVICE_CONTROL_SHUTDOWN,
        SERVICE_CONTROL_STOP, SERVICE_DESCRIPTIONW, SERVICE_ERROR_NORMAL, SERVICE_QUERY_STATUS,
        SERVICE_RUNNING, SERVICE_START_PENDING, SERVICE_STATUS, SERVICE_STATUS_HANDLE,
        SERVICE_STATUS_PROCESS, SERVICE_STOPPED, SERVICE_STOP_PENDING, SERVICE_TABLE_ENTRYW,
        SERVICE_WIN32_OWN_PROCESS, SERVICE_FAILURE_ACTIONSW,
    };
    use windows_sys::Win32::System::Threading::{
        CreateProcessAsUserW, GetCurrentProcess, GetExitCodeProcess, OpenProcessToken,
        ResumeThread, TerminateProcess, WaitForSingleObject, CREATE_NO_WINDOW, CREATE_SUSPENDED,
        CREATE_UNICODE_ENVIRONMENT, PROCESS_INFORMATION, STARTUPINFOW,
    };
    use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};

    pub const SERVICE_NAME: &str = "DeskBridgeService";
    const SERVICE_DISPLAY_NAME: &str = "DeskBridge Unattended Remote Support Service";
    const SERVICE_DESCRIPTION: &str =
        "Maintains encrypted unattended remote support access before Windows sign-in, across user switching, and on UAC/Lock screens.";
    pub const ADMIN_PIPE_NAME: &str = r"\\.\pipe\DeskBridgeServiceAdmin";
    pub const SESSION_AGENT_PIPE_NAME: &str = r"\\.\pipe\DeskBridgeSessionAgent";
    const CREATE_NO_WINDOW_FLAG: u32 = 0x0800_0000;
    const SDDL_REVISION_1: u32 = 1;
    const PIPE_ACCESS_DUPLEX: u32 = 0x0000_0003;
    const ERROR_CANCELLED: u32 = 1223;
    const MAXIMUM_ALLOWED: u32 = 0x0200_0000;
    const NO_ERROR: u32 = 0;
    const ERROR_CALL_NOT_IMPLEMENTED: u32 = 120;
    const SW_HIDE: i32 = 0;

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    fn system32_exe(name: &str) -> PathBuf {
        let root = std::env::var("SystemRoot")
            .or_else(|_| std::env::var("WINDIR"))
            .unwrap_or_else(|_| r"C:\Windows".to_string());
        PathBuf::from(root).join("System32").join(name)
    }

    pub fn service_install_exe_path() -> PathBuf {
        let pf = std::env::var("ProgramFiles")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| r"C:\Program Files".to_string());
        PathBuf::from(pf).join("DeskBridge").join("DeskBridge.exe")
    }

    fn write_setup_log(msg: &str) {
        let path = service_setup_log_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        use std::io::Write;
        if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&path) {
            let _ = writeln!(f, "{}", msg);
        }
    }

    pub fn active_console_session_id() -> u32 {
        unsafe { WTSGetActiveConsoleSessionId() }
    }

    struct ScmHandle(SC_HANDLE);
    impl Drop for ScmHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    CloseServiceHandle(self.0);
                }
            }
        }
    }

    struct OwnedHandle(HANDLE);
    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }

    pub struct OwnedSd(PSECURITY_DESCRIPTOR);
    impl Drop for OwnedSd {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    LocalFree(self.0);
                }
            }
        }
    }

    pub fn query_service_state() -> ServiceInstallState {
        let svc_name_w = to_wide(SERVICE_NAME);
        unsafe {
            let scm = OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_CONNECT);
            if scm.is_null() {
                return ServiceInstallState::Unavailable;
            }
            let _scm_guard = ScmHandle(scm);

            let svc = OpenServiceW(scm, svc_name_w.as_ptr(), SERVICE_QUERY_STATUS);
            if svc.is_null() {
                let err = GetLastError();
                if err == ERROR_SERVICE_DOES_NOT_EXIST {
                    return ServiceInstallState::NotInstalled;
                }
                return ServiceInstallState::Unavailable;
            }
            let _svc_guard = ScmHandle(svc);

            query_service_handle_state(svc)
        }
    }

    fn query_service_handle_state(svc: SC_HANDLE) -> ServiceInstallState {
        let mut ssp: SERVICE_STATUS_PROCESS = unsafe { core::mem::zeroed() };
        let mut needed: u32 = 0;
        let ok = unsafe {
            QueryServiceStatusEx(
                svc,
                SC_STATUS_PROCESS_INFO,
                (&mut ssp as *mut SERVICE_STATUS_PROCESS).cast(),
                size_of::<SERVICE_STATUS_PROCESS>() as u32,
                &mut needed,
            )
        };
        if ok == 0 {
            return ServiceInstallState::Unavailable;
        }
        match ssp.dwCurrentState {
            x if x == SERVICE_RUNNING => ServiceInstallState::Running,
            x if x == SERVICE_START_PENDING => ServiceInstallState::Starting,
            x if x == SERVICE_STOP_PENDING => ServiceInstallState::Stopping,
            x if x == SERVICE_STOPPED => ServiceInstallState::Stopped,
            _ => ServiceInstallState::Stopped,
        }
    }

    pub fn request_elevated_service_action(
        action: ServiceAction,
        seed_json: Option<String>,
    ) -> Result<(), AppError> {
        let exe = std::env::current_exe().map_err(|e| {
            AppError::by_code("DB-5005")
                .with_technical(format!("Cannot locate DeskBridge.exe: {e}"))
        })?;

        let params = match action {
            ServiceAction::Install => {
                let payload = seed_json.ok_or_else(|| {
                    AppError::by_code("DB-5005")
                        .with_technical("Missing service configuration seed payload")
                })?;
                let pipe_spec =
                    crate::launch::start_one_shot_handoff_pipe(payload).map_err(|e| {
                        AppError::by_code("DB-5005")
                            .with_technical(format!("Failed creating seed pipe: {e}"))
                    })?;
                format!("--install-service --seed-pipe={pipe_spec}")
            }
            ServiceAction::SyncConfig => {
                let payload = seed_json.ok_or_else(|| {
                    AppError::by_code("DB-5005")
                        .with_technical("Missing service configuration seed payload")
                })?;
                let pipe_spec =
                    crate::launch::start_one_shot_handoff_pipe(payload).map_err(|e| {
                        AppError::by_code("DB-5005")
                            .with_technical(format!("Failed creating seed pipe: {e}"))
                    })?;
                format!("--sync-service-config --seed-pipe={pipe_spec}")
            }
            ServiceAction::Uninstall => "--uninstall-service".to_string(),
        };

        let verb_w = to_wide("runas");
        let file_w = to_wide(&exe.to_string_lossy());
        let params_w = to_wide(&params);

        let mut sei: SHELLEXECUTEINFOW = unsafe { core::mem::zeroed() };
        sei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        sei.fMask = SEE_MASK_NOCLOSEPROCESS;
        sei.lpVerb = verb_w.as_ptr();
        sei.lpFile = file_w.as_ptr();
        sei.lpParameters = params_w.as_ptr();
        sei.nShow = SW_HIDE;

        let launched = unsafe { ShellExecuteExW(&mut sei) };
        if launched == 0 {
            let err = unsafe { GetLastError() };
            if err == ERROR_CANCELLED {
                return Err(AppError::uac_canceled(crate::input::can_process_elevate()));
            }
            return Err(AppError::by_code("DB-5005")
                .with_technical(format!("ShellExecuteExW runas error {err}")));
        }

        if sei.hProcess.is_null() {
            return Err(AppError::by_code("DB-5005")
                .with_technical("Elevated helper process handle was null"));
        }
        let _proc_guard = OwnedHandle(sei.hProcess);

        unsafe {
            let wait = WaitForSingleObject(sei.hProcess, 60_000);
            if wait != 0 {
                return Err(AppError::by_code("DB-5005")
                    .with_technical("Timed out waiting for elevated service setup helper"));
            }
            let mut code: u32 = 1;
            if GetExitCodeProcess(sei.hProcess, &mut code) == 0 || code != 0 {
                let tail = fs::read_to_string(service_setup_log_path())
                    .ok()
                    .and_then(|s| s.lines().last().map(|l| l.to_string()))
                    .unwrap_or_default();
                return Err(AppError::by_code("DB-5005").with_technical(format!(
                    "Elevated service helper exited with code {code}{}",
                    if tail.is_empty() {
                        String::new()
                    } else {
                        format!(": {tail}")
                    }
                )));
            }
        }
        Ok(())
    }

    pub fn send_admin_pipe_command(cmd: &str) -> Result<(), String> {
        let name_w = to_wide(ADMIN_PIPE_NAME);
        let h = unsafe {
            let deadline = Instant::now() + Duration::from_millis(1200);
            loop {
                let handle = CreateFileW(
                    name_w.as_ptr(),
                    FILE_GENERIC_READ | FILE_GENERIC_WRITE,
                    0,
                    ptr::null(),
                    OPEN_EXISTING,
                    0,
                    ptr::null_mut(),
                );
                if handle != INVALID_HANDLE_VALUE && !handle.is_null() {
                    break handle;
                }
                let err = GetLastError();
                if err == ERROR_FILE_NOT_FOUND || Instant::now() >= deadline {
                    return Err(format!("Service admin pipe unavailable (win32 {err})"));
                }
                WaitNamedPipeW(name_w.as_ptr(), 150);
                std::thread::sleep(Duration::from_millis(40));
            }
        };
        let _guard = OwnedHandle(h);
        let mut msg = cmd.trim().to_string();
        msg.push('\n');
        let bytes = msg.as_bytes();
        let mut written: u32 = 0;
        let write_ok =
            unsafe { WriteFile(h, bytes.as_ptr(), bytes.len() as u32, &mut written, ptr::null_mut()) };
        if write_ok == 0 || written == 0 {
            return Err("Failed writing command to service admin pipe".into());
        }
        unsafe {
            FlushFileBuffers(h);
        }
        let mut buf = [0u8; 256];
        let mut n: u32 = 0;
        let read_ok =
            unsafe { ReadFile(h, buf.as_mut_ptr(), buf.len() as u32, &mut n, ptr::null_mut()) };
        if read_ok == 0 || n == 0 {
            return Err("No response from service admin pipe".into());
        }
        let resp = String::from_utf8_lossy(&buf[..n as usize]).trim().to_string();
        if resp.starts_with("OK") {
            Ok(())
        } else {
            Err(resp)
        }
    }

    fn lockdown_secure_dir(dir: &PathBuf) -> Result<(), String> {
        fs::create_dir_all(dir).map_err(|e| format!("create_dir_all secure dir: {e}"))?;
        let out = Command::new(system32_exe("icacls.exe"))
            .creation_flags(CREATE_NO_WINDOW_FLAG)
            .args([
                dir.to_string_lossy().as_ref(),
                "/inheritance:r",
                "/grant:r",
                "*S-1-5-18:(OI)(CI)F",
                "*S-1-5-32-544:(OI)(CI)F",
            ])
            .output()
            .map_err(|e| format!("icacls launch failed: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "icacls failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        Ok(())
    }

    fn ensure_software_sas_policy() {
        let subkey_w = to_wide(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System");
        let val_w = to_wide("SoftwareSASGeneration");
        let mut hkey: HKEY = ptr::null_mut();
        let rc = unsafe {
            RegCreateKeyExW(
                HKEY_LOCAL_MACHINE,
                subkey_w.as_ptr(),
                0,
                ptr::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                ptr::null(),
                &mut hkey,
                ptr::null_mut(),
            )
        };
        if rc == 0 && !hkey.is_null() {
            let val: u32 = 1; // Allow services to call SendSAS(0)
            unsafe {
                RegSetValueExW(
                    hkey,
                    val_w.as_ptr(),
                    0,
                    REG_DWORD,
                    (&val as *const u32).cast(),
                    size_of::<u32>() as u32,
                );
                RegCloseKey(hkey);
            }
        }
    }

    fn register_safemode_network_service() {
        let subkey_w = to_wide(r"SYSTEM\CurrentControlSet\Control\SafeBoot\Network\DeskBridgeService");
        let data_w = to_wide("Service");
        let mut hkey: HKEY = ptr::null_mut();
        let rc = unsafe {
            RegCreateKeyExW(
                HKEY_LOCAL_MACHINE,
                subkey_w.as_ptr(),
                0,
                ptr::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                ptr::null(),
                &mut hkey,
                ptr::null_mut(),
            )
        };
        if rc == 0 && !hkey.is_null() {
            unsafe {
                RegSetValueExW(
                    hkey,
                    ptr::null(),
                    0,
                    REG_SZ,
                    data_w.as_ptr() as *const u8,
                    (data_w.len() * 2) as u32,
                );
                RegCloseKey(hkey);
            }
        }
    }

    fn stop_service_handle_and_wait(svc: SC_HANDLE, timeout_ms: u64) {
        let mut status: SERVICE_STATUS = unsafe { core::mem::zeroed() };
        unsafe {
            ControlService(svc, SERVICE_CONTROL_STOP, &mut status);
        }
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            if query_service_handle_state(svc) == ServiceInstallState::Stopped {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    fn stop_existing_service_if_present() {
        let svc_name_w = to_wide(SERVICE_NAME);
        unsafe {
            let scm = OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_ALL_ACCESS);
            if scm.is_null() {
                return;
            }
            let _scm_guard = ScmHandle(scm);
            let svc = OpenServiceW(scm, svc_name_w.as_ptr(), SERVICE_ALL_ACCESS);
            if svc.is_null() {
                return;
            }
            let _svc_guard = ScmHandle(svc);
            if query_service_handle_state(svc) != ServiceInstallState::Stopped {
                stop_service_handle_and_wait(svc, 10_000);
            }
        }
    }

    fn copy_self_to_program_files() -> Result<PathBuf, String> {
        let cur = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
        let dst = service_install_exe_path();
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create Program Files dir: {e}"))?;
        }
        let cur_canon = fs::canonicalize(&cur).unwrap_or(cur.clone());
        let dst_canon = fs::canonicalize(&dst).unwrap_or(dst.clone());
        if !cur_canon
            .to_string_lossy()
            .eq_ignore_ascii_case(&dst_canon.to_string_lossy())
        {
            fs::copy(&cur, &dst).map_err(|e| format!("copy DeskBridge.exe to Program Files: {e}"))?;
        }
        Ok(dst)
    }

    fn register_and_start_scm_service(exe_path: &PathBuf) -> Result<(), String> {
        let svc_name_w = to_wide(SERVICE_NAME);
        let disp_name_w = to_wide(SERVICE_DISPLAY_NAME);
        let desc_w = to_wide(SERVICE_DESCRIPTION);
        let bin_path = format!("\"{}\" --service", exe_path.to_string_lossy());
        let bin_w = to_wide(&bin_path);
        let account_w = to_wide("LocalSystem");

        unsafe {
            let scm = OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_ALL_ACCESS);
            if scm.is_null() {
                return Err(format!("OpenSCManagerW failed (win32 {})", GetLastError()));
            }
            let _scm_guard = ScmHandle(scm);

            let mut svc = CreateServiceW(
                scm,
                svc_name_w.as_ptr(),
                disp_name_w.as_ptr(),
                SERVICE_ALL_ACCESS,
                SERVICE_WIN32_OWN_PROCESS,
                SERVICE_AUTO_START,
                SERVICE_ERROR_NORMAL,
                bin_w.as_ptr(),
                ptr::null(),
                ptr::null_mut(),
                ptr::null(),
                account_w.as_ptr(),
                ptr::null(),
            );
            if svc.is_null() {
                let err = GetLastError();
                if err != ERROR_SERVICE_EXISTS {
                    return Err(format!("CreateServiceW failed (win32 {err})"));
                }
                svc = OpenServiceW(scm, svc_name_w.as_ptr(), SERVICE_ALL_ACCESS);
                if svc.is_null() {
                    return Err(format!("OpenServiceW failed (win32 {})", GetLastError()));
                }
                let ok = ChangeServiceConfigW(
                    svc,
                    SERVICE_WIN32_OWN_PROCESS,
                    SERVICE_AUTO_START,
                    SERVICE_ERROR_NORMAL,
                    bin_w.as_ptr(),
                    ptr::null(),
                    ptr::null_mut(),
                    ptr::null(),
                    account_w.as_ptr(),
                    ptr::null(),
                    disp_name_w.as_ptr(),
                );
                if ok == 0 {
                    let cerr = GetLastError();
                    CloseServiceHandle(svc);
                    return Err(format!("ChangeServiceConfigW failed (win32 {cerr})"));
                }
            }
            let _svc_guard = ScmHandle(svc);

            let desc = SERVICE_DESCRIPTIONW {
                lpDescription: desc_w.as_ptr() as *mut u16,
            };
            let _ = ChangeServiceConfig2W(
                svc,
                SERVICE_CONFIG_DESCRIPTION,
                (&desc as *const SERVICE_DESCRIPTIONW).cast(),
            );

            let mut actions = [
                SC_ACTION {
                    Type: SC_ACTION_RESTART,
                    Delay: 5_000,
                },
                SC_ACTION {
                    Type: SC_ACTION_RESTART,
                    Delay: 10_000,
                },
                SC_ACTION {
                    Type: SC_ACTION_RESTART,
                    Delay: 30_000,
                },
            ];
            let fail_cfg = SERVICE_FAILURE_ACTIONSW {
                dwResetPeriod: 86_400,
                lpRebootMsg: ptr::null_mut(),
                lpCommand: ptr::null_mut(),
                cActions: actions.len() as u32,
                lpsaActions: actions.as_mut_ptr(),
            };
            let _ = ChangeServiceConfig2W(
                svc,
                SERVICE_CONFIG_FAILURE_ACTIONS,
                (&fail_cfg as *const SERVICE_FAILURE_ACTIONSW).cast(),
            );

            if query_service_handle_state(svc) != ServiceInstallState::Running {
                if StartServiceW(svc, 0, ptr::null()) == 0 {
                    let serr = GetLastError();
                    return Err(format!("StartServiceW failed (win32 {serr})"));
                }
            }

            let deadline = Instant::now() + Duration::from_secs(15);
            loop {
                if query_service_handle_state(svc) == ServiceInstallState::Running {
                    return Ok(());
                }
                if Instant::now() >= deadline {
                    return Err("Timed out waiting for DeskBridgeService to enter Running state".into());
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    }

    pub fn run_install_service_cli(seed_pipe: Option<&str>) -> i32 {
        if !crate::input::is_process_elevated() {
            write_setup_log("install-service failed: process is not elevated");
            return 1;
        }

        let seed_opt = seed_pipe.and_then(|spec| {
            crate::launch::read_handoff_pipe_raw(spec)
                .and_then(|raw| serde_json::from_str::<ServiceSeedPayload>(raw.trim()).ok())
        });

        stop_existing_service_if_present();

        let exe_path = match copy_self_to_program_files() {
            Ok(p) => p,
            Err(e) => {
                write_setup_log(&format!("install-service failed: {e}"));
                return 1;
            }
        };

        let secure_dir = machine_secure_dir();
        if let Err(e) = lockdown_secure_dir(&secure_dir) {
            write_setup_log(&format!("install-service failed locking secure dir: {e}"));
            return 1;
        }

        let cfg_store = ConfigStore::new_machine(machine_config_path());
        if let Some(mut seed) = seed_opt {
            seed.unattended_enabled = true;
            cfg_store.apply_seed(seed);
        } else {
            cfg_store.update(ConfigPatch {
                unattended_enabled: Some(true),
                ..Default::default()
            });
        }
        let _ = lockdown_secure_dir(&secure_dir);

        ensure_software_sas_policy();
        register_safemode_network_service();

        if let Err(e) = register_and_start_scm_service(&exe_path) {
            write_setup_log(&format!("install-service failed: {e}"));
            return 1;
        }
        write_setup_log("DeskBridgeService installed and started cleanly.");
        0
    }

    pub fn run_uninstall_service_cli() -> i32 {
        if !crate::input::is_process_elevated() {
            write_setup_log("uninstall-service failed: process is not elevated");
            return 1;
        }

        let svc_name_w = to_wide(SERVICE_NAME);
        unsafe {
            let scm = OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_ALL_ACCESS);
            if !scm.is_null() {
                let _scm_guard = ScmHandle(scm);
                let svc = OpenServiceW(scm, svc_name_w.as_ptr(), SERVICE_ALL_ACCESS);
                if !svc.is_null() {
                    let _svc_guard = ScmHandle(svc);
                    if query_service_handle_state(svc) != ServiceInstallState::Stopped {
                        stop_service_handle_and_wait(svc, 10_000);
                    }
                    let _ = DeleteService(svc);
                }
            }
            let safeboot_w =
                to_wide(r"SYSTEM\CurrentControlSet\Control\SafeBoot\Network\DeskBridgeService");
            let _ = RegDeleteTreeW(HKEY_LOCAL_MACHINE, safeboot_w.as_ptr());
        }

        let _ = fs::remove_file(machine_config_path());
        let _ = fs::remove_file(machine_status_path());
        let exe_path = service_install_exe_path();
        let cur_exe = std::env::current_exe().ok();
        let running_from_installed = cur_exe
            .as_ref()
            .and_then(|c| fs::canonicalize(c).ok())
            .zip(fs::canonicalize(&exe_path).ok())
            .map(|(a, b)| a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy()))
            .unwrap_or(false);
        if !running_from_installed {
            let _ = fs::remove_file(&exe_path);
            if let Some(dir) = exe_path.parent() {
                let _ = fs::remove_dir(dir);
            }
        }
        write_setup_log("DeskBridgeService uninstalled.");
        0
    }

    pub fn run_sync_service_config_cli(seed_pipe: Option<&str>) -> i32 {
        if !crate::input::is_process_elevated() {
            write_setup_log("sync-service-config failed: process is not elevated");
            return 1;
        }
        let Some(seed) = seed_pipe.and_then(|spec| {
            crate::launch::read_handoff_pipe_raw(spec)
                .and_then(|raw| serde_json::from_str::<ServiceSeedPayload>(raw.trim()).ok())
        }) else {
            write_setup_log("sync-service-config failed: invalid or missing seed pipe");
            return 1;
        };

        let secure_dir = machine_secure_dir();
        if let Err(e) = lockdown_secure_dir(&secure_dir) {
            write_setup_log(&format!("sync-service-config failed locking secure dir: {e}"));
            return 1;
        }
        let store = ConfigStore::new_machine(machine_config_path());
        store.apply_seed(seed);

        if send_admin_pipe_command("RELOAD_CONFIG").is_err() {
            stop_existing_service_if_present();
            let exe = service_install_exe_path();
            if exe.is_file() {
                let _ = register_and_start_scm_service(&exe);
            }
        }
        0
    }

    pub fn build_system_only_sd() -> Option<(OwnedSd, SECURITY_ATTRIBUTES)> {
        let sddl_w = to_wide("D:P(A;;GA;;;SY)");
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl_w.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                ptr::null_mut(),
            )
        };
        if ok == 0 || sd.is_null() {
            return None;
        }
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };
        Some((OwnedSd(sd), sa))
    }

    pub fn start_session_agent_ipc_listener<F>(on_join: F)
    where
        F: Fn(String) + Send + 'static,
    {
        let name_w = to_wide(SESSION_AGENT_PIPE_NAME);
        std::thread::Builder::new()
            .name("deskbridge-agent-ipc".into())
            .spawn(move || loop {
                let sa_opt = build_system_only_sd();
                let sa_ptr = sa_opt
                    .as_ref()
                    .map(|(_, sa)| sa as *const SECURITY_ATTRIBUTES)
                    .unwrap_or(ptr::null());
                let hpipe = unsafe {
                    CreateNamedPipeW(
                        name_w.as_ptr(),
                        PIPE_ACCESS_DUPLEX,
                        PIPE_TYPE_BYTE
                            | PIPE_READMODE_BYTE
                            | PIPE_WAIT
                            | PIPE_REJECT_REMOTE_CLIENTS,
                        2,
                        65_536,
                        1024,
                        0,
                        sa_ptr,
                    )
                };
                if hpipe == INVALID_HANDLE_VALUE || hpipe.is_null() {
                    std::thread::sleep(Duration::from_millis(250));
                    continue;
                }
                let connected = unsafe {
                    ConnectNamedPipe(hpipe, ptr::null_mut()) != 0
                        || GetLastError() == ERROR_PIPE_CONNECTED
                };
                if connected {
                    let mut buf = vec![0u8; 32_768];
                    let mut n: u32 = 0;
                    let ok = unsafe {
                        ReadFile(
                            hpipe,
                            buf.as_mut_ptr(),
                            buf.len() as u32,
                            &mut n,
                            ptr::null_mut(),
                        )
                    };
                    let resp: &[u8] = if ok != 0 && n > 0 {
                        let line = String::from_utf8_lossy(&buf[..n as usize])
                            .trim()
                            .to_string();
                        if !line.is_empty() {
                            on_join(line);
                            b"OK\n"
                        } else {
                            b"ERR empty\n"
                        }
                    } else {
                        b"ERR read\n"
                    };
                    let mut written: u32 = 0;
                    unsafe {
                        WriteFile(
                            hpipe,
                            resp.as_ptr(),
                            resp.len() as u32,
                            &mut written,
                            ptr::null_mut(),
                        );
                        FlushFileBuffers(hpipe);
                        DisconnectNamedPipe(hpipe);
                    }
                }
                unsafe {
                    CloseHandle(hpipe);
                }
            })
            .ok();
    }

    fn forward_join_to_session_agent(json_payload: &str) -> Result<(), String> {
        let name_w = to_wide(SESSION_AGENT_PIPE_NAME);
        let deadline = Instant::now() + Duration::from_secs(6);
        let h = unsafe {
            loop {
                let handle = CreateFileW(
                    name_w.as_ptr(),
                    FILE_GENERIC_READ | FILE_GENERIC_WRITE,
                    0,
                    ptr::null(),
                    OPEN_EXISTING,
                    0,
                    ptr::null_mut(),
                );
                if handle != INVALID_HANDLE_VALUE && !handle.is_null() {
                    break handle;
                }
                if Instant::now() >= deadline {
                    return Err("Session agent IPC pipe timed out".into());
                }
                WaitNamedPipeW(name_w.as_ptr(), 150);
                std::thread::sleep(Duration::from_millis(80));
            }
        };
        let _guard = OwnedHandle(h);
        let mut msg = json_payload.trim().to_string();
        msg.push('\n');
        let bytes = msg.as_bytes();
        let mut written: u32 = 0;
        let ok = unsafe {
            WriteFile(h, bytes.as_ptr(), bytes.len() as u32, &mut written, ptr::null_mut())
        };
        if ok == 0 || written == 0 {
            return Err("Failed writing JOIN_SESSION payload to session agent".into());
        }
        unsafe {
            FlushFileBuffers(h);
        }
        let mut buf = [0u8; 128];
        let mut n: u32 = 0;
        let rok = unsafe { ReadFile(h, buf.as_mut_ptr(), buf.len() as u32, &mut n, ptr::null_mut()) };
        if rok == 0 || n == 0 {
            return Err("No ACK from session agent".into());
        }
        let resp = String::from_utf8_lossy(&buf[..n as usize]).trim().to_string();
        if resp.starts_with("OK") {
            Ok(())
        } else {
            Err(resp)
        }
    }

    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct UpgradeToServicePayload {
        code: Option<String>,
        psk: Option<String>,
        server_url: Option<String>,
        data_dir: Option<String>,
        enable_unattended: Option<bool>,
        seed: Option<ServiceSeedPayload>,
    }

    pub fn run_upgrade_to_service_cli(handoff_pipe: Option<&str>) -> i32 {
        if !crate::input::is_process_elevated() {
            write_setup_log("upgrade-to-service failed: process is not elevated");
            return 1;
        }
        let Some(raw) = handoff_pipe.and_then(crate::launch::read_handoff_pipe_raw) else {
            write_setup_log("upgrade-to-service failed: missing or expired handoff pipe");
            return 1;
        };
        let payload: UpgradeToServicePayload = match serde_json::from_str(raw.trim()) {
            Ok(p) => p,
            Err(e) => {
                write_setup_log(&format!("upgrade-to-service failed parsing payload: {e}"));
                return 1;
            }
        };
        if let Some(ref dd) = payload.data_dir {
            if !dd.trim().is_empty() {
                std::env::set_var("DESKBRIDGE_DATA_DIR", dd.trim());
            }
        }

        let secure_dir = machine_secure_dir();
        if let Err(e) = lockdown_secure_dir(&secure_dir) {
            write_setup_log(&format!("upgrade-to-service failed locking secure dir: {e}"));
            return 1;
        }

        let enable_unattended = payload.enable_unattended.unwrap_or(false);
        let cfg_store = ConfigStore::new_machine(machine_config_path());
        if let Some(mut seed) = payload.seed {
            seed.unattended_enabled = enable_unattended || seed.unattended_enabled;
            cfg_store.apply_seed(seed);
        } else {
            cfg_store.update(ConfigPatch {
                unattended_enabled: Some(enable_unattended),
                ..Default::default()
            });
        }
        let _ = lockdown_secure_dir(&secure_dir);

        ensure_software_sas_policy();
        register_safemode_network_service();

        let svc_running = query_service_state() == ServiceInstallState::Running;
        if !svc_running {
            let exe_path = match copy_self_to_program_files() {
                Ok(p) => p,
                Err(e) => {
                    write_setup_log(&format!("upgrade-to-service copy failed: {e}"));
                    return 1;
                }
            };
            if let Err(e) = register_and_start_scm_service(&exe_path) {
                write_setup_log(&format!("upgrade-to-service SCM start failed: {e}"));
                return 1;
            }
        } else {
            let _ = send_admin_pipe_command("RELOAD_CONFIG");
            std::thread::sleep(Duration::from_millis(500));
        }

        if let Some(code) = payload.code.filter(|c| !c.trim().is_empty()) {
            let join_json = serde_json::json!({
                "code": code.trim(),
                "psk": payload.psk,
                "serverUrl": payload.server_url,
                "autoAccept": true,
            })
            .to_string();
            let mut sent = false;
            for _ in 0..8 {
                if send_admin_pipe_command(&format!("JOIN_SESSION {join_json}")).is_ok() {
                    sent = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(400));
            }
            if !sent {
                write_setup_log("upgrade-to-service failed dispatching JOIN_SESSION to service");
                return 1;
            }
            let _ = crate::launch::try_forward_to_existing_instance(&["--takeover-quit".to_string()]);
        }
        write_setup_log("upgrade-to-service completed cleanly.");
        0
    }

    // -------------------------------------------------------------------------
    // Session 0 Service Runtime
    // -------------------------------------------------------------------------

    struct ServiceRuntime {
        status_handle_raw: usize,
        stop_requested: AtomicBool,
        reload_requested: AtomicBool,
        wake_lock: Mutex<bool>,
        wake_cv: Condvar,
    }

    static RUNTIME: OnceLock<Arc<ServiceRuntime>> = OnceLock::new();

    impl ServiceRuntime {
        fn wake(&self) {
            if let Ok(mut g) = self.wake_lock.lock() {
                *g = true;
                self.wake_cv.notify_all();
            }
        }

        fn set_status(&self, state: u32, controls_accepted: u32, wait_hint_ms: u32) {
            let handle = self.status_handle_raw as SERVICE_STATUS_HANDLE;
            if handle.is_null() {
                return;
            }
            let st = SERVICE_STATUS {
                dwServiceType: SERVICE_WIN32_OWN_PROCESS,
                dwCurrentState: state,
                dwControlsAccepted: controls_accepted,
                dwWin32ExitCode: 0,
                dwServiceSpecificExitCode: 0,
                dwCheckPoint: 0,
                dwWaitHint: wait_hint_ms,
            };
            unsafe {
                SetServiceStatus(handle, &st);
            }
        }
    }

    unsafe extern "system" fn service_ctrl_handler(
        control: u32,
        _event_type: u32,
        _event_data: *mut core::ffi::c_void,
        _context: *mut core::ffi::c_void,
    ) -> u32 {
        let Some(rt) = RUNTIME.get() else {
            return NO_ERROR;
        };
        match control {
            x if x == SERVICE_CONTROL_STOP || x == SERVICE_CONTROL_SHUTDOWN => {
                rt.stop_requested.store(true, Ordering::SeqCst);
                rt.set_status(SERVICE_STOP_PENDING, 0, 5_000);
                rt.wake();
                NO_ERROR
            }
            x if x == SERVICE_CONTROL_SESSIONCHANGE => {
                rt.wake();
                NO_ERROR
            }
            x if x == SERVICE_CONTROL_INTERROGATE => NO_ERROR,
            _ => ERROR_CALL_NOT_IMPLEMENTED,
        }
    }

    pub fn build_system_admin_sd() -> Option<(OwnedSd, SECURITY_ATTRIBUTES)> {
        let sddl_w = to_wide("D:P(A;;GA;;;SY)(A;;GA;;;BA)");
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl_w.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                ptr::null_mut(),
            )
        };
        if ok == 0 || sd.is_null() {
            return None;
        }
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };
        Some((OwnedSd(sd), sa))
    }

    fn invoke_send_sas_from_service() {
        unsafe {
            if let Ok(sas) = LoadLibraryExW(w!("sas.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) {
                if let Some(proc) = GetProcAddress(sas, s!("SendSAS")) {
                    type FnSendSas = unsafe extern "system" fn(i32);
                    let send_sas: FnSendSas = std::mem::transmute(proc);
                    send_sas(0);
                }
                let _ = FreeLibrary(sas);
            }
        }
    }

    fn start_admin_pipe_server(rt: Arc<ServiceRuntime>) {
        let name_w = to_wide(ADMIN_PIPE_NAME);
        std::thread::Builder::new()
            .name("deskbridge-svc-pipe".into())
            .spawn(move || {
                while !rt.stop_requested.load(Ordering::SeqCst) {
                    let sa_opt = build_system_admin_sd();
                    let sa_ptr = sa_opt
                        .as_ref()
                        .map(|(_, sa)| sa as *const SECURITY_ATTRIBUTES)
                        .unwrap_or(ptr::null());
                    let hpipe = unsafe {
                        CreateNamedPipeW(
                            name_w.as_ptr(),
                            PIPE_ACCESS_DUPLEX,
                            PIPE_TYPE_BYTE
                                | PIPE_READMODE_BYTE
                                | PIPE_WAIT
                                | PIPE_REJECT_REMOTE_CLIENTS,
                            4,
                            1024,
                            1024,
                            0,
                            sa_ptr,
                        )
                    };
                    if hpipe == INVALID_HANDLE_VALUE || hpipe.is_null() {
                        std::thread::sleep(Duration::from_millis(250));
                        continue;
                    }
                    let connected = unsafe {
                        ConnectNamedPipe(hpipe, ptr::null_mut()) != 0
                            || GetLastError() == ERROR_PIPE_CONNECTED
                    };
                    if connected && !rt.stop_requested.load(Ordering::SeqCst) {
                        let mut buf = vec![0u8; 32_768];
                        let mut n: u32 = 0;
                        let ok = unsafe {
                            ReadFile(hpipe, buf.as_mut_ptr(), buf.len() as u32, &mut n, ptr::null_mut())
                        };
                        let resp: &[u8] = if ok != 0 && n > 0 {
                            let cmd = String::from_utf8_lossy(&buf[..n as usize]).trim().to_string();
                            if let Some(join_json) = cmd.strip_prefix("JOIN_SESSION ") {
                                if forward_join_to_session_agent(join_json).is_ok() {
                                    b"OK\n"
                                } else {
                                    b"ERR session agent unavailable\n"
                                }
                            } else {
                                match cmd.as_str() {
                                    "SEND_SAS" => {
                                        invoke_send_sas_from_service();
                                        b"OK\n"
                                    }
                                    "RELOAD_CONFIG" => {
                                        rt.reload_requested.store(true, Ordering::SeqCst);
                                        rt.wake();
                                        b"OK\n"
                                    }
                                    _ => b"ERR unknown command\n",
                                }
                            }
                        } else {
                            b"ERR empty\n"
                        };
                        let mut written: u32 = 0;
                        unsafe {
                            WriteFile(hpipe, resp.as_ptr(), resp.len() as u32, &mut written, ptr::null_mut());
                            FlushFileBuffers(hpipe);
                            DisconnectNamedPipe(hpipe);
                        }
                    }
                    unsafe {
                        CloseHandle(hpipe);
                    }
                }
            })
            .ok();
    }

    fn spawn_session_agent_in_console(
        exe_path: &PathBuf,
        session_id: u32,
        job_handle: HANDLE,
    ) -> Option<HANDLE> {
        unsafe {
            let mut sys_tok: HANDLE = ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), MAXIMUM_ALLOWED, &mut sys_tok) == 0
                || sys_tok.is_null()
            {
                return None;
            }
            let _sys_tok_guard = OwnedHandle(sys_tok);

            let mut dup_tok: HANDLE = ptr::null_mut();
            if DuplicateTokenEx(
                sys_tok,
                MAXIMUM_ALLOWED,
                ptr::null(),
                SecurityImpersonation,
                TokenPrimary,
                &mut dup_tok,
            ) == 0
                || dup_tok.is_null()
            {
                return None;
            }
            let _dup_tok_guard = OwnedHandle(dup_tok);

            if SetTokenInformation(
                dup_tok,
                TokenSessionId,
                (&session_id as *const u32).cast(),
                size_of::<u32>() as u32,
            ) == 0
            {
                return None;
            }

            let exe_str = exe_path.to_string_lossy().to_string();
            let exe_w = to_wide(&exe_str);
            let mut cmd_w = to_wide(&format!("\"{exe_str}\" --session-agent"));
            let dir_w = to_wide(
                exe_path
                    .parent()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|| r"C:\Program Files\DeskBridge".to_string())
                    .as_str(),
            );
            let mut desktop_w = to_wide(r"winsta0\default");

            let mut si: STARTUPINFOW = core::mem::zeroed();
            si.cb = size_of::<STARTUPINFOW>() as u32;
            si.lpDesktop = desktop_w.as_mut_ptr();
            let mut pi: PROCESS_INFORMATION = core::mem::zeroed();

            let ok = CreateProcessAsUserW(
                dup_tok,
                exe_w.as_ptr(),
                cmd_w.as_mut_ptr(),
                ptr::null(),
                ptr::null(),
                0,
                CREATE_NO_WINDOW | CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT,
                ptr::null(),
                dir_w.as_ptr(),
                &si,
                &mut pi,
            );
            if ok == 0 {
                write_setup_log(&format!(
                    "CreateProcessAsUserW failed for console session {session_id} (win32 {})",
                    GetLastError()
                ));
                return None;
            }

            if !job_handle.is_null() {
                let _ = AssignProcessToJobObject(job_handle, pi.hProcess);
            }
            ResumeThread(pi.hThread);
            CloseHandle(pi.hThread);
            Some(pi.hProcess)
        }
    }

    unsafe extern "system" fn service_main(_argc: u32, _argv: *mut *mut u16) {
        let svc_name_w = to_wide(SERVICE_NAME);
        let handle =
            RegisterServiceCtrlHandlerExW(svc_name_w.as_ptr(), Some(service_ctrl_handler), ptr::null());
        if handle.is_null() {
            return;
        }
        let handle_raw = handle as usize;
        let rt = RUNTIME.get_or_init(|| {
            Arc::new(ServiceRuntime {
                status_handle_raw: handle_raw,
                stop_requested: AtomicBool::new(false),
                reload_requested: AtomicBool::new(false),
                wake_lock: Mutex::new(false),
                wake_cv: Condvar::new(),
            })
        });

        let accepted = SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN | SERVICE_ACCEPT_SESSIONCHANGE;
        rt.set_status(SERVICE_START_PENDING, 0, 4_000);
        start_admin_pipe_server(Arc::clone(rt));

        let job = CreateJobObjectW(ptr::null(), ptr::null());
        if !job.is_null() {
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = core::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let _ = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
        }
        let _job_guard = OwnedHandle(job);

        rt.set_status(SERVICE_RUNNING, accepted, 0);

        let exe_path = std::env::current_exe().unwrap_or_else(|_| service_install_exe_path());
        let mut child: Option<(u32, HANDLE)> = None;
        let mut last_spawn_fail = Instant::now() - Duration::from_secs(60);

        while !rt.stop_requested.load(Ordering::SeqCst) {
            let active_sid = WTSGetActiveConsoleSessionId();
            let reload = rt.reload_requested.swap(false, Ordering::SeqCst);

            let child_alive = if let Some((_sid, hproc)) = child {
                WaitForSingleObject(hproc, 0) != 0
            } else {
                false
            };

            let need_replace = reload
                || !child_alive
                || child.map(|(sid, _)| sid != active_sid).unwrap_or(true);

            if need_replace {
                if let Some((_old_sid, old_proc)) = child.take() {
                    if WaitForSingleObject(old_proc, 0) != 0 {
                        let _ = TerminateProcess(old_proc, 0);
                        let _ = WaitForSingleObject(old_proc, 2_000);
                    }
                    CloseHandle(old_proc);
                }

                if active_sid != 0xFFFF_FFFF && !rt.stop_requested.load(Ordering::SeqCst) {
                    if last_spawn_fail.elapsed() >= Duration::from_millis(800) {
                        if let Some(hproc) = spawn_session_agent_in_console(&exe_path, active_sid, job) {
                            child = Some((active_sid, hproc));
                        } else {
                            last_spawn_fail = Instant::now();
                        }
                    }
                }
            }

            if let Ok(mut g) = rt.wake_lock.lock() {
                if !*g && !rt.stop_requested.load(Ordering::SeqCst) {
                    let (new_g, _) = rt
                        .wake_cv
                        .wait_timeout(g, Duration::from_millis(1200))
                        .unwrap_or_else(|e| e.into_inner());
                    g = new_g;
                }
                *g = false;
            }
        }

        if let Some((_sid, hproc)) = child.take() {
            let _ = TerminateProcess(hproc, 0);
            let _ = WaitForSingleObject(hproc, 2_000);
            CloseHandle(hproc);
        }

        if let Some(mut snap) = read_service_status() {
            snap.online = false;
            snap.active_phase = "Stopped".into();
            write_service_status(&snap);
        }

        rt.set_status(SERVICE_STOPPED, 0, 0);
    }

    pub fn run_service_dispatcher() -> i32 {
        let mut name_w = to_wide(SERVICE_NAME);
        let table = [
            SERVICE_TABLE_ENTRYW {
                lpServiceName: name_w.as_mut_ptr(),
                lpServiceProc: Some(service_main),
            },
            SERVICE_TABLE_ENTRYW {
                lpServiceName: ptr::null_mut(),
                lpServiceProc: None,
            },
        ];
        let ok = unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) };
        if ok == 0 {
            1
        } else {
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_state_query_never_panics() {
        let state = query_service_state();
        #[cfg(target_os = "windows")]
        {
            if crate::autostart::is_msix_packaged() {
                assert_eq!(state, ServiceInstallState::Unavailable);
            } else {
                assert_ne!(state, ServiceInstallState::Starting);
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            assert_eq!(state, ServiceInstallState::Unavailable);
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn builds_system_admin_pipe_security_descriptor() {
        assert!(os::build_system_admin_sd().is_some());
    }
}
