use crate::autostart::{can_start_at_login, is_mas_sandboxed, is_msix_packaged};
use crate::config::{ConfigPatch, DesktopConfig, DesktopPreferences, FileShareMount};
use crate::errors::{format_diagnostic_report, AppError, ErrorRecoveryAction, ErrorSeverity};
use crate::files::{is_unc_path, normalize_windows_path, validate_mount_path_input};
use crate::input::is_process_elevated;
use crate::launch::extract_join_target_from_str;
use crate::protocol::{
    format_device_id, format_session_code, is_valid_session_code, normalize_session_code,
    ChatMessage, CursorBitmap, SessionPermissions, WireMessage,
};
use crate::session::{AppEvent, SessionPhase, SharedState, UiCommand};
use crate::win_service::{is_service_supported, ServiceInstallState};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use egui::{
    Align, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Pos2, Rect,
    RichText, Stroke, Vec2,
};
use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use std::collections::HashMap;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, OwnedDisplayHandle};
use winit::window::{Cursor, CursorIcon, CustomCursor, Window, WindowId};

// Accessible high-contrast dark slate palette
pub(crate) const BG_CANVAS: Color32 = Color32::from_rgb(11, 17, 32); // #0B1120
pub(crate) const BG_CARD: Color32 = Color32::from_rgb(17, 28, 51); // #111C33
pub(crate) const BG_INSET: Color32 = Color32::from_rgb(7, 12, 24); // #070C18
pub(crate) const BG_CONTROL: Color32 = Color32::from_rgb(30, 41, 59); // #1E293B
const BG_CONTROL_HOVER: Color32 = Color32::from_rgb(42, 59, 85); // #2A3B55
pub(crate) const BORDER_SUBTLE: Color32 = Color32::from_rgb(59, 79, 110); // #3B4F6E
const BORDER_FOCUS: Color32 = Color32::from_rgb(56, 189, 248); // #38BDF8

pub(crate) const TEXT_PRIMARY: Color32 = Color32::from_rgb(248, 250, 252); // #F8FAFC
pub(crate) const TEXT_SECONDARY: Color32 = Color32::from_rgb(203, 213, 225); // #CBD5E1
pub(crate) const TEXT_MUTED: Color32 = Color32::from_rgb(148, 163, 184); // #94A3B8

pub(crate) const INDIGO: Color32 = Color32::from_rgb(99, 102, 241); // #6366F1
pub(crate) const SKY: Color32 = Color32::from_rgb(56, 189, 248); // #38BDF8
pub(crate) const EMERALD: Color32 = Color32::from_rgb(16, 185, 129); // #10B981
pub(crate) const EMERALD_SOFT: Color32 = Color32::from_rgb(6, 78, 59);
pub(crate) const EMERALD_TEXT: Color32 = Color32::from_rgb(167, 243, 208);
pub(crate) const AMBER: Color32 = Color32::from_rgb(245, 158, 11); // #F59E0B
pub(crate) const AMBER_SOFT: Color32 = Color32::from_rgb(69, 39, 8);
pub(crate) const AMBER_TEXT: Color32 = Color32::from_rgb(253, 230, 138);
pub(crate) const RED: Color32 = Color32::from_rgb(239, 68, 68); // #EF4444
pub(crate) const RED_SOFT: Color32 = Color32::from_rgb(69, 18, 27);
pub(crate) const RED_TEXT: Color32 = Color32::from_rgb(254, 202, 202);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Guest,
    Technician,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsSection {
    General,
    Display,
    Input,
    FileShares,
    Security,
    Network,
}

#[derive(Debug, Clone, Copy)]
pub struct DirectBlitRect {
    pub dst_rect_logical: egui::Rect,
    pub clip_rect_logical: egui::Rect,
    pub paused_dim: bool,
}

fn blit_rgba_to_bgra(
    src_rgba: &[u8],
    src_w: usize,
    src_h: usize,
    dst_bgra: &mut [[u8; 4]],
    dst_w: usize,
    dst_h: usize,
    req: DirectBlitRect,
    ppp: f32,
) {
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 || src_rgba.len() < src_w * src_h * 4 {
        return;
    }
    let scale = ppp.max(0.5);
    let full_left = (req.dst_rect_logical.left() * scale).round() as i32;
    let full_top = (req.dst_rect_logical.top() * scale).round() as i32;
    let full_right = (req.dst_rect_logical.right() * scale).round() as i32;
    let full_bottom = (req.dst_rect_logical.bottom() * scale).round() as i32;
    let full_w = full_right - full_left;
    let full_h = full_bottom - full_top;
    if full_w <= 0 || full_h <= 0 {
        return;
    }

    let clip_left = (req.clip_rect_logical.left() * scale).floor() as i32;
    let clip_top = (req.clip_rect_logical.top() * scale).floor() as i32;
    let clip_right = (req.clip_rect_logical.right() * scale).ceil() as i32;
    let clip_bottom = (req.clip_rect_logical.bottom() * scale).ceil() as i32;

    let vis_left = full_left.max(clip_left).max(0);
    let vis_top = full_top.max(clip_top).max(0);
    let vis_right = full_right.min(clip_right).min(dst_w as i32);
    let vis_bottom = full_bottom.min(clip_bottom).min(dst_h as i32);
    if vis_left >= vis_right || vis_top >= vis_bottom {
        return;
    }

    let vis_w = (vis_right - vis_left) as usize;
    let mut x_lut = Vec::with_capacity(vis_w);
    let full_w_us = full_w as usize;
    let full_h_us = full_h as usize;
    for dx in vis_left..vis_right {
        let sx = ((((dx - full_left) as usize) * src_w) / full_w_us).min(src_w - 1);
        x_lut.push(sx * 4);
    }

    let vl_us = vis_left as usize;
    for dy in vis_top..vis_bottom {
        let sy = ((((dy - full_top) as usize) * src_h) / full_h_us).min(src_h - 1);
        let src_row_off = sy * src_w * 4;
        let dst_row_off = (dy as usize) * dst_w + vl_us;
        if req.paused_dim {
            for (col, &sx_off) in x_lut.iter().enumerate() {
                let o = src_row_off + sx_off;
                dst_bgra[dst_row_off + col] = [
                    src_rgba[o + 2] >> 1,
                    src_rgba[o + 1] >> 1,
                    src_rgba[o] >> 1,
                    255,
                ];
            }
        } else {
            for (col, &sx_off) in x_lut.iter().enumerate() {
                let o = src_row_off + sx_off;
                dst_bgra[dst_row_off + col] = [src_rgba[o + 2], src_rgba[o + 1], src_rgba[o], 255];
            }
        }
    }
}

pub enum UiSideEffect {
    FocusMain,
    DragHud,
    ToggleFullscreen(bool),
    ExpandForViewer,
}

fn egui_cursor_to_winit(cursor_icon: egui::CursorIcon) -> Option<CursorIcon> {
    match cursor_icon {
        egui::CursorIcon::None => None,
        egui::CursorIcon::Alias => Some(CursorIcon::Alias),
        egui::CursorIcon::AllScroll => Some(CursorIcon::AllScroll),
        egui::CursorIcon::Cell => Some(CursorIcon::Cell),
        egui::CursorIcon::ContextMenu => Some(CursorIcon::ContextMenu),
        egui::CursorIcon::Copy => Some(CursorIcon::Copy),
        egui::CursorIcon::Crosshair => Some(CursorIcon::Crosshair),
        egui::CursorIcon::Default => Some(CursorIcon::Default),
        egui::CursorIcon::Grab => Some(CursorIcon::Grab),
        egui::CursorIcon::Grabbing => Some(CursorIcon::Grabbing),
        egui::CursorIcon::Help => Some(CursorIcon::Help),
        egui::CursorIcon::Move => Some(CursorIcon::Move),
        egui::CursorIcon::NoDrop => Some(CursorIcon::NoDrop),
        egui::CursorIcon::NotAllowed => Some(CursorIcon::NotAllowed),
        egui::CursorIcon::PointingHand => Some(CursorIcon::Pointer),
        egui::CursorIcon::Progress => Some(CursorIcon::Progress),
        egui::CursorIcon::ResizeHorizontal => Some(CursorIcon::EwResize),
        egui::CursorIcon::ResizeNeSw => Some(CursorIcon::NeswResize),
        egui::CursorIcon::ResizeNwSe => Some(CursorIcon::NwseResize),
        egui::CursorIcon::ResizeVertical => Some(CursorIcon::NsResize),
        egui::CursorIcon::ResizeEast => Some(CursorIcon::EResize),
        egui::CursorIcon::ResizeSouthEast => Some(CursorIcon::SeResize),
        egui::CursorIcon::ResizeSouth => Some(CursorIcon::SResize),
        egui::CursorIcon::ResizeSouthWest => Some(CursorIcon::SwResize),
        egui::CursorIcon::ResizeWest => Some(CursorIcon::WResize),
        egui::CursorIcon::ResizeNorthWest => Some(CursorIcon::NwResize),
        egui::CursorIcon::ResizeNorth => Some(CursorIcon::NResize),
        egui::CursorIcon::ResizeNorthEast => Some(CursorIcon::NeResize),
        egui::CursorIcon::ResizeColumn => Some(CursorIcon::ColResize),
        egui::CursorIcon::ResizeRow => Some(CursorIcon::RowResize),
        egui::CursorIcon::Text => Some(CursorIcon::Text),
        egui::CursorIcon::VerticalText => Some(CursorIcon::VerticalText),
        egui::CursorIcon::Wait => Some(CursorIcon::Wait),
        egui::CursorIcon::ZoomIn => Some(CursorIcon::ZoomIn),
        egui::CursorIcon::ZoomOut => Some(CursorIcon::ZoomOut),
    }
}

pub struct SoftwareSurfaceWindow {
    pub window: Rc<Window>,
    surface: softbuffer::Surface<OwnedDisplayHandle, Rc<Window>>,
    egui_ctx: egui::Context,
    egui_winit: egui_winit::State,
    renderer: EguiSoftwareRender,
    bgra_scratch: Vec<[u8; 4]>,
    pub visible: bool,
    last_egui_cursor: egui::CursorIcon,
    active_custom_cursor_hash: Option<String>,
    custom_cursor_cache: HashMap<String, CustomCursor>,
}

impl SoftwareSurfaceWindow {
    pub fn new(
        window: Window,
        display_handle: &OwnedDisplayHandle,
        visible: bool,
        repaint_proxy: Option<winit::event_loop::EventLoopProxy<AppEvent>>,
    ) -> Result<Self, String> {
        let window = Rc::new(window);
        let ctx = softbuffer::Context::new(display_handle.clone())
            .map_err(|e| format!("softbuffer context: {e}"))?;
        let surface = softbuffer::Surface::new(&ctx, window.clone())
            .map_err(|e| format!("softbuffer surface: {e}"))?;
        let egui_ctx = egui::Context::default();
        load_system_fonts(&egui_ctx);
        configure_theme(&egui_ctx);
        if let Some(proxy) = repaint_proxy {
            egui_ctx.set_request_repaint_callback(move |info| {
                if info.delay.is_zero() {
                    let _ = proxy.send_event(AppEvent::RequestRepaint);
                } else {
                    let p = proxy.clone();
                    let d = info.delay;
                    if let Ok(handle) = tokio::runtime::Handle::try_current() {
                        handle.spawn(async move {
                            tokio::time::sleep(d).await;
                            let _ = p.send_event(AppEvent::RequestRepaint);
                        });
                    } else {
                        let _ = proxy.send_event(AppEvent::RequestRepaint);
                    }
                }
            });
        }
        let egui_winit = egui_winit::State::new(
            egui_ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            None,
            None,
        );
        Ok(Self {
            window,
            surface,
            egui_ctx,
            egui_winit,
            renderer: EguiSoftwareRender::new(ColorFieldOrder::Bgra),
            bgra_scratch: Vec::new(),
            visible,
            last_egui_cursor: egui::CursorIcon::Default,
            active_custom_cursor_hash: None,
            custom_cursor_cache: HashMap::new(),
        })
    }

    pub fn apply_custom_cursor(&mut self, event_loop: &ActiveEventLoop, bitmap: &CursorBitmap) {
        if bitmap.mime != "image/png"
            || bitmap.width == 0
            || bitmap.height == 0
            || bitmap.width > 128
            || bitmap.height > 128
            || bitmap.hash.is_empty()
        {
            self.clear_custom_cursor();
            return;
        }
        if self.active_custom_cursor_hash.as_deref() == Some(bitmap.hash.as_str()) {
            return;
        }
        let cached = if let Some(existing) = self.custom_cursor_cache.get(&bitmap.hash) {
            existing.clone()
        } else {
            let Ok(png_bytes) = B64.decode(&bitmap.data) else {
                self.clear_custom_cursor();
                return;
            };
            let Ok(dyn_img) = image::load_from_memory_with_format(&png_bytes, image::ImageFormat::Png) else {
                self.clear_custom_cursor();
                return;
            };
            let rgba_img = dyn_img.into_rgba8();
            let w = rgba_img.width();
            let h = rgba_img.height();
            if w == 0 || h == 0 || w > 128 || h > 128 {
                self.clear_custom_cursor();
                return;
            }
            let hx = (bitmap.hot_x.min(w - 1)) as u16;
            let hy = (bitmap.hot_y.min(h - 1)) as u16;
            let Ok(src) = CustomCursor::from_rgba(rgba_img.into_raw(), w as u16, h as u16, hx, hy) else {
                self.clear_custom_cursor();
                return;
            };
            let created = event_loop.create_custom_cursor(src);
            if self.custom_cursor_cache.len() >= 32 {
                if let Some(evict_key) = self
                    .custom_cursor_cache
                    .keys()
                    .find(|k| self.active_custom_cursor_hash.as_deref() != Some(k.as_str()))
                    .cloned()
                {
                    self.custom_cursor_cache.remove(&evict_key);
                }
            }
            self.custom_cursor_cache
                .insert(bitmap.hash.clone(), created.clone());
            created
        };
        self.window.set_cursor_visible(true);
        self.window.set_cursor(Cursor::Custom(cached));
        self.active_custom_cursor_hash = Some(bitmap.hash.clone());
    }

    pub fn clear_custom_cursor(&mut self) {
        if self.active_custom_cursor_hash.take().is_some() {
            if let Some(icon) = egui_cursor_to_winit(self.last_egui_cursor) {
                self.window.set_cursor(Cursor::Icon(icon));
                self.window.set_cursor_visible(true);
            } else {
                self.window.set_cursor_visible(false);
            }
        }
    }

    pub fn id(&self) -> WindowId {
        self.window.id()
    }

    pub fn local_ui_wants_keyboard(&self) -> bool {
        self.egui_ctx.text_edit_focused() || egui::Popup::is_any_open(&self.egui_ctx)
    }

    pub fn set_visible(&mut self, show: bool) {
        self.visible = show;
        self.window.set_visible(show);
        if show {
            self.window.request_redraw();
        }
    }

