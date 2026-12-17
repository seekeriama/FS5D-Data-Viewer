//! Classification tab (English only): the ISRA Toolkit's Decision Tree on the defects of the open library,
//! and Write to recipe (Apply / Undo last / Export; the chosen recipe file is never changed).

use crate::app::App;
use crate::dtree::{self, Cand, Opt, Tree};
use crate::recipe::{self, Cell, Doc, Sheet, Target};
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use serde_json::{json, Value as J};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

const DT_COLORS: [Color32; 12] = [
    Color32::from_rgb(0x1f, 0x77, 0xb4),
    Color32::from_rgb(0xd6, 0x27, 0x28),
    Color32::from_rgb(0x2c, 0xa0, 0x2c),
    Color32::from_rgb(0xff, 0x7f, 0x0e),
    Color32::from_rgb(0x94, 0x67, 0xbd),
    Color32::from_rgb(0x8c, 0x56, 0x4b),
    Color32::from_rgb(0xe3, 0x77, 0xc2),
    Color32::from_rgb(0x7f, 0x7f, 0x7f),
    Color32::from_rgb(0xbc, 0xbd, 0x22),
    Color32::from_rgb(0x17, 0xbe, 0xcf),
    Color32::from_rgb(0x39, 0x3b, 0x79),
    Color32::from_rgb(0xad, 0x49, 0x4a),
];

fn col(k: usize) -> Color32 {
    DT_COLORS[k % DT_COLORS.len()]
}

/// Number text like the Toolkit's fmt().
pub fn fmt(v: f64) -> String {
    if !v.is_finite() {
        return format!("{v}");
    }
    if v.fract() == 0.0 && v.abs() < 1e15 {
        return format!("{}", v as i64);
    }
    let a = v.abs();
    let d = if a >= 1000.0 { 2 } else if a >= 1.0 { 3 } else { 4 };
    let s = format!("{:.*}", d, v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.to_string() }
}

/// One library defect with features.
pub(crate) struct Row {
    pub(crate) uuid: String,
    pub(crate) target: String,
    pub(crate) fs_hex: String,
    pub(crate) values: Vec<f64>,
    /// record fields of the defect (side file), as text
    pub(crate) fields: Vec<(String, String)>,
    /// CSV source only: the scanner's type and the DefectId (0 = not in the file); library rows take them from the entry
    pub(crate) scanner: String,
    pub(crate) defect_id: i64,
}

/// A defect list CSV used instead of the library (image-list Export CSV, the Library export, ISRA DataViewer CSV).
pub(crate) struct CsvData {
    /// the first file (key of the data); `files` = every file chosen, read one after the other
    pub(crate) path: PathBuf,
    pub(crate) files: Vec<PathBuf>,
    pub(crate) name: String,
    /// bumped on every (re)load, so the tree and the simulation start again
    pub(crate) version: u64,
    /// rows in the file
    pub(crate) total: usize,
    /// which key columns were found and how many cells were empty
    pub(crate) note: String,
}

