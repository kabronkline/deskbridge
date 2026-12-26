//! Cross-platform HDR -> SDR tone-mapping helpers (scRGB FP16 and HDR10 PQ).

#[inline]
pub fn f16_to_f32(bits: u16) -> f32 {
    let sign = ((bits & 0x8000) as u32) << 16;
    let exp = ((bits >> 10) & 0x1F) as u32;
    let frac = (bits & 0x03FF) as u32;

    let f32_bits = if exp == 0 {
        if frac == 0 {
            sign
        } else {
            // Subnormal half-float -> normalized float32
            let mut m = frac;
            let mut e: u32 = 127 - 14;
            while (m & 0x0400) == 0 {
                m <<= 1;
                e -= 1;
            }
            m &= 0x03FF;
            sign | (e << 23) | (m << 13)
        }
    } else if exp == 31 {
        // Inf or NaN
        sign | 0x7F80_0000 | (frac << 13)
    } else {
        let e = exp + (127 - 15);
        sign | (e << 23) | (frac << 13)
    };
    f32::from_bits(f32_bits)
}

#[inline]
pub fn linear_to_srgb_u8(linear: f32) -> u8 {
    if !linear.is_finite() || linear <= 0.0 {
        return 0;
    }
    let clamped = linear.min(1.0);
    let srgb = if clamped <= 0.003_130_8 {
        clamped * 12.92
    } else {
        1.055 * clamped.powf(1.0 / 2.4) - 0.055
    };
    (srgb * 255.0 + 0.5).clamp(0.0, 255.0) as u8
}

/// Normalize Windows scRGB linear light (`1.0` = 80 nits, `sdr_white_scale` = SDR desktop white)
/// into crisp SDR `[0..255]`, keeping `0..0.97` strictly linear for razor-sharp UI & text and
/// smoothly rolling off brighter HDR highlights above SDR white.
#[inline]
pub fn tone_map_scrgb_channel(linear_val: f32, sdr_white_scale: f32) -> u8 {
    if !linear_val.is_finite() || linear_val <= 0.0 {
        return 0;
    }
    let scale = sdr_white_scale.clamp(1.0, 12.0);
    let x = (linear_val / scale).max(0.0);
    let mapped = if x <= 0.97 {
        x
    } else {
        let t = x - 0.97;
        0.97 + 0.03 * (t / (t + 0.03))
    };
    linear_to_srgb_u8(mapped)
}

/// 64 KB precomputed lookup table mapping every IEEE binary16 bit pattern straight to sRGB `u8`.
pub struct HdrF16Lut {
    #[allow(dead_code)]
    scale_milli: u32,
    table: Box<[u8; 65536]>,
}

impl HdrF16Lut {
    pub fn new(sdr_white_scale: f32) -> Self {
        let clamped = sdr_white_scale.clamp(1.0, 12.0);
        let scale_milli = (clamped * 1000.0).round() as u32;
        let mut table = vec![0u8; 65536].into_boxed_slice();
        for bits in 0u32..=65535 {
            let lin = f16_to_f32(bits as u16);
            table[bits as usize] = tone_map_scrgb_channel(lin, clamped);
        }
        // Safe unwrap: length is exactly 65536
        let boxed: Box<[u8; 65536]> = table.try_into().expect("65536 LUT");
        Self {
            scale_milli,
            table: boxed,
        }
    }

    #[allow(dead_code)]
    pub fn update_if_needed(&mut self, sdr_white_scale: f32) {
        let milli = (sdr_white_scale.clamp(1.0, 12.0) * 1000.0).round() as u32;
        if milli.abs_diff(self.scale_milli) >= 15 {
            *self = Self::new(sdr_white_scale);
        }
    }

    #[inline]
    pub fn map(&self, bits: u16) -> u8 {
        self.table[bits as usize]
    }

    /// Convert a row of `DXGI_FORMAT_R16G16B16A16_FLOAT` pixels (8 bytes per pixel) into `RGBA8`.
    pub fn convert_f16_rgba_row(&self, src_bytes: &[u8], dst_rgba: &mut [u8], width: usize) {
        for x in 0..width {
            let si = x * 8;
            let di = x * 4;
            if si + 6 > src_bytes.len() || di + 4 > dst_rgba.len() {
                break;
            }
            let r_bits = u16::from_le_bytes([src_bytes[si], src_bytes[si + 1]]);
            let g_bits = u16::from_le_bytes([src_bytes[si + 2], src_bytes[si + 3]]);
            let b_bits = u16::from_le_bytes([src_bytes[si + 4], src_bytes[si + 5]]);
            dst_rgba[di] = self.map(r_bits);
            dst_rgba[di + 1] = self.map(g_bits);
            dst_rgba[di + 2] = self.map(b_bits);
            dst_rgba[di + 3] = 255;
        }
    }
}

#[inline]
fn pq_eetf_to_nits(norm: f32) -> f32 {
    const M1: f32 = 2610.0 / 16384.0;
    const M2: f32 = 2523.0 / 32.0;
    const C1: f32 = 3424.0 / 4096.0;
    const C2: f32 = 2413.0 / 128.0;
    const C3: f32 = 2392.0 / 128.0;
    let v = norm.clamp(0.0, 1.0).powf(1.0 / M2);
    let num = (v - C1).max(0.0);
    let den = (C2 - C3 * v).max(1e-6);
    (num / den).powf(1.0 / M1) * 10000.0
}

