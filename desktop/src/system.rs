use crate::capture::DisplayInfo;
use crate::files::normalize_windows_path;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use sysinfo::{Disks, Networks, Pid, System};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::oneshot;
use tokio::time::timeout;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskTelemetry {
    pub mount: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetTelemetry {
    pub name: String,
    pub address: String,
    pub family: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessTelemetry {
    pub pid: u32,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exe_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowInfo {
    pub id: u32,
    pub pid: u32,
    pub title: String,
    pub app_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exe_path: Option<String>,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub z: i32,
    pub is_minimized: bool,
    pub is_maximized: bool,
    pub is_focused: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub norm_x: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub norm_y: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub norm_w: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub norm_h: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemTelemetry {
    pub hostname: String,
    pub platform: String,
    pub os_release: String,
    pub arch: String,
    pub uptime_seconds: u64,
    pub cpu_model: String,
    pub cpu_cores: usize,
    pub cpu_load_percent: u8,
    pub memory_total_bytes: u64,
    pub memory_used_bytes: u64,
    pub disks: Vec<DiskTelemetry>,
    pub network_interfaces: Vec<NetTelemetry>,
    pub processes: Vec<ProcessTelemetry>,
    pub timestamp: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KillResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
    pub cwd: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shell: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timed_out: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobStatusSnapshot {
    pub job_id: String,
    pub status: String, // "running" | "done" | "timed_out" | "cancelled" | "failed" | "not_found"
    pub stdout: String,
    pub stderr: String,
    pub stdout_offset: usize,
    pub stderr_offset: usize,
    pub stdout_total_bytes: usize,
    pub stderr_total_bytes: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    pub cwd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell: Option<String>,
    pub elapsed_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub fn platform_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "darwin"
    } else if cfg!(target_os = "windows") {
        "win32"
    } else {
        "linux"
    }
}

pub fn arch_name() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => other,
    }
}

pub fn host_name() -> String {
    hostname::get()
        .ok()
        .and_then(|s| s.into_string().ok())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "DeskBridge-Device".to_string())
}

pub fn user_name() -> String {
    whoami::username()
}

pub fn os_release_string() -> String {
    System::os_version().unwrap_or_else(|| std::env::consts::OS.to_string())
}

pub fn collect_system_telemetry() -> SystemTelemetry {
    let mut sys = System::new_all();
    sys.refresh_cpu_usage();
    std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL.max(Duration::from_millis(250)));
    sys.refresh_cpu_usage();
    sys.refresh_memory();
    sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);

    let cpus = sys.cpus();
    let cpu_model = cpus
        .first()
        .map(|c| c.brand().trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Unknown CPU".to_string());
    let cpu_cores = cpus.len().max(1);
    let cpu_load_percent = sys.global_cpu_usage().round().clamp(0.0, 100.0) as u8;

    let disks_info = Disks::new_with_refreshed_list();
    let mut disks = Vec::new();
    for d in disks_info.list() {
        let mount = normalize_windows_path(d.mount_point());
        if !cfg!(target_os = "windows") && mount != "/" && !mount.starts_with("/Volumes/") {
            continue;
        }
        let total = d.total_space();
        if total > 0 {
            disks.push(DiskTelemetry {
                mount,
                total_bytes: total,
                free_bytes: d.available_space(),
            });
        }
    }

    let networks = Networks::new_with_refreshed_list();
    let mut network_interfaces = Vec::new();
    for (iface_name, data) in networks.list() {
        for ip in data.ip_networks() {
            if ip.addr.is_ipv4() && !ip.addr.is_loopback() {
                network_interfaces.push(NetTelemetry {
                    name: iface_name.clone(),
                    address: ip.addr.to_string(),
                    family: "IPv4".to_string(),
                });
            }
        }
    }

    let mut procs: Vec<(f32, u64, ProcessTelemetry)> = sys
        .processes()
        .iter()
        .map(|(pid, p)| {
            let cpu_pct = p.cpu_usage();
            let mem_bytes = p.memory();
            let mem_mb = mem_bytes as f64 / (1024.0 * 1024.0);
            let exe_path = p
                .exe()
                .map(normalize_windows_path)
                .filter(|s| !s.is_empty());
            let parent_pid = p.parent().map(|pp| pp.as_u32());
            (
                cpu_pct,
                mem_bytes,
                ProcessTelemetry {
                    pid: pid.as_u32(),
                    name: p.name().to_string_lossy().into_owned(),
                    cpu: Some(format!("{cpu_pct:.1}%")),
                    memory: Some(format!("{mem_mb:.1} MB")),
                    parent_pid,
                    exe_path,
                },
            )
        })
        .collect();
    procs.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.1.cmp(&a.1))
    });
    let processes = procs.into_iter().take(250).map(|(_, _, p)| p).collect();

    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);

    SystemTelemetry {
        hostname: host_name(),
        platform: platform_name().to_string(),
        os_release: os_release_string(),
        arch: arch_name().to_string(),
        uptime_seconds: System::uptime(),
        cpu_model,
        cpu_cores,
        cpu_load_percent,
        memory_total_bytes: sys.total_memory(),
        memory_used_bytes: sys.used_memory(),
        disks,
        network_interfaces,
        processes,
        timestamp,
    }
}