/// A column the tree can use: an ISRA feature (position in the feature block) or a number field of the record.
#[derive(Clone, Debug, PartialEq)]
enum Src {
    Feat(usize),
    Field(usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FeatMode {
    Isra,
    List,
    All,
}

struct Recipe {
    path: PathBuf,
    name: String,
    text: String,
    /// applied, not exported: (class, recipe text before, message)
    pend: Vec<(String, String, String)>,
}

struct WriteUi {
    cls: String,
    blk: i64,
    chosen: Option<(String, BTreeSet<usize>)>,
    nc: Option<(String, String, usize, i64, bool)>,
    fnum_edit: BTreeMap<usize, String>,
}

#[derive(Default)]
pub struct ClsUi {
    loaded_for: Option<(PathBuf, u64)>,
    pub(crate) loading: bool,
    pub(crate) rows: Vec<Row>,
    pub(crate) names: Vec<String>,
    no_feats: usize,
    pub off: BTreeSet<String>,
    tree: Option<Tree>,
    sig: String,
    sel: usize,
    cand_sel: Option<usize>,
    opt: Option<Opt>,
    excl: Option<Vec<String>>,
    fnum: Option<BTreeMap<usize, i64>>,
    excl_text: Option<String>,
    write: Option<WriteUi>,
    recipe: Option<Recipe>,
    pub status: String,
    started: bool,
    /// scroll the tree to the selected node
    scroll_sel: Option<usize>,
    /// number fields of the records (no empty cells), values per row
    num_fields: Vec<String>,
    num_vals: Vec<Vec<f64>>,
    /// fields that are numbers but have empty cells (left out)
    gap_fields: usize,
    nf: usize,
    mode: Option<FeatMode>,
    /// my feature list: (file name, names)
    feat_list: Option<Option<(String, Vec<String>)>>,
    /// tree column -> ISRA position (recipe number), None for record fields
    pos: Vec<Option<usize>>,
    missing_text: Option<String>,
    /// Simulate recipe window
    pub sim: Option<crate::simtab::SimUi>,
    /// Some = the defects come from this CSV file, not from the library
    pub(crate) csv: Option<CsvData>,
    csv_err: Option<String>,
}

// ---------------------------------------------------------------- settings

fn opt(app: &mut App) -> Opt {
    if app.cls.opt.is_none() {
        let d = Opt::default();
        let v = app.st.get("dt_opt").cloned().unwrap_or(J::Null);
        app.cls.opt = Some(Opt {
            min: v.get("min").and_then(|x| x.as_u64()).map(|x| x.max(1) as usize).unwrap_or(d.min),
            depth: v.get("depth").and_then(|x| x.as_u64()).map(|x| x.max(1) as usize).unwrap_or(d.depth),
            lw: v.get("lw").and_then(|x| x.as_f64()).filter(|x| *x >= 0.0).unwrap_or(d.lw),
        });
    }
    app.cls.opt.unwrap()
}

fn excl(app: &mut App) -> Vec<String> {
    if app.cls.excl.is_none() {
        app.cls.excl = Some(match app.st.get("dt_excl").and_then(|v| v.as_array()) {
            Some(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
            None => vec!["Hw.BlobId".into(), "Pattern 1".into(), "Pattern 2".into()],
        });
    }
    app.cls.excl.clone().unwrap()
}

fn fnums(app: &mut App) -> &BTreeMap<usize, i64> {
    if app.cls.fnum.is_none() {
        let m = app
            .st
            .get("dt_fnum")
            .and_then(|v| v.as_object())
            .map(|o| o.iter().filter_map(|(k, v)| Some((k.parse().ok()?, v.as_i64().or_else(|| v.as_f64().map(|f| f as i64))?))).collect())
            .unwrap_or_default();
        app.cls.fnum = Some(m);
    }
    app.cls.fnum.as_ref().unwrap()
}

fn save_fnums(app: &mut App) {
    let m: serde_json::Map<String, J> = fnums(app).iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
    app.st.set("dt_fnum", J::Object(m));
}

/// Recipe number of tree column k (known numbers only).
fn fk(m: &BTreeMap<usize, i64>, k: usize) -> Option<i64> {
    m.get(&k).copied()
}

/// Recipe numbers of the tree's columns: ISRA features through their position, record fields have none.
fn tree_fnums(app: &mut App) -> BTreeMap<usize, i64> {
    let m = fnums(app).clone();
    app.cls.pos.iter().enumerate().filter_map(|(k, p)| Some((k, fnum_of(&m, (*p)?)?))).collect()
}

/// Recipe feature number (lFeatureValueIndex) of CSV position pos: user list, else pos >= 500 -> pos + 19.
fn fnum_of(m: &BTreeMap<usize, i64>, pos: usize) -> Option<i64> {
    if let Some(v) = m.get(&pos) {
        return Some(*v);
    }
    if pos >= 500 {
        Some(pos as i64 + 19)
    } else {
        None
    }
}

// ---------------------------------------------------------------- data

/// What the rows are read from: (library folder or CSV file, version).
pub(crate) fn data_key(app: &App) -> Option<(PathBuf, u64)> {
    match &app.cls.csv {
        Some(c) => Some((c.path.clone(), c.version)),
        None => app.lib.lib.as_ref().map(|l| (l.dir.clone(), l.version)),
    }
}

/// Name of the data source, for file names and the Excel exports.
pub(crate) fn data_name(app: &App) -> String {
    match &app.cls.csv {
        Some(c) => c.path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() + if c.files.len() > 1 { "_etc" } else { "" },
        None => app.lib.lib.as_ref().map(|l| l.name.clone()).unwrap_or_default(),
    }
}

/// There are defects to show: a library is open or a CSV file is chosen.
pub(crate) fn has_data(app: &App) -> bool {
    app.cls.csv.is_some() || app.lib.lib.is_some()
}

/// Split CSV text into rows of cells (quotes, "" inside quotes, CRLF or LF).
pub(crate) fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let mut rows = vec![];
    let mut row = vec![];
    let mut cell = String::new();
    let mut q = false;
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        if q {
            if c == '"' {
                if it.peek() == Some(&'"') {
                    cell.push('"');
                    it.next();
                } else {
                    q = false;
                }
            } else {
                cell.push(c);
            }
            continue;
        }
        match c {
            '"' => q = true,
            ',' => row.push(std::mem::take(&mut cell)),
            '\r' => {}
            '\n' => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            _ => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows
}

/// Columns after the feature columns in the exports (plate, AI, library columns): not features, not record fields.
const CSV_TRAILER: [&str; 14] = ["Plate", "Down_mm", "Cross_Seq_mm", "Cross_Scanner_mm", "Cross_ERS_mm", "AI model", "AI type", "AI confidence (%)", "AI accepted", "Target type", "Comment", "Period", "DefectId", "File"];

/// Scanner type from a "Type Name" cell: "(T 338 / 11) Top_Tin" -> "Top_Tin".
fn strip_type_prefix(s: &str) -> &str {
    let t = s.trim();
    if t.starts_with("(T ") {
        if let Some(i) = t.find(')') {
            return t[i + 1..].trim();
        }
    }
    t
}

/// Rows of a DataViewer-layout CSV: the defect columns up to "Angle aligned BBox", then the feature columns until the
/// first trailer column. Target type = the "Target type" column when it has a value, else the scanner type.
/// Returns (rows, feature names, rows without feature values, rows in the file, found: Type Name / Target type /
/// Feature Set UUID columns).
pub(crate) fn read_csv_rows(text: &str) -> Result<(Vec<Row>, Vec<String>, usize, usize, [bool; 3]), String> {
    let mut t = parse_csv(text).into_iter();
    let head = t.next().ok_or("The file is empty.")?;
    let head: Vec<String> = head.into_iter().map(|h| h.trim().to_string()).collect();
    let find = |n: &str| head.iter().position(|h| h == n);
    let (Some(last), Some(uc)) = (find("Angle aligned BBox"), find("Defect UUID")) else {
        return Err("This CSV has no “Angle aligned BBox” / “Defect UUID” columns. Use the Export CSV of the image list (or of the Library tab).".into());
    };
    let f0 = last + 1;
    let f1 = (f0..head.len()).find(|&k| CSV_TRAILER.contains(&head[k].as_str())).unwrap_or(head.len());
    if f1 <= f0 {
        return Err("This CSV has no feature columns after “Angle aligned BBox”.".into());
    }
    let names: Vec<String> = head[f0..f1].to_vec();
    let (tc, tn, fc, did) = (find("Target type"), find("Type Name"), find("Feature Set UUID"), find("DefectId"));
    let (mut rows, mut none, mut total) = (vec![], 0, 0);
    for r in t {
        if r.iter().all(|c| c.trim().is_empty()) {
            continue;
        }
        total += 1;
        let cell = |k: Option<usize>| k.and_then(|k| r.get(k)).map(|c| c.trim()).unwrap_or("");
        let uuid = cell(Some(uc)).to_uppercase();
        let vals: Vec<&str> = (f0..f1).map(|k| r.get(k).map(|c| c.trim()).unwrap_or("")).collect();
        if uuid.is_empty() || vals.iter().all(|v| v.is_empty()) {
            none += 1;
            continue;
        }
        let values: Vec<f64> = vals.iter().map(|v| v.parse::<f64>().unwrap_or(f64::NAN)).collect();
        let scanner = strip_type_prefix(cell(tn)).to_string();
        let target = match cell(tc) {
            "" => scanner.clone(),
            x => x.to_string(),
        };
        let fs_hex = crate::util::guid_to_le_bytes(cell(fc)).map(|g| g.iter().map(|x| format!("{x:02x}")).collect()).unwrap_or_default();
        let fields = (0..f0).map(|k| (head[k].clone(), r.get(k).map(|c| c.trim().to_string()).unwrap_or_default())).collect();
        rows.push(Row { uuid, target, fs_hex, values, fields, scanner, defect_id: cell(did).parse().unwrap_or(0) });
    }
    Ok((rows, names, none, total, [tn.is_some(), tc.is_some(), fc.is_some()]))
}

/// Note on the key columns of the CSV rows: found / empty cells.
fn csv_note(rows: &[Row], nf: usize, found: [bool; 3], dups: usize) -> String {
    let empty = |f: &dyn Fn(&Row) -> bool| rows.iter().filter(|r| f(r)).count();
    let col = |name: &str, ok: bool, n_empty: usize| match (ok, n_empty) {
        (false, _) => format!("{name}: not found"),
        (true, 0) => format!("{name}: ok"),
        (true, n) => format!("{name}: {n} empty"),
    };
    let mut v = vec![
        col("Type Name", found[0], empty(&|r: &Row| r.scanner.is_empty())),
        if found[1] { "Target type: used where filled".to_string() } else { "Target type: not found (scanner type used)".to_string() },
        col("Feature Set UUID", found[2], empty(&|r: &Row| r.fs_hex.is_empty())),
        format!("{nf} features"),
        format!("{} defects without a target", empty(&|r: &Row| r.target.is_empty())),
    ];
    if dups > 0 {
        v.push(format!("{dups} duplicate Defect UUIDs left out"));
    }
    v.join(" · ")
}

/// Read and join several CSV files (same feature columns); a defect UUID seen before is left out.
/// Returns (rows, feature names, rows without features, rows in the files, note).
pub(crate) fn read_csv_files(files: &[PathBuf]) -> Result<(Vec<Row>, Vec<String>, usize, usize, String), String> {
    let (mut rows, mut names, mut none, mut total, mut found, mut dups) = (Vec::<Row>::new(), Vec::<String>::new(), 0, 0, [true; 3], 0);
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for (k, f) in files.iter().enumerate() {
        let b = std::fs::read(f).map_err(|e| format!("{}: {e}", f.display()))?;
        let fname = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let (r, n, no, t, fd) = read_csv_rows(&crate::util::decode_text_file(&b)).map_err(|e| format!("{fname}: {e}"))?;
        if k == 0 {
            names = n;
        } else if n != names {
            return Err(format!("{fname} has other feature columns ({}) than the first file ({}). Export the files with the same feature list.", n.len(), names.len()));
        }
        for x in 0..3 {
            found[x] &= fd[x];
        }
        none += no;
        total += t;
        for row in r {
            if seen.insert(row.uuid.clone()) {
                rows.push(row);
            } else {
                dups += 1;
            }
        }
    }
    let note = csv_note(&rows, names.len(), found, dups);
    Ok((rows, names, none, total, note))
}

/// Use CSV files instead of the library (None or empty = back to the library).
pub(crate) fn set_csv(app: &mut App, files: Option<Vec<PathBuf>>) {
    let v = app.cls.csv.as_ref().map(|c| c.version).unwrap_or(0) + 1;
    app.cls.csv = files.filter(|f| !f.is_empty()).map(|files| {
        let first = files[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let name = if files.len() > 1 { format!("{first} + {} more", files.len() - 1) } else { first };
        CsvData { name, path: files[0].clone(), files, version: v, total: 0, note: String::new() }
    });
    app.cls.csv_err = None;
    app.cls.loaded_for = None;
    app.cls.tree = None;
    app.cls.started = false;
    app.cls.sig.clear();
    app.cls.off.clear();
    if let Some(s) = app.cls.sim.as_mut() {
        s.clear_run();
    }
}

fn load_csv(app: &mut App) {
    let Some(c) = &app.cls.csv else { return };
    let key = (c.path.clone(), c.version);
    if app.cls.loaded_for.as_ref() == Some(&key) || app.cls.loading {
        return;
    }
    app.cls.loading = true;
    let files = c.files.clone();
    app.spawn(
        move || read_csv_files(&files),
        move |app, _ctx, r| {
            app.cls.loading = false;
            app.cls.loaded_for = Some(key);
            match r {
                Ok((rows, names, none, total, note)) => {
                    if let Some(c) = app.cls.csv.as_mut() {
                        c.total = total;
                        c.note = note;
                    }
                    app.cls.csv_err = None;
                    let nf = names.len();
                    finish_rows(app, rows, names, nf, none);
                }
                Err(e) => {
                    app.cls.csv_err = Some(e);
                    finish_rows(app, vec![], vec![], 0, 0);
                }
            }
        },
    );
}

fn load(app: &mut App) {
    if app.cls.csv.is_some() {
        load_csv(app);
        return;
    }
    crate::libtab::open_last(app);
    let Some(l) = &app.lib.lib else {
        app.cls.rows.clear();
        app.cls.loaded_for = None;
        app.cls.tree = None;
        return;
    };
    let key = (l.dir.clone(), l.version);
    if app.cls.loaded_for.as_ref() == Some(&key) || app.cls.loading {
        return;
    }
    app.cls.loading = true;
    let dir = l.dir.clone();
    let items: Vec<(String, String, String)> = l.entries.iter().map(|e| (e.uuid.clone(), e.target.clone(), e.side.clone())).collect();
    app.spawn(
        move || {
            let mut rows = vec![];
            let mut fb0 = None;
            let mut none = 0;
            for (uuid, target, side) in items {
                let sj = (!side.is_empty()).then(|| std::fs::read(dir.join(&side)).ok()).flatten().and_then(|b| serde_json::from_slice::<J>(&b).ok());
                let fields: Vec<(String, String)> = sj
                    .as_ref()
                    .and_then(|v| v.get("fields"))
                    .and_then(|f| f.as_object())
                    .map(|o| o.iter().map(|(k, v)| (k.clone(), v.as_str().map(String::from).unwrap_or_else(|| if v.is_null() { String::new() } else { v.to_string() }))).collect())
                    .unwrap_or_default();
                let fb = sj.as_ref().and_then(crate::library::side_features);
                match fb {
                    Some(b) if !b.values.is_empty() => {
                        let fs_hex = crate::util::guid_to_le_bytes(&b.type_guid).map(|g| g.iter().map(|x| format!("{x:02x}")).collect()).unwrap_or_default();
                        rows.push(Row { uuid, target, fs_hex, values: b.values.clone(), fields: vec![], scanner: String::new(), defect_id: 0 });
                        rows.last_mut().unwrap().fields = fields;
                        if fb0.is_none() {
                            fb0 = Some(b);
                        }
                    }
                    _ => none += 1,
                }
            }
            (rows, fb0, none)
        },
        move |app, _ctx, (rows, fb0, none)| {
            app.cls.loading = false;
            app.cls.loaded_for = Some(key);
            let nl = crate::features::active(app);
            // names for the most common feature count
            let mut cnt: BTreeMap<usize, usize> = BTreeMap::new();
            for r in &rows {
                *cnt.entry(r.values.len()).or_default() += 1;
            }
            let nf = cnt.iter().max_by_key(|(_, c)| **c).map(|(n, _)| *n).unwrap_or(0);
            app.cls.names = match fb0 {
                Some(mut b) => {
                    b.values.resize(nf, 0.0);
                    crate::features::names_for(&nl, &b)
                }
                None => vec![],
            };
            let names = std::mem::take(&mut app.cls.names);
            finish_rows(app, rows, names, nf, none);
        },
    );
}

/// Store the rows read and find the number fields of the records.
fn finish_rows(app: &mut App, rows: Vec<Row>, feat_names: Vec<String>, nf: usize, none: usize) {
    app.cls.names = feat_names;
    app.cls.nf = nf;
    // number fields of the records: every non-empty cell is a number
    let isra: BTreeSet<String> = app.cls.names.iter().map(|n| norm(n)).collect();
    let mut names: Vec<String> = vec![];
    for r in &rows {
        for (k, _) in &r.fields {
            if !names.contains(k) {
                names.push(k.clone());
            }
        }
    }
    let (mut nfld, mut nvals, mut gaps) = (vec![], vec![], 0);
    for n in names {
        if isra.contains(&norm(&n)) {
            continue;
        }
        let mut col = Vec::with_capacity(rows.len());
        let (mut num, mut txt, mut empty) = (0, 0, 0);
        for r in &rows {
            let v = r.fields.iter().find(|f| f.0 == n).map(|f| f.1.trim()).unwrap_or("");
            if v.is_empty() {
                empty += 1;
                col.push(f64::NAN);
            } else if let Ok(x) = v.replace(',', ".").parse::<f64>() {
                num += 1;
                col.push(x);
            } else {
                txt += 1;
            }
        }
        if num > 0 && txt == 0 {
            if empty == 0 {
                nfld.push(n);
                nvals.push(col);
            } else {
                gaps += 1;
            }
        }
    }
    app.cls.num_fields = nfld;
    app.cls.num_vals = nvals;
    app.cls.gap_fields = gaps;
    app.cls.rows = rows;
    app.cls.no_feats = none;
}

fn signature(app: &mut App) -> String {
    let ex = excl(app);
    let mut s = String::new();
    for r in app.cls.rows.iter().filter(|r| !app.cls.off.contains(&r.target)) {
        s += &r.uuid;
        s.push('=');
        s += &r.target;
        s.push('|');
    }
    let m = mode(app);
    let fl = feat_list(app).map(|l| l.0.clone() + &l.1.join(",")).unwrap_or_default();
    s + "#" + &ex.join(",") + &format!("#{m:?}#{fl}")
}

fn rebuild_if_needed(app: &mut App) {
    let sig = signature(app);
    if app.cls.tree.is_some() && sig == app.cls.sig {
        return;
    }
    if app.cls.tree.is_none() && sig == app.cls.sig && app.cls.started {
        return;
    }
    app.cls.started = true;
    app.cls.sig = sig;
    build(app);
}

fn build(app: &mut App) {
    let o = opt(app);
    let cols = columns(app);
    let nf = app.cls.nf;
    let names: Vec<String> = cols.iter().map(|c| col_name(app, c)).collect();
    let rows: Vec<(String, Vec<f64>)> = app
        .cls
        .rows
        .iter()
        .enumerate()
        .filter(|(_, r)| !app.cls.off.contains(&r.target) && r.values.len() == nf)
        .map(|(i, r)| {
            let v = cols
                .iter()
                .map(|c| match c {
                    Src::Feat(k) => r.values[*k],
                    Src::Field(j) => app.cls.num_vals[*j][i],
                })
                .collect();
            (r.target.clone(), v)
        })
        .collect();
    app.cls.pos = cols.iter().map(|c| if let Src::Feat(k) = c { Some(*k) } else { None }).collect();
    app.cls.tree = if cols.is_empty() { None } else { Tree::build(&rows, names, &[], o) };
    app.cls.sel = 0;
    app.cls.cand_sel = None;
}

// ---------------------------------------------------------------- columns (as the Toolkit's Decision Tree tab)

fn mode(app: &mut App) -> FeatMode {
    if app.cls.mode.is_none() {
        let m = match app.st.str("dt_featmode").as_deref() {
            Some("list") if feat_list(app).is_some() => FeatMode::List,
            Some("all") => FeatMode::All,
            Some("isra") => FeatMode::Isra,
            _ if feat_list(app).is_some() => FeatMode::List,
            _ => FeatMode::Isra,
        };
        app.cls.mode = Some(m);
    }
    app.cls.mode.unwrap()
}

fn set_mode(app: &mut App, m: FeatMode) {
    app.cls.mode = Some(m);
    app.st.set("dt_featmode", json!(match m {
        FeatMode::Isra => "isra",
        FeatMode::List => "list",
        FeatMode::All => "all",
    }));
}

fn feat_list(app: &mut App) -> Option<&(String, Vec<String>)> {
    if app.cls.feat_list.is_none() {
        let v = app.st.get("dt_featlist").cloned().unwrap_or(J::Null);
        let l = v.get("names").and_then(|n| n.as_array()).map(|a| {
            (v.get("src").and_then(|s| s.as_str()).unwrap_or("list").to_string(), a.iter().filter_map(|x| x.as_str().map(String::from)).collect::<Vec<_>>())
        });
        app.cls.feat_list = Some(l);
    }
    app.cls.feat_list.as_ref().unwrap().as_ref()
}

/// Feature name -> ISRA position; user features also as "User_Feature_N" (= position 500 + N).
fn isra_pos(app: &App) -> BTreeMap<String, usize> {
    let mut m = BTreeMap::new();
    for (k, n) in app.cls.names.iter().enumerate() {
        m.entry(norm(n)).or_insert(k);
    }
    for (k, n) in crate::features::DEFAULT_NAMES_TXT.lines().enumerate() {
        if k < app.cls.nf {
            m.entry(norm(n)).or_insert(k);
        }
    }
    for k in 0..64 {
        if 500 + k < app.cls.nf {
            m.entry(norm(&format!("User_Feature_{k}"))).or_insert(500 + k);
        }
    }
    m
}

/// Key a column name is matched by: its ISRA position, or the name itself.
fn ckey(ip: &BTreeMap<String, usize>, nm: &str) -> String {
    match ip.get(&norm(nm)) {
        Some(p) => format!("#{p}"),
        None => norm(nm),
    }
}

fn col_name(app: &App, c: &Src) -> String {
    match c {
        Src::Feat(k) => app.cls.names.get(*k).cloned().unwrap_or_else(|| format!("Feature {}", k + 1)),
        Src::Field(j) => app.cls.num_fields[*j].clone(),
    }
}

/// Every number column (ISRA features first, then record number fields).
fn all_cols(app: &App) -> Vec<Src> {
    (0..app.cls.nf).map(Src::Feat).chain((0..app.cls.num_fields.len()).map(Src::Field)).collect()
}

/// The columns the tree may use, for the chosen mode, without the names left out.
fn columns(app: &mut App) -> Vec<Src> {
    let ex: BTreeSet<String> = excl(app).into_iter().collect();
    let m = mode(app);
    let list = feat_list(app).cloned();
    let ip = isra_pos(app);
    let all = all_cols(app);
    let keep = |app: &App, c: &Src| !ex.contains(&col_name(app, c));
    match (m, list) {
        (FeatMode::List, Some((_, names))) => {
            let ks: BTreeSet<String> = names.iter().map(|n| ckey(&ip, n)).collect();
            all.into_iter().filter(|c| keep(app, c) && ks.contains(&ckey(&ip, &col_name(app, c)))).collect()
        }
        (FeatMode::All, _) => all.into_iter().filter(|c| keep(app, c)).collect(),
        _ => all.into_iter().filter(|c| matches!(c, Src::Feat(_)) && keep(app, c)).collect(),
    }
}

/// Names of the list found as number columns.
fn list_found(app: &mut App) -> (usize, Vec<String>) {
    let Some((_, names)) = feat_list(app).cloned() else { return (0, vec![]) };
    let ip = isra_pos(app);
    let have: BTreeSet<String> = all_cols(app).iter().map(|c| ckey(&ip, &col_name(app, c))).collect();
    let miss: Vec<String> = names.iter().filter(|n| !have.contains(&ckey(&ip, n))).cloned().collect();
    (names.len() - miss.len(), miss)
}

/// A feature list: one name per entry; a JMP column list (:Name, :"Name [mm]"n,), CSV / tab / semicolon, or one per line.
pub fn parse_feat_list(text: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for p in text.trim_start_matches('\u{feff}').split([',', '\n', '\r', ';', '\t']) {
        let mut p = p.trim().trim_start_matches(':').trim().to_string();
        if p.starts_with('"') && p.ends_with("\"n") && p.len() >= 3 {
            p = p[1..p.len() - 2].to_string();
        } else if p.len() >= 2 && p.starts_with('"') && p.ends_with('"') {
            p = p[1..p.len() - 1].to_string();
        }
        let p = p.trim().to_string();
        if !p.is_empty() && !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

fn load_feat_list(app: &mut App) {
    let Some(f) = rfd::FileDialog::new().add_filter("Feature list", &["txt", "csv", "jmp", "*"]).pick_file() else { return };
    let txt = match std::fs::read(&f) {
        Ok(b) => crate::util::decode_text_file(&b),
        Err(e) => {
            app.cls.status = format!("{}: {e}", f.display());
            return;
        }
    };
    let names = parse_feat_list(&txt);
    let src = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if names.len() < 2 {
        app.cls.status = format!("{src}: no column names found. Use one name per line, or a JMP column list.");
        return;
    }
    app.st.set("dt_featlist", json!({"src": src, "names": names}));
    app.cls.feat_list = Some(Some((src.clone(), names.clone())));
    set_mode(app, FeatMode::List);
    let (n, miss) = list_found(app);
    app.cls.status = format!("Feature list {src}: {} names, {n} found in the library{}.", names.len(), if miss.is_empty() { String::new() } else { format!(" ({} not found: see “Names not found…”)", miss.len()) });
}

fn columns_bar(app: &mut App, ui: &mut egui::Ui) {
    let m = mode(app);
    let list = feat_list(app).cloned();
    let n_used = columns(app).len();
    let nf = app.cls.nf;
    let n_all = nf + app.cls.num_fields.len();
    let n_ex = excl(app).len();
    let (found, miss) = list_found(app);
    ui.add_space(3.0);
    ui.horizontal(|ui| {
        ui.strong("Columns the tree may use");
        ui.label(RichText::new(format!("{n_used} columns")).weak());
    });
    let mut new_mode = m;
    let mut act_load = false;
    let mut act_clear = false;
    let mut act_miss = false;
    let mut act_ex = false;
    ui.horizontal_wrapped(|ui| {
        ui.radio_value(&mut new_mode, FeatMode::Isra, format!("ISRA feature columns only ({nf}; these have recipe numbers)"));
        if let Some((src, names)) = &list {
            ui.radio_value(&mut new_mode, FeatMode::List, format!("My feature list: {src} ({} names; {found} found in this library)", names.len()));
        }
        ui.radio_value(&mut new_mode, FeatMode::All, format!("All number columns ({n_all}; extra columns can't be written to a recipe)"));
        act_ex = ui.button(format!("Left out: {n_ex} name{}…", if n_ex == 1 { "" } else { "s" })).on_hover_text("Columns left out of the tree, by name").clicked();
        act_load = ui.button("Load feature list…").on_hover_text("A list of column names, e.g. the columns you put in JMP Partition (X, Factor)").clicked();
        if list.is_some() {
            act_clear = ui.button("Remove list").clicked();
            act_miss = ui.button("Names not found…").on_hover_text("Names in the list that are not number columns of this library").clicked();
        }
    });
    let gaps = app.cls.gap_fields;
    ui.label(
        RichText::new(format!(
            "Columns with empty cells are left out of the tree, because a recipe rule can't handle missing values{}.",
            if gaps > 0 { format!(" ({gaps} record field{} left out)", if gaps == 1 { "" } else { "s" }) } else { String::new() }
        ))
        .weak()
        .small(),
    );
    ui.add_space(2.0);
    if new_mode != m {
        set_mode(app, new_mode);
    }
    if act_ex {
        app.cls.excl_text = Some(excl(app).join("\n"));
    }
    if act_load {
        load_feat_list(app);
    }
    if act_clear {
        app.st.set("dt_featlist", J::Null);
        app.cls.feat_list = Some(None);
        if m == FeatMode::List {
            set_mode(app, FeatMode::Isra);
        }
        app.cls.status = "Feature list removed.".into();
    }
    if act_miss {
        let total = list.as_ref().map(|l| l.1.len()).unwrap_or(0);
        app.cls.missing_text = Some(if miss.is_empty() {
            "Every name in the list was found.".to_string()
        } else {
            format!("{} of {total} names have no matching number column. Names are matched ignoring case, spaces, and ² / mm² vs mm.\n\n{}", miss.len(), miss.join("\n"))
        });
    }
}

fn missing_window(app: &mut App, ctx: &egui::Context) {
    let Some(t) = app.cls.missing_text.clone() else { return };
    let mut open = true;
    let mut close = false;
    egui::Window::new("Names from the list that are not number columns").open(&mut open).collapsible(false).default_width(460.0).show(ctx, |ui| {
        egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| ui.label(RichText::new(&t).monospace()));
        close = ui.button("Close").clicked();
    });
    if !open || close {
        app.cls.missing_text = None;
    }
}

fn fs_hex(app: &App) -> Option<String> {
    app.cls.rows.iter().find(|r| !app.cls.off.contains(&r.target)).map(|r| r.fs_hex.clone()).filter(|s| !s.is_empty())
}

fn cond_text(t: &Tree, c: &dtree::Cond) -> String {
    format!("{} {} {}", t.names[c.k], if c.gt { ">" } else { "<" }, fmt(c.t))
}

// ---------------------------------------------------------------- tab

pub fn ui(app: &mut App, ctx: &egui::Context, ui: &mut egui::Ui) {
    load(app);
    test_hooks(app);
    if crate::simtab::shown(app) && has_data(app) {
        crate::simtab::view(app, ctx, ui);
        return;
    }
    egui::SidePanel::left("clsleft").resizable(true).default_width(230.0).min_width(180.0).max_width(360.0).show_inside(ui, |ui| left(app, ui));
    if !has_data(app) {
        egui::CentralPanel::default().show_inside(ui, |ui| {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.label("The decision tree learns from the defects of a library. Open or make one in the Library tab first, or open a defect list CSV (left).");
                if ui.button("Go to Library").clicked() {
                    app.tab = crate::app::Tab::Library;
                }
            });
        });
        return;
    }
    if app.cls.loading {
        egui::CentralPanel::default().show_inside(ui, |ui| {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| ui.label(if app.cls.csv.is_some() { "Reading the CSV file…" } else { "Reading the feature values of the library…" }));
        });
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
        return;
    }
    if let Some(e) = app.cls.csv_err.clone() {
        egui::CentralPanel::default().show_inside(ui, |ui| {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| ui.label(RichText::new(e).color(Color32::from_rgb(0xd6, 0x3a, 0x3a))));
        });
        return;
    }
    egui::TopBottomPanel::top("clscols").show_inside(ui, |ui| columns_bar(app, ui));
    missing_window(app, ctx);
    excl_window(app, ctx);
    rebuild_if_needed(app);
    let no_cols = app.cls.nf > 0 && columns(app).is_empty();
    let msg = match &app.cls.tree {
        None if no_cols => Some("No usable feature columns. Choose “All number columns”, load another feature list, or check the names left out.".to_string()),
        None => Some("The decision tree learns from defects that have a target type and feature values. Put at least two defects with features into the library (Library tab), then come back here.".to_string()),
        Some(t) if t.classes.len() < 2 => Some(format!("All {} defects are in {}. The tree needs at least two different target types.", t.n, t.classes[0])),
        _ => None,
    };
    if let Some(m) = msg {
        egui::CentralPanel::default().show_inside(ui, |ui| {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| ui.label(m));
        });
        return;
    }
    egui::TopBottomPanel::top("clstop").show_inside(ui, |ui| toolbar(app, ui));
    egui::SidePanel::right("clsright").resizable(true).default_width(400.0).min_width(300.0).max_width(700.0).show_inside(ui, |ui| right(app, ui));
    egui::CentralPanel::default().show_inside(ui, |ui| tree_view(app, ui));
    write_window(app, ctx);
}