    pub fn handle_window_event(&mut self, event: &WindowEvent) -> bool {
        if let WindowEvent::Resized(size) = event {
            if size.width > 0 && size.height > 0 {
                if let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) {
                    let _ = self.surface.resize(w, h);
                }
            }
        }
        let resp = self.egui_winit.on_window_event(&self.window, event);
        resp.repaint
    }

    pub fn draw(&mut self, mut build_ui: impl FnMut(&mut egui::Ui)) -> Duration {
        self.draw_with_video(None, |ui| {
            build_ui(ui);
            None
        })
    }

    pub fn draw_with_video(
        &mut self,
        video: Option<&Arc<Mutex<crate::tech_session::TechCanvasBuffer>>>,
        mut build_ui: impl FnMut(&mut egui::Ui) -> Option<DirectBlitRect>,
    ) -> Duration {
        if !self.visible {
            return Duration::MAX;
        }
        let size = self.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return Duration::MAX;
        }
        let (Some(nw), Some(nh)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return Duration::MAX;
        };
        if self.surface.resize(nw, nh).is_err() {
            return Duration::MAX;
        }

        let mut blit_req = None;
        let raw_input = self.egui_winit.take_egui_input(&self.window);
        let full_output = self.egui_ctx.run_ui(raw_input, |ui| {
            blit_req = build_ui(ui);
        });

        let repaint_delay = full_output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|v| v.repaint_delay)
            .unwrap_or(Duration::MAX);

        let cursor_changed = full_output.platform_output.cursor_icon != self.last_egui_cursor;
        self.last_egui_cursor = full_output.platform_output.cursor_icon;
        self.egui_winit
            .handle_platform_output(&self.window, full_output.platform_output);
        if cursor_changed {
            self.active_custom_cursor_hash = None;
        }

        let clipped = self
            .egui_ctx
            .tessellate(full_output.shapes, full_output.pixels_per_point);

        let w = nw.get() as usize;
        let h = nh.get() as usize;
        let pixel_count = w * h;
        if self.bgra_scratch.len() != pixel_count {
            self.bgra_scratch.resize(pixel_count, [12, 6, 3, 255]);
        } else {
            self.bgra_scratch.fill([12, 6, 3, 255]);
        }

        if let (Some(req), Some(vbuf)) = (blit_req, video) {
            if let Ok(guard) = vbuf.lock() {
                if guard.has_keyframe
                    && guard.width > 0
                    && guard.height > 0
                    && guard.rgba.len() == (guard.width as usize) * (guard.height as usize) * 4
                {
                    blit_rgba_to_bgra(
                        &guard.rgba,
                        guard.width as usize,
                        guard.height as usize,
                        &mut self.bgra_scratch,
                        w,
                        h,
                        req,
                        full_output.pixels_per_point,
                    );
                }
            }
        }

        let mut buf_ref = BufferMutRef::new(&mut self.bgra_scratch, w, h);
        self.renderer.render(
            &mut buf_ref,
            &clipped,
            &full_output.textures_delta,
            full_output.pixels_per_point,
        );

        if let Ok(mut buffer) = self.surface.buffer_mut() {
            for (dst, src) in buffer.iter_mut().zip(self.bgra_scratch.iter()) {
                *dst = ((src[2] as u32) << 16) | ((src[1] as u32) << 8) | (src[0] as u32);
            }
            let _ = buffer.present();
        }

        if repaint_delay.is_zero() {
            self.window.request_redraw();
        }
        repaint_delay
    }
}

fn load_system_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let prop_candidates: Vec<PathBuf> = if cfg!(target_os = "windows") {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        vec![PathBuf::from(root).join("Fonts").join("segoeui.ttf")]
    } else if cfg!(target_os = "macos") {
        vec![
            PathBuf::from("/System/Library/Fonts/SFNS.ttf"),
            PathBuf::from("/System/Library/Fonts/Supplemental/Arial.ttf"),
        ]
    } else {
        Vec::new()
    };

    for cand in prop_candidates {
        if let Ok(bytes) = std::fs::read(&cand) {
            fonts
                .font_data
                .insert("sys_prop".to_string(), Arc::new(FontData::from_owned(bytes)));
            if let Some(list) = fonts.families.get_mut(&FontFamily::Proportional) {
                list.insert(0, "sys_prop".to_string());
            }
            break;
        }
    }

    let mono_candidates: Vec<PathBuf> = if cfg!(target_os = "windows") {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        vec![PathBuf::from(root).join("Fonts").join("consola.ttf")]
    } else if cfg!(target_os = "macos") {
        vec![PathBuf::from("/System/Library/Fonts/SFNSMono.ttf")]
    } else {
        Vec::new()
    };

    for cand in mono_candidates {
        if let Ok(bytes) = std::fs::read(&cand) {
            fonts
                .font_data
                .insert("sys_mono".to_string(), Arc::new(FontData::from_owned(bytes)));
            if let Some(list) = fonts.families.get_mut(&FontFamily::Monospace) {
                list.insert(0, "sys_mono".to_string());
            }
            break;
        }
    }

    #[cfg(target_os = "windows")]
    {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        let fonts_dir = PathBuf::from(root).join("Fonts");
        for (name, file) in [("sys_sym", "seguisym.ttf"), ("sys_emj", "seguiemj.ttf")] {
            if let Ok(bytes) = std::fs::read(fonts_dir.join(file)) {
                fonts
                    .font_data
                    .insert(name.to_string(), Arc::new(FontData::from_owned(bytes)));
                for family in [FontFamily::Proportional, FontFamily::Monospace] {
                    if let Some(list) = fonts.families.get_mut(&family) {
                        list.push(name.to_string());
                    }
                }
            }
        }
    }

    ctx.set_fonts(fonts);
}

fn configure_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = BG_CANVAS;
    visuals.panel_fill = BG_CANVAS;
    visuals.extreme_bg_color = BG_INSET;
    visuals.faint_bg_color = BG_CARD;
    visuals.window_corner_radius = CornerRadius::same(12);
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);

    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);

    visuals.widgets.inactive.bg_fill = BG_CONTROL;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(8);

    visuals.widgets.hovered.bg_fill = BG_CONTROL_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.5_f32, BORDER_FOCUS);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(8);

    visuals.widgets.active.bg_fill = INDIGO;
    visuals.widgets.active.bg_stroke = Stroke::new(2.0_f32, BORDER_FOCUS);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.active.corner_radius = CornerRadius::same(8);

    visuals.widgets.open.bg_fill = BG_CONTROL_HOVER;
    visuals.widgets.open.bg_stroke = Stroke::new(2.0_f32, BORDER_FOCUS);
    visuals.widgets.open.corner_radius = CornerRadius::same(8);

    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(56, 189, 248, 120);
    visuals.selection.stroke = Stroke::new(1.5_f32, BORDER_FOCUS);
    ctx.set_visuals(visuals);

    let mut style = (*ctx.global_style()).clone();
    style.spacing.item_spacing = Vec2::new(10.0, 8.0);
    style.spacing.button_padding = Vec2::new(14.0, 8.0);
    style.spacing.interact_size = Vec2::new(40.0, 32.0);
    style.text_styles.insert(egui::TextStyle::Heading, FontId::proportional(20.0));
    style.text_styles.insert(egui::TextStyle::Body, FontId::proportional(14.0));
    style.text_styles.insert(egui::TextStyle::Button, FontId::proportional(13.5));
    style.text_styles.insert(egui::TextStyle::Small, FontId::proportional(12.5));
    style.text_styles.insert(egui::TextStyle::Monospace, FontId::monospace(14.5));
    ctx.set_global_style(style);
}

pub struct UiModel {
    pub tab: ActiveTab,
    pub code_input: String,
    pub pending_psk: Option<String>,
    pub show_passcode: bool,
    pub chat_draft: String,
    pub server_url_draft: String,
    pub consent_perms: SessionPermissions,
    pub copied_toast: Option<(String, Instant)>,
    pub pending_auth_token: Option<String>,
    pub show_diagnostics: bool,
    pub show_error_details: bool,
    pub last_error_timestamp: Option<String>,
    pub show_settings: bool,
    pub settings_section: SettingsSection,
    pub settings_draft: DesktopPreferences,
    pub settings_server_url_draft: String,
    pub settings_unattended_draft: bool,
    pub mount_label_draft: String,
    pub mount_path_draft: String,
    pub mount_ro_draft: bool,
    pub mount_form_error: Option<String>,
    pub legal_expanded: bool,
    pub show_legal_viewer: bool,
    pub tech_ui: crate::tech_ui::TechUiState,
}

impl UiModel {
    pub fn new(cfg: DesktopConfig) -> Self {
        let consent_perms = cfg
            .preferences
            .input
            .default_permissions
            .to_session_permissions();
        Self {
            tab: if cfg.preferences.general.startup_tab == "technician" {
                ActiveTab::Technician
            } else {
                ActiveTab::Guest
            },
            code_input: String::new(),
            pending_psk: None,
            show_passcode: cfg.preferences.security.show_passcode_by_default,
            chat_draft: String::new(),
            server_url_draft: cfg.server_url.clone(),
            consent_perms,
            copied_toast: None,
            pending_auth_token: None,
            show_diagnostics: false,
            show_error_details: false,
            last_error_timestamp: None,
            show_settings: false,
            settings_section: SettingsSection::General,
            settings_draft: cfg.preferences,
            settings_server_url_draft: cfg.server_url,
            settings_unattended_draft: cfg.unattended_enabled,
            mount_label_draft: String::new(),
            mount_path_draft: String::new(),
            mount_ro_draft: false,
            mount_form_error: None,
            legal_expanded: false,
            show_legal_viewer: false,
            tech_ui: crate::tech_ui::TechUiState::default(),
        }
    }

    pub fn open_settings(&mut self, cfg: &DesktopConfig) {
        self.settings_draft = cfg.preferences.clone();
        self.settings_server_url_draft = cfg.server_url.clone();
        self.settings_unattended_draft = cfg.unattended_enabled;
        self.mount_form_error = None;
        self.show_diagnostics = false;
        self.show_settings = true;
    }

    pub(crate) fn set_toast(&mut self, msg: impl Into<String>) {
        self.copied_toast = Some((msg.into(), Instant::now()));
    }

    pub fn render_main(
        &mut self,
        ui: &mut egui::Ui,
        shared: &Arc<Mutex<SharedState>>,
        cmd_tx: &mpsc::UnboundedSender<UiCommand>,
        tech_state: &Arc<Mutex<crate::tech_session::TechState>>,
        tech_canvas: &Arc<Mutex<crate::tech_session::TechCanvasBuffer>>,
        tech_tx: &mpsc::UnboundedSender<crate::tech_session::TechCommand>,
        _proxy: &winit::event_loop::EventLoopProxy<AppEvent>,
    ) -> (Option<UiSideEffect>, Option<DirectBlitRect>) {
        let snap = shared.lock().expect("state lock").clone();
        let tech_snap = tech_state.lock().expect("tech state lock").clone();
        let in_viewer = self.tab == ActiveTab::Technician
            && !matches!(tech_snap.phase, crate::tech_session::TechSessionPhase::Idle)
            && snap.config.has_current_legal_consent()
            && !snap.update_status.update_required;

        let mut side_effect = None;
        let mut blit_rect = None;
        if !self.tech_ui.was_in_viewer && in_viewer {
            self.tech_ui.was_in_viewer = true;
            side_effect = Some(UiSideEffect::ExpandForViewer);
        } else if self.tech_ui.was_in_viewer && !in_viewer {
            self.tech_ui.was_in_viewer = false;
            let disp_id = (!tech_snap.active_display_id.is_empty())
                .then(|| tech_snap.active_display_id.clone());
            crate::tech_ui::release_all_tech_inputs(&mut self.tech_ui, disp_id, tech_tx);
            if self.tech_ui.native_cursor_sent == Some(true) {
                let _ = tech_tx.send(crate::tech_session::TechCommand::SendWire(
                    WireMessage::CursorMode { native: false },
                ));
            }
            self.tech_ui.native_cursor_sent = None;
            self.tech_ui.active_custom_cursor = None;
            self.tech_ui.last_mouse_norm = None;
            if self.tech_ui.is_fullscreen {
                self.tech_ui.is_fullscreen = false;
                side_effect = Some(UiSideEffect::ToggleFullscreen(false));
            }
        }
        if let Some((_, ts)) = &self.copied_toast {
            if ts.elapsed() >= Duration::from_secs(3) {
                self.copied_toast = None;
            } else {
                ui.ctx().request_repaint_after(Duration::from_millis(500));
            }
        }

        if let Some(err) = &snap.active_error {
            if self.last_error_timestamp.as_deref() != Some(err.timestamp.as_str()) {
                self.last_error_timestamp = Some(err.timestamp.clone());
                self.show_error_details = false;
            }
        } else {
            self.last_error_timestamp = None;
            self.show_error_details = false;
        }

        let mut toast_msg: Option<String> = None;

        if in_viewer {
            let (viewer_effect, viewer_blit) = crate::tech_ui::render_technician_viewer(
                &mut self.tech_ui,
                ui,
                &tech_snap,
                tech_canvas,
                tech_tx,
                &mut |msg| {
                    toast_msg = Some(msg.to_string());
                },
            );
            if let Some(ef) = viewer_effect {
                side_effect = Some(ef);
            }
            blit_rect = viewer_blit;
        } else {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE.fill(BG_CANVAS).inner_margin(egui::Margin::same(20)))
                .show_inside(ui, |ui| {
                    // Header
                    ui.horizontal(|ui| {
                        let (shield_rect, _) =
                            ui.allocate_exact_size(Vec2::new(28.0, 28.0), egui::Sense::hover());
                        paint_brand_shield(ui, shield_rect);
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("DeskBridge")
                                .font(FontId::proportional(20.0))
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        badge(
                            ui,
                            &format!("v{}", env!("CARGO_PKG_VERSION")),
                            BG_CONTROL,
                            TEXT_SECONDARY,
                        );
                        if is_process_elevated() {
                            badge(ui, "Admin", AMBER_SOFT, AMBER_TEXT);
                        }
                        if let Some((toast, _)) = &self.copied_toast {
                            badge(ui, toast, EMERALD_SOFT, EMERALD_TEXT);
                        }

                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            if secondary_btn(ui, "Diagnostics").clicked() {
                                self.show_diagnostics = !self.show_diagnostics;
                                if self.show_diagnostics {
                                    self.show_settings = false;
                                }
                            }
                            if settings_btn(ui, self.show_settings).clicked() {
                                if self.show_settings {
                                    self.show_settings = false;
                                } else {
                                    self.open_settings(&snap.config);
                                }
                            }
                            if ui
                                .selectable_label(
                                    self.tab == ActiveTab::Technician,
                                    RichText::new("Technician").strong(),
                                )
                                .clicked()
                                && self.tab != ActiveTab::Technician
                            {
                                self.tab = ActiveTab::Technician;
                                self.settings_draft.general.startup_tab = "technician".to_string();
                                let mut prefs = snap.config.preferences.clone();
                                prefs.general.startup_tab = "technician".to_string();
                                let _ = cmd_tx.send(UiCommand::UpdateConfig(ConfigPatch {
                                    preferences: Some(prefs),
                                    ..Default::default()
                                }));
                            }
                            if ui
                                .selectable_label(
                                    self.tab == ActiveTab::Guest,
                                    RichText::new("Get Help").strong(),
                                )
                                .clicked()
                                && self.tab != ActiveTab::Guest
                            {
                                self.tab = ActiveTab::Guest;
                                self.settings_draft.general.startup_tab = "guest".to_string();
                                let mut prefs = snap.config.preferences.clone();
                                prefs.general.startup_tab = "guest".to_string();
                                let _ = cmd_tx.send(UiCommand::UpdateConfig(ConfigPatch {
                                    preferences: Some(prefs),
                                    ..Default::default()
                                }));
                            }
                        });
                    });

                    ui.add_space(10.0);
                    ui.separator();
                    ui.add_space(12.0);

                    // Required Update Blocker
                    if snap.update_status.update_required {
                        card_frame(ui, RED_SOFT, RED, |ui| {
                            ui.label(
                                RichText::new(format!(
                                    "Update Required (v{} -> min v{})  •  Error DB-5001",
                                    snap.update_status.current_version, snap.update_status.min_version
                                ))
                                .strong()
                                .size(16.0)
                                .color(TEXT_PRIMARY),
                            );
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new("This DeskBridge version is older than the minimum security release. Download the newest version to continue connecting safely.")
                                    .color(TEXT_SECONDARY),
                            );
                            ui.add_space(12.0);
                            if primary_btn(ui, "Download Required Update", INDIGO).clicked() {
                                let _ = open::that(&snap.update_status.download_url);
                            }
                        });
                        return;
                    }

