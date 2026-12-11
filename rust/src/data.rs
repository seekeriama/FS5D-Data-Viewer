//! One FS5D period folder (fs5d_YYYYMMDD_HHMM): tables, the columnar defect list for the map,
//! ribbon edges and knives, row indexes, and defect images on disk.

use crate::defectbin::{self, FeatureBlock, Gray};
use crate::myisam::{list_tables, Table, Value};
use crate::util::{dt_to_epoch, find_guid, guid_key};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// A period folder, or a database pack file (.fs5d.zip with defect.frm inside).
pub fn is_period_dir(p: &Path) -> bool {
    if crate::pack::is_pack_name(p) {
        return p.is_file() && crate::pack::is_file(&p.join("defect.frm"));
    }
    p.join("defect.frm").is_file()
}

/// Period folders inside root (root itself, its children ... down to `depth` levels), for the period drop-down.
/// A folder named `fs5d_*` or a `*.db.fs5d.zip` file counts as
/// a period by its name alone (no defect.frm check, no zip opened). On a network share every check is a round
/// trip, and a parent folder can hold hundreds of periods; the folder is checked when it is opened.
pub fn scan_periods_by_name(root: &Path, depth: usize) -> Vec<PathBuf> {
    if looks_like_period(root) || is_period_dir(root) {
        return vec![root.to_path_buf()];
    }
    let mut out = Vec::new();
    fn walk(d: &Path, left: usize, out: &mut Vec<PathBuf>) {
        // file types come with the directory listing (no extra request per entry on Windows)
        let mut ents: Vec<(PathBuf, bool)> = match std::fs::read_dir(d) {
            Ok(rd) => rd.filter_map(|e| e.ok()).map(|e| (e.path(), e.file_type().map(|t| t.is_dir()).unwrap_or(false))).collect(),
            Err(_) => return,
        };
        ents.sort_by_key(|(p, _)| p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default());
        for (e, is_dir) in ents {
            if looks_like_period(&e) && (is_dir || crate::pack::is_db_pack_name(&e)) {
                out.push(e);
            } else if is_dir && e.file_name().map(|n| n.to_string_lossy().to_lowercase() != "defectimages").unwrap_or(true) {
                // a folder with another name: one check, then look inside
                if is_period_dir(&e) {
                    out.push(e);
                } else if left > 1 {
                    walk(&e, left - 1, out);
                }
            }
        }
    }
    walk(root, depth, &mut out);
    out
}

/// A period by its name: folder `fs5d_...` or database pack `*.db.fs5d.zip`.
pub fn looks_like_period(p: &Path) -> bool {
    let n = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    crate::pack::is_db_pack_name(p) || (n.starts_with("fs5d_") && !n.ends_with(".zip"))
}

pub fn inside(path: &Path, root: &Path) -> bool {
    let a = norm(path);
    let b = norm(root);
    a == b || a.starts_with(&(b.trim_end_matches(['\\', '/']).to_string() + std::path::MAIN_SEPARATOR_STR))
}

pub fn norm(p: &Path) -> String {
    let s = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf()).to_string_lossy().into_owned();
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s
    }
}

/// Columnar defect list for the map (about 30 bytes per defect).
pub struct Defects {
    pub n: usize,
    pub id: Vec<i32>,
    /// seconds from t0
    pub t: Vec<f32>,
    pub cw: Vec<f32>,
    /// metres from the first defect
    pub dw: Vec<f32>,
    pub w: Vec<f32>,
    pub l: Vec<f32>,
    pub area: Vec<f32>,
    pub ty: Vec<u16>,
    pub cls: Vec<u8>,
    /// camera & 255 (255 = camera -1)
    pub cam: Vec<u8>,
    pub types: Vec<String>,
    pub t0: f64,
    pub dw0_mm: f64,
    pub tmax: f32,
    pub ymax: f32,
    pub xmin: f32,
    pub xmax: f32,
    pub order_time: Vec<u32>,
    pub order_dist: Vec<u32>,
    pub type_count: Vec<usize>,
}

/// webposition row: [DW m, gross L, gross R, net L, net R], time s (from t0)
pub struct EdgeRow {
    pub dw: f32,
    pub t: Option<f32>,
    pub e: [f32; 4],
}
pub struct LenCut {
    pub dw: f32,
    pub t: Option<f32>,
    pub left: Option<f32>,
    pub right: Option<f32>,
    pub inner: Vec<f32>,
}
pub struct CrossCut {
    pub dw: f32,
    pub t: Option<f32>,
    pub value: f64,
    pub time: String,
}

pub struct Knives {
    pub edges: Vec<EdgeRow>,
    pub len: Vec<LenCut>,
    pub cross: Vec<CrossCut>,
    /// plate code per defect row (see plate.rs); empty when there are no defects
    pub plate: Vec<u32>,
}

impl Knives {
    /// (dw, knife positions left .. inner .. right) per length-cut row
    pub fn len_rows(&self) -> Vec<(f32, Vec<f32>)> {
        self.len
            .iter()
            .map(|r| {
                let mut p: Vec<f32> = r.left.into_iter().collect();
                p.extend(r.inner.iter().copied());
                p.extend(r.right);
                (r.dw, p)
            })
            .collect()
    }