fn left(app: &mut App, ui: &mut egui::Ui) {
    ui.strong("Data");
    let mut pick_csv = false;
    let mut use_lib = false;
    ui.horizontal(|ui| {
        let lib = app.cls.csv.is_none();
        if ui.radio(lib, "Library").on_hover_text("The defects of the library open in the Library tab").clicked() && !lib {
            use_lib = true;
        }
        if ui.radio(!lib, "CSV file…").on_hover_text("One or more defect list CSV files (Ctrl/Shift to pick several; they are joined, with the same feature columns): Export CSV of the image list, Defect list with features of the Library tab, or an ISRA DataViewer CSV. No images; target type = the “Target type” column, else the scanner's type.").clicked() {
            pick_csv = true;
        }
    });
    if pick_csv {
        let mut dlg = rfd::FileDialog::new().set_title("Defect list CSV").add_filter("CSV", &["csv"]);
        if let Some(d) = app.st.str("cls_csv_dir").filter(|d| std::path::Path::new(d).is_dir()) {
            dlg = dlg.set_directory(d);
        }
        if let Some(f) = dlg.pick_files().filter(|f| !f.is_empty()) {
            if let Some(par) = f[0].parent() {
                app.st.set("cls_csv_dir", json!(par.display().to_string()));
            }
            set_csv(app, Some(f));
        }
    }
    if use_lib {
        set_csv(app, None);
    }
    if let Some(c) = &app.cls.csv {
        ui.label(&c.name).on_hover_text(c.files.iter().map(|f| f.display().to_string()).collect::<Vec<_>>().join("\n"));
        ui.label(RichText::new(format!("{} defects, {} with feature values", c.total, app.cls.rows.len())).weak().small());
        if !c.note.is_empty() {
            ui.label(RichText::new(&c.note).weak().small());
        }
        if ui.small_button("Reload").on_hover_text("Read the files again (after editing them)").clicked() {
            let p = c.files.clone();
            set_csv(app, Some(p));
        }
    } else {
        let Some(l) = &app.lib.lib else {
            ui.label(RichText::new("No library open.").weak());
            return;
        };
        ui.label(&l.name);
        ui.label(RichText::new(format!("{} defects, {} with feature values", l.entries.len(), app.cls.rows.len())).weak().small());
    }
    if app.cls.no_feats > 0 {
        ui.label(RichText::new(format!("{} without feature values are left out.", app.cls.no_feats)).weak().small());
    }
    if ui.button(RichText::new("Simulate recipe…").strong()).on_hover_text("Run the type rules of a recipe (.xml) on these defects, like FS5D_Simulator").clicked() {
        crate::simtab::open(app);
    }
    ui.separator();
    ui.horizontal(|ui| {
        ui.strong("Target types");
        if ui.small_button("All").clicked() {
            app.cls.off.clear();
        }
        if ui.small_button("None").clicked() {
            app.cls.off = app.cls.rows.iter().map(|r| r.target.clone()).collect();
        }
    });
    let mut cnt: BTreeMap<String, usize> = BTreeMap::new();
    for r in &app.cls.rows {
        *cnt.entry(r.target.clone()).or_default() += 1;
    }
    let mut cnt: Vec<(String, usize)> = cnt.into_iter().collect();
    cnt.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    egui::ScrollArea::vertical().show(ui, |ui| {
        for (t, n) in cnt {
            let mut on = !app.cls.off.contains(&t);
            if ui.checkbox(&mut on, format!("{t}  ({n})")).changed() {
                if on {
                    app.cls.off.remove(&t);
                } else {
                    app.cls.off.insert(t);
                }
            }
        }
    });
    ui.separator();
    ui.label(RichText::new("Only the checked target types are used to grow the tree. Changing the data starts a new tree.").weak().small());
    if !app.cls.status.is_empty() {
        ui.separator();
        ui.label(RichText::new(&app.cls.status).small());
    }
}

