//! Native Windows Registry read, search, write, and delete engine.
//!
//! When running inside the `LocalSystem` console session agent, `HKCU` requests automatically
//! resolve to the active console user's hive (`HKEY_USERS\<SID>`) unless `user_context == "system"`.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegValueEntry {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_default: Option<bool>,
    #[serde(rename = "type")]
    pub value_type: String,
    pub data: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base64: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truncated: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegKeySnapshot {
    pub path: String,
    pub subkeys: Vec<String>,
    pub values: Vec<RegValueEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegReadRequest {
    pub hive: String,
    pub path: String,
    pub value_name: Option<String>,
    pub view: Option<String>,
    pub user_context: Option<String>,
    pub recursive: Option<bool>,
    pub max_depth: Option<u32>,
    pub subkeys_offset: Option<usize>,
    pub subkeys_limit: Option<usize>,
    pub values_offset: Option<usize>,
    pub values_limit: Option<usize>,
    pub max_binary_bytes: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegReadResult {
    pub ok: bool,
    pub hive: String,
    pub subkey: String,
    pub resolved_path: String,
    pub view: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_console_user: Option<String>,
    pub subkey_count: usize,
    pub value_count: usize,
    pub subkeys: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subkeys_offset: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subkeys_has_more: Option<bool>,
    pub values: Vec<RegValueEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub values_offset: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub values_has_more: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub children: Option<Vec<RegKeySnapshot>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegSearchRequest {
    pub hive: String,
    pub path: String,
    pub query: String,
    pub search_keys: Option<bool>,
    pub search_value_names: Option<bool>,
    pub search_value_data: Option<bool>,
    pub view: Option<String>,
    pub user_context: Option<String>,
    pub max_depth: Option<u32>,
    pub max_results: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegSearchHit {
    pub path: String,
    pub kind: String, // "key" | "value_name" | "value_data"
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_preview: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegSearchResult {
    pub ok: bool,
    pub hive: String,
    pub subkey: String,
    pub resolved_path: String,
    pub query: String,
    pub scanned_keys: usize,
    pub truncated: bool,
    pub hits: Vec<RegSearchHit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegWriteRequest {
    pub hive: String,
    pub path: String,
    pub value_name: String,
    pub value_type: String,
    pub value_data: serde_json::Value,
    pub view: Option<String>,
    pub user_context: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegDeleteRequest {
    pub hive: String,
    pub path: String,
    pub value_name: Option<String>,
    pub view: Option<String>,
    pub user_context: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegMutationResult {
    pub ok: bool,
    pub hive: String,
    pub subkey: String,
    pub resolved_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "type")]
    pub value_type: Option<String>,
    pub action: String, // "write" | "delete_value" | "delete_key"
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_key: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub fn normalize_hive_alias(raw: &str) -> Result<&'static str, String> {
    let cleaned = raw.trim().trim_end_matches(':').to_ascii_uppercase();
    match cleaned.as_str() {
        "HKLM" | "HKEY_LOCAL_MACHINE" => Ok("HKLM"),
        "HKCU" | "HKEY_CURRENT_USER" => Ok("HKCU"),
        "HKCR" | "HKEY_CLASSES_ROOT" => Ok("HKCR"),
        "HKU" | "HKEY_USERS" => Ok("HKU"),
        "HKCC" | "HKEY_CURRENT_CONFIG" => Ok("HKCC"),
        _ => Err(format!(
            "Invalid registry hive '{raw}'. Expected HKLM, HKCU, HKCR, HKU, or HKCC."
        )),
    }
}

pub fn parse_registry_path(hive_opt: &str, raw_path: &str) -> Result<(&'static str, String), String> {
    if raw_path.contains('\0') || raw_path.contains('\r') || raw_path.contains('\n') {
        return Err("Invalid control characters in registry path.".into());
    }
    let trimmed = raw_path
        .trim()
        .strip_prefix("Registry::")
        .or_else(|| raw_path.trim().strip_prefix("registry::"))
        .unwrap_or_else(|| raw_path.trim());
    let norm = trimmed.replace('/', "\\");
    let norm = norm.trim_start_matches('\\');

    let (first, rest) = match norm.find('\\') {
        Some(idx) => (&norm[..idx], norm[idx + 1..].trim_matches('\\')),
        None => (norm, ""),
    };

    if let Ok(detected) = normalize_hive_alias(first) {
        return Ok((detected, rest.to_string()));
    }

    let hive = normalize_hive_alias(hive_opt)?;
    Ok((hive, norm.trim_matches('\\').to_string()))
}

pub fn read_registry(req: &RegReadRequest) -> RegReadResult {
    #[cfg(target_os = "windows")]
    {
        os::read_registry(req)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let (hive, subkey) =
            parse_registry_path(&req.hive, &req.path).unwrap_or(("HKLM", req.path.clone()));
        let resolved = if subkey.is_empty() {
            hive.to_string()
        } else {
            format!("{hive}\\{subkey}")
        };
        RegReadResult {
            ok: false,
            hive: hive.to_string(),
            subkey,
            resolved_path: resolved,
            view: req.view.clone().unwrap_or_else(|| "default".into()),
            active_console_user: None,
            subkey_count: 0,
            value_count: 0,
            subkeys: Vec::new(),
            subkeys_offset: None,
            subkeys_has_more: None,
            values: Vec::new(),
            values_offset: None,
            values_has_more: None,
            children: None,
            error: Some("Windows Registry operations are only supported on Windows Guests.".into()),
        }
    }
}

pub fn search_registry(req: &RegSearchRequest) -> RegSearchResult {
    #[cfg(target_os = "windows")]
    {
        os::search_registry(req)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let (hive, subkey) =
            parse_registry_path(&req.hive, &req.path).unwrap_or(("HKLM", req.path.clone()));
        let resolved = if subkey.is_empty() {
            hive.to_string()
        } else {
            format!("{hive}\\{subkey}")
        };
        RegSearchResult {
            ok: false,
            hive: hive.to_string(),
            subkey,
            resolved_path: resolved,
            query: req.query.clone(),
            scanned_keys: 0,
            truncated: false,
            hits: Vec::new(),
            error: Some("Windows Registry operations are only supported on Windows Guests.".into()),
        }
    }
}

pub fn write_registry(req: &RegWriteRequest) -> RegMutationResult {
    #[cfg(target_os = "windows")]
    {
        os::write_registry(req)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let (hive, subkey) =
            parse_registry_path(&req.hive, &req.path).unwrap_or(("HKLM", req.path.clone()));
        let resolved = if subkey.is_empty() {
            hive.to_string()
        } else {
            format!("{hive}\\{subkey}")
        };
        RegMutationResult {
            ok: false,
            hive: hive.to_string(),
            subkey,
            resolved_path: resolved,
            value_name: Some(req.value_name.clone()),
            value_type: Some(req.value_type.clone()),
            action: "write".into(),
            created_key: None,
            error: Some("Windows Registry operations are only supported on Windows Guests.".into()),
        }
    }
}

pub fn delete_registry(req: &RegDeleteRequest) -> RegMutationResult {
    #[cfg(target_os = "windows")]
    {
        os::delete_registry(req)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let (hive, subkey) =
            parse_registry_path(&req.hive, &req.path).unwrap_or(("HKLM", req.path.clone()));
        let resolved = if subkey.is_empty() {
            hive.to_string()
        } else {
            format!("{hive}\\{subkey}")
        };
        RegMutationResult {
            ok: false,
            hive: hive.to_string(),
            subkey,
            resolved_path: resolved,
            value_name: req.value_name.clone(),
            value_type: None,
            action: if req.value_name.is_some() {
                "delete_value".into()
            } else {
                "delete_key".into()
            },
            created_key: None,
            error: Some("Windows Registry operations are only supported on Windows Guests.".into()),
        }
    }
}

#[cfg(target_os = "windows")]
mod os {
    use super::*;
    use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
    use std::collections::VecDeque;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;
    use windows_sys::Win32::Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS,
    };
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW, RegEnumKeyExW,
        RegEnumValueW, RegOpenKeyExW, RegQueryInfoKeyW, RegQueryValueExW, RegSetValueExW, HKEY,
        HKEY_CLASSES_ROOT, HKEY_CURRENT_CONFIG, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, HKEY_USERS,
        KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY, KEY_WRITE, REG_BINARY, REG_DWORD,
        REG_EXPAND_SZ, REG_MULTI_SZ, REG_NONE, REG_OPTION_NON_VOLATILE, REG_QWORD, REG_SZ,
    };

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    struct OwnedKey {
        hkey: HKEY,
        owned: bool,
    }
    impl Drop for OwnedKey {
        fn drop(&mut self) {
            if self.owned && !self.hkey.is_null() {
                unsafe {
                    RegCloseKey(self.hkey);
                }
            }
        }
    }

    fn base_hkey(hive: &str) -> HKEY {
        match hive {
            "HKLM" => HKEY_LOCAL_MACHINE,
            "HKCU" => HKEY_CURRENT_USER,
            "HKCR" => HKEY_CLASSES_ROOT,
            "HKU" => HKEY_USERS,
            "HKCC" => HKEY_CURRENT_CONFIG,
            _ => HKEY_LOCAL_MACHINE,
        }
    }

    fn view_flag(view: &str) -> u32 {
        match view {
            "64" => KEY_WOW64_64KEY,
            "32" => KEY_WOW64_32KEY,
            _ => 0,
        }
    }

    fn resolve_target(
        hive: &'static str,
        subkey: &str,
        user_context: Option<&str>,
    ) -> (&'static str, String, String, Option<String>) {
        let ctx = user_context.unwrap_or("auto");
        if hive == "HKCU" && ctx != "system" && crate::win_uac::is_running_as_system() {
            if let Some(sid) = crate::win_uac::active_console_user_sid() {
                let actual_sub = if subkey.is_empty() {
                    sid.clone()
                } else {
                    format!("{sid}\\{subkey}")
                };
                let resolved = format!("HKU\\{actual_sub}");
                let user = crate::win_uac::active_console_username();
                return ("HKU", actual_sub, resolved, user);
            }
        }
        let resolved = if subkey.is_empty() {
            hive.to_string()
        } else {
            format!("{hive}\\{subkey}")
        };
        (hive, subkey.to_string(), resolved, None)
    }

    fn reg_type_name(t: u32) -> String {
        match t {
            REG_SZ => "REG_SZ".into(),
            REG_EXPAND_SZ => "REG_EXPAND_SZ".into(),
            REG_MULTI_SZ => "REG_MULTI_SZ".into(),
            REG_DWORD => "REG_DWORD".into(),
            REG_QWORD => "REG_QWORD".into(),
            REG_BINARY => "REG_BINARY".into(),
            REG_NONE => "REG_NONE".into(),
            other => format!("REG_TYPE_{other}"),
        }
    }

    fn decode_utf16_sz(bytes: &[u8]) -> String {
        let u16s: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let end = u16s.iter().position(|&c| c == 0).unwrap_or(u16s.len());
        String::from_utf16_lossy(&u16s[..end])
    }

    fn decode_utf16_multi_sz(bytes: &[u8]) -> Vec<String> {
        let u16s: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let mut out = Vec::new();
        let mut cur = Vec::new();
        for ch in u16s {
            if ch == 0 {
                if cur.is_empty() {
                    break;
                }
                out.push(String::from_utf16_lossy(&cur));
                cur.clear();
            } else {
                cur.push(ch);
            }
        }
        if !cur.is_empty() {
            out.push(String::from_utf16_lossy(&cur));
        }
        out
    }

    fn format_value(raw_name: &str, rtype: u32, data: &[u8], max_bin: usize) -> RegValueEntry {
        let is_default = raw_name.is_empty();
        let display_name = if is_default {
            "(Default)".to_string()
        } else {
            raw_name.to_string()
        };
        let type_name = reg_type_name(rtype);
        match rtype {
            REG_SZ | REG_EXPAND_SZ => RegValueEntry {
                name: display_name,
                is_default: Some(is_default),
                value_type: type_name,
                data: serde_json::Value::String(decode_utf16_sz(data)),
                hex: None,
                base64: None,
                size_bytes: Some(data.len()),
                truncated: None,
            },
            REG_MULTI_SZ => {
                let items: Vec<serde_json::Value> = decode_utf16_multi_sz(data)
                    .into_iter()
                    .map(serde_json::Value::String)
                    .collect();
                RegValueEntry {
                    name: display_name,
                    is_default: Some(is_default),
                    value_type: type_name,
                    data: serde_json::Value::Array(items),
                    hex: None,
                    base64: None,
                    size_bytes: Some(data.len()),
                    truncated: None,
                }
            }
            REG_DWORD if data.len() >= 4 => {
                let v = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
                RegValueEntry {
                    name: display_name,
                    is_default: Some(is_default),
                    value_type: type_name,
                    data: serde_json::Value::String(v.to_string()),
                    hex: Some(format!("0x{v:08x}")),
                    base64: None,
                    size_bytes: Some(data.len()),
                    truncated: None,
                }
            }
            REG_QWORD if data.len() >= 8 => {
                let v = u64::from_le_bytes([
                    data[0], data[1], data[2], data[3], data[4], data[5], data[6], data[7],
                ]);
                RegValueEntry {
                    name: display_name,
                    is_default: Some(is_default),
                    value_type: type_name,
                    data: serde_json::Value::String(v.to_string()),
                    hex: Some(format!("0x{v:016x}")),
                    base64: None,
                    size_bytes: Some(data.len()),
                    truncated: None,
                }
            }
            _ => {
                let take = data.len().min(max_bin);
                let slice = &data[..take];
                let hex: String = slice.iter().map(|b| format!("{b:02X}")).collect();
                let b64 = B64.encode(slice);
                let trunc = data.len() > max_bin;
                RegValueEntry {
                    name: display_name,
                    is_default: Some(is_default),
                    value_type: type_name,
                    data: serde_json::Value::String(hex.clone()),
                    hex: Some(hex),
                    base64: Some(b64),
                    size_bytes: Some(data.len()),
                    truncated: if trunc { Some(true) } else { None },
                }
            }
        }
    }

    fn open_key_for_read(hive: &str, subkey: &str, view: &str) -> Result<OwnedKey, u32> {
        let base = base_hkey(hive);
        if subkey.is_empty() {
            return Ok(OwnedKey {
                hkey: base,
                owned: false,
            });
        }
        let sub_w = to_wide(subkey);
        let mut hkey: HKEY = ptr::null_mut();
        let rc = unsafe { RegOpenKeyExW(base, sub_w.as_ptr(), 0, KEY_READ | view_flag(view), &mut hkey) };
        if rc == 0 {
            Ok(OwnedKey { hkey, owned: true })
        } else {
            Err(rc)
        }
    }

    fn enum_subkeys(hkey: HKEY, cap: usize) -> Vec<String> {
        let mut out = Vec::new();
        let mut name_buf = vec![0u16; 512];
        let mut idx = 0u32;
        while out.len() < cap {
            let mut name_len = name_buf.len() as u32;
            let rc = unsafe {
                RegEnumKeyExW(
                    hkey,
                    idx,
                    name_buf.as_mut_ptr(),
                    &mut name_len,
                    ptr::null(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                )
            };
            if rc == ERROR_NO_MORE_ITEMS {
                break;
            }
            if rc == 0 {
                out.push(String::from_utf16_lossy(&name_buf[..name_len as usize]));
            }
            idx += 1;
        }
        out.sort_by_key(|s| s.to_ascii_lowercase());
        out
    }

    fn enum_values(hkey: HKEY, max_bin: usize, cap: usize) -> Vec<RegValueEntry> {
        let mut out = Vec::new();
        let mut name_buf = vec![0u16; 16384];
        let mut data_buf = vec![0u8; 4096];
        let mut idx = 0u32;
        while out.len() < cap {
            let mut name_len = name_buf.len() as u32;
            let mut rtype = 0u32;
            let mut data_len = data_buf.len() as u32;
            let mut rc = unsafe {
                RegEnumValueW(
                    hkey,
                    idx,
                    name_buf.as_mut_ptr(),
                    &mut name_len,
                    ptr::null(),
                    &mut rtype,
                    data_buf.as_mut_ptr(),
                    &mut data_len,
                )
            };
            if rc == ERROR_MORE_DATA {
                let target_len = (data_len as usize).clamp(4096, 1024 * 1024);
                data_buf.resize(target_len, 0);
                name_len = name_buf.len() as u32;
                data_len = data_buf.len() as u32;
                rc = unsafe {
                    RegEnumValueW(
                        hkey,
                        idx,
                        name_buf.as_mut_ptr(),
                        &mut name_len,
                        ptr::null(),
                        &mut rtype,
                        data_buf.as_mut_ptr(),
                        &mut data_len,
                    )
                };
            }
            if rc == ERROR_NO_MORE_ITEMS {
                break;
            }
            if rc == 0 {
                let vname = String::from_utf16_lossy(&name_buf[..name_len as usize]);
                let slice_len = (data_len as usize).min(data_buf.len());
                out.push(format_value(&vname, rtype, &data_buf[..slice_len], max_bin));
            }
            idx += 1;
        }
        out.sort_by_key(|v| v.name.to_ascii_lowercase());
        out
    }

    fn query_single_value(hkey: HKEY, name: &str, max_bin: usize) -> Result<RegValueEntry, u32> {
        let actual_name = if name == "(Default)" { "" } else { name };
        let name_w = to_wide(actual_name);
        let mut rtype = 0u32;
        let mut size = 0u32;
        let rc_sz = unsafe {
            RegQueryValueExW(
                hkey,
                name_w.as_ptr(),
                ptr::null(),
                &mut rtype,
                ptr::null_mut(),
                &mut size,
            )
        };
        if rc_sz != 0 {
            return Err(rc_sz);
        }
        let mut buf = vec![0u8; (size as usize).min(4 * 1024 * 1024)];
        let mut len = buf.len() as u32;
        if !buf.is_empty() {
            let rc = unsafe {
                RegQueryValueExW(
                    hkey,
                    name_w.as_ptr(),
                    ptr::null(),
                    &mut rtype,
                    buf.as_mut_ptr(),
                    &mut len,
                )
            };
            if rc != 0 && rc != ERROR_MORE_DATA {
                return Err(rc);
            }
        }
        let slice_len = (len as usize).min(buf.len());
        Ok(format_value(actual_name, rtype, &buf[..slice_len], max_bin))
    }

    fn walk_children(
        hkey: HKEY,
        parent_path: &str,
        view: &str,
        cur_depth: u32,
        max_depth: u32,
        out: &mut Vec<RegKeySnapshot>,
    ) {
        if cur_depth > max_depth || out.len() >= 100 {
            return;
        }
        let sam = KEY_READ | view_flag(view);
        for sub_name in enum_subkeys(hkey, 40) {
            if out.len() >= 100 {
                break;
            }
            let sub_w = to_wide(&sub_name);
            let mut child_h: HKEY = ptr::null_mut();
            let rc = unsafe { RegOpenKeyExW(hkey, sub_w.as_ptr(), 0, sam, &mut child_h) };
            if rc != 0 || child_h.is_null() {
                continue;
            }
            let guard = OwnedKey {
                hkey: child_h,
                owned: true,
            };
            let child_path = format!("{parent_path}\\{sub_name}");
            let c_subs = enum_subkeys(guard.hkey, 40);
            let c_vals = enum_values(guard.hkey, 512, 40);
            out.push(RegKeySnapshot {
                path: child_path.clone(),
                subkeys: c_subs,
                values: c_vals,
            });
            if cur_depth < max_depth {
                walk_children(guard.hkey, &child_path, view, cur_depth + 1, max_depth, out);
            }
        }
    }

    pub fn read_registry(req: &RegReadRequest) -> RegReadResult {
        let view = req.view.as_deref().unwrap_or("default");
        let (hive, subkey) = match parse_registry_path(&req.hive, &req.path) {
            Ok(v) => v,
            Err(e) => {
                return RegReadResult {
                    ok: false,
                    hive: req.hive.clone(),
                    subkey: req.path.clone(),
                    resolved_path: req.path.clone(),
                    view: view.to_string(),
                    active_console_user: None,
                    subkey_count: 0,
                    value_count: 0,
                    subkeys: Vec::new(),
                    subkeys_offset: None,
                    subkeys_has_more: None,
                    values: Vec::new(),
                    values_offset: None,
                    values_has_more: None,
                    children: None,
                    error: Some(e),
                };
            }
        };
        let (actual_hive, actual_sub, resolved_path, active_user) =
            resolve_target(hive, &subkey, req.user_context.as_deref());
        let max_bin = req.max_binary_bytes.unwrap_or(4096).clamp(64, 65536);

        let key = match open_key_for_read(actual_hive, &actual_sub, view) {
            Ok(k) => k,
            Err(rc) => {
                return RegReadResult {
                    ok: false,
                    hive: hive.to_string(),
                    subkey,
                    resolved_path,
                    view: view.to_string(),
                    active_console_user: active_user,
                    subkey_count: 0,
                    value_count: 0,
                    subkeys: Vec::new(),
                    subkeys_offset: None,
                    subkeys_has_more: None,
                    values: Vec::new(),
                    values_offset: None,
                    values_has_more: None,
                    children: None,
                    error: Some(if rc == ERROR_FILE_NOT_FOUND {
                        "Registry key not found".into()
                    } else {
                        format!("RegOpenKeyExW failed (win32 {rc})")
                    }),
                };
            }
        };

        let mut total_subkeys: u32 = 0;
        let mut total_values: u32 = 0;
        unsafe {
            let _ = RegQueryInfoKeyW(
                key.hkey,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
                &mut total_subkeys,
                ptr::null_mut(),
                ptr::null_mut(),
                &mut total_values,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            );
        }

        if let Some(ref vname) = req.value_name {
            return match query_single_value(key.hkey, vname, max_bin) {
                Ok(entry) => RegReadResult {
                    ok: true,
                    hive: hive.to_string(),
                    subkey,
                    resolved_path,
                    view: view.to_string(),
                    active_console_user: active_user,
                    subkey_count: total_subkeys as usize,
                    value_count: total_values as usize,
                    subkeys: Vec::new(),
                    subkeys_offset: None,
                    subkeys_has_more: None,
                    values: vec![entry],
                    values_offset: Some(0),
                    values_has_more: Some(false),
                    children: None,
                    error: None,
                },
                Err(rc) => RegReadResult {
                    ok: false,
                    hive: hive.to_string(),
                    subkey,
                    resolved_path,
                    view: view.to_string(),
                    active_console_user: active_user,
                    subkey_count: total_subkeys as usize,
                    value_count: total_values as usize,
                    subkeys: Vec::new(),
                    subkeys_offset: None,
                    subkeys_has_more: None,
                    values: Vec::new(),
                    values_offset: None,
                    values_has_more: None,
                    children: None,
                    error: Some(if rc == ERROR_FILE_NOT_FOUND {
                        format!("Registry value '{vname}' not found")
                    } else {
                        format!("RegQueryValueExW failed (win32 {rc})")
                    }),
                },
            };
        }

        let sk_off = req.subkeys_offset.unwrap_or(0);
        let sk_lim = req.subkeys_limit.unwrap_or(200).clamp(1, 500);
        let v_off = req.values_offset.unwrap_or(0);
        let v_lim = req.values_limit.unwrap_or(200).clamp(1, 500);

        let all_sk = enum_subkeys(key.hkey, (sk_off + sk_lim + 1).min(5000));
        let sk_end = (sk_off + sk_lim).min(all_sk.len());
        let sk_page = if sk_off < all_sk.len() {
            all_sk[sk_off..sk_end].to_vec()
        } else {
            Vec::new()
        };
        let sk_more = sk_end < (total_subkeys as usize).max(all_sk.len());

        let all_vals = enum_values(key.hkey, max_bin, (v_off + v_lim + 1).min(5000));
        let v_end = (v_off + v_lim).min(all_vals.len());
        let v_page = if v_off < all_vals.len() {
            all_vals[v_off..v_end].to_vec()
        } else {
            Vec::new()
        };
        let v_more = v_end < (total_values as usize).max(all_vals.len());

        let children = if req.recursive.unwrap_or(false) {
            let max_depth = req.max_depth.unwrap_or(1).clamp(0, 3);
            if max_depth > 0 {
                let mut list = Vec::new();
                walk_children(key.hkey, &resolved_path, view, 1, max_depth, &mut list);
                Some(list)
            } else {
                Some(Vec::new())
            }
        } else {
            None
        };

        RegReadResult {
            ok: true,
            hive: hive.to_string(),
            subkey,
            resolved_path,
            view: view.to_string(),
            active_console_user: active_user,
            subkey_count: total_subkeys as usize,
            value_count: total_values as usize,
            subkeys: sk_page,
            subkeys_offset: Some(sk_off),
            subkeys_has_more: Some(sk_more),
            values: v_page,
            values_offset: Some(v_off),
            values_has_more: Some(v_more),
            children,
            error: None,
        }
    }

    pub fn search_registry(req: &RegSearchRequest) -> RegSearchResult {
        let view = req.view.as_deref().unwrap_or("default");
        let (hive, subkey) = match parse_registry_path(&req.hive, &req.path) {
            Ok(v) => v,
            Err(e) => {
                return RegSearchResult {
                    ok: false,
                    hive: req.hive.clone(),
                    subkey: req.path.clone(),
                    resolved_path: req.path.clone(),
                    query: req.query.clone(),
                    scanned_keys: 0,
                    truncated: false,
                    hits: Vec::new(),
                    error: Some(e),
                };
            }
        };
        let (actual_hive, actual_sub, resolved_path, _active_user) =
            resolve_target(hive, &subkey, req.user_context.as_deref());
        let root = match open_key_for_read(actual_hive, &actual_sub, view) {
            Ok(k) => k,
            Err(rc) => {
                return RegSearchResult {
                    ok: false,
                    hive: hive.to_string(),
                    subkey,
                    resolved_path,
                    query: req.query.clone(),
                    scanned_keys: 0,
                    truncated: false,
                    hits: Vec::new(),
                    error: Some(format!("RegOpenKeyExW failed (win32 {rc})")),
                };
            }
        };

        let search_keys = req.search_keys.unwrap_or(true);
        let search_names = req.search_value_names.unwrap_or(true);
        let search_data = req.search_value_data.unwrap_or(true);
        let max_depth = req.max_depth.unwrap_or(6).clamp(0, 12);
        let max_results = req.max_results.unwrap_or(50).clamp(1, 200);
        let needle = req.query.to_ascii_lowercase();

        let mut hits = Vec::new();
        let mut scanned = 0usize;
        let mut truncated = false;
        let mut queue: VecDeque<(OwnedKey, String, u32)> = VecDeque::new();
        queue.push_back((root, resolved_path.clone(), 0));

        while let Some((cur, cur_path, depth)) = queue.pop_front() {
            if hits.len() >= max_results || scanned >= 4000 {
                truncated = true;
                break;
            }
            scanned += 1;

            if search_names || search_data {
                for val in enum_values(cur.hkey, 512, 200) {
                    if hits.len() >= max_results {
                        truncated = true;
                        break;
                    }
                    if search_names && val.name.to_ascii_lowercase().contains(&needle) {
                        hits.push(RegSearchHit {
                            path: cur_path.clone(),
                            kind: "value_name".into(),
                            name: Some(val.name),
                            value_type: Some(val.value_type),
                            data_preview: None,
                        });
                        continue;
                    }
                    if search_data {
                        let text = match &val.data {
                            serde_json::Value::String(s) => s.clone(),
                            serde_json::Value::Array(arr) => arr
                                .iter()
                                .filter_map(|v| v.as_str())
                                .collect::<Vec<_>>()
                                .join(" "),
                            other => other.to_string(),
                        };
                        if text.to_ascii_lowercase().contains(&needle) {
                            let prev = if text.len() > 200 {
                                format!("{}...", &text[..200])
                            } else {
                                text
                            };
                            hits.push(RegSearchHit {
                                path: cur_path.clone(),
                                kind: "value_data".into(),
                                name: Some(val.name),
                                value_type: Some(val.value_type),
                                data_preview: Some(prev),
                            });
                        }
                    }
                }
            }

            if depth < max_depth {
                for sn in enum_subkeys(cur.hkey, 500) {
                    if hits.len() >= max_results {
                        truncated = true;
                        break;
                    }
                    let cp = format!("{cur_path}\\{sn}");
                    if search_keys && sn.to_ascii_lowercase().contains(&needle) {
                        hits.push(RegSearchHit {
                            path: cp.clone(),
                            kind: "key".into(),
                            name: Some(sn.clone()),
                            value_type: None,
                            data_preview: None,
                        });
                    }
                    let sub_w = to_wide(&sn);
                    let mut ch: HKEY = ptr::null_mut();
                    if unsafe { RegOpenKeyExW(cur.hkey, sub_w.as_ptr(), 0, KEY_READ | view_flag(view), &mut ch) }
                        == 0
                        && !ch.is_null()
                    {
                        queue.push_back((
                            OwnedKey {
                                hkey: ch,
                                owned: true,
                            },
                            cp,
                            depth + 1,
                        ));
                    }
                }
            }
        }

        RegSearchResult {
            ok: true,
            hive: hive.to_string(),
            subkey,
            resolved_path,
            query: req.query.clone(),
            scanned_keys: scanned,
            truncated,
            hits,
            error: None,
        }
    }

    fn decode_hex_or_b64(raw: &str) -> Result<Vec<u8>, String> {
        let trimmed = raw.trim();
        let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
        if !compact.is_empty()
            && compact.len() % 2 == 0
            && compact.bytes().all(|b| b.is_ascii_hexdigit())
        {
            let mut out = Vec::with_capacity(compact.len() / 2);
            for i in (0..compact.len()).step_by(2) {
                let b = u8::from_str_radix(&compact[i..i + 2], 16)
                    .map_err(|e| format!("Invalid hex byte: {e}"))?;
                out.push(b);
            }
            return Ok(out);
        }
        B64.decode(trimmed)
            .map_err(|e| format!("REG_BINARY data must be valid hex or base64: {e}"))
    }

    pub fn write_registry(req: &RegWriteRequest) -> RegMutationResult {
        let view = req.view.as_deref().unwrap_or("default");
        let (hive, subkey) = match parse_registry_path(&req.hive, &req.path) {
            Ok(v) => v,
            Err(e) => {
                return RegMutationResult {
                    ok: false,
                    hive: req.hive.clone(),
                    subkey: req.path.clone(),
                    resolved_path: req.path.clone(),
                    value_name: Some(req.value_name.clone()),
                    value_type: Some(req.value_type.clone()),
                    action: "write".into(),
                    created_key: None,
                    error: Some(e),
                };
            }
        };
        let (actual_hive, actual_sub, resolved_path, _active_user) =
            resolve_target(hive, &subkey, req.user_context.as_deref());
        let base = base_hkey(actual_hive);
        let vflag = view_flag(view);
        let mut hkey: HKEY = ptr::null_mut();
        let mut disp: u32 = 0;
        let sub_w = to_wide(&actual_sub);
        let key_guard = if actual_sub.is_empty() {
            OwnedKey {
                hkey: base,
                owned: false,
            }
        } else {
            let rc = unsafe {
                RegCreateKeyExW(
                    base,
                    sub_w.as_ptr(),
                    0,
                    ptr::null(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_WRITE | vflag,
                    ptr::null(),
                    &mut hkey,
                    &mut disp,
                )
            };
            if rc != 0 || hkey.is_null() {
                return RegMutationResult {
                    ok: false,
                    hive: hive.to_string(),
                    subkey,
                    resolved_path,
                    value_name: Some(req.value_name.clone()),
                    value_type: Some(req.value_type.clone()),
                    action: "write".into(),
                    created_key: None,
                    error: Some(format!("RegCreateKeyExW failed (win32 {rc})")),
                };
            }
            OwnedKey { hkey, owned: true }
        };

        let val_name = if req.value_name == "(Default)" {
            ""
        } else {
            req.value_name.as_str()
        };
        let val_name_w = to_wide(val_name);
        let vtype_upper = req.value_type.trim().to_ascii_uppercase();

        let (rtype, raw_bytes): (u32, Vec<u8>) = match vtype_upper.as_str() {
            "REG_SZ" => {
                let s = req
                    .value_data
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| req.value_data.to_string());
                (REG_SZ, to_wide(&s).into_iter().flat_map(|u| u.to_le_bytes()).collect())
            }
            "REG_EXPAND_SZ" => {
                let s = req
                    .value_data
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| req.value_data.to_string());
                (
                    REG_EXPAND_SZ,
                    to_wide(&s).into_iter().flat_map(|u| u.to_le_bytes()).collect(),
                )
            }
            "REG_MULTI_SZ" => {
                let lines: Vec<String> = if let Some(arr) = req.value_data.as_array() {
                    arr.iter()
                        .map(|v| {
                            v.as_str()
                                .map(str::to_string)
                                .unwrap_or_else(|| v.to_string())
                        })
                        .collect()
                } else if let Some(s) = req.value_data.as_str() {
                    s.split('\n').map(|l| l.trim_end_matches('\r').to_string()).collect()
                } else {
                    vec![req.value_data.to_string()]
                };
                let mut u16s = Vec::new();
                for line in lines {
                    u16s.extend(line.encode_utf16());
                    u16s.push(0);
                }
                u16s.push(0);
                (
                    REG_MULTI_SZ,
                    u16s.into_iter().flat_map(|u| u.to_le_bytes()).collect(),
                )
            }
            "REG_DWORD" => {
                let n: Result<u32, _> = if let Some(v) = req.value_data.as_u64() {
                    u32::try_from(v).map_err(|_| "DWORD overflow".to_string())
                } else if let Some(s) = req.value_data.as_str() {
                    let t = s.trim();
                    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                        u32::from_str_radix(hex, 16).map_err(|e| e.to_string())
                    } else {
                        t.parse::<u32>().map_err(|e| e.to_string())
                    }
                } else {
                    Err("Invalid DWORD value".into())
                };
                match n {
                    Ok(v) => (REG_DWORD, v.to_le_bytes().to_vec()),
                    Err(e) => {
                        return RegMutationResult {
                            ok: false,
                            hive: hive.to_string(),
                            subkey,
                            resolved_path,
                            value_name: Some(req.value_name.clone()),
                            value_type: Some(vtype_upper),
                            action: "write".into(),
                            created_key: None,
                            error: Some(e),
                        };
                    }
                }
            }
            "REG_QWORD" => {
                let n: Result<u64, _> = if let Some(v) = req.value_data.as_u64() {
                    Ok(v)
                } else if let Some(s) = req.value_data.as_str() {
                    let t = s.trim();
                    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                        u64::from_str_radix(hex, 16).map_err(|e| e.to_string())
                    } else {
                        t.parse::<u64>().map_err(|e| e.to_string())
                    }
                } else {
                    Err("Invalid QWORD value".into())
                };
                match n {
                    Ok(v) => (REG_QWORD, v.to_le_bytes().to_vec()),
                    Err(e) => {
                        return RegMutationResult {
                            ok: false,
                            hive: hive.to_string(),
                            subkey,
                            resolved_path,
                            value_name: Some(req.value_name.clone()),
                            value_type: Some(vtype_upper),
                            action: "write".into(),
                            created_key: None,
                            error: Some(e),
                        };
                    }
                }
            }
            "REG_BINARY" => {
                let raw = req.value_data.as_str().unwrap_or("");
                match decode_hex_or_b64(raw) {
                    Ok(bytes) => (REG_BINARY, bytes),
                    Err(e) => {
                        return RegMutationResult {
                            ok: false,
                            hive: hive.to_string(),
                            subkey,
                            resolved_path,
                            value_name: Some(req.value_name.clone()),
                            value_type: Some(vtype_upper),
                            action: "write".into(),
                            created_key: None,
                            error: Some(e),
                        };
                    }
                }
            }
            "REG_NONE" => (REG_NONE, Vec::new()),
            other => {
                return RegMutationResult {
                    ok: false,
                    hive: hive.to_string(),
                    subkey,
                    resolved_path,
                    value_name: Some(req.value_name.clone()),
                    value_type: Some(other.to_string()),
                    action: "write".into(),
                    created_key: None,
                    error: Some(format!("Unsupported registry value type '{other}'")),
                };
            }
        };

        let rc = unsafe {
            RegSetValueExW(
                key_guard.hkey,
                val_name_w.as_ptr(),
                0,
                rtype,
                raw_bytes.as_ptr(),
                raw_bytes.len() as u32,
            )
        };
        if rc != 0 {
            RegMutationResult {
                ok: false,
                hive: hive.to_string(),
                subkey,
                resolved_path,
                value_name: Some(if val_name.is_empty() {
                    "(Default)".into()
                } else {
                    val_name.to_string()
                }),
                value_type: Some(vtype_upper),
                action: "write".into(),
                created_key: Some(disp == 1),
                error: Some(format!("RegSetValueExW failed (win32 {rc})")),
            }
        } else {
            RegMutationResult {
                ok: true,
                hive: hive.to_string(),
                subkey,
                resolved_path,
                value_name: Some(if val_name.is_empty() {
                    "(Default)".into()
                } else {
                    val_name.to_string()
                }),
                value_type: Some(vtype_upper),
                action: "write".into(),
                created_key: Some(disp == 1),
                error: None,
            }
        }
    }

    pub fn delete_registry(req: &RegDeleteRequest) -> RegMutationResult {
        let view = req.view.as_deref().unwrap_or("default");
        let (hive, subkey) = match parse_registry_path(&req.hive, &req.path) {
            Ok(v) => v,
            Err(e) => {
                return RegMutationResult {
                    ok: false,
                    hive: req.hive.clone(),
                    subkey: req.path.clone(),
                    resolved_path: req.path.clone(),
                    value_name: req.value_name.clone(),
                    value_type: None,
                    action: if req.value_name.is_some() {
                        "delete_value".into()
                    } else {
                        "delete_key".into()
                    },
                    created_key: None,
                    error: Some(e),
                };
            }
        };
        let (actual_hive, actual_sub, resolved_path, _active_user) =
            resolve_target(hive, &subkey, req.user_context.as_deref());
        let base = base_hkey(actual_hive);
        let vflag = view_flag(view);

        if let Some(ref raw_vn) = req.value_name {
            let vn = if raw_vn == "(Default)" { "" } else { raw_vn.as_str() };
            let sub_w = to_wide(&actual_sub);
            let mut hkey: HKEY = ptr::null_mut();
            let key_guard = if actual_sub.is_empty() {
                OwnedKey {
                    hkey: base,
                    owned: false,
                }
            } else {
                let rc = unsafe {
                    RegOpenKeyExW(base, sub_w.as_ptr(), 0, KEY_WRITE | vflag, &mut hkey)
                };
                if rc != 0 || hkey.is_null() {
                    return RegMutationResult {
                        ok: false,
                        hive: hive.to_string(),
                        subkey,
                        resolved_path,
                        value_name: Some(raw_vn.clone()),
                        value_type: None,
                        action: "delete_value".into(),
                        created_key: None,
                        error: Some(format!("RegOpenKeyExW failed (win32 {rc})")),
                    };
                }
                OwnedKey { hkey, owned: true }
            };
            let vn_w = to_wide(vn);
            let rc = unsafe { RegDeleteValueW(key_guard.hkey, vn_w.as_ptr()) };
            return RegMutationResult {
                ok: rc == 0,
                hive: hive.to_string(),
                subkey,
                resolved_path,
                value_name: Some(if vn.is_empty() {
                    "(Default)".into()
                } else {
                    vn.to_string()
                }),
                value_type: None,
                action: "delete_value".into(),
                created_key: None,
                error: if rc == 0 {
                    None
                } else {
                    Some(format!("RegDeleteValueW failed (win32 {rc})"))
                },
            };
        }

        if actual_sub.is_empty() {
            return RegMutationResult {
                ok: false,
                hive: hive.to_string(),
                subkey,
                resolved_path,
                value_name: None,
                value_type: None,
                action: "delete_key".into(),
                created_key: None,
                error: Some("Refusing to delete registry hive root.".into()),
            };
        }
        let rc = if vflag != 0 {
            if let Some((parent, leaf)) = actual_sub.rsplit_once('\\') {
                let parent_w = to_wide(parent);
                let leaf_w = to_wide(leaf);
                let mut parent_hkey: HKEY = ptr::null_mut();
                let open_rc = unsafe {
                    RegOpenKeyExW(base, parent_w.as_ptr(), 0, KEY_WRITE | vflag, &mut parent_hkey)
                };
                if open_rc != 0 || parent_hkey.is_null() {
                    open_rc
                } else {
                    let parent_guard = OwnedKey {
                        hkey: parent_hkey,
                        owned: true,
                    };
                    unsafe { RegDeleteTreeW(parent_guard.hkey, leaf_w.as_ptr()) }
                }
            } else {
                let sub_w = to_wide(&actual_sub);
                unsafe { RegDeleteTreeW(base, sub_w.as_ptr()) }
            }
        } else {
            let sub_w = to_wide(&actual_sub);
            unsafe { RegDeleteTreeW(base, sub_w.as_ptr()) }
        };
        RegMutationResult {
            ok: rc == 0,
            hive: hive.to_string(),
            subkey,
            resolved_path,
            value_name: None,
            value_type: None,
            action: "delete_key".into(),
            created_key: None,
            error: if rc == 0 {
                None
            } else {
                Some(format!("RegDeleteTreeW failed (win32 {rc})"))
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_registry_hives_and_paths() {
        assert_eq!(
            parse_registry_path("", r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows").unwrap(),
            ("HKLM", r"SOFTWARE\Microsoft\Windows".to_string())
        );
        assert_eq!(
            parse_registry_path("HKCU", r"Registry::HKEY_CURRENT_USER/Software/Test/").unwrap(),
            ("HKCU", r"Software\Test".to_string())
        );
        assert_eq!(
            parse_registry_path("hklm:", r"SYSTEM\CurrentControlSet").unwrap(),
            ("HKLM", r"SYSTEM\CurrentControlSet".to_string())
        );
        assert!(parse_registry_path("", r"SOFTWARE\MissingHive").is_err());
        assert!(parse_registry_path("INVALID", r"SOFTWARE\Foo").is_err());
        assert!(parse_registry_path("HKLM", "SOFTWARE\\Bad\nPath").is_err());
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn non_windows_returns_structured_error() {
        let res = read_registry(&RegReadRequest {
            hive: "HKLM".into(),
            path: "SOFTWARE".into(),
            value_name: None,
            view: None,
            user_context: None,
            recursive: None,
            max_depth: None,
            subkeys_offset: None,
            subkeys_limit: None,
            values_offset: None,
            values_limit: None,
            max_binary_bytes: None,
        });
        assert!(!res.ok);
        assert!(res.error.unwrap().contains("Windows"));
    }
}
