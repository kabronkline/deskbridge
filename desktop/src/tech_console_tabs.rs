use crate::config::ConfigPatch;
use crate::errors::AppError;
use crate::protocol::{
    format_device_id, format_session_code, is_valid_session_code, normalize_session_code,
};
use crate::session::{SharedState, UiCommand};
use crate::tech_mcp::AiCopilotMode;
use crate::tech_session::{TechCommand, TechState};
use crate::tech_ui::{TechConsoleTab, TechUiState};
use crate::ui::{
    badge, card_frame, primary_btn, secondary_btn, status_badge, AMBER, AMBER_SOFT, AMBER_TEXT,
    BG_CARD, BG_CONTROL, BG_INSET, BORDER_SUBTLE, EMERALD, EMERALD_SOFT, EMERALD_TEXT, INDIGO,
    RED_SOFT, RED_TEXT, SKY, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use egui::{Color32, FontId, RichText};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

pub fn copy_to_clipboard(text: &str) {
    if let Ok(mut cb) = arboard::Clipboard::new() {
        let _ = cb.set_text(text.to_string());
    }
}

pub fn render_console_tab_bar(
    state: &mut TechUiState,
    ui: &mut egui::Ui,
    tech_snap: &TechState,
    tech_tx: &mpsc::UnboundedSender<TechCommand>,
) {
    let is_admin = tech_snap.billing.as_ref().is_some_and(|b| b.is_admin);
    if state.console_tab == TechConsoleTab::Admin && !is_admin {
        state.console_tab = TechConsoleTab::Sessions;
    }

    ui.horizontal_wrapped(|ui| {
        let mut tabs = vec![
            (TechConsoleTab::Sessions, "Sessions"),
            (TechConsoleTab::Devices, "Devices"),
            (TechConsoleTab::AiMcp, "AI & MCP"),
            (TechConsoleTab::BillingSettings, "Billing & Settings"),
        ];
        if is_admin {
            tabs.push((TechConsoleTab::Admin, "Admin"));
        }
        for (tab, label) in tabs {
            let active = state.console_tab == tab;
            let txt = RichText::new(label)
                .size(13.5)
                .strong()
                .color(if active { TEXT_PRIMARY } else { TEXT_SECONDARY });
            let btn = egui::Button::new(txt)
                .fill(if active { INDIGO } else { BG_CONTROL })
                .stroke(egui::Stroke::new(
                    1.0_f32,
                    if active { SKY } else { BORDER_SUBTLE },
                ))
                .corner_radius(egui::CornerRadius::same(8))
                .min_size(egui::Vec2::new(0.0, 32.0));
            if ui.add(btn).clicked() {
                state.console_tab = tab;
                if tab == TechConsoleTab::AiMcp {
                    let _ = tech_tx.send(TechCommand::RefreshMcpData);
                } else if tab == TechConsoleTab::Admin {
                    let _ = tech_tx.send(TechCommand::LoadAdminOverview);
                    let _ = tech_tx.send(TechCommand::LoadAdminUsers {
                        q: state.admin_search_draft.clone(),
                    });
                }
            }
        }
    });
}

pub fn render_sessions_tab(
    state: &mut TechUiState,
    ui: &mut egui::Ui,
    base_url: &str,
    snap: &SharedState,
    tech_snap: &TechState,
    tech_tx: &mpsc::UnboundedSender<TechCommand>,
    toast_fn: &mut dyn FnMut(&str),
) {
    if !state.security_key_init_done {
        state.create_use_security_key = snap.config.preferences.technician.use_security_key_by_default;
        state.security_key_init_done = true;
    }

    card_frame(ui, BG_CARD, BORDER_SUBTLE, |ui| {
        ui.label(
            RichText::new("Start New Support Session")
                .font(FontId::proportional(16.0))
                .strong()
                .color(TEXT_PRIMARY),
        );
        ui.add_space(4.0);
        ui.label(
            RichText::new("Generate a 6-digit support code and share the invite link (with optional #k= E2EE security key) — or open the native viewer immediately.")
                .size(12.5)
                .color(TEXT_MUTED),
        );
        ui.add_space(8.0);
        ui.add(
            egui::TextEdit::singleline(&mut state.session_note_draft)
                .desired_width(f32::INFINITY)
                .hint_text("Optional note (e.g. Accounting PC)"),
        );
        ui.add_space(6.0);
        ui.checkbox(
            &mut state.create_use_security_key,
            "Include E2EE Security Key (#k=) in invite link",
        );
        ui.add_space(8.0);
        ui.add_enabled_ui(!tech_snap.busy_action, |ui| {
            ui.horizontal_wrapped(|ui| {
                if primary_btn(ui, "Generate Support Code", SKY).clicked() {
                    let note = state.session_note_draft.clone();
                    state.session_note_draft.clear();
                    let _ = tech_tx.send(TechCommand::CreateSession {
                        note,
                        use_security_key: state.create_use_security_key,
                        open_viewer: false,
                    });
                }
                if primary_btn(ui, "Create & Open Viewer", EMERALD).clicked() {
                    let note = state.session_note_draft.clone();
                    state.session_note_draft.clear();
                    let _ = tech_tx.send(TechCommand::CreateSession {
                        note,
                        use_security_key: state.create_use_security_key,
                        open_viewer: true,
                    });
                }
            });
        });
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut state.open_code_draft)
                    .font(FontId::monospace(14.0))
                    .desired_width(110.0)
                    .hint_text("000-000"),
            );
            if secondary_btn(ui, "Open Existing Code").clicked() {
                let clean = normalize_session_code(&state.open_code_draft);
                if is_valid_session_code(&clean) {
                    state.open_code_draft.clear();
                    let _ = tech_tx.send(TechCommand::OpenSession {
                        code: clean,
                        psk: None,
                        note: None,
                    });
                } else {
                    toast_fn("Enter 6 digits");
                }
            }
        });
    });

    ui.add_space(12.0);

    // Active Support Sessions
    let active_sessions: Vec<_> = tech_snap
        .sessions
        .iter()
        .filter(|s| s.status != "ended")
        .collect();
    if !active_sessions.is_empty() {
        card_frame(ui, BG_CARD, BORDER_SUBTLE, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!("Active Support Sessions ({})", active_sessions.len()))
                        .font(FontId::proportional(15.5))
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                badge(ui, "Live updating every 4s", BG_INSET, TEXT_MUTED);
            });
            ui.add_space(8.0);
            for sess in active_sessions {
                let is_recent = tech_snap.last_created_code.as_deref() == Some(sess.code.as_str());
                let border = match sess.status.as_str() {
                    "active" => EMERALD,
                    "pending_consent" => SKY,
                    _ if is_recent => INDIGO,
                    _ => BORDER_SUBTLE,
                };
                card_frame(ui, BG_INSET, border, |ui| {
                    let disp_code = if sess.formatted_code.is_empty() {
                        format_session_code(&sess.code)
                    } else {
                        sess.formatted_code.clone()
                    };
                    let psk_opt = tech_snap.session_psks.get(&sess.code).cloned();
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(&disp_code)
                                .font(FontId::monospace(18.0))
                                .strong()
                                .color(SKY),
                        );
                        match sess.status.as_str() {
                            "active" => status_badge(ui, "Guest Connected — Ready", EMERALD, EMERALD_SOFT, EMERALD_TEXT),
                            "pending_consent" => status_badge(ui, "Guest Joined — Waiting to Accept", SKY, Color32::from_rgb(12, 45, 72), TEXT_PRIMARY),
                            "waiting" => status_badge(ui, "Waiting for Guest", AMBER, AMBER_SOFT, AMBER_TEXT),
                            "paused" => status_badge(ui, "Paused", AMBER, AMBER_SOFT, AMBER_TEXT),
                            other => status_badge(ui, other, TEXT_MUTED, BG_CONTROL, TEXT_SECONDARY),
                        }
                        if psk_opt.is_some() {
                            badge(ui, "#k= PSK", EMERALD_SOFT, EMERALD_TEXT);
                        }
                        if let Some(note) = &sess.note {
                            ui.label(RichText::new(note).color(TEXT_PRIMARY));
                        }
                        if let Some(host) = &sess.guest_hostname {
                            ui.label(RichText::new(host).size(12.0).color(TEXT_MUTED));
                        }
                    });
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        let (btn_lbl, btn_col) = match sess.status.as_str() {
                            "active" => ("Open Viewer — Guest Connected", EMERALD),
                            "pending_consent" => ("Open Viewer — Awaiting Accept", SKY),
                            _ => ("Open Viewer", INDIGO),
                        };
                        if primary_btn(ui, btn_lbl, btn_col).clicked() {
                            let _ = tech_tx.send(TechCommand::OpenSession {
                                code: sess.code.clone(),
                                psk: psk_opt.clone(),
                                note: sess.note.clone(),
                            });
                        }
                        if secondary_btn(ui, "Copy Code").clicked() {
                            copy_to_clipboard(&disp_code);
                            toast_fn("Code copied");
                        }
                        if secondary_btn(ui, "Copy Invite Link").clicked() {
                            let invite_url = format!(
                                "{base_url}/join/{}{}",
                                sess.code,
                                psk_opt
                                    .as_deref()
                                    .map(|k| format!("#k={k}"))
                                    .unwrap_or_default()
                            );
                            copy_to_clipboard(&invite_url);
                            toast_fn("Invite link copied");
                        }
                        if secondary_btn(ui, "End").clicked() {
                            let _ = tech_tx.send(TechCommand::EndSessionByCode(sess.code.clone()));
                        }
                    });
                });
                ui.add_space(6.0);
            }
        });
        ui.add_space(12.0);
    }

    // Session History
    let is_pro = tech_snap.billing.as_ref().is_some_and(|b| b.unlimited)
        || tech_snap
            .history_policy
            .as_ref()
            .is_some_and(|h| h.tier == "pro");
    card_frame(ui, BG_CARD, BORDER_SUBTLE, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Session History")
                    .font(FontId::proportional(15.5))
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            if is_pro {
                badge(ui, "Pro · 1-Year History", EMERALD_SOFT, EMERALD_TEXT);
            } else {
                badge(ui, "Free · Last 5 ended sessions", BG_INSET, TEXT_MUTED);
            }
            if is_pro {
                if secondary_btn(ui, "Export CSV").clicked() {
                    let _ = tech_tx.send(TechCommand::ExportHistoryCsv);
                    toast_fn("Exporting CSV to Downloads...");
                }
            }
        });
        ui.add_space(8.0);
        if is_pro {
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut state.history_search_draft)
                        .desired_width(240.0)
                        .hint_text("Search code, note, host..."),
                );
                if primary_btn(ui, "Search", INDIGO).clicked() {
                    let _ = tech_tx.send(TechCommand::LoadSessionHistory {
                        query: state.history_search_draft.clone(),
                        cursor: None,
                        append: false,
                    });
                }
                if !state.history_search_draft.is_empty() && secondary_btn(ui, "Clear").clicked() {
                    state.history_search_draft.clear();
                    let _ = tech_tx.send(TechCommand::LoadSessionHistory {
                        query: String::new(),
                        cursor: None,
                        append: false,
                    });
                }
            });
            ui.add_space(8.0);
        }

        if tech_snap.history_loading {
            ui.spinner();
        }
        let rows = if !tech_snap.history_sessions.is_empty() || !tech_snap.history_query.is_empty() {
            &tech_snap.history_sessions
        } else {
            &tech_snap.sessions
        };
        if rows.is_empty() {
            ui.label(
                RichText::new("No sessions found.")
                    .size(12.5)
                    .color(TEXT_MUTED),
            );
        } else {
            for s in rows.iter().take(40) {
                let code_fmt = if s.formatted_code.is_empty() {
                    format_session_code(&s.code)
                } else {
                    s.formatted_code.clone()
                };
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(&code_fmt)
                            .font(FontId::monospace(13.0))
                            .strong()
                            .color(SKY),
                    );
                    badge(
                        ui,
                        &s.status,
                        if s.status == "active" {
                            EMERALD_SOFT
                        } else {
                            BG_INSET
                        },
                        if s.status == "active" {
                            EMERALD_TEXT
                        } else {
                            TEXT_SECONDARY
                        },
                    );
                    if s.unattended {
                        badge(ui, "Unattended", BG_INSET, SKY);
                    }
                    let label = s
                        .note
                        .as_deref()
                        .filter(|v| !v.is_empty())
                        .or(s.guest_hostname.as_deref())
                        .unwrap_or("—");
                    ui.label(RichText::new(label).size(12.5).color(TEXT_PRIMARY));
                    if let Some(reason) = &s.end_reason {
                        ui.label(RichText::new(reason).size(11.5).color(TEXT_MUTED));
                    }
                });
                ui.add_space(4.0);
            }
        }
        if is_pro {
            if let Some(cursor) = tech_snap.history_next_cursor {
                ui.add_space(6.0);
                if secondary_btn(ui, "Load Older History").clicked() {
                    let _ = tech_tx.send(TechCommand::LoadSessionHistory {
                        query: tech_snap.history_query.clone(),
                        cursor: Some(cursor),
                        append: true,
                    });
                }
            }
        }
    });
}

