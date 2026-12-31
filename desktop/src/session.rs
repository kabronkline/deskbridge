use crate::autostart::sync_login_item;
use crate::capture::{
    list_displays, preset_to_params, CaptureConfig, CaptureManager, CapturedFrame, DisplayInfo,
    ViewportRoi,
};
use crate::config::{ConfigPatch, ConfigStore, DesktopConfig, ServiceStatusSnapshot, StoredLegalConsent};
use crate::e2ee::{
    derive_unattended_auth_secret, derive_unattended_e2ee_psk, is_valid_session_psk,
    E2eeErrorCode, E2eePeerSession, E2eeVerifiedState,
};
use crate::errors::{
    classify_server_message, classify_ws_connect_error, write_crash_log, AppError,
};
use crate::files::FileService;
use crate::input::InputController;
use crate::launch::JoinTarget;
use crate::p2p::{spawn_p2p_session, P2pEvent, P2pHandle, TransportPath};
use crate::protocol::{
    format_session_code, is_valid_session_code, normalize_session_code, ChatMessage, GuestInfo,
    IceServerConfig, OsPermissionsGranted, RelayTile, SessionPermissions, TechnicianProfile,
    WireMessage,
};
use crate::system::{
    arch_name, collect_system_telemetry, collect_visible_windows, detect_available_shells,
    host_name, kill_process_by_id, os_release_string, platform_name,
    run_remote_command_with_context, user_name, JobManager,
};
use crate::updater::{check_client_version, UpdateStatus};
use crate::win_service::{
    is_service_running, query_service_state, request_elevated_service_action, ServiceAction,
    ServiceInstallState,
};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use std::collections::HashSet;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{mpsc, watch};
use tokio::time::timeout;
use tokio_tungstenite::{
    connect_async_tls_with_config,
    tungstenite::{client::IntoClientRequest, Message},
};
use winit::event_loop::EventLoopProxy;

#[derive(Debug, Clone)]
pub enum AppEvent {
    StateChanged,
    TechStateChanged,
    TechFrameReady,
    RequestRepaint,
    RemoteOverlay(crate::overlay::OverlayEvent),
    RetryTray,
    ForwardArgs(Vec<String>),
    DesktopAuthCompleted {
        token: String,
        state: String,
    },
    DesktopAuthPollEnded {
        state: String,
    },
    CheckClipboard,
    UnattendedJoin {
        code: String,
        psk: Option<String>,
        auto_accept: bool,
    },
    TrayOpen,
    TraySettings,
    TrayQuit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionPhase {
    Idle,
    Connecting,
    Consent,
    Active,
    Paused,
}

#[derive(Debug, Clone)]
pub struct SharedState {
    pub config: DesktopConfig,
    pub phase: SessionPhase,
    pub active_code: String,
    pub active_psk: Option<String>,
    pub technician: Option<TechnicianProfile>,
    pub e2ee_verified: Option<E2eeVerifiedState>,
    pub e2ee_confirmed: bool,
    pub e2ee_mismatch: Option<String>,
    pub permissions: SessionPermissions,
    pub os_perms: OsPermissionsGranted,
    pub recording_by_tech: bool,
    pub annotation_active: bool,
    pub input_locked: bool,
    pub unattended_online: bool,
    pub active_error: Option<AppError>,
    pub last_error: Option<AppError>,
    pub chat_messages: Vec<ChatMessage>,
    pub activity_log: Vec<String>,
    pub displays: Vec<DisplayInfo>,
    pub active_display_id: String,
    pub update_status: UpdateStatus,
    pub pending_clipboard_join: Option<JoinTarget>,
    pub last_seen_clipboard: Option<String>,
    pub auto_accept_current: bool,
    pub paused_by_guest: bool,
    pub transport_path: TransportPath,
    pub service_state: ServiceInstallState,
    pub service_status: Option<ServiceStatusSnapshot>,
    pub service_busy: bool,
    pub can_elevate: bool,
    pub is_elevated: bool,
    pub is_system: bool,
    pub uac_secure_desktop_enabled: bool,
}

impl SharedState {
    pub fn can_interact_with_uac(&self) -> bool {
        crate::win_uac::compute_can_interact_with_uac(
            self.is_system,
            self.is_elevated,
            self.uac_secure_desktop_enabled,
        )
    }

    pub fn new(config: DesktopConfig, os_perms: OsPermissionsGranted, displays: Vec<DisplayInfo>) -> Self {
        let pref_disp = config.preferences.display.default_display_id.trim();
        let active_display_id = if !pref_disp.is_empty() && displays.iter().any(|d| d.id == pref_disp) {
            pref_disp.to_string()
        } else {
            displays
                .iter()
                .find(|d| d.is_primary)
                .or_else(|| displays.first())
                .map(|d| d.id.clone())
                .unwrap_or_default()
        };
        let default_perms = config.preferences.input.default_permissions.to_session_permissions();
        let service_state = query_service_state();
        let service_status = if matches!(
            service_state,
            ServiceInstallState::Running | ServiceInstallState::Starting
        ) {
            crate::config::read_service_status()
        } else {
            None
        };
        Self {
            config,
            phase: SessionPhase::Idle,
            active_code: String::new(),
            active_psk: None,
            technician: None,
            e2ee_verified: None,
            e2ee_confirmed: false,
            e2ee_mismatch: None,
            permissions: default_perms,
            os_perms,
            recording_by_tech: false,
            annotation_active: false,
            input_locked: false,
            unattended_online: false,
            active_error: None,
            last_error: None,
            chat_messages: Vec::new(),
            activity_log: Vec::new(),
            displays,
            active_display_id,
            update_status: UpdateStatus::default(),
            pending_clipboard_join: None,
            last_seen_clipboard: None,
            auto_accept_current: false,
            paused_by_guest: false,
            transport_path: TransportPath::CloudflareRelay,
            service_state,
            service_status,
            service_busy: false,
            can_elevate: crate::input::can_process_elevate(),
            is_elevated: crate::input::is_process_elevated(),
            is_system: crate::win_uac::is_running_as_system(),
            uac_secure_desktop_enabled: crate::win_uac::is_uac_secure_desktop_enabled(),
        }
    }

