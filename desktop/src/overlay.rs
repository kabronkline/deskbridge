use std::time::{Duration, Instant};

pub const CURSOR_LOGICAL_SIZE: f32 = 44.0;
pub const CURSOR_HOTSPOT_LOGICAL: f32 = 9.0;
pub const RIPPLE_LOGICAL_SIZE: f32 = 80.0;

pub const CURSOR_FADE_START: Duration = Duration::from_millis(2500);
pub const CURSOR_IDLE_TIMEOUT: Duration = Duration::from_millis(3000);
pub const RIPPLE_DURATION: Duration = Duration::from_millis(650);
pub const ANIMATION_FRAME_INTERVAL: Duration = Duration::from_millis(16);
pub const MAX_RIPPLES: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClickKind {
    Left,
    Right,
    Middle,
}

impl ClickKind {
    pub fn from_button_name(button: &str) -> Self {
        match button {
            "right" => Self::Right,
            "middle" | "back" | "x1" | "forward" | "x2" => Self::Middle,
            _ => Self::Left,
        }
    }

    pub fn rgb(self) -> (u8, u8, u8) {
        match self {
            Self::Left => (56, 189, 248),    // #38BDF8 sky-400
            Self::Right => (245, 158, 11),   // #F59E0B amber-500
            Self::Middle => (167, 139, 250), // #A78BFA violet-400
        }
    }
}

#[derive(Debug, Clone)]
pub enum OverlayEvent {
    Move {
        x: f64,
        y: f64,
        scale: f32,
    },
    Down {
        x: f64,
        y: f64,
        scale: f32,
        button: String,
        clicks: u32,
    },
    Up {
        x: f64,
        y: f64,
        scale: f32,
        button: String,
    },
}

#[derive(Debug, Clone)]
pub struct CursorState {
    pub x: f64,
    pub y: f64,
    pub scale: f32,
    pub last_update: Instant,
    pub pressed_button: Option<ClickKind>,
}

#[derive(Debug, Clone)]
pub struct ClickRipple {
    pub x: f64,
    pub y: f64,
    pub scale: f32,
    pub kind: ClickKind,
    pub clicks: u32,
    pub started_at: Instant,
}

#[derive(Debug, Clone)]
pub struct OverlayState {
    pub show_cursor: bool,
    pub show_ripples: bool,
    pub cursor: Option<CursorState>,
    pub ripples: Vec<ClickRipple>,
}

impl Default for OverlayState {
    fn default() -> Self {
        Self {
            show_cursor: true,
            show_ripples: true,
            cursor: None,
            ripples: Vec::new(),
        }
    }
}

impl OverlayState {
    pub fn set_prefs(&mut self, show_cursor: bool, show_ripples: bool) {
        self.show_cursor = show_cursor;
        self.show_ripples = show_ripples;
        if !show_cursor {
            self.cursor = None;
        }
        if !show_ripples {
            self.ripples.clear();
        }
    }

    pub fn clear(&mut self) {
        self.cursor = None;
        self.ripples.clear();
    }

    pub fn apply(&mut self, event: OverlayEvent, now: Instant) {
        match event {
            OverlayEvent::Move { x, y, scale } => {
                if !self.show_cursor || !x.is_finite() || !y.is_finite() {
                    return;
                }
                let pressed_button = self.cursor.as_ref().and_then(|c| c.pressed_button);
                self.cursor = Some(CursorState {
                    x,
                    y,
                    scale: clamp_scale(scale),
                    last_update: now,
                    pressed_button,
                });
            }
            OverlayEvent::Down {
                x,
                y,
                scale,
                button,
                clicks,
            } => {
                if !x.is_finite() || !y.is_finite() {
                    return;
                }
                let s = clamp_scale(scale);
                let kind = ClickKind::from_button_name(&button);
                if self.show_cursor {
                    self.cursor = Some(CursorState {
                        x,
                        y,
                        scale: s,
                        last_update: now,
                        pressed_button: Some(kind),
                    });
                }
                if self.show_ripples {
                    self.prune(now);
                    if self.ripples.len() >= MAX_RIPPLES {
                        self.ripples.remove(0);
                    }
                    self.ripples.push(ClickRipple {
                        x,
                        y,
                        scale: s,
                        kind,
                        clicks: clicks.max(1),
                        started_at: now,
                    });
                }
            }
            OverlayEvent::Up {
                x,
                y,
                scale,
                button,
            } => {
                if !self.show_cursor || !x.is_finite() || !y.is_finite() {
                    return;
                }
                let kind = ClickKind::from_button_name(&button);
                let prev_pressed = self.cursor.as_ref().and_then(|c| c.pressed_button);
                let next_pressed = if prev_pressed == Some(kind) {
                    None
                } else {
                    prev_pressed
                };
                self.cursor = Some(CursorState {
                    x,
                    y,
                    scale: clamp_scale(scale),
                    last_update: now,
                    pressed_button: next_pressed,
                });
            }
        }
    }

    pub fn prune(&mut self, now: Instant) {
        if let Some(cur) = &self.cursor {
            if cur.pressed_button.is_none()
                && now.saturating_duration_since(cur.last_update) >= CURSOR_IDLE_TIMEOUT
            {
                self.cursor = None;
            }
        }
        self.ripples
            .retain(|r| now.saturating_duration_since(r.started_at) < RIPPLE_DURATION);
    }

    pub fn cursor_opacity(&self, now: Instant) -> f32 {
        let Some(cur) = &self.cursor else {
            return 0.0;
        };
        if !self.show_cursor {
            return 0.0;
        }
        if cur.pressed_button.is_some() {
            return 1.0;
        }
        let elapsed = now.saturating_duration_since(cur.last_update);
        if elapsed >= CURSOR_IDLE_TIMEOUT {
            0.0
        } else if elapsed <= CURSOR_FADE_START {
            1.0
        } else {
            let fade_span = (CURSOR_IDLE_TIMEOUT - CURSOR_FADE_START).as_secs_f32().max(0.001);
            let t = ((elapsed - CURSOR_FADE_START).as_secs_f32() / fade_span).clamp(0.0, 1.0);
            1.0 - t
        }
    }

