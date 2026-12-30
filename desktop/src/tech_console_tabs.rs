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
    let is_owner = tech_snap.relay_status.as_ref().is_some_and(|r| r.is_owner);
    ui.horizontal_wrapped(|ui| {
        let mut tabs = vec![
            (TechConsoleTab::Sessions, "Sessions"),
            (TechConsoleTab::Devices, "Devices"),
            (TechConsoleTab::AiMcp, "AI & MCP"),
            (TechConsoleTab::TurnSettings, "Relay & Settings"),
        ];
        if is_owner {
            tabs.push((TechConsoleTab::Owner, "Owner"));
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
                } else if tab == TechConsoleTab::TurnSettings {
                    let _ = tech_tx.send(TechCommand::RefreshRelayStatus);
                    let _ = tech_tx.send(TechCommand::RefreshTurnStatus);
                } else if tab == TechConsoleTab::Owner {
                    let _ = tech_tx.send(TechCommand::RefreshOwnerOverview);
                }
            }
        }
    });
}

fn format_relay_duration(sec: u64) -> String {
    if sec == 0 {
        return "0m".into();
    }
    let hrs = sec / 3600;
    let mins = (sec % 3600) / 60;
    if hrs > 0 && mins > 0 {
        format!("{hrs}h {mins}m")
    } else if hrs > 0 {
        format!("{hrs}h")
    } else if mins > 0 {
        format!("{mins}m")
    } else {
        format!("{sec}s")
    }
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

    let relay_ready = tech_snap
        .relay_status
        .as_ref()
        .map(|r| r.ready)
        .unwrap_or_else(|| tech_snap.turn_status.as_ref().is_some_and(|t| t.configured));
    if !relay_ready || tech_snap.turn_requires_setup_banner {
        card_frame(ui, BG_CARD, AMBER, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("Choose a NAT Relay Option to Start Sessions")
                            .font(FontId::proportional(15.0))
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.label(
                        RichText::new("Direct UDP P2P is always free. Configure either 12-Month Metered Relay Credits or your own free Cloudflare Realtime TURN key before creating sessions.")
                            .size(12.0)
                            .color(TEXT_SECONDARY),
                    );
                });
                if primary_btn(ui, "Open Relay & Credits ->", SKY).clicked() {
                    state.console_tab = TechConsoleTab::TurnSettings;
                    let _ = tech_tx.send(TechCommand::RefreshRelayStatus);
                    let _ = tech_tx.send(TechCommand::RefreshTurnStatus);
                }
            });
        });
        ui.add_space(10.0);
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

    // Session History (unrestricted 1-year searchable history for every Technician)
    card_frame(ui, BG_CARD, BORDER_SUBTLE, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Session History")
                    .font(FontId::proportional(15.5))
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            let days_lbl = tech_snap
                .history_policy
                .as_ref()
                .map(|h| format!("{}-Day History", h.retention_days))
                .unwrap_or_else(|| "1-Year History".to_string());
            badge(ui, &days_lbl, EMERALD_SOFT, EMERALD_TEXT);
            if secondary_btn(ui, "Export CSV").clicked() {
                let _ = tech_tx.send(TechCommand::ExportHistoryCsv);
                toast_fn("Exporting CSV to Downloads...");
            }
        });
        ui.add_space(8.0);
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

