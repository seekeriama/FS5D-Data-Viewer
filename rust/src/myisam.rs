//! Read-only reader for MySQL 5.0 MyISAM tables (.frm + .MYI + .MYD), ported from myisam.py.
//!
//! Files are opened read-only and never modified. Rows are read on demand with plain file reads
//! (no memory map), so the program's RAM does not grow with the size of the tables: Windows keeps
//! what was read in its own file cache, outside this process.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

pub const T_TINY: u8 = 1;
pub const T_SHORT: u8 = 2;
pub const T_LONG: u8 = 3;
pub const T_FLOAT: u8 = 4;
pub const T_DOUBLE: u8 = 5;
pub const T_TIMESTAMP: u8 = 7;
pub const T_LONGLONG: u8 = 8;
pub const T_INT24: u8 = 9;
pub const T_DATE: u8 = 10;
pub const T_TIME: u8 = 11;
pub const T_DATETIME: u8 = 12;
pub const T_YEAR: u8 = 13;
pub const T_NEWDATE: u8 = 14;
pub const T_VARCHAR: u8 = 15;
pub const T_NEWDECIMAL: u8 = 246;
pub const T_TINY_BLOB: u8 = 249;
pub const T_MEDIUM_BLOB: u8 = 250;
pub const T_LONG_BLOB: u8 = 251;
pub const T_BLOB: u8 = 252;
pub const T_VAR_STRING: u8 = 253;
pub const T_STRING: u8 = 254;

const FF_DECIMAL: u16 = 1;
const FF_INTERVAL: u16 = 256;
const FF_MAYBE_NULL: u16 = 32768;

const F_NORMAL: u16 = 0;
const F_SKIP_ENDSPACE: u16 = 1;
const F_SKIP_PRESPACE: u16 = 2;
const F_SKIP_ZERO: u16 = 3;
const F_BLOB: u16 = 4;
const F_VARCHAR: u16 = 8;
const HA_OPTION_PACK_RECORD: u16 = 1;
const HA_OPTION_COMPRESS_RECORD: u16 = 4;
const PTR_SIZE: usize = 8;

fn u16le(d: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([d[o], d[o + 1]])
}
fn u32le(d: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]])
}
fn u16be(d: &[u8], o: usize) -> u16 {
    u16::from_be_bytes([d[o], d[o + 1]])
}
fn u32be(d: &[u8], o: usize) -> u32 {
    u32::from_be_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]])
}
fn u64be(d: &[u8], o: usize) -> u64 {
    let mut b = [0u8; 8];
    b.copy_from_slice(&d[o..o + 8]);
    u64::from_be_bytes(b)
}
fn u24be(d: &[u8], o: usize) -> u32 {
    ((d[o] as u32) << 16) | ((d[o + 1] as u32) << 8) | d[o + 2] as u32
}

#[derive(Debug, Clone)]
pub struct Column {
    pub name: String,
    pub typ: u8,
    pub length: usize,
    pub offset: usize,
    pub pack_flag: u16,
    pub charset: u16,
    pub nullable: bool,
    pub null_byte: usize,
    pub null_mask: u8,
    pub pack_len: usize,
    pub unsigned: bool,
    pub interval: Option<Vec<String>>,
}

impl Column {
    pub fn is_blob(&self) -> bool {
        matches!(self.typ, T_BLOB | T_TINY_BLOB | T_MEDIUM_BLOB | T_LONG_BLOB)
    }
    pub fn is_binary(&self) -> bool {
        self.charset == 63
    }
    pub fn is_numeric(&self) -> bool {
        matches!(self.typ, T_TINY | T_SHORT | T_LONG | T_FLOAT | T_DOUBLE | T_LONGLONG | T_INT24 | T_YEAR)
    }
    pub fn sql_type(&self) -> String {
        let base = match self.typ {
            T_TINY => "TINYINT",
            T_SHORT => "SMALLINT",
            T_LONG => "INT",
            T_FLOAT => "FLOAT",
            T_DOUBLE => "DOUBLE",
            T_TIMESTAMP => "TIMESTAMP",
            T_LONGLONG => "BIGINT",
            T_INT24 => "MEDIUMINT",
            T_DATE | T_NEWDATE => "DATE",
            T_TIME => "TIME",
            T_DATETIME => "DATETIME",
            T_YEAR => "YEAR",
            T_VARCHAR | T_VAR_STRING => "VARCHAR",
            T_STRING => "CHAR",
            T_BLOB => "BLOB",
            T_TINY_BLOB => "TINYBLOB",
            T_MEDIUM_BLOB => "MEDIUMBLOB",
            T_LONG_BLOB => "LONGBLOB",
            0 | T_NEWDECIMAL => "DECIMAL",
            _ => "",
        };
        let mut n = if base.is_empty() { format!("TYPE{}", self.typ) } else { base.to_string() };
        if matches!(self.typ, T_VARCHAR | T_STRING | T_VAR_STRING) {
            let div = if self.charset == 33 { 3 } else { 1 };
            n += &format!("({})", self.length / div);
        }
        if self.is_numeric() && self.unsigned && !matches!(self.typ, T_FLOAT | T_DOUBLE) {
            n += " UNSIGNED";
        }
        n
    }
}