    /// Plate geometry for positions inside the plates (Down, Cross Seq / ERS).
    pub fn geometry(&self) -> crate::plate::Geometry {
        let cross: Vec<f32> = self.cross.iter().map(|c| c.dw).collect();
        crate::plate::Geometry::new(&cross, &self.len_rows())
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum LoadState {
    #[default]
    Idle,
    Loading,
    Ready,
    Error,
}

#[derive(Clone)]
pub struct TableInfo {
    pub name: String,
    pub rows: u64,
    pub deleted: u64,
    pub dynamic: bool,
    pub size: u64,
    pub columns: usize,
    pub error: Option<String>,
}

/// DefectId -> rows, sorted pairs (8 bytes per row).
pub struct RowIndex(Vec<(i64, u32)>);
impl RowIndex {
    pub fn get(&self, v: i64) -> Vec<usize> {
        let a = self.0.partition_point(|x| x.0 < v);
        self.0[a..].iter().take_while(|x| x.0 == v).map(|x| x.1 as usize).collect()
    }
}

/// Open .MYD readers of a period, one per table, kept by one thread while it reads many defects. Opening the file
/// and reading a fresh 64 KB window for every defect costs several network round trips when the period is on a
/// share; a kept reader opens each table once and serves neighbouring rows from the window it already holds.
#[derive(Default)]
pub struct Readers(HashMap<String, crate::myisam::DataFile>);

impl Readers {
    fn get(&mut self, t: &Table) -> Result<&mut crate::myisam::DataFile, String> {
        if !self.0.contains_key(&t.name) {
            self.0.insert(t.name.clone(), t.reader()?);
        }
        self.0.get_mut(&t.name).ok_or_else(|| "reader".to_string())
    }
}

pub struct Period {
    pub folder: PathBuf,
    pub name: String,
    tables: Mutex<HashMap<String, Arc<Table>>>,
    pub table_names: Vec<String>,
    pub progress: AtomicU32,
    pub state: Mutex<(LoadState, Option<String>)>,
    pub defects: OnceLock<Arc<Defects>>,
    pub knives: OnceLock<Arc<Knives>>,
    indexes: Mutex<HashMap<String, Arc<OnceLock<Option<Arc<RowIndex>>>>>>,
    uuid_rows: OnceLock<HashMap<[u8; 16], u32>>,
}

impl Period {
    pub fn open(folder: &Path) -> Result<Arc<Period>, String> {
        if !is_period_dir(folder) {
            return Err(format!("Không phải thư mục dữ liệu FS5D / not an FS5D data folder: {}", folder.display()));
        }
        let folder = std::path::absolute(folder).unwrap_or_else(|_| folder.to_path_buf());
        Ok(Arc::new(Period {
            name: if crate::pack::is_pack_name(&folder) {
                crate::pack::stem(&folder)
            } else {
                folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
            },
            table_names: list_tables(&folder),
            folder,
            tables: Mutex::new(HashMap::new()),
            progress: AtomicU32::new(0),
            state: Mutex::new((LoadState::Idle, None)),
            defects: OnceLock::new(),
            knives: OnceLock::new(),
            indexes: Mutex::new(HashMap::new()),
            uuid_rows: OnceLock::new(),
        }))
    }

    pub fn table(&self, name: &str) -> Result<Arc<Table>, String> {
        let mut m = self.tables.lock().unwrap();
        if let Some(t) = m.get(name) {
            return Ok(t.clone());
        }
        if !self.table_names.iter().any(|n| n == name) {
            return Err(format!("Không có bảng / no table: {}", name));
        }
        let t = Arc::new(Table::open(&self.folder, name)?);
        m.insert(name.to_string(), t.clone());
        Ok(t)
    }

    pub fn has_table(&self, name: &str) -> bool {
        self.table_names.iter().any(|n| n == name)
    }

    pub fn summary(&self) -> Vec<TableInfo> {
        self.table_names
            .iter()
            .map(|n| match self.table(n) {
                Ok(t) => TableInfo {
                    name: n.clone(),
                    rows: t.n_rows(),
                    deleted: t.myi.deleted,
                    dynamic: t.dynamic,
                    size: t.myd_size,
                    columns: t.columns.len(),
                    error: None,
                },
                Err(e) => TableInfo { name: n.clone(), rows: 0, deleted: 0, dynamic: false, size: 0, columns: 0, error: Some(e) },
            })
            .collect()
    }

    pub fn load_state(&self) -> (LoadState, Option<String>) {
        self.state.lock().unwrap().clone()
    }

    /// Start reading the defect table (and the knives) in the background.
    pub fn start_load(self: &Arc<Self>, repaint: impl Fn() + Send + 'static) {
        {
            let mut st = self.state.lock().unwrap();
            if st.0 != LoadState::Idle {
                return;
            }
            st.0 = LoadState::Loading;
        }
        let me = self.clone();
        std::thread::spawn(move || {
            let r = me.load_defects();
            match r {
                Ok(d) => {
                    let _ = me.defects.set(Arc::new(d));
                    let k = me.load_knives();
                    let _ = me.knives.set(Arc::new(k));
                    *me.state.lock().unwrap() = (LoadState::Ready, None);
                }
                Err(e) => *me.state.lock().unwrap() = (LoadState::Error, Some(e)),
            }
            repaint();
            // indexes for the detail panel, built while the user looks at the map
            if me.has_table("defectimage") {
                me.index("defectimage", "DefectId");
            }
            repaint();
        });
    }

    fn load_defects(&self) -> Result<Defects, String> {
        let t = self.table("defect")?;
        let names = [
            "DefectId", "Time", "TypeName", "ClassName", "MechanicalCenterCW", "MechanicalCenterDW", "UserSizeWidth", "UserSizeLength",
            "MechanicalArea", "Camera",
        ];
        let ix: Vec<Option<usize>> = names.iter().map(|n| t.col_index(n)).collect();
        let present: Vec<usize> = ix.iter().filter_map(|x| *x).collect();
        let pos: Vec<Option<usize>> = ix.iter().map(|x| x.and_then(|c| present.iter().position(|&p| p == c))).collect();
        let n = t.row_count();
        let mut rd = t.scan_reader()?;
        let mut d = Defects {
            n,
            id: Vec::with_capacity(n),
            t: Vec::with_capacity(n),
            cw: Vec::with_capacity(n),
            dw: Vec::with_capacity(n),
            w: Vec::with_capacity(n),
            l: Vec::with_capacity(n),
            area: Vec::with_capacity(n),
            ty: Vec::with_capacity(n),
            cls: Vec::with_capacity(n),
            cam: Vec::with_capacity(n),
            types: vec![],
            t0: 0.0,
            dw0_mm: 0.0,
            tmax: 0.0,
            ymax: 0.0,
            xmin: 0.0,
            xmax: 0.0,
            order_time: vec![],
            order_dist: vec![],
            type_count: vec![],
        };
        let mut tt: Vec<f64> = Vec::with_capacity(n);
        let mut dw: Vec<f64> = Vec::with_capacity(n);
        let mut types: HashMap<String, u16> = HashMap::new();
        let mut classes: HashMap<String, u8> = HashMap::new();
        for i in 0..n {
            let r = t.row(&mut rd, i, false, Some(&present))?;
            let g = |k: usize| pos[k].map(|p| &r[p]).unwrap_or(&Value::Null);
            d.id.push(g(0).as_i64().unwrap_or(0) as i32);
            tt.push(dt_to_epoch(g(1).as_str()));
            let tn = g(2).as_str().to_string();
            let k = match types.get(&tn) {
                Some(&k) => k,
                None => {
                    let k = d.types.len() as u16;
                    d.types.push(tn.clone());
                    types.insert(tn, k);
                    k
                }
            };
            d.ty.push(k);
            let c = g(3).as_str().trim().to_string();
            let cv: i64 = match c.parse::<i64>() {
                Ok(v) => v,
                Err(_) => {
                    let l = classes.len();
                    *classes.entry(c).or_insert((200 + l).min(255) as u8) as i64
                }
            };
            d.cls.push(cv.clamp(0, 255) as u8);
            d.cw.push(g(4).as_f64().unwrap_or(0.0) as f32);
            dw.push(g(5).as_f64().unwrap_or(0.0));
            d.w.push(g(6).as_f64().unwrap_or(0.0) as f32);
            d.l.push(g(7).as_f64().unwrap_or(0.0) as f32);
            d.area.push(g(8).as_f64().unwrap_or(0.0) as f32);
            d.cam.push((g(9).as_i64().unwrap_or(0) & 255) as u8);
            if i % 20000 == 0 {
                self.progress.store(((i as f64 / n.max(1) as f64) * 1000.0) as u32, Ordering::Relaxed);
            }
        }
        drop(rd);
        let t0 = tt.iter().copied().filter(|&x| x > 0.0).fold(f64::INFINITY, f64::min);
        d.t0 = if t0.is_finite() { t0 } else { 0.0 };
        d.dw0_mm = dw.iter().copied().fold(f64::INFINITY, f64::min);
        if !d.dw0_mm.is_finite() {
            d.dw0_mm = 0.0;
        }
        d.t = tt.iter().map(|&x| if x > 0.0 { (x - d.t0) as f32 } else { 0.0 }).collect();
        d.dw = dw.iter().map(|&x| ((x - d.dw0_mm) / 1000.0) as f32).collect();
        drop(tt);
        drop(dw);
        d.tmax = d.t.iter().copied().fold(0.0, f32::max);
        d.ymax = d.dw.iter().copied().fold(0.0, f32::max);
        d.xmin = d.cw.iter().copied().fold(1e9, f32::min);
        d.xmax = d.cw.iter().copied().fold(-1e9, f32::max);
        let mut o: Vec<u32> = (0..n as u32).collect();
        o.sort_by(|&a, &b| d.t[a as usize].total_cmp(&d.t[b as usize]));
        d.order_time = o;
        let mut o: Vec<u32> = (0..n as u32).collect();
        o.sort_by(|&a, &b| d.dw[a as usize].total_cmp(&d.dw[b as usize]));
        d.order_dist = o;
        d.type_count = vec![0; d.types.len()];
        for &k in &d.ty {
            d.type_count[k as usize] += 1;
        }
        self.progress.store(1000, Ordering::Relaxed);
        Ok(d)
    }

    fn load_knives(&self) -> Knives {
        let d = self.defects.get().cloned();
        let (t0, dw0) = d.as_ref().map(|d| (d.t0, d.dw0_mm)).unwrap_or((0.0, 0.0));
        let tr = |s: &str| {
            let e = dt_to_epoch(s);
            if e > 0.0 {
                Some((e - t0) as f32)
            } else {
                None
            }
        };
        let dm = |y: f64| ((y - dw0) / 1000.0) as f32;
        let mut k = Knives { edges: vec![], len: vec![], cross: vec![], plate: vec![] };
        if let Ok(t) = self.table("webposition") {
            let names = ["PosYStart", "GrosEdgeLeft", "GrosEdgeRight", "NetEdgeLeft", "NetEdgeRight", "CutLeft", "CutRight", "Time", "CutInner"];
            let ix: Vec<Option<usize>> = names.iter().map(|n| t.col_index(n)).collect();
            let present: Vec<usize> = ix.iter().filter_map(|x| *x).collect();
            let pos: Vec<Option<usize>> = ix.iter().map(|x| x.and_then(|c| present.iter().position(|&p| p == c))).collect();
            if let Ok(mut rd) = t.scan_reader() {
                for i in 0..t.row_count() {
                    let Ok(r) = t.row(&mut rd, i, true, Some(&present)) else { continue };
                    let g = |k: usize| pos[k].map(|p| &r[p]).unwrap_or(&Value::Null);
                    let y = dm(g(0).as_f64().unwrap_or(0.0));
                    let tm = tr(g(7).as_str());
                    let f = |k: usize| g(k).as_f64().unwrap_or(0.0) as f32;
                    if y >= -1.0 {
                        k.edges.push(EdgeRow { dw: y, t: tm, e: [f(1), f(2), f(3), f(4)] });
                        let ci = g(8).bytes();
                        let inner = ci.chunks_exact(8).map(|c| f64::from_le_bytes(c.try_into().unwrap()) as f32).collect();
                        let o = |k: usize| g(k).as_f64().map(|v| v as f32);
                        k.len.push(LenCut { dw: y, t: tm, left: o(5), right: o(6), inner });
                    }
                }
            }
        }
        if let Ok(t) = self.table("webevent") {
            let names = ["EventType", "PosY", "Time", "Value"];
            if let Some(ix) = names.iter().map(|n| t.col_index(n)).collect::<Option<Vec<_>>>() {
                if let Ok(mut rd) = t.scan_reader() {
                    for i in 0..t.row_count() {
                        let Ok(r) = t.row(&mut rd, i, false, Some(&ix)) else { continue };
                        if r[0].as_i64() == Some(11) {
                            let y = dm(r[1].as_f64().unwrap_or(0.0));
                            if y >= -1.0 {
                                k.cross.push(CrossCut { dw: y, t: tr(r[2].as_str()), value: r[3].as_f64().unwrap_or(0.0), time: r[2].as_str().to_string() });
                            }
                        }
                    }
                }
            }
        }
        k.edges.sort_by(|a, b| a.dw.total_cmp(&b.dw));
        k.len.sort_by(|a, b| a.dw.total_cmp(&b.dw));
        k.cross.sort_by(|a, b| a.dw.total_cmp(&b.dw));
        if let Some(d) = &d {
            let cross: Vec<f32> = k.cross.iter().map(|c| c.dw).collect();
            k.plate = crate::plate::assign(&d.cw, &d.dw, &cross, &k.len_rows());
        }
        k
    }

    /// value of `column` -> rows of `table` (built once, in memory). Blocks while another thread builds it.
    pub fn index(&self, table: &str, column: &str) -> Option<Arc<RowIndex>> {
        let key = format!("{}.{}", table, column);
        let cell = self.indexes.lock().unwrap().entry(key).or_insert_with(|| Arc::new(OnceLock::new())).clone();
        cell.get_or_init(|| {
            let t = self.table(table).ok()?;
            let ci = t.col_index(column)?;
            let mut rd = t.scan_reader().ok()?;
            let n = t.row_count();
            let mut v: Vec<(i64, u32)> = Vec::with_capacity(n);
            let numeric = t.columns[ci].is_numeric();
            for i in 0..n {
                let r = if numeric { t.row_prefix(&mut rd, i, &[ci]) } else { t.row(&mut rd, i, false, Some(&[ci])) };
                if let Ok(r) = r {
                    if let Some(x) = r[0].as_i64() {
                        v.push((x, i as u32));
                    }
                }
            }
            v.sort_unstable();
            v.shrink_to_fit();
            Some(Arc::new(RowIndex(v)))
        })
        .clone()
    }

    pub fn index_ready(&self, table: &str, column: &str) -> bool {
        let key = format!("{}.{}", table, column);
        self.indexes.lock().unwrap().get(&key).map(|c| c.get().is_some()).unwrap_or(false)
    }

    /// Row of the defect table with this UUID.
    pub fn row_by_uuid(&self, g: &str) -> Option<usize> {
        let m = self.uuid_rows.get_or_init(|| {
            let mut m = HashMap::new();
            if let Ok(t) = self.table("defect") {
                if let (Some(ci), Ok(mut rd)) = (t.col_index("UUID"), t.scan_reader()) {
                    for i in 0..t.row_count() {
                        if let Ok(r) = t.row(&mut rd, i, false, Some(&[ci])) {
                            if let Some(k) = guid_key(r[0].as_str()) {
                                m.insert(k, i as u32);
                            }
                        }
                    }
                }
            }
            m
        });
        guid_key(g).and_then(|k| m.get(&k)).map(|&r| r as usize)
    }

    /// Every column of one row: (name, value).
    pub fn row_dict(&self, table: &str, row: usize, blob_bytes: bool) -> Result<Vec<(String, Value)>, String> {
        self.row_dict_in(&mut Readers::default(), table, row, blob_bytes)
    }

    /// `row_dict` with readers kept by the caller.
    pub fn row_dict_in(&self, rds: &mut Readers, table: &str, row: usize, blob_bytes: bool) -> Result<Vec<(String, Value)>, String> {
        let t = self.table(table)?;
        let r = t.row(rds.get(&t)?, row, blob_bytes, None)?;
        Ok(t.columns.iter().map(|c| c.name.clone()).zip(r).collect())
    }

    pub fn defect_key(&self, row: usize) -> (String, i64) {
        self.defect_key_in(&mut Readers::default(), row)
    }

    /// `defect_key` with readers kept by the caller.
    pub fn defect_key_in(&self, rds: &mut Readers, row: usize) -> (String, i64) {
        let Ok(t) = self.table("defect") else { return (String::new(), 0) };
        let (Some(a), Some(b)) = (t.col_index("UUID"), t.col_index("DefectId")) else { return (String::new(), 0) };
        let Ok(rd) = rds.get(&t) else { return (String::new(), 0) };
        match t.row(rd, row, false, Some(&[a, b])) {
            Ok(r) => (r[0].as_str().to_uppercase(), r[1].as_i64().unwrap_or(0)),
            Err(_) => (String::new(), 0),
        }
    }

    /// The defectimage rows of a defect, with readers kept by the caller.
    pub fn defect_image_rows_in(&self, rds: &mut Readers, did: i64) -> Vec<Vec<(String, Value)>> {
        let Some(ix) = self.index("defectimage", "DefectId") else { return vec![] };
        ix.get(did).into_iter().filter_map(|j| self.row_dict_in(rds, "defectimage", j, false).ok()).collect()
    }

    /// Feature blocks of a defect (defectdata.FeatureSetData) + the F0..F19 columns.
    pub fn features(&self, did: i64) -> (Vec<FeatureBlock>, Vec<Vec<(String, f64)>>) {
        let mut blocks = vec![];
        let mut fcols = vec![];
        let Some(ix) = self.index("defectdata", "DefectId") else { return (blocks, fcols) };
        for j in ix.get(did) {
            let Ok(r) = self.row_dict("defectdata", j, true) else { continue };
            for (k, v) in &r {
                if k == "FeatureSetData" {
                    match defectbin::parse_featureset(v.bytes()) {
                        Some(fb) => blocks.push(fb),
                        None if !v.bytes().is_empty() => {
                            blocks.push(FeatureBlock { name: format!("(không đọc được / unreadable, {} bytes)", v.bytes().len()), ..Default::default() })
                        }
                        None => {}
                    }
                }
            }
            fcols.push(
                r.iter()
                    .filter(|(k, _)| k.starts_with('F') && k.len() > 1 && k[1..].bytes().all(|c| c.is_ascii_digit()))
                    .map(|(k, v)| (k.clone(), v.as_f64().unwrap_or(0.0)))
                    .collect(),
            );
        }
        (blocks, fcols)
    }
}

// ---------------------------------------------------------------- defect images on disk

/// file names of one image root: GUID (16 bytes) -> folder (+1 if .bin); other names -> folder.
pub struct NameIndex {
    pub dirs: Vec<PathBuf>,
    guids: HashMap<[u8; 16], u32>,
    names: HashMap<String, u32>,
    pub files: usize,
    /// unix seconds when the folder was scanned
    pub built: u64,
    /// read from the on-disk cache (not scanned in this session)
    pub cached: bool,
}

impl NameIndex {
    fn empty() -> NameIndex {
        NameIndex { dirs: vec![], guids: HashMap::new(), names: HashMap::new(), files: 0, built: now_secs(), cached: false }
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// (size, mtime) of an image pack, so a rewritten pack is indexed again; (0, 0) for a folder.
fn pack_stamp(root: &Path) -> (u64, u64) {
    if !crate::pack::is_pack_name(root) {
        return (0, 0);
    }
    std::fs::metadata(root)
        .map(|m| (m.len(), m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0)))
        .unwrap_or((0, 0))
}

/// The index of a root from the on-disk cache, else scanned (and cached when it found files).
fn cached_name_index(root: &Path) -> NameIndex {
    let stamp = pack_stamp(root);
    if let Some(c) = crate::idxcache::load(root).filter(|c| c.stamp == stamp) {
        return NameIndex {
            dirs: c.dirs.into_iter().map(PathBuf::from).collect(),
            guids: c.guids,
            names: c.names,
            files: c.files as usize,
            built: c.built,
            cached: true,
        };
    }
    let idx = build_name_index(root);
    // an unreachable share gives 0 files: not cached, so it is scanned again next time
    if idx.files > 0 {
        if let Some(dirs) = idx.dirs.iter().map(|d| d.to_str().map(str::to_string)).collect::<Option<Vec<_>>>() {
            let c = crate::idxcache::Cached {
                root: crate::idxcache::root_key(root),
                stamp,
                built: idx.built,
                files: idx.files as u64,
                dirs,
                guids: idx.guids.clone(),
                names: idx.names.clone(),
            };
            let _ = crate::idxcache::save(&c);
        }
    }
    idx
}

fn add_name(idx: &mut NameIndex, k: u32, name: String) {
    idx.files += 1;
    match find_guid(&name).and_then(guid_key) {
        Some(g) => {
            let isbin = name.ends_with(".bin");
            if isbin || !idx.guids.contains_key(&g) {
                idx.guids.insert(g, k * 2 + isbin as u32);
            }
        }
        None => {
            idx.names.entry(name).or_insert(k);
        }
    }
}

/// Index of an image pack: its folders are paths through the pack file.
fn pack_name_index(root: &Path) -> NameIndex {
    let mut idx = NameIndex::empty();
    let Ok(pk) = crate::pack::open(root) else { return idx };
    let dirs: Vec<String> = pk.dir_names().cloned().collect();
    for d in dirs {
        let k = idx.dirs.len() as u32;
        idx.dirs.push(if d.is_empty() { root.to_path_buf() } else { root.join(&d) });
        for f in pk.list(&d) {
            add_name(&mut idx, k, f.to_lowercase());
        }
    }
    idx.guids.shrink_to_fit();
    idx.names.shrink_to_fit();
    idx
}

fn build_name_index(root: &Path) -> NameIndex {
    if crate::pack::is_pack_name(root) {
        return pack_name_index(root);
    }
    let mut idx = NameIndex::empty();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        let mut di: Option<u32> = None;
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                stack.push(e.path());
                continue;
            }
            let name = e.file_name().to_string_lossy().to_lowercase();
            let k = *di.get_or_insert_with(|| {
                idx.dirs.push(d.clone());
                (idx.dirs.len() - 1) as u32
            });
            add_name(&mut idx, k, name);
        }
    }
    idx.guids.shrink_to_fit();
    idx.names.shrink_to_fit();
    idx
}

