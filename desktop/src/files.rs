use crate::config::{FileShareMount, FileSharingPrefs};
use crate::protocol::WireMessage;
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, Mutex,
};
use std::time::{SystemTime, UNIX_EPOCH};
use sysinfo::Disks;
use tokio::sync::mpsc;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub is_directory: bool,
    pub size: u64,
    pub modified_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortcutEntry {
    pub label: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirListResult {
    pub path: String,
    pub parent_path: Option<String>,
    pub shortcuts: Vec<ShortcutEntry>,
    pub entries: Vec<FileEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MkdirResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileManageResult {
    pub ok: bool,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadStartResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadFinishResult {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

struct IncomingUpload {
    file_path: PathBuf,
    file: File,
    expected_size: u64,
    expected_chunks: u64,
    next_index: u64,
    bytes_written: u64,
    write_error: Option<String>,
}

static UPLOAD_UNIQUE_SEQ: AtomicU64 = AtomicU64::new(0);

fn is_windows_device_namespace(raw: &str) -> bool {
    let t = raw.trim();
    t.starts_with(r"\\.\")
        || t.starts_with(r"\\?\")
        || t.starts_with("//./")
        || t.starts_with("//?/")
}

pub fn is_unc_path(raw: &str) -> bool {
    let t = raw.trim();
    (t.starts_with(r"\\") || t.starts_with("//")) && !is_windows_device_namespace(t)
}

fn is_cross_platform_abs(raw: &str) -> bool {
    let t = raw.trim();
    if Path::new(t).is_absolute() || is_unc_path(t) {
        return true;
    }
    let bytes = t.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
}

pub fn validate_mount_path_input(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Mount path cannot be empty.".into());
    }
    if is_windows_device_namespace(trimmed) {
        return Err("Windows device namespaces (\\\\.\\ or \\\\?\\) are not permitted.".into());
    }
    if is_unc_path(trimmed) {
        let stripped = trimmed.trim_start_matches(['\\', '/']);
        let mut parts = stripped
            .split(['\\', '/'])
            .filter(|seg| !seg.trim().is_empty());
        let host = parts.next();
        let share = parts.next();
        if host.is_none() || share.is_none() {
            return Err("UNC network share paths must use the form \\\\server\\share".into());
        }
        let mut rebuilt = String::from(r"\\");
        rebuilt.push_str(host.unwrap().trim());
        rebuilt.push('\\');
        rebuilt.push_str(share.unwrap().trim());
        for rest in parts {
            if rest == "." || rest == ".." {
                return Err("Dot-segment traversal (. or ..) is not permitted in mount paths.".into());
            }
            rebuilt.push('\\');
            rebuilt.push_str(rest);
        }
        return Ok(rebuilt);
    }
    if !is_cross_platform_abs(trimmed) {
        return Err("Mount path must be an absolute path (for example C:\\Shared or \\\\NAS\\Share).".into());
    }
    Ok(normalize_windows_path(Path::new(trimmed)))
}

fn validate_local_path(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Empty path".into());
    }
    if trimmed.starts_with(r"\\") || trimmed.starts_with("//") {
        return Err("Network UNC and Windows device paths are not permitted".into());
    }
    let p = PathBuf::from(trimmed);
    if !p.is_absolute() {
        return Err("Relative paths are not permitted".into());
    }
    Ok(p)
}

fn split_normalized_components(raw: &str) -> (bool, Vec<String>) {
    let clean = raw
        .trim()
        .strip_prefix(r"\\?\UNC\")
        .map(|s| format!(r"\\{s}"))
        .unwrap_or_else(|| {
            raw.trim()
                .strip_prefix(r"\\?\")
                .map(str::to_string)
                .unwrap_or_else(|| raw.trim().to_string())
        });
    let unc = is_unc_path(&clean);
    let mut comps: Vec<String> = Vec::new();
    for seg in clean.split(['\\', '/']) {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            let min_len = if unc { 2 } else { 0 };
            if comps.len() > min_len {
                comps.pop();
            }
            continue;
        }
        if cfg!(target_os = "windows") || unc {
            comps.push(seg.to_ascii_lowercase());
        } else {
            comps.push(seg.to_string());
        }
    }
    (unc, comps)
}

fn canonicalize_existing_or_ancestor(path: &Path) -> PathBuf {
    if let Ok(canon) = fs::canonicalize(path) {
        return canon;
    }
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    let mut cur = Some(path);
    while let Some(p) = cur {
        if let Ok(canon) = fs::canonicalize(p) {
            let mut rebuilt = canon;
            for seg in tail.iter().rev() {
                rebuilt.push(seg);
            }
            return rebuilt;
        }
        if let Some(name) = p.file_name() {
            tail.push(name.to_os_string());
        }
        cur = p.parent();
    }
    path.to_path_buf()
}

fn component_prefix_matches(mount_raw: &str, target_raw: &str) -> Option<usize> {
    let (m_unc, m_comps) = split_normalized_components(mount_raw);
    let (t_unc, t_comps) = split_normalized_components(target_raw);
    if m_unc != t_unc || m_comps.is_empty() || t_comps.len() < m_comps.len() {
        return None;
    }
    if m_comps
        .iter()
        .zip(t_comps.iter())
        .all(|(a, b)| a == b)
    {
        Some(m_comps.len())
    } else {
        None
    }
}

fn find_matching_mount<'a>(
    target: &str,
    policy: &'a FileSharingPrefs,
) -> Option<&'a FileShareMount> {
    let mut best: Option<(usize, &'a FileShareMount)> = None;
    for m in &policy.mounts {
        if !m.enabled || is_windows_device_namespace(&m.path) {
            continue;
        }
        let Ok(norm_mount) = validate_mount_path_input(&m.path) else {
            continue;
        };
        let mount_resolved = if is_unc_path(&norm_mount) {
            norm_mount
        } else {
            normalize_windows_path(&canonicalize_existing_or_ancestor(Path::new(&norm_mount)))
        };
        if let Some(depth) = component_prefix_matches(&mount_resolved, target)
            .or_else(|| component_prefix_matches(&m.path, target))
        {
            if best.map(|(bd, _)| depth > bd).unwrap_or(true) {
                best = Some((depth, m));
            }
        }
    }
    best.map(|(_, m)| m)
}

pub fn resolve_and_authorize_path(
    raw: &str,
    policy: &FileSharingPrefs,
    require_write: bool,
) -> Result<(PathBuf, Option<FileShareMount>), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Empty path".into());
    }
    if is_windows_device_namespace(trimmed) {
        return Err("Windows device paths are not permitted".into());
    }

    let unc = is_unc_path(trimmed);
    let candidate = if unc {
        let norm_unc = validate_mount_path_input(trimmed)?;
        PathBuf::from(norm_unc)
    } else {
        validate_local_path(trimmed)?
    };

    let resolved_path = if unc {
        candidate.clone()
    } else {
        canonicalize_existing_or_ancestor(&candidate)
    };
    let resolved_str = normalize_windows_path(&resolved_path);

    let matched_mount = find_matching_mount(&resolved_str, policy).cloned();

    if unc && matched_mount.is_none() {
        return Err(
            "Network UNC paths are blocked unless explicitly added under File Shares & Mounts"
                .into(),
        );
    }

    if policy.restrict_to_mounts && matched_mount.is_none() {
        return Err(
            "Access restricted: Guest policy allows browsing only configured File Share Mounts"
                .into(),
        );
    }

    if require_write {
        if policy.read_only_global {
            return Err("File uploads and folder creation are disabled by Guest Read-Only mode".into());
        }
        if let Some(ref m) = matched_mount {
            if m.read_only {
                return Err(format!(
                    "Mount '{}' is configured as Read-Only by the Guest",
                    m.label
                ));
            }
        }
    }

    Ok((resolved_path, matched_mount))
}

fn is_hidden_entry(name: &str, meta: &fs::Metadata) -> bool {
    if name.starts_with('.') {
        return true;
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::MetadataExt;
        // FILE_ATTRIBUTE_HIDDEN = 0x2
        if (meta.file_attributes() & 0x2) != 0 {
            return true;
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = meta;
    false
}

#[derive(Default)]
pub struct FileService {
    uploads: Arc<Mutex<HashMap<String, IncomingUpload>>>,
    downloads: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
}

/// Strips Windows extended-length (`\\?\`) and verbatim UNC (`\\?\UNC\`) prefixes.
pub fn normalize_windows_path(p: &Path) -> String {
    let raw = p.to_string_lossy();
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{unc}");
    }
    if let Some(rest) = raw.strip_prefix(r"\\?\") {
        return rest.to_string();
    }
    raw.into_owned()
}

fn home_dir() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

fn is_windows_reserved_name(stem: &str) -> bool {
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

pub fn sanitize_filename(raw: &str) -> String {
    let base = raw
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("file");
    let cleaned: String = base
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if (c as u32) < 0x20 => '_',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim_end_matches(|c| c == '.' || c == ' ');
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return "file".to_string();
    }
    let before_dot = trimmed.split('.').next().unwrap_or(trimmed);
    if is_windows_reserved_name(before_dot) {
        format!("_{trimmed}")
    } else {
        trimmed.to_string()
    }
}

#[allow(dead_code)]
pub fn get_shortcuts() -> Vec<ShortcutEntry> {
    get_shortcuts_with_policy(&FileSharingPrefs::default())
}

pub fn get_shortcuts_with_policy(policy: &FileSharingPrefs) -> Vec<ShortcutEntry> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();

    for m in &policy.mounts {
        if !m.enabled || is_windows_device_namespace(&m.path) {
            continue;
        }
        let Ok(norm) = validate_mount_path_input(&m.path) else {
            continue;
        };
        if !is_unc_path(&norm) && !Path::new(&norm).exists() {
            continue;
        }
        let key = norm.to_ascii_lowercase();
        if seen.insert(key) {
            let label = if m.read_only {
                format!("Mount: {} (RO)", m.label)
            } else {
                format!("Mount: {}", m.label)
            };
            out.push(ShortcutEntry { label, path: norm });
        }
    }

    if policy.restrict_to_mounts {
        return out;
    }

    let home = home_dir();
    let mut raw = vec![
        ("Home".to_string(), home.clone()),
        (
            "Desktop".to_string(),
            dirs::desktop_dir().unwrap_or_else(|| home.join("Desktop")),
        ),
        (
            "Documents".to_string(),
            dirs::document_dir().unwrap_or_else(|| home.join("Documents")),
        ),
        (
            "Downloads".to_string(),
            dirs::download_dir().unwrap_or_else(|| home.join("Downloads")),
        ),
        (
            "Pictures".to_string(),
            dirs::picture_dir().unwrap_or_else(|| home.join("Pictures")),
        ),
    ];

    if cfg!(target_os = "windows") {
        for (env_key, label) in [
            ("OneDrive", "OneDrive"),
            ("OneDriveCommercial", "OneDrive (Work)"),
            ("OneDriveConsumer", "OneDrive (Personal)"),
        ] {
            if let Ok(val) = std::env::var(env_key) {
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    raw.push((label.to_string(), PathBuf::from(trimmed)));
                }
            }
        }

        let disks = Disks::new_with_refreshed_list();
        let mut drive_roots: Vec<String> = Vec::new();
        for d in disks.list() {
            if d.total_space() == 0 {
                continue;
            }
            let mount = normalize_windows_path(d.mount_point());
            if !mount.trim().is_empty() {
                drive_roots.push(mount);
            }
        }
        drive_roots.sort();
        drive_roots.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        for root in drive_roots {
            raw.push((root.clone(), PathBuf::from(&root)));
        }
    } else {
        raw.push(("Root (/)".to_string(), PathBuf::from("/")));
        if Path::new("/Volumes").exists() {
            raw.push(("Volumes".to_string(), PathBuf::from("/Volumes")));
        }
    }

    for (label, path_buf) in raw {
        if !path_buf.exists() {
            continue;
        }
        let norm = normalize_windows_path(&path_buf);
        let key = norm.to_ascii_lowercase();
        if seen.insert(key) {
            out.push(ShortcutEntry { label, path: norm });
        }
    }
    out
}

#[allow(dead_code)]
pub fn list_directory(target_path: Option<String>) -> DirListResult {
    list_directory_with_policy(target_path, &FileSharingPrefs::default())
}

pub fn list_directory_with_policy(
    target_path: Option<String>,
    policy: &FileSharingPrefs,
) -> DirListResult {
    const MAX_ENTRIES: usize = 1500;
    const MAX_PAYLOAD_BYTES: usize = 512 * 1024;

    let shortcuts = get_shortcuts_with_policy(policy);
    let effective_target = target_path
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            if policy.restrict_to_mounts {
                shortcuts.first().map(|s| s.path.clone())
            } else {
                None
            }
        });

    let (resolved, matched_mount) = match effective_target {
        Some(raw) => match resolve_and_authorize_path(&raw, policy, false) {
            Ok((p, m)) => (p, m),
            Err(err) => {
                return DirListResult {
                    path: raw,
                    parent_path: None,
                    shortcuts,
                    entries: Vec::new(),
                    error: Some(err),
                };
            }
        },
        None => {
            if policy.restrict_to_mounts {
                return DirListResult {
                    path: String::new(),
                    parent_path: None,
                    shortcuts,
                    entries: Vec::new(),
                    error: Some(
                        "No File Share Mounts are currently enabled in Guest Settings".into(),
                    ),
                };
            }
            let h = home_dir();
            (fs::canonicalize(&h).unwrap_or(h), None)
        }
    };

    let resolved_str = normalize_windows_path(&resolved);
    let mut parent_path = Path::new(&resolved_str)
        .parent()
        .filter(|p| normalize_windows_path(p) != resolved_str)
        .map(normalize_windows_path);

    if policy.restrict_to_mounts {
        if let Some(ref parent) = parent_path {
            if resolve_and_authorize_path(parent, policy, false).is_err() {
                parent_path = None;
            }
        } else if matched_mount.is_none() {
            parent_path = None;
        }
    }

    match fs::read_dir(&resolved) {
        Ok(read_dir) => {
            let mut entries = Vec::new();
            for item in read_dir.flatten() {
                let name = item.file_name().to_string_lossy().into_owned();
                if name == "." || name == ".." {
                    continue;
                }
                let full = item.path();
                if let Ok(meta) = fs::metadata(&full).or_else(|_| item.metadata()) {
                    if !policy.show_hidden_files && is_hidden_entry(&name, &meta) {
                        continue;
                    }
                    let is_dir = meta.is_dir();
                    let modified_at = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_millis() as u64)
                        .unwrap_or(0);
                    entries.push(FileEntry {
                        name,
                        path: normalize_windows_path(&full),
                        is_directory: is_dir,
                        size: if is_dir { 0 } else { meta.len() },
                        modified_at,
                    });
                }
            }
            entries.sort_by(|a, b| {
                b.is_directory
                    .cmp(&a.is_directory)
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });

            let mut approx_bytes = 256usize;
            let mut keep_count = 0usize;
            for entry in entries.iter().take(MAX_ENTRIES) {
                let entry_bytes = entry.name.len() + entry.path.len() + 96;
                if keep_count > 0 && approx_bytes + entry_bytes > MAX_PAYLOAD_BYTES {
                    break;
                }
                approx_bytes += entry_bytes;
                keep_count += 1;
            }
            entries.truncate(keep_count);

            DirListResult {
                path: resolved_str,
                parent_path,
                shortcuts,
                entries,
                error: None,
            }
        }
        Err(err) => DirListResult {
            path: resolved_str,
            parent_path,
            shortcuts,
            entries: Vec::new(),
            error: Some(err.to_string()),
        },
    }
}