/// One decoded field.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Int(i64),
    Float(f64),
    Str(String),
    Bytes(Vec<u8>),
    /// a BLOB read without its content: only the length
    BlobLen(usize),
}

impl Value {
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Int(v) => Some(*v as f64),
            Value::Float(v) => Some(*v),
            Value::Str(s) => s.trim().parse().ok(),
            _ => None,
        }
    }
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Value::Int(v) => Some(*v),
            Value::Float(v) => Some(*v as i64),
            Value::Str(s) => s.trim().parse().ok(),
            _ => None,
        }
    }
    pub fn as_str(&self) -> &str {
        match self {
            Value::Str(s) => s,
            _ => "",
        }
    }
    pub fn bytes(&self) -> &[u8] {
        match self {
            Value::Bytes(b) => b,
            _ => &[],
        }
    }
    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }
    /// Text as shown in tables / CSV (doubles with full precision like Python's repr).
    pub fn to_text(&self) -> String {
        match self {
            Value::Null => String::new(),
            Value::Int(v) => v.to_string(),
            Value::Float(v) => fmt_repr(*v),
            Value::Str(s) => s.clone(),
            Value::Bytes(b) => {
                let mut s = String::from("0x");
                for x in b.iter().take(64) {
                    s += &format!("{:02x}", x);
                }
                if b.len() > 64 {
                    s += "...";
                }
                s
            }
            Value::BlobLen(n) => n.to_string(),
        }
    }
}

/// Shortest text that reads back as the same double (like Python repr / str of a float).
pub fn fmt_repr(v: f64) -> String {
    if v.is_nan() {
        return "nan".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "inf".into() } else { "-inf".into() };
    }
    if v == v.trunc() && v.abs() < 1e16 {
        return format!("{:.1}", v);
    }
    let s = format!("{}", v);
    if s.len() > 24 {
        format!("{:e}", v)
    } else {
        s
    }
}

struct Frm {
    columns: Vec<Column>,
    reclength: usize,
    mysql_version: u32,
}