fn toolbar(app: &mut App, ui: &mut egui::Ui) {
    let mut o = opt(app);
    ui.add_space(3.0);
    ui.horizontal_wrapped(|ui| {
        let t = app.cls.tree.as_mut().unwrap();
        if ui.button("Split").on_hover_text("Split the leaf with the highest LogWorth").clicked() {
            match t.split_best() {
                Some(n) => app.cls.sel = n,
                None => app.cls.status = "No leaf can be split further with these limits (min size, max depth, min LogWorth).".into(),
            }
        }
        if ui.button("Prune").on_hover_text("Remove the split with the lowest LogWorth").clicked() {
            match t.prune_worst() {
                Some(n) => app.cls.sel = n,
                None => app.cls.status = "Nothing to prune.".into(),
            }
        }
        if ui.button("Go").on_hover_text("Keep splitting while a split meets the limits").clicked() {
            let mut n = 0;
            while n < 200 {
                match t.split_best() {
                    Some(x) => {
                        app.cls.sel = x;
                        n += 1
                    }
                    None => break,
                }
            }
            app.cls.status = if n > 0 { format!("Go: made {n} split{}; {} leaves.", if n == 1 { "" } else { "s" }, t.leaves().len()) } else { "No split meets the limits.".into() };
        }
        let reset = ui.button("Reset").clicked();
        ui.separator();
        let mut ch = false;
        ui.label("Minimum size split");
        ch |= ui.add(egui::DragValue::new(&mut o.min).range(1..=100000)).changed();
        ui.label("Max depth");
        ch |= ui.add(egui::DragValue::new(&mut o.depth).range(1..=30)).changed();
        ui.label("Min LogWorth");
        ch |= ui.add(egui::DragValue::new(&mut o.lw).range(0.0..=1000.0).speed(0.1)).changed();
        ui.separator();
        let used = app.cls.tree.as_ref().unwrap().use_.len();
        ui.label(RichText::new(format!("{used} columns used")).weak()).on_hover_text("Columns the tree can split on (constant columns are left out)");
        if ui.button("Tree report (.xlsx)").clicked() {
            report(app);
        }
        if ui.button(RichText::new("Write to recipe…").strong()).clicked() {
            open_write(app);
        }
        if ch {
            app.cls.opt = Some(o);
            app.st.set("dt_opt", json!({"min": o.min, "depth": o.depth, "lw": o.lw}));
            if let Some(t) = app.cls.tree.as_mut() {
                t.opt = o;
                t.reset_best();
            }
        }
        if reset {
            build(app);
            app.cls.status.clear();
        }
    });
    let t = app.cls.tree.as_ref().unwrap();
    let st = t.stats();
    ui.horizontal_wrapped(|ui| {
        ui.label(format!("Defects {}", t.n));
        ui.label(format!("Classes {}", t.classes.len()));
        ui.label(format!("Leaves {}", st.leaves));
        ui.label(format!("Training accuracy {:.1}%", st.acc * 100.0));
        ui.label(format!("Entropy R² {:.3}", st.r2));
        ui.separator();
        for (k, c) in t.classes.iter().enumerate() {
            let (r, _) = ui.allocate_exact_size(Vec2::new(10.0, 10.0), Sense::hover());
            ui.painter().rect_filled(r, 1.0, col(k));
            ui.label(format!("{c} {}", t.nodes[0].counts[k]));
        }
    });
    ui.add_space(2.0);
}

const BW: f32 = 240.0;
const BH: f32 = 76.0;
const GX: f32 = 12.0;
const GY: f32 = 30.0;

