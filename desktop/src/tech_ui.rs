use crate::config::ConfigPatch;
use crate::errors::{format_diagnostic_report, AppError, ErrorRecoveryAction, ErrorSeverity};
use crate::p2p::TransportPath;
use crate::protocol::{
    format_session_code, AnnotationPoint, AnnotationStroke, ModifiersState, WireMessage,
};
use crate::session::{now_ms, SharedState, UiCommand};
use crate::tech_console_tabs;
use crate::tech_mcp::AiCopilotMode;
use crate::tech_session::{TechCanvasBuffer, TechCommand, TechSessionPhase, TechState};
use crate::ui::{
    badge, card_frame, primary_btn, secondary_btn, status_badge, step_pill, DirectBlitRect,
    AMBER, AMBER_SOFT, AMBER_TEXT, BG_CARD, BG_CONTROL, BG_INSET, BORDER_SUBTLE, EMERALD,
    EMERALD_SOFT, EMERALD_TEXT, INDIGO, RED, RED_SOFT, RED_TEXT, SKY, TEXT_MUTED, TEXT_PRIMARY,
    TEXT_SECONDARY,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64URL, Engine as _};
use egui::{
    Align, Color32, CornerRadius, FontId, Key, PointerButton, Pos2, Rect, RichText, Stroke, Vec2,
};
use rand::RngCore;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TechConsoleTab {
    Sessions,
    Devices,
    AiMcp,
    TurnSettings,
    Admin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TechSidePanel {
    Chat,
    Files,
    Terminal,
    SysInfo,
    Ai,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TechViewMode {
    Fit,
    Actual,
    Zoom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TechToolMode {
    Control,
    Laser,
    Pen,
    Arrow,
    Rect,
}

#[derive(Debug, Clone)]
pub struct PendingDesktopAuth {
    pub nonce: String,
    pub created_at: Instant,
    pub polling: bool,
}

pub fn build_desktop_auth_pkce() -> (String, String, String) {
    let nonce = crate::legal::generate_nonce_hex();
    let mut verifier_bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut verifier_bytes);
    let verifier = B64URL.encode(verifier_bytes);
    let challenge = B64URL.encode(Sha256::digest(verifier.as_bytes()));
    (nonce, verifier, challenge)
}

pub fn start_browser_sign_in(
    state: &mut TechUiState,
    tech_tx: &mpsc::UnboundedSender<TechCommand>,
    base_url: &str,
    login_path: &str,
) {
    let (nonce, verifier, challenge) = build_desktop_auth_pkce();
    state.pending_auth_state = Some(PendingDesktopAuth {
        nonce: nonce.clone(),
        created_at: Instant::now(),
        polling: true,
    });
    let _ = tech_tx.send(TechCommand::StartDesktopAuthPoll {
        server_url: base_url.to_string(),
        state: nonce.clone(),
        verifier,
    });
    let auth_url = format!(
        "{base_url}{login_path}?desktop=1&desktop_state={nonce}&desktop_challenge={challenge}"
    );
    let _ = open::that(&auth_url);
}

pub struct TechUiState {
    pub console_tab: TechConsoleTab,
    pub last_seen_token: Option<String>,
    pub pending_auth_state: Option<PendingDesktopAuth>,
    pub last_completed_auth: Option<(String, String, Instant)>,
    pub last_sessions_poll: Instant,
    pub was_in_viewer: bool,
    pub is_fullscreen: bool,
    pub show_token_paste: bool,
    pub token_paste_draft: String,
    pub session_note_draft: String,
    pub open_code_draft: String,
    pub create_use_security_key: bool,
    pub security_key_init_done: bool,
    pub history_search_draft: String,
    pub device_search_draft: String,
    pub manual_device_id_draft: String,
    pub manual_passcode_draft: String,
    pub device_passcodes: HashMap<String, String>,

    // AI & MCP tab state
    pub mcp_client_tab: String,
    pub oauth_preset_draft: String,
    pub oauth_app_name_draft: String,
    pub oauth_custom_redirect_draft: String,
    pub new_token_name_draft: String,

    // Admin tab state
    pub admin_tech_email_draft: String,
    pub admin_tech_note_draft: String,

    // Live viewer state
    pub interactive: bool,
    pub view_mode: TechViewMode,
    pub zoom_pct: u32,
    pub tool_mode: TechToolMode,
    pub annotation_color: String,
    pub active_stroke_points: Vec<AnnotationPoint>,
    pub show_uac_creds: bool,
    pub uac_username_draft: String,
    pub uac_password_draft: String,
    pub pending_power_confirm: Option<(String, String)>,
    pub side_panel: Option<TechSidePanel>,
    pub chat_draft: String,
    pub mkdir_draft: String,
    pub upload_path_draft: String,
    pub term_cmd_draft: String,
    pub term_shell: String,
    pub transport_relay_only: bool,
    pub show_error_details: bool,

    // Input state tracking
    pub last_mouse_move: Instant,
    pub last_mouse_norm: Option<(f64, f64)>,
    pub pending_mouse_norm: Option<(f64, f64)>,
    pub last_click_info: Option<(PointerButton, Instant, Pos2, u32)>,
    pub pressed_mouse_buttons: Vec<PointerButton>,
    pub pressed_keys: HashSet<(String, String)>,
    pub native_cursor_sent: Option<bool>,
    pub active_custom_cursor: Option<crate::protocol::CursorBitmap>,
}

impl Default for TechUiState {
    fn default() -> Self {
        Self {
            console_tab: TechConsoleTab::Sessions,
            last_seen_token: None,
            pending_auth_state: None,
            last_completed_auth: None,
            last_sessions_poll: Instant::now() - Duration::from_secs(10),
            was_in_viewer: false,
            is_fullscreen: false,
            show_token_paste: false,
            token_paste_draft: String::new(),
            session_note_draft: String::new(),
            open_code_draft: String::new(),
            create_use_security_key: true,
            security_key_init_done: false,
            history_search_draft: String::new(),
            device_search_draft: String::new(),
            manual_device_id_draft: String::new(),
            manual_passcode_draft: String::new(),
            device_passcodes: HashMap::new(),
            mcp_client_tab: "chatgpt".into(),
            oauth_preset_draft: "all_web".into(),
            oauth_app_name_draft: String::new(),
            oauth_custom_redirect_draft: String::new(),
            new_token_name_draft: "Headless CLI".into(),
            admin_tech_email_draft: String::new(),
            admin_tech_note_draft: String::new(),
            interactive: true,
            view_mode: TechViewMode::Fit,
            zoom_pct: 100,
            tool_mode: TechToolMode::Control,
            annotation_color: "#ef4444".into(),
            active_stroke_points: Vec::new(),
            show_uac_creds: false,
            uac_username_draft: String::new(),
            uac_password_draft: String::new(),
            pending_power_confirm: None,
            side_panel: None,
            chat_draft: String::new(),
            mkdir_draft: String::new(),
            upload_path_draft: String::new(),
            term_cmd_draft: String::new(),
            term_shell: "auto".into(),
            transport_relay_only: false,
            show_error_details: false,
            last_mouse_move: Instant::now() - Duration::from_secs(1),
            last_mouse_norm: None,
            pending_mouse_norm: None,
            last_click_info: None,
            pressed_mouse_buttons: Vec::new(),
            pressed_keys: HashSet::new(),
            native_cursor_sent: None,
            active_custom_cursor: None,
        }
    }
}

pub fn map_remote_cursor_icon(kind: &str) -> egui::CursorIcon {
    match kind {
        "text" => egui::CursorIcon::Text,
        "pointer" => egui::CursorIcon::PointingHand,
        "ew-resize" => egui::CursorIcon::ResizeHorizontal,
        "ns-resize" => egui::CursorIcon::ResizeVertical,
        "nwse-resize" => egui::CursorIcon::ResizeNwSe,
        "nesw-resize" => egui::CursorIcon::ResizeNeSw,
        "move" => egui::CursorIcon::Move,
        "crosshair" => egui::CursorIcon::Crosshair,
        "wait" => egui::CursorIcon::Wait,
        "progress" => egui::CursorIcon::Progress,
        "not-allowed" => egui::CursorIcon::NotAllowed,
        "help" => egui::CursorIcon::Help,
        "grab" => egui::CursorIcon::Grab,
        "grabbing" => egui::CursorIcon::Grabbing,
        "col-resize" => egui::CursorIcon::ResizeColumn,
        "row-resize" => egui::CursorIcon::ResizeRow,
        "none" => egui::CursorIcon::None,
        _ => egui::CursorIcon::Default,
    }
}

pub fn release_all_tech_inputs(
    state: &mut TechUiState,
    disp_id: Option<String>,
    tech_tx: &mpsc::UnboundedSender<TechCommand>,
) {
    state.pending_mouse_norm = None;
    state.last_click_info = None;
    if !state.pressed_mouse_buttons.is_empty() {
        let (x, y) = state.last_mouse_norm.unwrap_or((0.5, 0.5));
        let buttons: Vec<PointerButton> = state.pressed_mouse_buttons.drain(..).collect();
        for button in buttons {
            let btn_name = match button {
                PointerButton::Primary => "left",
                PointerButton::Secondary => "right",
                PointerButton::Middle => "middle",
                PointerButton::Extra1 => "back",
                PointerButton::Extra2 => "forward",
            };
            let _ = tech_tx.send(TechCommand::SendWire(WireMessage::MouseUp {
                x,
                y,
                button: btn_name.into(),
                display_id: disp_id.clone(),
            }));
        }
    }
    if !state.pressed_keys.is_empty() {
        let keys: Vec<(String, String)> = state.pressed_keys.drain().collect();
        for (code, key) in keys {
            let _ = tech_tx.send(TechCommand::SendWire(WireMessage::KeyUp {
                code,
                key,
                modifiers: ModifiersState {
                    ctrl: false,
                    alt: false,
                    shift: false,
                    meta: false,
                },
            }));
        }
    }
}

/// Maps `egui::Key` to `(dom_code, dom_key)` strings accepted by `desktop/src/input.rs`.
pub fn egui_key_to_dom(key: Key) -> Option<(&'static str, &'static str)> {
    Some(match key {
        Key::A => ("KeyA", "a"),
        Key::B => ("KeyB", "b"),
        Key::C => ("KeyC", "c"),
        Key::D => ("KeyD", "d"),
        Key::E => ("KeyE", "e"),
        Key::F => ("KeyF", "f"),
        Key::G => ("KeyG", "g"),
        Key::H => ("KeyH", "h"),
        Key::I => ("KeyI", "i"),
        Key::J => ("KeyJ", "j"),
        Key::K => ("KeyK", "k"),
        Key::L => ("KeyL", "l"),
        Key::M => ("KeyM", "m"),
        Key::N => ("KeyN", "n"),
        Key::O => ("KeyO", "o"),
        Key::P => ("KeyP", "p"),
        Key::Q => ("KeyQ", "q"),
        Key::R => ("KeyR", "r"),
        Key::S => ("KeyS", "s"),
        Key::T => ("KeyT", "t"),
        Key::U => ("KeyU", "u"),
        Key::V => ("KeyV", "v"),
        Key::W => ("KeyW", "w"),
        Key::X => ("KeyX", "x"),
        Key::Y => ("KeyY", "y"),
        Key::Z => ("KeyZ", "z"),
        Key::Num0 => ("Digit0", "0"),
        Key::Num1 => ("Digit1", "1"),
        Key::Num2 => ("Digit2", "2"),
        Key::Num3 => ("Digit3", "3"),
        Key::Num4 => ("Digit4", "4"),
        Key::Num5 => ("Digit5", "5"),
        Key::Num6 => ("Digit6", "6"),
        Key::Num7 => ("Digit7", "7"),
        Key::Num8 => ("Digit8", "8"),
        Key::Num9 => ("Digit9", "9"),
        Key::F1 => ("F1", "F1"),
        Key::F2 => ("F2", "F2"),
        Key::F3 => ("F3", "F3"),
        Key::F4 => ("F4", "F4"),
        Key::F5 => ("F5", "F5"),
        Key::F6 => ("F6", "F6"),
        Key::F7 => ("F7", "F7"),
        Key::F8 => ("F8", "F8"),
        Key::F9 => ("F9", "F9"),
        Key::F10 => ("F10", "F10"),
        Key::F11 => ("F11", "F11"),
        Key::F12 => ("F12", "F12"),
        Key::Enter => ("Enter", "Enter"),
        Key::Tab => ("Tab", "Tab"),
        Key::Backspace => ("Backspace", "Backspace"),
        Key::Escape => ("Escape", "Escape"),
        Key::Space => ("Space", " "),
        Key::ArrowUp => ("ArrowUp", "ArrowUp"),
        Key::ArrowDown => ("ArrowDown", "ArrowDown"),
        Key::ArrowLeft => ("ArrowLeft", "ArrowLeft"),
        Key::ArrowRight => ("ArrowRight", "ArrowRight"),
        Key::Home => ("Home", "Home"),
        Key::End => ("End", "End"),
        Key::PageUp => ("PageUp", "PageUp"),
        Key::PageDown => ("PageDown", "PageDown"),
        Key::Insert => ("Insert", "Insert"),
        Key::Delete => ("Delete", "Delete"),
        Key::Minus => ("Minus", "-"),
        Key::Equals => ("Equal", "="),
        Key::OpenBracket => ("BracketLeft", "["),
        Key::CloseBracket => ("BracketRight", "]"),
        Key::Backslash => ("Backslash", "\\"),
        Key::Semicolon => ("Semicolon", ";"),
        Key::Quote => ("Quote", "'"),
        Key::Comma => ("Comma", ","),
        Key::Period => ("Period", "."),
        Key::Slash => ("Slash", "/"),
        Key::Backtick => ("Backquote", "`"),
        _ => return None,
    })
}

fn modifiers_from_egui(m: &egui::Modifiers) -> ModifiersState {
    ModifiersState {
        ctrl: m.ctrl,
        alt: m.alt,
        shift: m.shift,
        meta: m.mac_cmd || m.command && !m.ctrl,
    }
}

pub fn render_technician_console(
    state: &mut TechUiState,
    ui: &mut egui::Ui,
    snap: &SharedState,
    tech_snap: &TechState,
    cmd_tx: &mpsc::UnboundedSender<UiCommand>,
    tech_tx: &mpsc::UnboundedSender<TechCommand>,
    pending_auth_token: &mut Option<String>,
    server_url_draft: &mut String,
    shared: &Arc<Mutex<SharedState>>,
    toast_fn: &mut dyn FnMut(&str),
    open_legal_modal: &mut bool,
) {
    let base_url = snap.config.server_url.trim_end_matches('/');

    if let Some(tok) = pending_auth_token.clone() {
        card_frame(ui, EMERALD_SOFT, EMERALD, |ui| {
            ui.label(
                RichText::new("Confirm DeskBridge Sign-In")
                    .font(FontId::proportional(16.0))
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(
                    RichText::new("A Sign-In token was received. Confirm to sign into the native Technician Console & auto-enroll this device.")
                        .color(TEXT_SECONDARY),
                )
                .wrap(),
            );
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if primary_btn(ui, "Confirm Sign-In", EMERALD).clicked() {
                    let _ = tech_tx.send(TechCommand::CancelDesktopAuthPoll);
                    state.pending_auth_state = None;
                    let _ = cmd_tx.send(UiCommand::UpdateConfig(ConfigPatch {
                        technician_token: Some(tok),
                        ..Default::default()
                    }));
                    *pending_auth_token = None;
                    toast_fn("Signed in");
                }
                if secondary_btn(ui, "Dismiss").clicked() {
                    *pending_auth_token = None;
                }
            });
        });
        ui.add_space(12.0);
    }

    if state.last_seen_token.as_deref() != Some(snap.config.technician_token.as_str()) {
        state.last_seen_token = Some(snap.config.technician_token.clone());
        let _ = tech_tx.send(TechCommand::RefreshAccount);
    }

    if !snap.config.technician_token.is_empty()
        && tech_snap.phase == TechSessionPhase::Idle
        && tech_snap.sessions.iter().any(|s| s.status != "ended")
    {
        if state.last_sessions_poll.elapsed() >= Duration::from_secs(4) {
            state.last_sessions_poll = Instant::now();
            let _ = tech_tx.send(TechCommand::RefreshSessions);
        }
        ui.ctx().request_repaint_after(Duration::from_secs(4));
    }

    if let Some(banner) = &tech_snap.status_banner {
        card_frame(ui, BG_INSET, SKY, |ui| {
            ui.add(egui::Label::new(RichText::new(banner).size(13.0).color(TEXT_PRIMARY)).wrap());
        });
        ui.add_space(10.0);
    }

    // Signed out card
    if snap.config.technician_token.is_empty() {
        card_frame(ui, BG_CARD, BORDER_SUBTLE, |ui| {
            ui.label(
                RichText::new("Technician Console (Native Desktop)")
                    .font(FontId::proportional(18.5))
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(
                    RichText::new("Sign in or create a dedicated DeskBridge Account — or sign in with Apple, Google, or Microsoft — to create support sessions, wake unattended computers, and view & control remote desktops directly inside DeskBridge.")
                        .color(TEXT_MUTED),
                )
                .wrap(),
            );
            ui.add_space(14.0);
            ui.horizontal_wrapped(|ui| {
                for (label, login_path, color) in [
                    ("Sign in / Create Account", "/login/account", EMERALD),
                    ("Sign in with Apple", "/login/apple", Color32::from_rgb(30, 34, 42)),
                    ("Sign in with Google", "/login", INDIGO),
                    ("Sign in with Microsoft", "/login/microsoft", SKY),
                ] {
                    if primary_btn(ui, label, color).clicked() {
                        start_browser_sign_in(state, tech_tx, base_url, login_path);
                    }
                }
                let console_url = format!("{base_url}/console");
                if secondary_btn(ui, "Web Console (Optional)").clicked() {
                    let _ = open::that(&console_url);
                }
                if secondary_btn(
                    ui,
                    if state.show_token_paste {
                        "Hide Manual Token"
                    } else {
                        "Paste Sign-In Token"
                    },
                )
                .clicked()
                {
                    state.show_token_paste = !state.show_token_paste;
                }
            });

            if let Some((created_at, polling)) = state
                .pending_auth_state
                .as_ref()
                .map(|p| (p.created_at, p.polling))
            {
                if created_at.elapsed() < Duration::from_secs(900) {
                    ui.add_space(10.0);
                    let mut cancel_clicked = false;
                    ui.horizontal_wrapped(|ui| {
                        if polling {
                            ui.spinner();
                        }
                        ui.label(
                            RichText::new("Finish signing in inside your browser — DeskBridge will refresh automatically.")
                                .size(12.5)
                                .color(TEXT_SECONDARY),
                        );
                        if secondary_btn(ui, "Cancel").clicked() {
                            cancel_clicked = true;
                        }
                    });
                    if cancel_clicked {
                        state.pending_auth_state = None;
                        let _ = tech_tx.send(TechCommand::CancelDesktopAuthPoll);
                    }
                } else {
                    state.pending_auth_state = None;
                }
            }

            if state.show_token_paste {
                ui.add_space(10.0);
                ui.label(
                    RichText::new("If browser deep-link deskbridge://auth didn't return automatically, paste the token from the sign-in page:")
                        .size(12.0)
                        .color(TEXT_MUTED),
                );
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut state.token_paste_draft)
                            .password(true)
                            .desired_width(340.0)
                            .hint_text("Paste technician token"),
                    );
                    if primary_btn(ui, "Save Token", EMERALD).clicked() {
                        let tok = state.token_paste_draft.trim().to_string();
                        if !tok.is_empty() {
                            let _ = tech_tx.send(TechCommand::CancelDesktopAuthPoll);
                            state.pending_auth_state = None;
                            let _ = cmd_tx.send(UiCommand::UpdateConfig(ConfigPatch {
                                technician_token: Some(tok),
                                ..Default::default()
                            }));
                            state.token_paste_draft.clear();
                            state.show_token_paste = false;
                            toast_fn("Technician token saved");
                        }
                    }
                });
            }
        });
    } else {
        // Account bar
        card_frame(ui, BG_CARD, BORDER_SUBTLE, |ui| {
            ui.horizontal_wrapped(|ui| {
                if let Some(prof) = &tech_snap.profile {
                    ui.label(
                        RichText::new(&prof.name)
                            .font(FontId::proportional(17.0))
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.label(RichText::new(format!("({})", prof.email)).size(13.0).color(TEXT_MUTED));
                } else if tech_snap.loading_account {
                    ui.spinner();
                    ui.label(RichText::new("Loading account...").color(TEXT_SECONDARY));
                } else {
                    ui.label(RichText::new("Signed In").strong().color(TEXT_PRIMARY));
                }

                if tech_snap.relay_status.as_ref().is_some_and(|rs| rs.is_admin) {
                    badge(ui, "Admin", AMBER_SOFT, AMBER_TEXT);
                }
            });
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        !tech_snap.loading_account,
                        egui::Button::new(RichText::new("Refresh").size(13.0).color(TEXT_PRIMARY))
                            .fill(BG_CONTROL)
                            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                            .corner_radius(CornerRadius::same(8))
                            .min_size(Vec2::new(0.0, 32.0)),
                    )
                    .clicked()
                {
                    let _ = tech_tx.send(TechCommand::RefreshAccount);
                }
                if secondary_btn(ui, "Web Console").clicked() {
                    let _ = open::that(format!("{base_url}/console"));
                }
                if secondary_btn(ui, "Sign Out").clicked() {
                    let _ = tech_tx.send(TechCommand::CancelDesktopAuthPoll);
                    state.pending_auth_state = None;
                    state.last_completed_auth = None;
                    let _ = cmd_tx.send(UiCommand::UpdateConfig(ConfigPatch {
                        technician_token: Some(String::new()),
                        ..Default::default()
                    }));
                    toast_fn("Signed out");
                }
            });
        });

        ui.add_space(12.0);

        let legal_needed = tech_snap
            .legal
            .as_ref()
            .map(|l| !l.accepted)
            .unwrap_or(false);

        if legal_needed {
            card_frame(ui, BG_CARD, SKY, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("Welcome to DeskBridge")
                                .font(FontId::proportional(15.5))
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new("By continuing, you agree to DeskBridge's Terms of Service and Privacy Policy (end-to-end encrypted, authorized access only).")
                                    .size(12.5)
                                    .color(TEXT_SECONDARY),
                            )
                            .wrap(),
                        );
                    });
                });
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    ui.add_enabled_ui(!tech_snap.busy_action, |ui| {
                        let lbl = if tech_snap.busy_action {
                            "Continuing..."
                        } else {
                            "Accept & Continue"
                        };
                        if primary_btn(ui, lbl, EMERALD).clicked() {
                            let _ = tech_tx.send(TechCommand::SignTechnicianLegal);
                        }
                    });
                    if secondary_btn(ui, "Read Terms & Privacy").clicked() {
                        *open_legal_modal = true;
                    }
                });
            });
            ui.add_space(12.0);
        }

        // Full Native Console Tab Bar
        tech_console_tabs::render_console_tab_bar(state, ui, tech_snap, tech_tx);
        ui.add_space(12.0);

        match state.console_tab {
            TechConsoleTab::Sessions => {
                tech_console_tabs::render_sessions_tab(
                    state, ui, base_url, snap, tech_snap, tech_tx, toast_fn,
                );
            }
            TechConsoleTab::Devices => {
                tech_console_tabs::render_devices_tab(state, ui, tech_snap, tech_tx);
            }
            TechConsoleTab::AiMcp => {
                tech_console_tabs::render_ai_mcp_tab(
                    state, ui, base_url, tech_snap, tech_tx, toast_fn,
                );
            }
            TechConsoleTab::TurnSettings => {
                tech_console_tabs::render_turn_settings_tab(
                    state,
                    ui,
                    snap,
                    tech_snap,
                    cmd_tx,
                    tech_tx,
                    server_url_draft,
                    shared,
                    toast_fn,
                    open_legal_modal,
                );
            }
            TechConsoleTab::Admin => {
                tech_console_tabs::render_admin_tab(state, ui, tech_snap, tech_tx);
            }
        }
    }
}