fn frm_parse(path: &Path) -> Result<Frm, String> {
    let d = crate::pack::read(path)?;
    if d.len() < 64 || d[0] != 0xfe || d[1] != 0x01 {
        return Err(format!("{}: not a .frm file", path.display()));
    }
    let names_len = u16le(&d, 4) as usize;
    let reclen = u16le(&d, 16) as usize;
    let db_opts = u16le(&d, 30);
    let mysql_ver = u32le(&d, 51);
    if 64 + names_len + 4 > d.len() {
        return Err(format!("{}: bad .frm header", path.display()));
    }
    let pos = u32le(&d, 64 + names_len) as usize;
    let fi_end = pos.checked_add(288).filter(|&e| e <= d.len()).ok_or_else(|| format!("{}: bad .frm header", path.display()))?;
    let fi = &d[pos..fi_end];
    let nfields = u16le(fi, 258) as usize;
    let screens = u16le(fi, 260) as usize;
    let n_length = u16le(fi, 268) as usize;
    let int_count = u16le(fi, 270) as usize;
    let int_length = u16le(fi, 274) as usize;
    let base = fi_end.checked_add(screens);
    let names_off = base.and_then(|b| b.checked_add(nfields * 17));
    let names_end = names_off.and_then(|o| o.checked_add(n_length));
    let (base, names_off, names_end) = match (base, names_off, names_end) {
        (Some(b), Some(o), Some(e)) if e <= d.len() => (b, o, e),
        _ => return Err(format!("{}: bad .frm field list", path.display())),
    };
    let names = &d[names_off..names_end];
    let sep = names.first().copied().unwrap_or(b'\xff');
    let fnames: Vec<String> = names[1.min(names.len())..]
        .split(|&b| b == sep)
        .take(nfields)
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect();
    // enum/set value lists
    let mut intervals: Vec<Vec<String>> = Vec::new();
    if int_count > 0 {
        let start = names_end;
        let blob = &d[start.min(d.len())..start.saturating_add(int_length).min(d.len())];
        let mut i = 0;
        while intervals.len() < int_count && i < blob.len() {
            let s = blob[i];
            let j = match blob[i..].iter().position(|&b| b == 0) {
                Some(k) => i + k,
                None => break,
            };
            if j <= i {
                break;
            }
            let parts: Vec<&[u8]> = blob[i + 1..j].split(|&b| b == s).collect();
            let n = parts.len().saturating_sub(1);
            intervals.push(parts[..n].iter().map(|p| String::from_utf8_lossy(p).into_owned()).collect());
            i = j + 1;
        }
    }
    let null_bit_pos = if db_opts & HA_OPTION_PACK_RECORD != 0 { 0 } else { 1 };
    let mut nb = null_bit_pos;
    let mut cols = Vec::with_capacity(nfields);
    for i in 0..nfields {
        let s = &d[base + i * 17..base + i * 17 + 17];
        let pack_flag = u16le(s, 8);
        let intv = s[12] as usize;
        let nullable = pack_flag & FF_MAYBE_NULL != 0;
        let (null_byte, null_mask) = if nullable {
            let r = (nb >> 3, 1u8 << (nb & 7));
            nb += 1;
            r
        } else {
            (0, 0)
        };
        cols.push(Column {
            name: fnames.get(i).cloned().unwrap_or_else(|| format!("col{}", i)),
            length: u16le(s, 3) as usize,
            offset: ((s[5] as usize) | ((s[6] as usize) << 8) | ((s[7] as usize) << 16)).saturating_sub(1),
            pack_flag,
            typ: s[13],
            charset: s[14] as u16 | ((s[11] as u16) << 8),
            nullable,
            null_byte,
            null_mask,
            unsigned: pack_flag & FF_DECIMAL == 0,
            pack_len: ((pack_flag >> 3) & 15) as usize,
            interval: if intv > 0 && intv <= intervals.len() { Some(intervals[intv - 1].clone()) } else { None },
        });
    }
    Ok(Frm { columns: cols, reclength: reclen, mysql_version: mysql_ver })
}

#[derive(Debug, Clone)]
pub struct Myi {
    pub options: u16,
    pub records: u64,
    pub deleted: u64,
    pub pack_reclength: usize,
    pub pack_bits: usize,
    pub recinfo: Vec<(u16, usize)>,
}

fn myi_parse(path: &Path) -> Result<Myi, String> {
    let hdr = crate::pack::read_at(path, 0, 24)?;
    if hdr[..4] != [0xfe, 0xfe, 0x07, 0x01] {
        return Err(format!("{}: not a MyISAM index", path.display()));
    }
    let options = u16be(&hdr, 4);
    let header_length = u16be(&hdr, 6) as usize;
    let base_pos = u16be(&hdr, 12) as usize;
    if header_length < 44 || base_pos + 78 > header_length {
        return Err(format!("{}: bad .MYI header", path.display()));
    }
    let h = crate::pack::read_at(path, 0, header_length)?;
    let records = u64be(&h, 28);
    let deleted = u64be(&h, 36);
    let b = base_pos;
    let pack_reclength = u32be(&h, b + 48) as usize;
    let fields = u32be(&h, b + 64) as usize;
    let pack_bits = u16be(&h, b + 76) as usize;
    let recinfo_len = fields.checked_mul(7).filter(|&n| n <= header_length).ok_or_else(|| format!("{}: bad .MYI header", path.display()))?;
    let p = header_length - recinfo_len;
    let mut rec = Vec::with_capacity(fields);
    for i in 0..fields {
        let o = p + i * 7;
        rec.push((u16be(&h, o), u16be(&h, o + 2) as usize));
    }
    Ok(Myi { options, records, deleted, pack_reclength, pack_bits, recinfo: rec })
}

/// A read window over the .MYD file. Each thread that reads a table uses its own reader.
pub struct DataFile {
    file: File,
    /// where the data starts in `file` (0, or the entry offset inside a pack)
    base: u64,
    size: u64,
    buf: Vec<u8>,
    start: u64,
    chunk: usize,
}

