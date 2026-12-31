use crate::capture::DisplayInfo;
use crate::config::{ConfigPatch, ConfigStore};
use crate::e2ee::{
    derive_unattended_auth_secret, derive_unattended_e2ee_psk, generate_session_psk,
    initial_epoch_seed, is_valid_session_psk, E2eeErrorCode, E2eePeerSession, E2eeVerifiedState,
};
use crate::errors::{
    classify_server_message, classify_ws_connect_error, write_crash_log, AppError,
};
use crate::files::{sanitize_filename, FileEntry, ShortcutEntry};
use crate::p2p::{spawn_p2p_answerer, P2pEvent, P2pHandle, TransportPath};
use crate::protocol::{
    format_session_code, is_valid_session_code, normalize_session_code, AnnotationStroke,
    ChatMessage, CursorBitmap, GuestInfo, IceServerConfig, RelayTile, SessionPermissions,
    TechnicianProfile, WireMessage,
};
use crate::session::{is_signaling_msg, now_ms, to_ws_origin, AppEvent};
use crate::system::SystemTelemetry;
use crate::tech_mcp::{
    spawn_mcp_rpc_handler, AiActivityEntry, AiCopilotMode, PendingAiApproval, RpcWaiters,
};
use crate::win_uac::DesktopStateSnapshot;
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use futures_util::{SinkExt, StreamExt};
use image::imageops::FilterType;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, watch};
use tokio::time::timeout;
use tokio_tungstenite::{
    connect_async_tls_with_config,
    tungstenite::{client::IntoClientRequest, Message},
};
use winit::event_loop::EventLoopProxy;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TechSessionPhase {
    Idle,
    Connecting,
    WaitingForGuest,
    PendingConsent,
    Active,
    Paused,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)]
pub struct TechnicianTurnStatus {
    #[serde(default)]
    pub configured: bool,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub cloudflare_account_id: Option<String>,
    #[serde(default)]
    pub cloudflare_account_name: Option<String>,
    #[serde(default)]
    pub turn_key_id: Option<String>,
    #[serde(default)]
    pub turn_key_name: Option<String>,
    #[serde(default)]
    pub oauth_available: bool,
    #[serde(default)]
    pub scoped_token_template_url: String,
    #[serde(default)]
    pub oauth_authorize_url: Option<String>,
    #[serde(default)]
    pub updated_at: Option<u64>,
    #[serde(default)]
    pub last_verified_at: Option<u64>,
    #[serde(default)]
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)]
pub struct RelayConstraints {
    #[serde(default)]
    pub max_bitrate_bps: u64,
    #[serde(default)]
    pub fair_use_bytes_per_minute: u64,
    #[serde(default)]
    pub lease_seconds: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)]
pub struct TechnicianRelayStatus {
    #[serde(default)]
    pub is_admin: bool,
    #[serde(default)]
    pub preferred_mode: String,
    #[serde(default)]
    pub effective_mode: String,
    #[serde(default)]
    pub ready: bool,
    #[serde(default)]
    pub direct_p2p_free: bool,
    #[serde(default)]
    pub admin_relay_configured: bool,
    #[serde(default)]
    pub admin_relay_source: String,
    #[serde(default)]
    pub admin_relay_key_id: Option<String>,
    #[serde(default)]
    pub relay_constraints: RelayConstraints,
    #[serde(default)]
    pub turn_status: TechnicianTurnStatus,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)]
pub struct AdminTechnicianSummary {
    pub email: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub is_admin: bool,
    #[serde(default)]
    pub preferred_mode: String,
    #[serde(default)]
    pub effective_mode: String,
    #[serde(default)]
    pub turn_linked: bool,
    #[serde(default)]
    pub login_count: u64,
    #[serde(default)]
    pub last_seen_at: u64,
    #[serde(default)]
    pub last_ip: Option<String>,
    #[serde(default)]
    pub latest_consent_version: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)]
pub struct AdminExternalIdGuard {
    #[serde(default)]
    pub allowed: bool,
    #[serde(default)]
    pub month_ym: String,
    #[serde(default)]
    pub current_mau: u64,
    #[serde(default)]
    pub max_mau: u64,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub paused_until_month: Option<String>,
    #[serde(default)]
    pub paused_reason: Option<String>,
    #[serde(default)]
    pub paused_at: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)]
pub struct AuthorizedTechnicianEntry {
    pub email: String,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub added_by_email: String,
    #[serde(default)]
    pub created_at: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)]