pub fn render_turn_settings_tab(
    state: &mut TechUiState,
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
    let is_mas = crate::autostart::is_mas_sandboxed();
    let is_msix = crate::autostart::is_msix_packaged();

    // Option 1 / 2 / 3 Relay Mode & 12-Month Metered Credit Packs Card
    card_frame(ui, BG_CARD, BORDER_SUBTLE, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("NAT Relay & 12-Month Metered Credits")
                    .font(FontId::proportional(16.0))
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            badge(ui, "Direct UDP P2P: Always Free", EMERALD_SOFT, EMERALD_TEXT);
        });
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(
                RichText::new("Credits are only deducted when traffic relays via Cloudflare TURN or Edge WebSocket (never for direct peer-to-peer). Unused hours expire 12 months from purchase and never auto-renew.")
                    .size(12.0)
                    .color(TEXT_SECONDARY),
            )
            .wrap(),
        );
        ui.add_space(8.0);

        if let Some(rs) = &tech_snap.relay_status {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Relay Mode Preference:").size(12.5).strong().color(TEXT_PRIMARY));
                ui.add_enabled_ui(!tech_snap.relay_busy, |ui| {
                    let mut modes: Vec<(&str, &str)> = vec![
                        ("auto", "Auto (Smart)"),
                        ("metered_credits", "Option 1: Metered Credits"),
                        ("byo_turn", "Option 2: BYO Cloudflare TURN"),
                    ];
                    if rs.is_owner {
                        modes.push(("owner_free", "Option 3: Owner Free"));
                    }
                    for (mode_id, mode_label) in modes {
                        let selected = rs.preferred_mode == mode_id;
                        if selected {
                            if primary_btn(ui, mode_label, SKY).clicked() {
                                let _ = tech_tx.send(TechCommand::SetRelayMode(mode_id.to_string()));
                            }
                        } else if secondary_btn(ui, mode_label).clicked() {
                            let _ = tech_tx.send(TechCommand::SetRelayMode(mode_id.to_string()));
                        }
                    }
                });
                if secondary_btn(ui, "Refresh Status").clicked() {
                    let _ = tech_tx.send(TechCommand::RefreshRelayStatus);
                }
            });

            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                let rem_fmt = format_relay_duration(rs.credit_seconds_remaining);
                badge(
                    ui,
                    &format!("Prepaid Balance: {rem_fmt}"),
                    if rs.credit_seconds_remaining > 0 { EMERALD_SOFT } else { BG_INSET },
                    if rs.credit_seconds_remaining > 0 { EMERALD_TEXT } else { TEXT_MUTED },
                );
                if rs.is_owner {
                    badge(ui, "Instance Owner: Unlimited Free Instance Relay", AMBER_SOFT, AMBER_TEXT);
                }
                if rs.relay_constraints.max_bitrate_bps > 0 {
                    let mbps = rs.relay_constraints.max_bitrate_bps as f64 / 1_000_000.0;
                    ui.label(
                        RichText::new(format!("Fair-use ceiling: {mbps:.1} Mbps"))
                            .size(11.5)
                            .color(TEXT_MUTED),
                    );
                }
            });

            if !rs.credit_packs.is_empty() {
                ui.add_space(10.0);
                ui.label(
                    RichText::new("One-Time Prepaid Relay Credit Packs (12-Month Expiry · Non-Renewing)")
                        .size(13.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(6.0);
                ui.add_enabled_ui(!tech_snap.billing_busy, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for pack in &rs.credit_packs {
                            card_frame(ui, BG_INSET, BORDER_SUBTLE, |ui| {
                                ui.set_min_width(190.0);
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(&pack.name).strong().color(TEXT_PRIMARY));
                                    if let Some(b) = &pack.badge {
                                        badge(ui, b, AMBER_SOFT, AMBER_TEXT);
                                    }
                                });
                                let price_text = if is_mas {
                                    tech_snap
                                        .apple_prices
                                        .get(&pack.apple_product_id)
                                        .cloned()
                                        .unwrap_or_else(|| pack.price_label.clone())
                                } else if is_msix {
                                    pack.ms_store_product_id
                                        .as_deref()
                                        .and_then(|id| tech_snap.ms_store_prices.get(id))
                                        .cloned()
                                        .unwrap_or_else(|| pack.price_label.clone())
                                } else {
                                    pack.price_label.clone()
                                };
                                ui.label(
                                    RichText::new(format!("{price_text} · One-time (12 months)"))
                                        .size(12.0)
                                        .color(SKY),
                                );
                                ui.add_space(4.0);
                                if is_mas {
                                    if rs.payment_providers.apple_iap {
                                        if primary_btn(ui, "Buy via App Store", EMERALD).clicked() {
                                            let _ = tech_tx.send(TechCommand::PurchaseApplePack(pack.id.clone()));
                                        }
                                    }
                                } else if is_msix {
                                    let has_ms_id = pack
                                        .ms_store_product_id
                                        .as_deref()
                                        .is_some_and(|s| !s.trim().is_empty());
                                    if rs.payment_providers.ms_store_iap && has_ms_id {
                                        if primary_btn(ui, "Buy via Microsoft Store", EMERALD).clicked() {
                                            let _ = tech_tx.send(TechCommand::PurchaseMsStorePack(pack.id.clone()));
                                        }
                                    } else {
                                        ui.label(
                                            RichText::new("Store add-on unavailable on this build.")
                                                .size(11.0)
                                                .color(TEXT_MUTED),
                                        );
                                    }
                                } else if rs.payment_providers.stripe {
                                    if primary_btn(ui, "Buy via Stripe", EMERALD).clicked() {
                                        let _ = tech_tx.send(TechCommand::StartStripePackCheckout(pack.id.clone()));
                                    }
                                } else {
                                    ui.label(
                                        RichText::new("Stripe not configured on this server; connect BYO TURN below.")
                                            .size(11.0)
                                            .color(TEXT_MUTED),
                                    );
                                }
                            });
                        }
                    });
                });

                if is_mas {
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        if secondary_btn(ui, "Restore Pending Apple Purchases").clicked() {
                            let _ = tech_tx.send(TechCommand::RestoreApplePendingPurchases);
                        }
                        if ui.link("Terms of Use").clicked() {
                            let _ = open::that("https://support.kabronkline.com/terms");
                        }
                        if ui.link("Privacy Policy").clicked() {
                            let _ = open::that("https://support.kabronkline.com/privacy");
                        }
                    });
                } else if is_msix && rs.payment_providers.ms_store_iap {
                    ui.add_space(6.0);
                    if secondary_btn(ui, "Sync Pending Store Purchases").clicked() {
                        let _ = tech_tx.send(TechCommand::RestoreMsStorePendingPurchases);
                    }
                }
            }

            if !rs.active_lots.is_empty() {
                ui.add_space(8.0);
                ui.label(
                    RichText::new(format!("Active Credit Lots ({}):", rs.active_lots.len()))
                        .size(12.0)
                        .strong()
                        .color(TEXT_SECONDARY),
                );
                for lot in rs.active_lots.iter().take(6) {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "• {} ({}) — {} / {} remaining",
                                lot.pack_name,
                                lot.provider,
                                format_relay_duration(lot.available_seconds),
                                format_relay_duration(lot.total_seconds)
                            ))
                            .size(11.5)
                            .color(TEXT_SECONDARY),
                        );
                    });
                }
            }
        } else {
            ui.label(
                RichText::new("Loading relay & credit status...")
                    .size(12.0)
                    .color(TEXT_MUTED),
            );
        }
    });

    ui.add_space(12.0);
    // Option 2: BYO Cloudflare Realtime TURN Card
    card_frame(ui, BG_CARD, BORDER_SUBTLE, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Option 2: Bring-Your-Own Cloudflare Realtime TURN")
                    .font(FontId::proportional(16.0))
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            if let Some(t) = &tech_snap.turn_status {
                if t.configured {
                    let src = match t.source.as_str() {
                        "cloudflare_oauth" => "1-Click OAuth",
                        "cloudflare_api_token" => "Scoped API Token",
                        "cloudflare_turn_key" => "Manual TURN Key",
                        _ => "Connected",
                    };
                    badge(
                        ui,
                        &format!("Connected · {src}"),
                        EMERALD_SOFT,
                        EMERALD_TEXT,
                    );
                } else {
                    badge(ui, "Setup Required", AMBER_SOFT, AMBER_TEXT);
                }
            }
        });
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(
                RichText::new("DeskBridge is free & open source. Connect your own free Cloudflare Realtime TURN key (1,000 GB/month free on Cloudflare) so firewall-blocked sessions relay over your account.")
                    .size(12.5)
                    .color(TEXT_SECONDARY),
            )
            .wrap(),
        );
        ui.add_space(8.0);

        if let Some(t) = &tech_snap.turn_status {
            if t.configured {
                ui.horizontal_wrapped(|ui| {
                    if let Some(kid) = &t.turn_key_id {
                        ui.label(
                            RichText::new(format!("TURN Key ID: {kid}"))
                                .font(FontId::monospace(12.0))
                                .color(SKY),
                        );
                    }
                    if let Some(acct) = &t.cloudflare_account_name {
                        ui.label(
                            RichText::new(format!("· Account: {acct}"))
                                .size(12.0)
                                .color(TEXT_SECONDARY),
                        );
                    }
                });
                if let Some(err) = &t.last_error {
                    ui.add_space(4.0);
                    ui.label(RichText::new(format!("Last TURN check error: {err}")).size(12.0).color(AMBER_TEXT));
                }
                ui.add_space(8.0);
                ui.add_enabled_ui(!tech_snap.turn_busy, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if primary_btn(ui, "Test Live TURN", EMERALD).clicked() {
                            let _ = tech_tx.send(TechCommand::TestTurnKey);
                        }
                        if secondary_btn(ui, "Refresh Status").clicked() {
                            let _ = tech_tx.send(TechCommand::RefreshTurnStatus);
                        }
                        if secondary_btn(ui, "Disconnect TURN").clicked() {
                            let _ = tech_tx.send(TechCommand::DisconnectTurnKey);
                        }
                    });
                });
                ui.add_space(10.0);
            }

            if t.oauth_available {
                ui.label(
                    RichText::new("Option 1 (Recommended): 1-Click Cloudflare OAuth")
                        .strong()
                        .size(13.0)
                        .color(SKY),
                );
                ui.label(
                    RichText::new("Opens Cloudflare in your browser, creates a scoped TURN key automatically, and revokes the onboarding OAuth token right after.")
                        .size(12.0)
                        .color(TEXT_MUTED),
                );
                ui.add_space(6.0);
                ui.add_enabled_ui(!tech_snap.turn_busy, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if primary_btn(ui, "Connect Cloudflare (1-Click OAuth)", SKY).clicked() {
                            let _ = tech_tx.send(TechCommand::OpenCloudflareOAuthTurn);
                        }
                        if secondary_btn(ui, "Refresh Status").clicked() {
                            let _ = tech_tx.send(TechCommand::RefreshTurnStatus);
                        }
                    });
                });
                ui.add_space(10.0);
            }

            ui.label(
                RichText::new(if t.oauth_available {
                    "Option 2: Pre-Filled Scoped API Token"
                } else {
                    "Option 1 (Recommended): Pre-Filled Scoped API Token"
                })
                .strong()
                .size(13.0)
                .color(EMERALD_TEXT),
            );
            ui.label(
                RichText::new("Pre-selects Realtime:Admin and Account Settings:Read. Temporary token is used once to create your TURN key and never stored.")
                    .size(12.0)
                    .color(TEXT_MUTED),
            );
            ui.add_space(6.0);
            let template_url = if t.scoped_token_template_url.is_empty() {
                "https://dash.cloudflare.com/?to=%2F%3Aaccount%2Fapi-tokens&permissionGroupKeys=%5B%7B%22key%22%3A%22realtime%22%2C%22type%22%3A%22admin%22%7D%2C%7B%22key%22%3A%22account_settings%22%2C%22type%22%3A%22read%22%7D%5D&name=DeskBridge+TURN+Onboarding".to_string()
            } else {
                t.scoped_token_template_url.clone()
            };
            ui.horizontal_wrapped(|ui| {
                if secondary_btn(ui, "Open Pre-Filled Token Page").clicked() {
                    let _ = open::that(&template_url);
                }
            });
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut state.turn_api_token_draft)
                        .password(true)
                        .desired_width(280.0)
                        .hint_text("Paste temporary Cloudflare API token..."),
                );
                ui.add_enabled_ui(
                    !tech_snap.turn_busy && !state.turn_api_token_draft.trim().is_empty(),
                    |ui| {
                        if primary_btn(ui, "Create & Link TURN Key", EMERALD).clicked() {
                            let acct = if !state.turn_selected_account_id.trim().is_empty() {
                                Some(state.turn_selected_account_id.trim().to_string())
                            } else if !state.turn_account_id_draft.trim().is_empty() {
                                Some(state.turn_account_id_draft.trim().to_string())
                            } else {
                                None
                            };
                            let _ = tech_tx.send(TechCommand::ProvisionTurnWithToken {
                                api_token: state.turn_api_token_draft.clone(),
                                account_id: acct,
                            });
                            state.turn_api_token_draft.clear();
                        }
                    },
                );
            });

            if !tech_snap.turn_accounts.is_empty() {
                ui.add_space(6.0);
                if state.turn_selected_account_id.is_empty() {
                    state.turn_selected_account_id = tech_snap.turn_accounts[0].id.clone();
                }
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Select Account:").size(12.0).color(AMBER_TEXT));
                    egui::ComboBox::from_id_salt("cf_turn_acct_select")
                        .selected_text(
                            tech_snap
                                .turn_accounts
                                .iter()
                                .find(|a| a.id == state.turn_selected_account_id)
                                .map(|a| a.name.as_str())
                                .unwrap_or("Choose Cloudflare Account"),
                        )
                        .show_ui(ui, |ui| {
                            for a in &tech_snap.turn_accounts {
                                ui.selectable_value(
                                    &mut state.turn_selected_account_id,
                                    a.id.clone(),
                                    format!("{} ({}...)", a.name, &a.id[..8.min(a.id.len())]),
                                );
                            }
                        });
                });
            }

            ui.add_space(4.0);
            if ui
                .link(if state.turn_show_account_id {
                    "Hide optional Account ID field"
                } else {
                    "Token lacks Account Settings Read? Enter Account ID"
                })
                .clicked()
            {
                state.turn_show_account_id = !state.turn_show_account_id;
            }
            if state.turn_show_account_id {
                ui.add(
                    egui::TextEdit::singleline(&mut state.turn_account_id_draft)
                        .desired_width(280.0)
                        .hint_text("Cloudflare Account ID (32-char hex)"),
                );
            }

            ui.add_space(8.0);
            if ui
                .link(if state.turn_show_manual {
                    "Hide manual TURN Key ID + Token form"
                } else {
                    "Already have a Cloudflare TURN Key ID + API Token? Paste manually"
                })
                .clicked()
            {
                state.turn_show_manual = !state.turn_show_manual;
            }
            if state.turn_show_manual {
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut state.turn_manual_key_id_draft)
                            .desired_width(200.0)
                            .hint_text("TURN Key ID"),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut state.turn_manual_token_draft)
                            .password(true)
                            .desired_width(220.0)
                            .hint_text("TURN API Token"),
                    );
                    ui.add_enabled_ui(
                        !tech_snap.turn_busy
                            && !state.turn_manual_key_id_draft.trim().is_empty()
                            && !state.turn_manual_token_draft.trim().is_empty(),
                        |ui| {
                            if primary_btn(ui, "Verify & Save", SKY).clicked() {
                                let _ = tech_tx.send(TechCommand::SaveManualTurnKey {
                                    turn_key_id: state.turn_manual_key_id_draft.clone(),
                                    turn_api_token: state.turn_manual_token_draft.clone(),
                                });
                                state.turn_manual_key_id_draft.clear();
                                state.turn_manual_token_draft.clear();
                            }
                        },
                    );
                });
            }
        } else {
            ui.label(RichText::new("Click Refresh Status above to load Cloudflare TURN onboarding.").color(TEXT_MUTED));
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

pub fn render_owner_tab(
    state: &mut TechUiState,
    ui: &mut egui::Ui,
    tech_snap: &TechState,
    tech_tx: &mpsc::UnboundedSender<TechCommand>,
) {
    if !tech_snap.relay_status.as_ref().is_some_and(|r| r.is_owner) {
        ui.label(RichText::new("Owner access requires OWNER_EMAILS authorization on the server.").color(AMBER_TEXT));
        return;
    }

    card_frame(ui, BG_CARD, BORDER_SUBTLE, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Instance Owner Dashboard")
                    .font(FontId::proportional(16.0))
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            badge(ui, "OWNER_EMAILS Authorized", AMBER_SOFT, AMBER_TEXT);
            ui.add_enabled_ui(!tech_snap.owner_busy, |ui| {
                if secondary_btn(ui, "Refresh Overview").clicked() {
                    let _ = tech_tx.send(TechCommand::RefreshOwnerOverview);
                }
            });
        });
        if let Some(err) = &tech_snap.owner_error {
            ui.add_space(4.0);
            ui.label(RichText::new(err).size(12.0).color(RED_TEXT));
        }
        if let Some(ov) = &tech_snap.owner_stats {
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                badge(
                    ui,
                    &format!("Sessions: {} active / {} total", ov.sessions_active, ov.sessions_total),
                    BG_INSET,
                    TEXT_PRIMARY,
                );
                badge(
                    ui,
                    &format!("Devices: {} online / {} total", ov.devices_online, ov.devices_total),
                    BG_INSET,
                    TEXT_PRIMARY,
                );
                badge(
                    ui,
                    &format!("Revenue: ${:.2}", ov.total_purchased_cents as f64 / 100.0),
                    EMERALD_SOFT,
                    EMERALD_TEXT,
                );
                badge(
                    ui,
                    &format!(
                        "Credits Remaining: {} (Used: {})",
                        format_relay_duration(ov.total_credit_seconds_remaining),
                        format_relay_duration(ov.total_credit_seconds_used)
                    ),
                    BG_INSET,
                    SKY,
                );
            });
        } else {
            ui.add_space(6.0);
            if secondary_btn(ui, "Load Owner Stats").clicked() {
                let _ = tech_tx.send(TechCommand::RefreshOwnerOverview);
            }
        }
    });

    ui.add_space(12.0);
    card_frame(ui, BG_CARD, BORDER_SUBTLE, |ui| {
        ui.label(
            RichText::new("Instance Shared Cloudflare TURN Key")
                .font(FontId::proportional(15.0))
                .strong()
                .color(TEXT_PRIMARY),
        );
        ui.add_space(4.0);
        if let Some(ov) = &tech_snap.owner_stats {
            ui.label(
                RichText::new(format!(
                    "Current source: {} {}",
                    ov.owner_relay_source,
                    ov.owner_relay_key_id
                        .as_deref()
                        .map(|k| format!("({k})"))
                        .unwrap_or_default()
                ))
                .size(12.0)
                .color(TEXT_SECONDARY),
            );
        }
        ui.add_space(6.0);
        ui.add_enabled_ui(!tech_snap.owner_busy, |ui| {
            ui.horizontal_wrapped(|ui| {
                if primary_btn(ui, "Use My Personal TURN Key", EMERALD).clicked() {
                    let _ = tech_tx.send(TechCommand::ConfigureOwnerInstanceTurn {
                        action: "use_my_turn".into(),
                        turn_key_id: None,
                        turn_api_token: None,
                    });
                }
                if secondary_btn(ui, "Clear Stored Instance TURN").clicked() {
                    let _ = tech_tx.send(TechCommand::ConfigureOwnerInstanceTurn {
                        action: "clear".into(),
                        turn_key_id: None,
                        turn_api_token: None,
                    });
                }
            });
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut state.owner_turn_key_draft)
                        .desired_width(180.0)
                        .hint_text("Instance TURN Key ID"),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut state.owner_turn_token_draft)
                        .password(true)
                        .desired_width(210.0)
                        .hint_text("Instance TURN API Token"),
                );
                if primary_btn(ui, "Save Instance TURN", SKY).clicked()
                    && !state.owner_turn_key_draft.trim().is_empty()
                    && !state.owner_turn_token_draft.trim().is_empty()
                {
                    let _ = tech_tx.send(TechCommand::ConfigureOwnerInstanceTurn {
                        action: "manual".into(),
                        turn_key_id: Some(state.owner_turn_key_draft.trim().to_string()),
                        turn_api_token: Some(state.owner_turn_token_draft.trim().to_string()),
                    });
                    state.owner_turn_key_draft.clear();
                    state.owner_turn_token_draft.clear();
                }
            });
        });
    });

    ui.add_space(12.0);
    card_frame(ui, BG_CARD, BORDER_SUBTLE, |ui| {
        ui.label(
            RichText::new("Grant 12-Month Promotional Credits")
                .font(FontId::proportional(15.0))
                .strong()
                .color(TEXT_PRIMARY),
        );
        ui.add_space(6.0);
        ui.add_enabled_ui(!tech_snap.owner_busy, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut state.owner_grant_email_draft)
                        .desired_width(210.0)
                        .hint_text("technician@email.com"),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut state.owner_grant_hours_draft)
                        .desired_width(70.0)
                        .hint_text("Hours"),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut state.owner_grant_note_draft)
                        .desired_width(160.0)
                        .hint_text("Optional note"),
                );
                if primary_btn(ui, "Grant Credits", EMERALD).clicked() {
                    if let Ok(hrs) = state.owner_grant_hours_draft.trim().parse::<f64>() {
                        if !state.owner_grant_email_draft.trim().is_empty() && hrs > 0.0 {
                            let note = state.owner_grant_note_draft.trim().to_string();
                            let _ = tech_tx.send(TechCommand::OwnerGrantCredits {
                                email: state.owner_grant_email_draft.trim().to_string(),
                                hours: hrs,
                                note: (!note.is_empty()).then_some(note),
                            });
                            state.owner_grant_email_draft.clear();
                            state.owner_grant_note_draft.clear();
                        }
                    }
                }
            });
        });

        if let Some(ov) = &tech_snap.owner_stats {
            if let Some(guard) = &ov.external_id_guard {
                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "Entra External ID MAU Guard ({}): {}/{} {}",
                            guard.month_ym,
                            guard.current_mau,
                            guard.max_mau,
                            if guard.paused { "[PAUSED]" } else { "[ACTIVE]" }
                        ))
                        .size(12.0)
                        .color(if guard.paused { AMBER_TEXT } else { TEXT_SECONDARY }),
                    );
                    if secondary_btn(ui, if guard.paused { "Reset Guard" } else { "Trip Pause" }).clicked() {
                        let _ = tech_tx.send(TechCommand::OwnerExternalIdGuard(
                            if guard.paused { "reset" } else { "trip" }.into(),
                        ));
                    }
                });
            }

            if !ov.technicians.is_empty() {
                ui.add_space(10.0);
                ui.label(
                    RichText::new(format!("Technicians ({})", ov.technicians.len()))
                        .size(12.5)
                        .strong()
                        .color(TEXT_SECONDARY),
                );
                for t in ov.technicians.iter().take(15) {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "{} · mode {} · bal {} · used {}{}",
                                t.email,
                                t.effective_mode,
                                format_relay_duration(t.credit_seconds_remaining),
                                format_relay_duration(t.credit_seconds_used),
                                if t.turn_linked { " · BYO TURN" } else { "" }
                            ))
                            .size(11.5)
                            .color(TEXT_SECONDARY),
                        );
                    });
                }
            }

            if !ov.recent_lots.is_empty() {
                ui.add_space(10.0);
                ui.label(RichText::new("Recent Credit Lots").size(12.5).strong().color(TEXT_SECONDARY));
                for lot in ov.recent_lots.iter().take(12) {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "{} · {} ({}) · rem {}",
                                lot.email,
                                lot.pack_name,
                                lot.provider,
                                format_relay_duration(lot.available_seconds)
                            ))
                            .size(11.5)
                            .color(TEXT_SECONDARY),
                        );
                        if lot.revoked_at.is_none() && lot.remaining_seconds > 0 {
                            if secondary_btn(ui, "Revoke").clicked() {
                                let _ = tech_tx.send(TechCommand::OwnerRevokeCreditLot(lot.lot_id.clone()));
                            }
                        } else if lot.revoked_at.is_some() {
                            badge(ui, "Revoked", RED_SOFT, RED_TEXT);
                        }
                    });
                }
            }
        }
    });
}