    pub fn next_tick_delay(&self, now: Instant) -> Option<Duration> {
        if !self.ripples.is_empty() {
            return Some(ANIMATION_FRAME_INTERVAL);
        }
        let cur = self.cursor.as_ref()?;
        if !self.show_cursor || cur.pressed_button.is_some() {
            return None;
        }
        let elapsed = now.saturating_duration_since(cur.last_update);
        if elapsed >= CURSOR_IDLE_TIMEOUT {
            Some(Duration::ZERO)
        } else if elapsed >= CURSOR_FADE_START {
            Some(ANIMATION_FRAME_INTERVAL)
        } else {
            Some(CURSOR_FADE_START - elapsed)
        }
    }
}

pub fn clamp_scale(scale: f32) -> f32 {
    if scale.is_finite() {
        scale.clamp(1.0, 2.5)
    } else {
        1.0
    }
}

#[cfg(any(target_os = "macos", test))]
pub fn cg_rect_to_appkit(main_h: f64, cg_x: f64, cg_y: f64, w: f64, h: f64) -> (f64, f64, f64, f64) {
    (cg_x, main_h - (cg_y + h), w, h)
}

#[inline]
fn blend_premul(buf: &mut [u8], idx: usize, r: u8, g: u8, b: u8, alpha: f32, bgra: bool) {
    let sa = alpha.clamp(0.0, 1.0);
    if sa <= 0.001 {
        return;
    }
    let (dr, dg, db, da) = if bgra {
        (
            buf[idx + 2] as f32 / 255.0,
            buf[idx + 1] as f32 / 255.0,
            buf[idx] as f32 / 255.0,
            buf[idx + 3] as f32 / 255.0,
        )
    } else {
        (
            buf[idx] as f32 / 255.0,
            buf[idx + 1] as f32 / 255.0,
            buf[idx + 2] as f32 / 255.0,
            buf[idx + 3] as f32 / 255.0,
        )
    };

    let inv = 1.0 - sa;
    let out_a = (sa + da * inv).clamp(0.0, 1.0);
    let out_r = ((r as f32 / 255.0) * sa + dr * inv).clamp(0.0, out_a);
    let out_g = ((g as f32 / 255.0) * sa + dg * inv).clamp(0.0, out_a);
    let out_b = ((b as f32 / 255.0) * sa + db * inv).clamp(0.0, out_a);

    let oa_u8 = (out_a * 255.0).round() as u8;
    let or_u8 = ((out_r * 255.0).round() as u8).min(oa_u8);
    let og_u8 = ((out_g * 255.0).round() as u8).min(oa_u8);
    let ob_u8 = ((out_b * 255.0).round() as u8).min(oa_u8);

    if bgra {
        buf[idx] = ob_u8;
        buf[idx + 1] = og_u8;
        buf[idx + 2] = or_u8;
        buf[idx + 3] = oa_u8;
    } else {
        buf[idx] = or_u8;
        buf[idx + 1] = og_u8;
        buf[idx + 2] = ob_u8;
        buf[idx + 3] = oa_u8;
    }
}