pub struct AdminOverviewStats {
    #[serde(default)]
    pub admin_emails: Vec<String>,
    #[serde(default)]
    pub sessions_total: u64,
    #[serde(default)]
    pub sessions_active: u64,
    #[serde(default)]
    pub devices_total: u64,
    #[serde(default)]
    pub devices_online: u64,
    #[serde(default)]
    pub technician_count: u64,
    #[serde(default)]
    pub admin_relay_configured: bool,
    #[serde(default)]
    pub admin_relay_source: String,
    #[serde(default)]
    pub admin_relay_key_id: Option<String>,
    #[serde(default)]
    pub external_id_guard: Option<AdminExternalIdGuard>,
    #[serde(default)]
    pub technicians: Vec<AdminTechnicianSummary>,
    #[serde(default)]
    pub authorized_technicians: Vec<AuthorizedTechnicianEntry>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudflareAccountSummary {
    pub id: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TechHistoryPolicy {
    #[serde(default = "default_retention_days")]
    pub retention_days: u32,
    #[serde(default)]
    pub metadata_only: bool,
}

fn default_retention_days() -> u32 {
    365
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthGrantSummary {
    pub id: String,
    #[serde(default)]
    pub client_name: String,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default)]
    pub last_used_at: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthClientSummary {
    pub client_id: String,
    #[serde(default)]
    pub client_name: String,
    #[serde(default)]
    pub redirect_uris: Vec<String>,
    #[serde(default)]
    pub token_endpoint_auth_method: String,
    #[serde(default)]
    pub created_at: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthClientEndpoints {
    #[serde(default)]
    pub mcp_url: String,
    #[serde(default)]
    pub authorization_url: String,
    #[serde(default)]
    pub token_url: String,
    #[serde(default)]
    pub scope: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedOAuthClientResult {
    pub client: OAuthClientSummary,
    pub client_secret: String,
    pub endpoints: OAuthClientEndpoints,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiTokenSummary {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub token_prefix: String,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default)]
    pub last_used_at: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct McpHealthResult {
    pub ok: bool,
    pub tool_count: Option<usize>,
    pub message: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TechLegalInfo {
    #[serde(default)]
    pub accepted: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TechDeviceSummary {
    pub device_id: String,
    pub name: String,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub os_version: String,
    #[serde(default)]
    pub hostname: String,
    #[serde(default)]
    pub online: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TechSessionSummary {
    pub code: String,
    #[serde(default)]
    pub formatted_code: String,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub guest_hostname: Option<String>,
    #[serde(default)]
    pub device_id: Option<String>,
    #[serde(default)]
    pub unattended: bool,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default)]
    pub active_at: Option<u64>,
    #[serde(default)]
    pub ended_at: Option<u64>,
    #[serde(default)]
    pub expires_at: Option<u64>,
    #[serde(default)]
    pub end_reason: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TechTransferItem {
    pub transfer_id: String,
    pub file_name: String,
    pub direction: String,
    pub progress_pct: u8,
    pub status: String,
    pub detail: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TechTermEntry {
    pub id: String,
    pub command: String,
    pub cwd: String,
    pub shell: Option<String>,
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
    pub running: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteCursorState {
    pub visible: bool,
    pub kind: String,
    pub bitmap: Option<CursorBitmap>,
}

#[derive(Debug, Clone)]
pub struct TechState {
    pub loading_account: bool,
    pub busy_action: bool,
    pub authenticated: bool,
    pub profile: Option<TechnicianProfile>,
    pub relay_status: Option<TechnicianRelayStatus>,
    pub relay_busy: bool,
    pub admin_stats: Option<AdminOverviewStats>,
    pub admin_busy: bool,
    pub admin_error: Option<String>,
    pub turn_status: Option<TechnicianTurnStatus>,
    pub turn_busy: bool,
    pub turn_accounts: Vec<CloudflareAccountSummary>,
    pub turn_requires_setup_banner: bool,
    pub legal: Option<TechLegalInfo>,
    pub sessions: Vec<TechSessionSummary>,
    pub history_sessions: Vec<TechSessionSummary>,
    pub history_policy: Option<TechHistoryPolicy>,
    pub history_next_cursor: Option<u64>,
    pub history_loading: bool,
    pub history_query: String,
    pub devices: Vec<TechDeviceSummary>,
    pub devices_total_count: usize,
    pub devices_online_count: usize,
    pub session_psks: HashMap<String, String>,
    pub status_banner: Option<String>,

    // AI Harness & MCP Setup
    pub oauth_grants: Vec<OAuthGrantSummary>,
    pub oauth_clients: Vec<OAuthClientSummary>,
    pub revealed_oauth_client: Option<CreatedOAuthClientResult>,
    pub api_tokens: Vec<ApiTokenSummary>,
    pub revealed_api_token: Option<(String, String)>,
    pub mcp_health: Option<McpHealthResult>,
    pub mcp_loading: bool,

    // Live viewer state
    pub last_created_code: Option<String>,
    pub phase: TechSessionPhase,
    pub active_code: String,
    pub active_psk: Option<String>,
    pub session_note: Option<String>,
    pub join_url: String,
    pub ws_connected: bool,
    pub e2ee_verified: Option<E2eeVerifiedState>,
    pub e2ee_confirmed: bool,
    pub e2ee_mismatch: Option<String>,
    pub guest_info: Option<GuestInfo>,
    pub desktop_state: Option<DesktopStateSnapshot>,
    pub uac_action_busy: bool,
    pub permissions: SessionPermissions,
    pub displays: Vec<DisplayInfo>,
    pub active_display_id: String,
    pub quality: String,
    pub transport_path: TransportPath,
    pub rtt_ms: Option<u64>,
    pub fps: u32,
    pub input_locked: bool,
    pub remote_cursor: Option<RemoteCursorState>,
    pub active_error: Option<AppError>,
    pub last_notice: Option<String>,
    pub last_notice_is_warning: bool,

    // AI Co-Pilot & MCP RPC Bridge (Live Session)
    pub ai_mode: AiCopilotMode,
    pub pending_ai_approvals: Vec<PendingAiApproval>,
    pub ai_entries: Vec<AiActivityEntry>,
    pub local_strokes: Vec<AnnotationStroke>,
    pub user_data_scan_text: Option<String>,
    pub user_data_scanning: bool,

    // Collaboration & Tools
    pub chat_messages: Vec<ChatMessage>,
    pub unread_chat: u32,
    pub fs_path: String,
    pub fs_parent: Option<String>,
    pub fs_shortcuts: Vec<ShortcutEntry>,
    pub fs_entries: Vec<FileEntry>,
    pub fs_loading: bool,
    pub fs_error: Option<String>,
    pub transfers: Vec<TechTransferItem>,
    pub telemetry: Option<SystemTelemetry>,
    pub telemetry_loading: bool,
    pub term_entries: Vec<TechTermEntry>,
    pub term_cwd: String,
}

impl Default for TechState {
    fn default() -> Self {
        Self {
            loading_account: false,
            busy_action: false,
            authenticated: false,
            profile: None,
            relay_status: None,
            relay_busy: false,
            admin_stats: None,
            admin_busy: false,
            admin_error: None,
            turn_status: None,
            turn_busy: false,
            turn_accounts: Vec::new(),
            turn_requires_setup_banner: false,
            legal: None,
            sessions: Vec::new(),
            history_sessions: Vec::new(),
            history_policy: None,
            history_next_cursor: None,
            history_loading: false,
            history_query: String::new(),
            devices: Vec::new(),
            devices_total_count: 0,
            devices_online_count: 0,
            session_psks: HashMap::new(),
            status_banner: None,
            oauth_grants: Vec::new(),
            oauth_clients: Vec::new(),
            revealed_oauth_client: None,
            api_tokens: Vec::new(),
            revealed_api_token: None,
            mcp_health: None,
            mcp_loading: false,
            last_created_code: None,
            phase: TechSessionPhase::Idle,
            active_code: String::new(),
            active_psk: None,
            session_note: None,
            join_url: String::new(),
            ws_connected: false,
            e2ee_verified: None,
            e2ee_confirmed: false,
            e2ee_mismatch: None,
            guest_info: None,
            desktop_state: None,
            uac_action_busy: false,
            permissions: SessionPermissions::default(),
            displays: Vec::new(),
            active_display_id: String::new(),
            quality: "auto".to_string(),
            transport_path: TransportPath::CloudflareRelay,
            rtt_ms: None,
            fps: 0,
            input_locked: false,
            remote_cursor: None,
            active_error: None,
            last_notice: None,
            last_notice_is_warning: false,
            ai_mode: AiCopilotMode::ApproveWrites,
            pending_ai_approvals: Vec::new(),
            ai_entries: Vec::new(),
            local_strokes: Vec::new(),
            user_data_scan_text: None,
            user_data_scanning: false,
            chat_messages: Vec::new(),
            unread_chat: 0,
            fs_path: String::new(),
            fs_parent: None,
            fs_shortcuts: Vec::new(),
            fs_entries: Vec::new(),
            fs_loading: false,
            fs_error: None,
            transfers: Vec::new(),
            telemetry: None,
            telemetry_loading: false,
            term_entries: Vec::new(),
            term_cwd: String::new(),
        }
    }
}

#[derive(Default)]
pub struct TechCanvasBuffer {
    pub width: u32,
    pub height: u32,
    pub native_width: u32,
    pub native_height: u32,
    pub hdr: bool,
    pub has_keyframe: bool,
    pub rgba: Vec<u8>,
    pub generation: u64,
}

impl TechCanvasBuffer {
    pub fn clear(&mut self) {
        self.width = 0;
        self.height = 0;
        self.native_width = 0;
        self.native_height = 0;
        self.hdr = false;
        self.has_keyframe = false;
        self.rgba.clear();
        self.generation = self.generation.wrapping_add(1);
    }
}

fn ensure_canvas_dimensions(buf: &mut TechCanvasBuffer, new_w: u32, new_h: u32) {
    if new_w == 0 || new_h == 0 {
        return;
    }
    if buf.width == new_w && buf.height == new_h && buf.rgba.len() == (new_w as usize) * (new_h as usize) * 4 {
        return;
    }
    let old_w = buf.width;
    let old_h = buf.height;
    let expected_old = (old_w as usize) * (old_h as usize) * 4;
    if old_w > 0 && old_h > 0 && buf.rgba.len() == expected_old {
        if let Some(prev_img) = image::RgbaImage::from_raw(old_w, old_h, std::mem::take(&mut buf.rgba)) {
            let scaled = image::imageops::resize(&prev_img, new_w, new_h, FilterType::Triangle);
            buf.rgba = scaled.into_raw();
            buf.width = new_w;
            buf.height = new_h;
            return;
        }
    }
    buf.width = new_w;
    buf.height = new_h;
    buf.rgba = vec![0u8; (new_w as usize) * (new_h as usize) * 4];
}

pub fn apply_relay_frame_to_buffer(
    buf: &mut TechCanvasBuffer,
    width: u32,
    height: u32,
    native_width: u32,
    native_height: u32,
    hdr: bool,
    mime: &str,
    data_b64: &str,
    tiles: Option<&[RelayTile]>,
) -> bool {
    let nat_w = if native_width > 0 { native_width } else { width };
    let nat_h = if native_height > 0 { native_height } else { height };

    if mime == "tiles" {
        if !buf.has_keyframe {
            return false;
        }
        let Some(tile_list) = tiles else {
            return false;
        };
        if tile_list.is_empty() || width == 0 || height == 0 {
            return false;
        }
        ensure_canvas_dimensions(buf, width, height);
        let canvas_w = buf.width as usize;
        let canvas_h = buf.height as usize;

        let mut updated = false;
        for tile in tile_list {
            if tile.w == 0 || tile.h == 0 || tile.x >= buf.width || tile.y >= buf.height {
                continue;
            }
            let Ok(bytes) = B64.decode(tile.data.trim()) else {
                continue;
            };
            let Ok(img) = image::load_from_memory(&bytes) else {
                continue;
            };
            let rgba_img = if img.width() != tile.w || img.height() != tile.h {
                image::imageops::resize(&img.to_rgba8(), tile.w, tile.h, FilterType::Triangle)
            } else {
                img.to_rgba8()
            };
            let src = rgba_img.as_raw();
            let copy_w = (tile.w as usize).min(canvas_w.saturating_sub(tile.x as usize));
            let copy_h = (tile.h as usize).min(canvas_h.saturating_sub(tile.y as usize));
            let src_stride = (tile.w as usize) * 4;
            let dst_stride = canvas_w * 4;
            for row in 0..copy_h {
                let src_off = row * src_stride;
                let dst_off = ((tile.y as usize + row) * dst_stride) + (tile.x as usize) * 4;
                let row_bytes = copy_w * 4;
                if src_off + row_bytes <= src.len() && dst_off + row_bytes <= buf.rgba.len() {
                    buf.rgba[dst_off..dst_off + row_bytes]
                        .copy_from_slice(&src[src_off..src_off + row_bytes]);
                }
            }
            updated = true;
        }
        if updated {
            buf.native_width = nat_w;
            buf.native_height = nat_h;
            buf.hdr = hdr;
            buf.generation = buf.generation.wrapping_add(1);
        }
        return updated;
    }

    if data_b64.trim().is_empty() {
        return false;
    }
    let Ok(bytes) = B64.decode(data_b64.trim()) else {
        return false;
    };
    let Ok(img) = image::load_from_memory(&bytes) else {
        return false;
    };
    let target_w = if width > 0 { width } else { img.width() };
    let target_h = if height > 0 { height } else { img.height() };
    if target_w == 0 || target_h == 0 {
        return false;
    }
    let rgba_img = if img.width() != target_w || img.height() != target_h {
        image::imageops::resize(&img.to_rgba8(), target_w, target_h, FilterType::Triangle)
    } else {
        img.to_rgba8()
    };
    buf.width = target_w;
    buf.height = target_h;
    buf.native_width = nat_w;
    buf.native_height = nat_h;
    buf.hdr = hdr;
    buf.has_keyframe = true;
    buf.rgba = rgba_img.into_raw();
    buf.generation = buf.generation.wrapping_add(1);
    true
}

pub enum TechCommand {
    RefreshAccount,
    RefreshSessions,
    LoadSessionHistory {
        query: String,
        cursor: Option<u64>,
        append: bool,
    },
    ExportHistoryCsv,
    SignTechnicianLegal,
    CreateSession {
        note: String,
        use_security_key: bool,
        open_viewer: bool,
    },
    ConnectDevice {
        device_id: String,
        passcode: Option<String>,
    },
    RemoveDevice(String),
    OpenSession {
        code: String,
        psk: Option<String>,
        note: Option<String>,
    },
    EndActiveSession,
    LeaveViewer,
    EndSessionByCode(String),
    SendWire(WireMessage),
    SetTransportRelayOnly(bool),
    RenegotiateSasOnly,
    RetryWithPsk(String),
    SendChat(String),
    SendLocalClipboard,
    RequestGuestClipboard,
    FsList(Option<String>),
    FsMkdir(String),
    DownloadRemoteFile {
        remote_path: String,
    },
    UploadLocalFile {
        local_path: String,
        target_dir: Option<String>,
    },
    RequestSysinfo,
    KillProcess(u32),
    ExecTerminal {
        command: String,
        cwd: Option<String>,
        shell: Option<String>,
    },
    ClearActiveError,
    StartDesktopAuthPoll {
        server_url: String,
        state: String,
        verifier: String,
    },
    CancelDesktopAuthPoll,
    // AI Harness & MCP Setup
    RefreshMcpData,
    TestMcpHealth,
    CreateOAuthClient {
        preset: String,
        name: Option<String>,
        redirect_uris: Option<Vec<String>>,
    },
    DeleteOAuthClient(String),
    RevokeOAuthGrant(String),
    CreateApiToken(String),
    RevokeApiToken(String),
    ConfigureAntigravityLocal,
    DismissRevealedSecrets,
    // Cloudflare TURN Onboarding
    OpenCloudflareOAuthTurn,
    RefreshTurnStatus,
    ProvisionTurnWithToken {
        api_token: String,
        account_id: Option<String>,
    },
    SaveManualTurnKey {
        turn_key_id: String,
        turn_api_token: String,
    },
    TestTurnKey,
    DisconnectTurnKey,
    // Relay Mode
    RefreshRelayStatus,
    SetRelayMode(String),
    // Instance Admin Dashboard
    RefreshAdminOverview,
    ConfigureAdminInstanceTurn {
        action: String,
        turn_key_id: Option<String>,
        turn_api_token: Option<String>,
    },
    AdminExternalIdGuard(String),
    AdminRegisterTechnician {
        email: String,
        note: Option<String>,
    },
    AdminRemoveTechnician(String),
    // Live Viewer AI Co-Pilot, UAC & User Data
    SetAiMode(AiCopilotMode),
    DecideAiApproval {
        request_id: String,
        approved: bool,
    },
    RespondUacPrompt {
        action: String,
        username: Option<String>,
        password: Option<String>,
    },
    ScanUserData,
    ClearAnnotations,
    AddLocalStroke(AnnotationStroke),
}

pub struct TechBackendContext {
    pub store: Arc<ConfigStore>,
    pub state: Arc<Mutex<TechState>>,
    pub canvas: Arc<Mutex<TechCanvasBuffer>>,
    pub proxy: Option<EventLoopProxy<AppEvent>>,
    pub cmd_tx: mpsc::UnboundedSender<TechCommand>,
    pub active_viewer_id: AtomicU64,
}

impl TechBackendContext {
    fn notify_state(&self) {
        if let Some(proxy) = &self.proxy {
            let _ = proxy.send_event(AppEvent::TechStateChanged);
        }
    }

    fn notify_frame(&self) {
        if let Some(proxy) = &self.proxy {
            let _ = proxy.send_event(AppEvent::TechFrameReady);
        }
    }
}

enum TechAction {
    SendWire(WireMessage),
    SetTransportRelayOnly(bool),
    RenegotiateSasOnly,
    RetryWithPsk(String),
    EndSession,
    DecideAiApproval {
        request_id: String,
        approved: bool,
    },
    RespondUacPrompt {
        action: String,
        username: Option<String>,
        password: Option<String>,
    },
    ScanUserData,
}

struct DecodedRelayInput {
    width: u32,
    height: u32,
    native_width: u32,
    native_height: u32,
    hdr: bool,
    mime: String,
    data: String,
    tiles: Option<Vec<RelayTile>>,
    seq: u64,
}

struct IncomingRemoteFile {
    file_name: String,
    total_chunks: u64,
    total_size: u64,
    chunks: Vec<Option<Vec<u8>>>,
    received: u64,
    bytes_received: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuthMeJson {
    authenticated: bool,
    #[serde(default)]
    technician: Option<TechnicianProfile>,
    #[serde(default)]
    turn_status: Option<TechnicianTurnStatus>,
    #[serde(default)]
    relay_status: Option<TechnicianRelayStatus>,
    #[serde(default)]
    legal: Option<TechLegalInfo>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConsoleSnapshotJson {
    #[serde(default)]
    sessions: Vec<TechSessionSummary>,
    #[serde(default)]
    sessions_next_cursor: Option<u64>,
    #[serde(default)]
    devices: Vec<TechDeviceSummary>,
    #[serde(default)]
    devices_total_count: Option<usize>,
    #[serde(default)]
    devices_online_count: Option<usize>,
    #[serde(default)]
    turn_status: Option<TechnicianTurnStatus>,
    #[serde(default)]
    relay_status: Option<TechnicianRelayStatus>,
    #[serde(default)]
    history_policy: Option<TechHistoryPolicy>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryResJson {
    #[serde(default)]
    sessions: Vec<TechSessionSummary>,
    #[serde(default)]
    next_cursor: Option<u64>,
    #[serde(default)]
    history_policy: Option<TechHistoryPolicy>,
}

#[derive(Deserialize)]
struct OAuthGrantsListJson {
    #[serde(default)]
    grants: Vec<OAuthGrantSummary>,
}

#[derive(Deserialize)]
struct OAuthClientsListJson {
    #[serde(default)]
    clients: Vec<OAuthClientSummary>,
}

#[derive(Deserialize)]
struct TokensListJson {
    #[serde(default)]
    tokens: Vec<ApiTokenSummary>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreatedTokenJson {
    token: ApiTokenSummary,
    raw_token: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurnStatusResJson {
    #[serde(default)]
    turn_status: Option<TechnicianTurnStatus>,
    #[serde(default)]
    ice_server_count: Option<usize>,
    #[serde(default)]
    needs_account_selection: bool,
    #[serde(default)]
    accounts: Vec<CloudflareAccountSummary>,
    #[serde(default)]
    error: Option<String>,
}

fn csv_escape_cell(raw: &str) -> String {
    let safe = if raw.starts_with(&['=', '+', '-', '@'][..]) {
        format!("'{raw}")
    } else {
        raw.to_string()
    };
    format!("\"{}\"", safe.replace('"', "\"\""))
}

fn format_unix_ms_iso(ms: u64) -> String {
    if ms == 0 {
        return String::new();
    }
    let secs = (ms / 1000) as i64;
    let rem_ms = ms % 1000;
    // Simple UTC ISO-8601 formatter (Howard Hinnant civil-from-days)
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let yr = if m <= 2 { y + 1 } else { y };
    let hh = sod / 3600;
    let mm = (sod % 3600) / 60;
    let ss = sod % 60;
    format!("{yr:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}.{rem_ms:03}Z")
}

#[derive(Deserialize)]
struct SessionsListJson {
    #[serde(default)]
    sessions: Vec<TechSessionSummary>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateOrConnectResJson {
    #[serde(default)]
    session: Option<SessionInitSummary>,
    #[serde(default)]
    turn_status: Option<TechnicianTurnStatus>,
    #[serde(default)]
    relay_status: Option<TechnicianRelayStatus>,
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionInitSummary {
    code: String,
    #[serde(default)]
    note: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct IceApiJson {
    #[serde(default)]
    ice_servers: Vec<IceServerConfig>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RelayStatusResJson {
    #[serde(default)]
    relay_status: Option<TechnicianRelayStatus>,
}

async fn fetch_mcp_snapshot(ctx: &Arc<TechBackendContext>, client: &reqwest::Client) {
    let cfg = ctx.store.get();
    let tok = cfg.technician_token.trim().to_string();
    if tok.is_empty() {
        return;
    }
    let base = cfg.server_url.trim_end_matches('/').to_string();
    let grants_req = client
        .get(format!("{base}/api/oauth/grants?limit=50"))
        .bearer_auth(&tok)
        .send();
    let clients_req = client
        .get(format!("{base}/api/oauth/clients"))
        .bearer_auth(&tok)
        .send();
    let tokens_req = client
        .get(format!("{base}/api/tokens?limit=50"))
        .bearer_auth(&tok)
        .send();
    let (grants_res, clients_res, tokens_res) = tokio::join!(grants_req, clients_req, tokens_req);

    let grants = match grants_res {
        Ok(r) if r.status().is_success() => r.json::<OAuthGrantsListJson>().await.map(|d| d.grants).unwrap_or_default(),
        _ => Vec::new(),
    };
    let clients = match clients_res {
        Ok(r) if r.status().is_success() => r.json::<OAuthClientsListJson>().await.map(|d| d.clients).unwrap_or_default(),
        _ => Vec::new(),
    };
    let tokens = match tokens_res {
        Ok(r) if r.status().is_success() => r.json::<TokensListJson>().await.map(|d| d.tokens).unwrap_or_default(),
        _ => Vec::new(),
    };
    {
        let mut st = ctx.state.lock().expect("tech state lock");
        st.oauth_grants = grants;
        st.oauth_clients = clients;
        st.api_tokens = tokens;
        st.mcp_loading = false;
    }
    ctx.notify_state();
}

async fn fetch_account_snapshot(
    ctx: &Arc<TechBackendContext>,
    client: &reqwest::Client,
) {
    let cfg = ctx.store.get();
    let tok = cfg.technician_token.trim().to_string();
    let base = cfg.server_url.trim_end_matches('/').to_string();

    if tok.is_empty() {
        let mut st = ctx.state.lock().expect("tech state lock");
        st.loading_account = false;
        st.authenticated = false;
        st.profile = None;
        st.relay_status = None;
        st.relay_busy = false;
        st.admin_stats = None;
        st.admin_busy = false;
        st.turn_status = None;
        st.turn_busy = false;
        st.turn_accounts.clear();
        st.turn_requires_setup_banner = false;
        st.legal = None;
        st.sessions.clear();
        st.history_sessions.clear();
        st.devices.clear();
        st.oauth_grants.clear();
        st.oauth_clients.clear();
        st.api_tokens.clear();
        drop(st);
        ctx.notify_state();
        return;
    }

    {
        let mut st = ctx.state.lock().expect("tech state lock");
        st.loading_account = true;
    }
    ctx.notify_state();

    let me_req = client
        .get(format!("{base}/api/auth/me"))
        .bearer_auth(&tok)
        .send();
    let console_req = client
        .get(format!("{base}/api/console?sessionsLimit=25&devicesLimit=50"))
        .bearer_auth(&tok)
        .send();
    let grants_req = client
        .get(format!("{base}/api/oauth/grants?limit=50"))
        .bearer_auth(&tok)
        .send();
    let clients_req = client
        .get(format!("{base}/api/oauth/clients"))
        .bearer_auth(&tok)
        .send();
    let tokens_req = client
        .get(format!("{base}/api/tokens?limit=50"))
        .bearer_auth(&tok)
        .send();

    let (me_res, console_res, grants_res, clients_res, tokens_res) =
        tokio::join!(me_req, console_req, grants_req, clients_req, tokens_req);

    let mut next_auth = false;
    let mut next_profile = None;
    let mut next_turn = None;
    let mut next_relay: Option<TechnicianRelayStatus> = None;
    let mut next_legal = None;
    let mut err_banner = None;

    match me_res {
        Ok(resp) if resp.status().is_success() => {
            if let Ok(me) = resp.json::<AuthMeJson>().await {
                next_auth = me.authenticated;
                next_profile = me.technician;
                next_turn = me.turn_status;
                next_relay = me.relay_status;
                next_legal = me.legal;
            }
        }
        Ok(resp) => {
            err_banner = Some(format!("Account status check returned HTTP {}", resp.status()));
        }
        Err(e) => {
            err_banner = Some(format!("Unable to reach server: {e}"));
        }
    }

    let (console_ok, sessions, next_cursor, history_policy, devices, dev_total, dev_online, console_turn, console_relay) =
        match console_res {
            Ok(r) if r.status().is_success() => match r.json::<ConsoleSnapshotJson>().await {
                Ok(c) => {
                    let dt = c.devices_total_count.unwrap_or(c.devices.len());
                    let don = c
                        .devices_online_count
                        .unwrap_or_else(|| c.devices.iter().filter(|d| d.online).count());
                    (
                        true,
                        c.sessions,
                        c.sessions_next_cursor,
                        c.history_policy,
                        c.devices,
                        dt,
                        don,
                        c.turn_status,
                        c.relay_status,
                    )
                }
                Err(_) => (false, Vec::new(), None, None, Vec::new(), 0, 0, None, None),
            },
            _ => (false, Vec::new(), None, None, Vec::new(), 0, 0, None, None),
        };

    let grants = match grants_res {
        Ok(r) if r.status().is_success() => r
            .json::<OAuthGrantsListJson>()
            .await
            .map(|d| d.grants)
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    let clients = match clients_res {
        Ok(r) if r.status().is_success() => r
            .json::<OAuthClientsListJson>()
            .await
            .map(|d| d.clients)
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    let tokens = match tokens_res {
        Ok(r) if r.status().is_success() => r
            .json::<TokensListJson>()
            .await
            .map(|d| d.tokens)
            .unwrap_or_default(),
        _ => Vec::new(),
    };

    let resolved_relay = console_relay.or(next_relay);

    {
        let mut st = ctx.state.lock().expect("tech state lock");
        st.loading_account = false;
        st.authenticated = next_auth;
        st.profile = next_profile;
        let resolved_turn = console_turn
            .or(resolved_relay.as_ref().map(|r| r.turn_status.clone()))
            .or(next_turn);
        if resolved_relay.as_ref().is_some_and(|r| r.ready)
            || resolved_turn.as_ref().is_some_and(|t| t.configured)
        {
            st.turn_requires_setup_banner = false;
            st.turn_accounts.clear();
        }
        st.relay_status = resolved_relay;
        st.turn_status = resolved_turn;
        st.legal = next_legal;
        st.sessions = sessions;
        if console_ok {
            let mut keep: HashSet<String> = st
                .sessions
                .iter()
                .filter(|s| s.status != "ended")
                .map(|s| normalize_session_code(&s.code))
                .collect();
            if !st.active_code.is_empty() {
                keep.insert(normalize_session_code(&st.active_code));
            }
            ctx.store.prune_session_psks(&keep);
            st.session_psks = ctx.store.get().session_psks;
        }
        st.history_next_cursor = next_cursor;
        st.history_policy = history_policy;
        st.devices_total_count = dev_total;
        st.devices_online_count = dev_online;
        st.devices = devices;
        st.oauth_grants = grants;
        st.oauth_clients = clients;
        st.api_tokens = tokens;
        if let Some(msg) = err_banner {
            st.status_banner = Some(msg);
        }
    }
    ctx.notify_state();
}

fn extract_api_error_message(raw: &str) -> String {
    serde_json::from_str::<serde_json::Value>(raw)
        .ok()
        .and_then(|v| {
            v.get("error")
                .and_then(|e| e.as_str())
                .map(|s| s.to_string())
        })
        .unwrap_or_else(|| {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                "Unexpected server error".to_string()
            } else {
                trimmed.to_string()
            }
        })
}

async fn fetch_sessions_only(ctx: &Arc<TechBackendContext>, client: &reqwest::Client) {
    let cfg = ctx.store.get();
    let tok = cfg.technician_token.trim().to_string();
    if tok.is_empty() {
        return;
    }
    let base = cfg.server_url.trim_end_matches('/').to_string();
    let Ok(resp) = client
        .get(format!("{base}/api/sessions?limit=50"))
        .bearer_auth(&tok)
        .send()
        .await
    else {
        return;
    };
    if !resp.status().is_success() {
        return;
    }
    let Ok(data) = resp.json::<SessionsListJson>().await else {
        return;
    };
    {
        let mut st = ctx.state.lock().expect("tech state lock");
        st.sessions = data.sessions;
        let mut keep: HashSet<String> = st
            .sessions
            .iter()
            .filter(|s| s.status != "ended")
            .map(|s| normalize_session_code(&s.code))
            .collect();
        if !st.active_code.is_empty() {
            keep.insert(normalize_session_code(&st.active_code));
        }
        ctx.store.prune_session_psks(&keep);
        st.session_psks = ctx.store.get().session_psks;
    }
    ctx.notify_state();
}

/// Extracts a valid Base64URL session PSK from either a raw `#k=` key or a full invite URL.
pub fn extract_psk_from_input(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let candidate = if let Some((_, frag)) = trimmed.split_once("#k=") {
        frag.split(['&', '#', ' ', '\t', '\r', '\n'])
            .next()
            .unwrap_or("")
            .trim()
    } else if let Some((_, rest)) = trimmed
        .split_once("?k=")
        .or_else(|| trimmed.split_once("&k="))
    {
        rest.split(['&', '#', ' ', '\t', '\r', '\n'])
            .next()
            .unwrap_or("")
            .trim()
    } else if let Some(rest) = trimmed.strip_prefix("k=") {
        rest.trim()
    } else {
        trimmed
    };
    is_valid_session_psk(Some(candidate)).then(|| candidate.to_string())
}

pub fn spawn_tech_backend(
    ctx: Arc<TechBackendContext>,
    mut cmd_rx: mpsc::UnboundedReceiver<TechCommand>,
) {
    {
        let persisted_psks = ctx.store.get().session_psks;
        if !persisted_psks.is_empty() {
            ctx.state
                .lock()
                .expect("tech state lock")
                .session_psks
                .extend(persisted_psks);
        }
    }
    tokio::spawn(async move {
        let client = crate::tls::build_http_client(Duration::from_secs(15));
        let mut active_cancel: Option<watch::Sender<bool>> = None;
        let mut active_tx: Option<mpsc::UnboundedSender<TechAction>> = None;
        let mut active_handle: Option<tokio::task::JoinHandle<()>> = None;
        let mut auth_poll_cancel: Option<watch::Sender<bool>> = None;
        let mut auth_poll_handle: Option<tokio::task::JoinHandle<()>> = None;

        async fn stop_auth_poll(
            cancel_opt: &mut Option<watch::Sender<bool>>,
            handle_opt: &mut Option<tokio::task::JoinHandle<()>>,
        ) {
            if let Some(c) = cancel_opt.take() {
                let _ = c.send(true);
            }
            if let Some(h) = handle_opt.take() {
                h.abort();
                let _ = timeout(Duration::from_millis(50), h).await;
            }
        }

        async fn stop_viewer(
            cancel_opt: &mut Option<watch::Sender<bool>>,
            tx_opt: &mut Option<mpsc::UnboundedSender<TechAction>>,
            handle_opt: &mut Option<tokio::task::JoinHandle<()>>,
        ) {
            if let Some(c) = cancel_opt.take() {
                let _ = c.send(true);
            }
            *tx_opt = None;
            if let Some(mut h) = handle_opt.take() {
                if timeout(Duration::from_millis(250), &mut h).await.is_err() {
                    h.abort();
                    let _ = timeout(Duration::from_millis(100), h).await;
                }
            }
        }

        while let Some(cmd) = cmd_rx.recv().await {
            match cmd {
                TechCommand::RefreshAccount => {
                    fetch_account_snapshot(&ctx, &client).await;
                }

                TechCommand::StartDesktopAuthPoll {
                    server_url,
                    state,
                    verifier,
                } => {
                    stop_auth_poll(&mut auth_poll_cancel, &mut auth_poll_handle).await;
                    let (cancel_tx, mut cancel_rx) = watch::channel(false);
                    auth_poll_cancel = Some(cancel_tx);
                    let poll_ctx = Arc::clone(&ctx);
                    let poll_client = client.clone();
                    auth_poll_handle = Some(tokio::spawn(async move {
                        #[derive(Deserialize)]
                        struct DesktopPollRes {
                            #[serde(default)]
                            ready: bool,
                            #[serde(default)]
                            token: Option<String>,
                        }

                        let base = server_url.trim_end_matches('/').to_string();
                        let poll_url = format!("{base}/api/auth/desktop-poll");
                        let deadline = Instant::now() + Duration::from_secs(600);

                        while Instant::now() < deadline {
                            tokio::select! {
                                _ = tokio::time::sleep(Duration::from_millis(1500)) => {}
                                _ = cancel_rx.changed() => {
                                    if *cancel_rx.borrow() {
                                        return;
                                    }
                                }
                            }
                            if *cancel_rx.borrow() {
                                return;
                            }
                            if !poll_ctx.store.get().technician_token.trim().is_empty() {
                                return;
                            }
                            let req = poll_client
                                .post(&poll_url)
                                .timeout(Duration::from_secs(10))
                                .json(&serde_json::json!({
                                    "state": &state,
                                    "verifier": &verifier,
                                }))
                                .send();
                            let resp = tokio::select! {
                                res = req => res,
                                _ = cancel_rx.changed() => {
                                    if *cancel_rx.borrow() {
                                        return;
                                    }
                                    continue;
                                }
                            };
                            match resp {
                                Ok(r) if r.status().is_success() => {
                                    if let Ok(parsed) = r.json::<DesktopPollRes>().await {
                                        if parsed.ready {
                                            if let Some(token) = parsed.token.filter(|t| !t.trim().is_empty()) {
                                                if let Some(proxy) = &poll_ctx.proxy {
                                                    let _ = proxy.send_event(AppEvent::DesktopAuthCompleted {
                                                        token,
                                                        state: state.clone(),
                                                    });
                                                }
                                                return;
                                            }
                                        }
                                    }
                                }
                                Ok(r) if matches!(r.status().as_u16(), 404 | 405 | 410 | 501) => {
                                    break;
                                }
                                _ => {}
                            }
                        }
                        if let Some(proxy) = &poll_ctx.proxy {
                            let _ = proxy.send_event(AppEvent::DesktopAuthPollEnded { state });
                        }
                    }));
                }

                TechCommand::CancelDesktopAuthPoll => {
                    stop_auth_poll(&mut auth_poll_cancel, &mut auth_poll_handle).await;
                }

                TechCommand::RefreshSessions => {
                    fetch_sessions_only(&ctx, &client).await;
                }

                TechCommand::LoadSessionHistory {
                    query,
                    cursor,
                    append,
                } => {
                    let cfg = ctx.store.get();
                    if cfg.technician_token.trim().is_empty() {
                        continue;
                    }
                    let base = cfg.server_url.trim_end_matches('/');
                    let mut url_str = format!("{base}/api/sessions/history?limit=25");
                    if let Some(c) = cursor {
                        url_str.push_str(&format!("&cursor={c}"));
                    }
                    let q_clean = query.trim().to_string();
                    if !q_clean.is_empty() {
                        let encoded: String = url::form_urlencoded::byte_serialize(q_clean.as_bytes()).collect();
                        url_str.push_str(&format!("&q={encoded}"));
                    }
                    {
                        let mut st = ctx.state.lock().expect("tech state lock");
                        st.history_loading = true;
                        st.history_query = q_clean;
                    }
                    ctx.notify_state();
                    if let Ok(r) = client
                        .get(&url_str)
                        .bearer_auth(&cfg.technician_token)
                        .send()
                        .await
                    {
                        if r.status().is_success() {
                            if let Ok(data) = r.json::<HistoryResJson>().await {
                                let mut st = ctx.state.lock().expect("tech state lock");
                                if let Some(hp) = data.history_policy {
                                    st.history_policy = Some(hp);
                                }
                                st.history_next_cursor = data.next_cursor;
                                if append {
                                    let existing: HashSet<String> = st
                                        .history_sessions
                                        .iter()
                                        .map(|s| s.code.clone())
                                        .collect();
                                    for s in data.sessions {
                                        if !existing.contains(&s.code) {
                                            st.history_sessions.push(s);
                                        }
                                    }
                                } else {
                                    st.history_sessions = data.sessions;
                                }
                            }
                        }
                    }
                    ctx.state.lock().expect("tech state lock").history_loading = false;
                    ctx.notify_state();
                }

                TechCommand::ExportHistoryCsv => {
                    let rows = {
                        let st = ctx.state.lock().expect("tech state lock");
                        if st.history_sessions.is_empty() {
                            st.sessions.clone()
                        } else {
                            st.history_sessions.clone()
                        }
                    };
                    let mut lines = vec![
                        "code,status,note,guestHostname,deviceId,unattended,createdAt,activeAt,endedAt,durationSec,endReason".to_string(),
                    ];
                    for s in &rows {
                        let start = s.active_at.unwrap_or(s.created_at);
                        let dur = match s.ended_at {
                            Some(e) if e >= start && start > 0 => ((e - start + 500) / 1000).to_string(),
                            _ => String::new(),
                        };
                        let code_fmt = if s.formatted_code.is_empty() {
                            format_session_code(&s.code)
                        } else {
                            s.formatted_code.clone()
                        };
                        let cols = [
                            code_fmt,
                            s.status.clone(),
                            s.note.clone().unwrap_or_default(),
                            s.guest_hostname.clone().unwrap_or_default(),
                            s.device_id.clone().unwrap_or_default(),
                            if s.unattended { "true" } else { "false" }.to_string(),
                            format_unix_ms_iso(s.created_at),
                            s.active_at.map(format_unix_ms_iso).unwrap_or_default(),
                            s.ended_at.map(format_unix_ms_iso).unwrap_or_default(),
                            dur,
                            s.end_reason.clone().unwrap_or_default(),
                        ];
                        lines.push(
                            cols.iter()
                                .map(|c| csv_escape_cell(c))
                                .collect::<Vec<_>>()
                                .join(","),
                        );
                    }
                    let dl_dir = dirs::download_dir().unwrap_or_else(std::env::temp_dir);
                    let target = dl_dir.join(format!("deskbridge-session-history-{}.csv", now_ms()));
                    let msg = match fs::write(&target, lines.join("\n")) {
                        Ok(()) => format!("Exported {} sessions to {}", rows.len(), target.to_string_lossy()),
                        Err(e) => format!("Failed to export CSV: {e}"),
                    };
                    ctx.state.lock().expect("tech state lock").status_banner = Some(msg);
                    ctx.notify_state();
                }

                TechCommand::RemoveDevice(device_id) => {
                    let cfg = ctx.store.get();
                    if cfg.technician_token.trim().is_empty() {
                        continue;
                    }
                    let base = cfg.server_url.trim_end_matches('/');
                    let clean_id: String = device_id.chars().filter(|c| c.is_ascii_digit()).take(9).collect();
                    let _ = client
                        .delete(format!("{base}/api/devices/{clean_id}"))
                        .bearer_auth(&cfg.technician_token)
                        .send()
                        .await;
                    fetch_account_snapshot(&ctx, &client).await;
                }

                TechCommand::SignTechnicianLegal => {
                    let mut cfg = ctx.store.get();
                    if cfg.technician_token.trim().is_empty() {
                        continue;
                    }
                    if cfg.legal_signing_key.trim().is_empty() {
                        let fresh_key = crate::legal::generate_signing_key_b64();
                        cfg = ctx.store.update(ConfigPatch {
                            legal_signing_key: Some(fresh_key),
                            ..Default::default()
                        });
                    }
                    let email = ctx
                        .state
                        .lock()
                        .expect("tech state lock")
                        .profile
                        .as_ref()
                        .map(|p| p.email.clone());
                    let stmt = crate::legal::ConsentStatement {
                        consent_type: "technician_tos".into(),
                        actor_role: "technician".into(),
                        actor_email: email,
                        device_id: Some(cfg.device_id.clone()),
                        session_code: None,
                        client_timestamp_ms: now_ms(),
                        nonce: crate::legal::generate_nonce_hex(),
                    };
                    if let Ok((sub, _, _)) =
                        crate::legal::sign_consent_statement(&cfg.legal_signing_key, &stmt)
                    {
                        {
                            let mut st = ctx.state.lock().expect("tech state lock");
                            st.busy_action = true;
                            st.status_banner = None;
                        }
                        ctx.notify_state();
                        let res = crate::legal::submit_signed_consent(
                            &cfg.server_url,
                            Some(&cfg.technician_token),
                            &sub,
                        )
                        .await;
                        {
                            let mut st = ctx.state.lock().expect("tech state lock");
                            st.busy_action = false;
                            match res {
                                Ok(cid) => {
                                    st.status_banner =
                                        Some(format!("Agreement signed & verified ({cid})."));
                                }
                                Err(err) => {
                                    st.status_banner = Some(format!("Legal sign failed: {err}"));
                                }
                            }
                        }
                        ctx.notify_state();
                        fetch_account_snapshot(&ctx, &client).await;
                    }
                }

                TechCommand::CreateSession {
                    note,
                    use_security_key,
                    open_viewer,
                } => {
                    let cfg = ctx.store.get();
                    if cfg.technician_token.trim().is_empty() {
                        continue;
                    }
                    let base = cfg.server_url.trim_end_matches('/');
                    {
                        let mut st = ctx.state.lock().expect("tech state lock");
                        st.busy_action = true;
                        st.status_banner = None;
                    }
                    ctx.notify_state();

                    let body = serde_json::json!({ "note": note.trim() });
                    let resp = client
                        .post(format!("{base}/api/sessions"))
                        .bearer_auth(&cfg.technician_token)
                        .json(&body)
                        .send()
                        .await;
                    match resp {
                        Ok(r) => {
                            let status = r.status();
                            let parsed = r.json::<CreateOrConnectResJson>().await.ok();
                            if status.is_success() {
                                if let Some(ref data) = parsed {
                                    if let Some(ref sess) = data.session {
                                        let psk = use_security_key.then(generate_session_psk);
                                        {
                                            let summary = TechSessionSummary {
                                                code: sess.code.clone(),
                                                formatted_code: format_session_code(&sess.code),
                                                note: sess.note.clone(),
                                                status: "waiting".into(),
                                                guest_hostname: None,
                                                device_id: None,
                                                unattended: false,
                                                created_at: now_ms(),
                                                active_at: None,
                                                ended_at: None,
                                                expires_at: None,
                                                end_reason: None,
                                            };
                                            let mut st = ctx.state.lock().expect("tech state lock");
                                            st.busy_action = false;
                                            st.status_banner = None;
                                            st.last_created_code = Some(sess.code.clone());
                                            if let Some(ref k) = psk {
                                                ctx.store.save_session_psk(&sess.code, k);
                                                st.session_psks.insert(sess.code.clone(), k.clone());
                                            }
                                            st.sessions.retain(|s| s.code != summary.code);
                                            st.sessions.insert(0, summary);
                                        }
                                        ctx.notify_state();
                                        if open_viewer {
                                            let _ = ctx.cmd_tx.send(TechCommand::OpenSession {
                                                code: sess.code.clone(),
                                                psk,
                                                note: sess.note.clone(),
                                            });
                                        }
                                        continue;
                                    }
                                }
                            }
                            let is_turn_req = status.as_u16() == 412
                                || matches!(
                                    parsed.as_ref().and_then(|d| d.code.as_deref()),
                                    Some("RELAY_REQUIRED" | "TURN_REQUIRED")
                                );
                            let msg = parsed
                                .as_ref()
                                .and_then(|d| d.error.clone())
                                .unwrap_or_else(|| format!("Create session failed (HTTP {status})"));
                            let mut st = ctx.state.lock().expect("tech state lock");
                            st.busy_action = false;
                            if is_turn_req {
                                st.turn_requires_setup_banner = true;
                                if let Some(rs) = parsed.as_ref().and_then(|d| d.relay_status.clone()) {
                                    st.turn_status = Some(rs.turn_status.clone());
                                    st.relay_status = Some(rs);
                                } else if let Some(ts) = parsed.and_then(|d| d.turn_status) {
                                    st.turn_status = Some(ts);
                                }
                            }
                            st.status_banner = Some(msg);
                        }
                        Err(e) => {
                            let mut st = ctx.state.lock().expect("tech state lock");
                            st.busy_action = false;
                            st.status_banner = Some(format!("Network error creating session: {e}"));
                        }
                    }
                    ctx.notify_state();
                }

                TechCommand::ConnectDevice {
                    device_id,
                    passcode,
                } => {
                    let cfg = ctx.store.get();
                    if cfg.technician_token.trim().is_empty() {
                        continue;
                    }
                    let clean_id: String =
                        device_id.chars().filter(|c| c.is_ascii_digit()).take(9).collect();
                    if clean_id.len() != 9 {
                        let mut st = ctx.state.lock().expect("tech state lock");
                        st.status_banner = Some("Enter a valid 9-digit Device ID.".into());
                        drop(st);
                        ctx.notify_state();
                        continue;
                    }

                    let trimmed_pass = passcode
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    let auth_secret = trimmed_pass
                        .as_deref()
                        .map(|p| derive_unattended_auth_secret(&clean_id, p));
                    let e2ee_psk = trimmed_pass
                        .as_deref()
                        .map(|p| derive_unattended_e2ee_psk(&clean_id, p));

                    {
                        let mut st = ctx.state.lock().expect("tech state lock");
                        st.busy_action = true;
                        st.status_banner = None;
                    }
                    ctx.notify_state();

                    let base = cfg.server_url.trim_end_matches('/');
                    let body = if let Some(secret) = auth_secret {
                        serde_json::json!({ "passcode": secret })
                    } else {
                        serde_json::json!({})
                    };
                    let resp = client
                        .post(format!("{base}/api/devices/{clean_id}/connect"))
                        .bearer_auth(&cfg.technician_token)
                        .json(&body)
                        .send()
                        .await;
                    match resp {
                        Ok(r) => {
                            let status = r.status();
                            let parsed = r.json::<CreateOrConnectResJson>().await.ok();
                            if status.is_success() {
                                if let Some(ref data) = parsed {
                                    if let Some(ref sess) = data.session {
                                        {
                                            let mut st = ctx.state.lock().expect("tech state lock");
                                            st.busy_action = false;
                                            if let Some(ref k) = e2ee_psk {
                                                ctx.store.save_session_psk(&sess.code, k);
                                                st.session_psks.insert(sess.code.clone(), k.clone());
                                            }
                                        }
                                        let _ = ctx.cmd_tx.send(TechCommand::OpenSession {
                                            code: sess.code.clone(),
                                            psk: e2ee_psk,
                                            note: sess.note.clone(),
                                        });
                                        continue;
                                    }
                                }
                            }
                            let is_turn_req = status.as_u16() == 412
                                || matches!(
                                    parsed.as_ref().and_then(|d| d.code.as_deref()),
                                    Some("RELAY_REQUIRED" | "TURN_REQUIRED")
                                );
                            let msg = parsed
                                .as_ref()
                                .and_then(|d| d.error.clone())
                                .unwrap_or_else(|| format!("Device wake failed (HTTP {status})"));
                            let mut st = ctx.state.lock().expect("tech state lock");
                            st.busy_action = false;
                            if is_turn_req {
                                st.turn_requires_setup_banner = true;
                                if let Some(rs) = parsed.as_ref().and_then(|d| d.relay_status.clone()) {
                                    st.turn_status = Some(rs.turn_status.clone());
                                    st.relay_status = Some(rs);
                                } else if let Some(ts) = parsed.and_then(|d| d.turn_status) {
                                    st.turn_status = Some(ts);
                                }
                            }
                            st.status_banner = Some(msg);
                        }
                        Err(e) => {
                            let mut st = ctx.state.lock().expect("tech state lock");
                            st.busy_action = false;
                            st.status_banner = Some(format!("Network error connecting device: {e}"));
                        }
                    }
                    ctx.notify_state();
                }

                TechCommand::OpenSession { code, psk, note } => {
                    let clean = normalize_session_code(&code);
                    if !is_valid_session_code(&clean) {
                        let mut st = ctx.state.lock().expect("tech state lock");
                        st.status_banner = Some("Enter a valid 6-digit session code.".into());
                        drop(st);
                        ctx.notify_state();
                        continue;
                    }
                    let cfg = ctx.store.get();
                    if cfg.technician_token.trim().is_empty() {
                        let mut st = ctx.state.lock().expect("tech state lock");
                        st.status_banner = Some("Sign in with Google or Microsoft first to open a Technician viewer.".into());
                        drop(st);
                        ctx.notify_state();
                        continue;
                    }

                    let viewer_id = ctx.active_viewer_id.fetch_add(1, Ordering::SeqCst) + 1;
                    stop_viewer(&mut active_cancel, &mut active_tx, &mut active_handle).await;
                    ctx.canvas.lock().expect("tech canvas lock").clear();
                    let stored_psk = ctx
                        .state
                        .lock()
                        .expect("tech state lock")
                        .session_psks
                        .get(&clean)
                        .cloned()
                        .or_else(|| cfg.session_psks.get(&clean).cloned());
                    let effective_psk_opt = psk.or(stored_psk);
                    let valid_psk = effective_psk_opt
                        .as_deref()
                        .filter(|s| is_valid_session_psk(Some(s)))
                        .map(|s| s.trim().to_string());
                    if let Some(ref k) = valid_psk {
                        ctx.store.save_session_psk(&clean, k);
                        ctx.state
                            .lock()
                            .expect("tech state lock")
                            .session_psks
                            .insert(clean.clone(), k.clone());
                    }
                    let base = cfg.server_url.trim_end_matches('/').to_string();
                    let join_url = format!(
                        "{base}/join/{}{}",
                        format_session_code(&clean),
                        valid_psk
                            .as_deref()
                            .map(|k| format!("#k={k}"))
                            .unwrap_or_default()
                    );

                    let default_ai_mode = AiCopilotMode::from_str_lossy(
                        &cfg.preferences.technician.default_ai_mode,
                    );
                    {
                        let mut st = ctx.state.lock().expect("tech state lock");
                        st.phase = TechSessionPhase::Connecting;
                        st.active_code = clean.clone();
                        st.active_psk = valid_psk.clone();
                        st.session_note = note.clone();
                        st.join_url = join_url;
                        st.ws_connected = false;
                        st.e2ee_verified = None;
                        st.e2ee_confirmed = false;
                        st.e2ee_mismatch = None;
                        st.guest_info = None;
                        st.desktop_state = None;
                        st.uac_action_busy = false;
                        st.permissions = SessionPermissions::default();
                        st.displays.clear();
                        st.active_display_id.clear();
                        st.quality = cfg.preferences.display.default_quality.clone();
                        st.transport_path = TransportPath::CloudflareRelay;
                        st.rtt_ms = None;
                        st.fps = 0;
                        st.input_locked = false;
                        st.active_error = None;
                        st.last_notice = None;
                        st.last_notice_is_warning = false;
                        st.ai_mode = default_ai_mode;
                        st.pending_ai_approvals.clear();
                        st.ai_entries.clear();
                        st.local_strokes.clear();
                        st.user_data_scan_text = None;
                        st.user_data_scanning = false;
                        st.chat_messages.clear();
                        st.unread_chat = 0;
                        st.fs_path.clear();
                        st.fs_parent = None;
                        st.fs_shortcuts.clear();
                        st.fs_entries.clear();
                        st.fs_loading = false;
                        st.fs_error = None;
                        st.transfers.clear();
                        st.telemetry = None;
                        st.telemetry_loading = false;
                        st.term_entries.clear();
                        st.term_cwd.clear();
                    }
                    ctx.notify_state();

                    let (cancel_tx, cancel_rx) = watch::channel(false);
                    let (act_tx, act_rx) = mpsc::unbounded_channel();
                    active_cancel = Some(cancel_tx);
                    active_tx = Some(act_tx);
                    active_handle = Some(tokio::spawn(run_tech_session(
                        Arc::clone(&ctx),
                        viewer_id,
                        clean,
                        base,
                        cfg.technician_token,
                        valid_psk,
                        cancel_rx,
                        act_rx,
                    )));
                }

                TechCommand::EndActiveSession => {
                    let code = { ctx.state.lock().expect("tech state lock").active_code.clone() };
                    ctx.active_viewer_id.fetch_add(1, Ordering::SeqCst);
                    if let Some(tx) = &active_tx {
                        let _ = tx.send(TechAction::EndSession);
                        tokio::time::sleep(Duration::from_millis(80)).await;
                    }
                    stop_viewer(&mut active_cancel, &mut active_tx, &mut active_handle).await;
                    ctx.canvas.lock().expect("tech canvas lock").clear();
                    if !code.is_empty() {
                        ctx.store.remove_session_psk(&code);
                        ctx.state
                            .lock()
                            .expect("tech state lock")
                            .session_psks
                            .remove(&code);
                        let cfg = ctx.store.get();
                        let base = cfg.server_url.trim_end_matches('/');
                        let _ = client
                            .post(format!("{base}/api/sessions/{code}/end"))
                            .bearer_auth(&cfg.technician_token)
                            .send()
                            .await;
                    }
                    reset_viewer_state(&ctx, None);
                    fetch_account_snapshot(&ctx, &client).await;
                }

                TechCommand::LeaveViewer => {
                    ctx.active_viewer_id.fetch_add(1, Ordering::SeqCst);
                    stop_viewer(&mut active_cancel, &mut active_tx, &mut active_handle).await;
                    ctx.canvas.lock().expect("tech canvas lock").clear();
                    reset_viewer_state(&ctx, None);
                    fetch_account_snapshot(&ctx, &client).await;
                }

                TechCommand::EndSessionByCode(code) => {
                    let clean = normalize_session_code(&code);
                    if !clean.is_empty() {
                        ctx.store.remove_session_psk(&clean);
                        {
                            let mut st = ctx.state.lock().expect("tech state lock");
                            st.session_psks.remove(&clean);
                            if st.last_created_code.as_deref() == Some(clean.as_str()) {
                                st.last_created_code = None;
                            }
                        }
                        let cfg = ctx.store.get();
                        let base = cfg.server_url.trim_end_matches('/');
                        let _ = client
                            .post(format!("{base}/api/sessions/{clean}/end"))
                            .bearer_auth(&cfg.technician_token)
                            .send()
                            .await;
                        fetch_account_snapshot(&ctx, &client).await;
                    }
                }

                TechCommand::SendWire(msg) => {
                    if let WireMessage::RelayQuality { ref preset, .. } = msg {
                        let mut st = ctx.state.lock().expect("tech state lock");
                        st.quality = preset.clone();
                    } else if let WireMessage::DisplaySelect { ref display_id } = msg {
                        let mut st = ctx.state.lock().expect("tech state lock");
                        st.active_display_id = display_id.clone();
                    } else if let WireMessage::InputLock { locked } = msg {
                        let mut st = ctx.state.lock().expect("tech state lock");
                        st.input_locked = locked;
                    }
                    if let Some(tx) = &active_tx {
                        let _ = tx.send(TechAction::SendWire(msg));
                    }
                }

                TechCommand::SetTransportRelayOnly(relay_only) => {
                    if let Some(tx) = &active_tx {
                        let _ = tx.send(TechAction::SetTransportRelayOnly(relay_only));
                    }
                }

                TechCommand::RenegotiateSasOnly => {
                    if let Some(tx) = &active_tx {
                        let _ = tx.send(TechAction::RenegotiateSasOnly);
                    }
                }

                TechCommand::RetryWithPsk(raw_psk) => {
                    if let Some(psk) = extract_psk_from_input(&raw_psk) {
                        let active_code = ctx
                            .state
                            .lock()
                            .expect("tech state lock")
                            .active_code
                            .clone();
                        if !active_code.is_empty() {
                            ctx.store.save_session_psk(&active_code, &psk);
                            ctx.state
                                .lock()
                                .expect("tech state lock")
                                .session_psks
                                .insert(active_code, psk.clone());
                        }
                        if let Some(tx) = &active_tx {
                            let _ = tx.send(TechAction::RetryWithPsk(psk));
                        }
                    } else {
                        let mut st = ctx.state.lock().expect("tech state lock");
                        st.last_notice = Some(
                            "Invalid Security Key — paste the session invite link or #k= key."
                                .into(),
                        );
                        st.last_notice_is_warning = true;
                        drop(st);
                        ctx.notify_state();
                    }
                }

                TechCommand::SendChat(text) => {
                    let clean = text.trim().to_string();
                    if clean.is_empty() {
                        continue;
                    }
                    let sender_name = ctx
                        .state
                        .lock()
                        .expect("tech state lock")
                        .profile
                        .as_ref()
                        .map(|p| p.name.clone())
                        .unwrap_or_else(|| "Technician".into());
                    let msg = ChatMessage {
                        id: format!("{}-{}", now_ms(), rand::random::<u32>()),
                        sender: "technician".into(),
                        sender_name,
                        text: clean,
                        timestamp: now_ms(),
                    };
                    {
                        let mut st = ctx.state.lock().expect("tech state lock");
                        st.chat_messages.push(msg.clone());
                    }
                    if let Some(tx) = &active_tx {
                        let _ = tx.send(TechAction::SendWire(WireMessage::ChatMessage {
                            message: msg,
                        }));
                    }
                    ctx.notify_state();
                }

                TechCommand::SendLocalClipboard => {
                    if let Ok(mut cb) = arboard::Clipboard::new() {
                        if let Ok(txt) = cb.get_text() {
                            if !txt.is_empty() {
                                if let Some(tx) = &active_tx {
                                    let _ = tx.send(TechAction::SendWire(
                                        WireMessage::ClipboardSync { text: txt },
                                    ));
                                }
                                let mut st = ctx.state.lock().expect("tech state lock");
                                st.last_notice = Some("Sent local clipboard to Guest".into());
                                drop(st);
                                ctx.notify_state();
                            }
                        }
                    }
                }

                TechCommand::RequestGuestClipboard => {
                    if let Some(tx) = &active_tx {
                        let _ = tx.send(TechAction::SendWire(WireMessage::ClipboardRequest {}));
                    }
                }

                TechCommand::FsList(path) => {
                    {
                        let mut st = ctx.state.lock().expect("tech state lock");
                        st.fs_loading = true;
                        st.fs_error = None;
                    }
                    ctx.notify_state();
                    if let Some(tx) = &active_tx {
                        let _ = tx.send(TechAction::SendWire(WireMessage::FsListReq {
                            request_id: format!("fs-{}", now_ms()),
                            path,
                        }));
                    }
                }

                TechCommand::FsMkdir(path) => {
                    if let Some(tx) = &active_tx {
                        let _ = tx.send(TechAction::SendWire(WireMessage::FsMkdirReq {
                            request_id: format!("mk-{}", now_ms()),
                            path,
                        }));
                    }
                }

                TechCommand::DownloadRemoteFile { remote_path } => {
                    let transfer_id = format!("dl-{}-{}", now_ms(), rand::random::<u32>());
                    let file_name = remote_path
                        .split(&['\\', '/'][..])
                        .last()
                        .unwrap_or("download.bin")
                        .to_string();
                    {
                        let mut st = ctx.state.lock().expect("tech state lock");
                        st.transfers.insert(
                            0,
                            TechTransferItem {
                                transfer_id: transfer_id.clone(),
                                file_name,
                                direction: "to_tech".into(),
                                progress_pct: 0,
                                status: "active".into(),
                                detail: None,
                            },
                        );
                    }
                    ctx.notify_state();
                    if let Some(tx) = &active_tx {
                        let _ = tx.send(TechAction::SendWire(WireMessage::FileDownloadReq {
                            transfer_id,
                            remote_path,
                            offset: None,
                            max_bytes: None,
                        }));
                    }
                }

                TechCommand::UploadLocalFile {
                    local_path,
                    target_dir,
                } => {
                    let path_buf = PathBuf::from(local_path.trim().trim_matches('"'));
                    let meta = match fs::metadata(&path_buf) {
                        Ok(m) if m.is_file() => m,
                        _ => {
                            let mut st = ctx.state.lock().expect("tech state lock");
                            st.last_notice = Some("Upload failed: local file not found".into());
                            drop(st);
                            ctx.notify_state();
                            continue;
                        }
                    };
                    let total_size = meta.len();
                    let file_name = path_buf
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| "upload.bin".into());
                    let chunk_size: usize = 48 * 1024;
                    let total_chunks = ((total_size as usize).max(1)).div_ceil(chunk_size) as u64;
                    let transfer_id = format!("ul-{}-{}", now_ms(), rand::random::<u32>());
                    {
                        let mut st = ctx.state.lock().expect("tech state lock");
                        st.transfers.insert(
                            0,
                            TechTransferItem {
                                transfer_id: transfer_id.clone(),
                                file_name: file_name.clone(),
                                direction: "to_guest".into(),
                                progress_pct: 0,
                                status: "active".into(),
                                detail: None,
                            },
                        );
                    }
                    ctx.notify_state();

                    if let Some(tx) = active_tx.clone() {
                        let ctx_ul = Arc::clone(&ctx);
                        let tid = transfer_id.clone();
                        tokio::spawn(async move {
                            let _ = tx.send(TechAction::SendWire(WireMessage::FileOffer {
                                transfer_id: tid.clone(),
                                direction: "to_guest".into(),
                                file_name,
                                total_size,
                                full_size: None,
                                offset: None,
                                target_dir,
                                total_chunks,
                            }));
                            let read_res = tokio::task::spawn_blocking(move || fs::read(&path_buf)).await;
                            match read_res {
                                Ok(Ok(bytes)) => {
                                    if bytes.is_empty() {
                                        let _ = tx.send(TechAction::SendWire(WireMessage::FileChunk {
                                            transfer_id: tid.clone(),
                                            index: 0,
                                            data: String::new(),
                                        }));
                                    } else {
                                        for (idx, slice) in bytes.chunks(chunk_size).enumerate() {
                                            let _ = tx.send(TechAction::SendWire(
                                                WireMessage::FileChunk {
                                                    transfer_id: tid.clone(),
                                                    index: idx as u64,
                                                    data: B64.encode(slice),
                                                },
                                            ));
                                            let pct = (((idx as u64 + 1) * 95) / total_chunks.max(1)).min(95) as u8;
                                            {
                                                let mut st = ctx_ul.state.lock().expect("tech state lock");
                                                if let Some(t) = st.transfers.iter_mut().find(|t| t.transfer_id == tid) {
                                                    t.progress_pct = pct;
                                                }
                                            }
                                            if idx % 4 == 3 {
                                                tokio::time::sleep(Duration::from_millis(8)).await;
                                            }
                                        }
                                    }
                                    let _ = tx.send(TechAction::SendWire(WireMessage::FileComplete {
                                        transfer_id: tid,
                                        saved_path: None,
                                        error: None,
                                    }));
                                }
                                _ => {
                                    let mut st = ctx_ul.state.lock().expect("tech state lock");
                                    if let Some(t) = st.transfers.iter_mut().find(|t| t.transfer_id == tid) {
                                        t.status = "error".into();
                                        t.detail = Some("Could not read local file".into());
                                    }
                                    drop(st);
                                    ctx_ul.notify_state();
                                }
                            }
                        });
                    }
                }

                TechCommand::RequestSysinfo => {
                    {
                        let mut st = ctx.state.lock().expect("tech state lock");
                        st.telemetry_loading = true;
                    }
                    ctx.notify_state();
                    if let Some(tx) = &active_tx {
                        let _ = tx.send(TechAction::SendWire(WireMessage::SysinfoReq {
                            request_id: format!("sys-{}", now_ms()),
                        }));
                    }
                }

                TechCommand::KillProcess(pid) => {
                    if let Some(tx) = &active_tx {
                        let _ = tx.send(TechAction::SendWire(WireMessage::ProcessKillReq {
                            request_id: format!("kill-{}", now_ms()),
                            pid,
                        }));
                    }
                }

                TechCommand::ExecTerminal {
                    command,
                    cwd,
                    shell,
                } => {
                    let clean = command.trim().to_string();
                    if clean.is_empty() {
                        continue;
                    }
                    let req_id = format!("term-{}-{}", now_ms(), rand::random::<u32>());
                    let display_cwd = cwd.clone().unwrap_or_else(|| {
                        let cur = ctx.state.lock().expect("tech state lock").term_cwd.clone();
                        if cur.is_empty() { "~".into() } else { cur }
                    });
                    {
                        let mut st = ctx.state.lock().expect("tech state lock");
                        st.term_entries.push(TechTermEntry {
                            id: req_id.clone(),
                            command: clean.clone(),
                            cwd: display_cwd,
                            shell: shell.clone(),
                            stdout: String::new(),
                            stderr: String::new(),
                            exit_code: 0,
                            running: true,
                        });
                    }
                    ctx.notify_state();
                    if let Some(tx) = &active_tx {
                        let _ = tx.send(TechAction::SendWire(WireMessage::TermExec {
                            request_id: req_id,
                            command: clean,
                            cwd,
                            shell,
                            timeout_sec: Some(60),
                            run_as: None,
                        }));
                    }
                }

                TechCommand::ClearActiveError => {
                    let mut st = ctx.state.lock().expect("tech state lock");
                    st.active_error = None;
                    drop(st);
                    ctx.notify_state();
                }

                TechCommand::RefreshMcpData => {
                    ctx.state.lock().expect("tech state lock").mcp_loading = true;
                    ctx.notify_state();
                    fetch_mcp_snapshot(&ctx, &client).await;
                }

                TechCommand::TestMcpHealth => {
                    let cfg = ctx.store.get();
                    let base = cfg.server_url.trim_end_matches('/');
                    ctx.state.lock().expect("tech state lock").mcp_loading = true;
                    ctx.notify_state();
                    let prm = client.get(format!("{base}/.well-known/oauth-protected-resource")).send().await;
                    let asm = client.get(format!("{base}/.well-known/oauth-authorization-server")).send().await;
                    let mut health = McpHealthResult {
                        ok: false,
                        tool_count: None,
                        message: "OAuth discovery failed".into(),
                    };
                    if let (Ok(pr), Ok(ar)) = (prm, asm) {
                        if pr.status().is_success() && ar.status().is_success() {
                            if !cfg.technician_token.trim().is_empty() {
                                let body = serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/list"});
                                match client
                                    .post(format!("{base}/mcp"))
                                    .bearer_auth(&cfg.technician_token)
                                    .json(&body)
                                    .send()
                                    .await
                                {
                                    Ok(mr) if mr.status().is_success() => {
                                        let cnt = mr
                                            .json::<serde_json::Value>()
                                            .await
                                            .ok()
                                            .and_then(|v| v.pointer("/result/tools")?.as_array().map(|a| a.len()));
                                        health = McpHealthResult {
                                            ok: true,
                                            tool_count: cnt,
                                            message: format!(
                                                "Online · OAuth 2.1 + PKCE verified{}",
                                                cnt.map(|n| format!(" · {n} MCP tools ready")).unwrap_or_default()
                                            ),
                                        };
                                    }
                                    Ok(mr) => {
                                        health.message = format!("MCP endpoint returned HTTP {}", mr.status());
                                    }
                                    Err(e) => {
                                        health.message = format!("MCP request failed: {e}");
                                    }
                                }
                            } else {
                                health = McpHealthResult {
                                    ok: true,
                                    tool_count: None,
                                    message: "OAuth 2.1 + PKCE discovery verified".into(),
                                };
                            }
                        } else {
                            health.message = format!("OAuth discovery HTTP {} / {}", pr.status(), ar.status());
                        }
                    }
                    {
                        let mut st = ctx.state.lock().expect("tech state lock");
                        st.mcp_health = Some(health);
                        st.mcp_loading = false;
                    }
                    ctx.notify_state();
                }

                TechCommand::CreateOAuthClient {
                    preset,
                    name,
                    redirect_uris,
                } => {
                    let cfg = ctx.store.get();
                    if cfg.technician_token.trim().is_empty() {
                        continue;
                    }
                    let base = cfg.server_url.trim_end_matches('/');
                    let mut body = serde_json::json!({ "preset": preset });
                    if let Some(n) = name.filter(|s| !s.trim().is_empty()) {
                        body["name"] = serde_json::json!(n.trim());
                    }
                    if let Some(uris) = redirect_uris.filter(|u| !u.is_empty()) {
                        body["redirectUris"] = serde_json::json!(uris);
                    }
                    match client
                        .post(format!("{base}/api/oauth/clients"))
                        .bearer_auth(&cfg.technician_token)
                        .json(&body)
                        .send()
                        .await
                    {
                        Ok(r) if r.status().is_success() => {
                            if let Ok(created) = r.json::<CreatedOAuthClientResult>().await {
                                let mut st = ctx.state.lock().expect("tech state lock");
                                st.revealed_oauth_client = Some(created);
                                st.status_banner = Some("OAuth app credentials created. Copy the secret now (shown once).".into());
                            }
                            fetch_mcp_snapshot(&ctx, &client).await;
                        }
                        Ok(r) => {
                            let txt = r.text().await.unwrap_or_default();
                            ctx.state.lock().expect("tech state lock").status_banner =
                                Some(format!("Failed creating OAuth app: {txt}"));
                            ctx.notify_state();
                        }
                        Err(e) => {
                            ctx.state.lock().expect("tech state lock").status_banner =
                                Some(format!("Network error creating OAuth app: {e}"));
                            ctx.notify_state();
                        }
                    }
                }

                TechCommand::DeleteOAuthClient(client_id) => {
                    let cfg = ctx.store.get();
                    let base = cfg.server_url.trim_end_matches('/');
                    let _ = client
                        .delete(format!("{base}/api/oauth/clients/{client_id}"))
                        .bearer_auth(&cfg.technician_token)
                        .send()
                        .await;
                    fetch_mcp_snapshot(&ctx, &client).await;
                }

                TechCommand::RevokeOAuthGrant(grant_id) => {
                    let cfg = ctx.store.get();
                    let base = cfg.server_url.trim_end_matches('/');
                    let _ = client
                        .delete(format!("{base}/api/oauth/grants/{grant_id}"))
                        .bearer_auth(&cfg.technician_token)
                        .send()
                        .await;
                    fetch_mcp_snapshot(&ctx, &client).await;
                }

                TechCommand::CreateApiToken(name) => {
                    let cfg = ctx.store.get();
                    if cfg.technician_token.trim().is_empty() {
                        continue;
                    }
                    let base = cfg.server_url.trim_end_matches('/');
                    let label = if name.trim().is_empty() {
                        "Desktop CLI".to_string()
                    } else {
                        name.trim().to_string()
                    };
                    match client
                        .post(format!("{base}/api/tokens"))
                        .bearer_auth(&cfg.technician_token)
                        .json(&serde_json::json!({ "name": label }))
                        .send()
                        .await
                    {
                        Ok(r) if r.status().is_success() => {
                            if let Ok(res) = r.json::<CreatedTokenJson>().await {
                                let mut st = ctx.state.lock().expect("tech state lock");
                                st.revealed_api_token = Some((res.token.name, res.raw_token));
                                st.status_banner = Some("API token created. Copy it now (shown once).".into());
                            }
                            fetch_mcp_snapshot(&ctx, &client).await;
                        }
                        Ok(r) => {
                            let txt = r.text().await.unwrap_or_default();
                            ctx.state.lock().expect("tech state lock").status_banner =
                                Some(format!("Failed creating token: {txt}"));
                            ctx.notify_state();
                        }
                        Err(e) => {
                            ctx.state.lock().expect("tech state lock").status_banner =
                                Some(format!("Network error creating token: {e}"));
                            ctx.notify_state();
                        }
                    }
                }

                TechCommand::RevokeApiToken(id) => {
                    let cfg = ctx.store.get();
                    let base = cfg.server_url.trim_end_matches('/');
                    let _ = client
                        .delete(format!("{base}/api/tokens/{id}"))
                        .bearer_auth(&cfg.technician_token)
                        .send()
                        .await;
                    fetch_mcp_snapshot(&ctx, &client).await;
                }

                TechCommand::ConfigureAntigravityLocal => {
                    let cfg = ctx.store.get();
                    let mcp_url = format!("{}/mcp", cfg.server_url.trim_end_matches('/'));
                    if crate::autostart::is_mas_sandboxed() {
                        let msg = format!(
                            "App Sandbox restricts writing to ~/.gemini. Run in Terminal: agy mcp add --type http deskbridge {mcp_url}"
                        );
                        ctx.state.lock().expect("tech state lock").status_banner = Some(msg);
                        ctx.notify_state();
                        continue;
                    }
                    let msg = if let Some(home) = dirs::home_dir() {
                        let cfg_path = home.join(".gemini").join("config").join("mcp_config.json");
                        if let Some(parent) = cfg_path.parent() {
                            let _ = fs::create_dir_all(parent);
                        }
                        let mut root = fs::read_to_string(&cfg_path)
                            .ok()
                            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                            .unwrap_or_else(|| serde_json::json!({}));
                        if !root.is_object() {
                            root = serde_json::json!({});
                        }
                        if root.get("mcpServers").and_then(|v| v.as_object()).is_none() {
                            root["mcpServers"] = serde_json::json!({});
                        }
                        root["mcpServers"]["deskbridge"] = serde_json::json!({ "serverUrl": mcp_url });
                        match serde_json::to_string_pretty(&root)
                            .map_err(|e| e.to_string())
                            .and_then(|txt| fs::write(&cfg_path, txt).map_err(|e| e.to_string()))
                        {
                            Ok(()) => format!("Configured DeskBridge MCP in {}. Restart Antigravity to sign in.", cfg_path.to_string_lossy()),
                            Err(e) => format!("Failed writing {}: {e}", cfg_path.to_string_lossy()),
                        }
                    } else {
                        "Could not locate home directory.".into()
                    };
                    ctx.state.lock().expect("tech state lock").status_banner = Some(msg);
                    ctx.notify_state();
                }

                TechCommand::DismissRevealedSecrets => {
                    let mut st = ctx.state.lock().expect("tech state lock");
                    st.revealed_oauth_client = None;
                    st.revealed_api_token = None;
                    drop(st);
                    ctx.notify_state();
                }

                TechCommand::OpenCloudflareOAuthTurn => {
                    let cfg = ctx.store.get();
                    if cfg.technician_token.trim().is_empty() {
                        continue;
                    }
                    let base = cfg.server_url.trim_end_matches('/');
                    let encoded_tok: String = url::form_urlencoded::byte_serialize(
                        cfg.technician_token.trim().as_bytes(),
                    )
                    .collect();
                    let url = format!(
                        "{base}/api/turn/cloudflare/oauth/start?return_to=desktop&token={encoded_tok}"
                    );
                    let _ = open::that(url);
                    ctx.state.lock().expect("tech state lock").status_banner = Some(
                        "Opened 1-click Cloudflare OAuth in your browser. Finish approving in Cloudflare, then click Refresh Status here.".into(),
                    );
                    ctx.notify_state();
                }

                TechCommand::RefreshTurnStatus => {
                    let cfg = ctx.store.get();
                    if cfg.technician_token.trim().is_empty() {
                        continue;
                    }
                    let base = cfg.server_url.trim_end_matches('/');
                    ctx.state.lock().expect("tech state lock").turn_busy = true;
                    ctx.notify_state();
                    match client
                        .get(format!("{base}/api/turn/cloudflare/status"))
                        .bearer_auth(&cfg.technician_token)
                        .send()
                        .await
                    {
                        Ok(r) if r.status().is_success() => {
                            if let Ok(parsed) = r.json::<TurnStatusResJson>().await {
                                let mut st = ctx.state.lock().expect("tech state lock");
                                if let Some(ts) = parsed.turn_status {
                                    if ts.configured {
                                        st.turn_requires_setup_banner = false;
                                        st.turn_accounts.clear();
                                        st.status_banner = Some(
                                            "Cloudflare Realtime TURN key connected and active.".into(),
                                        );
                                    }
                                    st.turn_status = Some(ts);
                                }
                            }
                        }
                        Ok(r) => {
                            let txt = r.text().await.unwrap_or_default();
                            ctx.state.lock().expect("tech state lock").status_banner =
                                Some(extract_api_error_message(&txt));
                        }
                        Err(e) => {
                            ctx.state.lock().expect("tech state lock").status_banner =
                                Some(format!("Network error checking TURN status: {e}"));
                        }
                    }
                    ctx.state.lock().expect("tech state lock").turn_busy = false;
                    ctx.notify_state();
                }

                TechCommand::ProvisionTurnWithToken {
                    api_token,
                    account_id,
                } => {
                    let cfg = ctx.store.get();
                    if cfg.technician_token.trim().is_empty() || api_token.trim().is_empty() {
                        continue;
                    }
                    let base = cfg.server_url.trim_end_matches('/');
                    {
                        let mut st = ctx.state.lock().expect("tech state lock");
                        st.turn_busy = true;
                        st.status_banner = None;
                    }
                    ctx.notify_state();

                    let payload = if let Some(aid) = account_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        serde_json::json!({ "apiToken": api_token.trim(), "accountId": aid })
                    } else {
                        serde_json::json!({ "apiToken": api_token.trim() })
                    };
                    match client
                        .post(format!("{base}/api/turn/cloudflare/provision-token"))
                        .bearer_auth(&cfg.technician_token)
                        .json(&payload)
                        .send()
                        .await
                    {
                        Ok(r) if r.status().is_success() => {
                            match r.json::<TurnStatusResJson>().await {
                                Ok(parsed) if parsed.needs_account_selection => {
                                    let mut st = ctx.state.lock().expect("tech state lock");
                                    st.turn_accounts = parsed.accounts;
                                    st.status_banner = Some(parsed.error.unwrap_or_else(|| {
                                        "Choose which Cloudflare account should host your TURN key.".into()
                                    }));
                                }
                                Ok(parsed) => {
                                    let mut st = ctx.state.lock().expect("tech state lock");
                                    st.turn_accounts.clear();
                                    st.turn_requires_setup_banner = false;
                                    if let Some(ts) = parsed.turn_status {
                                        st.turn_status = Some(ts);
                                    }
                                    st.status_banner = Some(
                                        "Cloudflare TURN key created and verified! Temporary token discarded.".into(),
                                    );
                                }
                                Err(e) => {
                                    ctx.state.lock().expect("tech state lock").status_banner =
                                        Some(format!("Invalid TURN response: {e}"));
                                }
                            }
                        }
                        Ok(r) => {
                            let txt = r.text().await.unwrap_or_default();
                            ctx.state.lock().expect("tech state lock").status_banner =
                                Some(extract_api_error_message(&txt));
                        }
                        Err(e) => {
                            ctx.state.lock().expect("tech state lock").status_banner =
                                Some(format!("Network error provisioning TURN key: {e}"));
                        }
                    }
                    ctx.state.lock().expect("tech state lock").turn_busy = false;
                    ctx.notify_state();
                }

                TechCommand::SaveManualTurnKey {
                    turn_key_id,
                    turn_api_token,
                } => {
                    let cfg = ctx.store.get();
                    if cfg.technician_token.trim().is_empty() {
                        continue;
                    }
                    let base = cfg.server_url.trim_end_matches('/');
                    {
                        let mut st = ctx.state.lock().expect("tech state lock");
                        st.turn_busy = true;
                        st.status_banner = None;
                    }
                    ctx.notify_state();

                    match client
                        .post(format!("{base}/api/turn/cloudflare/manual"))
                        .bearer_auth(&cfg.technician_token)
                        .json(&serde_json::json!({
                            "turnKeyId": turn_key_id.trim(),
                            "turnApiToken": turn_api_token.trim(),
                        }))
                        .send()
                        .await
                    {
                        Ok(r) if r.status().is_success() => {
                            if let Ok(parsed) = r.json::<TurnStatusResJson>().await {
                                let mut st = ctx.state.lock().expect("tech state lock");
                                st.turn_accounts.clear();
                                st.turn_requires_setup_banner = false;
                                if let Some(ts) = parsed.turn_status {
                                    st.turn_status = Some(ts);
                                }
                                let cnt = parsed.ice_server_count.unwrap_or(0);
                                st.status_banner = Some(format!(
                                    "Verified and linked Cloudflare TURN key ({cnt} ICE servers)."
                                ));
                            }
                        }
                        Ok(r) => {
                            let txt = r.text().await.unwrap_or_default();
                            ctx.state.lock().expect("tech state lock").status_banner =
                                Some(extract_api_error_message(&txt));
                        }
                        Err(e) => {
                            ctx.state.lock().expect("tech state lock").status_banner =
                                Some(format!("Network error saving manual TURN key: {e}"));
                        }
                    }
                    ctx.state.lock().expect("tech state lock").turn_busy = false;
                    ctx.notify_state();
                }

                TechCommand::TestTurnKey => {
                    let cfg = ctx.store.get();
                    if cfg.technician_token.trim().is_empty() {
                        continue;
                    }
                    let base = cfg.server_url.trim_end_matches('/');
                    ctx.state.lock().expect("tech state lock").turn_busy = true;
                    ctx.notify_state();

                    match client
                        .post(format!("{base}/api/turn/cloudflare/test"))
                        .bearer_auth(&cfg.technician_token)
                        .json(&serde_json::json!({}))
                        .send()
                        .await
                    {
                        Ok(r) if r.status().is_success() => {
                            if let Ok(parsed) = r.json::<TurnStatusResJson>().await {
                                let mut st = ctx.state.lock().expect("tech state lock");
                                if let Some(ts) = parsed.turn_status {
                                    st.turn_status = Some(ts);
                                }
                                let cnt = parsed.ice_server_count.unwrap_or(0);
                                st.status_banner = Some(format!(
                                    "Live Cloudflare TURN check passed ({cnt} ICE server entries)."
                                ));
                            }
                        }
                        Ok(r) => {
                            let txt = r.text().await.unwrap_or_default();
                            ctx.state.lock().expect("tech state lock").status_banner =
                                Some(extract_api_error_message(&txt));
                        }
                        Err(e) => {
                            ctx.state.lock().expect("tech state lock").status_banner =
                                Some(format!("Live TURN test error: {e}"));
                        }
                    }
                    ctx.state.lock().expect("tech state lock").turn_busy = false;
                    ctx.notify_state();
                }

                TechCommand::DisconnectTurnKey => {
                    let cfg = ctx.store.get();
                    if cfg.technician_token.trim().is_empty() {
                        continue;
                    }
                    let base = cfg.server_url.trim_end_matches('/');
                    ctx.state.lock().expect("tech state lock").turn_busy = true;
                    ctx.notify_state();

                    match client
                        .delete(format!("{base}/api/turn/cloudflare"))
                        .bearer_auth(&cfg.technician_token)
                        .send()
                        .await
                    {
                        Ok(r) if r.status().is_success() => {
                            if let Ok(parsed) = r.json::<TurnStatusResJson>().await {
                                let mut st = ctx.state.lock().expect("tech state lock");
                                st.turn_accounts.clear();
                                if let Some(ts) = parsed.turn_status {
                                    st.turn_status = Some(ts);
                                }
                                st.status_banner = Some(
                                    "Removed Cloudflare TURN key from your DeskBridge account.".into(),
                                );
                            }
                        }
                        Ok(r) => {
                            let txt = r.text().await.unwrap_or_default();
                            ctx.state.lock().expect("tech state lock").status_banner =
                                Some(extract_api_error_message(&txt));
                        }
                        Err(e) => {
                            ctx.state.lock().expect("tech state lock").status_banner =
                                Some(format!("Failed disconnecting TURN key: {e}"));
                        }
                    }
                    ctx.state.lock().expect("tech state lock").turn_busy = false;
                    ctx.notify_state();
                }

                TechCommand::RefreshRelayStatus => {
                    let cfg = ctx.store.get();
                    if cfg.technician_token.trim().is_empty() {
                        continue;
                    }
                    let base = cfg.server_url.trim_end_matches('/');
                    ctx.state.lock().expect("tech state lock").relay_busy = true;
                    ctx.notify_state();
                    match client
                        .get(format!("{base}/api/relay/status"))
                        .bearer_auth(&cfg.technician_token)
                        .send()
                        .await
                    {
                        Ok(r) if r.status().is_success() => {
                            if let Ok(parsed) = r.json::<RelayStatusResJson>().await {
                                if let Some(rs) = parsed.relay_status {
                                    let mut st = ctx.state.lock().expect("tech state lock");
                                    if rs.ready {
                                        st.turn_requires_setup_banner = false;
                                    }
                                    st.turn_status = Some(rs.turn_status.clone());
                                    st.relay_status = Some(rs);
                                }
                            }
                        }
                        Ok(r) => {
                            let txt = r.text().await.unwrap_or_default();
                            ctx.state.lock().expect("tech state lock").status_banner =
                                Some(extract_api_error_message(&txt));
                        }
                        Err(e) => {
                            ctx.state.lock().expect("tech state lock").status_banner =
                                Some(format!("Network error checking relay status: {e}"));
                        }
                    }
                    ctx.state.lock().expect("tech state lock").relay_busy = false;
                    ctx.notify_state();
                }

                TechCommand::SetRelayMode(mode) => {
                    let cfg = ctx.store.get();
                    if cfg.technician_token.trim().is_empty() {
                        continue;
                    }
                    let base = cfg.server_url.trim_end_matches('/');
                    ctx.state.lock().expect("tech state lock").relay_busy = true;
                    ctx.notify_state();
                    match client
                        .post(format!("{base}/api/relay/mode"))
                        .bearer_auth(&cfg.technician_token)
                        .json(&serde_json::json!({ "preferredMode": mode }))
                        .send()
                        .await
                    {
                        Ok(r) if r.status().is_success() => {
                            if let Ok(parsed) = r.json::<RelayStatusResJson>().await {
                                if let Some(rs) = parsed.relay_status {
                                    let mut st = ctx.state.lock().expect("tech state lock");
                                    if rs.ready {
                                        st.turn_requires_setup_banner = false;
                                    }
                                    st.turn_status = Some(rs.turn_status.clone());
                                    st.relay_status = Some(rs);
                                    st.status_banner = Some("Updated relay mode preference.".into());
                                }
                            }
                        }
                        Ok(r) => {
                            let txt = r.text().await.unwrap_or_default();
                            ctx.state.lock().expect("tech state lock").status_banner =
                                Some(extract_api_error_message(&txt));
                        }
                        Err(e) => {
                            ctx.state.lock().expect("tech state lock").status_banner =
                                Some(format!("Failed updating relay mode: {e}"));
                        }
                    }
                    ctx.state.lock().expect("tech state lock").relay_busy = false;
                    ctx.notify_state();
                }

                TechCommand::RefreshAdminOverview => {
                    let cfg = ctx.store.get();
                    if cfg.technician_token.trim().is_empty() {
                        continue;
                    }
                    let base = cfg.server_url.trim_end_matches('/');
                    {
                        let mut st = ctx.state.lock().expect("tech state lock");
                        st.admin_busy = true;
                        st.admin_error = None;
                    }
                    ctx.notify_state();
                    match client
                        .get(format!("{base}/api/admin/overview"))
                        .bearer_auth(&cfg.technician_token)
                        .send()
                        .await
                    {
                        Ok(r) if r.status().is_success() => {
                            if let Ok(ov) = r.json::<AdminOverviewStats>().await {
                                ctx.state.lock().expect("tech state lock").admin_stats = Some(ov);
                            }
                        }
                        Ok(r) => {
                            let txt = r.text().await.unwrap_or_default();
                            ctx.state.lock().expect("tech state lock").admin_error =
                                Some(extract_api_error_message(&txt));
                        }
                        Err(e) => {
                            ctx.state.lock().expect("tech state lock").admin_error =
                                Some(format!("Admin dashboard request failed: {e}"));
                        }
                    }
                    ctx.state.lock().expect("tech state lock").admin_busy = false;
                    ctx.notify_state();
                }

                TechCommand::ConfigureAdminInstanceTurn {
                    action,
                    turn_key_id,
                    turn_api_token,
                } => {
                    let cfg = ctx.store.get();
                    if cfg.technician_token.trim().is_empty() {
                        continue;
                    }
                    let base = cfg.server_url.trim_end_matches('/');
                    ctx.state.lock().expect("tech state lock").admin_busy = true;
                    ctx.notify_state();
                    match client
                        .post(format!("{base}/api/admin/turn"))
                        .bearer_auth(&cfg.technician_token)
                        .json(&serde_json::json!({
                            "action": action,
                            "turnKeyId": turn_key_id,
                            "turnApiToken": turn_api_token,
                        }))
                        .send()
                        .await
                    {
                        Ok(r) if r.status().is_success() => {
                            ctx.state.lock().expect("tech state lock").status_banner =
                                Some("Updated Instance Relay TURN configuration.".into());
                            let _ = ctx.cmd_tx.send(TechCommand::RefreshAdminOverview);
                            let _ = ctx.cmd_tx.send(TechCommand::RefreshRelayStatus);
                        }
                        Ok(r) => {
                            let txt = r.text().await.unwrap_or_default();
                            ctx.state.lock().expect("tech state lock").admin_error =
                                Some(extract_api_error_message(&txt));
                        }
                        Err(e) => {
                            ctx.state.lock().expect("tech state lock").admin_error =
                                Some(format!("Failed updating instance TURN: {e}"));
                        }
                    }
                    ctx.state.lock().expect("tech state lock").admin_busy = false;
                    ctx.notify_state();
                }

                TechCommand::AdminExternalIdGuard(action) => {
                    let cfg = ctx.store.get();
                    if cfg.technician_token.trim().is_empty() {
                        continue;
                    }
                    let base = cfg.server_url.trim_end_matches('/');
                    let _ = client
                        .post(format!("{base}/api/admin/external-id-guard"))
                        .bearer_auth(&cfg.technician_token)
                        .json(&serde_json::json!({ "action": action }))
                        .send()
                        .await;
                    let _ = ctx.cmd_tx.send(TechCommand::RefreshAdminOverview);
                }

                TechCommand::AdminRegisterTechnician { email, note } => {
                    let cfg = ctx.store.get();
                    if cfg.technician_token.trim().is_empty() {
                        continue;
                    }
                    let base = cfg.server_url.trim_end_matches('/');
                    {
                        let mut st = ctx.state.lock().expect("tech state lock");
                        st.admin_busy = true;
                        st.admin_error = None;
                    }
                    ctx.notify_state();
                    match client
                        .post(format!("{base}/api/admin/technicians"))
                        .bearer_auth(&cfg.technician_token)
                        .json(&serde_json::json!({
                            "email": email,
                            "note": note,
                        }))
                        .send()
                        .await
                    {
                        Ok(r) if r.status().is_success() => {
                            ctx.state.lock().expect("tech state lock").status_banner = Some(format!(
                                "Registered {email} as an authorized Technician across all sign-in providers."
                            ));
                            let _ = ctx.cmd_tx.send(TechCommand::RefreshAdminOverview);
                        }
                        Ok(r) => {
                            let txt = r.text().await.unwrap_or_default();
                            ctx.state.lock().expect("tech state lock").admin_error =
                                Some(extract_api_error_message(&txt));
                        }
                        Err(e) => {
                            ctx.state.lock().expect("tech state lock").admin_error =
                                Some(format!("Failed registering technician: {e}"));
                        }
                    }
                    ctx.state.lock().expect("tech state lock").admin_busy = false;
                    ctx.notify_state();
                }

                TechCommand::AdminRemoveTechnician(email) => {
                    let cfg = ctx.store.get();
                    if cfg.technician_token.trim().is_empty() {
                        continue;
                    }
                    let base = cfg.server_url.trim_end_matches('/');
                    {
                        let mut st = ctx.state.lock().expect("tech state lock");
                        st.admin_busy = true;
                        st.admin_error = None;
                    }
                    ctx.notify_state();
                    match client
                        .delete(format!("{base}/api/admin/technicians"))
                        .bearer_auth(&cfg.technician_token)
                        .json(&serde_json::json!({ "email": email }))
                        .send()
                        .await
                    {
                        Ok(r) if r.status().is_success() => {
                            ctx.state.lock().expect("tech state lock").status_banner =
                                Some(format!("Removed Technician access for {email}."));
                            let _ = ctx.cmd_tx.send(TechCommand::RefreshAdminOverview);
                        }
                        Ok(r) => {
                            let txt = r.text().await.unwrap_or_default();
                            ctx.state.lock().expect("tech state lock").admin_error =
                                Some(extract_api_error_message(&txt));
                        }
                        Err(e) => {
                            ctx.state.lock().expect("tech state lock").admin_error =
                                Some(format!("Failed removing technician: {e}"));
                        }
                    }
                    ctx.state.lock().expect("tech state lock").admin_busy = false;
                    ctx.notify_state();
                }

                TechCommand::SetAiMode(mode) => {
                    {
                        let mut st = ctx.state.lock().expect("tech state lock");
                        st.ai_mode = mode;
                        st.last_notice = Some(format!("AI Co-Pilot set to {}", mode.label()));
                    }
                    ctx.notify_state();
                }

                TechCommand::DecideAiApproval {
                    request_id,
                    approved,
                } => {
                    if let Some(tx) = &active_tx {
                        let _ = tx.send(TechAction::DecideAiApproval {
                            request_id,
                            approved,
                        });
                    }
                }

                TechCommand::RespondUacPrompt {
                    action,
                    username,
                    password,
                } => {
                    ctx.state.lock().expect("tech state lock").uac_action_busy = true;
                    ctx.notify_state();
                    if let Some(tx) = &active_tx {
                        let _ = tx.send(TechAction::RespondUacPrompt {
                            action,
                            username,
                            password,
                        });
                    }
                }

                TechCommand::ScanUserData => {
                    {
                        let mut st = ctx.state.lock().expect("tech state lock");
                        st.user_data_scanning = true;
                        st.user_data_scan_text = None;
                    }
                    ctx.notify_state();
                    if let Some(tx) = &active_tx {
                        let _ = tx.send(TechAction::ScanUserData);
                    }
                }

                TechCommand::ClearAnnotations => {
                    ctx.state.lock().expect("tech state lock").local_strokes.clear();
                    if let Some(tx) = &active_tx {
                        let _ = tx.send(TechAction::SendWire(WireMessage::AnnotateClear {}));
                    }
                    ctx.notify_state();
                }

                TechCommand::AddLocalStroke(stroke) => {
                    ctx.state.lock().expect("tech state lock").local_strokes.push(stroke.clone());
                    if let Some(tx) = &active_tx {
                        let _ = tx.send(TechAction::SendWire(WireMessage::AnnotateStroke { stroke }));
                    }
                    ctx.notify_state();
                }
            }
        }
    });
}

fn reset_viewer_state(ctx: &Arc<TechBackendContext>, err_opt: Option<AppError>) {
    if let Some(ref e) = err_opt {
        let _ = write_crash_log(e);
    }
    let mut st = ctx.state.lock().expect("tech state lock");
    st.phase = TechSessionPhase::Idle;
    st.active_code.clear();
    st.active_psk = None;
    st.session_note = None;
    st.join_url.clear();
    st.ws_connected = false;
    st.e2ee_verified = None;
    st.e2ee_confirmed = false;
    st.e2ee_mismatch = None;
    st.guest_info = None;
    st.displays.clear();
    st.active_display_id.clear();
    st.transport_path = TransportPath::CloudflareRelay;
    st.rtt_ms = None;
    st.fps = 0;
    st.input_locked = false;
    st.remote_cursor = None;
    if let Some(e) = err_opt {
        st.active_error = Some(e);
    }
    drop(st);
    ctx.notify_state();
}

#[allow(clippy::too_many_arguments)]
async fn run_tech_session(
    ctx: Arc<TechBackendContext>,
    viewer_id: u64,
    code: String,
    server_url: String,
    token: String,
    initial_psk: Option<String>,
    mut cancel_rx: watch::Receiver<bool>,
    mut act_rx: mpsc::UnboundedReceiver<TechAction>,
) {
    let http = crate::tls::build_http_client(Duration::from_secs(10));
    let mut ice_servers: Vec<IceServerConfig> = Vec::new();
    if let Ok(resp) = http
        .get(format!("{}/api/ice", server_url.trim_end_matches('/')))
        .bearer_auth(&token)
        .send()
        .await
    {
        if resp.status().is_success() {
            if let Ok(data) = resp.json::<IceApiJson>().await {
                ice_servers = data.ice_servers;
            }
        }
    }

    let ws_url = format!("{}/ws/session/{code}?role=technician", to_ws_origin(&server_url));
    let mut epoch: u64 = initial_epoch_seed();
    let mut effective_psk = initial_psk;
    let mut consecutive_failures: u32 = 0;
    let mut was_connected = false;

    loop {
        if *cancel_rx.borrow() || ctx.active_viewer_id.load(Ordering::SeqCst) != viewer_id {
            break;
        }
        if consecutive_failures > 0 {
            let delay_secs = (1u64 << (consecutive_failures - 1).min(3)).min(8);
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(delay_secs)) => {}
                _ = cancel_rx.changed() => {
                    if *cancel_rx.borrow() { break; }
                }
            }
            if *cancel_rx.borrow() || ctx.active_viewer_id.load(Ordering::SeqCst) != viewer_id {
                break;
            }
        }

        let ws_req = match ws_url.as_str().into_client_request() {
            Ok(mut req) => {
                if let Ok(val) = format!("Bearer {token}").parse() {
                    req.headers_mut().insert("Authorization", val);
                }
                req
            }
            Err(e) => {
                reset_viewer_state(
                    &ctx,
                    Some(AppError::by_code("DB-2004").with_technical(e.to_string())),
                );
                return;
            }
        };

        let ws_stream = match connect_async_tls_with_config(
            ws_req,
            None,
            false,
            Some(crate::tls::ws_connector()),
        )
        .await
        {
            Ok((stream, _)) => stream,
            Err(err) => {
                consecutive_failures += 1;
                let err_str = err.to_string();
                if !was_connected || consecutive_failures > 4 {
                    if ctx.active_viewer_id.load(Ordering::SeqCst) == viewer_id {
                        reset_viewer_state(&ctx, Some(classify_ws_connect_error(&err_str, was_connected)));
                    }
                    return;
                }
                continue;
            }
        };

        was_connected = true;
        consecutive_failures = 0;
        epoch += 1;

        let (mut ws_sink, mut ws_source) = ws_stream.split();
        let (ws_tx, mut ws_rx) = mpsc::channel::<Message>(64);
        let (writer_dead_tx, mut writer_dead_rx) = watch::channel(false);
        let mut writer_handle = Some(tokio::spawn(async move {
            while let Some(msg) = ws_rx.recv().await {
                match timeout(Duration::from_secs(10), ws_sink.send(msg)).await {
                    Ok(Ok(())) => {}
                    _ => break,
                }
            }
            let _ = writer_dead_tx.send(true);
        }));

        let (raw_out_tx, mut raw_out_rx) = mpsc::unbounded_channel::<String>();
        let (e2ee_out_tx, mut e2ee_out_rx) = mpsc::unbounded_channel::<WireMessage>();
        let (p2p_ev_tx, mut p2p_ev_rx) = mpsc::unbounded_channel::<P2pEvent>();
        let mut p2p_handle: Option<P2pHandle> = None;
        let rpc_waiters: Arc<Mutex<RpcWaiters>> = Arc::new(Mutex::new(RpcWaiters::default()));

        // Offload image decoding off the WS select loop
        let (dec_tx, mut dec_rx) = mpsc::channel::<DecodedRelayInput>(16);
        {
            let ctx_dec = Arc::clone(&ctx);
            let dec_viewer_id = viewer_id;
            tokio::spawn(async move {
                let mut last_seq: u64 = 0;
                while let Some(item) = dec_rx.recv().await {
                    if ctx_dec.active_viewer_id.load(Ordering::SeqCst) != dec_viewer_id {
                        break;
                    }
                    let is_full_frame = item.mime != "tiles";
                    if !is_full_frame
                        && item.seq > 1
                        && last_seq > 0
                        && item.seq <= last_seq
                        && last_seq - item.seq < 32
                    {
                        continue;
                    }
                    last_seq = item.seq;
                    let c_buf = Arc::clone(&ctx_dec.canvas);
                    let ok = tokio::task::spawn_blocking(move || {
                        let mut guard = c_buf.lock().expect("tech canvas lock");
                        apply_relay_frame_to_buffer(
                            &mut guard,
                            item.width,
                            item.height,
                            item.native_width,
                            item.native_height,
                            item.hdr,
                            &item.mime,
                            &item.data,
                            item.tiles.as_deref(),
                        )
                    })
                    .await
                    .unwrap_or(false);
                    if ok {
                        ctx_dec.notify_frame();
                    }
                }
            });
        }

        let mut e2ee = E2eePeerSession::new(&code, "technician", effective_psk.as_deref(), epoch);
        let hello = e2ee.create_hello();
        if let Ok(json) = serde_json::to_string(&WireMessage::E2eeHello(hello)) {
            let _ = raw_out_tx.send(json);
        }

        {
            let mut st = ctx.state.lock().expect("tech state lock");
            st.ws_connected = true;
            st.e2ee_verified = None;
            st.e2ee_confirmed = false;
            st.e2ee_mismatch = None;
            st.phase = TechSessionPhase::WaitingForGuest;
        }
        ctx.notify_state();

        let mut seen_peer_hellos: HashSet<String> = HashSet::new();
        let mut last_guest_hello: Option<crate::protocol::E2eeHelloMessage> = None;
        let mut consecutive_decrypt_failures: u32 = 0;
        let mut auto_resync_attempted = false;
        let mut ping_sent_at: Option<Instant> = None;
        let mut ping_interval = tokio::time::interval(Duration::from_secs(15));
        let mut fps_interval = tokio::time::interval(Duration::from_secs(1));
        let mut fps_frames: u32 = 0;
        let mut last_rx_at = tokio::time::Instant::now();
        let mut terminal_exit = false;
        let mut incoming_files: HashMap<String, IncomingRemoteFile> = HashMap::new();
        let mut forced_relay = ctx.store.get().preferences.network.transport_mode == "relay";
        let mut last_keyframe_req = Instant::now() - Duration::from_secs(5);

        loop {
            tokio::select! {
                _ = cancel_rx.changed() => {
                    if *cancel_rx.borrow() {
                        terminal_exit = true;
                        break;
                    }
                }

                _ = writer_dead_rx.changed() => {
                    break;
                }

                _ = fps_interval.tick() => {
                    let count = std::mem::take(&mut fps_frames);
                    let need_kf = {
                        let mut st = ctx.state.lock().expect("tech state lock");
                        let changed = st.fps != count;
                        st.fps = count;
                        let active_ready = st.phase == TechSessionPhase::Active && st.e2ee_confirmed;
                        drop(st);
                        if changed {
                            ctx.notify_state();
                        }
                        active_ready && !ctx.canvas.lock().expect("tech canvas lock").has_keyframe
                    };
                    if need_kf && last_keyframe_req.elapsed() >= Duration::from_millis(2000) {
                        last_keyframe_req = Instant::now();
                        let _ = e2ee_out_tx.send(WireMessage::SpecialAction {
                            action: "refresh_screen".into(),
                        });
                    }
                }

                _ = ping_interval.tick() => {
                    if last_rx_at.elapsed() > Duration::from_secs(45) {
                        consecutive_failures += 1;
                        break;
                    }
                    ping_sent_at = Some(Instant::now());
                    let _ = raw_out_tx.send("ping".into());
                }

                Some(p2p_ev) = p2p_ev_rx.recv() => {
                    match p2p_ev {
                        P2pEvent::LocalAnswer(sdp) => {
                            let _ = e2ee_out_tx.send(WireMessage::RtcAnswer { sdp });
                        }
                        P2pEvent::Connected { path } => {
                            {
                                let mut st = ctx.state.lock().expect("tech state lock");
                                st.transport_path = path;
                            }
                            ctx.notify_state();
                            let (is_relayed, transport_name) = match path {
                                TransportPath::TurnRelay => (true, "turn"),
                                _ => (false, "p2p"),
                            };
                            if is_relayed {
                                if let Ok(j) = serde_json::to_string(&WireMessage::RelayMode {
                                    active: true,
                                    transport: transport_name.into(),
                                }) {
                                    let _ = raw_out_tx.send(j);
                                }
                            }
                            let _ = e2ee_out_tx.send(WireMessage::SpecialAction {
                                action: "refresh_screen".into(),
                            });
                        }
                        P2pEvent::MediaReady => {
                            let _ = e2ee_out_tx.send(WireMessage::SpecialAction {
                                action: "refresh_screen".into(),
                            });
                        }
                        P2pEvent::PathChanged(path) => {
                            {
                                let mut st = ctx.state.lock().expect("tech state lock");
                                st.transport_path = path;
                            }
                            ctx.notify_state();
                        }
                        P2pEvent::InboundFrame { json } => {
                            last_rx_at = tokio::time::Instant::now();
                            if let Ok(WireMessage::E2eeFrame(enc_frame)) = serde_json::from_str::<WireMessage>(&json) {
                                if e2ee.is_ready()
                                    && enc_frame.epoch == e2ee.peer_epoch()
                                    && enc_frame.peer_epoch == e2ee.epoch
                                {
                                    match e2ee.decrypt(&enc_frame) {
                                        Ok(inner) => {
                                            consecutive_decrypt_failures = 0;
                                            auto_resync_attempted = false;
                                            handle_tech_decrypted_msg(
                                                inner,
                                                &ctx,
                                                &rpc_waiters,
                                                &e2ee_out_tx,
                                                &dec_tx,
                                                &ice_servers,
                                                forced_relay,
                                                &mut p2p_handle,
                                                &p2p_ev_tx,
                                                &mut fps_frames,
                                                &mut incoming_files,
                                                &mut last_keyframe_req,
                                            );
                                        }
                                        Err(err) => {
                                            if err.code == E2eeErrorCode::ReplayDetected {
                                                continue;
                                            }
                                            consecutive_decrypt_failures += 1;
                                            if consecutive_decrypt_failures >= 3 {
                                                let app_err = AppError::by_code("DB-3003").with_technical(err.message.clone());
                                                let mut st = ctx.state.lock().expect("tech state lock");
                                                st.active_error = Some(app_err);
                                                drop(st);
                                                ctx.notify_state();
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        P2pEvent::LocalOffer(_) => {}
                        P2pEvent::Disconnected { .. } => {
                            p2p_handle = None;
                            {
                                let mut st = ctx.state.lock().expect("tech state lock");
                                st.transport_path = TransportPath::CloudflareRelay;
                            }
                            ctx.notify_state();
                            let _ = e2ee_out_tx.send(WireMessage::TransportMode { mode: "relay".into() });
                            if let Ok(j) = serde_json::to_string(&WireMessage::RelayMode {
                                active: true,
                                transport: "ws".into(),
                            }) {
                                let _ = raw_out_tx.send(j);
                            }
                        }
                    }
                }

                Some(raw_json) = raw_out_rx.recv() => {
                    if ws_tx.send(Message::Text(raw_json.into())).await.is_err() {
                        break;
                    }
                }

                Some(wire_msg) = e2ee_out_rx.recv() => {
                    if e2ee.is_ready() {
                        let direct_allowed = !is_signaling_msg(&wire_msg);
                        if let Ok(frame) = e2ee.encrypt(&wire_msg) {
                            if let Ok(json) = serde_json::to_string(&WireMessage::E2eeFrame(frame)) {
                                let sent_direct = direct_allowed
                                    && p2p_handle
                                        .as_ref()
                                        .is_some_and(|p| p.try_send_control(json.clone()));
                                if !sent_direct && ws_tx.send(Message::Text(json.into())).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                }

                Some(action) = act_rx.recv() => {
                    match action {
                        TechAction::SendWire(msg) => {
                            let _ = e2ee_out_tx.send(msg);
                        }
                        TechAction::SetTransportRelayOnly(relay_only) => {
                            forced_relay = relay_only;
                            if relay_only {
                                if let Some(h) = p2p_handle.take() {
                                    h.shutdown();
                                }
                                {
                                    let mut st = ctx.state.lock().expect("tech state lock");
                                    st.transport_path = TransportPath::CloudflareRelay;
                                }
                                ctx.notify_state();
                                let _ = e2ee_out_tx.send(WireMessage::TransportMode { mode: "relay".into() });
                                if let Ok(j) = serde_json::to_string(&WireMessage::RelayMode {
                                    active: true,
                                    transport: "ws".into(),
                                }) {
                                    let _ = raw_out_tx.send(j);
                                }
                            } else {
                                let _ = e2ee_out_tx.send(WireMessage::TransportMode { mode: "webrtc".into() });
                                if let Ok(j) = serde_json::to_string(&WireMessage::RelayMode {
                                    active: false,
                                    transport: "p2p".into(),
                                }) {
                                    let _ = raw_out_tx.send(j);
                                }
                            }
                        }
                        TechAction::RenegotiateSasOnly => {
                            if let Some(h) = p2p_handle.take() {
                                h.shutdown();
                            }
                            effective_psk = None;
                            ctx.store.remove_session_psk(&code);
                            epoch += 1;
                            e2ee = E2eePeerSession::new(&code, "technician", None, epoch);
                            seen_peer_hellos.clear();
                            consecutive_decrypt_failures = 0;
                            auto_resync_attempted = false;
                            {
                                let mut st = ctx.state.lock().expect("tech state lock");
                                st.session_psks.remove(&code);
                                st.active_psk = None;
                                st.e2ee_mismatch = None;
                                st.e2ee_verified = None;
                                st.e2ee_confirmed = false;
                                st.active_error = None;
                                st.join_url = format!(
                                    "{}/join/{}",
                                    server_url.trim_end_matches('/'),
                                    format_session_code(&code)
                                );
                            }
                            ctx.notify_state();
                            let h = e2ee.create_hello();
                            if let Ok(j) = serde_json::to_string(&WireMessage::E2eeHello(h)) {
                                let _ = raw_out_tx.send(j);
                            }
                        }
                        TechAction::RetryWithPsk(psk) => {
                            if let Some(h) = p2p_handle.take() {
                                h.shutdown();
                            }
                            effective_psk = Some(psk.clone());
                            epoch += 1;
                            e2ee = E2eePeerSession::new(&code, "technician", Some(&psk), epoch);
                            seen_peer_hellos.clear();
                            consecutive_decrypt_failures = 0;
                            auto_resync_attempted = false;
                            {
                                let mut st = ctx.state.lock().expect("tech state lock");
                                st.active_psk = Some(psk.clone());
                                st.e2ee_mismatch = None;
                                st.e2ee_verified = None;
                                st.e2ee_confirmed = false;
                                st.active_error = None;
                                st.last_notice = Some("Applying Security Key (#k=) & reconnecting...".into());
                                st.last_notice_is_warning = false;
                                st.join_url = format!(
                                    "{}/join/{}#k={}",
                                    server_url.trim_end_matches('/'),
                                    format_session_code(&code),
                                    psk
                                );
                            }
                            ctx.notify_state();
                            let h = e2ee.create_hello();
                            let completed_cached = if let Some(ref guest_hello) = last_guest_hello {
                                if guest_hello.has_psk {
                                    match e2ee.complete_handshake(guest_hello) {
                                        Ok(verified) => {
                                            let key = format!(
                                                "{}:{}:{}:{}",
                                                guest_hello.epoch,
                                                guest_hello.nonce,
                                                guest_hello.public_key,
                                                u8::from(guest_hello.has_psk)
                                            );
                                            seen_peer_hellos.insert(key);
                                            if let Some(reply_hello) = verified.reply_hello.clone() {
                                                if let Ok(j) = serde_json::to_string(
                                                    &WireMessage::E2eeHello(reply_hello),
                                                ) {
                                                    if ws_tx.send(Message::Text(j.into())).await.is_err() {
                                                        break;
                                                    }
                                                }
                                            }
                                            {
                                                let mut st = ctx.state.lock().expect("tech state lock");
                                                st.e2ee_verified = Some(verified);
                                                st.e2ee_mismatch = None;
                                                st.active_error = None;
                                            }
                                            ctx.notify_state();
                                            let _ = e2ee_out_tx.send(WireMessage::E2eeReady {
                                                role: "technician".into(),
                                                ts: now_ms(),
                                            });
                                            true
                                        }
                                        Err(_) => false,
                                    }
                                } else {
                                    false
                                }
                            } else {
                                false
                            };
                            if !completed_cached {
                                if let Ok(j) = serde_json::to_string(&WireMessage::E2eeHello(h)) {
                                    let _ = raw_out_tx.send(j);
                                }
                            }
                        }
                        TechAction::EndSession => {
                            if let Some(h) = p2p_handle.take() {
                                h.shutdown();
                            }
                            if let Ok(j) = serde_json::to_string(&WireMessage::SessionEnd {
                                reason: Some("Ended by Technician".into()),
                            }) {
                                let _ = ws_tx.try_send(Message::Text(j.into()));
                            }
                            terminal_exit = true;
                            break;
                        }
                        TechAction::DecideAiApproval {
                            request_id,
                            approved,
                        } => {
                            rpc_waiters
                                .lock()
                                .expect("waiters lock")
                                .decide_approval(&request_id, approved);
                        }
                        TechAction::RespondUacPrompt {
                            action,
                            username,
                            password,
                        } => {
                            let req_id = format!("ui-uac-{}", now_ms());
                            let _ = e2ee_out_tx.send(WireMessage::UacRespondReq {
                                request_id: req_id,
                                action,
                                username,
                                password,
                                allow_keyboard_fallback: Some(true),
                            });
                        }
                        TechAction::ScanUserData => {
                            let is_mac = ctx
                                .state
                                .lock()
                                .expect("tech state lock")
                                .guest_info
                                .as_ref()
                                .map(|g| g.platform == "darwin")
                                .unwrap_or(false);
                            let cmd = if is_mac {
                                "ls -lh ~/Desktop ~/Documents ~/Downloads ~/Pictures 2>/dev/null; echo '---VOLUMES---'; ls -la /Volumes 2>/dev/null".to_string()
                            } else {
                                "Get-ChildItem -Path \"$env:USERPROFILE\\Desktop\",\"$env:USERPROFILE\\Documents\",\"$env:USERPROFILE\\Downloads\",\"$env:USERPROFILE\\Pictures\" -ErrorAction SilentlyContinue | Select-Object DirectoryName,Name,Length | Format-Table -AutoSize | Out-String -Width 140; Get-Volume | Where-Object DriveLetter | Select-Object DriveLetter,FileSystemLabel,DriveType,@{N='FreeGB';E={[math]::Round($_.SizeRemaining/1GB,1)}},@{N='TotalGB';E={[math]::Round($_.Size/1GB,1)}} | Format-Table -AutoSize | Out-String".to_string()
                            };
                            let _ = e2ee_out_tx.send(WireMessage::TermExec {
                                request_id: format!("ui-scan-{}", now_ms()),
                                command: cmd,
                                cwd: None,
                                shell: Some(if is_mac { "bash" } else { "powershell" }.into()),
                                timeout_sec: Some(60),
                                run_as: None,
                            });
                        }
                    }
                }

                ws_item = ws_source.next() => {
                    let Some(Ok(frame)) = ws_item else {
                        consecutive_failures += 1;
                        break;
                    };
                    last_rx_at = tokio::time::Instant::now();
                    let text = match frame {
                        Message::Text(t) => t,
                        Message::Ping(p) => {
                            let _ = ws_tx.try_send(Message::Pong(p));
                            continue;
                        }
                        Message::Pong(_) => continue,
                        Message::Close(cf) => {
                            let code_num = cf.as_ref().map(|c| u16::from(c.code)).unwrap_or(1000);
                            let reason = cf.map(|c| c.reason.to_string()).filter(|s| !s.is_empty());
                            if matches!(code_num, 1000 | 4001 | 4004) {
                                if let Some(h) = p2p_handle.take() {
                                    h.shutdown();
                                }
                                if ctx.active_viewer_id.load(Ordering::SeqCst) == viewer_id {
                                    let app_err = match code_num {
                                        4001 => AppError::by_code("DB-1005"),
                                        4004 => AppError::by_code("DB-1004").with_message(
                                            reason.unwrap_or_else(|| "Support session ended or expired.".into()),
                                        ),
                                        _ => AppError::by_code("DB-1004").with_message(
                                            reason.unwrap_or_else(|| "Support session closed cleanly.".into()),
                                        ),
                                    };
                                    reset_viewer_state(&ctx, Some(app_err));
                                }
                                return;
                            }
                            consecutive_failures += 1;
                            break;
                        }
                        _ => continue,
                    };

                    if text == "pong" {
                        if let Some(sent) = ping_sent_at.take() {
                            let rtt = sent.elapsed().as_millis().max(1) as u64;
                            let mut st = ctx.state.lock().expect("tech state lock");
                            st.rtt_ms = Some(rtt);
                            drop(st);
                            ctx.notify_state();
                        }
                        continue;
                    }

                    let Ok(outer) = serde_json::from_str::<WireMessage>(&text) else {
                        continue;
                    };

                    match outer {
                        WireMessage::SessionState { session } => {
                            let mut st = ctx.state.lock().expect("tech state lock");
                            if session.guest_info.is_some() {
                                st.guest_info = session.guest_info.clone();
                            }
                            st.permissions = session.permissions.clone();
                            st.phase = match session.status.as_str() {
                                "active" => TechSessionPhase::Active,
                                "paused" => TechSessionPhase::Paused,
                                "pending_consent" => TechSessionPhase::PendingConsent,
                                _ => TechSessionPhase::WaitingForGuest,
                            };
                            drop(st);
                            ctx.notify_state();
                        }
                        WireMessage::PeerJoined { role, .. } => {
                            if role == "guest" {
                                let mut st = ctx.state.lock().expect("tech state lock");
                                st.last_notice = Some("Guest joined session tunnel".into());
                                drop(st);
                                ctx.notify_state();
                            }
                        }
                        WireMessage::PeerLeft { role, .. } => {
                            if role == "guest" {
                                if let Some(h) = p2p_handle.take() {
                                    h.shutdown();
                                }
                                seen_peer_hellos.clear();
                                last_guest_hello = None;
                                consecutive_decrypt_failures = 0;
                                auto_resync_attempted = false;
                                epoch += 1;
                                e2ee = E2eePeerSession::new(&code, "technician", effective_psk.as_deref(), epoch);
                                {
                                    let mut st = ctx.state.lock().expect("tech state lock");
                                    st.phase = TechSessionPhase::WaitingForGuest;
                                    st.e2ee_confirmed = false;
                                    st.e2ee_verified = None;
                                    st.e2ee_mismatch = None;
                                    st.guest_info = None;
                                    st.remote_cursor = None;
                                    st.transport_path = TransportPath::CloudflareRelay;
                                    st.last_notice = Some("Guest disconnected — waiting to reconnect".into());
                                    st.last_notice_is_warning = true;
                                }
                                ctx.notify_state();
                                let h = e2ee.create_hello();
                                if let Ok(j) = serde_json::to_string(&WireMessage::E2eeHello(h)) {
                                    let _ = raw_out_tx.send(j);
                                }
                            }
                        }
                        WireMessage::SessionEnd { reason } => {
                            if let Some(h) = p2p_handle.take() {
                                h.shutdown();
                            }
                            if ctx.active_viewer_id.load(Ordering::SeqCst) == viewer_id {
                                let app_err = reason
                                    .as_deref()
                                    .map(classify_server_message)
                                    .unwrap_or_else(|| AppError::by_code("DB-1004"));
                                reset_viewer_state(&ctx, Some(app_err));
                            }
                            return;
                        }
                        WireMessage::Error { message, .. } => {
                            let app_err = classify_server_message(&message);
                            let mut st = ctx.state.lock().expect("tech state lock");
                            st.active_error = Some(app_err);
                            drop(st);
                            ctx.notify_state();
                        }
                        WireMessage::RelayStatus {
                            paused,
                            exhausted,
                            message,
                            ..
                        } => {
                            if exhausted.unwrap_or(false) || paused.unwrap_or(false) {
                                let mut st = ctx.state.lock().expect("tech state lock");
                                st.last_notice = Some(message.unwrap_or_else(|| {
                                    "Edge relay throttled — Direct P2P stays active.".into()
                                }));
                                st.last_notice_is_warning = true;
                                drop(st);
                                ctx.notify_state();
                            }
                        }
                        WireMessage::E2eeHello(peer_hello) => {
                            if peer_hello.role != "guest" {
                                continue;
                            }
                            last_guest_hello = Some(peer_hello.clone());
                            let key = format!(
                                "{}:{}:{}:{}",
                                peer_hello.epoch,
                                peer_hello.nonce,
                                peer_hello.public_key,
                                u8::from(peer_hello.has_psk)
                            );
                            if !seen_peer_hellos.insert(key) {
                                continue;
                            }
                            let handshake_res = if e2ee.is_ready() {
                                if let Some(h) = p2p_handle.take() {
                                    h.shutdown();
                                }
                                e2ee.rekey_for_peer_hello(&peer_hello)
                            } else {
                                e2ee.complete_handshake(&peer_hello)
                            };
                            match handshake_res {
                                Ok(verified) => {
                                    // Send reply_hello directly onto ws_tx before queuing E2eeReady
                                    // so the Guest always receives ML-KEM ciphertext before encrypted frames.
                                    if let Some(reply_hello) = verified.reply_hello.clone() {
                                        if let Ok(j) = serde_json::to_string(&WireMessage::E2eeHello(reply_hello)) {
                                            if ws_tx.send(Message::Text(j.into())).await.is_err() {
                                                break;
                                            }
                                        }
                                    }
                                    consecutive_decrypt_failures = 0;
                                    auto_resync_attempted = false;
                                    {
                                        let mut st = ctx.state.lock().expect("tech state lock");
                                        st.e2ee_verified = Some(verified);
                                        st.e2ee_mismatch = None;
                                        st.active_error = None;
                                    }
                                    ctx.notify_state();
                                    let _ = e2ee_out_tx.send(WireMessage::E2eeReady {
                                        role: "technician".into(),
                                        ts: now_ms(),
                                    });
                                }
                                Err(err) => {
                                    let mut st = ctx.state.lock().expect("tech state lock");
                                    if err.code == E2eeErrorCode::PskMismatch {
                                        st.e2ee_mismatch = Some(err.message.clone());
                                        st.active_error = None;
                                    } else {
                                        st.active_error =
                                            Some(AppError::by_code("DB-3002").with_technical(err.message.clone()));
                                    }
                                    drop(st);
                                    ctx.notify_state();
                                }
                            }
                        }
                        WireMessage::McpRpcReq {
                            request_id,
                            tool,
                            args,
                            timeout_ms,
                            approval_timeout_ms,
                        } => {
                            spawn_mcp_rpc_handler(
                                Arc::clone(&ctx),
                                Arc::clone(&rpc_waiters),
                                raw_out_tx.clone(),
                                e2ee_out_tx.clone(),
                                request_id,
                                tool,
                                args,
                                timeout_ms,
                                approval_timeout_ms,
                            );
                        }
                        WireMessage::McpRpcCancel { request_id, .. } => {
                            rpc_waiters
                                .lock()
                                .expect("waiters lock")
                                .cancel_approval(&request_id);
                            {
                                let mut st = ctx.state.lock().expect("tech state lock");
                                st.pending_ai_approvals.retain(|p| p.id != request_id);
                            }
                            ctx.notify_state();
                        }
                        WireMessage::E2eeFrame(enc_frame) => {
                            if !e2ee.is_ready()
                                || enc_frame.epoch != e2ee.peer_epoch()
                                || enc_frame.peer_epoch != e2ee.epoch
                            {
                                continue;
                            }
                            match e2ee.decrypt(&enc_frame) {
                                Ok(inner) => {
                                    consecutive_decrypt_failures = 0;
                                    auto_resync_attempted = false;
                                    handle_tech_decrypted_msg(
                                        inner,
                                        &ctx,
                                        &rpc_waiters,
                                        &e2ee_out_tx,
                                        &dec_tx,
                                        &ice_servers,
                                        forced_relay,
                                        &mut p2p_handle,
                                        &p2p_ev_tx,
                                        &mut fps_frames,
                                        &mut incoming_files,
                                        &mut last_keyframe_req,
                                    );
                                }
                                Err(err) => {
                                    if err.code == E2eeErrorCode::ReplayDetected {
                                        continue;
                                    }
                                    consecutive_decrypt_failures += 1;
                                    let confirmed = ctx.state.lock().expect("tech state lock").e2ee_confirmed;
                                    if !confirmed && !auto_resync_attempted {
                                        auto_resync_attempted = true;
                                        if let Some(h) = p2p_handle.take() {
                                            h.shutdown();
                                        }
                                        epoch += 1;
                                        e2ee = E2eePeerSession::new(
                                            &code,
                                            "technician",
                                            effective_psk.as_deref(),
                                            epoch,
                                        );
                                        seen_peer_hellos.clear();
                                        let h = e2ee.create_hello();
                                        if let Ok(j) = serde_json::to_string(&WireMessage::E2eeHello(h)) {
                                            let _ = raw_out_tx.send(j);
                                        }
                                    } else if consecutive_decrypt_failures >= 3 || auto_resync_attempted {
                                        let app_err =
                                            AppError::by_code("DB-3003").with_technical(err.message.clone());
                                        let mut st = ctx.state.lock().expect("tech state lock");
                                        st.active_error = Some(app_err);
                                        drop(st);
                                        ctx.notify_state();
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }

        if let Some(h) = p2p_handle.take() {
            h.shutdown();
        }
        drop(ws_tx);
        if let Some(h) = writer_handle.take() {
            let _ = timeout(Duration::from_millis(150), h).await;
        }
        if terminal_exit || *cancel_rx.borrow() || ctx.active_viewer_id.load(Ordering::SeqCst) != viewer_id {
            break;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_tech_decrypted_msg(
    inner: WireMessage,
    ctx: &Arc<TechBackendContext>,
    rpc_waiters: &Arc<Mutex<RpcWaiters>>,
    e2ee_out_tx: &mpsc::UnboundedSender<WireMessage>,
    dec_tx: &mpsc::Sender<DecodedRelayInput>,
    ice_servers: &[IceServerConfig],
    forced_relay: bool,
    p2p_handle: &mut Option<P2pHandle>,
    p2p_ev_tx: &mpsc::UnboundedSender<P2pEvent>,
    fps_frames: &mut u32,
    incoming_files: &mut HashMap<String, IncomingRemoteFile>,
    last_keyframe_req: &mut Instant,
) {
    match inner {
        WireMessage::E2eeReady { .. } => {
            {
                let mut st = ctx.state.lock().expect("tech state lock");
                st.e2ee_confirmed = true;
                st.e2ee_mismatch = None;
                st.last_notice = Some("End-to-end encryption verified".into());
            }
            ctx.notify_state();
            if !forced_relay {
                let _ = e2ee_out_tx.send(WireMessage::RtcConfig {
                    ice_servers: ice_servers.to_vec(),
                });
            }
            if !ctx.canvas.lock().expect("tech canvas lock").has_keyframe {
                *last_keyframe_req = Instant::now();
                let _ = e2ee_out_tx.send(WireMessage::SpecialAction {
                    action: "refresh_screen".into(),
                });
            }
        }
        WireMessage::GuestHello { guest_info } => {
            let mut st = ctx.state.lock().expect("tech state lock");
            if !guest_info.displays.is_empty() {
                if st.active_display_id.is_empty() {
                    st.active_display_id = guest_info
                        .displays
                        .iter()
                        .find(|d| d.is_primary)
                        .or_else(|| guest_info.displays.first())
                        .map(|d| d.id.clone())
                        .unwrap_or_default();
                }
                st.displays = guest_info.displays.clone();
            }
            st.guest_info = Some(guest_info);
            drop(st);
            ctx.notify_state();
        }
        WireMessage::ConsentResponse {
            accepted,
            permissions,
            reason,
        } => {
            let mut st = ctx.state.lock().expect("tech state lock");
            if accepted {
                st.phase = TechSessionPhase::Active;
                st.permissions = permissions;
                st.active_error = None;
                st.last_notice = Some("Guest approved remote support!".into());
            } else {
                st.phase = TechSessionPhase::WaitingForGuest;
                st.active_error = Some(AppError::by_code("DB-1006").with_message(
                    reason.unwrap_or_else(|| "Guest declined the remote support request.".into()),
                ));
            }
            drop(st);
            ctx.notify_state();
        }
        WireMessage::PermissionsUpdate { permissions } => {
            let mut st = ctx.state.lock().expect("tech state lock");
            st.permissions = permissions;
            drop(st);
            ctx.notify_state();
        }
        WireMessage::SessionPause { paused } => {
            let mut st = ctx.state.lock().expect("tech state lock");
            st.phase = if paused {
                TechSessionPhase::Paused
            } else {
                TechSessionPhase::Active
            };
            drop(st);
            ctx.notify_state();
        }
        WireMessage::DisplayList {
            displays,
            active_display_id,
        } => {
            let mut st = ctx.state.lock().expect("tech state lock");
            st.displays = displays;
            st.active_display_id = active_display_id;
            drop(st);
            ctx.notify_state();
        }
        WireMessage::CursorShape {
            visible,
            kind,
            bitmap,
        } => {
            let mut st = ctx.state.lock().expect("tech state lock");
            st.remote_cursor = Some(RemoteCursorState {
                visible,
                kind,
                bitmap,
            });
        }
        WireMessage::TransportMode { mode } => {
            if mode == "relay" {
                let mut st = ctx.state.lock().expect("tech state lock");
                st.transport_path = TransportPath::CloudflareRelay;
                drop(st);
                ctx.notify_state();
            }
        }
        WireMessage::RtcOffer { sdp } => {
            if !forced_relay {
                if let Some(old) = p2p_handle.take() {
                    old.shutdown();
                }
                *p2p_handle = Some(spawn_p2p_answerer(
                    sdp,
                    ice_servers.to_vec(),
                    p2p_ev_tx.clone(),
                ));
            }
        }
        WireMessage::RtcIce { candidate } => {
            if let Some(p2p) = p2p_handle.as_ref() {
                p2p.add_remote_ice(candidate.candidate);
            }
        }
        WireMessage::RelayFrame {
            width,
            height,
            native_width,
            native_height,
            hdr,
            mime,
            data,
            tiles,
            seq,
            ..
        } => {
            *fps_frames += 1;
            if mime == "tiles" && !ctx.canvas.lock().expect("tech canvas lock").has_keyframe {
                if last_keyframe_req.elapsed() >= Duration::from_millis(1500) {
                    *last_keyframe_req = Instant::now();
                    let _ = e2ee_out_tx.send(WireMessage::SpecialAction {
                        action: "refresh_screen".into(),
                    });
                }
                return;
            }
            let _ = dec_tx.try_send(DecodedRelayInput {
                width,
                height,
                native_width: native_width.unwrap_or(width),
                native_height: native_height.unwrap_or(height),
                hdr: hdr.unwrap_or(false),
                mime,
                data,
                tiles,
                seq,
            });
        }
        WireMessage::ChatMessage { message } => {
            let mut st = ctx.state.lock().expect("tech state lock");
            let from_guest = message.sender == "guest";
            st.chat_messages.push(message);
            if from_guest {
                st.unread_chat += 1;
            }
            drop(st);
            ctx.notify_state();
        }
        WireMessage::ClipboardSync { text } => {
            if let Some(tx) = rpc_waiters.lock().expect("waiters lock").clipboard.pop() {
                let _ = tx.send(text.clone());
            }
            let mut copied = false;
            if let Ok(mut cb) = arboard::Clipboard::new() {
                copied = cb.set_text(text).is_ok();
            }
            let mut st = ctx.state.lock().expect("tech state lock");
            st.last_notice = Some(if copied {
                "Copied Guest clipboard to your clipboard".into()
            } else {
                "Received Guest clipboard".into()
            });
            drop(st);
            ctx.notify_state();
        }
        WireMessage::FsListRes { request_id, result } => {
            if let Some(tx) = rpc_waiters.lock().expect("waiters lock").fs_list.remove(&request_id) {
                let _ = tx.send(result);
                return;
            }
            let mut st = ctx.state.lock().expect("tech state lock");
            st.fs_loading = false;
            st.fs_path = result.path;
            st.fs_parent = result.parent_path;
            st.fs_shortcuts = result.shortcuts;
            st.fs_entries = result.entries;
            st.fs_error = result.error;
            drop(st);
            ctx.notify_state();
        }
        WireMessage::FsMkdirRes { result, .. } => {
            if result.ok {
                let path = ctx.state.lock().expect("tech state lock").fs_path.clone();
                let _ = e2ee_out_tx.send(WireMessage::FsListReq {
                    request_id: format!("fs-{}", now_ms()),
                    path: (!path.is_empty()).then_some(path),
                });
            } else {
                let mut st = ctx.state.lock().expect("tech state lock");
                st.last_notice = Some(result.error.unwrap_or_else(|| "Folder create failed".into()));
                drop(st);
                ctx.notify_state();
            }
        }
        WireMessage::FileOffer {
            transfer_id,
            direction,
            file_name,
            total_size,
            full_size,
            total_chunks,
            ..
        } if direction == "to_tech" => {
            if rpc_waiters
                .lock()
                .expect("waiters lock")
                .handle_file_offer(&transfer_id, &file_name, total_size, full_size, total_chunks)
            {
                return;
            }
            let count = total_chunks.max(1).min(50_000) as usize;
            incoming_files.insert(
                transfer_id.clone(),
                IncomingRemoteFile {
                    file_name,
                    total_chunks: count as u64,
                    total_size,
                    chunks: vec![None; count],
                    received: 0,
                    bytes_received: 0,
                },
            );
        }
        WireMessage::FileChunk {
            transfer_id,
            index,
            data,
        } => {
            if rpc_waiters
                .lock()
                .expect("waiters lock")
                .handle_file_chunk(&transfer_id, index, &data)
            {
                return;
            }
            if let Some(buf) = incoming_files.get_mut(&transfer_id) {
                if (index as usize) < buf.chunks.len() && buf.chunks[index as usize].is_none() {
                    if let Ok(bytes) = B64.decode(data.trim()) {
                        buf.bytes_received += bytes.len() as u64;
                        buf.chunks[index as usize] = Some(bytes);
                        buf.received += 1;
                        let pct = ((buf.received * 99) / buf.total_chunks.max(1)).min(99) as u8;
                        let mut st = ctx.state.lock().expect("tech state lock");
                        if let Some(t) = st.transfers.iter_mut().find(|t| t.transfer_id == transfer_id) {
                            t.progress_pct = pct;
                        }
                        drop(st);
                        ctx.notify_state();
                    }
                }
            }
        }
        WireMessage::FileComplete {
            transfer_id,
            saved_path,
            error,
        } => {
            if rpc_waiters
                .lock()
                .expect("waiters lock")
                .handle_file_complete(&transfer_id, saved_path.clone(), error.clone())
            {
                return;
            }
            let mut final_err = error;
            let mut final_saved = saved_path;
            if let Some(buf) = incoming_files.remove(&transfer_id) {
                if final_err.is_none()
                    && buf.received == buf.total_chunks
                    && buf.bytes_received == buf.total_size
                {
                    let dl_dir = dirs::download_dir().unwrap_or_else(std::env::temp_dir);
                    let safe = sanitize_filename(&buf.file_name);
                    let mut target = dl_dir.join(&safe);
                    if target.exists() {
                        target = dl_dir.join(format!("{}_{}", now_ms(), safe));
                    }
                    match File::create(&target) {
                        Ok(mut f) => {
                            let mut write_err = None;
                            for chunk in buf.chunks.into_iter().flatten() {
                                if let Err(e) = f.write_all(&chunk) {
                                    write_err = Some(e.to_string());
                                    break;
                                }
                            }
                            if let Some(we) = write_err {
                                final_err = Some(format!("Write failed: {we}"));
                            } else {
                                final_saved = Some(target.to_string_lossy().to_string());
                            }
                        }
                        Err(e) => {
                            final_err = Some(format!("Could not create download file: {e}"));
                        }
                    }
                } else if final_err.is_none() {
                    final_err = Some("Incomplete file transfer".into());
                }
            }

            {
                let mut st = ctx.state.lock().expect("tech state lock");
                if let Some(t) = st.transfers.iter_mut().find(|t| t.transfer_id == transfer_id) {
                    t.progress_pct = if final_err.is_none() { 100 } else { t.progress_pct };
                    t.status = if final_err.is_none() { "done".into() } else { "error".into() };
                    t.detail = final_err.clone().or(final_saved.clone());
                }
                if let Some(ref p) = final_saved {
                    st.last_notice = Some(format!("Saved: {p}"));
                } else if let Some(ref e) = final_err {
                    st.last_notice = Some(format!("Transfer error: {e}"));
                }
            }
            ctx.notify_state();
        }
        WireMessage::SysinfoRes {
            request_id,
            telemetry,
        } => {
            if let Some(tx) = rpc_waiters.lock().expect("waiters lock").sysinfo.remove(&request_id) {
                let _ = tx.send(telemetry);
                return;
            }
            let mut st = ctx.state.lock().expect("tech state lock");
            st.telemetry_loading = false;
            st.telemetry = Some(telemetry);
            drop(st);
            ctx.notify_state();
        }
        WireMessage::ProcessKillRes {
            request_id,
            ok,
            error,
            pid,
        } => {
            if let Some(tx) = rpc_waiters
                .lock()
                .expect("waiters lock")
                .process_kill
                .remove(&request_id)
            {
                let _ = tx.send((ok, error));
                return;
            }
            {
                let mut st = ctx.state.lock().expect("tech state lock");
                st.last_notice = Some(if ok {
                    format!("Ended process PID {pid}")
                } else {
                    error.unwrap_or_else(|| "Could not end process".into())
                });
            }
            ctx.notify_state();
            if ok {
                let _ = e2ee_out_tx.send(WireMessage::SysinfoReq {
                    request_id: format!("sys-{}", now_ms()),
                });
            }
        }
        WireMessage::TermOutput { request_id, output } => {
            if let Some(tx) = rpc_waiters
                .lock()
                .expect("waiters lock")
                .term_output
                .remove(&request_id)
            {
                let _ = tx.send(output);
                return;
            }
            if request_id.starts_with("ui-scan-") {
                let mut st = ctx.state.lock().expect("tech state lock");
                st.user_data_scanning = false;
                st.user_data_scan_text = Some(if !output.stdout.trim().is_empty() {
                    output.stdout
                } else {
                    output.stderr
                });
                drop(st);
                ctx.notify_state();
                return;
            }
            let mut st = ctx.state.lock().expect("tech state lock");
            st.term_cwd = output.cwd.clone();
            if let Some(entry) = st.term_entries.iter_mut().find(|e| e.id == request_id) {
                entry.stdout = output.stdout;
                entry.stderr = output.stderr;
                entry.exit_code = output.exit_code;
                entry.cwd = output.cwd;
                if output.shell.is_some() {
                    entry.shell = output.shell;
                }
                entry.running = false;
            }
            drop(st);
            ctx.notify_state();
        }
        WireMessage::TermJobStatus { request_id, job } => {
            if let Some(tx) = rpc_waiters.lock().expect("waiters lock").term_job.remove(&request_id) {
                let _ = tx.send(job);
            }
        }
        WireMessage::WindowsListRes {
            request_id,
            display_id,
            windows,
        } => {
            if let Some(tx) = rpc_waiters
                .lock()
                .expect("waiters lock")
                .windows_list
                .remove(&request_id)
            {
                let _ = tx.send((display_id, windows));
            }
        }
        WireMessage::DesktopState { snapshot } => {
            {
                let mut st = ctx.state.lock().expect("tech state lock");
                if let Some(g) = st.guest_info.as_mut() {
                    g.uac_prompt_active = Some(snapshot.uac_prompt_active);
                    g.active_desktop = Some(snapshot.active_desktop.clone());
                    g.can_interact_with_uac = Some(snapshot.can_interact_with_uac);
                    g.is_system = Some(snapshot.is_system);
                    g.is_elevated = Some(snapshot.is_elevated);
                    g.service_state = Some(snapshot.service_state.clone());
                }
                st.desktop_state = Some(snapshot);
            }
            ctx.notify_state();
        }
        WireMessage::UacStatusRes { request_id, status } => {
            {
                let mut st = ctx.state.lock().expect("tech state lock");
                if let Some(g) = st.guest_info.as_mut() {
                    g.uac_prompt_active = Some(status.uac_prompt_active);
                    g.active_desktop = Some(status.active_desktop.clone());
                    g.can_interact_with_uac = Some(status.can_interact_with_uac);
                    g.is_system = Some(status.is_system);
                    g.is_elevated = Some(status.is_elevated);
                    g.service_state = Some(status.service_state.clone());
                    g.uac_secure_desktop_enabled = Some(status.uac_secure_desktop_enabled);
                }
            }
            if let Some(tx) = rpc_waiters
                .lock()
                .expect("waiters lock")
                .uac_status
                .remove(&request_id)
            {
                let _ = tx.send(status);
            }
            ctx.notify_state();
        }
        WireMessage::UacRespondRes { request_id, result } => {
            if let Some(tx) = rpc_waiters
                .lock()
                .expect("waiters lock")
                .uac_respond
                .remove(&request_id)
            {
                let _ = tx.send(result);
                return;
            }
            {
                let mut st = ctx.state.lock().expect("tech state lock");
                st.uac_action_busy = false;
                st.last_notice = Some(if result.ok {
                    format!(
                        "UAC {} ({} via {})",
                        result.action,
                        if result.dismissed { "dismissed" } else { "sent" },
                        result.method
                    )
                } else {
                    result.error.unwrap_or_else(|| "UAC response failed".into())
                });
            }
            ctx.notify_state();
        }
        WireMessage::RegReadRes { request_id, result } => {
            if let Some(tx) = rpc_waiters.lock().expect("waiters lock").reg_read.remove(&request_id) {
                let _ = tx.send(result);
            }
        }
        WireMessage::RegSearchRes { request_id, result } => {
            if let Some(tx) = rpc_waiters.lock().expect("waiters lock").reg_search.remove(&request_id) {
                let _ = tx.send(result);
            }
        }
        WireMessage::RegWriteRes { request_id, result } => {
            if let Some(tx) = rpc_waiters.lock().expect("waiters lock").reg_write.remove(&request_id) {
                let _ = tx.send(result);
            }
        }
        WireMessage::RegDeleteRes { request_id, result } => {
            if let Some(tx) = rpc_waiters.lock().expect("waiters lock").reg_delete.remove(&request_id) {
                let _ = tx.send(result);
            }
        }
        WireMessage::WindowManageRes { request_id, result } => {
            if let Some(tx) = rpc_waiters
                .lock()
                .expect("waiters lock")
                .window_manage
                .remove(&request_id)
            {
                let _ = tx.send(result);
            }
        }
        WireMessage::FileManageRes { request_id, result } => {
            if let Some(tx) = rpc_waiters
                .lock()
                .expect("waiters lock")
                .file_manage
                .remove(&request_id)
            {
                let _ = tx.send(result);
            }
        }
        WireMessage::ActionNotice { ok, message, .. } => {
            let mut st = ctx.state.lock().expect("tech state lock");
            st.last_notice = Some(message);
            st.last_notice_is_warning = !ok;
            drop(st);
            ctx.notify_state();
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::jpeg::JpegEncoder;
    use image::codecs::png::PngEncoder;
    use image::{ExtendedColorType, ImageEncoder};

    #[test]
    fn apply_relay_frame_decodes_keyframe_and_preserves_canvas_on_resize_and_tiles() {
        let mut buf = TechCanvasBuffer::default();
        assert_eq!(buf.generation, 0);
        assert!(!buf.has_keyframe);

        // Partial tile before any full keyframe must be ignored instead of allocating a black canvas
        let mut red = Vec::with_capacity(4 * 4 * 3);
        for _ in 0..(4 * 4) {
            red.extend_from_slice(&[240, 10, 10]);
        }
        let mut red_jpg = Vec::new();
        JpegEncoder::new_with_quality(&mut red_jpg, 95)
            .encode(&red, 4, 4, ExtendedColorType::Rgb8)
            .unwrap();
        let pre_tiles = vec![RelayTile {
            x: 0,
            y: 0,
            w: 4,
            h: 4,
            mime: "image/jpeg".into(),
            data: B64.encode(&red_jpg),
        }];
        assert!(!apply_relay_frame_to_buffer(
            &mut buf,
            16,
            16,
            1920,
            1080,
            false,
            "tiles",
            "",
            Some(&pre_tiles),
        ));
        assert!(!buf.has_keyframe);
        assert_eq!(buf.width, 0);

        // 8x8 solid blue PNG keyframe scaled up into 16x16 canvas
        let mut blue = Vec::with_capacity(8 * 8 * 3);
        for _ in 0..(8 * 8) {
            blue.extend_from_slice(&[10, 40, 220]);
        }
        let mut png_bytes = Vec::new();
        PngEncoder::new(&mut png_bytes)
            .write_image(&blue, 8, 8, ExtendedColorType::Rgb8)
            .unwrap();
        let png_b64 = B64.encode(&png_bytes);

        assert!(apply_relay_frame_to_buffer(
            &mut buf,
            16,
            16,
            1920,
            1080,
            true,
            "image/png",
            &png_b64,
            None,
        ));
        assert_eq!(buf.width, 16);
        assert_eq!(buf.height, 16);
        assert_eq!(buf.native_width, 1920);
        assert!(buf.hdr);
        assert!(buf.has_keyframe);
        assert_eq!(buf.generation, 1);
        assert!(buf.rgba[2] > 200); // strong blue channel at (0,0)

        // Apply a 4x4 bright green JPEG tile at (4,4) while resizing canvas to 32x32
        let mut green = Vec::with_capacity(4 * 4 * 3);
        for _ in 0..(4 * 4) {
            green.extend_from_slice(&[0, 240, 0]);
        }
        let mut jpg_bytes = Vec::new();
        JpegEncoder::new_with_quality(&mut jpg_bytes, 95)
            .encode(&green, 4, 4, ExtendedColorType::Rgb8)
            .unwrap();

        let tiles = vec![RelayTile {
            x: 4,
            y: 4,
            w: 4,
            h: 4,
            mime: "image/jpeg".into(),
            data: B64.encode(&jpg_bytes),
        }];
        assert!(apply_relay_frame_to_buffer(
            &mut buf,
            32,
            32,
            1920,
            1080,
            false,
            "tiles",
            "",
            Some(&tiles),
        ));
        assert_eq!(buf.width, 32);
        assert_eq!(buf.height, 32);
        assert_eq!(buf.generation, 2);
        // Top-left pixel (0,0) should still retain scaled blue background (NOT wiped to black!)
        assert!(buf.rgba[2] > 180, "Expected preserved blue at (0,0), got {:?}", &buf.rgba[0..4]);
        // Patched tile at (5,5) should be predominantly green
        let p_off = (5 * 32 + 5) * 4;
        assert!(buf.rgba[p_off + 1] > 180, "Expected green tile at (5,5), got {:?}", &buf.rgba[p_off..p_off + 4]);
    }

    #[test]
    fn parses_open_source_relay_status_admin_overview_and_wire_messages() {
        let rs: TechnicianRelayStatus = serde_json::from_str(
            r#"{
              "isAdmin": true,
              "preferredMode": "auto",
              "effectiveMode": "admin_free",
              "ready": true,
              "directP2pFree": true,
              "adminRelayConfigured": true,
              "adminRelaySource": "env_secrets",
              "adminRelayKeyId": "tk-admin-1",
              "relayConstraints": { "maxBitrateBps": 4500000, "fairUseBytesPerMinute": 35000000, "leaseSeconds": 300 },
              "turnStatus": { "configured": false }
            }"#,
        )
        .expect("relay status");
        assert!(rs.is_admin);
        assert_eq!(rs.effective_mode, "admin_free");
        assert_eq!(rs.admin_relay_key_id.as_deref(), Some("tk-admin-1"));

        let ov: AdminOverviewStats = serde_json::from_str(
            r#"{
              "adminEmails": ["kabronkline@gmail.com"],
              "sessionsTotal": 12,
              "sessionsActive": 2,
              "devicesTotal": 4,
              "devicesOnline": 3,
              "technicianCount": 5,
              "adminRelayConfigured": true,
              "adminRelaySource": "instance_config",
              "technicians": [{ "email": "tech@example.com", "name": "Tech", "effectiveMode": "byo_turn", "turnLinked": true }],
              "authorizedTechnicians": [{ "email": "tech@example.com", "note": "Support seat", "addedByEmail": "kabronkline@gmail.com", "createdAt": 1700000000000 }]
            }"#,
        )
        .expect("admin overview");
        assert_eq!(ov.admin_emails, vec!["kabronkline@gmail.com"]);
        assert_eq!(ov.technicians.len(), 1);
        assert!(ov.technicians[0].turn_linked);
        assert_eq!(ov.authorized_technicians.len(), 1);
        assert_eq!(ov.authorized_technicians[0].email, "tech@example.com");

        let wire_mode = serde_json::to_string(&WireMessage::RelayMode {
            active: true,
            transport: "turn".into(),
        })
        .unwrap();
        assert!(wire_mode.contains(r#""type":"relay_mode""#));

        let parsed_status: WireMessage = serde_json::from_str(
            r#"{"type":"relay_status","active":true,"policy":"admin_free","usedSeconds":120}"#,
        )
        .unwrap();
        match parsed_status {
            WireMessage::RelayStatus {
                active,
                policy,
                used_seconds,
                ..
            } => {
                assert!(active);
                assert_eq!(policy, "admin_free");
                assert_eq!(used_seconds, 120);
            }
            other => panic!("unexpected wire variant: {other:?}"),
        }
    }

    #[test]
    fn extracts_psk_from_raw_key_or_invite_link() {
        let psk = generate_session_psk();
        assert_eq!(extract_psk_from_input(&psk).as_deref(), Some(psk.as_str()));
        assert_eq!(
            extract_psk_from_input(&format!("https://support.kabronkline.com/join/522-665#k={psk}"))
                .as_deref(),
            Some(psk.as_str())
        );
        assert_eq!(
            extract_psk_from_input(&format!("deskbridge://join/522665?k={psk}&foo=1")).as_deref(),
            Some(psk.as_str())
        );
        assert_eq!(extract_psk_from_input("short-bad"), None);
        assert_eq!(extract_psk_from_input("   "), None);
    }
}