pub fn render_technician_viewer(
    state: &mut TechUiState,
    ui: &mut egui::Ui,
    tech_snap: &TechState,
    canvas_buf: &Arc<Mutex<TechCanvasBuffer>>,
    tech_tx: &mpsc::UnboundedSender<TechCommand>,
    toast_fn: &mut dyn FnMut(&str),
) -> (Option<crate::ui::UiSideEffect>, Option<DirectBlitRect>) {
    let ctx = ui.ctx().clone();
    let mut side_effect = None;
    let mut blit_rect = None;
    state.active_custom_cursor = None;
    let formatted_code = format_session_code(&tech_snap.active_code);

    let want_native_cursor = state.interactive
        && tech_snap.phase == TechSessionPhase::Active
        && tech_snap.permissions.remote_control;
    if state.native_cursor_sent != Some(want_native_cursor) {
        state.native_cursor_sent = Some(want_native_cursor);
        let _ = tech_tx.send(TechCommand::SendWire(WireMessage::CursorMode {
            native: want_native_cursor,
        }));
    }
    if !want_native_cursor {
        let disp_id = (!tech_snap.active_display_id.is_empty())
            .then(|| tech_snap.active_display_id.clone());
        release_all_tech_inputs(state, disp_id, tech_tx);
    }

    let (has_keyframe, buf_w, buf_h) = {
        let guard = canvas_buf.lock().expect("tech canvas lock");
        let valid = guard.has_keyframe
            && guard.width > 0
            && guard.height > 0
            && guard.rgba.len() == (guard.width as usize) * (guard.height as usize) * 4;
        if valid {
            (true, guard.width, guard.height)
        } else {
            (false, 0, 0)
        }
    };

    // F11 fullscreen shortcut
    if ctx.input(|i| i.key_pressed(Key::F11)) {
        state.is_fullscreen = !state.is_fullscreen;
        side_effect = Some(crate::ui::UiSideEffect::ToggleFullscreen(state.is_fullscreen));
    }

    // Top Remote Viewer Toolbar (2 clean non-overlapping rows)
    egui::Panel::top("tech_viewer_toolbar")
        .frame(
            egui::Frame::NONE
                .fill(BG_CARD)
                .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                .inner_margin(egui::Margin::symmetric(10, 6)),
        )
        .show_inside(ui, |ui| {
            // Row 1: Navigation, Session Info & Connection Health
            ui.horizontal_wrapped(|ui| {
                if secondary_btn(ui, "<- Console").clicked() {
                    let disp_id = (!tech_snap.active_display_id.is_empty())
                        .then(|| tech_snap.active_display_id.clone());
                    release_all_tech_inputs(state, disp_id, tech_tx);
                    state.native_cursor_sent = None;
                    state.active_custom_cursor = None;
                    state.last_mouse_norm = None;
                    if state.is_fullscreen {
                        state.is_fullscreen = false;
                        side_effect = Some(crate::ui::UiSideEffect::ToggleFullscreen(false));
                    }
                    let _ = tech_tx.send(TechCommand::LeaveViewer);
                }

                if secondary_btn(ui, &formatted_code).clicked() {
                    if let Ok(mut cb) = arboard::Clipboard::new() {
                        let _ = cb.set_text(formatted_code.clone());
                    }
                    toast_fn("Session code copied");
                }
                if secondary_btn(ui, "Copy Invite Link").clicked() {
                    if let Ok(mut cb) = arboard::Clipboard::new() {
                        let _ = cb.set_text(tech_snap.join_url.clone());
                    }
                    toast_fn("Invite link copied");
                }

                let (dot_col, bg_col, fg_col) = match tech_snap.transport_path {
                    TransportPath::DirectP2p => (EMERALD, EMERALD_SOFT, EMERALD_TEXT),
                    TransportPath::TurnRelay => (SKY, Color32::from_rgb(14, 74, 110), TEXT_PRIMARY),
                    TransportPath::CloudflareRelay => (SKY, BG_INSET, TEXT_SECONDARY),
                };
                status_badge(ui, tech_snap.transport_path.label(), dot_col, bg_col, fg_col);

                let stats_text = format!(
                    "{} ms · {} fps",
                    tech_snap.rtt_ms.map(|v| v.to_string()).unwrap_or_else(|| "--".into()),
                    tech_snap.fps
                );
                badge(ui, &stats_text, BG_INSET, TEXT_MUTED);

                if let Some(ver) = &tech_snap.e2ee_verified {
                    badge(
                        ui,
                        &format!("E2EE {}", ver.sas_code),
                        if tech_snap.e2ee_confirmed { EMERALD_SOFT } else { BG_INSET },
                        if tech_snap.e2ee_confirmed { EMERALD_TEXT } else { AMBER_TEXT },
                    );
                }
                let uac_mode = classify_windows_uac_mode(
                    tech_snap.guest_info.as_ref(),
                    tech_snap.desktop_state.as_ref(),
                );
                if let Some(mode) = uac_mode {
                    let (label, dot, bg, fg, tip) = match mode {
                        WindowsUacMode::ActiveSystem => (
                            "UAC Secure Desktop: ON (SYSTEM)",
                            EMERALD,
                            EMERALD_SOFT,
                            EMERALD_TEXT,
                            "DeskBridgeService (LocalSystem) is active. You can view and respond to UAC Secure Desktop prompts, lock screens, and send Ctrl+Alt+Del.",
                        ),
                        WindowsUacMode::ActiveAdminNoSecDesk => (
                            "UAC Mode: ON (Admin)",
                            EMERALD,
                            EMERALD_SOFT,
                            EMERALD_TEXT,
                            "Elevated Administrator mode is active and Windows OS Secure Desktop dimming is disabled, so UAC prompts are controllable.",
                        ),
                        WindowsUacMode::OffAdminBlocked => (
                            "UAC Secure Desktop: OFF (Admin)",
                            AMBER,
                            AMBER_SOFT,
                            AMBER_TEXT,
                            "Guest is elevated as Admin, but Windows OS Secure Desktop blocks remote UAC prompts. Use Actions -> Upgrade to System Service (no UAC click needed).",
                        ),
                        WindowsUacMode::OffStandardUser => (
                            "UAC Secure Desktop: OFF · Standard User",
                            AMBER,
                            AMBER_SOFT,
                            AMBER_TEXT,
                            "Guest is signed in as a Standard Windows user (non-admin). Installing DeskBridgeService requires Administrator credentials; otherwise the Guest handles UAC prompts locally.",
                        ),
                        WindowsUacMode::OffUserUpgradeable => (
                            "UAC Secure Desktop: OFF",
                            TEXT_MUTED,
                            BG_INSET,
                            TEXT_SECONDARY,
                            "Running in user mode. Use Actions -> Upgrade to System Service (UAC Secure Desktop) for full UAC prompt and lock screen control.",
                        ),
                    };
                    ui.horizontal(|ui| {
                        status_badge(ui, label, dot, bg, fg);
                    })
                    .response
                    .on_hover_text(tip);
                }

                let end_btn = egui::Button::new(RichText::new("End Session").size(12.5).strong().color(TEXT_PRIMARY))
                    .fill(RED)
                    .corner_radius(CornerRadius::same(8))
                    .min_size(Vec2::new(0.0, 32.0));
                if ui.add(end_btn).clicked() {
                    state.pressed_mouse_buttons.clear();
                    state.last_mouse_norm = None;
                    if state.is_fullscreen {
                        state.is_fullscreen = false;
                        side_effect = Some(crate::ui::UiSideEffect::ToggleFullscreen(false));
                    }
                    let _ = tech_tx.send(TechCommand::EndActiveSession);
                }
            });

            ui.add_space(4.0);

            // Row 2: Remote Controls, Tools & Side Panels
            ui.horizontal_wrapped(|ui| {
                // Multi-monitor switcher
                if tech_snap.displays.len() > 1 {
                    for (idx, d) in tech_snap.displays.iter().enumerate() {
                        let active = d.id == tech_snap.active_display_id;
                        if tool_toggle_btn(ui, &format!("M{}", idx + 1), active).clicked() {
                            let _ = tech_tx.send(TechCommand::SendWire(WireMessage::DisplaySelect {
                                display_id: d.id.clone(),
                            }));
                        }
                    }
                }

                // Quality selector
                egui::ComboBox::from_id_salt("tech_quality_combo")
                    .selected_text(format!("Quality: {}", tech_snap.quality))
                    .width(120.0)
                    .show_ui(ui, |ui| {
                        for preset in ["auto", "native", "high", "balanced", "fast"] {
                            if ui
                                .selectable_label(tech_snap.quality == preset, preset)
                                .clicked()
                            {
                                let _ = tech_tx.send(TechCommand::SendWire(WireMessage::RelayQuality {
                                    preset: preset.into(),
                                    max_fps: None,
                                    scale: None,
                                    jpeg_quality: None,
                                }));
                            }
                        }
                    });

                let view_lbl = match state.view_mode {
                    TechViewMode::Fit => "View: Fit",
                    TechViewMode::Actual => "View: 1:1",
                    TechViewMode::Zoom => "View: Zoom",
                };
                if secondary_btn(ui, view_lbl).clicked() {
                    state.view_mode = match state.view_mode {
                        TechViewMode::Fit => TechViewMode::Actual,
                        _ => TechViewMode::Fit,
                    };
                }
                if secondary_btn(ui, "-").clicked() {
                    state.zoom_pct = state.zoom_pct.saturating_sub(25).max(25);
                    state.view_mode = TechViewMode::Zoom;
                }
                badge(ui, &format!("{}%", state.zoom_pct), BG_INSET, TEXT_SECONDARY);
                if secondary_btn(ui, "+").clicked() {
                    state.zoom_pct = (state.zoom_pct + 25).min(300);
                    state.view_mode = TechViewMode::Zoom;
                }

                let ctrl_lbl = if state.interactive { "Control: On" } else { "View Only" };
                if secondary_btn(ui, ctrl_lbl).clicked() {
                    state.interactive = !state.interactive;
                }

                let ann_lbl = match state.tool_mode {
                    TechToolMode::Control => "Annotate",
                    TechToolMode::Laser => "Tool: Laser",
                    TechToolMode::Pen => "Tool: Pen",
                    TechToolMode::Arrow => "Tool: Arrow",
                    TechToolMode::Rect => "Tool: Rect",
                };
                ui.menu_button(ann_lbl, |ui| {
                    for (mode, label) in [
                        (TechToolMode::Control, "Control (Off)"),
                        (TechToolMode::Laser, "Laser Pointer"),
                        (TechToolMode::Pen, "Pen"),
                        (TechToolMode::Arrow, "Arrow"),
                        (TechToolMode::Rect, "Rectangle"),
                    ] {
                        if ui.selectable_label(state.tool_mode == mode, label).clicked() {
                            state.tool_mode = mode;
                            state.active_stroke_points.clear();
                            ui.close();
                        }
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        for hex in ["#ef4444", "#f59e0b", "#22c55e", "#38bdf8", "#a855f7", "#ffffff"] {
                            let c = parse_hex_color(hex);
                            let (r, resp) = ui.allocate_exact_size(Vec2::splat(18.0), egui::Sense::click());
                            ui.painter().circle_filled(r.center(), 8.0, c);
                            if state.annotation_color == hex {
                                ui.painter().circle_stroke(r.center(), 9.0, Stroke::new(1.5_f32, Color32::WHITE));
                            }
                            if resp.clicked() {
                                state.annotation_color = hex.into();
                            }
                        }
                    });
                    if ui.button("Clear Annotations").clicked() {
                        let _ = tech_tx.send(TechCommand::ClearAnnotations);
                        ui.close();
                    }
                });

                ui.menu_button("Actions v", |ui| {
                    if ui.button("Refresh Screen").clicked() {
                        let _ = tech_tx.send(TechCommand::SendWire(WireMessage::SpecialAction {
                            action: "refresh_screen".into(),
                        }));
                        ui.close();
                    }
                    if ui.button("Ctrl+Alt+Del").clicked() {
                        let _ = tech_tx.send(TechCommand::SendWire(WireMessage::SpecialAction {
                            action: "ctrl_alt_del".into(),
                        }));
                        ui.close();
                    }
                    if ui.button("Task Manager").clicked() {
                        let _ = tech_tx.send(TechCommand::SendWire(WireMessage::SpecialAction {
                            action: "task_manager".into(),
                        }));
                        ui.close();
                    }
                    if ui.button("Run (Win+R)").clicked() {
                        let _ = tech_tx.send(TechCommand::SendWire(WireMessage::KeyCombo {
                            modifiers: vec!["meta".into()],
                            code: "KeyR".into(),
                        }));
                        ui.close();
                    }
                    if ui.button("Alt+Tab").clicked() {
                        let _ = tech_tx.send(TechCommand::SendWire(WireMessage::KeyCombo {
                            modifiers: vec!["alt".into()],
                            code: "Tab".into(),
                        }));
                        ui.close();
                    }
                    if ui.button("Lock Screen").clicked() {
                        let _ = tech_tx.send(TechCommand::SendWire(WireMessage::SpecialAction {
                            action: "lock_screen".into(),
                        }));
                        ui.close();
                    }
                    if let Some(uac_mode) = classify_windows_uac_mode(
                        tech_snap.guest_info.as_ref(),
                        tech_snap.desktop_state.as_ref(),
                    ) {
                        match uac_mode {
                            WindowsUacMode::ActiveSystem => {
                                ui.label(
                                    RichText::new("✓ UAC Secure Desktop Active (SYSTEM)")
                                        .size(12.0)
                                        .color(EMERALD_TEXT),
                                );
                            }
                            WindowsUacMode::ActiveAdminNoSecDesk
                            | WindowsUacMode::OffAdminBlocked => {
                                if ui.button("Upgrade to System Service (Instant — No UAC)").clicked() {
                                    let _ = tech_tx.send(TechCommand::SendWire(WireMessage::SpecialAction {
                                        action: "elevate_service".into(),
                                    }));
                                    ui.close();
                                }
                            }
                            WindowsUacMode::OffStandardUser => {
                                if ui
                                    .button("Upgrade to System Service (Admin Login Required)")
                                    .on_hover_text("Guest is a Standard Windows user. Windows will ask for Administrator credentials.")
                                    .clicked()
                                {
                                    let _ = tech_tx.send(TechCommand::SendWire(WireMessage::SpecialAction {
                                        action: "elevate_service".into(),
                                    }));
                                    ui.close();
                                }
                                if ui
                                    .button("Elevate as Admin (Admin Login Required)")
                                    .on_hover_text("Guest is a Standard Windows user. Windows will ask for Administrator credentials.")
                                    .clicked()
                                {
                                    let _ = tech_tx.send(TechCommand::SendWire(WireMessage::SpecialAction {
                                        action: "elevate_admin".into(),
                                    }));
                                    ui.close();
                                }
                            }
                            WindowsUacMode::OffUserUpgradeable => {
                                if ui.button("Upgrade to System Service (UAC Secure Desktop)").clicked() {
                                    let _ = tech_tx.send(TechCommand::SendWire(WireMessage::SpecialAction {
                                        action: "elevate_service".into(),
                                    }));
                                    ui.close();
                                }
                                if ui.button("Elevate as Admin").clicked() {
                                    let _ = tech_tx.send(TechCommand::SendWire(WireMessage::SpecialAction {
                                        action: "elevate_admin".into(),
                                    }));
                                    ui.close();
                                }
                            }
                        }
                    }
                    ui.separator();
                    for (act, lbl) in [
                        ("sign_out", "Sign Out Guest"),
                        ("sleep", "Sleep"),
                        ("hibernate", "Hibernate"),
                        ("reboot", "Reboot"),
                        ("reboot_safemode", "Reboot to Safe Mode"),
                        ("shutdown", "Shutdown"),
                    ] {
                        if ui.button(lbl).clicked() {
                            state.pending_power_confirm = Some((act.into(), lbl.into()));
                            ui.close();
                        }
                    }
                    ui.separator();
                    let lock_lbl = if tech_snap.input_locked {
                        "Unlock Guest Input"
                    } else {
                        "Lock Guest Input"
                    };
                    if ui.button(lock_lbl).clicked() {
                        let _ = tech_tx.send(TechCommand::SendWire(WireMessage::InputLock {
                            locked: !tech_snap.input_locked,
                        }));
                        ui.close();
                    }
                    let pause_lbl = if tech_snap.phase == TechSessionPhase::Paused {
                        "Resume Sharing"
                    } else {
                        "Pause Sharing"
                    };
                    if ui.button(pause_lbl).clicked() {
                        let _ = tech_tx.send(TechCommand::SendWire(WireMessage::SessionPause {
                            paused: tech_snap.phase != TechSessionPhase::Paused,
                        }));
                        ui.close();
                    }
                    let tr_lbl = if state.transport_relay_only {
                        "Allow Direct P2P (UDP)"
                    } else {
                        "Force Cloudflare Relay"
                    };
                    if ui.button(tr_lbl).clicked() {
                        state.transport_relay_only = !state.transport_relay_only;
                        let _ = tech_tx.send(TechCommand::SetTransportRelayOnly(state.transport_relay_only));
                        ui.close();
                    }
                });

                ui.menu_button("Clipboard v", |ui| {
                    if ui.button("Send My Clipboard -> Guest").clicked() {
                        let _ = tech_tx.send(TechCommand::SendLocalClipboard);
                        ui.close();
                    }
                    if ui.button("Get Guest Clipboard -> Me").clicked() {
                        let _ = tech_tx.send(TechCommand::RequestGuestClipboard);
                        ui.close();
                    }
                });

                if secondary_btn(ui, if state.is_fullscreen { "Exit Fullscreen" } else { "Fullscreen" }).clicked() {
                    state.is_fullscreen = !state.is_fullscreen;
                    side_effect = Some(crate::ui::UiSideEffect::ToggleFullscreen(state.is_fullscreen));
                }

                ui.separator();

                let chat_label = if tech_snap.unread_chat > 0 {
                    format!("Chat ({})", tech_snap.unread_chat)
                } else {
                    "Chat".into()
                };
                let chat_active = state.side_panel == Some(TechSidePanel::Chat);
                if tool_toggle_btn(ui, &chat_label, chat_active).clicked() {
                    state.side_panel = if chat_active { None } else { Some(TechSidePanel::Chat) };
                }

                let ai_label = if !tech_snap.pending_ai_approvals.is_empty() {
                    format!("AI ({})", tech_snap.pending_ai_approvals.len())
                } else {
                    "AI".into()
                };
                let ai_active = state.side_panel == Some(TechSidePanel::Ai);
                if tool_toggle_btn(ui, &ai_label, ai_active).clicked() {
                    state.side_panel = if ai_active { None } else { Some(TechSidePanel::Ai) };
                }

                for (panel, label) in [
                    (TechSidePanel::Files, "Files"),
                    (TechSidePanel::Terminal, "Term"),
                    (TechSidePanel::SysInfo, "Sys"),
                ] {
                    let active = state.side_panel == Some(panel);
                    if tool_toggle_btn(ui, label, active).clicked() {
                        state.side_panel = if active { None } else { Some(panel) };
                        if state.side_panel == Some(TechSidePanel::Files) && tech_snap.fs_entries.is_empty() {
                            let _ = tech_tx.send(TechCommand::FsList(None));
                        } else if state.side_panel == Some(TechSidePanel::SysInfo) && tech_snap.telemetry.is_none() {
                            let _ = tech_tx.send(TechCommand::RequestSysinfo);
                        }
                    }
                }
            });
            if let Some(notice) = &tech_snap.last_notice {
                let col = if tech_snap.last_notice_is_warning { AMBER_TEXT } else { SKY };
                ui.label(RichText::new(notice).size(11.5).color(col));
            }

            // Inline Power Action Confirmation
            if let Some((act, lbl)) = state.pending_power_confirm.clone() {
                ui.add_space(4.0);
                card_frame(ui, AMBER_SOFT, AMBER, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(format!("Confirm remote action: {lbl}?")).strong().color(AMBER_TEXT));
                        if primary_btn(ui, "Confirm", RED).clicked() {
                            let _ = tech_tx.send(TechCommand::SendWire(WireMessage::SpecialAction { action: act }));
                            state.pending_power_confirm = None;
                        }
                        if secondary_btn(ui, "Cancel").clicked() {
                            state.pending_power_confirm = None;
                        }
                    });
                });
            }

            // UAC Secure Desktop Active Banner
            let uac_active = tech_snap
                .desktop_state
                .as_ref()
                .map(|d| d.uac_prompt_active)
                .or_else(|| tech_snap.guest_info.as_ref().and_then(|g| g.uac_prompt_active))
                .unwrap_or(false);
            if uac_active {
                let can_uac = tech_snap
                    .desktop_state
                    .as_ref()
                    .map(|d| d.can_interact_with_uac)
                    .or_else(|| tech_snap.guest_info.as_ref().and_then(|g| g.can_interact_with_uac))
                    .unwrap_or(false);
                let desktop_name = tech_snap
                    .desktop_state
                    .as_ref()
                    .map(|d| d.active_desktop.as_str())
                    .unwrap_or("Winlogon");
                ui.add_space(4.0);
                card_frame(ui, AMBER_SOFT, AMBER, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        badge(ui, &format!("UAC Prompt Active ({desktop_name})"), AMBER, Color32::BLACK);
                        if can_uac {
                            ui.add_enabled_ui(!tech_snap.uac_action_busy, |ui| {
                                if primary_btn(ui, "Accept UAC (Yes)", EMERALD).clicked() {
                                    let _ = tech_tx.send(TechCommand::RespondUacPrompt {
                                        action: "accept".into(),
                                        username: None,
                                        password: None,
                                    });
                                }
                                if secondary_btn(ui, "Deny UAC (No)").clicked() {
                                    let _ = tech_tx.send(TechCommand::RespondUacPrompt {
                                        action: "deny".into(),
                                        username: None,
                                        password: None,
                                    });
                                }
                                if secondary_btn(ui, if state.show_uac_creds { "Hide Admin Login" } else { "Admin Credentials" }).clicked() {
                                    state.show_uac_creds = !state.show_uac_creds;
                                }
                            });
                        } else {
                            let uac_mode = classify_windows_uac_mode(
                                tech_snap.guest_info.as_ref(),
                                tech_snap.desktop_state.as_ref(),
                            );
                            if uac_mode == Some(WindowsUacMode::OffStandardUser) {
                                ui.label(
                                    RichText::new("Guest is a Standard Windows user — ask Guest to respond to the UAC prompt locally (or enter Admin credentials).")
                                        .size(12.0)
                                        .color(AMBER_TEXT),
                                );
                                if secondary_btn(ui, "Upgrade Service (Admin Login)").clicked() {
                                    let _ = tech_tx.send(TechCommand::SendWire(WireMessage::SpecialAction {
                                        action: "elevate_service".into(),
                                    }));
                                }
                            } else if uac_mode == Some(WindowsUacMode::OffAdminBlocked) {
                                ui.label(
                                    RichText::new("Windows UAC Secure Desktop is blocking Admin mode. Upgrade to System Service (no UAC click needed).")
                                        .size(12.0)
                                        .color(AMBER_TEXT),
                                );
                                if primary_btn(ui, "Upgrade to System Service", EMERALD).clicked() {
                                    let _ = tech_tx.send(TechCommand::SendWire(WireMessage::SpecialAction {
                                        action: "elevate_service".into(),
                                    }));
                                }
                            } else {
                                ui.label(
                                    RichText::new("UAC Secure Desktop mode is off — Guest must respond locally, or upgrade to System Service once.")
                                        .size(12.0)
                                        .color(AMBER_TEXT),
                                );
                                if primary_btn(ui, "Upgrade to System Service", EMERALD).clicked() {
                                    let _ = tech_tx.send(TechCommand::SendWire(WireMessage::SpecialAction {
                                        action: "elevate_service".into(),
                                    }));
                                }
                            }
                        }
                    });
                    if state.show_uac_creds && can_uac {
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut state.uac_username_draft).desired_width(180.0).hint_text("DOMAIN\\Admin or .\\Admin"));
                            ui.add(egui::TextEdit::singleline(&mut state.uac_password_draft).password(true).desired_width(180.0).hint_text("Password"));
                            if primary_btn(ui, "Submit Credentials", EMERALD).clicked() {
                                let u = state.uac_username_draft.clone();
                                let p = state.uac_password_draft.clone();
                                state.uac_password_draft.clear();
                                state.show_uac_creds = false;
                                let _ = tech_tx.send(TechCommand::RespondUacPrompt {
                                    action: "credentials".into(),
                                    username: Some(u),
                                    password: Some(p),
                                });
                            }
                        });
                    }
                });
            }

            // Pending AI Approval Banner
            if let Some(front) = tech_snap.pending_ai_approvals.first() {
                ui.add_space(4.0);
                card_frame(ui, Color32::from_rgb(16, 40, 72), SKY, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        badge(ui, &format!("AI Request ({})", tech_snap.pending_ai_approvals.len()), SKY, Color32::BLACK);
                        ui.label(RichText::new(&front.tool).font(FontId::monospace(12.5)).strong().color(TEXT_PRIMARY));
                        ui.label(RichText::new(&front.summary).size(12.0).color(TEXT_SECONDARY));
                        if primary_btn(ui, "Approve", EMERALD).clicked() {
                            let _ = tech_tx.send(TechCommand::DecideAiApproval {
                                request_id: front.id.clone(),
                                approved: true,
                            });
                        }
                        if primary_btn(ui, "Deny", RED).clicked() {
                            let _ = tech_tx.send(TechCommand::DecideAiApproval {
                                request_id: front.id.clone(),
                                approved: false,
                            });
                        }
                        if secondary_btn(ui, "Full Auto").clicked() {
                            let _ = tech_tx.send(TechCommand::SetAiMode(AiCopilotMode::Auto));
                            let _ = tech_tx.send(TechCommand::DecideAiApproval {
                                request_id: front.id.clone(),
                                approved: true,
                            });
                        }
                    });
                });
            }
        });

    // Side Drawer
    if let Some(panel) = state.side_panel {
        egui::Panel::right("tech_viewer_drawer")
            .resizable(true)
            .default_size(330.0)
            .min_size(260.0)
            .max_size(520.0)
            .frame(
                egui::Frame::NONE
                    .fill(BG_CARD)
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .inner_margin(egui::Margin::same(12)),
            )
            .show_inside(ui, |ui| {
                render_side_drawer(state, ui, tech_snap, tech_tx, panel);
            });
    }

    // Center Stage
    let live = matches!(
        tech_snap.phase,
        TechSessionPhase::Active | TechSessionPhase::Paused
    );
    let stage_fill = if live && has_keyframe {
        Color32::TRANSPARENT
    } else {
        Color32::from_rgb(3, 6, 12)
    };
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE.fill(stage_fill))
        .show_inside(ui, |ui| {
            if !live {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let avail = ui.available_size();
                        let card_w = (avail.x - 32.0).clamp(280.0, 560.0);
                        let pad_x = ((avail.x - card_w) * 0.5).max(16.0);
                        let pad_y = ((avail.y - 420.0) * 0.35).max(20.0);
                        ui.add_space(pad_y);
                        ui.horizontal(|ui| {
                            ui.add_space(pad_x);
                            ui.allocate_ui_with_layout(
                                Vec2::new(card_w, 0.0),
                                egui::Layout::top_down(Align::LEFT),
                                |ui| {
                                    card_frame(ui, BG_CARD, BORDER_SUBTLE, |ui| {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.spinner();
                                            match tech_snap.phase {
                                                TechSessionPhase::PendingConsent => status_badge(
                                                    ui,
                                                    "Waiting for Guest to Accept",
                                                    SKY,
                                                    Color32::from_rgb(12, 45, 72),
                                                    TEXT_PRIMARY,
                                                ),
                                                TechSessionPhase::Connecting => status_badge(
                                                    ui,
                                                    "Connecting...",
                                                    SKY,
                                                    BG_INSET,
                                                    TEXT_SECONDARY,
                                                ),
                                                _ => status_badge(
                                                    ui,
                                                    "Waiting for Guest",
                                                    AMBER,
                                                    AMBER_SOFT,
                                                    AMBER_TEXT,
                                                ),
                                            }
                                        });
                                        ui.add_space(8.0);
                                        ui.label(
                                            RichText::new(match tech_snap.phase {
                                                TechSessionPhase::PendingConsent => {
                                                    "Guest Connected — Waiting for Guest to Accept"
                                                }
                                                TechSessionPhase::Connecting => {
                                                    "Connecting to Encrypted Support Tunnel..."
                                                }
                                                _ => "Waiting for Guest to Join & Accept",
                                            })
                                            .font(FontId::proportional(19.0))
                                            .strong()
                                            .color(TEXT_PRIMARY),
                                        );
                                        ui.add_space(4.0);
                                        let desc = match tech_snap.phase {
                                            TechSessionPhase::PendingConsent => {
                                                if let Some(g) = &tech_snap.guest_info {
                                                    format!(
                                                        "{} ({}) has joined and is reviewing the access prompt. Live screen sharing will start as soon as they click Accept.",
                                                        g.hostname, g.platform
                                                    )
                                                } else {
                                                    "Your guest has joined the session and is reviewing the access prompt. Live screen sharing will start as soon as they click Accept.".into()
                                                }
                                            }
                                            TechSessionPhase::Connecting => {
                                                "Establishing end-to-end encrypted WebSocket & peer channel...".into()
                                            }
                                            _ => {
                                                "Share the 6-digit code or direct invite link below. Once your guest joins and clicks Accept, their screen will appear here automatically.".into()
                                            }
                                        };
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(desc).size(13.0).color(TEXT_SECONDARY),
                                            )
                                            .wrap(),
                                        );
                                        ui.add_space(10.0);

                                        let pending_consent = tech_snap.phase == TechSessionPhase::PendingConsent;
                                        let waiting = tech_snap.phase == TechSessionPhase::WaitingForGuest;
                                        ui.horizontal_wrapped(|ui| {
                                            step_pill(ui, 1, "Share Code", false, true);
                                            step_pill(ui, 2, "Guest Joins", waiting, pending_consent);
                                            step_pill(ui, 3, "Guest Accepts", pending_consent, false);
                                            step_pill(ui, 4, "Live View", false, false);
                                        });
                                        ui.add_space(12.0);

                                        card_frame(ui, BG_INSET, BORDER_SUBTLE, |ui| {
                                            ui.label(
                                                RichText::new("Support Session Code")
                                                    .size(12.0)
                                                    .color(TEXT_MUTED),
                                            );
                                            ui.add_space(4.0);
                                            ui.horizontal_wrapped(|ui| {
                                                ui.label(
                                                    RichText::new(&formatted_code)
                                                        .font(FontId::monospace(30.0))
                                                        .strong()
                                                        .color(SKY),
                                                );
                                                ui.add_space(10.0);
                                                if secondary_btn(ui, "Copy Code").clicked() {
                                                    if let Ok(mut cb) = arboard::Clipboard::new() {
                                                        let _ = cb.set_text(formatted_code.clone());
                                                    }
                                                    toast_fn("Code copied");
                                                }
                                            });
                                        });
                                        ui.add_space(10.0);

                                        ui.label(
                                            RichText::new("Direct Invite Link:")
                                                .size(12.0)
                                                .color(TEXT_MUTED),
                                        );
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&tech_snap.join_url)
                                                    .font(FontId::monospace(11.5))
                                                    .color(TEXT_SECONDARY),
                                            )
                                            .wrap(),
                                        );
                                        ui.add_space(8.0);
                                        ui.horizontal_wrapped(|ui| {
                                            if primary_btn(ui, "Copy Invite Link", INDIGO).clicked() {
                                                if let Ok(mut cb) = arboard::Clipboard::new() {
                                                    let _ = cb.set_text(tech_snap.join_url.clone());
                                                }
                                                toast_fn("Invite link copied");
                                            }
                                            if secondary_btn(ui, "<- Back to Console").clicked() {
                                                let disp_id = (!tech_snap.active_display_id.is_empty())
                                                    .then(|| tech_snap.active_display_id.clone());
                                                release_all_tech_inputs(state, disp_id, tech_tx);
                                                state.native_cursor_sent = None;
                                                state.active_custom_cursor = None;
                                                state.last_mouse_norm = None;
                                                if state.is_fullscreen {
                                                    state.is_fullscreen = false;
                                                    side_effect = Some(crate::ui::UiSideEffect::ToggleFullscreen(false));
                                                }
                                                let _ = tech_tx.send(TechCommand::LeaveViewer);
                                            }
                                        });

                                        if tech_snap.e2ee_mismatch.is_some() {
                                            ui.add_space(10.0);
                                            card_frame(ui, AMBER_SOFT, AMBER, |ui| {
                                                ui.label(
                                                    RichText::new("Connection Sync Needed (DB-3001)")
                                                        .strong()
                                                        .color(AMBER_TEXT),
                                                );
                                                ui.add_space(6.0);
                                                if primary_btn(ui, "Reconnect Automatically", AMBER).clicked() {
                                                    let _ = tech_tx.send(TechCommand::RenegotiateSasOnly);
                                                }
                                            });
                                        } else if let Some(ver) = &tech_snap.e2ee_verified {
                                            ui.add_space(10.0);
                                            card_frame(ui, EMERALD_SOFT, EMERALD, |ui| {
                                                ui.label(
                                                    RichText::new(format!(
                                                        "End-to-End Encrypted · {} ({})",
                                                        ver.sas_code,
                                                        ver.sas_labels.join(" · ")
                                                    ))
                                                    .size(12.5)
                                                    .color(EMERALD_TEXT),
                                                );
                                            });
                                        }
                                    });
                                },
                            );
                        });
                    });
                return;
            }

            if has_keyframe {
                let avail = ui.available_size();
                let tex_size = Vec2::new(buf_w as f32, buf_h as f32);
                let view_mode = state.view_mode;
                let zoom_pct = state.zoom_pct;
                let mut render_surface = |ui: &mut egui::Ui, target_size: Vec2| {
                    let (rect, resp) =
                        ui.allocate_exact_size(target_size, egui::Sense::click_and_drag());
                    blit_rect = Some(DirectBlitRect {
                        dst_rect_logical: rect,
                        clip_rect_logical: ui.clip_rect(),
                        paused_dim: tech_snap.phase == TechSessionPhase::Paused,
                    });

                    if tech_snap.phase == TechSessionPhase::Paused {
                        ui.painter().text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            "Screen Sharing Paused",
                            FontId::proportional(20.0),
                            AMBER_TEXT,
                        );
                        return;
                    }

                    let can_control = state.interactive
                        && state.tool_mode == TechToolMode::Control
                        && tech_snap.phase == TechSessionPhase::Active
                        && tech_snap.permissions.remote_control;

                    // Draw local annotation strokes overlay
                    for stroke in &tech_snap.local_strokes {
                        let col = parse_hex_color(&stroke.color);
                        let st = Stroke::new(stroke.width.max(2.0) as f32, col);
                        let pts: Vec<Pos2> = stroke
                            .points
                            .iter()
                            .map(|p| {
                                Pos2::new(
                                    rect.left() + p.x.clamp(0.0, 1.0) as f32 * rect.width(),
                                    rect.top() + p.y.clamp(0.0, 1.0) as f32 * rect.height(),
                                )
                            })
                            .collect();
                        if pts.len() >= 2 {
                            if stroke.tool == "rect" {
                                ui.painter().rect_stroke(
                                    Rect::from_two_pos(pts[0], *pts.last().unwrap()),
                                    0.0,
                                    st,
                                    egui::StrokeKind::Middle,
                                );
                            } else {
                                ui.painter().add(egui::Shape::line(pts, st));
                            }
                        }
                    }

                    if state.tool_mode != TechToolMode::Control && tech_snap.phase == TechSessionPhase::Active {
                        let disp_id = (!tech_snap.active_display_id.is_empty()).then(|| tech_snap.active_display_id.clone());
                        if let Some(pos) = resp.interact_pointer_pos() {
                            let nx = ((pos.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0) as f64;
                            let ny = ((pos.y - rect.top()) / rect.height().max(1.0)).clamp(0.0, 1.0) as f64;
                            if state.tool_mode == TechToolMode::Laser {
                                let _ = tech_tx.send(TechCommand::SendWire(WireMessage::AnnotateLaser {
                                    x: nx,
                                    y: ny,
                                    active: true,
                                    display_id: disp_id.clone(),
                                }));
                            } else if resp.dragged() {
                                state.active_stroke_points.push(AnnotationPoint { x: nx, y: ny });
                            }
                        }
                        if resp.drag_stopped() && state.active_stroke_points.len() >= 2 {
                            let tool_str = match state.tool_mode {
                                TechToolMode::Pen => "pen",
                                TechToolMode::Arrow => "arrow",
                                TechToolMode::Rect => "rect",
                                _ => "pen",
                            };
                            let stroke = AnnotationStroke {
                                id: format!("ann-{}", now_ms()),
                                tool: tool_str.into(),
                                color: state.annotation_color.clone(),
                                width: 3.0,
                                points: std::mem::take(&mut state.active_stroke_points),
                                display_id: disp_id,
                            };
                            let _ = tech_tx.send(TechCommand::AddLocalStroke(stroke));
                        }
                    }

                    if can_control
                        && (resp.hovered()
                            || resp.dragged()
                            || !state.pressed_mouse_buttons.is_empty())
                    {
                        if let Some(rc) = &tech_snap.remote_cursor {
                            if !rc.visible || rc.kind == "none" {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::None);
                            } else if rc.kind == "custom" {
                                if let Some(bmp) = &rc.bitmap {
                                    state.active_custom_cursor = Some(bmp.clone());
                                } else {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::Default);
                                }
                            } else {
                                ui.ctx().set_cursor_icon(map_remote_cursor_icon(&rc.kind));
                            }
                        } else {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::Default);
                        }
                    }

                    if can_control {
                        handle_stage_pointer_and_keyboard(state, ui, rect, &resp, tech_snap, tech_tx);
                    }
                };

                match view_mode {
                    TechViewMode::Fit => {
                        let scale = (avail.x / tex_size.x.max(1.0))
                            .min(avail.y / tex_size.y.max(1.0))
                            .max(0.05);
                        let disp = Vec2::new(tex_size.x * scale, tex_size.y * scale);
                        let pad_x = ((avail.x - disp.x) * 0.5).max(0.0);
                        let pad_y = ((avail.y - disp.y) * 0.5).max(0.0);
                        ui.spacing_mut().item_spacing = Vec2::ZERO;
                        ui.add_space(pad_y);
                        ui.horizontal(|ui| {
                            ui.add_space(pad_x);
                            render_surface(ui, disp);
                        });
                    }
                    TechViewMode::Actual => {
                        egui::ScrollArea::both()
                            .scroll_source(egui::scroll_area::ScrollSource {
                                drag: false,
                                ..Default::default()
                            })
                            .show(ui, |ui| render_surface(ui, tex_size));
                    }
                    TechViewMode::Zoom => {
                        let z = (zoom_pct.clamp(25, 300) as f32) / 100.0;
                        let disp = Vec2::new(tex_size.x * z, tex_size.y * z);
                        egui::ScrollArea::both()
                            .scroll_source(egui::scroll_area::ScrollSource {
                                drag: false,
                                ..Default::default()
                            })
                            .show(ui, |ui| render_surface(ui, disp));
                    }
                }
            } else {
                ctx.request_repaint_after(Duration::from_millis(100));
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let avail = ui.available_size();
                        let card_w = (avail.x - 32.0).clamp(280.0, 520.0);
                        let pad_x = ((avail.x - card_w) * 0.5).max(16.0);
                        let pad_y = ((avail.y - 260.0) * 0.35).max(20.0);
                        ui.add_space(pad_y);
                        ui.horizontal(|ui| {
                            ui.add_space(pad_x);
                            ui.allocate_ui_with_layout(
                                Vec2::new(card_w, 0.0),
                                egui::Layout::top_down(Align::LEFT),
                                |ui| {
                                    card_frame(ui, BG_CARD, SKY, |ui| {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.spinner();
                                            status_badge(
                                                ui,
                                                "Loading Display",
                                                SKY,
                                                Color32::from_rgb(12, 45, 72),
                                                TEXT_PRIMARY,
                                            );
                                        });
                                        ui.add_space(8.0);
                                        ui.label(
                                            RichText::new("Loading Guest Desktop...")
                                                .font(FontId::proportional(19.0))
                                                .strong()
                                                .color(TEXT_PRIMARY),
                                        );
                                        ui.add_space(4.0);
                                        let desc = if tech_snap.phase == TechSessionPhase::Paused {
                                            "Screen sharing is currently paused by the guest."
                                                .to_string()
                                        } else if let Some(g) = &tech_snap.guest_info {
                                            format!(
                                                "Connected to {} ({}) — receiving initial encrypted screen frame via {}...",
                                                g.hostname,
                                                g.platform,
                                                tech_snap.transport_path.label()
                                            )
                                        } else {
                                            format!(
                                                "Connected — receiving initial encrypted screen frame via {}...",
                                                tech_snap.transport_path.label()
                                            )
                                        };
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(desc).size(13.0).color(TEXT_SECONDARY),
                                            )
                                            .wrap(),
                                        );
                                        ui.add_space(12.0);
                                        ui.horizontal_wrapped(|ui| {
                                            if primary_btn(ui, "Request Screen Refresh", INDIGO).clicked() {
                                                let _ = tech_tx.send(TechCommand::SendWire(
                                                    WireMessage::SpecialAction {
                                                        action: "refresh_screen".into(),
                                                    },
                                                ));
                                            }
                                            if secondary_btn(ui, "<- Back to Console").clicked() {
                                                let disp_id = (!tech_snap.active_display_id.is_empty())
                                                    .then(|| tech_snap.active_display_id.clone());
                                                release_all_tech_inputs(state, disp_id, tech_tx);
                                                state.native_cursor_sent = None;
                                                state.active_custom_cursor = None;
                                                state.last_mouse_norm = None;
                                                if state.is_fullscreen {
                                                    state.is_fullscreen = false;
                                                    side_effect = Some(
                                                        crate::ui::UiSideEffect::ToggleFullscreen(false),
                                                    );
                                                }
                                                let _ = tech_tx.send(TechCommand::LeaveViewer);
                                            }
                                        });
                                    });
                                },
                            );
                        });
                    });
            }
        });

    if let Some(err) = &tech_snap.active_error {
        let code = (!tech_snap.active_code.is_empty()).then_some(tech_snap.active_code.as_str());
        render_tech_error_modal(state, &ctx, err, code, tech_tx);
    }

    (side_effect, blit_rect)
}