    pub fn push_log(&mut self, msg: impl Into<String>) {
        let secs = now_ms() / 1000;
        let tod = secs % 86400;
        let h = (tod / 3600) % 24;
        let m = (tod / 60) % 60;
        let s = tod % 60;
        self.activity_log.push(format!("[{h:02}:{m:02}:{s:02}] {}", msg.into()));
        if self.activity_log.len() > 120 {
            let drain = self.activity_log.len() - 120;
            self.activity_log.drain(0..drain);
        }
    }
}

pub enum UiCommand {
    Connect {
        code: String,
        psk: Option<String>,
        auto_accept: bool,
        server_override: Option<String>,
    },
    AcceptConsent {
        permissions: SessionPermissions,
    },
    DeclineConsent,
    TogglePause,
    Disconnect {
        notify_peer: bool,
        reason: String,
    },
    ShutdownFlush {
        notify_peer: bool,
        reason: String,
        ack: std::sync::mpsc::SyncSender<()>,
    },
    UpdatePermissions(SessionPermissions),
    RenegotiateSasOnly,
    #[allow(dead_code)]
    RetryWithPsk(String),
    SendChat(String),
    UpdateConfig(ConfigPatch),
    RotatePasscode,
    RefreshPermissions,
    RequestOsPermissions,
    CheckUpdates,
    InstallWindowsService,
    UninstallWindowsService,
    SyncWindowsService,
    #[allow(dead_code)]
    RefreshServiceStatus,
    AcceptLegalAgreement,
    RetrySyncLegalConsent,
    #[allow(dead_code)]
    ServiceHandoffJoin {
        code: String,
        psk: Option<String>,
        server_override: Option<String>,
    },
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub(crate) fn to_ws_origin(server_url: &str) -> String {
    let trimmed = server_url.trim().trim_end_matches('/');
    if let Some(rest) = trimmed.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        format!("wss://{trimmed}")
    }
}

pub fn build_guest_info(
    device_id: Option<String>,
    displays: Vec<DisplayInfo>,
    perms: OsPermissionsGranted,
) -> GuestInfo {
    GuestInfo {
        hostname: host_name(),
        platform: platform_name().to_string(),
        os_version: os_release_string(),
        arch: arch_name().to_string(),
        username: user_name(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        device_id,
        displays,
        capabilities: Some(vec![
            "webrtc".into(),
            "relay".into(),
            "tiles".into(),
            "hdr".into(),
            "clipboard".into(),
            "files".into(),
            "file_range".into(),
            "sysinfo".into(),
            "terminal".into(),
            "jobs".into(),
            "windows".into(),
            "registry".into(),
            "uac".into(),
            "win_admin".into(),
        ]),
        shells: Some(detect_available_shells()),
        permissions_granted: Some(perms),
        is_elevated: Some(crate::input::is_process_elevated()),
        can_elevate: Some(crate::input::can_process_elevate()),
        is_system: Some(crate::win_uac::is_running_as_system()),
        service_state: Some(crate::win_uac::service_state_label().to_string()),
        active_desktop: {
            #[cfg(target_os = "windows")]
            {
                crate::win_capture::active_input_desktop_name()
            }
            #[cfg(not(target_os = "windows"))]
            {
                None
            }
        },
        uac_prompt_active: {
            #[cfg(target_os = "windows")]
            {
                Some(crate::win_uac::quick_desktop_uac_probe().uac_prompt_active)
            }
            #[cfg(not(target_os = "windows"))]
            {
                Some(false)
            }
        },
        uac_secure_desktop_enabled: {
            #[cfg(target_os = "windows")]
            {
                Some(crate::win_uac::is_uac_secure_desktop_enabled())
            }
            #[cfg(not(target_os = "windows"))]
            {
                None
            }
        },
        can_interact_with_uac: Some(crate::win_uac::quick_desktop_uac_probe().can_interact_with_uac),
        active_console_user: crate::win_uac::active_console_username(),
    }
}

pub struct BackendContext {
    pub store: Arc<ConfigStore>,
    pub state: Arc<Mutex<SharedState>>,
    pub proxy: Option<EventLoopProxy<AppEvent>>,
    pub status_notify: Option<Arc<tokio::sync::Notify>>,
    pub is_service_agent: bool,
    pub cmd_tx: mpsc::UnboundedSender<UiCommand>,
    pub input: Arc<InputController>,
    pub capture: Arc<CaptureManager>,
    pub files: Arc<FileService>,
    pub jobs: Arc<JobManager>,
    pub active_session_id: AtomicU64,
}

impl BackendContext {
    fn notify(&self) {
        if let Some(proxy) = &self.proxy {
            let _ = proxy.send_event(AppEvent::StateChanged);
        }
        if let Some(notify) = &self.status_notify {
            notify.notify_one();
        }
    }
}

pub fn spawn_backend(
    ctx: Arc<BackendContext>,
    mut cmd_rx: mpsc::UnboundedReceiver<UiCommand>,
) {
    tokio::spawn(async move {
        let (unattended_tx, unattended_rx) = watch::channel(ctx.store.get());
        tokio::spawn(run_unattended_supervisor(Arc::clone(&ctx), unattended_rx));
        {
            let ctx_legal_init = Arc::clone(&ctx);
            tokio::spawn(async move {
                retry_pending_legal_sync(&ctx_legal_init).await;
            });
        }

        // Initial version check + periodic 4-hour poll
        {
            let ctx_upd = Arc::clone(&ctx);
            tokio::spawn(async move {
                loop {
                    let cfg = ctx_upd.store.get();
                    if cfg.preferences.general.auto_check_updates {
                        if let Ok(status) = check_client_version(&cfg.server_url).await {
                            let mut st = ctx_upd.state.lock().expect("state lock");
                            st.update_status = status;
                            drop(st);
                            ctx_upd.notify();
                        }
                    }
                    tokio::time::sleep(Duration::from_secs(4 * 3600)).await;
                }
            });
        }

        let mut active_session_cancel: Option<watch::Sender<bool>> = None;
        let mut active_session_tx: Option<mpsc::UnboundedSender<SessionAction>> = None;
        let mut active_session_handle: Option<tokio::task::JoinHandle<()>> = None;

        async fn stop_active_session(
            cancel_opt: &mut Option<watch::Sender<bool>>,
            tx_opt: &mut Option<mpsc::UnboundedSender<SessionAction>>,
            handle_opt: &mut Option<tokio::task::JoinHandle<()>>,
        ) {
            if let Some(cancel) = cancel_opt.take() {
                let _ = cancel.send(true);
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
                UiCommand::Connect {
                    code,
                    psk,
                    auto_accept,
                    server_override,
                } => {
                    let clean = normalize_session_code(&code);
                    if !is_valid_session_code(&clean) {
                        let err = AppError::by_code("DB-1001");
                        let mut st = ctx.state.lock().expect("state lock");
                        st.last_error = Some(err.clone());
                        st.active_error = Some(err);
                        drop(st);
                        ctx.notify();
                        continue;
                    }

                    if psk
                        .as_deref()
                        .is_some_and(|s| !s.trim().is_empty() && !is_valid_session_psk(Some(s)))
                    {
                        let err = AppError::by_code("DB-1002");
                        let mut st = ctx.state.lock().expect("state lock");
                        st.last_error = Some(err.clone());
                        st.active_error = Some(err);
                        drop(st);
                        ctx.notify();
                        continue;
                    }

                    let cfg_now = ctx.store.get();
                    let valid_psk_preview = psk
                        .as_deref()
                        .filter(|s| !s.trim().is_empty() && is_valid_session_psk(Some(s)))
                        .map(|s| s.trim().to_string());
                    if cfg_now.preferences.security.require_security_key && valid_psk_preview.is_none()
                    {
                        let err = AppError::by_code("DB-3001").with_message(
                            "Guest security settings require an end-to-end Security Key (#k=) on every session link.",
                        );
                        let mut st = ctx.state.lock().expect("state lock");
                        st.last_error = Some(err.clone());
                        st.active_error = Some(err);
                        drop(st);
                        ctx.notify();
                        continue;
                    }

                    let session_id = ctx.active_session_id.fetch_add(1, Ordering::SeqCst) + 1;
                    stop_active_session(
                        &mut active_session_cancel,
                        &mut active_session_tx,
                        &mut active_session_handle,
                    )
                    .await;
                    ctx.capture.stop();
                    ctx.capture.set_native_cursor_active(false);
                    ctx.input.release_all_inputs();
                    ctx.files.cancel_all();
                    ctx.jobs.cancel_all_running();
                    let default_perms = cfg_now.preferences.input.default_permissions.to_session_permissions();
                    let pref_disp = cfg_now.preferences.display.default_display_id.trim().to_string();
                    let was_locked = {
                        let mut st = ctx.state.lock().expect("state lock");
                        let prev = st.input_locked;
                        st.input_locked = false;
                        st.permissions = default_perms;
                        if !pref_disp.is_empty() && st.displays.iter().any(|d| d.id == pref_disp) {
                            st.active_display_id = pref_disp;
                        }
                        prev
                    };
                    if was_locked {
                        let _ = ctx.input.set_input_locked(false);
                    }

                    let valid_psk = valid_psk_preview;
                    let allow_headless_auto = ctx.is_service_agent && auto_accept && valid_psk.is_some();
                    let safe_auto_accept =
                        should_auto_accept_session(auto_accept, valid_psk.is_some())
                            && (!cfg_now.preferences.security.always_prompt_unattended
                                || allow_headless_auto);

                    let session_server = server_override
                        .filter(|s| is_safe_server_override(s))
                        .unwrap_or_else(|| cfg_now.server_url);

                    {
                        let mut st = ctx.state.lock().expect("state lock");
                        st.phase = SessionPhase::Connecting;
                        st.active_code = clean.clone();
                        st.active_psk = valid_psk.clone();
                        st.technician = None;
                        st.e2ee_verified = None;
                        st.e2ee_confirmed = false;
                        st.e2ee_mismatch = None;
                        st.recording_by_tech = false;
                        st.annotation_active = false;
                        st.paused_by_guest = false;
                        st.active_error = None;
                        st.chat_messages.clear();
                        st.auto_accept_current = safe_auto_accept;
                        st.paused_by_guest = false;
                        st.transport_path = TransportPath::CloudflareRelay;
                        st.pending_clipboard_join = None;
                        st.push_log(format!("Connecting to session {}...", format_session_code(&clean)));
                    }
                    ctx.notify();

                    let (cancel_tx, cancel_rx) = watch::channel(false);
                    let (act_tx, act_rx) = mpsc::unbounded_channel();
                    active_session_cancel = Some(cancel_tx);
                    active_session_tx = Some(act_tx);

                    active_session_handle = Some(tokio::spawn(run_guest_session(
                        Arc::clone(&ctx),
                        session_id,
                        clean,
                        session_server,
                        valid_psk,
                        safe_auto_accept,
                        cancel_rx,
                        act_rx,
                    )));
                }

                UiCommand::AcceptConsent { permissions } => {
                    {
                        let mut st = ctx.state.lock().expect("state lock");
                        st.permissions = permissions.clone();
                    }
                    if let Some(tx) = &active_session_tx {
                        let _ = tx.send(SessionAction::AcceptConsent(permissions));
                    }
                }

                UiCommand::DeclineConsent => {
                    ctx.active_session_id.fetch_add(1, Ordering::SeqCst);
                    if let Some(tx) = &active_session_tx {
                        let _ = tx.send(SessionAction::DeclineConsent);
                        tokio::time::sleep(Duration::from_millis(80)).await;
                    }
                    stop_active_session(
                        &mut active_session_cancel,
                        &mut active_session_tx,
                        &mut active_session_handle,
                    )
                    .await;
                    ctx.capture.stop();
                    reset_session_state(&ctx, None);
                }

                UiCommand::TogglePause => {
                    if let Some(tx) = &active_session_tx {
                        let _ = tx.send(SessionAction::TogglePause);
                    }
                }

                UiCommand::Disconnect {
                    notify_peer,
                    reason,
                } => {
                    ctx.active_session_id.fetch_add(1, Ordering::SeqCst);
                    if notify_peer {
                        if let Some(tx) = &active_session_tx {
                            let _ = tx.send(SessionAction::EndSession(reason.clone()));
                            tokio::time::sleep(Duration::from_millis(90)).await;
                        }
                    }
                    stop_active_session(
                        &mut active_session_cancel,
                        &mut active_session_tx,
                        &mut active_session_handle,
                    )
                    .await;
                    ctx.capture.stop();
                    reset_session_state(&ctx, None);
                }

                UiCommand::ShutdownFlush {
                    notify_peer,
                    reason,
                    ack,
                } => {
                    ctx.active_session_id.fetch_add(1, Ordering::SeqCst);
                    if notify_peer {
                        if let Some(tx) = &active_session_tx {
                            let _ = tx.send(SessionAction::EndSession(reason));
                            tokio::time::sleep(Duration::from_millis(120)).await;
                        }
                    }
                    stop_active_session(
                        &mut active_session_cancel,
                        &mut active_session_tx,
                        &mut active_session_handle,
                    )
                    .await;
                    ctx.capture.stop();
                    reset_session_state(&ctx, None);
                    let _ = ack.send(());
                }

                UiCommand::UpdatePermissions(perms) => {
                    if !perms.remote_control {
                        ctx.input.release_all_inputs();
                    }
                    if !perms.file_transfer {
                        ctx.files.cancel_all();
                    }
                    if !perms.remote_terminal {
                        ctx.jobs.cancel_all_running();
                    }
                    let was_locked = {
                        let mut st = ctx.state.lock().expect("state lock");
                        let prev = st.input_locked;
                        if !perms.remote_control {
                            st.input_locked = false;
                        }
                        st.permissions = perms.clone();
                        prev
                    };
                    if !perms.remote_control && was_locked {
                        let _ = ctx.input.set_input_locked(false);
                    }
                    if let Some(tx) = &active_session_tx {
                        let _ = tx.send(SessionAction::SendWire(WireMessage::PermissionsUpdate {
                            permissions: perms,
                        }));
                    }
                    ctx.notify();
                }

                UiCommand::RenegotiateSasOnly => {
                    if let Some(tx) = &active_session_tx {
                        let _ = tx.send(SessionAction::RenegotiateSasOnly);
                    }
                }

                UiCommand::RetryWithPsk(raw_psk) => {
                    if let Some(tx) = &active_session_tx {
                        let _ = tx.send(SessionAction::RetryWithPsk(raw_psk));
                    }
                }

                UiCommand::SendChat(text) => {
                    let clean = text.trim().to_string();
                    if clean.is_empty() {
                        continue;
                    }
                    let msg = ChatMessage {
                        id: format!("{}-{}", now_ms(), rand::random::<u32>()),
                        sender: "guest".into(),
                        sender_name: host_name(),
                        text: clean,
                        timestamp: now_ms(),
                    };
                    {
                        let mut st = ctx.state.lock().expect("state lock");
                        st.chat_messages.push(msg.clone());
                    }
                    if let Some(tx) = &active_session_tx {
                        let _ = tx.send(SessionAction::SendWire(WireMessage::ChatMessage {
                            message: msg,
                        }));
                    }
                    ctx.notify();
                }

                UiCommand::UpdateConfig(patch) => {
                    let prev = ctx.store.get();
                    let next = ctx.store.update(patch);
                    let svc_state = query_service_state();
                    let svc_installed = !matches!(
                        svc_state,
                        ServiceInstallState::NotInstalled | ServiceInstallState::Unavailable
                    );
                    if prev.unattended_enabled != next.unattended_enabled && !svc_installed {
                        sync_login_item(next.unattended_enabled);
                    }
                    ctx.capture.update_display_prefs(&next.preferences.display);
                    {
                        let mut st = ctx.state.lock().expect("state lock");
                        if st.phase == SessionPhase::Idle {
                            st.permissions = next
                                .preferences
                                .input
                                .default_permissions
                                .to_session_permissions();
                            let pref_disp = next.preferences.display.default_display_id.trim();
                            if !pref_disp.is_empty()
                                && st.displays.iter().any(|d| d.id == pref_disp)
                            {
                                st.active_display_id = pref_disp.to_string();
                            }
                        }
                        st.config = next.clone();
                        st.service_state = svc_state;
                        st.push_log("Saved DeskBridge settings");
                    }
                    if prev.preferences.network.transport_mode != next.preferences.network.transport_mode {
                        if let Some(tx) = &active_session_tx {
                            let _ = tx.send(SessionAction::SetNetworkRelayOnly(
                                next.preferences.network.transport_mode == "relay",
                            ));
                        }
                    }
                    let service_relevant_change = prev.server_url != next.server_url
                        || prev.device_id != next.device_id
                        || prev.passcode != next.passcode
                        || prev.unattended_enabled != next.unattended_enabled
                        || prev.technician_token != next.technician_token
                        || prev.preferences.display != next.preferences.display
                        || prev.preferences.input != next.preferences.input
                        || prev.preferences.file_sharing != next.preferences.file_sharing
                        || prev.preferences.security != next.preferences.security
                        || prev.preferences.network != next.preferences.network;
                    if !ctx.is_service_agent && svc_installed && service_relevant_change {
                        let _ = ctx.cmd_tx.send(UiCommand::SyncWindowsService);
                    }
                    let _ = unattended_tx.send(next);
                    ctx.notify();
                }

                UiCommand::RotatePasscode => {
                    let next = ctx.store.rotate_passcode();
                    let svc_state = query_service_state();
                    let svc_installed = !matches!(
                        svc_state,
                        ServiceInstallState::NotInstalled | ServiceInstallState::Unavailable
                    );
                    {
                        let mut st = ctx.state.lock().expect("state lock");
                        st.config = next.clone();
                        st.service_state = svc_state;
                        st.push_log("Rotated Unattended Access passcode.");
                    }
                    if !ctx.is_service_agent && svc_installed {
                        let _ = ctx.cmd_tx.send(UiCommand::SyncWindowsService);
                    }
                    let _ = unattended_tx.send(next);
                    ctx.notify();
                }

                UiCommand::RefreshPermissions => {
                    let perms = ctx.input.check_permissions();
                    let displays = list_displays();
                    ctx.input.update_displays(displays.clone());
                    {
                        let mut st = ctx.state.lock().expect("state lock");
                        st.os_perms = perms;
                        st.displays = displays;
                    }
                    ctx.notify();
                }

                UiCommand::RequestOsPermissions => {
                    let perms = ctx.input.request_permissions();
                    let displays = list_displays();
                    ctx.input.update_displays(displays.clone());
                    {
                        let mut st = ctx.state.lock().expect("state lock");
                        st.os_perms = perms;
                        st.displays = displays;
                    }
                    ctx.notify();
                }

                UiCommand::CheckUpdates => {
                    let ctx_upd = Arc::clone(&ctx);
                    tokio::spawn(async move {
                        let server = ctx_upd.store.get().server_url;
                        if let Ok(status) = check_client_version(&server).await {
                            let mut st = ctx_upd.state.lock().expect("state lock");
                            st.update_status = status;
                            drop(st);
                            ctx_upd.notify();
                        }
                    });
                }

                UiCommand::InstallWindowsService => {
                    if ctx.is_service_agent {
                        continue;
                    }
                    let already_busy = {
                        let mut st = ctx.state.lock().expect("state lock");
                        if st.service_busy {
                            true
                        } else {
                            st.service_busy = true;
                            st.active_error = None;
                            st.push_log("Requesting Windows UAC approval to install DeskBridgeService...");
                            false
                        }
                    };
                    if already_busy {
                        continue;
                    }
                    ctx.notify();
                    let seed = ctx.store.get().to_seed_payload(Some(true));
                    let seed_json = serde_json::to_string(&seed).unwrap_or_default();
                    let ctx_svc = Arc::clone(&ctx);
                    let utx = unattended_tx.clone();
                    tokio::spawn(async move {
                        let res = tokio::task::spawn_blocking(move || {
                            request_elevated_service_action(ServiceAction::Install, Some(seed_json))
                        })
                        .await
                        .unwrap_or_else(|e| {
                            Err(AppError::by_code("DB-5005").with_technical(e.to_string()))
                        });
                        match res {
                            Ok(()) => {
                                sync_login_item(false);
                                let next_cfg = ctx_svc.store.update(ConfigPatch {
                                    unattended_enabled: Some(true),
                                    ..Default::default()
                                });
                                let svc_state = query_service_state();
                                let svc_snap = crate::config::read_service_status();
                                {
                                    let mut st = ctx_svc.state.lock().expect("state lock");
                                    st.service_busy = false;
                                    st.service_state = svc_state;
                                    st.unattended_online =
                                        svc_snap.as_ref().map(|s| s.online).unwrap_or(false);
                                    st.service_status = svc_snap;
                                    st.config = next_cfg.clone();
                                    st.push_log(
                                        "DeskBridge Windows System Service installed and running.",
                                    );
                                }
                                let _ = utx.send(next_cfg);
                                spawn_legal_consent_upload(
                                    Arc::clone(&ctx_svc),
                                    "unattended_service_consent",
                                    None,
                                    false,
                                );
                            }
                            Err(err) => {
                                let svc_state = query_service_state();
                                let mut st = ctx_svc.state.lock().expect("state lock");
                                st.service_busy = false;
                                st.service_state = svc_state;
                                st.push_log(format!(
                                    "Windows Service setup notice [{}]: {}",
                                    err.code, err.title
                                ));
                                st.last_error = Some(err.clone());
                                st.active_error = Some(err);
                            }
                        }
                        ctx_svc.notify();
                    });
                }

                UiCommand::UninstallWindowsService => {
                    if ctx.is_service_agent {
                        continue;
                    }
                    let already_busy = {
                        let mut st = ctx.state.lock().expect("state lock");
                        if st.service_busy {
                            true
                        } else {
                            st.service_busy = true;
                            st.active_error = None;
                            st.push_log(
                                "Requesting Windows UAC approval to remove DeskBridgeService...",
                            );
                            false
                        }
                    };
                    if already_busy {
                        continue;
                    }
                    ctx.notify();
                    let ctx_svc = Arc::clone(&ctx);
                    let utx = unattended_tx.clone();
                    tokio::spawn(async move {
                        let res = tokio::task::spawn_blocking(|| {
                            request_elevated_service_action(ServiceAction::Uninstall, None)
                        })
                        .await
                        .unwrap_or_else(|e| {
                            Err(AppError::by_code("DB-5005").with_technical(e.to_string()))
                        });
                        match res {
                            Ok(()) => {
                                sync_login_item(false);
                                let next_cfg = ctx_svc.store.update(ConfigPatch {
                                    unattended_enabled: Some(false),
                                    ..Default::default()
                                });
                                let svc_state = query_service_state();
                                {
                                    let mut st = ctx_svc.state.lock().expect("state lock");
                                    st.service_busy = false;
                                    st.service_state = svc_state;
                                    st.service_status = None;
                                    st.unattended_online = false;
                                    st.config = next_cfg.clone();
                                    st.push_log("DeskBridge Windows System Service removed.");
                                }
                                let _ = utx.send(next_cfg);
                                spawn_legal_consent_upload(
                                    Arc::clone(&ctx_svc),
                                    "unattended_service_consent",
                                    None,
                                    false,
                                );
                            }
                            Err(err) => {
                                let svc_state = query_service_state();
                                let mut st = ctx_svc.state.lock().expect("state lock");
                                st.service_busy = false;
                                st.service_state = svc_state;
                                st.push_log(format!(
                                    "Windows Service removal notice [{}]: {}",
                                    err.code, err.title
                                ));
                                st.last_error = Some(err.clone());
                                st.active_error = Some(err);
                            }
                        }
                        ctx_svc.notify();
                    });
                }

                UiCommand::SyncWindowsService => {
                    if ctx.is_service_agent {
                        continue;
                    }
                    let already_busy = {
                        let mut st = ctx.state.lock().expect("state lock");
                        if st.service_busy {
                            true
                        } else {
                            st.service_busy = true;
                            false
                        }
                    };
                    if already_busy {
                        continue;
                    }
                    ctx.notify();
                    let cfg_now = ctx.store.get();
                    let seed = cfg_now.to_seed_payload(Some(true));
                    let seed_json = serde_json::to_string(&seed).unwrap_or_default();
                    let ctx_svc = Arc::clone(&ctx);
                    tokio::spawn(async move {
                        let res = tokio::task::spawn_blocking(move || {
                            if crate::input::is_process_elevated() {
                                let mstore = crate::config::ConfigStore::new_machine(
                                    crate::config::machine_config_path(),
                                );
                                mstore.apply_seed(seed);
                                let _ = crate::win_service::request_service_reload_config();
                                Ok(())
                            } else {
                                request_elevated_service_action(
                                    ServiceAction::SyncConfig,
                                    Some(seed_json),
                                )
                            }
                        })
                        .await
                        .unwrap_or_else(|e| {
                            Err(AppError::by_code("DB-5005").with_technical(e.to_string()))
                        });
                        {
                            let mut st = ctx_svc.state.lock().expect("state lock");
                            st.service_busy = false;
                            st.service_state = query_service_state();
                            if let Err(err) = res {
                                st.push_log(format!(
                                    "Windows Service settings sync notice [{}]: {}",
                                    err.code, err.title
                                ));
                                st.last_error = Some(err.clone());
                                st.active_error = Some(err);
                            } else {
                                st.push_log("Synced settings to DeskBridge Windows Service.");
                            }
                        }
                        ctx_svc.notify();
                    });
                }

                UiCommand::RefreshServiceStatus => {
                    let svc_state = query_service_state();
                    let svc_snap = if matches!(
                        svc_state,
                        ServiceInstallState::Running | ServiceInstallState::Starting
                    ) {
                        crate::config::read_service_status()
                    } else {
                        None
                    };
                    {
                        let mut st = ctx.state.lock().expect("state lock");
                        st.service_state = svc_state;
                        st.service_status = svc_snap.clone();
                        if !ctx.is_service_agent
                            && matches!(
                                svc_state,
                                ServiceInstallState::Running | ServiceInstallState::Starting
                            )
                        {
                            st.unattended_online =
                                svc_snap.as_ref().map(|s| s.online).unwrap_or(false);
                        }
                    }
                    ctx.notify();
                }

                UiCommand::AcceptLegalAgreement => {
                    spawn_legal_consent_upload(
                        Arc::clone(&ctx),
                        "guest_eula",
                        None,
                        true,
                    );
                }

                UiCommand::RetrySyncLegalConsent => {
                    let ctx_sync = Arc::clone(&ctx);
                    tokio::spawn(async move {
                        retry_pending_legal_sync(&ctx_sync).await;
                    });
                }

                UiCommand::ServiceHandoffJoin {
                    code,
                    psk,
                    server_override,
                } => {
                    if !ctx.is_service_agent {
                        continue;
                    }
                    let clean = normalize_session_code(&code);
                    if !is_valid_session_code(&clean) {
                        continue;
                    }
                    let cfg_now = ctx.store.get();
                    let session_id = ctx.active_session_id.fetch_add(1, Ordering::SeqCst) + 1;
                    stop_active_session(
                        &mut active_session_cancel,
                        &mut active_session_tx,
                        &mut active_session_handle,
                    )
                    .await;
                    ctx.capture.stop();
                    ctx.input.release_all_inputs();
                    ctx.files.cancel_all();
                    ctx.jobs.cancel_all_running();
                    let valid_psk = psk
                        .as_deref()
                        .filter(|s| !s.trim().is_empty() && is_valid_session_psk(Some(s)))
                        .map(|s| s.trim().to_string());
                    let session_server = server_override
                        .filter(|s| is_safe_server_override(s))
                        .unwrap_or_else(|| cfg_now.server_url);
                    {
                        let mut st = ctx.state.lock().expect("state lock");
                        st.phase = SessionPhase::Connecting;
                        st.active_code = clean.clone();
                        st.active_psk = valid_psk.clone();
                        st.technician = None;
                        st.e2ee_verified = None;
                        st.e2ee_confirmed = false;
                        st.e2ee_mismatch = None;
                        st.active_error = None;
                        st.auto_accept_current = true;
                        st.push_log(format!(
                            "Service taking over live session {} (Full UAC mode)...",
                            format_session_code(&clean)
                        ));
                    }
                    ctx.notify();
                    let (cancel_tx, cancel_rx) = watch::channel(false);
                    let (act_tx, act_rx) = mpsc::unbounded_channel();
                    active_session_cancel = Some(cancel_tx);
                    active_session_tx = Some(act_tx);
                    active_session_handle = Some(tokio::spawn(run_guest_session(
                        Arc::clone(&ctx),
                        session_id,
                        clean,
                        session_server,
                        valid_psk,
                        true,
                        cancel_rx,
                        act_rx,
                    )));
                }
            }
        }
    });
}

fn spawn_legal_consent_upload(
    ctx: Arc<BackendContext>,
    consent_type: &'static str,
    session_code: Option<String>,
    save_as_primary: bool,
) {
    let mut cfg = ctx.store.get();
    if !crate::legal::is_valid_signing_key_b64(&cfg.legal_signing_key) {
        let fresh_key = crate::legal::generate_signing_key_b64();
        cfg = ctx.store.update(ConfigPatch {
            legal_signing_key: Some(fresh_key),
            ..Default::default()
        });
    }
    let accepted_at = now_ms();
    let stmt = crate::legal::ConsentStatement {
        consent_type: consent_type.to_string(),
        actor_role: "guest".to_string(),
        actor_email: None,
        device_id: Some(cfg.device_id.clone()),
        session_code,
        client_timestamp_ms: accepted_at,
        nonce: crate::legal::generate_nonce_hex(),
    };
    let Ok((sub, _payload_sha, key_fp)) =
        crate::legal::sign_consent_statement(&cfg.legal_signing_key, &stmt)
    else {
        return;
    };

    if save_as_primary {
        let stored = StoredLegalConsent {
            document_version: crate::legal::LEGAL_DOCUMENT_VERSION.to_string(),
            document_hash: crate::legal::LEGAL_DOCUMENT_SHA512.to_string(),
            consent_id: None,
            key_fingerprint: key_fp,
            accepted_at_ms: accepted_at,
            synced_to_server: false,
            pending_submission_json: serde_json::to_string(&sub).ok(),
        };
        let next_cfg = ctx.store.update(ConfigPatch {
            legal_consent: Some(stored),
            ..Default::default()
        });
        {
            let mut st = ctx.state.lock().expect("state lock");
            st.config = next_cfg;
            st.push_log("Legal agreement & liability release signed locally (ECDSA P-521 / SHA-512).");
        }
        ctx.notify();
    }

    let server_url = cfg.server_url.clone();
    let auth_tok = (!cfg.technician_token.trim().is_empty()).then(|| cfg.technician_token.clone());
    tokio::spawn(async move {
        match crate::legal::submit_signed_consent(&server_url, auth_tok.as_deref(), &sub).await {
            Ok(consent_id) => {
                if save_as_primary {
                    let cur = ctx.store.get();
                    if let Some(mut c) = cur.legal_consent {
                        c.consent_id = Some(consent_id.clone());
                        c.synced_to_server = true;
                        c.pending_submission_json = None;
                        let next_cfg = ctx.store.update(ConfigPatch {
                            legal_consent: Some(c),
                            ..Default::default()
                        });
                        let mut st = ctx.state.lock().expect("state lock");
                        st.config = next_cfg;
                        st.push_log(format!("Legal consent proof stored server-side ({consent_id})."));
                    }
                } else {
                    let mut st = ctx.state.lock().expect("state lock");
                    st.push_log(format!("Recorded {consent_type} cryptographic proof ({consent_id})."));
                }
                ctx.notify();
            }
            Err(err) => {
                let mut st = ctx.state.lock().expect("state lock");
                st.push_log(format!("Legal consent sync deferred: {err}"));
            }
        }
    });
}

async fn retry_pending_legal_sync(ctx: &Arc<BackendContext>) {
    let cfg = ctx.store.get();
    let Some(mut consent) = cfg.legal_consent else {
        return;
    };
    if consent.synced_to_server {
        return;
    }
    let Some(raw) = consent.pending_submission_json.clone() else {
        return;
    };
    let Ok(sub) = serde_json::from_str::<crate::legal::SignedConsentSubmission>(&raw) else {
        return;
    };
    let auth_tok = (!cfg.technician_token.trim().is_empty()).then(|| cfg.technician_token.clone());
    if let Ok(consent_id) =
        crate::legal::submit_signed_consent(&cfg.server_url, auth_tok.as_deref(), &sub).await
    {
        consent.consent_id = Some(consent_id.clone());
        consent.synced_to_server = true;
        consent.pending_submission_json = None;
        let next_cfg = ctx.store.update(ConfigPatch {
            legal_consent: Some(consent),
            ..Default::default()
        });
        {
            let mut st = ctx.state.lock().expect("state lock");
            st.config = next_cfg;
            st.push_log(format!("Synced pending legal consent proof ({consent_id})."));
        }
        ctx.notify();
    }
}

enum SessionAction {
    AcceptConsent(SessionPermissions),
    DeclineConsent,
    TogglePause,
    EndSession(String),
    SendWire(WireMessage),
    SetNetworkRelayOnly(bool),
    RenegotiateSasOnly,
    RetryWithPsk(String),
}

pub fn can_handle_remote_op(e2ee_confirmed: bool, phase: SessionPhase, perm_allowed: bool) -> bool {
    e2ee_confirmed && phase == SessionPhase::Active && perm_allowed
}

pub fn is_safe_server_override(raw: &str) -> bool {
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

pub fn should_auto_accept_session(requested: bool, has_psk: bool) -> bool {
    requested && has_psk
}

pub fn apply_pause_transition(
    phase: SessionPhase,
    paused_by_guest: bool,
    req_paused: bool,
    by_guest: bool,
) -> Option<(SessionPhase, bool)> {
    if !matches!(phase, SessionPhase::Active | SessionPhase::Paused) {
        return None;
    }
    if !req_paused && paused_by_guest && !by_guest {
        return None;
    }
    if req_paused {
        Some((SessionPhase::Paused, by_guest || paused_by_guest))
    } else {
        Some((SessionPhase::Active, false))
    }
}

pub fn check_special_action_policy(
    action: &str,
    prefs: &crate::config::InputPrefs,
) -> Result<(), &'static str> {
    match action {
        "elevate_admin" | "elevate_service" | "elevate_service_unattended"
            if !prefs.allow_remote_elevation =>
        {
            Err("Remote Administrator elevation is disabled by Guest settings.")
        }
        "sign_out" | "reboot" | "reboot_safe_mode" | "shutdown" | "sleep" | "hibernate"
            if !prefs.allow_remote_power_actions =>
        {
            Err("Remote sign-out, sleep, shutdown, and reboot actions are disabled by Guest settings.")
        }
        "ctrl_alt_del" if !prefs.allow_ctrl_alt_del => {
            Err("Remote Ctrl+Alt+Del is disabled by Guest settings.")
        }
        _ => Ok(()),
    }
}

pub fn scale_scroll_deltas(
    delta_x: f64,
    delta_y: f64,
    scroll_speed_pct: u32,
    invert_scroll: bool,
) -> (f64, f64) {
    let mult = (scroll_speed_pct.clamp(25, 300) as f64) / 100.0;
    let y_sign = if invert_scroll { -1.0 } else { 1.0 };
    (delta_x * mult, delta_y * mult * y_sign)
}

pub fn truncate_clipboard_by_max_kb(text: &str, max_kb: u32) -> String {
    let max_bytes = (max_kb.clamp(64, 4096) as usize) * 1024;
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

fn start_screen_capture_if_needed(
    ctx: &Arc<BackendContext>,
    frame_tx: &mpsc::Sender<CapturedFrame>,
    disp_id: &mut String,
) -> Vec<DisplayInfo> {
    let displays = list_displays();
    ctx.input.update_displays(displays.clone());
    let disp_prefs = ctx.store.get().preferences.display;
    let pref_disp = disp_prefs.default_display_id.trim();
    if !pref_disp.is_empty() && (disp_id.is_empty() || !displays.iter().any(|d| d.id == *disp_id)) {
        if displays.iter().any(|d| d.id == pref_disp) {
            *disp_id = pref_disp.to_string();
        }
    }
    if disp_id.is_empty() || !displays.iter().any(|d| d.id == *disp_id) {
        *disp_id = displays
            .iter()
            .find(|d| d.is_primary)
            .or_else(|| displays.first())
            .map(|d| d.id.clone())
            .unwrap_or_default();
    }
    if !ctx.capture.is_running() {
        let preset = preset_to_params(&disp_prefs.default_quality);
        let max_cap = disp_prefs.max_fps.clamp(4, 30);
        ctx.capture.start(
            CaptureConfig {
                display_id: disp_id.clone(),
                max_dim: preset.max_dim,
                fps: preset.fps.min(max_cap),
                max_fps_cap: max_cap,
                jpeg_quality: preset.jpeg_quality,
                png_max_bytes: preset.png_max_bytes,
                motion_max_dim: preset.motion_max_dim,
                viewport: ViewportRoi::default(),
                capture_backend: disp_prefs.capture_backend,
                include_cursor: disp_prefs.include_cursor,
                native_cursor_active: false,
                hdr_tone_mapping: disp_prefs.hdr_tone_mapping,
                crisp_text_png: disp_prefs.crisp_text_png,
            },
            frame_tx.clone(),
        );
    }
    displays
}

fn reset_session_state(ctx: &Arc<BackendContext>, err_opt: Option<AppError>) {
    ctx.capture.set_native_cursor_active(false);
    ctx.input.release_all_inputs();
    ctx.files.cancel_all();
    ctx.jobs.cancel_all_running();
    if let Some(ref e) = err_opt {
        let _ = write_crash_log(e);
    }
    let cfg_now = ctx.store.get();
    let default_perms = cfg_now
        .preferences
        .input
        .default_permissions
        .to_session_permissions();
    let clear_log = cfg_now.preferences.general.clear_activity_on_disconnect;
    let was_locked = {
        let mut st = ctx.state.lock().expect("state lock");
        let prev = st.input_locked;
        st.phase = SessionPhase::Idle;
        st.active_code.clear();
        st.active_psk = None;
        st.technician = None;
        st.e2ee_verified = None;
        st.e2ee_confirmed = false;
        st.e2ee_mismatch = None;
        st.permissions = default_perms;
        st.recording_by_tech = false;
        st.annotation_active = false;
        st.input_locked = false;
        st.auto_accept_current = false;
        st.paused_by_guest = false;
        st.transport_path = TransportPath::CloudflareRelay;
        if clear_log {
            st.activity_log.clear();
            st.chat_messages.clear();
        }
        if let Some(e) = err_opt {
            st.last_error = Some(e.clone());
            st.active_error = Some(e);
        }
        prev
    };
    if was_locked {
        let _ = ctx.input.set_input_locked(false);
    }
    ctx.notify();
}

enum UploadJob {
    Offer {
        transfer_id: String,
        file_name: String,
        target_dir: Option<String>,
        total_size: u64,
        total_chunks: u64,
    },
    Chunk {
        transfer_id: String,
        index: u64,
        data: String,
    },
    Complete {
        transfer_id: String,
    },
    Fail {
        transfer_id: String,
        reason: String,
    },
}

async fn send_ws_or_cancel(
    ws_tx: &mpsc::Sender<Message>,
    cancel_rx: &mut watch::Receiver<bool>,
    msg: Message,
) -> bool {
    tokio::select! {
        res = ws_tx.send(msg) => res.is_ok(),
        _ = cancel_rx.changed() => false,
    }
}

pub(crate) fn is_signaling_msg(msg: &WireMessage) -> bool {
    matches!(
        msg,
        WireMessage::E2eeHello(_)
            | WireMessage::E2eeReady { .. }
            | WireMessage::RtcOffer { .. }
            | WireMessage::RtcAnswer { .. }
            | WireMessage::RtcIce { .. }
            | WireMessage::RtcConfig { .. }
            | WireMessage::TransportMode { .. }
            | WireMessage::SessionEnd { .. }
    )
}

fn build_relay_frame(frame: CapturedFrame, seq: &mut u64) -> WireMessage {
    *seq += 1;
    let encoded_tiles = if frame.tiles.is_empty() {
        None
    } else {
        Some(
            frame
                .tiles
                .iter()
                .map(|t| RelayTile {
                    x: t.x,
                    y: t.y,
                    w: t.w,
                    h: t.h,
                    mime: t.mime.clone(),
                    data: B64.encode(&t.data),
                })
                .collect(),
        )
    };
    WireMessage::RelayFrame {
        display_id: frame.display_id,
        width: frame.width,
        height: frame.height,
        native_width: Some(frame.native_width),
        native_height: Some(frame.native_height),
        hdr: if frame.hdr { Some(true) } else { None },
        mime: frame.mime,
        data: if frame.data.is_empty() {
            String::new()
        } else {
            B64.encode(&frame.data)
        },
        tiles: encoded_tiles,
        seq: *seq,
        ts: now_ms(),
    }
}

fn stop_p2p(
    ctx: &Arc<BackendContext>,
    p2p_handle: &mut Option<P2pHandle>,
    log_msg: Option<&str>,
) {
    if let Some(handle) = p2p_handle.take() {
        handle.shutdown();
    }
    let changed = {
        let mut st = ctx.state.lock().expect("state lock");
        let was_direct = st.transport_path != TransportPath::CloudflareRelay;
        st.transport_path = TransportPath::CloudflareRelay;
        if let Some(msg) = log_msg {
            st.push_log(msg);
        }
        was_direct || log_msg.is_some()
    };
    if changed {
        ctx.notify();
    }
}

fn start_p2p_if_allowed(
    ctx: &Arc<BackendContext>,
    p2p_handle: &mut Option<P2pHandle>,
    p2p_ev_tx: &mpsc::UnboundedSender<P2pEvent>,
    ice_servers: &[IceServerConfig],
    e2ee_confirmed: bool,
    tech_forced_relay: bool,
) {
    if p2p_handle.is_some() || !e2ee_confirmed || tech_forced_relay {
        return;
    }
    if ctx.store.get().preferences.network.transport_mode == "relay" {
        return;
    }
    let is_active = ctx.state.lock().expect("state lock").phase == SessionPhase::Active;
    if !is_active {
        return;
    }
    {
        let mut st = ctx.state.lock().expect("state lock");
        st.push_log("Negotiating Direct UDP P2P transport...");
    }
    ctx.notify();
    *p2p_handle = Some(spawn_p2p_session(ice_servers.to_vec(), p2p_ev_tx.clone()));
}

#[allow(clippy::too_many_arguments)]
fn accept_consent_and_start_media(
    ctx: &Arc<BackendContext>,
    perms: SessionPermissions,
    e2ee_tx: &mpsc::UnboundedSender<WireMessage>,
    raw_tx: &mpsc::UnboundedSender<String>,
    frame_tx: &mpsc::Sender<CapturedFrame>,
    disp_id: &mut String,
    p2p_handle: &mut Option<P2pHandle>,
    p2p_ev_tx: &mpsc::UnboundedSender<P2pEvent>,
    ice_servers: &[IceServerConfig],
    e2ee_confirmed: bool,
    tech_forced_relay: bool,
    #[cfg(target_os = "windows")] cursor_watcher: &mut Option<crate::win_capture::CursorShapeWatcher>,
) {
    let view_allowed = perms.view_screen;
    let displays = start_screen_capture_if_needed(ctx, frame_tx, disp_id);
    if view_allowed {
        ctx.capture.request_keyframe();
    }
    {
        let mut st = ctx.state.lock().expect("state lock");
        st.phase = SessionPhase::Active;
        st.paused_by_guest = false;
        st.permissions = perms.clone();
        st.displays = displays.clone();
        st.active_display_id = disp_id.clone();
        st.push_log("Remote support approved — streaming encrypted screen");
    }
    #[cfg(target_os = "windows")]
    if view_allowed && cursor_watcher.is_none() {
        *cursor_watcher = Some(crate::win_capture::CursorShapeWatcher::start(e2ee_tx.clone()));
    }
    #[cfg(not(target_os = "windows"))]
    let _ = view_allowed;
    ctx.notify();

    let _ = e2ee_tx.send(WireMessage::ConsentResponse {
        accepted: true,
        permissions: perms,
        reason: None,
    });
    if let Ok(j) = serde_json::to_string(&WireMessage::LifecycleStatus {
        status: "active".into(),
    }) {
        let _ = raw_tx.send(j);
    }
    let _ = e2ee_tx.send(WireMessage::TransportMode {
        mode: "relay".into(),
    });
    let _ = e2ee_tx.send(WireMessage::DisplayList {
        displays,
        active_display_id: disp_id.clone(),
    });
    let session_code = {
        let st = ctx.state.lock().expect("state lock");
        st.active_code.clone()
    };
    if !session_code.is_empty() {
        spawn_legal_consent_upload(
            Arc::clone(ctx),
            "session_consent",
            Some(session_code),
            false,
        );
    }
    start_p2p_if_allowed(
        ctx,
        p2p_handle,
        p2p_ev_tx,
        ice_servers,
        e2ee_confirmed,
        tech_forced_relay,
    );
}

#[allow(clippy::too_many_arguments)]
async fn handle_decrypted_wire_msg(
    inner: WireMessage,
    ctx: &Arc<BackendContext>,
    code: &str,
    server_url: &str,
    effective_psk: Option<&str>,
    auto_accept: bool,
    e2ee_confirmed: &mut bool,
    was_e2ee_ever_confirmed: &mut bool,
    consecutive_failures: &mut u32,
    active_display_id: &mut String,
    e2ee_out_tx: &mpsc::UnboundedSender<WireMessage>,
    raw_out_tx: &mpsc::UnboundedSender<String>,
    frame_tx: &mpsc::Sender<CapturedFrame>,
    upload_tx: &mpsc::Sender<UploadJob>,
    file_dl_tx: &mpsc::Sender<WireMessage>,
    last_remote_activity_at: &mut tokio::time::Instant,
    p2p_handle: &mut Option<P2pHandle>,
    p2p_ev_tx: &mpsc::UnboundedSender<P2pEvent>,
    ice_servers: &mut Vec<IceServerConfig>,
    tech_forced_relay: &mut bool,
    #[cfg(target_os = "windows")] cursor_watcher: &mut Option<crate::win_capture::CursorShapeWatcher>,
) {
    match inner {
        WireMessage::E2eeReady { .. } => {
            *e2ee_confirmed = true;
            *was_e2ee_ever_confirmed = true;
            *consecutive_failures = 0;
            let (cur_phase, perms) = {
                let mut st = ctx.state.lock().expect("state lock");
                st.e2ee_confirmed = true;
                st.e2ee_mismatch = None;
                st.active_error = None;
                st.push_log("Secure encrypted connection ready");
                if st.phase == SessionPhase::Connecting
                    && !should_auto_accept_session(auto_accept, effective_psk.is_some())
                {
                    st.phase = SessionPhase::Consent;
                }
                (st.phase, st.permissions.clone())
            };
            ctx.notify();
            if cur_phase == SessionPhase::Active
                || (cur_phase == SessionPhase::Connecting
                    && should_auto_accept_session(auto_accept, effective_psk.is_some()))
            {
                accept_consent_and_start_media(
                    ctx,
                    perms,
                    e2ee_out_tx,
                    raw_out_tx,
                    frame_tx,
                    active_display_id,
                    p2p_handle,
                    p2p_ev_tx,
                    ice_servers,
                    *e2ee_confirmed,
                    *tech_forced_relay,
                    #[cfg(target_os = "windows")]
                    cursor_watcher,
                );
            } else if cur_phase == SessionPhase::Paused {
                let displays = list_displays();
                ctx.input.update_displays(displays.clone());
                {
                    let mut st = ctx.state.lock().expect("state lock");
                    st.displays = displays.clone();
                }
                if let Ok(j) = serde_json::to_string(&WireMessage::LifecycleStatus {
                    status: "paused".into(),
                }) {
                    let _ = raw_out_tx.send(j);
                }
                let _ = e2ee_out_tx.send(WireMessage::TransportMode {
                    mode: "relay".into(),
                });
                let _ = e2ee_out_tx.send(WireMessage::DisplayList {
                    displays,
                    active_display_id: active_display_id.clone(),
                });
                let _ = e2ee_out_tx.send(WireMessage::SessionPause { paused: true });
            }
        }
        WireMessage::RtcConfig { ice_servers: servers } => {
            if *ice_servers != servers && !ice_servers.is_empty() && p2p_handle.is_some() {
                stop_p2p(ctx, p2p_handle, None);
            }
            *ice_servers = servers;
            start_p2p_if_allowed(
                ctx,
                p2p_handle,
                p2p_ev_tx,
                ice_servers,
                *e2ee_confirmed,
                *tech_forced_relay,
            );
        }
        WireMessage::RtcAnswer { sdp } => {
            if let Some(p2p) = p2p_handle.as_ref() {
                p2p.set_remote_answer(sdp);
            }
        }
        WireMessage::RtcIce { candidate } => {
            if let Some(p2p) = p2p_handle.as_ref() {
                p2p.add_remote_ice(candidate.candidate);
            }
        }
        WireMessage::TransportMode { mode } => {
            if *e2ee_confirmed {
                if mode == "relay" {
                    *tech_forced_relay = true;
                    stop_p2p(
                        ctx,
                        p2p_handle,
                        Some("Switched to Cloudflare Relay (HTTPS)"),
                    );
                    ctx.capture.request_keyframe();
                } else if mode == "webrtc" {
                    *tech_forced_relay = false;
                    start_p2p_if_allowed(
                        ctx,
                        p2p_handle,
                        p2p_ev_tx,
                        ice_servers,
                        *e2ee_confirmed,
                        *tech_forced_relay,
                    );
                    ctx.capture.request_keyframe();
                }
            }
        }
        WireMessage::DisplaySelect { display_id } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                can_handle_remote_op(*e2ee_confirmed, st.phase, st.permissions.view_screen)
            };
            if ok {
                *active_display_id = display_id.clone();
                ctx.capture.update(Some(display_id.clone()), None, None, None, None, None);
                ctx.capture.request_keyframe();
                let displays = list_displays();
                ctx.input.update_displays(displays.clone());
                {
                    let mut st = ctx.state.lock().expect("state lock");
                    st.displays = displays.clone();
                    st.active_display_id = display_id.clone();
                }
                let _ = e2ee_out_tx.send(WireMessage::DisplayList {
                    displays,
                    active_display_id: display_id,
                });
                ctx.notify();
            }
        }
        WireMessage::RelayQuality { preset, max_fps, jpeg_quality, .. } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                can_handle_remote_op(*e2ee_confirmed, st.phase, st.permissions.view_screen)
            };
            if ok {
                let p = preset_to_params(&preset);
                let disp_prefs = ctx.store.get().preferences.display;
                let capped_fps = max_fps
                    .unwrap_or(p.fps)
                    .min(disp_prefs.max_fps.clamp(4, 30));
                let png_budget = if disp_prefs.crisp_text_png {
                    p.png_max_bytes
                } else {
                    0
                };
                ctx.capture.update(
                    None,
                    Some(p.max_dim),
                    Some(capped_fps),
                    Some(jpeg_quality.unwrap_or(p.jpeg_quality)),
                    Some(png_budget),
                    Some(p.motion_max_dim),
                );
                ctx.capture.request_keyframe();
            }
        }
        WireMessage::RelayViewport { x, y, w, h, zoom } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                can_handle_remote_op(*e2ee_confirmed, st.phase, st.permissions.view_screen)
            };
            if ok {
                ctx.capture.update_viewport(ViewportRoi { x, y, w, h, zoom });
            }
        }
        WireMessage::CursorMode { native } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                can_handle_remote_op(*e2ee_confirmed, st.phase, st.permissions.view_screen)
            };
            if ok {
                ctx.capture.set_native_cursor_active(native);
                #[cfg(target_os = "windows")]
                if native {
                    if let Some(w) = cursor_watcher.as_ref() {
                        w.force_resend();
                    } else {
                        *cursor_watcher =
                            Some(crate::win_capture::CursorShapeWatcher::start(e2ee_out_tx.clone()));
                    }
                }
            }
        }
        WireMessage::SessionPause { paused } => {
            let transition = if *e2ee_confirmed {
                let mut st = ctx.state.lock().expect("state lock");
                if let Some((next_phase, next_by_guest)) =
                    apply_pause_transition(st.phase, st.paused_by_guest, paused, false)
                {
                    let prev_locked = st.input_locked;
                    st.phase = next_phase;
                    st.paused_by_guest = next_by_guest;
                    if paused {
                        st.input_locked = false;
                    }
                    st.push_log(if paused {
                        "Session paused by Technician"
                    } else {
                        "Session resumed by Technician"
                    });
                    Some(prev_locked)
                } else {
                    None
                }
            } else {
                None
            };
            if let Some(was_locked) = transition {
                if paused {
                    stop_p2p(ctx, p2p_handle, None);
                    ctx.capture.stop();
                    ctx.capture.set_native_cursor_active(false);
                    #[cfg(target_os = "windows")]
                    {
                        *cursor_watcher = None;
                    }
                    ctx.input.release_all_inputs();
                    ctx.files.cancel_all();
                    ctx.jobs.cancel_all_running();
                    if was_locked {
                        let _ = ctx.input.set_input_locked(false);
                    }
                } else {
                    *last_remote_activity_at = tokio::time::Instant::now();
                    start_screen_capture_if_needed(ctx, frame_tx, active_display_id);
                    ctx.capture.request_keyframe();
                    #[cfg(target_os = "windows")]
                    if cursor_watcher.is_none() {
                        *cursor_watcher =
                            Some(crate::win_capture::CursorShapeWatcher::start(e2ee_out_tx.clone()));
                    }
                    start_p2p_if_allowed(
                        ctx,
                        p2p_handle,
                        p2p_ev_tx,
                        ice_servers,
                        *e2ee_confirmed,
                        *tech_forced_relay,
                    );
                }
                if let Ok(j) = serde_json::to_string(&WireMessage::LifecycleStatus {
                    status: if paused { "paused".into() } else { "active".into() },
                }) {
                    let _ = raw_out_tx.send(j);
                }
                ctx.notify();
            }
        }
        WireMessage::RecordingState { recording } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                can_handle_remote_op(*e2ee_confirmed, st.phase, true)
            };
            if ok {
                let mut st = ctx.state.lock().expect("state lock");
                st.recording_by_tech = recording;
                st.push_log(if recording {
                    "Technician started recording this session"
                } else {
                    "Technician stopped recording"
                });
                drop(st);
                ctx.notify();
            }
        }
        WireMessage::MouseMove { x, y, display_id } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                *e2ee_confirmed && st.phase == SessionPhase::Active && st.permissions.remote_control
            };
            if ok {
                *last_remote_activity_at = tokio::time::Instant::now();
                let target_disp = display_id
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .or(Some(active_display_id));
                let (sx, sy, scale) = ctx.input.mouse_move(x, y, target_disp);
                if let Some(proxy) = &ctx.proxy {
                    let _ = proxy.send_event(AppEvent::RemoteOverlay(
                        crate::overlay::OverlayEvent::Move {
                            x: sx,
                            y: sy,
                            scale,
                        },
                    ));
                }
            }
        }
        WireMessage::MouseDown { x, y, button, clicks, display_id } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                *e2ee_confirmed && st.phase == SessionPhase::Active && st.permissions.remote_control
            };
            if ok {
                *last_remote_activity_at = tokio::time::Instant::now();
                let target_disp = display_id
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .or(Some(active_display_id));
                let click_count = clicks.unwrap_or(1).max(1);
                let (sx, sy, scale) = ctx.input.mouse_down(x, y, &button, click_count, target_disp);
                if let Some(proxy) = &ctx.proxy {
                    let _ = proxy.send_event(AppEvent::RemoteOverlay(
                        crate::overlay::OverlayEvent::Down {
                            x: sx,
                            y: sy,
                            scale,
                            button,
                            clicks: click_count,
                        },
                    ));
                }
            }
        }
        WireMessage::MouseUp { x, y, button, display_id } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                *e2ee_confirmed && st.phase == SessionPhase::Active && st.permissions.remote_control
            };
            if ok {
                *last_remote_activity_at = tokio::time::Instant::now();
                let target_disp = display_id
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .or(Some(active_display_id));
                let (sx, sy, scale) = ctx.input.mouse_up(x, y, &button, target_disp);
                if let Some(proxy) = &ctx.proxy {
                    let _ = proxy.send_event(AppEvent::RemoteOverlay(
                        crate::overlay::OverlayEvent::Up {
                            x: sx,
                            y: sy,
                            scale,
                            button,
                        },
                    ));
                }
            }
        }
        WireMessage::MouseWheel { x, y, delta_x, delta_y, display_id } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                *e2ee_confirmed && st.phase == SessionPhase::Active && st.permissions.remote_control
            };
            if ok {
                *last_remote_activity_at = tokio::time::Instant::now();
                let in_prefs = ctx.store.get().preferences.input;
                let (sx, sy) = scale_scroll_deltas(
                    delta_x,
                    delta_y,
                    in_prefs.scroll_speed_pct,
                    in_prefs.invert_scroll,
                );
                let target_disp = display_id
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .or(Some(active_display_id));
                let (px, py, scale) = ctx.input.mouse_wheel(x, y, sx, sy, target_disp);
                if let Some(proxy) = &ctx.proxy {
                    let _ = proxy.send_event(AppEvent::RemoteOverlay(
                        crate::overlay::OverlayEvent::Move {
                            x: px,
                            y: py,
                            scale,
                        },
                    ));
                }
            }
        }
        WireMessage::KeyDown { code, key, modifiers } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                *e2ee_confirmed && st.phase == SessionPhase::Active && st.permissions.remote_control
            };
            if ok {
                *last_remote_activity_at = tokio::time::Instant::now();
                ctx.input.key_event(true, &code, &key, &modifiers);
            }
        }
        WireMessage::KeyUp { code, key, modifiers } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                *e2ee_confirmed && st.phase == SessionPhase::Active && st.permissions.remote_control
            };
            if ok {
                *last_remote_activity_at = tokio::time::Instant::now();
                ctx.input.key_event(false, &code, &key, &modifiers);
            }
        }
        WireMessage::KeyType { text } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                *e2ee_confirmed && st.phase == SessionPhase::Active && st.permissions.remote_control
            };
            if ok {
                *last_remote_activity_at = tokio::time::Instant::now();
                ctx.input.type_text(&text);
            }
        }
        WireMessage::KeyCombo { modifiers, code: key_code } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                *e2ee_confirmed && st.phase == SessionPhase::Active && st.permissions.remote_control
            };
            if ok {
                *last_remote_activity_at = tokio::time::Instant::now();
                let outcome = ctx.input.key_combo(&modifiers, &key_code);
                if !outcome.ok {
                    let _ = e2ee_out_tx.send(WireMessage::ActionNotice {
                        action: "key_combo".into(),
                        ok: false,
                        message: outcome.message.clone(),
                    });
                }
                let mut st = ctx.state.lock().expect("state lock");
                st.push_log(outcome.message);
                drop(st);
                ctx.notify();
            }
        }
        WireMessage::InputLock { locked } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                *e2ee_confirmed && st.phase == SessionPhase::Active && st.permissions.remote_control
            };
            if ok {
                *last_remote_activity_at = tokio::time::Instant::now();
                if locked && !ctx.store.get().preferences.input.allow_remote_input_lock {
                    let msg = "Remote Input Lock is disabled by Guest settings.".to_string();
                    let _ = e2ee_out_tx.send(WireMessage::ActionNotice {
                        action: "input_lock".into(),
                        ok: false,
                        message: msg.clone(),
                    });
                    let mut st = ctx.state.lock().expect("state lock");
                    st.push_log(msg);
                    drop(st);
                    ctx.notify();
                } else {
                    let outcome = ctx.input.set_input_locked(locked);
                    {
                        let mut st = ctx.state.lock().expect("state lock");
                        st.input_locked = if outcome.ok { locked } else { false };
                        st.push_log(outcome.message.clone());
                    }
                    let _ = e2ee_out_tx.send(WireMessage::ActionNotice {
                        action: "input_lock".into(),
                        ok: outcome.ok,
                        message: outcome.message,
                    });
                    ctx.notify();
                }
            }
        }
        WireMessage::SpecialAction { action } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                *e2ee_confirmed && st.phase == SessionPhase::Active && (st.permissions.remote_control || action == "refresh_screen")
            };
            if ok {
                *last_remote_activity_at = tokio::time::Instant::now();
                let in_prefs = ctx.store.get().preferences.input;
                if action == "refresh_screen" {
                    ctx.capture.request_keyframe();
                    let outcome = crate::input::ActionOutcome::ok("Forced keyframe screen refresh");
                    let _ = e2ee_out_tx.send(WireMessage::ActionNotice {
                        action: action.clone(),
                        ok: outcome.ok,
                        message: outcome.message.clone(),
                    });
                    let mut st = ctx.state.lock().expect("state lock");
                    st.push_log(outcome.message);
                    drop(st);
                    ctx.notify();
                } else if let Err(blocked_msg) = check_special_action_policy(&action, &in_prefs) {
                    let msg = blocked_msg.to_string();
                    let _ = e2ee_out_tx.send(WireMessage::ActionNotice {
                        action: action.clone(),
                        ok: false,
                        message: msg.clone(),
                    });
                    let mut st = ctx.state.lock().expect("state lock");
                    st.push_log(msg);
                    drop(st);
                    ctx.notify();
                } else if matches!(
                    action.as_str(),
                    "elevate_admin" | "elevate_service" | "elevate_service_unattended"
                ) {
                    match crate::input::prepare_remote_elevation(
                        &action,
                        code,
                        Some(server_url),
                        effective_psk,
                    ) {
                        crate::input::PreparedRemoteElevation::Immediate(outcome) => {
                            let _ = e2ee_out_tx.send(WireMessage::ActionNotice {
                                action: action.clone(),
                                ok: outcome.ok,
                                message: outcome.message.clone(),
                            });
                            let mut st = ctx.state.lock().expect("state lock");
                            st.push_log(outcome.message);
                            drop(st);
                            ctx.notify();
                        }
                        crate::input::PreparedRemoteElevation::RunElevated {
                            exe,
                            args,
                            wait_for_exit,
                            use_runas_uac,
                            can_elevate,
                            initial_message,
                        } => {
                            let _ = e2ee_out_tx.send(WireMessage::ActionNotice {
                                action: action.clone(),
                                ok: true,
                                message: initial_message.clone(),
                            });
                            {
                                let mut st = ctx.state.lock().expect("state lock");
                                st.push_log(initial_message);
                            }
                            ctx.notify();

                            let out_tx = e2ee_out_tx.clone();
                            let ctx_elev = Arc::clone(ctx);
                            let act_clone = action.clone();
                            tokio::spawn(async move {
                                let res = tokio::task::spawn_blocking(move || {
                                    crate::input::execute_prepared_elevation(
                                        &exe,
                                        &args,
                                        wait_for_exit,
                                        use_runas_uac,
                                    )
                                })
                                .await
                                .unwrap_or_else(|e| {
                                    crate::input::ElevationLaunchResult::Failed(e.to_string())
                                });

                                let follow_up = match res {
                                    crate::input::ElevationLaunchResult::Launched => None,
                                    crate::input::ElevationLaunchResult::Canceled => {
                                        if !can_elevate {
                                            Some("Administrator approval was not completed (Guest is a Standard Windows user without Admin credentials). Continuing in Standard User mode — Guest will handle Windows UAC prompts locally.".to_string())
                                        } else {
                                            Some("Windows UAC prompt was canceled by Guest. Continuing in current mode — Guest will handle Windows UAC prompts locally.".to_string())
                                        }
                                    }
                                    crate::input::ElevationLaunchResult::Failed(detail) => {
                                        Some(format!("Windows elevation did not complete ({detail}). Continuing in current mode — Guest will handle Windows UAC prompts locally."))
                                    }
                                };

                                if let Some(msg) = follow_up {
                                    let _ = out_tx.send(WireMessage::ActionNotice {
                                        action: act_clone,
                                        ok: false,
                                        message: msg.clone(),
                                    });
                                    let mut st = ctx_elev.state.lock().expect("state lock");
                                    st.push_log(msg);
                                    drop(st);
                                    ctx_elev.notify();
                                }
                            });
                        }
                    }
                } else {
                    let outcome = ctx.input.special_action(
                        &action,
                        code,
                        Some(server_url),
                        effective_psk,
                    );
                    let _ = e2ee_out_tx.send(WireMessage::ActionNotice {
                        action: action.clone(),
                        ok: outcome.ok,
                        message: outcome.message.clone(),
                    });
                    let mut st = ctx.state.lock().expect("state lock");
                    st.push_log(outcome.message);
                    drop(st);
                    ctx.notify();
                }
            }
        }
        WireMessage::ChatMessage { message } if *e2ee_confirmed => {
            *last_remote_activity_at = tokio::time::Instant::now();
            let mut st = ctx.state.lock().expect("state lock");
            st.chat_messages.push(message);
            drop(st);
            ctx.notify();
        }
        WireMessage::ClipboardSync { text } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                *e2ee_confirmed && st.phase == SessionPhase::Active && st.permissions.clipboard
            };
            if ok {
                *last_remote_activity_at = tokio::time::Instant::now();
                let max_kb = ctx.store.get().preferences.input.clipboard_max_kb;
                let safe_text = truncate_clipboard_by_max_kb(&text, max_kb);
                let tx = e2ee_out_tx.clone();
                let ctx_cb = Arc::clone(ctx);
                tokio::task::spawn_blocking(move || {
                    let mut last_err = None;
                    for attempt in 0..5 {
                        match arboard::Clipboard::new().and_then(|mut cb| cb.set_text(&safe_text)) {
                            Ok(()) => {
                                last_err = None;
                                break;
                            }
                            Err(e) => {
                                last_err = Some(e.to_string());
                                if attempt < 4 {
                                    std::thread::sleep(Duration::from_millis(25));
                                }
                            }
                        }
                    }
                    if let Some(err) = last_err {
                        let msg = format!("Failed to update Guest clipboard: {err}");
                        let _ = tx.send(WireMessage::ActionNotice {
                            action: "clipboard_sync".into(),
                            ok: false,
                            message: msg.clone(),
                        });
                        let mut st = ctx_cb.state.lock().expect("state lock");
                        st.push_log(msg);
                    } else {
                        let mut st = ctx_cb.state.lock().expect("state lock");
                        st.push_log("Clipboard updated from Technician");
                    }
                    ctx_cb.notify();
                });
            }
        }
        WireMessage::ClipboardRequest {} => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                *e2ee_confirmed && st.phase == SessionPhase::Active && st.permissions.clipboard
            };
            if ok {
                *last_remote_activity_at = tokio::time::Instant::now();
                let max_kb = ctx.store.get().preferences.input.clipboard_max_kb;
                let tx = e2ee_out_tx.clone();
                tokio::task::spawn_blocking(move || {
                    let mut text = None;
                    for attempt in 0..5 {
                        if let Ok(mut cb) = arboard::Clipboard::new() {
                            if let Ok(val) = cb.get_text() {
                                text = Some(truncate_clipboard_by_max_kb(&val, max_kb));
                                break;
                            }
                        }
                        if attempt < 4 {
                            std::thread::sleep(Duration::from_millis(25));
                        }
                    }
                    let _ = tx.send(WireMessage::ClipboardSync {
                        text: text.unwrap_or_default(),
                    });
                });
            }
        }
        WireMessage::FsListReq { request_id, path } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                *e2ee_confirmed && st.phase == SessionPhase::Active && st.permissions.file_transfer
            };
            if ok {
                *last_remote_activity_at = tokio::time::Instant::now();
                let file_policy = ctx.store.get().preferences.file_sharing;
                let tx = e2ee_out_tx.clone();
                tokio::task::spawn_blocking(move || {
                    let result = crate::files::list_directory_with_policy(path, &file_policy);
                    let _ = tx.send(WireMessage::FsListRes { request_id, result });
                });
            }
        }
        WireMessage::FsMkdirReq { request_id, path } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                *e2ee_confirmed && st.phase == SessionPhase::Active && st.permissions.file_transfer
            };
            if ok {
                *last_remote_activity_at = tokio::time::Instant::now();
                let file_policy = ctx.store.get().preferences.file_sharing;
                let tx = e2ee_out_tx.clone();
                tokio::task::spawn_blocking(move || {
                    let result = crate::files::make_directory_with_policy(&path, &file_policy);
                    let _ = tx.send(WireMessage::FsMkdirRes { request_id, result });
                });
            }
        }
        WireMessage::FileOffer {
            transfer_id,
            direction,
            file_name,
            total_size,
            target_dir,
            total_chunks,
            ..
        } if direction == "to_guest" => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                can_handle_remote_op(*e2ee_confirmed, st.phase, st.permissions.file_transfer)
            };
            if ok {
                *last_remote_activity_at = tokio::time::Instant::now();
                let _ = upload_tx
                    .send(UploadJob::Offer {
                        transfer_id,
                        file_name,
                        target_dir,
                        total_size,
                        total_chunks,
                    })
                    .await;
            } else {
                let _ = upload_tx
                    .send(UploadJob::Fail {
                        transfer_id,
                        reason: "File transfer disabled or session paused".into(),
                    })
                    .await;
            }
        }
        WireMessage::FileChunk { transfer_id, index, data } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                can_handle_remote_op(*e2ee_confirmed, st.phase, st.permissions.file_transfer)
            };
            if ok {
                let _ = upload_tx
                    .send(UploadJob::Chunk {
                        transfer_id,
                        index,
                        data,
                    })
                    .await;
            } else {
                let _ = upload_tx
                    .send(UploadJob::Fail {
                        transfer_id,
                        reason: "File transfer interrupted by pause or permission change".into(),
                    })
                    .await;
            }
        }
        WireMessage::FileComplete { transfer_id, .. } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                can_handle_remote_op(*e2ee_confirmed, st.phase, st.permissions.file_transfer)
            };
            if ok {
                let _ = upload_tx.send(UploadJob::Complete { transfer_id }).await;
            } else {
                let _ = upload_tx
                    .send(UploadJob::Fail {
                        transfer_id,
                        reason: "File transfer interrupted by pause or permission change".into(),
                    })
                    .await;
            }
        }
        WireMessage::FileCancel { transfer_id, .. } if *e2ee_confirmed => {
            ctx.files.cancel_upload(&transfer_id);
            ctx.files.cancel_download(&transfer_id);
        }
        WireMessage::FileDownloadReq {
            transfer_id,
            remote_path,
            offset,
            max_bytes,
        } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                can_handle_remote_op(*e2ee_confirmed, st.phase, st.permissions.file_transfer)
            };
            if ok {
                *last_remote_activity_at = tokio::time::Instant::now();
                let file_policy = ctx.store.get().preferences.file_sharing;
                let mut st = ctx.state.lock().expect("state lock");
                st.push_log(format!("Sending file: {remote_path}"));
                drop(st);
                ctx.notify();
                ctx.files.read_file_range_with_policy(
                    file_dl_tx.clone(),
                    transfer_id,
                    remote_path,
                    file_policy,
                    offset,
                    max_bytes,
                );
            }
        }
        WireMessage::AnnotateStroke { .. } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                can_handle_remote_op(*e2ee_confirmed, st.phase, st.permissions.annotations)
            };
            if ok {
                let mut st = ctx.state.lock().expect("state lock");
                if !st.annotation_active {
                    st.annotation_active = true;
                    st.push_log("Technician is pointing/annotating on screen");
                    drop(st);
                    ctx.notify();
                }
            }
        }
        WireMessage::AnnotateLaser { x, y, active, display_id } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                can_handle_remote_op(*e2ee_confirmed, st.phase, st.permissions.annotations)
            };
            if ok {
                let _ = (x, y, display_id);
                let mut st = ctx.state.lock().expect("state lock");
                if active && !st.annotation_active {
                    st.annotation_active = true;
                    st.push_log("Technician is pointing/annotating on screen");
                    drop(st);
                    ctx.notify();
                }
            }
        }
        WireMessage::AnnotateClear {} => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                can_handle_remote_op(*e2ee_confirmed, st.phase, st.permissions.annotations)
            };
            if ok {
                let mut st = ctx.state.lock().expect("state lock");
                st.annotation_active = false;
                drop(st);
                ctx.notify();
            }
        }
        WireMessage::SysinfoReq { request_id } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                *e2ee_confirmed && st.phase == SessionPhase::Active
            };
            if ok {
                let tx = e2ee_out_tx.clone();
                tokio::task::spawn_blocking(move || {
                    let telemetry = collect_system_telemetry();
                    let _ = tx.send(WireMessage::SysinfoRes { request_id, telemetry });
                });
            }
        }
        WireMessage::ProcessKillReq { request_id, pid } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                *e2ee_confirmed && st.phase == SessionPhase::Active && st.permissions.remote_control
            };
            if ok {
                let res = kill_process_by_id(pid);
                let _ = e2ee_out_tx.send(WireMessage::ProcessKillRes {
                    request_id,
                    pid,
                    ok: res.ok,
                    error: res.error,
                });
            }
        }
        WireMessage::TermExec { request_id, command, cwd, shell, timeout_sec, run_as } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                *e2ee_confirmed && st.phase == SessionPhase::Active && st.permissions.remote_terminal
            };
            if ok {
                *last_remote_activity_at = tokio::time::Instant::now();
                {
                    let mut st = ctx.state.lock().expect("state lock");
                    st.push_log(format!("Remote command: {command}"));
                }
                ctx.notify();
                let tx = e2ee_out_tx.clone();
                tokio::spawn(async move {
                    let output =
                        run_remote_command_with_context(command, cwd, shell, timeout_sec, run_as)
                            .await;
                    let _ = tx.send(WireMessage::TermOutput { request_id, output });
                });
            }
        }
        WireMessage::TermJobStart {
            request_id,
            command,
            cwd,
            shell,
            timeout_sec,
            run_as,
        } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                *e2ee_confirmed && st.phase == SessionPhase::Active && st.permissions.remote_terminal
            };
            if ok {
                *last_remote_activity_at = tokio::time::Instant::now();
                {
                    let mut st = ctx.state.lock().expect("state lock");
                    st.push_log(format!("Background job: {command}"));
                }
                ctx.notify();
                let job = ctx
                    .jobs
                    .start_job(command, cwd, shell, timeout_sec, run_as.as_deref());
                let _ = e2ee_out_tx.send(WireMessage::TermJobStatus { request_id, job });
            }
        }
        WireMessage::UacStatusReq {
            request_id,
            include_screenshot,
        } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                *e2ee_confirmed && st.phase == SessionPhase::Active && st.permissions.view_screen
            };
            if ok {
                let active_disp_id = active_display_id.clone();
                let want_shot = include_screenshot.unwrap_or(false);
                let tx = e2ee_out_tx.clone();
                tokio::task::spawn_blocking(move || {
                    let displays = list_displays();
                    let active = displays
                        .iter()
                        .find(|d| d.id == active_disp_id)
                        .or_else(|| displays.iter().find(|d| d.is_primary))
                        .or_else(|| displays.first());
                    let status = crate::win_uac::inspect_uac_state(active, want_shot);
                    let _ = tx.send(WireMessage::UacStatusRes { request_id, status });
                });
            }
        }
        WireMessage::UacRespondReq {
            request_id,
            action,
            username,
            password,
            allow_keyboard_fallback,
        } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                *e2ee_confirmed && st.phase == SessionPhase::Active && st.permissions.remote_control
            };
            if ok {
                *last_remote_activity_at = tokio::time::Instant::now();
                let in_prefs = ctx.store.get().preferences.input;
                if !in_prefs.allow_remote_elevation {
                    let _ = e2ee_out_tx.send(WireMessage::UacRespondRes {
                        request_id,
                        result: crate::win_uac::UacRespondResult {
                            ok: false,
                            action,
                            dismissed: false,
                            method: "blocked_by_policy".into(),
                            active_desktop: "Unknown".into(),
                            uac_prompt_active: false,
                            requires_credentials: None,
                            error: Some("Remote Administrator elevation/UAC response is disabled by Guest settings.".into()),
                            screenshot: None,
                        },
                    });
                } else {
                    {
                        let mut st = ctx.state.lock().expect("state lock");
                        st.push_log(format!("UAC prompt response: {action}"));
                    }
                    ctx.notify();
                    let active_disp_id = active_display_id.clone();
                    let kb_fb = allow_keyboard_fallback.unwrap_or(true);
                    let tx = e2ee_out_tx.clone();
                    tokio::task::spawn_blocking(move || {
                        let displays = list_displays();
                        let active = displays
                            .iter()
                            .find(|d| d.id == active_disp_id)
                            .or_else(|| displays.iter().find(|d| d.is_primary))
                            .or_else(|| displays.first());
                        let result = crate::win_uac::respond_uac_prompt(
                            &action,
                            username.as_deref(),
                            password.as_deref(),
                            kb_fb,
                            active,
                        );
                        let _ = tx.send(WireMessage::UacRespondRes { request_id, result });
                    });
                }
            }
        }
        WireMessage::RegReadReq { request_id, req } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                *e2ee_confirmed && st.phase == SessionPhase::Active && st.permissions.remote_terminal
            };
            if ok {
                *last_remote_activity_at = tokio::time::Instant::now();
                let tx = e2ee_out_tx.clone();
                tokio::task::spawn_blocking(move || {
                    let result = crate::win_registry::read_registry(&req);
                    let _ = tx.send(WireMessage::RegReadRes { request_id, result });
                });
            }
        }
        WireMessage::RegSearchReq { request_id, req } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                *e2ee_confirmed && st.phase == SessionPhase::Active && st.permissions.remote_terminal
            };
            if ok {
                *last_remote_activity_at = tokio::time::Instant::now();
                let tx = e2ee_out_tx.clone();
                tokio::task::spawn_blocking(move || {
                    let result = crate::win_registry::search_registry(&req);
                    let _ = tx.send(WireMessage::RegSearchRes { request_id, result });
                });
            }
        }
        WireMessage::RegWriteReq { request_id, req } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                *e2ee_confirmed && st.phase == SessionPhase::Active && st.permissions.remote_terminal
            };
            if ok {
                *last_remote_activity_at = tokio::time::Instant::now();
                {
                    let mut st = ctx.state.lock().expect("state lock");
                    st.push_log(format!("Registry write: {}\\{} ({})", req.hive, req.path, req.value_name));
                }
                ctx.notify();
                let tx = e2ee_out_tx.clone();
                tokio::task::spawn_blocking(move || {
                    let result = crate::win_registry::write_registry(&req);
                    let _ = tx.send(WireMessage::RegWriteRes { request_id, result });
                });
            }
        }
        WireMessage::RegDeleteReq { request_id, req } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                *e2ee_confirmed && st.phase == SessionPhase::Active && st.permissions.remote_terminal
            };
            if ok {
                *last_remote_activity_at = tokio::time::Instant::now();
                {
                    let mut st = ctx.state.lock().expect("state lock");
                    st.push_log(format!("Registry delete: {}\\{}", req.hive, req.path));
                }
                ctx.notify();
                let tx = e2ee_out_tx.clone();
                tokio::task::spawn_blocking(move || {
                    let result = crate::win_registry::delete_registry(&req);
                    let _ = tx.send(WireMessage::RegDeleteRes { request_id, result });
                });
            }
        }
        WireMessage::WindowManageReq {
            request_id,
            action,
            window_id,
            title,
            x,
            y,
            width,
            height,
        } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                *e2ee_confirmed && st.phase == SessionPhase::Active && st.permissions.remote_control
            };
            if ok {
                *last_remote_activity_at = tokio::time::Instant::now();
                let tx = e2ee_out_tx.clone();
                tokio::task::spawn_blocking(move || {
                    let result = crate::win_uac::manage_window_native(
                        &action,
                        window_id,
                        title.as_deref(),
                        x,
                        y,
                        width,
                        height,
                    );
                    let _ = tx.send(WireMessage::WindowManageRes { request_id, result });
                });
            }
        }
        WireMessage::FileManageReq {
            request_id,
            action,
            path,
            destination_path,
            recursive,
            overwrite,
        } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                *e2ee_confirmed && st.phase == SessionPhase::Active && st.permissions.file_transfer
            };
            if ok {
                *last_remote_activity_at = tokio::time::Instant::now();
                let file_policy = ctx.store.get().preferences.file_sharing;
                let tx = e2ee_out_tx.clone();
                tokio::task::spawn_blocking(move || {
                    let result = crate::files::manage_file_with_policy(
                        &action,
                        &path,
                        destination_path.as_deref(),
                        recursive.unwrap_or(false),
                        overwrite.unwrap_or(false),
                        &file_policy,
                    );
                    let _ = tx.send(WireMessage::FileManageRes { request_id, result });
                });
            }
        }
        WireMessage::MouseDrag {
            from_x,
            from_y,
            to_x,
            to_y,
            button,
            steps,
            display_id,
        } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                *e2ee_confirmed && st.phase == SessionPhase::Active && st.permissions.remote_control
            };
            if ok {
                *last_remote_activity_at = tokio::time::Instant::now();
                let input = Arc::clone(&ctx.input);
                let btn = button.unwrap_or_else(|| "left".into());
                let stp = steps.unwrap_or(10);
                let disp = display_id.filter(|s| !s.is_empty()).or_else(|| Some(active_display_id.clone()));
                tokio::task::spawn_blocking(move || {
                    input.mouse_drag(from_x, from_y, to_x, to_y, &btn, stp, disp.as_deref());
                });
            }
        }
        WireMessage::TermJobPoll {
            request_id,
            job_id,
            stdout_offset,
            stderr_offset,
            max_bytes,
        } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                *e2ee_confirmed && st.phase == SessionPhase::Active && st.permissions.remote_terminal
            };
            if ok {
                let job = ctx.jobs.poll_job(
                    &job_id,
                    stdout_offset.unwrap_or(0),
                    stderr_offset.unwrap_or(0),
                    max_bytes.unwrap_or(64 * 1024),
                );
                let _ = e2ee_out_tx.send(WireMessage::TermJobStatus { request_id, job });
            }
        }
        WireMessage::TermJobCancel { request_id, job_id } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                *e2ee_confirmed && st.phase == SessionPhase::Active && st.permissions.remote_terminal
            };
            if ok {
                let job = ctx.jobs.cancel_job(&job_id);
                let _ = e2ee_out_tx.send(WireMessage::TermJobStatus { request_id, job });
            }
        }
        WireMessage::WindowsListReq { request_id } => {
            let ok = {
                let st = ctx.state.lock().expect("state lock");
                *e2ee_confirmed && st.phase == SessionPhase::Active
            };
            if ok {
                let active_disp_id = active_display_id.clone();
                let tx = e2ee_out_tx.clone();
                tokio::task::spawn_blocking(move || {
                    let displays = list_displays();
                    let active = displays
                        .iter()
                        .find(|d| d.id == active_disp_id)
                        .or_else(|| displays.iter().find(|d| d.is_primary))
                        .or_else(|| displays.first());
                    let display_id = active.map(|d| d.id.clone());
                    let windows = collect_visible_windows(active);
                    let _ = tx.send(WireMessage::WindowsListRes {
                        request_id,
                        display_id,
                        windows,
                    });
                });
            }
        }
        _ => {}
    }
}

