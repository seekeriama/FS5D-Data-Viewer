//! Small helpers: date/time without time zones, GUIDs, number formatting, Windows-1252.

/// Days since 1970-01-01 of a civil date (proleptic Gregorian).
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

pub fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// "YYYY-MM-DD HH:MM:SS" -> seconds (the clock time read as UTC, so no time zone shifts anywhere).
pub fn dt_to_epoch(s: &str) -> f64 {
    let b = s.as_bytes();
    if b.len() < 19 || s.starts_with("0000") {
        return 0.0;
    }
    let n = |a: usize, l: usize| s.get(a..a + l).and_then(|x| x.parse::<i64>().ok()).unwrap_or(0);
    let d = days_from_civil(n(0, 4), n(5, 2), n(8, 2));
    (d * 86400 + n(11, 2) * 3600 + n(14, 2) * 60 + n(17, 2)) as f64
}

pub fn epoch_parts(t: f64) -> (i64, i64, i64, i64, i64, i64) {
    let t = t.floor() as i64;
    let days = t.div_euclid(86400);
    let s = t.rem_euclid(86400);
    let (y, m, d) = civil_from_days(days);
    (y, m, d, s / 3600, s / 60 % 60, s % 60)
}

pub fn epoch_to_str(t: f64) -> String {
    let (y, m, d, hh, mm, ss) = epoch_parts(t);
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", y, m, d, hh, mm, ss)
}

/// Clock "HH:MM" or "HH:MM:SS".
pub fn clock(t: f64, secs: bool) -> String {
    let (_, _, _, hh, mm, ss) = epoch_parts(t);
    if secs {
        format!("{:02}:{:02}:{:02}", hh, mm, ss)
    } else {
        format!("{:02}:{:02}", hh, mm)
    }
}

/// Date dd/mm/yyyy.
pub fn date_dmy(t: f64) -> String {
    let (y, m, d, _, _, _) = epoch_parts(t);
    format!("{:02}/{:02}/{:04}", d, m, y)
}

/// OLE Automation date (days since 1899-12-30) -> seconds since 1970 (UTC clock).
pub fn oadate_to_epoch(oa: f64) -> f64 {
    (oa - 25569.0) * 86400.0
}