impl DataFile {
    pub fn open(path: &Path, chunk: usize) -> Result<DataFile, String> {
        let (file, base, size) = crate::pack::open_range(path)?;
        Ok(DataFile { file, base, size, buf: Vec::new(), start: 0, chunk })
    }
    /// Bytes [pos, pos+len) (shorter at the end of the file).
    pub fn at(&mut self, pos: u64, len: usize) -> &[u8] {
        if pos >= self.size {
            return &[];
        }
        let end = pos.saturating_add(len as u64).min(self.size);
        if pos < self.start || end > self.start.saturating_add(self.buf.len() as u64) {
            let want = (len.max(self.chunk) as u64).min(self.size.saturating_sub(pos)) as usize;
            self.buf.resize(want, 0);
            self.start = pos;
            let mut got = 0;
            if let Some(off) = self.base.checked_add(pos) {
                if self.file.seek(SeekFrom::Start(off)).is_ok() {
                    while got < want {
                        match self.file.read(&mut self.buf[got..]) {
                            Ok(0) => break,
                            Ok(n) => got += n,
                            Err(_) => break,
                        }
                    }
                }
            }
            self.buf.truncate(got);
        }
        let a = (pos - self.start) as usize;
        let b = ((end - self.start) as usize).min(self.buf.len());
        &self.buf[a.min(b)..b]
    }
    /// Drop the read buffer (RAM goes back to the allocator).
    pub fn release(&mut self) {
        self.buf = Vec::new();
        self.start = 0;
    }
}

#[derive(Clone, Copy, Debug)]
struct Block {
    typ: u8,
    rec_len: usize,
    data_len: usize,
    block_len: usize,
    header_len: usize,
    next: Option<u64>,
}

enum Offsets {
    /// fixed rows, every slot live
    Dense,
    /// fixed rows with deleted slots: live slot numbers
    Slots(Vec<u32>),
    /// dynamic rows: file offset of the first block of every live row
    Dynamic(Vec<u64>),
}

pub struct Table {
    pub name: String,
    pub columns: Vec<Column>,
    #[allow(dead_code)] // from the .frm header, not shown at present
    pub mysql_version: u32,
    pub reclength: usize,
    pub myi: Myi,
    pub dynamic: bool,
    pub myd_path: PathBuf,
    pub myd_size: u64,
    stride: usize,
    offsets: std::sync::OnceLock<Offsets>,
}

impl Table {
    pub fn open(folder: &Path, name: &str) -> Result<Table, String> {
        let base = folder.join(name);
        let frm = frm_parse(&base.with_extension("frm"))?;
        let myi = myi_parse(&base.with_extension("MYI"))?;
        if myi.options & HA_OPTION_COMPRESS_RECORD != 0 {
            return Err(format!("{}: compressed (myisampack) tables are not supported", name));
        }
        let dynamic = myi.options & HA_OPTION_PACK_RECORD != 0;
        let myd_path = base.with_extension("MYD");
        let myd_size = crate::pack::size(&myd_path);
        let stride = myi.pack_reclength.max(frm.reclength);
        Ok(Table {
            name: name.to_string(),
            columns: frm.columns,
            mysql_version: frm.mysql_version,
            reclength: frm.reclength,
            myi,
            dynamic,
            myd_path,
            myd_size,
            stride,
            offsets: std::sync::OnceLock::new(),
        })
    }