async fn run_guest_session(
    ctx: Arc<BackendContext>,
    session_id: u64,
    code: String,
    server_url: String,
    initial_psk: Option<String>,
    auto_accept: bool,
    mut cancel_rx: watch::Receiver<bool>,
    mut act_rx: mpsc::UnboundedReceiver<SessionAction>,
) {
    let ws_url = format!(
        "{}/ws/session/{code}?role=guest&platform={}&appVersion={}",
        to_ws_origin(&server_url),
        crate::legal::current_platform_str(),
        env!("CARGO_PKG_VERSION")
    );
    let mut epoch: u64 = crate::e2ee::initial_epoch_seed();
    let mut effective_psk = initial_psk;
    let mut was_connected = false;
    let mut was_e2ee_ever_confirmed = false;
    let mut consecutive_failures: u32 = 0;

    loop {
        if *cancel_rx.borrow() || ctx.active_session_id.load(Ordering::SeqCst) != session_id {
            break;
        }
        if consecutive_failures > 0 {
            let delay_secs = (1u64 << (consecutive_failures - 1).min(3)).min(8);
            {
                let mut st = ctx.state.lock().expect("state lock");
                st.push_log(format!("Connection interrupted — reconnecting in {delay_secs}s..."));
            }
            ctx.notify();
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(delay_secs)) => {}
                _ = cancel_rx.changed() => {
                    if *cancel_rx.borrow() {
                        break;
                    }
                }
            }
            if *cancel_rx.borrow() || ctx.active_session_id.load(Ordering::SeqCst) != session_id {
                break;
            }
        }

        let ws_stream = match connect_async_tls_with_config(
            &ws_url,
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
                if !was_connected {
                    if ctx.active_session_id.load(Ordering::SeqCst) == session_id {
                        let app_err = classify_ws_connect_error(&err_str, false);
                        reset_session_state(&ctx, Some(app_err));
                    }
                    return;
                }
                if consecutive_failures > 5 {
                    if ctx.active_session_id.load(Ordering::SeqCst) == session_id {
                        let app_err = classify_ws_connect_error(&err_str, true);
                        reset_session_state(&ctx, Some(app_err));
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
        let (file_dl_tx, mut file_dl_rx) = mpsc::channel::<WireMessage>(16);
        let (frame_tx, mut frame_rx) = mpsc::channel::<CapturedFrame>(4);

        let (upload_tx, mut upload_rx) = mpsc::channel::<UploadJob>(64);
        {
            let u_ctx = Arc::clone(&ctx);
            let u_e2ee_tx = e2ee_out_tx.clone();
            tokio::spawn(async move {
                while let Some(job) = upload_rx.recv().await {
                    let files = Arc::clone(&u_ctx.files);
                    match job {
                        UploadJob::Offer {
                            transfer_id,
                            file_name,
                            target_dir,
                            total_size,
                            total_chunks,
                        } => {
                            let fname_log = file_name.clone();
                            let tid = transfer_id.clone();
                            let file_policy = u_ctx.store.get().preferences.file_sharing;
                            if let Ok(started) = tokio::task::spawn_blocking(move || {
                                files.start_upload_with_policy(
                                    tid,
                                    file_name,
                                    target_dir,
                                    total_size,
                                    total_chunks,
                                    &file_policy,
                                )
                            })
                            .await
                            {
                                if !started.ok {
                                    let _ = u_e2ee_tx.send(WireMessage::FileComplete {
                                        transfer_id,
                                        saved_path: None,
                                        error: started.error,
                                    });
                                } else {
                                    let mut st = u_ctx.state.lock().expect("state lock");
                                    st.push_log(format!("Receiving file: {fname_log}"));
                                    drop(st);
                                    u_ctx.notify();
                                }
                            }
                        }
                        UploadJob::Chunk {
                            transfer_id,
                            index,
                            data,
                        } => {
                            let tid = transfer_id.clone();
                            if let Ok(Err(err)) = tokio::task::spawn_blocking(move || {
                                files.write_chunk(&tid, index, &data)
                            })
                            .await
                            {
                                let _ = u_e2ee_tx.send(WireMessage::FileComplete {
                                    transfer_id,
                                    saved_path: None,
                                    error: Some(err.clone()),
                                });
                                let mut st = u_ctx.state.lock().expect("state lock");
                                st.push_log(format!("File upload failed: {err}"));
                                drop(st);
                                u_ctx.notify();
                            }
                        }
                        UploadJob::Complete { transfer_id } => {
                            let tid = transfer_id.clone();
                            if let Ok(done) = tokio::task::spawn_blocking(move || files.finish_upload(&tid)).await {
                                if let Some(p) = &done.saved_path {
                                    let mut st = u_ctx.state.lock().expect("state lock");
                                    st.push_log(format!("Saved file: {p}"));
                                    drop(st);
                                    u_ctx.notify();
                                }
                                let _ = u_e2ee_tx.send(WireMessage::FileComplete {
                                    transfer_id,
                                    saved_path: done.saved_path,
                                    error: done.error,
                                });
                            }
                        }
                        UploadJob::Fail { transfer_id, reason } => {
                            let tid = transfer_id.clone();
                            let r = reason.clone();
                            let _ = tokio::task::spawn_blocking(move || files.fail_upload(&tid, &r)).await;
                            let _ = u_e2ee_tx.send(WireMessage::FileComplete {
                                transfer_id,
                                saved_path: None,
                                error: Some(reason),
                            });
                        }
                    }
                }
            });
        }

        let mut e2ee = E2eePeerSession::new(&code, "guest", effective_psk.as_deref(), epoch);
        let hello = e2ee.create_hello();
        if let Ok(json) = serde_json::to_string(&WireMessage::E2eeHello(hello)) {
            let _ = raw_out_tx.send(json);
        }

        {
            let mut st = ctx.state.lock().expect("state lock");
            st.e2ee_confirmed = false;
            st.e2ee_verified = None;
            st.push_log(if epoch == 1 {
                "Connected — securing session..."
            } else {
                "Reconnected — re-securing session..."
            });
        }
        ctx.notify();

        let mut e2ee_confirmed = false;
        let mut consecutive_decrypt_failures: u32 = 0;
        let mut auto_resync_attempted = false;
        let mut seen_peer_hellos: HashSet<String> = HashSet::new();
        let mut ping_interval = tokio::time::interval(Duration::from_secs(15));
        let mut desktop_probe_interval = tokio::time::interval(Duration::from_millis(750));
        #[cfg(target_os = "windows")]
        let mut last_desktop_snapshot: Option<crate::win_uac::DesktopStateSnapshot> = None;
        let mut last_rx_at = tokio::time::Instant::now();
        let mut last_remote_activity_at = tokio::time::Instant::now();
        let mut terminal_exit = false;
        let mut active_display_id = {
            ctx.state.lock().expect("state lock").active_display_id.clone()
        };
        let mut relay_seq: u64 = 0;
        let (p2p_ev_tx, mut p2p_ev_rx) = mpsc::unbounded_channel::<P2pEvent>();
        let mut p2p_handle: Option<P2pHandle> = None;
        let mut ice_servers: Vec<IceServerConfig> = Vec::new();
        let mut tech_forced_relay = false;
        #[cfg(target_os = "windows")]
        let mut cursor_watcher: Option<crate::win_capture::CursorShapeWatcher> = None;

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

                Some(p2p_ev) = p2p_ev_rx.recv() => {
                    match p2p_ev {
                        P2pEvent::LocalOffer(sdp) => {
                            let _ = e2ee_out_tx.send(WireMessage::RtcOffer { sdp });
                        }
                        P2pEvent::Connected { path } => {
                            {
                                let mut st = ctx.state.lock().expect("state lock");
                                st.transport_path = path;
                                st.push_log(format!("Upgraded to {} — zero relay load", path.label()));
                            }
                            ctx.notify();
                            let _ = e2ee_out_tx.send(WireMessage::TransportMode {
                                mode: "webrtc".into(),
                            });
                            ctx.capture.request_keyframe();
                        }
                        P2pEvent::MediaReady => {
                            ctx.capture.request_keyframe();
                        }
                        P2pEvent::PathChanged(path) => {
                            {
                                let mut st = ctx.state.lock().expect("state lock");
                                st.transport_path = path;
                            }
                            ctx.notify();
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
                                            handle_decrypted_wire_msg(
                                                inner,
                                                &ctx,
                                                &code,
                                                &server_url,
                                                effective_psk.as_deref(),
                                                auto_accept,
                                                &mut e2ee_confirmed,
                                                &mut was_e2ee_ever_confirmed,
                                                &mut consecutive_failures,
                                                &mut active_display_id,
                                                &e2ee_out_tx,
                                                &raw_out_tx,
                                                &frame_tx,
                                                &upload_tx,
                                                &file_dl_tx,
                                                &mut last_remote_activity_at,
                                                &mut p2p_handle,
                                                &p2p_ev_tx,
                                                &mut ice_servers,
                                                &mut tech_forced_relay,
                                                #[cfg(target_os = "windows")]
                                                &mut cursor_watcher,
                                            )
                                            .await;
                                        }
                                        Err(err) => {
                                            if err.code == E2eeErrorCode::ReplayDetected {
                                                continue;
                                            }
                                            consecutive_decrypt_failures += 1;
                                            if !e2ee_confirmed && !auto_resync_attempted {
                                                auto_resync_attempted = true;
                                                stop_p2p(&ctx, &mut p2p_handle, None);
                                                epoch += 1;
                                                e2ee = E2eePeerSession::new(
                                                    &code,
                                                    "guest",
                                                    effective_psk.as_deref(),
                                                    epoch,
                                                );
                                                seen_peer_hellos.clear();
                                                let h = e2ee.create_hello();
                                                if let Ok(j) = serde_json::to_string(&WireMessage::E2eeHello(h)) {
                                                    let _ = raw_out_tx.send(j);
                                                }
                                                let mut st = ctx.state.lock().expect("state lock");
                                                st.e2ee_verified = None;
                                                st.push_log("Refreshing E2EE key sync...");
                                                drop(st);
                                                ctx.notify();
                                            } else if consecutive_decrypt_failures >= 3 || auto_resync_attempted {
                                                let app_err = AppError::by_code("DB-3003").with_technical(err.message.clone());
                                                let mut st = ctx.state.lock().expect("state lock");
                                                st.push_log(format!("Rejected unauthenticated P2P frame [DB-3003]: {}", err.message));
                                                st.last_error = Some(app_err.clone());
                                                st.active_error = Some(app_err);
                                                drop(st);
                                                ctx.notify();
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        P2pEvent::LocalAnswer(_) => {}
                        P2pEvent::Disconnected { reason } => {
                            p2p_handle = None;
                            {
                                let mut st = ctx.state.lock().expect("state lock");
                                st.transport_path = TransportPath::CloudflareRelay;
                                st.push_log(format!("P2P closed ({reason}) — active on Cloudflare Relay"));
                            }
                            ctx.notify();
                            let _ = e2ee_out_tx.send(WireMessage::TransportMode {
                                mode: "relay".into(),
                            });
                            ctx.capture.request_keyframe();
                        }
                    }
                }

                _ = desktop_probe_interval.tick(), if cfg!(target_os = "windows") && e2ee_confirmed => {
                    #[cfg(target_os = "windows")]
                    {
                        let is_active = ctx.state.lock().expect("state lock").phase == SessionPhase::Active;
                        if is_active {
                            let snap = crate::win_uac::quick_desktop_uac_probe();
                            let changed = last_desktop_snapshot
                                .as_ref()
                                .map(|prev| {
                                    prev.active_desktop != snap.active_desktop
                                        || prev.uac_prompt_active != snap.uac_prompt_active
                                        || prev.can_interact_with_uac != snap.can_interact_with_uac
                                })
                                .unwrap_or(true);
                            if changed {
                                last_desktop_snapshot = Some(snap.clone());
                                let _ = e2ee_out_tx.send(WireMessage::DesktopState { snapshot: snap });
                            }
                        }
                    }
                }

                _ = ping_interval.tick() => {
                    if last_rx_at.elapsed() > Duration::from_secs(45) {
                        consecutive_failures += 1;
                        break;
                    }
                    let idle_mins = ctx.store.get().preferences.security.session_idle_pause_mins;
                    if idle_mins > 0
                        && last_remote_activity_at.elapsed()
                            >= Duration::from_secs(idle_mins as u64 * 60)
                    {
                        let should_pause = {
                            let mut st = ctx.state.lock().expect("state lock");
                            if st.phase == SessionPhase::Active {
                                st.phase = SessionPhase::Paused;
                                st.paused_by_guest = false;
                                st.input_locked = false;
                                st.push_log(format!(
                                    "Session auto-paused after {idle_mins} min of remote inactivity"
                                ));
                                true
                            } else {
                                false
                            }
                        };
                        if should_pause {
                            stop_p2p(&ctx, &mut p2p_handle, None);
                            ctx.capture.stop();
                            ctx.capture.set_native_cursor_active(false);
                            #[cfg(target_os = "windows")]
                            {
                                cursor_watcher = None;
                            }
                            ctx.input.release_all_inputs();
                            ctx.files.cancel_all();
                            let _ = ctx.input.set_input_locked(false);
                            ctx.notify();
                            let _ = e2ee_out_tx.send(WireMessage::SessionPause { paused: true });
                            if let Ok(j) = serde_json::to_string(&WireMessage::LifecycleStatus {
                                status: "paused".into(),
                            }) {
                                let _ = raw_out_tx.send(j);
                            }
                        }
                    }
                    let _ = raw_out_tx.send("ping".into());
                }

                Some(raw_json) = raw_out_rx.recv() => {
                    if !send_ws_or_cancel(&ws_tx, &mut cancel_rx, Message::Text(raw_json.into())).await {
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
                                if !sent_direct
                                    && !send_ws_or_cancel(&ws_tx, &mut cancel_rx, Message::Text(json.into())).await
                                {
                                    break;
                                }
                            }
                        }
                    }
                }

                Some(file_msg) = file_dl_rx.recv() => {
                    if e2ee.is_ready() {
                        let allowed = {
                            let st = ctx.state.lock().expect("state lock");
                            can_handle_remote_op(e2ee_confirmed, st.phase, st.permissions.file_transfer)
                                || matches!(file_msg, WireMessage::FileComplete { .. })
                        };
                        if allowed {
                            if let Ok(frame) = e2ee.encrypt(&file_msg) {
                                if let Ok(json) = serde_json::to_string(&WireMessage::E2eeFrame(frame)) {
                                    let sent_direct = p2p_handle
                                        .as_ref()
                                        .is_some_and(|p| p.try_send_control(json.clone()));
                                    if !sent_direct
                                        && !send_ws_or_cancel(&ws_tx, &mut cancel_rx, Message::Text(json.into())).await
                                    {
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }

                Some(frame) = frame_rx.recv() => {
                    let (is_active, allow_view, dims_changed) = {
                        let mut st = ctx.state.lock().expect("state lock");
                        let cached_mismatch = st
                            .displays
                            .iter()
                            .find(|d| d.id == frame.display_id)
                            .map(|d| {
                                d.width != frame.native_width as i32
                                    || d.height != frame.native_height as i32
                            })
                            .unwrap_or(true);
                        let changed = frame.displays_changed || frame.display_id != active_display_id || cached_mismatch;
                        if frame.display_id != active_display_id && !frame.display_id.is_empty() {
                            active_display_id = frame.display_id.clone();
                            st.active_display_id = active_display_id.clone();
                        }
                        (st.phase == SessionPhase::Active, st.permissions.view_screen, changed)
                    };
                    if e2ee_confirmed && is_active && allow_view && e2ee.is_ready() {
                        if dims_changed {
                            let displays = list_displays();
                            ctx.input.update_displays(displays.clone());
                            {
                                let mut st = ctx.state.lock().expect("state lock");
                                st.displays = displays.clone();
                                if !displays.iter().any(|d| d.id == active_display_id) {
                                    if let Some(d) = displays.iter().find(|d| d.is_primary).or_else(|| displays.first()) {
                                        active_display_id = d.id.clone();
                                        st.active_display_id = active_display_id.clone();
                                    }
                                }
                            }
                            let _ = e2ee_out_tx.send(WireMessage::DisplayList {
                                displays,
                                active_display_id: active_display_id.clone(),
                            });
                            ctx.notify();
                        }

                        if p2p_handle.as_ref().is_some_and(|p| p.is_media_ready()) {
                            let wire = build_relay_frame(frame, &mut relay_seq);
                            if let Ok(enc) = e2ee.encrypt(&wire) {
                                if let Ok(json) = serde_json::to_string(&WireMessage::E2eeFrame(enc)) {
                                    if !p2p_handle.as_ref().is_some_and(|p| p.try_send_media(json)) {
                                        ctx.capture.request_keyframe();
                                    }
                                }
                            }
                        } else if p2p_handle.as_ref().is_some_and(|p| p.is_in_startup_grace()) {
                            // Hold WS fallback during the ~2.5s P2P / TURN DataChannel warm-up window
                            ctx.capture.request_keyframe();
                        } else if let Ok(permit) = ws_tx.try_reserve() {
                            let wire = build_relay_frame(frame, &mut relay_seq);
                            if let Ok(enc) = e2ee.encrypt(&wire) {
                                if let Ok(json) = serde_json::to_string(&WireMessage::E2eeFrame(enc)) {
                                    permit.send(Message::Text(json.into()));
                                }
                            }
                        } else {
                            ctx.capture.request_keyframe();
                        }
                    } else {
                        if !is_active || !allow_view {
                            ctx.capture.stop();
                        }
                        ctx.capture.request_keyframe();
                    }
                }

                Some(action) = act_rx.recv() => {
                    match action {
                        SessionAction::AcceptConsent(perms) => {
                            if e2ee_confirmed {
                                accept_consent_and_start_media(
                                    &ctx,
                                    perms,
                                    &e2ee_out_tx,
                                    &raw_out_tx,
                                    &frame_tx,
                                    &mut active_display_id,
                                    &mut p2p_handle,
                                    &p2p_ev_tx,
                                    &ice_servers,
                                    e2ee_confirmed,
                                    tech_forced_relay,
                                    #[cfg(target_os = "windows")]
                                    &mut cursor_watcher,
                                );
                            }
                        }
                        SessionAction::DeclineConsent => {
                            stop_p2p(&ctx, &mut p2p_handle, None);
                            if e2ee.is_ready() {
                                if let Ok(frame) = e2ee.encrypt(&WireMessage::ConsentResponse {
                                    accepted: false,
                                    permissions: SessionPermissions::default(),
                                    reason: Some("Guest declined the support request.".into()),
                                }) {
                                    if let Ok(json) = serde_json::to_string(&WireMessage::E2eeFrame(frame)) {
                                        let _ = ws_tx.try_send(Message::Text(json.into()));
                                    }
                                }
                            }
                            if let Ok(j) = serde_json::to_string(&WireMessage::SessionEnd {
                                reason: Some("Guest declined the support request.".into()),
                            }) {
                                let _ = ws_tx.try_send(Message::Text(j.into()));
                            }
                            terminal_exit = true;
                            break;
                        }
                        SessionAction::TogglePause => {
                            let transition = {
                                let mut st = ctx.state.lock().expect("state lock");
                                let req_paused = st.phase != SessionPhase::Paused;
                                if let Some((next_phase, next_by_guest)) =
                                    apply_pause_transition(st.phase, st.paused_by_guest, req_paused, true)
                                {
                                    st.phase = next_phase;
                                    st.paused_by_guest = next_by_guest;
                                    if req_paused {
                                        st.input_locked = false;
                                    }
                                    st.push_log(if req_paused { "Session paused by Guest" } else { "Session resumed by Guest" });
                                    Some(req_paused)
                                } else {
                                    None
                                }
                            };
                            if let Some(next_paused) = transition {
                                if next_paused {
                                    stop_p2p(&ctx, &mut p2p_handle, None);
                                    ctx.capture.stop();
                                    ctx.capture.set_native_cursor_active(false);
                                    #[cfg(target_os = "windows")]
                                    {
                                        cursor_watcher = None;
                                    }
                                    ctx.input.release_all_inputs();
                                    ctx.files.cancel_all();
                                    let _ = ctx.input.set_input_locked(false);
                                } else {
                                    last_remote_activity_at = tokio::time::Instant::now();
                                    start_screen_capture_if_needed(&ctx, &frame_tx, &mut active_display_id);
                                    ctx.capture.request_keyframe();
                                    #[cfg(target_os = "windows")]
                                    if cursor_watcher.is_none() {
                                        cursor_watcher = Some(
                                            crate::win_capture::CursorShapeWatcher::start(
                                                e2ee_out_tx.clone(),
                                            ),
                                        );
                                    }
                                    start_p2p_if_allowed(
                                        &ctx,
                                        &mut p2p_handle,
                                        &p2p_ev_tx,
                                        &ice_servers,
                                        e2ee_confirmed,
                                        tech_forced_relay,
                                    );
                                }
                                ctx.notify();
                                let _ = e2ee_out_tx.send(WireMessage::SessionPause { paused: next_paused });
                                if let Ok(j) = serde_json::to_string(&WireMessage::LifecycleStatus {
                                    status: if next_paused { "paused".into() } else { "active".into() },
                                }) {
                                    let _ = raw_out_tx.send(j);
                                }
                            }
                        }
                        SessionAction::EndSession(reason) => {
                            stop_p2p(&ctx, &mut p2p_handle, None);
                            if let Ok(j) = serde_json::to_string(&WireMessage::SessionEnd {
                                reason: Some(reason),
                            }) {
                                let _ = ws_tx.try_send(Message::Text(j.into()));
                            }
                            terminal_exit = true;
                            break;
                        }
                        SessionAction::SendWire(msg) => {
                            if let WireMessage::PermissionsUpdate { ref permissions } = msg {
                                if permissions.view_screen {
                                    let is_active = ctx.state.lock().expect("state lock").phase == SessionPhase::Active;
                                    if is_active {
                                        start_screen_capture_if_needed(&ctx, &frame_tx, &mut active_display_id);
                                        ctx.capture.request_keyframe();
                                        #[cfg(target_os = "windows")]
                                        if cursor_watcher.is_none() {
                                            cursor_watcher = Some(
                                                crate::win_capture::CursorShapeWatcher::start(
                                                    e2ee_out_tx.clone(),
                                                ),
                                            );
                                        }
                                    }
                                } else {
                                    ctx.capture.stop();
                                    ctx.capture.set_native_cursor_active(false);
                                    #[cfg(target_os = "windows")]
                                    {
                                        cursor_watcher = None;
                                    }
                                }
                            }
                            let _ = e2ee_out_tx.send(msg);
                        }
                        SessionAction::SetNetworkRelayOnly(relay_only) => {
                            if relay_only {
                                stop_p2p(
                                    &ctx,
                                    &mut p2p_handle,
                                    Some("Switched to Cloudflare Relay Only (Guest settings)"),
                                );
                                let _ = e2ee_out_tx.send(WireMessage::TransportMode {
                                    mode: "relay".into(),
                                });
                                ctx.capture.request_keyframe();
                            } else {
                                start_p2p_if_allowed(
                                    &ctx,
                                    &mut p2p_handle,
                                    &p2p_ev_tx,
                                    &ice_servers,
                                    e2ee_confirmed,
                                    tech_forced_relay,
                                );
                            }
                        }
                        SessionAction::RenegotiateSasOnly => {
                            if ctx.store.get().preferences.security.require_security_key {
                                let err = AppError::by_code("DB-3001").with_message(
                                    "SAS-only mode is blocked because 'Require #k= Security Key' is enabled in Guest Settings.",
                                );
                                let mut st = ctx.state.lock().expect("state lock");
                                st.last_error = Some(err.clone());
                                st.active_error = Some(err);
                                drop(st);
                                ctx.notify();
                                continue;
                            }
                            stop_p2p(&ctx, &mut p2p_handle, None);
                            effective_psk = None;
                            epoch += 1;
                            e2ee = E2eePeerSession::new(&code, "guest", None, epoch);
                            e2ee_confirmed = false;
                            seen_peer_hellos.clear();
                            {
                                let mut st = ctx.state.lock().expect("state lock");
                                st.active_psk = None;
                                st.e2ee_mismatch = None;
                                st.active_error = None;
                                st.e2ee_confirmed = false;
                                st.e2ee_verified = None;
                                st.push_log("Refreshing secure connection...");
                            }
                            ctx.notify();
                            let h = e2ee.create_hello();
                            if let Ok(j) = serde_json::to_string(&WireMessage::E2eeHello(h)) {
                                let _ = raw_out_tx.send(j);
                            }
                        }
                        SessionAction::RetryWithPsk(raw_psk) => {
                            let trimmed = raw_psk.trim().to_string();
                            if !is_valid_session_psk(Some(&trimmed)) {
                                let err = AppError::by_code("DB-1002");
                                let mut st = ctx.state.lock().expect("state lock");
                                st.last_error = Some(err.clone());
                                st.active_error = Some(err);
                                drop(st);
                                ctx.notify();
                                continue;
                            }
                            stop_p2p(&ctx, &mut p2p_handle, None);
                            effective_psk = Some(trimmed.clone());
                            epoch += 1;
                            e2ee = E2eePeerSession::new(&code, "guest", effective_psk.as_deref(), epoch);
                            e2ee_confirmed = false;
                            seen_peer_hellos.clear();
                            {
                                let mut st = ctx.state.lock().expect("state lock");
                                st.active_psk = Some(trimmed);
                                st.e2ee_mismatch = None;
                                st.active_error = None;
                                st.e2ee_confirmed = false;
                                st.e2ee_verified = None;
                                st.push_log("Retrying secure connection...");
                            }
                            ctx.notify();
                            let h = e2ee.create_hello();
                            if let Ok(j) = serde_json::to_string(&WireMessage::E2eeHello(h)) {
                                let _ = raw_out_tx.send(j);
                            }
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
                            if matches!(code_num, 1000 | 4001 | 4004) || !was_e2ee_ever_confirmed {
                                stop_p2p(&ctx, &mut p2p_handle, None);
                                if ctx.active_session_id.load(Ordering::SeqCst) == session_id {
                                    ctx.capture.stop();
                                    let app_err = match code_num {
                                        4001 => AppError::by_code("DB-1005"),
                                        4004 => AppError::by_code("DB-1004").with_message(
                                            reason.unwrap_or_else(|| "This support session ended or expired.".into()),
                                        ),
                                        1000 => AppError::by_code("DB-1004").with_message(
                                            reason.unwrap_or_else(|| "This support session closed cleanly.".into()),
                                        ),
                                        _ => reason
                                            .as_deref()
                                            .map(classify_server_message)
                                            .unwrap_or_else(|| {
                                                AppError::by_code("DB-1003")
                                                    .with_technical(format!("WS Close {code_num}"))
                                            }),
                                    };
                                    reset_session_state(&ctx, Some(app_err));
                                }
                                return;
                            }
                            consecutive_failures += 1;
                            break;
                        }
                        _ => continue,
                    };
                    if text == "pong" {
                        continue;
                    }
                    let Ok(outer) = serde_json::from_str::<WireMessage>(&text) else {
                        continue;
                    };

                    match outer {
                        WireMessage::SessionState { session } => {
                            let mut st = ctx.state.lock().expect("state lock");
                            st.technician = Some(session.technician);
                            drop(st);
                            ctx.notify();
                        }
                        WireMessage::PeerLeft { role, .. } => {
                            if role == "technician" {
                                stop_p2p(&ctx, &mut p2p_handle, None);
                                ctx.capture.stop();
                                ctx.capture.set_native_cursor_active(false);
                                #[cfg(target_os = "windows")]
                                {
                                    cursor_watcher = None;
                                }
                                ctx.input.release_all_inputs();
                                ctx.files.cancel_all();
                                e2ee_confirmed = false;
                                seen_peer_hellos.clear();
                                epoch += 1;
                                e2ee = E2eePeerSession::new(&code, "guest", effective_psk.as_deref(), epoch);
                                let was_locked = {
                                    let mut st = ctx.state.lock().expect("state lock");
                                    let prev = st.input_locked;
                                    st.e2ee_confirmed = false;
                                    st.e2ee_verified = None;
                                    st.e2ee_mismatch = None;
                                    st.input_locked = false;
                                    st.push_log("Technician disconnected — waiting to reconnect");
                                    prev
                                };
                                if was_locked {
                                    let _ = ctx.input.set_input_locked(false);
                                }
                                ctx.notify();
                                let h = e2ee.create_hello();
                                if let Ok(j) = serde_json::to_string(&WireMessage::E2eeHello(h)) {
                                    let _ = raw_out_tx.send(j);
                                }
                            }
                        }
                        WireMessage::SessionEnd { reason } => {
                            stop_p2p(&ctx, &mut p2p_handle, None);
                            if ctx.active_session_id.load(Ordering::SeqCst) == session_id {
                                ctx.capture.stop();
                                let app_err = reason
                                    .as_deref()
                                    .map(classify_server_message)
                                    .unwrap_or_else(|| AppError::by_code("DB-1004"));
                                reset_session_state(&ctx, Some(app_err));
                            }
                            return;
                        }
                        WireMessage::Error { message, .. } => {
                            let app_err = classify_server_message(&message);
                            let _ = write_crash_log(&app_err);
                            let mut st = ctx.state.lock().expect("state lock");
                            st.push_log(format!("{} [{}]: {}", app_err.title, app_err.code, app_err.message));
                            st.last_error = Some(app_err.clone());
                            st.active_error = Some(app_err);
                            drop(st);
                            ctx.notify();
                        }
                        WireMessage::E2eeHello(peer_hello) => {
                            if peer_hello.role != "technician" {
                                continue;
                            }
                            let key = format!(
                                "{}:{}:{}:{}:{}:{}",
                                peer_hello.epoch,
                                peer_hello.nonce,
                                peer_hello.public_key,
                                u8::from(peer_hello.has_psk),
                                peer_hello.pq_target_epoch.unwrap_or(0),
                                u8::from(peer_hello.pq_ciphertext.is_some()),
                            );
                            if seen_peer_hellos.contains(&key) {
                                continue;
                            }
                            let handshake_res = if e2ee.is_ready() {
                                stop_p2p(&ctx, &mut p2p_handle, None);
                                e2ee.rekey_for_peer_hello(&peer_hello)
                            } else {
                                e2ee.complete_handshake(&peer_hello)
                            };
                            match handshake_res {
                                Ok(verified) => {
                                    seen_peer_hellos.insert(key);
                                    consecutive_decrypt_failures = 0;
                                    auto_resync_attempted = false;
                                    let latest_displays = list_displays();
                                    ctx.input.update_displays(latest_displays.clone());
                                    let perms = ctx.input.check_permissions();
                                    let dev_id = {
                                        let cfg = ctx.store.get();
                                        if cfg.unattended_enabled { Some(cfg.device_id) } else { None }
                                    };
                                    let guest_info = build_guest_info(dev_id, latest_displays.clone(), perms.clone());
                                    {
                                        let mut st = ctx.state.lock().expect("state lock");
                                        st.e2ee_verified = Some(verified);
                                        st.e2ee_mismatch = None;
                                        st.active_error = None;
                                        st.e2ee_confirmed = e2ee_confirmed;
                                        st.displays = latest_displays;
                                        st.os_perms = perms;
                                    }
                                    ctx.notify();
                                    let _ = e2ee_out_tx.send(WireMessage::E2eeReady {
                                        role: "guest".into(),
                                        ts: now_ms(),
                                    });
                                    let _ = e2ee_out_tx.send(WireMessage::GuestHello { guest_info });
                                    let is_active = ctx.state.lock().expect("state lock").phase == SessionPhase::Active;
                                    if is_active {
                                        ctx.capture.request_keyframe();
                                    }
                                }
                                Err(err) if err.code == E2eeErrorCode::AwaitingKem => {
                                    // Preliminary Technician hello before ML-KEM-1024 encapsulation arrived; wait cleanly.
                                    continue;
                                }
                                Err(err) => {
                                    seen_peer_hellos.insert(key);
                                    let mut st = ctx.state.lock().expect("state lock");
                                    if err.code == E2eeErrorCode::PskMismatch {
                                        st.e2ee_mismatch = Some(err.message.clone());
                                        st.active_error = None;
                                        st.push_log("Connection settings out of sync [DB-3001] — click Reconnect");
                                    } else {
                                        let app_err = AppError::by_code("DB-3002").with_technical(err.message.clone());
                                        let _ = write_crash_log(&app_err);
                                        st.push_log(format!("Encryption handshake error [DB-3002]: {}", err.message));
                                        st.last_error = Some(app_err.clone());
                                        st.active_error = Some(app_err);
                                    }
                                    drop(st);
                                    ctx.notify();
                                }
                            }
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
                                    handle_decrypted_wire_msg(
                                        inner,
                                        &ctx,
                                        &code,
                                        &server_url,
                                        effective_psk.as_deref(),
                                        auto_accept,
                                        &mut e2ee_confirmed,
                                        &mut was_e2ee_ever_confirmed,
                                        &mut consecutive_failures,
                                        &mut active_display_id,
                                        &e2ee_out_tx,
                                        &raw_out_tx,
                                        &frame_tx,
                                        &upload_tx,
                                        &file_dl_tx,
                                        &mut last_remote_activity_at,
                                        &mut p2p_handle,
                                        &p2p_ev_tx,
                                        &mut ice_servers,
                                        &mut tech_forced_relay,
                                        #[cfg(target_os = "windows")]
                                        &mut cursor_watcher,
                                    )
                                    .await;
                                }
                                Err(err) => {
                                    if err.code == E2eeErrorCode::ReplayDetected {
                                        continue;
                                    }
                                    consecutive_decrypt_failures += 1;
                                    if !e2ee_confirmed && !auto_resync_attempted {
                                        auto_resync_attempted = true;
                                        stop_p2p(&ctx, &mut p2p_handle, None);
                                        epoch += 1;
                                        e2ee = E2eePeerSession::new(
                                            &code,
                                            "guest",
                                            effective_psk.as_deref(),
                                            epoch,
                                        );
                                        seen_peer_hellos.clear();
                                        let h = e2ee.create_hello();
                                        if let Ok(j) = serde_json::to_string(&WireMessage::E2eeHello(h)) {
                                            let _ = raw_out_tx.send(j);
                                        }
                                        let mut st = ctx.state.lock().expect("state lock");
                                        st.e2ee_verified = None;
                                        st.push_log("Refreshing E2EE key sync...");
                                        drop(st);
                                        ctx.notify();
                                    } else if consecutive_decrypt_failures >= 3 || auto_resync_attempted {
                                        let app_err = AppError::by_code("DB-3003").with_technical(err.message.clone());
                                        let mut st = ctx.state.lock().expect("state lock");
                                        st.push_log(format!("Rejected unauthenticated frame [DB-3003]: {}", err.message));
                                        st.last_error = Some(app_err.clone());
                                        st.active_error = Some(app_err);
                                        drop(st);
                                        ctx.notify();
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }

        stop_p2p(&ctx, &mut p2p_handle, None);
        #[cfg(target_os = "windows")]
        drop(cursor_watcher);
        ctx.capture.set_native_cursor_active(false);

        drop(ws_tx);
        if let Some(h) = writer_handle.take() {
            let _ = timeout(Duration::from_millis(150), h).await;
        }
        if ctx.active_session_id.load(Ordering::SeqCst) == session_id {
            ctx.capture.stop();
            ctx.input.release_all_inputs();
            ctx.files.cancel_all();
            if ctx.state.lock().expect("state lock").input_locked {
                let _ = ctx.input.set_input_locked(false);
                ctx.state.lock().expect("state lock").input_locked = false;
            }
        }
        if terminal_exit || *cancel_rx.borrow() || ctx.active_session_id.load(Ordering::SeqCst) != session_id {
            break;
        }
    }

    if ctx.active_session_id.load(Ordering::SeqCst) == session_id {
        ctx.capture.stop();
        reset_session_state(&ctx, None);
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UnattendedWakeMsg {
    #[serde(rename = "type")]
    msg_type: Option<String>,
    code: Option<String>,
    auto_accept: Option<bool>,
    has_passcode_psk: Option<bool>,
    technician_name: Option<String>,
}

async fn run_unattended_supervisor(
    ctx: Arc<BackendContext>,
    mut cfg_rx: watch::Receiver<DesktopConfig>,
) {
    let client = crate::tls::build_http_client(Duration::from_secs(15));

    let mut attempt: u32 = 0;
    let mut last_auth_secret: Option<String> = None;

    loop {
        let cfg = cfg_rx.borrow().clone();
        if !ctx.is_service_agent && is_service_running() {
            let svc_state = query_service_state();
            let svc_snap = crate::config::read_service_status();
            let online_now = svc_snap.as_ref().map(|s| s.online).unwrap_or(false);
            let mut changed = false;
            {
                let mut st = ctx.state.lock().expect("state lock");
                if st.service_state != svc_state
                    || st.unattended_online != online_now
                    || st.service_status != svc_snap
                {
                    st.service_state = svc_state;
                    st.service_status = svc_snap;
                    st.unattended_online = online_now;
                    changed = true;
                }
            }
            if changed {
                ctx.notify();
            }
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(2)) => {}
                res = cfg_rx.changed() => {
                    if res.is_err() { return; }
                    attempt = 0;
                }
            }
            continue;
        }
        if !cfg.unattended_enabled {
            let svc_state = query_service_state();
            {
                let mut st = ctx.state.lock().expect("state lock");
                st.unattended_online = false;
                st.service_state = svc_state;
                st.service_status = None;
            }
            ctx.notify();
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(4)) => {}
                res = cfg_rx.changed() => {
                    if res.is_err() { return; }
                    attempt = 0;
                }
            }
            continue;
        }

        let auth_secret = derive_unattended_auth_secret(&cfg.device_id, &cfg.passcode);
        let reg_url = format!("{}/api/devices/register", cfg.server_url.trim_end_matches('/'));
        let mut reg_body = serde_json::json!({
            "deviceId": cfg.device_id,
            "passcode": auth_secret,
            "name": host_name(),
            "hostname": host_name(),
            "platform": platform_name(),
            "osVersion": os_release_string(),
            "appVersion": env!("CARGO_PKG_VERSION"),
        });
        if let Some(prev) = last_auth_secret.as_deref() {
            if prev != auth_secret {
                reg_body["previousPasscode"] = serde_json::Value::String(prev.to_string());
            }
        }
        let mut req = client.post(&reg_url).json(&reg_body);
        if !cfg.technician_token.is_empty() {
            req = req.bearer_auth(&cfg.technician_token);
        }

        let mut connected_ok = false;
        if let Ok(reg_res) = req.send().await {
            if reg_res.status().is_success() {
                last_auth_secret = Some(auth_secret.clone());
            }
            let ws_url = format!(
                "{}/ws/device?deviceId={}",
                to_ws_origin(&cfg.server_url),
                cfg.device_id,
            );
            let ws_connect_res = match ws_url.into_client_request() {
                Ok(mut ws_req) => {
                    if let Ok(hdr_val) = auth_secret.parse() {
                        ws_req.headers_mut().insert("X-Device-Passcode", hdr_val);
                    }
                    connect_async_tls_with_config(
                        ws_req,
                        None,
                        false,
                        Some(crate::tls::ws_connector()),
                    )
                    .await
                }
                Err(e) => Err(e),
            };
            if let Ok((ws_stream, _)) = ws_connect_res {
                connected_ok = true;
                attempt = 0;
                {
                    let mut st = ctx.state.lock().expect("state lock");
                    st.unattended_online = true;
                }
                ctx.notify();

                let (mut ws_sink, mut ws_source) = ws_stream.split();
                let (d_ws_tx, mut d_ws_rx) = mpsc::channel::<Message>(16);
                let (d_dead_tx, mut d_dead_rx) = watch::channel(false);
                tokio::spawn(async move {
                    while let Some(m) = d_ws_rx.recv().await {
                        match timeout(Duration::from_secs(10), ws_sink.send(m)).await {
                            Ok(Ok(())) => {}
                            _ => break,
                        }
                    }
                    let _ = d_dead_tx.send(true);
                });
                let mut ping_tick = tokio::time::interval(Duration::from_secs(25));
                let mut last_rx_at = tokio::time::Instant::now();

                loop {
                    tokio::select! {
                        res = cfg_rx.changed() => {
                            if res.is_err() { return; }
                            break;
                        }
                        _ = d_dead_rx.changed() => {
                            break;
                        }
                        _ = ping_tick.tick() => {
                            if last_rx_at.elapsed() > Duration::from_secs(75) {
                                break;
                            }
                            if d_ws_tx.try_send(Message::Text("ping".into())).is_err() {
                                break;
                            }
                        }
                        msg = ws_source.next() => {
                            let txt = match msg {
                                Some(Ok(Message::Text(t))) => {
                                    last_rx_at = tokio::time::Instant::now();
                                    t
                                }
                                Some(Ok(Message::Ping(p))) => {
                                    last_rx_at = tokio::time::Instant::now();
                                    let _ = d_ws_tx.try_send(Message::Pong(p));
                                    continue;
                                }
                                Some(Ok(Message::Pong(_))) | Some(Ok(Message::Binary(_))) => {
                                    last_rx_at = tokio::time::Instant::now();
                                    continue;
                                }
                                _ => break,
                            };
                            if txt == "pong" { continue; }
                            if let Ok(wake) = serde_json::from_str::<UnattendedWakeMsg>(&txt) {
                                if wake.msg_type.as_deref() == Some("unattended_join") {
                                    if let Some(code) = wake.code {
                                        let psk = if wake.has_passcode_psk.unwrap_or(false) {
                                            Some(derive_unattended_e2ee_psk(&cfg.device_id, &cfg.passcode))
                                        } else {
                                            None
                                        };
                                        let on_winlogon = {
                                            #[cfg(target_os = "windows")]
                                            {
                                                matches!(
                                                    crate::win_capture::active_input_desktop_name()
                                                        .as_deref(),
                                                    Some("Winlogon")
                                                )
                                            }
                                            #[cfg(not(target_os = "windows"))]
                                            {
                                                false
                                            }
                                        };
                                        let has_psk = psk.is_some();
                                        let requested_auto = wake.auto_accept.unwrap_or(false);
                                        let safe_auto_accept =
                                            should_auto_accept_session(requested_auto, has_psk)
                                                && (!cfg.preferences.security.always_prompt_unattended
                                                    || (ctx.is_service_agent && on_winlogon));
                                        {
                                            let mut st = ctx.state.lock().expect("state lock");
                                            st.push_log(format!(
                                                "Unattended wake request from {}",
                                                wake.technician_name.as_deref().unwrap_or("Technician")
                                            ));
                                        }
                                        if let Some(proxy) = &ctx.proxy {
                                            let _ = proxy.send_event(AppEvent::UnattendedJoin {
                                                code,
                                                psk,
                                                auto_accept: safe_auto_accept,
                                            });
                                        } else if safe_auto_accept {
                                            let _ = ctx.cmd_tx.send(UiCommand::Connect {
                                                code,
                                                psk,
                                                auto_accept: true,
                                                server_override: None,
                                            });
                                        } else {
                                            let mut st = ctx.state.lock().expect("state lock");
                                            st.push_log(
                                                "Ignored headless unattended wake without auto-accept PSK.",
                                            );
                                            drop(st);
                                            ctx.notify();
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        {
            let mut st = ctx.state.lock().expect("state lock");
            st.unattended_online = false;
        }
        ctx.notify();

        if !connected_ok {
            attempt = (attempt + 1).min(5);
        }
        let delay = Duration::from_secs((5 * (1u64 << attempt)).min(60));
        tokio::select! {
            _ = tokio::time::sleep(delay) => {}
            res = cfg_rx.changed() => {
                if res.is_err() { return; }
                attempt = 0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gates_remote_ops_on_e2ee_active_phase_and_permission() {
        assert!(!can_handle_remote_op(false, SessionPhase::Active, true));
        assert!(!can_handle_remote_op(true, SessionPhase::Paused, true));
        assert!(!can_handle_remote_op(true, SessionPhase::Consent, true));
        assert!(!can_handle_remote_op(true, SessionPhase::Idle, true));
        assert!(!can_handle_remote_op(true, SessionPhase::Connecting, true));
        assert!(!can_handle_remote_op(true, SessionPhase::Active, false));
        assert!(can_handle_remote_op(true, SessionPhase::Active, true));

        let perms = SessionPermissions::default();
        assert!(perms.view_screen);
        assert!(perms.remote_control);
        assert!(perms.file_transfer);
        assert!(perms.clipboard);
        assert!(perms.annotations);
        assert!(perms.remote_terminal);

        // SessionPause must never bypass Consent/Connecting/Idle
        assert_eq!(apply_pause_transition(SessionPhase::Consent, false, false, false), None);
        assert_eq!(apply_pause_transition(SessionPhase::Connecting, false, true, false), None);
        assert_eq!(apply_pause_transition(SessionPhase::Idle, false, false, true), None);

        // Guest pause cannot be unpaused by Technician, whereas Technician pause can
        assert_eq!(
            apply_pause_transition(SessionPhase::Active, false, true, true),
            Some((SessionPhase::Paused, true))
        );
        assert_eq!(apply_pause_transition(SessionPhase::Paused, true, false, false), None);
        assert_eq!(
            apply_pause_transition(SessionPhase::Paused, true, false, true),
            Some((SessionPhase::Active, false))
        );
        assert_eq!(
            apply_pause_transition(SessionPhase::Paused, false, false, false),
            Some((SessionPhase::Active, false))
        );

        // Auto-accept requires a valid out-of-band PSK
        assert!(!should_auto_accept_session(true, false));
        assert!(should_auto_accept_session(true, true));
        assert!(is_safe_server_override("https://support.kabronkline.com"));
        assert!(is_safe_server_override("http://127.0.0.1:8787"));
        assert!(!is_safe_server_override("http://evil.example.com"));

        // Input policy guards & scroll/clipboard enforcement
        let mut restricted_in = crate::config::InputPrefs::default();
        restricted_in.allow_remote_elevation = false;
        restricted_in.allow_remote_power_actions = false;
        restricted_in.allow_ctrl_alt_del = false;
        assert!(check_special_action_policy("elevate_admin", &restricted_in).is_err());
        assert!(check_special_action_policy("elevate_service", &restricted_in).is_err());
        assert!(check_special_action_policy("reboot", &restricted_in).is_err());
        assert!(check_special_action_policy("reboot_safe_mode", &restricted_in).is_err());
        assert!(check_special_action_policy("shutdown", &restricted_in).is_err());
        assert!(check_special_action_policy("sleep", &restricted_in).is_err());
        assert!(check_special_action_policy("hibernate", &restricted_in).is_err());
        assert!(check_special_action_policy("sign_out", &restricted_in).is_err());
        assert!(check_special_action_policy("ctrl_alt_del", &restricted_in).is_err());
        assert!(check_special_action_policy("refresh_screen", &restricted_in).is_ok());

        let (sx, sy) = scale_scroll_deltas(10.0, 20.0, 150, true);
        assert_eq!(sx, 15.0);
        assert_eq!(sy, -30.0);

        let long_clip = "a".repeat(80 * 1024);
        assert_eq!(truncate_clipboard_by_max_kb(&long_clip, 64).len(), 64 * 1024);
    }
}