pub struct Images {
    /// root -> None while it is being scanned
    roots: Mutex<HashMap<PathBuf, Option<Arc<NameIndex>>>>,
    dir_cache: Mutex<Vec<(PathBuf, Vec<String>)>>,
}

impl Images {
    pub fn new() -> Images {
        Images { roots: Mutex::new(HashMap::new()), dir_cache: Mutex::new(vec![]) }
    }

    /// Start (or reuse) the background scan of a root.
    pub fn ensure(self: &Arc<Self>, root: &Path, repaint: Arc<dyn Fn() + Send + Sync>) -> Option<Arc<NameIndex>> {
        let mut m = self.roots.lock().unwrap();
        if let Some(v) = m.get(root) {
            return v.clone();
        }
        m.insert(root.to_path_buf(), None);
        let me = self.clone();
        let r = root.to_path_buf();
        std::thread::spawn(move || {
            let idx = Arc::new(cached_name_index(&r));
            me.roots.lock().unwrap().insert(r, Some(idx));
            repaint();
        });
        None
    }

    /// "Re-index": drop the index and its on-disk cache, so the folder is scanned again.
    pub fn forget(&self, root: &Path) {
        let mut m = self.roots.lock().unwrap();
        if let Some(Some(_)) = m.get(root) {
            m.remove(root);
            crate::idxcache::remove(root);
        }
        self.dir_cache.lock().unwrap().clear();
    }