pub fn collect_visible_windows(active_display: Option<&DisplayInfo>) -> Vec<WindowInfo> {
    #[cfg(target_os = "windows")]
    if let Some(desk_name) = crate::win_capture::active_input_desktop_name() {
        if !desk_name.eq_ignore_ascii_case("Default") {
            let winlogon_wins = crate::win_uac::enumerate_active_desktop_windows(active_display);
            if !winlogon_wins.is_empty() {
                return winlogon_wins;
            }
        }
    }
    let Ok(raw_windows) = xcap::Window::all() else {
        #[cfg(target_os = "windows")]
        return crate::win_uac::enumerate_active_desktop_windows(active_display);
        #[cfg(not(target_os = "windows"))]
        return Vec::new();
    };
    let mut sys = System::new();
    sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    let pid_paths: HashMap<u32, String> = sys
        .processes()
        .iter()
        .filter_map(|(pid, p)| {
            let path = p.exe().map(normalize_windows_path).filter(|s| !s.is_empty())?;
            Some((pid.as_u32(), path))
        })
        .collect();

    let mut out = Vec::new();
    for w in raw_windows {
        let width = w.width().unwrap_or(0);
        let height = w.height().unwrap_or(0);
        let title = w.title().unwrap_or_default().trim().to_string();
        let app_name = w.app_name().unwrap_or_default().trim().to_string();
        let is_minimized = w.is_minimized().unwrap_or(false);
        if (width == 0 || height == 0) && title.is_empty() {
            continue;
        }
        if title.is_empty() && app_name.is_empty() {
            continue;
        }
        let id = w.id().unwrap_or(0);
        let pid = w.pid().unwrap_or(0);
        let x = w.x().unwrap_or(0);
        let y = w.y().unwrap_or(0);
        let z = w.z().unwrap_or(0);
        let is_maximized = w.is_maximized().unwrap_or(false);
        let is_focused = w.is_focused().unwrap_or(false);
        let exe_path = pid_paths.get(&pid).cloned();

        let (norm_x, norm_y, norm_w, norm_h) = if let Some(d) = active_display {
            if d.width > 0 && d.height > 0 {
                let dw = d.width as f64;
                let dh = d.height as f64;
                let nx = ((x - d.x) as f64 / dw).clamp(-1.0, 2.0);
                let ny = ((y - d.y) as f64 / dh).clamp(-1.0, 2.0);
                let nw = (width as f64 / dw).clamp(0.0, 2.0);
                let nh = (height as f64 / dh).clamp(0.0, 2.0);
                (
                    Some((nx * 10000.0).round() / 10000.0),
                    Some((ny * 10000.0).round() / 10000.0),
                    Some((nw * 10000.0).round() / 10000.0),
                    Some((nh * 10000.0).round() / 10000.0),
                )
            } else {
                (None, None, None, None)
            }
        } else {
            (None, None, None, None)
        };

        out.push(WindowInfo {
            id,
            pid,
            title,
            app_name,
            exe_path,
            x,
            y,
            width,
            height,
            z,
            is_minimized,
            is_maximized,
            is_focused,
            norm_x,
            norm_y,
            norm_w,
            norm_h,
        });
        if out.len() >= 80 {
            break;
        }
    }
    out
}

pub fn kill_process_by_id(pid: u32) -> KillResult {
    if pid <= 1 {
        return KillResult {
            ok: false,
            error: Some("Invalid PID".into()),
        };
    }
    let mut sys = System::new();
    sys.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[Pid::from_u32(pid)]), true);
    if let Some(proc_item) = sys.process(Pid::from_u32(pid)) {
        if proc_item.kill() {
            KillResult {
                ok: true,
                error: None,
            }
        } else {
            KillResult {
                ok: false,
                error: Some(if cfg!(target_os = "windows") {
                    "Access denied terminating process — try 'Restart as Administrator' for system or elevated processes.".into()
                } else {
                    "Permission denied terminating process".into()
                }),
            }
        }
    } else {
        KillResult {
            ok: false,
            error: Some("Process not found".into()),
        }
    }
}

