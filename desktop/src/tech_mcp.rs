//! Native E2EE MCP RPC Bridge for the DeskBridge Desktop Technician Viewer (macOS & Windows).
//!
//! Receives plaintext `mcp_rpc_req` / `mcp_rpc_cancel` messages from `SessionRoom`, enforces
//! the Technician's AI Co-Pilot mode (`approve_writes` / `auto` / `off`), executes every tool
//! strictly over the existing zero-knowledge `DeskBridge-E2EE-v2` channel to the Guest, and
//! replies with plaintext `mcp_rpc_state` / `mcp_rpc_res` back to `SessionRoom`.

use crate::files::{sanitize_filename, DirListResult, FileManageResult};
use crate::protocol::{format_session_code, ChatMessage, WireMessage};
use crate::session::now_ms;
use crate::system::{JobStatusSnapshot, SystemTelemetry, TerminalOutput, WindowInfo};
use crate::tech_session::{TechBackendContext, TechCanvasBuffer, TechSessionPhase};
use crate::win_registry::{RegMutationResult, RegReadResult, RegSearchResult};
use crate::win_uac::{UacRespondResult, UacStatus, WindowManageResult};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use image::codecs::png::PngEncoder;
use image::imageops::FilterType;
use image::{ExtendedColorType, ImageEncoder, RgbaImage};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;

const FILE_CHUNK_SIZE: usize = 48 * 1024;
const JSON_START_MARKER: &str = "---DESKBRIDGE_JSON_START---";
const JSON_END_MARKER: &str = "---DESKBRIDGE_JSON_END---";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiCopilotMode {
    #[default]
    ApproveWrites,
    Auto,
    Off,
}

