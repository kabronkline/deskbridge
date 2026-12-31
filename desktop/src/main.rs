#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autostart;
mod capture;
mod config;
mod e2ee;
mod errors;
mod files;
mod hdr;
mod input;
mod launch;
mod legal;
mod mac_open;
mod overlay;
mod p2p;
mod protocol;
mod session;
mod system;
mod tech_console_tabs;
mod tech_mcp;
mod tech_session;
mod tech_ui;
mod tls;
mod turn_client;
mod ui;
mod updater;
#[cfg(target_os = "windows")]
mod win_capture;
mod win_registry;
mod win_service;
mod win_uac;

use crate::autostart::{register_windows_associations, sync_login_item};
use crate::capture::{list_displays, CaptureManager};
use crate::config::{default_config_path, ConfigStore};
use crate::errors::{show_fatal_error_dialog, write_crash_log, AppError};
use crate::files::FileService;
use crate::input::InputController;
use crate::system::JobManager;
use crate::launch::{
    check_clipboard_join, cleanup_ipc_beacon, is_fresh_clipboard_invite, parse_launch_args,
    start_single_instance_listener, try_forward_to_existing_instance, wait_for_ipc_shutdown,
    ParsedLaunch,
};
use crate::session::{
    spawn_backend, AppEvent, BackendContext, SessionPhase, SharedState, UiCommand,
};
use crate::tech_session::{
    spawn_tech_backend, TechBackendContext, TechCanvasBuffer, TechCommand, TechState,
};
use crate::ui::{render_hud_ui, ActiveTab, SoftwareSurfaceWindow, UiModel, UiSideEffect};
use std::env;
use std::sync::{atomic::AtomicU64, Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon as TrayIconImg, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
#[cfg(target_os = "windows")]
use winit::platform::windows::WindowAttributesExtWindows;
use winit::window::{Icon as WindowIcon, WindowAttributes, WindowId, WindowLevel};

static APP_ICON_PNG: &[u8] = include_bytes!("../icons/32x32.png");
static TRAY_ICON_PNG: &[u8] = include_bytes!("../icons/tray.png");

fn load_window_icon() -> Option<WindowIcon> {
    let img = image::load_from_memory(APP_ICON_PNG).ok()?.into_rgba8();
    let (w, h) = img.dimensions();
    WindowIcon::from_rgba(img.into_raw(), w, h).ok()
}

fn load_tray_icon() -> Option<TrayIconImg> {
    let img = image::load_from_memory(TRAY_ICON_PNG).ok()?.into_rgba8();
    let (w, h) = img.dimensions();
    TrayIconImg::from_rgba(img.into_raw(), w, h).ok()
}

struct TrayHolder {
    _tray: Option<TrayIcon>,
    status_item: MenuItem,
    last_label: String,
}

fn tray_status_label(unattended: bool, phase: SessionPhase) -> &'static str {
    match phase {
        SessionPhase::Active => "Session Active (Remote View)",
        SessionPhase::Paused => "Session Paused",
        SessionPhase::Consent => "Incoming Support Request...",
        SessionPhase::Connecting => "Connecting Session...",
        SessionPhase::Idle => {
            if unattended {
                "Unattended Access: Standby Enabled"
            } else {
                "Unattended Access: Off"
            }
        }
    }
}

fn build_tray(proxy: EventLoopProxy<AppEvent>, unattended: bool) -> TrayHolder {
    let menu = Menu::new();
    let open_item = MenuItem::new("Open DeskBridge", true, None);
    let settings_item = MenuItem::new("Settings...", true, None);
    let initial_label = tray_status_label(unattended, SessionPhase::Idle).to_string();
    let status_item = MenuItem::new(&initial_label, false, None);
    let quit_item = MenuItem::new("Quit DeskBridge", true, None);

    let open_id = open_item.id().clone();
    let settings_id = settings_item.id().clone();
    let quit_id = quit_item.id().clone();
    let _ = menu.append(&open_item);
    let _ = menu.append(&settings_item);
    let _ = menu.append(&status_item);
    let _ = menu.append(&quit_item);

    let icon = load_tray_icon();
    let tray = icon.and_then(|ic| {
        TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("DeskBridge Remote Support")
            .with_icon(ic)
            .build()
            .ok()
    });

    let menu_proxy = proxy.clone();
    MenuEvent::set_event_handler(Some(move |ev: MenuEvent| {
        if ev.id == open_id {
            let _ = menu_proxy.send_event(AppEvent::TrayOpen);
        } else if ev.id == settings_id {
            let _ = menu_proxy.send_event(AppEvent::TraySettings);
        } else if ev.id == quit_id {
            let _ = menu_proxy.send_event(AppEvent::TrayQuit);
        }
    }));

    TrayIconEvent::set_event_handler(Some(move |ev: TrayIconEvent| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        }
        | TrayIconEvent::DoubleClick {
            button: MouseButton::Left,
            ..
        } = ev
        {
            let _ = proxy.send_event(AppEvent::TrayOpen);
        }
    }));

    TrayHolder {
        _tray: tray,
        status_item,
        last_label: initial_label,
    }
}