                    // Soft Update Banner when Idle
                    if snap.update_status.update_available && snap.phase == SessionPhase::Idle {
                        card_frame(ui, Color32::from_rgb(23, 37, 84), INDIGO, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "DeskBridge v{} is available (you have v{}).",
                                        snap.update_status.latest_version,
                                        snap.update_status.current_version
                                    ))
                                    .color(TEXT_PRIMARY),
                                );
                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    if primary_btn(ui, "Download Update", INDIGO).clicked() {
                                        let _ = open::that(&snap.update_status.download_url);
                                    }
                                });
                            });
                        });
                        ui.add_space(10.0);
                    }

                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            match self.tab {
                                ActiveTab::Guest => self.render_guest_tab(ui, &snap, shared, cmd_tx),
                                ActiveTab::Technician => {
                                    crate::tech_ui::render_technician_console(
                                        &mut self.tech_ui,
                                        ui,
                                        &snap,
                                        &tech_snap,
                                        cmd_tx,
                                        tech_tx,
                                        &mut self.pending_auth_token,
                                        &mut self.server_url_draft,
                                        shared,
                                        &mut |msg| {
                                            toast_msg = Some(msg.to_string());
                                        },
                                        &mut self.show_legal_viewer,
                                    );
                                }
                            }
                        });
                });
        }

        if let Some(m) = toast_msg {
            self.set_toast(m);
        }

        // Blocking Legal Agreement Gate & Modal Overlays (render above main panel)
        if !snap.config.has_current_legal_consent() {
            self.render_legal_agreement_modal(ui.ctx(), &snap, cmd_tx, true);
        } else if let Some(err) = snap.active_error.clone() {
            self.render_error_dialog(ui.ctx(), &err, &snap, shared, cmd_tx);
        } else if self.show_legal_viewer {
            self.render_legal_agreement_modal(ui.ctx(), &snap, cmd_tx, false);
        } else if self.show_settings {
            self.render_settings_dialog(ui.ctx(), &snap, cmd_tx);
        } else if self.show_diagnostics {
            self.render_diagnostics_dialog(ui.ctx(), &snap);
        }

        (side_effect, blit_rect)
    }

    fn render_error_dialog(
        &mut self,
        ctx: &egui::Context,
        err: &AppError,
        snap: &SharedState,
        shared: &Arc<Mutex<SharedState>>,
        cmd_tx: &mpsc::UnboundedSender<UiCommand>,
    ) {
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            let mut st = shared.lock().expect("state lock");
            st.active_error = None;
            return;
        }

        let (accent, soft_bg, code_fg) = match err.severity {
            ErrorSeverity::Critical | ErrorSeverity::Error => (RED, RED_SOFT, RED_TEXT),
            ErrorSeverity::Warning => (AMBER, AMBER_SOFT, AMBER_TEXT),
            ErrorSeverity::Info => (SKY, Color32::from_rgb(12, 45, 72), Color32::from_rgb(186, 230, 253)),
        };

        let screen = ctx.content_rect();
        egui::Area::new(egui::Id::new("db_error_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                ui.allocate_response(screen.size(), egui::Sense::click());
                ui.painter().rect_filled(
                    screen,
                    0.0,
                    Color32::from_rgba_unmultiplied(2, 6, 23, 200),
                );
            });

        egui::Window::new("Error Details")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new((screen.width() - 48.0).clamp(360.0, 560.0), 0.0))
            .frame(
                egui::Frame::NONE
                    .fill(BG_CARD)
                    .stroke(Stroke::new(1.5_f32, accent))
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(egui::Margin::same(22)),
            )
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let (icon_rect, _) =
                        ui.allocate_exact_size(Vec2::new(30.0, 30.0), egui::Sense::hover());
                    paint_alert_icon(ui, icon_rect.center(), 14.0, accent);
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(&err.title)
                                    .font(FontId::proportional(17.5))
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                        });
                        badge(ui, &format!("Error Code: {}", err.code), soft_bg, code_fg);
                    });
                });

                ui.add_space(12.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(&err.message)
                            .size(14.5)
                            .color(TEXT_SECONDARY),
                    )
                    .wrap(),
                );

                if !err.steps.is_empty() {
                    ui.add_space(12.0);
                    card_frame(ui, BG_INSET, BORDER_SUBTLE, |ui| {
                        ui.label(
                            RichText::new("What you can do next")
                                .size(13.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.add_space(4.0);
                        for (idx, step) in err.steps.iter().enumerate() {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("{}.  {}", idx + 1, step))
                                        .size(13.5)
                                        .color(TEXT_SECONDARY),
                                )
                                .wrap(),
                            );
                        }
                    });
                }

                if let Some(tech) = &err.technical_details {
                    ui.add_space(10.0);
                    let label = if self.show_error_details {
                        "Hide Technical Details"
                    } else {
                        "Show Technical Details (for Technicians)"
                    };
                    if secondary_btn(ui, label).clicked() {
                        self.show_error_details = !self.show_error_details;
                    }
                    if self.show_error_details {
                        ui.add_space(6.0);
                        card_frame(ui, BG_INSET, BORDER_SUBTLE, |ui| {
                            let mut txt = tech.clone();
                            ui.add(
                                egui::TextEdit::multiline(&mut txt)
                                    .font(FontId::monospace(12.0))
                                    .desired_width(f32::INFINITY)
                                    .desired_rows(3)
                                    .interactive(false),
                            );
                        });
                    }
                }

                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    let action_label = match err.action {
                        ErrorRecoveryAction::Retry => Some("Try Again"),
                        ErrorRecoveryAction::Reconnect => Some("Reconnect"),
                        ErrorRecoveryAction::OpenSettings => Some("Open Settings"),
                        ErrorRecoveryAction::DownloadUpdate => Some("Download Update"),
                        ErrorRecoveryAction::Dismiss => None,
                    };
                    if let Some(lbl) = action_label {
                        if primary_btn(ui, lbl, INDIGO).clicked() {
                            {
                                let mut st = shared.lock().expect("state lock");
                                st.active_error = None;
                            }
                            match err.action {
                                ErrorRecoveryAction::Retry => {
                                    let clean = normalize_session_code(&self.code_input);
                                    if is_valid_session_code(&clean) {
                                        let _ = cmd_tx.send(UiCommand::Connect {
                                            code: clean,
                                            psk: self.pending_psk.clone(),
                                            auto_accept: false,
                                            server_override: None,
                                        });
                                    }
                                }
                                ErrorRecoveryAction::Reconnect => {
                                    if matches!(snap.phase, SessionPhase::Connecting | SessionPhase::Consent) {
                                        let _ = cmd_tx.send(UiCommand::RenegotiateSasOnly);
                                    } else {
                                        let clean = normalize_session_code(&self.code_input);
                                        if is_valid_session_code(&clean) {
                                            let _ = cmd_tx.send(UiCommand::Connect {
                                                code: clean,
                                                psk: self.pending_psk.clone(),
                                                auto_accept: false,
                                                server_override: None,
                                            });
                                        }
                                    }
                                }
                                ErrorRecoveryAction::OpenSettings => {
                                    if matches!(err.code, "DB-4001" | "DB-4002" | "DB-4004") {
                                        self.tab = ActiveTab::Guest;
                                    } else {
                                        self.open_settings(&snap.config);
                                    }
                                }
                                ErrorRecoveryAction::DownloadUpdate => {
                                    let _ = open::that(&snap.update_status.download_url);
                                }
                                ErrorRecoveryAction::Dismiss => {}
                            }
                        }
                    }

                    if secondary_btn(ui, "Copy Error Details").clicked() {
                        let code_opt = if snap.active_code.is_empty() {
                            None
                        } else {
                            Some(format_session_code(&snap.active_code))
                        };
                        let report = format_diagnostic_report(
                            err,
                            Some(&snap.config.server_url),
                            code_opt.as_deref(),
                        );
                        if let Ok(mut cb) = arboard::Clipboard::new() {
                            let _ = cb.set_text(report);
                        }
                        self.set_toast(&format!("Copied {}", err.code));
                    }

                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if secondary_btn(ui, "Close").clicked() {
                            let mut st = shared.lock().expect("state lock");
                            st.active_error = None;
                        }
                    });
                });
            });
    }

    fn render_diagnostics_dialog(&mut self, ctx: &egui::Context, snap: &SharedState) {
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.show_diagnostics = false;
            return;
        }

        let screen = ctx.content_rect();
        egui::Area::new(egui::Id::new("db_diag_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                if ui.allocate_response(screen.size(), egui::Sense::click()).clicked() {
                    self.show_diagnostics = false;
                }
                ui.painter().rect_filled(
                    screen,
                    0.0,
                    Color32::from_rgba_unmultiplied(2, 6, 23, 180),
                );
            });

        let log_path = crate::config::app_data_dir().join("last-error.log");
        let last_err_str = snap
            .last_error
            .as_ref()
            .map(|e| format!("{} — {}", e.code, e.title))
            .unwrap_or_else(|| "None recorded".to_string());

        egui::Window::new("Support & Diagnostics")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new((screen.width() - 48.0).clamp(360.0, 520.0), 0.0))
            .frame(
                egui::Frame::NONE
                    .fill(BG_CARD)
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(egui::Margin::same(20)),
            )
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new("Support & Diagnostics")
                        .font(FontId::proportional(17.5))
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.label(
                    RichText::new("Share this summary with a technician or DeskBridge support if anything goes wrong.")
                        .size(13.0)
                        .color(TEXT_MUTED),
                );
                ui.add_space(12.0);
                card_frame(ui, BG_INSET, BORDER_SUBTLE, |ui| {
                    egui::Grid::new("diag_grid")
                        .num_columns(2)
                        .spacing([14.0, 8.0])
                        .show(ui, |ui| {
                            ui.label(RichText::new("App Version").color(TEXT_MUTED));
                            ui.label(RichText::new(format!("v{}", env!("CARGO_PKG_VERSION"))).strong().color(TEXT_PRIMARY));
                            ui.end_row();

                            ui.label(RichText::new("System").color(TEXT_MUTED));
                            ui.label(RichText::new(format!("{}/{}", std::env::consts::OS, std::env::consts::ARCH)).color(TEXT_SECONDARY));
                            ui.end_row();

                            ui.label(RichText::new("Edition").color(TEXT_MUTED));
                            let edition = if is_mas_sandboxed() {
                                "Mac App Store (Sandboxed)"
                            } else if is_msix_packaged() {
                                "Microsoft Store (MSIX)"
                            } else {
                                "Direct Download"
                            };
                            ui.label(RichText::new(edition).color(TEXT_SECONDARY));
                            ui.end_row();

                            ui.label(RichText::new("Server").color(TEXT_MUTED));
                            ui.label(RichText::new(&snap.config.server_url).color(TEXT_SECONDARY));
                            ui.end_row();

                            ui.label(RichText::new("Transport").color(TEXT_MUTED));
                            ui.label(RichText::new(snap.transport_path.label()).color(TEXT_SECONDARY));
                            ui.end_row();

                            if cfg!(target_os = "windows") {
                                ui.label(RichText::new("System Service").color(TEXT_MUTED));
                                let svc_lbl = match snap.service_state {
                                    ServiceInstallState::Running | ServiceInstallState::Starting => {
                                        if let Some(st) = &snap.service_status {
                                            format!(
                                                "Running (Console #{}, {}, {})",
                                                st.console_session_id,
                                                st.active_desktop,
                                                if st.online { "Online" } else { "Connecting" }
                                            )
                                        } else {
                                            "Running".to_string()
                                        }
                                    }
                                    ServiceInstallState::Stopped | ServiceInstallState::Stopping => {
                                        "Installed (Stopped)".to_string()
                                    }
                                    ServiceInstallState::NotInstalled => {
                                        if is_service_supported() {
                                            "Not installed (User mode only)".to_string()
                                        } else {
                                            "Not supported on MSIX Store build".to_string()
                                        }
                                    }
                                    ServiceInstallState::Unavailable => {
                                        if is_msix_packaged() {
                                            "Unavailable (MSIX / Sandbox)".to_string()
                                        } else {
                                            "Unavailable (No Service Control Manager access)"
                                                .to_string()
                                        }
                                    }
                                };
                                ui.label(RichText::new(svc_lbl).color(TEXT_SECONDARY));
                                ui.end_row();

                                ui.label(RichText::new("UAC Secure Desktop").color(TEXT_MUTED));
                                let uac_lbl = if snap.is_system {
                                    "Active (LocalSystem Service)"
                                } else if snap.can_interact_with_uac() {
                                    "Active (Admin, OS Secure Desktop Off)"
                                } else if !snap.can_elevate {
                                    "Inactive — Standard User (non-admin)"
                                } else {
                                    "Inactive — User mode (Admin account)"
                                };
                                ui.label(RichText::new(uac_lbl).color(TEXT_SECONDARY));
                                ui.end_row();
                            }

                            ui.label(RichText::new("Last Error").color(TEXT_MUTED));
                            ui.label(RichText::new(&last_err_str).font(FontId::monospace(13.0)).color(TEXT_PRIMARY));
                            ui.end_row();

                            ui.label(RichText::new("Log File").color(TEXT_MUTED));
                            ui.add(egui::Label::new(RichText::new(log_path.display().to_string()).size(12.0).color(TEXT_MUTED)).wrap());
                            ui.end_row();
                        });
                });
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    if primary_btn(ui, "Copy Diagnostics", INDIGO).clicked() {
                        let summary = if let Some(err) = &snap.last_error {
                            format_diagnostic_report(err, Some(&snap.config.server_url), None)
                        } else {
                            format!(
                                "DeskBridge v{}\nPlatform: {}/{}\nServer: {}\nLast Error: None",
                                env!("CARGO_PKG_VERSION"),
                                std::env::consts::OS,
                                std::env::consts::ARCH,
                                snap.config.server_url
                            )
                        };
                        if let Ok(mut cb) = arboard::Clipboard::new() {
                            let _ = cb.set_text(summary);
                        }
                        self.set_toast("Diagnostics copied");
                    }
                    if secondary_btn(ui, "Security & Source").clicked() {
                        open_source_location(&snap.config.server_url);
                    }
                    if secondary_btn(ui, "Terms & Consent Proof").clicked() {
                        self.show_diagnostics = false;
                        self.show_legal_viewer = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if secondary_btn(ui, "Close").clicked() {
                            self.show_diagnostics = false;
                        }
                    });
                });
            });
    }

    fn render_settings_dialog(
        &mut self,
        ctx: &egui::Context,
        snap: &SharedState,
        cmd_tx: &mpsc::UnboundedSender<UiCommand>,
    ) {
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.show_settings = false;
            return;
        }

        let screen = ctx.content_rect();
        egui::Area::new(egui::Id::new("db_settings_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                ui.allocate_response(screen.size(), egui::Sense::click());
                ui.painter().rect_filled(
                    screen,
                    0.0,
                    Color32::from_rgba_unmultiplied(2, 6, 23, 210),
                );
            });

        let modal_w = (screen.width() - 36.0).clamp(440.0, 820.0);
        let modal_h = (screen.height() - 36.0).clamp(320.0, 620.0);
        let inner_w = (modal_w - 36.0).max(360.0);

        egui::Window::new("DeskBridge Settings")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(modal_w, modal_h))
            .frame(
                egui::Frame::NONE
                    .fill(BG_CARD)
                    .stroke(Stroke::new(1.5_f32, BORDER_SUBTLE))
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(egui::Margin::same(18)),
            )
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.set_width(inner_w);
                ui.set_max_width(inner_w);

                // Header
                ui.horizontal(|ui| {
                    let (gear_rect, _) =
                        ui.allocate_exact_size(Vec2::new(26.0, 26.0), egui::Sense::hover());
                    paint_gear_icon(ui, gear_rect.center(), 9.0, SKY);
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("DeskBridge Settings")
                                .font(FontId::proportional(18.0))
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.label(
                            RichText::new("Configure controls, display capture, inputs, remote file share mounts, and security")
                                .size(12.5)
                                .color(TEXT_MUTED),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if secondary_btn(ui, "Close").clicked() {
                            self.show_settings = false;
                        }
                    });
                });

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(10.0);

                // Body: Left category sidebar + right scrollable content
                let body_h = (modal_h - 140.0).max(160.0);
                let content_w = (inner_w - 196.0).max(240.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(inner_w, body_h),
                    egui::Layout::left_to_right(Align::Min),
                    |ui| {
                        // Left Sidebar
                        egui::Frame::NONE
                            .fill(BG_INSET)
                            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(egui::Margin::same(8))
                            .show(ui, |ui| {
                                ui.vertical(|ui| {
                                    ui.set_width(164.0);
                                    ui.set_min_height(body_h - 18.0);
                                    let nav_items = [
                                        (SettingsSection::General, "General & Tray"),
                                        (SettingsSection::Display, "Display & Capture"),
                                        (SettingsSection::Input, "Controls & Input"),
                                        (SettingsSection::FileShares, "File Shares & Mounts"),
                                        (SettingsSection::Security, "Privacy & Security"),
                                        (SettingsSection::Network, "Network & Updates"),
                                    ];
                                    for (sec, label) in nav_items {
                                        let active = self.settings_section == sec;
                                        let fill = if active {
                                            Color32::from_rgb(30, 58, 138)
                                        } else {
                                            Color32::TRANSPARENT
                                        };
                                        let fg = if active { TEXT_PRIMARY } else { TEXT_SECONDARY };
                                        let btn = egui::Button::new(
                                            RichText::new(label).size(13.0).strong().color(fg),
                                        )
                                        .fill(fill)
                                        .stroke(if active {
                                            Stroke::new(1.0_f32, SKY)
                                        } else {
                                            Stroke::NONE
                                        })
                                        .corner_radius(CornerRadius::same(8))
                                        .min_size(Vec2::new(164.0, 32.0));
                                        if ui.add(btn).clicked() {
                                            self.settings_section = sec;
                                        }
                                    }

                                    let mount_count = self
                                        .settings_draft
                                        .file_sharing
                                        .mounts
                                        .iter()
                                        .filter(|m| m.enabled)
                                        .count();
                                    ui.add_space(6.0);
                                    ui.separator();
                                    ui.add_space(4.0);
                                    ui.label(
                                        RichText::new(format!("{mount_count} active mount(s)"))
                                            .size(11.5)
                                            .color(TEXT_MUTED),
                                    );
                                    if self.settings_draft.file_sharing.restrict_to_mounts {
                                        badge(ui, "Mounts Only", AMBER_SOFT, AMBER_TEXT);
                                    }
                                });
                            });

                        ui.add_space(12.0);

                        // Right Panel
                        ui.allocate_ui_with_layout(
                            Vec2::new(content_w, body_h),
                            egui::Layout::top_down(Align::Min),
                            |ui| {
                                egui::ScrollArea::vertical()
                                    .id_salt("db_settings_scroll")
                                    .max_height(body_h)
                                    .show(ui, |ui| {
                                        ui.set_width((content_w - 16.0).max(240.0));
                                        match self.settings_section {
                                            SettingsSection::General => {
                                                self.render_settings_general(ui);
                                            }
                                            SettingsSection::Display => {
                                                self.render_settings_display(ui, snap);
                                            }
                                            SettingsSection::Input => {
                                                self.render_settings_input(ui);
                                            }
                                            SettingsSection::FileShares => {
                                                self.render_settings_fileshares(ui);
                                            }
                                            SettingsSection::Security => {
                                                self.render_settings_security(ui, snap, cmd_tx);
                                            }
                                            SettingsSection::Network => {
                                                self.render_settings_network(ui, snap, cmd_tx);
                                            }
                                        }
                                    });
                            },
                        );
                    },
                );

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(10.0);

                // Dirty check
                let mut normalized_draft = self.settings_draft.clone();
                normalized_draft.sanitize();
                let is_dirty = normalized_draft != snap.config.preferences
                    || self.settings_server_url_draft.trim() != snap.config.server_url.trim()
                    || self.settings_unattended_draft != snap.config.unattended_enabled;

                ui.horizontal(|ui| {
                    if secondary_btn(ui, "Reset Defaults").clicked() {
                        self.settings_draft = DesktopPreferences::default();
                        self.settings_server_url_draft = crate::config::default_server_url();
                        self.mount_form_error = None;
                        self.set_toast("Defaults loaded — click Save & Apply");
                    }
                    if is_dirty {
                        badge(ui, "Unsaved changes", AMBER_SOFT, AMBER_TEXT);
                    }
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if primary_btn(ui, "Save & Apply", INDIGO).clicked() {
                            let mut to_save = self.settings_draft.clone();
                            to_save.sanitize();
                            self.consent_perms = to_save
                                .input
                                .default_permissions
                                .to_session_permissions();
                            self.show_passcode = to_save.security.show_passcode_by_default;
                            let next_url = self.settings_server_url_draft.trim().to_string();
                            let url_patch = if !next_url.is_empty()
                                && crate::session::is_safe_server_override(&next_url)
                            {
                                self.server_url_draft = next_url.clone();
                                Some(next_url)
                            } else {
                                None
                            };
                            let _ = cmd_tx.send(UiCommand::UpdateConfig(ConfigPatch {
                                server_url: url_patch,
                                unattended_enabled: Some(self.settings_unattended_draft),
                                preferences: Some(to_save),
                                ..Default::default()
                            }));
                            self.show_settings = false;
                            self.set_toast("Settings saved");
                        }
                        if secondary_btn(ui, "Cancel").clicked() {
                            self.show_settings = false;
                        }
                    });
                });
            });
    }

    fn render_settings_general(&mut self, ui: &mut egui::Ui) {
        let g = &mut self.settings_draft.general;
        card_frame(ui, BG_INSET, BORDER_SUBTLE, |ui| {
            ui.label(RichText::new("Window & System Tray").size(15.0).strong().color(TEXT_PRIMARY));
            ui.label(
                RichText::new("Control how DeskBridge behaves in the background and on startup.")
                    .size(12.5)
                    .color(TEXT_MUTED),
            );
            ui.add_space(10.0);
            ui.checkbox(
                &mut g.close_to_tray,
                "Minimize to system tray when closing the main window",
            );
            ui.checkbox(
                &mut g.show_session_hud,
                "Show always-on-top Session HUD bar during active sessions",
            );
            ui.checkbox(
                &mut g.clipboard_invite_detect,
                "Auto-detect DeskBridge invite links copied to the clipboard",
            );
            ui.checkbox(
                &mut g.auto_check_updates,
                "Automatically check for DeskBridge client security updates",
            );
            ui.checkbox(
                &mut g.clear_activity_on_disconnect,
                "Clear activity log and chat history automatically after each session",
            );
        });
    }

    fn render_settings_display(&mut self, ui: &mut egui::Ui, snap: &SharedState) {
        let d = &mut self.settings_draft.display;
        card_frame(ui, BG_INSET, BORDER_SUBTLE, |ui| {
            ui.label(RichText::new("Screen Capture & Streaming").size(15.0).strong().color(TEXT_PRIMARY));
            ui.label(
                RichText::new("Applied to new sessions and updated live for active screen streams.")
                    .size(12.5)
                    .color(TEXT_MUTED),
            );
            ui.add_space(10.0);

            egui::Grid::new("settings_disp_grid")
                .num_columns(2)
                .spacing([14.0, 10.0])
                .show(ui, |ui| {
                    ui.label(RichText::new("Default Stream Quality").color(TEXT_SECONDARY));
                    let q_label = match d.default_quality.as_str() {
                        "native" => "Native 1:1 (Ultra Crisp)",
                        "high" => "Ultra HD (High FPS)",
                        "balanced" => "Balanced",
                        "fast" => "Fast / Low Bandwidth",
                        _ => "Auto (Adaptive Crisp)",
                    };
                    egui::ComboBox::from_id_salt("set_quality_combo")
                        .selected_text(q_label)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut d.default_quality, "auto".into(), "Auto (Adaptive Crisp)");
                            ui.selectable_value(&mut d.default_quality, "native".into(), "Native 1:1 (Ultra Crisp)");
                            ui.selectable_value(&mut d.default_quality, "high".into(), "Ultra HD (High FPS)");
                            ui.selectable_value(&mut d.default_quality, "balanced".into(), "Balanced");
                            ui.selectable_value(&mut d.default_quality, "fast".into(), "Fast / Low Bandwidth");
                        });
                    ui.end_row();

                    ui.label(RichText::new("Maximum Capture Frame Rate").color(TEXT_SECONDARY));
                    ui.add(egui::Slider::new(&mut d.max_fps, 4..=30).suffix(" FPS"));
                    ui.end_row();

                    ui.label(RichText::new("Default Capture Monitor").color(TEXT_SECONDARY));
                    let disp_label = if d.default_display_id.is_empty() {
                        "Primary Monitor (Auto)".to_string()
                    } else {
                        snap.displays
                            .iter()
                            .find(|m| m.id == d.default_display_id)
                            .map(|m| {
                                format!(
                                    "{} ({}x{}{})",
                                    m.name,
                                    m.width,
                                    m.height,
                                    if m.hdr == Some(true) { " HDR" } else { "" }
                                )
                            })
                            .unwrap_or_else(|| format!("Monitor {}", d.default_display_id))
                    };
                    egui::ComboBox::from_id_salt("set_disp_combo")
                        .selected_text(disp_label)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut d.default_display_id, String::new(), "Primary Monitor (Auto)");
                            for m in &snap.displays {
                                let lbl = format!(
                                    "{} ({}x{}{})",
                                    m.name,
                                    m.width,
                                    m.height,
                                    if m.hdr == Some(true) { " HDR" } else { "" }
                                );
                                ui.selectable_value(&mut d.default_display_id, m.id.clone(), lbl);
                            }
                        });
                    ui.end_row();

                    ui.label(RichText::new("Capture Engine").color(TEXT_SECONDARY));
                    let eng_label = if d.capture_backend == "gdi" {
                        "Compatibility Mode (GDI / Software)"
                    } else {
                        "Auto (DXGI GPU + Fallback)"
                    };
                    egui::ComboBox::from_id_salt("set_engine_combo")
                        .selected_text(eng_label)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut d.capture_backend, "auto".into(), "Auto (DXGI GPU + Fallback)");
                            ui.selectable_value(&mut d.capture_backend, "gdi".into(), "Compatibility Mode (GDI / Software)");
                        });
                    ui.end_row();
                });

            ui.add_space(10.0);
            ui.checkbox(&mut d.include_cursor, "Include local mouse cursor in shared screen");
            ui.checkbox(
                &mut d.show_remote_cursor,
                "Show technician's moving mouse pointer on this screen",
            );
            ui.checkbox(
                &mut d.show_click_ripples,
                "Show click ripple animations when technician clicks",
            );
            ui.checkbox(
                &mut d.hdr_tone_mapping,
                "Hardware HDR-to-SDR tone-mapping (recommended for HDR displays)",
            );
            ui.checkbox(
                &mut d.crisp_text_png,
                "Use lossless PNG tiles for sharp desktop text and UI",
            );
        });
    }

    fn render_settings_input(&mut self, ui: &mut egui::Ui) {
        let inp = &mut self.settings_draft.input;
        card_frame(ui, BG_INSET, BORDER_SUBTLE, |ui| {
            ui.label(RichText::new("Default Session Permissions").size(15.0).strong().color(TEXT_PRIMARY));
            ui.label(
                RichText::new("Pre-selected capabilities when approving an incoming support request.")
                    .size(12.5)
                    .color(TEXT_MUTED),
            );
            ui.add_space(8.0);
            ui.columns(2, |cols| {
                cols[0].checkbox(&mut inp.default_permissions.view_screen, "View Screen");
                cols[0].checkbox(&mut inp.default_permissions.remote_control, "Remote Mouse & Keyboard");
                cols[0].checkbox(&mut inp.default_permissions.file_transfer, "File Transfer & Mounts");
                cols[1].checkbox(&mut inp.default_permissions.clipboard, "Clipboard Sync");
                cols[1].checkbox(&mut inp.default_permissions.annotations, "Screen Annotations");
                cols[1].checkbox(&mut inp.default_permissions.remote_terminal, "Remote Terminal & Diagnostics");
            });
        });

        ui.add_space(10.0);
        card_frame(ui, BG_INSET, BORDER_SUBTLE, |ui| {
            ui.label(RichText::new("Remote Control & Safety Guards").size(15.0).strong().color(TEXT_PRIMARY));
            ui.add_space(8.0);
            ui.checkbox(
                &mut inp.allow_remote_elevation,
                "Allow technician to request Administrator UAC elevation",
            );
            ui.checkbox(
                &mut inp.allow_remote_power_actions,
                "Allow remote Sign Out, Reboot, and Safe Mode commands",
            );
            ui.checkbox(
                &mut inp.allow_remote_input_lock,
                "Allow technician to lock local Guest keyboard/mouse temporarily",
            );
            ui.checkbox(
                &mut inp.allow_ctrl_alt_del,
                "Allow remote Ctrl+Alt+Del (SAS) attention sequence",
            );

            ui.add_space(10.0);
            egui::Grid::new("settings_input_tune")
                .num_columns(2)
                .spacing([14.0, 10.0])
                .show(ui, |ui| {
                    ui.label(RichText::new("Remote Scroll Speed").color(TEXT_SECONDARY));
                    ui.add(egui::Slider::new(&mut inp.scroll_speed_pct, 25..=300).suffix("%"));
                    ui.end_row();

                    ui.label(RichText::new("Clipboard Sync Size Limit").color(TEXT_SECONDARY));
                    ui.add(egui::Slider::new(&mut inp.clipboard_max_kb, 64..=4096).suffix(" KB"));
                    ui.end_row();
                });
            ui.add_space(6.0);
            ui.checkbox(&mut inp.invert_scroll, "Invert vertical remote mouse wheel direction");
        });
    }

    fn render_settings_fileshares(&mut self, ui: &mut egui::Ui) {
        let fs_prefs = &mut self.settings_draft.file_sharing;
        card_frame(ui, BG_INSET, BORDER_SUBTLE, |ui| {
            ui.label(RichText::new("Remote File Access Policy").size(15.0).strong().color(TEXT_PRIMARY));
            ui.label(
                RichText::new("Control which folders and network shares technicians may browse or modify.")
                    .size(12.5)
                    .color(TEXT_MUTED),
            );
            ui.add_space(8.0);
            ui.checkbox(
                &mut fs_prefs.restrict_to_mounts,
                "Restrict remote file browsing strictly to enabled File Share Mounts below",
            );
            ui.checkbox(
                &mut fs_prefs.read_only_global,
                "Global Read-Only mode (allow downloads, block all uploads & folder creation)",
            );
            ui.checkbox(
                &mut fs_prefs.show_hidden_files,
                "Show hidden files and dotfiles to remote technician",
            );
            ui.add_space(8.0);
            egui::Grid::new("settings_files_limits")
                .num_columns(2)
                .spacing([14.0, 8.0])
                .show(ui, |ui| {
                    ui.label(RichText::new("Max Incoming Upload Size").color(TEXT_SECONDARY));
                    ui.add(egui::Slider::new(&mut fs_prefs.max_upload_mb, 10..=2048).suffix(" MB"));
                    ui.end_row();

                    ui.label(RichText::new("Default Upload Folder").color(TEXT_SECONDARY));
                    ui.add(
                        egui::TextEdit::singleline(&mut fs_prefs.default_upload_dir)
                            .hint_text("Default: Downloads\\DeskBridge")
                            .font(FontId::monospace(12.5))
                            .desired_width(260.0),
                    );
                    ui.end_row();
                });
        });

        ui.add_space(10.0);
        card_frame(ui, BG_INSET, BORDER_SUBTLE, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Configured File Share Mounts")
                        .size(15.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    badge(
                        ui,
                        &format!("{} total", fs_prefs.mounts.len()),
                        BG_CONTROL,
                        TEXT_SECONDARY,
                    );
                });
            });
            ui.label(
                RichText::new("Add local folders or network SMB shares (e.g. \\\\NAS\\Public) for 1-click access and policy enforcement.")
                    .size(12.5)
                    .color(TEXT_MUTED),
            );
            ui.add_space(8.0);

            if fs_prefs.mounts.is_empty() {
                ui.label(
                    RichText::new("No custom File Share Mounts configured yet.")
                        .size(13.0)
                        .color(TEXT_MUTED),
                );
            } else {
                let mut remove_idx: Option<usize> = None;
                for (idx, mount) in fs_prefs.mounts.iter_mut().enumerate() {
                    let is_unc = is_unc_path(&mount.path);
                    let exists = if is_unc {
                        true
                    } else {
                        std::path::Path::new(&mount.path).exists()
                    };
                    egui::Frame::NONE
                        .fill(BG_CARD)
                        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(egui::Margin::same(10))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.checkbox(&mut mount.enabled, "");
                                ui.vertical(|ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new(&mount.label).strong().color(TEXT_PRIMARY));
                                        if is_unc {
                                            badge(ui, "SMB/UNC", Color32::from_rgb(12, 45, 72), Color32::from_rgb(186, 230, 253));
                                        } else if exists {
                                            badge(ui, "Local OK", EMERALD_SOFT, EMERALD_TEXT);
                                        } else {
                                            badge(ui, "Not Found", AMBER_SOFT, AMBER_TEXT);
                                        }
                                        if mount.read_only {
                                            badge(ui, "Read-Only", AMBER_SOFT, AMBER_TEXT);
                                        }
                                    });
                                    ui.label(
                                        RichText::new(&mount.path)
                                            .font(FontId::monospace(12.0))
                                            .color(TEXT_SECONDARY),
                                    );
                                });
                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    if secondary_btn(ui, "Remove").clicked() {
                                        remove_idx = Some(idx);
                                    }
                                    ui.checkbox(&mut mount.read_only, "RO");
                                });
                            });
                        });
                    ui.add_space(6.0);
                }
                if let Some(i) = remove_idx {
                    fs_prefs.mounts.remove(i);
                }
            }

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(8.0);
            ui.label(RichText::new("Add Mount").size(13.5).strong().color(TEXT_PRIMARY));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.mount_label_draft)
                        .hint_text("Label (e.g. Company Share)")
                        .desired_width(155.0),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut self.mount_path_draft)
                        .hint_text(r"C:\Shared  or  \\NAS\Public")
                        .font(FontId::monospace(12.5))
                        .desired_width(f32::INFINITY),
                );
            });
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut self.mount_ro_draft, "Read-Only");
                if primary_btn(ui, "Add Mount", INDIGO).clicked() {
                    match validate_mount_path_input(&self.mount_path_draft) {
                        Ok(norm_path) => {
                            let label = if self.mount_label_draft.trim().is_empty() {
                                std::path::Path::new(&norm_path)
                                    .file_name()
                                    .and_then(|s| s.to_str())
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or("Shared Folder")
                                    .to_string()
                            } else {
                                self.mount_label_draft.trim().to_string()
                            };
                            let id = format!(
                                "mount-{}-{}",
                                crate::session::now_ms(),
                                fs_prefs.mounts.len() + 1
                            );
                            fs_prefs.mounts.push(FileShareMount {
                                id,
                                label,
                                path: norm_path,
                                read_only: self.mount_ro_draft,
                                enabled: true,
                            });
                            self.mount_label_draft.clear();
                            self.mount_path_draft.clear();
                            self.mount_ro_draft = false;
                            self.mount_form_error = None;
                        }
                        Err(e) => {
                            self.mount_form_error = Some(e);
                        }
                    }
                }
                ui.add_space(6.0);
                ui.label(RichText::new("Quick add:").size(12.0).color(TEXT_MUTED));
                for (lbl, dir_opt) in [
                    ("Desktop", dirs::desktop_dir()),
                    ("Documents", dirs::document_dir()),
                    ("Downloads", dirs::download_dir()),
                ] {
                    if let Some(p) = dir_opt {
                        if p.exists() && secondary_btn(ui, &format!("+ {lbl}")).clicked() {
                            let norm = normalize_windows_path(&p);
                            if !fs_prefs
                                .mounts
                                .iter()
                                .any(|m| m.path.eq_ignore_ascii_case(&norm))
                            {
                                fs_prefs.mounts.push(FileShareMount {
                                    id: format!("mount-{}-{}", crate::session::now_ms(), lbl),
                                    label: lbl.to_string(),
                                    path: norm,
                                    read_only: false,
                                    enabled: true,
                                });
                            }
                        }
                    }
                }
            });

            if let Some(err) = &self.mount_form_error {
                ui.add_space(6.0);
                ui.label(RichText::new(err).size(12.5).color(RED_TEXT));
            }
        });
    }

    fn render_settings_security(
        &mut self,
        ui: &mut egui::Ui,
        snap: &SharedState,
        cmd_tx: &mpsc::UnboundedSender<UiCommand>,
    ) {
        let sec = &mut self.settings_draft.security;
        let svc_supported = is_service_supported();
        let svc_installed = !matches!(
            snap.service_state,
            ServiceInstallState::NotInstalled | ServiceInstallState::Unavailable
        );
        card_frame(ui, BG_INSET, BORDER_SUBTLE, |ui| {
            ui.label(RichText::new("Privacy, Consent & Unattended Access").size(15.0).strong().color(TEXT_PRIMARY));
            ui.add_space(10.0);

            if svc_supported {
                ui.horizontal_wrapped(|ui| {
                    let (lbl, bg, fg) = match snap.service_state {
                        ServiceInstallState::Running | ServiceInstallState::Starting => {
                            ("System Service: Running", EMERALD_SOFT, EMERALD_TEXT)
                        }
                        ServiceInstallState::Stopped | ServiceInstallState::Stopping => {
                            ("System Service: Stopped", AMBER_SOFT, AMBER_TEXT)
                        }
                        _ => ("System Service: Not Installed", BG_CONTROL, TEXT_MUTED),
                    };
                    badge(ui, lbl, bg, fg);

                    let (acct_lbl, acct_bg, acct_fg) = if snap.is_system {
                        ("LocalSystem · UAC Ready", EMERALD_SOFT, EMERALD_TEXT)
                    } else if snap.is_elevated {
                        ("Administrator (Elevated)", AMBER_SOFT, AMBER_TEXT)
                    } else if snap.can_elevate {
                        ("Administrator Account", BG_CONTROL, TEXT_SECONDARY)
                    } else {
                        ("Standard User (Non-Admin)", AMBER_SOFT, AMBER_TEXT)
                    };
                    badge(ui, acct_lbl, acct_bg, acct_fg);

                    if snap.service_busy {
                        ui.spinner();
                        ui.label(
                            RichText::new("Waiting for Windows UAC approval...")
                                .size(12.0)
                                .color(SKY),
                        );
                    } else if matches!(
                        snap.service_state,
                        ServiceInstallState::Running | ServiceInstallState::Starting
                    ) {
                        if secondary_btn(ui, "Uninstall Service (UAC)").clicked() {
                            let _ = cmd_tx.send(UiCommand::UninstallWindowsService);
                        }
                    } else {
                        let btn_text = if svc_installed {
                            "Start / Repair System Service (UAC)"
                        } else if !snap.can_elevate {
                            "Install System Service (Admin Login Required)"
                        } else {
                            "Install System Service (UAC)"
                        };
                        if primary_btn(ui, btn_text, INDIGO).clicked() {
                            let _ = cmd_tx.send(UiCommand::InstallWindowsService);
                        }
                    }
                });
                ui.add_space(4.0);
                let svc_desc = if !svc_installed && !snap.can_elevate {
                    "This Windows account is a Standard User (non-admin). Installing DeskBridgeService requires an Administrator username & password. \"User sign-in standby only\" below works without Administrator rights."
                } else {
                    "Installs DeskBridgeService (LocalSystem) so unattended support works before Windows sign-in, across lock screens, UAC prompts, and Ctrl+Alt+Del."
                };
                ui.add(
                    egui::Label::new(
                        RichText::new(svc_desc)
                            .size(11.5)
                            .color(TEXT_MUTED),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);
                ui.add_enabled(
                    !svc_installed,
                    egui::Checkbox::new(
                        &mut self.settings_unattended_draft,
                        "User sign-in standby only (no Admin required / works after user signs in)",
                    ),
                );
            } else {
                let unattended_label = if can_start_at_login() {
                    "Enable Unattended Access & Start DeskBridge when I sign in"
                } else {
                    "Enable Unattended Access while DeskBridge is running"
                };
                ui.checkbox(&mut self.settings_unattended_draft, unattended_label);
            }

            ui.checkbox(
                &mut sec.always_prompt_unattended,
                "Always show manual consent prompt even on unattended wakeups (desktop logged in)",
            );
            ui.checkbox(
                &mut sec.require_security_key,
                "Require out-of-band Security Key (#k=) on every session (reject SAS-only)",
            );
            ui.checkbox(
                &mut sec.show_passcode_by_default,
                "Reveal Unattended Access passcode by default on main screen",
            );
            ui.add_space(10.0);
            egui::Grid::new("settings_sec_grid")
                .num_columns(2)
                .spacing([14.0, 8.0])
                .show(ui, |ui| {
                    ui.label(RichText::new("Auto-Pause Idle Session").color(TEXT_SECONDARY));
                    let idle_label = if sec.session_idle_pause_mins == 0 {
                        "Disabled (Never auto-pause)".to_string()
                    } else {
                        format!("After {} minutes of inactivity", sec.session_idle_pause_mins)
                    };
                    egui::ComboBox::from_id_salt("set_idle_combo")
                        .selected_text(idle_label)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut sec.session_idle_pause_mins, 0, "Disabled (Never auto-pause)");
                            ui.selectable_value(&mut sec.session_idle_pause_mins, 5, "After 5 minutes");
                            ui.selectable_value(&mut sec.session_idle_pause_mins, 15, "After 15 minutes");
                            ui.selectable_value(&mut sec.session_idle_pause_mins, 30, "After 30 minutes");
                            ui.selectable_value(&mut sec.session_idle_pause_mins, 60, "After 60 minutes");
                        });
                    ui.end_row();
                });

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if secondary_btn(ui, "View Legal Agreement & Consent Proof").clicked() {
                    self.show_settings = false;
                    self.show_legal_viewer = true;
                }
                if let Some(c) = &snap.config.legal_consent {
                    let badge_txt = if c.synced_to_server {
                        format!("Consent {} · Synced", c.document_version)
                    } else {
                        format!("Consent {} · Local Signed", c.document_version)
                    };
                    badge(
                        ui,
                        &badge_txt,
                        if c.synced_to_server { EMERALD_SOFT } else { AMBER_SOFT },
                        if c.synced_to_server { EMERALD_TEXT } else { AMBER_TEXT },
                    );
                }
            });
        });
    }

    fn render_legal_agreement_modal(
        &mut self,
        ctx: &egui::Context,
        snap: &SharedState,
        cmd_tx: &mpsc::UnboundedSender<UiCommand>,
        blocking: bool,
    ) {
        if !blocking && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.show_legal_viewer = false;
            return;
        }

        let screen = ctx.content_rect();
        egui::Area::new(egui::Id::new("db_legal_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let resp = ui.allocate_response(screen.size(), egui::Sense::click());
                if !blocking && resp.clicked() {
                    self.show_legal_viewer = false;
                }
                ui.painter().rect_filled(
                    screen,
                    0.0,
                    Color32::from_rgba_unmultiplied(2, 6, 23, 225),
                );
            });

        if blocking {
            let modal_w = (screen.width() - 36.0).clamp(380.0, 540.0);
            let inner_w = (modal_w - 40.0).max(320.0);
            egui::Window::new("Welcome to DeskBridge")
                .title_bar(false)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .fixed_size(Vec2::new(modal_w, 0.0))
                .frame(
                    egui::Frame::NONE
                        .fill(BG_CARD)
                        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                        .corner_radius(CornerRadius::same(16))
                        .inner_margin(egui::Margin::same(22)),
                )
                .order(egui::Order::Foreground)
                .show(ctx, |ui| {
                    ui.set_width(inner_w);
                    ui.set_max_width(inner_w);

                    ui.horizontal(|ui| {
                        let (shield_rect, _) =
                            ui.allocate_exact_size(Vec2::new(32.0, 32.0), egui::Sense::hover());
                        paint_brand_shield(ui, shield_rect);
                        ui.add_space(4.0);
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new("Welcome to DeskBridge")
                                    .font(FontId::proportional(19.0))
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            ui.label(
                                RichText::new("Fast, encrypted remote support for Windows & macOS")
                                    .size(12.5)
                                    .color(TEXT_MUTED),
                            );
                        });
                    });

                    ui.add_space(14.0);
                    for (title, body) in [
                        (
                            "End-to-end encrypted.",
                            "Screen video, input, files, terminal, and chat stay encrypted between endpoints and are never stored on our servers.",
                        ),
                        (
                            "Authorized access only.",
                            "Use DeskBridge only on computers you own or have permission to support.",
                        ),
                        (
                            "Simple SaaS terms.",
                            "Provided as-is with 10 free Technician sessions/month. Basic account and routing metadata is stored to run the service.",
                        ),
                    ] {
                        card_frame(ui, BG_INSET, BORDER_SUBTLE, |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(title).size(12.5).strong().color(TEXT_PRIMARY),
                                )
                                .wrap(),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(body).size(12.0).color(TEXT_SECONDARY),
                                )
                                .wrap(),
                            );
                        });
                        ui.add_space(6.0);
                    }

                    ui.add_space(4.0);
                    let toggle_lbl = if self.legal_expanded {
                        "Hide Terms of Service & Privacy Policy"
                    } else {
                        "Read Terms of Service & Privacy Policy"
                    };
                    if secondary_btn(ui, toggle_lbl).clicked() {
                        self.legal_expanded = !self.legal_expanded;
                    }

                    if self.legal_expanded {
                        ui.add_space(6.0);
                        egui::ScrollArea::vertical()
                            .id_salt("db_legal_welcome_scroll")
                            .max_height((screen.height() * 0.34).clamp(150.0, 260.0))
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.set_width((inner_w - 14.0).max(240.0));
                                for sec in crate::legal::LEGAL_SECTIONS {
                                    card_frame(ui, BG_INSET, BORDER_SUBTLE, |ui| {
                                        ui.label(
                                            RichText::new(sec.title)
                                                .size(12.5)
                                                .strong()
                                                .color(TEXT_PRIMARY),
                                        );
                                        for para in sec.paragraphs {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(*para)
                                                        .size(11.5)
                                                        .color(TEXT_SECONDARY),
                                                )
                                                .wrap(),
                                            );
                                        }
                                    });
                                    ui.add_space(5.0);
                                }
                            });
                    }

                    ui.add_space(10.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!(
                                "By clicking Accept & Continue, you agree to DeskBridge's Terms of Service and Privacy Policy ({}).",
                                crate::legal::LEGAL_DOCUMENT_VERSION
                            ))
                            .size(11.5)
                            .color(TEXT_MUTED),
                        )
                        .wrap(),
                    );
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if primary_btn(ui, "Accept & Continue", EMERALD).clicked() {
                            let _ = cmd_tx.send(UiCommand::AcceptLegalAgreement);
                        }
                        if secondary_btn(ui, "Open Online").clicked() {
                            let url = format!("{}/terms", snap.config.server_url.trim_end_matches('/'));
                            let _ = open::that(url);
                        }
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            if secondary_btn(ui, "Exit").clicked() {
                                std::process::exit(0);
                            }
                        });
                    });
                });
            return;
        }

        let modal_w = (screen.width() - 36.0).clamp(440.0, 780.0);
        let modal_h = (screen.height() - 36.0).clamp(340.0, 620.0);
        let inner_w = (modal_w - 36.0).max(360.0);
        let scroll_h = (modal_h - 220.0).max(140.0);

        egui::Window::new("Terms of Service & Privacy")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(modal_w, modal_h))
            .frame(
                egui::Frame::NONE
                    .fill(BG_CARD)
                    .stroke(Stroke::new(1.5_f32, BORDER_FOCUS))
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(egui::Margin::same(18)),
            )
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.set_width(inner_w);
                ui.set_max_width(inner_w);

                ui.horizontal(|ui| {
                    let (shield_rect, _) =
                        ui.allocate_exact_size(Vec2::new(26.0, 26.0), egui::Sense::hover());
                    paint_brand_shield(ui, shield_rect);
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("DeskBridge Terms of Service & Privacy")
                                .font(FontId::proportional(17.5))
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.label(
                            RichText::new(format!(
                                "Version {} · Effective {} · SHA-512 Verified",
                                crate::legal::LEGAL_DOCUMENT_VERSION,
                                crate::legal::LEGAL_EFFECTIVE_DATE
                            ))
                            .size(12.0)
                            .color(TEXT_MUTED),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if secondary_btn(ui, "Close").clicked() {
                            self.show_legal_viewer = false;
                        }
                    });
                });

                ui.add_space(8.0);
                card_frame(ui, Color32::from_rgb(6, 40, 34), EMERALD, |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "Zero-Knowledge Content & Non-Repudiation: All session content (screen, input, audio, files, terminal, chat) is encrypted end-to-end (ML-KEM-1024 + ECDH P-521 + HKDF-SHA-512 + AES-256-GCM), never stored at the edge, and cannot be produced. Your consent proof (ECDSA P-521 / SHA-512), IP, and connection metadata are stored server-side.",
                            )
                            .size(12.0)
                            .color(EMERALD_TEXT),
                        )
                        .wrap(),
                    );
                });

                if let Some(c) = &snap.config.legal_consent {
                    ui.add_space(6.0);
                    card_frame(ui, BG_INSET, BORDER_SUBTLE, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "Signed Proof ID: {} · Key FP: {}…",
                                    c.consent_id.as_deref().unwrap_or("Local pending"),
                                    &c.key_fingerprint[..c.key_fingerprint.len().min(16)]
                                ))
                                .font(FontId::monospace(11.5))
                                .color(TEXT_SECONDARY),
                            );
                            if !c.synced_to_server {
                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    if secondary_btn(ui, "Sync Proof Now").clicked() {
                                        let _ = cmd_tx.send(UiCommand::RetrySyncLegalConsent);
                                        self.set_toast("Syncing consent proof...");
                                    }
                                });
                            }
                        });
                    });
                }

                ui.add_space(8.0);
                egui::ScrollArea::vertical()
                    .id_salt("db_legal_scroll")
                    .max_height(scroll_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width((inner_w - 14.0).max(240.0));
                        card_frame(ui, BG_INSET, BORDER_SUBTLE, |ui| {
                            ui.label(
                                RichText::new(format!(
                                    "Document SHA-512: {}",
                                    crate::legal::LEGAL_DOCUMENT_SHA512
                                ))
                                .font(FontId::monospace(11.0))
                                .color(SKY),
                            );
                        });
                        ui.add_space(8.0);
                        for sec in crate::legal::LEGAL_SECTIONS {
                            card_frame(ui, BG_INSET, BORDER_SUBTLE, |ui| {
                                ui.label(
                                    RichText::new(sec.title)
                                        .size(13.5)
                                        .strong()
                                        .color(TEXT_PRIMARY),
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(sec.summary)
                                            .size(11.5)
                                            .color(SKY),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(4.0);
                                for para in sec.paragraphs {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(*para)
                                                .size(12.0)
                                                .color(TEXT_SECONDARY),
                                        )
                                        .wrap(),
                                    );
                                    ui.add_space(4.0);
                                }
                            });
                            ui.add_space(6.0);
                        }
                    });

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if secondary_btn(ui, "Open Terms Online").clicked() {
                        let url = format!("{}/terms", snap.config.server_url.trim_end_matches('/'));
                        let _ = open::that(url);
                    }
                    if secondary_btn(ui, "Open Privacy Statement").clicked() {
                        let url = format!("{}/privacy", snap.config.server_url.trim_end_matches('/'));
                        let _ = open::that(url);
                    }
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if primary_btn(ui, "Close", INDIGO).clicked() {
                            self.show_legal_viewer = false;
                        }
                    });
                });
            });
    }

    fn render_settings_network(
        &mut self,
        ui: &mut egui::Ui,
        snap: &SharedState,
        cmd_tx: &mpsc::UnboundedSender<UiCommand>,
    ) {
        card_frame(ui, BG_INSET, BORDER_SUBTLE, |ui| {
            ui.label(RichText::new("Connection Transport").size(15.0).strong().color(TEXT_PRIMARY));
            ui.add_space(6.0);
            ui.label(
                RichText::new("Direct UDP peer-to-peer cuts latency and offloads central relay servers automatically, with instant fallback to Cloudflare Relay when blocked.")
                    .size(12.5)
                    .color(TEXT_SECONDARY),
            );
            ui.add_space(8.0);
            let mode = &mut self.settings_draft.network.transport_mode;
            ui.radio_value(
                mode,
                "auto".to_string(),
                "Auto — Direct UDP P2P first, automatic TURN / HTTPS fallback (Recommended)",
            );
            ui.radio_value(
                mode,
                "relay".to_string(),
                "Cloudflare Relay Only (HTTPS 443 — strict corporate firewalls)",
            );
        });
        ui.add_space(10.0);

        card_frame(ui, BG_INSET, BORDER_SUBTLE, |ui| {
            ui.label(RichText::new("Server & Updates").size(15.0).strong().color(TEXT_PRIMARY));
            ui.add_space(8.0);
            ui.label(RichText::new("Relay & Rendezvous Server URL").size(13.0).color(TEXT_SECONDARY));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.settings_server_url_draft)
                        .font(FontId::monospace(13.0))
                        .desired_width(320.0),
                );
                if secondary_btn(ui, "Reset Default").clicked() {
                    self.settings_server_url_draft = crate::config::default_server_url();
                }
            });
            ui.add_space(6.0);
            ui.label(
                RichText::new("Only HTTPS URLs (or localhost for local development) are accepted.")
                    .size(12.0)
                    .color(TEXT_MUTED),
            );
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if secondary_btn(ui, "Check for Updates Now").clicked() {
                    let _ = cmd_tx.send(UiCommand::CheckUpdates);
                    self.set_toast("Checking for updates...");
                }
                if secondary_btn(ui, "Open Diagnostics").clicked() {
                    self.show_settings = false;
                    self.show_diagnostics = true;
                }
                if secondary_btn(ui, "Security & Source").clicked() {
                    open_source_location(&snap.config.server_url);
                }
            });
        });
    }

    fn render_guest_tab(
        &mut self,
        ui: &mut egui::Ui,
        snap: &SharedState,
        shared: &Arc<Mutex<SharedState>>,
        cmd_tx: &mpsc::UnboundedSender<UiCommand>,
    ) {
        // macOS OS Permissions & Mac App Store Sandbox Notice
        if is_mas_sandboxed() {
            card_frame(ui, BG_CARD, SKY, |ui| {
                ui.label(
                    RichText::new("Mac App Store Edition — Guided Screen Sharing")
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(2.0);
                ui.add(
                    egui::Label::new(
                        RichText::new("Technicians can view your screen, draw annotations, chat, and transfer files with your approval. For full Technician control of remote Macs and Windows PCs, switch to the Technician tab.")
                            .size(12.5)
                            .color(TEXT_SECONDARY),
                    )
                    .wrap(),
                );
            });
            ui.add_space(12.0);

            if !snap.os_perms.screen_recording {
                card_frame(ui, AMBER_SOFT, AMBER, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new("Screen Recording Needed (DB-4004)")
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            ui.label(
                                RichText::new("Screen Recording: Needed")
                                    .color(TEXT_SECONDARY),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            if secondary_btn(ui, "Refresh").clicked() {
                                let _ = cmd_tx.send(UiCommand::RefreshPermissions);
                            }
                            if primary_btn(ui, "Open Settings", AMBER).clicked() {
                                let _ = cmd_tx.send(UiCommand::RequestOsPermissions);
                            }
                        });
                    });
                });
                ui.add_space(12.0);
            }
        } else if cfg!(target_os = "macos")
            && (!snap.os_perms.screen_recording || !snap.os_perms.accessibility)
        {
            card_frame(ui, AMBER_SOFT, AMBER, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("Permissions Needed for Screen Sharing (DB-4004)")
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.label(
                            RichText::new(format!(
                                "Screen Recording: {}  •  Accessibility: {}",
                                if snap.os_perms.screen_recording { "Granted" } else { "Needed" },
                                if snap.os_perms.accessibility { "Granted" } else { "Needed" }
                            ))
                            .color(TEXT_SECONDARY),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if secondary_btn(ui, "Refresh").clicked() {
                            let _ = cmd_tx.send(UiCommand::RefreshPermissions);
                        }
                        if primary_btn(ui, "Open Settings", AMBER).clicked() {
                            let _ = cmd_tx.send(UiCommand::RequestOsPermissions);
                        }
                    });
                });
            });
            ui.add_space(12.0);
        }

        // Clipboard invite banner
        if snap.phase == SessionPhase::Idle {
            if let Some(target) = &snap.pending_clipboard_join {
                card_frame(ui, Color32::from_rgb(6, 52, 42), EMERALD, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "Support invite ready from clipboard: {}",
                                format_session_code(&target.code)
                            ))
                            .strong()
                            .color(TEXT_PRIMARY),
                        );
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            if secondary_btn(ui, "Dismiss").clicked() {
                                let mut st = shared.lock().expect("state lock");
                                st.pending_clipboard_join = None;
                            }
                            if primary_btn(ui, "Join Session", EMERALD).clicked() {
                                self.code_input = format_session_code(&target.code);
                                self.pending_psk = target.psk.clone();
                                let _ = cmd_tx.send(UiCommand::Connect {
                                    code: target.code.clone(),
                                    psk: target.psk.clone(),
                                    auto_accept: false,
                                    server_override: None,
                                });
                            }
                        });
                    });
                });
                ui.add_space(12.0);
            }
        }

        match snap.phase {
            SessionPhase::Idle => {
                card_frame(ui, BG_CARD, BORDER_SUBTLE, |ui| {
                    ui.label(
                        RichText::new("Join Technician Support Session")
                            .font(FontId::proportional(18.0))
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new("Enter the 6-digit code from your technician or paste a support invite link.")
                            .color(TEXT_MUTED),
                    );
                    ui.add_space(14.0);

                    ui.horizontal(|ui| {
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut self.code_input)
                                .desired_width(210.0)
                                .hint_text(
                                    RichText::new("842-915")
                                        .font(FontId::monospace(22.0))
                                        .color(TEXT_MUTED),
                                )
                                .horizontal_align(Align::Center)
                                .font(FontId::monospace(22.0)),
                        );
                        if resp.changed() {
                            if let Some(target) = extract_join_target_from_str(&self.code_input) {
                                self.code_input = format_session_code(&target.code);
                                self.pending_psk = target.psk;
                            } else {
                                self.pending_psk = None;
                            }
                        }
                        if secondary_btn(ui, "Paste").clicked() {
                            if let Ok(mut cb) = arboard::Clipboard::new() {
                                if let Ok(txt) = cb.get_text() {
                                    if let Some(target) = extract_join_target_from_str(&txt) {
                                        self.code_input = format_session_code(&target.code);
                                        self.pending_psk = target.psk;
                                    } else {
                                        self.code_input = txt.trim().to_string();
                                        self.pending_psk = None;
                                    }
                                }
                            }
                        }

                        let clean = normalize_session_code(&self.code_input);
                        let valid = is_valid_session_code(&clean);
                        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));

                        ui.add_enabled_ui(valid, |ui| {
                            if primary_btn(ui, "Connect to Technician", INDIGO).clicked()
                                || (valid && enter)
                            {
                                let _ = cmd_tx.send(UiCommand::Connect {
                                    code: clean,
                                    psk: self.pending_psk.clone(),
                                    auto_accept: false,
                                    server_override: None,
                                });
                            }
                        });
                    });

                    ui.add_space(10.0);
                    ui.label(
                        RichText::new("End-to-end encrypted. You will review and approve exact permissions before anything is shared.")
                            .size(12.5)
                            .color(TEXT_MUTED),
                    );
                });

                ui.add_space(14.0);

                // Unattended Access Card
                card_frame(ui, BG_CARD, BORDER_SUBTLE, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Unattended Access")
                                .font(FontId::proportional(16.5))
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            let (status_lbl, dot_col, bg, fg) = if snap.service_busy {
                                ("Configuring Service...", SKY, Color32::from_rgb(30, 58, 138), SKY)
                            } else if is_service_supported()
                                && matches!(
                                    snap.service_state,
                                    ServiceInstallState::Running | ServiceInstallState::Starting
                                )
                            {
                                if snap.unattended_online {
                                    ("Service Active · Pre-Login & UAC", EMERALD, EMERALD_SOFT, EMERALD_TEXT)
                                } else {
                                    ("Service Connecting...", SKY, Color32::from_rgb(30, 41, 90), SKY)
                                }
                            } else if is_service_supported()
                                && matches!(
                                    snap.service_state,
                                    ServiceInstallState::Stopped | ServiceInstallState::Stopping
                                )
                            {
                                ("Service Stopped", AMBER, AMBER_SOFT, AMBER_TEXT)
                            } else if snap.unattended_online {
                                ("Online & Standby", EMERALD, EMERALD_SOFT, EMERALD_TEXT)
                            } else if snap.config.unattended_enabled {
                                ("Connecting...", AMBER, AMBER_SOFT, AMBER_TEXT)
                            } else {
                                ("Standby Off", TEXT_MUTED, BG_CONTROL, TEXT_MUTED)
                            };
                            status_badge(ui, status_lbl, dot_col, bg, fg);
                        });
                    });
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new("Let your authorized technician connect to this computer when you are away.")
                            .size(13.0)
                            .color(TEXT_MUTED),
                    );
                    ui.add_space(12.0);

                    ui.columns(2, |cols| {
                        card_frame(&mut cols[0], BG_INSET, BORDER_SUBTLE, |ui| {
                            ui.label(RichText::new("This Computer's ID").size(12.5).color(TEXT_MUTED));
                            ui.add_space(4.0);
                            let fmt_id = format_device_id(&snap.config.device_id);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(&fmt_id)
                                        .font(FontId::monospace(16.5))
                                        .strong()
                                        .color(TEXT_PRIMARY),
                                );
                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    if secondary_btn(ui, "Copy ID").clicked() {
                                        if let Ok(mut cb) = arboard::Clipboard::new() {
                                            let _ = cb.set_text(fmt_id);
                                        }
                                        self.set_toast("Device ID copied");
                                    }
                                });
                            });
                        });

                        card_frame(&mut cols[1], BG_INSET, BORDER_SUBTLE, |ui| {
                            ui.label(RichText::new("Access Passcode").size(12.5).color(TEXT_MUTED));
                            ui.add_space(4.0);
                            let pass_disp = if self.show_passcode {
                                snap.config.passcode.clone()
                            } else {
                                "••••••••".to_string()
                            };
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(pass_disp)
                                        .font(FontId::monospace(16.5))
                                        .strong()
                                        .color(TEXT_PRIMARY),
                                );
                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    if secondary_btn(ui, "Rotate").clicked() {
                                        let _ = cmd_tx.send(UiCommand::RotatePasscode);
                                        self.set_toast("New passcode ready");
                                    }
                                    if secondary_btn(ui, "Copy").clicked() {
                                        if let Ok(mut cb) = arboard::Clipboard::new() {
                                            let _ = cb.set_text(snap.config.passcode.clone());
                                        }
                                        self.set_toast("Passcode copied");
                                    }
                                    if secondary_btn(ui, if self.show_passcode { "Hide" } else { "Show" }).clicked() {
                                        self.show_passcode = !self.show_passcode;
                                    }
                                });
                            });
                        });
                    });

                    ui.add_space(10.0);
                    if is_service_supported() {
                        let svc_installed = !matches!(
                            snap.service_state,
                            ServiceInstallState::NotInstalled | ServiceInstallState::Unavailable
                        );
                        if svc_installed || snap.can_elevate {
                            let mut svc_checked = svc_installed;
                            ui.horizontal(|ui| {
                                let resp = ui.add_enabled(
                                    !snap.service_busy,
                                    egui::Checkbox::new(
                                        &mut svc_checked,
                                        "Enable Unattended Access (Windows System Service — Pre-Login & UAC)",
                                    ),
                                );
                                if resp.changed() {
                                    if svc_checked {
                                        let _ = cmd_tx.send(UiCommand::InstallWindowsService);
                                    } else {
                                        let _ = cmd_tx.send(UiCommand::UninstallWindowsService);
                                    }
                                }
                                if snap.service_busy {
                                    ui.spinner();
                                    ui.label(
                                        RichText::new("Waiting for UAC...")
                                            .size(12.0)
                                            .color(SKY),
                                    );
                                } else if matches!(
                                    snap.service_state,
                                    ServiceInstallState::Stopped | ServiceInstallState::Stopping
                                ) {
                                    if secondary_btn(ui, "Start / Repair Service").clicked() {
                                        let _ = cmd_tx.send(UiCommand::InstallWindowsService);
                                    }
                                }
                            });
                            ui.add_space(3.0);
                            let hint = if svc_installed {
                                "DeskBridgeService (LocalSystem) is registered for pre-login, lock screen, UAC prompts, and Ctrl+Alt+Del."
                            } else {
                                "Prompts Windows Administrator (UAC) approval to register DeskBridgeService so technicians can connect before login and control UAC prompts."
                            };
                            ui.add(
                                egui::Label::new(RichText::new(hint).size(11.5).color(TEXT_MUTED))
                                    .wrap(),
                            );
                        } else {
                            card_frame(ui, BG_INSET, AMBER, |ui| {
                                ui.horizontal(|ui| {
                                    badge(ui, "Standard Windows User", AMBER_SOFT, AMBER_TEXT);
                                });
                                ui.add_space(4.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new("This Windows account does not have Administrator rights, so DeskBridge cannot install the Windows System Service automatically. Remote support and user sign-in standby work normally — you will simply click Yes/No on any Windows UAC prompts locally.")
                                            .size(11.5)
                                            .color(TEXT_SECONDARY),
                                    )
                                    .wrap(),
                                );
                            });
                            ui.add_space(6.0);
                            let mut enabled = snap.config.unattended_enabled;
                            if ui
                                .checkbox(
                                    &mut enabled,
                                    "Enable Unattended Access & Start DeskBridge when I sign in (No Admin required)",
                                )
                                .changed()
                            {
                                let _ = cmd_tx.send(UiCommand::UpdateConfig(ConfigPatch {
                                    unattended_enabled: Some(enabled),
                                    ..Default::default()
                                }));
                            }
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.add_enabled_ui(!snap.service_busy, |ui| {
                                    if secondary_btn(
                                        ui,
                                        "Install System Service (Requires Admin Login)...",
                                    )
                                    .clicked()
                                    {
                                        let _ = cmd_tx.send(UiCommand::InstallWindowsService);
                                    }
                                });
                                if snap.service_busy {
                                    ui.spinner();
                                    ui.label(
                                        RichText::new("Waiting for Admin UAC...")
                                            .size(12.0)
                                            .color(SKY),
                                    );
                                }
                            });
                        }
                    } else {
                        let mut enabled = snap.config.unattended_enabled;
                        let label = if can_start_at_login() {
                            "Enable Unattended Access & Start DeskBridge when I sign in"
                        } else {
                            "Enable Unattended Access while DeskBridge is open"
                        };
                        if ui.checkbox(&mut enabled, label).changed() {
                            let _ = cmd_tx.send(UiCommand::UpdateConfig(ConfigPatch {
                                unattended_enabled: Some(enabled),
                                ..Default::default()
                            }));
                        }
                        if cfg!(target_os = "windows") && !can_start_at_login() {
                            ui.add_space(3.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new("Microsoft Store (MSIX) builds run in user mode only. Use the standard Windows Installer for pre-login Windows Service mode.")
                                        .size(11.5)
                                        .color(TEXT_MUTED),
                                )
                                .wrap(),
                            );
                        }
                    }
                });
            }

            SessionPhase::Connecting => {
                if snap.e2ee_mismatch.is_some() {
                    card_frame(ui, AMBER_SOFT, AMBER, |ui| {
                        ui.horizontal(|ui| {
                            badge(ui, "DB-3001", BG_INSET, AMBER_TEXT);
                            ui.label(
                                RichText::new(format!(
                                    "Security Key Sync Needed ({})",
                                    format_session_code(&snap.active_code)
                                ))
                                .font(FontId::proportional(16.5))
                                .strong()
                                .color(TEXT_PRIMARY),
                            );
                        });
                        ui.add_space(8.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new("Your invite link security key did not match the technician's current session. Click Reconnect to verify a fresh shared code safely.")
                                    .color(TEXT_SECONDARY),
                            )
                            .wrap(),
                        );
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            if primary_btn(ui, "Reconnect Automatically", EMERALD).clicked() {
                                let _ = cmd_tx.send(UiCommand::RenegotiateSasOnly);
                            }
                            if secondary_btn(ui, "Cancel Connection").clicked() {
                                let _ = cmd_tx.send(UiCommand::Disconnect {
                                    notify_peer: true,
                                    reason: "Cancelled by Guest".into(),
                                });
                            }
                        });
                    });
                } else {
                    card_frame(ui, BG_CARD, BORDER_SUBTLE, |ui| {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(format!(
                                    "Connecting to Support Session {}...",
                                    format_session_code(&snap.active_code)
                                ))
                                .font(FontId::proportional(16.5))
                                .strong()
                                .color(TEXT_PRIMARY),
                            );
                        });
                        ui.add_space(12.0);
                        let step = if snap.e2ee_verified.is_some() || snap.e2ee_confirmed {
                            3
                        } else if snap.technician.is_some() {
                            2
                        } else {
                            1
                        };
                        ui.horizontal(|ui| {
                            step_pill(ui, 1, "Reach Server", step >= 1, step > 1);
                            ui.label(RichText::new("->").color(TEXT_MUTED));
                            step_pill(ui, 2, "Encrypt Channel", step >= 2, step > 2);
                            ui.label(RichText::new("->").color(TEXT_MUTED));
                            step_pill(ui, 3, "Approve Access", step >= 3, false);
                        });
                        ui.add_space(14.0);
                        if secondary_btn(ui, "Cancel Connection").clicked() {
                            let _ = cmd_tx.send(UiCommand::Disconnect {
                                notify_peer: true,
                                reason: "Cancelled by Guest".into(),
                            });
                        }
                    });
                }
            }

            SessionPhase::Consent => {
                card_frame(ui, BG_CARD, INDIGO, |ui| {
                    ui.label(
                        RichText::new("Approve Support Request")
                            .font(FontId::proportional(18.5))
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    if let Some(tech) = &snap.technician {
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(format!("Technician: {}  ({})", tech.name, tech.email))
                                .size(14.5)
                                .color(TEXT_SECONDARY),
                        );
                    }
                    ui.add_space(12.0);

                    if snap.e2ee_mismatch.is_some() {
                        card_frame(ui, RED_SOFT, RED, |ui| {
                            ui.label(
                                RichText::new("Connection sync needed (DB-3001) before approving.")
                                    .color(RED_TEXT),
                            );
                            ui.add_space(8.0);
                            if primary_btn(ui, "Reconnect", AMBER).clicked() {
                                let _ = cmd_tx.send(UiCommand::RenegotiateSasOnly);
                            }
                        });
                    } else if let Some(ver) = &snap.e2ee_verified {
                        card_frame(ui, Color32::from_rgb(6, 40, 34), EMERALD, |ui| {
                            ui.horizontal(|ui| {
                                badge(ui, "End-to-End Encrypted", EMERALD_SOFT, EMERALD_TEXT);
                                ui.label(
                                    RichText::new("Security verification code")
                                        .size(12.5)
                                        .color(TEXT_MUTED),
                                );
                            });
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(&ver.sas_code)
                                        .font(FontId::monospace(21.0))
                                        .strong()
                                        .color(EMERALD_TEXT),
                                );
                                ui.add_space(14.0);
                                ui.label(
                                    RichText::new(ver.sas_labels.join("  •  "))
                                        .font(FontId::proportional(14.0))
                                        .color(TEXT_PRIMARY),
                                );
                            });
                        });
                    }

                    ui.add_space(12.0);
                    ui.label(
                        RichText::new("Choose what this technician may access")
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(6.0);
                    render_permission_checkboxes(ui, &mut self.consent_perms);
                    ui.add_space(10.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new("Approving records a signed non-repudiation consent proof under DeskBridge Terms & Liability Release (session content stays strictly E2EE).")
                                .size(11.5)
                                .color(TEXT_MUTED),
                        )
                        .wrap(),
                    );
                    ui.add_space(4.0);
                    if secondary_btn(ui, "View Terms & Privacy").clicked() {
                        self.show_legal_viewer = true;
                    }
                    ui.add_space(10.0);

                    ui.horizontal(|ui| {
                        let ready = snap.e2ee_confirmed && snap.e2ee_mismatch.is_none();
                        ui.add_enabled_ui(ready, |ui| {
                            if primary_btn(ui, "Allow Support", EMERALD).clicked() {
                                let _ = cmd_tx.send(UiCommand::AcceptConsent {
                                    permissions: self.consent_perms.clone(),
                                });
                            }
                        });
                        if primary_btn(ui, "Decline", RED).clicked() {
                            let _ = cmd_tx.send(UiCommand::DeclineConsent);
                        }
                    });
                });
            }

            SessionPhase::Active | SessionPhase::Paused => {
                let paused = snap.phase == SessionPhase::Paused;
                card_frame(
                    ui,
                    if paused { AMBER_SOFT } else { BG_CARD },
                    if paused { AMBER } else { EMERALD },
                    |ui| {
                        ui.horizontal(|ui| {
                            status_badge(
                                ui,
                                if paused { "PAUSED" } else { "SESSION ACTIVE" },
                                if paused { AMBER } else { EMERALD },
                                if paused { BG_INSET } else { EMERALD_SOFT },
                                if paused { AMBER_TEXT } else { EMERALD_TEXT },
                            );
                            ui.label(
                                RichText::new(format!(
                                    "{} · Code {}",
                                    snap.technician
                                        .as_ref()
                                        .map(|t| t.name.as_str())
                                        .unwrap_or("Technician"),
                                    format_session_code(&snap.active_code)
                                ))
                                .strong()
                                .color(TEXT_PRIMARY),
                            );
                            let (t_fill, t_fg) = match snap.transport_path {
                                crate::p2p::TransportPath::DirectP2p => (EMERALD_SOFT, EMERALD_TEXT),
                                crate::p2p::TransportPath::TurnRelay => (
                                    Color32::from_rgb(14, 74, 110),
                                    Color32::from_rgb(165, 243, 252),
                                ),
                                crate::p2p::TransportPath::CloudflareRelay => (BG_INSET, TEXT_SECONDARY),
                            };
                            badge(ui, snap.transport_path.label(), t_fill, t_fg);
                            if snap.recording_by_tech {
                                badge(ui, "RECORDING", RED_SOFT, RED_TEXT);
                            }
                            if snap.annotation_active {
                                badge(
                                    ui,
                                    "ANNOTATING",
                                    Color32::from_rgb(30, 58, 138),
                                    Color32::from_rgb(191, 219, 254),
                                );
                            }
                            if snap.input_locked {
                                badge(ui, "INPUT LOCKED", AMBER_SOFT, AMBER_TEXT);
                            }
                            if cfg!(target_os = "windows") {
                                if snap.can_interact_with_uac() {
                                    badge(ui, "UAC SECURE DESKTOP: ON", EMERALD_SOFT, EMERALD_TEXT);
                                } else if !snap.can_elevate {
                                    badge(ui, "STANDARD USER MODE", AMBER_SOFT, AMBER_TEXT);
                                } else {
                                    badge(ui, "USER MODE (NO UAC CONTROL)", BG_INSET, TEXT_MUTED);
                                }
                            }

                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                if primary_btn(ui, "End Session", RED).clicked() {
                                    let _ = cmd_tx.send(UiCommand::Disconnect {
                                        notify_peer: true,
                                        reason: "Ended by Guest".into(),
                                    });
                                }
                                if secondary_btn(ui, if paused { "Resume" } else { "Pause" }).clicked() {
                                    let _ = cmd_tx.send(UiCommand::TogglePause);
                                }
                            });
                        });
                        if paused {
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new("Screen sharing and remote control are paused. Click Resume whenever you are ready to continue.")
                                    .size(13.0)
                                    .color(AMBER_TEXT),
                            );
                        } else if cfg!(target_os = "windows") && !snap.can_interact_with_uac() {
                            ui.add_space(6.0);
                            let uac_hint = if !snap.can_elevate {
                                "Running as a Standard Windows user — if Windows shows a UAC permission prompt, approve or decline it directly on your screen."
                            } else {
                                "Running in user mode — if Windows shows a UAC prompt, click it locally or let your technician request a one-time System Service upgrade."
                            };
                            ui.add(
                                egui::Label::new(
                                    RichText::new(uac_hint).size(12.0).color(TEXT_MUTED),
                                )
                                .wrap(),
                            );
                        }
                    },
                );

                ui.add_space(12.0);
                card_frame(ui, BG_CARD, BORDER_SUBTLE, |ui| {
                    ui.label(RichText::new("Live Permissions").strong().color(TEXT_PRIMARY));
                    ui.add_space(6.0);
                    let mut live_perms = snap.permissions.clone();
                    if render_permission_checkboxes(ui, &mut live_perms) {
                        let _ = cmd_tx.send(UiCommand::UpdatePermissions(live_perms));
                    }
                });

                ui.add_space(12.0);
                ui.columns(2, |cols| {
                    let (_, sent_chat) = render_encrypted_chat_card(
                        &mut cols[0],
                        &snap.chat_messages,
                        &mut self.chat_draft,
                    );
                    if let Some(txt) = sent_chat {
                        let _ = cmd_tx.send(UiCommand::SendChat(txt));
                    }

                    let (_, copy_log) = render_activity_log_card(&mut cols[1], &snap.activity_log);
                    if copy_log {
                        if let Ok(mut cb) = arboard::Clipboard::new() {
                            let _ = cb.set_text(snap.activity_log.join("\n"));
                        }
                        self.set_toast("Log copied");
                    }
                });
            }
        }
    }
}

