use crate::e2ee::is_valid_session_psk;
use crate::protocol::{is_valid_session_code, normalize_session_code};
use serde::{Deserialize, Serialize};
use std::fs;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinTarget {
    pub code: String,
    pub psk: Option<String>,
    pub copied_at_ms: Option<u64>,
    pub is_protocol_link: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ParsedLaunch {
    pub join: Option<JoinTarget>,
    pub auth_token: Option<String>,
    pub auth_state: Option<String>,
    pub server_override: Option<String>,
    pub data_dir_override: Option<String>,
    pub auto_accept_handoff: bool,
    pub standby: bool,
    pub takeover: bool,
    pub takeover_quit: bool,
    pub run_service: bool,
    pub run_session_agent: bool,
    pub install_service: bool,
    pub uninstall_service: bool,
    pub sync_service_config: bool,
    pub upgrade_to_service: bool,
    pub seed_pipe: Option<String>,
    pub handoff_pipe: Option<String>,
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ElevationHandoff {
    code: Option<String>,
    psk: Option<String>,
    server_url: Option<String>,
    data_dir: Option<String>,
    auto_accept: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct TicketFile {
    code: Option<String>,
    server: Option<String>,
    psk: Option<String>,
}

#[cfg(not(target_os = "windows"))]
#[derive(Debug, Serialize, Deserialize)]
struct IpcBeacon {
    port: u16,
    token: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct IpcForwardPayload {
    #[serde(default)]
    token: String,
    args: Vec<String>,
}

pub fn is_allowed_server_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.starts_with("https://") {
        return true;
    }
    let Ok(parsed) = url::Url::parse(trimmed) else {
        return false;
    };
    if parsed.scheme() != "http" {
        return false;
    }
    matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "::1"))
}

pub fn extract_join_target_from_str(raw: &str) -> Option<JoinTarget> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    if let Some(pos) = trimmed.to_ascii_lowercase().find("deskbridge://join") {
        let sub = &trimmed[pos..];
        let url_end = sub
            .find(|c: char| c.is_whitespace() || c == '"' || c == '\'')
            .unwrap_or(sub.len());
        let url_str = &sub[..url_end];
        if let Ok(parsed) = url::Url::parse(url_str) {
            let path_code = normalize_session_code(parsed.path().trim_start_matches('/'));
            let query_code = parsed
                .query_pairs()
                .find(|(k, _)| k == "code")
                .map(|(_, v)| normalize_session_code(&v))
                .unwrap_or_default();
            let code = if is_valid_session_code(&path_code) {
                path_code
            } else {
                query_code
            };
            if is_valid_session_code(&code) {
                let psk = extract_psk_from_parsed_url(&parsed);
                let copied_at_ms = extract_timestamp_ms(&parsed);
                return Some(JoinTarget {
                    code,
                    psk,
                    copied_at_ms,
                    is_protocol_link: true,
                });
            }
        }
    }

    // Standard web invite link: https://support.kabronkline.com/join/901-272#k=...
    let lower_full = trimmed.to_ascii_lowercase();
    if let Some(scheme_pos) = lower_full
        .find("https://")
        .or_else(|| lower_full.find("http://"))
    {
        let sub = &trimmed[scheme_pos..];
        let url_end = sub
            .find(|c: char| c.is_whitespace() || c == '"' || c == '\'')
            .unwrap_or(sub.len());
        let url_str = &sub[..url_end];
        if let Ok(parsed) = url::Url::parse(url_str) {
            if let Some(after_join) = parsed
                .path()
                .strip_prefix("/join/")
                .or_else(|| parsed.path().strip_prefix("/join"))
            {
                let path_code = normalize_session_code(after_join.trim_start_matches('/'));
                let query_code = parsed
                    .query_pairs()
                    .find(|(k, _)| k == "code")
                    .map(|(_, v)| normalize_session_code(&v))
                    .unwrap_or_default();
                let code = if is_valid_session_code(&path_code) {
                    path_code
                } else {
                    query_code
                };
                if is_valid_session_code(&code) {
                    let psk = extract_psk_from_parsed_url(&parsed);
                    let copied_at_ms = extract_timestamp_ms(&parsed);
                    return Some(JoinTarget {
                        code,
                        psk,
                        copied_at_ms,
                        is_protocol_link: false,
                    });
                }
            }
        }
    }

    if let Some(rest) = trimmed
        .strip_prefix("--code=")
        .or_else(|| trimmed.strip_prefix("--CODE="))
    {
        let code = normalize_session_code(rest);
        if is_valid_session_code(&code) {
            return Some(JoinTarget {
                code,
                psk: None,
                copied_at_ms: None,
                is_protocol_link: false,
            });
        }
    }

    // Legacy filename fallback e.g. DeskBridge-842915.exe
    let lower = trimmed.to_ascii_lowercase();
    if let Some(idx) = lower.rfind("deskbridge") {
        let tail = &trimmed[idx + "deskbridge".len()..];
        if let Some(after_sep) = tail.strip_prefix('-').or_else(|| tail.strip_prefix('_')) {
            let digits: String = after_sep.chars().take(6).collect();
            if is_valid_session_code(&digits) {
                return Some(JoinTarget {
                    code: digits,
                    psk: None,
                    copied_at_ms: None,
                    is_protocol_link: false,
                });
            }
        }
    }

    None
}

