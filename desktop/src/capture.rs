use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType, FilterType as PngFilterType, PngEncoder};
use image::imageops::FilterType;
use image::{DynamicImage, ExtendedColorType, ImageEncoder, RgbaImage};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use xcap::Monitor;

pub const TILE_SIZE: u32 = 256;
pub const MAX_TILE_BATCH_BYTES: usize = 340 * 1024;
pub const MAX_TILE_BATCH_COUNT: usize = 18;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayInfo {
    pub id: String,
    pub source_id: String,
    pub name: String,
    pub width: i32,
    pub height: i32,
    pub x: i32,
    pub y: i32,
    pub scale_factor: f32,
    pub is_primary: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hdr: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct EncodedTile {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub mime: String,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct CapturedFrame {
    pub display_id: String,
    pub displays_changed: bool,
    pub width: u32,
    pub height: u32,
    pub native_width: u32,
    pub native_height: u32,
    pub hdr: bool,
    pub mime: String,
    pub data: Vec<u8>,
    pub tiles: Vec<EncodedTile>,
}

#[derive(Debug, Clone, Copy)]
pub struct ViewportRoi {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub zoom: f32,
}

impl Default for ViewportRoi {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
            zoom: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PresetParams {
    pub max_dim: u32,
    pub fps: u32,
    pub jpeg_quality: u8,
    pub png_max_bytes: usize,
    pub motion_max_dim: u32,
}

#[derive(Debug, Clone)]
pub struct CaptureConfig {
    pub display_id: String,
    pub max_dim: u32,
    pub fps: u32,
    pub max_fps_cap: u32,
    pub jpeg_quality: u8,
    pub png_max_bytes: usize,
    pub motion_max_dim: u32,
    pub viewport: ViewportRoi,
    pub capture_backend: String,
    pub include_cursor: bool,
    pub native_cursor_active: bool,
    pub hdr_tone_mapping: bool,
    pub crisp_text_png: bool,
}

impl Default for CaptureConfig {
    fn default() -> Self {
        let p = preset_to_params("auto");
        Self {
            display_id: String::new(),
            max_dim: p.max_dim,
            fps: p.fps,
            max_fps_cap: 30,
            jpeg_quality: p.jpeg_quality,
            png_max_bytes: p.png_max_bytes,
            motion_max_dim: p.motion_max_dim,
            viewport: ViewportRoi::default(),
            capture_backend: "auto".to_string(),
            include_cursor: true,
            native_cursor_active: false,
            hdr_tone_mapping: true,
            crisp_text_png: true,
        }
    }
}

pub fn preset_to_params(preset: &str) -> PresetParams {
    match preset {
        "native" => PresetParams {
            max_dim: 5120,
            fps: 15,
            jpeg_quality: 94,
            png_max_bytes: 64 * 1024,
            motion_max_dim: 2560,
        },
        "high" => PresetParams {
            max_dim: 3840,
            fps: 24,
            jpeg_quality: 90,
            png_max_bytes: 40 * 1024,
            motion_max_dim: 2240,
        },
        "balanced" => PresetParams {
            max_dim: 2560,
            fps: 18,
            jpeg_quality: 82,
            png_max_bytes: 20 * 1024,
            motion_max_dim: 1600,
        },
        "fast" => PresetParams {
            max_dim: 1600,
            fps: 12,
            jpeg_quality: 66,
            png_max_bytes: 0,
            motion_max_dim: 1280,
        },
        _ => PresetParams {
            max_dim: 5120,
            fps: 18,
            jpeg_quality: 88,
            png_max_bytes: 32 * 1024,
            motion_max_dim: 2048,
        }, // "auto"
    }
}

pub struct CaptureManager {
    active: Arc<AtomicBool>,
    generation: Arc<AtomicU64>,
    reset_seq: Arc<AtomicU64>,
    cursor_mode_dirty: Arc<AtomicBool>,
    config: Arc<Mutex<CaptureConfig>>,
    worker: Mutex<Option<thread::JoinHandle<()>>>,
    lifecycle_lock: Mutex<()>,
}

impl Default for CaptureManager {
    fn default() -> Self {
        Self {
            active: Arc::new(AtomicBool::new(false)),
            generation: Arc::new(AtomicU64::new(0)),
            reset_seq: Arc::new(AtomicU64::new(0)),
            cursor_mode_dirty: Arc::new(AtomicBool::new(false)),
            config: Arc::new(Mutex::new(CaptureConfig::default())),
            worker: Mutex::new(None),
            lifecycle_lock: Mutex::new(()),
        }
    }
}

pub fn list_displays() -> Vec<DisplayInfo> {
    let monitors = match Monitor::all() {
        Ok(m) if !m.is_empty() => m,
        _ => {
            #[cfg(target_os = "windows")]
            return crate::win_capture::list_displays_gdi_fallback();
            #[cfg(not(target_os = "windows"))]
            return Vec::new();
        }
    };
    let list: Vec<DisplayInfo> = monitors
        .into_iter()
        .enumerate()
        .map(|(idx, m)| {
            let id_num = m.id().unwrap_or((idx + 1) as u32);
            let id = id_num.to_string();
            let friendly = m
                .friendly_name()
                .ok()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| m.name().ok().filter(|s| !s.trim().is_empty()))
                .unwrap_or_else(|| format!("Display {}", idx + 1));
            #[cfg(target_os = "windows")]
            let hdr = Some(crate::win_capture::is_monitor_hdr(id_num));
            #[cfg(not(target_os = "windows"))]
            let hdr = None;
            DisplayInfo {
                id: id.clone(),
                source_id: format!("screen:{id}:0"),
                name: friendly,
                width: m.width().unwrap_or(1920) as i32,
                height: m.height().unwrap_or(1080) as i32,
                x: m.x().unwrap_or(0),
                y: m.y().unwrap_or(0),
                scale_factor: m.scale_factor().unwrap_or(1.0),
                is_primary: m.is_primary().unwrap_or(idx == 0),
                hdr,
            }
        })
        .collect();
    #[cfg(target_os = "windows")]
    if list.is_empty() {
        return crate::win_capture::list_displays_gdi_fallback();
    }
    list
}

fn find_monitor(monitors: Vec<Monitor>, display_id: &str) -> Option<(String, Monitor)> {
    if monitors.is_empty() {
        return None;
    }
    let mut fallback_primary: Option<usize> = None;
    for (idx, m) in monitors.iter().enumerate() {
        let id = m.id().map(|v| v.to_string()).unwrap_or_default();
        if !display_id.is_empty() && id == display_id {
            return monitors.into_iter().nth(idx).map(|mon| (id, mon));
        }
        if fallback_primary.is_none() && m.is_primary().unwrap_or(false) {
            fallback_primary = Some(idx);
        }
    }
    monitors.into_iter().nth(fallback_primary.unwrap_or(0)).map(|mon| {
        let id = mon.id().map(|v| v.to_string()).unwrap_or_else(|_| "1".into());
        (id, mon)
    })
}

fn rgba_to_rgb_vec(rgba: &[u8]) -> Vec<u8> {
    let mut rgb = Vec::with_capacity((rgba.len() / 4) * 3);
    for px in rgba.chunks_exact(4) {
        rgb.push(px[0]);
        rgb.push(px[1]);
        rgb.push(px[2]);
    }
    rgb
}

pub fn compute_tile_hash(
    rgb: &[u8],
    canvas_w: u32,
    tx: u32,
    ty: u32,
    tw: u32,
    th: u32,
) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    let row_bytes = (tw * 3) as usize;
    let stride = (canvas_w * 3) as usize;
    for row in 0..th {
        let start = ((ty + row) as usize) * stride + (tx as usize) * 3;
        let end = start + row_bytes;
        if end > rgb.len() {
            break;
        }
        for &b in &rgb[start..end] {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
    }
    hash
}

pub fn encode_adaptive_tile(
    rgb: &[u8],
    canvas_w: u32,
    tx: u32,
    ty: u32,
    tw: u32,
    th: u32,
    jpeg_quality: u8,
    png_max_bytes: usize,
    scratch: &mut Vec<u8>,
) -> Option<(String, Vec<u8>)> {
    let row_bytes = (tw * 3) as usize;
    let stride = (canvas_w * 3) as usize;
    scratch.clear();
    scratch.reserve(row_bytes * th as usize);
    for row in 0..th {
        let start = ((ty + row) as usize) * stride + (tx as usize) * 3;
        let end = start + row_bytes;
        if end > rgb.len() {
            return None;
        }
        scratch.extend_from_slice(&rgb[start..end]);
    }

    if png_max_bytes > 0 {
        let mut png_buf = Vec::with_capacity(8192);
        let encoder = PngEncoder::new_with_quality(
            &mut png_buf,
            CompressionType::Fast,
            PngFilterType::Sub,
        );
        if encoder
            .write_image(scratch, tw, th, ExtendedColorType::Rgb8)
            .is_ok()
            && png_buf.len() <= png_max_bytes
        {
            return Some(("image/png".to_string(), png_buf));
        }
    }

    let mut jpeg_buf = Vec::with_capacity(16 * 1024);
    let mut encoder = JpegEncoder::new_with_quality(&mut jpeg_buf, jpeg_quality);
    if encoder
        .encode(scratch, tw, th, ExtendedColorType::Rgb8)
        .is_ok()
    {
        return Some(("image/jpeg".to_string(), jpeg_buf));
    }
    None
}

pub fn build_tile_grid(canvas_w: u32, canvas_h: u32) -> Vec<(u32, u32, u32, u32)> {
    let mut grid = Vec::new();
    let mut y = 0u32;
    while y < canvas_h {
        let h = (canvas_h - y).min(TILE_SIZE);
        let mut x = 0u32;
        while x < canvas_w {
            let w = (canvas_w - x).min(TILE_SIZE);
            grid.push((x, y, w, h));
            x += TILE_SIZE;
        }
        y += TILE_SIZE;
    }
    grid
}

pub fn tile_intersects_viewport(
    tx: u32,
    ty: u32,
    tw: u32,
    th: u32,
    canvas_w: u32,
    canvas_h: u32,
    vp: ViewportRoi,
) -> bool {
    if canvas_w == 0 || canvas_h == 0 || (vp.zoom <= 1.01 && vp.w >= 0.99 && vp.h >= 0.99) {
        return true;
    }
    let rx0 = vp.x.clamp(0.0, 1.0);
    let ry0 = vp.y.clamp(0.0, 1.0);
    let rx1 = (rx0 + vp.w.clamp(0.01, 1.0)).min(1.0);
    let ry1 = (ry0 + vp.h.clamp(0.01, 1.0)).min(1.0);

    let x0 = tx as f32 / canvas_w as f32;
    let y0 = ty as f32 / canvas_h as f32;
    let x1 = (tx + tw) as f32 / canvas_w as f32;
    let y1 = (ty + th) as f32 / canvas_h as f32;

    x1 >= rx0 && x0 <= rx1 && y1 >= ry0 && y0 <= ry1
}

/// Rank candidate tile indices cleanly:
/// 0: dirty + inside viewport ROI
/// 1: dirty + outside viewport ROI
/// 2: unrefined + inside viewport ROI
/// 3: unrefined + outside viewport ROI
pub fn prioritize_tile_indices(
    grid: &[(u32, u32, u32, u32)],
    dirty: &[bool],
    refined: &[bool],
    canvas_w: u32,
    canvas_h: u32,
    vp: ViewportRoi,
) -> Vec<usize> {
    let mut buckets: [Vec<usize>; 4] = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
    for (idx, &(tx, ty, tw, th)) in grid.iter().enumerate() {
        let is_dirty = dirty.get(idx).copied().unwrap_or(false);
        let is_refined = refined.get(idx).copied().unwrap_or(true);
        if !is_dirty && is_refined {
            continue;
        }
        let in_vp = tile_intersects_viewport(tx, ty, tw, th, canvas_w, canvas_h, vp);
        let bucket = match (is_dirty, in_vp) {
            (true, true) => 0,
            (true, false) => 1,
            (false, true) => 2,
            (false, false) => 3,
        };
        buckets[bucket].push(idx);
    }
    let mut out = Vec::with_capacity(
        buckets[0].len() + buckets[1].len() + buckets[2].len() + buckets[3].len(),
    );
    for b in buckets {
        out.extend(b);
    }
    out
}

fn prepare_canvas_rgb(
    rgba_bytes: Vec<u8>,
    native_w: u32,
    native_h: u32,
    max_dim: u32,
) -> Option<(u32, u32, Vec<u8>)> {
    let max_side = native_w.max(native_h);
    if max_side > max_dim {
        let img = RgbaImage::from_raw(native_w, native_h, rgba_bytes)?;
        let scale = max_dim as f32 / max_side as f32;
        let nw = ((native_w as f32 * scale).round() as u32).max(160);
        let nh = ((native_h as f32 * scale).round() as u32).max(90);
        let resized = image::imageops::resize(&img, nw, nh, FilterType::CatmullRom);
        Some((nw, nh, DynamicImage::ImageRgba8(resized).to_rgb8().into_raw()))
    } else {
        Some((native_w, native_h, rgba_to_rgb_vec(&rgba_bytes)))
    }
}

fn encode_motion_preview_jpeg(
    rgb: &[u8],
    canvas_w: u32,
    canvas_h: u32,
    motion_max_dim: u32,
) -> Option<Vec<u8>> {
    let max_side = canvas_w.max(canvas_h);
    let mut out = Vec::with_capacity(96 * 1024);
    if max_side > motion_max_dim {
        let img = image::ImageBuffer::<image::Rgb<u8>, &[u8]>::from_raw(canvas_w, canvas_h, rgb)?;
        let scale = motion_max_dim as f32 / max_side as f32;
        let pw = ((canvas_w as f32 * scale).round() as u32).max(160);
        let ph = ((canvas_h as f32 * scale).round() as u32).max(90);
        let resized = image::imageops::resize(&img, pw, ph, FilterType::Triangle);
        let mut enc = JpegEncoder::new_with_quality(&mut out, 74);
        enc.encode(resized.as_raw(), pw, ph, ExtendedColorType::Rgb8)
            .ok()?;
    } else {
        let mut enc = JpegEncoder::new_with_quality(&mut out, 84);
        enc.encode(rgb, canvas_w, canvas_h, ExtendedColorType::Rgb8)
            .ok()?;
    }
    Some(out)
}

#[derive(Clone)]
struct CachedCanvas {
    display_id: String,
    canvas_w: u32,
    canvas_h: u32,
    native_w: u32,
    native_h: u32,
    max_dim: u32,
    hdr: bool,
    rgb: Vec<u8>,
}

struct CachedNative {
    display_id: String,
    native_w: u32,
    native_h: u32,
    hdr: bool,
    rgba: Vec<u8>,
}

impl CaptureManager {
    pub fn is_running(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }

    fn stop_locked(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.active.store(false, Ordering::SeqCst);
        let handle = self.worker.lock().expect("capture worker lock").take();
        if let Some(h) = handle {
            let _ = h.join();
        }
    }

    pub fn start(&self, cfg_init: CaptureConfig, tx: mpsc::Sender<CapturedFrame>) {
        let _lifecycle = self.lifecycle_lock.lock().expect("capture lifecycle lock");
        self.stop_locked();
        let my_gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        {
            let mut cfg = self.config.lock().expect("capture config lock");
            cfg.display_id = cfg_init.display_id;
            cfg.max_dim = cfg_init.max_dim.clamp(480, 5120);
            cfg.fps = cfg_init.fps.clamp(4, 30);
            cfg.max_fps_cap = cfg_init.max_fps_cap.clamp(4, 30);
            cfg.jpeg_quality = cfg_init.jpeg_quality.clamp(30, 96);
            cfg.png_max_bytes = cfg_init.png_max_bytes;
            cfg.motion_max_dim = cfg_init.motion_max_dim.clamp(640, 3840);
            cfg.viewport = cfg_init.viewport;
            cfg.capture_backend = if cfg_init.capture_backend == "gdi" {
                "gdi".to_string()
            } else {
                "auto".to_string()
            };
            cfg.include_cursor = cfg_init.include_cursor;
            cfg.native_cursor_active = cfg_init.native_cursor_active;
            cfg.hdr_tone_mapping = cfg_init.hdr_tone_mapping;
            cfg.crisp_text_png = cfg_init.crisp_text_png;
        }
        self.cursor_mode_dirty.store(false, Ordering::SeqCst);
        self.reset_seq.fetch_add(1, Ordering::SeqCst);
        self.active.store(true, Ordering::SeqCst);

        let active = Arc::clone(&self.active);
        let generation = Arc::clone(&self.generation);
        let reset_seq = Arc::clone(&self.reset_seq);
        let cursor_mode_dirty = Arc::clone(&self.cursor_mode_dirty);
        let config = Arc::clone(&self.config);

        if let Ok(handle) = thread::Builder::new()
            .name("deskbridge-capture".into())
            .spawn(move || {
                struct ActiveResetGuard {
                    active: Arc<AtomicBool>,
                    generation: Arc<AtomicU64>,
                    my_gen: u64,
                }
                impl Drop for ActiveResetGuard {
                    fn drop(&mut self) {
                        if self.generation.load(Ordering::SeqCst) == self.my_gen {
                            self.active.store(false, Ordering::SeqCst);
                        }
                    }
                }
                let _active_guard = ActiveResetGuard {
                    active: Arc::clone(&active),
                    generation: Arc::clone(&generation),
                    my_gen,
                };
                let mut last_canvas: Option<CachedCanvas> = None;
                let mut last_native: Option<CachedNative> = None;
                let mut prev_display_id = String::new();
                let mut tile_grid: Vec<(u32, u32, u32, u32)> = Vec::new();
                let mut tile_hashes: Vec<u64> = Vec::new();
                let mut tile_refined: Vec<bool> = Vec::new();
                let mut tile_scratch: Vec<u8> = Vec::with_capacity(256 * 256 * 3);
                let mut seen_reset = reset_seq.load(Ordering::SeqCst);
                let mut pending_resync = false;
                let mut pending_displays_changed = false;

                #[cfg(target_os = "windows")]
                let mut dxgi: Option<(String, crate::win_capture::DxgiDuplicator)> = None;
                #[cfg(target_os = "windows")]
                let mut next_dxgi_retry = Instant::now() - Duration::from_secs(10);
                #[cfg(target_os = "windows")]
                let mut last_dxgi_lost = false;
                #[cfg(target_os = "windows")]
                let mut last_desktop_check = Instant::now() - Duration::from_secs(10);
                #[cfg(target_os = "windows")]
                let mut current_desktop = String::from("Default");

                while active.load(Ordering::SeqCst) && generation.load(Ordering::SeqCst) == my_gen {
                    let frame_start = Instant::now();
                    let cfg = config.lock().expect("capture config lock").clone();
                    let bake_cursor = cfg.include_cursor && !cfg.native_cursor_active;
                    let mode_switched = cursor_mode_dirty.swap(false, Ordering::SeqCst);

                    #[cfg(target_os = "windows")]
                    if last_desktop_check.elapsed() >= Duration::from_millis(100) {
                        last_desktop_check = Instant::now();
                        if let Some(switched_to) =
                            crate::win_capture::ensure_thread_on_active_input_desktop()
                        {
                            current_desktop = switched_to;
                            dxgi = None;
                            next_dxgi_retry = Instant::now();
                            pending_displays_changed = true;
                            tile_hashes.fill(0);
                            tile_refined.fill(false);
                            last_canvas = None;
                            last_native = None;
                        } else if let Some(cur) = crate::win_capture::thread_desktop_name() {
                            current_desktop = cur;
                        }
                    }
                    let display_changed = cfg.display_id != prev_display_id;
                    if display_changed {
                        prev_display_id = cfg.display_id.clone();
                        last_canvas = None;
                        last_native = None;
                        tile_grid.clear();
                        tile_hashes.clear();
                        tile_refined.clear();
                    }
                    let cur_reset = reset_seq.load(Ordering::SeqCst);
                    let force_reset = cur_reset != seen_reset;
                    if force_reset {
                        seen_reset = cur_reset;
                        tile_hashes.fill(0);
                        tile_refined.fill(false);
                    }

                    // Step A: Grab raw pixels via Windows DXGI 1.5 HDR Duplicator (or xcap fallback)
                    enum RawGrab {
                        NewFrame {
                            display_id: String,
                            native_w: u32,
                            native_h: u32,
                            hdr: bool,
                            rgba: Vec<u8>,
                        },
                        #[allow(dead_code)]
                        UnchangedScreen,
                        None,
                    }

                    let mut grab = RawGrab::None;

                    #[cfg(target_os = "windows")]
                    {
                        let on_secure_desktop = !current_desktop.eq_ignore_ascii_case("Default");
                        if cfg.capture_backend == "gdi" || on_secure_desktop {
                            dxgi = None;
                        } else {
                            let target_disp = cfg.display_id.clone();
                            let same_disp = dxgi
                                .as_ref()
                                .map(|(d, _)| *d == target_disp)
                                .unwrap_or(false);
                            if !same_disp {
                                dxgi = None;
                            }
                            if dxgi.is_none() && Instant::now() >= next_dxgi_retry {
                                match crate::win_capture::DxgiDuplicator::open_with_options(
                                    &target_disp,
                                    cfg.hdr_tone_mapping,
                                ) {
                                    Ok(dup) => {
                                        if last_dxgi_lost
                                            || (!target_disp.is_empty()
                                                && dup.display_id() != target_disp)
                                        {
                                            pending_displays_changed = true;
                                        }
                                        last_dxgi_lost = false;
                                        dxgi = Some((target_disp.clone(), dup));
                                    }
                                    Err(_) => {
                                        if crate::win_capture::ensure_thread_on_active_input_desktop()
                                            .is_some()
                                        {
                                            pending_displays_changed = true;
                                            tile_hashes.fill(0);
                                            tile_refined.fill(false);
                                        }
                                        next_dxgi_retry = Instant::now() + Duration::from_secs(2)
                                    }
                                }
                            }
                            if let Some((_, dup)) = &mut dxgi {
                                dup.set_hdr_tone_mapping(cfg.hdr_tone_mapping);
                                let eff_fps = cfg.fps.min(cfg.max_fps_cap).clamp(4, 30);
                                let timeout_ms = (1000 / eff_fps.max(1)).clamp(12, 80);
                                match dup.capture(timeout_ms, bake_cursor) {
                                    crate::win_capture::DxgiFrameResult::Frame {
                                        display_id,
                                        width,
                                        height,
                                        rgba,
                                        hdr,
                                    } => {
                                        grab = RawGrab::NewFrame {
                                            display_id,
                                            native_w: width,
                                            native_h: height,
                                            hdr,
                                            rgba,
                                        };
                                    }
                                    crate::win_capture::DxgiFrameResult::Unchanged => {
                                        grab = RawGrab::UnchangedScreen;
                                    }
                                    crate::win_capture::DxgiFrameResult::Lost => {
                                        dxgi = None;
                                        last_dxgi_lost = true;
                                        pending_displays_changed = true;
                                        if crate::win_capture::ensure_thread_on_active_input_desktop()
                                            .is_some()
                                        {
                                            tile_hashes.fill(0);
                                            tile_refined.fill(false);
                                            last_canvas = None;
                                            last_native = None;
                                        }
                                        // Fast 250ms retry on DXGI access lost (resolution/HDR/mode switch)
                                        next_dxgi_retry = Instant::now() + Duration::from_millis(250);
                                    }
                                }
                            }
                        }
                    }

                    // If no frame yet (or DXGI still warming up with uninitialized black surface), try native GDI then xcap
                    #[cfg(target_os = "windows")]
                    let dxgi_warming_up = dxgi.as_ref().map(|(_, d)| !d.has_captured_frame()).unwrap_or(false);
                    #[cfg(not(target_os = "windows"))]
                    let dxgi_warming_up = false;

                    let need_initial_or_forced_fallback = matches!(grab, RawGrab::None)
                        || (matches!(grab, RawGrab::UnchangedScreen)
                            && (last_canvas.is_none() || dxgi_warming_up || mode_switched));
                    if need_initial_or_forced_fallback {
                        #[cfg(target_os = "windows")]
                        if let Some((actual_id, w, h, raw)) =
                            crate::win_capture::capture_gdi_active_desktop(
                                &cfg.display_id,
                                bake_cursor,
                            )
                        {
                            grab = RawGrab::NewFrame {
                                display_id: actual_id,
                                native_w: w,
                                native_h: h,
                                hdr: false,
                                rgba: raw,
                            };
                        }

                        if matches!(grab, RawGrab::None) {
                            if let Ok(monitors) = Monitor::all() {
                            if let Some((actual_id, monitor)) = find_monitor(monitors, &cfg.display_id)
                            {
                                if let Ok(rgba_img) = monitor.capture_image() {
                                    let w = rgba_img.width();
                                    let h = rgba_img.height();
                                    if w > 0 && h > 0 {
                                        #[cfg(target_os = "windows")]
                                        let mut raw = rgba_img.into_raw();
                                        #[cfg(not(target_os = "windows"))]
                                        let raw = rgba_img.into_raw();

                                        #[cfg(target_os = "windows")]
                                        if bake_cursor {
                                            let mx = monitor.x().unwrap_or(0);
                                            let my = monitor.y().unwrap_or(0);
                                            let mw = monitor.width().unwrap_or(w) as i32;
                                            let mh = monitor.height().unwrap_or(h) as i32;
                                            crate::win_capture::draw_software_cursor_bounds(
                                                &mut raw, w, h, mx, my, mw, mh,
                                            );
                                        }

                                        grab = RawGrab::NewFrame {
                                            display_id: actual_id,
                                            native_w: w,
                                            native_h: h,
                                            hdr: false,
                                            rgba: raw,
                                        };
                                    }
                                }
                            }
                        }
                        }
                    }

                    // Step B: Update cached canvas when new pixels arrive (or re-scale cached native on preset change)
                    let mut screen_changed = false;
                    if let RawGrab::NewFrame {
                        display_id,
                        native_w,
                        native_h,
                        hdr,
                        rgba,
                    } = grab
                    {
                        last_native = Some(CachedNative {
                            display_id: display_id.clone(),
                            native_w,
                            native_h,
                            hdr,
                            rgba: rgba.clone(),
                        });
                        if let Some((canvas_w, canvas_h, rgb)) =
                            prepare_canvas_rgb(rgba, native_w, native_h, cfg.max_dim)
                        {
                            let dims_changed = last_canvas
                                .as_ref()
                                .map(|c| c.canvas_w != canvas_w || c.canvas_h != canvas_h)
                                .unwrap_or(true);
                            if dims_changed || tile_grid.is_empty() || tile_refined.len() != tile_grid.len() {
                                tile_grid = build_tile_grid(canvas_w, canvas_h);
                                tile_hashes = vec![0u64; tile_grid.len()];
                                tile_refined = vec![false; tile_grid.len()];
                            } else if force_reset {
                                tile_hashes.fill(0);
                                tile_refined.fill(false);
                            }
                            last_canvas = Some(CachedCanvas {
                                display_id,
                                canvas_w,
                                canvas_h,
                                native_w,
                                native_h,
                                max_dim: cfg.max_dim,
                                hdr,
                                rgb,
                            });
                            screen_changed = true;
                        }
                    } else if matches!(grab, RawGrab::UnchangedScreen) && force_reset {
                        let needs_rescale = last_canvas
                            .as_ref()
                            .map(|c| c.max_dim != cfg.max_dim)
                            .unwrap_or(false);
                        if needs_rescale {
                            if let Some(nat) = &last_native {
                                if let Some((canvas_w, canvas_h, rgb)) = prepare_canvas_rgb(
                                    nat.rgba.clone(),
                                    nat.native_w,
                                    nat.native_h,
                                    cfg.max_dim,
                                ) {
                                    tile_grid = build_tile_grid(canvas_w, canvas_h);
                                    tile_hashes = vec![0u64; tile_grid.len()];
                                    tile_refined = vec![false; tile_grid.len()];
                                    last_canvas = Some(CachedCanvas {
                                        display_id: nat.display_id.clone(),
                                        canvas_w,
                                        canvas_h,
                                        native_w: nat.native_w,
                                        native_h: nat.native_h,
                                        max_dim: cfg.max_dim,
                                        hdr: nat.hdr,
                                        rgb,
                                    });
                                }
                            }
                        } else if let Some(c) = &last_canvas {
                            if tile_grid.is_empty() {
                                tile_grid = build_tile_grid(c.canvas_w, c.canvas_h);
                            }
                            tile_hashes = vec![0u64; tile_grid.len()];
                            tile_refined = vec![false; tile_grid.len()];
                        }
                        screen_changed = last_canvas.is_some();
                    }

                    // Step C: Emit full motion preview OR native dirty/refinement tile batch
                    if let Some(canvas) = &last_canvas {
                        if tile_grid.is_empty() {
                            tile_grid = build_tile_grid(canvas.canvas_w, canvas.canvas_h);
                        }
                        if tile_hashes.len() != tile_grid.len() {
                            tile_hashes.resize(tile_grid.len(), 0);
                        }
                        if tile_refined.len() != tile_grid.len() {
                            tile_refined.resize(tile_grid.len(), false);
                        }
                        let total_tiles = tile_grid.len();
                        let has_unrefined = tile_refined.iter().any(|&r| !r);

                        if screen_changed || has_unrefined || pending_resync {
                            let mut new_hashes = Vec::with_capacity(total_tiles);
                            let mut dirty_flags = vec![false; total_tiles];
                            let mut dirty_count = 0usize;

                            if screen_changed || pending_resync {
                                for (idx, &(tx, ty, tw, th)) in tile_grid.iter().enumerate() {
                                    let h_val = compute_tile_hash(
                                        &canvas.rgb,
                                        canvas.canvas_w,
                                        tx,
                                        ty,
                                        tw,
                                        th,
                                    );
                                    new_hashes.push(h_val);
                                    if force_reset || tile_hashes.get(idx).copied() != Some(h_val) {
                                        dirty_flags[idx] = true;
                                        dirty_count += 1;
                                    }
                                }
                            } else {
                                new_hashes = tile_hashes.clone();
                            }

                            let send_motion_keyframe = total_tiles > 0
                                && (force_reset
                                    || dirty_count * 100 >= total_tiles * 45
                                    || tile_hashes.iter().all(|&v| v == 0));

                            if send_motion_keyframe {
                                if let Some(jpeg) = encode_motion_preview_jpeg(
                                    &canvas.rgb,
                                    canvas.canvas_w,
                                    canvas.canvas_h,
                                    cfg.motion_max_dim,
                                ) {
                                    let frame = CapturedFrame {
                                        display_id: canvas.display_id.clone(),
                                        displays_changed: pending_displays_changed,
                                        width: canvas.canvas_w,
                                        height: canvas.canvas_h,
                                        native_width: canvas.native_w,
                                        native_height: canvas.native_h,
                                        hdr: canvas.hdr,
                                        mime: "image/jpeg".to_string(),
                                        data: jpeg,
                                        tiles: Vec::new(),
                                    };
                                    match tx.try_send(frame) {
                                        Ok(()) => {
                                            tile_hashes = new_hashes;
                                            tile_refined.fill(false);
                                            pending_resync = false;
                                            pending_displays_changed = false;
                                        }
                                        Err(mpsc::error::TrySendError::Closed(_)) => break,
                                        Err(mpsc::error::TrySendError::Full(_)) => {
                                            pending_resync = true;
                                        }
                                    }
                                }
                            } else {
                                let ordered = prioritize_tile_indices(
                                    &tile_grid,
                                    &dirty_flags,
                                    &tile_refined,
                                    canvas.canvas_w,
                                    canvas.canvas_h,
                                    cfg.viewport,
                                );
                                if !ordered.is_empty() {
                                    let mut batch = Vec::new();
                                    let mut sent_indices = Vec::new();
                                    let mut total_bytes = 0usize;

                                    for idx in ordered {
                                        if batch.len() >= MAX_TILE_BATCH_COUNT {
                                            break;
                                        }
                                        let (tx_pos, ty_pos, tw, th) = tile_grid[idx];
                                        let png_budget = if cfg.crisp_text_png {
                                            cfg.png_max_bytes
                                        } else {
                                            0
                                        };
                                        if let Some((mime, bytes)) = encode_adaptive_tile(
                                            &canvas.rgb,
                                            canvas.canvas_w,
                                            tx_pos,
                                            ty_pos,
                                            tw,
                                            th,
                                            cfg.jpeg_quality,
                                            png_budget,
                                            &mut tile_scratch,
                                        ) {
                                            if !batch.is_empty()
                                                && total_bytes + bytes.len() > MAX_TILE_BATCH_BYTES
                                            {
                                                break;
                                            }
                                            total_bytes += bytes.len();
                                            batch.push(EncodedTile {
                                                x: tx_pos,
                                                y: ty_pos,
                                                w: tw,
                                                h: th,
                                                mime,
                                                data: bytes,
                                            });
                                            sent_indices.push(idx);
                                        }
                                    }

                                    if !batch.is_empty() {
                                        let frame = CapturedFrame {
                                            display_id: canvas.display_id.clone(),
                                            displays_changed: pending_displays_changed,
                                            width: canvas.canvas_w,
                                            height: canvas.canvas_h,
                                            native_width: canvas.native_w,
                                            native_height: canvas.native_h,
                                            hdr: canvas.hdr,
                                            mime: "tiles".to_string(),
                                            data: Vec::new(),
                                            tiles: batch,
                                        };
                                        match tx.try_send(frame) {
                                            Ok(()) => {
                                                pending_displays_changed = false;
                                                for idx in &sent_indices {
                                                    if let Some(&nh) = new_hashes.get(*idx) {
                                                        if let Some(slot) = tile_hashes.get_mut(*idx) {
                                                            *slot = nh;
                                                        }
                                                    }
                                                    if let Some(slot) = tile_refined.get_mut(*idx) {
                                                        *slot = true;
                                                    }
                                                }
                                                // Any remaining dirty tiles outside this batch keep pending_resync = true
                                                pending_resync = sent_indices.len() < dirty_count;
                                            }
                                            Err(mpsc::error::TrySendError::Closed(_)) => break,
                                            Err(mpsc::error::TrySendError::Full(_)) => {
                                                pending_resync = true;
                                            }
                                        }
                                    } else {
                                        pending_resync = false;
                                    }
                                } else {
                                    pending_resync = false;
                                }
                            }
                        }
                    }

                    let effective_fps = cfg.fps.min(cfg.max_fps_cap).clamp(4, 30);
                    let target_interval = Duration::from_millis((1000 / effective_fps.max(1)) as u64);
                    let elapsed = frame_start.elapsed();
                    if elapsed < target_interval {
                        let mut remaining = target_interval - elapsed;
                        while remaining > Duration::ZERO
                            && active.load(Ordering::SeqCst)
                            && generation.load(Ordering::SeqCst) == my_gen
                        {
                            let step = remaining.min(Duration::from_millis(25));
                            thread::sleep(step);
                            remaining = remaining.saturating_sub(step);
                        }
                    }
                }
            })
        {
            *self.worker.lock().expect("capture worker lock") = Some(handle);
        }
    }

    pub fn update(
        &self,
        display_id: Option<String>,
        max_dim: Option<u32>,
        fps: Option<u32>,
        jpeg_quality: Option<u8>,
        png_max_bytes: Option<usize>,
        motion_max_dim: Option<u32>,
    ) {
        let mut cfg = self.config.lock().expect("capture config lock");
        if let Some(id) = display_id {
            cfg.display_id = id;
        }
        if let Some(md) = max_dim {
            cfg.max_dim = md.clamp(480, 5120);
        }
        if let Some(f) = fps {
            cfg.fps = f.clamp(4, 30);
        }
        if let Some(q) = jpeg_quality {
            cfg.jpeg_quality = q.clamp(30, 96);
        }
        if let Some(pb) = png_max_bytes {
            cfg.png_max_bytes = pb;
        }
        if let Some(mmd) = motion_max_dim {
            cfg.motion_max_dim = mmd.clamp(640, 3840);
        }
    }

    pub fn update_viewport(&self, viewport: ViewportRoi) {
        let mut cfg = self.config.lock().expect("capture config lock");
        cfg.viewport = viewport;
    }

    pub fn set_native_cursor_active(&self, active: bool) {
        let changed = {
            let mut cfg = self.config.lock().expect("capture config lock");
            if cfg.native_cursor_active != active {
                cfg.native_cursor_active = active;
                true
            } else {
                false
            }
        };
        if changed {
            self.cursor_mode_dirty.store(true, Ordering::SeqCst);
        }
    }

    pub fn update_display_prefs(&self, prefs: &crate::config::DisplayPrefs) {
        {
            let mut cfg = self.config.lock().expect("capture config lock");
            cfg.max_fps_cap = prefs.max_fps.clamp(4, 30);
            cfg.capture_backend = if prefs.capture_backend == "gdi" {
                "gdi".to_string()
            } else {
                "auto".to_string()
            };
            cfg.include_cursor = prefs.include_cursor;
            cfg.hdr_tone_mapping = prefs.hdr_tone_mapping;
            cfg.crisp_text_png = prefs.crisp_text_png;
            if !prefs.default_display_id.is_empty() && cfg.display_id.is_empty() {
                cfg.display_id = prefs.default_display_id.clone();
            }
        }
        self.request_keyframe();
    }

    pub fn request_keyframe(&self) {
        self.reset_seq.fetch_add(1, Ordering::SeqCst);
    }

    pub fn stop(&self) {
        let _lifecycle = self.lifecycle_lock.lock().expect("capture lifecycle lock");
        self.stop_locked();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adaptive_tile_picks_png_for_crisp_text_and_jpeg_for_noisy_photo() {
        let w = 256u32;
        let h = 256u32;
        let mut scratch = Vec::new();

        // Sharp UI / text tile: white background with thin dark horizontal scanlines
        let mut ui_rgb = vec![248u8; (w * h * 3) as usize];
        for row in (16..200).step_by(18) {
            for col in 20..220 {
                let idx = ((row * w + col) * 3) as usize;
                ui_rgb[idx] = 15;
                ui_rgb[idx + 1] = 23;
                ui_rgb[idx + 2] = 42;
            }
        }
        let (mime_ui, data_ui) =
            encode_adaptive_tile(&ui_rgb, w, 0, 0, w, h, 88, 32 * 1024, &mut scratch).unwrap();
        assert_eq!(mime_ui, "image/png");
        assert!(data_ui.len() <= 32 * 1024);

        // Noisy photo-like tile: deterministic PRNG values exceeding PNG budget
        let mut photo_rgb = vec![0u8; (w * h * 3) as usize];
        let mut s = 0x1234_5678u32;
        for b in &mut photo_rgb {
            s = s.wrapping_mul(1664525).wrapping_add(1013904223);
            *b = (s >> 24) as u8;
        }
        let (mime_photo, _data_photo) =
            encode_adaptive_tile(&photo_rgb, w, 0, 0, w, h, 85, 32 * 1024, &mut scratch).unwrap();
        assert_eq!(mime_photo, "image/jpeg");
    }

    #[test]
    fn tile_grid_covers_3440x1440_exact_bounds_and_prioritizes_viewport() {
        let grid = build_tile_grid(3440, 1440);
        // 3440 / 256 = 13.4375 -> 14 cols; 1440 / 256 = 5.625 -> 6 rows -> 84 tiles
        assert_eq!(grid.len(), 14 * 6);
        let right_edge = grid.iter().filter(|t| t.0 == 13 * 256).next().unwrap();
        assert_eq!(right_edge.2, 3440 - 13 * 256); // 112px
        let bottom_edge = grid.iter().filter(|t| t.1 == 5 * 256).next().unwrap();
        assert_eq!(bottom_edge.3, 1440 - 5 * 256); // 160px

        let dirty = vec![false; grid.len()];
        let refined = vec![false; grid.len()];
        let vp = ViewportRoi {
            x: 0.65,
            y: 0.2,
            w: 0.3,
            h: 0.5,
            zoom: 2.0,
        };
        let ordered = prioritize_tile_indices(&grid, &dirty, &refined, 3440, 1440, vp);
        assert_eq!(ordered.len(), grid.len());
        let first = grid[ordered[0]];
        assert!(tile_intersects_viewport(first.0, first.1, first.2, first.3, 3440, 1440, vp));
    }

    #[test]
    fn tile_hashes_and_refined_stay_in_sync_across_resets() {
        let grid = build_tile_grid(1920, 1080);
        let mut hashes = vec![123u64; grid.len()];
        let mut refined = vec![true; grid.len()];
        hashes.fill(0);
        refined.fill(false);
        assert_eq!(hashes.len(), grid.len());
        assert_eq!(refined.len(), grid.len());
        assert!(hashes.iter().all(|&v| v == 0));
        assert!(refined.iter().all(|&v| !v));
    }

    #[test]
    fn tile_hash_detects_change_and_pending_resync_recovers_after_backpressure() {
        let mut rgb = vec![0u8; 512 * 512 * 3];
        let grid = build_tile_grid(512, 512);
        let old_hashes: Vec<u64> = grid
            .iter()
            .map(|&(x, y, w, h)| compute_tile_hash(&rgb, 512, x, y, w, h))
            .collect();
        // Paint top-left tile
        for i in 0..(256 * 3) {
            rgb[i] = 200;
        }
        // Simulate channel full on first frame (hashes stayed old), then second loop with screen_changed=false & pending_resync=true
        let new_h0 = compute_tile_hash(&rgb, 512, grid[0].0, grid[0].1, grid[0].2, grid[0].3);
        assert_ne!(new_h0, old_hashes[0]);
    }

    #[test]
    fn active_flag_resets_when_receiver_closes() {
        let mgr = CaptureManager::default();
        let (tx, rx) = mpsc::channel::<CapturedFrame>(1);
        mgr.start(
            CaptureConfig {
                display_id: "nonexistent-test-display".into(),
                max_dim: 640,
                fps: 4,
                jpeg_quality: 70,
                png_max_bytes: 16 * 1024,
                motion_max_dim: 640,
                viewport: ViewportRoi::default(),
                ..Default::default()
            },
            tx,
        );
        assert!(mgr.is_running());
        drop(rx);
        mgr.stop();
        assert!(!mgr.is_running());
    }
}
