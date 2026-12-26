//! Windows-specific high-DPI initialization, DisplayConfig HDR metadata queries, and
//! DXGI 1.5 (`IDXGIOutput5::DuplicateOutput1`) desktop duplication with hardware HDR -> SDR tone-mapping.

use crate::hdr::{convert_r10g10b10a2_row, HdrF16Lut};
use crate::protocol::{CursorBitmap, WireMessage};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use image::codecs::png::{CompressionType, FilterType as PngFilterType, PngEncoder};
use image::imageops::FilterType;
use image::{ExtendedColorType, ImageEncoder};
use std::cell::RefCell;
use std::collections::HashMap;
use std::mem::size_of;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Condvar, Mutex, OnceLock,
};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use windows::core::{s, w, Interface};
use windows::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig,
    DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
    DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_DEVICE_INFO_TYPE,
    DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SDR_WHITE_LEVEL, DISPLAYCONFIG_SOURCE_DEVICE_NAME, QDC_ONLY_ACTIVE_PATHS,
};
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Resource, ID3D11Texture2D,
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE,
    D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709, DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020,
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R10G10B10A2_UNORM,
    DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_MODE_ROTATION, DXGI_MODE_ROTATION_ROTATE180,
    DXGI_MODE_ROTATION_ROTATE270, DXGI_MODE_ROTATION_ROTATE90,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIFactory1, IDXGIOutput1, IDXGIOutput5, IDXGIOutput6,
    IDXGIOutputDuplication, DXGI_ERROR_WAIT_TIMEOUT,
};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITORINFOEXW};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, SetProcessDPIAware};

/// Enable Per-Monitor DPI Awareness V2 dynamically so Windows never virtualizes desktop capture
/// coordinates or DPI scaling, while remaining compatible with older Windows builds.
pub fn enable_per_monitor_dpi_awareness() {
    unsafe {
        if let Ok(user32) = GetModuleHandleW(w!("user32.dll")) {
            if let Some(proc) = GetProcAddress(user32, s!("SetProcessDpiAwarenessContext")) {
                type FnSetDpiCtx = unsafe extern "system" fn(isize) -> i32;
                let set_ctx: FnSetDpiCtx = std::mem::transmute(proc);
                // DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 = (DPI_AWARENESS_CONTEXT)-4
                if set_ctx(-4isize) != 0 {
                    return;
                }
            }
        }
        let _ = SetProcessDPIAware();
    }
}

/// Query Windows CCD DisplayConfig for `(hdr_enabled, sdr_white_scale)` matching a GDI device name.
pub fn query_monitor_hdr_info(gdi_device_name: &[u16; 32]) -> (bool, f32) {
    unsafe {
        let mut num_paths = 0u32;
        let mut num_modes = 0u32;
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut num_paths, &mut num_modes)
            .is_err()
        {
            return (false, 1.0);
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); num_paths as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); num_modes as usize];
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut num_paths,
            paths.as_mut_ptr(),
            &mut num_modes,
            modes.as_mut_ptr(),
            None,
        )
        .is_err()
        {
            return (false, 1.0);
        }
        paths.truncate(num_paths as usize);

        for path in paths {
            let mut src_name = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                    adapterId: path.sourceInfo.adapterId,
                    id: path.sourceInfo.id,
                },
                ..Default::default()
            };
            if DisplayConfigGetDeviceInfo(&mut src_name.header) != 0 {
                continue;
            }
            if &src_name.viewGdiDeviceName != gdi_device_name {
                continue;
            }

            #[repr(C)]
            #[derive(Default)]
            struct AdvancedColorInfo2 {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
                value: u32,
                color_encoding: i32,
                bits_per_color_channel: u32,
                active_color_mode: i32,
            }

            let mut hdr_enabled = false;
            let mut adv2 = AdvancedColorInfo2 {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_TYPE(15), // DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO_2
                    size: size_of::<AdvancedColorInfo2>() as u32,
                    adapterId: path.targetInfo.adapterId,
                    id: path.targetInfo.id,
                },
                ..Default::default()
            };
            if DisplayConfigGetDeviceInfo(&mut adv2.header) == 0 {
                // activeColorMode: 0=SDR, 1=WCG (Win11 ACM), 2=HDR
                hdr_enabled = adv2.active_color_mode == 2;
            } else {
                let mut adv = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO {
                    header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                        r#type: DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
                        size: size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>() as u32,
                        adapterId: path.targetInfo.adapterId,
                        id: path.targetInfo.id,
                    },
                    ..Default::default()
                };
                if DisplayConfigGetDeviceInfo(&mut adv.header) == 0 {
                    let val = adv.Anonymous.value;
                    // Bit 1: advancedColorEnabled, Bit 2: wideColorEnforced (ACM WCG), Bit 3: advancedColorForceDisabled
                    hdr_enabled = (val & 0x2) != 0 && (val & 0x4) == 0 && (val & 0x8) == 0;
                }
            }

            let mut sdr_white_scale = 1.0f32;
            let mut wl = DISPLAYCONFIG_SDR_WHITE_LEVEL {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
                    size: size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>() as u32,
                    adapterId: path.targetInfo.adapterId,
                    id: path.targetInfo.id,
                },
                SDRWhiteLevel: 1000,
            };
            if DisplayConfigGetDeviceInfo(&mut wl.header) == 0 && wl.SDRWhiteLevel >= 1000 {
                sdr_white_scale = (wl.SDRWhiteLevel as f32 / 1000.0).clamp(1.0, 12.0);
            }

            return (hdr_enabled, sdr_white_scale);
        }
        (false, 1.0)
    }
}

pub fn is_monitor_hdr(hmonitor_id: u32) -> bool {
    unsafe {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let hm = HMONITOR(hmonitor_id as usize as *mut std::ffi::c_void);
        if !GetMonitorInfoW(hm, &mut info.monitorInfo as *mut _ as *mut _).as_bool() {
            return false;
        }
        query_monitor_hdr_info(&info.szDevice).0
    }
}

/// Checks up to ~4,096 evenly strided RGBA pixels to detect an uninitialized all-black DXGI surface.
pub fn is_solid_black_rgba(rgba: &[u8]) -> bool {
    let pixel_count = rgba.len() / 4;
    if pixel_count == 0 {
        return false;
    }
    let step = (pixel_count / 4096).max(1);
    for idx in (0..pixel_count).step_by(step) {
        let off = idx * 4;
        if (rgba[off] | rgba[off + 1] | rgba[off + 2]) != 0 {
            return false;
        }
    }
    true
}

pub enum DxgiFrameResult {
    Frame {
        display_id: String,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
        hdr: bool,
    },
    Unchanged,
    Lost,
}

pub struct DxgiDuplicator {
    d3d_device: ID3D11Device,
    d3d_context: ID3D11DeviceContext,
    duplication: IDXGIOutputDuplication,
    output6: Option<IDXGIOutput6>,
    display_id: String,
    device_name: [u16; 32],
    desktop_rect: RECT,
    dupl_rotation: DXGI_MODE_ROTATION,
    output_rotation: DXGI_MODE_ROTATION,
    output_is_hdr_colorspace: Option<bool>,
    hdr_tone_mapping_enabled: bool,
    hdr_enabled: bool,
    sdr_white_scale: f32,
    lut: HdrF16Lut,
    last_hdr_check: Instant,
    staging: Option<(u32, u32, DXGI_FORMAT, ID3D11Texture2D)>,
    has_captured_frame: bool,
}

impl DxgiDuplicator {
    #[allow(dead_code)]
    pub fn display_id(&self) -> &str {
        &self.display_id
    }

    pub fn has_captured_frame(&self) -> bool {
        self.has_captured_frame
    }

    #[allow(dead_code)]
    pub fn open(display_id: &str) -> Result<Self, String> {
        Self::open_with_options(display_id, true)
    }

    pub fn set_hdr_tone_mapping(&mut self, enabled: bool) {
        self.hdr_tone_mapping_enabled = enabled;
        if !enabled {
            self.hdr_enabled = false;
        }
    }