    /// Free the memory of all indexes (they come back from the on-disk cache when needed).
    pub fn clear(&self) {
        let mut m = self.roots.lock().unwrap();
        m.retain(|_, v| v.is_none());
        self.dir_cache.lock().unwrap().clear();
    }

    /// Keep the indexes of these roots, drop the others: saving the folder list only indexes new folders.
    pub fn retain(&self, roots: &[PathBuf]) {
        let mut m = self.roots.lock().unwrap();
        m.retain(|k, v| v.is_none() || roots.contains(k));
        self.dir_cache.lock().unwrap().clear();
    }

    /// Drop the image-pack indexes (after packs were written); folder indexes stay.
    pub fn forget_packs(&self) {
        let mut m = self.roots.lock().unwrap();
        m.retain(|k, v| v.is_none() || !crate::pack::is_pack_name(k));
        self.dir_cache.lock().unwrap().clear();
    }

    /// None: not indexed; Some(None): indexing; Some(Some((files, built unix secs, from the disk cache))).
    pub fn status(&self, root: &Path) -> Option<Option<(usize, u64, bool)>> {
        self.roots.lock().unwrap().get(root).map(|v| v.as_ref().map(|i| (i.files, i.built, i.cached)))
    }

    pub fn building(&self, roots: &[PathBuf]) -> bool {
        let m = self.roots.lock().unwrap();
        roots.iter().any(|r| matches!(m.get(r), Some(None)))
    }