/// .NET Guid bytes (little-endian first 3 parts) -> "XXXXXXXX-XXXX-..." upper case.
pub fn guid_le(b: &[u8]) -> String {
    if b.len() < 16 {
        return String::new();
    }
    format!(
        "{:02X}{:02X}{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
        b[3], b[2], b[1], b[0], b[5], b[4], b[7], b[6], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

pub fn guid_to_le_bytes(g: &str) -> Option<[u8; 16]> {
    let k = guid_key(g)?;
    let mut o = [0u8; 16];
    o[0] = k[3];
    o[1] = k[2];
    o[2] = k[1];
    o[3] = k[0];
    o[4] = k[5];
    o[5] = k[4];
    o[6] = k[7];
    o[7] = k[6];
    o[8..].copy_from_slice(&k[8..]);
    Some(o)
}

/// GUID text -> its 16 bytes in text order (used as a compact map key).
pub fn guid_key(g: &str) -> Option<[u8; 16]> {
    let mut out = [0u8; 16];
    let mut n = 0;
    let mut hi: Option<u8> = None;
    for c in g.chars() {
        let v = match c.to_digit(16) {
            Some(v) => v as u8,
            None => {
                if c == '-' || c == '{' || c == '}' || c.is_whitespace() {
                    continue;
                }
                return None;
            }
        };
        match hi {
            None => hi = Some(v),
            Some(h) => {
                if n >= 16 {
                    return None;
                }
                out[n] = h << 4 | v;
                n += 1;
                hi = None;
            }
        }
    }
    if n == 16 && hi.is_none() {
        Some(out)
    } else {
        None
    }
}

/// First GUID (8-4-4-4-12 hex) inside a text, e.g. a file name.
pub fn find_guid(s: &str) -> Option<&str> {
    let b = s.as_bytes();
    if b.len() < 36 {
        return None;
    }
    let pat = [8usize, 4, 4, 4, 12];
    'outer: for st in 0..=b.len() - 36 {
        let mut p = st;
        for (k, &len) in pat.iter().enumerate() {
            for _ in 0..len {
                if !b[p].is_ascii_hexdigit() {
                    continue 'outer;
                }
                p += 1;
            }
            if k < 4 {
                if b[p] != b'-' {
                    continue 'outer;
                }
                p += 1;
            }
        }
        return s.get(st..st + 36);
    }
    None
}

/// Thousands separator: "," in English, "." in Vietnamese; decimal "." / ",".
pub fn fmt_num(v: f64, dec: usize, vi: bool) -> String {
    if !v.is_finite() {
        return String::new();
    }
    let s = format!("{:.*}", dec, v.abs());
    let (ip, fp) = match s.find('.') {
        Some(k) => (&s[..k], &s[k + 1..]),
        None => (&s[..], ""),
    };
    let (ts, ds) = if vi { ('.', ',') } else { (',', '.') };
    let mut out = String::new();
    let n = ip.len();
    for (k, ch) in ip.chars().enumerate() {
        if k > 0 && (n - k) % 3 == 0 {
            out.push(ts);
        }
        out.push(ch);
    }
    if !fp.is_empty() {
        out.push(ds);
        out += fp;
    }
    if v < 0.0 && out.chars().any(|c| c.is_ascii_digit() && c != '0') {
        out.insert(0, '-');
    }
    out
}

pub fn fmt_int(v: i64, vi: bool) -> String {
    fmt_num(v as f64, 0, vi)
}

pub fn fmt_bytes(b: u64, vi: bool) -> String {
    let b = b as f64;
    if b >= 1e9 {
        format!("{} GB", fmt_num(b / 1e9, 2, vi))
    } else if b >= 1e6 {
        format!("{} MB", fmt_num(b / 1e6, 1, vi))
    } else {
        format!("{} KB", fmt_num(b / 1e3, 0, vi))
    }
}

const CP1252_HI: [char; 32] = [
    '\u{20AC}', '\u{81}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}', '\u{02C6}', '\u{2030}', '\u{0160}',
    '\u{2039}', '\u{0152}', '\u{8D}', '\u{017D}', '\u{8F}', '\u{90}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}',
    '\u{2013}', '\u{2014}', '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}', '\u{9D}', '\u{017E}', '\u{0178}',
];

pub fn cp1252_char(b: u8) -> char {
    if (0x80..0xa0).contains(&b) {
        CP1252_HI[(b - 0x80) as usize]
    } else {
        b as char
    }
}

/// Text -> Windows-1252 bytes ('?' for what cannot be written).
pub fn to_cp1252(s: &str) -> Vec<u8> {
    s.chars()
        .map(|c| {
            let u = c as u32;
            if u < 0x80 || (0xa0..0x100).contains(&u) {
                u as u8
            } else if let Some(k) = CP1252_HI.iter().position(|&x| x == c) {
                0x80 + k as u8
            } else {
                b'?'
            }
        })
        .collect()
}

/// Text files from Windows: UTF-16 (BOM), UTF-8, else Windows-1252.
pub fn decode_text_file(b: &[u8]) -> String {
    if b.len() >= 2 && b[0] == 0xff && b[1] == 0xfe {
        let u: Vec<u16> = b[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&u);
    }
    if b.len() >= 2 && b[0] == 0xfe && b[1] == 0xff {
        let u: Vec<u16> = b[2..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&u);
    }
    let b = if b.starts_with(&[0xef, 0xbb, 0xbf]) { &b[3..] } else { b };
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) => b.iter().map(|&x| cp1252_char(x)).collect(),
    }
}

/// Memory used by this process: (working set, private bytes).
pub fn process_memory() -> Option<(u64, Option<u64>)> {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        let mut c: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
        c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        if GetProcessMemoryInfo(GetCurrentProcess(), &mut c as *mut _ as *mut _, c.cb) != 0 {
            return Some((c.WorkingSetSize as u64, Some(c.PrivateUsage as u64)));
        }
        None
    }
    #[cfg(not(windows))]
    {
        let s = std::fs::read_to_string("/proc/self/status").ok()?;
        let kb = |key: &str| -> Option<u64> {
            s.lines().find(|l| l.starts_with(key)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse().ok())
        };
        Some((kb("VmRSS:")? * 1024, kb("RssAnon:").map(|v| v * 1024)))
    }
}
