//! FS5D defect image files (ported from defectbin.py).
//!
//! .bin: 0x5F-byte header (same fields as the defectimage table), then P planes of
//! LinePitch*SizeY bytes (one per channel), then the feature block and the defect record.
//! .bmp: one grey image; if its height is n * SizeY it holds n channels stacked vertically.

use crate::util::guid_le;

pub const HDR: usize = 0x5f;

#[derive(Clone, Debug, Default)]
pub struct FeatureBlock {
    pub name: String,
    pub type_guid: String,
    pub values: Vec<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct BinInfo {
    pub bank: u32,
    pub camera: u32,
    pub pixel_cw_min: f64,
    pub pixel_dw_min: f64,
    pub scale_x: f64,
    pub scale_y: f64,
    pub image_uuid: String,
    pub time: Option<String>,
    pub oadate: f64,
    pub byte_order: u32,
    pub num_channels: u32,
    pub bits: u32,
    pub pitch: u32,
    pub w: u32,
    pub h: u32,
    pub data_len: u32,
    pub planes: u32,
    pub strings: Vec<String>,
    pub defect_uuid: Option<String>,
    pub type_name: Option<String>,
    pub class_name: Option<String>,
}

impl BinInfo {
    /// (label, value) rows for the detail panels.
    pub fn rows(&self) -> Vec<(&'static str, String)> {
        let mut v = vec![];
        if let Some(t) = &self.type_name {
            v.push(("TypeName", t.clone()));
        }
        if let Some(c) = &self.class_name {
            v.push(("ClassName", c.clone()));
        }
        if let Some(u) = &self.defect_uuid {
            v.push(("DefectUUID", u.clone()));
        }
        if let Some(t) = &self.time {
            v.push(("Time", t.clone()));
        }
        v.push(("Camera", self.camera.to_string()));
        v.push(("Bank", self.bank.to_string()));
        v.push(("SizeX", self.w.to_string()));
        v.push(("SizeY", self.h.to_string()));
        v.push(("Planes", self.planes.to_string()));
        v.push(("BitPerChannel", self.bits.to_string()));
        v.push(("LinePitch", self.pitch.to_string()));
        v.push(("ImagePixelCWmin", format!("{:.4}", self.pixel_cw_min)));
        v.push(("ImagePixelDWmin", format!("{:.4}", self.pixel_dw_min)));
        v.push(("ScaleX", format!("{:.4}", self.scale_x)));
        v.push(("ScaleY", format!("{:.4}", self.scale_y)));
        v.push(("ImageUUID", self.image_uuid.clone()));
        v
    }
}

/// One channel as 8-bit grey, top-down.
#[derive(Clone)]
pub struct Gray {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

pub struct BinFile {
    pub info: BinInfo,
    pub features: Option<FeatureBlock>,
    pub channels: Vec<Gray>,
}

fn u32at(d: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]])
}
fn f64at(d: &[u8], o: usize) -> f64 {
    f64::from_le_bytes(d[o..o + 8].try_into().unwrap())
}