    /// The listing of a folder when it is already in the cache (no file system call).
    fn cached_list(&self, d: &Path) -> Option<Vec<String>> {
        self.dir_cache.lock().unwrap().iter().find(|(p, _)| p == d).map(|(_, v)| v.clone())
    }

    /// Can there be a .bin file of this defect? False only when every root is indexed and none has a .bin with
    /// this GUID (then its folder need not be listed).
    pub fn maybe_bin(self: &Arc<Self>, g: &str, roots: &[PathBuf], repaint: &Arc<dyn Fn() + Send + Sync>) -> bool {
        let Some(key) = guid_key(g) else { return false };
        roots.iter().any(|r| match self.ensure(r, repaint.clone()) {
            Some(idx) => idx.guids.get(&key).map(|v| v % 2 == 1).unwrap_or(false),
            None => true,
        })
    }

    fn list_dir(&self, d: &Path) -> Vec<String> {
        {
            let c = self.dir_cache.lock().unwrap();
            if let Some((_, v)) = c.iter().find(|(p, _)| p == d) {
                return v.clone();
            }
        }
        let v: Vec<String> = crate::pack::list_dir(d);
        let mut c = self.dir_cache.lock().unwrap();
        c.push((d.to_path_buf(), v.clone()));
        // one folder per minute of images: several workers read neighbouring minutes at the same time
        if c.len() > 64 {
            c.remove(0);
        }
        v
    }

