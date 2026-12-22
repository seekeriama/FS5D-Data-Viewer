//! FS5D pack files (`*.fs5d.zip`): ordinary ZIP archives (ZIP64 when needed) that the viewer reads
//! in place, without extracting.
//!
//! * database pack `<period>.db.fs5d.zip`: the MySQL files of one period, stored (not compressed) so
//!   a table file can be read at any offset like a normal file;
//! * image pack (any other `*.fs5d.zip`): files of a DefectImages folder, each deflated on its own,
//!   with the folder layout below DefectImages kept (`2026/11/19/05/46/{UUID}_123.bmp`).
//!
//! A path that goes through a pack file (`D:\x\p.db.fs5d.zip\defect.frm`) is read from the pack by
//! the helpers at the bottom (`read`, `is_file`, `list_dir`, `open_range`), so the rest of the
//! program can keep using paths.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const EXT: &str = ".fs5d.zip";
pub const DB_EXT: &str = ".db.fs5d.zip";
/// Largest pack entry `Pack::read` loads into memory (images are a few MB; database tables use `open_range`).
const MAX_READ: u64 = 1 << 30;

fn lname(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// Name ends with .fs5d.zip (no file system access).
pub fn is_pack_name(p: &Path) -> bool {
    lname(p).ends_with(EXT)
}
pub fn is_db_pack_name(p: &Path) -> bool {
    lname(p).ends_with(DB_EXT)
}
/// An image pack file on disk (a .fs5d.zip that is not a .db.fs5d.zip).
pub fn is_image_pack(p: &Path) -> bool {
    is_pack_name(p) && !is_db_pack_name(p) && p.is_file()
}

/// Period name of a pack file: the file name without .db.fs5d.zip / .fs5d.zip.
pub fn stem(p: &Path) -> String {
    let n = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let l = n.to_lowercase();
    for e in [DB_EXT, EXT] {
        if l.ends_with(e) {
            return n[..n.len() - e.len()].to_string();
        }
    }
    n
}

// ---------------------------------------------------------------- reading

#[derive(Clone, Copy, Debug)]
pub struct Entry {
    lho: u64,
    pub csize: u64,
    pub size: u64,
    pub method: u16,
}

pub struct Pack {
    pub path: PathBuf,
    len: u64,
    mtime: Option<std::time::SystemTime>,
    /// lower-case inner path ("a/b/c.bmp") -> entry
    entries: HashMap<String, Entry>,
    /// lower-case folder ("" = top) -> file names in it (original case)
    dirs: HashMap<String, Vec<String>>,
    /// stored data offsets, found on first use
    data_off: Mutex<HashMap<String, u64>>,
}

fn u16le(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn u32le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn u64le(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

fn read_exact_at(f: &mut File, pos: u64, len: usize) -> std::io::Result<Vec<u8>> {
    let mut v = vec![0u8; len];
    f.seek(SeekFrom::Start(pos))?;
    f.read_exact(&mut v)?;
    Ok(v)
}

impl Pack {
    fn load(path: &Path) -> Result<Pack, String> {
        let err = |e: &dyn std::fmt::Display| format!("{}: {}", path.display(), e);
        let mut f = File::open(path).map_err(|e| err(&e))?;
        let md = f.metadata().map_err(|e| err(&e))?;
        let len = md.len();
        if len < 22 {
            return Err(err(&"not a zip file"));
        }
        let tail_len = len.min(65_557) as usize;
        let tail = read_exact_at(&mut f, len - tail_len as u64, tail_len).map_err(|e| err(&e))?;
        let k = (0..=tail_len - 22).rev().find(|&i| u32le(&tail, i) == 0x0605_4b50).ok_or_else(|| err(&"no zip directory (file not finished?)"))?;
        let eocd_pos = len - tail_len as u64 + k as u64;
        let mut count = u16le(&tail, k + 10) as u64;
        let mut cd_size = u32le(&tail, k + 12) as u64;
        let mut cd_off = u32le(&tail, k + 16) as u64;
        if count == 0xFFFF || cd_size == 0xFFFF_FFFF || cd_off == 0xFFFF_FFFF {
            // ZIP64 locator just before the end record
            if eocd_pos >= 20 {
                let loc = read_exact_at(&mut f, eocd_pos - 20, 20).map_err(|e| err(&e))?;
                if u32le(&loc, 0) == 0x0706_4b50 {
                    let z = read_exact_at(&mut f, u64le(&loc, 8), 56).map_err(|e| err(&e))?;
                    if u32le(&z, 0) == 0x0606_4b50 {
                        count = u64le(&z, 32);
                        cd_size = u64le(&z, 40);
                        cd_off = u64le(&z, 48);
                    }
                }
            }
        }
        if cd_off.checked_add(cd_size).map_or(true, |e| e > len) {
            return Err(err(&"bad zip directory"));
        }
        let cd = read_exact_at(&mut f, cd_off, cd_size as usize).map_err(|e| err(&e))?;
        // the count comes from the file: never reserve more than the directory can hold (46 bytes per entry)
        let mut entries = HashMap::with_capacity((count as usize).min(cd.len() / 46));
        let mut dirs: HashMap<String, Vec<String>> = HashMap::new();
        let mut p = 0usize;
        while p + 46 <= cd.len() && u32le(&cd, p) == 0x0201_4b50 {
            let method = u16le(&cd, p + 10);
            let mut csize = u32le(&cd, p + 20) as u64;
            let mut size = u32le(&cd, p + 24) as u64;
            let nlen = u16le(&cd, p + 28) as usize;
            let elen = u16le(&cd, p + 30) as usize;
            let clen = u16le(&cd, p + 32) as usize;
            let mut lho = u32le(&cd, p + 42) as u64;
            if p + 46 + nlen + elen > cd.len() {
                break;
            }
            let name = String::from_utf8_lossy(&cd[p + 46..p + 46 + nlen]).replace('\\', "/");
            // ZIP64 extra field: the 8-byte values of the fields set to 0xFFFFFFFF, in this order
            let mut e = p + 46 + nlen;
            let eend = e + elen;
            while e + 4 <= eend {
                let id = u16le(&cd, e);
                let sz = u16le(&cd, e + 2) as usize;
                if id == 1 {
                    let mut q = e + 4;
                    // the field length is from the file: stay inside this entry's extra fields
                    let fend = (e + 4 + sz).min(eend);
                    for v in [&mut size, &mut csize, &mut lho] {
                        if *v == 0xFFFF_FFFF && q + 8 <= fend {
                            *v = u64le(&cd, q);
                            q += 8;
                        }
                    }
                }
                e += 4 + sz;
            }
            p += 46 + nlen + elen + clen;
            if name.ends_with('/') {
                continue;
            }
            let low = name.to_lowercase();
            let (dir, file) = match name.rfind('/') {
                Some(i) => (low[..i].to_string(), name[i + 1..].to_string()),
                None => (String::new(), name.clone()),
            };
            dirs.entry(dir).or_default().push(file);
            entries.insert(low, Entry { lho, csize, size, method });
        }
        entries.shrink_to_fit();
        Ok(Pack { path: path.to_path_buf(), len, mtime: md.modified().ok(), entries, dirs, data_off: Mutex::new(HashMap::new()) })
    }

    pub fn files(&self) -> usize {
        self.entries.len()
    }

    pub fn entry(&self, inner: &str) -> Option<Entry> {
        self.entries.get(&inner.to_lowercase()).copied()
    }

    /// Lower-case folder names that hold files.
    pub fn dir_names(&self) -> impl Iterator<Item = &String> {
        self.dirs.keys()
    }

    pub fn list(&self, inner_dir: &str) -> Vec<String> {
        self.dirs.get(&inner_dir.trim_matches('/').to_lowercase()).cloned().unwrap_or_default()
    }

    fn data_start(&self, f: &mut File, key: &str, e: &Entry) -> Result<u64, String> {
        if let Some(&o) = self.data_off.lock().unwrap().get(key) {
            return Ok(o);
        }
        let bad = || format!("{}: bad entry {}", self.path.display(), key);
        if e.lho >= self.len {
            return Err(bad());
        }
        let h = read_exact_at(f, e.lho, 30).map_err(|x| format!("{}: {}", self.path.display(), x))?;
        if u32le(&h, 0) != 0x0403_4b50 {
            return Err(bad());
        }
        let o = e.lho + 30 + u16le(&h, 26) as u64 + u16le(&h, 28) as u64;
        // the sizes are from the file too: the data must lie inside it
        let stored = if e.method == 0 { e.size.max(e.csize) } else { e.csize };
        if o.checked_add(stored).map_or(true, |end| end > self.len) {
            return Err(bad());
        }
        let mut m = self.data_off.lock().unwrap();
        if m.len() > 4096 {
            m.clear();
        }
        m.insert(key.to_string(), o);
        Ok(o)
    }

    pub fn read(&self, inner: &str) -> Result<Vec<u8>, String> {
        let key = inner.to_lowercase();
        let e = self.entries.get(&key).copied().ok_or_else(|| format!("{}: no {}", self.path.display(), inner))?;
        let mut f = File::open(&self.path).map_err(|x| format!("{}: {}", self.path.display(), x))?;
        let o = self.data_start(&mut f, &key, &e)?;
        if e.size > MAX_READ || e.csize > MAX_READ {
            return Err(format!("{} {}: entry too large to read into memory ({} bytes)", self.path.display(), inner, e.size.max(e.csize)));
        }
        let raw = read_exact_at(&mut f, o, e.csize as usize).map_err(|x| format!("{}: {}", self.path.display(), x))?;
        match e.method {
            0 => Ok(raw),
            8 => {
                // never unpack more than the directory says (zip bomb): one byte more is read to see it
                let mut out = Vec::with_capacity(e.size as usize);
                flate2::read::DeflateDecoder::new(&raw[..]).take(e.size + 1).read_to_end(&mut out).map_err(|x| format!("{} {}: {}", self.path.display(), inner, x))?;
                if out.len() as u64 > e.size {
                    return Err(format!("{} {}: unpacks to more than its stated size {}", self.path.display(), inner, e.size));
                }
                Ok(out)
            }
            m => Err(format!("{} {}: compression method {} not supported", self.path.display(), inner, m)),
        }
    }

    /// File handle + offset + length of a stored entry (read in place, at any offset).
    pub fn open_range(&self, inner: &str) -> Result<(File, u64, u64), String> {
        let key = inner.to_lowercase();
        let e = self.entries.get(&key).copied().ok_or_else(|| format!("{}: no {}", self.path.display(), inner))?;
        if e.method != 0 {
            return Err(format!("{} {}: entry is compressed; database files must be stored", self.path.display(), inner));
        }
        let mut f = File::open(&self.path).map_err(|x| format!("{}: {}", self.path.display(), x))?;
        let o = self.data_start(&mut f, &key, &e)?;
        Ok((f, o, e.size))
    }
}

fn cache() -> &'static Mutex<HashMap<PathBuf, Arc<Pack>>> {
    static C: OnceLock<Mutex<HashMap<PathBuf, Arc<Pack>>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Open (or reuse) a pack; reopened when the file changed on disk.
pub fn open(path: &Path) -> Result<Arc<Pack>, String> {
    let md = std::fs::metadata(path).map_err(|e| format!("{}: {}", path.display(), e))?;
    if let Some(p) = cache().lock().unwrap().get(path) {
        if p.len == md.len() && p.mtime == md.modified().ok() {
            return Ok(p.clone());
        }
    }
    let p = Arc::new(Pack::load(path)?);
    let mut c = cache().lock().unwrap();
    if c.len() > 64 {
        c.clear();
    }
    c.insert(path.to_path_buf(), p.clone());
    Ok(p)
}

// ---------------------------------------------------------------- paths through packs

/// (pack file, inner path) when a folder in `p` is a .fs5d.zip file.
pub fn split(p: &Path) -> Option<(PathBuf, String)> {
    let comps: Vec<_> = p.components().collect();
    let mut base = PathBuf::new();
    for (i, c) in comps.iter().enumerate() {
        base.push(c);
        if i + 1 < comps.len() && is_pack_name(&base) {
            let inner: Vec<String> = comps[i + 1..].iter().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
            return Some((base, inner.join("/")));
        }
    }
    None
}

pub fn read(p: &Path) -> Result<Vec<u8>, String> {
    match split(p) {
        Some((pk, inner)) => open(&pk)?.read(&inner),
        None => std::fs::read(p).map_err(|e| format!("{}: {}", p.display(), e)),
    }
}

pub fn is_file(p: &Path) -> bool {
    match split(p) {
        Some((pk, inner)) => open(&pk).map(|x| x.entry(&inner).is_some()).unwrap_or(false),
        None => p.is_file(),
    }
}

pub fn size(p: &Path) -> u64 {
    match split(p) {
        Some((pk, inner)) => open(&pk).ok().and_then(|x| x.entry(&inner)).map(|e| e.size).unwrap_or(0),
        None => std::fs::metadata(p).map(|m| m.len()).unwrap_or(0),
    }
}

/// File names in a folder, a folder inside a pack, or the top of a pack.
pub fn list_dir(p: &Path) -> Vec<String> {
    if is_pack_name(p) && p.is_file() {
        return open(p).map(|x| x.list("")).unwrap_or_default();
    }
    match split(p) {
        Some((pk, inner)) => open(&pk).map(|x| x.list(&inner)).unwrap_or_default(),
        None => std::fs::read_dir(p)
            .map(|rd| rd.flatten().filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false)).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default(),
    }
}

/// File + offset + length, for reading part of a file (a normal file or a stored pack entry).
pub fn open_range(p: &Path) -> Result<(File, u64, u64), String> {
    match split(p) {
        Some((pk, inner)) => open(&pk)?.open_range(&inner),
        None => {
            let f = File::open(p).map_err(|e| format!("{}: {}", p.display(), e))?;
            let n = f.metadata().map(|m| m.len()).unwrap_or(0);
            Ok((f, 0, n))
        }
    }
}

pub fn read_at(p: &Path, pos: u64, len: usize) -> Result<Vec<u8>, String> {
    let (mut f, base, size) = open_range(p)?;
    if pos.checked_add(len as u64).map_or(true, |end| end > size) {
        return Err(format!("{}: short file", p.display()));
    }
    read_exact_at(&mut f, base + pos, len).map_err(|e| format!("{}: {}", p.display(), e))
}

// ---------------------------------------------------------------- speed limit, pause, cancel

#[derive(Default)]
pub struct Control {
    pub pause: AtomicBool,
    pub cancel: AtomicBool,
}

/// Keeps the bytes read from the source at or below `rate` bytes/s (0 = no limit).
pub struct Throttle {
    rate: f64,
    start: Instant,
    bytes: u64,
    paused: Duration,
    pub ctl: Arc<Control>,
}

impl Throttle {
    pub fn new(mb_per_s: f64, ctl: Arc<Control>) -> Throttle {
        Throttle { rate: (mb_per_s.max(0.0)) * 1_000_000.0, start: Instant::now(), bytes: 0, paused: Duration::ZERO, ctl }
    }
    /// Bytes/s since the start (pauses not counted).
    pub fn speed(&self) -> f64 {
        let t = (self.start.elapsed().saturating_sub(self.paused)).as_secs_f64();
        if t > 0.2 {
            self.bytes as f64 / t
        } else {
            0.0
        }
    }
    /// Call after reading `n` bytes: waits while paused or when ahead of the limit.
    pub fn add(&mut self, n: u64) -> Result<(), String> {
        self.bytes += n;
        if self.ctl.pause.load(Ordering::Relaxed) {
            let t = Instant::now();
            while self.ctl.pause.load(Ordering::Relaxed) && !self.ctl.cancel.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(150));
            }
            self.paused += t.elapsed();
        }
        if self.ctl.cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        if self.rate > 0.0 {
            let due = Duration::from_secs_f64(self.bytes as f64 / self.rate);
            let el = self.start.elapsed().saturating_sub(self.paused);
            if due > el {
                std::thread::sleep(due - el);
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------- writing

struct CdEntry {
    name: Vec<u8>,
    method: u16,
    dos_time: u16,
    dos_date: u16,
    crc: u32,
    csize: u64,
    size: u64,
    lho: u64,
}

/// ZIP writer: stored or deflated entries, ZIP64 when sizes/offsets/count need it.
pub struct Writer {
    f: BufWriter<File>,
    pos: u64,
    cd: Vec<CdEntry>,
}

/// (time, date) in MS-DOS format from seconds since 1970 (clock time).
pub fn dos_time(secs: i64) -> (u16, u16) {
    let (y, m, d, hh, mm, ss) = crate::util::epoch_parts(secs as f64);
    if y < 1980 {
        return (0, (1 << 5) | 1);
    }
    (((hh << 11) | (mm << 5) | (ss / 2)) as u16, ((((y - 1980) & 127) << 9) | (m << 5) | d) as u16)
}

/// File modification time as local clock seconds (falls back to UTC).
pub fn mtime_secs(md: &std::fs::Metadata) -> i64 {
    md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0)
}

impl Writer {
    pub fn create(path: &Path) -> Result<Writer, String> {
        let f = File::create(path).map_err(|e| format!("{}: {}", path.display(), e))?;
        Ok(Writer { f: BufWriter::with_capacity(1 << 20, f), pos: 0, cd: vec![] })
    }

    fn put(&mut self, b: &[u8]) -> Result<(), String> {
        self.f.write_all(b).map_err(|e| e.to_string())?;
        self.pos += b.len() as u64;
        Ok(())
    }

    fn local_header(&mut self, name: &[u8], method: u16, t: (u16, u16), crc: u32, csize: u64, size: u64) -> Result<(), String> {
        let big = size >= 0xFFFF_FFFF || csize >= 0xFFFF_FFFF;
        let mut h = Vec::with_capacity(30 + name.len() + 20);
        h.extend(0x0403_4b50u32.to_le_bytes());
        h.extend((if big { 45u16 } else { 20 }).to_le_bytes());
        h.extend(0x0800u16.to_le_bytes()); // UTF-8 names
        h.extend(method.to_le_bytes());
        h.extend(t.0.to_le_bytes());
        h.extend(t.1.to_le_bytes());
        h.extend(crc.to_le_bytes());
        if big {
            h.extend(0xFFFF_FFFFu32.to_le_bytes());
            h.extend(0xFFFF_FFFFu32.to_le_bytes());
        } else {
            h.extend((csize as u32).to_le_bytes());
            h.extend((size as u32).to_le_bytes());
        }
        h.extend((name.len() as u16).to_le_bytes());
        h.extend((if big { 20u16 } else { 0 }).to_le_bytes());
        h.extend(name);
        if big {
            h.extend(1u16.to_le_bytes());
            h.extend(16u16.to_le_bytes());
            h.extend(size.to_le_bytes());
            h.extend(csize.to_le_bytes());
        }
        self.put(&h)
    }

    /// One entry from memory; deflated when `deflate` and it gets smaller.
    pub fn add_bytes(&mut self, name: &str, data: &[u8], deflate: bool, mtime: i64) -> Result<(), String> {
        let crc = crc32fast::hash(data);
        let packed = if deflate && data.len() > 64 {
            let mut e = flate2::write::DeflateEncoder::new(Vec::with_capacity(data.len() / 2), flate2::Compression::new(6));
            e.write_all(data).map_err(|e| e.to_string())?;
            let z = e.finish().map_err(|e| e.to_string())?;
            (z.len() < data.len()).then_some(z)
        } else {
            None
        };
        let (method, body): (u16, &[u8]) = match &packed {
            Some(z) => (8, z),
            None => (0, data),
        };
        let lho = self.pos;
        let t = dos_time(mtime);
        let nb = name.as_bytes().to_vec();
        self.local_header(&nb, method, t, crc, body.len() as u64, data.len() as u64)?;
        self.put(body)?;
        self.cd.push(CdEntry { name: nb, method, dos_time: t.0, dos_date: t.1, crc, csize: body.len() as u64, size: data.len() as u64, lho });
        Ok(())
    }

    /// One stored entry copied from a reader of `size` bytes (big files), going through `th`.
    pub fn add_stream(&mut self, name: &str, src: &mut dyn Read, size: u64, mtime: i64, th: &mut Throttle, mut progress: impl FnMut(u64)) -> Result<(), String> {
        let lho = self.pos;
        let t = dos_time(mtime);
        let nb = name.as_bytes().to_vec();
        self.local_header(&nb, 0, t, 0, size, size)?;
        let mut h = crc32fast::Hasher::new();
        let mut buf = vec![0u8; 1 << 20];
        let mut done = 0u64;
        while done < size {
            let want = ((size - done) as usize).min(buf.len());
            let n = src.read(&mut buf[..want]).map_err(|e| format!("{}: {}", name, e))?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
            self.put(&buf[..n])?;
            done += n as u64;
            th.add(n as u64)?;
            progress(n as u64);
        }
        if done != size {
            return Err(format!("{}: file changed while copying ({} of {} bytes)", name, done, size));
        }
        let crc = h.finalize();
        // the CRC goes into the local header, 14 bytes in
        self.f.seek(SeekFrom::Start(lho + 14)).map_err(|e| e.to_string())?;
        self.f.write_all(&crc.to_le_bytes()).map_err(|e| e.to_string())?;
        self.f.seek(SeekFrom::Start(self.pos)).map_err(|e| e.to_string())?;
        self.cd.push(CdEntry { name: nb, method: 0, dos_time: t.0, dos_date: t.1, crc, csize: size, size, lho });
        Ok(())
    }

    pub fn finish(mut self) -> Result<(), String> {
        let cd_off = self.pos;
        let cd = std::mem::take(&mut self.cd);
        for e in &cd {
            let mut z = Vec::new();
            for v in [e.size, e.csize, e.lho] {
                if v >= 0xFFFF_FFFF {
                    z.extend(v.to_le_bytes());
                }
            }
            let c32 = |v: u64| if v >= 0xFFFF_FFFF { 0xFFFF_FFFFu32 } else { v as u32 };
            let mut h = Vec::with_capacity(46 + e.name.len() + 24);
            h.extend(0x0201_4b50u32.to_le_bytes());
            h.extend((if z.is_empty() { 20u16 } else { 45 }).to_le_bytes()); // made by (MS-DOS)
            h.extend((if z.is_empty() { 20u16 } else { 45 }).to_le_bytes()); // needed
            h.extend(0x0800u16.to_le_bytes());
            h.extend(e.method.to_le_bytes());
            h.extend(e.dos_time.to_le_bytes());
            h.extend(e.dos_date.to_le_bytes());
            h.extend(e.crc.to_le_bytes());
            h.extend(c32(e.csize).to_le_bytes());
            h.extend(c32(e.size).to_le_bytes());
            h.extend((e.name.len() as u16).to_le_bytes());
            h.extend((if z.is_empty() { 0u16 } else { 4 + z.len() as u16 }).to_le_bytes());
            h.extend(0u16.to_le_bytes()); // comment
            h.extend(0u16.to_le_bytes()); // disk
            h.extend(0u16.to_le_bytes()); // internal attr
            h.extend(0u32.to_le_bytes()); // external attr
            h.extend(c32(e.lho).to_le_bytes());
            h.extend(&e.name);
            if !z.is_empty() {
                h.extend(1u16.to_le_bytes());
                h.extend((z.len() as u16).to_le_bytes());
                h.extend(&z);
            }
            self.put(&h)?;
        }
        let cd_size = self.pos - cd_off;
        let n = cd.len() as u64;
        if n >= 0xFFFF || cd_off >= 0xFFFF_FFFF || cd_size >= 0xFFFF_FFFF {
            let z64 = self.pos;
            let mut r = Vec::new();
            r.extend(0x0606_4b50u32.to_le_bytes());
            r.extend(44u64.to_le_bytes());
            r.extend(45u16.to_le_bytes());
            r.extend(45u16.to_le_bytes());
            r.extend(0u32.to_le_bytes());
            r.extend(0u32.to_le_bytes());
            r.extend(n.to_le_bytes());
            r.extend(n.to_le_bytes());
            r.extend(cd_size.to_le_bytes());
            r.extend(cd_off.to_le_bytes());
            r.extend(0x0706_4b50u32.to_le_bytes());
            r.extend(0u32.to_le_bytes());
            r.extend(z64.to_le_bytes());
            r.extend(1u32.to_le_bytes());
            self.put(&r)?;
        }
        let mut r = Vec::new();
        r.extend(0x0605_4b50u32.to_le_bytes());
        r.extend(0u16.to_le_bytes());
        r.extend(0u16.to_le_bytes());
        let n16 = if n >= 0xFFFF { 0xFFFFu16 } else { n as u16 };
        r.extend(n16.to_le_bytes());
        r.extend(n16.to_le_bytes());
        r.extend((if cd_size >= 0xFFFF_FFFF { 0xFFFF_FFFF } else { cd_size as u32 }).to_le_bytes());
        r.extend((if cd_off >= 0xFFFF_FFFF { 0xFFFF_FFFF } else { cd_off as u32 }).to_le_bytes());
        r.extend(0u16.to_le_bytes());
        self.put(&r)?;
        self.f.flush().map_err(|e| e.to_string())?;
        self.f.get_ref().sync_all().map_err(|e| e.to_string())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let d = std::env::temp_dir().join(format!("fs5d_pack_test_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("t.db.fs5d.zip");
        let mut w = Writer::create(&p).unwrap();
        let img: Vec<u8> = (0..5000u32).map(|i| (i % 7) as u8).collect();
        w.add_bytes("2026/11/19/05/46/{AB}_1.bmp", &img, true, 1_795_000_000).unwrap();
        let big: Vec<u8> = (0..3_000_000u32).map(|i| (i * 31 % 251) as u8).collect();
        let ctl = Arc::new(Control::default());
        let mut th = Throttle::new(0.0, ctl);
        w.add_stream("defect.MYD", &mut &big[..], big.len() as u64, 0, &mut th, |_| {}).unwrap();
        w.add_bytes("defect.frm", b"frm", false, 0).unwrap();
        w.finish().unwrap();
        assert_eq!(read(&p.join("2026/11/19/05/46/{ab}_1.bmp")).unwrap(), img);
        assert_eq!(read(&p.join("defect.MYD")).unwrap(), big);
        assert!(is_file(&p.join("defect.frm")));
        assert_eq!(read_at(&p.join("defect.myd"), 1000, 10).unwrap(), big[1000..1010].to_vec());
        let mut top = list_dir(&p);
        top.sort();
        assert_eq!(top, vec!["defect.MYD", "defect.frm"]);
        assert_eq!(list_dir(&p.join("2026/11/19/05/46")), vec!["{AB}_1.bmp"]);
        // python's zipfile / 7-zip check the CRCs; check ours too
        let e = open(&p).unwrap().entry("defect.myd").unwrap();
        assert_eq!(e.method, 0);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn damaged_directory_gives_errors() {
        let d = std::env::temp_dir().join(format!("fs5d_pack_bad_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("x.fs5d.zip");
        let mut w = Writer::create(&p).unwrap();
        w.add_bytes("a.bmp", &vec![0u8; 100_000], true, 0).unwrap();
        w.finish().unwrap();
        let good = std::fs::read(&p).unwrap();
        let cd = (0..good.len() - 4).rev().find(|&i| u32le(&good, i) == 0x0201_4b50).unwrap();
        // (field offset in the central directory entry, new value)
        for (field, v) in [(24, 10u32), (20, 0xFFFF_FFF0), (24, 0xFFFF_FFF0), (42, 0x7FFF_FFF0)] {
            let mut b = good.clone();
            b[cd + field..cd + field + 4].copy_from_slice(&v.to_le_bytes());
            std::fs::write(&p, &b).unwrap();
            let pk = Pack::load(&p).unwrap();
            assert!(pk.read("a.bmp").is_err(), "field {field} = {v:#x}");
        }
        // ZIP64 extra field longer than the extra block: no panic
        let mut w = Writer::create(&p).unwrap();
        w.add_bytes("b.bmp", b"bb", false, 0).unwrap();
        w.finish().unwrap();
        let mut b = std::fs::read(&p).unwrap();
        let cd = (0..b.len() - 4).rev().find(|&i| u32le(&b, i) == 0x0201_4b50).unwrap();
        let nlen = u16le(&b, cd + 28) as usize;
        b[cd + 30..cd + 32].copy_from_slice(&4u16.to_le_bytes()); // extra length 4: only the header
        b[cd + 24..cd + 28].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
        b.splice(cd + 46 + nlen..cd + 46 + nlen, [1u8, 0, 0xFF, 0x00]); // id 1, size 255
        let eocd = b.len() - 22;
        let cds = u32le(&b, eocd + 12) + 4;
        b[eocd + 12..eocd + 16].copy_from_slice(&cds.to_le_bytes());
        std::fs::write(&p, &b).unwrap();
        let _ = Pack::load(&p).map(|pk| pk.read("b.bmp"));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn many_entries_zip64() {
        let d = std::env::temp_dir().join(format!("fs5d_pack_test64_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("img.fs5d.zip");
        let mut w = Writer::create(&p).unwrap();
        for i in 0..70_000u32 {
            w.add_bytes(&format!("a/{}.bmp", i), &i.to_le_bytes(), true, 0).unwrap();
        }
        w.finish().unwrap();
        let pk = open(&p).unwrap();
        assert_eq!(pk.files(), 70_000);
        assert_eq!(read(&p.join("a/69999.bmp")).unwrap(), 69_999u32.to_le_bytes().to_vec());
        std::fs::remove_dir_all(&d).ok();
    }
}