pub fn parse_bin(data: &[u8], with_pixels: bool) -> Result<BinFile, String> {
    if data.len() < HDR {
        return Err("file .bin quá ngắn / too short".into());
    }
    let (w, h, pitch, bits, n) = (u32at(data, 0x53), u32at(data, 0x57), u32at(data, 0x4f), u32at(data, 0x4b), u32at(data, 0x5b));
    if !(w > 0 && w <= 20000 && h > 0 && h <= 20000 && (bits == 8 || bits == 16) && pitch >= w * bits / 8 && pitch <= 100_000 && HDR + n as usize <= data.len()) {
        return Err(format!("không nhận ra định dạng .bin / unknown .bin format (w={} h={} bits={} n={})", w, h, bits, n));
    }
    let plane = (pitch as usize).checked_mul(h as usize).ok_or_else(|| "kích thước ảnh không hợp lệ / invalid image size".to_string())?;
    let nplanes = if plane > 0 { n as usize / plane } else { 0 };
    let oa = f64at(data, 0x3b);
    let time = if oa.is_finite() && oa > 0.0 && oa < 2958466.0 {
        {
            // like Python's datetime(1899,12,30) + timedelta(days=oa): microsecond rounding, then whole seconds
            let ip = oa.trunc();
            let us = (oa.fract() * 86400.0 * 1e6).round_ties_even() as i64;
            Some(crate::util::epoch_to_str(((ip as i64 - 25569) * 86400 + us.div_euclid(1_000_000)) as f64))
        }
    } else {
        None
    };
    let mut info = BinInfo {
        bank: u32at(data, 0x02),
        camera: u32at(data, 0x06),
        pixel_cw_min: f64at(data, 0x0a),
        pixel_dw_min: f64at(data, 0x12),
        scale_x: f64at(data, 0x1a),
        scale_y: f64at(data, 0x22),
        image_uuid: guid_le(&data[0x2b..0x3b]),
        time,
        oadate: oa,
        byte_order: u32at(data, 0x43),
        num_channels: u32at(data, 0x47),
        bits,
        pitch,
        w,
        h,
        data_len: n,
        planes: nplanes as u32,
        ..Default::default()
    };
    let tail = &data[HDR + n as usize..];
    // length-prefixed, NUL-terminated ASCII strings (type name, class ...)
    let mut strs = Vec::new();
    let mut i = 0usize;
    while i + 6 <= tail.len() {
        let st = i + 4;
        let mut e = st;
        while e < tail.len() && (0x20..=0x7e).contains(&tail[e]) {
            e += 1;
        }
        let l = e - st;
        if (1..=63).contains(&l) && e < tail.len() && tail[e] == 0 {
            let lp = u32at(tail, i) as usize;
            if l < lp && lp <= 64 {
                strs.push(String::from_utf8_lossy(&tail[st..e]).into_owned());
            }
            i = e + 1;
        } else {
            i += 1;
        }
    }
    // the defect record repeats the time; the 16 bytes just before it are the defect UUID
    let tb = &data[0x3b..0x43];
    let mut k = 16usize;
    while k + 8 <= tail.len() {
        if &tail[k..k + 8] == tb {
            let g = guid_le(&tail[k - 16..k]);
            if g != info.image_uuid && g.matches('0').count() < 28 {
                info.defect_uuid = Some(g);
                break;
            }
        }
        k += 1;
    }
    if !strs.is_empty() {
        info.type_name = Some(strs[0].clone());
        info.class_name = strs[1..].iter().find(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit())).cloned();
    }
    info.strings = strs;
    let features = parse_featureset(tail);
    let mut channels = Vec::new();
    if with_pixels {
        for p in 0..nplanes {
            let pl = &data[HDR + p * plane..HDR + (p + 1) * plane];
            channels.push(plane_to_gray(pl, w as usize, h as usize, pitch as usize, bits));
        }
    }
    Ok(BinFile { info, features, channels })
}

pub fn plane_to_gray(plane: &[u8], w: usize, h: usize, pitch: usize, bits: u32) -> Gray {
    let mut px = vec![0u8; w * h];
    for y in 0..h {
        let row = &plane[(y * pitch).min(plane.len())..];
        if bits == 8 {
            let n = w.min(row.len());
            px[y * w..y * w + n].copy_from_slice(&row[..n]);
        } else {
            for x in 0..w {
                px[y * w + x] = *row.get(2 * x + 1).unwrap_or(&0); // high byte of little-endian 16-bit
            }
        }
    }
    Gray { w, h, px }
}