fn handle_stage_pointer_and_keyboard(
    state: &mut TechUiState,
    ui: &egui::Ui,
    rect: Rect,
    resp: &egui::Response,
    tech_snap: &TechState,
    tech_tx: &mpsc::UnboundedSender<TechCommand>,
) {
    const MOVE_INTERVAL: Duration = Duration::from_millis(6);
    let disp_id = (!tech_snap.active_display_id.is_empty())
        .then(|| tech_snap.active_display_id.clone());

    let ppp = ui.ctx().pixels_per_point().max(0.5);
    let denom_w = (rect.width() - (1.0 / ppp)).max(1.0);
    let denom_h = (rect.height() - (1.0 / ppp)).max(1.0);
    let norm_from_pos = |pos: Pos2| -> (f64, f64) {
        let nx = ((pos.x - rect.left()) / denom_w).clamp(0.0, 1.0) as f64;
        let ny = ((pos.y - rect.top()) / denom_h).clamp(0.0, 1.0) as f64;
        (nx, ny)
    };

    let flush_move_target = |state: &mut TechUiState, x: f64, y: f64| {
        let differs = state
            .last_mouse_norm
            .map(|(lx, ly)| (x - lx).abs() > 1e-6 || (y - ly).abs() > 1e-6)
            .unwrap_or(true);
        state.pending_mouse_norm = None;
        if differs {
            state.last_mouse_move = Instant::now();
            state.last_mouse_norm = Some((x, y));
            let _ = tech_tx.send(TechCommand::SendWire(WireMessage::MouseMove {
                x,
                y,
                display_id: disp_id.clone(),
            }));
        }
    };

    let pointer_pos = if resp.hovered() || resp.dragged() || !state.pressed_mouse_buttons.is_empty() {
        ui.input(|i| i.pointer.latest_pos())
            .or_else(|| resp.interact_pointer_pos())
            .or_else(|| resp.hover_pos())
    } else {
        None
    };

    if let Some(pos) = pointer_pos {
        let (x, y) = norm_from_pos(pos);
        let moved = state
            .last_mouse_norm
            .map(|(lx, ly)| (x - lx).abs() > 1e-5 || (y - ly).abs() > 1e-5)
            .unwrap_or(true);
        if moved {
            let elapsed = state.last_mouse_move.elapsed();
            if elapsed >= MOVE_INTERVAL {
                state.last_mouse_move = Instant::now();
                state.last_mouse_norm = Some((x, y));
                state.pending_mouse_norm = None;
                let _ = tech_tx.send(TechCommand::SendWire(WireMessage::MouseMove {
                    x,
                    y,
                    display_id: disp_id.clone(),
                }));
            } else {
                state.pending_mouse_norm = Some((x, y));
                ui.ctx().request_repaint_after(MOVE_INTERVAL - elapsed);
            }
        }
    } else if let Some((px, py)) = state.pending_mouse_norm {
        let elapsed = state.last_mouse_move.elapsed();
        if elapsed >= MOVE_INTERVAL {
            flush_move_target(state, px, py);
        } else {
            ui.ctx().request_repaint_after(MOVE_INTERVAL - elapsed);
        }
    }

    let events = ui.input(|i| i.events.clone());
    let mods = ui.input(|i| modifiers_from_egui(&i.modifiers));
    let allow_keyboard = !ui.ctx().egui_wants_keyboard_input();
    let mut had_button_event = false;
    for ev in events {
        match ev {
            egui::Event::PointerButton {
                pos,
                button,
                pressed,
                ..
            } => {
                had_button_event = true;
                let inside = rect.contains(pos);
                let stage_hovered = resp.hovered() || resp.contains_pointer();
                let send_btn = if pressed {
                    if inside && stage_hovered {
                        if let Some(fid) = ui.ctx().memory(|m| m.focused()) {
                            ui.ctx().memory_mut(|m| m.surrender_focus(fid));
                        }
                        if !state.pressed_mouse_buttons.contains(&button) {
                            state.pressed_mouse_buttons.push(button);
                        }
                        true
                    } else {
                        false
                    }
                } else {
                    let before = state.pressed_mouse_buttons.len();
                    state.pressed_mouse_buttons.retain(|&b| b != button);
                    let was_down = state.pressed_mouse_buttons.len() != before;
                    (inside && stage_hovered) || was_down
                };
                if send_btn {
                    let btn_name = match button {
                        PointerButton::Primary => "left",
                        PointerButton::Secondary => "right",
                        PointerButton::Middle => "middle",
                        PointerButton::Extra1 => "back",
                        PointerButton::Extra2 => "forward",
                    };
                    let (x, y) = norm_from_pos(pos);
                    flush_move_target(state, x, y);
                    let msg = if pressed {
                        let now = Instant::now();
                        let clicks = if let Some((pb, pts, ppos, pcount)) = state.last_click_info {
                            if pb == button
                                && now.duration_since(pts) <= Duration::from_millis(500)
                                && ppos.distance(pos) <= 6.0
                            {
                                if pcount >= 3 { 1 } else { pcount + 1 }
                            } else {
                                1
                            }
                        } else {
                            1
                        };
                        state.last_click_info = Some((button, now, pos, clicks));
                        WireMessage::MouseDown {
                            x,
                            y,
                            button: btn_name.into(),
                            clicks: Some(clicks),
                            display_id: disp_id.clone(),
                        }
                    } else {
                        WireMessage::MouseUp {
                            x,
                            y,
                            button: btn_name.into(),
                            display_id: disp_id.clone(),
                        }
                    };
                    let _ = tech_tx.send(TechCommand::SendWire(msg));
                }
            }
            egui::Event::MouseWheel { delta, .. } => {
                let pos_opt = ui
                    .input(|i| i.pointer.latest_pos())
                    .or_else(|| resp.hover_pos())
                    .filter(|p| rect.contains(*p) && (resp.hovered() || resp.contains_pointer()));
                if let Some(pos) = pos_opt {
                    let (x, y) = norm_from_pos(pos);
                    flush_move_target(state, x, y);
                    let _ = tech_tx.send(TechCommand::SendWire(WireMessage::MouseWheel {
                        x,
                        y,
                        delta_x: -delta.x as f64 * 120.0,
                        delta_y: -delta.y as f64 * 120.0,
                        display_id: disp_id.clone(),
                    }));
                }
            }
            egui::Event::Text(txt) if allow_keyboard && !mods.ctrl && !mods.alt && !mods.meta => {
                if !txt.is_empty() && !txt.chars().all(|c| c.is_control()) {
                    let _ = tech_tx.send(TechCommand::SendWire(WireMessage::KeyType { text: txt }));
                }
            }
            egui::Event::Key {
                key,
                pressed,
                repeat: _,
                modifiers,
                ..
            } if allow_keyboard => {
                if let Some((dom_code, dom_key)) = egui_key_to_dom(key) {
                    let pair = (dom_code.to_string(), dom_key.to_string());
                    let m = modifiers_from_egui(&modifiers);
                    let send_key = if pressed {
                        state.pressed_keys.insert(pair);
                        true
                    } else {
                        state.pressed_keys.remove(&pair);
                        true
                    };
                    if send_key {
                        let msg = if pressed {
                            WireMessage::KeyDown {
                                code: dom_code.into(),
                                key: dom_key.into(),
                                modifiers: m,
                            }
                        } else {
                            WireMessage::KeyUp {
                                code: dom_code.into(),
                                key: dom_key.into(),
                                modifiers: m,
                            }
                        };
                        let _ = tech_tx.send(TechCommand::SendWire(msg));
                    }
                }
            }
            _ => {}
        }
    }

    if !had_button_event
        && !state.pressed_mouse_buttons.is_empty()
        && !ui.input(|i| i.pointer.any_down())
    {
        let (x, y) = state.last_mouse_norm.unwrap_or((0.5, 0.5));
        let buttons: Vec<PointerButton> = state.pressed_mouse_buttons.drain(..).collect();
        for button in buttons {
            let btn_name = match button {
                PointerButton::Primary => "left",
                PointerButton::Secondary => "right",
                PointerButton::Middle => "middle",
                PointerButton::Extra1 => "back",
                PointerButton::Extra2 => "forward",
            };
            let _ = tech_tx.send(TechCommand::SendWire(WireMessage::MouseUp {
                x,
                y,
                button: btn_name.into(),
                display_id: disp_id.clone(),
            }));
        }
    }
}