pub fn render_devices_tab(
    state: &mut TechUiState,
    ui: &mut egui::Ui,
    tech_snap: &TechState,
    tech_tx: &mpsc::UnboundedSender<TechCommand>,
) {
    card_frame(ui, BG_CARD, BORDER_SUBTLE, |ui| {
        ui.label(
            RichText::new("Connect by 9-Digit Device ID")
                .font(FontId::proportional(16.0))
                .strong()
                .color(TEXT_PRIMARY),
        );
        ui.add_space(4.0);
        ui.label(
            RichText::new("Wake any unattended Mac or Windows PC (with optional passcode for E2EE verification).")
                .size(12.5)
                .color(TEXT_MUTED),
        );
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut state.manual_device_id_draft)
                    .font(FontId::monospace(14.0))
                    .desired_width(150.0)
                    .hint_text("000-000-000"),
            );
            ui.add(
                egui::TextEdit::singleline(&mut state.manual_passcode_draft)
                    .password(true)
                    .desired_width(160.0)
                    .hint_text("Passcode (optional)"),
            );
            ui.add_enabled_ui(!tech_snap.busy_action, |ui| {
                if primary_btn(ui, "Wake & Connect", EMERALD).clicked() {
                    let id = state.manual_device_id_draft.clone();
                    let pass = (!state.manual_passcode_draft.trim().is_empty())
                        .then(|| state.manual_passcode_draft.clone());
                    let _ = tech_tx.send(TechCommand::ConnectDevice {
                        device_id: id,
                        passcode: pass,
                    });
                }
            });
        });
    });

    ui.add_space(12.0);

    card_frame(ui, BG_CARD, BORDER_SUBTLE, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(format!(
                    "My Unattended Devices ({} online / {} total)",
                    tech_snap.devices_online_count, tech_snap.devices_total_count
                ))
                .font(FontId::proportional(15.5))
                .strong()
                .color(TEXT_PRIMARY),
            );
            ui.add_space(8.0);
            ui.add(
                egui::TextEdit::singleline(&mut state.device_search_draft)
                    .desired_width(220.0)
                    .hint_text("Filter devices..."),
            );
        });
        ui.add_space(8.0);
        let q = state.device_search_draft.trim().to_ascii_lowercase();
        let matching: Vec<_> = tech_snap
            .devices
            .iter()
            .filter(|d| {
                q.is_empty()
                    || d.name.to_ascii_lowercase().contains(&q)
                    || d.hostname.to_ascii_lowercase().contains(&q)
                    || d.device_id.contains(&q)
            })
            .collect();

        if matching.is_empty() {
            ui.label(
                RichText::new("No unattended devices found. Enable Unattended Access on any Guest computer while signed in.")
                    .size(12.5)
                    .color(TEXT_MUTED),
            );
        } else {
            for dev in matching {
                let live_sess = tech_snap
                    .sessions
                    .iter()
                    .find(|s| s.status != "ended" && s.device_id.as_deref() == Some(dev.device_id.as_str()));
                card_frame(ui, BG_INSET, BORDER_SUBTLE, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        status_badge(
                            ui,
                            if dev.online { "Online" } else { "Offline" },
                            if dev.online { EMERALD } else { TEXT_MUTED },
                            if dev.online { EMERALD_SOFT } else { BG_CONTROL },
                            if dev.online { EMERALD_TEXT } else { TEXT_MUTED },
                        );
                        ui.label(RichText::new(&dev.name).strong().color(TEXT_PRIMARY));
                        ui.label(
                            RichText::new(format!(
                                "{} · {} {}",
                                format_device_id(&dev.device_id),
                                dev.platform,
                                dev.os_version
                            ))
                            .size(12.0)
                            .color(TEXT_MUTED),
                        );
                        if let Some(ls) = live_sess {
                            badge(
                                ui,
                                &format!("Live {} ({})", format_session_code(&ls.code), ls.status),
                                EMERALD_SOFT,
                                EMERALD_TEXT,
                            );
                        }
                    });
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        if let Some(ls) = live_sess {
                            if primary_btn(ui, "Open Live Viewer", EMERALD).clicked() {
                                let _ = tech_tx.send(TechCommand::OpenSession {
                                    code: ls.code.clone(),
                                    psk: tech_snap.session_psks.get(&ls.code).cloned(),
                                    note: ls.note.clone(),
                                });
                            }
                        } else {
                            let pass_entry = state
                                .device_passcodes
                                .entry(dev.device_id.clone())
                                .or_default();
                            ui.add(
                                egui::TextEdit::singleline(pass_entry)
                                    .password(true)
                                    .desired_width(140.0)
                                    .hint_text("Passcode (E2EE)"),
                            );
                            let can_conn = dev.online && !tech_snap.busy_action;
                            ui.add_enabled_ui(can_conn, |ui| {
                                if primary_btn(ui, "Connect", EMERALD).clicked() {
                                    let pass = state
                                        .device_passcodes
                                        .get(&dev.device_id)
                                        .map(|s| s.trim().to_string())
                                        .filter(|s| !s.is_empty());
                                    let _ = tech_tx.send(TechCommand::ConnectDevice {
                                        device_id: dev.device_id.clone(),
                                        passcode: pass,
                                    });
                                }
                            });
                        }
                        if secondary_btn(ui, "Remove").clicked() {
                            let _ = tech_tx.send(TechCommand::RemoveDevice(dev.device_id.clone()));
                        }
                    });
                });
                ui.add_space(6.0);
            }
        }
    });
}