fn find_executable(candidates: &[&str], path_name: &str) -> Option<PathBuf> {
    for c in candidates {
        let p = PathBuf::from(c);
        if p.is_file() {
            return Some(p);
        }
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let full = dir.join(path_name);
        if full.is_file() {
            return Some(full);
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn windows_system32_dir() -> PathBuf {
    let sysroot = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    PathBuf::from(sysroot).join("System32")
}

#[cfg(target_os = "windows")]
fn has_wsl_distro_registered() -> bool {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryInfoKeyW, HKEY, HKEY_CURRENT_USER, KEY_READ,
    };
    let subkey: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Lxss\0"
        .encode_utf16()
        .collect();
    unsafe {
        let mut hkey: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
            return false;
        }
        let mut subkeys: u32 = 0;
        let rc = RegQueryInfoKeyW(
            hkey,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut subkeys,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
        let _ = RegCloseKey(hkey);
        rc == 0 && subkeys > 0
    }
}

pub fn detect_available_shells() -> Vec<String> {
    let mut shells = Vec::new();
    if cfg!(target_os = "windows") {
        let prog_files = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
        let pwsh7 = format!(r"{prog_files}\PowerShell\7\pwsh.exe");
        let git_bash1 = format!(r"{prog_files}\Git\bin\bash.exe");
        let git_bash2 = format!(r"{prog_files}\Git\usr\bin\bash.exe");

        if find_executable(&[&pwsh7], "pwsh.exe").is_some() {
            shells.push("pwsh".to_string());
        }
        shells.push("powershell".to_string());
        shells.push("cmd".to_string());
        if find_executable(&[&git_bash1, &git_bash2], "bash.exe").is_some() {
            shells.push("bash".to_string());
        }
        #[cfg(target_os = "windows")]
        {
            let sysroot = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
            let wsl_exe = format!(r"{sysroot}\System32\wsl.exe");
            if PathBuf::from(&wsl_exe).is_file() && has_wsl_distro_registered() {
                shells.push("wsl".to_string());
            }
        }
    } else {
        if PathBuf::from("/bin/zsh").is_file() {
            shells.push("zsh".to_string());
        }
        if PathBuf::from("/bin/bash").is_file() {
            shells.push("bash".to_string());
        }
        if PathBuf::from("/bin/sh").is_file() {
            shells.push("sh".to_string());
        }
        if find_executable(&[], "pwsh").is_some() {
            shells.push("pwsh".to_string());
        }
    }
    shells
}

pub fn truncate_utf8_bytes(s: &mut String, max_bytes: usize) {
    if s.len() <= max_bytes {
        return;
    }
    let suffix = "\n...[truncated]";
    let keep = max_bytes.saturating_sub(suffix.len());
    let mut boundary = keep.min(s.len());
    while boundary > 0 && !s.is_char_boundary(boundary) {
        boundary -= 1;
    }
    s.truncate(boundary);
    s.push_str(suffix);
}

fn encode_powershell_utf16_b64(command: &str) -> String {
    let ps_wrapped = format!(
        "$ProgressPreference='SilentlyContinue';[Console]::OutputEncoding=[System.Text.Encoding]::UTF8;$OutputEncoding=[System.Text.Encoding]::UTF8;\n{command}"
    );
    let utf16: Vec<u8> = ps_wrapped
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();
    base64::engine::general_purpose::STANDARD.encode(utf16)
}

fn try_resolve_cd(trimmed: &str, home: &PathBuf, start_dir: &PathBuf) -> Option<Result<String, String>> {
    // Never intercept compound commands, pipelines, redirections, subexpressions, or multi-line scripts.
    if trimmed.contains(';')
        || trimmed.contains('&')
        || trimmed.contains('|')
        || trimmed.contains('\n')
        || trimmed.contains('\r')
        || trimmed.contains('`')
        || trimmed.contains("$(")
        || trimmed.contains('>')
        || trimmed.contains('<')
    {
        return None;
    }

    let bytes = trimmed.as_bytes();
    let is_drive_switch = cfg!(target_os = "windows")
        && bytes.len() == 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':';

    let lower = trimmed.to_ascii_lowercase();
    let rest_opt = if is_drive_switch {
        Some(format!("{trimmed}\\"))
    } else if lower == "cd" || lower == "chdir" || lower == "set-location" || lower == "sl" {
        Some("~".to_string())
    } else {
        let mut matched = None;
        for prefix in ["cd ", "chdir ", "set-location ", "sl "] {
            if lower.starts_with(prefix) {
                let mut arg = trimmed[prefix.len()..].trim();
                if arg.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("/d")) {
                    let after = arg.get(2..).unwrap_or("");
                    if after.is_empty() || after.starts_with(char::is_whitespace) {
                        arg = after.trim();
                    }
                }
                matched = Some(arg.to_string());
                break;
            }
        }
        matched
    };

    let raw_target_owned = rest_opt?;
    let raw_target = raw_target_owned.trim().trim_matches('"').trim_matches('\'');
    let next = if raw_target.is_empty() || raw_target == "~" {
        home.clone()
    } else if let Some(after_tilde) = raw_target.strip_prefix("~/").or_else(|| raw_target.strip_prefix(r"~\")) {
        home.join(after_tilde)
    } else if cfg!(target_os = "windows")
        && raw_target.len() == 2
        && raw_target.as_bytes()[0].is_ascii_alphabetic()
        && raw_target.as_bytes()[1] == b':'
    {
        PathBuf::from(format!("{raw_target}\\"))
    } else {
        start_dir.join(raw_target)
    };
    if next.is_dir() {
        let resolved = std::fs::canonicalize(&next).unwrap_or(next);
        Some(Ok(normalize_windows_path(&resolved)))
    } else {
        Some(Err(format!("Directory not found: {}", next.display())))
    }
}

fn build_shell_command(command: &str, start_dir: &PathBuf, req_shell: &str) -> (Command, &'static str) {
    let (mut cmd, actual_shell): (Command, &'static str) = if cfg!(target_os = "windows") {
        let prog_files = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
        let pwsh7 = format!(r"{prog_files}\PowerShell\7\pwsh.exe");
        let git_bash1 = format!(r"{prog_files}\Git\bin\bash.exe");
        let git_bash2 = format!(r"{prog_files}\Git\usr\bin\bash.exe");
        #[cfg(target_os = "windows")]
        let (win_ps, win_cmd, win_wsl) = {
            let sys32 = windows_system32_dir();
            (
                sys32.join(r"WindowsPowerShell\v1.0\powershell.exe"),
                sys32.join("cmd.exe"),
                sys32.join("wsl.exe"),
            )
        };
        #[cfg(not(target_os = "windows"))]
        let (win_ps, win_cmd, win_wsl) = (
            PathBuf::from("powershell.exe"),
            PathBuf::from("cmd.exe"),
            PathBuf::from("wsl.exe"),
        );

        let encoded = encode_powershell_utf16_b64(command);

        let chosen = match req_shell {
            "cmd" => {
                let mut c = Command::new(&win_cmd);
                let safe_cmd = command.replace('\r', "").replace('\n', " & ");
                #[cfg(target_os = "windows")]
                {
                    c.args(["/D", "/S", "/C"]);
                    c.raw_arg(format!("\"chcp 65001>nul & {safe_cmd}\""));
                }
                #[cfg(not(target_os = "windows"))]
                c.args(["/D", "/C", &format!("chcp 65001>nul & {safe_cmd}")]);
                (c, "cmd")
            }
            "bash" => {
                if let Some(bash_path) = find_executable(&[&git_bash1, &git_bash2], "bash.exe") {
                    let mut c = Command::new(bash_path);
                    c.args(["-lc", command]);
                    (c, "bash")
                } else {
                    let mut c = Command::new(&win_wsl);
                    c.env("WSL_UTF8", "1");
                    c.args(["--", "bash", "-lc", command]);
                    (c, "wsl")
                }
            }
            "wsl" => {
                let mut c = Command::new(&win_wsl);
                c.env("WSL_UTF8", "1");
                c.args(["--", "bash", "-lc", command]);
                (c, "wsl")
            }
            "pwsh" => {
                if let Some(pwsh_path) = find_executable(&[&pwsh7], "pwsh.exe") {
                    let mut c = Command::new(pwsh_path);
                    c.args(["-NoProfile", "-NonInteractive", "-EncodedCommand", &encoded]);
                    (c, "pwsh")
                } else {
                    let mut c = Command::new(&win_ps);
                    c.args([
                        "-NoProfile",
                        "-NonInteractive",
                        "-ExecutionPolicy",
                        "Bypass",
                        "-EncodedCommand",
                        &encoded,
                    ]);
                    (c, "powershell")
                }
            }
            "auto" => {
                if let Some(pwsh_path) = find_executable(&[&pwsh7], "pwsh.exe") {
                    let mut c = Command::new(pwsh_path);
                    c.args(["-NoProfile", "-NonInteractive", "-EncodedCommand", &encoded]);
                    (c, "pwsh")
                } else {
                    let mut c = Command::new(&win_ps);
                    c.args([
                        "-NoProfile",
                        "-NonInteractive",
                        "-ExecutionPolicy",
                        "Bypass",
                        "-EncodedCommand",
                        &encoded,
                    ]);
                    (c, "powershell")
                }
            }
            _ => {
                let mut c = Command::new(&win_ps);
                c.args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-EncodedCommand",
                    &encoded,
                ]);
                (c, "powershell")
            }
        };
        #[cfg(target_os = "windows")]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let (mut c, label) = chosen;
            c.creation_flags(CREATE_NO_WINDOW);
            (c, label)
        }
        #[cfg(not(target_os = "windows"))]
        chosen
    } else {
        match req_shell {
            "bash" => {
                let mut c = Command::new("/bin/bash");
                c.args(["-lc", command]);
                (c, "bash")
            }
            "sh" => {
                let mut c = Command::new("/bin/sh");
                c.args(["-c", command]);
                (c, "sh")
            }
            "pwsh" if find_executable(&[], "pwsh").is_some() => {
                let mut c = Command::new("pwsh");
                c.args(["-NoProfile", "-NonInteractive", "-Command", command]);
                (c, "pwsh")
            }
            _ => {
                let shell_bin = if PathBuf::from("/bin/zsh").is_file() {
                    ("/bin/zsh", "zsh")
                } else {
                    ("/bin/bash", "bash")
                };
                let mut c = Command::new(shell_bin.0);
                c.args(["-lc", command]);
                (c, shell_bin.1)
            }
        }
    };
    cmd.current_dir(start_dir);
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    cmd.kill_on_drop(true);
    (cmd, actual_shell)
}