/// Signed distance to a closed polygon: negative inside, positive outside.
fn polygon_sdf(px: f32, py: f32, verts: &[(f32, f32)]) -> f32 {
    let mut min_dist_sq = f32::INFINITY;
    let mut inside = false;
    let n = verts.len();
    let mut j = n - 1;
    for i in 0..n {
        let (ax, ay) = verts[j];
        let (bx, by) = verts[i];

        let ex = bx - ax;
        let ey = by - ay;
        let len_sq = ex * ex + ey * ey;
        let t = if len_sq > 1e-6 {
            (((px - ax) * ex + (py - ay) * ey) / len_sq).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let cx = ax + t * ex;
        let cy = ay + t * ey;
        let dx = px - cx;
        let dy = py - cy;
        let d_sq = dx * dx + dy * dy;
        if d_sq < min_dist_sq {
            min_dist_sq = d_sq;
        }

        let crosses = (ay > py) != (by > py);
        if crosses {
            let x_int = (bx - ax) * (py - ay) / (by - ay) + ax;
            if px < x_int {
                inside = !inside;
            }
        }
        j = i;
    }
    let dist = min_dist_sq.sqrt();
    if inside { -dist } else { dist }
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Rasterize the technician pointer arrow with soft glow, shadow, and optional press halo.
/// Output is strictly premultiplied RGBA (`bgra = false`) or BGRA (`bgra = true`).
pub fn render_cursor_bitmap(
    buf: &mut [u8],
    size_px: u32,
    opacity: f32,
    pressed: Option<ClickKind>,
    bgra: bool,
) {
    let expected = (size_px as usize) * (size_px as usize) * 4;
    if buf.len() < expected || size_px == 0 {
        return;
    }
    buf[..expected].fill(0);
    let op = opacity.clamp(0.0, 1.0);
    if op <= 0.001 {
        return;
    }

    // Classic high-contrast pointer polygon in logical coords with tip at (0, 0).
    const ARROW: [(f32, f32); 7] = [
        (0.0, 0.0),
        (0.0, 20.0),
        (5.0, 15.2),
        (8.6, 22.5),
        (11.6, 21.1),
        (8.1, 14.0),
        (14.6, 13.6),
    ];

    let s = size_px as f32 / CURSOR_LOGICAL_SIZE;
    let aa = (0.75 / s).clamp(0.3, 1.0);
    let (accent_r, accent_g, accent_b) = pressed.unwrap_or(ClickKind::Left).rgb();
    let halo_radius = if pressed.is_some() { 9.5 } else { 7.2 };
    let halo_peak = if pressed.is_some() { 0.42 } else { 0.24 };

    for py_i in 0..size_px {
        let ly = (py_i as f32 + 0.5) / s - CURSOR_HOTSPOT_LOGICAL;
        for px_i in 0..size_px {
            let lx = (px_i as f32 + 0.5) / s - CURSOR_HOTSPOT_LOGICAL;
            let idx = ((py_i * size_px + px_i) * 4) as usize;

            // 1. Soft translucent beacon halo centered at the click hotspot
            let tip_dist = (lx * lx + ly * ly).sqrt();
            if tip_dist < halo_radius {
                let f = 1.0 - tip_dist / halo_radius;
                let a = f * f * halo_peak * op;
                blend_premul(buf, idx, accent_r, accent_g, accent_b, a, bgra);
            }

            // 2. Crisp press ring while mouse button is held down
            if pressed.is_some() {
                let ring_d = (tip_dist - 6.8).abs();
                if ring_d < 1.3 + aa {
                    let ring_a = (1.0 - smoothstep(0.65, 1.3 + aa, ring_d)) * 0.85 * op;
                    blend_premul(buf, idx, accent_r, accent_g, accent_b, ring_a, bgra);
                }
            }

            // 3. Subtle drop shadow for legibility on light backgrounds
            let shadow_sdf = polygon_sdf(lx - 1.1, ly - 1.7, &ARROW);
            if shadow_sdf < 2.6 {
                let sa = (1.0 - smoothstep(-0.3, 2.6, shadow_sdf)) * 0.30 * op;
                blend_premul(buf, idx, 2, 6, 23, sa, bgra);
            }

            // 4. High-contrast dark slate outline around the pointer
            let sdf = polygon_sdf(lx, ly, &ARROW);
            if sdf < 1.35 + aa {
                let border_a = (1.0 - smoothstep(1.35 - aa, 1.35 + aa, sdf)) * op;
                blend_premul(buf, idx, 15, 23, 42, border_a, bgra);
            }

            // 5. Crisp vibrant technician arrow fill with subtle bright bevel near tip
            if sdf < aa {
                let fill_a = (1.0 - smoothstep(-aa, aa, sdf)) * op;
                let sheen = (1.0 - (tip_dist / 19.0).clamp(0.0, 1.0)) * 0.28;
                let fr = (accent_r as f32 + (255.0 - accent_r as f32) * sheen).round() as u8;
                let fg = (accent_g as f32 + (255.0 - accent_g as f32) * sheen).round() as u8;
                let fb = (accent_b as f32 + (255.0 - accent_b as f32) * sheen).round() as u8;
                blend_premul(buf, idx, fr, fg, fb, fill_a, bgra);
            }
        }
    }
}

/// Rasterize an expanding click ripple animation frame at normalized `progress` in `0..=1`.
/// Output is strictly premultiplied RGBA (`bgra = false`) or BGRA (`bgra = true`).
pub fn render_ripple_bitmap(
    buf: &mut [u8],
    size_px: u32,
    progress: f32,
    kind: ClickKind,
    clicks: u32,
    bgra: bool,
) {
    let expected = (size_px as usize) * (size_px as usize) * 4;
    if buf.len() < expected || size_px == 0 {
        return;
    }
    buf[..expected].fill(0);
    let t = progress.clamp(0.0, 1.0);
    if t >= 1.0 {
        return;
    }

    let s = size_px as f32 / RIPPLE_LOGICAL_SIZE;
    let center = RIPPLE_LOGICAL_SIZE * 0.5;
    let aa = (0.75 / s).clamp(0.3, 1.0);
    let (r, g, b) = kind.rgb();

    // Primary expanding ring matching db-click-ripple cubic ease-out timing
    let ease1 = 1.0 - (1.0 - t).powi(3);
    let rad1 = 7.0 + ease1 * 27.0;
    let half_w1 = 2.4 - 0.8 * t;
    let ring1_a = (1.0 - t).powf(1.2) * 0.95;
    let fill1_a = (1.0 - t).powi(2) * 0.22;

    // Optional delayed concentric ring for double-clicks
    let has_ring2 = clicks >= 2 && t >= 0.14;
    let (rad2, half_w2, ring2_a) = if has_ring2 {
        let t2 = ((t - 0.14) / 0.86).clamp(0.0, 1.0);
        let ease2 = 1.0 - (1.0 - t2).powi(3);
        (5.0 + ease2 * 22.0, 2.0 - 0.7 * t2, (1.0 - t2).powf(1.2) * 0.88)
    } else {
        (0.0, 0.0, 0.0)
    };

    for py_i in 0..size_px {
        let ly = (py_i as f32 + 0.5) / s - center;
        for px_i in 0..size_px {
            let lx = (px_i as f32 + 0.5) / s - center;
            let dist = (lx * lx + ly * ly).sqrt();
            if dist > rad1 + half_w1 + 2.0 + aa {
                continue;
            }
            let idx = ((py_i * size_px + px_i) * 4) as usize;

            // Soft inner translucent disc
            if dist < rad1 + aa {
                let inside_a = (1.0 - smoothstep(rad1 - aa, rad1 + aa, dist)) * fill1_a;
                blend_premul(buf, idx, r, g, b, inside_a, bgra);
            }

            // Subtle dark halo behind primary ring so ripples remain visible over white pages
            let d1 = (dist - rad1).abs();
            if d1 < half_w1 + 1.0 + aa {
                let outer_a = (1.0 - smoothstep(half_w1, half_w1 + 1.0 + aa, d1)) * ring1_a * 0.35;
                blend_premul(buf, idx, 15, 23, 42, outer_a, bgra);
            }
            if d1 < half_w1 + aa {
                let a = (1.0 - smoothstep(half_w1 - aa, half_w1 + aa, d1)) * ring1_a;
                blend_premul(buf, idx, r, g, b, a, bgra);
            }

            if has_ring2 {
                let d2 = (dist - rad2).abs();
                if d2 < half_w2 + aa {
                    let a2 = (1.0 - smoothstep(half_w2 - aa, half_w2 + aa, d2)) * ring2_a;
                    blend_premul(buf, idx, r, g, b, a2, bgra);
                }
            }
        }
    }
}

pub struct OverlayController {
    state: OverlayState,
    platform: platform::PlatformOverlay,
    cursor_buf: Vec<u8>,
    ripple_buf: Vec<u8>,
}

impl OverlayController {
    pub fn new(show_cursor: bool, show_ripples: bool) -> Self {
        let mut state = OverlayState::default();
        state.set_prefs(show_cursor, show_ripples);
        Self {
            state,
            platform: platform::PlatformOverlay::new(),
            cursor_buf: Vec::new(),
            ripple_buf: Vec::new(),
        }
    }

    pub fn set_prefs(&mut self, show_cursor: bool, show_ripples: bool) {
        self.state.set_prefs(show_cursor, show_ripples);
        if !show_cursor {
            self.platform.hide_cursor();
        }
        if !show_ripples {
            self.platform.hide_all_ripples();
        }
    }

    pub fn clear(&mut self) {
        self.state.clear();
        self.platform.hide_cursor();
        self.platform.hide_all_ripples();
    }

    pub fn apply(&mut self, event: OverlayEvent) -> Option<Duration> {
        let now = Instant::now();
        self.state.apply(event, now);
        self.sync_platform(now)
    }

    pub fn tick(&mut self) -> Option<Duration> {
        let now = Instant::now();
        self.sync_platform(now)
    }

    fn sync_platform(&mut self, now: Instant) -> Option<Duration> {
        self.state.prune(now);

        if let Some(cur) = self.state.cursor.clone() {
            let op = self.state.cursor_opacity(now);
            if op > 0.001 {
                let px_size = (CURSOR_LOGICAL_SIZE * cur.scale).round().max(16.0) as u32;
                let needed = (px_size as usize) * (px_size as usize) * 4;
                if self.cursor_buf.len() < needed {
                    self.cursor_buf.resize(needed, 0);
                }
                render_cursor_bitmap(
                    &mut self.cursor_buf,
                    px_size,
                    op,
                    cur.pressed_button,
                    platform::USES_BGRA,
                );
                self.platform.show_cursor(
                    cur.x,
                    cur.y,
                    cur.scale,
                    CURSOR_LOGICAL_SIZE,
                    CURSOR_HOTSPOT_LOGICAL,
                    px_size,
                    &self.cursor_buf[..needed],
                );
            } else {
                self.platform.hide_cursor();
            }
        } else {
            self.platform.hide_cursor();
        }

        let mut active_slots = [false; MAX_RIPPLES];
        for (slot, rip) in self.state.ripples.iter().take(MAX_RIPPLES).enumerate() {
            let progress = now.saturating_duration_since(rip.started_at).as_secs_f32()
                / RIPPLE_DURATION.as_secs_f32();
            if progress >= 1.0 {
                continue;
            }
            active_slots[slot] = true;
            let px_size = (RIPPLE_LOGICAL_SIZE * rip.scale).round().max(24.0) as u32;
            let needed = (px_size as usize) * (px_size as usize) * 4;
            if self.ripple_buf.len() < needed {
                self.ripple_buf.resize(needed, 0);
            }
            render_ripple_bitmap(
                &mut self.ripple_buf,
                px_size,
                progress,
                rip.kind,
                rip.clicks,
                platform::USES_BGRA,
            );
            self.platform.show_ripple(
                slot,
                rip.x,
                rip.y,
                rip.scale,
                RIPPLE_LOGICAL_SIZE,
                px_size,
                &self.ripple_buf[..needed],
            );
        }
        for (slot, active) in active_slots.iter().enumerate() {
            if !active {
                self.platform.hide_ripple(slot);
            }
        }

        self.state.next_tick_delay(now)
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use super::MAX_RIPPLES;
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::ptr::{null, null_mut};
    use std::sync::OnceLock;

    pub const USES_BGRA: bool = true;

    const WS_POPUP: u32 = 0x8000_0000;
    const WS_EX_TOPMOST: u32 = 0x0000_0008;
    const WS_EX_TRANSPARENT: u32 = 0x0000_0020;
    const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
    const WS_EX_LAYERED: u32 = 0x0008_0000;
    const WS_EX_NOACTIVATE: u32 = 0x0800_0000;

    const SW_HIDE: i32 = 0;
    const SW_SHOWNOACTIVATE: i32 = 4;
    const HWND_TOPMOST: *mut c_void = -1isize as *mut c_void;
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOACTIVATE: u32 = 0x0010;

    const WDA_EXCLUDEFROMCAPTURE: u32 = 0x0000_0011;
    const ULW_ALPHA: u32 = 0x0000_0002;
    const AC_SRC_OVER: u8 = 0x00;
    const AC_SRC_ALPHA: u8 = 0x01;
    const BI_RGB: u32 = 0;
    const DIB_RGB_COLORS: u32 = 0;
    const ERROR_CLASS_ALREADY_EXISTS: u32 = 1410;

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct Size {
        cx: i32,
        cy: i32,
    }

    #[repr(C)]
    struct BlendFunction {
        blend_op: u8,
        blend_flags: u8,
        source_constant_alpha: u8,
        alpha_format: u8,
    }

    #[repr(C)]
    struct BitmapInfoHeader {
        bi_size: u32,
        bi_width: i32,
        bi_height: i32,
        bi_planes: u16,
        bi_bit_count: u16,
        bi_compression: u32,
        bi_size_image: u32,
        bi_x_pels_per_meter: i32,
        bi_y_pels_per_meter: i32,
        bi_clr_used: u32,
        bi_clr_important: u32,
    }

    #[repr(C)]
    struct BitmapInfo {
        bmi_header: BitmapInfoHeader,
        bmi_colors: [u32; 1],
    }

    #[repr(C)]
    struct WndClassW {
        style: u32,
        lpfn_wnd_proc: Option<unsafe extern "system" fn(*mut c_void, u32, usize, isize) -> isize>,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: *mut c_void,
        h_icon: *mut c_void,
        h_cursor: *mut c_void,
        hbr_background: *mut c_void,
        lpsz_menu_name: *const u16,
        lpsz_class_name: *const u16,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(lp_module_name: *const u16) -> *mut c_void;
        fn GetLastError() -> u32;
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterClassW(lp_wnd_class: *const WndClassW) -> u16;
        fn DefWindowProcW(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> isize;
        fn CreateWindowExW(
            ex_style: u32,
            class_name: *const u16,
            window_name: *const u16,
            style: u32,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            hwnd_parent: *mut c_void,
            hmenu: *mut c_void,
            hinstance: *mut c_void,
            lpparam: *mut c_void,
        ) -> *mut c_void;
        fn DestroyWindow(hwnd: *mut c_void) -> i32;
        fn ShowWindow(hwnd: *mut c_void, cmd_show: i32) -> i32;
        fn SetWindowPos(
            hwnd: *mut c_void,
            hwnd_insert_after: *mut c_void,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> i32;
        fn SetWindowDisplayAffinity(hwnd: *mut c_void, dw_affinity: u32) -> i32;
        fn UpdateLayeredWindow(
            hwnd: *mut c_void,
            hdc_dst: *mut c_void,
            ppt_dst: *const Point,
            psize: *const Size,
            hdc_src: *mut c_void,
            ppt_src: *const Point,
            cr_key: u32,
            pblend: *const BlendFunction,
            flags: u32,
        ) -> i32;
        fn GetDC(hwnd: *mut c_void) -> *mut c_void;
        fn ReleaseDC(hwnd: *mut c_void, hdc: *mut c_void) -> i32;
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
        fn DeleteDC(hdc: *mut c_void) -> i32;
        fn CreateDIBSection(
            hdc: *mut c_void,
            pbmi: *const BitmapInfo,
            usage: u32,
            ppv_bits: *mut *mut c_void,
            h_section: *mut c_void,
            offset: u32,
        ) -> *mut c_void;
        fn SelectObject(hdc: *mut c_void, h: *mut c_void) -> *mut c_void;
        fn DeleteObject(ho: *mut c_void) -> i32;
    }

    fn class_name_utf16() -> &'static [u16] {
        static NAME: OnceLock<Vec<u16>> = OnceLock::new();
        NAME.get_or_init(|| {
            "DeskBridgeOverlayWindow\0".encode_utf16().collect()
        })
    }

    fn ensure_window_class() -> *mut c_void {
        static INIT: OnceLock<usize> = OnceLock::new();
        let hinst = *INIT.get_or_init(|| unsafe {
            let hinst = GetModuleHandleW(null());
            let wc = WndClassW {
                style: 0,
                lpfn_wnd_proc: Some(DefWindowProcW),
                cb_cls_extra: 0,
                cb_wnd_extra: 0,
                h_instance: hinst,
                h_icon: null_mut(),
                h_cursor: null_mut(),
                hbr_background: null_mut(),
                lpsz_menu_name: null(),
                lpsz_class_name: class_name_utf16().as_ptr(),
            };
            let atom = RegisterClassW(&wc);
            if atom == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return 0;
            }
            hinst as usize
        });
        hinst as *mut c_void
    }

    struct LayeredWindow {
        hwnd: *mut c_void,
        mem_dc: *mut c_void,
        dib: *mut c_void,
        old_obj: *mut c_void,
        bits: *mut u8,
        dib_size: u32,
        visible: bool,
    }

    impl LayeredWindow {
        fn new() -> Option<Self> {
            let hinst = ensure_window_class();
            let empty_title: [u16; 1] = [0];
            unsafe {
                let ex_style = WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE;
                let hwnd = CreateWindowExW(
                    ex_style,
                    class_name_utf16().as_ptr(),
                    empty_title.as_ptr(),
                    WS_POPUP,
                    0,
                    0,
                    1,
                    1,
                    null_mut(),
                    null_mut(),
                    hinst,
                    null_mut(),
                );
                if hwnd.is_null() {
                    return None;
                }
                // Exclude overlay from DXGI/GDI screen capture on Windows 10 2004+ (ignored silently on older builds)
                let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
                let screen_dc = GetDC(null_mut());
                let mem_dc = CreateCompatibleDC(screen_dc);
                let _ = ReleaseDC(null_mut(), screen_dc);
                if mem_dc.is_null() {
                    let _ = DestroyWindow(hwnd);
                    return None;
                }
                Some(Self {
                    hwnd,
                    mem_dc,
                    dib: null_mut(),
                    old_obj: null_mut(),
                    bits: null_mut(),
                    dib_size: 0,
                    visible: false,
                })
            }
        }

        fn ensure_dib(&mut self, size_px: u32) -> bool {
            if self.dib_size == size_px && !self.dib.is_null() && !self.bits.is_null() {
                return true;
            }
            unsafe {
                if !self.old_obj.is_null() {
                    SelectObject(self.mem_dc, self.old_obj);
                    self.old_obj = null_mut();
                }
                if !self.dib.is_null() {
                    DeleteObject(self.dib);
                    self.dib = null_mut();
                    self.bits = null_mut();
                    self.dib_size = 0;
                }
                let bmi = BitmapInfo {
                    bmi_header: BitmapInfoHeader {
                        bi_size: size_of::<BitmapInfoHeader>() as u32,
                        bi_width: size_px as i32,
                        bi_height: -(size_px as i32), // top-down
                        bi_planes: 1,
                        bi_bit_count: 32,
                        bi_compression: BI_RGB,
                        bi_size_image: 0,
                        bi_x_pels_per_meter: 0,
                        bi_y_pels_per_meter: 0,
                        bi_clr_used: 0,
                        bi_clr_important: 0,
                    },
                    bmi_colors: [0],
                };
                let screen_dc = GetDC(null_mut());
                let mut pv_bits: *mut c_void = null_mut();
                let dib = CreateDIBSection(
                    screen_dc,
                    &bmi,
                    DIB_RGB_COLORS,
                    &mut pv_bits,
                    null_mut(),
                    0,
                );
                let _ = ReleaseDC(null_mut(), screen_dc);
                if dib.is_null() || pv_bits.is_null() {
                    if !dib.is_null() {
                        DeleteObject(dib);
                    }
                    return false;
                }
                self.old_obj = SelectObject(self.mem_dc, dib);
                self.dib = dib;
                self.bits = pv_bits as *mut u8;
                self.dib_size = size_px;
                true
            }
        }

        fn update(&mut self, left: i32, top: i32, size_px: u32, bgra: &[u8]) {
            if !self.ensure_dib(size_px) {
                return;
            }
            let len = (size_px as usize) * (size_px as usize) * 4;
            if bgra.len() < len {
                return;
            }
            unsafe {
                std::ptr::copy_nonoverlapping(bgra.as_ptr(), self.bits, len);
                let pt_dst = Point { x: left, y: top };
                let size = Size {
                    cx: size_px as i32,
                    cy: size_px as i32,
                };
                let pt_src = Point { x: 0, y: 0 };
                let blend = BlendFunction {
                    blend_op: AC_SRC_OVER,
                    blend_flags: 0,
                    source_constant_alpha: 255,
                    alpha_format: AC_SRC_ALPHA,
                };
                let screen_dc = GetDC(null_mut());
                let _ = UpdateLayeredWindow(
                    self.hwnd,
                    screen_dc,
                    &pt_dst,
                    &size,
                    self.mem_dc,
                    &pt_src,
                    0,
                    &blend,
                    ULW_ALPHA,
                );
                let _ = ReleaseDC(null_mut(), screen_dc);
                if !self.visible {
                    let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                    self.visible = true;
                }
                let _ = SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }

        fn hide(&mut self) {
            if self.visible {
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                }
                self.visible = false;
            }
        }
    }

    impl Drop for LayeredWindow {
        fn drop(&mut self) {
            unsafe {
                if !self.old_obj.is_null() {
                    let _ = SelectObject(self.mem_dc, self.old_obj);
                }
                if !self.dib.is_null() {
                    let _ = DeleteObject(self.dib);
                }
                if !self.mem_dc.is_null() {
                    let _ = DeleteDC(self.mem_dc);
                }
                if !self.hwnd.is_null() {
                    let _ = DestroyWindow(self.hwnd);
                }
            }
        }
    }

    pub struct PlatformOverlay {
        cursor_win: Option<LayeredWindow>,
        ripple_wins: [Option<LayeredWindow>; MAX_RIPPLES],
    }

    impl PlatformOverlay {
        pub fn new() -> Self {
            Self {
                cursor_win: None,
                ripple_wins: std::array::from_fn(|_| None),
            }
        }

        pub fn show_cursor(
            &mut self,
            x: f64,
            y: f64,
            scale: f32,
            _logical_size: f32,
            hotspot_logical: f32,
            size_px: u32,
            pixels: &[u8],
        ) {
            if self.cursor_win.is_none() {
                self.cursor_win = LayeredWindow::new();
            }
            if let Some(win) = &mut self.cursor_win {
                let offset = (hotspot_logical * scale).round() as i32;
                let left = x.round() as i32 - offset;
                let top = y.round() as i32 - offset;
                win.update(left, top, size_px, pixels);
            }
        }

        pub fn hide_cursor(&mut self) {
            if let Some(win) = &mut self.cursor_win {
                win.hide();
            }
        }

        pub fn show_ripple(
            &mut self,
            slot: usize,
            x: f64,
            y: f64,
            _scale: f32,
            _logical_size: f32,
            size_px: u32,
            pixels: &[u8],
        ) {
            let Some(cell) = self.ripple_wins.get_mut(slot) else {
                return;
            };
            if cell.is_none() {
                *cell = LayeredWindow::new();
            }
            if let Some(win) = cell {
                let half = (size_px as i32) / 2;
                let left = x.round() as i32 - half;
                let top = y.round() as i32 - half;
                win.update(left, top, size_px, pixels);
            }
        }

        pub fn hide_ripple(&mut self, slot: usize) {
            if let Some(Some(win)) = self.ripple_wins.get_mut(slot) {
                win.hide();
            }
        }

        pub fn hide_all_ripples(&mut self) {
            for cell in &mut self.ripple_wins {
                if let Some(win) = cell {
                    win.hide();
                }
            }
        }
    }

    #[cfg(test)]
    mod win_abi_tests {
        use super::*;
        #[test]
        fn win32_struct_sizes_match_sdk() {
            assert_eq!(size_of::<Point>(), 8);
            assert_eq!(size_of::<Size>(), 8);
            assert_eq!(size_of::<BlendFunction>(), 4);
            assert_eq!(size_of::<BitmapInfoHeader>(), 40);
            assert_eq!(size_of::<BitmapInfo>(), 44);
            assert_eq!(
                size_of::<WndClassW>(),
                if cfg!(target_pointer_width = "64") { 72 } else { 40 }
            );
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::{cg_rect_to_appkit, MAX_RIPPLES};
    use core_graphics::display::CGDisplay;
    use objc2::rc::Retained;
    use objc2::{AnyThread, MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{
        NSBackingStoreType, NSBitmapFormat, NSBitmapImageRep, NSColor, NSDeviceRGBColorSpace,
        NSImage, NSImageScaling, NSImageView, NSWindow, NSWindowCollectionBehavior,
        NSWindowSharingType, NSWindowStyleMask,
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize};

    pub const USES_BGRA: bool = false;

    // Above context menus (NSPopUpMenuWindowLevel = 101) so right-click ripples are visible
    const OVERLAY_WINDOW_LEVEL: isize = 102;

    fn main_display_height() -> f64 {
        CGDisplay::main().bounds().size.height
    }

    struct MacOverlayWindow {
        window: Retained<NSWindow>,
        image_view: Retained<NSImageView>,
        visible: bool,
    }

    impl MacOverlayWindow {
        fn new(mtm: MainThreadMarker) -> Self {
            let init_rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0));
            let window = unsafe {
                NSWindow::initWithContentRect_styleMask_backing_defer(
                    NSWindow::alloc(mtm),
                    init_rect,
                    NSWindowStyleMask::Borderless,
                    NSBackingStoreType::Buffered,
                    false,
                )
            };
            unsafe {
                window.setReleasedWhenClosed(false);
            }
            window.setOpaque(false);
            window.setBackgroundColor(Some(&NSColor::clearColor()));
            window.setHasShadow(false);
            window.setIgnoresMouseEvents(true);
            window.setLevel(OVERLAY_WINDOW_LEVEL);
            window.setSharingType(NSWindowSharingType::None);
            window.setCollectionBehavior(
                NSWindowCollectionBehavior::CanJoinAllSpaces
                    | NSWindowCollectionBehavior::FullScreenAuxiliary
                    | NSWindowCollectionBehavior::Stationary
                    | NSWindowCollectionBehavior::IgnoresCycle,
            );

            let image_view = NSImageView::initWithFrame(NSImageView::alloc(mtm), init_rect);
            image_view.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
            window.setContentView(Some(&image_view));

            Self {
                window,
                image_view,
                visible: false,
            }
        }

        fn update(&mut self, cg_x: f64, cg_y: f64, logical_size: f32, size_px: u32, rgba: &[u8]) {
            let expected = (size_px as usize) * (size_px as usize) * 4;
            if rgba.len() < expected || size_px == 0 {
                return;
            }
            let w_px = size_px as isize;
            let row_bytes = (size_px as isize) * 4;

            let Some(rep) = (unsafe {
                NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(
                    NSBitmapImageRep::alloc(),
                    std::ptr::null_mut(),
                    w_px,
                    w_px,
                    8,
                    4,
                    true,
                    false,
                    NSDeviceRGBColorSpace,
                    NSBitmapFormat::empty(),
                    row_bytes,
                    32,
                )
            }) else {
                return;
            };

            let dst_ptr = rep.bitmapData();
            if dst_ptr.is_null() {
                return;
            }
            let dst_stride = rep.bytesPerRow() as usize;
            let src_stride = (size_px as usize) * 4;
            unsafe {
                if dst_stride == src_stride {
                    std::ptr::copy_nonoverlapping(rgba.as_ptr(), dst_ptr, expected);
                } else {
                    for row in 0..(size_px as usize) {
                        std::ptr::copy_nonoverlapping(
                            rgba.as_ptr().add(row * src_stride),
                            dst_ptr.add(row * dst_stride),
                            src_stride,
                        );
                    }
                }
            }

            let logical = logical_size as f64;
            let image = NSImage::initWithSize(NSImage::alloc(), NSSize::new(logical, logical));
            image.addRepresentation(&rep);
            self.image_view.setImage(Some(&image));

            let main_h = main_display_height();
            let (ax, ay, aw, ah) = cg_rect_to_appkit(main_h, cg_x, cg_y, logical, logical);
            let frame = NSRect::new(NSPoint::new(ax, ay), NSSize::new(aw, ah));
            self.window.setFrame_display(frame, true);
            if !self.visible {
                self.window.orderFrontRegardless();
                self.visible = true;
            }
        }

        fn hide(&mut self) {
            if self.visible {
                self.window.orderOut(None);
                self.visible = false;
            }
        }
    }

    pub struct PlatformOverlay {
        cursor_win: Option<MacOverlayWindow>,
        ripple_wins: [Option<MacOverlayWindow>; MAX_RIPPLES],
    }

    impl PlatformOverlay {
        pub fn new() -> Self {
            Self {
                cursor_win: None,
                ripple_wins: std::array::from_fn(|_| None),
            }
        }

        pub fn show_cursor(
            &mut self,
            x: f64,
            y: f64,
            _scale: f32,
            logical_size: f32,
            hotspot_logical: f32,
            size_px: u32,
            pixels: &[u8],
        ) {
            if self.cursor_win.is_none() {
                if let Some(mtm) = MainThreadMarker::new() {
                    self.cursor_win = Some(MacOverlayWindow::new(mtm));
                }
            }
            if let Some(win) = &mut self.cursor_win {
                let cg_x = x - hotspot_logical as f64;
                let cg_y = y - hotspot_logical as f64;
                win.update(cg_x, cg_y, logical_size, size_px, pixels);
            }
        }

        pub fn hide_cursor(&mut self) {
            if let Some(win) = &mut self.cursor_win {
                win.hide();
            }
        }

        pub fn show_ripple(
            &mut self,
            slot: usize,
            x: f64,
            y: f64,
            _scale: f32,
            logical_size: f32,
            size_px: u32,
            pixels: &[u8],
        ) {
            let Some(cell) = self.ripple_wins.get_mut(slot) else {
                return;
            };
            if cell.is_none() {
                if let Some(mtm) = MainThreadMarker::new() {
                    *cell = Some(MacOverlayWindow::new(mtm));
                }
            }
            if let Some(win) = cell {
                let half = logical_size as f64 * 0.5;
                win.update(x - half, y - half, logical_size, size_px, pixels);
            }
        }

        pub fn hide_ripple(&mut self, slot: usize) {
            if let Some(Some(win)) = self.ripple_wins.get_mut(slot) {
                win.hide();
            }
        }

        pub fn hide_all_ripples(&mut self) {
            for cell in &mut self.ripple_wins {
                if let Some(win) = cell {
                    win.hide();
                }
            }
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
mod platform {
    pub const USES_BGRA: bool = false;

    pub struct PlatformOverlay;

    impl PlatformOverlay {
        pub fn new() -> Self {
            Self
        }
        pub fn show_cursor(
            &mut self,
            _x: f64,
            _y: f64,
            _scale: f32,
            _logical_size: f32,
            _hotspot_logical: f32,
            _size_px: u32,
            _pixels: &[u8],
        ) {
        }
        pub fn hide_cursor(&mut self) {}
        pub fn show_ripple(
            &mut self,
            _slot: usize,
            _x: f64,
            _y: f64,
            _scale: f32,
            _logical_size: f32,
            _size_px: u32,
            _pixels: &[u8],
        ) {
        }
        pub fn hide_ripple(&mut self, _slot: usize) {}
        pub fn hide_all_ripples(&mut self) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_and_ripple_state_lifecycle_and_prefs() {
        let t0 = Instant::now();
        let mut st = OverlayState::default();

        st.apply(
            OverlayEvent::Move {
                x: 100.0,
                y: 200.0,
                scale: 2.0,
            },
            t0,
        );
        assert_eq!(st.cursor_opacity(t0), 1.0);
        assert_eq!(st.next_tick_delay(t0), Some(CURSOR_FADE_START));

        // During fade-out window (2.75s idle) opacity is 0.5 and animates at 60 FPS
        let t_fade = t0 + Duration::from_millis(2750);
        let op = st.cursor_opacity(t_fade);
        assert!((op - 0.5).abs() < 0.02, "expected ~0.5 opacity, got {op}");
        assert_eq!(st.next_tick_delay(t_fade), Some(ANIMATION_FRAME_INTERVAL));

        // After idle timeout cursor is pruned and event loop sleeps
        let t_expired = t0 + CURSOR_IDLE_TIMEOUT + Duration::from_millis(50);
        st.prune(t_expired);
        assert!(st.cursor.is_none());
        assert_eq!(st.next_tick_delay(t_expired), None);

        // Held mouse button keeps cursor visible past idle timeout
        st.apply(
            OverlayEvent::Down {
                x: 150.0,
                y: 250.0,
                scale: 1.0,
                button: "right".into(),
                clicks: 2,
            },
            t0,
        );
        assert_eq!(st.ripples.len(), 1);
        assert_eq!(st.ripples[0].kind, ClickKind::Right);
        assert_eq!(st.ripples[0].clicks, 2);
        assert_eq!(st.cursor_opacity(t_expired), 1.0);

        // Releasing a different button keeps the active pressed state intact
        st.apply(
            OverlayEvent::Up {
                x: 150.0,
                y: 250.0,
                scale: 1.0,
                button: "left".into(),
            },
            t0,
        );
        assert_eq!(st.cursor.as_ref().unwrap().pressed_button, Some(ClickKind::Right));
        st.apply(
            OverlayEvent::Up {
                x: 150.0,
                y: 250.0,
                scale: 1.0,
                button: "right".into(),
            },
            t0,
        );
        assert_eq!(st.cursor.as_ref().unwrap().pressed_button, None);

        // Ripple expires after RIPPLE_DURATION
        st.prune(t0 + RIPPLE_DURATION);
        assert!(st.ripples.is_empty());

        // Cap at MAX_RIPPLES
        for i in 0..10 {
            st.apply(
                OverlayEvent::Down {
                    x: i as f64 * 10.0,
                    y: 10.0,
                    scale: 1.0,
                    button: "left".into(),
                    clicks: 1,
                },
                t0,
            );
        }
        assert_eq!(st.ripples.len(), MAX_RIPPLES);

        // Non-finite coords are ignored safely
        st.apply(
            OverlayEvent::Move {
                x: f64::NAN,
                y: 10.0,
                scale: 1.0,
            },
            t0,
        );
        assert_eq!(st.cursor.as_ref().unwrap().x, 90.0);

        // Disabling prefs clears immediately
        st.set_prefs(false, false);
        assert!(st.cursor.is_none());
        assert!(st.ripples.is_empty());
    }

    #[test]
    fn rendered_cursor_and_ripple_are_premultiplied_and_visible() {
        let cur_sz = 44u32;
        let mut cur_buf = vec![0u8; (cur_sz * cur_sz * 4) as usize];
        render_cursor_bitmap(&mut cur_buf, cur_sz, 1.0, Some(ClickKind::Left), false);
        let mut non_zero = 0usize;
        for px in cur_buf.chunks_exact(4) {
            assert!(px[0] <= px[3] && px[1] <= px[3] && px[2] <= px[3]);
            if px[3] > 200 {
                non_zero += 1;
            }
        }
        assert!(non_zero > 80, "cursor arrow should have opaque pixels");

        // BGRA byte order check for right-click amber ripple
        let rip_sz = 80u32;
        let mut rip_buf = vec![0u8; (rip_sz * rip_sz * 4) as usize];
        render_ripple_bitmap(&mut rip_buf, rip_sz, 0.3, ClickKind::Right, 2, true);
        let mut amber_pixels = 0usize;
        for px in rip_buf.chunks_exact(4) {
            assert!(px[0] <= px[3] && px[1] <= px[3] && px[2] <= px[3]);
            // In BGRA, amber (R=245, G=158, B=11) has R > G > B
            if px[3] > 100 && px[2] > px[1] && px[1] > px[0] {
                amber_pixels += 1;
            }
        }
        assert!(amber_pixels > 50, "amber right-click ripple should render pixels");

        // At progress >= 1.0 buffer must be fully transparent
        render_ripple_bitmap(&mut rip_buf, rip_sz, 1.0, ClickKind::Left, 1, false);
        assert!(rip_buf.iter().all(|&b| b == 0));
    }

    #[test]
    fn macos_cg_rect_converts_multi_monitor_coords() {
        // Primary 1440x900 display: top-left (0, 0) -> AppKit y = 900 - 44 = 856
        assert_eq!(cg_rect_to_appkit(900.0, 0.0, 0.0, 44.0, 44.0), (0.0, 856.0, 44.0, 44.0));
        // Bottom edge of primary display
        assert_eq!(cg_rect_to_appkit(900.0, 100.0, 856.0, 44.0, 44.0), (100.0, 0.0, 44.0, 44.0));
        // Secondary display positioned above primary (cg_y = -1080)
        assert_eq!(cg_rect_to_appkit(900.0, 200.0, -1080.0, 44.0, 44.0), (200.0, 1936.0, 44.0, 44.0));
        // Secondary display positioned left & below primary
        assert_eq!(cg_rect_to_appkit(900.0, -1920.0, 900.0, 80.0, 80.0), (-1920.0, -80.0, 80.0, 80.0));
    }
}
