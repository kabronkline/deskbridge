use crate::{capture, files, system, win_registry, win_uac};
use serde::{Deserialize, Serialize};

#[allow(dead_code)]
pub type ParticipantRole = String; // "technician" | "guest"

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionPermissions {
    pub view_screen: bool,
    pub remote_control: bool,
    pub file_transfer: bool,
    pub clipboard: bool,
    pub audio: bool,
    pub annotations: bool,
    pub remote_terminal: bool,
}

impl Default for SessionPermissions {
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TechnicianProfile {
    pub email: String,
    pub name: String,
    #[serde(default)]
    pub picture: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OsPermissionsGranted {
    pub screen_recording: bool,
    pub accessibility: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GuestInfo {
    pub hostname: String,
    pub platform: String,
    pub os_version: String,
    pub arch: String,
    pub username: String,
    pub app_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
    pub displays: Vec<capture::DisplayInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shells: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_elevated: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub can_elevate: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_system: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_desktop: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uac_prompt_active: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uac_secure_desktop_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub can_interact_with_uac: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_console_user: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permissions_granted: Option<OsPermissionsGranted>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CursorBitmap {
    pub mime: String,
    pub data: String,
    pub width: u32,
    pub height: u32,
    pub hot_x: u32,
    pub hot_y: u32,
    pub hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayTile {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub mime: String,
    pub data: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub code: String,
    pub formatted_code: String,
    pub status: String,
    pub created_at: u64,
    pub expires_at: u64,
    pub technician: TechnicianProfile,
    pub technician_connected: bool,
    pub guest_connected: bool,
    #[serde(default)]
    pub guest_info: Option<GuestInfo>,
    pub permissions: SessionPermissions,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    pub id: String,
    pub sender: String,
    pub sender_name: String,
    pub text: String,
    pub timestamp: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnotationPoint {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnotationStroke {
    pub id: String,
    pub tool: String,
    pub color: String,
    pub width: f64,
    pub points: Vec<AnnotationPoint>,
    #[serde(default)]
    pub display_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModifiersState {
    #[serde(default)]
    pub ctrl: bool,
    #[serde(default)]
    pub alt: bool,
    #[serde(default)]
    pub shift: bool,
    #[serde(default)]
    pub meta: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IceCandidatePayload {
    pub candidate: String,
    #[serde(default)]
    pub sdp_mid: Option<String>,
    #[serde(default)]
    pub sdp_m_line_index: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum IceUrls {
    Single(String),
    Many(Vec<String>),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct IceServerConfig {
    pub urls: IceUrls,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential: Option<String>,
}

impl IceServerConfig {
    pub fn urls_vec(&self) -> Vec<&str> {
        match &self.urls {
            IceUrls::Single(s) => vec![s.as_str()],
            IceUrls::Many(v) => v.iter().map(|s| s.as_str()).collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct E2eeHelloMessage {
    pub version: u8,
    #[serde(default)]
    pub suite: String,
    pub role: String,
    pub public_key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pq_public_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pq_ciphertext: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pq_target_epoch: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pq_target_public_key: Option<String>,
    pub nonce: String,
    pub has_psk: bool,
    pub epoch: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct E2eeFrameMessage {
    pub epoch: u64,
    pub peer_epoch: u64,
    pub seq: u64,
    pub ct: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum WireMessage {
    #[serde(rename = "e2ee_hello")]
    E2eeHello(E2eeHelloMessage),

    #[serde(rename = "e2ee_frame")]
    E2eeFrame(E2eeFrameMessage),

    #[serde(rename = "e2ee_ready", rename_all = "camelCase")]
    E2eeReady { role: String, ts: u64 },

    #[serde(rename = "lifecycle_status", rename_all = "camelCase")]
    LifecycleStatus { status: String },

    #[serde(rename = "session_state", rename_all = "camelCase")]
    SessionState { session: SessionInfo },

    #[serde(rename = "peer_joined", rename_all = "camelCase")]
    PeerJoined {
        role: String,
        #[serde(default)]
        guest_info: Option<GuestInfo>,
        #[serde(default)]
        technician: Option<TechnicianProfile>,
    },

    #[serde(rename = "peer_left", rename_all = "camelCase")]
    PeerLeft {
        role: String,
        #[serde(default)]
        reason: Option<String>,
    },

    #[serde(rename = "guest_hello", rename_all = "camelCase")]
    GuestHello { guest_info: GuestInfo },

    #[serde(rename = "consent_request", rename_all = "camelCase")]
    ConsentRequest {
        technician: TechnicianProfile,
        requested: SessionPermissions,
    },

    #[serde(rename = "consent_response", rename_all = "camelCase")]
    ConsentResponse {
        accepted: bool,
        permissions: SessionPermissions,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },

    #[serde(rename = "permissions_update", rename_all = "camelCase")]
    PermissionsUpdate { permissions: SessionPermissions },

    #[serde(rename = "session_pause", rename_all = "camelCase")]
    SessionPause { paused: bool },

    #[serde(rename = "input_lock", rename_all = "camelCase")]
    InputLock { locked: bool },

    #[serde(rename = "recording_state", rename_all = "camelCase")]
    RecordingState { recording: bool },

    #[serde(rename = "session_end", rename_all = "camelCase")]
    SessionEnd {
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },

    #[serde(rename = "ping", rename_all = "camelCase")]
    Ping { ts: u64 },

    #[serde(rename = "pong", rename_all = "camelCase")]
    Pong { ts: u64 },

    #[serde(rename = "error", rename_all = "camelCase")]
    Error { code: String, message: String },

    // WebRTC signaling & transport
    #[serde(rename = "rtc_ready", rename_all = "camelCase")]
    RtcReady { role: String },

    #[serde(rename = "rtc_config", rename_all = "camelCase")]
    RtcConfig { ice_servers: Vec<IceServerConfig> },

    #[serde(rename = "rtc_offer", rename_all = "camelCase")]
    RtcOffer { sdp: String },

    #[serde(rename = "rtc_answer", rename_all = "camelCase")]
    RtcAnswer { sdp: String },

    #[serde(rename = "rtc_ice", rename_all = "camelCase")]
    RtcIce { candidate: IceCandidatePayload },

    #[serde(rename = "transport_mode", rename_all = "camelCase")]
    TransportMode { mode: String },

    #[serde(rename = "relay_mode", rename_all = "camelCase")]
    RelayMode { active: bool, transport: String },

    #[serde(rename = "relay_status", rename_all = "camelCase")]
    RelayStatus {
        active: bool,
        policy: String,
        #[serde(default)]
        used_seconds: u64,
        #[serde(default)]
        remaining_seconds: Option<u64>,
        #[serde(default)]
        paused: Option<bool>,
        #[serde(default)]
        exhausted: Option<bool>,
        #[serde(default)]
        message: Option<String>,
    },

    // Display & Relay video
    #[serde(rename = "display_list", rename_all = "camelCase")]
    DisplayList {
        displays: Vec<capture::DisplayInfo>,
        active_display_id: String,
    },

    #[serde(rename = "display_select", rename_all = "camelCase")]
    DisplaySelect { display_id: String },

    #[serde(rename = "relay_quality", rename_all = "camelCase")]
    RelayQuality {
        preset: String,
        #[serde(default)]
        max_fps: Option<u32>,
        #[serde(default)]
        scale: Option<f32>,
        #[serde(default)]
        jpeg_quality: Option<u8>,
    },

    #[serde(rename = "relay_viewport", rename_all = "camelCase")]
    RelayViewport {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        zoom: f32,
    },

    #[serde(rename = "relay_frame", rename_all = "camelCase")]
    RelayFrame {
        display_id: String,
        width: u32,
        height: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        native_width: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        native_height: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hdr: Option<bool>,
        mime: String,
        data: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tiles: Option<Vec<RelayTile>>,
        seq: u64,
        ts: u64,
    },

    // Input control
    #[serde(rename = "mouse_move", rename_all = "camelCase")]
    MouseMove {
        x: f64,
        y: f64,
        #[serde(default)]
        display_id: Option<String>,
    },

    #[serde(rename = "mouse_down", rename_all = "camelCase")]
    MouseDown {
        x: f64,
        y: f64,
        button: String,
        #[serde(default)]
        clicks: Option<u32>,
        #[serde(default)]
        display_id: Option<String>,
    },

    #[serde(rename = "mouse_up", rename_all = "camelCase")]
    MouseUp {
        x: f64,
        y: f64,
        button: String,
        #[serde(default)]
        display_id: Option<String>,
    },

    #[serde(rename = "mouse_wheel", rename_all = "camelCase")]
    MouseWheel {
        x: f64,
        y: f64,
        delta_x: f64,
        delta_y: f64,
        #[serde(default)]
        display_id: Option<String>,
    },

    #[serde(rename = "cursor_shape", rename_all = "camelCase")]
    CursorShape {
        visible: bool,
        kind: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bitmap: Option<CursorBitmap>,
    },

    #[serde(rename = "cursor_mode", rename_all = "camelCase")]
    CursorMode { native: bool },

    #[serde(rename = "key_down", rename_all = "camelCase")]
    KeyDown {
        code: String,
        key: String,
        modifiers: ModifiersState,
    },

    #[serde(rename = "key_up", rename_all = "camelCase")]
    KeyUp {
        code: String,
        key: String,
        modifiers: ModifiersState,
    },

    #[serde(rename = "key_type", rename_all = "camelCase")]
    KeyType { text: String },

    #[serde(rename = "key_combo", rename_all = "camelCase")]
    KeyCombo { modifiers: Vec<String>, code: String },

    #[serde(rename = "special_action", rename_all = "camelCase")]
    SpecialAction { action: String },

    #[serde(rename = "action_notice", rename_all = "camelCase")]
    ActionNotice {
        action: String,
        ok: bool,
        message: String,
    },

    // Chat
    #[serde(rename = "chat_message", rename_all = "camelCase")]
    ChatMessage { message: ChatMessage },

    #[serde(rename = "chat_history", rename_all = "camelCase")]
    ChatHistory { messages: Vec<ChatMessage> },

    // Clipboard
    #[serde(rename = "clipboard_sync", rename_all = "camelCase")]
    ClipboardSync { text: String },

    #[serde(rename = "clipboard_request")]
    ClipboardRequest {},

    // Filesystem & File Transfer
    #[serde(rename = "fs_list_req", rename_all = "camelCase")]
    FsListReq {
        request_id: String,
        #[serde(default)]
        path: Option<String>,
    },

    #[serde(rename = "fs_list_res", rename_all = "camelCase")]
    FsListRes {
        request_id: String,
        #[serde(flatten)]
        result: files::DirListResult,
    },

    #[serde(rename = "fs_mkdir_req", rename_all = "camelCase")]
    FsMkdirReq { request_id: String, path: String },

    #[serde(rename = "fs_mkdir_res", rename_all = "camelCase")]
    FsMkdirRes {
        request_id: String,
        #[serde(flatten)]
        result: files::MkdirResult,
    },

    #[serde(rename = "file_download_req", rename_all = "camelCase")]
    FileDownloadReq {
        transfer_id: String,
        remote_path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        offset: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_bytes: Option<u64>,
    },

    #[serde(rename = "file_offer", rename_all = "camelCase")]
    FileOffer {
        transfer_id: String,
        direction: String,
        file_name: String,
        total_size: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        full_size: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        offset: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        target_dir: Option<String>,
        total_chunks: u64,
    },

    #[serde(rename = "file_chunk", rename_all = "camelCase")]
    FileChunk {
        transfer_id: String,
        index: u64,
        data: String,
    },

    #[serde(rename = "file_complete", rename_all = "camelCase")]
    FileComplete {
        transfer_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        saved_path: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },

    #[serde(rename = "file_cancel", rename_all = "camelCase")]
    FileCancel {
        transfer_id: String,
        #[serde(default)]
        reason: Option<String>,
    },

    // Annotations
    #[serde(rename = "annotate_stroke", rename_all = "camelCase")]
    AnnotateStroke { stroke: AnnotationStroke },

    #[serde(rename = "annotate_laser", rename_all = "camelCase")]
    AnnotateLaser {
        x: f64,
        y: f64,
        active: bool,
        #[serde(default)]
        display_id: Option<String>,
    },

    #[serde(rename = "annotate_clear")]
    AnnotateClear {},

    // System diagnostics
    #[serde(rename = "sysinfo_req", rename_all = "camelCase")]
    SysinfoReq { request_id: String },

    #[serde(rename = "sysinfo_res", rename_all = "camelCase")]
    SysinfoRes {
        request_id: String,
        telemetry: system::SystemTelemetry,
    },

    #[serde(rename = "process_kill_req", rename_all = "camelCase")]
    ProcessKillReq { request_id: String, pid: u32 },

    #[serde(rename = "process_kill_res", rename_all = "camelCase")]
    ProcessKillRes {
        request_id: String,
        pid: u32,
        ok: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },

    // Remote Terminal
    #[serde(rename = "term_exec", rename_all = "camelCase")]
    TermExec {
        request_id: String,
        command: String,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        shell: Option<String>,
        #[serde(default)]
        timeout_sec: Option<u64>,
        #[serde(default)]
        run_as: Option<String>,
    },

    #[serde(rename = "term_output", rename_all = "camelCase")]
    TermOutput {
        request_id: String,
        #[serde(flatten)]
        output: system::TerminalOutput,
    },

    // Background async command jobs
    #[serde(rename = "term_job_start", rename_all = "camelCase")]
    TermJobStart {
        request_id: String,
        command: String,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        shell: Option<String>,
        #[serde(default)]
        timeout_sec: Option<u64>,
        #[serde(default)]
        run_as: Option<String>,
    },

    #[serde(rename = "term_job_poll", rename_all = "camelCase")]
    TermJobPoll {
        request_id: String,
        job_id: String,
        #[serde(default)]
        stdout_offset: Option<usize>,
        #[serde(default)]
        stderr_offset: Option<usize>,
        #[serde(default)]
        max_bytes: Option<usize>,
    },

    #[serde(rename = "term_job_cancel", rename_all = "camelCase")]
    TermJobCancel {
        request_id: String,
        job_id: String,
    },

    #[serde(rename = "term_job_status", rename_all = "camelCase")]
    TermJobStatus {
        request_id: String,
        job: system::JobStatusSnapshot,
    },

    // Visible desktop windows enumeration
    #[serde(rename = "windows_list_req", rename_all = "camelCase")]
    WindowsListReq { request_id: String },

    #[serde(rename = "windows_list_res", rename_all = "camelCase")]
    WindowsListRes {
        request_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        display_id: Option<String>,
        windows: Vec<system::WindowInfo>,
    },

    // Desktop & UAC Secure Desktop inspection/response
    #[serde(rename = "desktop_state", rename_all = "camelCase")]
    DesktopState {
        #[serde(flatten)]
        snapshot: win_uac::DesktopStateSnapshot,
    },

    #[serde(rename = "uac_status_req", rename_all = "camelCase")]
    UacStatusReq {
        request_id: String,
        #[serde(default)]
        include_screenshot: Option<bool>,
    },

    #[serde(rename = "uac_status_res", rename_all = "camelCase")]
    UacStatusRes {
        request_id: String,
        status: win_uac::UacStatus,
    },

    #[serde(rename = "uac_respond_req", rename_all = "camelCase")]
    UacRespondReq {
        request_id: String,
        action: String,
        #[serde(default)]
        username: Option<String>,
        #[serde(default)]
        password: Option<String>,
        #[serde(default)]
        allow_keyboard_fallback: Option<bool>,
    },

    #[serde(rename = "uac_respond_res", rename_all = "camelCase")]
    UacRespondRes {
        request_id: String,
        result: win_uac::UacRespondResult,
    },

    // Native Windows Registry operations
    #[serde(rename = "reg_read_req", rename_all = "camelCase")]
    RegReadReq {
        request_id: String,
        #[serde(flatten)]
        req: win_registry::RegReadRequest,
    },

    #[serde(rename = "reg_read_res", rename_all = "camelCase")]
    RegReadRes {
        request_id: String,
        result: win_registry::RegReadResult,
    },

    #[serde(rename = "reg_search_req", rename_all = "camelCase")]
    RegSearchReq {
        request_id: String,
        #[serde(flatten)]
        req: win_registry::RegSearchRequest,
    },

    #[serde(rename = "reg_search_res", rename_all = "camelCase")]
    RegSearchRes {
        request_id: String,
        result: win_registry::RegSearchResult,
    },

    #[serde(rename = "reg_write_req", rename_all = "camelCase")]
    RegWriteReq {
        request_id: String,
        #[serde(flatten)]
        req: win_registry::RegWriteRequest,
    },

    #[serde(rename = "reg_write_res", rename_all = "camelCase")]
    RegWriteRes {
        request_id: String,
        result: win_registry::RegMutationResult,
    },

    #[serde(rename = "reg_delete_req", rename_all = "camelCase")]
    RegDeleteReq {
        request_id: String,
        #[serde(flatten)]
        req: win_registry::RegDeleteRequest,
    },

    #[serde(rename = "reg_delete_res", rename_all = "camelCase")]
    RegDeleteRes {
        request_id: String,
        result: win_registry::RegMutationResult,
    },

    // Window management, file management & drag
    #[serde(rename = "window_manage_req", rename_all = "camelCase")]
    WindowManageReq {
        request_id: String,
        action: String,
        #[serde(default)]
        window_id: Option<u32>,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        x: Option<i32>,
        #[serde(default)]
        y: Option<i32>,
        #[serde(default)]
        width: Option<i32>,
        #[serde(default)]
        height: Option<i32>,
    },

    #[serde(rename = "window_manage_res", rename_all = "camelCase")]
    WindowManageRes {
        request_id: String,
        #[serde(flatten)]
        result: win_uac::WindowManageResult,
    },

    #[serde(rename = "file_manage_req", rename_all = "camelCase")]
    FileManageReq {
        request_id: String,
        action: String,
        path: String,
        #[serde(default)]
        destination_path: Option<String>,
        #[serde(default)]
        recursive: Option<bool>,
        #[serde(default)]
        overwrite: Option<bool>,
    },

    #[serde(rename = "file_manage_res", rename_all = "camelCase")]
    FileManageRes {
        request_id: String,
        #[serde(flatten)]
        result: files::FileManageResult,
    },

    #[serde(rename = "mouse_drag", rename_all = "camelCase")]
    MouseDrag {
        from_x: f64,
        from_y: f64,
        to_x: f64,
        to_y: f64,
        #[serde(default)]
        button: Option<String>,
        #[serde(default)]
        steps: Option<u32>,
        #[serde(default)]
        display_id: Option<String>,
    },

    // Plaintext control-plane MCP RPC bridge (SessionRoom <-> Technician viewer; never relayed to Guest)
    #[serde(rename = "mcp_rpc_req", rename_all = "camelCase")]
    McpRpcReq {
        request_id: String,
        tool: String,
        #[serde(default)]
        args: serde_json::Value,
        #[serde(default)]
        timeout_ms: Option<u64>,
        #[serde(default)]
        approval_timeout_ms: Option<u64>,
    },

    #[serde(rename = "mcp_rpc_state", rename_all = "camelCase")]
    McpRpcState {
        request_id: String,
        state: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        queue_length: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ai_mode: Option<String>,
    },

    #[serde(rename = "mcp_rpc_cancel", rename_all = "camelCase")]
    McpRpcCancel {
        request_id: String,
        #[serde(default)]
        reason: Option<String>,
    },

    #[serde(rename = "mcp_rpc_res", rename_all = "camelCase")]
    McpRpcRes {
        request_id: String,
        ok: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        result: Option<serde_json::Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<String>,
    },

    #[serde(other)]
    Unknown,
}

pub fn normalize_session_code(input: &str) -> String {
    input
        .chars()
        .filter(|c| c.is_ascii_digit())
        .take(6)
        .collect()
}

pub fn format_session_code(code: &str) -> String {
    let clean = normalize_session_code(code);
    if clean.len() <= 3 {
        clean
    } else {
        format!("{}-{}", &clean[..3], &clean[3..])
    }
}

pub fn format_device_id(id: &str) -> String {
    let clean: String = id.chars().filter(|c| c.is_ascii_digit()).take(9).collect();
    if clean.len() <= 3 {
        clean
    } else if clean.len() <= 6 {
        format!("{}-{}", &clean[..3], &clean[3..])
    } else {
        format!("{}-{}-{}", &clean[..3], &clean[3..6], &clean[6..])
    }
}

pub fn is_valid_session_code(code: &str) -> bool {
    let clean = normalize_session_code(code);
    clean.len() == 6 && clean.bytes().all(|b| b.is_ascii_digit())
}

pub fn compare_semver(a: &str, b: &str) -> std::cmp::Ordering {
    let parse = |raw: &str| -> [u64; 3] {
        let trimmed = raw.trim();
        let without_v = trimmed
            .strip_prefix('v')
            .or_else(|| trimmed.strip_prefix('V'))
            .unwrap_or(trimmed);
        let core = without_v.split(&['-', '+'][..]).next().unwrap_or("");
        let mut parts = core.split('.');
        let n = |p: Option<&str>| -> u64 { p.and_then(|s| s.parse::<u64>().ok()).unwrap_or(0) };
        [n(parts.next()), n(parts.next()), n(parts.next())]
    };
    parse(a).cmp(&parse(b))
}