fn kill_process_tree(pid_opt: Option<u32>) {
    #[cfg(target_os = "windows")]
    if let Some(pid) = pid_opt {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let taskkill = windows_system32_dir().join("taskkill.exe");
        let _ = std::process::Command::new(taskkill)
            .creation_flags(CREATE_NO_WINDOW)
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .output();
    }
    #[cfg(not(target_os = "windows"))]
    let _ = pid_opt;
}

const COMBINED_MAX_BYTES: usize = 384 * 1024;
const PIPE_CAPTURE_CAP: usize = 512 * 1024;

async fn read_pipe_capped(pipe: Option<tokio::process::ChildStdout>, out: Arc<Mutex<Vec<u8>>>) {
    if let Some(mut p) = pipe {
        let mut chunk = [0u8; 8192];
        loop {
            match p.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let mut guard = out.lock().expect("pipe lock");
                    if guard.len() < PIPE_CAPTURE_CAP {
                        let take = (PIPE_CAPTURE_CAP - guard.len()).min(n);
                        guard.extend_from_slice(&chunk[..take]);
                    }
                }
            }
        }
    }
}

async fn read_err_pipe_capped(pipe: Option<tokio::process::ChildStderr>, out: Arc<Mutex<Vec<u8>>>) {
    if let Some(mut p) = pipe {
        let mut chunk = [0u8; 8192];
        loop {
            match p.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let mut guard = out.lock().expect("pipe lock");
                    if guard.len() < PIPE_CAPTURE_CAP {
                        let take = (PIPE_CAPTURE_CAP - guard.len()).min(n);
                        guard.extend_from_slice(&chunk[..take]);
                    }
                }
            }
        }
    }
}

pub async fn run_remote_command(
    command: String,
    cwd: Option<String>,
    shell: Option<String>,
    timeout_sec: Option<u64>,
) -> TerminalOutput {
    run_remote_command_with_context(command, cwd, shell, timeout_sec, None).await
}