#[allow(dead_code)]
pub fn make_directory(dir_path: &str) -> MkdirResult {
    make_directory_with_policy(dir_path, &FileSharingPrefs::default())
}

pub fn make_directory_with_policy(dir_path: &str, policy: &FileSharingPrefs) -> MkdirResult {
    let (path, _) = match resolve_and_authorize_path(dir_path, policy, true) {
        Ok(res) => res,
        Err(err) => {
            return MkdirResult {
                ok: false,
                error: Some(err),
            };
        }
    };
    match fs::create_dir_all(&path) {
        Ok(()) => MkdirResult {
            ok: true,
            error: None,
        },
        Err(err) => MkdirResult {
            ok: false,
            error: Some(err.to_string()),
        },
    }
}

fn is_root_path(path: &Path) -> bool {
    let s = normalize_windows_path(path);
    let trimmed = s.trim_end_matches(['\\', '/']);
    if trimmed.is_empty() {
        return true;
    }
    let bytes = trimmed.as_bytes();
    bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn copy_dir_recursive(src: &Path, dst: &Path, overwrite: bool) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ftype = entry.file_type()?;
        if ftype.is_symlink() {
            continue;
        }
        let target = dst.join(entry.file_name());
        if ftype.is_dir() {
            copy_dir_recursive(&entry.path(), &target, overwrite)?;
        } else {
            if target.exists() && !overwrite {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    format!("Destination already exists: {}", target.display()),
                ));
            }
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