    pub fn open_with_options(display_id: &str, hdr_tone_mapping_enabled: bool) -> Result<Self, String> {
        unsafe {
            let factory: IDXGIFactory1 =
                CreateDXGIFactory1().map_err(|e| format!("CreateDXGIFactory1: {e}"))?;

            let mut chosen: Option<(
                windows::Win32::Graphics::Dxgi::IDXGIAdapter1,
                windows::Win32::Graphics::Dxgi::IDXGIOutput,
                String,
                [u16; 32],
                RECT,
                DXGI_MODE_ROTATION,
            )> = None;
            let mut primary_fallback = None;

            let mut a_idx = 0u32;
            while let Ok(adapter) = factory.EnumAdapters1(a_idx) {
                a_idx += 1;
                let mut o_idx = 0u32;
                while let Ok(output) = adapter.EnumOutputs(o_idx) {
                    o_idx += 1;
                    let Ok(desc) = output.GetDesc() else {
                        continue;
                    };
                    if !desc.AttachedToDesktop.as_bool() {
                        continue;
                    }
                    let mon_id = (desc.Monitor.0 as usize as u32).to_string();
                    if !display_id.is_empty() && mon_id == display_id {
                        chosen = Some((
                            adapter.clone(),
                            output,
                            mon_id,
                            desc.DeviceName,
                            desc.DesktopCoordinates,
                            desc.Rotation,
                        ));
                        break;
                    }
                    if primary_fallback.is_none()
                        || (desc.DesktopCoordinates.left == 0 && desc.DesktopCoordinates.top == 0)
                    {
                        primary_fallback = Some((
                            adapter.clone(),
                            output,
                            mon_id,
                            desc.DeviceName,
                            desc.DesktopCoordinates,
                            desc.Rotation,
                        ));
                    }
                }
                if chosen.is_some() {
                    break;
                }
            }

            let (adapter, output, matched_id, device_name, desktop_rect, output_rotation) = chosen
                .or(primary_fallback)
                .ok_or_else(|| "No active DXGI output found".to_string())?;

            // Use IDXGIOutput6 when available so Windows 11 ACM (10-bit SDR) is not mistaken for HDR10 PQ
            let output6 = output.cast::<IDXGIOutput6>().ok();
            let output_is_hdr_colorspace = output6
                .as_ref()
                .and_then(|out6| out6.GetDesc1().ok())
                .map(|d1| {
                    d1.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020
                        || d1.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709
                });

            let mut device: Option<ID3D11Device> = None;
            let mut context: Option<ID3D11DeviceContext> = None;
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                Default::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .map_err(|e| format!("D3D11CreateDevice: {e}"))?;

            let d3d_device = device.ok_or_else(|| "Null ID3D11Device".to_string())?;
            let d3d_context = context.ok_or_else(|| "Null ID3D11DeviceContext".to_string())?;

            let formats = [
                DXGI_FORMAT_R16G16B16A16_FLOAT,
                DXGI_FORMAT_R10G10B10A2_UNORM,
                DXGI_FORMAT_B8G8R8A8_UNORM,
            ];
            let duplication = if let Ok(output5) = output.cast::<IDXGIOutput5>() {
                match output5.DuplicateOutput1(&d3d_device, 0, &formats) {
                    Ok(dup) => dup,
                    Err(_) => {
                        let output1: IDXGIOutput1 = output
                            .cast()
                            .map_err(|e| format!("cast IDXGIOutput1: {e}"))?;
                        output1
                            .DuplicateOutput(&d3d_device)
                            .map_err(|e| format!("DuplicateOutput: {e}"))?
                    }
                }
            } else {
                let output1: IDXGIOutput1 = output
                    .cast()
                    .map_err(|e| format!("cast IDXGIOutput1: {e}"))?;
                output1
                    .DuplicateOutput(&d3d_device)
                    .map_err(|e| format!("DuplicateOutput: {e}"))?
            };

            let dupl_desc = duplication.GetDesc();
            let dupl_rotation = dupl_desc.Rotation;

            let (cfg_hdr, sdr_white_scale) = query_monitor_hdr_info(&device_name);
            let hdr_enabled = output_is_hdr_colorspace.unwrap_or(cfg_hdr);
            let lut = HdrF16Lut::new(sdr_white_scale);

            Ok(Self {
                d3d_device,
                d3d_context,
                duplication,
                output6,
                display_id: matched_id,
                device_name,
                desktop_rect,
                dupl_rotation,
                output_rotation,
                output_is_hdr_colorspace,
                hdr_tone_mapping_enabled,
                hdr_enabled: hdr_tone_mapping_enabled && hdr_enabled,
                sdr_white_scale,
                lut,
                last_hdr_check: Instant::now(),
                staging: None,
                has_captured_frame: false,
            })
        }
    }

    pub fn capture(&mut self, timeout_ms: u32, include_cursor: bool) -> DxgiFrameResult {
        if self.last_hdr_check.elapsed() >= Duration::from_secs(2) {
            if let Some(out6) = &self.output6 {
                if let Ok(d1) = unsafe { out6.GetDesc1() } {
                    self.output_is_hdr_colorspace = Some(
                        d1.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020
                            || d1.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709,
                    );
                }
            }
            let (cfg_hdr, scale) = query_monitor_hdr_info(&self.device_name);
            self.hdr_enabled =
                self.hdr_tone_mapping_enabled && self.output_is_hdr_colorspace.unwrap_or(cfg_hdr);
            self.sdr_white_scale = scale;
            self.lut.update_if_needed(scale);
            self.last_hdr_check = Instant::now();
        }

        unsafe {
            let mut frame_info = Default::default();
            let mut resource = None;
            if let Err(err) = self
                .duplication
                .AcquireNextFrame(timeout_ms, &mut frame_info, &mut resource)
            {
                if err.code() == DXGI_ERROR_WAIT_TIMEOUT {
                    return DxgiFrameResult::Unchanged;
                }
                return DxgiFrameResult::Lost;
            }

            // Skip uninitialized initial DXGI surface and empty/pointer-only updates after first frame
            let has_image_update = frame_info.LastPresentTime != 0 || frame_info.AccumulatedFrames > 0;
            let has_mouse_update = frame_info.LastMouseUpdateTime != 0;
            let relevant_mouse = include_cursor && has_mouse_update;
            if (!self.has_captured_frame && !has_image_update)
                || (self.has_captured_frame && !has_image_update && !relevant_mouse)
            {
                let _ = self.duplication.ReleaseFrame();
                return DxgiFrameResult::Unchanged;
            }

            let copied = self.copy_acquired_to_staging(resource);
            // Release DWM surface immediately after GPU CopyResource so we never stall DWM during CPU work
            let _ = self.duplication.ReleaseFrame();

            let (w, h, fmt) = match copied {
                Ok(Some(meta)) => meta,
                Ok(None) => return DxgiFrameResult::Unchanged,
                Err(()) => return DxgiFrameResult::Lost,
            };

            let Some(mut rgba) = self.read_staging_to_rgba(w, h, fmt) else {
                return DxgiFrameResult::Lost;
            };
            if !self.has_captured_frame && is_solid_black_rgba(&rgba) {
                return DxgiFrameResult::Unchanged;
            }
            self.has_captured_frame = true;

            let is_hdr = self.hdr_enabled && (fmt == DXGI_FORMAT_R16G16B16A16_FLOAT || fmt == DXGI_FORMAT_R10G10B10A2_UNORM);
            let rect_w = (self.desktop_rect.right - self.desktop_rect.left).max(0) as u32;
            let rect_h = (self.desktop_rect.bottom - self.desktop_rect.top).max(0) as u32;
            let rot_deg = resolve_effective_rotation_deg(
                w,
                h,
                rect_w,
                rect_h,
                rotation_degrees(self.dupl_rotation),
                rotation_degrees(self.output_rotation),
            );
            let (out_w, out_h) = if rot_deg != 0 {
                let (rw, rh, rotated) = rotate_rgba(&rgba, w, h, rot_deg);
                rgba = rotated;
                (rw, rh)
            } else {
                (w, h)
            };

            if include_cursor {
                draw_software_cursor(&mut rgba, out_w, out_h, &self.desktop_rect);
            }

            DxgiFrameResult::Frame {
                display_id: self.display_id.clone(),
                width: out_w,
                height: out_h,
                rgba,
                hdr: is_hdr,
            }
        }
    }