fn render_side_drawer(
    state: &mut TechUiState,
    ui: &mut egui::Ui,
    tech_snap: &TechState,
    tech_tx: &mpsc::UnboundedSender<TechCommand>,
    panel: TechSidePanel,
) {
    match panel {
        TechSidePanel::Chat => {
            ui.label(RichText::new("Encrypted Chat").strong().color(TEXT_PRIMARY));
            ui.add_space(8.0);
            egui::ScrollArea::vertical()
                .max_height((ui.available_height() - 60.0).max(120.0))
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    for msg in &tech_snap.chat_messages {
                        let is_tech = msg.sender == "technician";
                        card_frame(
                            ui,
                            if is_tech { Color32::from_rgb(30, 41, 90) } else { BG_INSET },
                            BORDER_SUBTLE,
                            |ui| {
                                ui.label(RichText::new(&msg.sender_name).size(11.0).strong().color(SKY));
                                ui.add(egui::Label::new(RichText::new(&msg.text).color(TEXT_PRIMARY)).wrap());
                            },
                        );
                        ui.add_space(4.0);
                    }
                });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut state.chat_draft)
                        .desired_width((ui.available_width() - 64.0).max(100.0))
                        .hint_text("Type a message..."),
                );
                let submit = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if primary_btn(ui, "Send", INDIGO).clicked() || submit {
                    let txt = state.chat_draft.clone();
                    state.chat_draft.clear();
                    let _ = tech_tx.send(TechCommand::SendChat(txt));
                }
            });
        }

        TechSidePanel::Files => {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Remote Files").strong().color(TEXT_PRIMARY));
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if secondary_btn(ui, "Refresh").clicked() {
                        let p = (!tech_snap.fs_path.is_empty()).then(|| tech_snap.fs_path.clone());
                        let _ = tech_tx.send(TechCommand::FsList(p));
                    }
                    if secondary_btn(ui, "Scan User Data").clicked() {
                        let _ = tech_tx.send(TechCommand::ScanUserData);
                    }
                    if let Some(parent) = &tech_snap.fs_parent {
                        if secondary_btn(ui, "Up").clicked() {
                            let _ = tech_tx.send(TechCommand::FsList(Some(parent.clone())));
                        }
                    }
                });
            });
            if tech_snap.user_data_scanning {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new("Scanning user folders & volumes...").size(11.5).color(SKY));
                });
            } else if let Some(scan_txt) = &tech_snap.user_data_scan_text {
                card_frame(ui, BG_INSET, BORDER_SUBTLE, |ui| {
                    ui.label(RichText::new("User Data Scan").strong().size(11.5).color(SKY));
                    egui::ScrollArea::vertical()
                        .id_salt("tech_userdata_scan")
                        .max_height(120.0)
                        .show(ui, |ui| {
                            ui.add(egui::Label::new(RichText::new(scan_txt).font(FontId::monospace(10.5)).color(TEXT_SECONDARY)).wrap());
                        });
                });
                ui.add_space(4.0);
            }
            ui.add_space(4.0);
            if !tech_snap.fs_shortcuts.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    for sc in &tech_snap.fs_shortcuts {
                        if secondary_btn(ui, &sc.label).clicked() {
                            let _ = tech_tx.send(TechCommand::FsList(Some(sc.path.clone())));
                        }
                    }
                });
            }
            ui.label(
                RichText::new(if tech_snap.fs_path.is_empty() { "Root" } else { &tech_snap.fs_path })
                    .font(FontId::monospace(11.0))
                    .color(TEXT_MUTED),
            );
            if let Some(err) = &tech_snap.fs_error {
                ui.label(RichText::new(err).size(12.0).color(RED_TEXT));
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut state.upload_path_draft)
                        .desired_width((ui.available_width() - 72.0).max(100.0))
                        .hint_text("Local file path to upload..."),
                );
                if secondary_btn(ui, "Upload").clicked() {
                    let p = state.upload_path_draft.clone();
                    state.upload_path_draft.clear();
                    let target = (!tech_snap.fs_path.is_empty()).then(|| tech_snap.fs_path.clone());
                    let _ = tech_tx.send(TechCommand::UploadLocalFile {
                        local_path: p,
                        target_dir: target,
                    });
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut state.mkdir_draft)
                        .desired_width((ui.available_width() - 80.0).max(100.0))
                        .hint_text("New folder name..."),
                );
                if secondary_btn(ui, "Mkdir").clicked() && !tech_snap.fs_path.is_empty() {
                    let sep = if tech_snap.fs_path.contains('\\') { "\\" } else { "/" };
                    let full = format!("{}{}{}", tech_snap.fs_path.trim_end_matches(&['\\', '/'][..]), sep, state.mkdir_draft.trim());
                    state.mkdir_draft.clear();
                    let _ = tech_tx.send(TechCommand::FsMkdir(full));
                }
            });
            ui.add_space(6.0);
            if tech_snap.fs_loading {
                ui.spinner();
            }
            egui::ScrollArea::vertical()
                .max_height((ui.available_height() - 120.0).max(120.0))
                .show(ui, |ui| {
                    for entry in &tech_snap.fs_entries {
                        ui.horizontal(|ui| {
                            if entry.is_directory {
                                if secondary_btn(ui, &format!("[DIR] {}", entry.name)).clicked() {
                                    let _ = tech_tx.send(TechCommand::FsList(Some(entry.path.clone())));
                                }
                            } else {
                                ui.label(RichText::new(&entry.name).size(12.0).color(TEXT_PRIMARY));
                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    if secondary_btn(ui, "Save").clicked() {
                                        let _ = tech_tx.send(TechCommand::DownloadRemoteFile {
                                            remote_path: entry.path.clone(),
                                        });
                                    }
                                });
                            }
                        });
                    }
                    if !tech_snap.transfers.is_empty() {
                        ui.separator();
                        ui.label(RichText::new("Transfers").strong().size(12.0).color(SKY));
                        for tr in &tech_snap.transfers {
                            let dir_label = if tr.direction == "to_tech" {
                                "Download"
                            } else {
                                "Upload"
                            };
                            ui.label(
                                RichText::new(format!(
                                    "[{}] {} · {}% ({})",
                                    dir_label, tr.file_name, tr.progress_pct, tr.status
                                ))
                                .size(11.5)
                                .color(TEXT_SECONDARY),
                            );
                        }
                    }
                });
        }

        TechSidePanel::Terminal => {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Remote Terminal").strong().color(TEXT_PRIMARY));
                egui::ComboBox::from_id_salt("tech_term_shell")
                    .selected_text(&state.term_shell)
                    .width(96.0)
                    .show_ui(ui, |ui| {
                        for sh in ["auto", "powershell", "pwsh", "cmd", "bash", "zsh"] {
                            ui.selectable_value(&mut state.term_shell, sh.into(), sh);
                        }
                    });
            });
            if !tech_snap.term_cwd.is_empty() {
                ui.label(RichText::new(&tech_snap.term_cwd).font(FontId::monospace(11.0)).color(TEXT_MUTED));
            }
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .max_height((ui.available_height() - 75.0).max(120.0))
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    for ent in &tech_snap.term_entries {
                        card_frame(ui, BG_INSET, BORDER_SUBTLE, |ui| {
                            ui.label(RichText::new(format!("$ {}", ent.command)).font(FontId::monospace(12.0)).color(SKY));
                            if ent.running {
                                ui.spinner();
                            } else {
                                if !ent.stdout.is_empty() {
                                    ui.add(egui::Label::new(RichText::new(&ent.stdout).font(FontId::monospace(11.5)).color(TEXT_PRIMARY)).wrap());
                                }
                                if !ent.stderr.is_empty() {
                                    ui.add(egui::Label::new(RichText::new(&ent.stderr).font(FontId::monospace(11.5)).color(RED_TEXT)).wrap());
                                }
                                ui.label(RichText::new(format!("exit {}", ent.exit_code)).size(10.5).color(TEXT_MUTED));
                            }
                        });
                        ui.add_space(4.0);
                    }
                });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut state.term_cmd_draft)
                        .font(FontId::monospace(12.5))
                        .desired_width((ui.available_width() - 58.0).max(100.0))
                        .hint_text("Enter command..."),
                );
                let submit = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if primary_btn(ui, "Run", SKY).clicked() || submit {
                    let cmd = state.term_cmd_draft.clone();
                    state.term_cmd_draft.clear();
                    let sh = (state.term_shell != "auto").then(|| state.term_shell.clone());
                    let cwd = (!tech_snap.term_cwd.is_empty()).then(|| tech_snap.term_cwd.clone());
                    let _ = tech_tx.send(TechCommand::ExecTerminal {
                        command: cmd,
                        cwd,
                        shell: sh,
                    });
                }
            });
        }

        TechSidePanel::SysInfo => {
            if let (Some(uac_mode), Some(g)) = (
                classify_windows_uac_mode(
                    tech_snap.guest_info.as_ref(),
                    tech_snap.desktop_state.as_ref(),
                ),
                tech_snap.guest_info.as_ref(),
            ) {
                card_frame(ui, BG_INSET, BORDER_SUBTLE, |ui| {
                    ui.label(
                        RichText::new("Windows Privilege & UAC")
                            .strong()
                            .size(12.5)
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(4.0);
                    let uac_text = match uac_mode {
                        WindowsUacMode::ActiveSystem => "Active (LocalSystem)",
                        WindowsUacMode::ActiveAdminNoSecDesk => "Active (Admin)",
                        _ => "Off (Guest handles UAC locally)",
                    };
                    let uac_col = match uac_mode {
                        WindowsUacMode::ActiveSystem | WindowsUacMode::ActiveAdminNoSecDesk => {
                            EMERALD_TEXT
                        }
                        _ => AMBER_TEXT,
                    };
                    let acct_text = match uac_mode {
                        WindowsUacMode::ActiveSystem => "LocalSystem Service",
                        WindowsUacMode::ActiveAdminNoSecDesk
                        | WindowsUacMode::OffAdminBlocked => "Administrator (Elevated)",
                        WindowsUacMode::OffUserUpgradeable => "Administrator (Standard Token)",
                        WindowsUacMode::OffStandardUser => "Standard User (Non-Admin)",
                    };
                    let svc_state = tech_snap
                        .desktop_state
                        .as_ref()
                        .map(|d| d.service_state.as_str())
                        .or(g.service_state.as_deref());
                    let os_sec_desk = match g.uac_secure_desktop_enabled {
                        Some(true) => "Enabled",
                        Some(false) => "Disabled",
                        None => "Unknown",
                    };
                    ui.label(RichText::new(format!("UAC Secure Desktop: {uac_text}")).size(11.5).color(uac_col));
                    ui.label(RichText::new(format!("Guest Account: {acct_text}")).size(11.5).color(TEXT_SECONDARY));
                    ui.label(
                        RichText::new(format!(
                            "System Service: {}",
                            format_service_state_label(svc_state)
                        ))
                        .size(11.5)
                        .color(TEXT_SECONDARY),
                    );
                    ui.label(
                        RichText::new(format!("OS Secure Desktop Policy: {os_sec_desk}"))
                            .size(11.5)
                            .color(TEXT_SECONDARY),
                    );
                });
                ui.add_space(6.0);
            }
            ui.horizontal(|ui| {
                ui.label(RichText::new("System Telemetry").strong().color(TEXT_PRIMARY));
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if secondary_btn(ui, "Refresh").clicked() {
                        let _ = tech_tx.send(TechCommand::RequestSysinfo);
                    }
                });
            });
            ui.add_space(6.0);
            if tech_snap.telemetry_loading {
                ui.spinner();
            }
            if let Some(tel) = &tech_snap.telemetry {
                card_frame(ui, BG_INSET, BORDER_SUBTLE, |ui| {
                    ui.label(RichText::new(format!("{} ({} {})", tel.hostname, tel.platform, tel.arch)).strong().color(TEXT_PRIMARY));
                    ui.label(RichText::new(format!("CPU: {}% ({} cores)", tel.cpu_load_percent, tel.cpu_cores)).size(12.0).color(TEXT_SECONDARY));
                    ui.label(
                        RichText::new(format!(
                            "RAM: {} / {} MB",
                            tel.memory_used_bytes / (1024 * 1024),
                            tel.memory_total_bytes / (1024 * 1024)
                        ))
                        .size(12.0)
                        .color(TEXT_SECONDARY),
                    );
                });
                ui.add_space(6.0);
                egui::ScrollArea::vertical()
                    .max_height((ui.available_height() - 120.0).max(120.0))
                    .show(ui, |ui| {
                        for proc_item in tel.processes.iter().take(40) {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!("[{}] {}", proc_item.pid, proc_item.name))
                                        .size(11.5)
                                        .color(TEXT_PRIMARY),
                                );
                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    if secondary_btn(ui, "End").clicked() {
                                        let _ = tech_tx.send(TechCommand::KillProcess(proc_item.pid));
                                    }
                                });
                            });
                        }
                    });
            } else if !tech_snap.telemetry_loading {
                ui.label(RichText::new("Click Refresh to query Guest system info.").size(12.0).color(TEXT_MUTED));
            }
        }

        TechSidePanel::Ai => {
            ui.label(RichText::new("AI Co-Pilot & MCP Bridge").strong().color(TEXT_PRIMARY));
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                for mode in [AiCopilotMode::ApproveWrites, AiCopilotMode::Auto, AiCopilotMode::Off] {
                    let active = tech_snap.ai_mode == mode;
                    if tool_toggle_btn(ui, mode.label(), active).clicked() {
                        let _ = tech_tx.send(TechCommand::SetAiMode(mode));
                    }
                }
            });
            ui.add_space(8.0);
            if !tech_snap.pending_ai_approvals.is_empty() {
                ui.label(RichText::new(format!("Pending Approvals ({})", tech_snap.pending_ai_approvals.len())).strong().size(12.5).color(SKY));
                for p in &tech_snap.pending_ai_approvals {
                    card_frame(ui, BG_INSET, SKY, |ui| {
                        ui.label(RichText::new(&p.tool).font(FontId::monospace(11.5)).strong().color(TEXT_PRIMARY));
                        ui.add(egui::Label::new(RichText::new(&p.summary).size(11.0).color(TEXT_SECONDARY)).wrap());
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            if primary_btn(ui, "Approve", EMERALD).clicked() {
                                let _ = tech_tx.send(TechCommand::DecideAiApproval {
                                    request_id: p.id.clone(),
                                    approved: true,
                                });
                            }
                            if primary_btn(ui, "Deny", RED).clicked() {
                                let _ = tech_tx.send(TechCommand::DecideAiApproval {
                                    request_id: p.id.clone(),
                                    approved: false,
                                });
                            }
                        });
                    });
                    ui.add_space(4.0);
                }
            }
            ui.label(RichText::new("Recent Tool Calls").strong().size(12.0).color(TEXT_MUTED));
            egui::ScrollArea::vertical()
                .id_salt("tech_ai_entries")
                .max_height((ui.available_height() - 120.0).max(120.0))
                .show(ui, |ui| {
                    if tech_snap.ai_entries.is_empty() {
                        ui.label(RichText::new("No MCP tool calls yet. Keep this session open while chatting in ChatGPT, Claude, Gemini, or Antigravity.").size(11.5).color(TEXT_MUTED));
                    }
                    for ent in &tech_snap.ai_entries {
                        card_frame(ui, BG_INSET, BORDER_SUBTLE, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(&ent.tool).font(FontId::monospace(11.5)).strong().color(TEXT_PRIMARY));
                                badge(
                                    ui,
                                    &ent.status,
                                    if ent.status == "done" { EMERALD_SOFT } else if ent.status == "error" || ent.status == "denied" { RED_SOFT } else { BG_CONTROL },
                                    if ent.status == "done" { EMERALD_TEXT } else if ent.status == "error" || ent.status == "denied" { RED_TEXT } else { SKY },
                                );
                                if let Some(d) = ent.duration_ms {
                                    ui.label(RichText::new(format!("{d}ms")).size(10.5).color(TEXT_MUTED));
                                }
                            });
                            ui.add(egui::Label::new(RichText::new(&ent.summary).size(11.0).color(TEXT_SECONDARY)).wrap());
                            if let Some(prev) = &ent.preview {
                                ui.add(egui::Label::new(RichText::new(prev).font(FontId::monospace(10.5)).color(TEXT_MUTED)).wrap());
                            }
                        });
                        ui.add_space(4.0);
                    }
                });
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WindowsUacMode {
    ActiveSystem,
    ActiveAdminNoSecDesk,
    OffAdminBlocked,
    OffStandardUser,
    OffUserUpgradeable,
}