fn tree_view(app: &mut App, ui: &mut egui::Ui) {
    let t = app.cls.tree.as_ref().unwrap();
    if t.nodes.get(app.cls.sel).map(|n| n.dead).unwrap_or(true) {
        app.cls.sel = 0;
    }
    let mut pos: BTreeMap<usize, (f32, usize)> = BTreeMap::new();
    fn lay(t: &Tree, nd: usize, x: &mut f32, pos: &mut BTreeMap<usize, (f32, usize)>) -> f32 {
        let cx = match t.nodes[nd].kids {
            Some([a, b]) => {
                let l = lay(t, a, x, pos);
                let r = lay(t, b, x, pos);
                (l + r) / 2.0
            }
            None => {
                let c = *x + BW / 2.0;
                *x += BW + GX;
                c
            }
        };
        pos.insert(nd, (cx, t.nodes[nd].depth));
        cx
    }
    let mut x = 0.0;
    lay(t, 0, &mut x, &mut pos);
    let maxd = pos.values().map(|p| p.1).max().unwrap_or(0);
    let size = Vec2::new(x.max(BW), (maxd + 1) as f32 * (BH + GY));
    let mut click = None;
    egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
        let (rect, _) = ui.allocate_exact_size(size + Vec2::splat(8.0), Sense::hover());
        let o = rect.min + Vec2::splat(4.0);
        let p = ui.painter_at(rect);
        let vis = ui.visuals().clone();
        let want_scroll = app.cls.scroll_sel != Some(app.cls.sel);
        let boxr = |nd: usize| {
            let (cx, d) = pos[&nd];
            Rect::from_min_size(Pos2::new(o.x + cx - BW / 2.0, o.y + d as f32 * (BH + GY)), Vec2::new(BW, BH))
        };
        for (&nd, _) in &pos {
            if let Some([a, b]) = t.nodes[nd].kids {
                let r = boxr(nd);
                for k in [a, b] {
                    let rk = boxr(k);
                    p.line_segment([r.center_bottom(), rk.center_top()], Stroke::new(1.0f32, vis.weak_text_color()));
                }
            }
        }
        for (&nd, _) in &pos {
            let n = &t.nodes[nd];
            let r = boxr(nd);
            let resp = ui.interact(r, ui.id().with(("dtn", nd)), Sense::click());
            if resp.clicked() {
                click = Some(nd);
            }
            let selc = nd == app.cls.sel;
            p.rect_filled(r, 4.0, if resp.hovered() { vis.widgets.hovered.bg_fill } else { vis.extreme_bg_color });
            p.rect_stroke(r, 4.0, Stroke::new(if selc { 2.0f32 } else { 1.0 }, if selc { vis.selection.stroke.color } else { vis.widgets.noninteractive.bg_stroke.color }), egui::StrokeKind::Inside);
            let big_n = n.idx.len().max(1);
            let pr = t.predict(nd);
            let f = egui::FontId::proportional(12.0);
            let fs = egui::FontId::proportional(11.0);
            let tc = vis.text_color();
            let wc = vis.weak_text_color();
            let cond = n.cond.map(|c| cond_text(t, &c)).unwrap_or_else(|| "All rows".into());
            p.text(r.min + Vec2::new(6.0, 4.0), egui::Align2::LEFT_TOP, clip(&cond, 34), f.clone(), tc);
            let meta = format!(
                "{}Count {}{}",
                if n.kids.is_none() { "LEAF · " } else { "" },
                n.idx.len(),
                n.split.as_ref().map(|s| format!(" · G² {:.2} · LogWorth {:.2}", s.g, s.lw)).unwrap_or_default()
            );
            p.text(r.min + Vec2::new(6.0, 21.0), egui::Align2::LEFT_TOP, meta, fs.clone(), wc);
            // class bar
            let bar = Rect::from_min_size(r.min + Vec2::new(6.0, 38.0), Vec2::new(BW - 12.0, 9.0));
            let mut bx = bar.min.x;
            for (k, &c) in n.counts.iter().enumerate() {
                if c == 0 {
                    continue;
                }
                let w = bar.width() * c as f32 / big_n as f32;
                p.rect_filled(Rect::from_min_size(Pos2::new(bx, bar.min.y), Vec2::new(w, bar.height())), 0.0, col(k));
                bx += w;
            }
            let mut top: Vec<(usize, usize)> = n.counts.iter().enumerate().filter(|x| *x.1 > 0).map(|(k, &c)| (c, k)).collect();
            top.sort_by(|a, b| b.0.cmp(&a.0));
            let lab: Vec<String> = top.iter().take(3).map(|&(c, k)| format!("{} {} ({}%)", t.classes[k], c, (c as f64 / big_n as f64 * 100.0).round())).collect();
            p.text(r.min + Vec2::new(6.0, 52.0), egui::Align2::LEFT_TOP, clip(&lab.join(" · "), 44), fs, if top.first().map(|x| x.1) == Some(pr) { col(pr) } else { tc });
            resp.on_hover_text(lab.join("\n"));
        }
        if want_scroll && pos.contains_key(&app.cls.sel) {
            ui.scroll_to_rect(boxr(app.cls.sel), Some(egui::Align::Center));
        }
    });
    app.cls.scroll_sel = Some(app.cls.sel);
    if let Some(n) = click {
        app.cls.sel = n;
        app.cls.scroll_sel = Some(n); // already in view
        app.cls.cand_sel = None;
    }
}

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        s.chars().take(n - 1).collect::<String>() + "…"
    }
}

fn right(app: &mut App, ui: &mut egui::Ui) {
    let sel = app.cls.sel;
    let (cands, is_leaf, cap) = {
        let t = app.cls.tree.as_mut().unwrap();
        let n = &t.nodes[sel];
        let cap = format!("{} · Count {}", n.cond.map(|c| cond_text(t, &c)).unwrap_or_else(|| "All rows".into()), n.idx.len());
        let leaf = n.kids.is_none();
        (if leaf { t.candidates(sel, 15) } else { vec![] }, leaf, cap)
    };
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.strong("Selected node");
        ui.label(RichText::new(cap).weak());
        let mut do_split: Option<Cand> = None;
        let mut prune = false;
        ui.horizontal(|ui| {
            if !is_leaf {
                prune = ui.button("Prune below this node").clicked();
            } else {
                if ui.add_enabled(!cands.is_empty(), egui::Button::new("Split this node (best)")).clicked() {
                    do_split = cands.first().cloned();
                }
                if ui.add_enabled(app.cls.cand_sel.is_some(), egui::Button::new("Split by selected candidate")).clicked() {
                    do_split = app.cls.cand_sel.and_then(|i| cands.get(i).cloned());
                }
            }
        });
        if is_leaf {
            if cands.is_empty() {
                ui.label(RichText::new(format!("No split possible here (pure node, or fewer than 2 × {} defects).", opt(app).min)).weak());
            } else {
                let t = app.cls.tree.as_ref().unwrap();
                egui::Grid::new("cands").striped(true).num_columns(4).show(ui, |ui| {
                    ui.strong("Candidate");
                    ui.strong("Cut");
                    ui.strong("G²");
                    ui.strong("LogWorth");
                    ui.end_row();
                    for (i, c) in cands.iter().enumerate() {
                        let on = app.cls.cand_sel == Some(i);
                        if ui.selectable_label(on, clip(&t.names[c.k], 34)).on_hover_text(&t.names[c.k]).clicked() {
                            app.cls.cand_sel = Some(i);
                        }
                        ui.label(fmt(c.t));
                        ui.label(format!("{:.2}", c.g));
                        ui.label(format!("{:.2}", c.lw));
                        ui.end_row();
                    }
                });
            }
        }
        let t = app.cls.tree.as_mut().unwrap();
        if prune {
            t.prune(sel);
        }
        if let Some(c) = do_split {
            t.split(sel, &c);
            app.cls.cand_sel = None;
        }
        let t = app.cls.tree.as_ref().unwrap();
        ui.separator();
        let leaves = t.leaves();
        ui.horizontal(|ui| {
            ui.strong("Leaf report");
            ui.label(RichText::new(format!("{} leaves", leaves.len())).weak());
        });
        let mut pick = None;
        egui::Grid::new("leaves").striped(true).num_columns(4).show(ui, |ui| {
            ui.strong("#");
            ui.strong("Predicted");
            ui.strong("Count");
            ui.strong("Purity");
            ui.end_row();
            for (i, &lf) in leaves.iter().enumerate() {
                let p = t.predict(lf);
                let n = t.nodes[lf].idx.len();
                let path: Vec<String> = t.path(lf).iter().map(|c| cond_text(t, c)).collect();
                let path = if path.is_empty() { "All rows".into() } else { path.join("  AND  ") };
                if ui.selectable_label(app.cls.sel == lf, format!("{}", i + 1)).on_hover_text(&path).clicked() {
                    pick = Some(lf);
                }
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(9.0, 9.0), Sense::hover());
                    ui.painter().rect_filled(r, 0.0, col(p));
                    ui.label(&t.classes[p]);
                });
                ui.label(n.to_string());
                ui.label(format!("{}%", (t.nodes[lf].counts[p] as f64 / n.max(1) as f64 * 100.0).round()));
                ui.end_row();
            }
        });
        ui.separator();
        ui.horizontal(|ui| {
            ui.strong("Confusion (training)");
            ui.label(RichText::new("rows actual, columns predicted").weak());
        });
        let st = t.stats();
        egui::ScrollArea::horizontal().id_salt("cmh").show(ui, |ui| {
            egui::Grid::new("cm").striped(true).show(ui, |ui| {
                ui.label("");
                for c in &t.classes {
                    ui.strong(clip(c, 12)).on_hover_text(c);
                }
                ui.end_row();
                for (k, r) in st.cm.iter().enumerate() {
                    ui.strong(clip(&t.classes[k], 18));
                    for (j, &v) in r.iter().enumerate() {
                        let s = if v == 0 { RichText::new("·").weak() } else if j == k { RichText::new(v.to_string()).color(Color32::from_rgb(0x2c, 0xa0, 0x2c)) } else { RichText::new(v.to_string()).color(Color32::from_rgb(0xd6, 0x27, 0x28)) };
                        ui.label(s);
                    }
                    ui.end_row();
                }
            });
        });
        ui.separator();
        ui.label(RichText::new("Splits use the same measure as JMP Partition: the G² (likelihood-ratio chi-square) drop, ranked by LogWorth = −log10(p). Accuracy is measured on the same defects the tree learned from, so check it on new defects before trusting a rule.").weak().small());
        if let Some(lf) = pick {
            app.cls.sel = lf;
            app.cls.cand_sel = None;
        }
    });
}

fn excl_window(app: &mut App, ctx: &egui::Context) {
    let Some(mut txt) = app.cls.excl_text.take() else { return };
    let mut open = true;
    let mut apply = false;
    let mut cancel = false;
    egui::Window::new("Columns left out of the tree").open(&mut open).collapsible(false).default_width(420.0).show(ctx, |ui| {
        ui.label(RichText::new("One column name per line, exactly as in the feature list. Constant columns are left out automatically. IDs such as Hw.BlobId should stay out.").weak());
        egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
            ui.add(egui::TextEdit::multiline(&mut txt).code_editor().desired_rows(12).desired_width(f32::INFINITY));
        });
        ui.horizontal(|ui| {
            apply = ui.button("Apply").clicked();
            cancel = ui.button("Cancel").clicked();
        });
    });
    if apply {
        let v: Vec<String> = txt.lines().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        let mut seen = BTreeSet::new();
        let v: Vec<String> = v.into_iter().filter(|s| seen.insert(s.clone())).collect();
        app.st.set("dt_excl", json!(v));
        app.cls.excl = Some(v);
        app.cls.sig.clear();
        app.cls.tree = None;
        return;
    }
    if open && !cancel {
        app.cls.excl_text = Some(txt);
    }
}

fn stamp() -> String {
    crate::library::now_text().chars().filter(|c| c.is_ascii_digit()).take(12).enumerate().fold(String::new(), |mut s, (i, c)| {
        if i == 8 {
            s.push('_');
        }
        s.push(c);
        s
    })
}