pub fn render_hud_ui(
    ui: &mut egui::Ui,
    shared: &Arc<Mutex<SharedState>>,
    cmd_tx: &mpsc::UnboundedSender<UiCommand>,
) -> Option<UiSideEffect> {
    let snap = shared.lock().expect("state lock").clone();
    let paused = snap.phase == SessionPhase::Paused;
    let mut side_effect = None;

    egui::CentralPanel::default()
        .frame(
            egui::Frame::NONE
                .fill(BG_CARD)
                .stroke(Stroke::new(1.5_f32, if paused { AMBER } else { EMERALD }))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(egui::Margin::symmetric(12, 8)),
        )
        .show_inside(ui, |ui| {
            ui.horizontal_centered(|ui| {
                let (grip_rect, drag_resp) =
                    ui.allocate_exact_size(Vec2::new(14.0, 24.0), egui::Sense::click_and_drag());
                paint_drag_grip(ui, grip_rect, TEXT_MUTED);
                if drag_resp.drag_started_by(egui::PointerButton::Primary) {
                    side_effect = Some(UiSideEffect::DragHud);
                }

                let (dot_rect, _) =
                    ui.allocate_exact_size(Vec2::new(10.0, 10.0), egui::Sense::hover());
                paint_status_dot(
                    ui,
                    dot_rect.center(),
                    4.0,
                    if paused { AMBER } else { EMERALD },
                    !paused,
                );

                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if hud_btn(ui, "End", RED, TEXT_PRIMARY).clicked() {
                        let _ = cmd_tx.send(UiCommand::Disconnect {
                            notify_peer: true,
                            reason: "Disconnected by Guest from HUD".into(),
                        });
                    }
                    if hud_btn(ui, "Open", BG_CONTROL, TEXT_PRIMARY).clicked() {
                        side_effect = Some(UiSideEffect::FocusMain);
                    }
                    if hud_btn(ui, if paused { "Resume" } else { "Pause" }, BG_CONTROL, TEXT_PRIMARY).clicked() {
                        let _ = cmd_tx.send(UiCommand::TogglePause);
                    }

                    if snap.input_locked {
                        badge(ui, "LOCK", AMBER_SOFT, AMBER_TEXT);
                    }
                    if snap.recording_by_tech {
                        badge(ui, "REC", RED_SOFT, RED_TEXT);
                    }
                    if snap.annotation_active {
                        badge(
                            ui,
                            "DRAW",
                            Color32::from_rgb(30, 58, 138),
                            Color32::from_rgb(191, 219, 254),
                        );
                    }

                    let tech = snap
                        .technician
                        .as_ref()
                        .map(|t| t.name.as_str())
                        .unwrap_or("Tech");
                    let code_disp = format_session_code(&snap.active_code);
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("{tech} · {code_disp}"))
                                .strong()
                                .size(13.0)
                                .color(TEXT_PRIMARY),
                        )
                        .truncate(),
                    );
                });
            });
        });

    side_effect
}