fn extract_timestamp_ms(parsed: &url::Url) -> Option<u64> {
    parsed
        .query_pairs()
        .find(|(k, _)| k == "t")
        .and_then(|(_, v)| v.trim().parse::<u64>().ok())
}

pub fn is_fresh_clipboard_invite(target: &JoinTarget, now_ms: u64) -> bool {
    let Some(ts) = target.copied_at_ms else {
        return false;
    };
    ts <= now_ms.saturating_add(60_000) && now_ms.saturating_sub(ts) <= 15 * 60 * 1000
}

fn extract_psk_from_parsed_url(parsed: &url::Url) -> Option<String> {
    let query_psk = parsed
        .query_pairs()
        .find(|(k, _)| k == "k")
        .map(|(_, v)| v.trim().to_string())
        .filter(|s| is_valid_session_psk(Some(s.as_str())));
    if query_psk.is_some() {
        return query_psk;
    }
    if let Some(frag) = parsed.fragment() {
        for part in frag.split('&') {
            if let Some(val) = part.strip_prefix("k=") {
                let clean = val.trim();
                if is_valid_session_psk(Some(clean)) {
                    return Some(clean.to_string());
                }
            }
        }
    }
    None
}

#[allow(dead_code)]
pub fn extract_psk_from_input(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(target) = extract_join_target_from_str(trimmed) {
        if target.psk.is_some() {
            return target.psk;
        }
    }
    let clean = trimmed
        .strip_prefix("#k=")
        .or_else(|| trimmed.strip_prefix("?k="))
        .or_else(|| trimmed.strip_prefix("k="))
        .unwrap_or(trimmed)
        .trim();
    if is_valid_session_psk(Some(clean)) {
        Some(clean.to_string())
    } else {
        None
    }
}

pub fn extract_auth_from_url(raw: &str) -> Option<(String, Option<String>)> {
    if !raw.to_ascii_lowercase().starts_with("deskbridge://auth") {
        return None;
    }
    let parsed = url::Url::parse(raw.trim()).ok()?;
    let token = parsed
        .query_pairs()
        .find(|(k, _)| k == "token")
        .map(|(_, v)| v.into_owned())
        .filter(|s| !s.is_empty())?;
    let state = parsed
        .query_pairs()
        .find(|(k, _)| k == "state")
        .map(|(_, v)| v.into_owned())
        .filter(|s| !s.is_empty());
    Some((token, state))
}

fn try_read_deskbridge_file(path_str: &str) -> Option<(JoinTarget, Option<String>)> {
    if !path_str.to_ascii_lowercase().ends_with(".deskbridge") {
        return None;
    }
    let raw = fs::read_to_string(path_str).ok()?;
    let ticket: TicketFile = serde_json::from_str(&raw).ok()?;
    let code = ticket.code.as_deref().map(normalize_session_code)?;
    if !is_valid_session_code(&code) {
        return None;
    }
    let psk = ticket
        .psk
        .filter(|s| is_valid_session_psk(Some(s.as_str())));
    let server = ticket
        .server
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| is_allowed_server_url(s));
    Some((
        JoinTarget {
            code,
            psk,
            copied_at_ms: None,
            is_protocol_link: false,
        },
        server,
    ))
}

fn try_read_handoff_pipe(spec: &str) -> Option<ElevationHandoff> {
    #[cfg(target_os = "windows")]
    {
        return win_ipc::read_handoff_pipe(spec);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = spec;
        None
    }
}

fn apply_handoff_payload(out: &mut ParsedLaunch, h: ElevationHandoff) {
    if let Some(dd) = h.data_dir.filter(|s| !s.trim().is_empty()) {
        out.data_dir_override = Some(dd);
    }
    if let Some(srv) = h
        .server_url
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| is_allowed_server_url(s))
    {
        out.server_override = Some(srv);
    }
    if let Some(c) = h
        .code
        .as_deref()
        .map(normalize_session_code)
        .filter(|c| is_valid_session_code(c))
    {
        let psk = h.psk.filter(|p| is_valid_session_psk(Some(p.as_str())));
        out.join = Some(JoinTarget {
            code: c,
            psk,
            copied_at_ms: None,
            is_protocol_link: false,
        });
        out.auto_accept_handoff = h.auto_accept.unwrap_or(false) && out.join.as_ref().and_then(|j| j.psk.as_ref()).is_some();
    }
}

