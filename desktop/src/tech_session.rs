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

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TechBillingReceipt {
    #[serde(default)]
    pub order_id: String,
    #[serde(default)]
    pub amount: String,
    #[serde(default)]
    pub currency: String,
    #[serde(default)]
    pub paid_at: u64,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub invoice_url: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TechBillingInfo {
    #[serde(default)]
    pub plan: String,
    #[serde(default)]
    pub is_admin: bool,
    #[serde(default)]
    pub unlimited: bool,
    #[serde(default)]
    pub sessions_used_this_month: u32,
    #[serde(default = "default_free_limit")]
    pub monthly_free_limit: u32,
    #[serde(default)]
    pub sessions_remaining: Option<u32>,
    #[serde(default)]
    pub pro_expires_at: Option<u64>,
    #[serde(default = "default_annual_price")]
    pub annual_price_usd: f64,
    #[serde(default)]
    pub billing_provider: Option<String>,
    #[serde(default)]
    pub subscription_status: Option<String>,
    #[serde(default)]
    pub cancel_at_period_end: bool,
    #[serde(default)]
    pub stripe_configured: bool,
    #[serde(default)]
    pub stripe_managed_payments: bool,
    #[serde(default)]
    pub stripe_customer_portal_available: bool,
    #[serde(default)]
    pub apple_product_id: Option<String>,
    #[serde(default)]
    pub apple_app_account_token: Option<String>,
    #[serde(default)]
    pub ms_store_pro_product_id: Option<String>,
    #[serde(default)]
    pub ms_store_account_token: Option<String>,
    #[serde(default)]
    pub ms_store_iap_configured: bool,
    #[serde(default)]
    pub paypal_configured: bool,
    #[serde(default)]
    pub paypal_checkout_mode: Option<String>,
    #[serde(default)]
    pub receipts: Vec<TechBillingReceipt>,
}

fn default_free_limit() -> u32 {
    10
}

fn default_annual_price() -> f64 {
    10.0
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TechHistoryPolicy {
    #[serde(default)]
    pub tier: String,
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
pub struct AdminOverviewStats {
    #[serde(default)]
    pub total_users: u64,
    #[serde(default)]
    pub pro_users: u64,
    #[serde(default)]
    pub total_sessions: u64,
    #[serde(default)]
    pub active_sessions: u64,
    #[serde(default)]
    pub total_consents: u64,
    #[serde(default)]
    pub total_devices: u64,
    #[serde(default)]
    pub online_devices: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminTechnicianRecord {
    pub email: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub plan: String,
    #[serde(default)]
    pub login_count: u64,
    #[serde(default)]
    pub last_login_at: Option<u64>,
    #[serde(default)]
    pub observed_ips: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminSessionAuditRecord {
    pub code: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub owner_email: Option<String>,
    #[serde(default)]
    pub guest_hostname: Option<String>,
    #[serde(default)]
    pub technician_ip: Option<String>,
    #[serde(default)]
    pub guest_ip: Option<String>,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default)]
    pub end_reason: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminConsentRecord {
    pub id: String,
    #[serde(default)]
    pub consent_type: String,
    #[serde(default)]
    pub actor_role: String,
    #[serde(default)]
    pub actor_email: Option<String>,
    #[serde(default)]
    pub client_platform: String,
    #[serde(default)]
    pub document_version: String,
    #[serde(default)]
    pub ip_address: Option<String>,
    #[serde(default)]
    pub server_received_at: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminConsentVerification {
    #[serde(default)]
    pub valid: bool,
    #[serde(default)]
    pub client_signature_valid: bool,
    #[serde(default)]
    pub server_receipt_valid: bool,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminBillingAccount {
    pub email: String,
    #[serde(default)]
    pub plan: String,
    #[serde(default)]
    pub sessions_used_this_month: u32,
    #[serde(default)]
    pub pro_expires_at: Option<u64>,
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
    pub billing: Option<TechBillingInfo>,
    pub apple_product_price: Option<String>,
    pub apple_iap_busy: bool,
    pub ms_store_product_price: Option<String>,
    pub ms_store_iap_busy: bool,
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

    // Admin Dashboard (when billing.is_admin)
    pub admin_overview: Option<AdminOverviewStats>,
    pub admin_users: Vec<AdminTechnicianRecord>,
    pub admin_sessions: Vec<AdminSessionAuditRecord>,
    pub admin_consents: Vec<AdminConsentRecord>,
    pub admin_consent_verifications: HashMap<String, AdminConsentVerification>,
    pub admin_billing: Vec<AdminBillingAccount>,
    pub admin_loading: bool,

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
            billing: None,
            apple_product_price: None,
            apple_iap_busy: false,
            ms_store_product_price: None,
            ms_store_iap_busy: false,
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
            admin_overview: None,
            admin_users: Vec::new(),
            admin_sessions: Vec::new(),
            admin_consents: Vec::new(),
            admin_consent_verifications: HashMap::new(),
            admin_billing: Vec::new(),
            admin_loading: false,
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
    // Billing
    StartProUpgrade,
    OpenBillingPortal,
    LoadAppleProduct,
    PurchaseApplePro,
    RestoreApplePurchases,
    LoadMsStoreProduct,
    PurchaseMsStorePro,
    RestoreMsStorePurchases,
    RefreshMsStoreStatus,
    // Admin Dashboard
    LoadAdminOverview,
    LoadAdminUsers {
        q: String,
    },
    LoadAdminSessions {
        q: String,
        status: String,
    },
    LoadAdminConsents {
        q: String,
    },
    VerifyAdminConsent(String),
    LoadAdminBilling {
        q: String,
    },
    AdminGrantPro {
        email: String,
        days: u32,
    },
    AdminRevokePro {
        email: String,
    },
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
    billing: Option<TechBillingInfo>,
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
    billing: Option<TechBillingInfo>,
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
struct AdminOverviewJson {
    stats: Option<AdminOverviewStats>,
}

#[derive(Deserialize)]
struct AdminUsersJson {
    #[serde(default)]
    users: Vec<AdminTechnicianRecord>,
}

#[derive(Deserialize)]
struct AdminSessionsJson {
    #[serde(default)]
    sessions: Vec<AdminSessionAuditRecord>,
}

#[derive(Deserialize)]
struct AdminConsentsJson {
    #[serde(default)]
    consents: Vec<AdminConsentRecord>,
}

#[derive(Deserialize)]
struct AdminVerifyConsentJson {
    verification: Option<AdminConsentVerification>,
}

#[derive(Deserialize)]
struct AdminBillingJson {
    #[serde(default)]
    accounts: Vec<AdminBillingAccount>,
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
    billing: Option<TechBillingInfo>,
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
        st.billing = None;
        st.legal = None;
        st.sessions.clear();
        st.history_sessions.clear();
        st.devices.clear();
        st.oauth_grants.clear();
        st.oauth_clients.clear();
        st.api_tokens.clear();
        st.admin_overview = None;
        st.admin_users.clear();
        st.admin_sessions.clear();
        st.admin_consents.clear();
        st.admin_billing.clear();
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
    let mut next_billing = None;
    let mut next_legal = None;
    let mut err_banner = None;

    match me_res {
        Ok(resp) if resp.status().is_success() => {
            if let Ok(me) = resp.json::<AuthMeJson>().await {
                next_auth = me.authenticated;
                next_profile = me.technician;
                next_billing = me.billing;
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

    let (sessions, next_cursor, history_policy, devices, dev_total, dev_online, console_billing) =
        match console_res {
            Ok(r) if r.status().is_success() => match r.json::<ConsoleSnapshotJson>().await {
                Ok(c) => {
                    let dt = c.devices_total_count.unwrap_or(c.devices.len());
                    let don = c
                        .devices_online_count
                        .unwrap_or_else(|| c.devices.iter().filter(|d| d.online).count());
                    (
                        c.sessions,
                        c.sessions_next_cursor,
                        c.history_policy,
                        c.devices,
                        dt,
                        don,
                        c.billing,
                    )
                }
                Err(_) => (Vec::new(), None, None, Vec::new(), 0, 0, None),
            },
            _ => (Vec::new(), None, None, Vec::new(), 0, 0, None),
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

    let should_load_ms_product;
    {
        let mut st = ctx.state.lock().expect("tech state lock");
        st.loading_account = false;
        st.authenticated = next_auth;
        st.profile = next_profile;
        let resolved_billing = console_billing.or(next_billing);
        should_load_ms_product = crate::autostart::is_msix_packaged()
            && st.ms_store_product_price.is_none()
            && resolved_billing
                .as_ref()
                .and_then(|b| b.ms_store_pro_product_id.as_deref())
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false);
        st.billing = resolved_billing;
        st.legal = next_legal;
        st.sessions = sessions;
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
    if should_load_ms_product {
        let _ = ctx.cmd_tx.send(TechCommand::LoadMsStoreProduct);
    }
    ctx.notify_state();
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MsStoreTicketsJson {
    #[serde(default)]
    purchase_service_ticket: String,
    #[serde(default)]
    collections_service_ticket: String,
    #[serde(default)]
    publisher_user_id: String,
    #[serde(default)]
    product_id: String,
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

fn begin_ms_store_iap(
    ctx: &Arc<TechBackendContext>,
    banner: &str,
) -> Option<(String, String, EventLoopProxy<AppEvent>)> {
    if !crate::autostart::is_msix_packaged() {
        return None;
    }
    let cfg = ctx.store.get();
    let token = cfg.technician_token.trim().to_string();
    if token.is_empty() {
        return None;
    }
    let Some(proxy) = ctx.proxy.clone() else {
        ctx.state.lock().expect("tech state lock").status_banner =
            Some("Desktop UI event loop is unavailable for Microsoft Store checkout.".into());
        ctx.notify_state();
        return None;
    };
    {
        let mut st = ctx.state.lock().expect("tech state lock");
        if st.ms_store_iap_busy {
            return None;
        }
        let configured = st
            .billing
            .as_ref()
            .map(|b| {
                b.ms_store_iap_configured
                    && b.ms_store_pro_product_id
                        .as_deref()
                        .map(|s| !s.trim().is_empty())
                        .unwrap_or(false)
            })
            .unwrap_or(false);
        if !configured {
            st.status_banner = Some(
                "Microsoft Store in-app billing is not enabled on this server yet.".into(),
            );
            drop(st);
            ctx.notify_state();
            return None;
        }
        st.ms_store_iap_busy = true;
        st.status_banner = Some(banner.to_string());
    }
    ctx.notify_state();
    Some((cfg.server_url.trim_end_matches('/').to_string(), token, proxy))
}

async fn fetch_ms_store_tickets(
    client: &reqwest::Client,
    base: &str,
    token: &str,
) -> Result<MsStoreTicketsJson, String> {
    let resp = client
        .post(format!("{base}/api/billing/microsoft/ticket"))
        .bearer_auth(token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .map_err(|e| format!("Network error requesting Microsoft Store ticket: {e}"))?;
    if !resp.status().is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(extract_api_error_message(&body));
    }
    let tickets = resp
        .json::<MsStoreTicketsJson>()
        .await
        .map_err(|e| format!("Invalid Microsoft Store ticket response: {e}"))?;
    if tickets.product_id.trim().is_empty() || tickets.publisher_user_id.trim().is_empty() {
        return Err("Server returned incomplete Microsoft Store ticket metadata.".into());
    }
    Ok(tickets)
}

async fn verify_ms_store_keys_with_server(
    ctx: &Arc<TechBackendContext>,
    client: &reqwest::Client,
    base: &str,
    token: &str,
    purchase_id_key: Option<String>,
    collections_id_key: Option<String>,
    success_banner: &str,
    error_prefix: &str,
) {
    match client
        .post(format!("{base}/api/billing/microsoft/verify"))
        .bearer_auth(token)
        .json(&serde_json::json!({
            "purchaseIdKey": purchase_id_key,
            "collectionsIdKey": collections_id_key,
        }))
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => {
            if let Ok(v) = r.json::<serde_json::Value>().await {
                if let Some(b_val) = v.get("billing") {
                    if let Ok(parsed) = serde_json::from_value::<TechBillingInfo>(b_val.clone()) {
                        ctx.state.lock().expect("tech state lock").billing = Some(parsed);
                    }
                }
            }
            ctx.state.lock().expect("tech state lock").status_banner =
                Some(success_banner.to_string());
        }
        Ok(r) => {
            let txt = r.text().await.unwrap_or_default();
            ctx.state.lock().expect("tech state lock").status_banner =
                Some(format!("{error_prefix}: {}", extract_api_error_message(&txt)));
        }
        Err(e) => {
            ctx.state.lock().expect("tech state lock").status_banner =
                Some(format!("{error_prefix}: network error ({e})"));
        }
    }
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
    }
    ctx.notify_state();
}

pub fn spawn_tech_backend(
    ctx: Arc<TechBackendContext>,
    mut cmd_rx: mpsc::UnboundedReceiver<TechCommand>,
) {
    tokio::spawn(async move {
        let client = crate::tls::build_http_client(Duration::from_secs(15));
        let mut active_cancel: Option<watch::Sender<bool>> = None;
        let mut active_tx: Option<mpsc::UnboundedSender<TechAction>> = None;
        let mut active_handle: Option<tokio::task::JoinHandle<()>> = None;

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
                                                st.session_psks.insert(sess.code.clone(), k.clone());
                                            }
                                            st.sessions.retain(|s| s.code != summary.code);
                                            st.sessions.insert(0, summary);
                                            if let Some(ref b) = data.billing {
                                                st.billing = Some(b.clone());
                                            }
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
                            let msg = parsed
                                .and_then(|d| d.error)
                                .unwrap_or_else(|| format!("Create session failed (HTTP {status})"));
                            let mut st = ctx.state.lock().expect("tech state lock");
                            st.busy_action = false;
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
                                            if let Some(ref b) = data.billing {
                                                st.billing = Some(b.clone());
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
                            let msg = parsed
                                .and_then(|d| d.error)
                                .unwrap_or_else(|| format!("Device wake failed (HTTP {status})"));
                            let mut st = ctx.state.lock().expect("tech state lock");
                            st.busy_action = false;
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
                        .cloned();
                    let effective_psk_opt = psk.or(stored_psk);
                    let valid_psk = effective_psk_opt
                        .as_deref()
                        .filter(|s| is_valid_session_psk(Some(s)))
                        .map(|s| s.trim().to_string());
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
                        {
                            let mut st = ctx.state.lock().expect("tech state lock");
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

                TechCommand::StartProUpgrade => {
                    if crate::autostart::is_store_packaged() {
                        ctx.state.lock().expect("tech state lock").status_banner = Some(
                            "Web checkout is unavailable inside App Store editions. Use the in-app Store subscription controls or manage your plan from your Store account.".into(),
                        );
                        ctx.notify_state();
                        continue;
                    }
                    let cfg = ctx.store.get();
                    if cfg.technician_token.trim().is_empty() {
                        continue;
                    }
                    let base = cfg.server_url.trim_end_matches('/');
                    let (use_stripe, is_rest) = {
                        let st = ctx.state.lock().expect("tech state lock");
                        let b = st.billing.as_ref();
                        (
                            b.map(|x| x.stripe_configured).unwrap_or(false),
                            b.and_then(|x| x.paypal_checkout_mode.as_deref()) == Some("rest"),
                        )
                    };
                    let endpoint = if use_stripe {
                        format!("{base}/api/billing/stripe/checkout")
                    } else if is_rest {
                        format!("{base}/api/billing/paypal/create-order")
                    } else {
                        format!("{base}/api/billing/paypal/standard-checkout")
                    };
                    let provider_name = if use_stripe { "Stripe Checkout" } else { "PayPal checkout" };
                    match client
                        .post(&endpoint)
                        .bearer_auth(&cfg.technician_token)
                        .json(&serde_json::json!({}))
                        .send()
                        .await
                    {
                        Ok(r) if r.status().is_success() => {
                            if let Ok(v) = r.json::<serde_json::Value>().await {
                                let url = v
                                    .get("approveUrl")
                                    .or_else(|| v.get("checkoutUrl"))
                                    .and_then(|u| u.as_str());
                                if let Some(u) = url {
                                    let _ = open::that(u);
                                    ctx.state.lock().expect("tech state lock").status_banner = Some(
                                        format!("Opened {provider_name} in your browser. Click Refresh Status after subscribing."),
                                    );
                                }
                            }
                        }
                        Ok(r) => {
                            let txt = r.text().await.unwrap_or_default();
                            ctx.state.lock().expect("tech state lock").status_banner =
                                Some(format!("Unable to start {provider_name}: {txt}"));
                        }
                        Err(e) => {
                            ctx.state.lock().expect("tech state lock").status_banner =
                                Some(format!("Network error starting checkout: {e}"));
                        }
                    }
                    ctx.notify_state();
                }

                TechCommand::OpenBillingPortal => {
                    if crate::autostart::is_store_packaged() {
                        ctx.state.lock().expect("tech state lock").status_banner = Some(
                            "External billing portal is unavailable inside App Store editions. Manage your plan in your Store account settings.".into(),
                        );
                        ctx.notify_state();
                        continue;
                    }
                    let cfg = ctx.store.get();
                    if cfg.technician_token.trim().is_empty() {
                        continue;
                    }
                    let base = cfg.server_url.trim_end_matches('/');
                    match client
                        .post(format!("{base}/api/billing/stripe/portal"))
                        .bearer_auth(&cfg.technician_token)
                        .json(&serde_json::json!({}))
                        .send()
                        .await
                    {
                        Ok(r) if r.status().is_success() => {
                            if let Ok(v) = r.json::<serde_json::Value>().await {
                                if let Some(u) = v.get("portalUrl").and_then(|u| u.as_str()) {
                                    let _ = open::that(u);
                                    ctx.state.lock().expect("tech state lock").status_banner =
                                        Some("Opened Stripe billing portal in your browser.".into());
                                }
                            }
                        }
                        Ok(r) => {
                            let txt = r.text().await.unwrap_or_default();
                            ctx.state.lock().expect("tech state lock").status_banner =
                                Some(format!("Unable to open billing portal: {txt}"));
                        }
                        Err(e) => {
                            ctx.state.lock().expect("tech state lock").status_banner =
                                Some(format!("Network error opening billing portal: {e}"));
                        }
                    }
                    ctx.notify_state();
                }

                TechCommand::LoadAppleProduct => {
                    if !crate::autostart::is_mas_sandboxed() {
                        continue;
                    }
                    let product_id = ctx
                        .state
                        .lock()
                        .expect("tech state lock")
                        .billing
                        .as_ref()
                        .and_then(|b| b.apple_product_id.clone())
                        .unwrap_or_else(|| "com.kabronkline.deskbridge.pro.annual".to_string());
                    if let Ok(info) =
                        tokio::task::spawn_blocking(move || crate::mas_storekit::fetch_product(&product_id)).await
                    {
                        if info.ok {
                            ctx.state.lock().expect("tech state lock").apple_product_price =
                                info.display_price;
                            ctx.notify_state();
                        }
                    }
                }

                TechCommand::PurchaseApplePro => {
                    if !crate::autostart::is_mas_sandboxed() {
                        continue;
                    }
                    let cfg = ctx.store.get();
                    if cfg.technician_token.trim().is_empty() {
                        continue;
                    }
                    let (product_id, app_token) = {
                        let mut st = ctx.state.lock().expect("tech state lock");
                        if st.apple_iap_busy {
                            continue;
                        }
                        st.apple_iap_busy = true;
                        st.status_banner = Some("Opening Mac App Store purchase prompt...".into());
                        let pid = st
                            .billing
                            .as_ref()
                            .and_then(|b| b.apple_product_id.clone())
                            .unwrap_or_else(|| "com.kabronkline.deskbridge.pro.annual".to_string());
                        let tok = st
                            .billing
                            .as_ref()
                            .and_then(|b| b.apple_app_account_token.clone());
                        (pid, tok)
                    };
                    ctx.notify_state();

                    let res = tokio::task::spawn_blocking(move || {
                        crate::mas_storekit::purchase(&product_id, app_token.as_deref())
                    })
                    .await;

                    match res {
                        Ok(pr) if pr.ok => {
                            if let Some(jws) = pr.jws {
                                let base = cfg.server_url.trim_end_matches('/');
                                match client
                                    .post(format!("{base}/api/billing/apple/verify"))
                                    .bearer_auth(&cfg.technician_token)
                                    .json(&serde_json::json!({ "signedTransactionInfo": jws }))
                                    .send()
                                    .await
                                {
                                    Ok(r) if r.status().is_success() => {
                                        if let Some(tx_id) = pr.transaction_id {
                                            let _ = tokio::task::spawn_blocking(move || {
                                                crate::mas_storekit::finish_transaction(&tx_id);
                                            })
                                            .await;
                                        }
                                        if let Ok(v) = r.json::<serde_json::Value>().await {
                                            if let Some(b_val) = v.get("billing") {
                                                if let Ok(parsed) =
                                                    serde_json::from_value::<TechBillingInfo>(b_val.clone())
                                                {
                                                    ctx.state.lock().expect("tech state lock").billing =
                                                        Some(parsed);
                                                }
                                            }
                                        }
                                        ctx.state.lock().expect("tech state lock").status_banner =
                                            Some("DeskBridge Pro is now active on your account!".into());
                                    }
                                    Ok(r) => {
                                        let txt = r.text().await.unwrap_or_default();
                                        ctx.state.lock().expect("tech state lock").status_banner = Some(format!(
                                            "Purchase succeeded, but server sync failed: {txt}. Click Restore Purchases to retry."
                                        ));
                                    }
                                    Err(e) => {
                                        ctx.state.lock().expect("tech state lock").status_banner = Some(format!(
                                            "Purchase succeeded, but network sync failed: {e}. Click Restore Purchases to retry."
                                        ));
                                    }
                                }
                            }
                        }
                        Ok(pr) => {
                            if pr.status.as_deref() != Some("cancelled") {
                                let msg = pr
                                    .message
                                    .or(pr.error)
                                    .unwrap_or_else(|| "Unable to complete Mac App Store purchase.".into());
                                ctx.state.lock().expect("tech state lock").status_banner = Some(msg);
                            } else {
                                ctx.state.lock().expect("tech state lock").status_banner = None;
                            }
                        }
                        Err(e) => {
                            ctx.state.lock().expect("tech state lock").status_banner =
                                Some(format!("StoreKit error: {e}"));
                        }
                    }
                    ctx.state.lock().expect("tech state lock").apple_iap_busy = false;
                    ctx.notify_state();
                }

                TechCommand::RestoreApplePurchases => {
                    if !crate::autostart::is_mas_sandboxed() {
                        continue;
                    }
                    let cfg = ctx.store.get();
                    if cfg.technician_token.trim().is_empty() {
                        continue;
                    }
                    let product_id = {
                        let mut st = ctx.state.lock().expect("tech state lock");
                        if st.apple_iap_busy {
                            continue;
                        }
                        st.apple_iap_busy = true;
                        st.status_banner = Some("Checking Mac App Store purchases...".into());
                        st.billing
                            .as_ref()
                            .and_then(|b| b.apple_product_id.clone())
                            .unwrap_or_else(|| "com.kabronkline.deskbridge.pro.annual".to_string())
                    };
                    ctx.notify_state();

                    let res = tokio::task::spawn_blocking(move || {
                        crate::mas_storekit::restore(&product_id)
                    })
                    .await;

                    match res {
                        Ok(pr) if pr.ok => {
                            if let Some(jws) = pr.jws {
                                let base = cfg.server_url.trim_end_matches('/');
                                match client
                                    .post(format!("{base}/api/billing/apple/verify"))
                                    .bearer_auth(&cfg.technician_token)
                                    .json(&serde_json::json!({ "signedTransactionInfo": jws }))
                                    .send()
                                    .await
                                {
                                    Ok(r) if r.status().is_success() => {
                                        if let Ok(v) = r.json::<serde_json::Value>().await {
                                            if let Some(b_val) = v.get("billing") {
                                                if let Ok(parsed) =
                                                    serde_json::from_value::<TechBillingInfo>(b_val.clone())
                                                {
                                                    ctx.state.lock().expect("tech state lock").billing =
                                                        Some(parsed);
                                                }
                                            }
                                        }
                                        ctx.state.lock().expect("tech state lock").status_banner =
                                            Some("Your DeskBridge Pro subscription has been restored.".into());
                                    }
                                    Ok(r) => {
                                        let txt = r.text().await.unwrap_or_default();
                                        ctx.state.lock().expect("tech state lock").status_banner =
                                            Some(format!("Failed verifying restored purchase: {txt}"));
                                    }
                                    Err(e) => {
                                        ctx.state.lock().expect("tech state lock").status_banner =
                                            Some(format!("Network error restoring purchase: {e}"));
                                    }
                                }
                            }
                        }
                        Ok(pr) => {
                            let msg = pr
                                .message
                                .or(pr.error)
                                .unwrap_or_else(|| "No active Mac App Store subscription found.".into());
                            ctx.state.lock().expect("tech state lock").status_banner = Some(msg);
                        }
                        Err(e) => {
                            ctx.state.lock().expect("tech state lock").status_banner =
                                Some(format!("StoreKit restore error: {e}"));
                        }
                    }
                    ctx.state.lock().expect("tech state lock").apple_iap_busy = false;
                    ctx.notify_state();
                }

                TechCommand::LoadMsStoreProduct => {
                    if !crate::autostart::is_msix_packaged() {
                        continue;
                    }
                    let Some(proxy) = ctx.proxy.clone() else {
                        continue;
                    };
                    let product_id = ctx
                        .state
                        .lock()
                        .expect("tech state lock")
                        .billing
                        .as_ref()
                        .and_then(|b| b.ms_store_pro_product_id.clone())
                        .unwrap_or_default();
                    if product_id.trim().is_empty() {
                        continue;
                    }
                    if let Ok(Ok(info)) = tokio::task::spawn_blocking(move || {
                        crate::msix_store::send_ui_request(
                            &proxy,
                            std::time::Duration::from_secs(20),
                            |reply| crate::msix_store::MsStoreUiRequest::FetchProduct {
                                product_id,
                                reply,
                            },
                        )
                    })
                    .await
                    {
                        if info.found && !info.display_price.trim().is_empty() {
                            ctx.state
                                .lock()
                                .expect("tech state lock")
                                .ms_store_product_price = Some(info.display_price);
                            ctx.notify_state();
                        }
                    }
                }

                TechCommand::PurchaseMsStorePro => {
                    let Some((base, token, proxy)) = begin_ms_store_iap(
                        &ctx,
                        "Preparing Microsoft Store subscription prompt...",
                    ) else {
                        continue;
                    };

                    match fetch_ms_store_tickets(&client, &base, &token).await {
                        Ok(tickets) => {
                            let res = tokio::task::spawn_blocking(move || {
                                crate::msix_store::send_ui_request(
                                    &proxy,
                                    std::time::Duration::from_secs(180),
                                    |reply| crate::msix_store::MsStoreUiRequest::PurchaseAndFetchKeys {
                                        product_id: tickets.product_id,
                                        purchase_ticket: tickets.purchase_service_ticket,
                                        collections_ticket: tickets.collections_service_ticket,
                                        publisher_user_id: tickets.publisher_user_id,
                                        reply,
                                    },
                                )
                            })
                            .await;

                            match res {
                                Ok(Ok(outcome))
                                    if outcome.status == "purchased"
                                        || outcome.status == "already_purchased" =>
                                {
                                    if outcome.purchase_id_key.is_some()
                                        || outcome.collections_id_key.is_some()
                                    {
                                        verify_ms_store_keys_with_server(
                                            &ctx,
                                            &client,
                                            &base,
                                            &token,
                                            outcome.purchase_id_key,
                                            outcome.collections_id_key,
                                            "DeskBridge Pro is now active via Microsoft Store!",
                                            "Purchase succeeded, but server sync failed (click Restore Purchases to retry)",
                                        )
                                        .await;
                                    } else {
                                        ctx.state.lock().expect("tech state lock").status_banner =
                                            Some(outcome.error.unwrap_or_else(|| {
                                                "Purchase succeeded, but Microsoft Store ID keys were unavailable. Click Restore Purchases to retry.".into()
                                            }));
                                    }
                                }
                                Ok(Ok(outcome)) if outcome.status == "cancelled" => {
                                    ctx.state.lock().expect("tech state lock").status_banner = None;
                                }
                                Ok(Ok(outcome)) => {
                                    ctx.state.lock().expect("tech state lock").status_banner =
                                        Some(outcome.error.unwrap_or_else(|| {
                                            "Unable to complete Microsoft Store purchase.".into()
                                        }));
                                }
                                Ok(Err(e)) => {
                                    ctx.state.lock().expect("tech state lock").status_banner =
                                        Some(e);
                                }
                                Err(e) => {
                                    ctx.state.lock().expect("tech state lock").status_banner =
                                        Some(format!("Microsoft Store purchase error: {e}"));
                                }
                            }
                        }
                        Err(e) => {
                            ctx.state.lock().expect("tech state lock").status_banner = Some(e);
                        }
                    }

                    ctx.state.lock().expect("tech state lock").ms_store_iap_busy = false;
                    ctx.notify_state();
                }

                TechCommand::RestoreMsStorePurchases => {
                    let Some((base, token, proxy)) =
                        begin_ms_store_iap(&ctx, "Checking Microsoft Store entitlements...")
                    else {
                        continue;
                    };

                    match fetch_ms_store_tickets(&client, &base, &token).await {
                        Ok(tickets) => {
                            let res = tokio::task::spawn_blocking(move || {
                                crate::msix_store::send_ui_request(
                                    &proxy,
                                    std::time::Duration::from_secs(60),
                                    |reply| crate::msix_store::MsStoreUiRequest::FetchKeys {
                                        purchase_ticket: tickets.purchase_service_ticket,
                                        collections_ticket: tickets.collections_service_ticket,
                                        publisher_user_id: tickets.publisher_user_id,
                                        reply,
                                    },
                                )
                            })
                            .await;

                            match res {
                                Ok(Ok(keys)) if keys.ok => {
                                    verify_ms_store_keys_with_server(
                                        &ctx,
                                        &client,
                                        &base,
                                        &token,
                                        keys.purchase_id_key,
                                        keys.collections_id_key,
                                        "Your Microsoft Store DeskBridge Pro subscription has been restored.",
                                        "Failed verifying Microsoft Store entitlement",
                                    )
                                    .await;
                                }
                                Ok(Ok(keys)) => {
                                    ctx.state.lock().expect("tech state lock").status_banner =
                                        Some(keys.error.unwrap_or_else(|| {
                                            "No active Microsoft Store DeskBridge Pro entitlement found.".into()
                                        }));
                                }
                                Ok(Err(e)) => {
                                    ctx.state.lock().expect("tech state lock").status_banner =
                                        Some(e);
                                }
                                Err(e) => {
                                    ctx.state.lock().expect("tech state lock").status_banner =
                                        Some(format!("Microsoft Store restore error: {e}"));
                                }
                            }
                        }
                        Err(e) => {
                            ctx.state.lock().expect("tech state lock").status_banner = Some(e);
                        }
                    }

                    ctx.state.lock().expect("tech state lock").ms_store_iap_busy = false;
                    ctx.notify_state();
                }

                TechCommand::RefreshMsStoreStatus => {
                    let cfg = ctx.store.get();
                    if cfg.technician_token.trim().is_empty() {
                        continue;
                    }
                    let base = cfg.server_url.trim_end_matches('/');
                    match client
                        .post(format!("{base}/api/billing/microsoft/refresh"))
                        .bearer_auth(&cfg.technician_token)
                        .json(&serde_json::json!({}))
                        .send()
                        .await
                    {
                        Ok(r) if r.status().is_success() => {
                            if let Ok(v) = r.json::<serde_json::Value>().await {
                                if let Some(b_val) = v.get("billing") {
                                    if let Ok(parsed) =
                                        serde_json::from_value::<TechBillingInfo>(b_val.clone())
                                    {
                                        ctx.state.lock().expect("tech state lock").billing =
                                            Some(parsed);
                                    }
                                }
                            }
                            ctx.state.lock().expect("tech state lock").status_banner =
                                Some("Synced Microsoft Store subscription status.".into());
                        }
                        Ok(r) => {
                            let txt = r.text().await.unwrap_or_default();
                            ctx.state.lock().expect("tech state lock").status_banner =
                                Some(extract_api_error_message(&txt));
                        }
                        Err(e) => {
                            ctx.state.lock().expect("tech state lock").status_banner =
                                Some(format!("Network error syncing Microsoft Store status: {e}"));
                        }
                    }
                    ctx.notify_state();
                }

                TechCommand::LoadAdminOverview => {
                    let cfg = ctx.store.get();
                    let base = cfg.server_url.trim_end_matches('/');
                    if let Ok(r) = client.get(format!("{base}/api/admin/overview")).bearer_auth(&cfg.technician_token).send().await {
                        if r.status().is_success() {
                            if let Ok(d) = r.json::<AdminOverviewJson>().await {
                                ctx.state.lock().expect("tech state lock").admin_overview = d.stats;
                                ctx.notify_state();
                            }
                        }
                    }
                }

                TechCommand::LoadAdminUsers { q } => {
                    let cfg = ctx.store.get();
                    let base = cfg.server_url.trim_end_matches('/');
                    let enc: String = url::form_urlencoded::byte_serialize(q.trim().as_bytes()).collect();
                    let mut url_str = format!("{base}/api/admin/users?limit=50");
                    if !enc.is_empty() { url_str.push_str(&format!("&q={enc}")); }
                    ctx.state.lock().expect("tech state lock").admin_loading = true;
                    ctx.notify_state();
                    if let Ok(r) = client.get(&url_str).bearer_auth(&cfg.technician_token).send().await {
                        if r.status().is_success() {
                            if let Ok(d) = r.json::<AdminUsersJson>().await {
                                ctx.state.lock().expect("tech state lock").admin_users = d.users;
                            }
                        }
                    }
                    ctx.state.lock().expect("tech state lock").admin_loading = false;
                    ctx.notify_state();
                }

                TechCommand::LoadAdminSessions { q, status } => {
                    let cfg = ctx.store.get();
                    let base = cfg.server_url.trim_end_matches('/');
                    let enc: String = url::form_urlencoded::byte_serialize(q.trim().as_bytes()).collect();
                    let mut url_str = format!("{base}/api/admin/sessions?limit=50");
                    if !enc.is_empty() { url_str.push_str(&format!("&q={enc}")); }
                    if !status.is_empty() && status != "all" {
                        url_str.push_str(&format!("&status={status}"));
                    }
                    ctx.state.lock().expect("tech state lock").admin_loading = true;
                    ctx.notify_state();
                    if let Ok(r) = client.get(&url_str).bearer_auth(&cfg.technician_token).send().await {
                        if r.status().is_success() {
                            if let Ok(d) = r.json::<AdminSessionsJson>().await {
                                ctx.state.lock().expect("tech state lock").admin_sessions = d.sessions;
                            }
                        }
                    }
                    ctx.state.lock().expect("tech state lock").admin_loading = false;
                    ctx.notify_state();
                }

                TechCommand::LoadAdminConsents { q } => {
                    let cfg = ctx.store.get();
                    let base = cfg.server_url.trim_end_matches('/');
                    let enc: String = url::form_urlencoded::byte_serialize(q.trim().as_bytes()).collect();
                    let mut url_str = format!("{base}/api/admin/consents?limit=50");
                    if !enc.is_empty() { url_str.push_str(&format!("&q={enc}")); }
                    ctx.state.lock().expect("tech state lock").admin_loading = true;
                    ctx.notify_state();
                    if let Ok(r) = client.get(&url_str).bearer_auth(&cfg.technician_token).send().await {
                        if r.status().is_success() {
                            if let Ok(d) = r.json::<AdminConsentsJson>().await {
                                ctx.state.lock().expect("tech state lock").admin_consents = d.consents;
                            }
                        }
                    }
                    ctx.state.lock().expect("tech state lock").admin_loading = false;
                    ctx.notify_state();
                }

                TechCommand::VerifyAdminConsent(id) => {
                    let cfg = ctx.store.get();
                    let base = cfg.server_url.trim_end_matches('/');
                    if let Ok(r) = client.get(format!("{base}/api/admin/consents/{id}/verify")).bearer_auth(&cfg.technician_token).send().await {
                        if r.status().is_success() {
                            if let Ok(d) = r.json::<AdminVerifyConsentJson>().await {
                                if let Some(v) = d.verification {
                                    ctx.state.lock().expect("tech state lock").admin_consent_verifications.insert(id, v);
                                    ctx.notify_state();
                                }
                            }
                        }
                    }
                }

                TechCommand::LoadAdminBilling { q } => {
                    let cfg = ctx.store.get();
                    let base = cfg.server_url.trim_end_matches('/');
                    let enc: String = url::form_urlencoded::byte_serialize(q.trim().as_bytes()).collect();
                    let mut url_str = format!("{base}/api/admin/billing?limit=50");
                    if !enc.is_empty() { url_str.push_str(&format!("&q={enc}")); }
                    if let Ok(r) = client.get(&url_str).bearer_auth(&cfg.technician_token).send().await {
                        if r.status().is_success() {
                            if let Ok(d) = r.json::<AdminBillingJson>().await {
                                ctx.state.lock().expect("tech state lock").admin_billing = d.accounts;
                                ctx.notify_state();
                            }
                        }
                    }
                }

                TechCommand::AdminGrantPro { email, days } => {
                    let cfg = ctx.store.get();
                    let base = cfg.server_url.trim_end_matches('/');
                    let _ = client
                        .post(format!("{base}/api/admin/billing/grant"))
                        .bearer_auth(&cfg.technician_token)
                        .json(&serde_json::json!({ "email": email.trim(), "days": days }))
                        .send()
                        .await;
                    let _ = ctx.cmd_tx.send(TechCommand::LoadAdminBilling { q: String::new() });
                }

                TechCommand::AdminRevokePro { email } => {
                    let cfg = ctx.store.get();
                    let base = cfg.server_url.trim_end_matches('/');
                    let _ = client
                        .post(format!("{base}/api/admin/billing/revoke"))
                        .bearer_auth(&cfg.technician_token)
                        .json(&serde_json::json!({ "email": email.trim() }))
                        .send()
                        .await;
                    let _ = ctx.cmd_tx.send(TechCommand::LoadAdminBilling { q: String::new() });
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
                            } else {
                                let _ = e2ee_out_tx.send(WireMessage::TransportMode { mode: "webrtc".into() });
                            }
                        }
                        TechAction::RenegotiateSasOnly => {
                            if let Some(h) = p2p_handle.take() {
                                h.shutdown();
                            }
                            effective_psk = None;
                            epoch += 1;
                            e2ee = E2eePeerSession::new(&code, "technician", None, epoch);
                            seen_peer_hellos.clear();
                            consecutive_decrypt_failures = 0;
                            auto_resync_attempted = false;
                            {
                                let mut st = ctx.state.lock().expect("tech state lock");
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
                        WireMessage::E2eeHello(peer_hello) => {
                            if peer_hello.role != "guest" {
                                continue;
                            }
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
                                    if let Some(reply_hello) = verified.reply_hello.clone() {
                                        if let Ok(j) = serde_json::to_string(&WireMessage::E2eeHello(reply_hello)) {
                                            let _ = raw_out_tx.send(j);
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
}