fn report(app: &mut App) {
    let fm = tree_fnums(app);
    let o = opt(app);
    let t = app.cls.tree.as_ref().unwrap();
    let st = t.stats();
    let leaves = t.leaves();
    let mut lr = Sheet { name: "Leaf Report".into(), head: vec!["Leaf".into(), "Predicted class".into(), "Count".into(), "Purity %".into()], rows: vec![] };
    lr.head.extend(t.classes.iter().cloned());
    lr.head.push("Rule".into());
    for (i, &lf) in leaves.iter().enumerate() {
        let n = &t.nodes[lf];
        let p = t.predict(lf);
        let big_n = n.idx.len();
        let mut r = vec![Cell::N((i + 1) as f64), Cell::S(t.classes[p].clone()), Cell::N(big_n as f64), Cell::N(((n.counts[p] as f64 / big_n as f64 * 100.0) * 10.0).round() / 10.0)];
        r.extend(n.counts.iter().map(|&c| Cell::N(c as f64)));
        r.push(Cell::S(t.path(lf).iter().map(|c| cond_text(t, c)).collect::<Vec<_>>().join(" AND ")));
        lr.rows.push(r);
    }
    let sp = Sheet {
        name: "Splits".into(),
        head: ["Node", "Depth", "Feature", "F number", "Cut", "G²", "LogWorth", "Count"].iter().map(|s| s.to_string()).collect(),
        rows: t
            .nodes
            .iter()
            .filter(|x| !x.dead && x.split.is_some())
            .map(|x| {
                let s = x.split.as_ref().unwrap();
                vec![
                    Cell::N(x.id as f64),
                    Cell::N(x.depth as f64),
                    Cell::S(t.names[s.k].clone()),
                    fk(&fm, s.k).map(|v| Cell::N(v as f64)).unwrap_or(Cell::S(String::new())),
                    Cell::N(s.t),
                    Cell::N((s.g * 1000.0).round() / 1000.0),
                    Cell::N((s.lw * 1000.0).round() / 1000.0),
                    Cell::N(x.idx.len() as f64),
                ]
            })
            .collect(),
    };
    let mut cm = Sheet { name: "Confusion".into(), head: vec!["Actual \\ Predicted".into()], rows: vec![] };
    cm.head.extend(t.classes.iter().cloned());
    for (k, r) in st.cm.iter().enumerate() {
        let mut row = vec![Cell::S(t.classes[k].clone())];
        row.extend(r.iter().map(|&v| Cell::N(v as f64)));
        cm.rows.push(row);
    }
    let desc = match &app.cls.csv {
        Some(c) => format!("CSV {}", c.files.iter().map(|f| f.display().to_string()).collect::<Vec<_>>().join("; ")),
        None => app.lib.lib.as_ref().map(|l| format!("{} {}", l.name, l.description).trim().to_string()).unwrap_or_default(),
    };
    let info = Sheet {
        name: "Settings".into(),
        head: vec!["Item".into(), "Value".into()],
        rows: vec![
            vec![Cell::S("Defects".into()), Cell::N(t.n as f64)],
            vec![Cell::S("Leaves".into()), Cell::N(st.leaves as f64)],
            vec![Cell::S("Training accuracy %".into()), Cell::N((st.acc * 10000.0).round() / 100.0)],
            vec![Cell::S("Entropy R²".into()), Cell::N((st.r2 * 10000.0).round() / 10000.0)],
            vec![Cell::S("Minimum size split".into()), Cell::N(o.min as f64)],
            vec![Cell::S("Max depth".into()), Cell::N(o.depth as f64)],
            vec![Cell::S("Min LogWorth".into()), Cell::N(o.lw)],
            vec![Cell::S("Features used".into()), Cell::N(t.use_.len() as f64)],
            vec![Cell::S("Description".into()), Cell::S(desc)],
        ],
    };
    let data = recipe::xlsx(&[lr, sp, cm, info]);
    let name = format!("ISRA_decision_tree_{}.xlsx", stamp());
    let mut dlg = rfd::FileDialog::new().add_filter("Excel", &["xlsx"]).set_file_name(&name);
    if let Some(d) = app.lib.lib.as_ref().map(|l| l.dir.clone()) {
        dlg = dlg.set_directory(d);
    }
    let Some(f) = dlg.save_file() else { return };
    app.cls.status = match std::fs::write(&f, data) {
        Ok(_) => format!("Saved {}: {} leaves.", f.display(), st.leaves),
        Err(e) => format!("Could not save {}: {e}", f.display()),
    };
}

// ---------------------------------------------------------------- write to recipe

fn open_write(app: &mut App) {
    let t = app.cls.tree.as_ref().unwrap();
    let leaves = t.leaves();
    if leaves.len() < 2 {
        app.cls.status = "Split the tree at least once before writing it to a recipe.".into();
        return;
    }
    let pred = predicted(t);
    let cls = if pred.iter().any(|c| c == "Void") { "Void".to_string() } else { pred[0].clone() };
    app.cls.write = Some(WriteUi { cls, blk: -1, chosen: None, nc: None, fnum_edit: BTreeMap::new() });
}

fn predicted(t: &Tree) -> Vec<String> {
    let mut v: Vec<String> = vec![];
    for lf in t.leaves() {
        let c = &t.classes[t.predict(lf)];
        if !v.contains(c) {
            v.push(c.clone());
        }
    }
    v
}

fn choose_recipe(app: &mut App) {
    let mut dlg = rfd::FileDialog::new().add_filter("ISRA type recipe", &["xml"]);
    if let Some(p) = app.st.str("dt_recipe_dir").filter(|p| std::path::Path::new(p).is_dir()) {
        dlg = dlg.set_directory(p);
    }
    let Some(f) = dlg.pick_file() else { return };
    set_recipe(app, f);
}

fn set_recipe(app: &mut App, f: PathBuf) {
    match std::fs::read(&f) {
        Ok(b) => {
            if let Some(r) = &app.cls.recipe {
                if !r.pend.is_empty() {
                    app.cls.status = format!("{} applied change(s) were not exported and were dropped because another recipe was chosen.", r.pend.len());
                }
            }
            if let Some(d) = f.parent() {
                app.st.set("dt_recipe_dir", json!(d.to_string_lossy()));
            }
            app.cls.recipe = Some(Recipe { name: f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), path: f, text: crate::util::decode_text_file(&b), pend: vec![] });
            if let Some(w) = app.cls.write.as_mut() {
                w.blk = -1;
                w.nc = None;
            }
        }
        Err(e) => app.cls.status = format!("{}: {e}", f.display()),
    }
}

fn rule_text(t: &Tree, rule: &[dtree::RuleItem], fm: &BTreeMap<usize, i64>) -> String {
    rule.iter()
        .map(|c| {
            let nm = format!("{} {}", fk(fm, c.k).map(|f| format!("F{f}")).unwrap_or_else(|| "F?".into()), t.names[c.k]);
            match c.e {
                "4" => format!("{} ≤ {} ≤ {}", fmt(c.lo), nm, fmt(c.hi)),
                "2" => format!("{} > {}", nm, fmt(c.lo)),
                _ => format!("{} < {}", nm, fmt(c.hi)),
            }
        })
        .collect::<Vec<_>>()
        .join("\n   AND ")
}