fn render_permission_checkboxes(ui: &mut egui::Ui, p: &mut SessionPermissions) -> bool {
    let mut changed = false;
    ui.columns(2, |cols| {
        changed |= permission_item(
            &mut cols[0],
            &mut p.view_screen,
            "View Screen",
            "See your displays in real time",
        );
        changed |= permission_item(
            &mut cols[1],
            &mut p.remote_control,
            "Remote Control",
            "Move mouse and type keys",
        );
        changed |= permission_item(
            &mut cols[0],
            &mut p.file_transfer,
            "File Transfer",
            "Send or receive support files",
        );
        changed |= permission_item(
            &mut cols[1],
            &mut p.clipboard,
            "Clipboard Sync",
            "Copy and paste text together",
        );
        changed |= permission_item(
            &mut cols[0],
            &mut p.annotations,
            "Annotations",
            "Highlight items on screen",
        );
        changed |= permission_item(
            &mut cols[1],
            &mut p.remote_terminal,
            "Remote Terminal",
            "Run diagnostic commands & backups",
        );
    });
    changed
}

fn permission_item(ui: &mut egui::Ui, value: &mut bool, label: &str, hint: &str) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        changed |= ui.checkbox(value, RichText::new(label).strong()).changed();
        ui.label(RichText::new(hint).size(12.0).color(TEXT_MUTED));
    });
    ui.add_space(2.0);
    changed
}