pub async fn run_remote_command_with_context(
    command: String,
    cwd: Option<String>,
    shell: Option<String>,
    timeout_sec: Option<u64>,
    run_as: Option<String>,
) -> TerminalOutput {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
    let start_dir = cwd
        .clone()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| home.clone());
    let start_str = normalize_windows_path(&start_dir);
    let req_shell = shell
        .as_deref()
        .unwrap_or("auto")
        .trim()
        .to_ascii_lowercase();

    if let Some(ctx) = run_as.as_deref().map(|s| s.trim().to_ascii_lowercase()) {
        if ctx == "system" && cfg!(target_os = "windows") && !crate::win_uac::is_running_as_system() {
            return TerminalOutput {
                stdout: String::new(),
                stderr: "run_as=\"system\" requires DeskBridge Windows Service (LocalSystem). Call request_elevation(mode=\"service\") first.".into(),
                exit_code: 1,
                cwd: start_str,
                shell: Some(req_shell),
                timed_out: None,
            };
        }
        #[cfg(target_os = "windows")]
        if ctx == "active_user" && crate::win_uac::is_running_as_system() {
            let cmd_owned = command.clone();
            let cwd_owned = cwd.clone();
            let shell_owned = req_shell.clone();
            let secs = timeout_sec.unwrap_or(60).clamp(5, 300);
            return tokio::task::spawn_blocking(move || {
                crate::win_uac::run_command_as_active_user(
                    &cmd_owned,
                    cwd_owned.as_deref(),
                    &shell_owned,
                    secs,
                )
            })
            .await
            .unwrap_or_else(|e| TerminalOutput {
                stdout: String::new(),
                stderr: format!("active_user task error: {e}"),
                exit_code: 1,
                cwd: start_str,
                shell: Some(req_shell),
                timed_out: None,
            });
        }
    }

    let trimmed = command.trim();
    if let Some(cd_res) = try_resolve_cd(trimmed, &home, &start_dir) {
        return match cd_res {
            Ok(resolved_cwd) => TerminalOutput {
                stdout: String::new(),
                stderr: String::new(),
                exit_code: 0,
                cwd: resolved_cwd,
                shell: Some(req_shell),
                timed_out: None,
            },
            Err(err_msg) => TerminalOutput {
                stdout: String::new(),
                stderr: err_msg,
                exit_code: 1,
                cwd: start_str,
                shell: Some(req_shell),
                timed_out: None,
            },
        };
    }

    let (mut cmd, actual_shell) = build_shell_command(&command, &start_dir, &req_shell);

    let secs = timeout_sec.unwrap_or(60).clamp(1, 300);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) => {
            return TerminalOutput {
                stdout: String::new(),
                stderr: err.to_string(),
                exit_code: 1,
                cwd: start_str,
                shell: Some(actual_shell.to_string()),
                timed_out: None,
            };
        }
    };

    let pid_opt = child.id();
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let stdout_buf = Arc::new(Mutex::new(Vec::new()));
    let stderr_buf = Arc::new(Mutex::new(Vec::new()));
    let mut stdout_task = tokio::spawn(read_pipe_capped(stdout_pipe, Arc::clone(&stdout_buf)));
    let mut stderr_task = tokio::spawn(read_err_pipe_capped(stderr_pipe, Arc::clone(&stderr_buf)));

    match timeout(Duration::from_secs(secs), child.wait()).await {
        Ok(Ok(status)) => {
            if timeout(Duration::from_millis(500), &mut stdout_task).await.is_err() {
                stdout_task.abort();
            }
            if timeout(Duration::from_millis(500), &mut stderr_task).await.is_err() {
                stderr_task.abort();
            }
            let raw_out = std::mem::take(&mut *stdout_buf.lock().expect("pipe lock"));
            let raw_err = std::mem::take(&mut *stderr_buf.lock().expect("pipe lock"));
            let mut stdout = String::from_utf8_lossy(&raw_out).into_owned();
            let mut stderr = String::from_utf8_lossy(&raw_err).into_owned();
            let stdout_cap = if stderr.is_empty() {
                COMBINED_MAX_BYTES
            } else {
                (COMBINED_MAX_BYTES * 3) / 4
            };
            truncate_utf8_bytes(&mut stdout, stdout_cap);
            let remaining = COMBINED_MAX_BYTES.saturating_sub(stdout.len());
            truncate_utf8_bytes(&mut stderr, remaining.max(4096));
            TerminalOutput {
                stdout,
                stderr,
                exit_code: status.code().unwrap_or(1),
                cwd: start_str,
                shell: Some(actual_shell.to_string()),
                timed_out: None,
            }
        }
        Ok(Err(err)) => {
            stdout_task.abort();
            stderr_task.abort();
            TerminalOutput {
                stdout: String::new(),
                stderr: err.to_string(),
                exit_code: 1,
                cwd: start_str,
                shell: Some(actual_shell.to_string()),
                timed_out: None,
            }
        }
        Err(_) => {
            kill_process_tree(pid_opt);
            let _ = child.kill().await;
            let _ = timeout(Duration::from_millis(300), child.wait()).await;
            if timeout(Duration::from_millis(250), &mut stdout_task).await.is_err() {
                stdout_task.abort();
            }
            if timeout(Duration::from_millis(250), &mut stderr_task).await.is_err() {
                stderr_task.abort();
            }
            let raw_out = std::mem::take(&mut *stdout_buf.lock().expect("pipe lock"));
            let raw_err = std::mem::take(&mut *stderr_buf.lock().expect("pipe lock"));
            let mut stdout = String::from_utf8_lossy(&raw_out).into_owned();
            let mut stderr = String::from_utf8_lossy(&raw_err).into_owned();
            truncate_utf8_bytes(&mut stdout, (COMBINED_MAX_BYTES * 3) / 4);
            let remaining = COMBINED_MAX_BYTES.saturating_sub(stdout.len()).max(4096);
            truncate_utf8_bytes(&mut stderr, remaining.saturating_sub(128).max(1024));
            let note = if stdout.is_empty() {
                format!("Command timed out after {secs}s")
            } else {
                format!("Command timed out after {secs}s (partial stdout preserved above)")
            };
            if stderr.is_empty() {
                stderr = note;
            } else {
                stderr.push('\n');
                stderr.push_str(&note);
            }
            TerminalOutput {
                stdout,
                stderr,
                exit_code: 124,
                cwd: start_str,
                shell: Some(actual_shell.to_string()),
                timed_out: Some(true),
            }
        }
    }
}

struct JobRecord {
    job_id: String,
    status: String,
    cwd: String,
    shell: String,
    started_at: Instant,
    finished_elapsed_ms: Option<u64>,
    exit_code: Option<i32>,
    error: Option<String>,
    stdout_buf: Arc<Mutex<Vec<u8>>>,
    stderr_buf: Arc<Mutex<Vec<u8>>>,
    cancel_tx: Option<oneshot::Sender<()>>,
}