pub fn parse_launch_args(args: &[String], allow_privileged_handoff: bool) -> ParsedLaunch {
    let mut out = ParsedLaunch::default();
    let mut pending_psk: Option<String> = None;
    let mut i = 0usize;
    while i < args.len() {
        let item = &args[i];
        if item == "--standby" {
            out.standby = true;
            i += 1;
            continue;
        }
        if item == "--takeover" {
            if allow_privileged_handoff {
                out.takeover = true;
            }
            i += 1;
            continue;
        }
        if item == "--takeover-quit" {
            out.takeover_quit = true;
            i += 1;
            continue;
        }
        if item == "--service" {
            out.run_service = true;
            i += 1;
            continue;
        }
        if item == "--session-agent" {
            out.run_session_agent = true;
            i += 1;
            continue;
        }
        if item == "--install-service" {
            out.install_service = true;
            i += 1;
            continue;
        }
        if item == "--uninstall-service" {
            out.uninstall_service = true;
            i += 1;
            continue;
        }
        if item == "--sync-service-config" {
            out.sync_service_config = true;
            i += 1;
            continue;
        }
        if item == "--upgrade-to-service" {
            out.upgrade_to_service = true;
            i += 1;
            continue;
        }
        if let Some(val) = item.strip_prefix("--seed-pipe=") {
            if allow_privileged_handoff {
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    out.seed_pipe = Some(trimmed.to_string());
                }
            }
            i += 1;
            continue;
        }
        if item == "--seed-pipe" {
            if let Some(val) = args.get(i + 1) {
                if allow_privileged_handoff {
                    let trimmed = val.trim();
                    if !trimmed.is_empty() {
                        out.seed_pipe = Some(trimmed.to_string());
                    }
                }
                i += 2;
                continue;
            }
        }
        if let Some(val) = item.strip_prefix("--data-dir=") {
            if allow_privileged_handoff {
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    out.data_dir_override = Some(trimmed.to_string());
                }
            }
            i += 1;
            continue;
        }
        if item == "--data-dir" {
            if let Some(val) = args.get(i + 1) {
                if allow_privileged_handoff {
                    let trimmed = val.trim();
                    if !trimmed.is_empty() {
                        out.data_dir_override = Some(trimmed.to_string());
                    }
                }
                i += 2;
                continue;
            }
        }
        if let Some(val) = item.strip_prefix("--handoff-pipe=") {
            if allow_privileged_handoff {
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    out.handoff_pipe = Some(trimmed.to_string());
                }
                if !out.upgrade_to_service {
                    if let Some(h) = try_read_handoff_pipe(trimmed) {
                        apply_handoff_payload(&mut out, h);
                    }
                }
            }
            i += 1;
            continue;
        }
        if item == "--handoff-pipe" {
            if let Some(val) = args.get(i + 1) {
                if allow_privileged_handoff {
                    let trimmed = val.trim();
                    if !trimmed.is_empty() {
                        out.handoff_pipe = Some(trimmed.to_string());
                    }
                    if !out.upgrade_to_service {
                        if let Some(h) = try_read_handoff_pipe(trimmed) {
                            apply_handoff_payload(&mut out, h);
                        }
                    }
                }
                i += 2;
                continue;
            }
        }
        if let Some(val) = item.strip_prefix("--server=") {
            let trimmed = val.trim().trim_end_matches('/').to_string();
            if is_allowed_server_url(&trimmed) {
                out.server_override = Some(trimmed);
            }
            i += 1;
            continue;
        }
        if item == "--server" {
            if let Some(val) = args.get(i + 1) {
                let trimmed = val.trim().trim_end_matches('/').to_string();
                if is_allowed_server_url(&trimmed) {
                    out.server_override = Some(trimmed);
                }
                i += 2;
                continue;
            }
        }
        if let Some(val) = item.strip_prefix("--join=") {
            let code = normalize_session_code(val);
            if is_valid_session_code(&code) {
                out.join = Some(JoinTarget {
                    code,
                    psk: pending_psk.clone(),
                    copied_at_ms: None,
                    is_protocol_link: false,
                });
            }
            i += 1;
            continue;
        }
        if item == "--join" {
            if let Some(val) = args.get(i + 1) {
                let code = normalize_session_code(val);
                if is_valid_session_code(&code) {
                    out.join = Some(JoinTarget {
                        code,
                        psk: pending_psk.clone(),
                        copied_at_ms: None,
                        is_protocol_link: false,
                    });
                }
                i += 2;
                continue;
            }
        }
        if let Some(val) = item.strip_prefix("--psk=") {
            let clean = val.trim();
            if is_valid_session_psk(Some(clean)) {
                pending_psk = Some(clean.to_string());
                if let Some(j) = out.join.as_mut() {
                    if j.psk.is_none() {
                        j.psk = Some(clean.to_string());
                    }
                }
            }
            i += 1;
            continue;
        }
        if item == "--psk" {
            if let Some(val) = args.get(i + 1) {
                let clean = val.trim();
                if is_valid_session_psk(Some(clean)) {
                    pending_psk = Some(clean.to_string());
                    if let Some(j) = out.join.as_mut() {
                        if j.psk.is_none() {
                            j.psk = Some(clean.to_string());
                        }
                    }
                }
                i += 2;
                continue;
            }
        }
        if let Some((tok, state)) = extract_auth_from_url(item) {
            out.auth_token = Some(tok);
            out.auth_state = state;
            i += 1;
            continue;
        }
        if let Some((mut join, server)) = try_read_deskbridge_file(item) {
            if join.psk.is_none() {
                join.psk = pending_psk.clone();
            }
            out.join = Some(join);
            if server.is_some() {
                out.server_override = server;
            }
            i += 1;
            continue;
        }
        if let Some(mut join) = extract_join_target_from_str(item) {
            if join.psk.is_none() {
                join.psk = pending_psk.clone();
            }
            out.join = Some(join);
        }
        i += 1;
    }
    out
}