pub fn render_ai_mcp_tab(
    state: &mut TechUiState,
    ui: &mut egui::Ui,
    base_url: &str,
    tech_snap: &TechState,
    tech_tx: &mpsc::UnboundedSender<TechCommand>,
    toast_fn: &mut dyn FnMut(&str),
) {
    let mcp_url = format!("{base_url}/mcp");
    let auth_url = format!("{base_url}/oauth/authorize");
    let token_url = format!("{base_url}/oauth/token");

    card_frame(ui, BG_CARD, BORDER_SUBTLE, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("AI Co-Pilot & Remote MCP Setup")
                    .font(FontId::proportional(16.5))
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            badge(ui, "OAuth 2.1 + PKCE", EMERALD_SOFT, EMERALD_TEXT);
            badge(ui, "Native Bridge Built-In", BG_INSET, SKY);
        });
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(
                RichText::new("Point ChatGPT, Claude, Gemini, Antigravity, Cursor, or VS Code to your DeskBridge MCP URL. Keep a session open right here in the native Desktop app to bridge end-to-end encrypted tool calls — no browser tab required.")
                    .size(12.5)
                    .color(TEXT_SECONDARY),
            )
            .wrap(),
        );
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("MCP URL:").strong().color(TEXT_MUTED));
            ui.label(RichText::new(&mcp_url).font(FontId::monospace(12.5)).color(SKY));
            if primary_btn(ui, "Copy URL", SKY).clicked() {
                copy_to_clipboard(&mcp_url);
                toast_fn("MCP URL copied");
            }
            if secondary_btn(ui, "Test Connection").clicked() {
                let _ = tech_tx.send(TechCommand::TestMcpHealth);
            }
        });
        if let Some(health) = &tech_snap.mcp_health {
            ui.add_space(6.0);
            badge(
                ui,
                &health.message,
                if health.ok { EMERALD_SOFT } else { RED_SOFT },
                if health.ok { EMERALD_TEXT } else { RED_TEXT },
            );
        }

        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            for (id, label) in [
                ("chatgpt", "ChatGPT Web"),
                ("claude", "Claude Web & Desktop"),
                ("gemini", "Gemini Web & CLI"),
                ("antigravity", "Antigravity"),
                ("claude_code", "Claude Code"),
                ("cursor", "Cursor"),
                ("vscode", "VS Code"),
                ("more", "More Clients"),
            ] {
                let active = state.mcp_client_tab == id;
                let btn = egui::Button::new(
                    RichText::new(label)
                        .size(12.0)
                        .color(if active { TEXT_PRIMARY } else { TEXT_SECONDARY }),
                )
                .fill(if active { INDIGO } else { BG_CONTROL })
                .corner_radius(egui::CornerRadius::same(6));
                if ui.add(btn).clicked() {
                    state.mcp_client_tab = id.to_string();
                }
            }
        });
        ui.add_space(8.0);
        card_frame(ui, BG_INSET, BORDER_SUBTLE, |ui| match state.mcp_client_tab.as_str() {
            "chatgpt" => {
                ui.add(egui::Label::new(RichText::new("In ChatGPT (Settings -> Connectors -> Add MCP Server), paste the MCP URL above and choose OAuth. Dynamic registration & PKCE are automatic — or create a static OAuth app below.").size(12.5).color(TEXT_SECONDARY)).wrap());
                ui.add_space(4.0);
                if secondary_btn(ui, "Open ChatGPT").clicked() {
                    let _ = open::that("https://chatgpt.com/");
                }
            }
            "claude" => {
                ui.add(egui::Label::new(RichText::new("In claude.ai (Settings -> Integrations -> Add Custom Connector), paste the MCP URL above and click Connect. Works on both Claude Web and Claude Desktop.").size(12.5).color(TEXT_SECONDARY)).wrap());
                ui.add_space(4.0);
                if secondary_btn(ui, "Open Claude.ai").clicked() {
                    let _ = open::that("https://claude.ai/");
                }
            }
            "gemini" => {
                let cmd = format!("gemini mcp add --transport http deskbridge {mcp_url}");
                ui.add(egui::Label::new(RichText::new("For Gemini Web/Enterprise, create a static OAuth app below and paste Client ID, Secret, Authorization URL, and Token URL. For Gemini CLI, run:").size(12.5).color(TEXT_SECONDARY)).wrap());
                ui.label(RichText::new(&cmd).font(FontId::monospace(11.5)).color(SKY));
                if secondary_btn(ui, "Copy Gemini CLI Command").clicked() {
                    copy_to_clipboard(&cmd);
                    toast_fn("Copied");
                }
            }
            "antigravity" => {
                let cmd = format!("agy mcp add --type http deskbridge {mcp_url}");
                let json_cfg = serde_json::to_string_pretty(&serde_json::json!({
                    "mcpServers": { "deskbridge": { "serverUrl": mcp_url } }
                }))
                .unwrap_or_default();
                if crate::autostart::is_mas_sandboxed() {
                    ui.add(
                        egui::Label::new(
                            RichText::new("Mac App Store App Sandbox restricts writing directly to ~/.gemini. Run this command in Terminal or paste the JSON into ~/.gemini/config/mcp_config.json:")
                                .size(12.5)
                                .color(TEXT_SECONDARY),
                        )
                        .wrap(),
                    );
                    ui.add_space(4.0);
                    ui.label(RichText::new(&cmd).font(FontId::monospace(11.5)).color(SKY));
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        if primary_btn(ui, "Copy agy Command", EMERALD).clicked() {
                            copy_to_clipboard(&cmd);
                            toast_fn("Copied");
                        }
                        if secondary_btn(ui, "Copy mcp_config.json").clicked() {
                            copy_to_clipboard(&json_cfg);
                            toast_fn("Copied");
                        }
                    });
                } else {
                    ui.add(egui::Label::new(RichText::new("Configure Antigravity automatically in ~/.gemini/config/mcp_config.json with one click:").size(12.5).color(TEXT_SECONDARY)).wrap());
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        if primary_btn(ui, "Configure Antigravity Now", EMERALD).clicked() {
                            let _ = tech_tx.send(TechCommand::ConfigureAntigravityLocal);
                        }
                        if secondary_btn(ui, "Copy agy Command").clicked() {
                            copy_to_clipboard(&cmd);
                            toast_fn("Copied");
                        }
                    });
                }
            }
            "claude_code" => {
                let cmd = format!("claude mcp add --scope user --transport http deskbridge {mcp_url}");
                ui.label(RichText::new(&cmd).font(FontId::monospace(11.5)).color(SKY));
                if secondary_btn(ui, "Copy Command").clicked() {
                    copy_to_clipboard(&cmd);
                    toast_fn("Copied");
                }
            }
            "cursor" => {
                let json_cfg = serde_json::json!({ "mcpServers": { "deskbridge": { "url": mcp_url } } }).to_string();
                let encoded = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, json_cfg.as_bytes());
                let deep = format!("cursor://anysphere.cursor-deeplink/mcp/install?name=deskbridge&config={}", url::form_urlencoded::byte_serialize(encoded.as_bytes()).collect::<String>());
                ui.horizontal_wrapped(|ui| {
                    if primary_btn(ui, "Add to Cursor", SKY).clicked() {
                        let _ = open::that(&deep);
                    }
                    if secondary_btn(ui, "Copy cursor JSON").clicked() {
                        copy_to_clipboard(&json_cfg);
                        toast_fn("Copied");
                    }
                });
            }
            "vscode" => {
                let inner = serde_json::json!({ "name": "deskbridge", "type": "http", "url": mcp_url }).to_string();
                let deep = format!("vscode:mcp/install?{}", url::form_urlencoded::byte_serialize(inner.as_bytes()).collect::<String>());
                ui.horizontal_wrapped(|ui| {
                    if primary_btn(ui, "Install in VS Code", SKY).clicked() {
                        let _ = open::that(&deep);
                    }
                    if secondary_btn(ui, "Copy JSON").clicked() {
                        copy_to_clipboard(&inner);
                        toast_fn("Copied");
                    }
                });
            }
            _ => {
                ui.label(RichText::new(format!("Authorization URL: {auth_url}")).font(FontId::monospace(11.5)).color(TEXT_SECONDARY));
                ui.label(RichText::new(format!("Token URL: {token_url}")).font(FontId::monospace(11.5)).color(TEXT_SECONDARY));
                ui.label(RichText::new("Scope: deskbridge:mcp").font(FontId::monospace(11.5)).color(TEXT_SECONDARY));
                ui.horizontal_wrapped(|ui| {
                    if secondary_btn(ui, "Copy Auth URL").clicked() {
                        copy_to_clipboard(&auth_url);
                        toast_fn("Copied");
                    }
                    if secondary_btn(ui, "Copy Token URL").clicked() {
                        copy_to_clipboard(&token_url);
                        toast_fn("Copied");
                    }
                });
            }
        });
    });

    // Revealed one-time secrets
    if let Some(created) = &tech_snap.revealed_oauth_client {
        ui.add_space(10.0);
        card_frame(ui, EMERALD_SOFT, EMERALD, |ui| {
            ui.label(RichText::new(format!("New OAuth App: {}", created.client.client_name)).strong().color(TEXT_PRIMARY));
            ui.label(RichText::new(format!("Client ID: {}", created.client.client_id)).font(FontId::monospace(11.5)).color(EMERALD_TEXT));
            ui.label(RichText::new(format!("Client Secret: {}", created.client_secret)).font(FontId::monospace(11.5)).color(EMERALD_TEXT));
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if secondary_btn(ui, "Copy Client ID").clicked() {
                    copy_to_clipboard(&created.client.client_id);
                    toast_fn("Client ID copied");
                }
                if secondary_btn(ui, "Copy Client Secret").clicked() {
                    copy_to_clipboard(&created.client_secret);
                    toast_fn("Client Secret copied");
                }
                if secondary_btn(ui, "Dismiss").clicked() {
                    let _ = tech_tx.send(TechCommand::DismissRevealedSecrets);
                }
            });
        });
    }
    if let Some((name, raw)) = &tech_snap.revealed_api_token {
        ui.add_space(10.0);
        card_frame(ui, EMERALD_SOFT, EMERALD, |ui| {
            ui.label(RichText::new(format!("New API Token ({name}) — copy now:")).strong().color(TEXT_PRIMARY));
            ui.label(RichText::new(raw).font(FontId::monospace(11.5)).color(EMERALD_TEXT));
            ui.horizontal_wrapped(|ui| {
                if secondary_btn(ui, "Copy Token").clicked() {
                    copy_to_clipboard(raw);
                    toast_fn("Token copied");
                }
                if secondary_btn(ui, "Dismiss").clicked() {
                    let _ = tech_tx.send(TechCommand::DismissRevealedSecrets);
                }
            });
        });
    }

    ui.add_space(12.0);
    // Connected OAuth Grants
    card_frame(ui, BG_CARD, BORDER_SUBTLE, |ui| {
        ui.label(RichText::new(format!("Connected AI Apps ({})", tech_snap.oauth_grants.len())).strong().color(TEXT_PRIMARY));
        ui.add_space(6.0);
        if tech_snap.oauth_grants.is_empty() {
            ui.label(RichText::new("No OAuth AI apps connected yet.").size(12.5).color(TEXT_MUTED));
        } else {
            for g in &tech_snap.oauth_grants {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(&g.client_name).strong().color(TEXT_PRIMARY));
                    badge(ui, &g.scope, BG_INSET, TEXT_MUTED);
                    if secondary_btn(ui, "Disconnect").clicked() {
                        let _ = tech_tx.send(TechCommand::RevokeOAuthGrant(g.id.clone()));
                    }
                });
                ui.add_space(4.0);
            }
        }
    });

    ui.add_space(12.0);
    // Static OAuth App Credentials
    card_frame(ui, BG_CARD, BORDER_SUBTLE, |ui| {
        ui.label(RichText::new("Static OAuth App Credentials (ChatGPT / Claude / Gemini Web)").strong().color(TEXT_PRIMARY));
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("oauth_preset_combo")
                .selected_text(&state.oauth_preset_draft)
                .show_ui(ui, |ui| {
                    for preset in ["all_web", "chatgpt_web", "claude_web", "gemini_web", "custom"] {
                        ui.selectable_value(&mut state.oauth_preset_draft, preset.into(), preset);
                    }
                });
            ui.add(
                egui::TextEdit::singleline(&mut state.oauth_app_name_draft)
                    .desired_width(180.0)
                    .hint_text("App label (optional)"),
            );
            if primary_btn(ui, "Create OAuth App", SKY).clicked() {
                let name = (!state.oauth_app_name_draft.trim().is_empty()).then(|| state.oauth_app_name_draft.clone());
                let redirect_uris = (state.oauth_preset_draft == "custom" && !state.oauth_custom_redirect_draft.trim().is_empty())
                    .then(|| state.oauth_custom_redirect_draft.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect());
                let _ = tech_tx.send(TechCommand::CreateOAuthClient {
                    preset: state.oauth_preset_draft.clone(),
                    name,
                    redirect_uris,
                });
                state.oauth_app_name_draft.clear();
            }
        });
        if state.oauth_preset_draft == "custom" {
            ui.add_space(4.0);
            ui.add(
                egui::TextEdit::singleline(&mut state.oauth_custom_redirect_draft)
                    .desired_width(f32::INFINITY)
                    .hint_text("Comma-separated HTTPS redirect URIs"),
            );
        }
        ui.add_space(6.0);
        for c in &tech_snap.oauth_clients {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(&c.client_name).strong().color(TEXT_PRIMARY));
                ui.label(RichText::new(&c.client_id).font(FontId::monospace(11.0)).color(TEXT_MUTED));
                if secondary_btn(ui, "Delete").clicked() {
                    let _ = tech_tx.send(TechCommand::DeleteOAuthClient(c.client_id.clone()));
                }
            });
            ui.add_space(3.0);
        }
    });

    ui.add_space(12.0);
    // Manual API Tokens (PATs)
    card_frame(ui, BG_CARD, BORDER_SUBTLE, |ui| {
        ui.label(RichText::new("Manual API Tokens (db_pat_)").strong().color(TEXT_PRIMARY));
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut state.new_token_name_draft)
                    .desired_width(200.0)
                    .hint_text("Token name (e.g. Headless CLI)"),
            );
            if primary_btn(ui, "Create Token", INDIGO).clicked() {
                let _ = tech_tx.send(TechCommand::CreateApiToken(state.new_token_name_draft.clone()));
                state.new_token_name_draft.clear();
            }
        });
        ui.add_space(6.0);
        for tok in &tech_snap.api_tokens {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(&tok.name).strong().color(TEXT_PRIMARY));
                ui.label(RichText::new(&tok.token_prefix).font(FontId::monospace(11.0)).color(TEXT_MUTED));
                if secondary_btn(ui, "Revoke").clicked() {
                    let _ = tech_tx.send(TechCommand::RevokeApiToken(tok.id.clone()));
                }
            });
            ui.add_space(3.0);
        }
    });
}