impl JobRecord {
    fn snapshot(&self, stdout_offset: usize, stderr_offset: usize, max_bytes: usize) -> JobStatusSnapshot {
        let cap = max_bytes.clamp(1024, COMBINED_MAX_BYTES);
        let (stdout, stdout_total, next_out_off) = {
            let guard = self.stdout_buf.lock().expect("job stdout lock");
            let total = guard.len();
            let start = stdout_offset.min(total);
            let end = (start + cap).min(total);
            let s = String::from_utf8_lossy(&guard[start..end]).into_owned();
            (s, total, end)
        };
        let err_cap = (cap / 2).max(4096);
        let (stderr, stderr_total, next_err_off) = {
            let guard = self.stderr_buf.lock().expect("job stderr lock");
            let total = guard.len();
            let start = stderr_offset.min(total);
            let end = (start + err_cap).min(total);
            let s = String::from_utf8_lossy(&guard[start..end]).into_owned();
            (s, total, end)
        };
        let elapsed_ms = self
            .finished_elapsed_ms
            .unwrap_or_else(|| self.started_at.elapsed().as_millis() as u64);
        JobStatusSnapshot {
            job_id: self.job_id.clone(),
            status: self.status.clone(),
            stdout,
            stderr,
            stdout_offset: next_out_off,
            stderr_offset: next_err_off,
            stdout_total_bytes: stdout_total,
            stderr_total_bytes: stderr_total,
            exit_code: self.exit_code,
            cwd: self.cwd.clone(),
            shell: Some(self.shell.clone()),
            elapsed_ms,
            error: self.error.clone(),
        }
    }
}

pub struct JobManager {
    jobs: Arc<Mutex<HashMap<String, JobRecord>>>,
    order: Arc<Mutex<VecDeque<String>>>,
    seq: AtomicU64,
}

impl Default for JobManager {
    fn default() -> Self {
        Self::new()
    }
}

impl JobManager {
    const MAX_JOBS: usize = 16;

    pub fn new() -> Self {
        Self {
            jobs: Arc::new(Mutex::new(HashMap::new())),
            order: Arc::new(Mutex::new(VecDeque::new())),
            seq: AtomicU64::new(1),
        }
    }

    pub fn start_job(
        &self,
        command: String,
        cwd: Option<String>,
        shell: Option<String>,
        timeout_sec: Option<u64>,
        run_as: Option<&str>,
    ) -> JobStatusSnapshot {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let start_dir = cwd
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| home.clone());
        let start_str = normalize_windows_path(&start_dir);
        let req_shell = shell
            .as_deref()
            .unwrap_or("auto")
            .trim()
            .to_ascii_lowercase();
        let req_run_as = run_as
            .unwrap_or("default")
            .trim()
            .to_ascii_lowercase();

        let id_num = self.seq.fetch_add(1, Ordering::Relaxed);
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let job_id = format!("job_{ts:x}_{id_num}");
        let secs = timeout_sec.unwrap_or(600).clamp(5, 1800);

        if req_run_as == "system" && !crate::win_uac::is_running_as_system() {
            let msg = "run_as=\"system\" requires DeskBridge Windows Service (LocalSystem). Call request_elevation(mode=\"service\") first.".to_string();
            return JobStatusSnapshot {
                job_id,
                status: "failed".into(),
                stdout: String::new(),
                stderr: msg.clone(),
                stdout_offset: 0,
                stderr_offset: 0,
                stdout_total_bytes: 0,
                stderr_total_bytes: 0,
                exit_code: Some(1),
                cwd: start_str,
                shell: Some(req_shell),
                elapsed_ms: 0,
                error: Some(msg),
            };
        }

        #[cfg(target_os = "windows")]
        if req_run_as == "active_user" && crate::win_uac::is_running_as_system() {
            let stdout_buf = Arc::new(Mutex::new(Vec::new()));
            let stderr_buf = Arc::new(Mutex::new(Vec::new()));
            let (cancel_tx, _cancel_rx) = oneshot::channel::<()>();
            let rec = JobRecord {
                job_id: job_id.clone(),
                status: "running".into(),
                cwd: start_str.clone(),
                shell: req_shell.clone(),
                started_at: Instant::now(),
                finished_elapsed_ms: None,
                exit_code: None,
                error: None,
                stdout_buf: Arc::clone(&stdout_buf),
                stderr_buf: Arc::clone(&stderr_buf),
                cancel_tx: Some(cancel_tx),
            };
            let initial_snap = rec.snapshot(0, 0, 64 * 1024);
            {
                let mut map = self.jobs.lock().expect("jobs lock");
                let mut ord = self.order.lock().expect("jobs order lock");
                while map.len() >= Self::MAX_JOBS {
                    if let Some(oldest_pos) = ord
                        .iter()
                        .position(|id| map.get(id).map(|j| j.status != "running").unwrap_or(true))
                    {
                        if let Some(evict_id) = ord.remove(oldest_pos) {
                            map.remove(&evict_id);
                        }
                    } else {
                        break;
                    }
                }
                map.insert(job_id.clone(), rec);
                ord.push_back(job_id.clone());
            }

            let jobs_arc = Arc::clone(&self.jobs);
            let jid = job_id.clone();
            let cmd_owned = command;
            let cwd_owned = cwd;
            let shell_owned = req_shell;
            tokio::spawn(async move {
                let res = tokio::task::spawn_blocking(move || {
                    crate::win_uac::run_command_as_active_user(
                        &cmd_owned,
                        cwd_owned.as_deref(),
                        &shell_owned,
                        secs,
                    )
                })
                .await;
                let mut map = jobs_arc.lock().expect("jobs lock");
                if let Some(job) = map.get_mut(&jid) {
                    if job.status != "cancelled" {
                        match res {
                            Ok(out) => {
                                {
                                    let mut ob = job.stdout_buf.lock().expect("job stdout lock");
                                    ob.extend_from_slice(out.stdout.as_bytes());
                                }
                                {
                                    let mut eb = job.stderr_buf.lock().expect("job stderr lock");
                                    eb.extend_from_slice(out.stderr.as_bytes());
                                }
                                job.status = if out.timed_out.unwrap_or(false) {
                                    "timed_out".into()
                                } else {
                                    "done".into()
                                };
                                job.exit_code = Some(out.exit_code);
                                job.error = if out.timed_out.unwrap_or(false) {
                                    Some(format!("Job timed out after {secs}s"))
                                } else {
                                    None
                                };
                            }
                            Err(e) => {
                                job.status = "failed".into();
                                job.exit_code = Some(1);
                                job.error = Some(e.to_string());
                            }
                        }
                        job.finished_elapsed_ms = Some(job.started_at.elapsed().as_millis() as u64);
                    }
                    job.cancel_tx = None;
                }
            });
            return initial_snap;
        }