pub fn manage_file_with_policy(
    action: &str,
    raw_path: &str,
    raw_dest: Option<&str>,
    recursive: bool,
    overwrite: bool,
    policy: &FileSharingPrefs,
) -> FileManageResult {
    let fail = |msg: String| FileManageResult {
        ok: false,
        path: raw_path.to_string(),
        destination_path: raw_dest.map(str::to_string),
        error: Some(msg),
    };

    let (src_path, _) = match resolve_and_authorize_path(raw_path, policy, true) {
        Ok(res) => res,
        Err(err) => return fail(err),
    };
    let src_str = normalize_windows_path(&src_path);

    match action {
        "mkdir" => match fs::create_dir_all(&src_path) {
            Ok(()) => FileManageResult {
                ok: true,
                path: src_str,
                destination_path: None,
                error: None,
            },
            Err(e) => fail(e.to_string()),
        },
        "delete" => {
            if is_root_path(&src_path) {
                return fail("Refusing to delete a drive or filesystem root.".into());
            }
            let meta = match fs::symlink_metadata(&src_path) {
                Ok(m) => m,
                Err(e) => return fail(e.to_string()),
            };
            let res = if meta.file_type().is_symlink() || meta.is_file() {
                fs::remove_file(&src_path)
            } else if recursive {
                fs::remove_dir_all(&src_path)
            } else {
                fs::remove_dir(&src_path)
            };
            match res {
                Ok(()) => FileManageResult {
                    ok: true,
                    path: src_str,
                    destination_path: None,
                    error: None,
                },
                Err(e) => fail(e.to_string()),
            }
        }
        "move" => {
            let Some(dest_raw) = raw_dest.map(str::trim).filter(|s| !s.is_empty()) else {
                return fail("destinationPath is required for move.".into());
            };
            let (dst_path, _) = match resolve_and_authorize_path(dest_raw, policy, true) {
                Ok(res) => res,
                Err(err) => return fail(err),
            };
            let dst_str = normalize_windows_path(&dst_path);
            if dst_path.exists() {
                if !overwrite {
                    return fail(format!("Destination already exists: {dst_str}"));
                }
                if dst_path.is_dir() && !fs::symlink_metadata(&dst_path).map(|m| m.file_type().is_symlink()).unwrap_or(false) {
                    let _ = fs::remove_dir_all(&dst_path);
                } else {
                    let _ = fs::remove_file(&dst_path);
                }
            }
            match fs::rename(&src_path, &dst_path) {
                Ok(()) => FileManageResult {
                    ok: true,
                    path: src_str,
                    destination_path: Some(dst_str),
                    error: None,
                },
                Err(rename_err) => {
                    // Cross-volume fallback: copy then delete
                    let copy_res = if src_path.is_dir() {
                        copy_dir_recursive(&src_path, &dst_path, overwrite)
                    } else {
                        fs::copy(&src_path, &dst_path).map(|_| ())
                    };
                    if let Err(ce) = copy_res {
                        return fail(format!("Move failed ({rename_err}; copy fallback: {ce})"));
                    }
                    let del_res = if src_path.is_dir() {
                        fs::remove_dir_all(&src_path)
                    } else {
                        fs::remove_file(&src_path)
                    };
                    match del_res {
                        Ok(()) => FileManageResult {
                            ok: true,
                            path: src_str,
                            destination_path: Some(dst_str),
                            error: None,
                        },
                        Err(de) => fail(format!("Copied to destination but failed removing source: {de}")),
                    }
                }
            }
        }
        "copy" => {
            let Some(dest_raw) = raw_dest.map(str::trim).filter(|s| !s.is_empty()) else {
                return fail("destinationPath is required for copy.".into());
            };
            let (dst_path, _) = match resolve_and_authorize_path(dest_raw, policy, true) {
                Ok(res) => res,
                Err(err) => return fail(err),
            };
            let dst_str = normalize_windows_path(&dst_path);
            let meta = match fs::symlink_metadata(&src_path) {
                Ok(m) => m,
                Err(e) => return fail(e.to_string()),
            };
            if meta.file_type().is_symlink() {
                return fail("Refusing to copy symbolic link.".into());
            }
            let res = if meta.is_dir() {
                if !recursive {
                    return fail("Copying a directory requires recursive=true.".into());
                }
                copy_dir_recursive(&src_path, &dst_path, overwrite)
            } else {
                if dst_path.exists() && !overwrite {
                    return fail(format!("Destination already exists: {dst_str}"));
                }
                fs::copy(&src_path, &dst_path).map(|_| ())
            };
            match res {
                Ok(()) => FileManageResult {
                    ok: true,
                    path: src_str,
                    destination_path: Some(dst_str),
                    error: None,
                },
                Err(e) => fail(e.to_string()),
            }
        }
        other => fail(format!("Unsupported file management action '{other}'")),
    }
}