fn render_encrypted_chat_card(
    ui: &mut egui::Ui,
    messages: &[ChatMessage],
    draft: &mut String,
) -> (egui::Response, Option<String>) {
    let mut sent = None;
    let resp = card_frame(ui, BG_CARD, BORDER_SUBTLE, |ui| {
        let chat_w = ui.available_width().max(40.0);
        ui.set_max_width(chat_w);
        ui.label(RichText::new("Encrypted Chat").strong().color(TEXT_PRIMARY));
        ui.add_space(6.0);
        egui::ScrollArea::vertical()
            .id_salt("chat_scroll")
            .max_width(chat_w)
            .max_height(175.0)
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                let text_w = (ui.available_width() - 4.0).max(40.0);
                ui.set_max_width(text_w);
                if messages.is_empty() {
                    ui.label(RichText::new("No messages yet.").color(TEXT_MUTED));
                }
                for m in messages {
                    let is_guest = m.sender == "guest";
                    card_frame(
                        ui,
                        if is_guest {
                            Color32::from_rgb(30, 41, 75)
                        } else {
                            BG_INSET
                        },
                        BORDER_SUBTLE,
                        |ui| {
                            let msg_w = ui.available_width().max(40.0);
                            ui.set_max_width(msg_w);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!(
                                        "{}: {}",
                                        if is_guest { "You" } else { &m.sender_name },
                                        m.text
                                    ))
                                    .color(if is_guest {
                                        Color32::from_rgb(199, 210, 254)
                                    } else {
                                        TEXT_PRIMARY
                                    }),
                                )
                                .wrap_mode(egui::TextWrapMode::Wrap),
                            );
                        },
                    );
                    ui.add_space(4.0);
                }
            });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let resp = ui.add(
                egui::TextEdit::singleline(draft)
                    .desired_width((ui.available_width() - 78.0).max(80.0))
                    .hint_text("Message technician..."),
            );
            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (secondary_btn(ui, "Send").clicked() || enter) && !draft.trim().is_empty() {
                sent = Some(std::mem::take(draft));
            }
        });
    });
    (resp, sent)
}