fn classify_windows_uac_mode(
    guest_info: Option<&crate::protocol::GuestInfo>,
    desktop_state: Option<&crate::win_uac::DesktopStateSnapshot>,
) -> Option<WindowsUacMode> {
    let g = guest_info?;
    if !g.platform.to_ascii_lowercase().starts_with("win") {
        return None;
    }
    let is_system = desktop_state
        .map(|d| d.is_system)
        .or(g.is_system)
        .unwrap_or(false);
    if is_system {
        return Some(WindowsUacMode::ActiveSystem);
    }
    let is_elevated = desktop_state
        .map(|d| d.is_elevated)
        .or(g.is_elevated)
        .unwrap_or(false);
    let secure_desktop_enabled = g.uac_secure_desktop_enabled.unwrap_or(true);
    let can_interact = desktop_state
        .map(|d| d.can_interact_with_uac)
        .or(g.can_interact_with_uac)
        .unwrap_or_else(|| {
            crate::win_uac::compute_can_interact_with_uac(
                is_system,
                is_elevated,
                secure_desktop_enabled,
            )
        });
    if is_elevated {
        if can_interact {
            Some(WindowsUacMode::ActiveAdminNoSecDesk)
        } else {
            Some(WindowsUacMode::OffAdminBlocked)
        }
    } else if g.can_elevate == Some(false) {
        Some(WindowsUacMode::OffStandardUser)
    } else {
        Some(WindowsUacMode::OffUserUpgradeable)
    }
}