/// Minimal BMP reader -> grey (8-bit palette, 24/32-bit).
pub fn read_bmp(data: &[u8]) -> Result<Gray, String> {
    if data.len() < 54 || &data[..2] != b"BM" {
        return Err("không phải BMP / not a BMP".into());
    }
    let off = u32at(data, 10) as usize;
    let w = i32::from_le_bytes(data[18..22].try_into().unwrap());
    let hh = i32::from_le_bytes(data[22..26].try_into().unwrap());
    let bpp = u16::from_le_bytes([data[28], data[29]]) as usize;
    let comp = u32at(data, 30);
    if comp != 0 && comp != 3 {
        return Err(format!("BMP nén chưa hỗ trợ / compressed BMP not supported (compression {})", comp));
    }
    let dib = u32at(data, 14);
    if dib < 40 {
        return Err(format!("BMP header không hỗ trợ (DIB size {}) / unsupported DIB header", dib));
    }
    let top_down = hh < 0;
    let (w, h) = (w.unsigned_abs() as usize, hh.unsigned_abs() as usize);
    if w == 0 || h == 0 || w > 20000 || h > 20000 {
        return Err(format!("kích thước BMP không hợp lệ / invalid BMP size ({}x{})", w, h));
    }
    let stride = w.checked_mul(bpp).map(|v| v.div_ceil(32) * 4).ok_or_else(|| "BMP quá lớn / too large".to_string())?;
    let mut lut = [0u8; 256];
    if bpp == 8 {
        let ncol = match u32at(data, 46) {
            0 => 256,
            n => n as usize,
        };
        let p0 = 14 + dib as usize;
        for (k, l) in lut.iter_mut().enumerate().take(ncol.min(256)) {
            let q = p0 + 4 * k;
            if q.saturating_add(2) < data.len() {
                *l = ((data[q + 2] as u32 * 299 + data[q + 1] as u32 * 587 + data[q] as u32 * 114) / 1000) as u8;
            }
        }
    } else if bpp != 24 && bpp != 32 {
        return Err(format!("BMP {} bit chưa hỗ trợ / {}-bit BMP not supported", bpp, bpp));
    }
    let mut px = vec![0u8; w * h];
    for y in 0..h {
        let sy = if top_down { y } else { h - 1 - y };
        let row = sy
            .checked_mul(stride)
            .and_then(|r| off.checked_add(r))
            .and_then(|a| data.get(a..a.saturating_add(stride).min(data.len())))
            .unwrap_or(&[]);
        for x in 0..w {
            px[y * w + x] = if bpp == 8 {
                lut[*row.get(x).unwrap_or(&0) as usize]
            } else {
                let k = bpp / 8;
                let g = |i: usize| *row.get(x * k + i).unwrap_or(&0) as u32;
                ((g(2) * 299 + g(1) * 587 + g(0) * 114) / 1000) as u8
            };
        }
    }
    Ok(Gray { w, h, px })
}

/// Contrast stretch between the 1st and 99th percentile.
pub fn stretch(g: &Gray) -> Gray {
    let mut hist = [0usize; 256];
    for &v in &g.px {
        hist[v as usize] += 1;
    }
    let n = g.px.len() as f64;
    let (lo_n, hi_n) = (n * 0.01, n * 0.99);
    let mut acc = 0usize;
    let mut lo = 0usize;
    for (v, &c) in hist.iter().enumerate() {
        acc += c;
        if acc as f64 >= lo_n {
            lo = v;
            break;
        }
    }
    acc = 0;
    let mut hi = 255usize;
    for (v, &c) in hist.iter().enumerate() {
        acc += c;
        if acc as f64 >= hi_n {
            hi = v;
            break;
        }
    }
    if hi <= lo {
        return g.clone();
    }
    let lut: Vec<u8> = (0..256).map(|v: usize| ((v as i64 - lo as i64) * 255 / (hi - lo) as i64).clamp(0, 255) as u8).collect();
    Gray { w: g.w, h: g.h, px: g.px.iter().map(|&v| lut[v as usize]).collect() }
}

/// Box-average downscale so that the image is at most `max_h` high.
pub fn thumb(g: &Gray, max_h: usize) -> Gray {
    if max_h == 0 || g.h <= max_h {
        return g.clone();
    }
    let step = g.h.div_ceil(max_h);
    let (nw, nh) = (g.w.div_ceil(step), g.h.div_ceil(step));
    let mut px = vec![0u8; nw * nh];
    for y in 0..nh {
        for x in 0..nw {
            let (mut s, mut c) = (0u32, 0u32);
            for yy in y * step..((y + 1) * step).min(g.h) {
                for xx in x * step..((x + 1) * step).min(g.w) {
                    s += g.px[yy * g.w + xx] as u32;
                    c += 1;
                }
            }
            px[y * nw + x] = (s / c.max(1)) as u8;
        }
    }
    Gray { w: nw, h: nh, px }
}