fn render_activity_log_card(ui: &mut egui::Ui, lines: &[String]) -> (egui::Response, bool) {
    let mut copy_clicked = false;
    let resp = card_frame(ui, BG_CARD, BORDER_SUBTLE, |ui| {
        let inner_w = ui.available_width().max(40.0);
        ui.set_max_width(inner_w);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Activity Log").strong().color(TEXT_PRIMARY));
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if secondary_btn(ui, "Copy Log").clicked() {
                    copy_clicked = true;
                }
            });
        });
        ui.add_space(6.0);
        egui::ScrollArea::vertical()
            .id_salt("log_scroll")
            .max_width(inner_w)
            .max_height(210.0)
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                let text_w = (ui.available_width() - 4.0).max(40.0);
                ui.set_max_width(text_w);
                for line in lines {
                    ui.add(
                        egui::Label::new(
                            RichText::new(line)
                                .font(FontId::monospace(12.0))
                                .color(TEXT_MUTED),
                        )
                        .wrap_mode(egui::TextWrapMode::Wrap),
                    );
                }
            });
    });
    (resp, copy_clicked)
}

pub(crate) fn card_frame(
    ui: &mut egui::Ui,
    fill: Color32,
    border: Color32,
    content: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    egui::Frame::NONE
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            let inner_w = ui.available_width();
            if inner_w.is_finite() {
                ui.set_min_width(inner_w.max(0.0));
            }
            content(ui);
        })
        .response
}