pub fn parse_clipboard_join_text(
    raw: &str,
    last_seen: &mut Option<String>,
) -> Option<JoinTarget> {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    let looks_like_invite = lower.contains("deskbridge://join")
        || ((lower.contains("https://") || lower.contains("http://")) && lower.contains("/join/"));
    if !looks_like_invite {
        return None;
    }
    if last_seen.as_deref() == Some(trimmed) {
        return None;
    }
    let target = extract_join_target_from_str(trimmed)?;
    *last_seen = Some(trimmed.to_string());
    Some(target)
}

pub fn check_clipboard_join(last_seen: &mut Option<String>) -> Option<JoinTarget> {
    let mut text = None;
    // Retry briefly: Windows Explorer / SmartScreen can hold OpenClipboard momentarily on app launch.
    for attempt in 0..5 {
        if let Ok(mut cb) = arboard::Clipboard::new() {
            if let Ok(val) = cb.get_text() {
                text = Some(val);
                break;
            }
        }
        if attempt < 4 {
            std::thread::sleep(Duration::from_millis(25));
        }
    }
    let text = text?;
    parse_clipboard_join_text(&text, last_seen)
}

#[cfg(target_os = "windows")]
mod win_ipc {
    use super::{ElevationHandoff, IpcForwardPayload};
    use rand::RngCore;
    use sha2::{Digest, Sha512};
    use std::ffi::OsStr;
    use std::mem::size_of;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, LocalFree, ERROR_PIPE_CONNECTED, HANDLE, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
    };
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenElevation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
        TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FlushFileBuffers, ReadFile, WriteFile, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
        OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId,
        WaitNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    const PIPE_ACCESS_DUPLEX: u32 = 0x0000_0003;
    const SDDL_REVISION_1: u32 = 1;
    const MAX_IPC_BYTES: usize = 64 * 1024;

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    struct OwnedSd(PSECURITY_DESCRIPTOR);
    impl Drop for OwnedSd {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    LocalFree(self.0);
                }
            }
        }
    }

    fn current_user_sid_string() -> Option<String> {
        unsafe {
            let mut token: HANDLE = ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return None;
            }
            let mut needed: u32 = 0;
            GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut needed);
            if needed == 0 {
                CloseHandle(token);
                return None;
            }
            let mut buf = vec![0u8; needed as usize];
            let ok = GetTokenInformation(
                token,
                TokenUser,
                buf.as_mut_ptr().cast(),
                needed,
                &mut needed,
            );
            CloseHandle(token);
            if ok == 0 {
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
            let sid_str = String::from_utf16_lossy(std::slice::from_raw_parts(sid_w, len));
            LocalFree(sid_w.cast());
            Some(sid_str)
        }
    }

    fn owner_only_sa() -> Option<(OwnedSd, SECURITY_ATTRIBUTES)> {
        let sid = current_user_sid_string()?;
        // Owner + Builtin Administrators (BA) Protected DACL so normal UAC and Over-the-Shoulder (OTS) Admin UAC both succeed while blocking other standard users
        let sddl = format!("D:P(A;;GA;;;{sid})(A;;GA;;;BA)");
        let sddl_w = to_wide(&sddl);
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

    fn is_pipe_client_elevated(hpipe: HANDLE) -> bool {
        unsafe {
            let mut pid: u32 = 0;
            if GetNamedPipeClientProcessId(hpipe, &mut pid) == 0 || pid == 0 {
                return false;
            }
            let hproc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if hproc.is_null() {
                return false;
            }
            let mut htok: HANDLE = ptr::null_mut();
            let got_tok = OpenProcessToken(hproc, TOKEN_QUERY, &mut htok) != 0;
            CloseHandle(hproc);
            if !got_tok || htok.is_null() {
                return false;
            }
            let mut elev = TOKEN_ELEVATION { TokenIsElevated: 0 };
            let mut ret: u32 = 0;
            let ok = GetTokenInformation(
                htok,
                TokenElevation,
                (&mut elev as *mut TOKEN_ELEVATION).cast(),
                size_of::<TOKEN_ELEVATION>() as u32,
                &mut ret,
            );
            CloseHandle(htok);
            ok != 0 && elev.TokenIsElevated != 0
        }
    }

    pub fn ipc_pipe_name() -> String {
        // Derive canonically from app_data_dir() so non-elevated instances and `--takeover`
        // elevated children (which receive `DESKBRIDGE_DATA_DIR`) always meet on the exact same pipe.
        let clean = crate::config::app_data_dir()
            .to_string_lossy()
            .trim()
            .trim_end_matches(['\\', '/'])
            .to_ascii_lowercase();
        let mut hasher = Sha512::new();
        hasher.update(b"dir:");
        hasher.update(clean.as_bytes());
        let hex: String = hasher.finalize()[..12].iter().map(|b| format!("{b:02x}")).collect();
        format!(r"\\.\pipe\DeskBridge-IPC-{hex}")
    }

    fn create_pipe_instance(name: &str, max_instances: u32) -> HANDLE {
        let name_w = to_wide(name);
        let sa_opt = owner_only_sa();
        let sa_ptr = sa_opt
            .as_ref()
            .map(|(_, sa)| sa as *const SECURITY_ATTRIBUTES)
            .unwrap_or(ptr::null());
        unsafe {
            CreateNamedPipeW(
                name_w.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                max_instances,
                MAX_IPC_BYTES as u32,
                MAX_IPC_BYTES as u32,
                0,
                sa_ptr,
            )
        }
    }

    fn open_pipe_client(name: &str, wait_ms: u32) -> Option<HANDLE> {
        let name_w = to_wide(name);
        let deadline = Instant::now() + Duration::from_millis(wait_ms as u64);
        loop {
            let h = unsafe {
                CreateFileW(
                    name_w.as_ptr(),
                    FILE_GENERIC_READ | FILE_GENERIC_WRITE,
                    0,
                    ptr::null(),
                    OPEN_EXISTING,
                    0,
                    ptr::null_mut(),
                )
            };
            if h != INVALID_HANDLE_VALUE && !h.is_null() {
                return Some(h);
            }
            if Instant::now() >= deadline {
                return None;
            }
            unsafe {
                WaitNamedPipeW(name_w.as_ptr(), 150);
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    }

    fn read_line_bounded(h: HANDLE, cap: usize) -> Option<String> {
        let mut out = Vec::with_capacity(512);
        let mut chunk = [0u8; 1024];
        while out.len() < cap {
            let to_read = chunk.len().min(cap - out.len()) as u32;
            let mut n: u32 = 0;
            let ok = unsafe { ReadFile(h, chunk.as_mut_ptr(), to_read, &mut n, ptr::null_mut()) };
            if ok == 0 || n == 0 {
                break;
            }
            let slice = &chunk[..n as usize];
            if let Some(pos) = slice.iter().position(|&b| b == b'\n') {
                out.extend_from_slice(&slice[..pos]);
                break;
            }
            out.extend_from_slice(slice);
        }
        String::from_utf8(out).ok()
    }

    fn write_all_pipe(h: HANDLE, data: &[u8]) -> bool {
        let mut off = 0usize;
        while off < data.len() {
            let mut written: u32 = 0;
            let ok = unsafe {
                WriteFile(
                    h,
                    data[off..].as_ptr(),
                    (data.len() - off) as u32,
                    &mut written,
                    ptr::null_mut(),
                )
            };
            if ok == 0 || written == 0 {
                return false;
            }
            off += written as usize;
        }
        unsafe {
            FlushFileBuffers(h);
        }
        true
    }

    pub fn try_forward(args: &[String]) -> bool {
        let name = ipc_pipe_name();
        let Some(h) = open_pipe_client(&name, 450) else {
            return false;
        };
        let payload = IpcForwardPayload {
            token: String::new(),
            args: args.to_vec(),
        };
        let Ok(mut json) = serde_json::to_string(&payload) else {
            unsafe { CloseHandle(h); }
            return false;
        };
        json.push('\n');
        let ok = write_all_pipe(h, json.as_bytes());
        let ack = if ok {
            read_line_bounded(h, 64)
        } else {
            None
        };
        unsafe {
            CloseHandle(h);
        }
        ack.as_deref().map(|s| s.trim() == "OK").unwrap_or(false)
    }

    pub fn wait_ipc_gone(timeout_ms: u64) {
        let name_w = to_wide(&ipc_pipe_name());
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            let exists = unsafe { WaitNamedPipeW(name_w.as_ptr(), 1) } != 0;
            if !exists {
                let err = unsafe { GetLastError() };
                // ERROR_FILE_NOT_FOUND = 2 -> listener gone cleanly
                if err == 2 {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(60));
        }
    }

    pub fn start_listener<F>(on_forward: F)
    where
        F: Fn(Vec<String>) + Send + 'static,
    {
        let pipe_name = ipc_pipe_name();
        let first = create_pipe_instance(&pipe_name, 16);
        if first == INVALID_HANDLE_VALUE || first.is_null() {
            return;
        }
        let first_raw = first as usize;
        std::thread::Builder::new()
            .name("deskbridge-ipc".into())
            .spawn(move || {
                let mut cur = first_raw as HANDLE;
                loop {
                    let connected = unsafe {
                        ConnectNamedPipe(cur, ptr::null_mut()) != 0
                            || GetLastError() == ERROR_PIPE_CONNECTED
                    };
                    if !connected {
                        unsafe { CloseHandle(cur); }
                        break;
                    }
                    let client_elevated = is_pipe_client_elevated(cur);
                    if let Some(line) = read_line_bounded(cur, MAX_IPC_BYTES) {
                        if let Ok(msg) = serde_json::from_str::<IpcForwardPayload>(line.trim()) {
                            let wants_takeover_quit =
                                msg.args.iter().any(|a| a == "--takeover-quit");
                            let authorized = !wants_takeover_quit
                                || !crate::input::is_process_elevated()
                                || client_elevated;
                            if authorized {
                                let _ = write_all_pipe(cur, b"OK\n");
                                if wants_takeover_quit {
                                    unsafe {
                                        DisconnectNamedPipe(cur);
                                        CloseHandle(cur);
                                    }
                                    on_forward(msg.args);
                                    break;
                                }
                                let next = create_pipe_instance(&pipe_name, 16);
                                on_forward(msg.args);
                                unsafe {
                                    DisconnectNamedPipe(cur);
                                    CloseHandle(cur);
                                }
                                if next == INVALID_HANDLE_VALUE || next.is_null() {
                                    break;
                                }
                                cur = next;
                                continue;
                            }
                        }
                    }
                    unsafe {
                        DisconnectNamedPipe(cur);
                    }
                }
            })
            .ok();
    }

    #[allow(dead_code)]
pub fn start_one_shot_handoff_pipe(payload_json: String) -> Result<String, String> {
        let mut id_bytes = [0u8; 16];
        let mut tok_bytes = [0u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut id_bytes);
        rand::rngs::OsRng.fill_bytes(&mut tok_bytes);
        let pipe_id: String = id_bytes.iter().map(|b| format!("{b:02x}")).collect();
        let token: String = tok_bytes.iter().map(|b| format!("{b:02x}")).collect();
        let pipe_name = format!(r"\\.\pipe\DeskBridge-Handoff-{pipe_id}");

        let hpipe = create_pipe_instance(&pipe_name, 2);
        if hpipe == INVALID_HANDLE_VALUE || hpipe.is_null() {
            return Err("Failed creating one-shot elevation handoff pipe".into());
        }

        let pipe_name_srv = pipe_name.clone();
        let expected_tok = token.clone();
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let done_timer = std::sync::Arc::clone(&done);
        let pipe_name_timer = pipe_name.clone();

        // Ensure UAC cancellation does not leak the blocking pipe thread forever (60s TTL)
        std::thread::Builder::new()
            .name("deskbridge-handoff-ttl".into())
            .spawn(move || {
                for _ in 0..120 {
                    if done_timer.load(std::sync::atomic::Ordering::Relaxed) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(500));
                }
                if !done_timer.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    if let Some(wake) = open_pipe_client(&pipe_name_timer, 150) {
                        unsafe { CloseHandle(wake); }
                    }
                }
            })
            .ok();

        let hpipe_raw = hpipe as usize;
        std::thread::Builder::new()
            .name("deskbridge-handoff".into())
            .spawn(move || {
                let cur = hpipe_raw as HANDLE;
                for _attempt in 0..4 {
                    let connected = unsafe {
                        ConnectNamedPipe(cur, ptr::null_mut()) != 0
                            || GetLastError() == ERROR_PIPE_CONNECTED
                    };
                    if !connected || done.load(std::sync::atomic::Ordering::Relaxed) {
                        break;
                    }
                    let got_tok = read_line_bounded(cur, 256);
                    if got_tok.as_deref().map(|s| s.trim() == expected_tok).unwrap_or(false) {
                        let mut out = payload_json.clone();
                        out.push('\n');
                        let _ = write_all_pipe(cur, out.as_bytes());
                        done.store(true, std::sync::atomic::Ordering::Relaxed);
                        unsafe {
                            DisconnectNamedPipe(cur);
                            CloseHandle(cur);
                        }
                        return;
                    }
                    unsafe {
                        DisconnectNamedPipe(cur);
                    }
                    let _ = &pipe_name_srv;
                }
                done.store(true, std::sync::atomic::Ordering::Relaxed);
                unsafe {
                    CloseHandle(cur);
                }
            })
            .ok();

        Ok(format!("{pipe_name}:{token}"))
    }

    pub fn read_handoff_pipe_raw(spec: &str) -> Option<String> {
        let (pipe_name, token) = spec.rsplit_once(':')?;
        if !pipe_name.starts_with(r"\\.\pipe\DeskBridge-Handoff-") || token.is_empty() {
            return None;
        }
        let h = open_pipe_client(pipe_name, 3000)?;
        let req = format!("{token}\n");
        let ok = write_all_pipe(h, req.as_bytes());
        let line = if ok {
            read_line_bounded(h, MAX_IPC_BYTES)
        } else {
            None
        };
        unsafe {
            CloseHandle(h);
        }
        line
    }

    pub fn read_handoff_pipe(spec: &str) -> Option<ElevationHandoff> {
        let raw = read_handoff_pipe_raw(spec)?;
        serde_json::from_str::<ElevationHandoff>(raw.trim()).ok()
    }
}