/// Convert a row of `DXGI_FORMAT_R10G10B10A2_UNORM` pixels (4 bytes per pixel) into `RGBA8`.
pub fn convert_r10g10b10a2_row(
    src_bytes: &[u8],
    dst_rgba: &mut [u8],
    width: usize,
    is_hdr_pq: bool,
    sdr_white_scale: f32,
) {
    let white_nits = 80.0 * sdr_white_scale.clamp(1.0, 12.0);
    for x in 0..width {
        let si = x * 4;
        let di = x * 4;
        if si + 4 > src_bytes.len() || di + 4 > dst_rgba.len() {
            break;
        }
        let px = u32::from_le_bytes([
            src_bytes[si],
            src_bytes[si + 1],
            src_bytes[si + 2],
            src_bytes[si + 3],
        ]);
        let r10 = px & 0x3FF;
        let g10 = (px >> 10) & 0x3FF;
        let b10 = (px >> 20) & 0x3FF;
        if is_hdr_pq {
            let r2020 = pq_eetf_to_nits(r10 as f32 / 1023.0) / white_nits;
            let g2020 = pq_eetf_to_nits(g10 as f32 / 1023.0) / white_nits;
            let b2020 = pq_eetf_to_nits(b10 as f32 / 1023.0) / white_nits;
            // ITU-R BT.2020 -> BT.709/sRGB primary conversion matrix (preserves D65 neutral white)
            let r709 = (1.6605 * r2020 - 0.5876 * g2020 - 0.0728 * b2020).max(0.0);
            let g709 = (-0.1246 * r2020 + 1.1329 * g2020 - 0.0083 * b2020).max(0.0);
            let b709 = (-0.0182 * r2020 - 0.1006 * g2020 + 1.1187 * b2020).max(0.0);
            dst_rgba[di] = tone_map_scrgb_channel(r709, 1.0);
            dst_rgba[di + 1] = tone_map_scrgb_channel(g709, 1.0);
            dst_rgba[di + 2] = tone_map_scrgb_channel(b709, 1.0);
        } else {
            dst_rgba[di] = (r10 >> 2) as u8;
            dst_rgba[di + 1] = (g10 >> 2) as u8;
            dst_rgba[di + 2] = (b10 >> 2) as u8;
        }
        dst_rgba[di + 3] = 255;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f32_to_f16_bits(v: f32) -> u16 {
        let b = v.to_bits();
        let sign = ((b >> 16) & 0x8000) as u16;
        let exp = ((b >> 23) & 0xFF) as i32;
        let frac = b & 0x007F_FFFF;
        if exp == 255 {
            return sign | 0x7C00 | if frac != 0 { 1 } else { 0 };
        }
        let h_exp = exp - 127 + 15;
        if h_exp >= 31 {
            return sign | 0x7C00;
        }
        if h_exp <= 0 {
            if h_exp < -10 {
                return sign;
            }
            let m = (frac | 0x0080_0000) >> (14 - h_exp);
            return sign | m as u16;
        }
        sign | ((h_exp as u16) << 10) | ((frac >> 13) as u16)
    }

    #[test]
    fn f16_decode_and_lut_hdr_tone_mapping() {
        assert!((f16_to_f32(0x0000) - 0.0).abs() < 1e-6);
        assert!((f16_to_f32(0x3C00) - 1.0).abs() < 1e-6);
        assert!((f16_to_f32(f32_to_f16_bits(3.0)) - 3.0).abs() < 1e-3);
        assert!((f16_to_f32(f32_to_f16_bits(-0.5)) + 0.5).abs() < 1e-3);
        assert!(f16_to_f32(0x7E00).is_nan());
        // Subnormal 2^-15 (~3.05e-5)
        assert!((f16_to_f32(0x0200) - (1.0 / 32768.0)).abs() < 1e-6);

        // Windows HDR with SDR Content Brightness ~ 240 nits -> sdr_white_scale = 3.0
        let lut = HdrF16Lut::new(3.0);
        assert_eq!(lut.map(f32_to_f16_bits(0.0)), 0);
        assert_eq!(lut.map(f32_to_f16_bits(-1.0)), 0);
        assert_eq!(lut.map(0x7E00), 0); // NaN stays safe 0
        let sdr_white = lut.map(f32_to_f16_bits(3.0));
        assert!(sdr_white >= 252, "expected SDR white near 255, got {sdr_white}");
        let mid_gray = lut.map(f32_to_f16_bits(0.642)); // ~0.214 linear -> sRGB ~128
        assert!((120..=136).contains(&mid_gray), "mid_gray={mid_gray}");
        let peak_hdr = lut.map(f32_to_f16_bits(12.0));
        assert_eq!(peak_hdr, 255);

        // Row helper
        let mut src = Vec::new();
        for ch in [3.0f32, 0.0, 0.642, 1.0] {
            src.extend_from_slice(&f32_to_f16_bits(ch).to_le_bytes());
        }
        let mut dst = [0u8; 4];
        lut.convert_f16_rgba_row(&src, &mut dst, 1);
        assert!(dst[0] >= 252);
        assert_eq!(dst[1], 0);
        assert!((120..=136).contains(&dst[2]));
        assert_eq!(dst[3], 255);
    }

    #[test]
    fn r10g10b10a2_pq_and_sdr_mapping() {
        let max_white = 1023u32 | (1023u32 << 10) | (1023u32 << 20) | (3u32 << 30);
        let mut out_sdr = [0u8; 4];
        convert_r10g10b10a2_row(&max_white.to_le_bytes(), &mut out_sdr, 1, false, 1.0);
        assert_eq!(out_sdr, [255, 255, 255, 255]);

        let mut out_pq = [0u8; 4];
        convert_r10g10b10a2_row(&max_white.to_le_bytes(), &mut out_pq, 1, true, 3.0);
        assert_eq!(out_pq, [255, 255, 255, 255]);
    }
}