    pub fn col_index(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|c| c.name == name)
    }

    pub fn reader(&self) -> Result<DataFile, String> {
        DataFile::open(&self.myd_path, 64 * 1024)
    }
    pub fn scan_reader(&self) -> Result<DataFile, String> {
        DataFile::open(&self.myd_path, 4 * 1024 * 1024)
    }

    fn block(&self, rd: &mut DataFile, pos: u64) -> Result<Block, String> {
        let h = rd.at(pos, 20);
        if h.is_empty() {
            return Err(format!("{}: read past end at {}", self.name, pos));
        }
        let need = |n: usize| -> Result<(), String> {
            if h.len() < n {
                Err(format!("{}: truncated block at {}", self.name, pos))
            } else {
                Ok(())
            }
        };
        let t = h[0];
        let b = |typ, rec_len, data_len, block_len, header_len, next| Block { typ, rec_len, data_len, block_len, header_len, next };
        Ok(match t {
            0 => {
                need(4)?;
                b(0, 0, 0, u24be(h, 1) as usize, 20, None)
            }
            1 => {
                need(3)?;
                let n = u16be(h, 1) as usize;
                b(1, n, n, n, 3, None)
            }
            2 => {
                need(4)?;
                let n = u24be(h, 1) as usize;
                b(2, n, n, n, 4, None)
            }
            3 => {
                need(4)?;
                let n = u16be(h, 1) as usize;
                b(3, n, n, n + h[3] as usize, 4, None)
            }
            4 => {
                need(5)?;
                let n = u24be(h, 1) as usize;
                b(4, n, n, n + h[4] as usize, 5, None)
            }
            5 => {
                need(13)?;
                let n = u16be(h, 3) as usize;
                b(5, u16be(h, 1) as usize, n, n, 13, Some(u64be(h, 5)))
            }
            6 => {
                need(15)?;
                let n = u24be(h, 4) as usize;
                b(6, u24be(h, 1) as usize, n, n, 15, Some(u64be(h, 7)))
            }
            7 => {
                need(3)?;
                let n = u16be(h, 1) as usize;
                b(7, 0, n, n, 3, None)
            }
            8 => {
                need(4)?;
                let n = u24be(h, 1) as usize;
                b(8, 0, n, n, 4, None)
            }
            9 => {
                need(4)?;
                let n = u16be(h, 1) as usize;
                b(9, 0, n, n + h[3] as usize, 4, None)
            }
            10 => {
                need(5)?;
                let n = u24be(h, 1) as usize;
                b(10, 0, n, n + h[4] as usize, 5, None)
            }
            11 => {
                need(11)?;
                let n = u16be(h, 1) as usize;
                b(11, 0, n, n, 11, Some(u64be(h, 3)))
            }
            12 => {
                need(12)?;
                let n = u24be(h, 1) as usize;
                b(12, 0, n, n, 12, Some(u64be(h, 4)))
            }
            13 => {
                need(16)?;
                let n = u24be(h, 5) as usize;
                b(13, u32be(h, 1) as usize, n, n, 16, Some(u64be(h, 8)))
            }
            _ => return Err(format!("{}: bad block type {} at {}", self.name, t, pos)),
        })
    }

    fn build_offsets(&self) -> Offsets {
        if !self.dynamic {
            let slots = if self.stride > 0 { self.myd_size / self.stride as u64 } else { 0 };
            if self.myi.deleted == 0 && slots == self.myi.records {
                return Offsets::Dense;
            }
            let mut out = Vec::new();
            if let Ok(mut rd) = self.scan_reader() {
                for i in 0..slots {
                    let b = rd.at(i * self.stride as u64, 1);
                    if !b.is_empty() && b[0] != 0 {
                        out.push(i as u32);
                    }
                }
            }
            return Offsets::Slots(out);
        }
        let cap = self.myi.records.min(self.myd_size / 4).min(usize::MAX as u64) as usize;
        let mut offs: Vec<u64> = Vec::with_capacity(cap);
        if let Ok(mut rd) = self.scan_reader() {
            let mut pos = 0u64;
            while pos < self.myd_size {
                let bl = match self.block(&mut rd, pos) {
                    Ok(b) => b,
                    Err(_) => break,
                };
                if matches!(bl.typ, 1..=6 | 13) {
                    offs.push(pos);
                }
                pos = pos.saturating_add(if bl.typ == 0 { bl.block_len.max(20) as u64 } else { ((bl.header_len + bl.block_len + 3) & !3) as u64 });
            }
        }
        offs.shrink_to_fit();
        Offsets::Dynamic(offs)
    }

    fn offsets(&self) -> &Offsets {
        self.offsets.get_or_init(|| self.build_offsets())
    }

    /// Number of live rows (scans a dynamic table once to find where the rows start).
    pub fn row_count(&self) -> usize {
        match self.offsets() {
            Offsets::Dense => self.myi.records as usize,
            Offsets::Slots(v) => v.len(),
            Offsets::Dynamic(v) => v.len(),
        }
    }

    /// Number of rows from the index header, without scanning.
    pub fn n_rows(&self) -> u64 {
        self.myi.records
    }

    fn row_pos(&self, i: usize) -> Option<u64> {
        match self.offsets() {
            Offsets::Dense => {
                if (i as u64) < self.myi.records {
                    Some(i as u64 * self.stride as u64)
                } else {
                    None
                }
            }
            Offsets::Slots(v) => v.get(i).map(|&s| s as u64 * self.stride as u64),
            Offsets::Dynamic(v) => v.get(i).copied(),
        }
    }

    fn read_dynamic(&self, rd: &mut DataFile, pos: u64, first_only: bool) -> Result<Vec<u8>, String> {
        let bl = self.block(rd, pos)?;
        let first = rd.at(pos.saturating_add(bl.header_len as u64), bl.data_len).to_vec();
        if bl.rec_len == bl.data_len || first_only {
            return Ok(first);
        }
        let mut out = first;
        let want = (bl.rec_len.saturating_sub(out.len()) as u64).min(self.myd_size) as usize;
        out.reserve(want);
        let mut next = bl.next;
        let mut guard = 0;
        while out.len() < bl.rec_len {
            let Some(np) = next else { break };
            let b2 = self.block(rd, np)?;
            out.extend_from_slice(rd.at(np.saturating_add(b2.header_len as u64), b2.data_len));
            next = b2.next;
            guard += 1;
            if guard > 100000 {
                return Err(format!("{}: block chain too long", self.name));
            }
        }
        out.truncate(bl.rec_len);
        Ok(out)
    }

    /// Undo _mi_rec_pack(): record bytes + blobs (record offset -> bytes).
    fn unpack_dynamic(&self, packed: &[u8], upto: Option<usize>) -> Result<(Vec<u8>, Vec<(usize, Vec<u8>)>), String> {
        let err = || format!("{}: packed row too short", self.name);
        let get = |a: usize, b: usize| -> Result<&[u8], String> { packed.get(a..b).ok_or_else(err) };
        let mut rec = vec![0u8; self.reclength];
        let mut blobs = Vec::new();
        let pack_bits = self.myi.pack_bits;
        let flags = &packed[..pack_bits.min(packed.len())];
        let mut p = pack_bits;
        let mut o = 0usize;
        let mut bit: u32 = 1;
        let mut fidx = 0usize;
        for &(typ, ln) in &self.myi.recinfo {
            if let Some(u) = upto {
                if o >= u {
                    break;
                }
            }
            if o.checked_add(ln).map_or(true, |e| e > rec.len()) {
                break;
            }
            if typ == F_NORMAL {
                let p_end = p.checked_add(ln).ok_or_else(err)?;
                rec[o..o + ln].copy_from_slice(get(p, p_end)?);
                p = p_end;
            } else if typ == F_VARCHAR {
                if ln == 0 {
                    return Err(format!("{}: bad varchar field length", self.name));
                }
                let plen;
                let n;
                if ln - 1 < 256 {
                    n = *packed.get(p).ok_or_else(err)? as usize;
                    p += 1;
                    plen = 1;
                } else {
                    let first = *packed.get(p).ok_or_else(err)? as usize;
                    if first == 255 {
                        let p1 = p.checked_add(1).ok_or_else(err)?;
                        let p3 = p.checked_add(3).ok_or_else(err)?;
                        let g = get(p1, p3)?;
                        n = ((g[0] as usize) << 8) | g[1] as usize;
                        p = p3;
                    } else {
                        n = first;
                        p += 1;
                    }
                    plen = 2;
                }
                let n2 = n.min(ln - plen);
                if plen == 1 {
                    rec[o] = n2 as u8;
                } else {
                    rec[o..o + 2].copy_from_slice(&(n2 as u16).to_le_bytes());
                }
                let p_end = p.checked_add(n2).ok_or_else(err)?;
                rec[o + plen..o + plen + n2].copy_from_slice(get(p, p_end)?);
                p = p.checked_add(n).ok_or_else(err)?;
            } else {
                let isset = flags.get(fidx).map(|&f| (f as u32) & bit != 0).unwrap_or(false);
                if typ == F_BLOB {
                    let sl = ln.checked_sub(PTR_SIZE).ok_or_else(err)?;
                    if sl > std::mem::size_of::<usize>() {
                        return Err(format!("{}: bad blob field length", self.name));
                    }
                    if isset {
                        blobs.push((o, Vec::new()));
                    } else {
                        let p_sl = p.checked_add(sl).ok_or_else(err)?;
                        let lb = get(p, p_sl)?;
                        let mut n = 0usize;
                        for (k, &x) in lb.iter().enumerate() {
                            n |= (x as usize) << (8 * k);
                        }
                        rec[o..o + sl].copy_from_slice(lb);
                        p = p_sl;
                        let p_end = p.checked_add(n).ok_or_else(err)?;
                        let data = get(p, p_end)?.to_vec();
                        blobs.push((o, data));
                        p = p_end;
                    }
                } else if typ == F_SKIP_ZERO {
                    if !isset {
                        let p_end = p.checked_add(ln).ok_or_else(err)?;
                        rec[o..o + ln].copy_from_slice(get(p, p_end)?);
                        p = p_end;
                    }
                } else if typ == F_SKIP_ENDSPACE || typ == F_SKIP_PRESPACE {
                    if isset {
                        let b0 = *packed.get(p).ok_or_else(err)? as usize;
                        let n;
                        if ln > 255 && b0 & 128 != 0 {
                            let p1 = p.checked_add(1).ok_or_else(err)?;
                            n = (b0 & 127) + ((*packed.get(p1).ok_or_else(err)? as usize) << 7);
                            p = p.checked_add(2).ok_or_else(err)?;
                        } else {
                            n = b0;
                            p += 1;
                        }
                        let n = n.min(ln);
                        let p_end = p.checked_add(n).ok_or_else(err)?;
                        let data = get(p, p_end)?;
                        p = p_end;
                        let pad = ln - n;
                        if typ == F_SKIP_ENDSPACE {
                            rec[o..o + n].copy_from_slice(data);
                            for x in &mut rec[o + n..o + ln] {
                                *x = b' ';
                            }
                        } else {
                            for x in &mut rec[o..o + pad] {
                                *x = b' ';
                            }
                            rec[o + pad..o + ln].copy_from_slice(data);
                        }
                    } else {
                        let p_end = p.checked_add(ln).ok_or_else(err)?;
                        rec[o..o + ln].copy_from_slice(get(p, p_end)?);
                        p = p_end;
                    }
                } else {
                    let p_end = p.checked_add(ln).ok_or_else(err)?;
                    rec[o..o + ln].copy_from_slice(get(p, p_end)?);
                    p = p_end;
                }
                bit <<= 1;
                if bit >= 256 {
                    bit = 1;
                    fidx += 1;
                }
            }
            o += ln;
        }
        Ok((rec, blobs))
    }

    /// Raw record bytes (+ blobs) of row i.
    pub fn raw_row(&self, rd: &mut DataFile, i: usize) -> Result<(Vec<u8>, Vec<(usize, Vec<u8>)>), String> {
        let pos = self.row_pos(i).ok_or_else(|| format!("{}: no row {}", self.name, i))?;
        if self.dynamic {
            let packed = self.read_dynamic(rd, pos, false)?;
            self.unpack_dynamic(&packed, None)
        } else {
            Ok((rd.at(pos, self.reclength).to_vec(), Vec::new()))
        }
    }

    /// Decode row i. `blob_bytes`: blobs as bytes (else only their length). `cols`: subset (None = all).
    pub fn row(&self, rd: &mut DataFile, i: usize, blob_bytes: bool, cols: Option<&[usize]>) -> Result<Vec<Value>, String> {
        let (rec, blobs) = self.raw_row(rd, i)?;
        Ok(match cols {
            None => self.columns.iter().map(|c| decode_field(c, &rec, &blobs, blob_bytes)).collect(),
            Some(ix) => ix.iter().map(|&k| decode_field(&self.columns[k], &rec, &blobs, blob_bytes)).collect(),
        })
    }

    /// Fast decode of a few leading non-blob columns (reads only the first block of a dynamic row).
    pub fn row_prefix(&self, rd: &mut DataFile, i: usize, cols: &[usize]) -> Result<Vec<Value>, String> {
        if !self.dynamic {
            return self.row(rd, i, false, Some(cols));
        }
        let pos = self.row_pos(i).ok_or_else(|| format!("{}: no row {}", self.name, i))?;
        let upto = cols.iter().map(|&k| self.columns[k].offset + self.columns[k].length.max(8)).max().unwrap_or(0) + 1;
        let first = self.read_dynamic(rd, pos, true)?;
        match self.unpack_dynamic(&first, Some(upto)) {
            Ok((rec, blobs)) => Ok(cols.iter().map(|&k| decode_field(&self.columns[k], &rec, &blobs, false)).collect()),
            Err(_) => self.row(rd, i, false, Some(cols)),
        }
    }
}