fn write_window(app: &mut App, ctx: &egui::Context) {
    let Some(mut w) = app.cls.write.take() else { return };
    let fm = tree_fnums(app);
    let fsh = fs_hex(app);
    let mode_replace = app.st.str("dt_mode").as_deref() == Some("replace");
    let mut cmt = app.st.str("dt_cmt").unwrap_or_default();
    let t = app.cls.tree.as_ref().unwrap();
    let pred = predicted(t);
    if !pred.contains(&w.cls) {
        w.cls = pred[0].clone();
    }
    // the recipe as it is now (with applied changes)
    let mut perr = None;
    let doc: Option<Doc> = app.cls.recipe.as_ref().and_then(|r| match recipe::parse(&r.text) {
        Ok(d) => Some(d),
        Err(e) => {
            perr = Some(format!("{}: {e}", r.name));
            None
        }
    });
    let si = doc.as_ref().and_then(|d| recipe::set_index(d, fsh.as_deref()));
    let blocks = match (&doc, si) {
        (Some(d), Some(si)) => recipe::blocks(d, si),
        _ => vec![],
    };
    let leaves: Vec<usize> = t.leaves().into_iter().filter(|&lf| t.classes[t.predict(lf)] == w.cls).collect();
    if w.chosen.as_ref().map(|c| c.0 != w.cls).unwrap_or(true) {
        w.chosen = Some((w.cls.clone(), leaves.iter().copied().collect()));
    }
    let same: Vec<&recipe::Block> = blocks.iter().filter(|b| b.name.to_lowercase() == w.cls.to_lowercase()).collect();
    if w.blk != 0 && !blocks.iter().any(|b| b.prio as i64 == w.blk) {
        w.blk = if let Some(b) = same.first() { b.prio as i64 } else if doc.is_some() && si.is_some() { 0 } else { -1 };
    }
    let bsel = blocks.iter().find(|b| b.prio as i64 == w.blk).cloned();
    if w.nc.as_ref().map(|n| n.0 != w.cls).unwrap_or(true) {
        let sym = blocks.iter().filter_map(|b| b.symbol).max().map(|m| m + 1).unwrap_or(1);
        w.nc = Some((w.cls.clone(), w.cls.clone(), blocks.len() + 1, sym, true));
    }
    let nc = w.nc.clone().unwrap();
    let nc_err = if w.blk != 0 {
        String::new()
    } else if nc.1.trim().is_empty() {
        "Enter a name for the new class.".into()
    } else if blocks.iter().any(|b| b.name.to_lowercase() == nc.1.trim().to_lowercase()) {
        format!("A class named “{}” already exists: pick it in Block.", nc.1.trim())
    } else if !(nc.2 >= 1 && nc.2 <= blocks.len() + 1) {
        format!("Priority must be 1 to {}.", blocks.len() + 1)
    } else if nc.3 < 0 {
        "Symbol must be a whole number.".into()
    } else {
        String::new()
    };
    let chosen = w.chosen.as_ref().unwrap().1.clone();
    let use_: Vec<usize> = leaves.iter().copied().filter(|l| chosen.contains(l)).collect();
    let rules: Vec<Vec<dtree::RuleItem>> = use_.iter().map(|&l| dtree::leaf_rule(t, l)).collect();
    let mut feats: Vec<usize> = vec![];
    for r in &rules {
        for c in r {
            if !feats.contains(&c.k) {
                feats.push(c.k);
            }
        }
    }
    let missing: Vec<usize> = feats.iter().copied().filter(|&k| fk(&fm, k).is_none()).collect();
    let ready = doc.is_some() && si.is_some() && (bsel.is_some() || (w.blk == 0 && nc_err.is_empty())) && !rules.is_empty() && missing.is_empty();
    let pend: Vec<(String, String, String)> = app.cls.recipe.as_ref().map(|r| r.pend.clone()).unwrap_or_default();
    let done = |c: &str| pend.iter().any(|p| p.0 == c);
    let tgt = match &bsel {
        Some(b) => format!("{} at priority {}", b.name, b.prio),
        None if w.blk == 0 => format!("a new class “{}” at priority {}", nc.1.trim(), nc.2),
        None => String::new(),
    };
    let rec_name = app.cls.recipe.as_ref().map(|r| r.name.clone());

    let mut open = true;
    let mut act_choose = false;
    let mut act_apply = false;
    let mut act_export = false;
    let mut act_undo = false;
    let mut act_close = false;
    let mut act_load_fn = false;
    let mut act_tpl = false;
    let mut new_mode = mode_replace;
    let mut fn_set: Vec<(usize, Option<i64>)> = vec![];
    egui::Window::new("Write decision tree to recipe").open(&mut open).collapsible(false).default_size([760.0, 640.0]).vscroll(true).show(ctx, |ui| {
        egui::Grid::new("wform").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label("Recipe");
            ui.horizontal(|ui| {
                ui.strong(rec_name.clone().unwrap_or_else(|| "none chosen".into()));
                act_choose = ui.button("Choose recipe (.xml)…").clicked();
            });
            ui.end_row();
            ui.label("Leaves predicting");
            egui::ComboBox::from_id_salt("wcls").selected_text(&w.cls).width(220.0).show_ui(ui, |ui| {
                for c in &pred {
                    let lab = if done(c) { format!("{c}  ✔ applied") } else { c.clone() };
                    if ui.selectable_label(&w.cls == c, lab).clicked() {
                        w.cls = c.clone();
                        w.blk = -1;
                    }
                }
            });
            ui.end_row();
            ui.label("Block");
            if doc.is_some() && si.is_some() {
                let cur = match &bsel {
                    Some(b) => format!("{} · priority {} · {} rule{}", b.name, b.prio, b.rules, if b.rules == 1 { "" } else { "s" }),
                    None if w.blk == 0 => "+ New class…".into(),
                    None => "Choose a block…".into(),
                };
                egui::ComboBox::from_id_salt("wblk").selected_text(cur).width(320.0).show_ui(ui, |ui| {
                    for b in &blocks {
                        if ui.selectable_label(w.blk == b.prio as i64, format!("{} · priority {} · {} rule{}", b.name, b.prio, b.rules, if b.rules == 1 { "" } else { "s" })).clicked() {
                            w.blk = b.prio as i64;
                        }
                    }
                    if ui.selectable_label(w.blk == 0, "+ New class…").clicked() {
                        w.blk = 0;
                    }
                });
            } else if let Some(e) = &perr {
                ui.colored_label(crate::map::ERR, e);
            } else if doc.is_some() {
                ui.colored_label(crate::map::ERR, "This recipe has no defect type feature set (variant > saDefectTypeFeatureSet2).");
            } else {
                ui.label(RichText::new("Choose a recipe first.").weak());
            }
            ui.end_row();
            if w.blk == 0 {
                ui.label("New class");
                ui.horizontal(|ui| {
                    let n = w.nc.as_mut().unwrap();
                    ui.label("Name");
                    ui.add(egui::TextEdit::singleline(&mut n.1).desired_width(150.0));
                    ui.label("Priority");
                    ui.add(egui::DragValue::new(&mut n.2).range(1..=blocks.len() + 1));
                    ui.label("Symbol");
                    ui.add(egui::DragValue::new(&mut n.3).range(0..=100000));
                    ui.checkbox(&mut n.4, "Relevant for quality");
                });
                ui.end_row();
            }
            ui.label("Rules");
            egui::ComboBox::from_id_salt("wmode")
                .selected_text(if new_mode { "Replace the block's rules with the tree rules" } else { "Add the tree rules to the block's existing rules" })
                .width(320.0)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut new_mode, false, "Add the tree rules to the block's existing rules");
                    ui.selectable_value(&mut new_mode, true, "Replace the block's rules with the tree rules");
                });
            ui.end_row();
            ui.label("Comment");
            ui.add(egui::TextEdit::singleline(&mut cmt).hint_text("optional, written into each condition").desired_width(320.0));
            ui.end_row();
        });
        if doc.is_some() && si.is_some() && same.is_empty() {
            ui.label(RichText::new(format!(
                "This recipe has no block named “{}”. Make a new class, or pick the block the rules should go into.{}",
                w.cls,
                if w.blk == 0 { " Classes are checked in priority order and the first match wins, so put a new class before any catch-all class such as Other." } else { "" }
            )).weak());
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.strong(format!("Leaves predicting {}", w.cls));
            ui.label(RichText::new(format!("{} of {} selected → {} rule{}", use_.len(), leaves.len(), use_.len(), if use_.len() == 1 { "" } else { "s" })).weak());
        });
        egui::Grid::new("wleaves").striped(true).num_columns(4).show(ui, |ui| {
            ui.label("");
            ui.strong("Leaf path");
            ui.strong("Count");
            ui.strong("Purity");
            ui.end_row();
            for &lf in &leaves {
                let mut on = chosen.contains(&lf);
                if ui.checkbox(&mut on, "").on_hover_text("Use this leaf").changed() {
                    let c = &mut w.chosen.as_mut().unwrap().1;
                    if on {
                        c.insert(lf);
                    } else {
                        c.remove(&lf);
                    }
                }
                let path: Vec<String> = t.path(lf).iter().map(|c| cond_text(t, c)).collect();
                ui.allocate_ui(Vec2::new(520.0, 0.0), |ui| {
                    ui.set_min_width(520.0);
                    ui.add(egui::Label::new(path.join("  AND  ")).wrap());
                });
                let n = t.nodes[lf].idx.len();
                ui.label(n.to_string());
                ui.label(format!("{}%", (t.nodes[lf].counts[t.predict(lf)] as f64 / n.max(1) as f64 * 100.0).round()));
                ui.end_row();
            }
        });
        ui.separator();
        ui.horizontal(|ui| {
            ui.strong("Feature numbers");
            if missing.is_empty() {
                ui.label(RichText::new("all known").weak());
            } else {
                ui.colored_label(crate::map::ERR, format!("{} missing", missing.len()));
            }
            act_load_fn = ui.button("Load number list…").clicked();
            act_tpl = ui.button("Download template").on_hover_text("All feature names with the numbers known so far, to fill in and load back").clicked();
        });
        egui::Grid::new("wfn").striped(true).num_columns(2).show(ui, |ui| {
            ui.strong("Feature");
            ui.strong("Recipe number (F)");
            ui.end_row();
            for &k in &feats {
                ui.label(&t.names[k]);
                if app.cls.pos.get(k).copied().flatten().is_none() {
                    ui.colored_label(crate::map::ERR, "not an ISRA feature: can't be written");
                    ui.end_row();
                    continue;
                }
                let e = w.fnum_edit.entry(k).or_insert_with(|| fk(&fm, k).map(|v| v.to_string()).unwrap_or_default());
                let miss = fk(&fm, k).is_none();
                let r = ui.add(egui::TextEdit::singleline(e).desired_width(80.0).text_color_opt(miss.then_some(crate::map::ERR)));
                if r.lost_focus() || r.changed() {
                    let v = e.trim();
                    if v.is_empty() {
                        fn_set.push((k, None));
                    } else if let Ok(n) = v.trim_start_matches(['F', 'f']).parse::<i64>() {
                        if n >= 0 {
                            fn_set.push((k, Some(n)));
                        }
                    }
                }
                ui.end_row();
            }
        });
        ui.separator();
        ui.strong(if new_mode { "Rules that will replace the block" } else { "Rules that will be added to the block" });
        let txt = if rules.is_empty() { "(no leaves selected)".to_string() } else { rules.iter().enumerate().map(|(i, r)| format!("Rule {}: {}", i + 1, rule_text(t, r, &fm))).collect::<Vec<_>>().join("\n\n") };
        egui::Frame::new().fill(ui.visuals().extreme_bg_color).inner_margin(6.0).show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(txt).monospace().size(11.5)).wrap());
        });
        ui.separator();
        ui.horizontal(|ui| {
            ui.strong("Applied, not exported yet");
            ui.label(RichText::new(if pend.is_empty() { "none".to_string() } else { format!("{} change{}", pend.len(), if pend.len() == 1 { "" } else { "s" }) }).weak());
        });
        if pend.is_empty() {
            ui.label(RichText::new("Apply writes these rules into the open recipe here. Do it for each defect type, then Export once. The .xml file you chose is never changed.").weak());
        } else {
            for (i, p) in pend.iter().enumerate() {
                ui.label(format!("{}. {}", i + 1, p.2));
            }
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            act_apply = ui.add_enabled(ready, egui::Button::new(RichText::new("Apply").strong())).clicked();
            act_export = ui.add_enabled(!pend.is_empty() || ready, egui::Button::new(if pend.is_empty() && ready { "Apply and export (.xml)" } else { "Export recipe (.xml)" })).clicked();
            if !pend.is_empty() {
                act_undo = ui.button("Undo last").clicked();
            }
            act_close = ui.button("Close").clicked();
            let hint = if doc.is_none() {
                "Choose the recipe to edit.".to_string()
            } else if rules.is_empty() {
                "Select at least one leaf.".into()
            } else if !missing.is_empty() {
                "Fill in the missing feature numbers, or load a number list.".into()
            } else if w.blk < 0 {
                "Pick a block.".into()
            } else if !nc_err.is_empty() {
                nc_err.clone()
            } else if let (Some(b), true) = (&bsel, new_mode) {
                format!("Apply replaces the {} rules of {} with {}.", b.rules, tgt, rules.len())
            } else {
                format!(
                    "Apply adds {} rule{} to {}{}.",
                    rules.len(),
                    if rules.len() == 1 { "" } else { "s" },
                    tgt,
                    bsel.as_ref().map(|b| format!(", which keeps its {} existing rule{}", b.rules, if b.rules == 1 { "" } else { "s" })).unwrap_or_default()
                )
            };
            let extra = if doc.is_some() && done(&w.cls) { format!(" Rules for {} are already applied once: applying again adds them a second time.", w.cls) } else { String::new() };
            ui.label(RichText::new(hint + &extra).weak());
        });
    });

    // ---- actions (after drawing; the tree borrow ends here)
    if new_mode != mode_replace {
        app.st.set("dt_mode", json!(if new_mode { "replace" } else { "add" }));
    }
    if app.st.str("dt_cmt").unwrap_or_default() != cmt {
        app.st.set("dt_cmt", json!(cmt));
    }
    if !fn_set.is_empty() {
        let m = app.cls.fnum.get_or_insert_with(BTreeMap::new);
        let pos = app.cls.pos.clone();
        for (k, v) in fn_set {
            let Some(k) = pos.get(k).copied().flatten() else { continue };
            match v {
                Some(n) => {
                    m.insert(k, n);
                }
                None => {
                    m.remove(&k);
                }
            }
        }
        save_fnums(app);
    }
    if act_tpl {
        fnum_template(app);
    }
    if act_load_fn {
        if let Some(f) = rfd::FileDialog::new().add_filter("Feature numbers", &["csv", "txt"]).pick_file() {
            match std::fs::read(&f) {
                Ok(b) => {
                    let txt = crate::util::decode_text_file(&b);
                    app.cls.status = import_fnums(app, &txt);
                    w.fnum_edit.clear();
                }
                Err(e) => app.cls.status = e.to_string(),
            }
        }
    }
    if act_choose {
        choose_recipe(app);
        w.blk = -1;
        w.nc = None;
    }
    let do_apply = |app: &mut App, w: &mut WriteUi| -> bool {
        if !ready {
            return false;
        }
        let (Some(mut d), Some(si)) = (doc.clone_doc(), si) else { return false };
        let tgt = if w.blk == 0 { Target::New { name: nc.1.trim().to_string(), prio: nc.2, sym: nc.3, rel: nc.4 } } else { Target::Block(w.blk as usize) };
        let fm2 = fm.clone();
        let els: Vec<recipe::El> = rules.iter().map(|r| recipe::rule_el(r, &|k| fk(&fm2, k), &cmt)).collect();
        match recipe::apply(&mut d, si, &tgt, new_mode, els) {
            Ok((name, prio, total)) => {
                let r = app.cls.recipe.as_mut().unwrap();
                let prev = std::mem::replace(&mut r.text, recipe::serialize(&d));
                let made = if w.blk == 0 { "new class, " } else { "" };
                let what = if new_mode { format!("rules replaced by {}", rules.len()) } else { format!("{} rule{} added", rules.len(), if rules.len() == 1 { "" } else { "s" }) };
                let msg = format!("{} → {} ({}priority {}): {}, {} now", w.cls, name, made, prio, what, total);
                r.pend.push((w.cls.clone(), prev, msg.clone()));
                app.cls.status = format!("Applied to {} here, not exported yet: {}.", r.name, msg);
                w.blk = -1;
                w.nc = None;
                true
            }
            Err(e) => {
                app.cls.status = e;
                false
            }
        }
    };
    if act_apply && do_apply(app, &mut w) {
        let pend: Vec<String> = app.cls.recipe.as_ref().map(|r| r.pend.iter().map(|p| p.0.clone()).collect()).unwrap_or_default();
        if let Some(next) = pred.iter().find(|c| !pend.contains(c) && **c != w.cls) {
            w.cls = next.clone();
        }
    }
    if act_export {
        let has = app.cls.recipe.as_ref().map(|r| !r.pend.is_empty()).unwrap_or(false);
        if has || do_apply(app, &mut w) {
            if export(app) {
                open = false;
            }
        }
    }
    if act_undo {
        if let Some(r) = app.cls.recipe.as_mut() {
            if let Some((c, prev, msg)) = r.pend.pop() {
                r.text = prev;
                w.cls = c;
                w.blk = -1;
                w.nc = None;
                app.cls.status = format!("Undone: {msg}.");
            }
        }
    }
    if open && !act_close {
        app.cls.write = Some(w);
    }
}