impl FileService {
    #[allow(dead_code)]
    pub fn start_upload(
        &self,
        transfer_id: String,
        file_name: String,
        target_dir: Option<String>,
        total_size: u64,
        total_chunks: u64,
    ) -> UploadStartResult {
        self.start_upload_with_policy(
            transfer_id,
            file_name,
            target_dir,
            total_size,
            total_chunks,
            &FileSharingPrefs::default(),
        )
    }

    pub fn start_upload_with_policy(
        &self,
        transfer_id: String,
        file_name: String,
        target_dir: Option<String>,
        total_size: u64,
        total_chunks: u64,
        policy: &FileSharingPrefs,
    ) -> UploadStartResult {
        if policy.read_only_global {
            return UploadStartResult {
                ok: false,
                saved_path: None,
                error: Some("Uploads are disabled because Guest Read-Only mode is enabled".into()),
            };
        }
        let max_mb = policy.max_upload_mb.clamp(10, 2048) as u64;
        let max_upload_bytes: u64 = max_mb * 1024 * 1024;
        if total_size > max_upload_bytes {
            return UploadStartResult {
                ok: false,
                saved_path: None,
                error: Some(format!("Upload exceeds Guest {} MB limit", max_mb)),
            };
        }
        if self.uploads.lock().expect("uploads lock").contains_key(&transfer_id) {
            return UploadStartResult {
                ok: false,
                saved_path: None,
                error: Some("Duplicate transfer ID".into()),
            };
        }

        let safe_name = sanitize_filename(&file_name);
        let fallback_target = target_dir
            .filter(|d| !d.trim().is_empty())
            .or_else(|| {
                let def = policy.default_upload_dir.trim();
                if !def.is_empty() {
                    Some(def.to_string())
                } else if policy.restrict_to_mounts {
                    policy
                        .mounts
                        .iter()
                        .find(|m| m.enabled && !m.read_only)
                        .map(|m| m.path.clone())
                } else {
                    None
                }
            });

        let dir = match fallback_target {
            Some(raw_dir) => {
                let (p, _) = match resolve_and_authorize_path(&raw_dir, policy, true) {
                    Ok(res) => res,
                    Err(err) => {
                        return UploadStartResult {
                            ok: false,
                            saved_path: None,
                            error: Some(err),
                        };
                    }
                };
                match fs::symlink_metadata(&p) {
                    Ok(meta) if !meta.file_type().is_symlink() && meta.is_dir() => p,
                    Ok(meta) if meta.file_type().is_symlink() => {
                        return UploadStartResult {
                            ok: false,
                            saved_path: None,
                            error: Some("Target upload directory cannot be a symbolic link".into()),
                        };
                    }
                    Ok(_) => {
                        return UploadStartResult {
                            ok: false,
                            saved_path: None,
                            error: Some("Target upload path is not a directory".into()),
                        };
                    }
                    Err(err) => {
                        return UploadStartResult {
                            ok: false,
                            saved_path: None,
                            error: Some(format!("Target directory invalid: {err}")),
                        };
                    }
                }
            }
            None => {
                if policy.restrict_to_mounts {
                    return UploadStartResult {
                        ok: false,
                        saved_path: None,
                        error: Some(
                            "No writable File Share Mount is available for incoming uploads".into(),
                        ),
                    };
                }
                let fallback = dirs::download_dir()
                    .unwrap_or_else(|| home_dir().join("Downloads"))
                    .join("DeskBridge");
                if let Err(err) = fs::create_dir_all(&fallback) {
                    return UploadStartResult {
                        ok: false,
                        saved_path: None,
                        error: Some(err.to_string()),
                    };
                }
                fallback
            }
        };

        let p_name = Path::new(&safe_name);
        let stem = p_name.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
        let ext = p_name
            .extension()
            .and_then(|s| s.to_str())
            .map(|e| format!(".{e}"))
            .unwrap_or_default();

        let mut chosen: Option<(PathBuf, File)> = None;
        for attempt in 0..32u32 {
            let candidate = if attempt == 0 {
                dir.join(&safe_name)
            } else {
                let ms = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0);
                let seq = UPLOAD_UNIQUE_SEQ.fetch_add(1, Ordering::Relaxed);
                dir.join(format!("{stem}-{ms}-{seq}{ext}"))
            };
            // Reject pre-existing files OR dangling symlinks without following them
            if fs::symlink_metadata(&candidate).is_ok() {
                continue;
            }
            match OpenOptions::new().write(true).create_new(true).open(&candidate) {
                Ok(file) => {
                    chosen = Some((candidate, file));
                    break;
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => {
                    return UploadStartResult {
                        ok: false,
                        saved_path: None,
                        error: Some(err.to_string()),
                    };
                }
            }
        }

        let Some((dest, file)) = chosen else {
            return UploadStartResult {
                ok: false,
                saved_path: None,
                error: Some("Unable to allocate unique destination file".into()),
            };
        };

        let saved = normalize_windows_path(&dest);
        self.uploads.lock().expect("uploads lock").insert(
            transfer_id,
            IncomingUpload {
                file_path: dest,
                file,
                expected_size: total_size,
                expected_chunks: total_chunks,
                next_index: 0,
                bytes_written: 0,
                write_error: None,
            },
        );
        UploadStartResult {
            ok: true,
            saved_path: Some(saved),
            error: None,
        }
    }