fn format_service_state_label(state: Option<&str>) -> &'static str {
    match state.unwrap_or("unknown") {
        "running" => "Running",
        "stopped" => "Stopped",
        "not_installed" => "Not Installed",
        "unavailable" => "Unavailable",
        _ => "Unknown",
    }
}

fn parse_hex_color(hex: &str) -> Color32 {
    let clean = hex.trim().trim_start_matches('#');
    if clean.len() == 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&clean[0..2], 16),
            u8::from_str_radix(&clean[2..4], 16),
            u8::from_str_radix(&clean[4..6], 16),
        ) {
            return Color32::from_rgb(r, g, b);
        }
    }
    Color32::from_rgb(239, 68, 68)
}

fn render_tech_error_modal(
    state: &mut TechUiState,
    ctx: &egui::Context,
    err: &AppError,
    session_code: Option<&str>,
    tech_tx: &mpsc::UnboundedSender<TechCommand>,
) {
    let (accent, soft_bg, code_fg) = match err.severity {
        ErrorSeverity::Critical | ErrorSeverity::Error => (RED, RED_SOFT, RED_TEXT),
        ErrorSeverity::Warning => (AMBER, AMBER_SOFT, AMBER_TEXT),
        ErrorSeverity::Info => (SKY, Color32::from_rgb(12, 45, 72), Color32::from_rgb(186, 230, 253)),
    };
    let screen = ctx.content_rect();
    egui::Window::new("TechErrorDialog")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new((screen.width() - 48.0).clamp(340.0, 520.0), 0.0))
        .frame(
            egui::Frame::NONE
                .fill(BG_CARD)
                .stroke(Stroke::new(1.5_f32, accent))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(egui::Margin::same(20)),
        )
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            ui.label(RichText::new(&err.title).font(FontId::proportional(17.0)).strong().color(TEXT_PRIMARY));
            badge(ui, &format!("Error Code: {}", err.code), soft_bg, code_fg);
            ui.add_space(8.0);
            ui.add(egui::Label::new(RichText::new(&err.message).size(14.0).color(TEXT_SECONDARY)).wrap());
            if let Some(tech) = &err.technical_details {
                ui.add_space(8.0);
                if secondary_btn(ui, if state.show_error_details { "Hide Technical Details" } else { "Show Technical Details" }).clicked() {
                    state.show_error_details = !state.show_error_details;
                }
                if state.show_error_details {
                    let mut txt = tech.clone();
                    ui.add(egui::TextEdit::multiline(&mut txt).font(FontId::monospace(11.5)).desired_width(f32::INFINITY).desired_rows(3).interactive(false));
                }
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if matches!(err.action, ErrorRecoveryAction::Reconnect) {
                    if primary_btn(ui, "Reconnect", INDIGO).clicked() {
                        let _ = tech_tx.send(TechCommand::RenegotiateSasOnly);
                    }
                }
                if secondary_btn(ui, "Copy Details").clicked() {
                    if let Ok(mut cb) = arboard::Clipboard::new() {
                        let _ = cb.set_text(format_diagnostic_report(err, None, session_code));
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if secondary_btn(ui, "Close").clicked() {
                        let _ = tech_tx.send(TechCommand::ClearActiveError);
                    }
                });
            });
        });
}