    pub fn find_by_guid(self: &Arc<Self>, g: &str, roots: &[PathBuf], repaint: &Arc<dyn Fn() + Send + Sync>) -> Option<PathBuf> {
        let key = guid_key(g)?;
        let gl = g.to_lowercase();
        for r in roots {
            let Some(idx) = self.ensure(r, repaint.clone()) else { continue };
            let Some(&v) = idx.guids.get(&key) else { continue };
            let d = &idx.dirs[(v / 2) as usize];
            let isbin = v % 2 == 1;
            let mut best = None;
            for f in self.list_dir(d) {
                let fl = f.to_lowercase();
                if fl.contains(&gl) {
                    if fl.ends_with(".bin") || !isbin {
                        return Some(d.join(f));
                    }
                    best = best.or(Some(d.join(f)));
                }
            }
            if best.is_some() {
                return best;
            }
        }
        None
    }

    pub fn find_image(self: &Arc<Self>, url: &str, roots: &[PathBuf], repaint: &Arc<dyn Fn() + Send + Sync>) -> Option<PathBuf> {
        let url = url.trim();
        if url.is_empty() {
            return None;
        }
        let low = url.replace('/', "\\");
        let rel = match low.to_lowercase().find("defectimages\\") {
            Some(k) => low[k + "defectimages\\".len()..].to_string(),
            None => low.split_once(":\\").map(|x| x.1.to_string()).unwrap_or(low.clone()),
        };
        let parts: Vec<&str> = rel.split('\\').filter(|x| !x.is_empty()).collect();
        let name = parts.last().copied().unwrap_or_default();
        let base = name.to_lowercase();
        // first the folder index (names with the defect GUID): no file system call when the folder listing is
        // cached. Each "does this file exist" check below is a few network round trips on a share.
        if let Some(f) = self.find_in_index(name, &base, roots, repaint) {
            return Some(f);
        }
        // the path on the scanner, then the same path below each root, dropping leading folders
        let p = PathBuf::from(url);
        if crate::pack::is_file(&p) {
            return Some(p);
        }
        for r in roots {
            for s in 0..parts.len() {
                let mut c = r.clone();
                for x in &parts[s..] {
                    c.push(x);
                }
                if crate::pack::is_file(&c) {
                    return Some(c);
                }
            }
        }
        None
    }