    pub fn write_chunk(&self, transfer_id: &str, index: u64, b64: &str) -> Result<(), String> {
        let bytes = match B64.decode(b64) {
            Ok(b) => b,
            Err(err) => {
                let msg = format!("Invalid file chunk encoding: {err}");
                let mut map = self.uploads.lock().expect("uploads lock");
                if let Some(entry) = map.get_mut(transfer_id) {
                    entry.write_error.get_or_insert_with(|| msg.clone());
                }
                return Err(msg);
            }
        };
        let mut map = self.uploads.lock().expect("uploads lock");
        let Some(entry) = map.get_mut(transfer_id) else {
            return Err("Unknown transfer".into());
        };
        if let Some(existing) = &entry.write_error {
            return Err(existing.clone());
        }
        if index != entry.next_index {
            let msg = format!(
                "Out-of-order or duplicate upload chunk (expected {}, got {index})",
                entry.next_index
            );
            entry.write_error = Some(msg.clone());
            return Err(msg);
        }
        if entry.expected_chunks > 0 && index >= entry.expected_chunks {
            let msg = "Upload chunk index exceeds expected chunk count".to_string();
            entry.write_error = Some(msg.clone());
            return Err(msg);
        }
        let next_written = entry.bytes_written.saturating_add(bytes.len() as u64);
        if next_written > entry.expected_size {
            let msg = "Uploaded data exceeds offered file size".to_string();
            entry.write_error = Some(msg.clone());
            return Err(msg);
        }
        if let Err(err) = entry.file.write_all(&bytes) {
            let msg = format!("Failed writing uploaded file chunk: {err}");
            entry.write_error = Some(msg.clone());
            return Err(msg);
        }
        entry.next_index += 1;
        entry.bytes_written = next_written;
        Ok(())
    }

    pub fn fail_upload(&self, transfer_id: &str, reason: &str) {
        let mut map = self.uploads.lock().expect("uploads lock");
        if let Some(mut entry) = map.remove(transfer_id) {
            entry.write_error.get_or_insert_with(|| reason.to_string());
            drop(entry.file);
            let _ = fs::remove_file(entry.file_path);
        }
    }