fn featureset_at(b: &[u8], g: usize) -> Option<(FeatureBlock, usize)> {
    if g + 24 > b.len() {
        return None;
    }
    let nl = u32at(b, g + 16) as usize;
    if nl > 256 || nl % 2 != 0 {
        return None;
    }
    let mut o = g + 20;
    let name = if nl > 0 {
        if o + nl + 2 > b.len() {
            return None;
        }
        let u: Vec<u16> = b[o..o + nl].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let s = String::from_utf16(&u).ok()?;
        if s.chars().any(|c| c.is_control()) || b[o + nl] != 0 || b[o + nl + 1] != 0 {
            return None;
        }
        o += nl + 2;
        s
    } else {
        String::new()
    };
    if o + 4 > b.len() {
        return None;
    }
    let n = u32at(b, o) as usize;
    if n == 0 || n > 100000 || o + 4 + 8 * n > b.len() {
        return None;
    }
    let values = (0..n).map(|k| f64at(b, o + 4 + 8 * k)).collect();
    Some((FeatureBlock { name, type_guid: guid_le(&b[g..g + 16]), values }, o + 4 + 8 * n))
}

/// Feature block: the defectdata.FeatureSetData blob, or the block after the pixels of a .bin.
pub fn parse_featureset(b: &[u8]) -> Option<FeatureBlock> {
    if b.is_empty() {
        return None;
    }
    let mut best = None;
    for g in 0..40 {
        if let Some((r, end)) = featureset_at(b, g) {
            if end == b.len() {
                return Some(r);
            }
            if best.is_none() {
                best = Some(r);
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bmp_header(w: i32, h: i32, bpp: u16, dib: u32, off: u32) -> Vec<u8> {
        let mut d = vec![0u8; 54];
        d[0] = b'B';
        d[1] = b'M';
        d[10..14].copy_from_slice(&off.to_le_bytes());
        d[14..18].copy_from_slice(&dib.to_le_bytes());
        d[18..22].copy_from_slice(&w.to_le_bytes());
        d[22..26].copy_from_slice(&h.to_le_bytes());
        d[26..28].copy_from_slice(&1u16.to_le_bytes());
        d[28..30].copy_from_slice(&bpp.to_le_bytes());
        d
    }

    #[test]
    fn bmp_huge_dims_err() {
        assert!(read_bmp(&bmp_header(100000, 100000, 24, 40, 54)).is_err());
        assert!(read_bmp(&bmp_header(0, 5, 24, 40, 54)).is_err());
        assert!(read_bmp(&bmp_header(i32::MIN, i32::MIN, 24, 40, 54)).is_err());
    }

    #[test]
    fn bmp_os2_header_err() {
        assert!(read_bmp(&bmp_header(2, 2, 24, 12, 54)).is_err());
    }

    #[test]
    fn bmp_24bit_ok() {
        let mut d = bmp_header(2, 2, 24, 40, 54);
        // stride = 8 bytes; bottom row first
        d.extend_from_slice(&[10, 10, 10, 20, 20, 20, 0, 0]);
        d.extend_from_slice(&[30, 30, 30, 40, 40, 40, 0, 0]);
        let g = read_bmp(&d).unwrap();
        assert_eq!((g.w, g.h), (2, 2));
        assert_eq!(g.px, vec![30, 40, 10, 20]);
    }

    #[test]
    fn bmp_8bit_ok() {
        let mut d = bmp_header(2, 2, 8, 40, 54 + 1024);
        for k in 0..256u32 {
            d.extend_from_slice(&[k as u8, k as u8, k as u8, 0]);
        }
        d.extend_from_slice(&[1, 2, 0, 0, 3, 4, 0, 0]);
        let g = read_bmp(&d).unwrap();
        assert_eq!(g.px, vec![3, 4, 1, 2]);
    }

    #[test]
    fn bin_huge_pitch_err() {
        let mut d = vec![0u8; HDR + 16];
        d[0x53..0x57].copy_from_slice(&10u32.to_le_bytes());
        d[0x57..0x5b].copy_from_slice(&10u32.to_le_bytes());
        d[0x4b..0x4f].copy_from_slice(&8u32.to_le_bytes());
        d[0x4f..0x53].copy_from_slice(&u32::MAX.to_le_bytes());
        d[0x5b..0x5f].copy_from_slice(&0u32.to_le_bytes());
        assert!(parse_bin(&d, true).is_err());
    }
}
