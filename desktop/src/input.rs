use crate::capture::{list_displays, DisplayInfo};
use crate::protocol::{ModifiersState, OsPermissionsGranted};
use std::sync::Mutex;

#[derive(Debug, Clone)]
pub struct ActionOutcome {
    pub ok: bool,
    pub message: String,
}

impl ActionOutcome {
    pub fn ok(message: impl Into<String>) -> Self {
        Self {
            ok: true,
            message: message.into(),
        }
    }

    pub fn fail(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum ElevationLaunchResult {
    Launched,
    Canceled,
    Failed(String),
}

#[derive(Debug, Clone)]
pub enum PreparedRemoteElevation {
    Immediate(ActionOutcome),
    RunElevated {
        exe: std::path::PathBuf,
        args: Vec<String>,
        wait_for_exit: bool,
        use_runas_uac: bool,
        can_elevate: bool,
        initial_message: String,
    },
}

pub fn prepare_remote_elevation(
    action: &str,
    session_code: &str,
    server_url: Option<&str>,
    psk: Option<&str>,
) -> PreparedRemoteElevation {
    #[cfg(target_os = "windows")]
    {
        os::prepare_remote_elevation(action, session_code, server_url, psk)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (action, session_code, server_url, psk);
        PreparedRemoteElevation::Immediate(ActionOutcome::fail(if cfg!(target_os = "macos") {
            "macOS uses Screen Recording & Accessibility permissions instead of Windows UAC elevation."
        } else {
            "Windows UAC elevation is only supported on Windows Guests."
        }))
    }
}

pub fn execute_prepared_elevation(
    exe: &std::path::Path,
    args: &[String],
    wait_for_exit: bool,
    use_runas_uac: bool,
) -> ElevationLaunchResult {
    #[cfg(target_os = "windows")]
    {
        os::execute_prepared_elevation(exe, args, wait_for_exit, use_runas_uac)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (exe, args, wait_for_exit, use_runas_uac);
        ElevationLaunchResult::Failed("Unsupported on this OS".into())
    }
}

pub fn is_process_elevated() -> bool {
    os::is_process_elevated()
}

pub fn can_process_elevate() -> bool {
    os::can_process_elevate()
}

pub struct InputController {
    state: Mutex<InputState>,
}

#[derive(Default)]
struct InputState {
    left_down: bool,
    right_down: bool,
    middle_down: bool,
    back_down: bool,
    forward_down: bool,
    dpi_initialized: bool,
    displays: Vec<DisplayInfo>,
    pressed_keys: Vec<(String, String)>,
    synthetic_modifiers: Vec<String>,
}

fn is_modifier_code(code: &str) -> bool {
    matches!(
        code,
        "ControlLeft"
            | "ControlRight"
            | "ShiftLeft"
            | "ShiftRight"
            | "AltLeft"
            | "AltRight"
            | "MetaLeft"
            | "MetaRight"
    )
}

impl InputState {
    /// Plans modifier synthesis and key tracking for an incoming remote key event.
    /// Returns `(pre_press_modifiers, emit_main_key, post_release_modifiers)`.
    fn plan_key_event(
        &mut self,
        down: bool,
        code: &str,
        key: &str,
        modifiers: &ModifiersState,
        synthesize_modifiers: bool,
        has_vk: bool,
    ) -> (Vec<&'static str>, bool, Vec<String>) {
        let is_mod = is_modifier_code(code);
        if is_mod {
            if down {
                let was_synthetic = self.synthetic_modifiers.iter().any(|c| c == code);
                self.synthetic_modifiers.retain(|c| c != code);
                if !code.is_empty() && !self.pressed_keys.iter().any(|(c, _)| c == code) {
                    if self.pressed_keys.len() >= 32 {
                        self.pressed_keys.remove(0);
                    }
                    self.pressed_keys.push((code.to_string(), key.to_string()));
                }
                return (Vec::new(), !was_synthetic, Vec::new());
            } else {
                self.pressed_keys.retain(|(c, _)| c != code);
                self.synthetic_modifiers.retain(|c| c != code);
                return (Vec::new(), true, Vec::new());
            }
        }

        if down {
            if !code.is_empty() && !self.pressed_keys.iter().any(|(c, _)| c == code) {
                if self.pressed_keys.len() >= 32 {
                    self.pressed_keys.remove(0);
                }
                self.pressed_keys.push((code.to_string(), key.to_string()));
            }
            let mut pre_press = Vec::new();
            if synthesize_modifiers && has_vk {
                for (active, left, right) in [
                    (modifiers.ctrl, "ControlLeft", "ControlRight"),
                    (modifiers.alt, "AltLeft", "AltRight"),
                    (modifiers.shift, "ShiftLeft", "ShiftRight"),
                    (modifiers.meta, "MetaLeft", "MetaRight"),
                ] {
                    let already_held = self
                        .pressed_keys
                        .iter()
                        .any(|(c, _)| c == left || c == right)
                        || self
                            .synthetic_modifiers
                            .iter()
                            .any(|c| c == left || c == right);
                    if active && !already_held {
                        self.synthetic_modifiers.push(left.to_string());
                        pre_press.push(left);
                    }
                }
            }
            (pre_press, true, Vec::new())
        } else {
            self.pressed_keys.retain(|(c, _)| c != code);
            let mut post_release = Vec::new();
            if !self.synthetic_modifiers.is_empty()
                && !self.pressed_keys.iter().any(|(c, _)| !is_modifier_code(c))
            {
                post_release = std::mem::take(&mut self.synthetic_modifiers);
                post_release.reverse();
            }
            (Vec::new(), true, post_release)
        }
    }
}

impl Default for InputController {
    fn default() -> Self {
        Self::new()
    }
}

/// Maps normalized display coordinates in [0.0, 1.0] to virtual-screen coordinates within `display`.
pub fn map_norm_to_display(norm_x: f64, norm_y: f64, display: Option<&DisplayInfo>) -> (f64, f64) {
    let safe_x = if norm_x.is_finite() { norm_x.clamp(0.0, 1.0) } else { 0.5 };
    let safe_y = if norm_y.is_finite() { norm_y.clamp(0.0, 1.0) } else { 0.5 };
    if let Some(d) = display {
        let span_x = d.width.saturating_sub(1) as f64;
        let span_y = d.height.saturating_sub(1) as f64;
        (d.x as f64 + safe_x * span_x, d.y as f64 + safe_y * span_y)
    } else {
        (safe_x * 1919.0, safe_y * 1079.0)
    }
}

impl InputController {
    pub fn new() -> Self {
        let ctrl = Self {
            state: Mutex::new(InputState::default()),
        };
        ctrl.ensure_dpi_aware();
        ctrl
    }

    pub fn ensure_dpi_aware(&self) {
        let mut st = self.state.lock().expect("input lock");
        if st.dpi_initialized {
            return;
        }
        st.dpi_initialized = true;
        #[cfg(target_os = "windows")]
        crate::win_capture::enable_per_monitor_dpi_awareness();
    }

    pub fn update_displays(&self, displays: Vec<DisplayInfo>) {
        if displays.is_empty() {
            return;
        }
        let mut st = self.state.lock().expect("input lock");
        st.displays = displays;
    }

    pub fn check_permissions(&self) -> OsPermissionsGranted {
        os::check_permissions()
    }

    pub fn request_permissions(&self) -> OsPermissionsGranted {
        os::request_permissions()
    }

    fn map_normalized_to_screen(
        &self,
        st: &mut InputState,
        norm_x: f64,
        norm_y: f64,
        display_id: Option<&str>,
    ) -> (f64, f64, f32) {
        if st.displays.is_empty() {
            st.displays = list_displays();
        }
        let target: Option<&DisplayInfo> = display_id
            .and_then(|id| st.displays.iter().find(|d| d.id == id))
            .or_else(|| st.displays.iter().find(|d| d.is_primary))
            .or_else(|| st.displays.first());
        let (x, y) = map_norm_to_display(norm_x, norm_y, target);
        let scale = target
            .map(|d| d.scale_factor)
            .filter(|s| s.is_finite() && *s > 0.0)
            .unwrap_or(1.0);
        (x, y, scale)
    }

    pub fn mouse_move(&self, norm_x: f64, norm_y: f64, display_id: Option<&str>) -> (f64, f64, f32) {
        let mut st = self.state.lock().expect("input lock");
        let (x, y, scale) = self.map_normalized_to_screen(&mut st, norm_x, norm_y, display_id);
        os::mouse_move(x, y, st.left_down, st.right_down, st.middle_down);
        (x, y, scale)
    }

    pub fn mouse_down(
        &self,
        norm_x: f64,
        norm_y: f64,
        button: &str,
        clicks: u32,
        display_id: Option<&str>,
    ) -> (f64, f64, f32) {
        let mut st = self.state.lock().expect("input lock");
        let (x, y, scale) = self.map_normalized_to_screen(&mut st, norm_x, norm_y, display_id);
        match button {
            "right" => st.right_down = true,
            "middle" => st.middle_down = true,
            "back" | "x1" => st.back_down = true,
            "forward" | "x2" => st.forward_down = true,
            _ => st.left_down = true,
        }
        os::mouse_button(x, y, button, true, clicks.max(1));
        (x, y, scale)
    }

    pub fn mouse_up(
        &self,
        norm_x: f64,
        norm_y: f64,
        button: &str,
        display_id: Option<&str>,
    ) -> (f64, f64, f32) {
        let mut st = self.state.lock().expect("input lock");
        let (x, y, scale) = self.map_normalized_to_screen(&mut st, norm_x, norm_y, display_id);
        match button {
            "right" => st.right_down = false,
            "middle" => st.middle_down = false,
            "back" | "x1" => st.back_down = false,
            "forward" | "x2" => st.forward_down = false,
            _ => st.left_down = false,
        }
        os::mouse_button(x, y, button, false, 1);
        (x, y, scale)
    }

    pub fn mouse_wheel(
        &self,
        norm_x: f64,
        norm_y: f64,
        delta_x: f64,
        delta_y: f64,
        display_id: Option<&str>,
    ) -> (f64, f64, f32) {
        let mut st = self.state.lock().expect("input lock");
        let (x, y, scale) = self.map_normalized_to_screen(&mut st, norm_x, norm_y, display_id);
        let dx = if delta_x.is_finite() { delta_x.round() as i32 } else { 0 };
        let dy = if delta_y.is_finite() { delta_y.round() as i32 } else { 0 };
        os::mouse_wheel(x, y, dx, dy, st.left_down, st.right_down, st.middle_down);
        (x, y, scale)
    }

    pub fn mouse_drag(
        &self,
        from_x: f64,
        from_y: f64,
        to_x: f64,
        to_y: f64,
        button: &str,
        steps: u32,
        display_id: Option<&str>,
    ) {
        let safe_steps = steps.clamp(2, 40);
        self.mouse_move(from_x, from_y, display_id);
        self.mouse_down(from_x, from_y, button, 1, display_id);
        for i in 1..=safe_steps {
            let t = i as f64 / safe_steps as f64;
            let cx = from_x + (to_x - from_x) * t;
            let cy = from_y + (to_y - from_y) * t;
            std::thread::sleep(std::time::Duration::from_millis(10));
            self.mouse_move(cx, cy, display_id);
        }
        self.mouse_up(to_x, to_y, button, display_id);
    }

    pub fn key_event(&self, down: bool, code: &str, key: &str, modifiers: &ModifiersState) {
        #[cfg(target_os = "windows")]
        let (synthesize_modifiers, has_vk) = (true, os::map_vk(code).is_some());
        #[cfg(not(target_os = "windows"))]
        let (synthesize_modifiers, has_vk) = (false, false);

        let (pre_press, emit_main, post_release) = {
            let mut st = self.state.lock().expect("input lock");
            st.plan_key_event(down, code, key, modifiers, synthesize_modifiers, has_vk)
        };
        for m_code in pre_press {
            os::key_event(true, m_code, "", modifiers);
        }
        if emit_main {
            os::key_event(down, code, key, modifiers);
        }
        if !post_release.is_empty() {
            let empty_mods = ModifiersState::default();
            for m_code in post_release {
                os::key_event(false, &m_code, "", &empty_mods);
            }
        }
    }

    pub fn release_all_inputs(&self) {
        let (pressed, left, right, middle, back, forward, target) = {
            let mut st = self.state.lock().expect("input lock");
            let pressed = std::mem::take(&mut st.pressed_keys);
            st.synthetic_modifiers.clear();
            let l = std::mem::replace(&mut st.left_down, false);
            let r = std::mem::replace(&mut st.right_down, false);
            let m = std::mem::replace(&mut st.middle_down, false);
            let b = std::mem::replace(&mut st.back_down, false);
            let f = std::mem::replace(&mut st.forward_down, false);
            if st.displays.is_empty() {
                st.displays = list_displays();
            }
            let target = st
                .displays
                .iter()
                .find(|d| d.is_primary)
                .or_else(|| st.displays.first())
                .cloned();
            (pressed, l, r, m, b, f, target)
        };
        #[cfg(target_os = "windows")]
        {
            let _ = target;
            if left {
                os::mouse_button_release_in_place("left");
            }
            if right {
                os::mouse_button_release_in_place("right");
            }
            if middle {
                os::mouse_button_release_in_place("middle");
            }
            if back {
                os::mouse_button_release_in_place("back");
            }
            if forward {
                os::mouse_button_release_in_place("forward");
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let (x, y) = map_norm_to_display(0.5, 0.5, target.as_ref());
            if left {
                os::mouse_button(x, y, "left", false, 1);
            }
            if right {
                os::mouse_button(x, y, "right", false, 1);
            }
            if middle {
                os::mouse_button(x, y, "middle", false, 1);
            }
            if back {
                os::mouse_button(x, y, "back", false, 1);
            }
            if forward {
                os::mouse_button(x, y, "forward", false, 1);
            }
        }
        let mods = ModifiersState::default();
        let (mut pressed_mods, mut pressed_non_mods): (Vec<_>, Vec<_>) = pressed
            .into_iter()
            .partition(|(code, _)| is_modifier_code(code));
        pressed_non_mods.reverse();
        pressed_mods.reverse();
        for (code, key) in pressed_non_mods.into_iter().chain(pressed_mods.into_iter()) {
            os::key_event(false, &code, &key, &mods);
        }
        for code in [
            "ControlLeft",
            "ControlRight",
            "ShiftLeft",
            "ShiftRight",
            "AltLeft",
            "AltRight",
            "MetaLeft",
            "MetaRight",
        ] {
            os::key_event(false, code, "", &mods);
        }
    }

    pub fn type_text(&self, text: &str) {
        os::type_text(text);
    }

    pub fn key_combo(&self, modifiers: &[String], code: &str) -> ActionOutcome {
        os::key_combo(modifiers, code)
    }

    pub fn set_input_locked(&self, locked: bool) -> ActionOutcome {
        os::set_input_locked(locked)
    }

    pub fn special_action(
        &self,
        action: &str,
        session_code: &str,
        server_url: Option<&str>,
        psk: Option<&str>,
    ) -> ActionOutcome {
        os::special_action(action, session_code, server_url, psk)
    }
}

#[cfg(target_os = "windows")]
mod os {
    use super::{ActionOutcome, ElevationLaunchResult, PreparedRemoteElevation};
    use crate::config::app_data_dir;
    use crate::protocol::{ModifiersState, OsPermissionsGranted};
    use std::ffi::OsStr;
    use std::mem::size_of;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::{mpsc, OnceLock};
    use windows::core::{s, w};
    use windows::Win32::Foundation::FreeLibrary;
    use windows::Win32::System::LibraryLoader::{
        GetModuleHandleW, GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, POINT};
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Shutdown::LockWorkStation;
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetExitCodeProcess, OpenProcessToken, WaitForSingleObject,
    };
    use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
        KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC,
        MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
        MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN,
        MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN,
        MOUSEEVENTF_XUP, MOUSEINPUT,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
    };

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const XBUTTON1: u32 = 0x0001;
    const XBUTTON2: u32 = 0x0002;

    pub fn is_process_elevated() -> bool {
        unsafe {
            let mut token: HANDLE = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return false;
            }
            let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
            let mut ret_len: u32 = 0;
            let ok = GetTokenInformation(
                token,
                TokenElevation,
                (&mut elevation as *mut TOKEN_ELEVATION).cast(),
                size_of::<TOKEN_ELEVATION>() as u32,
                &mut ret_len,
            );
            let _ = CloseHandle(token);
            ok != 0 && elevation.TokenIsElevated != 0
        }
    }