    pub fn finish_upload(&self, transfer_id: &str) -> UploadFinishResult {
        let mut map = self.uploads.lock().expect("uploads lock");
        let Some(mut entry) = map.remove(transfer_id) else {
            return UploadFinishResult {
                saved_path: None,
                error: Some("Unknown transfer".into()),
            };
        };
        if let Some(write_err) = entry.write_error {
            drop(entry.file);
            let _ = fs::remove_file(&entry.file_path);
            return UploadFinishResult {
                saved_path: None,
                error: Some(write_err),
            };
        }
        let incomplete_chunks = entry.expected_chunks > 0 && entry.next_index != entry.expected_chunks;
        let size_mismatch = entry.bytes_written != entry.expected_size;
        if incomplete_chunks || size_mismatch {
            drop(entry.file);
            let _ = fs::remove_file(&entry.file_path);
            return UploadFinishResult {
                saved_path: None,
                error: Some(format!(
                    "Incomplete upload (received {}/{} chunks, {}/{} bytes)",
                    entry.next_index, entry.expected_chunks, entry.bytes_written, entry.expected_size
                )),
            };
        }
        if let Err(err) = entry.file.flush() {
            drop(entry.file);
            let _ = fs::remove_file(&entry.file_path);
            return UploadFinishResult {
                saved_path: None,
                error: Some(err.to_string()),
            };
        }
        UploadFinishResult {
            saved_path: Some(normalize_windows_path(&entry.file_path)),
            error: None,
        }
    }

    pub fn cancel_upload(&self, transfer_id: &str) {
        let mut map = self.uploads.lock().expect("uploads lock");
        if let Some(entry) = map.remove(transfer_id) {
            drop(entry.file);
            let _ = fs::remove_file(entry.file_path);
        }
    }

    pub fn cancel_download(&self, transfer_id: &str) {
        if let Some(flag) = self.downloads.lock().expect("downloads lock").get(transfer_id) {
            flag.store(true, Ordering::Relaxed);
        }
    }

    pub fn cancel_all(&self) {
        let uploads: Vec<IncomingUpload> = self
            .uploads
            .lock()
            .expect("uploads lock")
            .drain()
            .map(|(_, v)| v)
            .collect();
        for u in uploads {
            drop(u.file);
            let _ = fs::remove_file(u.file_path);
        }
        let downloads = self.downloads.lock().expect("downloads lock");
        for (_, flag) in downloads.iter() {
            flag.store(true, Ordering::Relaxed);
        }
    }

    #[allow(dead_code)]
    pub fn read_file_in_chunks(
        &self,
        tx: mpsc::Sender<WireMessage>,
        transfer_id: String,
        remote_path: String,
    ) {
        self.read_file_in_chunks_with_policy(
            tx,
            transfer_id,
            remote_path,
            FileSharingPrefs::default(),
        );
    }

    pub fn read_file_in_chunks_with_policy(
        &self,
        tx: mpsc::Sender<WireMessage>,
        transfer_id: String,
        remote_path: String,
        policy: FileSharingPrefs,
    ) {
        self.read_file_range_with_policy(tx, transfer_id, remote_path, policy, None, None);
    }

