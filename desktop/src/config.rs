use base64::engine::general_purpose::STANDARD as B64;
use rand::Rng;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

fn default_true() -> bool {
    true
}

fn default_quality() -> String {
    "auto".to_string()
}

fn default_max_fps() -> u32 {
    24
}

fn default_capture_backend() -> String {
    "auto".to_string()
}

fn default_scroll_speed() -> u32 {
    100
}

fn default_clipboard_kb() -> u32 {
    512
}

fn default_max_upload_mb() -> u32 {
    2048
}

pub const FALLBACK_SERVER_URL: &str = "https://support.kabronkline.com";

pub fn resolve_default_server_url(raw: Option<&str>) -> String {
    let candidate = raw
        .map(|s| s.trim().trim_end_matches('/'))
        .filter(|s| !s.is_empty() && crate::launch::is_allowed_server_url(s));
    candidate.unwrap_or(FALLBACK_SERVER_URL).to_string()
}

pub fn default_server_url() -> String {
    resolve_default_server_url(option_env!("DESKBRIDGE_SERVER_URL"))
}

fn default_transport_mode() -> String {
    "auto".to_string()
}

fn default_startup_tab() -> String {
    "guest".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct NetworkPrefs {
    #[serde(default = "default_transport_mode")]
    pub transport_mode: String,
}

impl Default for NetworkPrefs {
    fn default() -> Self {
        Self {
            transport_mode: default_transport_mode(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct GeneralPrefs {
    pub close_to_tray: bool,
    #[serde(default = "default_true")]
    pub show_session_hud: bool,
    #[serde(default = "default_true")]
    pub clipboard_invite_detect: bool,
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    pub clear_activity_on_disconnect: bool,
    #[serde(default = "default_startup_tab")]
    pub startup_tab: String,
}

impl Default for GeneralPrefs {
    fn default() -> Self {
        Self {
            close_to_tray: false,
            show_session_hud: true,
            clipboard_invite_detect: true,
            auto_check_updates: true,
            clear_activity_on_disconnect: false,
            startup_tab: default_startup_tab(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct DisplayPrefs {
    #[serde(default = "default_quality")]
    pub default_quality: String,
    #[serde(default = "default_max_fps")]
    pub max_fps: u32,
    pub default_display_id: String,
    #[serde(default = "default_capture_backend")]
    pub capture_backend: String,
    #[serde(default = "default_true")]
    pub include_cursor: bool,
    #[serde(default = "default_true")]
    pub show_remote_cursor: bool,
    #[serde(default = "default_true")]
    pub show_click_ripples: bool,
    #[serde(default = "default_true")]
    pub hdr_tone_mapping: bool,
    #[serde(default = "default_true")]
    pub crisp_text_png: bool,
}

impl Default for DisplayPrefs {
    fn default() -> Self {
        Self {
            default_quality: default_quality(),
            max_fps: default_max_fps(),
            default_display_id: String::new(),
            capture_backend: default_capture_backend(),
            include_cursor: true,
            show_remote_cursor: true,
            show_click_ripples: true,
            hdr_tone_mapping: true,
            crisp_text_png: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct DefaultPermissionsPrefs {
    #[serde(default = "default_true")]
    pub view_screen: bool,
    #[serde(default = "default_true")]
    pub remote_control: bool,
    #[serde(default = "default_true")]
    pub file_transfer: bool,
    #[serde(default = "default_true")]
    pub clipboard: bool,
    #[serde(default = "default_true")]
    pub audio: bool,
    #[serde(default = "default_true")]
    pub annotations: bool,
    #[serde(default = "default_true")]
    pub remote_terminal: bool,
}

impl Default for DefaultPermissionsPrefs {
    fn default() -> Self {
        Self {
            view_screen: true,
            remote_control: true,
            file_transfer: true,
            clipboard: true,
            audio: true,
            annotations: true,
            remote_terminal: true,
        }
    }
}

impl DefaultPermissionsPrefs {
    pub fn to_session_permissions(&self) -> crate::protocol::SessionPermissions {
        crate::protocol::SessionPermissions {
            view_screen: self.view_screen,
            remote_control: self.remote_control,
            file_transfer: self.file_transfer,
            clipboard: self.clipboard,
            audio: self.audio,
            annotations: self.annotations,
            remote_terminal: self.remote_terminal,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct InputPrefs {
    pub default_permissions: DefaultPermissionsPrefs,
    #[serde(default = "default_true")]
    pub allow_remote_elevation: bool,
    #[serde(default = "default_true")]
    pub allow_remote_power_actions: bool,
    #[serde(default = "default_true")]
    pub allow_remote_input_lock: bool,
    #[serde(default = "default_true")]
    pub allow_ctrl_alt_del: bool,
    #[serde(default = "default_scroll_speed")]
    pub scroll_speed_pct: u32,
    pub invert_scroll: bool,
    #[serde(default = "default_clipboard_kb")]
    pub clipboard_max_kb: u32,
}

impl Default for InputPrefs {
    fn default() -> Self {
        Self {
            default_permissions: DefaultPermissionsPrefs::default(),
            allow_remote_elevation: true,
            allow_remote_power_actions: true,
            allow_remote_input_lock: true,
            allow_ctrl_alt_del: true,
            scroll_speed_pct: default_scroll_speed(),
            invert_scroll: false,
            clipboard_max_kb: default_clipboard_kb(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct FileShareMount {
    pub id: String,
    pub label: String,
    pub path: String,
    pub read_only: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

impl Default for FileShareMount {
    fn default() -> Self {
        Self {
            id: String::new(),
            label: String::new(),
            path: String::new(),
            read_only: false,
            enabled: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct FileSharingPrefs {
    pub restrict_to_mounts: bool,
    pub read_only_global: bool,
    pub mounts: Vec<FileShareMount>,
    pub default_upload_dir: String,
    #[serde(default = "default_max_upload_mb")]
    pub max_upload_mb: u32,
    #[serde(default = "default_true")]
    pub show_hidden_files: bool,
}

impl Default for FileSharingPrefs {
    fn default() -> Self {
        Self {
            restrict_to_mounts: false,
            read_only_global: false,
            mounts: Vec::new(),
            default_upload_dir: String::new(),
            max_upload_mb: default_max_upload_mb(),
            show_hidden_files: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct SecurityPrefs {
    pub require_security_key: bool,
    pub always_prompt_unattended: bool,
    pub show_passcode_by_default: bool,
    pub session_idle_pause_mins: u32,
}

fn default_ai_mode() -> String {
    "approve_writes".to_string()
}

fn default_tech_view_mode() -> String {
    "fit".to_string()
}

fn default_tech_side_panel() -> String {
    "none".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct TechnicianPrefs {
    #[serde(default = "default_ai_mode")]
    pub default_ai_mode: String,
    #[serde(default = "default_true")]
    pub start_interactive: bool,
    #[serde(default = "default_tech_view_mode")]
    pub default_view_mode: String,
    #[serde(default = "default_tech_side_panel")]
    pub default_side_panel: String,
    #[serde(default = "default_true")]
    pub confirm_power_actions: bool,
    #[serde(default = "default_true")]
    pub confirm_end_session: bool,
    #[serde(default = "default_true")]
    pub use_security_key_by_default: bool,
}

impl Default for TechnicianPrefs {
    fn default() -> Self {
        Self {
            default_ai_mode: default_ai_mode(),
            start_interactive: true,
            default_view_mode: default_tech_view_mode(),
            default_side_panel: default_tech_side_panel(),
            confirm_power_actions: true,
            confirm_end_session: true,
            use_security_key_by_default: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct DesktopPreferences {
    pub general: GeneralPrefs,
    pub display: DisplayPrefs,
    pub input: InputPrefs,
    pub file_sharing: FileSharingPrefs,
    pub security: SecurityPrefs,
    pub network: NetworkPrefs,
    pub technician: TechnicianPrefs,
}

impl DesktopPreferences {
    pub fn sanitize(&mut self) {
        self.general.startup_tab = if self
            .general
            .startup_tab
            .trim()
            .eq_ignore_ascii_case("technician")
        {
            "technician".to_string()
        } else {
            default_startup_tab()
        };

        self.display.default_quality = match self.display.default_quality.trim() {
            "auto" | "native" | "high" | "balanced" | "fast" => {
                self.display.default_quality.trim().to_string()
            }
            _ => default_quality(),
        };
        self.display.max_fps = self.display.max_fps.clamp(4, 30);
        self.display.default_display_id = self.display.default_display_id.trim().to_string();
        self.display.capture_backend = match self.display.capture_backend.trim() {
            "auto" | "gdi" => self.display.capture_backend.trim().to_string(),
            _ => default_capture_backend(),
        };

        self.input.scroll_speed_pct = self.input.scroll_speed_pct.clamp(25, 300);
        self.input.clipboard_max_kb = self.input.clipboard_max_kb.clamp(64, 4096);

        self.file_sharing.default_upload_dir =
            self.file_sharing.default_upload_dir.trim().to_string();
        self.file_sharing.max_upload_mb = self.file_sharing.max_upload_mb.clamp(10, 2048);

        let mut seen_ids = std::collections::HashSet::new();
        let mut cleaned_mounts = Vec::with_capacity(self.file_sharing.mounts.len());
        for (idx, mut m) in self.file_sharing.mounts.drain(..).enumerate() {
            m.path = m.path.trim().to_string();
            if m.path.is_empty() {
                continue;
            }
            m.label = m.label.trim().to_string();
            if m.label.is_empty() {
                m.label = format!("Mount {}", idx + 1);
            }
            let mut id = m.id.trim().to_string();
            if id.is_empty() || seen_ids.contains(&id) {
                id = format!("mount-{}-{}", idx + 1, cleaned_mounts.len() + 1);
            }
            seen_ids.insert(id.clone());
            m.id = id;
            cleaned_mounts.push(m);
        }
        self.file_sharing.mounts = cleaned_mounts;

        self.security.session_idle_pause_mins = self.security.session_idle_pause_mins.clamp(0, 120);
        self.network.transport_mode = match self.network.transport_mode.trim() {
            "auto" | "relay" => self.network.transport_mode.trim().to_string(),
            _ => default_transport_mode(),
        };
        self.technician.default_ai_mode = match self.technician.default_ai_mode.trim() {
            "approve_writes" | "auto" | "off" => self.technician.default_ai_mode.trim().to_string(),
            _ => default_ai_mode(),
        };
        self.technician.default_view_mode = match self.technician.default_view_mode.trim() {
            "fit" | "actual" => self.technician.default_view_mode.trim().to_string(),
            _ => default_tech_view_mode(),
        };
        self.technician.default_side_panel = match self.technician.default_side_panel.trim() {
            "none" | "chat" | "files" | "terminal" | "sysinfo" | "ai" => {
                self.technician.default_side_panel.trim().to_string()
            }
            _ => default_tech_side_panel(),
        };
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StoredLegalConsent {
    pub document_version: String,
    pub document_hash: String,
    #[serde(default)]
    pub consent_id: Option<String>,
    pub key_fingerprint: String,
    pub accepted_at_ms: u64,
    #[serde(default)]
    pub synced_to_server: bool,
    #[serde(default)]
    pub pending_submission_json: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DesktopConfig {
    pub server_url: String,
    pub device_id: String,
    pub passcode: String,
    pub unattended_enabled: bool,
    pub technician_token: String,
    #[serde(default)]
    pub preferences: DesktopPreferences,
    #[serde(default)]
    pub legal_signing_key: String,
    #[serde(default)]
    pub legal_consent: Option<StoredLegalConsent>,
    #[serde(default)]
    pub session_psks: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceSeedPayload {
    pub server_url: String,
    pub device_id: String,
    pub passcode: String,
    pub unattended_enabled: bool,
    pub technician_token: String,
    #[serde(default)]
    pub preferences: DesktopPreferences,
    #[serde(default)]
    pub legal_signing_key: String,
    #[serde(default)]
    pub legal_consent: Option<StoredLegalConsent>,
}

impl DesktopConfig {
    pub fn has_current_legal_consent(&self) -> bool {
        self.legal_consent.as_ref().is_some_and(|c| {
            c.document_version == crate::legal::LEGAL_DOCUMENT_VERSION
                && c.document_hash == crate::legal::LEGAL_DOCUMENT_SHA512
        })
    }

    #[allow(dead_code)]
    pub fn to_seed_payload(&self, unattended_override: Option<bool>) -> ServiceSeedPayload {
        ServiceSeedPayload {
            server_url: self.server_url.clone(),
            device_id: self.device_id.clone(),
            passcode: self.passcode.clone(),
            unattended_enabled: unattended_override.unwrap_or(self.unattended_enabled),
            technician_token: self.technician_token.clone(),
            preferences: self.preferences.clone(),
            legal_signing_key: self.legal_signing_key.clone(),
            legal_consent: self.legal_consent.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ServiceStatusSnapshot {
    pub device_id: String,
    pub online: bool,
    pub active_phase: String,
    pub console_session_id: u32,
    pub active_desktop: String,
    pub version: String,
    pub updated_at_ms: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DiskConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    server_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    device_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unattended_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    passcode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    passcode_enc: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    technician_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    technician_token_enc: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    preferences: Option<DesktopPreferences>,
    #[serde(skip_serializing_if = "Option::is_none")]
    legal_signing_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    legal_signing_key_enc: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    legal_consent: Option<StoredLegalConsent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    session_psks: Option<HashMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    session_psks_enc: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigPatch {
    pub server_url: Option<String>,
    pub device_id: Option<String>,
    pub passcode: Option<String>,
    pub unattended_enabled: Option<bool>,
    pub technician_token: Option<String>,
    pub preferences: Option<DesktopPreferences>,
    pub legal_signing_key: Option<String>,
    pub legal_consent: Option<StoredLegalConsent>,
    pub session_psks: Option<HashMap<String, String>>,
}

pub trait SecretCipher: Send + Sync {
    fn is_available(&self) -> bool;
    fn encrypt(&self, key: &str, plain: &str) -> Result<String, String>;
    fn decrypt(&self, key: &str, encoded: &str) -> Result<String, String>;
    fn delete(&self, _key: &str) {}
}

#[derive(Debug, Clone, Copy, Default)]
pub struct OsSecretCipher {
    pub machine_scope: bool,
}

impl OsSecretCipher {
    pub fn user() -> Self {
        Self { machine_scope: false }
    }

    #[allow(dead_code)]
    pub fn machine() -> Self {
        Self { machine_scope: true }
    }
}

#[cfg(target_os = "windows")]
mod os_cipher {
    use super::{SecretCipher, B64};
    use base64::Engine as _;
    use std::ptr;
    use windows_sys::Win32::Foundation::{LocalFree, HLOCAL};
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    const CRYPTPROTECT_LOCAL_MACHINE: u32 = 0x4;

    struct LocalFreeGuard(*mut u8);
    impl Drop for LocalFreeGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    LocalFree(self.0 as HLOCAL);
                }
            }
        }
    }

    impl SecretCipher for super::OsSecretCipher {
        fn is_available(&self) -> bool {
            true
        }

        fn encrypt(&self, _key: &str, plain: &str) -> Result<String, String> {
            let mut in_bytes = plain.as_bytes().to_vec();
            let in_blob = CRYPT_INTEGER_BLOB {
                cbData: in_bytes.len() as u32,
                pbData: in_bytes.as_mut_ptr(),
            };
            let mut out_blob = CRYPT_INTEGER_BLOB {
                cbData: 0,
                pbData: ptr::null_mut(),
            };
            let flags = CRYPTPROTECT_UI_FORBIDDEN
                | if self.machine_scope {
                    CRYPTPROTECT_LOCAL_MACHINE
                } else {
                    0
                };
            let ok = unsafe {
                CryptProtectData(
                    &in_blob,
                    ptr::null(),
                    ptr::null(),
                    ptr::null_mut(),
                    ptr::null(),
                    flags,
                    &mut out_blob,
                )
            };
            if ok == 0 || out_blob.pbData.is_null() || out_blob.cbData == 0 {
                if !out_blob.pbData.is_null() {
                    let _guard = LocalFreeGuard(out_blob.pbData);
                }
                return Err("CryptProtectData failed".into());
            }
            let _guard = LocalFreeGuard(out_blob.pbData);
            let slice =
                unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) };
            Ok(B64.encode(slice))
        }

        fn decrypt(&self, _key: &str, encoded: &str) -> Result<String, String> {
            let mut raw = B64
                .decode(encoded.trim())
                .map_err(|e| format!("Invalid DPAPI base64: {e}"))?;
            let in_blob = CRYPT_INTEGER_BLOB {
                cbData: raw.len() as u32,
                pbData: raw.as_mut_ptr(),
            };
            let mut out_blob = CRYPT_INTEGER_BLOB {
                cbData: 0,
                pbData: ptr::null_mut(),
            };
            let flags = CRYPTPROTECT_UI_FORBIDDEN
                | if self.machine_scope {
                    CRYPTPROTECT_LOCAL_MACHINE
                } else {
                    0
                };
            let ok = unsafe {
                CryptUnprotectData(
                    &in_blob,
                    ptr::null_mut(),
                    ptr::null(),
                    ptr::null_mut(),
                    ptr::null(),
                    flags,
                    &mut out_blob,
                )
            };
            if ok == 0 || out_blob.pbData.is_null() {
                if !out_blob.pbData.is_null() {
                    let _guard = LocalFreeGuard(out_blob.pbData);
                }
                return Err("CryptUnprotectData failed".into());
            }
            let _guard = LocalFreeGuard(out_blob.pbData);
            let slice =
                unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) };
            String::from_utf8(slice.to_vec()).map_err(|e| format!("Invalid UTF-8 secret: {e}"))
        }
    }
}

#[cfg(target_os = "macos")]
mod os_cipher {
    use super::SecretCipher;

    const SERVICE: &str = "com.kabronkline.deskbridge";

    impl SecretCipher for super::OsSecretCipher {
        fn is_available(&self) -> bool {
            true
        }

        fn encrypt(&self, key: &str, plain: &str) -> Result<String, String> {
            let entry =
                keyring::Entry::new(SERVICE, key).map_err(|e| format!("Keychain init: {e}"))?;
            entry
                .set_password(plain)
                .map_err(|e| format!("Keychain write: {e}"))?;
            Ok("keychain".to_string())
        }

        fn decrypt(&self, key: &str, encoded: &str) -> Result<String, String> {
            if encoded == "keychain" {
                let entry = keyring::Entry::new(SERVICE, key)
                    .map_err(|e| format!("Keychain init: {e}"))?;
                entry
                    .get_password()
                    .map_err(|e| format!("Keychain read: {e}"))
            } else {
                Err("Unknown macOS secret marker".into())
            }
        }

        fn delete(&self, key: &str) {
            if let Ok(entry) = keyring::Entry::new(SERVICE, key) {
                let _ = entry.delete_credential();
            }
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
mod os_cipher {
    use super::SecretCipher;

    impl SecretCipher for super::OsSecretCipher {
        fn is_available(&self) -> bool {
            false
        }

        fn encrypt(&self, _key: &str, _plain: &str) -> Result<String, String> {
            Err("Secret storage unavailable".into())
        }

        fn decrypt(&self, _key: &str, _encoded: &str) -> Result<String, String> {
            Err("Secret storage unavailable".into())
        }
    }
}

pub fn random_digits(len: usize) -> String {
    let mut rng = rand::thread_rng();
    let mut out = String::with_capacity(len);
    for i in 0..len {
        let min = if i == 0 { 1 } else { 0 };
        let digit = rng.gen_range(min..10);
        out.push(char::from_digit(digit, 10).unwrap_or('0'));
    }
    out
}

pub fn random_passcode() -> String {
    const CHARS: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut rng = rand::thread_rng();
    let mut out = String::with_capacity(8);
    for _ in 0..8 {
        let idx = rng.gen_range(0..CHARS.len());
        out.push(CHARS[idx] as char);
    }
    out
}

fn is_nine_digits(s: &str) -> bool {
    s.len() == 9 && s.bytes().all(|b| b.is_ascii_digit())
}

pub struct ConfigStore {
    inner: Mutex<FileConfigStore>,
}

impl ConfigStore {
    pub fn new(file_path: PathBuf) -> Self {
        Self {
            inner: Mutex::new(FileConfigStore::new(file_path, Box::new(OsSecretCipher::user()))),
        }
    }

    #[allow(dead_code)]
    pub fn new_machine(file_path: PathBuf) -> Self {
        Self {
            inner: Mutex::new(FileConfigStore::new(
                file_path,
                Box::new(OsSecretCipher::machine()),
            )),
        }
    }

    pub fn get(&self) -> DesktopConfig {
        self.inner.lock().expect("config lock").get()
    }

    #[allow(dead_code)]
    pub fn reload(&self) -> DesktopConfig {
        self.inner.lock().expect("config lock").reload()
    }

    pub fn update(&self, patch: ConfigPatch) -> DesktopConfig {
        self.inner.lock().expect("config lock").update(patch)
    }

    pub fn rotate_passcode(&self) -> DesktopConfig {
        self.inner.lock().expect("config lock").rotate_passcode()
    }

    pub fn save_session_psk(&self, code: &str, psk: &str) {
        self.inner
            .lock()
            .expect("config lock")
            .save_session_psk(code, psk);
    }

    pub fn remove_session_psk(&self, code: &str) {
        self.inner
            .lock()
            .expect("config lock")
            .remove_session_psk(code);
    }

    pub fn prune_session_psks(&self, keep_codes: &HashSet<String>) {
        self.inner
            .lock()
            .expect("config lock")
            .prune_session_psks(keep_codes);
    }

    #[allow(dead_code)]
    pub fn apply_seed(&self, seed: ServiceSeedPayload) -> DesktopConfig {
        self.update(ConfigPatch {
            server_url: Some(seed.server_url),
            device_id: Some(seed.device_id),
            passcode: Some(seed.passcode),
            unattended_enabled: Some(seed.unattended_enabled),
            technician_token: Some(seed.technician_token),
            preferences: Some(seed.preferences),
            legal_signing_key: (!seed.legal_signing_key.trim().is_empty())
                .then_some(seed.legal_signing_key),
            legal_consent: seed.legal_consent,
            session_psks: None,
        })
    }
}

pub fn app_data_dir() -> PathBuf {
    if let Ok(override_dir) = std::env::var("DESKBRIDGE_DATA_DIR") {
        let trimmed = override_dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    dirs::config_dir()
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")))
        .join("DeskBridge")
}

pub fn default_config_path() -> PathBuf {
    app_data_dir().join("config.json")
}

#[allow(dead_code)]
pub fn machine_data_dir() -> PathBuf {
    if cfg!(target_os = "windows") {
        let root = std::env::var("ProgramData")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| r"C:\ProgramData".to_string());
        PathBuf::from(root).join("DeskBridge")
    } else if cfg!(target_os = "macos") {
        PathBuf::from("/Library/Application Support/DeskBridge")
    } else {
        PathBuf::from("/etc/deskbridge")
    }
}

#[allow(dead_code)]
pub fn machine_secure_dir() -> PathBuf {
    machine_data_dir().join("secure")
}

#[allow(dead_code)]
pub fn machine_config_path() -> PathBuf {
    machine_secure_dir().join("config.json")
}

#[allow(dead_code)]
pub fn machine_status_path() -> PathBuf {
    machine_data_dir().join("status.json")
}

#[allow(dead_code)]
pub fn write_service_status_at(path: &Path, snap: &ServiceStatusSnapshot) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(snap) {
        let _ = write_private_file(path, json.as_bytes());
    }
}

#[allow(dead_code)]
pub fn read_service_status_at(path: &Path) -> Option<ServiceStatusSnapshot> {
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str::<ServiceStatusSnapshot>(&raw).ok()
}

#[allow(dead_code)]
pub fn write_service_status(snap: &ServiceStatusSnapshot) {
    write_service_status_at(&machine_status_path(), snap);
}

#[allow(dead_code)]
pub fn read_service_status() -> Option<ServiceStatusSnapshot> {
    read_service_status_at(&machine_status_path())
}

pub struct FileConfigStore {
    file_path: PathBuf,
    cipher: Box<dyn SecretCipher>,
    data: DesktopConfig,
}

impl FileConfigStore {
    pub fn new(file_path: PathBuf, cipher: Box<dyn SecretCipher>) -> Self {
        let mut store = Self {
            file_path,
            cipher,
            data: DesktopConfig {
                server_url: default_server_url(),
                device_id: random_digits(9),
                passcode: random_passcode(),
                unattended_enabled: false,
                technician_token: String::new(),
                preferences: DesktopPreferences::default(),
                legal_signing_key: crate::legal::generate_signing_key_b64(),
                legal_consent: None,
                session_psks: HashMap::new(),
            },
        };
        store.data = store.load();
        store
    }

    fn try_decrypt(&self, key: &str, encoded: Option<&str>) -> Option<String> {
        let enc = encoded?;
        if !self.cipher.is_available() {
            return None;
        }
        self.cipher.decrypt(key, enc).ok()
    }

    fn load(&mut self) -> DesktopConfig {
        let defaults = DesktopConfig {
            server_url: default_server_url(),
            device_id: random_digits(9),
            passcode: random_passcode(),
            unattended_enabled: false,
            technician_token: String::new(),
            preferences: DesktopPreferences::default(),
            legal_signing_key: crate::legal::generate_signing_key_b64(),
            legal_consent: None,
            session_psks: HashMap::new(),
        };

        if let Ok(raw) = fs::read_to_string(&self.file_path) {
            if let Ok(parsed) = serde_json::from_str::<DiskConfig>(&raw) {
                let decrypted_pass = self.try_decrypt("passcode", parsed.passcode_enc.as_deref());
                let decrypted_token =
                    self.try_decrypt("technicianToken", parsed.technician_token_enc.as_deref());
                let decrypted_legal_key =
                    self.try_decrypt("legalSigningKey", parsed.legal_signing_key_enc.as_deref());
                let decrypted_psks = self
                    .try_decrypt("sessionPsks", parsed.session_psks_enc.as_deref())
                    .and_then(|json| serde_json::from_str::<HashMap<String, String>>(&json).ok());

                let pass_decrypt_failed = parsed.passcode_enc.is_some()
                    && decrypted_pass.is_none()
                    && parsed.passcode.is_none();
                let tok_decrypt_failed = parsed.technician_token_enc.is_some()
                    && decrypted_token.is_none()
                    && parsed.technician_token.is_none();

                if pass_decrypt_failed || tok_decrypt_failed {
                    let bak_path = self.file_path.with_extension("json.bak");
                    let _ = fs::copy(&self.file_path, &bak_path);
                }

                let raw_pass = decrypted_pass.or_else(|| parsed.passcode.clone());
                let raw_token = decrypted_token
                    .or_else(|| parsed.technician_token.clone())
                    .unwrap_or_default();
                let raw_legal_key = decrypted_legal_key
                    .or_else(|| parsed.legal_signing_key.clone())
                    .filter(|k| crate::legal::is_valid_signing_key_b64(k));
                let missing_legal_key = raw_legal_key.is_none();
                let legal_signing_key = raw_legal_key.unwrap_or_else(|| defaults.legal_signing_key.clone());

                let device_id = parsed
                    .device_id
                    .as_deref()
                    .filter(|id| is_nine_digits(id))
                    .map(str::to_string)
                    .unwrap_or_else(|| defaults.device_id.clone());

                let passcode = raw_pass
                    .filter(|p| p.len() >= 4)
                    .unwrap_or_else(|| defaults.passcode.clone());

                let mut prefs = parsed.preferences.unwrap_or_default();
                prefs.sanitize();

                let raw_session_psks = decrypted_psks
                    .or_else(|| parsed.session_psks.clone())
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|(code, psk)| {
                        let clean = crate::protocol::normalize_session_code(&code);
                        let trimmed = psk.trim().to_string();
                        (crate::protocol::is_valid_session_code(&clean)
                            && crate::e2ee::is_valid_session_psk(Some(&trimmed)))
                        .then_some((clean, trimmed))
                    })
                    .collect::<HashMap<_, _>>();

                let merged = DesktopConfig {
                    server_url: parsed
                        .server_url
                        .filter(|u| !u.trim().is_empty())
                        .unwrap_or_else(|| defaults.server_url.clone()),
                    device_id,
                    passcode,
                    unattended_enabled: parsed.unattended_enabled.unwrap_or(false),
                    technician_token: raw_token,
                    preferences: prefs,
                    legal_signing_key,
                    legal_consent: parsed.legal_consent,
                    session_psks: raw_session_psks,
                };

                let has_plaintext = parsed.passcode.is_some()
                    || parsed
                        .technician_token
                        .as_ref()
                        .map(|t| !t.is_empty())
                        .unwrap_or(false)
                    || parsed.legal_signing_key.is_some()
                    || parsed
                        .session_psks
                        .as_ref()
                        .map(|m| !m.is_empty())
                        .unwrap_or(false);
                let needs_enc = self.cipher.is_available()
                    && (has_plaintext
                        || missing_legal_key
                        || parsed.passcode_enc.is_none()
                        || parsed.legal_signing_key_enc.is_none()
                        || pass_decrypt_failed
                        || (!merged.technician_token.is_empty()
                            && parsed.technician_token_enc.is_none())
                        || (!merged.session_psks.is_empty()
                            && parsed.session_psks_enc.is_none()));

                if needs_enc {
                    self.save_data(&merged);
                }
                return merged;
            }
        }

        self.save_data(&defaults);
        defaults
    }

    fn save_data(&self, cfg: &DesktopConfig) {
        if let Some(parent) = self.file_path.parent() {
            let _ = fs::create_dir_all(parent);
        }

        let mut disk = DiskConfig {
            server_url: Some(cfg.server_url.clone()),
            device_id: Some(cfg.device_id.clone()),
            unattended_enabled: Some(cfg.unattended_enabled),
            preferences: Some(cfg.preferences.clone()),
            legal_consent: cfg.legal_consent.clone(),
            ..Default::default()
        };

        let mut encrypted_ok = false;
        if self.cipher.is_available() {
            if let Ok(pass_enc) = self.cipher.encrypt("passcode", &cfg.passcode) {
                disk.passcode_enc = Some(pass_enc);
                let tok_ok = if cfg.technician_token.is_empty() {
                    self.cipher.delete("technicianToken");
                    true
                } else if let Ok(tok_enc) =
                    self.cipher.encrypt("technicianToken", &cfg.technician_token)
                {
                    disk.technician_token_enc = Some(tok_enc);
                    true
                } else {
                    false
                };
                let legal_ok = if cfg.legal_signing_key.is_empty() {
                    true
                } else if let Ok(lk_enc) =
                    self.cipher.encrypt("legalSigningKey", &cfg.legal_signing_key)
                {
                    disk.legal_signing_key_enc = Some(lk_enc);
                    true
                } else {
                    false
                };
                let psks_ok = if cfg.session_psks.is_empty() {
                    self.cipher.delete("sessionPsks");
                    true
                } else if let Ok(psks_json) = serde_json::to_string(&cfg.session_psks) {
                    if let Ok(psks_enc) = self.cipher.encrypt("sessionPsks", &psks_json) {
                        disk.session_psks_enc = Some(psks_enc);
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };
                if tok_ok && legal_ok && psks_ok {
                    encrypted_ok = true;
                } else {
                    disk.passcode_enc = None;
                    disk.technician_token_enc = None;
                    disk.legal_signing_key_enc = None;
                    disk.session_psks_enc = None;
                }
            }
        }

        if !encrypted_ok {
            eprintln!(
                "DeskBridge OS secret storage unavailable; falling back to plaintext config storage."
            );
            disk.passcode = Some(cfg.passcode.clone());
            if !cfg.technician_token.is_empty() {
                disk.technician_token = Some(cfg.technician_token.clone());
            }
            if !cfg.legal_signing_key.is_empty() {
                disk.legal_signing_key = Some(cfg.legal_signing_key.clone());
            }
            if !cfg.session_psks.is_empty() {
                disk.session_psks = Some(cfg.session_psks.clone());
            }
        }

        if let Ok(json) = serde_json::to_string_pretty(&disk) {
            let _ = write_private_file(&self.file_path, json.as_bytes());
        }
    }

    pub fn get(&self) -> DesktopConfig {
        self.data.clone()
    }

    #[allow(dead_code)]
    pub fn reload(&mut self) -> DesktopConfig {
        self.data = self.load();
        self.data.clone()
    }

    pub fn update(&mut self, patch: ConfigPatch) -> DesktopConfig {
        if let Some(url) = patch.server_url {
            if !url.trim().is_empty() {
                self.data.server_url = url;
            }
        }
        if let Some(device_id) = patch.device_id {
            if is_nine_digits(&device_id) {
                self.data.device_id = device_id;
            }
        }
        if let Some(passcode) = patch.passcode {
            if passcode.len() >= 4 {
                self.data.passcode = passcode;
            }
        }
        if let Some(unattended) = patch.unattended_enabled {
            self.data.unattended_enabled = unattended;
        }
        if let Some(token) = patch.technician_token {
            if token.trim().is_empty() {
                self.data.session_psks.clear();
            }
            self.data.technician_token = token;
        }
        if let Some(mut prefs) = patch.preferences {
            prefs.sanitize();
            self.data.preferences = prefs;
        }
        if let Some(key) = patch.legal_signing_key {
            if !key.trim().is_empty() {
                self.data.legal_signing_key = key;
            }
        }
        if let Some(consent) = patch.legal_consent {
            self.data.legal_consent = Some(consent);
        }
        if let Some(psks) = patch.session_psks {
            self.data.session_psks = psks
                .into_iter()
                .filter_map(|(c, k)| {
                    let clean = crate::protocol::normalize_session_code(&c);
                    let trimmed = k.trim().to_string();
                    (crate::protocol::is_valid_session_code(&clean)
                        && crate::e2ee::is_valid_session_psk(Some(&trimmed)))
                    .then_some((clean, trimmed))
                })
                .collect();
        }
        self.save_data(&self.data);
        self.data.clone()
    }

    pub fn save_session_psk(&mut self, code: &str, psk: &str) {
        let clean = crate::protocol::normalize_session_code(code);
        let trimmed = psk.trim().to_string();
        if !crate::protocol::is_valid_session_code(&clean)
            || !crate::e2ee::is_valid_session_psk(Some(&trimmed))
        {
            return;
        }
        if self.data.session_psks.get(&clean).map(|s| s.as_str()) == Some(trimmed.as_str()) {
            return;
        }
        if !self.data.session_psks.contains_key(&clean) && self.data.session_psks.len() >= 64 {
            if let Some(oldest) = self.data.session_psks.keys().next().cloned() {
                self.data.session_psks.remove(&oldest);
            }
        }
        self.data.session_psks.insert(clean, trimmed);
        self.save_data(&self.data);
    }

    pub fn remove_session_psk(&mut self, code: &str) {
        let clean = crate::protocol::normalize_session_code(code);
        if self.data.session_psks.remove(&clean).is_some() {
            self.save_data(&self.data);
        }
    }

    pub fn prune_session_psks(&mut self, keep_codes: &HashSet<String>) {
        let before = self.data.session_psks.len();
        self.data
            .session_psks
            .retain(|code, _| keep_codes.contains(code));
        if self.data.session_psks.len() != before {
            self.save_data(&self.data);
        }
    }

    pub fn rotate_passcode(&mut self) -> DesktopConfig {
        self.update(ConfigPatch {
            passcode: Some(random_passcode()),
            ..Default::default()
        })
    }
}

fn write_private_file(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config.json");
    let tmp_path = path.with_file_name(format!(".{file_name}.tmp.{}", std::process::id()));

    let write_res: std::io::Result<()> = (|| {
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            let mut f = fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp_path)?;
            f.write_all(data)?;
            f.sync_all()?;
        }
        #[cfg(not(unix))]
        {
            let mut f = fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&tmp_path)?;
            f.write_all(data)?;
            f.sync_all()?;
        }
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct MockCipher {
        available: bool,
    }

    impl SecretCipher for MockCipher {
        fn is_available(&self) -> bool {
            self.available
        }

        fn encrypt(&self, _key: &str, plain: &str) -> Result<String, String> {
            Ok(format!("enc:{}", B64.encode(plain.as_bytes())))
        }

        fn decrypt(&self, _key: &str, encoded: &str) -> Result<String, String> {
            let b64 = encoded
                .strip_prefix("enc:")
                .ok_or_else(|| "Invalid ciphertext".to_string())?;
            let bytes = B64.decode(b64).map_err(|e| e.to_string())?;
            String::from_utf8(bytes).map_err(|e| e.to_string())
        }
    }

    fn temp_cfg_path(name: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(1);
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir()
            .join(format!("deskbridge-cfg-test-{nanos}-{seq}"))
            .join(name)
    }

    #[test]
    fn encrypts_and_reloads_secrets() {
        let path = temp_cfg_path("cfg1.json");
        let mut store = FileConfigStore::new(path.clone(), Box::new(MockCipher { available: true }));
        let initial = store.get();
        assert!(is_nine_digits(&initial.device_id));
        assert_eq!(initial.passcode.len(), 8);

        store.update(ConfigPatch {
            technician_token: Some("tok-secret-abc".into()),
            unattended_enabled: Some(true),
            ..Default::default()
        });

        let raw = fs::read_to_string(&path).unwrap();
        assert!(!raw.contains(&initial.passcode));
        assert!(!raw.contains("tok-secret-abc"));
        let disk: DiskConfig = serde_json::from_str(&raw).unwrap();
        assert!(disk.passcode.is_none());
        assert!(disk.technician_token.is_none());
        assert!(disk.passcode_enc.as_deref().unwrap().starts_with("enc:"));
        assert!(disk
            .technician_token_enc
            .as_deref()
            .unwrap()
            .starts_with("enc:"));

        let reloaded = FileConfigStore::new(path.clone(), Box::new(MockCipher { available: true }));
        assert_eq!(reloaded.get().passcode, initial.passcode);
        assert_eq!(reloaded.get().technician_token, "tok-secret-abc");
        assert!(reloaded.get().unattended_enabled);

        if let Some(dir) = path.parent() {
            let _ = fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn migrates_legacy_plaintext_config() {
        let path = temp_cfg_path("cfg2.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r#"{
                "serverUrl": "https://support.kabronkline.com",
                "deviceId": "419802351",
                "passcode": "LEGACY99",
                "unattendedEnabled": true,
                "technicianToken": "legacy-token-xyz"
            }"#,
        )
        .unwrap();

        let store = FileConfigStore::new(path.clone(), Box::new(MockCipher { available: true }));
        assert_eq!(store.get().device_id, "419802351");
        assert_eq!(store.get().passcode, "LEGACY99");
        assert_eq!(store.get().technician_token, "legacy-token-xyz");

        let raw = fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("LEGACY99"));
        assert!(!raw.contains("legacy-token-xyz"));

        if let Some(dir) = path.parent() {
            let _ = fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn rotates_passcode_and_supports_plaintext_fallback() {
        let path = temp_cfg_path("cfg3.json");
        let mut store = FileConfigStore::new(path.clone(), Box::new(MockCipher { available: true }));
        let old = store.get().passcode;
        let rotated = store.rotate_passcode();
        assert_ne!(rotated.passcode, old);

        let fallback_path = temp_cfg_path("cfg4.json");
        let mut fallback = FileConfigStore::new(
            fallback_path.clone(),
            Box::new(MockCipher { available: false }),
        );
        fallback.update(ConfigPatch {
            technician_token: Some("plain-dev-tok".into()),
            ..Default::default()
        });
        let raw = fs::read_to_string(&fallback_path).unwrap();
        assert!(raw.contains("plain-dev-tok"));

        if let Some(dir) = path.parent() {
            let _ = fs::remove_dir_all(dir);
        }
        if let Some(dir) = fallback_path.parent() {
            let _ = fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn preserves_backup_when_secret_decryption_fails() {
        let path = temp_cfg_path("cfg-bak.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r#"{
                "serverUrl": "https://support.kabronkline.com",
                "deviceId": "419802351",
                "passcodeEnc": "corrupt-ciphertext",
                "unattendedEnabled": true
            }"#,
        )
        .unwrap();

        let store = FileConfigStore::new(path.clone(), Box::new(MockCipher { available: true }));
        assert_eq!(store.get().device_id, "419802351");
        let bak_path = path.with_extension("json.bak");
        assert!(bak_path.exists());
        let bak_raw = fs::read_to_string(&bak_path).unwrap();
        assert!(bak_raw.contains("corrupt-ciphertext"));

        if let Some(dir) = path.parent() {
            let _ = fs::remove_dir_all(dir);
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn real_windows_dpapi_encrypts_and_decrypts_round_trip() {
        let path = temp_cfg_path("cfg-dpapi.json");
        let mut store = FileConfigStore::new(path.clone(), Box::new(OsSecretCipher::user()));
        store.update(ConfigPatch {
            technician_token: Some("dpapi-test-tok-123".into()),
            passcode: Some("WINPASS9".into()),
            ..Default::default()
        });
        let raw = fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("WINPASS9"));
        assert!(!raw.contains("dpapi-test-tok-123"));

        let reloaded = FileConfigStore::new(path.clone(), Box::new(OsSecretCipher::user()));
        assert_eq!(reloaded.get().passcode, "WINPASS9");
        assert_eq!(reloaded.get().technician_token, "dpapi-test-tok-123");

        if let Some(dir) = path.parent() {
            let _ = fs::remove_dir_all(dir);
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn real_windows_machine_dpapi_encrypts_and_decrypts_round_trip() {
        let path = temp_cfg_path("cfg-machine-dpapi.json");
        let mut store = FileConfigStore::new(path.clone(), Box::new(OsSecretCipher::machine()));
        store.update(ConfigPatch {
            technician_token: Some("machine-tok-456".into()),
            passcode: Some("MACHPASS8".into()),
            unattended_enabled: Some(true),
            ..Default::default()
        });
        let raw = fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("MACHPASS8"));
        assert!(!raw.contains("machine-tok-456"));

        let reloaded = FileConfigStore::new(path.clone(), Box::new(OsSecretCipher::machine()));
        assert_eq!(reloaded.get().passcode, "MACHPASS8");
        assert_eq!(reloaded.get().technician_token, "machine-tok-456");
        assert!(reloaded.get().unattended_enabled);

        if let Some(dir) = path.parent() {
            let _ = fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn service_status_snapshot_round_trip() {
        let path = temp_cfg_path("service-status.json");
        let snap = ServiceStatusSnapshot {
            device_id: "504004505".into(),
            online: true,
            active_phase: "Idle".into(),
            console_session_id: 1,
            active_desktop: "Winlogon".into(),
            version: "1.5.0".into(),
            updated_at_ms: 1797542000000,
        };
        write_service_status_at(&path, &snap);
        let loaded = read_service_status_at(&path).expect("status snapshot should load");
        assert_eq!(loaded, snap);

        if let Some(dir) = path.parent() {
            let _ = fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn loads_legacy_config_without_preferences_and_round_trips_sanitized_prefs() {
        let path = temp_cfg_path("cfg-prefs.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r#"{
                "serverUrl": "https://support.kabronkline.com",
                "deviceId": "419802351",
                "passcode": "LEGACY99",
                "unattendedEnabled": false
            }"#,
        )
        .unwrap();

        let mut store = FileConfigStore::new(path.clone(), Box::new(MockCipher { available: true }));
        let loaded = store.get();
        assert_eq!(loaded.preferences, DesktopPreferences::default());
        assert!(loaded.preferences.general.show_session_hud);
        assert_eq!(loaded.preferences.display.max_fps, 24);
        assert_eq!(loaded.preferences.file_sharing.max_upload_mb, 2048);

        let mut custom = DesktopPreferences::default();
        custom.general.close_to_tray = true;
        custom.display.default_quality = "bogus".into();
        custom.display.max_fps = 999;
        custom.display.capture_backend = "gdi".into();
        custom.input.scroll_speed_pct = 5;
        custom.input.invert_scroll = true;
        custom.input.default_permissions.remote_terminal = false;
        custom.file_sharing.restrict_to_mounts = true;
        custom.file_sharing.max_upload_mb = 50000;
        custom.file_sharing.mounts = vec![
            FileShareMount {
                id: "".into(),
                label: "   ".into(),
                path: r"  \\NAS\Public  ".into(),
                read_only: true,
                enabled: true,
            },
            FileShareMount {
                id: "m-empty".into(),
                label: "Skip".into(),
                path: "   ".into(),
                read_only: false,
                enabled: true,
            },
        ];
        custom.security.require_security_key = true;
        custom.security.session_idle_pause_mins = 999;
        custom.network.transport_mode = "bogus-mode".into();

        let updated = store.update(ConfigPatch {
            preferences: Some(custom),
            ..Default::default()
        });
        assert!(updated.preferences.general.close_to_tray);
        assert_eq!(updated.preferences.display.default_quality, "auto");
        assert_eq!(updated.preferences.display.max_fps, 30);
        assert_eq!(updated.preferences.display.capture_backend, "gdi");
        assert_eq!(updated.preferences.input.scroll_speed_pct, 25);
        assert!(updated.preferences.input.invert_scroll);
        assert!(!updated.preferences.input.default_permissions.remote_terminal);
        assert_eq!(updated.preferences.file_sharing.max_upload_mb, 2048);
        assert_eq!(updated.preferences.file_sharing.mounts.len(), 1);
        assert_eq!(updated.preferences.file_sharing.mounts[0].path, r"\\NAS\Public");
        assert_eq!(updated.preferences.file_sharing.mounts[0].label, "Mount 1");
        assert_eq!(updated.preferences.security.session_idle_pause_mins, 120);
        assert_eq!(updated.preferences.network.transport_mode, "auto");

        let mut relay_prefs = updated.preferences.clone();
        relay_prefs.network.transport_mode = "relay".into();
        let relay_saved = store.update(ConfigPatch {
            preferences: Some(relay_prefs),
            ..Default::default()
        });
        assert_eq!(relay_saved.preferences.network.transport_mode, "relay");

        let reloaded = FileConfigStore::new(path.clone(), Box::new(MockCipher { available: true }));
        assert_eq!(reloaded.get().preferences, relay_saved.preferences);

        if let Some(dir) = path.parent() {
            let _ = fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn startup_tab_defaults_to_guest_and_sanitizes_values() {
        let mut prefs = DesktopPreferences::default();
        assert_eq!(prefs.general.startup_tab, "guest");

        prefs.general.startup_tab = "  Technician ".into();
        prefs.sanitize();
        assert_eq!(prefs.general.startup_tab, "technician");

        prefs.general.startup_tab = "invalid-tab".into();
        prefs.sanitize();
        assert_eq!(prefs.general.startup_tab, "guest");
    }

    #[test]
    fn resolve_default_server_url_accepts_https_override_and_rejects_unsafe_values() {
        assert_eq!(
            resolve_default_server_url(Some(" https://support.example.com/ ")),
            "https://support.example.com"
        );
        assert_eq!(
            resolve_default_server_url(Some("http://127.0.0.1:8787/")),
            "http://127.0.0.1:8787"
        );
        assert_eq!(
            resolve_default_server_url(Some("http://insecure.example.com")),
            FALLBACK_SERVER_URL
        );
        assert_eq!(resolve_default_server_url(Some("")), FALLBACK_SERVER_URL);
        assert_eq!(resolve_default_server_url(None), FALLBACK_SERVER_URL);
    }

    #[test]
    fn persists_and_prunes_encrypted_session_psks_across_restarts() {
        let path = temp_cfg_path("cfg-psks.json");
        let psk1 = crate::e2ee::generate_session_psk();
        let psk2 = crate::e2ee::generate_session_psk();

        {
            let mut store =
                FileConfigStore::new(path.clone(), Box::new(MockCipher { available: true }));
            store.save_session_psk("522-665", &psk1);
            store.save_session_psk("123456", &psk2);
            store.save_session_psk("bad", &psk1);
            store.save_session_psk("999999", "too-short");
            let cfg = store.get();
            assert_eq!(cfg.session_psks.get("522665").map(String::as_str), Some(psk1.as_str()));
            assert_eq!(cfg.session_psks.get("123456").map(String::as_str), Some(psk2.as_str()));
            assert_eq!(cfg.session_psks.len(), 2);
        }

        // Raw file must store sessionPsksEnc, never plaintext PSK
        let raw = fs::read_to_string(&path).unwrap();
        assert!(raw.contains("sessionPsksEnc"));
        assert!(!raw.contains(&psk1));

        // Reloading simulates closing and reopening DeskBridge
        let mut reloaded =
            FileConfigStore::new(path.clone(), Box::new(MockCipher { available: true }));
        assert_eq!(
            reloaded.get().session_psks.get("522665").map(String::as_str),
            Some(psk1.as_str())
        );

        let keep: HashSet<String> = ["522665".to_string()].into_iter().collect();
        reloaded.prune_session_psks(&keep);
        assert_eq!(reloaded.get().session_psks.len(), 1);
        assert!(reloaded.get().session_psks.contains_key("522665"));

        reloaded.remove_session_psk("522-665");
        assert!(reloaded.get().session_psks.is_empty());

        if let Some(dir) = path.parent() {
            let _ = fs::remove_dir_all(dir);
        }
    }
}