pub fn render_billing_settings_tab(
    ui: &mut egui::Ui,
    snap: &SharedState,
    tech_snap: &TechState,
    cmd_tx: &mpsc::UnboundedSender<UiCommand>,
    tech_tx: &mpsc::UnboundedSender<TechCommand>,
    server_url_draft: &mut String,
    shared: &Arc<Mutex<SharedState>>,
    toast_fn: &mut dyn FnMut(&str),
    open_legal_modal: &mut bool,
) {
    // Plan & Quota Card
    card_frame(ui, BG_CARD, BORDER_SUBTLE, |ui| {
        ui.label(
            RichText::new("Plan & Billing")
                .font(FontId::proportional(16.0))
                .strong()
                .color(TEXT_PRIMARY),
        );
        ui.add_space(6.0);
        if let Some(b) = &tech_snap.billing {
            let provider_tag = match b.billing_provider.as_deref() {
                Some("stripe") => " · Stripe",
                Some("apple") => " · Apple App Store",
                Some("microsoft") => " · Microsoft Store",
                Some("paypal") => " · PayPal",
                _ => "",
            };
            let plan_label = if b.is_admin {
                "Admin · Unlimited Sessions".to_string()
            } else if b.unlimited {
                format!("DeskBridge Pro · Unlimited{provider_tag}")
            } else {
                "Free Tier".to_string()
            };
            badge(
                ui,
                &plan_label,
                if b.unlimited || b.is_admin { EMERALD_SOFT } else { AMBER_SOFT },
                if b.unlimited || b.is_admin { EMERALD_TEXT } else { AMBER_TEXT },
            );
            if b.unlimited && !b.is_admin && b.cancel_at_period_end {
                ui.add_space(3.0);
                ui.label(
                    RichText::new("Subscription cancels at the end of the current billing period.")
                        .size(12.0)
                        .color(AMBER_TEXT),
                );
            }
            if b.subscription_status.as_deref() == Some("past_due") {
                ui.add_space(3.0);
                ui.label(
                    RichText::new("Payment past due — please update your payment method.")
                        .size(12.0)
                        .color(RED_TEXT),
                );
            }
            ui.add_space(4.0);
            if !b.unlimited && !b.is_admin {
                let frac = (b.sessions_used_this_month as f32 / b.monthly_free_limit.max(1) as f32).clamp(0.0, 1.0);
                ui.add(
                    egui::ProgressBar::new(frac)
                        .text(format!("{} / {} sessions used this month", b.sessions_used_this_month, b.monthly_free_limit)),
                );
                ui.add_space(8.0);
                if crate::autostart::is_mas_sandboxed() {
                    let price_lbl = tech_snap
                        .apple_product_price
                        .clone()
                        .unwrap_or_else(|| format!("${:.2}", b.annual_price_usd));
                    ui.horizontal_wrapped(|ui| {
                        ui.add_enabled_ui(!tech_snap.apple_iap_busy, |ui| {
                            if primary_btn(ui, &format!("Subscribe to Pro ({price_lbl}/yr via Apple)"), EMERALD).clicked() {
                                let _ = tech_tx.send(TechCommand::PurchaseApplePro);
                            }
                            if secondary_btn(ui, "Restore Purchases").clicked() {
                                let _ = tech_tx.send(TechCommand::RestoreApplePurchases);
                            }
                        });
                        if secondary_btn(ui, "Refresh Status").clicked() {
                            let _ = tech_tx.send(TechCommand::RefreshAccount);
                            let _ = tech_tx.send(TechCommand::LoadAppleProduct);
                        }
                    });
                    if tech_snap.apple_iap_busy {
                        ui.add_space(4.0);
                        ui.spinner();
                    }
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new("Annual auto-renewing subscription. Payment is charged to your Apple Account at confirmation of purchase and renews automatically unless canceled at least 24 hours before the end of the current period in Apple Account Settings.")
                                .size(11.0)
                                .color(TEXT_MUTED),
                        )
                        .wrap(),
                    );
                    ui.horizontal_wrapped(|ui| {
                        if ui.link("Terms of Use").clicked() {
                            let _ = open::that("https://support.kabronkline.com/terms");
                        }
                        if ui.link("Privacy Policy").clicked() {
                            let _ = open::that("https://support.kabronkline.com/privacy");
                        }
                    });
                } else if crate::autostart::is_msix_packaged() {
                    let price_lbl = tech_snap
                        .ms_store_product_price
                        .clone()
                        .unwrap_or_else(|| format!("${:.2}", b.annual_price_usd));
                    if b.ms_store_iap_configured
                        && b.ms_store_pro_product_id
                            .as_deref()
                            .map(|s| !s.trim().is_empty())
                            .unwrap_or(false)
                    {
                        ui.horizontal_wrapped(|ui| {
                            ui.add_enabled_ui(!tech_snap.ms_store_iap_busy, |ui| {
                                if primary_btn(
                                    ui,
                                    &format!("Subscribe to Pro ({price_lbl}/yr via Microsoft Store)"),
                                    EMERALD,
                                )
                                .clicked()
                                {
                                    let _ = tech_tx.send(TechCommand::PurchaseMsStorePro);
                                }
                                if secondary_btn(ui, "Restore Purchases").clicked() {
                                    let _ = tech_tx.send(TechCommand::RestoreMsStorePurchases);
                                }
                            });
                            if secondary_btn(ui, "Refresh Status").clicked() {
                                let _ = tech_tx.send(TechCommand::RefreshAccount);
                                let _ = tech_tx.send(TechCommand::LoadMsStoreProduct);
                            }
                        });
                        if tech_snap.ms_store_iap_busy {
                            ui.add_space(4.0);
                            ui.spinner();
                        }
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            if secondary_btn(ui, "Refresh Status").clicked() {
                                let _ = tech_tx.send(TechCommand::RefreshAccount);
                            }
                        });
                        ui.add_space(4.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new("In-app Microsoft Store checkout will appear once Store add-on billing is enabled on the server.")
                                    .size(11.5)
                                    .color(TEXT_MUTED),
                            )
                            .wrap(),
                        );
                    }
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new("Microsoft Store edition: annual Pro subscriptions are billed through your Microsoft account and unlock DeskBridge Pro across Windows, macOS, iOS, and Web.")
                                .size(11.0)
                                .color(TEXT_MUTED),
                        )
                        .wrap(),
                    );
                    ui.horizontal_wrapped(|ui| {
                        if ui.link("Terms of Use").clicked() {
                            let _ = open::that("https://support.kabronkline.com/terms");
                        }
                        if ui.link("Privacy Policy").clicked() {
                            let _ = open::that("https://support.kabronkline.com/privacy");
                        }
                    });
                } else {
                    let btn_label = if b.stripe_configured {
                        format!("Subscribe to Pro (${:.0}/yr via Stripe)", b.annual_price_usd)
                    } else {
                        format!("Upgrade to Pro (${:.0}/yr via PayPal)", b.annual_price_usd)
                    };
                    ui.horizontal_wrapped(|ui| {
                        if primary_btn(ui, &btn_label, EMERALD).clicked() {
                            let _ = tech_tx.send(TechCommand::StartProUpgrade);
                        }
                        if secondary_btn(ui, "Refresh Status").clicked() {
                            let _ = tech_tx.send(TechCommand::RefreshAccount);
                        }
                    });
                }
            } else if b.unlimited && !b.is_admin {
                ui.add_space(6.0);
                if b.billing_provider.as_deref() == Some("apple") {
                    ui.horizontal_wrapped(|ui| {
                        if crate::autostart::is_mas_sandboxed() {
                            if primary_btn(ui, "Manage Subscription", SKY).clicked() {
                                let _ = open::that("https://apps.apple.com/account/subscriptions");
                            }
                        } else {
                            ui.label(
                                RichText::new("Managed via Apple App Store — update or cancel in Apple Account Settings.")
                                    .size(12.0)
                                    .color(TEXT_SECONDARY),
                            );
                        }
                        if secondary_btn(ui, "Refresh Status").clicked() {
                            let _ = tech_tx.send(TechCommand::RefreshAccount);
                        }
                    });
                } else if b.billing_provider.as_deref() == Some("microsoft") {
                    ui.horizontal_wrapped(|ui| {
                        if crate::autostart::is_msix_packaged() {
                            if primary_btn(ui, "Manage Subscription", SKY).clicked() {
                                let _ = open::that("https://account.microsoft.com/services");
                            }
                            if secondary_btn(ui, "Sync Store Status").clicked() {
                                let _ = tech_tx.send(TechCommand::RefreshMsStoreStatus);
                            }
                        } else {
                            ui.label(
                                RichText::new("Managed via Microsoft Store — update or cancel in Microsoft Store / Microsoft Account Subscriptions.")
                                    .size(12.0)
                                    .color(TEXT_SECONDARY),
                            );
                        }
                        if secondary_btn(ui, "Refresh Status").clicked() {
                            let _ = tech_tx.send(TechCommand::RefreshAccount);
                        }
                    });
                } else if !crate::autostart::is_store_packaged() && b.stripe_customer_portal_available {
                    ui.horizontal_wrapped(|ui| {
                        if primary_btn(ui, "Manage Subscription & Invoices", SKY).clicked() {
                            let _ = tech_tx.send(TechCommand::OpenBillingPortal);
                        }
                        if secondary_btn(ui, "Refresh Status").clicked() {
                            let _ = tech_tx.send(TechCommand::RefreshAccount);
                        }
                    });
                }
            }
            if !b.receipts.is_empty() {
                ui.add_space(8.0);
                ui.label(RichText::new("Payment Receipts").strong().color(TEXT_PRIMARY));
                for r in &b.receipts {
                    let src = match r.provider.as_deref() {
                        Some("stripe") => "[Stripe] ",
                        Some("apple") => "[Apple] ",
                        Some("microsoft") => "[Microsoft] ",
                        Some("paypal") => "[PayPal] ",
                        Some("admin") => "[Admin] ",
                        _ => "",
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!("{src}{} · {} {}", r.order_id, r.amount, r.currency))
                                .font(FontId::monospace(11.5))
                                .color(TEXT_SECONDARY),
                        );
                        if let Some(inv_url) = &r.invoice_url {
                            if ui.link("Invoice").clicked() {
                                let _ = open::that(inv_url);
                            }
                        }
                    });
                }
            }
        } else {
            ui.label(RichText::new("Click Refresh to load billing status.").color(TEXT_MUTED));
        }
    });

    ui.add_space(12.0);
    // Technician Defaults
    card_frame(ui, BG_CARD, BORDER_SUBTLE, |ui| {
        ui.label(
            RichText::new("Technician Preferences")
                .font(FontId::proportional(16.0))
                .strong()
                .color(TEXT_PRIMARY),
        );
        ui.add_space(6.0);
        let mut prefs = snap.config.preferences.clone();
        let mut changed = false;

        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Default AI Co-Pilot Mode:").color(TEXT_SECONDARY));
            egui::ComboBox::from_id_salt("tech_pref_ai_mode")
                .selected_text(AiCopilotMode::from_str_lossy(&prefs.technician.default_ai_mode).label())
                .show_ui(ui, |ui| {
                    for m in [AiCopilotMode::ApproveWrites, AiCopilotMode::Auto, AiCopilotMode::Off] {
                        if ui.selectable_value(&mut prefs.technician.default_ai_mode, m.as_str().to_string(), m.label()).changed() {
                            changed = true;
                        }
                    }
                });
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Default View Mode:").color(TEXT_SECONDARY));
            egui::ComboBox::from_id_salt("tech_pref_view_mode")
                .selected_text(&prefs.technician.default_view_mode)
                .show_ui(ui, |ui| {
                    for v in ["fit", "actual"] {
                        if ui.selectable_value(&mut prefs.technician.default_view_mode, v.to_string(), v).changed() {
                            changed = true;
                        }
                    }
                });
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Default Side Panel:").color(TEXT_SECONDARY));
            egui::ComboBox::from_id_salt("tech_pref_panel")
                .selected_text(&prefs.technician.default_side_panel)
                .show_ui(ui, |ui| {
                    for p in ["none", "chat", "files", "terminal", "sysinfo", "ai"] {
                        if ui.selectable_value(&mut prefs.technician.default_side_panel, p.to_string(), p).changed() {
                            changed = true;
                        }
                    }
                });
        });
        changed |= ui.checkbox(&mut prefs.technician.start_interactive, "Start viewer with Interactive Control enabled").changed();
        changed |= ui.checkbox(&mut prefs.technician.confirm_power_actions, "Confirm before Reboot / Shutdown / Sign Out").changed();
        changed |= ui.checkbox(&mut prefs.technician.confirm_end_session, "Confirm before ending active session").changed();
        changed |= ui.checkbox(&mut prefs.technician.use_security_key_by_default, "Include #k= E2EE Security Key on new sessions").changed();

        if changed {
            let _ = cmd_tx.send(UiCommand::UpdateConfig(ConfigPatch {
                preferences: Some(prefs),
                ..Default::default()
            }));
            toast_fn("Preferences saved");
        }

        ui.add_space(8.0);
        if secondary_btn(ui, "Terms & Consent Proof").clicked() {
            *open_legal_modal = true;
        }
    });

    ui.add_space(12.0);
    // Server URL
    card_frame(ui, BG_CARD, BORDER_SUBTLE, |ui| {
        ui.label(RichText::new("Server Endpoint").strong().color(TEXT_PRIMARY));
        ui.add_space(4.0);
        ui.label(
            RichText::new("Keep https://support.kabronkline.com unless self-hosting DeskBridge.")
                .size(12.0)
                .color(TEXT_MUTED),
        );
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.add(egui::TextEdit::singleline(server_url_draft).desired_width(320.0));
            if secondary_btn(ui, "Save Server URL").clicked() {
                let trimmed = server_url_draft.trim().trim_end_matches('/').to_string();
                if crate::launch::is_allowed_server_url(&trimmed) {
                    let _ = cmd_tx.send(UiCommand::UpdateConfig(ConfigPatch {
                        server_url: Some(trimmed),
                        ..Default::default()
                    }));
                    let _ = cmd_tx.send(UiCommand::CheckUpdates);
                    toast_fn("Server saved");
                } else {
                    let err = AppError::by_code("DB-5003").with_technical(trimmed);
                    let mut st = shared.lock().expect("state lock");
                    st.last_error = Some(err.clone());
                    st.active_error = Some(err);
                }
            }
        });
    });
}

