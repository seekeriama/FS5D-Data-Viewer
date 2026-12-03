//! On-disk cache of the image-folder indexes (file names -> folder), so a network folder with a million images
//! is not scanned again each time the app starts. One file per root in the user's cache folder
//! (%LOCALAPPDATA%\FS5D_Viewer\image_index on Windows). "Re-index" in Settings deletes and rebuilds it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 8] = b"FS5DIX01";

/// Content of one cache file.
#[derive(Debug, PartialEq)]
pub struct Cached {
    pub root: String,
    /// (size, mtime) of an image pack when it was indexed; (0, 0) for a folder
    pub stamp: (u64, u64),
    /// unix seconds when the index was built
    pub built: u64,
    pub files: u64,
    pub dirs: Vec<String>,
    pub guids: HashMap<[u8; 16], u32>,
    pub names: HashMap<String, u32>,
}

fn put_u32(b: &mut Vec<u8>, v: u32) {
    b.extend_from_slice(&v.to_le_bytes());
}
fn put_u64(b: &mut Vec<u8>, v: u64) {
    b.extend_from_slice(&v.to_le_bytes());
}
fn put_str(b: &mut Vec<u8>, s: &str) {
    put_u32(b, s.len() as u32);
    b.extend_from_slice(s.as_bytes());
}

pub fn encode(c: &Cached) -> Vec<u8> {
    let mut b = Vec::with_capacity(64 + c.guids.len() * 20 + c.names.len() * 48 + c.dirs.len() * 80);
    b.extend_from_slice(MAGIC);
    put_str(&mut b, &c.root);
    put_u64(&mut b, c.stamp.0);
    put_u64(&mut b, c.stamp.1);
    put_u64(&mut b, c.built);
    put_u64(&mut b, c.files);
    put_u32(&mut b, c.dirs.len() as u32);
    for d in &c.dirs {
        put_str(&mut b, d);
    }
    put_u32(&mut b, c.guids.len() as u32);
    for (g, v) in &c.guids {
        b.extend_from_slice(g);
        put_u32(&mut b, *v);
    }
    put_u32(&mut b, c.names.len() as u32);
    for (n, v) in &c.names {
        put_str(&mut b, n);
        put_u32(&mut b, *v);
    }
    b
}

struct Rd<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let e = self.p.checked_add(n)?;
        let s = self.b.get(self.p..e)?;
        self.p = e;
        Some(s)
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
    fn str(&mut self) -> Option<String> {
        let n = self.u32()? as usize;
        String::from_utf8(self.take(n)?.to_vec()).ok()
    }
    /// a count of records of at least `min` bytes each that can still fit in the file
    fn count(&mut self, min: usize) -> Option<usize> {
        let n = self.u32()? as usize;
        (n.checked_mul(min)? <= self.b.len() - self.p).then_some(n)
    }
}

/// None for a damaged or foreign file (never panics, no allocation beyond the file size).
pub fn decode(b: &[u8]) -> Option<Cached> {
    let mut r = Rd { b, p: 0 };
    if r.take(8)? != MAGIC {
        return None;
    }
    let root = r.str()?;
    let stamp = (r.u64()?, r.u64()?);
    let built = r.u64()?;
    let files = r.u64()?;
    let nd = r.count(4)?;
    let mut dirs = Vec::with_capacity(nd);
    for _ in 0..nd {
        dirs.push(r.str()?);
    }
    let ng = r.count(20)?;
    let mut guids = HashMap::with_capacity(ng);
    for _ in 0..ng {
        let g: [u8; 16] = r.take(16)?.try_into().ok()?;
        let v = r.u32()?;
        if (v / 2) as usize >= nd {
            return None;
        }
        guids.insert(g, v);
    }
    let nn = r.count(8)?;
    let mut names = HashMap::with_capacity(nn);
    for _ in 0..nn {
        let n = r.str()?;
        let v = r.u32()?;
        if v as usize >= nd {
            return None;
        }
        names.insert(n, v);
    }
    (r.p == b.len()).then_some(Cached { root, stamp, built, files, dirs, guids, names })
}

pub fn cache_dir() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("FS5D_Viewer"))
    } else {
        std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
            .map(|d| d.join("fs5d_viewer"))
    }?;
    Some(base.join("image_index"))
}

/// The root as stored and compared: Windows paths are not case-sensitive.
pub fn root_key(root: &Path) -> String {
    let s = root.to_string_lossy().trim_end_matches(['\\', '/']).to_string();
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s
    }
}

/// File name of a root's cache: FNV-1a 64 of its key.
pub fn file_name(key: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in key.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{:016x}.idx", h)
}

pub fn path_for(root: &Path) -> Option<PathBuf> {
    Some(cache_dir()?.join(file_name(&root_key(root))))
}

pub fn load(root: &Path) -> Option<Cached> {
    let b = std::fs::read(path_for(root)?).ok()?;
    decode(&b).filter(|c| c.root == root_key(root))
}

/// Written to a temporary file first, so a crash never leaves half a cache.
pub fn save(c: &Cached) -> Result<(), String> {
    let dir = cache_dir().ok_or("no cache folder")?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let p = dir.join(file_name(&c.root));
    let tmp = p.with_extension("tmp");
    std::fs::write(&tmp, encode(c)).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
}

pub fn remove(root: &Path) {
    if let Some(p) = path_for(root) {
        let _ = std::fs::remove_file(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Cached {
        let mut guids = HashMap::new();
        guids.insert([7u8; 16], 3);
        guids.insert([9u8; 16], 0);
        let mut names = HashMap::new();
        names.insert("a_1.bmp".to_string(), 1);
        Cached {
            root: r"\\10.126.16.110\hdd_e\defectimages\2026\11\17".into(),
            stamp: (0, 0),
            built: 1_796_000_000,
            files: 3,
            dirs: vec![r"\\x\a".into(), r"\\x\b".into()],
            guids,
            names,
        }
    }

    #[test]
    fn round_trip() {
        let c = sample();
        assert_eq!(decode(&encode(&c)), Some(c));
    }

    #[test]
    fn damaged_files_are_rejected() {
        let b = encode(&sample());
        for n in 0..b.len() {
            assert!(decode(&b[..n]).is_none(), "cut at {}", n);
        }
        let mut x = b.clone();
        x.push(0);
        assert!(decode(&x).is_none(), "trailing byte");
        let mut x = b.clone();
        x[0] = b'X';
        assert!(decode(&x).is_none(), "magic");
        // a huge count must not allocate: dirs count right after the header fields
        let mut x = b.clone();
        let p = 8 + 4 + sample().root.len() + 32;
        x[p..p + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode(&x).is_none(), "huge count");
    }

    #[test]
    fn folder_index_out_of_range_is_rejected() {
        let mut c = sample();
        c.guids.insert([1u8; 16], 4 * 2);
        assert!(decode(&encode(&c)).is_none());
    }

    #[test]
    fn key_and_name() {
        assert_eq!(file_name("abc"), file_name("abc"));
        assert_ne!(file_name("abc"), file_name("abd"));
        assert!(file_name("abc").ends_with(".idx"));
        assert_eq!(root_key(Path::new("/a/b/")), if cfg!(windows) { "/a/b" } else { "/a/b" });
    }
}