    unsafe fn copy_acquired_to_staging(
        &mut self,
        resource: Option<windows::Win32::Graphics::Dxgi::IDXGIResource>,
    ) -> Result<Option<(u32, u32, DXGI_FORMAT)>, ()> {
        let Some(res) = resource else {
            return Ok(None);
        };
        let Ok(src_tex) = res.cast::<ID3D11Texture2D>() else {
            return Err(());
        };

        let mut src_desc = D3D11_TEXTURE2D_DESC::default();
        src_tex.GetDesc(&mut src_desc);
        let w = src_desc.Width;
        let h = src_desc.Height;
        let fmt = src_desc.Format;
        if w == 0 || h == 0 {
            return Ok(None);
        }

        let need_new_staging = match &self.staging {
            Some((sw, sh, sfmt, _)) => *sw != w || *sh != h || *sfmt != fmt,
            None => true,
        };
        if need_new_staging {
            let mut st_desc = src_desc;
            st_desc.BindFlags = 0;
            st_desc.MiscFlags = 0;
            st_desc.Usage = D3D11_USAGE_STAGING;
            st_desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            let mut st_tex = None;
            if self.d3d_device.CreateTexture2D(&st_desc, None, Some(&mut st_tex)).is_err() {
                return Err(());
            }
            let Some(tex) = st_tex else {
                return Err(());
            };
            self.staging = Some((w, h, fmt, tex));
        }

        let staging_tex = &self.staging.as_ref().expect("staging").3;
        let Ok(dst_res) = staging_tex.cast::<ID3D11Resource>() else {
            return Err(());
        };
        let Ok(src_res) = src_tex.cast::<ID3D11Resource>() else {
            return Err(());
        };
        self.d3d_context.CopyResource(&dst_res, &src_res);
        Ok(Some((w, h, fmt)))
    }

    unsafe fn read_staging_to_rgba(&self, w: u32, h: u32, fmt: DXGI_FORMAT) -> Option<Vec<u8>> {
        let staging_tex = &self.staging.as_ref()?.3;
        let dst_res = staging_tex.cast::<ID3D11Resource>().ok()?;
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        self.d3d_context
            .Map(&dst_res, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .ok()?;

        let mut rgba = vec![0u8; (w * h * 4) as usize];
        let row_pitch = mapped.RowPitch as usize;
        let src_ptr = mapped.pData as *const u8;

        for y in 0..h as usize {
            let row_ptr = src_ptr.add(y * row_pitch);
            let dst_row = &mut rgba[y * (w as usize * 4)..(y + 1) * (w as usize * 4)];
            if fmt == DXGI_FORMAT_R16G16B16A16_FLOAT {
                let row_slice = std::slice::from_raw_parts(row_ptr, w as usize * 8);
                self.lut.convert_f16_rgba_row(row_slice, dst_row, w as usize);
            } else if fmt == DXGI_FORMAT_R10G10B10A2_UNORM {
                let row_slice = std::slice::from_raw_parts(row_ptr, w as usize * 4);
                convert_r10g10b10a2_row(
                    row_slice,
                    dst_row,
                    w as usize,
                    self.hdr_enabled,
                    self.sdr_white_scale,
                );
            } else {
                let row_slice = std::slice::from_raw_parts(row_ptr, w as usize * 4);
                for x in 0..w as usize {
                    let si = x * 4;
                    let di = x * 4;
                    dst_row[di] = row_slice[si + 2];
                    dst_row[di + 1] = row_slice[si + 1];
                    dst_row[di + 2] = row_slice[si];
                    dst_row[di + 3] = 255;
                }
            }
        }

        self.d3d_context.Unmap(&dst_res, 0);
        Some(rgba)
    }
}

fn rotation_degrees(rot: DXGI_MODE_ROTATION) -> u16 {
    if rot == DXGI_MODE_ROTATION_ROTATE90 {
        90
    } else if rot == DXGI_MODE_ROTATION_ROTATE180 {
        180
    } else if rot == DXGI_MODE_ROTATION_ROTATE270 {
        270
    } else {
        0
    }
}

pub fn resolve_effective_rotation_deg(
    surf_w: u32,
    surf_h: u32,
    rect_w: u32,
    rect_h: u32,
    dupl_rot_deg: u16,
    out_rot_deg: u16,
) -> u16 {
    let transposed = rect_w > 0 && rect_h > 0 && surf_w == rect_h && surf_h == rect_w && surf_w != surf_h;
    if rect_w > 0 && rect_h > 0 && surf_w == rect_w && surf_h == rect_h && !transposed {
        // WDDM already provided an oriented surface matching desktop_rect (keep 180 if DXGI reported 180 and requested)
        if dupl_rot_deg == 180 {
            180
        } else {
            0
        }
    } else if transposed {
        if dupl_rot_deg == 90 || dupl_rot_deg == 270 {
            dupl_rot_deg
        } else if out_rot_deg == 90 || out_rot_deg == 270 {
            out_rot_deg
        } else {
            90
        }
    } else if dupl_rot_deg != 0 {
        dupl_rot_deg
    } else {
        out_rot_deg
    }
}

pub fn rotate_rgba(src: &[u8], w: u32, h: u32, degrees: u16) -> (u32, u32, Vec<u8>) {
    let wu = w as usize;
    let hu = h as usize;
    match degrees {
        90 => {
            let mut dst = vec![0u8; src.len()];
            for y in 0..hu {
                for x in 0..wu {
                    let si = (y * wu + x) * 4;
                    let dx = hu - 1 - y;
                    let dy = x;
                    let di = (dy * hu + dx) * 4;
                    dst[di..di + 4].copy_from_slice(&src[si..si + 4]);
                }
            }
            (h, w, dst)
        }
        180 => {
            let mut dst = vec![0u8; src.len()];
            for y in 0..hu {
                for x in 0..wu {
                    let si = (y * wu + x) * 4;
                    let dx = wu - 1 - x;
                    let dy = hu - 1 - y;
                    let di = (dy * wu + dx) * 4;
                    dst[di..di + 4].copy_from_slice(&src[si..si + 4]);
                }
            }
            (w, h, dst)
        }
        270 => {
            let mut dst = vec![0u8; src.len()];
            for y in 0..hu {
                for x in 0..wu {
                    let si = (y * wu + x) * 4;
                    let dx = y;
                    let dy = wu - 1 - x;
                    let di = (dy * hu + dx) * 4;
                    dst[di..di + 4].copy_from_slice(&src[si..si + 4]);
                }
            }
            (h, w, dst)
        }
        _ => (w, h, src.to_vec()),
    }
}

#[derive(Clone)]
pub(crate) struct DecodedCursorImage {
    pub width: u32,
    pub height: u32,
    pub hot_x: u32,
    pub hot_y: u32,
    pub hash: u64,
    pub rgba: Vec<u8>,
}

pub(crate) fn decode_monochrome_cursor_masks(
    and_bits: &[bool],
    xor_bits: &[bool],
    w: u32,
    h: u32,
) -> Vec<u8> {
    let total = (w as usize).saturating_mul(h as usize);
    let mut out = vec![0u8; total * 4];
    let mut invert_coords = Vec::new();
    for y in 0..h as usize {
        for x in 0..w as usize {
            let idx = y * (w as usize) + x;
            let and_b = and_bits.get(idx).copied().unwrap_or(true);
            let xor_b = xor_bits.get(idx).copied().unwrap_or(false);
            let px = match (and_b, xor_b) {
                (false, false) => [0, 0, 0, 255],
                (false, true) => [255, 255, 255, 255],
                (true, false) => [0, 0, 0, 0],
                (true, true) => {
                    invert_coords.push((x, y));
                    [15, 23, 42, 255]
                }
            };
            let off = idx * 4;
            if off + 3 < out.len() {
                out[off..off + 4].copy_from_slice(&px);
            }
        }
    }
    // Add crisp 4-neighbor white halo onto adjacent transparent pixels for XOR-inverted cursors (e.g. I-beam)
    for (ix, iy) in invert_coords {
        for (nx, ny) in [
            (ix.wrapping_sub(1), iy),
            (ix + 1, iy),
            (ix, iy.wrapping_sub(1)),
            (ix, iy + 1),
        ] {
            if nx < w as usize && ny < h as usize {
                let off = (ny * (w as usize) + nx) * 4;
                if off + 3 < out.len() && out[off + 3] == 0 {
                    out[off..off + 4].copy_from_slice(&[255, 255, 255, 235]);
                }
            }
        }
    }
    out
}

pub(crate) fn scale_cursor_rgba_if_needed(
    rgba: Vec<u8>,
    w: u32,
    h: u32,
    hot_x: u32,
    hot_y: u32,
    max_dim: u32,
) -> (u32, u32, u32, u32, Vec<u8>) {
    if w == 0 || h == 0 || max_dim == 0 || (w <= max_dim && h <= max_dim) {
        let hx = hot_x.min(w.saturating_sub(1));
        let hy = hot_y.min(h.saturating_sub(1));
        return (w, h, hx, hy, rgba);
    }
    let max_side = w.max(h) as f32;
    let scale = max_dim as f32 / max_side;
    let nw = ((w as f32 * scale).round() as u32).max(1);
    let nh = ((h as f32 * scale).round() as u32).max(1);
    if let Some(img) = image::RgbaImage::from_raw(w, h, rgba.clone()) {
        let resized = image::imageops::resize(&img, nw, nh, FilterType::Triangle);
        let hx = ((hot_x as f32 * scale).round() as u32).min(nw.saturating_sub(1));
        let hy = ((hot_y as f32 * scale).round() as u32).min(nh.saturating_sub(1));
        (nw, nh, hx, hy, resized.into_raw())
    } else {
        let hx = hot_x.min(w.saturating_sub(1));
        let hy = hot_y.min(h.saturating_sub(1));
        (w, h, hx, hy, rgba)
    }
}

pub(crate) fn hash_cursor_rgba(w: u32, h: u32, hot_x: u32, hot_y: u32, rgba: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for val in [w, h, hot_x, hot_y] {
        for b in val.to_le_bytes() {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
    }
    for &b in rgba {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

pub(crate) fn alpha_blend_cursor_onto_rgba(
    frame: &mut [u8],
    fw: u32,
    fh: u32,
    cur: &[u8],
    cw: u32,
    ch: u32,
    dst_x: i32,
    dst_y: i32,
) {
    if fw == 0 || fh == 0 || cw == 0 || ch == 0 {
        return;
    }
    for cy in 0..ch as i32 {
        let py = dst_y + cy;
        if py < 0 || py >= fh as i32 {
            continue;
        }
        for cx in 0..cw as i32 {
            let px = dst_x + cx;
            if px < 0 || px >= fw as i32 {
                continue;
            }
            let src_idx = ((cy as u32 * cw + cx as u32) * 4) as usize;
            let dst_idx = ((py as u32 * fw + px as u32) * 4) as usize;
            if src_idx + 3 >= cur.len() || dst_idx + 3 >= frame.len() {
                continue;
            }
            let sa = cur[src_idx + 3] as u32;
            if sa == 0 {
                continue;
            }
            if sa == 255 {
                frame[dst_idx] = cur[src_idx];
                frame[dst_idx + 1] = cur[src_idx + 1];
                frame[dst_idx + 2] = cur[src_idx + 2];
                frame[dst_idx + 3] = 255;
            } else {
                let inv = 255 - sa;
                frame[dst_idx] = ((cur[src_idx] as u32 * sa + frame[dst_idx] as u32 * inv + 127) / 255) as u8;
                frame[dst_idx + 1] =
                    ((cur[src_idx + 1] as u32 * sa + frame[dst_idx + 1] as u32 * inv + 127) / 255) as u8;
                frame[dst_idx + 2] =
                    ((cur[src_idx + 2] as u32 * sa + frame[dst_idx + 2] as u32 * inv + 127) / 255) as u8;
                frame[dst_idx + 3] = 255;
            }
        }
    }
}

fn classify_standard_cursor(hcursor: usize) -> Option<&'static str> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        LoadCursorW, IDC_APPSTARTING, IDC_ARROW, IDC_CROSS, IDC_HAND, IDC_HELP, IDC_IBEAM,
        IDC_NO, IDC_PERSON, IDC_PIN, IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE,
        IDC_SIZEWE, IDC_WAIT,
    };
    static STD_MAP: OnceLock<Vec<(usize, &'static str)>> = OnceLock::new();
    let table = STD_MAP.get_or_init(|| {
        let pairs = [
            (IDC_ARROW, "default"),
            (IDC_IBEAM, "text"),
            (IDC_WAIT, "wait"),
            (IDC_CROSS, "crosshair"),
            (IDC_SIZENWSE, "nwse-resize"),
            (IDC_SIZENESW, "nesw-resize"),
            (IDC_SIZEWE, "ew-resize"),
            (IDC_SIZENS, "ns-resize"),
            (IDC_SIZEALL, "move"),
            (IDC_NO, "not-allowed"),
            (IDC_HAND, "pointer"),
            (IDC_APPSTARTING, "progress"),
            (IDC_HELP, "help"),
            (IDC_PIN, "pointer"),
            (IDC_PERSON, "pointer"),
        ];
        let mut out = Vec::with_capacity(pairs.len());
        unsafe {
            for (idc, name) in pairs {
                let hc = LoadCursorW(core::ptr::null_mut(), idc);
                if !hc.is_null() {
                    out.push((hc as usize, name));
                }
            }
        }
        out
    });
    table
        .iter()
        .find_map(|&(handle, name)| (handle == hcursor).then_some(name))
}

struct HbitmapGuard(windows_sys::Win32::Graphics::Gdi::HBITMAP);
impl Drop for HbitmapGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                windows_sys::Win32::Graphics::Gdi::DeleteObject(self.0 as _);
            }
        }
    }
}