        let (mut cmd, actual_shell) = build_shell_command(&command, &start_dir, &req_shell);

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(err) => {
                return JobStatusSnapshot {
                    job_id,
                    status: "failed".into(),
                    stdout: String::new(),
                    stderr: err.to_string(),
                    stdout_offset: 0,
                    stderr_offset: 0,
                    stdout_total_bytes: 0,
                    stderr_total_bytes: 0,
                    exit_code: Some(1),
                    cwd: start_str,
                    shell: Some(actual_shell.to_string()),
                    elapsed_ms: 0,
                    error: Some(err.to_string()),
                };
            }
        };

        let pid_opt = child.id();
        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();
        let stdout_buf = Arc::new(Mutex::new(Vec::new()));
        let stderr_buf = Arc::new(Mutex::new(Vec::new()));
        let (cancel_tx, mut cancel_rx) = oneshot::channel::<()>();

        let rec = JobRecord {
            job_id: job_id.clone(),
            status: "running".into(),
            cwd: start_str.clone(),
            shell: actual_shell.to_string(),
            started_at: Instant::now(),
            finished_elapsed_ms: None,
            exit_code: None,
            error: None,
            stdout_buf: Arc::clone(&stdout_buf),
            stderr_buf: Arc::clone(&stderr_buf),
            cancel_tx: Some(cancel_tx),
        };
        let initial_snap = rec.snapshot(0, 0, 64 * 1024);

        {
            let mut map = self.jobs.lock().expect("jobs lock");
            let mut ord = self.order.lock().expect("jobs order lock");
            while map.len() >= Self::MAX_JOBS {
                if let Some(oldest_pos) = ord
                    .iter()
                    .position(|id| map.get(id).map(|j| j.status != "running").unwrap_or(true))
                {
                    if let Some(evict_id) = ord.remove(oldest_pos) {
                        map.remove(&evict_id);
                    }
                } else {
                    break;
                }
            }
            map.insert(job_id.clone(), rec);
            ord.push_back(job_id.clone());
        }

        let jobs_arc = Arc::clone(&self.jobs);
        let jid = job_id.clone();
        tokio::spawn(async move {
            let mut stdout_task = tokio::spawn(read_pipe_capped(stdout_pipe, Arc::clone(&stdout_buf)));
            let mut stderr_task = tokio::spawn(read_err_pipe_capped(stderr_pipe, Arc::clone(&stderr_buf)));

            let deadline = tokio::time::sleep(Duration::from_secs(secs));
            tokio::pin!(deadline);

            let (final_status, final_code, final_err) = tokio::select! {
                res = child.wait() => {
                    match res {
                        Ok(st) => ("done".to_string(), Some(st.code().unwrap_or(1)), None),
                        Err(e) => ("failed".to_string(), Some(1), Some(e.to_string())),
                    }
                }
                _ = &mut cancel_rx => {
                    kill_process_tree(pid_opt);
                    let _ = child.kill().await;
                    let _ = timeout(Duration::from_millis(300), child.wait()).await;
                    ("cancelled".to_string(), Some(130), Some("Job cancelled".to_string()))
                }
                _ = &mut deadline => {
                    kill_process_tree(pid_opt);
                    let _ = child.kill().await;
                    let _ = timeout(Duration::from_millis(300), child.wait()).await;
                    ("timed_out".to_string(), Some(124), Some(format!("Job timed out after {secs}s")))
                }
            };

            if timeout(Duration::from_millis(300), &mut stdout_task).await.is_err() {
                stdout_task.abort();
            }
            if timeout(Duration::from_millis(300), &mut stderr_task).await.is_err() {
                stderr_task.abort();
            }

            let mut map = jobs_arc.lock().expect("jobs lock");
            if let Some(job) = map.get_mut(&jid) {
                job.status = final_status;
                job.exit_code = final_code;
                job.error = final_err;
                job.finished_elapsed_ms = Some(job.started_at.elapsed().as_millis() as u64);
                job.cancel_tx = None;
            }
        });

        initial_snap
    }

    pub fn poll_job(
        &self,
        job_id: &str,
        stdout_offset: usize,
        stderr_offset: usize,
        max_bytes: usize,
    ) -> JobStatusSnapshot {
        let map = self.jobs.lock().expect("jobs lock");
        if let Some(job) = map.get(job_id) {
            job.snapshot(stdout_offset, stderr_offset, max_bytes)
        } else {
            JobStatusSnapshot {
                job_id: job_id.to_string(),
                status: "not_found".into(),
                stdout: String::new(),
                stderr: String::new(),
                stdout_offset: 0,
                stderr_offset: 0,
                stdout_total_bytes: 0,
                stderr_total_bytes: 0,
                exit_code: None,
                cwd: String::new(),
                shell: None,
                elapsed_ms: 0,
                error: Some(format!("Background job '{job_id}' not found (expired or session restarted).")),
            }
        }
    }

    pub fn cancel_job(&self, job_id: &str) -> JobStatusSnapshot {
        let mut map = self.jobs.lock().expect("jobs lock");
        if let Some(job) = map.get_mut(job_id) {
            if let Some(tx) = job.cancel_tx.take() {
                let _ = tx.send(());
                job.status = "cancelled".into();
                job.exit_code = Some(130);
                job.error = Some("Job cancelled".into());
                job.finished_elapsed_ms = Some(job.started_at.elapsed().as_millis() as u64);
            }
            job.snapshot(0, 0, 64 * 1024)
        } else {
            JobStatusSnapshot {
                job_id: job_id.to_string(),
                status: "not_found".into(),
                stdout: String::new(),
                stderr: String::new(),
                stdout_offset: 0,
                stderr_offset: 0,
                stdout_total_bytes: 0,
                stderr_total_bytes: 0,
                exit_code: None,
                cwd: String::new(),
                shell: None,
                elapsed_ms: 0,
                error: Some(format!("Background job '{job_id}' not found.")),
            }
        }
    }

    pub fn cancel_all_running(&self) {
        let mut map = self.jobs.lock().expect("jobs lock");
        for job in map.values_mut() {
            if let Some(tx) = job.cancel_tx.take() {
                let _ = tx.send(());
                job.status = "cancelled".into();
                job.exit_code = Some(130);
                job.error = Some("Cancelled on session end or permission change".into());
                job.finished_elapsed_ms = Some(job.started_at.elapsed().as_millis() as u64);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_shells_and_truncates_utf8_safely() {
        let shells = detect_available_shells();
        assert!(!shells.is_empty());

        let mut text = "Hello 🦊🧭🌲 World!".repeat(100);
        truncate_utf8_bytes(&mut text, 128);
        assert!(text.len() <= 128);
        assert!(text.ends_with("\n...[truncated]"));

        let home = std::env::temp_dir();
        let resolved = try_resolve_cd("cd .", &home, &home).unwrap().unwrap();
        assert!(!resolved.is_empty());
        assert!(!resolved.starts_with(r"\\?\"));
    }

    #[test]
    fn cd_ignores_compound_commands_and_encodes_utf16_ps() {
        let home = std::env::temp_dir();
        assert!(try_resolve_cd("cd C:\\Windows; (Get-Location).Path", &home, &home).is_none());
        assert!(try_resolve_cd("cd . && dir", &home, &home).is_none());
        assert!(try_resolve_cd("Set-Location C:\\ | Out-Null", &home, &home).is_none());
        let resolved = try_resolve_cd("cd /d .", &home, &home).unwrap().unwrap();
        assert!(!resolved.starts_with(r"\\?\"));

        let encoded = encode_powershell_utf16_b64("$x = \"hi\";\nWrite-Output $x");
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .unwrap();
        assert_eq!(decoded.len() % 2, 0);
        let u16s: Vec<u16> = decoded
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let script = String::from_utf16(&u16s).unwrap();
        assert!(script.contains("$ProgressPreference='SilentlyContinue';"));
        assert!(script.contains("$x = \"hi\";\nWrite-Output $x"));

        // Non-ASCII UTF-8 directory names must never slice inside a char boundary
        let non_ascii_err = try_resolve_cd("cd 中文", &home, &home).unwrap().unwrap_err();
        assert!(non_ascii_err.contains("Directory not found"));
        let emoji_err = try_resolve_cd("cd /d 🦊", &home, &home).unwrap().unwrap_err();
        assert!(emoji_err.contains("Directory not found"));
    }

    #[tokio::test]
    async fn run_remote_command_preserves_partial_stdout_on_timeout() {
        let cmd = if cfg!(target_os = "windows") {
            "Write-Output 'PARTIAL_STEP_1'; Start-Sleep -Seconds 5; Write-Output 'NEVER_REACHED'".to_string()
        } else {
            "echo PARTIAL_STEP_1; sleep 5; echo NEVER_REACHED".to_string()
        };
        let out = run_remote_command(cmd, None, None, Some(1)).await;
        assert_eq!(out.exit_code, 124);
        assert_eq!(out.timed_out, Some(true));
        assert!(out.stdout.contains("PARTIAL_STEP_1"), "stdout was: {:?}", out.stdout);
        assert!(out.stderr.contains("timed out"));
    }

    #[tokio::test]
    async fn job_manager_runs_polls_and_cancels_jobs() {
        let mgr = JobManager::new();
        let fast_cmd = if cfg!(target_os = "windows") {
            "Write-Output 'JOB_LINE_1'; Write-Output 'JOB_LINE_2'".to_string()
        } else {
            "echo JOB_LINE_1; echo JOB_LINE_2".to_string()
        };
        let started = mgr.start_job(fast_cmd, None, None, Some(30), None);
        assert!(started.job_id.starts_with("job_"));
        let mut final_snap = started.clone();
        for _ in 0..40 {
            tokio::time::sleep(Duration::from_millis(50)).await;
            final_snap = mgr.poll_job(&started.job_id, 0, 0, 64 * 1024);
            if final_snap.status != "running" {
                break;
            }
        }
        assert_eq!(final_snap.status, "done");
        assert_eq!(final_snap.exit_code, Some(0));
        assert!(final_snap.stdout.contains("JOB_LINE_1"));
        assert!(final_snap.stdout.contains("JOB_LINE_2"));

        // Incremental offset read returns empty once caught up
        let tail = mgr.poll_job(&started.job_id, final_snap.stdout_offset, 0, 64 * 1024);
        assert!(tail.stdout.is_empty());
        assert_eq!(tail.stdout_total_bytes, final_snap.stdout_total_bytes);

        // Cancel a long-running job
        let slow_cmd = if cfg!(target_os = "windows") {
            "Start-Sleep -Seconds 30".to_string()
        } else {
            "sleep 30".to_string()
        };
        let slow = mgr.start_job(slow_cmd, None, None, Some(60), None);
        let cancelled = mgr.cancel_job(&slow.job_id);
        assert_eq!(cancelled.status, "cancelled");
        assert_eq!(cancelled.exit_code, Some(130));
    }

    #[tokio::test]
    async fn run_remote_command_does_not_hang_on_grandchild_pipes_and_caps_output() {
        if !cfg!(target_os = "windows") {
            return;
        }
        // Detached ping grandchild inherits handles and stays alive 2s, while parent cmd exits immediately.
        let out = run_remote_command(
            "start /b ping -n 3 127.0.0.1 >nul & echo done".into(),
            None,
            Some("cmd".into()),
            Some(10),
        )
        .await;
        assert!(out.stdout.to_ascii_lowercase().contains("done"));
    }
}