    /// A file name (`name`, `base` = lower case) looked up in the folder indexes of the roots: GUID names by their
    /// GUID, others by name.
    fn find_in_index(self: &Arc<Self>, name: &str, base: &str, roots: &[PathBuf], repaint: &Arc<dyn Fn() + Send + Sync>) -> Option<PathBuf> {
        if base.is_empty() {
            return None;
        }
        if let Some(g) = find_guid(base) {
            let g = g.to_string();
            for r in roots {
                let Some(idx) = self.ensure(r, repaint.clone()) else { continue };
                if let Some(&v) = guid_key(&g).and_then(|k| idx.guids.get(&k)) {
                    let d = &idx.dirs[(v / 2) as usize];
                    // the folder of the GUID is known: the file name of the URL is used as it is. Listing the folder
                    // to check it (~800 files per minute) took most of the time of an AI run on a share.
                    if let Some(listed) = self.cached_list(d) {
                        if let Some(f) = listed.into_iter().find(|f| f.to_lowercase() == base) {
                            return Some(d.join(f));
                        }
                        continue;
                    }
                    return Some(d.join(name));
                }
            }
        } else {
            for r in roots {
                let Some(idx) = self.ensure(r, repaint.clone()) else { continue };
                if let Some(&k) = idx.names.get(base) {
                    let d = &idx.dirs[k as usize];
                    for f in self.list_dir(d) {
                        if f.to_lowercase() == base {
                            return Some(d.join(f));
                        }
                    }
                }
            }
        }
        None
    }
}

/// All the channel images of one defect.
pub struct DefectImages {
    pub source: Option<&'static str>,
    pub path: Option<String>,
    pub info: Option<defectbin::BinInfo>,
    pub features: Option<FeatureBlock>,
    pub channels: Vec<Gray>,
    pub image_rows: Vec<Vec<(String, Value)>>,
}

/// Totals of the image files read by all threads: bytes, files, nanoseconds spent reading them (summed over the
/// threads). A run takes the difference before / after to show where its time went.
pub static IMG_BYTES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static IMG_FILES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static IMG_NANOS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// `pack::read` that adds to the image read totals.
fn read_counted(path: &Path) -> Result<Vec<u8>, String> {
    let t0 = std::time::Instant::now();
    let r = crate::pack::read(path);
    IMG_NANOS.fetch_add(t0.elapsed().as_nanos() as u64, Ordering::Relaxed);
    if let Ok(d) = &r {
        IMG_BYTES.fetch_add(d.len() as u64, Ordering::Relaxed);
        IMG_FILES.fetch_add(1, Ordering::Relaxed);
    }
    r
}

pub fn load_bin_file(path: &Path) -> Result<DefectImages, String> {
    let data = read_counted(path)?;
    let b = defectbin::parse_bin(&data, true)?;
    Ok(DefectImages {
        source: Some("bin"),
        path: Some(path.display().to_string()),
        info: Some(b.info),
        features: b.features,
        channels: b.channels,
        image_rows: vec![],
    })
}

/// .bin found by the defect UUID, else the .bmp files of the defectimage rows.
pub fn load_defect_images(p: &Period, images: &Arc<Images>, roots: &[PathBuf], row: usize, repaint: &Arc<dyn Fn() + Send + Sync>) -> DefectImages {
    load_defect_images_in(p, &mut Readers::default(), images, roots, row, repaint)
}