    pub fn can_process_elevate() -> bool {
        if is_process_elevated() {
            return true;
        }
        unsafe {
            let mut token: HANDLE = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return false;
            }
            // Win32 TOKEN_INFORMATION_CLASS::TokenElevationType == 18
            // TOKEN_ELEVATION_TYPE: 1 = Default, 2 = Full, 3 = Limited (split-token admin)
            let mut elev_type: u32 = 0;
            let mut ret_len: u32 = 0;
            let ok = GetTokenInformation(
                token,
                18,
                (&mut elev_type as *mut u32).cast(),
                size_of::<u32>() as u32,
                &mut ret_len,
            );
            let _ = CloseHandle(token);
            ok != 0 && (elev_type == 2 || elev_type == 3)
        }
    }

    pub fn check_permissions() -> OsPermissionsGranted {
        OsPermissionsGranted {
            screen_recording: true,
            accessibility: true,
        }
    }

    pub fn request_permissions() -> OsPermissionsGranted {
        check_permissions()
    }

    pub(super) fn virtual_screen_to_abs(
        x: f64,
        y: f64,
        vx: f64,
        vy: f64,
        vw: i32,
        vh: i32,
    ) -> (i32, i32) {
        let sx = if x.is_finite() { x } else { vx };
        let sy = if y.is_finite() { y } else { vy };
        let span_w = vw.max(1);
        let span_h = vh.max(1);
        let map_axis = |pos: f64, origin: f64, span: i32| -> i32 {
            let max_idx = (span - 1).max(1) as f64;
            let rel = (pos - origin).round().clamp(0.0, max_idx);
            if rel <= 0.0 {
                0
            } else if rel >= max_idx {
                65535
            } else {
                (((rel + 0.5) * 65536.0) / span.max(1) as f64)
                    .round()
                    .clamp(0.0, 65535.0) as i32
            }
        };
        (map_axis(sx, vx, span_w), map_axis(sy, vy, span_h))
    }

    fn to_virtual_desktop_coords(x: f64, y: f64) -> (i32, i32) {
        unsafe {
            let vx = GetSystemMetrics(SM_XVIRTUALSCREEN) as f64;
            let vy = GetSystemMetrics(SM_YVIRTUALSCREEN) as f64;
            let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
            let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
            virtual_screen_to_abs(x, y, vx, vy, vw, vh)
        }
    }

    enum WinInputJob {
        MouseMove {
            x: f64,
            y: f64,
        },
        MouseButton {
            x: f64,
            y: f64,
            flag: u32,
            data: u32,
        },
        MouseWheel {
            x: f64,
            y: f64,
            wheel_dx: i32,
            wheel_dy: i32,
        },
        RawBatch(Vec<INPUT>),
    }

    fn send_inputs_with_desktop_retry(batch: &[INPUT]) {
        if batch.is_empty() {
            return;
        }
        let sent = unsafe {
            SendInput(
                batch.len() as u32,
                batch.as_ptr(),
                size_of::<INPUT>() as i32,
            )
        };
        if sent == 0 {
            let _ = crate::win_capture::ensure_thread_on_active_input_desktop();
            unsafe {
                SendInput(
                    batch.len() as u32,
                    batch.as_ptr(),
                    size_of::<INPUT>() as i32,
                );
            }
        }
    }

    fn abs_move_input(dx: i32, dy: i32) -> INPUT {
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx,
                    dy,
                    mouseData: 0,
                    dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    fn raw_mouse_input(dx: i32, dy: i32, dw_flags: u32, mouse_data: u32) -> INPUT {
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx,
                    dy,
                    mouseData: mouse_data,
                    dwFlags: dw_flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    fn dispatch_win_job(job: WinInputJob) {
        static TX: OnceLock<mpsc::Sender<WinInputJob>> = OnceLock::new();
        let tx = TX.get_or_init(|| {
            let (tx, rx) = mpsc::channel::<WinInputJob>();
            let _ = std::thread::Builder::new()
                .name("deskbridge-win-input".into())
                .spawn(move || {
                    let _ = crate::win_capture::ensure_thread_on_active_input_desktop();
                    let mut last_check = std::time::Instant::now();
                    let mut last_abs: Option<(i32, i32)> = None;
                    for job in rx {
                        let need_immediate_desktop_check = !matches!(job, WinInputJob::MouseMove { .. });
                        if need_immediate_desktop_check
                            || last_check.elapsed() >= std::time::Duration::from_millis(50)
                        {
                            last_check = std::time::Instant::now();
                            if crate::win_capture::ensure_thread_on_active_input_desktop().is_some()
                            {
                                last_abs = None;
                            }
                        }
                        match job {
                            WinInputJob::MouseMove { x, y } => {
                                let (dx, dy) = to_virtual_desktop_coords(x, y);
                                let inp = abs_move_input(dx, dy);
                                send_inputs_with_desktop_retry(&[inp]);
                                last_abs = Some((dx, dy));
                                crate::win_capture::notify_cursor_input_activity();
                            }
                            WinInputJob::MouseButton { x, y, flag, data } => {
                                let (dx, dy) = to_virtual_desktop_coords(x, y);
                                let px = x.round() as i32;
                                let py = y.round() as i32;
                                let mut cur = POINT { x: 0, y: 0 };
                                let got_pos = unsafe { GetCursorPos(&mut cur) } != 0;
                                let need_move = if got_pos {
                                    cur.x != px || cur.y != py
                                } else {
                                    last_abs != Some((dx, dy))
                                };
                                if need_move {
                                    let mv = abs_move_input(dx, dy);
                                    send_inputs_with_desktop_retry(&[mv]);
                                    last_abs = Some((dx, dy));
                                }
                                let btn_inp = raw_mouse_input(0, 0, flag, data);
                                send_inputs_with_desktop_retry(&[btn_inp]);
                                crate::win_capture::notify_cursor_input_activity();
                            }
                            WinInputJob::MouseWheel {
                                x,
                                y,
                                wheel_dx,
                                wheel_dy,
                            } => {
                                let (dx, dy) = to_virtual_desktop_coords(x, y);
                                let px = x.round() as i32;
                                let py = y.round() as i32;
                                let mut cur = POINT { x: 0, y: 0 };
                                let got_pos = unsafe { GetCursorPos(&mut cur) } != 0;
                                let need_move = if got_pos {
                                    cur.x != px || cur.y != py
                                } else {
                                    last_abs != Some((dx, dy))
                                };
                                if need_move {
                                    let mv = abs_move_input(dx, dy);
                                    send_inputs_with_desktop_retry(&[mv]);
                                    last_abs = Some((dx, dy));
                                }
                                let mut batch = Vec::with_capacity(2);
                                if wheel_dy != 0 {
                                    batch.push(raw_mouse_input(
                                        0,
                                        0,
                                        MOUSEEVENTF_WHEEL,
                                        wheel_dy.saturating_neg() as u32,
                                    ));
                                }
                                if wheel_dx != 0 {
                                    batch.push(raw_mouse_input(
                                        0,
                                        0,
                                        MOUSEEVENTF_HWHEEL,
                                        wheel_dx as u32,
                                    ));
                                }
                                send_inputs_with_desktop_retry(&batch);
                            }
                            WinInputJob::RawBatch(batch) => {
                                send_inputs_with_desktop_retry(&batch);
                            }
                        }
                    }
                });
            tx
        });
        let _ = tx.send(job);
    }

    fn dispatch_win_inputs(inputs: Vec<INPUT>) {
        if inputs.is_empty() {
            return;
        }
        dispatch_win_job(WinInputJob::RawBatch(inputs));
    }

    fn is_extended_key(vk: u16, code: Option<&str>) -> bool {
        if matches!(
            code,
            Some(
                "NumpadEnter"
                    | "NumpadDivide"
                    | "ControlRight"
                    | "AltRight"
                    | "Insert"
                    | "Delete"
                    | "Home"
                    | "End"
                    | "PageUp"
                    | "PageDown"
                    | "ArrowLeft"
                    | "ArrowUp"
                    | "ArrowRight"
                    | "ArrowDown"
                    | "PrintScreen"
                    | "MetaLeft"
                    | "MetaRight"
                    | "ContextMenu"
                    | "NumLock"
                    | "BrowserBack"
                    | "BrowserForward"
                    | "MediaTrackNext"
                    | "MediaTrackPrevious"
                    | "MediaStop"
                    | "MediaPlayPause"
                    | "AudioVolumeMute"
                    | "AudioVolumeDown"
                    | "AudioVolumeUp"
            )
        ) {
            return true;
        }
        matches!(
            vk,
            0x21..=0x28 | 0x2C..=0x2E | 0x5B..=0x5D | 0x6F | 0x90 | 0xA3 | 0xA5 | 0xA6..=0xB3
        )
    }

    fn send_vk(vk: u16, down: bool, code: Option<&str>) {
        let scan = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16;
        let mut flags = if down { 0 } else { KEYEVENTF_KEYUP };
        if is_extended_key(vk, code) {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        let input = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: scan,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        dispatch_win_inputs(vec![input]);
    }

    fn send_unicode_str(text: &str) {
        let units: Vec<u16> = text.encode_utf16().collect();
        if units.is_empty() {
            return;
        }
        let mut inputs: Vec<INPUT> = Vec::with_capacity(units.len() * 2);
        for &ch in &units {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: 0,
                        wScan: ch,
                        dwFlags: KEYEVENTF_UNICODE,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }
        for &ch in units.iter().rev() {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: 0,
                        wScan: ch,
                        dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }
        dispatch_win_inputs(inputs);
    }

    fn send_combo(vks: &[u16]) {
        for &vk in vks {
            send_vk(vk, true, None);
        }
        for &vk in vks.iter().rev() {
            send_vk(vk, false, None);
        }
    }

    pub(super) fn map_vk(code: &str) -> Option<u16> {
        let vk = match code {
            "Backspace" => 0x08,
            "Tab" => 0x09,
            "Clear" | "NumpadClear" => 0x0C,
            "Enter" | "NumpadEnter" => 0x0D,
            "ShiftLeft" => 0xA0,
            "ShiftRight" => 0xA1,
            "ControlLeft" => 0xA2,
            "ControlRight" => 0xA3,
            "AltLeft" => 0xA4,
            "AltRight" => 0xA5,
            "Pause" => 0x13,
            "CapsLock" => 0x14,
            "Escape" => 0x1B,
            "Space" => 0x20,
            "PageUp" => 0x21,
            "PageDown" => 0x22,
            "End" => 0x23,
            "Home" => 0x24,
            "ArrowLeft" => 0x25,
            "ArrowUp" => 0x26,
            "ArrowRight" => 0x27,
            "ArrowDown" => 0x28,
            "PrintScreen" => 0x2C,
            "Insert" => 0x2D,
            "Delete" => 0x2E,
            "Digit0" => 0x30,
            "Digit1" => 0x31,
            "Digit2" => 0x32,
            "Digit3" => 0x33,
            "Digit4" => 0x34,
            "Digit5" => 0x35,
            "Digit6" => 0x36,
            "Digit7" => 0x37,
            "Digit8" => 0x38,
            "Digit9" => 0x39,
            "KeyA" => 0x41,
            "KeyB" => 0x42,
            "KeyC" => 0x43,
            "KeyD" => 0x44,
            "KeyE" => 0x45,
            "KeyF" => 0x46,
            "KeyG" => 0x47,
            "KeyH" => 0x48,
            "KeyI" => 0x49,
            "KeyJ" => 0x4A,
            "KeyK" => 0x4B,
            "KeyL" => 0x4C,
            "KeyM" => 0x4D,
            "KeyN" => 0x4E,
            "KeyO" => 0x4F,
            "KeyP" => 0x50,
            "KeyQ" => 0x51,
            "KeyR" => 0x52,
            "KeyS" => 0x53,
            "KeyT" => 0x54,
            "KeyU" => 0x55,
            "KeyV" => 0x56,
            "KeyW" => 0x57,
            "KeyX" => 0x58,
            "KeyY" => 0x59,
            "KeyZ" => 0x5A,
            "MetaLeft" => 0x5B,
            "MetaRight" => 0x5C,
            "ContextMenu" => 0x5D,
            "Numpad0" => 0x60,
            "Numpad1" => 0x61,
            "Numpad2" => 0x62,
            "Numpad3" => 0x63,
            "Numpad4" => 0x64,
            "Numpad5" => 0x65,
            "Numpad6" => 0x66,
            "Numpad7" => 0x67,
            "Numpad8" => 0x68,
            "Numpad9" => 0x69,
            "NumpadMultiply" => 0x6A,
            "NumpadAdd" => 0x6B,
            "NumpadSubtract" => 0x6D,
            "NumpadDecimal" => 0x6E,
            "NumpadDivide" => 0x6F,
            "F1" => 0x70,
            "F2" => 0x71,
            "F3" => 0x72,
            "F4" => 0x73,
            "F5" => 0x74,
            "F6" => 0x75,
            "F7" => 0x76,
            "F8" => 0x77,
            "F9" => 0x78,
            "F10" => 0x79,
            "F11" => 0x7A,
            "F12" => 0x7B,
            "F13" => 0x7C,
            "F14" => 0x7D,
            "F15" => 0x7E,
            "F16" => 0x7F,
            "F17" => 0x80,
            "F18" => 0x81,
            "F19" => 0x82,
            "F20" => 0x83,
            "F21" => 0x84,
            "F22" => 0x85,
            "F23" => 0x86,
            "F24" => 0x87,
            "NumLock" => 0x90,
            "ScrollLock" => 0x91,
            "BrowserBack" => 0xA6,
            "BrowserForward" => 0xA7,
            "AudioVolumeMute" | "VolumeMute" => 0xAD,
            "AudioVolumeDown" | "VolumeDown" => 0xAE,
            "AudioVolumeUp" | "VolumeUp" => 0xAF,
            "MediaTrackNext" => 0xB0,
            "MediaTrackPrevious" => 0xB1,
            "MediaStop" => 0xB2,
            "MediaPlayPause" => 0xB3,
            "Semicolon" => 0xBA,
            "Equal" => 0xBB,
            "Comma" => 0xBC,
            "Minus" => 0xBD,
            "Period" => 0xBE,
            "Slash" => 0xBF,
            "Backquote" => 0xC0,
            "BracketLeft" => 0xDB,
            "Backslash" => 0xDC,
            "BracketRight" => 0xDD,
            "Quote" => 0xDE,
            "IntlBackslash" => 0xE2,
            _ => return None,
        };
        Some(vk)
    }

    pub fn mouse_move(x: f64, y: f64, _left: bool, _right: bool, _middle: bool) {
        dispatch_win_job(WinInputJob::MouseMove { x, y });
    }

    pub fn mouse_button(x: f64, y: f64, button: &str, down: bool, _clicks: u32) {
        let (flag, data) = match button {
            "right" => (if down { MOUSEEVENTF_RIGHTDOWN } else { MOUSEEVENTF_RIGHTUP }, 0),
            "middle" => (if down { MOUSEEVENTF_MIDDLEDOWN } else { MOUSEEVENTF_MIDDLEUP }, 0),
            "back" | "x1" => (if down { MOUSEEVENTF_XDOWN } else { MOUSEEVENTF_XUP }, XBUTTON1 as u32),
            "forward" | "x2" => (if down { MOUSEEVENTF_XDOWN } else { MOUSEEVENTF_XUP }, XBUTTON2 as u32),
            _ => (if down { MOUSEEVENTF_LEFTDOWN } else { MOUSEEVENTF_LEFTUP }, 0),
        };
        dispatch_win_job(WinInputJob::MouseButton { x, y, flag, data });
    }

    pub fn mouse_button_release_in_place(button: &str) {
        let (flag, data) = match button {
            "right" => (MOUSEEVENTF_RIGHTUP, 0),
            "middle" => (MOUSEEVENTF_MIDDLEUP, 0),
            "back" | "x1" => (MOUSEEVENTF_XUP, XBUTTON1 as u32),
            "forward" | "x2" => (MOUSEEVENTF_XUP, XBUTTON2 as u32),
            _ => (MOUSEEVENTF_LEFTUP, 0),
        };
        dispatch_win_inputs(vec![raw_mouse_input(0, 0, flag, data)]);
    }

    pub fn mouse_wheel(
        x: f64,
        y: f64,
        dx: i32,
        dy: i32,
        _left: bool,
        _right: bool,
        _middle: bool,
    ) {
        if dx == 0 && dy == 0 {
            return;
        }
        dispatch_win_job(WinInputJob::MouseWheel {
            x,
            y,
            wheel_dx: dx,
            wheel_dy: dy,
        });
    }

    pub fn key_event(down: bool, code: &str, key: &str, _modifiers: &ModifiersState) {
        if let Some(vk) = map_vk(code) {
            send_vk(vk, down, Some(code));
            return;
        }
        if down && !key.is_empty() && key.chars().count() == 1 {
            send_unicode_str(key);
        }
    }

    pub fn type_text(text: &str) {
        let mut prev_cr = false;
        for ch in text.chars().take(4096) {
            if ch == '\r' {
                send_vk(0x0D, true, Some("Enter"));
                send_vk(0x0D, false, Some("Enter"));
                prev_cr = true;
                continue;
            }
            if ch == '\n' {
                if !prev_cr {
                    send_vk(0x0D, true, Some("Enter"));
                    send_vk(0x0D, false, Some("Enter"));
                }
                prev_cr = false;
                continue;
            }
            prev_cr = false;
            if ch == '\t' {
                send_vk(0x09, true, Some("Tab"));
                send_vk(0x09, false, Some("Tab"));
                continue;
            }
            let mut buf = [0u8; 4];
            let s = ch.encode_utf8(&mut buf);
            send_unicode_str(s);
        }
    }

    pub fn key_combo(modifiers: &[String], code: &str) -> ActionOutcome {
        let mut vks: Vec<u16> = Vec::with_capacity(modifiers.len() + 1);
        for m in modifiers {
            match m.as_str() {
                "ctrl" => vks.push(0xA2),
                "alt" => vks.push(0xA4),
                "shift" => vks.push(0xA0),
                "meta" => vks.push(0x5B),
                _ => {}
            }
        }
        let Some(main_vk) = map_vk(code) else {
            return ActionOutcome::fail(format!("Unsupported key code: {code}"));
        };
        vks.push(main_vk);
        send_combo(&vks);
        ActionOutcome::ok(format!("Sent hotkey ({code})"))
    }

    /// Windows BlockInput must be unlocked by the exact Win32 thread that locked it.
    fn block_input_actor() -> &'static mpsc::Sender<(bool, mpsc::Sender<bool>)> {
        static TX: OnceLock<mpsc::Sender<(bool, mpsc::Sender<bool>)>> = OnceLock::new();
        TX.get_or_init(|| {
            let (tx, rx) = mpsc::channel::<(bool, mpsc::Sender<bool>)>();
            let _ = std::thread::Builder::new()
                .name("deskbridge-block-input".into())
                .spawn(move || {
                    for (locked, reply) in rx {
                        let ok = unsafe {
                            if let Ok(user32) = GetModuleHandleW(w!("user32.dll")) {
                                if let Some(proc) = GetProcAddress(user32, s!("BlockInput")) {
                                    type FnBlockInput = unsafe extern "system" fn(i32) -> i32;
                                    let block_fn: FnBlockInput = std::mem::transmute(proc);
                                    block_fn(if locked { 1 } else { 0 }) != 0
                                } else {
                                    false
                                }
                            } else {
                                false
                            }
                        };
                        let _ = reply.send(ok);
                    }
                    unsafe {
                        if let Ok(user32) = GetModuleHandleW(w!("user32.dll")) {
                            if let Some(proc) = GetProcAddress(user32, s!("BlockInput")) {
                                type FnBlockInput = unsafe extern "system" fn(i32) -> i32;
                                let block_fn: FnBlockInput = std::mem::transmute(proc);
                                block_fn(0);
                            }
                        }
                    }
                });
            tx
        })
    }

    pub fn set_input_locked(locked: bool) -> ActionOutcome {
        let (reply_tx, reply_rx) = mpsc::channel();
        if block_input_actor().send((locked, reply_tx)).is_err() {
            return ActionOutcome::fail("Input Lock actor thread unavailable");
        }
        let ok = reply_rx
            .recv_timeout(std::time::Duration::from_millis(500))
            .unwrap_or(false);
        if !ok && locked {
            return ActionOutcome::fail(
                "Input Lock requires Administrator mode — click 'Restart as Administrator' in Actions first.",
            );
        }
        ActionOutcome::ok(if locked {
            "Guest keyboard & mouse input locked"
        } else {
            "Guest keyboard & mouse input unlocked"
        })
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    fn quote_win_arg(arg: &str) -> String {
        if !arg.contains([' ', '\t', '"']) {
            return arg.to_string();
        }
        let mut out = String::from("\"");
        let mut bs = 0usize;
        for ch in arg.chars() {
            match ch {
                '\\' => bs += 1,
                '"' => {
                    out.push_str(&"\\".repeat(bs * 2 + 1));
                    out.push('"');
                    bs = 0;
                }
                _ => {
                    out.push_str(&"\\".repeat(bs));
                    out.push(ch);
                    bs = 0;
                }
            }
        }
        out.push_str(&"\\".repeat(bs * 2));
        out.push('"');
        out
    }

    pub fn prepare_remote_elevation(
        action: &str,
        session_code: &str,
        server_url: Option<&str>,
        psk: Option<&str>,
    ) -> PreparedRemoteElevation {
        match action {
            "elevate_admin" => {
                if is_process_elevated() {
                    return PreparedRemoteElevation::Immediate(ActionOutcome::ok(
                        "DeskBridge is already running as Administrator.",
                    ));
                }
                let Ok(exe) = std::env::current_exe() else {
                    return PreparedRemoteElevation::Immediate(ActionOutcome::fail(
                        "Unable to locate DeskBridge executable",
                    ));
                };
                let data_dir = app_data_dir();
                let handoff_json = serde_json::json!({
                    "code": if session_code.trim().is_empty() { None } else { Some(session_code.trim()) },
                    "psk": psk.filter(|s| !s.trim().is_empty()),
                    "serverUrl": server_url.filter(|s| !s.trim().is_empty()),
                    "dataDir": data_dir.to_string_lossy().to_string(),
                    "autoAccept": !session_code.trim().is_empty(),
                });
                let pipe_spec = match crate::launch::start_one_shot_handoff_pipe(handoff_json.to_string()) {
                    Ok(spec) => spec,
                    Err(e) => {
                        return PreparedRemoteElevation::Immediate(ActionOutcome::fail(format!(
                            "Failed to prepare elevation handoff: {e}"
                        )));
                    }
                };
                let can_elevate = can_process_elevate();
                let initial_message = if can_elevate {
                    "Requested Administrator elevation — Guest sees a Windows UAC prompt.".to_string()
                } else {
                    "Guest is signed in as a Standard Windows user (non-admin). Windows is prompting for Administrator credentials — if unavailable, the session will continue in Standard User mode.".to_string()
                };
                PreparedRemoteElevation::RunElevated {
                    exe,
                    args: vec![
                        "--takeover".to_string(),
                        format!("--handoff-pipe={pipe_spec}"),
                    ],
                    wait_for_exit: false,
                    use_runas_uac: true,
                    can_elevate,
                    initial_message,
                }
            }
            "elevate_service" | "elevate_service_unattended" => {
                if crate::win_uac::is_running_as_system() {
                    return PreparedRemoteElevation::Immediate(ActionOutcome::ok(
                        "DeskBridge is already running inside the LocalSystem Windows Service (UAC Secure Desktop mode is active).",
                    ));
                }
                let Ok(exe) = std::env::current_exe() else {
                    return PreparedRemoteElevation::Immediate(ActionOutcome::fail(
                        "Unable to locate DeskBridge executable",
                    ));
                };
                let store = crate::config::ConfigStore::new(crate::config::default_config_path());
                let cfg_snap = store.get();
                let enable_unattended =
                    action == "elevate_service_unattended" || cfg_snap.unattended_enabled;
                let seed = cfg_snap.to_seed_payload(Some(enable_unattended));
                let handoff_json = serde_json::json!({
                    "code": if session_code.trim().is_empty() { None } else { Some(session_code.trim()) },
                    "psk": psk.filter(|s| !s.trim().is_empty()),
                    "serverUrl": server_url.filter(|s| !s.trim().is_empty()),
                    "dataDir": app_data_dir().to_string_lossy().to_string(),
                    "autoAccept": !session_code.trim().is_empty(),
                    "enableUnattended": enable_unattended,
                    "seed": seed,
                });
                let pipe_spec = match crate::launch::start_one_shot_handoff_pipe(handoff_json.to_string()) {
                    Ok(spec) => spec,
                    Err(e) => {
                        return PreparedRemoteElevation::Immediate(ActionOutcome::fail(format!(
                            "Failed preparing service upgrade handoff: {e}"
                        )));
                    }
                };
                let elevated = is_process_elevated();
                let can_elevate = can_process_elevate();
                let initial_message = if elevated {
                    "Upgrading live session into DeskBridge Windows Service (LocalSystem) — zero UAC click needed.".to_string()
                } else if can_elevate {
                    "Requested one-time UAC approval to upgrade into DeskBridge Windows Service (UAC Secure Desktop mode).".to_string()
                } else {
                    "Guest is signed in as a Standard Windows user (non-admin). Windows is prompting for Administrator credentials to install DeskBridgeService — if unavailable, the session will continue in Standard User mode.".to_string()
                };
                PreparedRemoteElevation::RunElevated {
                    exe,
                    args: vec![
                        "--upgrade-to-service".to_string(),
                        format!("--handoff-pipe={pipe_spec}"),
                    ],
                    wait_for_exit: true,
                    use_runas_uac: !elevated,
                    can_elevate,
                    initial_message,
                }
            }
            _ => PreparedRemoteElevation::Immediate(ActionOutcome::fail(format!(
                "Unsupported elevation action: {action}"
            ))),
        }
    }

    pub fn execute_prepared_elevation(
        exe: &Path,
        args: &[String],
        wait_for_exit: bool,
        use_runas_uac: bool,
    ) -> ElevationLaunchResult {
        const ERROR_CANCELLED: u32 = 1223;
        const SW_HIDE: i32 = 0;

        if !use_runas_uac {
            let mut child = match Command::new(exe)
                .creation_flags(CREATE_NO_WINDOW)
                .args(args)
                .spawn()
            {
                Ok(c) => c,
                Err(e) => return ElevationLaunchResult::Failed(format!("spawn failed: {e}")),
            };
            if wait_for_exit {
                match child.wait() {
                    Ok(status) if status.success() => ElevationLaunchResult::Launched,
                    Ok(status) => {
                        let tail = std::fs::read_to_string(crate::win_service::service_setup_log_path())
                            .ok()
                            .and_then(|s| s.lines().last().map(|l| l.to_string()))
                            .unwrap_or_default();
                        let code = status.code().unwrap_or(1);
                        ElevationLaunchResult::Failed(if tail.is_empty() {
                            format!("helper exited with code {code}")
                        } else {
                            format!("helper exited with code {code}: {tail}")
                        })
                    }
                    Err(e) => ElevationLaunchResult::Failed(format!("wait failed: {e}")),
                }
            } else {
                ElevationLaunchResult::Launched
            }
        } else {
            let params = args
                .iter()
                .map(|a| quote_win_arg(a))
                .collect::<Vec<_>>()
                .join(" ");
            let verb_w = to_wide("runas");
            let file_w = to_wide(&exe.to_string_lossy());
            let params_w = to_wide(&params);

            let mut sei: SHELLEXECUTEINFOW = unsafe { core::mem::zeroed() };
            sei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
            sei.fMask = SEE_MASK_NOCLOSEPROCESS;
            sei.lpVerb = verb_w.as_ptr();
            sei.lpFile = file_w.as_ptr();
            sei.lpParameters = params_w.as_ptr();
            sei.nShow = SW_HIDE;

            let launched = unsafe { ShellExecuteExW(&mut sei) };
            if launched == 0 {
                let err = unsafe { GetLastError() };
                if err == ERROR_CANCELLED {
                    return ElevationLaunchResult::Canceled;
                }
                return ElevationLaunchResult::Failed(format!("Win32 error {err}"));
            }

            if sei.hProcess.is_null() {
                return ElevationLaunchResult::Launched;
            }

            if wait_for_exit {
                let result = unsafe {
                    let wait = WaitForSingleObject(sei.hProcess, 60_000);
                    if wait != 0 {
                        ElevationLaunchResult::Failed("timed out waiting for elevated helper".into())
                    } else {
                        let mut code: u32 = 1;
                        if GetExitCodeProcess(sei.hProcess, &mut code) == 0 || code != 0 {
                            let tail =
                                std::fs::read_to_string(crate::win_service::service_setup_log_path())
                                    .ok()
                                    .and_then(|s| s.lines().last().map(|l| l.to_string()))
                                    .unwrap_or_default();
                            ElevationLaunchResult::Failed(if tail.is_empty() {
                                format!("helper exited with code {code}")
                            } else {
                                format!("helper exited with code {code}: {tail}")
                            })
                        } else {
                            ElevationLaunchResult::Launched
                        }
                    }
                };
                unsafe {
                    let _ = CloseHandle(sei.hProcess);
                }
                result
            } else {
                unsafe {
                    let _ = CloseHandle(sei.hProcess);
                }
                ElevationLaunchResult::Launched
            }
        }
    }

    fn system32_exe(name: &str) -> PathBuf {
        let root = std::env::var("SystemRoot")
            .or_else(|_| std::env::var("WINDIR"))
            .unwrap_or_else(|_| r"C:\Windows".to_string());
        PathBuf::from(root).join("System32").join(name)
    }

    pub(crate) fn extract_bcd_guid(stdout: &str) -> Option<String> {
        let bytes = stdout.as_bytes();
        if bytes.len() < 38 {
            return None;
        }
        for i in 0..=bytes.len() - 38 {
            if bytes[i] != b'{' || bytes[i + 37] != b'}' {
                continue;
            }
            if bytes[i + 9] != b'-'
                || bytes[i + 14] != b'-'
                || bytes[i + 19] != b'-'
                || bytes[i + 24] != b'-'
            {
                continue;
            }
            let valid = (1..37).all(|off| {
                if matches!(off, 9 | 14 | 19 | 24) {
                    true
                } else {
                    bytes[i + off].is_ascii_hexdigit()
                }
            });
            if valid {
                return Some(stdout[i..i + 38].to_string());
            }
        }
        None
    }

    pub fn special_action(
        action: &str,
        session_code: &str,
        server_url: Option<&str>,
        psk: Option<&str>,
    ) -> ActionOutcome {
        match action {
            "lock_screen" => {
                unsafe {
                    LockWorkStation();
                }
                ActionOutcome::ok("Locked Guest workstation")
            }
            "ctrl_alt_del" => {
                if crate::win_service::request_service_send_sas().is_ok() {
                    return ActionOutcome::ok(
                        "Sent Secure Attention Sequence (Ctrl+Alt+Del) via DeskBridge Windows Service",
                    );
                }
                unsafe {
                    if let Ok(sas) = LoadLibraryExW(
                        w!("sas.dll"),
                        None,
                        LOAD_LIBRARY_SEARCH_SYSTEM32,
                    ) {
                        if let Some(proc) = GetProcAddress(sas, s!("SendSAS")) {
                            type FnSendSas = unsafe extern "system" fn(i32);
                            let send_sas: FnSendSas = std::mem::transmute(proc);
                            send_sas(0);
                        }
                        let _ = FreeLibrary(sas);
                    }
                }
                if Command::new(system32_exe("taskmgr.exe")).spawn().is_err() {
                    send_combo(&[0xA2, 0xA0, 0x1B]);
                }
                if is_process_elevated() {
                    ActionOutcome::ok(
                        "Attempted Secure Attention Sequence (SendSAS) and opened Task Manager — install the DeskBridge Windows Service in Unattended Access for full Ctrl+Alt+Del & Login Screen control.",
                    )
                } else {
                    ActionOutcome::ok(
                        "Sent Ctrl+Alt+Del — Windows restricts Secure Attention in standard user mode, so Task Manager was opened. Enable the DeskBridge Windows Service (or 'Restart as Administrator') for UAC/SAS control.",
                    )
                }
            }
            "task_manager" => {
                if Command::new(system32_exe("taskmgr.exe")).spawn().is_err() {
                    send_combo(&[0xA2, 0xA0, 0x1B]);
                }
                ActionOutcome::ok("Opened Task Manager")
            }
            "switch_window" => {
                send_combo(&[0xA4, 0x09]);
                ActionOutcome::ok("Sent Alt+Tab")
            }
            "close_window" => {
                send_combo(&[0xA4, 0x73]);
                ActionOutcome::ok("Sent Alt+F4")
            }
            "show_desktop" => {
                send_combo(&[0x5B, 0x44]);
                ActionOutcome::ok("Toggled Desktop (Win+D)")
            }
            "run_dialog" => {
                send_combo(&[0x5B, 0x52]);
                ActionOutcome::ok("Opened Run dialog (Win+R)")
            }
            "quick_menu" => {
                send_combo(&[0x5B, 0x58]);
                ActionOutcome::ok("Opened Power User menu (Win+X)")
            }
            "settings" => {
                send_combo(&[0x5B, 0x49]);
                ActionOutcome::ok("Opened Windows Settings (Win+I)")
            }
            "file_explorer" => {
                send_combo(&[0x5B, 0x45]);
                ActionOutcome::ok("Opened File Explorer (Win+E)")
            }
            "print_screen" => {
                send_combo(&[0x2C]);
                ActionOutcome::ok("Sent Print Screen")
            }
            "launcher" => {
                send_combo(&[0x5B]);
                ActionOutcome::ok("Sent Start Menu")
            }
            "copy" => {
                send_combo(&[0xA2, 0x43]);
                ActionOutcome::ok("Sent Ctrl+C")
            }
            "paste" => {
                send_combo(&[0xA2, 0x56]);
                ActionOutcome::ok("Sent Ctrl+V")
            }
            "cut" => {
                send_combo(&[0xA2, 0x58]);
                ActionOutcome::ok("Sent Ctrl+X")
            }
            "undo" => {
                send_combo(&[0xA2, 0x5A]);
                ActionOutcome::ok("Sent Ctrl+Z")
            }
            "select_all" => {
                send_combo(&[0xA2, 0x41]);
                ActionOutcome::ok("Sent Ctrl+A")
            }
            "elevate_admin" | "elevate_service" | "elevate_service_unattended" => {
                match prepare_remote_elevation(action, session_code, server_url, psk) {
                    PreparedRemoteElevation::Immediate(outcome) => outcome,
                    PreparedRemoteElevation::RunElevated {
                        exe,
                        args,
                        wait_for_exit,
                        use_runas_uac,
                        initial_message,
                        ..
                    } => {
                        std::thread::spawn(move || {
                            let _ = execute_prepared_elevation(&exe, &args, wait_for_exit, use_runas_uac);
                        });
                        ActionOutcome::ok(initial_message)
                    }
                }
            }
            "shutdown" => match Command::new(system32_exe("shutdown.exe"))
                .creation_flags(CREATE_NO_WINDOW)
                .args(["/s", "/t", "5", "/c", "DeskBridge Technician initiated shutdown"])
                .spawn()
            {
                Ok(_) => ActionOutcome::ok("Shutting down Guest PC in 5 seconds"),
                Err(e) => ActionOutcome::fail(format!("Shutdown failed: {e}")),
            },
            "sleep" => match Command::new(system32_exe("rundll32.exe"))
                .creation_flags(CREATE_NO_WINDOW)
                .args(["powrprof.dll,SetSuspendState", "0,1,0"])
                .spawn()
            {
                Ok(_) => ActionOutcome::ok("Putting Guest PC to sleep"),
                Err(e) => ActionOutcome::fail(format!("Sleep failed: {e}")),
            },
            "hibernate" => match Command::new(system32_exe("shutdown.exe"))
                .creation_flags(CREATE_NO_WINDOW)
                .arg("/h")
                .spawn()
            {
                Ok(_) => ActionOutcome::ok("Hibernating Guest PC"),
                Err(e) => ActionOutcome::fail(format!("Hibernate failed: {e}")),
            },
            "sign_out" => match Command::new(system32_exe("shutdown.exe"))
                .creation_flags(CREATE_NO_WINDOW)
                .arg("/l")
                .spawn()
            {
                Ok(_) => ActionOutcome::ok("Signing out Windows user session"),
                Err(e) => ActionOutcome::fail(format!("Sign out failed: {e}")),
            },
            "reboot" => match Command::new(system32_exe("shutdown.exe"))
                .creation_flags(CREATE_NO_WINDOW)
                .args(["/r", "/t", "5", "/c", "DeskBridge Technician initiated restart"])
                .spawn()
            {
                Ok(_) => ActionOutcome::ok("Restarting Guest PC in 5 seconds"),
                Err(e) => ActionOutcome::fail(format!("Reboot failed: {e}")),
            },
            "reboot_safe_mode" => {
                if !is_process_elevated() {
                    return ActionOutcome::fail(
                        "Safe Mode reboot requires Administrator mode — click 'Restart as Administrator' first.",
                    );
                }
                let copy_out = Command::new(system32_exe("bcdedit.exe"))
                    .creation_flags(CREATE_NO_WINDOW)
                    .args(["/copy", "{current}", "/d", "DeskBridge Safe Mode (One-Time)"])
                    .output();
                let guid = match copy_out {
                    Ok(out) if out.status.success() => {
                        let txt = String::from_utf8_lossy(&out.stdout);
                        match extract_bcd_guid(&txt) {
                            Some(g) => g,
                            None => {
                                return ActionOutcome::fail(
                                    "Could not parse temporary Windows Boot Manager entry GUID for Safe Mode.",
                                );
                            }
                        }
                    }
                    Ok(out) => {
                        let err = String::from_utf8_lossy(&out.stderr);
                        return ActionOutcome::fail(format!(
                            "Safe Mode setup failed creating one-time boot entry: {}",
                            err.trim()
                        ));
                    }
                    Err(e) => {
                        return ActionOutcome::fail(format!("Failed to launch bcdedit.exe: {e}"));
                    }
                };

                let set_safe = Command::new(system32_exe("bcdedit.exe"))
                    .creation_flags(CREATE_NO_WINDOW)
                    .args(["/set", &guid, "safeboot", "network"])
                    .output();
                if !matches!(set_safe, Ok(ref o) if o.status.success()) {
                    let _ = Command::new(system32_exe("bcdedit.exe"))
                        .creation_flags(CREATE_NO_WINDOW)
                        .args(["/delete", &guid, "/f"])
                        .output();
                    return ActionOutcome::fail("Failed to configure Safe Mode flag on temporary boot entry.");
                }

                let boot_seq = Command::new(system32_exe("bcdedit.exe"))
                    .creation_flags(CREATE_NO_WINDOW)
                    .args(["/bootsequence", &guid])
                    .output();
                if !matches!(boot_seq, Ok(ref o) if o.status.success()) {
                    let _ = Command::new(system32_exe("bcdedit.exe"))
                        .creation_flags(CREATE_NO_WINDOW)
                        .args(["/delete", &guid, "/f"])
                        .output();
                    return ActionOutcome::fail("Failed to schedule one-time Safe Mode boot sequence.");
                }

                // Register RunOnce cleanup (no `*` prefix so it runs after returning to normal Windows)
                let clean_cmd = format!(
                    "{} /c {} /delete {guid} /f",
                    system32_exe("cmd.exe").display(),
                    system32_exe("bcdedit.exe").display()
                );
                let _ = Command::new(system32_exe("reg.exe"))
                    .creation_flags(CREATE_NO_WINDOW)
                    .args([
                        "add",
                        r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\RunOnce",
                        "/v",
                        "DeskBridgeCleanSafeBoot",
                        "/t",
                        "REG_SZ",
                        "/d",
                        &clean_cmd,
                        "/f",
                    ])
                    .output();

                match Command::new(system32_exe("shutdown.exe"))
                    .creation_flags(CREATE_NO_WINDOW)
                    .args([
                        "/r",
                        "/t",
                        "5",
                        "/c",
                        "DeskBridge rebooting into Safe Mode with Networking",
                    ])
                    .spawn()
                {
                    Ok(_) => ActionOutcome::ok(
                        "Rebooting into Safe Mode with Networking in 5s (one-time boot sequence; next reboot returns to normal Windows)",
                    ),
                    Err(e) => {
                        let _ = Command::new(system32_exe("bcdedit.exe"))
                            .creation_flags(CREATE_NO_WINDOW)
                            .args(["/bootsequence", &guid, "/remove"])
                            .output();
                        let _ = Command::new(system32_exe("bcdedit.exe"))
                            .creation_flags(CREATE_NO_WINDOW)
                            .args(["/delete", &guid, "/f"])
                            .output();
                        ActionOutcome::fail(format!("Failed to initiate reboot: {e}"))
                    }
                }
            }
            _ => ActionOutcome::fail(format!("Unknown action: {action}")),
        }
    }
}

#[cfg(target_os = "macos")]
mod os {
    use super::ActionOutcome;
    use crate::protocol::{ModifiersState, OsPermissionsGranted};
    use core_foundation::base::TCFType;
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::string::CFString;
    use core_graphics::event::{
        CGEvent, CGEventFlags, CGEventTapLocation, CGEventType, CGMouseButton, EventField,
        ScrollEventUnit,
    };
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
    use core_graphics::geometry::CGPoint;
    use std::ffi::c_void;
    use std::process::Command;

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXIsProcessTrusted() -> bool;
        fn AXIsProcessTrustedWithOptions(options: *const c_void) -> bool;
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGPreflightScreenCaptureAccess() -> bool;
        fn CGRequestScreenCaptureAccess() -> bool;
    }

    pub fn is_process_elevated() -> bool {
        false
    }

    pub fn can_process_elevate() -> bool {
        std::process::Command::new("/usr/bin/id")
            .arg("-Gn")
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .split_whitespace()
                    .any(|g| g == "admin" || g == "wheel")
            })
            .unwrap_or(false)
    }

    pub fn check_permissions() -> OsPermissionsGranted {
        unsafe {
            let accessibility = if crate::autostart::is_mas_sandboxed() {
                false
            } else {
                AXIsProcessTrusted()
            };
            OsPermissionsGranted {
                accessibility,
                screen_recording: CGPreflightScreenCaptureAccess(),
            }
        }
    }

    pub fn request_permissions() -> OsPermissionsGranted {
        unsafe {
            let acc = if crate::autostart::is_mas_sandboxed() {
                false
            } else {
                let key = CFString::new("AXTrustedCheckOptionPrompt");
                let val = CFBoolean::true_value();
                let dict = CFDictionary::from_CFType_pairs(&[(key.as_CFType(), val.as_CFType())]);
                AXIsProcessTrustedWithOptions(dict.as_concrete_TypeRef() as *const c_void)
            };
            let scr = CGRequestScreenCaptureAccess();
            OsPermissionsGranted {
                accessibility: acc,
                screen_recording: scr,
            }
        }
    }

    fn build_flags(m: &ModifiersState) -> CGEventFlags {
        let mut flags = CGEventFlags::empty();
        if m.ctrl {
            flags |= CGEventFlags::CGEventFlagControl;
        }
        if m.alt {
            flags |= CGEventFlags::CGEventFlagAlternate;
        }
        if m.shift {
            flags |= CGEventFlags::CGEventFlagShift;
        }
        if m.meta {
            flags |= CGEventFlags::CGEventFlagCommand;
        }
        flags
    }

    fn event_source() -> Option<CGEventSource> {
        CGEventSource::new(CGEventSourceStateID::HIDSystemState).ok()
    }

    pub fn mouse_move(x: f64, y: f64, left: bool, right: bool, middle: bool) {
        let Some(src) = event_source() else { return };
        let (ev_type, btn) = if left {
            (CGEventType::LeftMouseDragged, CGMouseButton::Left)
        } else if right {
            (CGEventType::RightMouseDragged, CGMouseButton::Right)
        } else if middle {
            (CGEventType::OtherMouseDragged, CGMouseButton::Center)
        } else {
            (CGEventType::MouseMoved, CGMouseButton::Left)
        };
        if let Ok(ev) = CGEvent::new_mouse_event(src, ev_type, CGPoint::new(x, y), btn) {
            ev.post(CGEventTapLocation::HID);
        }
    }

    pub fn mouse_button(x: f64, y: f64, button: &str, down: bool, clicks: u32) {
        let Some(src) = event_source() else { return };
        let (ev_type, btn, extra_btn) = match button {
            "right" => (
                if down {
                    CGEventType::RightMouseDown
                } else {
                    CGEventType::RightMouseUp
                },
                CGMouseButton::Right,
                None,
            ),
            "middle" => (
                if down {
                    CGEventType::OtherMouseDown
                } else {
                    CGEventType::OtherMouseUp
                },
                CGMouseButton::Center,
                None,
            ),
            "back" | "x1" => (
                if down {
                    CGEventType::OtherMouseDown
                } else {
                    CGEventType::OtherMouseUp
                },
                CGMouseButton::Center,
                Some(3i64),
            ),
            "forward" | "x2" => (
                if down {
                    CGEventType::OtherMouseDown
                } else {
                    CGEventType::OtherMouseUp
                },
                CGMouseButton::Center,
                Some(4i64),
            ),
            _ => (
                if down {
                    CGEventType::LeftMouseDown
                } else {
                    CGEventType::LeftMouseUp
                },
                CGMouseButton::Left,
                None,
            ),
        };
        if let Ok(ev) = CGEvent::new_mouse_event(src, ev_type, CGPoint::new(x, y), btn) {
            if let Some(btn_num) = extra_btn {
                ev.set_integer_value_field(EventField::MOUSE_EVENT_BUTTON_NUMBER, btn_num);
            }
            ev.set_integer_value_field(EventField::MOUSE_EVENT_CLICK_STATE, clicks.max(1) as i64);
            ev.post(CGEventTapLocation::HID);
        }
    }

    pub fn mouse_wheel(x: f64, y: f64, dx: i32, dy: i32, left: bool, right: bool, middle: bool) {
        mouse_move(x, y, left, right, middle);
        let Some(src) = event_source() else { return };
        if let Ok(ev) =
            CGEvent::new_scroll_event(src, ScrollEventUnit::PIXEL, 2, -dy, -dx, 0)
        {
            ev.post(CGEventTapLocation::HID);
        }
    }

    fn map_vk(code: &str) -> Option<u16> {
        let vk = match code {
            "KeyA" => 0,
            "KeyS" => 1,
            "KeyD" => 2,
            "KeyF" => 3,
            "KeyH" => 4,
            "KeyG" => 5,
            "KeyZ" => 6,
            "KeyX" => 7,
            "KeyC" => 8,
            "KeyV" => 9,
            "KeyB" => 11,
            "KeyQ" => 12,
            "KeyW" => 13,
            "KeyE" => 14,
            "KeyR" => 15,
            "KeyY" => 16,
            "KeyT" => 17,
            "Digit1" => 18,
            "Digit2" => 19,
            "Digit3" => 20,
            "Digit4" => 21,
            "Digit6" => 22,
            "Digit5" => 23,
            "Equal" => 24,
            "Digit9" => 25,
            "Digit7" => 26,
            "Minus" => 27,
            "Digit8" => 28,
            "Digit0" => 29,
            "BracketRight" => 30,
            "KeyO" => 31,
            "KeyU" => 32,
            "BracketLeft" => 33,
            "KeyI" => 34,
            "KeyP" => 35,
            "Enter" => 36,
            "KeyL" => 37,
            "KeyJ" => 38,
            "Quote" => 39,
            "KeyK" => 40,
            "Semicolon" => 41,
            "Backslash" => 42,
            "Comma" => 43,
            "Slash" => 44,
            "KeyN" => 45,
            "KeyM" => 46,
            "Period" => 47,
            "Tab" => 48,
            "Space" => 49,
            "Backquote" => 50,
            "Backspace" => 51,
            "Escape" => 53,
            "MetaRight" => 54,
            "MetaLeft" => 55,
            "ShiftLeft" => 56,
            "CapsLock" => 57,
            "AltLeft" => 58,
            "ControlLeft" => 59,
            "ShiftRight" => 60,
            "AltRight" => 61,
            "ControlRight" => 62,
            "NumpadDecimal" => 65,
            "NumpadMultiply" => 67,
            "NumpadAdd" => 69,
            "NumpadDivide" => 75,
            "NumpadEnter" => 76,
            "NumpadSubtract" => 78,
            "Numpad0" => 82,
            "Numpad1" => 83,
            "Numpad2" => 84,
            "Numpad3" => 85,
            "Numpad4" => 86,
            "Numpad5" => 87,
            "Numpad6" => 88,
            "Numpad7" => 89,
            "Numpad8" => 91,
            "Numpad9" => 92,
            "F5" => 96,
            "F6" => 97,
            "F7" => 98,
            "F3" => 99,
            "F8" => 100,
            "F9" => 101,
            "F11" => 103,
            "F10" => 109,
            "F12" => 111,
            "Home" => 115,
            "PageUp" => 116,
            "Delete" => 117,
            "F4" => 118,
            "End" => 119,
            "F2" => 120,
            "PageDown" => 121,
            "F1" => 122,
            "ArrowLeft" => 123,
            "ArrowRight" => 124,
            "ArrowDown" => 125,
            "ArrowUp" => 126,
            _ => return None,
        };
        Some(vk)
    }

    pub fn key_event(down: bool, code: &str, key: &str, modifiers: &ModifiersState) {
        let Some(src) = event_source() else { return };
        let flags = build_flags(modifiers);
        if let Some(vk) = map_vk(code) {
            if let Ok(ev) = CGEvent::new_keyboard_event(src, vk, down) {
                ev.set_flags(flags);
                ev.post(CGEventTapLocation::HID);
            }
            return;
        }
        if down && key.chars().count() == 1 {
            if let (Ok(ev_down), Ok(ev_up)) = (
                CGEvent::new_keyboard_event(src.clone(), 0, true),
                CGEvent::new_keyboard_event(src, 0, false),
            ) {
                ev_down.set_string(key);
                ev_up.set_string(key);
                ev_down.post(CGEventTapLocation::HID);
                ev_up.post(CGEventTapLocation::HID);
            }
        }
    }

    fn post_combo(vk: u16, flags: CGEventFlags) {
        let Some(src) = event_source() else { return };
        if let (Ok(ev_down), Ok(ev_up)) = (
            CGEvent::new_keyboard_event(src.clone(), vk, true),
            CGEvent::new_keyboard_event(src, vk, false),
        ) {
            ev_down.set_flags(flags);
            ev_up.set_flags(flags);
            ev_down.post(CGEventTapLocation::HID);
            ev_up.post(CGEventTapLocation::HID);
        }
    }

    pub fn type_text(text: &str) {
        let Some(src) = event_source() else { return };
        let mut prev_cr = false;
        let mut buf = String::new();
        let flush = |s: &str, src: &CGEventSource| {
            if s.is_empty() {
                return;
            }
            if let (Ok(ev_down), Ok(ev_up)) = (
                CGEvent::new_keyboard_event(src.clone(), 0, true),
                CGEvent::new_keyboard_event(src.clone(), 0, false),
            ) {
                ev_down.set_string(s);
                ev_up.set_string(s);
                ev_down.post(CGEventTapLocation::HID);
                ev_up.post(CGEventTapLocation::HID);
            }
        };
        for ch in text.chars().take(4096) {
            if ch == '\r' {
                flush(&buf, &src);
                buf.clear();
                post_combo(36, CGEventFlags::empty());
                prev_cr = true;
                continue;
            }
            if ch == '\n' {
                if !prev_cr {
                    flush(&buf, &src);
                    buf.clear();
                    post_combo(36, CGEventFlags::empty());
                }
                prev_cr = false;
                continue;
            }
            prev_cr = false;
            if ch == '\t' {
                flush(&buf, &src);
                buf.clear();
                post_combo(48, CGEventFlags::empty());
                continue;
            }
            buf.push(ch);
            if buf.len() >= 16 {
                flush(&buf, &src);
                buf.clear();
            }
        }
        flush(&buf, &src);
    }

    pub fn key_combo(modifiers: &[String], code: &str) -> ActionOutcome {
        let mut mods = ModifiersState {
            ctrl: false,
            alt: false,
            shift: false,
            meta: false,
        };
        for m in modifiers {
            match m.as_str() {
                "ctrl" => mods.ctrl = true,
                "alt" => mods.alt = true,
                "shift" => mods.shift = true,
                "meta" => mods.meta = true,
                _ => {}
            }
        }
        let Some(vk) = map_vk(code) else {
            return ActionOutcome::fail(format!("Unsupported key code: {code}"));
        };
        post_combo(vk, build_flags(&mods));
        ActionOutcome::ok(format!("Sent hotkey ({code})"))
    }

    pub fn set_input_locked(_locked: bool) -> ActionOutcome {
        ActionOutcome::fail("macOS does not allow user-space apps to block local keyboard/mouse input.")
    }

    pub fn special_action(
        action: &str,
        _session_code: &str,
        _server_url: Option<&str>,
        _psk: Option<&str>,
    ) -> ActionOutcome {
        if crate::autostart::is_mas_sandboxed()
            && matches!(
                action,
                "lock_screen"
                    | "switch_window"
                    | "close_window"
                    | "show_desktop"
                    | "run_dialog"
                    | "launcher"
                    | "print_screen"
                    | "copy"
                    | "paste"
                    | "cut"
                    | "undo"
                    | "select_all"
                    | "ctrl_alt_del"
                    | "shutdown"
                    | "sign_out"
                    | "reboot"
            )
        {
            return ActionOutcome::fail(
                "This action is restricted by macOS App Sandbox in the Mac App Store edition. Use the Direct Download edition on the Guest Mac for full remote input and power control.",
            );
        }
        let cmd = CGEventFlags::CGEventFlagCommand;
        let alt = CGEventFlags::CGEventFlagAlternate;
        let shift = CGEventFlags::CGEventFlagShift;
        match action {
            "lock_screen" => {
                post_combo(12, cmd | CGEventFlags::CGEventFlagControl);
                ActionOutcome::ok("Sent Lock Screen (Cmd+Ctrl+Q)")
            }
            "task_manager" => {
                let _ = Command::new("open")
                    .arg("/System/Applications/Utilities/Activity Monitor.app")
                    .spawn();
                ActionOutcome::ok("Opened Activity Monitor")
            }
            "switch_window" => {
                post_combo(48, cmd);
                ActionOutcome::ok("Sent Cmd+Tab")
            }
            "close_window" => {
                post_combo(12, cmd);
                ActionOutcome::ok("Sent Cmd+Q")
            }
            "show_desktop" => {
                post_combo(103, CGEventFlags::empty());
                ActionOutcome::ok("Toggled Show Desktop (F11)")
            }
            "run_dialog" | "launcher" => {
                post_combo(49, cmd);
                ActionOutcome::ok("Opened Spotlight (Cmd+Space)")
            }
            "quick_menu" | "settings" => {
                let _ = Command::new("open").args(["-b", "com.apple.systempreferences"]).spawn();
                ActionOutcome::ok("Opened System Settings")
            }
            "file_explorer" => {
                let home = dirs::home_dir().unwrap_or_else(|| std::path::PathBuf::from("/"));
                let _ = Command::new("open").arg(home).spawn();
                ActionOutcome::ok("Opened Finder")
            }
            "print_screen" => {
                post_combo(20, cmd | shift);
                ActionOutcome::ok("Sent Screenshot (Cmd+Shift+3)")
            }
            "copy" => {
                post_combo(8, cmd);
                ActionOutcome::ok("Sent Cmd+C")
            }
            "paste" => {
                post_combo(9, cmd);
                ActionOutcome::ok("Sent Cmd+V")
            }
            "cut" => {
                post_combo(7, cmd);
                ActionOutcome::ok("Sent Cmd+X")
            }
            "undo" => {
                post_combo(6, cmd);
                ActionOutcome::ok("Sent Cmd+Z")
            }
            "select_all" => {
                post_combo(0, cmd);
                ActionOutcome::ok("Sent Cmd+A")
            }
            "ctrl_alt_del" => {
                post_combo(53, cmd | alt);
                ActionOutcome::ok("Sent Force Quit Applications (Cmd+Option+Esc)")
            }
            "elevate_admin" | "elevate_service" | "elevate_service_unattended" => ActionOutcome::fail(
                "macOS uses Screen Recording & Accessibility permissions rather than UAC elevation.",
            ),
            "shutdown" => {
                let _ = Command::new("osascript")
                    .args(["-e", "tell application \"System Events\" to shut down"])
                    .spawn();
                ActionOutcome::ok("Requested macOS shut down")
            }
            "sleep" => {
                let _ = Command::new("/usr/bin/pmset").arg("sleepnow").spawn();
                ActionOutcome::ok("Requested macOS sleep")
            }
            "hibernate" => ActionOutcome::fail("Hibernate is not directly supported via pmset on macOS."),
            "sign_out" => {
                let _ = Command::new("osascript")
                    .args(["-e", "tell application \"System Events\" to log out"])
                    .spawn();
                ActionOutcome::ok("Requested macOS user log out")
            }
            "reboot" => {
                let _ = Command::new("osascript")
                    .args(["-e", "tell application \"System Events\" to restart"])
                    .spawn();
                ActionOutcome::ok("Requested macOS restart")
            }
            "reboot_safe_mode" => ActionOutcome::fail(
                "Safe Mode reboot on macOS requires holding Power/Shift at boot.",
            ),
            _ => ActionOutcome::fail(format!("Unknown action: {action}")),
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
mod os {
    use super::ActionOutcome;
    use crate::protocol::{ModifiersState, OsPermissionsGranted};
    pub fn is_process_elevated() -> bool {
        false
    }
    pub fn can_process_elevate() -> bool {
        false
    }
    pub fn check_permissions() -> OsPermissionsGranted {
        OsPermissionsGranted {
            screen_recording: true,
            accessibility: true,
        }
    }
    pub fn request_permissions() -> OsPermissionsGranted {
        check_permissions()
    }
    pub fn mouse_move(_x: f64, _y: f64, _l: bool, _r: bool, _m: bool) {}
    pub fn mouse_button(_x: f64, _y: f64, _b: &str, _d: bool, _c: u32) {}
    pub fn mouse_wheel(_x: f64, _y: f64, _dx: i32, _dy: i32, _l: bool, _r: bool, _m: bool) {}
    pub fn key_event(_d: bool, _c: &str, _k: &str, _m: &ModifiersState) {}
    pub fn type_text(_t: &str) {}
    pub fn key_combo(_m: &[String], _c: &str) -> ActionOutcome {
        ActionOutcome::ok("noop")
    }
    pub fn set_input_locked(_locked: bool) -> ActionOutcome {
        ActionOutcome::ok("noop")
    }
    pub fn special_action(
        _a: &str,
        _code: &str,
        _server_url: Option<&str>,
        _psk: Option<&str>,
    ) -> ActionOutcome {
        ActionOutcome::ok("noop")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::DisplayInfo;
    use crate::protocol::WireMessage;

    #[test]
    fn serializes_key_combo_type_and_action_notice() {
        let combo: WireMessage = serde_json::from_str(
            r#"{"type":"key_combo","modifiers":["ctrl","alt"],"code":"Delete"}"#,
        )
        .expect("parse key_combo");
        assert!(matches!(combo, WireMessage::KeyCombo { .. }));

        let typed: WireMessage =
            serde_json::from_str(r#"{"type":"key_type","text":"hello\nworld"}"#)
                .expect("parse key_type");
        assert!(matches!(typed, WireMessage::KeyType { .. }));

        let notice = WireMessage::ActionNotice {
            action: "ctrl_alt_del".into(),
            ok: true,
            message: "Sent Ctrl+Alt+Del".into(),
        };
        let encoded = serde_json::to_string(&notice).expect("serialize action_notice");
        assert!(encoded.contains("\"action_notice\""));
    }

    #[test]
    fn maps_normalized_coords_without_overflow_or_nan() {
        let d = DisplayInfo {
            id: "1".into(),
            name: "Main".into(),
            x: 1920,
            y: -100,
            width: 1920,
            height: 1080,
            scale_factor: 1.0,
            is_primary: false,
            hdr: Some(false),
            source_id: String::new(),
        };
        assert_eq!(map_norm_to_display(0.0, 0.0, Some(&d)), (1920.0, -100.0));
        assert_eq!(map_norm_to_display(1.0, 1.0, Some(&d)), (3839.0, 979.0));
        assert_eq!(
            map_norm_to_display(f64::NAN, f64::INFINITY, Some(&d)),
            (1920.0 + 959.5, -100.0 + 539.5)
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_virtual_desktop_and_vks_work() {
        assert_eq!(
            os::virtual_screen_to_abs(-1920.0, 0.0, -1920.0, 0.0, 3840, 1080),
            (0, 0)
        );
        assert_eq!(
            os::virtual_screen_to_abs(1919.0, 1079.0, -1920.0, 0.0, 3840, 1080),
            (65535, 65535)
        );
        assert_eq!(os::map_vk("NumLock"), Some(0x90));
        assert_eq!(os::map_vk("ScrollLock"), Some(0x91));
        assert_eq!(os::map_vk("ContextMenu"), Some(0x5D));
        assert_eq!(os::map_vk("IntlBackslash"), Some(0xE2));
        assert_eq!(os::map_vk("AudioVolumeMute"), Some(0xAD));
        assert_eq!(os::map_vk("F24"), Some(0x87));

        // Mixed-DPI & negative-origin secondary monitor check
        let left_hidpi = DisplayInfo {
            id: "2".into(),
            name: "Left 4K".into(),
            x: -3840,
            y: 200,
            width: 3840,
            height: 2160,
            scale_factor: 1.5,
            is_primary: false,
            hdr: Some(false),
            source_id: String::new(),
        };
        assert_eq!(map_norm_to_display(0.0, 0.0, Some(&left_hidpi)), (-3840.0, 200.0));
        assert_eq!(map_norm_to_display(1.0, 1.0, Some(&left_hidpi)), (-1.0, 2359.0));
        assert_eq!(os::virtual_screen_to_abs(-1.0, 2359.0, -3840.0, 0.0, 7280, 2360), (34564, 65535));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn virtual_screen_to_abs_round_trips_every_pixel_center() {
        for &vw in &[1920i32, 2560, 3840, 7280] {
            let origin = if vw == 7280 { -3840.0 } else { 0.0 };
            for p in 0..vw {
                let (ax, _) = os::virtual_screen_to_abs(
                    origin + p as f64,
                    0.0,
                    origin,
                    0.0,
                    vw,
                    1080,
                );
                let landed = ((ax as i64 * vw as i64) >> 16) as i32;
                assert_eq!(
                    landed, p,
                    "pixel {p} of span {vw} mapped to abs {ax} which landed on {landed}"
                );
            }
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn extracts_bcd_guid_across_locales_and_rejects_invalid() {
        assert_eq!(
            os::extract_bcd_guid(
                "The entry was successfully copied to {802d5e32-0784-11da-bd33-000476eba25f}.\r\n"
            ),
            Some("{802d5e32-0784-11da-bd33-000476eba25f}".to_string())
        );
        assert_eq!(
            os::extract_bcd_guid("Der Eintrag wurde nach {CBD971BF-B7B8-4885-951A-FA03044F5D71} kopiert."),
            Some("{CBD971BF-B7B8-4885-951A-FA03044F5D71}".to_string())
        );
        assert_eq!(os::extract_bcd_guid("No GUID {current} or {not-a-valid-hex-uuid} here"), None);
    }

    #[test]
    fn windows_guest_modifier_synthesis_respects_explicit_modifiers_and_fallback() {
        let mut st = InputState::default();
        let ctrl_mods = ModifiersState {
            ctrl: true,
            ..Default::default()
        };
        let empty = ModifiersState::default();

        // Explicit ControlLeft + KeyC: no duplicate synthetic ControlLeft injected
        assert_eq!(
            st.plan_key_event(true, "ControlLeft", "Control", &ctrl_mods, true, true),
            (vec![], true, vec![])
        );
        assert_eq!(
            st.plan_key_event(true, "KeyC", "c", &ctrl_mods, true, true),
            (vec![], true, vec![])
        );
        assert_eq!(
            st.plan_key_event(false, "KeyC", "c", &ctrl_mods, true, true),
            (vec![], true, vec![])
        );
        assert_eq!(
            st.plan_key_event(false, "ControlLeft", "Control", &empty, true, true),
            (vec![], true, vec![])
        );

        // Implicit Ctrl+V (e.g. from iOS or legacy client without ControlLeft KeyDown):
        // synthesizes ControlLeft before KeyV down and releases it after KeyV up.
        assert_eq!(
            st.plan_key_event(true, "KeyV", "v", &ctrl_mods, true, true),
            (vec!["ControlLeft"], true, vec![])
        );
        assert_eq!(
            st.plan_key_event(false, "KeyV", "v", &ctrl_mods, true, true),
            (vec![], true, vec!["ControlLeft".to_string()])
        );
        assert!(st.synthetic_modifiers.is_empty());
        assert!(st.pressed_keys.is_empty());

        // Chorded implicit Ctrl+Shift+A + B: releases modifiers only once both keys go up
        let ctrl_shift = ModifiersState {
            ctrl: true,
            shift: true,
            ..Default::default()
        };
        assert_eq!(
            st.plan_key_event(true, "KeyA", "A", &ctrl_shift, true, true),
            (vec!["ControlLeft", "ShiftLeft"], true, vec![])
        );
        assert_eq!(
            st.plan_key_event(true, "KeyB", "B", &ctrl_shift, true, true),
            (vec![], true, vec![])
        );
        assert_eq!(
            st.plan_key_event(false, "KeyA", "A", &ctrl_shift, true, true),
            (vec![], true, vec![])
        );
        assert_eq!(
            st.plan_key_event(false, "KeyB", "B", &ctrl_shift, true, true),
            (vec![], true, vec!["ShiftLeft".to_string(), "ControlLeft".to_string()])
        );
    }
}