pub(crate) fn badge(ui: &mut egui::Ui, text: &str, fill: Color32, fg: Color32) {
    egui::Frame::NONE
        .fill(fill)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(8, 4))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(12.0).strong().color(fg));
        });
}

pub(crate) fn status_badge(ui: &mut egui::Ui, text: &str, dot: Color32, fill: Color32, fg: Color32) {
    let rtl = ui.layout().main_dir() == egui::Direction::RightToLeft;
    egui::Frame::NONE
        .fill(fill)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(8, 4))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if rtl {
                    ui.label(RichText::new(text).size(12.0).strong().color(fg));
                    let (dot_rect, _) =
                        ui.allocate_exact_size(Vec2::new(8.0, 12.0), egui::Sense::hover());
                    paint_status_dot(ui, dot_rect.center(), 3.5, dot, false);
                } else {
                    let (dot_rect, _) =
                        ui.allocate_exact_size(Vec2::new(8.0, 12.0), egui::Sense::hover());
                    paint_status_dot(ui, dot_rect.center(), 3.5, dot, false);
                    ui.label(RichText::new(text).size(12.0).strong().color(fg));
                }
            });
        });
}

pub(crate) fn step_pill(ui: &mut egui::Ui, num: u8, label: &str, active: bool, done: bool) {
    let (bg, border, fg) = if done {
        (EMERALD_SOFT, EMERALD, EMERALD_TEXT)
    } else if active {
        (Color32::from_rgb(30, 41, 90), INDIGO, TEXT_PRIMARY)
    } else {
        (BG_INSET, BORDER_SUBTLE, TEXT_MUTED)
    };
    egui::Frame::NONE
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(10, 5))
        .show(ui, |ui| {
            ui.label(RichText::new(format!("{num}. {label}")).size(12.5).strong().color(fg));
        });
}

pub(crate) fn primary_btn(ui: &mut egui::Ui, label: &str, color: Color32) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(label).size(13.5).strong().color(TEXT_PRIMARY))
            .fill(color)
            .corner_radius(CornerRadius::same(8))
            .min_size(Vec2::new(0.0, 38.0)),
    )
}

pub(crate) fn secondary_btn(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(label).size(13.0).color(TEXT_PRIMARY))
            .fill(BG_CONTROL)
            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(8))
            .min_size(Vec2::new(0.0, 32.0)),
    )
}

fn settings_btn(ui: &mut egui::Ui, active: bool) -> egui::Response {
    let fill = if active {
        Color32::from_rgb(30, 58, 138)
    } else {
        BG_CONTROL
    };
    let border = if active { SKY } else { BORDER_SUBTLE };
    ui.add(
        egui::Button::new(RichText::new("Settings").size(13.0).color(TEXT_PRIMARY))
            .fill(fill)
            .stroke(Stroke::new(1.0_f32, border))
            .corner_radius(CornerRadius::same(8))
            .min_size(Vec2::new(0.0, 32.0)),
    )
}

fn paint_gear_icon(ui: &egui::Ui, center: Pos2, radius: f32, color: Color32) {
    let p = ui.painter();
    p.circle_stroke(center, radius * 0.65, Stroke::new(1.8_f32, color));
    p.circle_stroke(center, radius * 0.28, Stroke::new(1.5_f32, color));
    for i in 0..8 {
        let ang = (i as f32) * std::f32::consts::FRAC_PI_4;
        let inner = Pos2::new(center.x + ang.cos() * (radius * 0.72), center.y + ang.sin() * (radius * 0.72));
        let outer = Pos2::new(center.x + ang.cos() * radius, center.y + ang.sin() * radius);
        p.line_segment([inner, outer], Stroke::new(2.0_f32, color));
    }
}

fn hud_btn(ui: &mut egui::Ui, label: &str, fill: Color32, fg: Color32) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(label).size(12.5).strong().color(fg))
            .fill(fill)
            .corner_radius(CornerRadius::same(7))
            .min_size(Vec2::new(0.0, 30.0)),
    )
}

fn paint_brand_shield(ui: &egui::Ui, rect: Rect) {
    let p = ui.painter();
    let cx = rect.center().x;
    let t = rect.top() + 2.0;
    let b = rect.bottom() - 2.0;
    let l = rect.left() + 3.0;
    let r = rect.right() - 3.0;
    let pts = vec![
        Pos2::new(cx, t),
        Pos2::new(r, t + 4.5),
        Pos2::new(r - 1.0, (t + b) * 0.56),
        Pos2::new(cx, b),
        Pos2::new(l + 1.0, (t + b) * 0.56),
        Pos2::new(l, t + 4.5),
    ];
    p.add(egui::Shape::convex_polygon(
        pts,
        Color32::from_rgba_unmultiplied(99, 102, 241, 45),
        Stroke::new(1.6_f32, SKY),
    ));
    let mid_y = rect.center().y + 1.0;
    p.line_segment(
        [Pos2::new(cx - 4.5, mid_y), Pos2::new(cx - 1.0, mid_y + 3.5)],
        Stroke::new(1.8_f32, EMERALD_TEXT),
    );
    p.line_segment(
        [Pos2::new(cx - 1.0, mid_y + 3.5), Pos2::new(cx + 5.0, mid_y - 3.5)],
        Stroke::new(1.8_f32, EMERALD_TEXT),
    );
}

fn paint_status_dot(ui: &egui::Ui, center: Pos2, radius: f32, color: Color32, glowing: bool) {
    let p = ui.painter();
    if glowing {
        p.circle_filled(
            center,
            radius + 2.5,
            Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 65),
        );
    }
    p.circle_filled(center, radius, color);
}

fn paint_alert_icon(ui: &egui::Ui, center: Pos2, radius: f32, color: Color32) {
    let p = ui.painter();
    p.circle(
        center,
        radius,
        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 40),
        Stroke::new(1.8_f32, color),
    );
    p.line_segment(
        [Pos2::new(center.x, center.y - 6.0), Pos2::new(center.x, center.y + 1.5)],
        Stroke::new(2.2_f32, color),
    );
    p.circle_filled(Pos2::new(center.x, center.y + 5.5), 1.4, color);
}

fn paint_drag_grip(ui: &egui::Ui, rect: Rect, color: Color32) {
    let p = ui.painter();
    let cx = rect.center().x;
    let cy = rect.center().y;
    for row in [-1.0_f32, 0.0, 1.0] {
        for col in [-1.0_f32, 1.0] {
            p.circle_filled(Pos2::new(cx + col * 2.5, cy + row * 4.5), 1.3, color);
        }
    }
}

fn open_source_location(server_url: &str) {
    if let Ok(exe) = std::env::current_exe() {
        // Inside macOS DeskBridge.app/Contents/MacOS/DeskBridge -> ../Resources/source
        if let Some(res_src) = exe
            .parent()
            .and_then(|p| p.parent())
            .map(|p| p.join("Resources").join("source"))
        {
            if res_src.exists() {
                let _ = open::that(res_src);
                return;
            }
        }
    }
    let url = format!("{}/security", server_url.trim_end_matches('/'));
    let _ = open::that(url);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activity_log_card_wraps_long_lines_within_column_bounds() {
        let ctx = egui::Context::default();
        configure_theme(&ctx);

        let long_path = format!(
            "[12:34:56] Saved file: C:\\Users\\kabron\\Documents\\VeryLongDirectoryName\\{}",
            "sub_folder_segment_".repeat(12)
        );
        let long_cmd = format!(
            "[12:35:01] Remote command: powershell -NoProfile -Command \"Get-ChildItem {}\"",
            "very_long_argument_token_".repeat(10)
        );
        let lines = vec![long_path, long_cmd];

        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(840.0, 640.0),
            )),
            ..Default::default()
        };

        let mut col_right = 0.0_f32;
        let mut card_rect = egui::Rect::NOTHING;

        for _ in 0..2 {
            let _ = ctx.run_ui(raw_input.clone(), |ui| {
                egui::CentralPanel::default().show_inside(ui, |ui| {
                    ui.columns(2, |cols| {
                        let _ = &cols[0];
                        col_right = cols[1].max_rect().right();
                        let (resp, _) = render_activity_log_card(&mut cols[1], &lines);
                        card_rect = resp.rect;
                    });
                });
            });
        }

        assert!(
            card_rect.right() <= col_right + 1.0,
            "Activity Log card right edge ({}) spilled past column right edge ({})",
            card_rect.right(),
            col_right
        );
        assert!(
            card_rect.height() > 60.0,
            "Expected wrapped long log lines to expand card vertically, got height {}",
            card_rect.height()
        );
    }

    #[test]
    fn encrypted_chat_card_wraps_long_messages_within_column_bounds() {
        let ctx = egui::Context::default();
        configure_theme(&ctx);

        let messages = vec![
            ChatMessage {
                id: "m1".to_string(),
                sender: "guest".to_string(),
                sender_name: "Guest".to_string(),
                text: format!(
                    "https://support.kabronkline.com/join/ABCDEF?token={}",
                    "long_unbroken_url_segment_".repeat(10)
                ),
                timestamp: 1,
            },
            ChatMessage {
                id: "m2".to_string(),
                sender: "technician".to_string(),
                sender_name: "Technician".to_string(),
                text: format!(
                    "Diagnostic bundle token: {}",
                    "diag_trace_payload_chunk_".repeat(10)
                ),
                timestamp: 2,
            },
        ];

        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(840.0, 640.0),
            )),
            ..Default::default()
        };

        let mut col_right = 0.0_f32;
        let mut card_rect = egui::Rect::NOTHING;
        let mut draft = String::new();

        for _ in 0..2 {
            let _ = ctx.run_ui(raw_input.clone(), |ui| {
                egui::CentralPanel::default().show_inside(ui, |ui| {
                    ui.columns(2, |cols| {
                        col_right = cols[0].max_rect().right();
                        let (resp, _) =
                            render_encrypted_chat_card(&mut cols[0], &messages, &mut draft);
                        card_rect = resp.rect;
                        let _ = &cols[1];
                    });
                });
            });
        }

        assert!(
            card_rect.right() <= col_right + 1.0,
            "Encrypted Chat card right edge ({}) spilled past column right edge ({})",
            card_rect.right(),
            col_right
        );
        assert!(
            card_rect.height() > 120.0,
            "Expected wrapped chat messages to expand card vertically, got height {}",
            card_rect.height()
        );
    }

    #[test]
    fn transparent_central_panel_preserves_preblitted_video_pixels() {
        let ctx = egui::Context::default();
        configure_theme(&ctx);
        let mut renderer = EguiSoftwareRender::new(ColorFieldOrder::Bgra);
        let w = 320usize;
        let h = 240usize;
        let mut bgra = vec![[12u8, 6, 3, 255]; w * h];
        // Blue-ish RGB [30, 80, 210] -> BGRA [210, 80, 30, 255]
        let src_rgba = vec![30u8, 80, 210, 255].repeat(80 * 60);

        let raw_input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(w as f32, h as f32))),
            ..Default::default()
        };
        let mut blit_req = None;
        let full_output = ctx.run_ui(raw_input, |ui| {
            egui::Panel::top("test_hdr")
                .frame(egui::Frame::NONE.fill(BG_CARD).inner_margin(egui::Margin::same(8)))
                .show_inside(ui, |ui| {
                    ui.label("Toolbar");
                });
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE.fill(Color32::TRANSPARENT))
                .show_inside(ui, |ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(200.0, 150.0), egui::Sense::hover());
                    blit_req = Some(DirectBlitRect {
                        dst_rect_logical: rect,
                        clip_rect_logical: ui.clip_rect(),
                        paused_dim: false,
                    });
                });
        });
        let req = blit_req.unwrap();
        blit_rgba_to_bgra(&src_rgba, 80, 60, &mut bgra, w, h, req, 1.0);
        let clipped = ctx.tessellate(full_output.shapes, full_output.pixels_per_point);
        let mut buf_ref = BufferMutRef::new(&mut bgra, w, h);
        renderer.render(&mut buf_ref, &clipped, &full_output.textures_delta, 1.0);

        // Center of CentralPanel video rect must still hold the pre-blitted BGR pixel [210, 80, 30, 255]
        let cx = req.dst_rect_logical.center().x as usize;
        let cy = req.dst_rect_logical.center().y as usize;
        assert_eq!(bgra[cy * w + cx], [210, 80, 30, 255]);
        // Top toolbar background must still be opaque BG_CARD (BGRA: [51, 28, 17, 255])
        assert_eq!(bgra[4 * w + 4], [BG_CARD.b(), BG_CARD.g(), BG_CARD.r(), 255]);
    }

    #[test]
    fn ui_model_defaults_to_guest_and_respects_saved_startup_tab() {
        let fresh = DesktopConfig {
            server_url: "https://support.kabronkline.com".to_string(),
            device_id: "123456789".to_string(),
            passcode: "ABCDEFGH".to_string(),
            unattended_enabled: false,
            technician_token: String::new(),
            preferences: DesktopPreferences::default(),
            legal_signing_key: String::new(),
            legal_consent: None,
            session_psks: HashMap::new(),
        };
        assert_eq!(UiModel::new(fresh.clone()).tab, ActiveTab::Guest);

        let mut tech_cfg = fresh;
        tech_cfg.preferences.general.startup_tab = "technician".to_string();
        assert_eq!(UiModel::new(tech_cfg).tab, ActiveTab::Technician);
    }
}