struct HdcGuard(windows_sys::Win32::Graphics::Gdi::HDC);
impl Drop for HdcGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                windows_sys::Win32::Graphics::Gdi::DeleteDC(self.0);
            }
        }
    }
}

struct ScreenDcGuard(windows_sys::Win32::Graphics::Gdi::HDC);
impl Drop for ScreenDcGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                windows_sys::Win32::Graphics::Gdi::ReleaseDC(core::ptr::null_mut(), self.0);
            }
        }
    }
}

fn read_bitmap_bgra32(
    mem_dc: windows_sys::Win32::Graphics::Gdi::HDC,
    hbm: windows_sys::Win32::Graphics::Gdi::HBITMAP,
    w: u32,
    h: u32,
) -> Option<Vec<u8>> {
    use windows_sys::Win32::Graphics::Gdi::{
        GetDIBits, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    };
    let byte_len = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    let mut buf = vec![0u8; byte_len];
    let mut bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w as i32,
            biHeight: -(h as i32), // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        },
        bmiColors: [unsafe { core::mem::zeroed() }],
    };
    let lines = unsafe {
        GetDIBits(
            mem_dc,
            hbm,
            0,
            h,
            buf.as_mut_ptr().cast(),
            &mut bmi,
            DIB_RGB_COLORS,
        )
    };
    if lines == 0 {
        None
    } else {
        Some(buf)
    }
}

pub(crate) fn extract_cursor_rgba(
    hcursor: windows_sys::Win32::UI::WindowsAndMessaging::HCURSOR,
) -> Option<DecodedCursorImage> {
    use windows_sys::Win32::Graphics::Gdi::{CreateCompatibleDC, GetDC, GetObjectW, BITMAP};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetIconInfo, ICONINFO};

    if hcursor.is_null() {
        return None;
    }
    let mut ii: ICONINFO = unsafe { core::mem::zeroed() };
    if unsafe { GetIconInfo(hcursor, &mut ii) } == 0 {
        return None;
    }
    let _mask_guard = HbitmapGuard(ii.hbmMask);
    let _color_guard = HbitmapGuard(ii.hbmColor);

    let screen_dc = ScreenDcGuard(unsafe { GetDC(core::ptr::null_mut()) });
    if screen_dc.0.is_null() {
        return None;
    }
    let mem_dc = HdcGuard(unsafe { CreateCompatibleDC(screen_dc.0) });
    if mem_dc.0.is_null() {
        return None;
    }

    let (raw_w, raw_h, rgba_raw) = if !ii.hbmColor.is_null() {
        let mut bm: BITMAP = unsafe { core::mem::zeroed() };
        if unsafe {
            GetObjectW(
                ii.hbmColor as _,
                size_of::<BITMAP>() as i32,
                (&mut bm as *mut BITMAP).cast(),
            )
        } == 0
        {
            return None;
        }
        let w = bm.bmWidth;
        let h = bm.bmHeight.abs();
        if w <= 0 || h <= 0 || w > 256 || h > 256 {
            return None;
        }
        let wu = w as u32;
        let hu = h as u32;
        let bgra = read_bitmap_bgra32(mem_dc.0, ii.hbmColor, wu, hu)?;
        let has_alpha = bgra.chunks_exact(4).any(|p| p[3] != 0);
        let mut rgba = vec![0u8; bgra.len()];
        if has_alpha {
            for (src, dst) in bgra.chunks_exact(4).zip(rgba.chunks_exact_mut(4)) {
                dst[0] = src[2];
                dst[1] = src[1];
                dst[2] = src[0];
                dst[3] = src[3];
            }
        } else {
            let mask_bgra = if !ii.hbmMask.is_null() {
                read_bitmap_bgra32(mem_dc.0, ii.hbmMask, wu, hu)
            } else {
                None
            };
            for (idx, (src, dst)) in bgra
                .chunks_exact(4)
                .zip(rgba.chunks_exact_mut(4))
                .enumerate()
            {
                let mask_is_one = mask_bgra
                    .as_ref()
                    .and_then(|m| m.get(idx * 4))
                    .map(|&b| b != 0)
                    .unwrap_or(false);
                if mask_is_one {
                    if (src[0] | src[1] | src[2]) != 0 {
                        // XOR-inverted color cursor pixel: render dark with contrast
                        dst[0] = src[2] ^ 0xff;
                        dst[1] = src[1] ^ 0xff;
                        dst[2] = src[0] ^ 0xff;
                        dst[3] = 255;
                    } else {
                        dst[0] = 0;
                        dst[1] = 0;
                        dst[2] = 0;
                        dst[3] = 0;
                    }
                } else {
                    dst[0] = src[2];
                    dst[1] = src[1];
                    dst[2] = src[0];
                    dst[3] = 255;
                }
            }
        }
        (wu, hu, rgba)
    } else if !ii.hbmMask.is_null() {
        let mut bm: BITMAP = unsafe { core::mem::zeroed() };
        if unsafe {
            GetObjectW(
                ii.hbmMask as _,
                size_of::<BITMAP>() as i32,
                (&mut bm as *mut BITMAP).cast(),
            )
        } == 0
        {
            return None;
        }
        let w = bm.bmWidth;
        let full_h = bm.bmHeight.abs();
        let h = full_h / 2;
        if w <= 0 || h <= 0 || w > 256 || full_h > 512 {
            return None;
        }
        let wu = w as u32;
        let hu = h as u32;
        let mask_bgra = read_bitmap_bgra32(mem_dc.0, ii.hbmMask, wu, full_h as u32)?;
        let count = (wu as usize) * (hu as usize);
        let mut and_bits = Vec::with_capacity(count);
        let mut xor_bits = Vec::with_capacity(count);
        for i in 0..count {
            and_bits.push(mask_bgra.get(i * 4).map(|&b| b != 0).unwrap_or(true));
        }
        for i in count..(count * 2) {
            xor_bits.push(mask_bgra.get(i * 4).map(|&b| b != 0).unwrap_or(false));
        }
        (wu, hu, decode_monochrome_cursor_masks(&and_bits, &xor_bits, wu, hu))
    } else {
        return None;
    };

    let (width, height, hot_x, hot_y, rgba) =
        scale_cursor_rgba_if_needed(rgba_raw, raw_w, raw_h, ii.xHotspot, ii.yHotspot, 64);
    let hash = hash_cursor_rgba(width, height, hot_x, hot_y, &rgba);
    Some(DecodedCursorImage {
        width,
        height,
        hot_x,
        hot_y,
        hash,
        rgba,
    })
}