fn tool_toggle_btn(ui: &mut egui::Ui, label: &str, active: bool) -> egui::Response {
    let fill = if active { INDIGO } else { BG_CONTROL };
    let border = if active { SKY } else { BORDER_SUBTLE };
    ui.add(
        egui::Button::new(RichText::new(label).size(12.5).strong().color(TEXT_PRIMARY))
            .fill(fill)
            .stroke(Stroke::new(1.0_f32, border))
            .corner_radius(CornerRadius::same(8))
            .min_size(Vec2::new(0.0, 32.0)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_egui_keys_to_expected_dom_codes() {
        assert_eq!(egui_key_to_dom(Key::A), Some(("KeyA", "a")));
        assert_eq!(egui_key_to_dom(Key::Z), Some(("KeyZ", "z")));
        assert_eq!(egui_key_to_dom(Key::Num5), Some(("Digit5", "5")));
        assert_eq!(egui_key_to_dom(Key::Enter), Some(("Enter", "Enter")));
        assert_eq!(egui_key_to_dom(Key::Equals), Some(("Equal", "=")));
        assert_eq!(egui_key_to_dom(Key::OpenBracket), Some(("BracketLeft", "[")));
        assert_eq!(egui_key_to_dom(Key::ArrowLeft), Some(("ArrowLeft", "ArrowLeft")));
        assert_eq!(egui_key_to_dom(Key::F12), Some(("F12", "F12")));
    }

    #[test]
    fn viewer_waiting_card_and_toolbar_render_without_overlap_or_collapse() {
        for (w, h) in [(1280.0_f32, 720.0_f32), (900.0_f32, 600.0_f32)] {
            let ctx = egui::Context::default();
            let mut state = TechUiState::default();
            let mut tech_snap = TechState::default();
            tech_snap.phase = TechSessionPhase::WaitingForGuest;
            tech_snap.active_code = "497847".into();
            tech_snap.join_url = "https://support.kabronkline.com/join/497847".into();
            let canvas_buf = Arc::new(Mutex::new(TechCanvasBuffer::default()));
            let (tech_tx, _tech_rx) = mpsc::unbounded_channel();

            let raw_input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(w, h))),
                ..Default::default()
            };

            let mut used_height = 0.0_f32;
            let mut used_width = 0.0_f32;
            for _ in 0..2 {
                let out = ctx.run_ui(raw_input.clone(), |ui| {
                    let (_, blit) = render_technician_viewer(
                        &mut state,
                        ui,
                        &tech_snap,
                        &canvas_buf,
                        &tech_tx,
                        &mut |_| {},
                    );
                    assert!(blit.is_none());
                    used_height = ctx.globally_used_rect().height();
                    used_width = ctx.globally_used_rect().width();
                });
                assert!(!out.shapes.is_empty());
            }

            assert!(
                used_width <= w + 1.0,
                "Viewer layout overflowed viewport width ({used_width} > {w})"
            );
            assert!(
                used_height > 320.0,
                "Expected full waiting card + toolbar to render vertically at {w}x{h}, got height {used_height}"
            );
        }
    }

    #[test]
    fn viewer_shows_loading_card_before_first_keyframe() {
        let ctx = egui::Context::default();
        let mut state = TechUiState::default();
        let mut tech_snap = TechState::default();
        tech_snap.phase = TechSessionPhase::Active;
        tech_snap.active_code = "600487".into();
        tech_snap.join_url = "https://support.kabronkline.com/join/600487".into();

        // Even with non-zero dimensions, `!has_keyframe` must keep showing Loading card (no DirectBlitRect)
        let canvas_buf = Arc::new(Mutex::new(TechCanvasBuffer {
            width: 32,
            height: 32,
            has_keyframe: false,
            rgba: vec![0u8; 32 * 32 * 4],
            ..Default::default()
        }));
        let (tech_tx, _tech_rx) = mpsc::unbounded_channel();

        let raw_input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1024.0, 720.0))),
            ..Default::default()
        };

        let mut blit_before = None;
        let mut used_height = 0.0_f32;
        for _ in 0..2 {
            let out = ctx.run_ui(raw_input.clone(), |ui| {
                let (_, blit) = render_technician_viewer(
                    &mut state,
                    ui,
                    &tech_snap,
                    &canvas_buf,
                    &tech_tx,
                    &mut |_| {},
                );
                blit_before = blit;
                used_height = ctx.globally_used_rect().height();
            });
            assert!(!out.shapes.is_empty());
        }
        assert!(blit_before.is_none());
        assert!(
            used_height > 240.0,
            "Expected Loading Guest Desktop card to render cleanly, got height {used_height}"
        );

        // Once has_keyframe = true, viewer emits a valid DirectBlitRect
        {
            let mut g = canvas_buf.lock().unwrap();
            g.has_keyframe = true;
        }
        let mut blit_after = None;
        for _ in 0..2 {
            let _ = ctx.run_ui(raw_input.clone(), |ui| {
                let (_, blit) = render_technician_viewer(
                    &mut state,
                    ui,
                    &tech_snap,
                    &canvas_buf,
                    &tech_tx,
                    &mut |_| {},
                );
                blit_after = blit;
            });
        }
        let req = blit_after.expect("Expected DirectBlitRect once keyframe arrived");
        assert!(req.dst_rect_logical.width() > 200.0);
        assert!(req.dst_rect_logical.height() > 200.0);
    }

    #[test]
    fn maps_remote_cursor_kinds_to_egui_icons() {
        assert_eq!(map_remote_cursor_icon("ew-resize"), egui::CursorIcon::ResizeHorizontal);
        assert_eq!(map_remote_cursor_icon("ns-resize"), egui::CursorIcon::ResizeVertical);
        assert_eq!(map_remote_cursor_icon("nwse-resize"), egui::CursorIcon::ResizeNwSe);
        assert_eq!(map_remote_cursor_icon("nesw-resize"), egui::CursorIcon::ResizeNeSw);
        assert_eq!(map_remote_cursor_icon("text"), egui::CursorIcon::Text);
        assert_eq!(map_remote_cursor_icon("pointer"), egui::CursorIcon::PointingHand);
        assert_eq!(map_remote_cursor_icon("none"), egui::CursorIcon::None);
        assert_eq!(map_remote_cursor_icon("unknown-custom-tag"), egui::CursorIcon::Default);
    }

    #[test]
    fn viewer_renders_uac_banner_ai_approval_and_ai_drawer() {
        let ctx = egui::Context::default();
        let mut state = TechUiState::default();
        state.side_panel = Some(TechSidePanel::Ai);
        let mut tech_snap = TechState::default();
        tech_snap.phase = TechSessionPhase::Active;
        tech_snap.active_code = "123456".into();
        tech_snap.join_url = "https://support.kabronkline.com/join/123456".into();
        tech_snap.desktop_state = Some(crate::win_uac::DesktopStateSnapshot {
            active_desktop: "Winlogon".into(),
            uac_prompt_active: true,
            is_elevated: true,
            can_interact_with_uac: true,
            is_system: true,
            service_state: "running".into(),
            active_console_user: Some("alice".into()),
        });
        tech_snap.pending_ai_approvals.push(crate::tech_mcp::PendingAiApproval {
            id: "req-1".into(),
            tool: "write_registry".into(),
            summary: "Write registry HKLM\\SOFTWARE\\Test".into(),
        });
        let canvas_buf = Arc::new(Mutex::new(TechCanvasBuffer::default()));
        let (tech_tx, _tech_rx) = mpsc::unbounded_channel();
        let raw_input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 760.0))),
            ..Default::default()
        };
        let mut rendered = false;
        for _ in 0..2 {
            let out = ctx.run_ui(raw_input.clone(), |ui| {
                let _ = render_technician_viewer(&mut state, ui, &tech_snap, &canvas_buf, &tech_tx, &mut |_| {});
                rendered = true;
            });
            assert!(!out.shapes.is_empty());
        }
        assert!(rendered);
    }

    fn sample_guest_info(platform: &str) -> crate::protocol::GuestInfo {
        crate::protocol::GuestInfo {
            hostname: "HOST".into(),
            platform: platform.into(),
            os_version: "11".into(),
            arch: "x64".into(),
            username: "user".into(),
            app_version: "2.2.0".into(),
            device_id: None,
            displays: Vec::new(),
            capabilities: None,
            shells: None,
            is_elevated: Some(false),
            can_elevate: Some(true),
            is_system: Some(false),
            service_state: Some("not_installed".into()),
            active_desktop: Some("Default".into()),
            uac_prompt_active: Some(false),
            uac_secure_desktop_enabled: Some(true),
            can_interact_with_uac: Some(false),
            active_console_user: None,
            permissions_granted: None,
        }
    }

    #[test]
    fn classifies_windows_uac_modes_accurately() {
        assert_eq!(classify_windows_uac_mode(None, None), None);
        assert_eq!(classify_windows_uac_mode(Some(&sample_guest_info("darwin")), None), None);
        assert_eq!(classify_windows_uac_mode(Some(&sample_guest_info("ios")), None), None);

        let mut g = sample_guest_info("win32");
        assert_eq!(
            classify_windows_uac_mode(Some(&g), None),
            Some(WindowsUacMode::OffUserUpgradeable)
        );

        g.can_elevate = Some(false);
        assert_eq!(
            classify_windows_uac_mode(Some(&g), None),
            Some(WindowsUacMode::OffStandardUser)
        );

        g.is_elevated = Some(true);
        g.uac_secure_desktop_enabled = Some(true);
        g.can_interact_with_uac = Some(false);
        assert_eq!(
            classify_windows_uac_mode(Some(&g), None),
            Some(WindowsUacMode::OffAdminBlocked)
        );

        g.uac_secure_desktop_enabled = Some(false);
        g.can_interact_with_uac = Some(true);
        assert_eq!(
            classify_windows_uac_mode(Some(&g), None),
            Some(WindowsUacMode::ActiveAdminNoSecDesk)
        );

        g.is_system = Some(true);
        assert_eq!(
            classify_windows_uac_mode(Some(&g), None),
            Some(WindowsUacMode::ActiveSystem)
        );

        // desktop_state overrides stale guest_info
        let stale = sample_guest_info("win32");
        let live = crate::win_uac::DesktopStateSnapshot {
            active_desktop: "Winlogon".into(),
            uac_prompt_active: true,
            can_interact_with_uac: true,
            is_system: true,
            is_elevated: true,
            service_state: "running".into(),
            active_console_user: Some("alice".into()),
        };
        assert_eq!(
            classify_windows_uac_mode(Some(&stale), Some(&live)),
            Some(WindowsUacMode::ActiveSystem)
        );
    }

    #[test]
    fn viewer_renders_standard_user_uac_banner_and_sysinfo_panel() {
        let ctx = egui::Context::default();
        let mut state = TechUiState::default();
        state.side_panel = Some(TechSidePanel::SysInfo);
        let mut tech_snap = TechState::default();
        tech_snap.phase = TechSessionPhase::Active;
        tech_snap.active_code = "654321".into();
        tech_snap.join_url = "https://support.kabronkline.com/join/654321".into();
        let mut g = sample_guest_info("win32");
        g.can_elevate = Some(false);
        g.uac_prompt_active = Some(true);
        g.can_interact_with_uac = Some(false);
        tech_snap.guest_info = Some(g);
        let canvas_buf = Arc::new(Mutex::new(TechCanvasBuffer::default()));
        let (tech_tx, _tech_rx) = mpsc::unbounded_channel();
        let raw_input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 760.0))),
            ..Default::default()
        };
        for _ in 0..2 {
            let out = ctx.run_ui(raw_input.clone(), |ui| {
                let _ = render_technician_viewer(
                    &mut state,
                    ui,
                    &tech_snap,
                    &canvas_buf,
                    &tech_tx,
                    &mut |_| {},
                );
            });
            assert!(!out.shapes.is_empty());
        }
    }

    #[test]
    fn desktop_auth_pkce_generates_valid_nonce_verifier_and_sha256_challenge() {
        let (nonce, verifier, challenge) = build_desktop_auth_pkce();
        assert_eq!(nonce.len(), 32);
        assert!(nonce.chars().all(|c| c.is_ascii_hexdigit()));
        assert!(verifier.len() >= 43);
        assert!(verifier
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        let expected_challenge = B64URL.encode(Sha256::digest(verifier.as_bytes()));
        assert_eq!(challenge, expected_challenge);
    }
}