pub fn render_admin_tab(
    state: &mut TechUiState,
    ui: &mut egui::Ui,
    tech_snap: &TechState,
    tech_tx: &mpsc::UnboundedSender<TechCommand>,
) {
    if let Some(ov) = &tech_snap.admin_overview {
        ui.horizontal_wrapped(|ui| {
            badge(ui, &format!("Users: {}", ov.total_users), BG_INSET, SKY);
            badge(ui, &format!("Pro: {}", ov.pro_users), EMERALD_SOFT, EMERALD_TEXT);
            badge(ui, &format!("Sessions: {} ({} active)", ov.total_sessions, ov.active_sessions), BG_INSET, TEXT_PRIMARY);
            badge(ui, &format!("Consents: {}", ov.total_consents), BG_INSET, TEXT_SECONDARY);
            badge(ui, &format!("Devices: {}/{} online", ov.online_devices, ov.total_devices), BG_INSET, EMERALD_TEXT);
        });
        ui.add_space(8.0);
    }

    ui.horizontal_wrapped(|ui| {
        for (id, label) in [
            ("users", "Users"),
            ("sessions", "Session Audit"),
            ("consents", "Legal Consents"),
            ("billing", "Billing"),
        ] {
            let active = state.admin_subtab == id;
            let btn = egui::Button::new(RichText::new(label).size(12.5).color(TEXT_PRIMARY))
                .fill(if active { INDIGO } else { BG_CONTROL })
                .corner_radius(egui::CornerRadius::same(6));
            if ui.add(btn).clicked() {
                state.admin_subtab = id.to_string();
                let q = state.admin_search_draft.clone();
                match id {
                    "users" => { let _ = tech_tx.send(TechCommand::LoadAdminUsers { q }); }
                    "sessions" => { let _ = tech_tx.send(TechCommand::LoadAdminSessions { q, status: "all".into() }); }
                    "consents" => { let _ = tech_tx.send(TechCommand::LoadAdminConsents { q }); }
                    "billing" => { let _ = tech_tx.send(TechCommand::LoadAdminBilling { q }); }
                    _ => {}
                }
            }
        }
        ui.add(
            egui::TextEdit::singleline(&mut state.admin_search_draft)
                .desired_width(180.0)
                .hint_text("Search..."),
        );
        if secondary_btn(ui, "Load").clicked() {
            let q = state.admin_search_draft.clone();
            let _ = tech_tx.send(TechCommand::LoadAdminOverview);
            match state.admin_subtab.as_str() {
                "users" => { let _ = tech_tx.send(TechCommand::LoadAdminUsers { q }); }
                "sessions" => { let _ = tech_tx.send(TechCommand::LoadAdminSessions { q, status: "all".into() }); }
                "consents" => { let _ = tech_tx.send(TechCommand::LoadAdminConsents { q }); }
                "billing" => { let _ = tech_tx.send(TechCommand::LoadAdminBilling { q }); }
                _ => {}
            }
        }
    });
    ui.add_space(8.0);

    if tech_snap.admin_loading {
        ui.spinner();
    }

    card_frame(ui, BG_CARD, BORDER_SUBTLE, |ui| match state.admin_subtab.as_str() {
        "users" => {
            for u in &tech_snap.admin_users {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(&u.email).strong().color(TEXT_PRIMARY));
                    badge(ui, &u.plan, BG_INSET, SKY);
                    ui.label(RichText::new(format!("logins: {} · IPs: {}", u.login_count, u.observed_ips.join(", "))).size(11.5).color(TEXT_MUTED));
                });
                ui.add_space(3.0);
            }
        }
        "sessions" => {
            for s in &tech_snap.admin_sessions {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(format_session_code(&s.code)).font(FontId::monospace(12.0)).color(SKY));
                    badge(ui, &s.status, BG_INSET, TEXT_SECONDARY);
                    ui.label(
                        RichText::new(format!(
                            "{} · tech={} guest={}",
                            s.owner_email.as_deref().unwrap_or("—"),
                            s.technician_ip.as_deref().unwrap_or("—"),
                            s.guest_ip.as_deref().unwrap_or("—")
                        ))
                        .size(11.5)
                        .color(TEXT_MUTED),
                    );
                });
                ui.add_space(3.0);
            }
        }
        "consents" => {
            for c in &tech_snap.admin_consents {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(&c.consent_type).strong().color(TEXT_PRIMARY));
                    ui.label(RichText::new(format!("{} · {} · {}", c.actor_email.as_deref().unwrap_or("guest"), c.client_platform, c.document_version)).size(11.5).color(TEXT_MUTED));
                    if secondary_btn(ui, "Verify").clicked() {
                        let _ = tech_tx.send(TechCommand::VerifyAdminConsent(c.id.clone()));
                    }
                    if let Some(v) = tech_snap.admin_consent_verifications.get(&c.id) {
                        badge(
                            ui,
                            if v.valid { "VALID (ECDSA+HMAC)" } else { "INVALID" },
                            if v.valid { EMERALD_SOFT } else { RED_SOFT },
                            if v.valid { EMERALD_TEXT } else { RED_TEXT },
                        );
                    }
                });
                ui.add_space(3.0);
            }
        }
        _ => {
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut state.admin_grant_email_draft)
                        .desired_width(220.0)
                        .hint_text("Grant/revoke email"),
                );
                if primary_btn(ui, "Grant Pro (365d)", EMERALD).clicked() && !state.admin_grant_email_draft.trim().is_empty() {
                    let _ = tech_tx.send(TechCommand::AdminGrantPro {
                        email: state.admin_grant_email_draft.clone(),
                        days: 365,
                    });
                }
                if secondary_btn(ui, "Revoke Pro").clicked() && !state.admin_grant_email_draft.trim().is_empty() {
                    let _ = tech_tx.send(TechCommand::AdminRevokePro {
                        email: state.admin_grant_email_draft.clone(),
                    });
                }
            });
            ui.add_space(8.0);
            for a in &tech_snap.admin_billing {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(&a.email).strong().color(TEXT_PRIMARY));
                    badge(ui, &a.plan, BG_INSET, if a.plan == "pro" { EMERALD_TEXT } else { TEXT_MUTED });
                    ui.label(RichText::new(format!("{} used", a.sessions_used_this_month)).size(11.5).color(TEXT_MUTED));
                });
                ui.add_space(3.0);
            }
        }
    });
}