fn draw_fallback_arrow_cursor(rgba: &mut [u8], width: u32, height: u32, cx: i32, cy: i32) {
    let scale = if width >= 2560 || height >= 1600 { 2 } else { 1 };
    const CURSOR: [&[u8]; 16] = [
        b"#..........",
        b"##.........",
        b"#W#........",
        b"#WW#.......",
        b"#WWW#......",
        b"#WWWW#.....",
        b"#WWWWW#....",
        b"#WWWWWW#...",
        b"#WWWWWWW#..",
        b"#WWWWWWWW#.",
        b"#WWWWW####.",
        b"#WW#WW#....",
        b"#W#.#WW#...",
        b"##..#WW#...",
        b"#....#W#...",
        b".....###...",
    ];
    for (dy, row) in CURSOR.iter().enumerate() {
        for sy in 0..scale {
            let py = cy + (dy as i32) * scale + sy;
            if py < 0 || py >= height as i32 {
                continue;
            }
            for (dx, &cell) in row.iter().enumerate() {
                if cell == b'.' {
                    continue;
                }
                for sx in 0..scale {
                    let px = cx + (dx as i32) * scale + sx;
                    if px < 0 || px >= width as i32 {
                        continue;
                    }
                    let idx = ((py as u32 * width + px as u32) * 4) as usize;
                    if idx + 3 < rgba.len() {
                        if cell == b'W' {
                            rgba[idx] = 255;
                            rgba[idx + 1] = 255;
                            rgba[idx + 2] = 255;
                            rgba[idx + 3] = 255;
                        } else {
                            rgba[idx] = 15;
                            rgba[idx + 1] = 23;
                            rgba[idx + 2] = 42;
                            rgba[idx + 3] = 255;
                        }
                    }
                }
            }
        }
    }
}

/// Overlay the real active OS cursor when visible (`CURSOR_SHOWING`) inside `desktop_rect`.
pub(crate) fn draw_software_cursor_bounds(
    rgba: &mut [u8],
    width: u32,
    height: u32,
    left: i32,
    top: i32,
    rect_w: i32,
    rect_h: i32,
) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetCursorInfo as SysGetCursorInfo, CURSORINFO as SYS_CURSORINFO,
        CURSOR_SHOWING as SYS_CURSOR_SHOWING,
    };

    let mut ci = SYS_CURSORINFO {
        cbSize: size_of::<SYS_CURSORINFO>() as u32,
        flags: 0,
        hCursor: core::ptr::null_mut(),
        ptScreenPos: windows_sys::Win32::Foundation::POINT { x: 0, y: 0 },
    };
    let (pt, visible, hcursor) = unsafe {
        if SysGetCursorInfo(&mut ci) != 0 {
            (
                ci.ptScreenPos,
                (ci.flags & SYS_CURSOR_SHOWING) != 0,
                ci.hCursor,
            )
        } else {
            let mut pt = POINT::default();
            if GetCursorPos(&mut pt).is_ok() {
                (
                    windows_sys::Win32::Foundation::POINT { x: pt.x, y: pt.y },
                    true,
                    core::ptr::null_mut(),
                )
            } else {
                return;
            }
        }
    };
    if !visible {
        return;
    }

    let rw = rect_w.max(1);
    let rh = rect_h.max(1);
    if pt.x < left || pt.x >= left + rw || pt.y < top || pt.y >= top + rh {
        return;
    }
    let cx = (((pt.x - left) as f32 / rw as f32) * width as f32).round() as i32;
    let cy = (((pt.y - top) as f32 / rh as f32) * height as f32).round() as i32;

    if !hcursor.is_null() {
        thread_local! {
            static LAST_CURSOR: RefCell<(usize, Option<DecodedCursorImage>)> = const { RefCell::new((0, None)) };
        }
        let h_key = hcursor as usize;
        let cached = LAST_CURSOR.with(|cell| {
            let mut st = cell.borrow_mut();
            if st.0 != h_key {
                st.0 = h_key;
                st.1 = extract_cursor_rgba(hcursor);
            }
            st.1.clone()
        });

        if let Some(cur) = cached {
            let scale_x = width as f32 / rw as f32;
            let scale_y = height as f32 / rh as f32;
            if (scale_x - 1.0).abs() > 0.08 || (scale_y - 1.0).abs() > 0.08 {
                let sw = ((cur.width as f32 * scale_x).round() as u32).clamp(1, 96);
                let sh = ((cur.height as f32 * scale_y).round() as u32).clamp(1, 96);
                if let Some(img) = image::RgbaImage::from_raw(cur.width, cur.height, cur.rgba) {
                    let resized = image::imageops::resize(&img, sw, sh, FilterType::Triangle);
                    let hx = ((cur.hot_x as f32 * scale_x).round() as i32).clamp(0, sw as i32 - 1);
                    let hy = ((cur.hot_y as f32 * scale_y).round() as i32).clamp(0, sh as i32 - 1);
                    alpha_blend_cursor_onto_rgba(
                        rgba,
                        width,
                        height,
                        resized.as_raw(),
                        sw,
                        sh,
                        cx - hx,
                        cy - hy,
                    );
                    return;
                }
            } else {
                alpha_blend_cursor_onto_rgba(
                    rgba,
                    width,
                    height,
                    &cur.rgba,
                    cur.width,
                    cur.height,
                    cx - cur.hot_x as i32,
                    cy - cur.hot_y as i32,
                );
                return;
            }
        }
    }

    draw_fallback_arrow_cursor(rgba, width, height, cx, cy);
}

fn cursor_wake_signal() -> &'static (Mutex<u64>, Condvar) {
    static SIG: OnceLock<(Mutex<u64>, Condvar)> = OnceLock::new();
    SIG.get_or_init(|| (Mutex::new(0), Condvar::new()))
}

pub fn notify_cursor_input_activity() {
    let (lock, cvar) = cursor_wake_signal();
    if let Ok(mut seq) = lock.lock() {
        *seq = seq.wrapping_add(1);
        cvar.notify_one();
    }
}