trait CloneDoc {
    fn clone_doc(&self) -> Option<Doc>;
}
impl CloneDoc for Option<Doc> {
    fn clone_doc(&self) -> Option<Doc> {
        self.as_ref().map(|d| Doc { root: d.root.clone(), prolog: d.prolog.clone() })
    }
}

/// Save the edited recipe under a new name. Never over the chosen file.
fn export(app: &mut App) -> bool {
    let Some(r) = &app.cls.recipe else { return false };
    let base = r.name.strip_suffix(".xml").or_else(|| r.name.strip_suffix(".XML")).unwrap_or(&r.name).to_string();
    let name = format!("{base}_DT_{}.xml", stamp());
    let mut dlg = rfd::FileDialog::new().add_filter("ISRA recipe", &["xml"]).set_file_name(&name);
    if let Some(d) = r.path.parent() {
        dlg = dlg.set_directory(d);
    }
    let Some(f) = dlg.save_file() else { return false };
    export_to(app, f)
}

fn export_to(app: &mut App, f: PathBuf) -> bool {
    let Some(r) = &mut app.cls.recipe else { return false };
    let same = std::fs::canonicalize(&f).ok().zip(std::fs::canonicalize(&r.path).ok()).map(|(a, b)| a == b).unwrap_or(false) || f == r.path;
    if same {
        app.cls.status = "The chosen recipe is never overwritten: export under another name.".into();
        return false;
    }
    match std::fs::write(&f, r.text.as_bytes()) {
        Ok(_) => {
            let n = r.pend.len();
            let cls: Vec<String> = r.pend.iter().map(|p| p.0.clone()).collect();
            app.cls.status = format!("Saved {}: {} change{} ({}).", f.display(), n, if n == 1 { "" } else { "s" }, cls.join(", "));
            r.pend.clear();
            true
        }
        Err(e) => {
            app.cls.status = format!("Could not save {}: {e}", f.display());
            false
        }
    }
}

fn norm(s: &str) -> String {
    s.trim().to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ").replace('²', "2").replace('\u{fffd}', "2").replace("[mm2]", "[mm]")
}

fn names_list(app: &App) -> Vec<String> {
    if !app.cls.names.is_empty() {
        app.cls.names.clone()
    } else {
        crate::features::DEFAULT_NAMES_TXT.lines().map(String::from).collect()
    }
}

/// Feature number list: two columns (feature name, recipe number); CSV, semicolon, tab or "name = F123" lines.
fn import_fnums(app: &mut App, text: &str) -> String {
    let names = names_list(app);
    let mut by_name: BTreeMap<String, usize> = BTreeMap::new();
    for (k, n) in names.iter().enumerate() {
        by_name.entry(norm(n)).or_insert(k);
    }
    let is_num = |c: &str| {
        let c = c.trim();
        let c = c.strip_prefix(['F', 'f']).unwrap_or(c).trim();
        !c.is_empty() && c.bytes().all(|b| b.is_ascii_digit())
    };
    let mut n = 0;
    let mut unknown: Vec<String> = vec![];
    let mut set: Vec<(usize, i64)> = vec![];
    for line in text.trim_start_matches('\u{feff}').lines() {
        if line.trim().is_empty() {
            continue;
        }
        let mut cells: Vec<String> = if line.contains('\t') {
            line.split('\t').map(String::from).collect()
        } else if line.contains(';') && !line.contains(',') {
            line.split(';').map(String::from).collect()
        } else {
            crate::library::csv_line(line)
        };
        if cells.len() < 2 {
            let Some(p) = line.find(['=', ':']) else { continue };
            let (a, b) = (line[..p].trim(), line[p + 1..].trim());
            if !is_num(b) {
                continue;
            }
            cells = vec![a.to_string(), b.to_string()];
        }
        let cells: Vec<String> = cells.iter().map(|c| c.trim().to_string()).collect();
        let Some(ni) = cells.iter().position(|c| is_num(c) && !by_name.contains_key(&norm(c))) else { continue };
        let nm = cells.iter().enumerate().find(|(i, c)| *i != ni && !c.is_empty() && by_name.contains_key(&norm(c))).map(|x| x.1.clone());
        let Some(nm) = nm else {
            if let Some(c) = cells.iter().enumerate().find(|(i, c)| *i != ni && !c.is_empty() && !c.bytes().all(|b| b.is_ascii_digit())).map(|x| x.1) {
                let l = c.to_lowercase();
                if !["feature", "name", "number", "index"].iter().any(|w| l.contains(w)) {
                    unknown.push(c.clone());
                }
            }
            continue;
        };
        let v: i64 = cells[ni].trim().trim_start_matches(['F', 'f']).trim().parse().unwrap_or(0);
        set.push((by_name[&norm(&nm)], v));
        n += 1;
    }
    let m = app.cls.fnum.get_or_insert_with(BTreeMap::new);
    for (k, v) in set {
        m.insert(k, v);
    }
    save_fnums(app);
    if n > 0 {
        format!(
            "Loaded {n} feature numbers.{} They're kept on this PC for next time.",
            if unknown.is_empty() { String::new() } else { format!(" {} name{} didn't match the feature list (e.g. “{}”).", unknown.len(), if unknown.len() == 1 { "" } else { "s" }, unknown[0]) }
        )
    } else {
        "No feature numbers found. The file needs one feature per line: name and recipe number, separated by a comma, semicolon or tab.".into()
    }
}

fn csv_q(s: &str) -> String {
    if s.contains(['"', ',', '\r', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn fnum_template(app: &mut App) {
    let names = names_list(app);
    let fm = fnums(app).clone();
    let mut s = String::from("\u{feff}Feature name,Recipe number (F)\r\n");
    for (k, n) in names.iter().enumerate() {
        s += &format!("{},{}\r\n", csv_q(n), fnum_of(&fm, k).map(|v| v.to_string()).unwrap_or_default());
    }
    let Some(f) = rfd::FileDialog::new().add_filter("CSV", &["csv"]).set_file_name("ISRA_feature_numbers.csv").save_file() else { return };
    app.cls.status = match std::fs::write(&f, s) {
        Ok(_) => format!("Saved {}: fill in column B and load it back with Load number list.", f.display()),
        Err(e) => format!("Could not save {}: {e}", f.display()),
    };
}

/// For testing: FS5D_DT_GO=1 grows the tree at start, FS5D_DT_RECIPE=<xml> picks the recipe and opens
/// Write to recipe, FS5D_DT_EXPORT=<xml> applies once and exports there.
fn test_hooks(app: &mut App) {
    if app.cls.loading || app.cls.loaded_for.is_none() {
        return;
    }
    static ONCE: std::sync::Once = std::sync::Once::new();
    let mut run = false;
    ONCE.call_once(|| run = true);
    if !run {
        return;
    }
    rebuild_if_needed(app);
    if std::env::var("FS5D_DT_GO").is_ok() {
        if let Some(t) = app.cls.tree.as_mut() {
            while t.split_best().is_some() {}
        }
    }
    if let Ok(r) = std::env::var("FS5D_DT_RECIPE") {
        set_recipe(app, PathBuf::from(r));
        open_write(app);
        if let Ok(out) = std::env::var("FS5D_DT_EXPORT") {
            // apply the default choice for every predicted class (new class when the recipe has none), then export
            let t = app.cls.tree.as_ref().unwrap();
            let pred = predicted(t);
            let fm = tree_fnums(app);
            let fsh = fs_hex(app);
            for c in pred {
                let t = app.cls.tree.as_ref().unwrap();
                let rules: Vec<recipe::El> = t.leaves().into_iter().filter(|&l| t.classes[t.predict(l)] == c).map(|l| recipe::rule_el(&dtree::leaf_rule(t, l), &|k| fk(&fm, k), "dt")).collect();
                let r = app.cls.recipe.as_mut().unwrap();
                let Ok(mut d) = recipe::parse(&r.text) else { break };
                let Some(si) = recipe::set_index(&d, fsh.as_deref()) else { break };
                let b = recipe::blocks(&d, si);
                let tgt = match b.iter().find(|x| x.name.to_lowercase() == c.to_lowercase()) {
                    Some(x) => Target::Block(x.prio),
                    None => Target::New { name: c.clone(), prio: b.len() + 1, sym: b.iter().filter_map(|x| x.symbol).max().unwrap_or(0) + 1, rel: true },
                };
                if let Ok((name, prio, total)) = recipe::apply(&mut d, si, &tgt, false, rules) {
                    let prev = std::mem::replace(&mut r.text, recipe::serialize(&d));
                    r.pend.push((c.clone(), prev, format!("{c} → {name} (priority {prio}), {total} now")));
                }
            }
            export_to(app, PathBuf::from(out));
            eprintln!("dt export: {}", app.cls.status);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn csv_rows_dataviewer_layout() {
        let head: Vec<&str> = vec!["Date and Time", "Defect UUID", "Type Name", "Feature Set UUID", "Width", "Angle aligned BBox", "F a", "F b", "AI model", "Target type"];
        let text = format!(
            "{}\r\n2026.11.17 17:24:26,76fa8a09-90f2-480a-811b-37ab193e26ad,(T 338 / 11) Top_Tin,0f5d0000-0000-0000-0000-00009e070000,2.73,0.000,0.5,\"1\",,\r\nx,bbbb,Bubble,,1,0,1,2,m,Stone\r\nx,cccc,Bubble,,1,0,,,,\r\n",
            head.join(",")
        );
        let (rows, names, none, total, found) = super::read_csv_rows(&text).unwrap();
        assert_eq!(found, [true, true, true]);
        assert_eq!(names, vec!["F a", "F b"]);
        assert_eq!((rows.len(), none, total), (2, 1, 3));
        assert_eq!(rows[0].uuid, "76FA8A09-90F2-480A-811B-37AB193E26AD");
        assert_eq!((rows[0].scanner.as_str(), rows[0].target.as_str()), ("Top_Tin", "Top_Tin"));
        assert_eq!(rows[0].values, vec![0.5, 1.0]);
        assert_eq!(rows[0].fs_hex, "00005d0f00000000000000009e070000");
        assert_eq!(rows[0].fields.len(), 6);
        assert_eq!(rows[1].target, "Stone");
        assert!(super::read_csv_rows("a,b\r\n1,2\r\n").is_err());
    }

    #[test]
    fn feature_list_formats() {
        assert_eq!(super::parse_feat_list("\u{feff}:Core Width, :\"Area [mm²]\"n,\r\n:Dist. Length BB\nCore Width\n"), vec!["Core Width", "Area [mm²]", "Dist. Length BB"]);
        assert_eq!(super::parse_feat_list("a;b\tc"), vec!["a", "b", "c"]);
        assert_eq!(super::norm("  Area  [mm²] "), "area [mm]");
    }
}

/// The recipe of Write to recipe (with the applied, not exported changes): (file name, text, changes not exported).
pub(crate) fn current_recipe(app: &App) -> Option<(String, String, usize)> {
    app.cls.recipe.as_ref().map(|r| (r.name.clone(), r.text.clone(), r.pend.len()))
}

/// The library rows are read for the current version of the open library (not loading).
pub(crate) fn rows_ready(app: &App) -> bool {
    !app.cls.loading && data_key(app).is_some() && app.cls.loaded_for == data_key(app)
}