/// `load_defect_images` with database readers kept by the caller (a thread reading many defects).
pub fn load_defect_images_in(p: &Period, rds: &mut Readers, images: &Arc<Images>, roots: &[PathBuf], row: usize, repaint: &Arc<dyn Fn() + Send + Sync>) -> DefectImages {
    let (uid, did) = p.defect_key_in(rds, row);
    // listing the defect's image folder (~800 files per minute on the scanner) is slow on a share: only when the
    // index says a .bin may be there; the .bmp fallback below is looked up only when the URL is not found
    let mut found = if images.maybe_bin(&uid, roots, repaint) { Some(images.find_by_guid(&uid, roots, repaint)) } else { None };
    if let Some(Some(f)) = &found {
        if f.extension().map(|e| e.eq_ignore_ascii_case("bin")).unwrap_or(false) {
            if let Ok(d) = load_bin_file(f) {
                return d;
            }
        }
    }
    let rows = p.defect_image_rows_in(rds, did);
    let mut chans = vec![];
    let mut paths = vec![];
    for ir in &rows {
        let get = |k: &str| ir.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()).unwrap_or(Value::Null);
        let path = images
            .find_image(get("URL").as_str(), roots, repaint)
            .or_else(|| {
                found.get_or_insert_with(|| images.find_by_guid(&uid, roots, repaint)).clone().filter(|f| f.extension().map(|e| e.eq_ignore_ascii_case("bmp")).unwrap_or(false))
            });
        let Some(path) = path else { continue };
        let Ok(data) = read_counted(&path) else { continue };
        let Ok(g) = defectbin::read_bmp(&data) else { continue };
        let sy = get("SizeY").as_i64().unwrap_or(0) as usize;
        let n = if sy > 0 && g.h % sy == 0 { g.h / sy } else { 1 };
        let hh = g.h / n;
        for k in 0..n {
            chans.push(Gray { w: g.w, h: hh, px: g.px[k * hh * g.w..(k + 1) * hh * g.w].to_vec() });
        }
        paths.push(path.display().to_string());
    }
    DefectImages {
        source: if chans.is_empty() { None } else { Some("bmp") },
        path: if paths.is_empty() { None } else { Some(paths.join("; ")) },
        info: None,
        features: None,
        channels: chans,
        image_rows: rows,
    }
}

/// Folders searched for images: those set in Settings + DefectImages next to the period (up to 3 levels up),
/// and the image packs (*.fs5d.zip) in those folders and next to the period.
pub fn image_roots(configured: &[String], period: Option<&Path>) -> Vec<PathBuf> {
    static CACHE: Mutex<Option<(Vec<String>, Option<PathBuf>, std::time::Instant, Vec<PathBuf>)>> = Mutex::new(None);
    let key_p = period.map(|p| p.to_path_buf());
    if let Some((c, p, t, v)) = &*CACHE.lock().unwrap() {
        if c == configured && *p == key_p && t.elapsed().as_secs() < 5 {
            return v.clone();
        }
    }
    let mut dirs: Vec<PathBuf> = configured.iter().map(PathBuf::from).collect();
    // folders whose image packs are used too
    let mut pack_dirs: Vec<PathBuf> = vec![];
    if let Some(f) = period {
        // a DB pack stands for its folder's content: start from the folder it is in
        let mut up = if crate::pack::is_pack_name(f) { f.parent() } else { Some(f) };
        if let Some(par) = f.parent() {
            pack_dirs.push(par.to_path_buf());
        }
        // D:\FS5D\MySQL\data\<period> -> D:\FS5D\DefectImages is 3 levels up
        for _ in 0..4 {
            let Some(u) = up else { break };
            dirs.push(u.join("DefectImages"));
            up = u.parent();
        }
    }
    let mut v: Vec<PathBuf> = vec![];
    for d in dirs {
        if crate::pack::is_image_pack(&d) {
            v.push(d);
        } else if d.is_dir() {
            pack_dirs.push(d.clone());
            v.push(d);
        }
    }
    let mut packs: Vec<PathBuf> = vec![];
    for d in pack_dirs {
        if let Ok(rd) = std::fs::read_dir(&d) {
            for e in rd.flatten() {
                let p = e.path();
                if crate::pack::is_image_pack(&p) {
                    packs.push(p);
                }
            }
        }
    }
    packs.sort();
    // packs first: reading them is faster than searching folders
    let mut out: Vec<PathBuf> = vec![];
    for p in packs.into_iter().chain(v) {
        if !out.iter().any(|x| norm(x) == norm(&p)) {
            out.push(p);
        }
    }
    *CACHE.lock().unwrap() = Some((configured.to_vec(), key_p, std::time::Instant::now(), out.clone()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An image of an indexed GUID is found from its URL without listing its folder.
    #[test]
    fn find_image_uses_index_without_listing() {
        let root = std::env::temp_dir().join(format!("fs5d_idx_test_{}", std::process::id())).join("DefectImages");
        let d = root.join("2026").join("12").join("10").join("15").join("07");
        std::fs::create_dir_all(&d).unwrap();
        let name = "0A1B2C3D-0000-1111-2222-333344445555_1.bmp";
        std::fs::write(d.join(name), b"x").unwrap();
        let images = Arc::new(Images::new());
        let rp: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        let roots = vec![root.clone()];
        images.ensure(&root, rp.clone());
        let t0 = std::time::Instant::now();
        while images.building(&roots) && t0.elapsed().as_secs() < 10 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let url = format!("D:\\FS5D\\DefectImages\\2026\\12\\10\\15\\07\\{name}");
        assert_eq!(images.find_image(&url, &roots, &rp), Some(d.join(name)));
        assert!(images.dir_cache.lock().unwrap().is_empty(), "the folder was listed");
        assert!(!images.maybe_bin("0A1B2C3D-0000-1111-2222-333344445555", &roots, &rp), "no .bin indexed");
        // the fallback by GUID still finds the .bmp (this one lists the folder)
        assert_eq!(images.find_by_guid("0A1B2C3D-0000-1111-2222-333344445555", &roots, &rp), Some(d.join(name)));
        crate::idxcache::remove(&root);
        let _ = std::fs::remove_dir_all(root.parent().unwrap());
    }
}