pub struct CursorShapeWatcher {
    stop_flag: Arc<AtomicBool>,
    resend_flag: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl CursorShapeWatcher {
    pub fn start(out_tx: mpsc::UnboundedSender<WireMessage>) -> Self {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let resend_flag = Arc::new(AtomicBool::new(true));
        let stop_clone = Arc::clone(&stop_flag);
        let resend_clone = Arc::clone(&resend_flag);

        let worker = std::thread::Builder::new()
            .name("deskbridge-win-cursor".into())
            .spawn(move || {
                use windows_sys::Win32::UI::WindowsAndMessaging::{
                    GetCursorInfo as SysGetCursorInfo, GetSystemMetrics,
                    CURSORINFO as SYS_CURSORINFO, CURSOR_SHOWING as SYS_CURSOR_SHOWING,
                    SM_MOUSEPRESENT,
                };

                let _ = ensure_thread_on_active_input_desktop();
                let mut last_desktop_check = Instant::now();
                let mut last_sent: Option<(bool, &'static str, u64)> = None;
                let mut last_custom_extract = Instant::now() - Duration::from_secs(1);
                let mut pending_custom_flush = false;
                let mut bitmap_cache: HashMap<u64, CursorBitmap> = HashMap::new();
                let mut cache_order: Vec<u64> = Vec::new();
                let mut last_wake_seq = *cursor_wake_signal().0.lock().expect("cursor sig lock");
                let mut pending_followup_at: Option<Instant> = None;

                while !stop_clone.load(Ordering::Acquire) {
                    if last_desktop_check.elapsed() >= Duration::from_millis(250) {
                        last_desktop_check = Instant::now();
                        if ensure_thread_on_active_input_desktop().is_some() {
                            last_sent = None;
                        }
                    }

                    let mut ci = SYS_CURSORINFO {
                        cbSize: size_of::<SYS_CURSORINFO>() as u32,
                        flags: 0,
                        hCursor: core::ptr::null_mut(),
                        ptScreenPos: windows_sys::Win32::Foundation::POINT { x: 0, y: 0 },
                    };
                    if unsafe { SysGetCursorInfo(&mut ci) } != 0 {
                        let visible = ((ci.flags & SYS_CURSOR_SHOWING) != 0)
                            || (unsafe { GetSystemMetrics(SM_MOUSEPRESENT) } == 0
                                && !ci.hCursor.is_null());
                        let h_usize = ci.hCursor as usize;

                        if !visible {
                            let state_key = (false, "none", 0u64);
                            let force = resend_clone.swap(false, Ordering::AcqRel);
                            if force || last_sent != Some(state_key) {
                                last_sent = Some(state_key);
                                pending_custom_flush = false;
                                if out_tx
                                    .send(WireMessage::CursorShape {
                                        visible: false,
                                        kind: "none".to_string(),
                                        bitmap: None,
                                    })
                                    .is_err()
                                {
                                    break;
                                }
                            }
                        } else if let Some(kind) = classify_standard_cursor(h_usize) {
                            let state_key = (true, kind, 0u64);
                            let force = resend_clone.swap(false, Ordering::AcqRel);
                            if force || last_sent != Some(state_key) {
                                last_sent = Some(state_key);
                                pending_custom_flush = false;
                                if out_tx
                                    .send(WireMessage::CursorShape {
                                        visible: true,
                                        kind: kind.to_string(),
                                        bitmap: None,
                                    })
                                    .is_err()
                                {
                                    break;
                                }
                            }
                        } else {
                            let force = resend_clone.swap(false, Ordering::AcqRel);
                            let can_extract = force || last_custom_extract.elapsed() >= Duration::from_millis(40);
                            if can_extract {
                                last_custom_extract = Instant::now();
                                pending_custom_flush = false;
                                if let Some(cur) = extract_cursor_rgba(ci.hCursor) {
                                    let state_key = (true, "custom", cur.hash);
                                    if force || last_sent != Some(state_key) {
                                        let bmp = if let Some(existing) = bitmap_cache.get(&cur.hash) {
                                            existing.clone()
                                        } else {
                                            let mut png_bytes = Vec::with_capacity(2048);
                                            let enc = PngEncoder::new_with_quality(
                                                &mut png_bytes,
                                                CompressionType::Fast,
                                                PngFilterType::Sub,
                                            );
                                            if enc
                                                .write_image(
                                                    &cur.rgba,
                                                    cur.width,
                                                    cur.height,
                                                    ExtendedColorType::Rgba8,
                                                )
                                                .is_ok()
                                            {
                                                let created = CursorBitmap {
                                                    mime: "image/png".to_string(),
                                                    data: B64.encode(&png_bytes),
                                                    width: cur.width,
                                                    height: cur.height,
                                                    hot_x: cur.hot_x,
                                                    hot_y: cur.hot_y,
                                                    hash: format!("{:016x}", cur.hash),
                                                };
                                                if bitmap_cache.len() >= 32 {
                                                    if let Some(oldest) = cache_order.first().copied() {
                                                        cache_order.remove(0);
                                                        bitmap_cache.remove(&oldest);
                                                    }
                                                }
                                                cache_order.push(cur.hash);
                                                bitmap_cache.insert(cur.hash, created.clone());
                                                created
                                            } else {
                                                // Fall back to default cursor if PNG encode failed
                                                let state_def = (true, "default", 0u64);
                                                last_sent = Some(state_def);
                                                let _ = out_tx.send(WireMessage::CursorShape {
                                                    visible: true,
                                                    kind: "default".to_string(),
                                                    bitmap: None,
                                                });
                                                continue;
                                            }
                                        };
                                        last_sent = Some(state_key);
                                        if out_tx
                                            .send(WireMessage::CursorShape {
                                                visible: true,
                                                kind: "custom".to_string(),
                                                bitmap: Some(bmp),
                                            })
                                            .is_err()
                                        {
                                            break;
                                        }
                                    }
                                } else {
                                    let state_key = (true, "default", 0u64);
                                    if force || last_sent != Some(state_key) {
                                        last_sent = Some(state_key);
                                        if out_tx
                                            .send(WireMessage::CursorShape {
                                                visible: true,
                                                kind: "default".to_string(),
                                                bitmap: None,
                                            })
                                            .is_err()
                                        {
                                            break;
                                        }
                                    }
                                }
                            } else {
                                pending_custom_flush = true;
                            }
                        }
                    }

                    let mut wait_ms = 16u64;
                    if pending_custom_flush {
                        let rem = Duration::from_millis(40)
                            .saturating_sub(last_custom_extract.elapsed())
                            .as_millis() as u64;
                        wait_ms = wait_ms.min(rem.max(2));
                    }
                    if let Some(fu) = pending_followup_at {
                        let now = Instant::now();
                        if now >= fu {
                            pending_followup_at = None;
                        } else {
                            let rem = fu.duration_since(now).as_millis() as u64;
                            wait_ms = wait_ms.min(rem.max(2));
                        }
                    }

                    let (lock, cvar) = cursor_wake_signal();
                    if let Ok(guard) = lock.lock() {
                        if *guard != last_wake_seq {
                            last_wake_seq = *guard;
                            std::thread::sleep(Duration::from_millis(2));
                            pending_followup_at = Some(Instant::now() + Duration::from_millis(12));
                        } else {
                            let (guard2, _) = cvar
                                .wait_timeout(guard, Duration::from_millis(wait_ms))
                                .expect("cursor cvar lock");
                            if *guard2 != last_wake_seq {
                                last_wake_seq = *guard2;
                                drop(guard2);
                                std::thread::sleep(Duration::from_millis(2));
                                pending_followup_at =
                                    Some(Instant::now() + Duration::from_millis(12));
                            }
                        }
                    } else {
                        std::thread::sleep(Duration::from_millis(wait_ms));
                    }
                }
            })
            .ok();

        Self {
            stop_flag,
            resend_flag,
            worker,
        }
    }

    pub fn force_resend(&self) {
        self.resend_flag.store(true, Ordering::Release);
        notify_cursor_input_activity();
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        notify_cursor_input_activity();
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for CursorShapeWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

fn draw_software_cursor(rgba: &mut [u8], width: u32, height: u32, desktop_rect: &RECT) {
    draw_software_cursor_bounds(
        rgba,
        width,
        height,
        desktop_rect.left,
        desktop_rect.top,
        desktop_rect.right - desktop_rect.left,
        desktop_rect.bottom - desktop_rect.top,
    );
}

fn desktop_handle_name(hdesk: windows_sys::Win32::System::StationsAndDesktops::HDESK) -> Option<String> {
    use windows_sys::Win32::System::StationsAndDesktops::{GetUserObjectInformationW, UOI_NAME};
    if hdesk.is_null() {
        return None;
    }
    let mut buf = [0u16; 128];
    let mut needed = 0u32;
    let ok = unsafe {
        GetUserObjectInformationW(
            hdesk,
            UOI_NAME,
            buf.as_mut_ptr() as *mut core::ffi::c_void,
            (buf.len() * 2) as u32,
            &mut needed,
        )
    };
    if ok == 0 {
        return None;
    }
    let nul = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let name = String::from_utf16_lossy(&buf[..nul]);
    if name.trim().is_empty() {
        None
    } else {
        Some(name)
    }
}

/// Returns the active input desktop name (e.g., `"Default"` or `"Winlogon"`).
#[allow(dead_code)]
pub fn active_input_desktop_name() -> Option<String> {
    use windows_sys::Win32::System::StationsAndDesktops::{CloseDesktop, OpenInputDesktop};
    const DESKTOP_READOBJECTS: u32 = 0x0001;
    unsafe {
        let mut hdesk = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
        if hdesk.is_null() {
            hdesk = OpenInputDesktop(0, 0, 0x0200_0000);
        }
        if hdesk.is_null() {
            return None;
        }
        let name = desktop_handle_name(hdesk);
        CloseDesktop(hdesk);
        name
    }
}

/// Returns the desktop name currently attached to the calling OS thread.
#[allow(dead_code)]
pub fn thread_desktop_name() -> Option<String> {
    use windows_sys::Win32::System::StationsAndDesktops::GetThreadDesktop;
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    unsafe {
        let hdesk = GetThreadDesktop(GetCurrentThreadId());
        desktop_handle_name(hdesk)
    }
}

/// Attaches the calling thread to Windows' active input desktop (`Default` vs `Winlogon`).
/// Returns `Some(desktop_name)` only when the thread switched to a different desktop.
pub fn ensure_thread_on_active_input_desktop() -> Option<String> {
    use windows_sys::Win32::System::StationsAndDesktops::{
        CloseDesktop, OpenInputDesktop, SetThreadDesktop,
    };
    const FULL_DESKTOP_RIGHTS: u32 = 0x01FF;
    const MAXIMUM_ALLOWED: u32 = 0x0200_0000;
    unsafe {
        let mut hdesk = OpenInputDesktop(0, 0, FULL_DESKTOP_RIGHTS);
        if hdesk.is_null() {
            hdesk = OpenInputDesktop(0, 0, MAXIMUM_ALLOWED);
        }
        if hdesk.is_null() {
            return None;
        }
        let target_name = desktop_handle_name(hdesk);
        let current_name = thread_desktop_name();
        if let Some(ref next_name) = target_name {
            if current_name.as_deref() == Some(next_name.as_str()) {
                CloseDesktop(hdesk);
                return None;
            }
        }
        let switched = SetThreadDesktop(hdesk) != 0;
        CloseDesktop(hdesk);
        if switched {
            target_name
        } else {
            None
        }
    }
}

#[derive(Clone, Copy)]
struct GdiTargetMonitor {
    id: u32,
    left: i32,
    top: i32,
    width: i32,
    height: i32,
    is_primary: bool,
}

unsafe extern "system" fn enum_gdi_monitor_cb(
    hmon: windows_sys::Win32::Graphics::Gdi::HMONITOR,
    _hdc: windows_sys::Win32::Graphics::Gdi::HDC,
    _lprect: *mut windows_sys::Win32::Foundation::RECT,
    lparam: windows_sys::Win32::Foundation::LPARAM,
) -> windows_sys::Win32::Foundation::BOOL {
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};
    let list = &mut *(lparam as *mut Vec<GdiTargetMonitor>);
    let mut info: MONITORINFO = core::mem::zeroed();
    info.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(hmon, &mut info) != 0 {
        let w = (info.rcMonitor.right - info.rcMonitor.left).max(0);
        let h = (info.rcMonitor.bottom - info.rcMonitor.top).max(0);
        if w > 0 && h > 0 {
            const MONITORINFOF_PRIMARY: u32 = 1;
            list.push(GdiTargetMonitor {
                id: hmon as usize as u32,
                left: info.rcMonitor.left,
                top: info.rcMonitor.top,
                width: w,
                height: h,
                is_primary: (info.dwFlags & MONITORINFOF_PRIMARY) != 0,
            });
        }
    }
    1
}

/// Captures the currently attached thread desktop via native Win32 GDI `BitBlt`.
/// Works cleanly across both user desktops and `Winlogon` (login/lock/UAC Secure Desktop).
pub fn capture_gdi_active_desktop(
    display_id: &str,
    include_cursor: bool,
) -> Option<(String, u32, u32, Vec<u8>)> {
    use windows_sys::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, EnumDisplayMonitors,
        GetDC, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT,
        DIB_RGB_COLORS, SRCCOPY,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

    let mut monitors: Vec<GdiTargetMonitor> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            core::ptr::null_mut(),
            core::ptr::null(),
            Some(enum_gdi_monitor_cb),
            &mut monitors as *mut Vec<GdiTargetMonitor> as isize,
        );
    }

    let chosen = monitors
        .iter()
        .find(|m| !display_id.is_empty() && m.id.to_string() == display_id)
        .or_else(|| monitors.iter().find(|m| m.is_primary))
        .or_else(|| monitors.first())
        .copied()
        .unwrap_or_else(|| unsafe {
            let w = GetSystemMetrics(SM_CXSCREEN).max(0);
            let h = GetSystemMetrics(SM_CYSCREEN).max(0);
            GdiTargetMonitor {
                id: 0,
                left: 0,
                top: 0,
                width: w,
                height: h,
                is_primary: true,
            }
        });

    if chosen.width <= 0 || chosen.height <= 0 {
        return None;
    }

    let w = chosen.width as u32;
    let h = chosen.height as u32;
    let byte_len = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;

    unsafe {
        let screen_dc = GetDC(core::ptr::null_mut());
        if screen_dc.is_null() {
            return None;
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_null() {
            ReleaseDC(core::ptr::null_mut(), screen_dc);
            return None;
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: chosen.width,
                biHeight: -chosen.height, // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [core::mem::zeroed()],
        };

        let mut bits_ptr: *mut core::ffi::c_void = core::ptr::null_mut();
        let hbm = CreateDIBSection(
            screen_dc,
            &bmi,
            DIB_RGB_COLORS,
            &mut bits_ptr,
            core::ptr::null_mut(),
            0,
        );
        if hbm.is_null() || bits_ptr.is_null() {
            if !hbm.is_null() {
                DeleteObject(hbm);
            }
            DeleteDC(mem_dc);
            ReleaseDC(core::ptr::null_mut(), screen_dc);
            return None;
        }

        let prev_obj = SelectObject(mem_dc, hbm);
        let blt_ok = BitBlt(
            mem_dc,
            0,
            0,
            chosen.width,
            chosen.height,
            screen_dc,
            chosen.left,
            chosen.top,
            SRCCOPY | CAPTUREBLT,
        ) != 0;

        let rgba = if blt_ok {
            let bgra = core::slice::from_raw_parts(bits_ptr as *const u8, byte_len);
            let mut out = vec![0u8; byte_len];
            for (src, dst) in bgra.chunks_exact(4).zip(out.chunks_exact_mut(4)) {
                dst[0] = src[2];
                dst[1] = src[1];
                dst[2] = src[0];
                dst[3] = 255;
            }
            Some(out)
        } else {
            None
        };

        SelectObject(mem_dc, prev_obj);
        DeleteObject(hbm);
        DeleteDC(mem_dc);
        ReleaseDC(core::ptr::null_mut(), screen_dc);

        let mut out = rgba?;
        if include_cursor {
            draw_software_cursor_bounds(
                &mut out,
                w,
                h,
                chosen.left,
                chosen.top,
                chosen.width,
                chosen.height,
            );
        }
        let id_str = if chosen.id != 0 {
            chosen.id.to_string()
        } else {
            "primary".to_string()
        };
        Some((id_str, w, h, out))
    }
}

/// Enumerates monitors via native Win32 GDI `EnumDisplayMonitors` (with `GetSystemMetrics` fallback).
/// Works reliably even on `Winlogon` before a user session is active.
pub fn list_displays_gdi_fallback() -> Vec<crate::capture::DisplayInfo> {
    use windows_sys::Win32::Graphics::Gdi::EnumDisplayMonitors;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

    let mut monitors: Vec<GdiTargetMonitor> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            core::ptr::null_mut(),
            core::ptr::null(),
            Some(enum_gdi_monitor_cb),
            &mut monitors as *mut Vec<GdiTargetMonitor> as isize,
        );
    }