#[allow(dead_code)]
pub fn read_handoff_pipe_raw(spec: &str) -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        win_ipc::read_handoff_pipe_raw(spec)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = spec;
        None
    }
}

#[allow(dead_code)]
pub fn start_one_shot_handoff_pipe(payload_json: String) -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        win_ipc::start_one_shot_handoff_pipe(payload_json)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = payload_json;
        Err("Elevation handoff pipe is only supported on Windows".into())
    }
}

pub fn try_forward_to_existing_instance(args: &[String]) -> bool {
    #[cfg(target_os = "windows")]
    {
        return win_ipc::try_forward(args);
    }
    #[cfg(not(target_os = "windows"))]
    {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpStream;
        let path = crate::config::app_data_dir().join("ipc.json");
        let Ok(raw) = fs::read_to_string(&path) else {
            return false;
        };
        let Ok(beacon) = serde_json::from_str::<IpcBeacon>(&raw) else {
            let _ = fs::remove_file(&path);
            return false;
        };
        let Ok(mut stream) =
            TcpStream::connect_timeout(&([127, 0, 0, 1], beacon.port).into(), Duration::from_millis(350))
        else {
            let _ = fs::remove_file(&path);
            return false;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_millis(600)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(600)));
        let payload = IpcForwardPayload {
            token: beacon.token,
            args: args.to_vec(),
        };
        let Ok(json) = serde_json::to_string(&payload) else {
            return false;
        };
        if stream.write_all(json.as_bytes()).is_err()
            || stream.write_all(b"\n").is_err()
            || stream.flush().is_err()
        {
            return false;
        }
        let mut ack = String::new();
        let mut reader = BufReader::new(stream);
        if reader.read_line(&mut ack).is_ok() && ack.trim() == "OK" {
            true
        } else {
            let _ = fs::remove_file(&path);
            false
        }
    }
}