struct DeskBridgeApp {
    store: Arc<ConfigStore>,
    shared: Arc<Mutex<SharedState>>,
    cmd_tx: mpsc::UnboundedSender<UiCommand>,
    tech_state: Arc<Mutex<TechState>>,
    tech_canvas: Arc<Mutex<TechCanvasBuffer>>,
    tech_cmd_tx: mpsc::UnboundedSender<TechCommand>,
    proxy: EventLoopProxy<AppEvent>,
    model: UiModel,
    main_win: Option<SoftwareSurfaceWindow>,
    hud_win: Option<SoftwareSurfaceWindow>,
    overlay: Option<overlay::OverlayController>,
    _tray: Option<TrayHolder>,
    tray_retries: u32,
    start_hidden: bool,
    initial_parsed: Option<ParsedLaunch>,
    initial_applied: bool,
    last_phase: SessionPhase,
    had_e2ee_mismatch: bool,
    had_active_error: bool,
    next_repaint_at: Option<Instant>,
    last_cursor_redraw: Instant,
    next_overlay_tick_at: Option<Instant>,
}

fn clamp_pos_to_monitors(
    event_loop: &ActiveEventLoop,
    px: i32,
    py: i32,
    win_w: i32,
    win_h: i32,
) -> PhysicalPosition<i32> {
    let mut best: Option<(i64, PhysicalPosition<i32>)> = None;
    for mon in event_loop.available_monitors() {
        let o = mon.position();
        let s = mon.size();
        let min_x = o.x;
        let max_x = o.x + (s.width as i32 - win_w).max(0);
        let min_y = o.y;
        let max_y = o.y + (s.height as i32 - win_h).max(0);
        let cx = px.clamp(min_x, max_x);
        let cy = py.clamp(min_y, max_y);
        let dist = (px as i64 - cx as i64).pow(2) + (py as i64 - cy as i64).pow(2);
        if best.map(|(bd, _)| dist < bd).unwrap_or(true) {
            best = Some((dist, PhysicalPosition::new(cx, cy)));
        }
    }
    best.map(|(_, p)| p).unwrap_or(PhysicalPosition::new(px.max(0), py.max(0)))
}

fn default_hud_position(
    mon: Option<winit::monitor::MonitorHandle>,
) -> PhysicalPosition<i32> {
    if let Some(mon) = mon {
        let s = mon.scale_factor();
        let hud_phys_w = (440.0 * s).round() as i32;
        let origin = mon.position();
        let mon_w = mon.size().width as i32;
        let max_offset = (mon_w - hud_phys_w).max(0);
        let px = origin.x + ((mon_w - hud_phys_w) / 2).clamp(0, max_offset);
        let py = origin.y + (12.0 * s).round() as i32;
        PhysicalPosition::new(px, py)
    } else {
        PhysicalPosition::new(100, 12)
    }
}