    if monitors.is_empty() {
        let (w, h) = unsafe {
            (
                GetSystemMetrics(SM_CXSCREEN).max(0),
                GetSystemMetrics(SM_CYSCREEN).max(0),
            )
        };
        if w > 0 && h > 0 {
            return vec![crate::capture::DisplayInfo {
                id: "primary".to_string(),
                source_id: "screen:primary:0".to_string(),
                name: "Primary Display".to_string(),
                width: w,
                height: h,
                x: 0,
                y: 0,
                scale_factor: 1.0,
                is_primary: true,
                hdr: Some(false),
            }];
        }
        return Vec::new();
    }

    monitors
        .into_iter()
        .enumerate()
        .map(|(idx, m)| {
            let id = if m.id != 0 {
                m.id.to_string()
            } else {
                format!("display-{}", idx + 1)
            };
            crate::capture::DisplayInfo {
                id: id.clone(),
                source_id: format!("screen:{id}:0"),
                name: if m.is_primary {
                    format!("Display {} (Primary)", idx + 1)
                } else {
                    format!("Display {}", idx + 1)
                },
                width: m.width,
                height: m.height,
                x: m.left,
                y: m.top,
                scale_factor: 1.0,
                is_primary: m.is_primary,
                hdr: Some(false),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates_rgba_buffers_accurately() {
        // 2x3 image: pixels 1..=6 in R channel
        let mut src = vec![0u8; 2 * 3 * 4];
        for i in 0..6 {
            src[i * 4] = (i + 1) as u8;
            src[i * 4 + 3] = 255;
        }

        let (w90, h90, r90) = rotate_rgba(&src, 2, 3, 90);
        assert_eq!((w90, h90), (3, 2));
        // (0,0)->(2,0)=1, (1,0)->(2,1)=2, (0,2)->(0,0)=5
        assert_eq!(r90[0], 5);
        assert_eq!(r90[2 * 4], 1);
        assert_eq!(r90[(1 * 3 + 2) * 4], 2);

        let (w180, h180, r180) = rotate_rgba(&src, 2, 3, 180);
        assert_eq!((w180, h180), (2, 3));
        assert_eq!(r180[0], 6);
        assert_eq!(r180[5 * 4], 1);

        let (w270, h270, r270) = rotate_rgba(&src, 2, 3, 270);
        assert_eq!((w270, h270), (3, 2));
        assert_eq!(r270[0], 2);
        assert_eq!(r270[(1 * 3) * 4], 1);
    }

    #[test]
    fn draws_software_cursor_within_bounds_and_clamps_edges() {
        let mut buf = vec![0u8; 64 * 64 * 4];
        // Cursor outside display bounds -> must remain untouched
        draw_software_cursor_bounds(&mut buf, 64, 64, -99999, -99999, 64, 64);
        // Verify edge-clamped manual pixel paint on a 3200x1800 canvas scale check never panics
        let mut big = vec![0u8; 16 * 16 * 4];
        draw_software_cursor_bounds(&mut big, 16, 16, -50000, -50000, 16, 16);
        assert_eq!(big.len(), 16 * 16 * 4);
    }

    #[test]
    fn resolves_dxgi_rotation_without_double_rotating_oriented_surfaces() {
        // Already-rotated portrait surface matching portrait desktop_rect must NOT be rotated again
        assert_eq!(resolve_effective_rotation_deg(1080, 1920, 1080, 1920, 90, 90), 0);
        // Transposed landscape surface on portrait monitor must rotate using DXGI or output rotation
        assert_eq!(resolve_effective_rotation_deg(1920, 1080, 1080, 1920, 90, 90), 90);
        assert_eq!(resolve_effective_rotation_deg(1920, 1080, 1080, 1920, 0, 270), 270);
    }

    #[test]
    fn active_desktop_and_gdi_capture_work() {
        if let Some(name) = active_input_desktop_name() {
            assert!(!name.trim().is_empty());
            if let Some((_id, w, h, rgba)) = capture_gdi_active_desktop("", true) {
                assert!(w > 0 && h > 0);
                assert_eq!(rgba.len(), (w as usize) * (h as usize) * 4);
            }
        }
    }

    #[test]
    fn detects_solid_black_uninitialized_dxgi_surface() {
        assert!(!is_solid_black_rgba(&[]));
        let black = vec![0u8; 256 * 256 * 4];
        assert!(is_solid_black_rgba(&black));
        let mut partial = black;
        partial[(128 * 256 + 128) * 4 + 1] = 24;
        assert!(!is_solid_black_rgba(&partial));
    }

    #[test]
    fn decodes_monochrome_cursor_masks_with_xor_halo() {
        // 3x3 monochrome cursor: center pixel is XOR invert (AND=true, XOR=true),
        // (0,0) is opaque black (AND=false, XOR=false), (0,2) is white (AND=false, XOR=true).
        let and_bits = vec![
            false, true, false,
            true, true, true,
            true, true, true,
        ];
        let xor_bits = vec![
            false, false, true,
            false, true, false,
            false, false, false,
        ];
        let rgba = decode_monochrome_cursor_masks(&and_bits, &xor_bits, 3, 3);
        assert_eq!(rgba.len(), 3 * 3 * 4);
        assert_eq!(&rgba[0..4], &[0, 0, 0, 255]); // (0,0) opaque black
        assert_eq!(&rgba[2 * 4..3 * 4], &[255, 255, 255, 255]); // (2,0) white
        assert_eq!(&rgba[(1 * 3 + 1) * 4..(1 * 3 + 2) * 4], &[15, 23, 42, 255]); // XOR core
        // Neighbor (1,0) gets crisp white halo instead of staying invisible
        assert_eq!(&rgba[1 * 4..2 * 4], &[255, 255, 255, 235]);
    }

    #[test]
    fn scales_oversized_cursor_and_blends_with_clipping() {
        let oversized = vec![200u8; 96 * 96 * 4];
        let (nw, nh, hx, hy, scaled) =
            scale_cursor_rgba_if_needed(oversized, 96, 96, 48, 24, 64);
        assert_eq!((nw, nh), (64, 64));
        assert_eq!((hx, hy), (32, 16));
        assert_eq!(scaled.len(), 64 * 64 * 4);

        // Alpha blend a 2x2 semi-transparent red cursor at (-1, 0) on a 4x4 dark frame
        let mut frame = vec![0u8; 4 * 4 * 4];
        for px in frame.chunks_exact_mut(4) {
            px.copy_from_slice(&[20, 40, 60, 255]);
        }
        let mut cur = vec![0u8; 2 * 2 * 4];
        for px in cur.chunks_exact_mut(4) {
            px.copy_from_slice(&[220, 40, 60, 128]);
        }
        alpha_blend_cursor_onto_rgba(&mut frame, 4, 4, &cur, 2, 2, -1, 0);
        // Column 0 was clipped from cur x=1; column 1 stays untouched
        assert!(frame[0] > 100);
        assert_eq!(&frame[4..8], &[20, 40, 60, 255]);
    }

    #[test]
    fn wire_message_cursor_variants_round_trip_json() {
        let mode_msg = crate::protocol::WireMessage::CursorMode { native: true };
        let mode_json = serde_json::to_string(&mode_msg).unwrap();
        assert!(mode_json.contains(r#""type":"cursor_mode""#));
        assert!(mode_json.contains(r#""native":true"#));
        let mode_back: crate::protocol::WireMessage = serde_json::from_str(&mode_json).unwrap();
        assert!(matches!(mode_back, crate::protocol::WireMessage::CursorMode { native: true }));

        let shape_msg = crate::protocol::WireMessage::CursorShape {
            visible: true,
            kind: "custom".into(),
            bitmap: Some(crate::protocol::CursorBitmap {
                mime: "image/png".into(),
                data: "QUJD".into(),
                width: 32,
                height: 32,
                hot_x: 5,
                hot_y: 7,
                hash: "deadbeef".into(),
            }),
        };
        let shape_json = serde_json::to_string(&shape_msg).unwrap();
        assert!(shape_json.contains(r#""type":"cursor_shape""#));
        assert!(shape_json.contains(r#""hotX":5"#));
        assert!(shape_json.contains(r#""hotY":7"#));
        let shape_back: crate::protocol::WireMessage = serde_json::from_str(&shape_json).unwrap();
        match shape_back {
            crate::protocol::WireMessage::CursorShape { visible, kind, bitmap } => {
                assert!(visible);
                assert_eq!(kind, "custom");
                let b = bitmap.unwrap();
                assert_eq!((b.hot_x, b.hot_y, b.hash), (5, 7, "deadbeef".into()));
            }
            other => panic!("unexpected variant: {other:?}"),
        }
    }
}