pub fn wait_for_ipc_shutdown(timeout_ms: u64) {
    #[cfg(target_os = "windows")]
    {
        win_ipc::wait_ipc_gone(timeout_ms);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let beacon_path = crate::config::app_data_dir().join("ipc.json");
        let deadline = std::time::Instant::now() + Duration::from_millis(timeout_ms);
        while std::time::Instant::now() < deadline && beacon_path.exists() {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

pub fn cleanup_ipc_beacon() {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = fs::remove_file(crate::config::app_data_dir().join("ipc.json"));
    }
}

pub fn start_single_instance_listener<F>(on_forward: F)
where
    F: Fn(Vec<String>) + Send + 'static,
{
    #[cfg(target_os = "windows")]
    {
        win_ipc::start_listener(on_forward);
    }
    #[cfg(not(target_os = "windows"))]
    {
        use rand::RngCore;
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;
        let Ok(listener) = TcpListener::bind(("127.0.0.1", 0)) else {
            return;
        };
        let Ok(addr) = listener.local_addr() else {
            return;
        };
        let mut tok_bytes = [0u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut tok_bytes);
        let token: String = tok_bytes.iter().map(|b| format!("{b:02x}")).collect();

        let beacon_path = crate::config::app_data_dir().join("ipc.json");
        if let Some(parent) = beacon_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string(&IpcBeacon {
            port: addr.port(),
            token: token.clone(),
        }) {
            let _ = fs::write(&beacon_path, json);
        }

        std::thread::Builder::new()
            .name("deskbridge-ipc".into())
            .spawn(move || {
                for mut stream in listener.incoming().flatten() {
                    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
                    let mut line = String::new();
                    let ok = {
                        let limited = (&mut stream).take(64 * 1024);
                        let mut reader = BufReader::new(limited);
                        reader.read_line(&mut line).is_ok()
                    };
                    if ok {
                        if let Ok(msg) = serde_json::from_str::<IpcForwardPayload>(line.trim()) {
                            if msg.token == token {
                                let _ = stream.write_all(b"OK\n");
                                let _ = stream.flush();
                                on_forward(msg.args);
                            }
                        }
                    }
                }
            })
            .ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_protocol_and_args() {
        let t = extract_join_target_from_str(
            "deskbridge://join/842915?k=BE6gZkiH5ifZv_ttLe97VZwEbFNHPCOzU3awNFCe16Y",
        )
        .unwrap();
        assert_eq!(t.code, "842915");
        assert_eq!(
            t.psk.as_deref(),
            Some("BE6gZkiH5ifZv_ttLe97VZwEbFNHPCOzU3awNFCe16Y")
        );

        let t2 = extract_join_target_from_str("deskbridge://join?code=842-915").unwrap();
        assert_eq!(t2.code, "842915");
        assert!(t2.psk.is_none());

        assert_eq!(
            extract_auth_from_url("deskbridge://auth?token=abc123"),
            Some(("abc123".into(), None))
        );
        assert_eq!(
            extract_auth_from_url("deskbridge://auth?token=abc123&state=deadbeef01234567"),
            Some(("abc123".into(), Some("deadbeef01234567".into())))
        );

        let web = extract_join_target_from_str(
            "https://support.kabronkline.com/join/901-272#k=BE6gZkiH5ifZv_ttLe97VZwEbFNHPCOzU3awNFCe16Y",
        )
        .unwrap();
        assert_eq!(web.code, "901272");
        assert_eq!(
            web.psk.as_deref(),
            Some("BE6gZkiH5ifZv_ttLe97VZwEbFNHPCOzU3awNFCe16Y")
        );
        assert_eq!(
            extract_psk_from_input("https://support.kabronkline.com/join/901-272#k=BE6gZkiH5ifZv_ttLe97VZwEbFNHPCOzU3awNFCe16Y").as_deref(),
            Some("BE6gZkiH5ifZv_ttLe97VZwEbFNHPCOzU3awNFCe16Y")
        );

        let now = 1_797_184_000_000u64;
        let fresh_no_psk = extract_join_target_from_str(&format!(
            "deskbridge://join/117242?t={now}"
        ))
        .unwrap();
        assert_eq!(fresh_no_psk.code, "117242");
        assert!(fresh_no_psk.psk.is_none());
        assert_eq!(fresh_no_psk.copied_at_ms, Some(now));
        assert!(is_fresh_clipboard_invite(&fresh_no_psk, now + 5_000));
        assert!(!is_fresh_clipboard_invite(&fresh_no_psk, now + 16 * 60 * 1000));

        let fresh_with_psk = extract_join_target_from_str(&format!(
            "deskbridge://join/117242?k=BE6gZkiH5ifZv_ttLe97VZwEbFNHPCOzU3awNFCe16Y&t={now}"
        ))
        .unwrap();
        assert_eq!(
            fresh_with_psk.psk.as_deref(),
            Some("BE6gZkiH5ifZv_ttLe97VZwEbFNHPCOzU3awNFCe16Y")
        );
        assert!(is_fresh_clipboard_invite(&fresh_with_psk, now + 1_000));

        let mut seen = None;
        let web_no_psk = parse_clipboard_join_text(
            "https://support.kabronkline.com/join/117-242",
            &mut seen,
        )
        .unwrap();
        assert_eq!(web_no_psk.code, "117242");
        assert!(web_no_psk.psk.is_none());
        assert!(!is_fresh_clipboard_invite(&web_no_psk, now));
        assert!(parse_clipboard_join_text(
            "https://support.kabronkline.com/join/117-242",
            &mut seen,
        )
        .is_none());

        // Forwarded args must strip --data-dir / --takeover and disallow plain non-loopback http servers
        let fwd = parse_launch_args(
            &[
                "--takeover".into(),
                "--data-dir=C:\\evil".into(),
                "--server=http://evil.example.com".into(),
                "--join=123456".into(),
            ],
            false,
        );
        assert!(!fwd.takeover);
        assert!(fwd.data_dir_override.is_none());
        assert!(fwd.server_override.is_none());
        assert_eq!(fwd.join.unwrap().code, "123456");

        let loop_srv = parse_launch_args(&["--server=http://127.0.0.1:8787".into()], false);
        assert_eq!(loop_srv.server_override.as_deref(), Some("http://127.0.0.1:8787"));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_named_pipe_handoff_round_trip_and_token_rejection() {
        let psk = "BE6gZkiH5ifZv_ttLe97VZwEbFNHPCOzU3awNFCe16Y";
        let payload = serde_json::json!({
            "code": "842915",
            "psk": psk,
            "serverUrl": "https://support.kabronkline.com",
            "autoAccept": true
        })
        .to_string();
        let spec = start_one_shot_handoff_pipe(payload).expect("create handoff pipe");
        let (pipe_path, _tok) = spec.rsplit_once(':').unwrap();

        // Wrong token must be rejected
        assert!(try_read_handoff_pipe(&format!("{pipe_path}:wrongtoken")).is_none());

        // ForwardArgs mode (allow_privileged_handoff = false) must ignore --handoff-pipe without consuming it
        let ignored = parse_launch_args(&[format!("--handoff-pipe={spec}")], false);
        assert!(ignored.join.is_none());

        // Privileged startup mode reads the pipe once & parses fields accurately
        let consumed = parse_launch_args(&[format!("--handoff-pipe={spec}")], true);
        assert!(consumed.auto_accept_handoff);
        let j = consumed.join.expect("expected handoff join");
        assert_eq!(j.code, "842915");
        assert_eq!(j.psk.as_deref(), Some(psk));
        assert_eq!(consumed.server_override.as_deref(), Some("https://support.kabronkline.com"));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_ipc_pipe_name_matches_across_takeover_data_dir_env() {
        let prev = std::env::var_os("DESKBRIDGE_DATA_DIR");
        std::env::remove_var("DESKBRIDGE_DATA_DIR");
        let base_dir = crate::config::app_data_dir();
        let unset_pipe = win_ipc::ipc_pipe_name();

        let with_trailing = format!("{}\\", base_dir.to_string_lossy());
        std::env::set_var("DESKBRIDGE_DATA_DIR", &with_trailing);
        let env_pipe = win_ipc::ipc_pipe_name();

        match prev {
            Some(v) => std::env::set_var("DESKBRIDGE_DATA_DIR", v),
            None => std::env::remove_var("DESKBRIDGE_DATA_DIR"),
        }
        assert_eq!(unset_pipe, env_pipe);
    }
}