impl DeskBridgeApp {
    fn schedule_tray_retry(&mut self) {
        if self.tray_retries >= 30 {
            return;
        }
        self.tray_retries += 1;
        let p = self.proxy.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(2)).await;
            let _ = p.send_event(AppEvent::RetryTray);
        });
    }

    fn note_repaint_delay(&mut self, delay: Duration) {
        if delay >= Duration::from_secs(60) {
            return;
        }
        let target = Instant::now() + delay;
        self.next_repaint_at = Some(match self.next_repaint_at {
            Some(prev) => prev.min(target),
            None => target,
        });
    }

    fn focus_main_window(&mut self) {
        mac_open::activate_app();
        if let Some(mw) = &mut self.main_win {
            mw.window.set_minimized(false);
            mw.set_visible(true);
            mw.window.focus_window();
        }
    }

    fn sync_tray_status(&mut self) {
        let (unattended, phase) = {
            let st = self.shared.lock().expect("state lock");
            (st.config.unattended_enabled, st.phase)
        };
        if let Some(holder) = &mut self._tray {
            let next = tray_status_label(unattended, phase);
            if holder.last_label != next {
                holder.status_item.set_text(next);
                holder.last_label = next.to_string();
            }
        }
    }

    fn sync_overlay_state(&mut self) {
        let disp = self.store.get().preferences.display;
        let (phase, remote_control) = {
            let st = self.shared.lock().expect("state lock");
            (st.phase, st.permissions.remote_control)
        };
        if let Some(ov) = &mut self.overlay {
            ov.set_prefs(disp.show_remote_cursor, disp.show_click_ripples);
            if phase != SessionPhase::Active || !remote_control {
                ov.clear();
                self.next_overlay_tick_at = None;
            }
        }
    }

    fn sync_hud_visibility(&mut self, event_loop: &ActiveEventLoop) {
        let show_pref = self.store.get().preferences.general.show_session_hud;
        let phase = self.shared.lock().expect("state lock").phase;
        let show_hud = show_pref && matches!(phase, SessionPhase::Active | SessionPhase::Paused);
        if show_hud {
            if let Some(hud) = &mut self.hud_win {
                let s = hud.window.scale_factor();
                let hud_phys_w = (490.0 * s).round() as i32;
                let hud_phys_h = (52.0 * s).round() as i32;
                if let Ok(pos) = hud.window.outer_position() {
                    let clamped = clamp_pos_to_monitors(event_loop, pos.x, pos.y, hud_phys_w, hud_phys_h);
                    if clamped != pos {
                        hud.window.set_outer_position(clamped);
                    }
                }
                if !hud.visible {
                    hud.set_visible(true);
                } else {
                    hud.window.request_redraw();
                }
            } else {
                let mon = self
                    .main_win
                    .as_ref()
                    .and_then(|mw| mw.window.current_monitor())
                    .or_else(|| event_loop.primary_monitor());
                let pos = default_hud_position(mon);
                #[allow(unused_mut)]
                let mut attrs = WindowAttributes::default()
                    .with_title("DeskBridge Session HUD")
                    .with_inner_size(LogicalSize::new(490.0, 52.0))
                    .with_position(pos)
                    .with_decorations(false)
                    .with_resizable(false)
                    .with_window_level(WindowLevel::AlwaysOnTop)
                    .with_visible(true);
                #[cfg(target_os = "windows")]
                {
                    attrs = attrs.with_skip_taskbar(true);
                }
                if let Ok(win) = event_loop.create_window(attrs) {
                    if let Ok(sw) = SoftwareSurfaceWindow::new(
                        win,
                        &event_loop.owned_display_handle(),
                        true,
                        Some(self.proxy.clone()),
                    ) {
                        sw.window.request_redraw();
                        self.hud_win = Some(sw);
                    }
                }
            }
        } else if let Some(hud) = &mut self.hud_win {
            if hud.visible {
                hud.set_visible(false);
            }
        }
    }

    fn handle_desktop_auth_token(
        &mut self,
        token: String,
        state: Option<String>,
        from_poll: bool,
    ) {
        let already_completed = self
            .model
            .tech_ui
            .last_completed_auth
            .as_ref()
            .is_some_and(|(prev_state, prev_tok, ts)| {
                ts.elapsed() < Duration::from_secs(300)
                    && (prev_tok == &token
                        || state.as_deref().is_some_and(|s| s == prev_state.as_str()))
            });

        if already_completed {
            self.model.tab = ActiveTab::Technician;
            self.model.show_settings = false;
            self.model.show_diagnostics = false;
            self.focus_main_window();
            return;
        }

        let matched = self
            .model
            .tech_ui
            .pending_auth_state
            .as_ref()
            .map(|pending| {
                pending.created_at.elapsed() < Duration::from_secs(900)
                    && state.as_deref() == Some(pending.nonce.as_str())
            })
            .unwrap_or(false);

        if matched {
            self.model.tech_ui.pending_auth_state = None;
            if let Some(st) = state {
                self.model.tech_ui.last_completed_auth = Some((st, token.clone(), Instant::now()));
            }
            self.model.pending_auth_token = None;
            let _ = self.tech_cmd_tx.send(TechCommand::CancelDesktopAuthPoll);
            let _ = self.cmd_tx.send(UiCommand::UpdateConfig(
                crate::config::ConfigPatch {
                    technician_token: Some(token),
                    ..Default::default()
                },
            ));
            self.model.set_toast("Signed in");
        } else if !from_poll {
            self.model.pending_auth_token = Some(token);
        } else {
            return;
        }

        self.model.tab = ActiveTab::Technician;
        self.model.show_settings = false;
        self.model.show_diagnostics = false;
        self.focus_main_window();
    }

    fn apply_parsed_launch(&mut self, parsed: ParsedLaunch, focus_if_idle: bool) -> bool {
        if parsed.takeover_quit {
            let _ = self.cmd_tx.send(UiCommand::Disconnect {
                notify_peer: false,
                reason: "Replaced by elevated instance".into(),
            });
            return false;
        }
        if let Some(tok) = parsed.auth_token {
            self.handle_desktop_auth_token(tok, parsed.auth_state, false);
            return false;
        }
        if let Some(join) = parsed.join {
            self.model.tab = ActiveTab::Guest;
            self.model.code_input = protocol::format_session_code(&join.code);
            self.model.pending_psk = join.psk.clone();
            self.focus_main_window();
            let _ = self.cmd_tx.send(UiCommand::Connect {
                code: join.code,
                psk: join.psk,
                auto_accept: parsed.auto_accept_handoff,
                server_override: parsed.server_override,
            });
            return true;
        }
        if focus_if_idle && !parsed.standby {
            self.focus_main_window();
        }
        false
    }

    fn can_forward_remote_keyboard(&self) -> bool {
        if !self.model.tech_ui.was_in_viewer
            || !self.model.tech_ui.interactive
            || self.model.tech_ui.tool_mode != crate::tech_ui::TechToolMode::Control
            || self.model.show_settings
            || self.model.show_diagnostics
            || self.model.show_legal_viewer
        {
            return false;
        }
        if self
            .main_win
            .as_ref()
            .is_some_and(|mw| mw.local_ui_wants_keyboard())
        {
            return false;
        }
        let tech_ready = {
            let st = self.tech_state.lock().expect("tech state lock");
            st.phase == crate::tech_session::TechSessionPhase::Active
                && st.permissions.remote_control
                && st.active_error.is_none()
        };
        if !tech_ready {
            return false;
        }
        let buf = self.tech_canvas.lock().expect("tech canvas lock");
        buf.has_keyframe && buf.width > 0 && buf.height > 0
    }

    fn flush_disconnect_and_exit(&self, event_loop: &ActiveEventLoop, reason: &str) {
        cleanup_ipc_beacon();
        let _ = self.tech_cmd_tx.send(TechCommand::LeaveViewer);
        let (ack_tx, ack_rx) = std::sync::mpsc::sync_channel(1);
        let _ = self.cmd_tx.send(UiCommand::ShutdownFlush {
            notify_peer: true,
            reason: reason.into(),
            ack: ack_tx,
        });
        let _ = ack_rx.recv_timeout(Duration::from_millis(350));
        event_loop.exit();
    }

    fn poll_clipboard_for_invite(&mut self, auto_connect_fresh: bool) {
        if !self.store.get().preferences.general.clipboard_invite_detect {
            return;
        }
        let mut seen = {
            let st = self.shared.lock().expect("state lock");
            if st.phase != SessionPhase::Idle {
                return;
            }
            st.last_seen_clipboard.clone()
        };

        let target_raw = check_clipboard_join(&mut seen);

        let (target_opt, is_fresh) = {
            let mut st = self.shared.lock().expect("state lock");
            st.last_seen_clipboard = seen;
            if st.phase != SessionPhase::Idle {
                return;
            }
            if let Some(target) = target_raw {
                if self.model.code_input.trim().is_empty() || auto_connect_fresh {
                    self.model.code_input = protocol::format_session_code(&target.code);
                    self.model.pending_psk = target.psk.clone();
                }
                let fresh = auto_connect_fresh
                    && target.is_protocol_link
                    && self.model.tab == ActiveTab::Guest
                    && self.store.get().technician_token.trim().is_empty()
                    && is_fresh_clipboard_invite(&target, session::now_ms());
                if fresh {
                    st.pending_clipboard_join = None;
                    (Some(target), true)
                } else {
                    st.pending_clipboard_join = Some(target.clone());
                    (Some(target), false)
                }
            } else {
                (None, false)
            }
        };

        let Some(target) = target_opt else {
            return;
        };

        if is_fresh {
            self.model.tab = ActiveTab::Guest;
            let _ = self.cmd_tx.send(UiCommand::Connect {
                code: target.code,
                psk: target.psk,
                auto_accept: false,
                server_override: None,
            });
        } else if let Some(mw) = &self.main_win {
            if mw.visible {
                mw.window.request_redraw();
            }
        }
    }
}