fn le_uint(b: &[u8]) -> u64 {
    let mut v = 0u64;
    for (k, &x) in b.iter().enumerate().take(8) {
        v |= (x as u64) << (8 * k);
    }
    v
}

pub fn decode_field(c: &Column, rec: &[u8], blobs: &[(usize, Vec<u8>)], blob_bytes: bool) -> Value {
    if c.nullable && rec.get(c.null_byte).map(|&b| b & c.null_mask != 0).unwrap_or(false) {
        return Value::Null;
    }
    let o = c.offset;
    let sl = |n: usize| -> &[u8] { rec.get(o..o + n).unwrap_or(&[]) };
    let ok = |n: usize| o + n <= rec.len();
    match c.typ {
        T_LONG if ok(4) => {
            let v = u32le(rec, o);
            Value::Int(if c.unsigned { v as i64 } else { v as i32 as i64 })
        }
        T_DOUBLE if ok(8) => Value::Float(f64::from_le_bytes(sl(8).try_into().unwrap())),
        T_LONGLONG if ok(8) => {
            let v = u64::from_le_bytes(sl(8).try_into().unwrap());
            Value::Int(v as i64)
        }
        T_VARCHAR | T_VAR_STRING => {
            let s: &[u8] = if c.length < 256 {
                let n = *rec.get(o).unwrap_or(&0) as usize;
                rec.get(o + 1..o + 1 + n).unwrap_or(&[])
            } else {
                let n = if ok(2) { u16le(rec, o) as usize } else { 0 };
                rec.get(o + 2..o + 2 + n).unwrap_or(&[])
            };
            if c.is_binary() {
                Value::Bytes(s.to_vec())
            } else {
                Value::Str(decode_text(s))
            }
        }
        T_STRING => {
            if let Some(iv) = &c.interval {
                if c.pack_flag & FF_INTERVAL != 0 {
                    let v = le_uint(sl(c.pack_len)) as usize;
                    return Value::Str(if v > 0 && v <= iv.len() { iv[v - 1].clone() } else { String::new() });
                }
            }
            let s = sl(c.length);
            if c.is_binary() {
                Value::Bytes(s.to_vec())
            } else {
                Value::Str(decode_text(s).trim_end_matches(' ').to_string())
            }
        }
        _ if c.is_blob() => {
            let data = blobs.iter().find(|(k, _)| *k == o).map(|(_, d)| d.as_slice()).unwrap_or(&[]);
            if blob_bytes {
                Value::Bytes(data.to_vec())
            } else {
                Value::BlobLen(data.len())
            }
        }
        T_DATETIME if ok(8) => {
            let v = u64::from_le_bytes(sl(8).try_into().unwrap());
            if v == 0 {
                return Value::Str("0000-00-00 00:00:00".into());
            }
            let (d, tm) = (v / 1_000_000, v % 1_000_000);
            Value::Str(format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                d / 10000,
                d / 100 % 100,
                d % 100,
                tm / 10000,
                tm / 100 % 100,
                tm % 100
            ))
        }
        T_TINY if ok(1) => Value::Int(if c.unsigned { rec[o] as i64 } else { rec[o] as i8 as i64 }),
        T_SHORT if ok(2) => {
            let v = u16le(rec, o);
            Value::Int(if c.unsigned { v as i64 } else { v as i16 as i64 })
        }
        T_INT24 if ok(3) => {
            let v = le_uint(sl(3)) as i64;
            Value::Int(if c.unsigned || v < 0x800000 { v } else { v - 0x1000000 })
        }
        T_FLOAT if ok(4) => Value::Float(f32::from_le_bytes(sl(4).try_into().unwrap()) as f64),
        T_NEWDATE if ok(3) => {
            let v = le_uint(sl(3));
            Value::Str(format!("{:04}-{:02}-{:02}", v >> 9, (v >> 5) & 15, v & 31))
        }
        T_TIME if ok(3) => {
            let mut v = le_uint(sl(3)) as i64;
            if v >= 0x800000 {
                v -= 0x1000000;
            }
            let sg = if v < 0 { "-" } else { "" };
            let v = v.abs();
            Value::Str(format!("{}{:02}:{:02}:{:02}", sg, v / 10000, v / 100 % 100, v % 100))
        }
        T_TIMESTAMP if ok(4) => {
            let v = u32le(rec, o) as i64;
            if v == 0 {
                Value::Str("0000-00-00 00:00:00".into())
            } else {
                Value::Str(crate::util::epoch_to_str(v as f64))
            }
        }
        T_YEAR if ok(1) => Value::Int(if rec[o] != 0 { 1900 + rec[o] as i64 } else { 0 }),
        _ => Value::Str(format!("<type {}>", c.typ)),
    }
}

/// UTF-8 text, or Windows-1252 when it is not valid UTF-8 (latin1 columns of the scanner database).
pub fn decode_text(s: &[u8]) -> String {
    match std::str::from_utf8(s) {
        Ok(t) => t.to_string(),
        Err(_) => s.iter().map(|&b| crate::util::cp1252_char(b)).collect(),
    }
}

pub fn list_tables(folder: &Path) -> Vec<String> {
    let mut v: Vec<String> = crate::pack::list_dir(folder)
        .into_iter()
        .filter(|n| n.to_lowercase().ends_with(".frm"))
        .map(|n| n[..n.len() - 4].to_string())
        .collect();
    v.sort();
    v
}