    pub fn read_file_range_with_policy(
        &self,
        tx: mpsc::Sender<WireMessage>,
        transfer_id: String,
        remote_path: String,
        policy: FileSharingPrefs,
        offset: Option<u64>,
        max_bytes: Option<u64>,
    ) {
        let cancel_flag = Arc::new(AtomicBool::new(false));
        {
            let mut dmap = self.downloads.lock().expect("downloads lock");
            if dmap.contains_key(&transfer_id) {
                let _ = tx.try_send(WireMessage::FileComplete {
                    transfer_id,
                    saved_path: None,
                    error: Some("Duplicate transfer ID".into()),
                });
                return;
            }
            dmap.insert(transfer_id.clone(), cancel_flag.clone());
        }
        let downloads = self.downloads.clone();

        tokio::task::spawn_blocking(move || {
            const CHUNK_SIZE: usize = 36 * 1024;
            let send_bounded = |msg: WireMessage| -> Result<(), String> {
                let mut cur = Some(msg);
                loop {
                    if cancel_flag.load(Ordering::Relaxed) {
                        return Err("Download cancelled".into());
                    }
                    match tx.try_send(cur.take().expect("msg")) {
                        Ok(()) => return Ok(()),
                        Err(mpsc::error::TrySendError::Full(returned)) => {
                            cur = Some(returned);
                            std::thread::sleep(std::time::Duration::from_millis(5));
                        }
                        Err(mpsc::error::TrySendError::Closed(_)) => {
                            return Err("Session disconnected".into());
                        }
                    }
                }
            };

            let res: Result<(), String> = (|| {
                let (path, _) = resolve_and_authorize_path(&remote_path, &policy, false)?;
                let lmeta = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
                if lmeta.file_type().is_symlink() {
                    return Err("Reading symbolic links directly is not permitted".into());
                }
                let meta = fs::metadata(&path).map_err(|e| e.to_string())?;
                if !meta.is_file() {
                    return Err("Target is not a file".into());
                }
                let full_size = meta.len();
                let is_ranged = offset.is_some() || max_bytes.is_some();
                let start_off = offset.unwrap_or(0).min(full_size);
                let avail = full_size.saturating_sub(start_off);
                let total_size = match max_bytes {
                    Some(mb) => avail.min(mb.clamp(1, 512 * 1024)),
                    None => avail,
                };
                let file_name = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("file")
                    .to_string();
                let total_chunks = ((total_size + CHUNK_SIZE as u64 - 1) / CHUNK_SIZE as u64).max(1);

                send_bounded(WireMessage::FileOffer {
                    transfer_id: transfer_id.clone(),
                    direction: "to_tech".into(),
                    file_name,
                    total_size,
                    full_size: if is_ranged { Some(full_size) } else { None },
                    offset: if is_ranged { Some(start_off) } else { None },
                    target_dir: None,
                    total_chunks,
                })?;

                let mut file = File::open(&path).map_err(|e| e.to_string())?;
                if start_off > 0 {
                    file.seek(SeekFrom::Start(start_off))
                        .map_err(|e| e.to_string())?;
                }
                let mut buf = vec![0u8; CHUNK_SIZE];
                let mut total_read: u64 = 0;
                for index in 0..total_chunks {
                    if cancel_flag.load(Ordering::Relaxed) {
                        return Err("Download cancelled".into());
                    }
                    let want = ((total_size.saturating_sub(total_read)) as usize).min(CHUNK_SIZE);
                    let mut filled = 0usize;
                    while filled < want {
                        let n = file.read(&mut buf[filled..want]).map_err(|e| e.to_string())?;
                        if n == 0 {
                            break;
                        }
                        filled += n;
                    }
                    total_read += filled as u64;
                    if filled == 0 && total_size > 0 {
                        return Err("Unexpected EOF while reading file".into());
                    }
                    let b64 = B64.encode(&buf[..filled]);
                    send_bounded(WireMessage::FileChunk {
                        transfer_id: transfer_id.clone(),
                        index,
                        data: b64,
                    })?;
                    if index + 1 < total_chunks && !cancel_flag.load(Ordering::Relaxed) {
                        std::thread::sleep(std::time::Duration::from_millis(2));
                    }
                }
                if total_read != total_size {
                    return Err("File size changed during download".into());
                }
                Ok(())
            })();

            downloads.lock().expect("downloads lock").remove(&transfer_id);
            let done_msg = WireMessage::FileComplete {
                transfer_id,
                saved_path: None,
                error: res.err(),
            };
            // Deliver final FileComplete even if cancelled/full using blocking_send unless disconnected
            let _ = tx.blocking_send(done_msg);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_windows_verbatim_and_unc_paths() {
        assert_eq!(
            normalize_windows_path(Path::new(r"\\?\C:\Users\kabro")),
            r"C:\Users\kabro"
        );
        assert_eq!(
            normalize_windows_path(Path::new(r"\\?\UNC\server\share\file.txt")),
            r"\\server\share\file.txt"
        );
        assert_eq!(
            normalize_windows_path(Path::new(r"C:\Windows\System32")),
            r"C:\Windows\System32"
        );
    }

    #[test]
    fn sanitizes_reserved_and_invalid_windows_filenames() {
        assert_eq!(sanitize_filename("CON"), "_CON");
        assert_eq!(sanitize_filename("nul.txt"), "_nul.txt");
        assert_eq!(sanitize_filename("COM1.log"), "_COM1.log");
        assert_eq!(sanitize_filename("report.txt. "), "report.txt");
        assert_eq!(sanitize_filename(r"..\bad:name?.txt"), "bad_name_.txt");
        assert_eq!(sanitize_filename("../foo/bar:baz?.txt"), "bar_baz_.txt");
        assert_eq!(sanitize_filename("..."), "file");
    }

    #[test]
    fn enforces_upload_completeness_ordering_uniqueness_and_blocks_unc() {
        let dir = std::env::temp_dir().join(format!(
            "deskbridge-files-test-{}",
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let dir_str = dir.to_string_lossy().into_owned();
        let svc = FileService::default();

        // Reject relative and UNC paths
        assert!(list_directory(Some("relative\\dir".into())).error.is_some());
        assert!(!make_directory(r"\\attacker\share\x").ok);
        let unc_ul = svc.start_upload("t-unc".into(), "a.txt".into(), Some(r"\\evil\share".into()), 10, 1);
        assert!(!unc_ul.ok);

        // Missing chunk upload fails and removes partial file
        let s1 = svc.start_upload("t-miss".into(), "hello.txt".into(), Some(dir_str.clone()), 10, 2);
        assert!(s1.ok);
        let partial_path = PathBuf::from(s1.saved_path.unwrap());
        assert!(partial_path.exists());
        assert!(svc.write_chunk("t-miss", 0, &B64.encode(b"12345")).is_ok());
        // Out-of-order chunk 0 replay rejected
        assert!(svc.write_chunk("t-miss", 0, &B64.encode(b"67890")).is_err());
        let f1 = svc.finish_upload("t-miss");
        assert!(f1.error.is_some());
        assert!(!partial_path.exists(), "Incomplete file must be deleted");

        // Same filename collision creates distinct unique file via create_new
        let s2a = svc.start_upload("t-ok-1".into(), "dup.txt".into(), Some(dir_str.clone()), 3, 1);
        let s2b = svc.start_upload("t-ok-2".into(), "dup.txt".into(), Some(dir_str), 3, 1);
        assert!(s2a.ok && s2b.ok);
        assert_ne!(s2a.saved_path, s2b.saved_path);
        assert!(svc.write_chunk("t-ok-1", 0, &B64.encode(b"abc")).is_ok());
        assert!(svc.write_chunk("t-ok-2", 0, &B64.encode(b"xyz")).is_ok());
        assert!(svc.finish_upload("t-ok-1").error.is_none());
        assert!(svc.finish_upload("t-ok-2").error.is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn enforces_file_share_mounts_readonly_unc_allowlist_and_limits() {
        let root = std::env::temp_dir().join(format!(
            "deskbridge-mounts-test-{}",
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        let mount_rw = root.join("ShareRW");
        let mount_ro = root.join("ShareRO");
        let outside = root.join("OutsideSecret");
        fs::create_dir_all(&mount_rw).unwrap();
        fs::create_dir_all(&mount_ro).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(mount_rw.join("visible.txt"), b"ok").unwrap();
        fs::write(mount_rw.join(".hidden-file"), b"secret").unwrap();

        let mount_rw_str = normalize_windows_path(&mount_rw);
        let mount_ro_str = normalize_windows_path(&mount_ro);
        let outside_str = normalize_windows_path(&outside);

        assert!(validate_mount_path_input(r"\\.\PhysicalDrive0").is_err());
        assert!(validate_mount_path_input(r"\\server\only").is_ok());
        assert!(validate_mount_path_input(r"relative\path").is_err());

        let policy = FileSharingPrefs {
            restrict_to_mounts: true,
            read_only_global: false,
            mounts: vec![
                FileShareMount {
                    id: "m-rw".into(),
                    label: "Shared RW".into(),
                    path: mount_rw_str.clone(),
                    read_only: false,
                    enabled: true,
                },
                FileShareMount {
                    id: "m-ro".into(),
                    label: "Logs RO".into(),
                    path: mount_ro_str.clone(),
                    read_only: true,
                    enabled: true,
                },
                FileShareMount {
                    id: "m-unc".into(),
                    label: "NAS Docs".into(),
                    path: r"\\NAS01\Docs".into(),
                    read_only: false,
                    enabled: true,
                },
            ],
            default_upload_dir: String::new(),
            max_upload_mb: 10,
            show_hidden_files: false,
        };

        // Shortcuts should contain ONLY enabled mounts when restrict_to_mounts = true
        let shortcuts = get_shortcuts_with_policy(&policy);
        assert_eq!(shortcuts.len(), 3);
        assert!(shortcuts.iter().any(|s| s.label == "Mount: Shared RW"));
        assert!(shortcuts.iter().any(|s| s.label == "Mount: Logs RO (RO)"));
        assert!(shortcuts.iter().any(|s| s.label == "Mount: NAS Docs"));

        // Outside path blocked, device path blocked even if added, unmounted UNC blocked, mounted UNC allowed
        assert!(resolve_and_authorize_path(&outside_str, &policy, false).is_err());
        assert!(resolve_and_authorize_path(r"\\.\PhysicalDrive0", &policy, false).is_err());
        assert!(resolve_and_authorize_path(r"\\EvilBox\Admin$", &policy, false).is_err());
        assert!(resolve_and_authorize_path(r"\\NAS01\Docs\sub\file.pdf", &policy, false).is_ok());

        // Hidden file filtered when show_hidden_files = false, parent clamped at mount root
        let list = list_directory_with_policy(Some(mount_rw_str.clone()), &policy);
        assert!(list.error.is_none());
        assert!(list.parent_path.is_none());
        assert_eq!(list.entries.len(), 1);
        assert_eq!(list.entries[0].name, "visible.txt");

        // Read-only mount allows reading, blocks mkdir and uploads
        assert!(list_directory_with_policy(Some(mount_ro_str.clone()), &policy).error.is_none());
        let ro_mkdir = make_directory_with_policy(
            &normalize_windows_path(&mount_ro.join("sub")),
            &policy,
        );
        assert!(!ro_mkdir.ok);

        let svc = FileService::default();
        let ro_ul = svc.start_upload_with_policy(
            "t-ro".into(),
            "a.txt".into(),
            Some(mount_ro_str.clone()),
            10,
            1,
            &policy,
        );
        assert!(!ro_ul.ok);

        // Max upload limit (10 MB) enforced
        let too_big = svc.start_upload_with_policy(
            "t-big".into(),
            "huge.bin".into(),
            Some(mount_rw_str.clone()),
            11 * 1024 * 1024,
            1,
            &policy,
        );
        assert!(!too_big.ok);

        // Global read-only blocks even RW mount
        let mut ro_global = policy.clone();
        ro_global.read_only_global = true;
        assert!(
            !svc.start_upload_with_policy(
                "t-ro-g".into(),
                "ok.txt".into(),
                Some(mount_rw_str),
                5,
                1,
                &ro_global,
            )
            .ok
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn read_file_range_streams_exact_slice_and_full_size() {
        let root = std::env::temp_dir().join(format!(
            "deskbridge-range-test-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let file_path = root.join("sample.txt");
        fs::write(&file_path, b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ").unwrap();

        let svc = FileService::default();
        let (tx, mut rx) = mpsc::channel(16);
        let policy = FileSharingPrefs::default();
        svc.read_file_range_with_policy(
            tx,
            "tr-range-1".into(),
            normalize_windows_path(&file_path),
            policy,
            Some(10),
            Some(8),
        );

        let mut offer_seen = None;
        let mut collected = Vec::new();
        let mut completed_ok = false;
        while let Some(msg) = rx.recv().await {
            match msg {
                WireMessage::FileOffer {
                    total_size,
                    full_size,
                    offset,
                    ..
                } => {
                    offer_seen = Some((total_size, full_size, offset));
                }
                WireMessage::FileChunk { data, .. } => {
                    let bytes = B64.decode(data).unwrap();
                    collected.extend_from_slice(&bytes);
                }
                WireMessage::FileComplete { error, .. } => {
                    completed_ok = error.is_none();
                    break;
                }
                _ => {}
            }
        }

        assert_eq!(offer_seen, Some((8, Some(36), Some(10))));
        assert!(completed_ok);
        assert_eq!(collected, b"ABCDEFGH");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn manage_file_with_policy_handles_crud_and_guards() {
        let root = std::env::temp_dir().join(format!(
            "deskbridge-manage-file-test-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let policy = FileSharingPrefs::default();
        let sub = root.join("sub");
        let sub_str = normalize_windows_path(&sub);
        assert!(manage_file_with_policy("mkdir", &sub_str, None, false, false, &policy).ok);

        let src = sub.join("a.txt");
        let dst = sub.join("b.txt");
        let moved = sub.join("c.txt");
        fs::write(&src, b"hello").unwrap();

        let src_s = normalize_windows_path(&src);
        let dst_s = normalize_windows_path(&dst);
        let moved_s = normalize_windows_path(&moved);

        assert!(manage_file_with_policy("copy", &src_s, Some(&dst_s), false, false, &policy).ok);
        assert!(!manage_file_with_policy("copy", &src_s, Some(&dst_s), false, false, &policy).ok);
        assert!(manage_file_with_policy("copy", &src_s, Some(&dst_s), false, true, &policy).ok);
        assert!(manage_file_with_policy("move", &dst_s, Some(&moved_s), false, false, &policy).ok);
        assert!(moved.is_file() && !dst.exists());
        assert!(manage_file_with_policy("delete", &moved_s, None, false, false, &policy).ok);
        assert!(!manage_file_with_policy("delete", "/", None, true, false, &policy).ok);

        let mut ro = policy.clone();
        ro.read_only_global = true;
        assert!(!manage_file_with_policy("delete", &src_s, None, false, false, &ro).ok);

        let _ = fs::remove_dir_all(&root);
    }
}