impl ApplicationHandler<AppEvent> for DeskBridgeApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        mac_open::install_open_handlers(self.proxy.clone());
        if self.main_win.is_none() {
            let (init_w, init_h) = if let Some(mon) = event_loop.primary_monitor() {
                let s = mon.scale_factor().max(1.0);
                let mon_w = mon.size().width as f64 / s;
                let mon_h = mon.size().height as f64 / s;
                (
                    (mon_w * 0.92).clamp(480.0, 980.0),
                    (mon_h * 0.85).clamp(360.0, 720.0),
                )
            } else {
                (980.0, 720.0)
            };
            let mut attrs = WindowAttributes::default()
                .with_title("DeskBridge — Remote Desktop Support")
                .with_inner_size(LogicalSize::new(init_w, init_h))
                .with_min_inner_size(LogicalSize::new(480.0, 360.0))
                .with_visible(!self.start_hidden);
            if let Some(ic) = load_window_icon() {
                attrs = attrs.with_window_icon(Some(ic));
            }
            let win = match event_loop.create_window(attrs) {
                Ok(w) => w,
                Err(e) => {
                    show_fatal_error_dialog(&AppError::by_code("DB-9001").with_technical(e.to_string()));
                    event_loop.exit();
                    return;
                }
            };
            let sw = match SoftwareSurfaceWindow::new(
                win,
                &event_loop.owned_display_handle(),
                !self.start_hidden,
                Some(self.proxy.clone()),
            ) {
                Ok(s) => s,
                Err(e) => {
                    show_fatal_error_dialog(&AppError::by_code("DB-9002").with_technical(e));
                    event_loop.exit();
                    return;
                }
            };
            self.main_win = Some(sw);
        }

        if self._tray.is_none() {
            let unattended = self.store.get().unattended_enabled;
            let holder = build_tray(self.proxy.clone(), unattended);
            let missing_icon = holder._tray.is_none();
            self._tray = Some(holder);
            if missing_icon {
                self.schedule_tray_retry();
            }
        }

        if !self.initial_applied {
            self.initial_applied = true;
            let joined_from_args = if let Some(parsed) = self.initial_parsed.take() {
                self.apply_parsed_launch(parsed, false)
            } else {
                false
            };
            if !self.start_hidden && !joined_from_args {
                self.poll_clipboard_for_invite(true);
                let cb_proxy = self.proxy.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(450)).await;
                    let _ = cb_proxy.send_event(AppEvent::CheckClipboard);
                });
            }
            if let Some(mw) = &self.main_win {
                if mw.visible {
                    mw.window.request_redraw();
                }
            }
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: AppEvent) {
        match event {
            AppEvent::StateChanged => {
                self.sync_hud_visibility(event_loop);
                self.sync_overlay_state();
                self.sync_tray_status();
                let (phase, has_mismatch, has_error) = {
                    let st = self.shared.lock().expect("state lock");
                    (st.phase, st.e2ee_mismatch.is_some(), st.active_error.is_some())
                };
                if (phase == SessionPhase::Consent && self.last_phase != SessionPhase::Consent)
                    || (has_mismatch && !self.had_e2ee_mismatch)
                    || (has_error && !self.had_active_error)
                {
                    self.focus_main_window();
                }
                self.last_phase = phase;
                self.had_e2ee_mismatch = has_mismatch;
                self.had_active_error = has_error;
                if let Some(mw) = &self.main_win {
                    if mw.visible {
                        mw.window.request_redraw();
                    }
                }
                if let Some(hw) = &self.hud_win {
                    if hw.visible {
                        hw.window.request_redraw();
                    }
                }
            }
            AppEvent::TechStateChanged | AppEvent::TechFrameReady => {
                if let Some(mw) = &self.main_win {
                    if mw.visible {
                        mw.window.request_redraw();
                    }
                }
            }
            AppEvent::RequestRepaint => {
                if let Some(mw) = &self.main_win {
                    if mw.visible {
                        mw.window.request_redraw();
                    }
                }
                if let Some(hw) = &self.hud_win {
                    if hw.visible {
                        hw.window.request_redraw();
                    }
                }
            }
            AppEvent::RemoteOverlay(ev) => {
                let disp = self.store.get().preferences.display;
                let allow = {
                    let st = self.shared.lock().expect("state lock");
                    st.phase == SessionPhase::Active && st.permissions.remote_control
                };
                if !allow || (!disp.show_remote_cursor && !disp.show_click_ripples) {
                    if let Some(ov) = &mut self.overlay {
                        ov.clear();
                    }
                    self.next_overlay_tick_at = None;
                    return;
                }
                let ov = self.overlay.get_or_insert_with(|| {
                    overlay::OverlayController::new(
                        disp.show_remote_cursor,
                        disp.show_click_ripples,
                    )
                });
                ov.set_prefs(disp.show_remote_cursor, disp.show_click_ripples);
                let next_delay = ov.apply(ev);
                self.next_overlay_tick_at = next_delay.map(|d| Instant::now() + d);
            }
            AppEvent::RetryTray => {
                let needs_retry = self
                    ._tray
                    .as_ref()
                    .map(|h| h._tray.is_none())
                    .unwrap_or(true);
                if needs_retry {
                    let (unattended, phase) = {
                        let st = self.shared.lock().expect("state lock");
                        (st.config.unattended_enabled, st.phase)
                    };
                    let mut holder = build_tray(self.proxy.clone(), unattended);
                    let next = tray_status_label(unattended, phase);
                    if holder.last_label != next {
                        holder.status_item.set_text(next);
                        holder.last_label = next.to_string();
                    }
                    let still_none = holder._tray.is_none();
                    self._tray = Some(holder);
                    if still_none {
                        self.schedule_tray_retry();
                    }
                }
            }
            AppEvent::ForwardArgs(args) => {
                let parsed = parse_launch_args(&args, false);
                if parsed.takeover_quit {
                    cleanup_ipc_beacon();
                    let (ack_tx, ack_rx) = std::sync::mpsc::sync_channel(1);
                    let _ = self.cmd_tx.send(UiCommand::ShutdownFlush {
                        notify_peer: false,
                        reason: "Replaced by elevated instance".into(),
                        ack: ack_tx,
                    });
                    let _ = ack_rx.recv_timeout(Duration::from_millis(250));
                    event_loop.exit();
                    return;
                }
                self.apply_parsed_launch(parsed, true);
            }
            AppEvent::DesktopAuthCompleted { token, state } => {
                self.handle_desktop_auth_token(token, Some(state), true);
            }
            AppEvent::DesktopAuthPollEnded { state } => {
                if let Some(pending) = self.model.tech_ui.pending_auth_state.as_mut() {
                    if pending.nonce == state {
                        pending.polling = false;
                    }
                }
            }
            AppEvent::CheckClipboard => {
                self.poll_clipboard_for_invite(true);
            }
            AppEvent::UnattendedJoin {
                code,
                psk,
                auto_accept,
            } => {
                self.model.tab = ActiveTab::Guest;
                self.model.code_input = protocol::format_session_code(&code);
                self.model.pending_psk = psk.clone();
                if !auto_accept {
                    self.focus_main_window();
                }
                let _ = self.cmd_tx.send(UiCommand::Connect {
                    code,
                    psk,
                    auto_accept,
                    server_override: None,
                });
            }
            AppEvent::TrayOpen => {
                self.focus_main_window();
            }
            AppEvent::TraySettings => {
                let cfg = self.store.get();
                self.model.open_settings(&cfg);
                self.focus_main_window();
            }
            AppEvent::TrayQuit => {
                self.flush_disconnect_and_exit(event_loop, "Application exited");
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        if self.main_win.as_ref().map(|w| w.id()) == Some(window_id) {
            match &event {
                WindowEvent::CloseRequested => {
                    let cfg_now = self.store.get();
                    let keep_in_tray =
                        cfg_now.unattended_enabled || cfg_now.preferences.general.close_to_tray;
                    let has_tray = self
                        ._tray
                        .as_ref()
                        .and_then(|t| t._tray.as_ref())
                        .is_some();
                    if keep_in_tray && has_tray {
                        if let Some(mw) = &mut self.main_win {
                            mw.set_visible(false);
                        }
                        return;
                    } else if cfg_now.unattended_enabled {
                        if let Some(mw) = &self.main_win {
                            mw.window.set_minimized(true);
                        }
                        return;
                    }
                    self.flush_disconnect_and_exit(event_loop, "Application closed");
                    return;
                }
                WindowEvent::Focused(true) => {
                    self.poll_clipboard_for_invite(true);
                }
                WindowEvent::Focused(false) => {
                    self.model.tech_ui.current_modifiers = crate::protocol::ModifiersState::default();
                    if self.model.tech_ui.was_in_viewer {
                        let disp_id = {
                            let st = self.tech_state.lock().expect("tech state lock");
                            (!st.active_display_id.is_empty()).then(|| st.active_display_id.clone())
                        };
                        crate::tech_ui::release_all_tech_inputs(
                            &mut self.model.tech_ui,
                            disp_id,
                            &self.tech_cmd_tx,
                        );
                    }
                }
                WindowEvent::ModifiersChanged(mods) => {
                    crate::tech_ui::update_tech_modifiers(
                        &mut self.model.tech_ui,
                        mods.state(),
                        &self.tech_cmd_tx,
                    );
                }
                WindowEvent::KeyboardInput {
                    event: key_ev,
                    is_synthetic,
                    ..
                } => {
                    let is_bare_f11 = matches!(
                        key_ev.physical_key,
                        winit::keyboard::PhysicalKey::Code(winit::keyboard::KeyCode::F11)
                    ) && !self.model.tech_ui.current_modifiers.ctrl
                        && !self.model.tech_ui.current_modifiers.alt
                        && !self.model.tech_ui.current_modifiers.shift
                        && !self.model.tech_ui.current_modifiers.meta;
                    if is_bare_f11
                        && self.model.tech_ui.was_in_viewer
                        && !self.model.show_settings
                        && !self.model.show_diagnostics
                        && !self.model.show_legal_viewer
                        && !self
                            .main_win
                            .as_ref()
                            .is_some_and(|w| w.local_ui_wants_keyboard())
                    {
                        if !*is_synthetic
                            && key_ev.state == winit::event::ElementState::Pressed
                            && !key_ev.repeat
                        {
                            self.model.tech_ui.is_fullscreen = !self.model.tech_ui.is_fullscreen;
                            if let Some(mw) = &self.main_win {
                                mw.window.set_fullscreen(
                                    self.model
                                        .tech_ui
                                        .is_fullscreen
                                        .then_some(winit::window::Fullscreen::Borderless(None)),
                                );
                                mw.window.request_redraw();
                            }
                        }
                        return;
                    }
                    if self.can_forward_remote_keyboard() {
                        crate::tech_ui::handle_winit_keyboard_event(
                            &mut self.model.tech_ui,
                            key_ev,
                            *is_synthetic,
                            &self.tech_cmd_tx,
                        );
                        return;
                    } else if !self.model.tech_ui.pressed_keys.is_empty() {
                        crate::tech_ui::release_all_tech_keys(
                            &mut self.model.tech_ui,
                            &self.tech_cmd_tx,
                        );
                    }
                }
                WindowEvent::Ime(ime) => {
                    if self.can_forward_remote_keyboard() {
                        if let winit::event::Ime::Commit(txt) = ime {
                            crate::tech_ui::handle_winit_ime_commit(
                                &self.model.tech_ui,
                                txt,
                                &self.tech_cmd_tx,
                            );
                        }
                        return;
                    }
                }
                WindowEvent::RedrawRequested => {
                    let mut effect = None;
                    let mut delay = Duration::MAX;
                    if let Some(mw) = &mut self.main_win {
                        delay = mw.draw_with_video(Some(&self.tech_canvas), |ui| {
                            let (eff, blit) = self.model.render_main(
                                ui,
                                &self.shared,
                                &self.cmd_tx,
                                &self.tech_state,
                                &self.tech_canvas,
                                &self.tech_cmd_tx,
                                &self.proxy,
                            );
                            effect = eff;
                            blit
                        });
                        if let Some(bmp) = self.model.tech_ui.active_custom_cursor.as_ref() {
                            mw.apply_custom_cursor(event_loop, bmp);
                        } else {
                            mw.clear_custom_cursor();
                        }
                    }
                    if !self.model.tech_ui.pressed_keys.is_empty()
                        && !self.can_forward_remote_keyboard()
                    {
                        crate::tech_ui::release_all_tech_keys(
                            &mut self.model.tech_ui,
                            &self.tech_cmd_tx,
                        );
                    }
                    self.note_repaint_delay(delay);
                    if let Some(mw) = &self.main_win {
                        match effect {
                            Some(UiSideEffect::ToggleFullscreen(fs)) => {
                                mw.window.set_fullscreen(
                                    fs.then_some(winit::window::Fullscreen::Borderless(None)),
                                );
                            }
                            Some(UiSideEffect::ExpandForViewer) => {
                                if mw.window.fullscreen().is_none() && !mw.window.is_maximized() {
                                    let s = mw.window.scale_factor().max(1.0);
                                    let cur_phys = mw.window.inner_size();
                                    let cur_w = cur_phys.width as f64 / s;
                                    let cur_h = cur_phys.height as f64 / s;
                                    let (cap_w, cap_h) = if let Some(mon) = mw
                                        .window
                                        .current_monitor()
                                        .or_else(|| event_loop.primary_monitor())
                                    {
                                        let ms = mon.scale_factor().max(1.0);
                                        (
                                            (mon.size().width as f64 / ms * 0.92).max(980.0),
                                            (mon.size().height as f64 / ms * 0.92).max(720.0),
                                        )
                                    } else {
                                        (1360.0, 860.0)
                                    };
                                    let target_w = 1360.0_f64.min(cap_w).max(cur_w);
                                    let target_h = 860.0_f64.min(cap_h).max(cur_h);
                                    if target_w > cur_w + 1.0 || target_h > cur_h + 1.0 {
                                        let _ = mw
                                            .window
                                            .request_inner_size(LogicalSize::new(target_w, target_h));
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    return;
                }
                _ => {}
            }

            if let Some(mw) = &mut self.main_win {
                let wants_redraw = mw.handle_window_event(&event) && mw.visible;
                if wants_redraw {
                    if matches!(&event, WindowEvent::CursorMoved { .. })
                        && self.model.tech_ui.was_in_viewer
                    {
                        let elapsed = self.last_cursor_redraw.elapsed();
                        if elapsed >= Duration::from_millis(8) {
                            self.last_cursor_redraw = Instant::now();
                            mw.window.request_redraw();
                        } else {
                            self.note_repaint_delay(Duration::from_millis(8) - elapsed);
                        }
                    } else {
                        mw.window.request_redraw();
                    }
                }
            }
            return;
        }

        if self.hud_win.as_ref().map(|w| w.id()) == Some(window_id) {
            if let WindowEvent::RedrawRequested = event {
                let mut effect = None;
                let mut delay = Duration::MAX;
                if let Some(hw) = &mut self.hud_win {
                    delay = hw.draw(|ui| {
                        effect = render_hud_ui(ui, &self.shared, &self.cmd_tx);
                    });
                }
                self.note_repaint_delay(delay);
                match effect {
                    Some(UiSideEffect::FocusMain) => {
                        self.focus_main_window();
                    }
                    Some(UiSideEffect::DragHud) => {
                        if let Some(hw) = &self.hud_win {
                            let _ = hw.window.drag_window();
                            let s = hw.window.scale_factor();
                            let win_w = (490.0 * s).round() as i32;
                            let win_h = (52.0 * s).round() as i32;
                            if let Ok(pos) = hw.window.outer_position() {
                                let clamped = clamp_pos_to_monitors(event_loop, pos.x, pos.y, win_w, win_h);
                                if clamped.x != pos.x || clamped.y != pos.y {
                                    hw.window.set_outer_position(clamped);
                                }
                            }
                        }
                    }
                    Some(UiSideEffect::ToggleFullscreen(_))
                    | Some(UiSideEffect::ExpandForViewer)
                    | None => {}
                }
                return;
            }
            if let Some(hw) = &mut self.hud_win {
                if hw.handle_window_event(&event) && hw.visible {
                    hw.window.request_redraw();
                }
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        if let Some(ov_deadline) = self.next_overlay_tick_at {
            if now >= ov_deadline {
                if let Some(ov) = &mut self.overlay {
                    self.next_overlay_tick_at = ov.tick().map(|d| now + d);
                } else {
                    self.next_overlay_tick_at = None;
                }
            }
        }
        if let Some(deadline) = self.next_repaint_at {
            if now >= deadline {
                self.next_repaint_at = None;
                if let Some(mw) = &self.main_win {
                    if mw.visible {
                        mw.window.request_redraw();
                    }
                }
                if let Some(hw) = &self.hud_win {
                    if hw.visible {
                        hw.window.request_redraw();
                    }
                }
            }
        }
        let next_wakeup = match (self.next_repaint_at, self.next_overlay_tick_at) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        if let Some(deadline) = next_wakeup {
            event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }
}

fn main() {
    std::panic::set_hook(Box::new(|info| {
        let loc = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_else(|| "unknown".into());
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(|s| s.as_str()))
            .unwrap_or("Unexpected runtime panic");
        let err = AppError::by_code("DB-9004").with_technical(format!("{msg} (at {loc})"));
        let _ = write_crash_log(&err);
        show_fatal_error_dialog(&err);
    }));

    #[cfg(target_os = "windows")]
    win_capture::enable_per_monitor_dpi_awareness();

    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();

    let args: Vec<String> = env::args().collect();
    let initial_parsed = parse_launch_args(&args, true);
    if let Some(dir) = &initial_parsed.data_dir_override {
        env::set_var("DESKBRIDGE_DATA_DIR", dir);
    }

    if initial_parsed.run_service {
        std::process::exit(win_service::run_service_dispatcher());
    }
    if initial_parsed.install_service {
        std::process::exit(win_service::run_install_service_cli(
            initial_parsed.seed_pipe.as_deref(),
        ));
    }
    if initial_parsed.uninstall_service {
        std::process::exit(win_service::run_uninstall_service_cli());
    }
    if initial_parsed.sync_service_config {
        std::process::exit(win_service::run_sync_service_config_cli(
            initial_parsed.seed_pipe.as_deref(),
        ));
    }
    if initial_parsed.upgrade_to_service {
        std::process::exit(win_service::run_upgrade_to_service_cli(
            initial_parsed.handoff_pipe.as_deref(),
        ));
    }
    if initial_parsed.run_session_agent {
        std::process::exit(run_session_agent());
    }

    if initial_parsed.takeover {
        if try_forward_to_existing_instance(&["--takeover-quit".to_string()]) {
            wait_for_ipc_shutdown(2500);
        }
    } else if try_forward_to_existing_instance(&args) {
        return;
    }

    register_windows_associations();

    let store = Arc::new(ConfigStore::new(default_config_path()));
    let cfg = store.get();
    if win_service::is_service_running() {
        sync_login_item(false);
    } else {
        sync_login_item(cfg.unattended_enabled);
    }

    let start_hidden = initial_parsed.standby && cfg.unattended_enabled;

    let input = Arc::new(InputController::new());
    let capture = Arc::new(CaptureManager::default());
    let files = Arc::new(FileService::default());

    let perms = input.check_permissions();
    let displays = list_displays();
    let shared = Arc::new(Mutex::new(SharedState::new(cfg.clone(), perms, displays)));

    let event_loop = match EventLoop::<AppEvent>::with_user_event().build() {
        Ok(el) => el,
        Err(e) => {
            show_fatal_error_dialog(&AppError::by_code("DB-9001").with_technical(e.to_string()));
            std::process::exit(1);
        }
    };
    let proxy = event_loop.create_proxy();
    mac_open::install_open_handlers(proxy.clone());

    {
        let ipc_proxy = proxy.clone();
        start_single_instance_listener(move |fwd_args| {
            let _ = ipc_proxy.send_event(AppEvent::ForwardArgs(fwd_args));
        });
    }

    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            show_fatal_error_dialog(&AppError::by_code("DB-9003").with_technical(e.to_string()));
            std::process::exit(1);
        }
    };
    let _guard = rt.enter();

    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    let backend_ctx = Arc::new(BackendContext {
        store: Arc::clone(&store),
        state: Arc::clone(&shared),
        proxy: Some(proxy.clone()),
        status_notify: None,
        is_service_agent: false,
        cmd_tx: cmd_tx.clone(),
        input: Arc::clone(&input),
        capture: Arc::clone(&capture),
        files: Arc::clone(&files),
        jobs: Arc::new(JobManager::new()),
        active_session_id: AtomicU64::new(0),
    });
    spawn_backend(backend_ctx, cmd_rx);

    let tech_state = Arc::new(Mutex::new(TechState::default()));
    let tech_canvas = Arc::new(Mutex::new(TechCanvasBuffer::default()));
    let (tech_cmd_tx, tech_cmd_rx) = mpsc::unbounded_channel();
    let tech_ctx = Arc::new(TechBackendContext {
        store: Arc::clone(&store),
        state: Arc::clone(&tech_state),
        canvas: Arc::clone(&tech_canvas),
        proxy: Some(proxy.clone()),
        cmd_tx: tech_cmd_tx.clone(),
        active_viewer_id: AtomicU64::new(0),
    });
    spawn_tech_backend(tech_ctx, tech_cmd_rx);

    let mut app = DeskBridgeApp {
        store,
        shared,
        cmd_tx,
        tech_state,
        tech_canvas,
        tech_cmd_tx,
        proxy,
        model: UiModel::new(cfg),
        main_win: None,
        hud_win: None,
        overlay: None,
        _tray: None,
        tray_retries: 0,
        start_hidden,
        initial_parsed: Some(initial_parsed),
        initial_applied: false,
        last_phase: SessionPhase::Idle,
        had_e2ee_mismatch: false,
        had_active_error: false,
        next_repaint_at: None,
        last_cursor_redraw: Instant::now() - Duration::from_secs(1),
        next_overlay_tick_at: None,
    };

    let _ = event_loop.run_app(&mut app);
}

fn run_session_agent() -> i32 {
    #[cfg(target_os = "windows")]
    win_capture::enable_per_monitor_dpi_awareness();

    let store = Arc::new(ConfigStore::new_machine(crate::config::machine_config_path()));
    let cfg = store.get();

    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(_) => return 1,
    };
    let _guard = rt.enter();

    let input = Arc::new(InputController::new());
    let capture = Arc::new(CaptureManager::default());
    let files = Arc::new(FileService::default());
    let perms = input.check_permissions();
    let displays = list_displays();
    let shared = Arc::new(Mutex::new(SharedState::new(cfg, perms, displays)));
    let status_notify = Arc::new(tokio::sync::Notify::new());
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();

    let backend_ctx = Arc::new(BackendContext {
        store: Arc::clone(&store),
        state: Arc::clone(&shared),
        proxy: None,
        status_notify: Some(Arc::clone(&status_notify)),
        is_service_agent: true,
        cmd_tx: cmd_tx.clone(),
        input,
        capture,
        files,
        jobs: Arc::new(JobManager::new()),
        active_session_id: AtomicU64::new(0),
    });
    spawn_backend(backend_ctx, cmd_rx);

    #[cfg(target_os = "windows")]
    {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct AgentJoinReq {
            code: String,
            psk: Option<String>,
            server_url: Option<String>,
        }
        let ipc_cmd_tx = cmd_tx;
        win_service::start_session_agent_ipc_listener(move |json| {
            if let Ok(req) = serde_json::from_str::<AgentJoinReq>(&json) {
                let _ = ipc_cmd_tx.send(UiCommand::ServiceHandoffJoin {
                    code: req.code,
                    psk: req.psk,
                    server_override: req.server_url,
                });
            }
        });
    }

    rt.block_on(async move {
        loop {
            let (device_id, online, phase) = {
                let st = shared.lock().expect("state lock");
                (
                    st.config.device_id.clone(),
                    st.unattended_online,
                    format!("{:?}", st.phase),
                )
            };
            let active_desktop = {
                #[cfg(target_os = "windows")]
                {
                    win_capture::active_input_desktop_name().unwrap_or_else(|| "Unknown".into())
                }
                #[cfg(not(target_os = "windows"))]
                {
                    "Default".into()
                }
            };
            crate::config::write_service_status(&crate::config::ServiceStatusSnapshot {
                device_id,
                online,
                active_phase: phase,
                console_session_id: win_service::active_console_session_id(),
                active_desktop,
                version: env!("CARGO_PKG_VERSION").to_string(),
                updated_at_ms: crate::session::now_ms(),
            });
            tokio::select! {
                _ = status_notify.notified() => {}
                _ = tokio::time::sleep(Duration::from_secs(2)) => {}
            }
        }
    });
    0
}