impl AiCopilotMode {
    pub fn as_str(self) -> &'static str {
        match self {
            AiCopilotMode::ApproveWrites => "approve_writes",
            AiCopilotMode::Auto => "auto",
            AiCopilotMode::Off => "off",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => AiCopilotMode::Auto,
            "off" => AiCopilotMode::Off,
            _ => AiCopilotMode::ApproveWrites,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            AiCopilotMode::ApproveWrites => "Approve Writes",
            AiCopilotMode::Auto => "Full Auto",
            AiCopilotMode::Off => "Off",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingAiApproval {
    pub id: String,
    pub tool: String,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiActivityEntry {
    pub id: String,
    pub tool: String,
    pub summary: String,
    pub read_only: bool,
    pub status: String, // "pending_approval" | "running" | "done" | "denied" | "error"
    pub started_at_ms: u64,
    pub duration_ms: Option<u64>,
    pub preview: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalDecision {
    Approved,
    Denied,
    Cancelled,
}

pub struct FileReadWaiter {
    pub max_bytes: usize,
    pub requested_offset: u64,
    pub file_name: String,
    pub total_size: u64,
    pub full_size: Option<u64>,
    pub total_chunks: u64,
    pub chunks: Vec<Option<Vec<u8>>>,
    pub received: u64,
    pub save_to_disk: bool,
    pub tx: oneshot::Sender<Value>,
}

#[derive(Default)]
pub struct RpcWaiters {
    pub approvals: HashMap<String, oneshot::Sender<ApprovalDecision>>,
    pub sysinfo: HashMap<String, oneshot::Sender<SystemTelemetry>>,
    pub fs_list: HashMap<String, oneshot::Sender<DirListResult>>,
    pub file_read: HashMap<String, FileReadWaiter>,
    pub file_upload: HashMap<String, oneshot::Sender<(bool, Option<String>, Option<String>)>>,
    pub term_output: HashMap<String, oneshot::Sender<TerminalOutput>>,
    pub term_job: HashMap<String, oneshot::Sender<JobStatusSnapshot>>,
    pub windows_list: HashMap<String, oneshot::Sender<(Option<String>, Vec<WindowInfo>)>>,
    pub uac_status: HashMap<String, oneshot::Sender<UacStatus>>,
    pub uac_respond: HashMap<String, oneshot::Sender<UacRespondResult>>,
    pub reg_read: HashMap<String, oneshot::Sender<RegReadResult>>,
    pub reg_search: HashMap<String, oneshot::Sender<RegSearchResult>>,
    pub reg_write: HashMap<String, oneshot::Sender<RegMutationResult>>,
    pub reg_delete: HashMap<String, oneshot::Sender<RegMutationResult>>,
    pub window_manage: HashMap<String, oneshot::Sender<WindowManageResult>>,
    pub file_manage: HashMap<String, oneshot::Sender<FileManageResult>>,
    pub process_kill: HashMap<String, oneshot::Sender<(bool, Option<String>)>>,
    pub clipboard: Vec<oneshot::Sender<String>>,
}

impl RpcWaiters {
    pub fn cancel_approval(&mut self, request_id: &str) {
        if let Some(tx) = self.approvals.remove(request_id) {
            let _ = tx.send(ApprovalDecision::Cancelled);
        }
    }

    pub fn decide_approval(&mut self, request_id: &str, approved: bool) {
        if let Some(tx) = self.approvals.remove(request_id) {
            let _ = tx.send(if approved {
                ApprovalDecision::Approved
            } else {
                ApprovalDecision::Denied
            });
        }
    }

    pub fn handle_file_offer(
        &mut self,
        transfer_id: &str,
        file_name: &str,
        total_size: u64,
        full_size: Option<u64>,
        total_chunks: u64,
    ) -> bool {
        if let Some(w) = self.file_read.get_mut(transfer_id) {
            let count = total_chunks.max(1).min(50_000) as usize;
            w.file_name = file_name.to_string();
            w.total_size = total_size;
            w.full_size = full_size;
            w.total_chunks = count as u64;
            w.chunks = vec![None; count];
            w.received = 0;
            return true;
        }
        false
    }

    pub fn handle_file_chunk(&mut self, transfer_id: &str, index: u64, data_b64: &str) -> bool {
        if let Some(w) = self.file_read.get_mut(transfer_id) {
            if (index as usize) < w.chunks.len() && w.chunks[index as usize].is_none() {
                if let Ok(bytes) = B64.decode(data_b64.trim()) {
                    w.chunks[index as usize] = Some(bytes);
                    w.received += 1;
                }
            }
            return true;
        }
        false
    }

    pub fn handle_file_complete(
        &mut self,
        transfer_id: &str,
        saved_path: Option<String>,
        error: Option<String>,
    ) -> bool {
        if let Some(tx) = self.file_upload.remove(transfer_id) {
            let ok = error.is_none();
            let _ = tx.send((ok, saved_path, error));
            return true;
        }
        if let Some(w) = self.file_read.remove(transfer_id) {
            if let Some(err) = error {
                let _ = w.tx.send(json!({ "ok": false, "error": err }));
                return true;
            }
            if w.received < w.total_chunks {
                let _ = w.tx.send(json!({ "ok": false, "error": "Incomplete file transfer" }));
                return true;
            }
            let mut combined = Vec::with_capacity(w.total_size as usize);
            for part in w.chunks.into_iter().flatten() {
                combined.extend_from_slice(&part);
            }
            if w.save_to_disk {
                let dl_dir = dirs::download_dir().unwrap_or_else(std::env::temp_dir);
                let safe = sanitize_filename(&w.file_name);
                let mut target = dl_dir.join(&safe);
                if target.exists() {
                    target = dl_dir.join(format!("{}_{}", now_ms(), safe));
                }
                match File::create(&target).and_then(|mut f| f.write_all(&combined)) {
                    Ok(()) => {
                        let _ = w.tx.send(json!({
                            "ok": true,
                            "fileName": w.file_name,
                            "savedPath": target.to_string_lossy().to_string(),
                            "bytes": combined.len(),
                            "transferStatus": "downloaded",
                            "transferId": transfer_id,
                        }));
                    }
                    Err(e) => {
                        let _ = w.tx.send(json!({
                            "ok": false,
                            "fileName": w.file_name,
                            "transferStatus": "write_error",
                            "error": e.to_string(),
                        }));
                    }
                }
            } else {
                let full_sz = w.full_size.unwrap_or(w.total_size);
                let bytes_read = combined.len().min(w.max_bytes);
                let slice = &combined[..bytes_read];
                let text = String::from_utf8_lossy(slice).to_string();
                let next_end = w.requested_offset.saturating_add(bytes_read as u64);
                let truncated = next_end < full_sz || combined.len() > w.max_bytes;
                let _ = w.tx.send(json!({
                    "ok": true,
                    "text": text,
                    "size": full_sz,
                    "bytesRead": bytes_read,
                    "offset": w.requested_offset,
                    "truncated": truncated,
                    "nextOffset": if truncated { Value::from(next_end) } else { Value::Null },
                }));
            }
            return true;
        }
        false
    }
}

pub fn is_read_only_tool(tool: &str, args: &Value) -> bool {
    matches!(
        tool,
        "get_session_details"
            | "get_system_info"
            | "list_windows"
            | "get_job_status"
            | "take_screenshot"
            | "select_display"
            | "list_files"
            | "read_file"
            | "get_clipboard"
            | "find_user_data"
            | "read_registry"
            | "search_registry"
            | "get_uac_status"
            | "list_services"
            | "query_event_logs"
            | "list_scheduled_tasks"
            | "list_users_and_groups"
            | "get_network_config"
            | "get_windows_inventory"
            | "list_installed_software"
            | "search_files"
    ) || (tool == "run_playbook" && args.get("readOnly").and_then(Value::as_bool) == Some(true))
}

fn s_arg<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(Value::as_str).unwrap_or("")
}

pub fn summarize_tool_call(tool: &str, args: &Value) -> String {
    match tool {
        "run_command" | "start_command" => {
            let shell = if s_arg(args, "shell").is_empty() {
                "auto"
            } else {
                s_arg(args, "shell")
            };
            let bg = if tool == "start_command" { " · bg" } else { "" };
            let run_as = s_arg(args, "run_as");
            let ra = if !run_as.is_empty() && run_as != "default" {
                format!(" · as {run_as}")
            } else {
                String::new()
            };
            format!("[{shell}{bg}{ra}] {}", s_arg(args, "command"))
        }
        "run_playbook" => {
            let bg = if args.get("background").and_then(Value::as_bool) == Some(true) {
                " (bg)"
            } else {
                ""
            };
            let title = if !s_arg(args, "title").is_empty() {
                s_arg(args, "title")
            } else {
                s_arg(args, "playbook")
            };
            format!("Playbook{bg}: {title}")
        }
        "get_job_status" => format!("Poll background job {}", s_arg(args, "job_id")),
        "cancel_job" => format!("Cancel background job {}", s_arg(args, "job_id")),
        "list_windows" => "List visible desktop windows".into(),
        "hover_screen" => format!(
            "Hover ({:.2}, {:.2})",
            args.get("x").and_then(Value::as_f64).unwrap_or(0.5),
            args.get("y").and_then(Value::as_f64).unwrap_or(0.5)
        ),
        "request_elevation" => {
            let prefix = if s_arg(args, "mode") == "service" {
                "Upgrade to DeskBridge Windows Service (LocalSystem)"
            } else {
                "Request Administrator elevation"
            };
            format!("{prefix}: {}", s_arg(args, "reason"))
        }
        "scroll_screen" => format!(
            "Scroll ({}, {}) at ({:.2}, {:.2})",
            args.get("delta_x").and_then(Value::as_f64).unwrap_or(0.0),
            args.get("delta_y").and_then(Value::as_f64).unwrap_or(0.0),
            args.get("x").and_then(Value::as_f64).unwrap_or(0.5),
            args.get("y").and_then(Value::as_f64).unwrap_or(0.5)
        ),
        "select_display" => format!("Switch display -> {}", s_arg(args, "display_id")),
        "read_registry" => {
            let vn = s_arg(args, "valueName");
            format!(
                "Read registry {}\\{}{}",
                s_arg(args, "hive"),
                s_arg(args, "path"),
                if vn.is_empty() {
                    String::new()
                } else {
                    format!(" [{vn}]")
                }
            )
        }
        "search_registry" => format!(
            "Search registry {}\\{} for \"{}\"",
            s_arg(args, "hive"),
            s_arg(args, "path"),
            s_arg(args, "query")
        ),
        "write_registry" => format!(
            "Write registry {}\\{} [{}] ({})",
            s_arg(args, "hive"),
            s_arg(args, "path"),
            s_arg(args, "valueName"),
            s_arg(args, "valueType")
        ),
        "delete_registry" => {
            let vn = s_arg(args, "valueName");
            format!(
                "Delete registry {}\\{}{}",
                s_arg(args, "hive"),
                s_arg(args, "path"),
                if vn.is_empty() {
                    " (KEY TREE)".into()
                } else {
                    format!(" [{vn}]")
                }
            )
        }
        "get_uac_status" => "Inspect UAC Secure Desktop status".into(),
        "respond_uac_prompt" => {
            let user = s_arg(args, "username");
            let u = if user.is_empty() {
                String::new()
            } else {
                format!(" as {user}")
            };
            let pw = if !s_arg(args, "password").is_empty() {
                " (password redacted)"
            } else {
                ""
            };
            format!("UAC {}{u}{pw}", s_arg(args, "action"))
        }
        "list_services" => "List Windows/macOS services".into(),
        "manage_service" => format!("Service {}: {}", s_arg(args, "action"), s_arg(args, "name")),
        "query_event_logs" => format!(
            "Query Event Log: {}",
            if s_arg(args, "logName").is_empty() {
                "System"
            } else {
                s_arg(args, "logName")
            }
        ),
        "list_scheduled_tasks" => "List scheduled tasks".into(),
        "manage_scheduled_task" => format!(
            "Scheduled task {}: {}",
            s_arg(args, "action"),
            s_arg(args, "taskName")
        ),
        "list_users_and_groups" => "List local users, groups & sessions".into(),
        "manage_user_account" => format!("User account {}", s_arg(args, "action")),
        "get_network_config" => "Inspect network adapters, ports, shares & firewall".into(),
        "manage_firewall" => format!("Firewall/network {}", s_arg(args, "action")),
        "get_windows_inventory" => "Collect Windows system inventory".into(),
        "list_installed_software" => "List installed software".into(),
        "manage_software" => format!(
            "Software {}: {}",
            s_arg(args, "action"),
            if !s_arg(args, "packageId").is_empty() {
                s_arg(args, "packageId")
            } else {
                s_arg(args, "productCode")
            }
        ),
        "search_files" => format!("Search files under {}", s_arg(args, "rootPath")),
        "manage_file" => format!("File {}: {}", s_arg(args, "action"), s_arg(args, "path")),
        "manage_window" => format!(
            "Window {}: {}",
            s_arg(args, "action"),
            if !s_arg(args, "title").is_empty() {
                s_arg(args, "title").to_string()
            } else {
                format!(
                    "ID {}",
                    args.get("window_id").and_then(Value::as_u64).unwrap_or(0)
                )
            }
        ),
        "drag_screen" => format!(
            "Drag ({:.2}, {:.2}) -> ({:.2}, {:.2})",
            args.get("from_x").and_then(Value::as_f64).unwrap_or(0.0),
            args.get("from_y").and_then(Value::as_f64).unwrap_or(0.0),
            args.get("to_x").and_then(Value::as_f64).unwrap_or(0.0),
            args.get("to_y").and_then(Value::as_f64).unwrap_or(0.0)
        ),
        "power_action" => format!("Power/Input action: {}", s_arg(args, "action")),
        "find_user_data" => "Find user data (photos, docs, financial & USB volumes)".into(),
        "backup_user_data" => {
            let count = args
                .get("paths")
                .and_then(Value::as_array)
                .map(|a| a.len())
                .unwrap_or(0);
            let dest = if s_arg(args, "destination") == "technician_pc" {
                "Zip & Download to Technician PC"
            } else if !s_arg(args, "destinationPath").is_empty() {
                s_arg(args, "destinationPath")
            } else {
                "Local Volume"
            };
            format!("Backup {count} path(s) -> {dest}")
        }
        "download_file_to_technician" => {
            format!("Download to Technician PC: {}", s_arg(args, "remote_path"))
        }
        _ => serde_json::to_string(args).unwrap_or_else(|_| "{}".into()),
    }
}

pub fn parse_deskbridge_json_output(stdout: &str) -> Value {
    if let Some(start) = stdout.find(JSON_START_MARKER) {
        let after = &stdout[start + JSON_START_MARKER.len()..];
        let body = if let Some(end) = after.find(JSON_END_MARKER) {
            &after[..end]
        } else {
            after
        }
        .trim();
        if let Ok(parsed) = serde_json::from_str::<Value>(body) {
            return parsed;
        }
    }
    let trimmed = stdout.trim();
    if let Ok(parsed) = serde_json::from_str::<Value>(trimmed) {
        return parsed;
    }
    json!({ "ok": true, "rawOutput": stdout })
}

pub fn capture_canvas_png_base64(
    canvas: &Arc<Mutex<TechCanvasBuffer>>,
    crop: Option<(f64, f64, f64, f64)>,
    max_width: u32,
) -> Option<Value> {
    let (w, h, nat_w, nat_h, rgba) = {
        let guard = canvas.lock().expect("tech canvas lock");
        if !guard.has_keyframe
            || guard.width == 0
            || guard.height == 0
            || guard.rgba.len() != (guard.width as usize) * (guard.height as usize) * 4
        {
            return None;
        }
        (
            guard.width,
            guard.height,
            guard.native_width.max(guard.width),
            guard.native_height.max(guard.height),
            guard.rgba.clone(),
        )
    };

    let full_img = RgbaImage::from_raw(w, h, rgba)?;
    let working = if let Some((cx, cy, cw, ch)) = crop {
        let nx = cx.clamp(0.0, 0.99);
        let ny = cy.clamp(0.0, 0.99);
        let nw = cw.clamp(0.01, 1.0 - nx);
        let nh = ch.clamp(0.01, 1.0 - ny);
        let px = ((nx * w as f64).floor() as u32).min(w.saturating_sub(1));
        let py = ((ny * h as f64).floor() as u32).min(h.saturating_sub(1));
        let pw = ((nw * w as f64).round() as u32).max(1).min(w - px);
        let ph = ((nh * h as f64).round() as u32).max(1).min(h - py);
        image::imageops::crop_imm(&full_img, px, py, pw, ph).to_image()
    } else {
        full_img
    };

    let max_w = max_width.clamp(320, 3840);
    let final_img = if working.width() > max_w {
        let scale = max_w as f64 / working.width() as f64;
        let out_h = ((working.height() as f64 * scale).round() as u32).max(1);
        image::imageops::resize(&working, max_w, out_h, FilterType::Triangle)
    } else {
        working
    };

    let out_w = final_img.width();
    let out_h = final_img.height();
    let mut png_bytes = Vec::new();
    PngEncoder::new(&mut png_bytes)
        .write_image(final_img.as_raw(), out_w, out_h, ExtendedColorType::Rgba8)
        .ok()?;

    Some(json!({
        "dataBase64": B64.encode(&png_bytes),
        "mimeType": "image/png",
        "width": out_w,
        "height": out_h,
        "nativeWidth": nat_w,
        "nativeHeight": nat_h,
    }))
}

fn send_raw_wire(raw_out_tx: &mpsc::UnboundedSender<String>, msg: &WireMessage) {
    if let Ok(json_str) = serde_json::to_string(msg) {
        let _ = raw_out_tx.send(json_str);
    }
}

pub fn serialize_raw_wire(msg: &WireMessage) -> Option<String> {
    serde_json::to_string(msg).ok()
}

fn notify_state(ctx: &Arc<TechBackendContext>) {
    if let Some(proxy) = &ctx.proxy {
        let _ = proxy.send_event(crate::session::AppEvent::TechStateChanged);
    }
}

fn update_entry(
    ctx: &Arc<TechBackendContext>,
    request_id: &str,
    status: &str,
    duration_ms: Option<u64>,
    preview: Option<String>,
) {
    {
        let mut st = ctx.state.lock().expect("tech state lock");
        if let Some(ent) = st.ai_entries.iter_mut().find(|e| e.id == request_id) {
            ent.status = status.into();
            if let Some(d) = duration_ms {
                ent.duration_ms = Some(d);
            }
            if preview.is_some() {
                ent.preview = preview;
            }
        }
    }
    notify_state(ctx);
}

#[allow(clippy::too_many_arguments)]
pub fn spawn_mcp_rpc_handler(
    ctx: Arc<TechBackendContext>,
    waiters: Arc<Mutex<RpcWaiters>>,
    raw_out_tx: mpsc::UnboundedSender<String>,
    e2ee_out_tx: mpsc::UnboundedSender<WireMessage>,
    request_id: String,
    tool: String,
    args: Value,
    _timeout_ms: Option<u64>,
    approval_timeout_ms: Option<u64>,
) {
    tokio::spawn(async move {
        let started = Instant::now();
        let started_ms = now_ms();
        let is_read_only = is_read_only_tool(&tool, &args);
        let summary = summarize_tool_call(&tool, &args);

        let reply = |ok: bool, result: Option<Value>, error: Option<String>, code: Option<String>| {
            send_raw_wire(
                &raw_out_tx,
                &WireMessage::McpRpcRes {
                    request_id: request_id.clone(),
                    ok,
                    result,
                    error,
                    code,
                },
            );
        };

        let ai_mode = ctx.state.lock().expect("tech state lock").ai_mode;
        if ai_mode == AiCopilotMode::Off {
            {
                let mut st = ctx.state.lock().expect("tech state lock");
                st.ai_entries.insert(
                    0,
                    AiActivityEntry {
                        id: request_id.clone(),
                        tool: tool.clone(),
                        summary,
                        read_only: is_read_only,
                        status: "denied".into(),
                        started_at_ms: started_ms,
                        duration_ms: Some(0),
                        preview: Some("Blocked: AI Co-Pilot is turned Off.".into()),
                    },
                );
                st.ai_entries.truncate(50);
            }
            notify_state(&ctx);
            reply(
                false,
                None,
                Some("AI Co-Pilot is turned Off by the Technician.".into()),
                Some("AI_COPILOT_OFF".into()),
            );
            return;
        }

        if ai_mode == AiCopilotMode::ApproveWrites && !is_read_only {
            let (app_tx, app_rx) = oneshot::channel();
            let queue_len = {
                let mut w = waiters.lock().expect("waiters lock");
                w.approvals.insert(request_id.clone(), app_tx);
                w.approvals.len()
            };
            {
                let mut st = ctx.state.lock().expect("tech state lock");
                st.ai_entries.insert(
                    0,
                    AiActivityEntry {
                        id: request_id.clone(),
                        tool: tool.clone(),
                        summary: summary.clone(),
                        read_only: false,
                        status: "pending_approval".into(),
                        started_at_ms: started_ms,
                        duration_ms: None,
                        preview: None,
                    },
                );
                st.ai_entries.truncate(50);
                st.pending_ai_approvals
                    .retain(|p| p.id != request_id);
                st.pending_ai_approvals.push(PendingAiApproval {
                    id: request_id.clone(),
                    tool: tool.clone(),
                    summary: summary.clone(),
                });
            }
            notify_state(&ctx);
            send_raw_wire(
                &raw_out_tx,
                &WireMessage::McpRpcState {
                    request_id: request_id.clone(),
                    state: "pending_approval".into(),
                    queue_length: Some(queue_len),
                    ai_mode: Some("approve_writes".into()),
                },
            );

            let wait_ms = approval_timeout_ms.unwrap_or(45_000).clamp(10_000, 120_000);
            let decision = match timeout(Duration::from_millis(wait_ms), app_rx).await {
                Ok(Ok(d)) => d,
                Ok(Err(_)) => ApprovalDecision::Cancelled,
                Err(_) => {
                    waiters.lock().expect("waiters lock").approvals.remove(&request_id);
                    {
                        let mut st = ctx.state.lock().expect("tech state lock");
                        st.pending_ai_approvals.retain(|p| p.id != request_id);
                    }
                    let code_fmt = {
                        let st = ctx.state.lock().expect("tech state lock");
                        format_session_code(&st.active_code)
                    };
                    let msg = format!(
                        "APPROVAL_TIMEOUT: Technician app ({code_fmt}) is in \"Approve Writes\" mode and did not approve \"{tool}\" within {}s. Ask the Technician to click Approve or switch AI Co-Pilot to Full Auto.",
                        wait_ms / 1000
                    );
                    update_entry(
                        &ctx,
                        &request_id,
                        "error",
                        Some(started.elapsed().as_millis() as u64),
                        Some(msg.clone()),
                    );
                    reply(false, None, Some(msg), Some("APPROVAL_TIMEOUT".into()));
                    return;
                }
            };

            {
                let mut st = ctx.state.lock().expect("tech state lock");
                st.pending_ai_approvals.retain(|p| p.id != request_id);
            }
            match decision {
                ApprovalDecision::Approved => {
                    let cur_mode = ctx.state.lock().expect("tech state lock").ai_mode;
                    send_raw_wire(
                        &raw_out_tx,
                        &WireMessage::McpRpcState {
                            request_id: request_id.clone(),
                            state: "running".into(),
                            queue_length: None,
                            ai_mode: Some(cur_mode.as_str().into()),
                        },
                    );
                    update_entry(&ctx, &request_id, "running", None, None);
                }
                ApprovalDecision::Denied => {
                    let msg = format!("Technician denied AI request for {tool}.");
                    update_entry(
                        &ctx,
                        &request_id,
                        "denied",
                        Some(started.elapsed().as_millis() as u64),
                        Some("Denied by Technician".into()),
                    );
                    reply(false, None, Some(msg), Some("APPROVAL_DENIED".into()));
                    return;
                }
                ApprovalDecision::Cancelled => {
                    update_entry(
                        &ctx,
                        &request_id,
                        "error",
                        Some(started.elapsed().as_millis() as u64),
                        Some("Request cancelled".into()),
                    );
                    return;
                }
            }
        } else {
            {
                let mut st = ctx.state.lock().expect("tech state lock");
                st.ai_entries.insert(
                    0,
                    AiActivityEntry {
                        id: request_id.clone(),
                        tool: tool.clone(),
                        summary: summary.clone(),
                        read_only: is_read_only,
                        status: "running".into(),
                        started_at_ms: started_ms,
                        duration_ms: None,
                        preview: None,
                    },
                );
                st.ai_entries.truncate(50);
            }
            notify_state(&ctx);
            send_raw_wire(
                &raw_out_tx,
                &WireMessage::McpRpcState {
                    request_id: request_id.clone(),
                    state: "running".into(),
                    queue_length: None,
                    ai_mode: Some(ai_mode.as_str().into()),
                },
            );
        }

        let exec_res = execute_mcp_tool(
            &ctx,
            &waiters,
            &e2ee_out_tx,
            &tool,
            &args,
            &summary,
        )
        .await;
        let dur_ms = started.elapsed().as_millis() as u64;
        match exec_res {
            Ok((result, preview)) => {
                update_entry(&ctx, &request_id, "done", Some(dur_ms), preview);
                reply(true, Some(result), None, None);
            }
            Err((err_msg, err_code)) => {
                update_entry(&ctx, &request_id, "error", Some(dur_ms), Some(err_msg.clone()));
                reply(false, None, Some(err_msg), err_code);
            }
        }
    });
}

async fn maybe_capture_after(
    canvas: &Arc<Mutex<TechCanvasBuffer>>,
    args: &Value,
) -> Option<Value> {
    let delay_val = args.get("screenshot_after_ms")?;
    if delay_val.is_null() {
        return None;
    }
    let ms = delay_val.as_f64().unwrap_or(600.0).round().clamp(200.0, 3000.0) as u64;
    tokio::time::sleep(Duration::from_millis(ms)).await;
    capture_canvas_png_base64(canvas, None, 1920)
}

async fn exec_guest_command(
    waiters: &Arc<Mutex<RpcWaiters>>,
    e2ee_out_tx: &mpsc::UnboundedSender<WireMessage>,
    command: String,
    shell: Option<String>,
    cwd: Option<String>,
    timeout_sec: u64,
    run_as: Option<String>,
) -> Result<TerminalOutput, (String, Option<String>)> {
    let req_id = format!("ai-term-{}-{}", now_ms(), rand::random::<u32>());
    let (tx, rx) = oneshot::channel();
    waiters
        .lock()
        .expect("waiters lock")
        .term_output
        .insert(req_id.clone(), tx);
    let _ = e2ee_out_tx.send(WireMessage::TermExec {
        request_id: req_id.clone(),
        command,
        cwd,
        shell,
        timeout_sec: Some(timeout_sec),
        run_as,
    });
    match timeout(Duration::from_secs(timeout_sec + 15), rx).await {
        Ok(Ok(out)) => Ok(out),
        _ => {
            waiters.lock().expect("waiters lock").term_output.remove(&req_id);
            Err(("Timed out waiting for Guest command output".into(), None))
        }
    }
}

async fn download_remote_file_to_downloads(
    waiters: &Arc<Mutex<RpcWaiters>>,
    e2ee_out_tx: &mpsc::UnboundedSender<WireMessage>,
    remote_path: String,
    max_size_mb: u64,
) -> Result<Value, (String, Option<String>)> {
    let transfer_id = format!("ai-dl-{}-{}", now_ms(), rand::random::<u32>());
    let max_bytes = max_size_mb.clamp(1, 500) * 1024 * 1024;
    let (tx, rx) = oneshot::channel();
    waiters.lock().expect("waiters lock").file_read.insert(
        transfer_id.clone(),
        FileReadWaiter {
            max_bytes: max_bytes as usize,
            requested_offset: 0,
            file_name: remote_path
                .split(&['\\', '/'][..])
                .last()
                .unwrap_or("download.bin")
                .to_string(),
            total_size: 0,
            full_size: None,
            total_chunks: 1,
            chunks: vec![None],
            received: 0,
            save_to_disk: true,
            tx,
        },
    );
    let _ = e2ee_out_tx.send(WireMessage::FileDownloadReq {
        transfer_id: transfer_id.clone(),
        remote_path,
        offset: None,
        max_bytes: Some(max_bytes),
    });
    match timeout(Duration::from_secs(120), rx).await {
        Ok(Ok(val)) => {
            if val.get("ok").and_then(Value::as_bool) == Some(false) {
                Err((
                    val.get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("Download failed")
                        .into(),
                    None,
                ))
            } else {
                Ok(val)
            }
        }
        _ => {
            waiters.lock().expect("waiters lock").file_read.remove(&transfer_id);
            Err(("Timed out downloading file from Guest".into(), None))
        }
    }
}

async fn execute_mcp_tool(
    ctx: &Arc<TechBackendContext>,
    waiters: &Arc<Mutex<RpcWaiters>>,
    e2ee_out_tx: &mpsc::UnboundedSender<WireMessage>,
    tool: &str,
    args: &Value,
    summary: &str,
) -> Result<(Value, Option<String>), (String, Option<String>)> {
    let snap = {
        let st = ctx.state.lock().expect("tech state lock");
        (
            st.phase,
            st.active_code.clone(),
            st.ai_mode,
            st.pending_ai_approvals.len(),
            st.guest_info.clone(),
            st.desktop_state.clone(),
            st.permissions.clone(),
            st.displays.clone(),
            st.active_display_id.clone(),
            st.term_cwd.clone(),
            st.profile.as_ref().map(|p| p.name.clone()).unwrap_or_else(|| "Technician".into()),
        )
    };
    let (
        phase,
        active_code,
        ai_mode,
        pending_count,
        guest_info,
        desktop_state,
        permissions,
        displays,
        active_display_id,
        term_cwd,
        tech_name,
    ) = snap;

    if phase != TechSessionPhase::Active {
        return Err(("Guest session is not currently active.".into(), None));
    }

    let guest_caps: Vec<String> = guest_info
        .as_ref()
        .and_then(|g| g.capabilities.clone())
        .unwrap_or_default();
    let is_mac = guest_info
        .as_ref()
        .map(|g| g.platform == "darwin")
        .unwrap_or(false);
    let disp_opt = (!active_display_id.is_empty()).then(|| active_display_id.clone());

    match tool {
        "get_session_details" => {
            let preview = format!(
                "{} ({}) · AI={}",
                guest_info.as_ref().map(|g| g.hostname.as_str()).unwrap_or("Guest"),
                guest_info.as_ref().map(|g| g.platform.as_str()).unwrap_or("?"),
                ai_mode.as_str()
            );
            Ok((
                json!({
                    "code": active_code,
                    "formattedCode": format_session_code(&active_code),
                    "status": "active",
                    "aiMode": ai_mode.as_str(),
                    "pendingApprovalCount": pending_count,
                    "technicianClient": "desktop",
                    "technicianTabVisible": true,
                    "guestInfo": guest_info,
                    "desktopState": desktop_state,
                    "permissions": permissions,
                    "displays": displays,
                    "activeDisplayId": active_display_id,
                    "cwd": if term_cwd.is_empty() { Value::Null } else { Value::from(term_cwd) },
                }),
                Some(preview),
            ))
        }

        "take_screenshot" => {
            let crop = args.get("crop").and_then(|c| {
                Some((
                    c.get("x")?.as_f64()?,
                    c.get("y")?.as_f64()?,
                    c.get("w")?.as_f64()?,
                    c.get("h")?.as_f64()?,
                ))
            });
            let max_w = args.get("max_width").and_then(Value::as_u64).unwrap_or(1920) as u32;
            let shot = capture_canvas_png_base64(&ctx.canvas, crop, max_w)
                .ok_or_else(|| ("No active video frame rendered yet.".to_string(), None))?;
            let preview = format!(
                "{}x{} PNG",
                shot.get("width").and_then(Value::as_u64).unwrap_or(0),
                shot.get("height").and_then(Value::as_u64).unwrap_or(0)
            );
            Ok((shot, Some(preview)))
        }

        "get_system_info" => {
            let req_id = format!("ai-sys-{}-{}", now_ms(), rand::random::<u32>());
            let (tx, rx) = oneshot::channel();
            waiters.lock().expect("waiters lock").sysinfo.insert(req_id.clone(), tx);
            let _ = e2ee_out_tx.send(WireMessage::SysinfoReq { request_id: req_id.clone() });
            match timeout(Duration::from_secs(20), rx).await {
                Ok(Ok(tel)) => {
                    let preview = format!("{} · CPU {}%", tel.hostname, tel.cpu_load_percent);
                    Ok((serde_json::to_value(tel).unwrap_or(Value::Null), Some(preview)))
                }
                _ => {
                    waiters.lock().expect("waiters lock").sysinfo.remove(&req_id);
                    Err(("Timed out waiting for Guest system telemetry".into(), None))
                }
            }
        }

        "list_files" => {
            if !permissions.file_transfer {
                return Err(("Guest has disabled File Transfer permission.".into(), None));
            }
            let req_id = format!("ai-fs-{}-{}", now_ms(), rand::random::<u32>());
            let path = args.get("path").and_then(Value::as_str).map(String::from);
            let (tx, rx) = oneshot::channel();
            waiters.lock().expect("waiters lock").fs_list.insert(req_id.clone(), tx);
            let _ = e2ee_out_tx.send(WireMessage::FsListReq {
                request_id: req_id.clone(),
                path,
            });
            match timeout(Duration::from_secs(20), rx).await {
                Ok(Ok(res)) => {
                    if let Some(err) = res.error {
                        Err((err, None))
                    } else {
                        let preview = format!("{} ({} entries)", res.path, res.entries.len());
                        Ok((serde_json::to_value(res).unwrap_or(Value::Null), Some(preview)))
                    }
                }
                _ => {
                    waiters.lock().expect("waiters lock").fs_list.remove(&req_id);
                    Err(("Timed out listing Guest directory".into(), None))
                }
            }
        }

        "read_file" => {
            if !permissions.file_transfer {
                return Err(("Guest has disabled File Transfer permission.".into(), None));
            }
            let remote_path = s_arg(args, "remote_path").to_string();
            if remote_path.is_empty() {
                return Err(("Missing remote_path".into(), None));
            }
            let req_offset = args.get("offset").and_then(Value::as_u64);
            let req_max = args
                .get("max_bytes")
                .and_then(Value::as_u64)
                .unwrap_or(262_144)
                .clamp(1024, 524_288);
            if req_offset.unwrap_or(0) > 0 && !guest_caps.iter().any(|c| c == "file_range") {
                return Err((
                    "Connected Guest version does not support byte-offset file_range reads yet. Update Guest DeskBridge or read with run_command.".into(),
                    None,
                ));
            }
            let transfer_id = format!("ai-rd-{}-{}", now_ms(), rand::random::<u32>());
            let (tx, rx) = oneshot::channel();
            waiters.lock().expect("waiters lock").file_read.insert(
                transfer_id.clone(),
                FileReadWaiter {
                    max_bytes: req_max as usize,
                    requested_offset: req_offset.unwrap_or(0),
                    file_name: remote_path.clone(),
                    total_size: 0,
                    full_size: None,
                    total_chunks: 1,
                    chunks: vec![None],
                    received: 0,
                    save_to_disk: false,
                    tx,
                },
            );
            let send_max = (args.get("max_bytes").is_some() || req_offset.is_some()).then_some(req_max);
            let _ = e2ee_out_tx.send(WireMessage::FileDownloadReq {
                transfer_id: transfer_id.clone(),
                remote_path: remote_path.clone(),
                offset: req_offset,
                max_bytes: send_max,
            });
            match timeout(Duration::from_secs(35), rx).await {
                Ok(Ok(val)) => {
                    if val.get("ok").and_then(Value::as_bool) == Some(false) {
                        Err((
                            val.get("error").and_then(Value::as_str).unwrap_or("Read failed").into(),
                            None,
                        ))
                    } else {
                        let preview = format!(
                            "{remote_path} ({}/{} B)",
                            val.get("bytesRead").and_then(Value::as_u64).unwrap_or(0),
                            val.get("size").and_then(Value::as_u64).unwrap_or(0)
                        );
                        Ok((val, Some(preview)))
                    }
                }
                _ => {
                    waiters.lock().expect("waiters lock").file_read.remove(&transfer_id);
                    Err(("Timed out reading Guest file".into(), None))
                }
            }
        }

        "write_file" => {
            if !permissions.file_transfer {
                return Err(("Guest has disabled File Transfer permission.".into(), None));
            }
            let remote_dir = s_arg(args, "remote_dir").to_string();
            let file_name = s_arg(args, "file_name").to_string();
            let content = s_arg(args, "content");
            let raw_bytes = if s_arg(args, "encoding") == "base64" {
                B64.decode(content.trim())
                    .map_err(|e| (format!("Invalid base64 content: {e}"), None))?
            } else {
                content.as_bytes().to_vec()
            };
            let transfer_id = format!("ai-wr-{}-{}", now_ms(), rand::random::<u32>());
            let total_chunks = (raw_bytes.len().max(1)).div_ceil(FILE_CHUNK_SIZE) as u64;
            let (tx, rx) = oneshot::channel();
            waiters
                .lock()
                .expect("waiters lock")
                .file_upload
                .insert(transfer_id.clone(), tx);
            let _ = e2ee_out_tx.send(WireMessage::FileOffer {
                transfer_id: transfer_id.clone(),
                direction: "to_guest".into(),
                file_name,
                total_size: raw_bytes.len() as u64,
                full_size: None,
                offset: None,
                target_dir: (!remote_dir.is_empty()).then_some(remote_dir),
                total_chunks,
            });
            if raw_bytes.is_empty() {
                let _ = e2ee_out_tx.send(WireMessage::FileChunk {
                    transfer_id: transfer_id.clone(),
                    index: 0,
                    data: String::new(),
                });
            } else {
                for (i, slice) in raw_bytes.chunks(FILE_CHUNK_SIZE).enumerate() {
                    let _ = e2ee_out_tx.send(WireMessage::FileChunk {
                        transfer_id: transfer_id.clone(),
                        index: i as u64,
                        data: B64.encode(slice),
                    });
                }
            }
            let _ = e2ee_out_tx.send(WireMessage::FileComplete {
                transfer_id: transfer_id.clone(),
                saved_path: None,
                error: None,
            });
            match timeout(Duration::from_secs(30), rx).await {
                Ok(Ok((ok, saved_path, err))) => {
                    if !ok {
                        Err((err.unwrap_or_else(|| "Upload failed".into()), None))
                    } else {
                        let preview = format!("Saved to {}", saved_path.as_deref().unwrap_or(""));
                        Ok((json!({ "ok": true, "savedPath": saved_path }), Some(preview)))
                    }
                }
                _ => {
                    waiters.lock().expect("waiters lock").file_upload.remove(&transfer_id);
                    Err(("Timed out uploading file to Guest".into(), None))
                }
            }
        }

        "run_command" | "run_playbook" => {
            if !permissions.remote_terminal {
                return Err(("Guest has disabled Remote Terminal permission.".into(), None));
            }
            let command = s_arg(args, "command").to_string();
            if command.trim().is_empty() {
                return Err(("Empty command".into(), None));
            }
            let shell = args
                .get("shell")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty() && *s != "auto")
                .map(String::from);
            let cwd = args
                .get("cwd")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .or_else(|| (!term_cwd.is_empty()).then_some(term_cwd));
            let bg = tool == "run_playbook" && args.get("background").and_then(Value::as_bool) == Some(true);
            if bg {
                if !guest_caps.iter().any(|c| c == "jobs") {
                    return Err((
                        "Connected Guest DeskBridge version does not support background jobs (requires capability \"jobs\"). Re-run with background=false or update the Guest app.".into(),
                        None,
                    ));
                }
                let job_t = args
                    .get("timeout_sec")
                    .or_else(|| args.get("timeoutSec"))
                    .and_then(Value::as_u64)
                    .unwrap_or(600)
                    .clamp(5, 1800);
                let req_id = format!("ai-job-{}-{}", now_ms(), rand::random::<u32>());
                let (tx, rx) = oneshot::channel();
                waiters.lock().expect("waiters lock").term_job.insert(req_id.clone(), tx);
                let _ = e2ee_out_tx.send(WireMessage::TermJobStart {
                    request_id: req_id.clone(),
                    command,
                    cwd,
                    shell,
                    timeout_sec: Some(job_t),
                    run_as: None,
                });
                return match timeout(Duration::from_secs(20), rx).await {
                    Ok(Ok(job)) => {
                        let preview = format!("Started bg playbook -> {}", job.job_id);
                        Ok((serde_json::to_value(job).unwrap_or(Value::Null), Some(preview)))
                    }
                    _ => {
                        waiters.lock().expect("waiters lock").term_job.remove(&req_id);
                        Err(("Timed out starting background playbook job".into(), None))
                    }
                };
            }
            let timeout_sec = args
                .get("timeout_sec")
                .or_else(|| args.get("timeoutSec"))
                .and_then(Value::as_u64)
                .unwrap_or(60)
                .clamp(5, 180);
            let run_as = match s_arg(args, "run_as") {
                "system" => Some("system".to_string()),
                "active_user" => Some("active_user".to_string()),
                _ => None,
            };
            let out = exec_guest_command(waiters, e2ee_out_tx, command, shell, cwd, timeout_sec, run_as).await?;
            let preview_body = if !out.stdout.is_empty() { &out.stdout } else { &out.stderr };
            let preview = format!(
                "exit {} · {}",
                out.exit_code,
                preview_body.chars().take(200).collect::<String>()
            );
            Ok((serde_json::to_value(out).unwrap_or(Value::Null), Some(preview)))
        }

        "start_command" => {
            if !permissions.remote_terminal {
                return Err(("Guest has disabled Remote Terminal permission.".into(), None));
            }
            if !guest_caps.iter().any(|c| c == "jobs") {
                return Err((
                    "Connected Guest DeskBridge version does not support background jobs (requires capability \"jobs\").".into(),
                    None,
                ));
            }
            let command = s_arg(args, "command").to_string();
            if command.trim().is_empty() {
                return Err(("Empty command".into(), None));
            }
            let shell = args.get("shell").and_then(Value::as_str).filter(|s| !s.is_empty() && *s != "auto").map(String::from);
            let cwd = args.get("cwd").and_then(Value::as_str).filter(|s| !s.is_empty()).map(String::from).or_else(|| (!term_cwd.is_empty()).then_some(term_cwd));
            let timeout_sec = args.get("timeout_sec").and_then(Value::as_u64).unwrap_or(600).clamp(5, 1800);
            let run_as = match s_arg(args, "run_as") {
                "system" => Some("system".to_string()),
                "active_user" => Some("active_user".to_string()),
                _ => None,
            };
            let req_id = format!("ai-job-{}-{}", now_ms(), rand::random::<u32>());
            let (tx, rx) = oneshot::channel();
            waiters.lock().expect("waiters lock").term_job.insert(req_id.clone(), tx);
            let _ = e2ee_out_tx.send(WireMessage::TermJobStart {
                request_id: req_id.clone(),
                command,
                cwd,
                shell,
                timeout_sec: Some(timeout_sec),
                run_as,
            });
            match timeout(Duration::from_secs(20), rx).await {
                Ok(Ok(job)) => {
                    let preview = format!("Started job {} ({})", job.job_id, job.status);
                    Ok((serde_json::to_value(job).unwrap_or(Value::Null), Some(preview)))
                }
                _ => {
                    waiters.lock().expect("waiters lock").term_job.remove(&req_id);
                    Err(("Timed out starting background command".into(), None))
                }
            }
        }

        "get_job_status" => {
            if !permissions.remote_terminal {
                return Err(("Guest has disabled Remote Terminal permission.".into(), None));
            }
            let req_id = format!("ai-jp-{}-{}", now_ms(), rand::random::<u32>());
            let job_id = s_arg(args, "job_id").trim().to_string();
            let (tx, rx) = oneshot::channel();
            waiters.lock().expect("waiters lock").term_job.insert(req_id.clone(), tx);
            let _ = e2ee_out_tx.send(WireMessage::TermJobPoll {
                request_id: req_id.clone(),
                job_id,
                stdout_offset: args.get("stdout_offset").and_then(Value::as_u64).map(|v| v as usize),
                stderr_offset: args.get("stderr_offset").and_then(Value::as_u64).map(|v| v as usize),
                max_bytes: args.get("max_bytes").and_then(Value::as_u64).map(|v| v as usize),
            });
            match timeout(Duration::from_secs(20), rx).await {
                Ok(Ok(job)) => {
                    let preview = format!("{}: {}", job.job_id, job.status);
                    Ok((serde_json::to_value(job).unwrap_or(Value::Null), Some(preview)))
                }
                _ => {
                    waiters.lock().expect("waiters lock").term_job.remove(&req_id);
                    Err(("Timed out polling background job status".into(), None))
                }
            }
        }

        "cancel_job" => {
            if !permissions.remote_terminal {
                return Err(("Guest has disabled Remote Terminal permission.".into(), None));
            }
            let req_id = format!("ai-jc-{}-{}", now_ms(), rand::random::<u32>());
            let job_id = s_arg(args, "job_id").trim().to_string();
            let (tx, rx) = oneshot::channel();
            waiters.lock().expect("waiters lock").term_job.insert(req_id.clone(), tx);
            let _ = e2ee_out_tx.send(WireMessage::TermJobCancel {
                request_id: req_id.clone(),
                job_id,
            });
            match timeout(Duration::from_secs(20), rx).await {
                Ok(Ok(job)) => {
                    let preview = format!("Cancelled {} ({})", job.job_id, job.status);
                    Ok((serde_json::to_value(job).unwrap_or(Value::Null), Some(preview)))
                }
                _ => {
                    waiters.lock().expect("waiters lock").term_job.remove(&req_id);
                    Err(("Timed out cancelling background job".into(), None))
                }
            }
        }

        "list_windows" => {
            if !guest_caps.iter().any(|c| c == "windows") {
                return Err((
                    "Connected Guest DeskBridge version does not support native list_windows yet (requires capability \"windows\").".into(),
                    None,
                ));
            }
            let req_id = format!("ai-win-{}-{}", now_ms(), rand::random::<u32>());
            let (tx, rx) = oneshot::channel();
            waiters.lock().expect("waiters lock").windows_list.insert(req_id.clone(), tx);
            let _ = e2ee_out_tx.send(WireMessage::WindowsListReq { request_id: req_id.clone() });
            match timeout(Duration::from_secs(20), rx).await {
                Ok(Ok((display_id, windows))) => {
                    let preview = format!("{} visible window(s)", windows.len());
                    Ok((json!({ "displayId": display_id, "windows": windows }), Some(preview)))
                }
                _ => {
                    waiters.lock().expect("waiters lock").windows_list.remove(&req_id);
                    Err(("Timed out listing Guest desktop windows".into(), None))
                }
            }
        }

        "find_user_data" => {
            if !permissions.remote_terminal {
                return Err(("Guest has disabled Remote Terminal permission.".into(), None));
            }
            let cmd = if is_mac { s_arg(args, "macosCommand") } else { s_arg(args, "windowsCommand") };
            if cmd.trim().is_empty() {
                return Err(("Missing discovery script payload.".into(), None));
            }
            let out = exec_guest_command(
                waiters,
                e2ee_out_tx,
                cmd.to_string(),
                Some(if is_mac { "bash" } else { "powershell" }.into()),
                None,
                180,
                None,
            )
            .await?;
            let scan = parse_deskbridge_json_output(&out.stdout);
            Ok((
                json!({ "scan": scan, "stdout": out.stdout, "stderr": out.stderr, "exitCode": out.exit_code }),
                Some("User data scan completed".into()),
            ))
        }

        "backup_user_data" => {
            if !permissions.remote_terminal {
                return Err(("Guest has disabled Remote Terminal permission.".into(), None));
            }
            let cmd = if is_mac { s_arg(args, "macosCommand") } else { s_arg(args, "windowsCommand") };
            let dest = if s_arg(args, "destination") == "technician_pc" {
                "technician_pc"
            } else {
                "local_volume"
            };
            let max_mb = args.get("maxSizeMb").and_then(Value::as_u64).unwrap_or(200).clamp(1, 500);
            let out = exec_guest_command(
                waiters,
                e2ee_out_tx,
                cmd.to_string(),
                Some(if is_mac { "bash" } else { "powershell" }.into()),
                None,
                300,
                None,
            )
            .await?;
            let mut backup = parse_deskbridge_json_output(&out.stdout);
            if backup.get("ok").and_then(Value::as_bool) == Some(false) {
                return Err((
                    backup.get("error").and_then(Value::as_str).unwrap_or("Backup failed").into(),
                    None,
                ));
            }
            if dest == "technician_pc" {
                if let Some(archive_path) = backup.get("archivePath").and_then(Value::as_str).map(String::from) {
                    let bytes = backup.get("archiveBytes").and_then(Value::as_u64).unwrap_or(0);
                    if bytes <= max_mb * 1024 * 1024 {
                        if let Ok(dl) = download_remote_file_to_downloads(waiters, e2ee_out_tx, archive_path, max_mb).await {
                            if let Some(obj) = backup.as_object_mut() {
                                obj.insert("transferStatus".into(), dl.get("transferStatus").cloned().unwrap_or(json!("downloaded")));
                                obj.insert("savedPath".into(), dl.get("savedPath").cloned().unwrap_or(Value::Null));
                            }
                        }
                    } else if let Some(obj) = backup.as_object_mut() {
                        obj.insert("transferStatus".into(), json!("too_large_for_auto_download"));
                    }
                }
            }
            Ok((json!({ "backup": backup }), Some("Backup completed".into())))
        }

        "download_file_to_technician" => {
            if !permissions.file_transfer {
                return Err(("Guest has disabled File Transfer permission.".into(), None));
            }
            let remote_path = s_arg(args, "remote_path").trim().to_string();
            if remote_path.is_empty() {
                return Err(("Missing remote_path".into(), None));
            }
            let max_mb = args.get("max_size_mb").and_then(Value::as_u64).unwrap_or(200).clamp(1, 500);
            let dl = download_remote_file_to_downloads(waiters, e2ee_out_tx, remote_path.clone(), max_mb).await?;
            Ok((dl, Some(format!("Downloaded {remote_path}"))))
        }

        "kill_process" => {
            if !permissions.remote_control {
                return Err(("Guest has disabled Remote Control permission.".into(), None));
            }
            let pid = args.get("pid").and_then(Value::as_u64).unwrap_or(0) as u32;
            let req_id = format!("ai-kill-{}-{}", now_ms(), rand::random::<u32>());
            let (tx, rx) = oneshot::channel();
            waiters.lock().expect("waiters lock").process_kill.insert(req_id.clone(), tx);
            let _ = e2ee_out_tx.send(WireMessage::ProcessKillReq {
                request_id: req_id.clone(),
                pid,
            });
            match timeout(Duration::from_secs(15), rx).await {
                Ok(Ok((ok, err))) => {
                    if !ok {
                        Err((err.unwrap_or_else(|| "Failed to kill process".into()), None))
                    } else {
                        Ok((json!({ "ok": true, "pid": pid }), Some(format!("Killed PID {pid}"))))
                    }
                }
                _ => {
                    waiters.lock().expect("waiters lock").process_kill.remove(&req_id);
                    Err(("Timed out killing process".into(), None))
                }
            }
        }

        "click_screen" => {
            if !permissions.remote_control {
                return Err(("Guest has disabled Remote Control permission.".into(), None));
            }
            let x = args.get("x").and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 1.0);
            let y = args.get("y").and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 1.0);
            let button = match s_arg(args, "button") {
                "right" => "right",
                "middle" => "middle",
                _ => "left",
            };
            let clicks = if args.get("clicks").and_then(Value::as_u64) == Some(2) { 2 } else { 1 };
            let _ = e2ee_out_tx.send(WireMessage::MouseMove { x, y, display_id: disp_opt.clone() });
            let _ = e2ee_out_tx.send(WireMessage::MouseDown { x, y, button: button.into(), clicks: Some(1), display_id: disp_opt.clone() });
            let _ = e2ee_out_tx.send(WireMessage::MouseUp { x, y, button: button.into(), display_id: disp_opt.clone() });
            if clicks == 2 {
                let _ = e2ee_out_tx.send(WireMessage::MouseDown { x, y, button: button.into(), clicks: Some(2), display_id: disp_opt.clone() });
                let _ = e2ee_out_tx.send(WireMessage::MouseUp { x, y, button: button.into(), display_id: disp_opt });
            }
            let mut out = json!({ "ok": true, "x": x, "y": y, "button": button, "clicks": clicks });
            if let Some(shot) = maybe_capture_after(&ctx.canvas, args).await {
                out["screenshot"] = shot;
            }
            Ok((out, Some(format!("{button} click ({x:.2}, {y:.2})"))))
        }

        "hover_screen" => {
            if !permissions.remote_control {
                return Err(("Guest has disabled Remote Control permission.".into(), None));
            }
            let x = args.get("x").and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 1.0);
            let y = args.get("y").and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 1.0);
            let _ = e2ee_out_tx.send(WireMessage::MouseMove { x, y, display_id: disp_opt });
            let mut out = json!({ "ok": true, "x": x, "y": y });
            if let Some(shot) = maybe_capture_after(&ctx.canvas, args).await {
                out["screenshot"] = shot;
            }
            Ok((out, Some(format!("hover ({x:.2}, {y:.2})"))))
        }

        "scroll_screen" => {
            if !permissions.remote_control {
                return Err(("Guest has disabled Remote Control permission.".into(), None));
            }
            let x = args.get("x").and_then(Value::as_f64).unwrap_or(0.5).clamp(0.0, 1.0);
            let y = args.get("y").and_then(Value::as_f64).unwrap_or(0.5).clamp(0.0, 1.0);
            let dx = args.get("delta_x").and_then(Value::as_f64).unwrap_or(0.0).round().clamp(-5000.0, 5000.0);
            let dy = args.get("delta_y").and_then(Value::as_f64).unwrap_or(0.0).round().clamp(-5000.0, 5000.0);
            if dx == 0.0 && dy == 0.0 {
                return Err(("Provide non-zero delta_x or delta_y".into(), None));
            }
            let _ = e2ee_out_tx.send(WireMessage::MouseWheel { x, y, delta_x: dx, delta_y: dy, display_id: disp_opt });
            Ok((json!({ "ok": true, "x": x, "y": y, "deltaX": dx, "deltaY": dy }), Some(format!("Scrolled ({dx}, {dy})"))))
        }

        "select_display" => {
            if !permissions.view_screen {
                return Err(("Guest has disabled View Screen permission.".into(), None));
            }
            let req_id = s_arg(args, "display_id").trim().to_string();
            let found = displays.iter().find(|d| d.id == req_id).cloned().ok_or_else(|| {
                let avail = displays.iter().map(|d| format!("{} ({} {}x{})", d.id, d.name, d.width, d.height)).collect::<Vec<_>>().join(", ");
                (format!("Display \"{req_id}\" not found. Available: {avail}"), None)
            })?;
            {
                let mut st = ctx.state.lock().expect("tech state lock");
                st.active_display_id = found.id.clone();
            }
            notify_state(ctx);
            let _ = e2ee_out_tx.send(WireMessage::DisplaySelect { display_id: found.id.clone() });
            Ok((json!({ "ok": true, "display": found }), Some(format!("Switched to display {}", found.name))))
        }

        "type_text" => {
            if !permissions.remote_control {
                return Err(("Guest has disabled Remote Control permission.".into(), None));
            }
            let text = s_arg(args, "text").to_string();
            let chars = text.chars().count();
            let _ = e2ee_out_tx.send(WireMessage::KeyType { text });
            let mut out = json!({ "ok": true, "chars": chars });
            if let Some(shot) = maybe_capture_after(&ctx.canvas, args).await {
                out["screenshot"] = shot;
            }
            Ok((out, Some(format!("Typed {chars} chars"))))
        }

        "send_hotkey" => {
            if !permissions.remote_control {
                return Err(("Guest has disabled Remote Control permission.".into(), None));
            }
            let act = s_arg(args, "action").trim();
            let code = s_arg(args, "code").trim();
            let preview = if !act.is_empty() {
                let _ = e2ee_out_tx.send(WireMessage::SpecialAction { action: act.into() });
                format!("Action: {act}")
            } else if !code.is_empty() {
                let mods: Vec<String> = args
                    .get("modifiers")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .filter(|m| matches!(*m, "ctrl" | "alt" | "shift" | "meta"))
                            .map(String::from)
                            .collect()
                    })
                    .unwrap_or_default();
                let label = format!("{}+{}", mods.join("+"), code);
                let _ = e2ee_out_tx.send(WireMessage::KeyCombo { modifiers: mods, code: code.into() });
                label
            } else {
                return Err(("Provide either action or modifiers+code".into(), None));
            };
            let mut out = json!({ "ok": true });
            if let Some(shot) = maybe_capture_after(&ctx.canvas, args).await {
                out["screenshot"] = shot;
            }
            Ok((out, Some(preview)))
        }

        "request_elevation" => {
            if !permissions.remote_control {
                return Err(("Guest has disabled Remote Control permission.".into(), None));
            }
            let mode = if s_arg(args, "mode") == "service" { "service" } else { "admin" };
            let reason = s_arg(args, "reason").trim().to_string();
            if mode == "service" {
                if guest_info.as_ref().and_then(|g| g.is_system) == Some(true) {
                    return Ok((
                        json!({ "ok": true, "alreadySystem": true, "canInteractWithUac": true }),
                        Some("Already running as LocalSystem service".into()),
                    ));
                }
                if guest_info.as_ref().and_then(|g| g.is_elevated) != Some(true)
                    && guest_info.as_ref().and_then(|g| g.can_elevate) == Some(false)
                {
                    return Err((
                        "Logged-in Guest user is a Standard Windows user (canElevate=false); installing DeskBridgeService requires an Administrator username & password. Continue in Standard User mode and ask the Guest to handle UAC prompts locally unless an Administrator is present.".into(),
                        Some("STANDARD_USER_NO_ADMIN".into()),
                    ));
                }
                let enable_unattended = args.get("enable_unattended").and_then(Value::as_bool) == Some(true);
                let chat = ChatMessage {
                    id: format!("ai-{}-{}", now_ms(), rand::random::<u32>()),
                    sender: "technician".into(),
                    sender_name: format!("{tech_name} (AI Co-Pilot)"),
                    text: format!("Upgrading support session to DeskBridge Windows Service (LocalSystem) for full UAC & admin control: {reason}. If prompted by Windows UAC, please click \"Yes\" once."),
                    timestamp: now_ms(),
                };
                ctx.state.lock().expect("tech state lock").chat_messages.push(chat.clone());
                let _ = e2ee_out_tx.send(WireMessage::ChatMessage { message: chat });
                let _ = e2ee_out_tx.send(WireMessage::SpecialAction {
                    action: if enable_unattended { "elevate_service_unattended" } else { "elevate_service" }.into(),
                });
                notify_state(ctx);
                return Ok((
                    json!({ "ok": true, "requested": true, "mode": "service", "enableUnattended": enable_unattended }),
                    Some("Service upgrade requested".into()),
                ));
            }
            if guest_info.as_ref().and_then(|g| g.is_elevated) == Some(true) {
                return Ok((json!({ "ok": true, "alreadyElevated": true }), Some("Already elevated".into())));
            }
            if guest_info.as_ref().and_then(|g| g.can_elevate) == Some(false) {
                return Err((
                    "Logged-in Guest user is not in local Administrators (canElevate=false); UAC elevation requires an admin password.".into(),
                    Some("CANNOT_ELEVATE".into()),
                ));
            }
            let chat = ChatMessage {
                id: format!("ai-{}-{}", now_ms(), rand::random::<u32>()),
                sender: "technician".into(),
                sender_name: format!("{tech_name} (AI Co-Pilot)"),
                text: format!("Requesting Administrator permission: {reason}. Please click \"Yes\" on the Windows UAC prompt to continue."),
                timestamp: now_ms(),
            };
            ctx.state.lock().expect("tech state lock").chat_messages.push(chat.clone());
            let _ = e2ee_out_tx.send(WireMessage::ChatMessage { message: chat });
            let _ = e2ee_out_tx.send(WireMessage::SpecialAction { action: "elevate_admin".into() });
            notify_state(ctx);
            Ok((json!({ "ok": true, "requested": true, "mode": "admin" }), Some("Elevation requested".into())))
        }

        "read_registry" | "search_registry" | "write_registry" | "delete_registry" => {
            if is_mac {
                return Err(("Windows Registry tools are only supported on Windows Guests.".into(), None));
            }
            if guest_caps.iter().any(|c| c == "registry") {
                let req_id = format!("ai-reg-{}-{}", now_ms(), rand::random::<u32>());
                let hive = if s_arg(args, "hive").is_empty() { "HKLM" } else { s_arg(args, "hive") }.to_string();
                let path = s_arg(args, "path").to_string();
                let view = match s_arg(args, "view") { "64" => Some("64".into()), "32" => Some("32".into()), _ => Some("default".into()) };
                let user_context = match s_arg(args, "userContext") { "active_user" => Some("active_user".into()), "system" => Some("system".into()), _ => Some("auto".into()) };
                match tool {
                    "read_registry" => {
                        let (tx, rx) = oneshot::channel();
                        waiters.lock().expect("waiters lock").reg_read.insert(req_id.clone(), tx);
                        let _ = e2ee_out_tx.send(WireMessage::RegReadReq {
                            request_id: req_id.clone(),
                            req: crate::win_registry::RegReadRequest {
                                hive,
                                path,
                                value_name: args.get("valueName").and_then(Value::as_str).map(String::from),
                                view,
                                user_context,
                                recursive: args.get("recursive").and_then(Value::as_bool),
                                max_depth: args.get("maxDepth").and_then(Value::as_u64).map(|v| v as u32),
                                subkeys_offset: args.get("subkeysOffset").and_then(Value::as_u64).map(|v| v as usize),
                                subkeys_limit: args.get("subkeysLimit").and_then(Value::as_u64).map(|v| v as usize),
                                values_offset: args.get("valuesOffset").and_then(Value::as_u64).map(|v| v as usize),
                                values_limit: args.get("valuesLimit").and_then(Value::as_u64).map(|v| v as usize),
                                max_binary_bytes: args.get("maxBinaryBytes").and_then(Value::as_u64).map(|v| v as usize),
                            },
                        });
                        match timeout(Duration::from_secs(25), rx).await {
                            Ok(Ok(res)) if res.ok => {
                                let p = format!("{} ({} keys, {} values)", res.resolved_path, res.subkey_count, res.value_count);
                                Ok((serde_json::to_value(res).unwrap_or(Value::Null), Some(p)))
                            }
                            Ok(Ok(res)) => Err((res.error.unwrap_or_else(|| "Registry read failed".into()), None)),
                            _ => {
                                waiters.lock().expect("waiters lock").reg_read.remove(&req_id);
                                Err(("Timed out reading Windows Registry".into(), None))
                            }
                        }
                    }
                    "search_registry" => {
                        let (tx, rx) = oneshot::channel();
                        waiters.lock().expect("waiters lock").reg_search.insert(req_id.clone(), tx);
                        let _ = e2ee_out_tx.send(WireMessage::RegSearchReq {
                            request_id: req_id.clone(),
                            req: crate::win_registry::RegSearchRequest {
                                hive,
                                path,
                                query: s_arg(args, "query").to_string(),
                                search_keys: args.get("searchKeys").and_then(Value::as_bool),
                                search_value_names: args.get("searchValueNames").and_then(Value::as_bool),
                                search_value_data: args.get("searchValueData").and_then(Value::as_bool),
                                view,
                                user_context,
                                max_depth: args.get("maxDepth").and_then(Value::as_u64).map(|v| v as u32),
                                max_results: args.get("maxResults").and_then(Value::as_u64).map(|v| v as usize),
                            },
                        });
                        match timeout(Duration::from_secs(60), rx).await {
                            Ok(Ok(res)) if res.ok => {
                                let p = format!("{} hit(s) in {} keys", res.hits.len(), res.scanned_keys);
                                Ok((serde_json::to_value(res).unwrap_or(Value::Null), Some(p)))
                            }
                            Ok(Ok(res)) => Err((res.error.unwrap_or_else(|| "Registry search failed".into()), None)),
                            _ => {
                                waiters.lock().expect("waiters lock").reg_search.remove(&req_id);
                                Err(("Timed out searching Windows Registry".into(), None))
                            }
                        }
                    }
                    "write_registry" => {
                        let (tx, rx) = oneshot::channel();
                        waiters.lock().expect("waiters lock").reg_write.insert(req_id.clone(), tx);
                        let _ = e2ee_out_tx.send(WireMessage::RegWriteReq {
                            request_id: req_id.clone(),
                            req: crate::win_registry::RegWriteRequest {
                                hive,
                                path,
                                value_name: s_arg(args, "valueName").to_string(),
                                value_type: if s_arg(args, "valueType").is_empty() { "REG_SZ" } else { s_arg(args, "valueType") }.to_string(),
                                value_data: args.get("valueData").cloned().unwrap_or(json!("")),
                                view,
                                user_context,
                            },
                        });
                        match timeout(Duration::from_secs(25), rx).await {
                            Ok(Ok(res)) if res.ok => {
                                let p = format!("Wrote {}", res.resolved_path);
                                Ok((serde_json::to_value(res).unwrap_or(Value::Null), Some(p)))
                            }
                            Ok(Ok(res)) => Err((res.error.unwrap_or_else(|| "Registry write failed".into()), None)),
                            _ => {
                                waiters.lock().expect("waiters lock").reg_write.remove(&req_id);
                                Err(("Timed out writing Windows Registry".into(), None))
                            }
                        }
                    }
                    _ => {
                        let (tx, rx) = oneshot::channel();
                        waiters.lock().expect("waiters lock").reg_delete.insert(req_id.clone(), tx);
                        let _ = e2ee_out_tx.send(WireMessage::RegDeleteReq {
                            request_id: req_id.clone(),
                            req: crate::win_registry::RegDeleteRequest {
                                hive,
                                path,
                                value_name: args.get("valueName").and_then(Value::as_str).map(String::from),
                                view,
                                user_context,
                            },
                        });
                        match timeout(Duration::from_secs(25), rx).await {
                            Ok(Ok(res)) if res.ok => {
                                let p = format!("Deleted {}", res.resolved_path);
                                Ok((serde_json::to_value(res).unwrap_or(Value::Null), Some(p)))
                            }
                            Ok(Ok(res)) => Err((res.error.unwrap_or_else(|| "Registry delete failed".into()), None)),
                            _ => {
                                waiters.lock().expect("waiters lock").reg_delete.remove(&req_id);
                                Err(("Timed out deleting Windows Registry entry".into(), None))
                            }
                        }
                    }
                }
            } else {
                if !permissions.remote_terminal {
                    return Err(("Guest lacks native registry capability and Remote Terminal is disabled.".into(), None));
                }
                let ps_cmd = s_arg(args, "windowsCommand");
                if ps_cmd.trim().is_empty() {
                    return Err(("Missing registry fallback script.".into(), None));
                }
                let out = exec_guest_command(waiters, e2ee_out_tx, ps_cmd.into(), Some("powershell".into()), None, if tool == "search_registry" { 90 } else { 45 }, None).await?;
                let parsed = parse_deskbridge_json_output(&out.stdout);
                if parsed.get("ok").and_then(Value::as_bool) == Some(false) {
                    Err((parsed.get("error").and_then(Value::as_str).unwrap_or(&out.stderr).into(), None))
                } else {
                    Ok((parsed, Some(format!("{tool} (PS fallback)"))))
                }
            }
        }

        "get_uac_status" => {
            let want_shot = args.get("include_screenshot").and_then(Value::as_bool) != Some(false);
            if !guest_caps.iter().any(|c| c == "uac") {
                let mut val = json!({
                    "uacPromptActive": desktop_state.as_ref().map(|d| d.uac_prompt_active).unwrap_or(false),
                    "activeDesktop": desktop_state.as_ref().map(|d| d.active_desktop.as_str()).unwrap_or("Unknown"),
                    "isSystem": guest_info.as_ref().and_then(|g| g.is_system).unwrap_or(false),
                    "isElevated": guest_info.as_ref().and_then(|g| g.is_elevated).unwrap_or(false),
                    "canElevate": guest_info.as_ref().and_then(|g| g.can_elevate),
                    "uacSecureDesktopEnabled": guest_info.as_ref().and_then(|g| g.uac_secure_desktop_enabled),
                    "canInteractWithUac": guest_info.as_ref().and_then(|g| g.can_interact_with_uac).unwrap_or(false),
                    "note": "Update Guest DeskBridge for native UAC Secure Desktop inspection.",
                });
                if want_shot {
                    if let Some(shot) = capture_canvas_png_base64(&ctx.canvas, None, 1920) {
                        val["screenshot"] = shot;
                    }
                }
                return Ok((val, Some("UAC inspection unavailable (update Guest)".into())));
            }
            let req_id = format!("ai-uac-{}-{}", now_ms(), rand::random::<u32>());
            let (tx, rx) = oneshot::channel();
            waiters.lock().expect("waiters lock").uac_status.insert(req_id.clone(), tx);
            let _ = e2ee_out_tx.send(WireMessage::UacStatusReq {
                request_id: req_id.clone(),
                include_screenshot: Some(want_shot),
            });
            match timeout(Duration::from_secs(25), rx).await {
                Ok(Ok(status)) => {
                    let preview = format!(
                        "{} · desktop={}",
                        if status.uac_prompt_active { "UAC ACTIVE" } else { "No UAC" },
                        status.active_desktop
                    );
                    let mut val = serde_json::to_value(&status).unwrap_or(Value::Null);
                    if want_shot && status.screenshot.is_none() {
                        if let Some(shot) = capture_canvas_png_base64(&ctx.canvas, None, 1920) {
                            val["screenshot"] = shot;
                        }
                    }
                    Ok((val, Some(preview)))
                }
                _ => {
                    waiters.lock().expect("waiters lock").uac_status.remove(&req_id);
                    Err(("Timed out checking UAC status".into(), None))
                }
            }
        }

        "respond_uac_prompt" => {
            if !permissions.remote_control {
                return Err(("Guest has disabled Remote Control permission.".into(), None));
            }
            if !guest_caps.iter().any(|c| c == "uac") {
                return Err(("Update Guest DeskBridge for native UAC prompt response.".into(), None));
            }
            let req_id = format!("ai-uacr-{}-{}", now_ms(), rand::random::<u32>());
            let (tx, rx) = oneshot::channel();
            waiters.lock().expect("waiters lock").uac_respond.insert(req_id.clone(), tx);
            let _ = e2ee_out_tx.send(WireMessage::UacRespondReq {
                request_id: req_id.clone(),
                action: s_arg(args, "action").to_string(),
                username: args.get("username").and_then(Value::as_str).map(String::from),
                password: args.get("password").and_then(Value::as_str).map(String::from),
                allow_keyboard_fallback: Some(args.get("allow_keyboard_fallback").and_then(Value::as_bool) != Some(false)),
            });
            match timeout(Duration::from_secs(25), rx).await {
                Ok(Ok(res)) if res.ok => {
                    let preview = format!("UAC {} ({})", res.action, res.method);
                    let mut val = serde_json::to_value(res).unwrap_or(Value::Null);
                    if let Some(shot) = maybe_capture_after(&ctx.canvas, args).await {
                        val["screenshot"] = shot;
                    }
                    Ok((val, Some(preview)))
                }
                Ok(Ok(res)) => Err((res.error.unwrap_or_else(|| "Failed to respond to UAC prompt".into()), None)),
                _ => {
                    waiters.lock().expect("waiters lock").uac_respond.remove(&req_id);
                    Err(("Timed out responding to UAC prompt".into(), None))
                }
            }
        }

        "list_services" | "manage_service" | "query_event_logs" | "list_scheduled_tasks"
        | "manage_scheduled_task" | "list_users_and_groups" | "manage_user_account"
        | "get_network_config" | "manage_firewall" | "get_windows_inventory"
        | "list_installed_software" | "search_files" => {
            if !permissions.remote_terminal {
                return Err(("Guest has disabled Remote Terminal permission.".into(), None));
            }
            let script = if is_mac { s_arg(args, "macosCommand") } else { s_arg(args, "windowsCommand") };
            if script.trim().is_empty() {
                return Err((format!("Tool \"{tool}\" is not supported on this Guest OS."), None));
            }
            let t_sec = match tool {
                "search_files" => 120,
                "get_windows_inventory" | "list_installed_software" => 90,
                _ => 60,
            };
            let out = exec_guest_command(
                waiters,
                e2ee_out_tx,
                script.to_string(),
                Some(if is_mac { "bash" } else { "powershell" }.into()),
                None,
                t_sec,
                None,
            )
            .await?;
            let parsed = parse_deskbridge_json_output(&out.stdout);
            if parsed.get("ok").and_then(Value::as_bool) == Some(false) {
                Err((parsed.get("error").and_then(Value::as_str).unwrap_or(&out.stderr).into(), None))
            } else {
                Ok((parsed, Some(format!("{tool} completed"))))
            }
        }

        "manage_software" => {
            if !permissions.remote_terminal {
                return Err(("Guest has disabled Remote Terminal permission.".into(), None));
            }
            if is_mac {
                return Err(("manage_software is Windows-only. On macOS, use run_command with Homebrew.".into(), None));
            }
            let cmd = s_arg(args, "windowsCommand").to_string();
            if cmd.trim().is_empty() {
                return Err(("Missing software management script.".into(), None));
            }
            if args.get("background").and_then(Value::as_bool) == Some(true) {
                if !guest_caps.iter().any(|c| c == "jobs") {
                    return Err(("Guest does not support background jobs (requires capability \"jobs\").".into(), None));
                }
                let t_sec = args.get("timeoutSec").and_then(Value::as_u64).unwrap_or(600).clamp(5, 1800);
                let req_id = format!("ai-sw-{}-{}", now_ms(), rand::random::<u32>());
                let (tx, rx) = oneshot::channel();
                waiters.lock().expect("waiters lock").term_job.insert(req_id.clone(), tx);
                let _ = e2ee_out_tx.send(WireMessage::TermJobStart {
                    request_id: req_id.clone(),
                    command: cmd,
                    cwd: (!term_cwd.is_empty()).then_some(term_cwd),
                    shell: Some("powershell".into()),
                    timeout_sec: Some(t_sec),
                    run_as: None,
                });
                return match timeout(Duration::from_secs(20), rx).await {
                    Ok(Ok(job)) => Ok((serde_json::to_value(&job).unwrap_or(Value::Null), Some(format!("Started bg software -> {}", job.job_id)))),
                    _ => {
                        waiters.lock().expect("waiters lock").term_job.remove(&req_id);
                        Err(("Timed out starting background software task".into(), None))
                    }
                };
            }
            let t_sec = args.get("timeoutSec").and_then(Value::as_u64).unwrap_or(180).clamp(5, 180);
            let out = exec_guest_command(waiters, e2ee_out_tx, cmd, Some("powershell".into()), None, t_sec, None).await?;
            let parsed = parse_deskbridge_json_output(&out.stdout);
            if parsed.get("ok").and_then(Value::as_bool) == Some(false) {
                Err((parsed.get("error").and_then(Value::as_str).unwrap_or(&out.stderr).into(), None))
            } else {
                Ok((parsed, Some(format!("Software {} completed", s_arg(args, "action")))))
            }
        }

        "manage_file" => {
            if !permissions.file_transfer && !permissions.remote_terminal {
                return Err(("Guest has disabled File Transfer and Remote Terminal.".into(), None));
            }
            if permissions.file_transfer && guest_caps.iter().any(|c| c == "win_admin") {
                let req_id = format!("ai-fm-{}-{}", now_ms(), rand::random::<u32>());
                let (tx, rx) = oneshot::channel();
                waiters.lock().expect("waiters lock").file_manage.insert(req_id.clone(), tx);
                let _ = e2ee_out_tx.send(WireMessage::FileManageReq {
                    request_id: req_id.clone(),
                    action: s_arg(args, "action").to_string(),
                    path: s_arg(args, "path").to_string(),
                    destination_path: args.get("destinationPath").and_then(Value::as_str).map(String::from),
                    recursive: args.get("recursive").and_then(Value::as_bool),
                    overwrite: args.get("overwrite").and_then(Value::as_bool),
                });
                return match timeout(Duration::from_secs(45), rx).await {
                    Ok(Ok(res)) if res.ok => {
                        let p = format!("{} {}", s_arg(args, "action"), res.path);
                        Ok((serde_json::to_value(res).unwrap_or(Value::Null), Some(p)))
                    }
                    Ok(Ok(res)) => Err((res.error.unwrap_or_else(|| "File action failed".into()), None)),
                    _ => {
                        waiters.lock().expect("waiters lock").file_manage.remove(&req_id);
                        Err(("Timed out executing file management action".into(), None))
                    }
                };
            }
            let script = if is_mac { s_arg(args, "macosCommand") } else { s_arg(args, "windowsCommand") };
            let out = exec_guest_command(waiters, e2ee_out_tx, script.into(), Some(if is_mac { "bash" } else { "powershell" }.into()), None, 60, None).await?;
            let parsed = parse_deskbridge_json_output(&out.stdout);
            if parsed.get("ok").and_then(Value::as_bool) == Some(false) {
                Err((parsed.get("error").and_then(Value::as_str).unwrap_or(&out.stderr).into(), None))
            } else {
                Ok((parsed, Some(summary.to_string())))
            }
        }

        "manage_window" => {
            if !permissions.remote_control {
                return Err(("Guest has disabled Remote Control permission.".into(), None));
            }
            if !guest_caps.iter().any(|c| c == "win_admin") {
                return Err(("Update Guest DeskBridge for native manage_window support.".into(), None));
            }
            let req_id = format!("ai-wm-{}-{}", now_ms(), rand::random::<u32>());
            let (tx, rx) = oneshot::channel();
            waiters.lock().expect("waiters lock").window_manage.insert(req_id.clone(), tx);
            let _ = e2ee_out_tx.send(WireMessage::WindowManageReq {
                request_id: req_id.clone(),
                action: s_arg(args, "action").to_string(),
                window_id: args.get("window_id").and_then(Value::as_u64).map(|v| v as u32),
                title: args.get("title").and_then(Value::as_str).map(String::from),
                x: args.get("x").and_then(Value::as_i64).map(|v| v as i32),
                y: args.get("y").and_then(Value::as_i64).map(|v| v as i32),
                width: args.get("width").and_then(Value::as_i64).map(|v| v as i32),
                height: args.get("height").and_then(Value::as_i64).map(|v| v as i32),
            });
            match timeout(Duration::from_secs(20), rx).await {
                Ok(Ok(res)) if res.ok => {
                    let preview = format!("{} {}", s_arg(args, "action"), res.title.as_deref().unwrap_or(""));
                    let mut val = serde_json::to_value(res).unwrap_or(Value::Null);
                    if let Some(shot) = maybe_capture_after(&ctx.canvas, args).await {
                        val["screenshot"] = shot;
                    }
                    Ok((val, Some(preview)))
                }
                Ok(Ok(res)) => Err((res.error.unwrap_or_else(|| "Window action failed".into()), None)),
                _ => {
                    waiters.lock().expect("waiters lock").window_manage.remove(&req_id);
                    Err(("Timed out managing Guest window".into(), None))
                }
            }
        }

        "drag_screen" => {
            if !permissions.remote_control {
                return Err(("Guest has disabled Remote Control permission.".into(), None));
            }
            let from_x = args.get("from_x").and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 1.0);
            let from_y = args.get("from_y").and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 1.0);
            let to_x = args.get("to_x").and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 1.0);
            let to_y = args.get("to_y").and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 1.0);
            let button = match s_arg(args, "button") { "right" => "right", "middle" => "middle", _ => "left" };
            let steps = args.get("steps").and_then(Value::as_u64).unwrap_or(10).clamp(2, 40) as u32;
            if guest_caps.iter().any(|c| c == "win_admin") {
                let _ = e2ee_out_tx.send(WireMessage::MouseDrag {
                    from_x,
                    from_y,
                    to_x,
                    to_y,
                    button: Some(button.into()),
                    steps: Some(steps),
                    display_id: disp_opt,
                });
            } else {
                let _ = e2ee_out_tx.send(WireMessage::MouseMove { x: from_x, y: from_y, display_id: disp_opt.clone() });
                let _ = e2ee_out_tx.send(WireMessage::MouseDown { x: from_x, y: from_y, button: button.into(), clicks: Some(1), display_id: disp_opt.clone() });
                for i in 1..=steps {
                    let t = i as f64 / steps as f64;
                    let _ = e2ee_out_tx.send(WireMessage::MouseMove {
                        x: from_x + (to_x - from_x) * t,
                        y: from_y + (to_y - from_y) * t,
                        display_id: disp_opt.clone(),
                    });
                }
                let _ = e2ee_out_tx.send(WireMessage::MouseUp { x: to_x, y: to_y, button: button.into(), display_id: disp_opt });
            }
            let mut out = json!({ "ok": true, "fromX": from_x, "fromY": from_y, "toX": to_x, "toY": to_y, "button": button, "steps": steps });
            if let Some(shot) = maybe_capture_after(&ctx.canvas, args).await {
                out["screenshot"] = shot;
            }
            Ok((out, Some(format!("Dragged ({from_x:.2}, {from_y:.2}) -> ({to_x:.2}, {to_y:.2})"))))
        }

        "power_action" => {
            if !permissions.remote_control {
                return Err(("Guest has disabled Remote Control permission.".into(), None));
            }
            let act = s_arg(args, "action");
            if act == "lock_input" || act == "unlock_input" {
                let locked = act == "lock_input";
                ctx.state.lock().expect("tech state lock").input_locked = locked;
                notify_state(ctx);
                let _ = e2ee_out_tx.send(WireMessage::InputLock { locked });
                Ok((json!({ "ok": true, "action": act, "locked": locked }), Some(format!("Input {}", if locked { "locked" } else { "unlocked" }))))
            } else {
                let _ = e2ee_out_tx.send(WireMessage::SpecialAction { action: act.into() });
                Ok((json!({ "ok": true, "action": act }), Some(format!("Sent {act}"))))
            }
        }

        "get_clipboard" => {
            if !permissions.clipboard {
                return Err(("Guest has disabled Clipboard Sync permission.".into(), None));
            }
            let (tx, rx) = oneshot::channel();
            waiters.lock().expect("waiters lock").clipboard.push(tx);
            let _ = e2ee_out_tx.send(WireMessage::ClipboardRequest {});
            match timeout(Duration::from_secs(10), rx).await {
                Ok(Ok(text)) => {
                    let len = text.chars().count();
                    Ok((json!({ "text": text }), Some(format!("{len} chars"))))
                }
                _ => Err(("Timed out reading Guest clipboard".into(), None)),
            }
        }

        "set_clipboard" => {
            if !permissions.clipboard {
                return Err(("Guest has disabled Clipboard Sync permission.".into(), None));
            }
            let text = s_arg(args, "text").to_string();
            let len = text.chars().count();
            let _ = e2ee_out_tx.send(WireMessage::ClipboardSync { text });
            Ok((json!({ "ok": true, "length": len }), Some(format!("Set {len} chars"))))
        }

        "send_chat_message" => {
            let text = s_arg(args, "message").trim().to_string();
            if text.is_empty() {
                return Err(("Empty chat message".into(), None));
            }
            let chat = ChatMessage {
                id: format!("ai-{}-{}", now_ms(), rand::random::<u32>()),
                sender: "technician".into(),
                sender_name: format!("{tech_name} (AI Co-Pilot)"),
                text: text.clone(),
                timestamp: now_ms(),
            };
            ctx.state.lock().expect("tech state lock").chat_messages.push(chat.clone());
            let _ = e2ee_out_tx.send(WireMessage::ChatMessage { message: chat });
            notify_state(ctx);
            Ok((json!({ "ok": true }), Some(text.chars().take(120).collect())))
        }

        _ => Err((format!("Unsupported bridged tool: {tool}"), None)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_only_classification_matches_web_bridge() {
        assert!(is_read_only_tool("get_session_details", &json!({})));
        assert!(is_read_only_tool("read_registry", &json!({})));
        assert!(is_read_only_tool("get_uac_status", &json!({})));
        assert!(is_read_only_tool("run_playbook", &json!({ "readOnly": true })));
        assert!(!is_read_only_tool("run_playbook", &json!({ "readOnly": false })));
        assert!(!is_read_only_tool("write_registry", &json!({})));
        assert!(!is_read_only_tool("respond_uac_prompt", &json!({})));
        assert!(!is_read_only_tool("run_command", &json!({})));
    }

    #[test]
    fn parses_deskbridge_json_markers_and_fallbacks() {
        let wrapped = "noise\n---DESKBRIDGE_JSON_START---\n{\"ok\":true,\"items\":[1,2]}\n---DESKBRIDGE_JSON_END---\ntrailer";
        assert_eq!(parse_deskbridge_json_output(wrapped), json!({ "ok": true, "items": [1, 2] }));

        let plain = "{\"ok\":false,\"error\":\"boom\"}";
        assert_eq!(parse_deskbridge_json_output(plain), json!({ "ok": false, "error": "boom" }));

        let raw = "hello world";
        assert_eq!(parse_deskbridge_json_output(raw), json!({ "ok": true, "rawOutput": "hello world" }));
    }

    #[test]
    fn captures_and_crops_canvas_png() {
        let mut buf = TechCanvasBuffer::default();
        buf.width = 16;
        buf.height = 8;
        buf.native_width = 1600;
        buf.native_height = 800;
        buf.has_keyframe = true;
        buf.rgba = vec![100u8; 16 * 8 * 4];
        let arc = Arc::new(Mutex::new(buf));

        let full = capture_canvas_png_base64(&arc, None, 1920).expect("full png");
        assert_eq!(full["mimeType"], "image/png");
        assert_eq!(full["width"], 16);
        assert_eq!(full["height"], 8);
        assert!(!full["dataBase64"].as_str().unwrap().is_empty());

        let cropped = capture_canvas_png_base64(&arc, Some((0.25, 0.25, 0.5, 0.5)), 1920).expect("crop png");
        assert_eq!(cropped["width"], 8);
        assert_eq!(cropped["height"], 4);
    }

    #[test]
    fn mcp_rpc_wire_messages_round_trip() {
        let req_json = r#"{"type":"mcp_rpc_req","requestId":"r1","tool":"get_uac_status","args":{"include_screenshot":true},"timeoutMs":25000,"approvalTimeoutMs":45000}"#;
        let parsed: WireMessage = serde_json::from_str(req_json).unwrap();
        match parsed {
            WireMessage::McpRpcReq { request_id, tool, args, timeout_ms, approval_timeout_ms } => {
                assert_eq!(request_id, "r1");
                assert_eq!(tool, "get_uac_status");
                assert_eq!(args["include_screenshot"], true);
                assert_eq!(timeout_ms, Some(25000));
                assert_eq!(approval_timeout_ms, Some(45000));
            }
            _ => panic!("unexpected variant"),
        }

        let res = WireMessage::McpRpcRes {
            request_id: "r1".into(),
            ok: true,
            result: Some(json!({ "uacPromptActive": false })),
            error: None,
            code: None,
        };
        let encoded = serde_json::to_string(&res).unwrap();
        assert!(encoded.contains(r#""type":"mcp_rpc_res""#));
        assert!(encoded.contains(r#""requestId":"r1""#));
    }
}
