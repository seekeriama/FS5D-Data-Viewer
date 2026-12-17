//! Simulate recipe view (Classification tab, English only; fills the whole tab, "← Decision tree" goes back):
//! run the type rules of a recipe (.xml) on the defects of the open library like FS5D_Simulator, and show the
//! result the way Dr. Schenk PHC shows a reclassification: Statistics (result × target matrix with Purity,
//! Accuracy and Classification Rate; a click on a cell filters), Defect List, Mosaic View, and the Checks that
//! the recipe numbers point at the right feature values (three levels, see simulate.rs).
use crate::app::App;
use crate::recipe::{Cell, Sheet};
use crate::simulate::{self as sim, AutoCheck, NumberingCheck, RuleSet, ValueCheck};
use eframe::egui::{self, Align2, Color32, FontId, Rect, RichText, Sense, Stroke, Vec2};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

const RED: Color32 = crate::app::ERR_C;
const AMBER: Color32 = crate::app::WARN_C;
const GREEN: Color32 = crate::app::OK_C;
/// matrix cells, like PHC: right = green, wrong = yellow, header = grey
const CELL_OK: Color32 = Color32::from_rgb(0xa8, 0xdc, 0x8c);
const CELL_BAD: Color32 = Color32::from_rgb(0xf3, 0xe4, 0x96);
const CELL_KPI: Color32 = Color32::from_rgb(0x8c, 0xd4, 0x78);
const WRONG_BG: Color32 = Color32::from_rgb(0xf4, 0xa6, 0xa6);
/// result of a defect that matches no rule set
pub const UNSPEC: &str = "Unspecified";

#[derive(Clone, PartialEq)]
enum Src {
    /// the recipe of Write to recipe, with its applied changes
    Write,
    File(PathBuf),
}

#[derive(Clone, Copy, PartialEq, Default)]
enum Tab {
    #[default]
    Stats,
    List,
    Mosaic,
    Checks,
}

struct ResRow {
    /// library entry key (thumbnails)
    key: usize,
    defect_id: i64,
    uuid: String,
    target: String,
    scanner: String,
    all: Vec<usize>,
}

impl ResRow {
    fn first(&self) -> Option<usize> {
        self.all.first().copied()
    }
}

struct Run {
    recipe: String,
    fs_hex: String,
    sets: Vec<RuleSet>,
    rows: Vec<ResRow>,
    auto: AutoCheck,
    /// number -> label for the recipe numbers used (app name, Toolkit list name)
    labels: Vec<(i64, usize, String, String)>,
    /// library / CSV (and its version) the rows were read from (a change runs the simulation again)
    data: Option<(PathBuf, u64)>,
}

impl Run {
    /// Simulated type of a row (Unspecified when no rule set matches).
    fn result(&self, x: &ResRow) -> &str {
        x.first().map(|k| self.sets[k].type_name.as_str()).unwrap_or(UNSPEC)
    }
    fn wrong(&self, x: &ResRow) -> bool {
        self.result(x) != x.target
    }
}

/// The matrix of the Statistics tab.
struct Stats {
    /// numbered classes (rows = result, columns = target)
    classes: Vec<String>,
    /// (result, target) -> defects
    m: BTreeMap<(usize, usize), usize>,
    row_tot: Vec<usize>,
    col_tot: Vec<usize>,
    /// defects of each target class that match no rule set
    unspec: Vec<usize>,
    /// defects of each result class whose target is not one of the classes (empty target)
    no_target: Vec<usize>,
    total: usize,
    correct: usize,
}

impl Stats {
    fn new(r: &Run) -> Stats {
        let mut set: BTreeSet<String> = BTreeSet::new();
        for x in &r.rows {
            if !x.target.is_empty() {
                set.insert(x.target.clone());
            }
            let s = r.result(x);
            if s != UNSPEC {
                set.insert(s.to_string());
            }
        }
        let mut classes: Vec<String> = set.into_iter().collect();
        classes.sort_by_key(|c| c.to_lowercase());
        let idx: BTreeMap<&str, usize> = classes.iter().enumerate().map(|(i, c)| (c.as_str(), i)).collect();
        let n = classes.len();
        let mut s = Stats { m: BTreeMap::new(), row_tot: vec![0; n], col_tot: vec![0; n], unspec: vec![0; n], no_target: vec![0; n], total: 0, correct: 0, classes: vec![] };
        for x in &r.rows {
            let res = r.result(x);
            match (idx.get(res).copied(), idx.get(x.target.as_str()).copied()) {
                (Some(a), Some(b)) => {
                    *s.m.entry((a, b)).or_default() += 1;
                    s.row_tot[a] += 1;
                    s.col_tot[b] += 1;
                    s.total += 1;
                    if a == b {
                        s.correct += 1;
                    }
                }
                (None, Some(b)) => s.unspec[b] += 1,
                (Some(a), None) => s.no_target[a] += 1,
                (None, None) => {}
            }
        }
        s.classes = classes;
        s
    }
    fn get(&self, a: usize, b: usize) -> usize {
        self.m.get(&(a, b)).copied().unwrap_or(0)
    }
    fn purity(&self, a: usize) -> Option<f64> {
        (self.row_tot[a] > 0).then(|| 100.0 * self.get(a, a) as f64 / self.row_tot[a] as f64)
    }
    fn accuracy(&self, b: usize) -> Option<f64> {
        (self.col_tot[b] > 0).then(|| 100.0 * self.get(b, b) as f64 / self.col_tot[b] as f64)
    }
    fn avg(v: impl Iterator<Item = Option<f64>>) -> Option<f64> {
        let v: Vec<f64> = v.flatten().collect();
        (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
    }
    /// Classification Rate (PHC): right / classified with a target class (Unspecified and no-target left out).
    fn rate(&self) -> Option<f64> {
        (self.total > 0).then(|| 100.0 * self.correct as f64 / self.total as f64)
    }
}

/// Colour of the big rate box: > 95 dark green, > 90 light green, > 80 yellow, else red. (fill, text)
pub fn rate_colors(v: f64) -> (Color32, Color32) {
    if v > 95.0 {
        (Color32::from_rgb(0x1e, 0x7b, 0x34), Color32::WHITE)
    } else if v > 90.0 {
        (Color32::from_rgb(0x9b, 0xd7, 0x7e), Color32::BLACK)
    } else if v > 80.0 {
        (Color32::from_rgb(0xf2, 0xd2, 0x3c), Color32::BLACK)
    } else {
        (Color32::from_rgb(0xd6, 0x3a, 0x3a), Color32::WHITE)
    }
}

#[derive(Default)]
pub struct SimUi {
    /// the view fills the Classification tab (false = back to the decision tree, results kept)
    pub shown: bool,
    src: Option<Src>,
    offset: Option<i64>,
    run: Option<Run>,
    stats: Option<Stats>,
    tab: Tab,
    /// filters of Defect List and Mosaic View (None = all)
    f_target: Option<String>,
    f_result: Option<String>,
    only_wrong: bool,
    /// likely dropped into the wrong type: target differs from both the scanner type and the result
    suspect: bool,
    find: String,
    /// selected defects (UUID) in Defect List / Mosaic View, and the last clicked position (Shift range)
    sel: BTreeSet<String>,
    anchor: Option<usize>,
    /// Defect List sort: column, ascending
    sort: (usize, bool),
    /// Mosaic View: channel shown, or all channels side by side
    mos_ch: usize,
    mos_all: bool,
    numbering: Option<(String, NumberingCheck)>,
    /// fingerprint of the library feature names the numbering check was made with (0 = not made yet)
    numbering_key: u64,
    values: Option<(String, ValueCheck)>,
    result_cmp: Option<(String, usize, usize, Vec<(String, String, String)>)>,
    busy: Option<String>,
    status: String,
}

impl SimUi {
    /// Forget the results (the data source changed).
    pub fn clear_run(&mut self) {
        self.run = None;
        self.stats = None;
        self.sel.clear();
        self.anchor = None;
        self.values = None;
        self.result_cmp = None;
        self.status.clear();
    }
}

pub fn open(app: &mut App) {
    if app.cls.sim.is_none() {
        let src = if crate::classify::current_recipe(app).is_some() {
            Some(Src::Write)
        } else {
            app.st.str("sim_recipe").map(PathBuf::from).filter(|p| p.is_file()).map(Src::File)
        };
        app.cls.sim = Some(SimUi { src, sort: (0, true), ..Default::default() });
    }
    app.cls.sim.as_mut().unwrap().shown = true;
}

pub fn shown(app: &App) -> bool {
    app.cls.sim.as_ref().map(|s| s.shown).unwrap_or(false)
}

fn offset(app: &App) -> i64 {
    app.cls.sim.as_ref().and_then(|s| s.offset).or_else(|| app.st.get("sim_offset").and_then(|v| v.as_i64())).unwrap_or(sim::DEFAULT_OFFSET)
}

fn verified(app: &App) -> BTreeSet<String> {
    app.st.str_list("sim_verified").into_iter().collect()
}

/// Toolkit feature number list saved by level 2 (number -> name), for the labels.
fn toolkit_list(app: &App) -> BTreeMap<i64, String> {
    app.st.str("sim_toolkit_list").map(|t| sim::parse_number_list(&t)).unwrap_or_default()
}

fn recipe_text(app: &App, src: &Src) -> Result<(String, String), String> {
    match src {
        Src::Write => crate::classify::current_recipe(app).map(|(n, t, p)| (if p > 0 { format!("{n} (+{p} change(s) not exported)") } else { n }, t)).ok_or_else(|| "Write to recipe has no recipe chosen".to_string()),
        Src::File(p) => std::fs::read(p).map(|b| (p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), crate::util::decode_text_file(&b))).map_err(|e| format!("{}: {e}", p.display())),
    }
}

fn run(app: &mut App) {
    let Some(src) = app.cls.sim.as_ref().and_then(|s| s.src.clone()) else { return };
    let off = offset(app);
    let res = (|| -> Result<Run, String> {
        let (name, text) = recipe_text(app, &src)?;
        let doc = crate::recipe::parse(&text)?;
        let fsets: Vec<String> = sim::feature_sets(&doc).into_iter().map(|f| f.0).collect();
        // the feature set most library defects use
        let mut cnt: BTreeMap<&str, usize> = BTreeMap::new();
        for r in &app.cls.rows {
            *cnt.entry(r.fs_hex.as_str()).or_default() += 1;
        }
        let fs = cnt.iter().max_by_key(|(_, n)| **n).map(|(f, _)| f.to_string()).unwrap_or_default();
        let si = fsets.iter().position(|f| *f == fs).unwrap_or(0);
        let sets = sim::rule_sets(&doc, si)?;
        let defects: Vec<(&str, &[f64], &[(String, String)])> = app.cls.rows.iter().map(|r| (r.fs_hex.as_str(), &r.values[..], &r.fields[..])).collect();
        let auto = sim::auto_check(&sets, &fsets, off, &defects, &verified(app));
        let csv = app.cls.csv.is_some();
        let ent: BTreeMap<String, (usize, i64, String)> = app.lib.lib.as_ref().filter(|_| !csv).map(|l| l.entries.iter().map(|e| (e.uuid.clone(), (e.key, e.defect_id, e.scanner.clone()))).collect()).unwrap_or_default();
        let rows = app
            .cls
            .rows
            .iter()
            .map(|r| {
                let (key, defect_id, scanner) = ent.get(&r.uuid).cloned().unwrap_or((usize::MAX, r.defect_id, r.scanner.clone()));
                ResRow { key, defect_id, uuid: r.uuid.clone(), target: r.target.clone(), scanner, all: sim::matches(&sets, off, &sim::Defect { feats: &r.values, fields: &r.fields }) }
            })
            .collect();
        let tk = toolkit_list(app);
        let labels = sim::used_numbers(&sets)
            .into_iter()
            .map(|(i, n)| {
                let mine = if i >= off { app.cls.names.get((i - off) as usize).cloned().unwrap_or_else(|| "(outside the values)".into()) } else { sim::record_field(i).map(|r| format!("record field {}", r.1)).unwrap_or_else(|| "(unknown record field)".into()) };
                (i, n, mine, tk.get(&i).cloned().unwrap_or_default())
            })
            .collect();
        let data = crate::classify::data_key(app);
        Ok(Run { recipe: name, fs_hex: fs, sets, rows, auto, labels, data })
    })();
    let s = app.cls.sim.as_mut().unwrap();
    match res {
        Ok(r) => {
            s.status = format!("{} defects simulated with {} rule sets.", r.rows.len(), r.sets.len());
            s.stats = Some(Stats::new(&r));
            s.run = Some(r);
        }
        Err(e) => {
            s.status = e;
            s.run = None;
            s.stats = None;
        }
    }
}

fn pick(filter: &str, ext: &[&str], key: &str, app: &App) -> Option<PathBuf> {
    let mut dlg = rfd::FileDialog::new().add_filter(filter, ext);
    if let Some(d) = app.st.str(key).filter(|p| std::path::Path::new(p).is_dir()) {
        dlg = dlg.set_directory(d);
    }
    dlg.pick_file()
}

fn remember_dir(app: &mut App, key: &str, f: &std::path::Path) {
    if let Some(d) = f.parent() {
        app.st.set(key, json!(d.to_string_lossy()));
    }
}

// ------------------------------------------------------------------------------------------------ checks

fn load_numbers(app: &mut App) {
    let Some(f) = pick("Toolkit feature numbers", &["txt", "csv"], "sim_dir", app) else { return };
    remember_dir(app, "sim_dir", &f);
    let s = app.cls.sim.as_mut().unwrap();
    match std::fs::read(&f) {
        Ok(b) => {
            let text = crate::util::decode_text_file(&b);
            let list = sim::parse_number_list(&text);
            if list.len() < 10 {
                s.status = format!("{}: not a feature number list (\"19 = Dist. Length BB\" per line)", f.display());
                return;
            }
            // checked by refresh_numbering, now or once the library's feature names are read
            s.numbering = None;
            s.numbering_key = 0;
            s.status.clear();
            app.st.set("sim_toolkit_list", json!(text));
            app.st.set("sim_toolkit_file", json!(f.file_name().unwrap_or_default().to_string_lossy()));
            refresh_numbering(app);
        }
        Err(e) => s.status = format!("{}: {e}", f.display()),
    }
}

/// Level 2 against the library's feature names: made again whenever those names change (they are read in the
/// background, so a list loaded before the library is ready is checked as soon as it is), also for a saved list.
fn refresh_numbering(app: &mut App) {
    if app.cls.names.is_empty() || app.cls.sim.is_none() {
        return;
    }
    let key = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        app.cls.names.hash(&mut h);
        h.finish() | 1
    };
    if app.cls.sim.as_ref().map(|s| s.numbering_key) == Some(key) {
        return;
    }
    let list = toolkit_list(app);
    let file = app.st.str("sim_toolkit_file").unwrap_or_else(|| "Toolkit list".to_string());
    let s = app.cls.sim.as_mut().unwrap();
    s.numbering_key = key;
    if list.len() >= 10 {
        s.numbering = Some((file, sim::check_numbering(&list, &app.cls.names)));
    }
}

fn check_export(app: &mut App) {
    let Some(f) = pick("ISRA Toolkit export", &["xlsx"], "sim_dir", app) else { return };
    remember_dir(app, "sim_dir", &f);
    let lib: Vec<(String, Vec<f64>, String)> = app.cls.rows.iter().map(|r| (r.uuid.clone(), r.values.clone(), r.fs_hex.clone())).collect();
    let names = app.cls.names.clone();
    let off = offset(app);
    app.cls.sim.as_mut().unwrap().busy = Some(format!("Reading {}…", f.display()));
    app.spawn(
        move || -> Result<(String, ValueCheck, Vec<String>), String> {
            let sheets = crate::xlsx_read::sheet_names(&f)?;
            let name = sheets.iter().find(|s| s.eq_ignore_ascii_case("Defect List")).cloned();
            let sh = crate::xlsx_read::read_sheet(&f, name.as_deref())?;
            let refs: Vec<(String, &[f64])> = lib.iter().map(|(u, v, _)| (u.clone(), &v[..])).collect();
            let c = sim::check_values(&sh.rows, &refs, &names);
            // fingerprints of the defects that were compared
            let in_export: BTreeSet<String> = sh.rows.values().flat_map(|r| r.values()).map(|v| v.trim().to_lowercase()).collect();
            let prints: BTreeSet<String> = lib.iter().filter(|(u, _, _)| in_export.contains(&u.to_lowercase())).map(|(_, v, fs)| sim::fingerprint(fs, v.len(), off)).collect();
            Ok((format!("{} ({})", f.file_name().unwrap_or_default().to_string_lossy(), sh.name), c, prints.into_iter().collect()))
        },
        |app, _ctx, r| {
            let Some(s) = app.cls.sim.as_mut() else { return };
            s.busy = None;
            match r {
                Ok((name, c, prints)) => {
                    if c.ok() {
                        let mut v = app.st.str_list("sim_verified");
                        for p in prints {
                            if !v.contains(&p) {
                                v.push(p);
                            }
                        }
                        app.st.set("sim_verified", json!(v));
                    }
                    s.values = Some((name, c));
                    run(app);
                }
                Err(e) => s.status = e,
            }
        },
    );
}

fn compare_result(app: &mut App) {
    if app.cls.sim.as_ref().and_then(|s| s.run.as_ref()).is_none() {
        return;
    }
    let Some(f) = pick("FS5D_Simulator result", &["xlsx"], "sim_dir", app) else { return };
    remember_dir(app, "sim_dir", &f);
    let s = app.cls.sim.as_ref().unwrap();
    let r = s.run.as_ref().unwrap();
    let mine: BTreeMap<String, String> = r.rows.iter().map(|x| (x.uuid.to_lowercase(), x.first().map(|k| sim::tag(&r.sets[k])).unwrap_or_default())).collect();
    app.cls.sim.as_mut().unwrap().busy = Some(format!("Reading {}…", f.display()));
    app.spawn(
        move || -> Result<(String, usize, usize, Vec<(String, String, String)>), String> {
            let sheets = crate::xlsx_read::sheet_names(&f)?;
            let name = sheets.iter().find(|s| s.eq_ignore_ascii_case("Output")).cloned();
            let sh = crate::xlsx_read::read_sheet(&f, name.as_deref())?;
            let (n, eq, d) = sim::compare_result(&sh.rows, &mine);
            Ok((f.file_name().unwrap_or_default().to_string_lossy().into_owned(), n, eq, d))
        },
        |app, _ctx, r| {
            let Some(s) = app.cls.sim.as_mut() else { return };
            s.busy = None;
            match r {
                Ok(x) => s.result_cmp = Some(x),
                Err(e) => s.status = e,
            }
        },
    );
}

// ------------------------------------------------------------------------------------------------ export

fn export(app: &mut App) {
    let Some(s) = app.cls.sim.as_ref() else { return };
    let (Some(r), Some(st)) = (s.run.as_ref(), s.stats.as_ref()) else { return };
    let base = r.recipe.split(" (+").next().unwrap_or(&r.recipe).trim_end_matches(".xml").trim_end_matches(".XML").to_string();
    let lib = crate::classify::data_name(app);
    let name = format!("Simulation_{}_{}_{}.xlsx", crate::library::safe_name(&base), crate::library::safe_name(&lib), stamp());
    let mut dlg = rfd::FileDialog::new().add_filter("Excel", &["xlsx"]).set_file_name(&name);
    if let Some(d) = app.st.str("sim_dir").filter(|p| std::path::Path::new(p).is_dir()) {
        dlg = dlg.set_directory(d);
    }
    let Some(f) = dlg.save_file() else { return };
    let tag = |k: Option<usize>| k.map(|k| sim::tag(&r.sets[k])).unwrap_or_default();
    let out = Sheet {
        name: "Output".into(),
        head: ["Defect ID", "UUID", "Origin class (scanner)", "Target class", "Result class", "Result rule set", "Wrong", "All matched type-rules"].iter().map(|s| s.to_string()).collect(),
        rows: r
            .rows
            .iter()
            .map(|x| {
                vec![
                    if x.defect_id > 0 { Cell::N(x.defect_id as f64) } else { Cell::S(String::new()) },
                    Cell::S(x.uuid.to_lowercase()),
                    Cell::S(x.scanner.clone()),
                    Cell::S(x.target.clone()),
                    Cell::S(r.result(x).to_string()),
                    Cell::S(tag(x.first())),
                    Cell::S(if r.wrong(x) { "yes".into() } else { String::new() }),
                    Cell::S(x.all.iter().map(|&k| sim::tag(&r.sets[k])).collect::<Vec<_>>().join(",  ")),
                ]
            })
            .collect(),
    };
    // Statistics: result rows x target columns, like PHC
    let n = st.classes.len();
    let mut head = vec!["Result \\ Target".to_string()];
    head.extend(st.classes.iter().enumerate().map(|(i, c)| format!("{} {c}", i + 1)));
    head.extend(["Σ".to_string(), "Purity [%]".to_string()]);
    let pct = |v: Option<f64>| v.map(|v| Cell::N((v * 10.0).round() / 10.0)).unwrap_or(Cell::S("-".into()));
    let mut rows: Vec<Vec<Cell>> = (0..n)
        .map(|a| {
            let mut row = vec![Cell::S(format!("{} {}", a + 1, st.classes[a]))];
            row.extend((0..n).map(|b| match st.get(a, b) {
                0 => Cell::S(String::new()),
                v => Cell::N(v as f64),
            }));
            row.push(Cell::N(st.row_tot[a] as f64));
            row.push(pct(st.purity(a)));
            row
        })
        .collect();
    let mut tot = vec![Cell::S("Σ Total".into())];
    tot.extend(st.col_tot.iter().map(|v| Cell::N(*v as f64)));
    tot.push(Cell::N(st.total as f64));
    rows.push(tot);
    let mut acc = vec![Cell::S("Accuracy [%]".into())];
    acc.extend((0..n).map(|b| pct(st.accuracy(b))));
    acc.push(Cell::S("Classification Rate [%]".into()));
    acc.push(pct(st.rate()));
    rows.push(acc);
    let mut un = vec![Cell::S(UNSPEC.into())];
    un.extend(st.unspec.iter().map(|v| Cell::N(*v as f64)));
    un.push(Cell::N(st.unspec.iter().sum::<usize>() as f64));
    rows.push(un);
    let stats = Sheet { name: "Statistics".into(), head, rows };
    let info = Sheet {
        name: "Run Info".into(),
        head: vec!["Item".into(), "Value".into()],
        rows: vec![
            vec![Cell::S("Engine".into()), Cell::S("FS5D Viewer simulate.rs (same rules as fs5d_sim.py)".into())],
            vec![Cell::S("Type classification".into()), Cell::S(r.recipe.clone())],
            vec![Cell::S("Feature set".into()), Cell::S(r.fs_hex.clone())],
            vec![Cell::S(if app.cls.csv.is_some() { "CSV file" } else { "Library" }.into()), Cell::S(lib)],
            vec![Cell::S("Defects".into()), Cell::N(r.rows.len() as f64)],
            vec![Cell::S("Type rule sets".into()), Cell::N(r.sets.len() as f64)],
            vec![Cell::S("Feature offset".into()), Cell::N(offset(app) as f64)],
            vec![Cell::S("Problems".into()), Cell::S(r.auto.errors().join("; "))],
        ],
    };
    let s = app.cls.sim.as_mut().unwrap();
    s.status = match std::fs::write(&f, crate::recipe::xlsx(&[out, stats, info])) {
        Ok(_) => format!("Saved {}", f.display()),
        Err(e) => format!("Could not save {}: {e}", f.display()),
    };
}

fn stamp() -> String {
    crate::library::now_text().chars().filter(|c| c.is_ascii_digit()).skip(2).take(10).collect()
}

// ------------------------------------------------------------------------------------------------ view

#[derive(Default)]
struct Acts {
    back: bool,
    run: bool,
    file: bool,
    write: bool,
    num: bool,
    exp: bool,
    cmp: bool,
    xlsx: bool,
    set_off: Option<i64>,
}

/// The whole Classification tab while the simulation is shown.
pub fn view(app: &mut App, ctx: &egui::Context, ui: &mut egui::Ui) {
    // the library changed (here or in the Library tab): run again once its rows are read
    let lv = crate::classify::data_key(app);
    let stale = app.cls.sim.as_ref().and_then(|s| s.run.as_ref()).map(|r| r.data != lv).unwrap_or(false);
    if stale && crate::classify::rows_ready(app) {
        run(app);
    }
    refresh_numbering(app);
    let mut a = Acts::default();
    let mut e = EditAct::default();
    let has_write = crate::classify::current_recipe(app).is_some();
    let off = offset(app);
    egui::TopBottomPanel::top("simtop").show_inside(ui, |ui| header(app, ui, &mut a, has_write, off));
    egui::CentralPanel::default().show_inside(ui, |ui| {
        let tab = app.cls.sim.as_ref().unwrap().tab;
        if app.cls.sim.as_ref().unwrap().run.is_none() && tab != Tab::Checks {
            ui.add_space(40.0);
            let t = if app.cls.loading { "Reading the feature values of the library…" } else { "Choose a recipe (.xml) and press Run." };
            ui.vertical_centered(|ui| ui.label(t));
            return;
        }
        if matches!(tab, Tab::List | Tab::Mosaic) {
            if app.cls.csv.is_some() {
                ui.label(RichText::new("Defects from a CSV file: no images, and the target types can only be changed in the file (column “Target type”, then Reload).").weak().small());
            } else {
                edit_bar(app, ui, &mut e);
            }
        }
        match tab {
            Tab::Stats => stats_tab(app.cls.sim.as_mut().unwrap(), ui),
            Tab::List => list_tab(app.cls.sim.as_mut().unwrap(), ui),
            Tab::Mosaic => mosaic_tab(app, ctx, ui),
            Tab::Checks => {
                let waiting = app.cls.names.is_empty();
                checks_tab(app.cls.sim.as_mut().unwrap(), ui, &mut a, off, waiting)
            }
        }
    });
    // keys on Defect List / Mosaic View (same as the Library tab), when no text field has the focus
    let tab = app.cls.sim.as_ref().unwrap().tab;
    if matches!(tab, Tab::List | Tab::Mosaic) && !ctx.wants_keyboard_input() && app.lib.dlg.is_none() && app.cls.csv.is_none() {
        ctx.input(|i| {
            if let Some(k) = crate::libtab::type_key_pressed(i) {
                e.target = Some(k);
            }
            if i.key_pressed(egui::Key::Delete) {
                e.remove = true;
            }
            if i.modifiers.command && i.key_pressed(egui::Key::Z) {
                e.undo = true;
            }
            if i.key_pressed(egui::Key::Escape) {
                e.clear = true;
            }
        });
    }
    do_edit(app, e);
    if a.back {
        app.cls.sim.as_mut().unwrap().shown = false;
    }
    if a.file {
        if let Some(f) = pick("ISRA type recipe", &["xml"], "sim_dir", app) {
            remember_dir(app, "sim_dir", &f);
            app.st.set("sim_recipe", json!(f.to_string_lossy()));
            app.cls.sim.as_mut().unwrap().src = Some(Src::File(f));
            a.run = true;
        }
    }
    if a.write {
        app.cls.sim.as_mut().unwrap().src = Some(Src::Write);
        a.run = true;
    }
    if let Some(o) = a.set_off {
        app.cls.sim.as_mut().unwrap().offset = Some(o);
        app.st.set("sim_offset", json!(o));
        a.run = true;
    }
    if a.num {
        load_numbers(app);
        a.run |= app.cls.sim.as_ref().map(|s| s.run.is_some()).unwrap_or(false);
    }
    if a.run {
        run(app);
    }
    if a.exp {
        check_export(app);
    }
    if a.cmp {
        compare_result(app);
    }
    if a.xlsx {
        export(app);
    }
}

fn header(app: &mut App, ui: &mut egui::Ui, a: &mut Acts, has_write: bool, off: i64) {
    let s = app.cls.sim.as_mut().unwrap();
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.horizontal_wrapped(|ui| {
                a.back = ui.button("← Decision tree").on_hover_text("Back to the decision tree (the simulation is kept)").clicked();
                ui.separator();
                ui.strong("Recipe");
                let cur = match &s.src {
                    Some(Src::Write) => "Write to recipe".to_string(),
                    Some(Src::File(p)) => p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                    None => "none".into(),
                };
                ui.label(RichText::new(cur).monospace());
                a.file = ui.button("Choose .xml…").clicked();
                if has_write {
                    a.write = ui.button("Use Write to recipe").on_hover_text("The recipe of Write to recipe, with the changes applied there (exported or not)").clicked();
                }
                a.run = ui.add_enabled(s.src.is_some(), egui::Button::new(RichText::new("Run").strong())).clicked();
                if s.run.is_some() {
                    a.xlsx = ui.button("Export .xlsx…").clicked();
                }
                // checks state, a click opens the Checks tab
                if let Some(r) = &s.run {
                    let (icon, col, tip) = if !r.auto.errors().is_empty() {
                        ("✖ Checks", RED, r.auto.errors().join("\n"))
                    } else if !r.auto.warnings().is_empty() {
                        ("⚠ Checks", AMBER, r.auto.warnings().join("\n"))
                    } else {
                        ("✔ Checks", GREEN, "All automatic checks passed".to_string())
                    };
                    if ui.add(egui::Button::new(RichText::new(icon).color(col).strong())).on_hover_text(tip).clicked() {
                        s.tab = Tab::Checks;
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                if let Some(r) = &s.run {
                    ui.label(RichText::new(format!("{}  ·  feature set {}  ·  {} rule sets  ·  offset {off}  ·  {} defects", r.recipe, r.fs_hex, r.sets.len(), r.rows.len())).weak().small());
                }
                if let Some(b) = &s.busy {
                    ui.label(RichText::new(b).weak().small());
                }
                if !s.status.is_empty() {
                    ui.label(RichText::new(&s.status).small());
                }
            });
            ui.add_space(2.0);
            // tabs and filters
            ui.horizontal_wrapped(|ui| {
                // tab buttons on a grey fill so they read as tabs on a light or a dark background
                let base = if ui.visuals().dark_mode { Color32::from_gray(72) } else { Color32::from_gray(212) };
                for (t, l) in [(Tab::Stats, "Classification Statistics"), (Tab::List, "Defect List"), (Tab::Mosaic, "Mosaic View"), (Tab::Checks, "Checks")] {
                    let sel = s.tab == t;
                    let txt = if sel { RichText::new(l).strong().color(ui.visuals().selection.stroke.color) } else { RichText::new(l) };
                    let fill = if sel { ui.visuals().selection.bg_fill } else { base };
                    if ui.add(egui::Button::new(txt).fill(fill).min_size(Vec2::new(0.0, 24.0))).clicked() {
                        s.tab = t;
                    }
                }
                if let (Some(_), Some(st)) = (&s.run, &s.stats) {
                    ui.separator();
                    let classes = st.classes.clone();
                    combo(ui, "simft", "Target class", &mut s.f_target, &classes, false);
                    combo(ui, "simfr", "Result class", &mut s.f_result, &classes, true);
                    ui.checkbox(&mut s.only_wrong, "Only wrong");
                    ui.checkbox(&mut s.suspect, "Suspect").on_hover_text("Probably dropped into the wrong type: the target type differs from the scanner type AND from the result of the recipe");
                    ui.label("Find");
                    ui.add(egui::TextEdit::singleline(&mut s.find).desired_width(120.0));
                    if (s.f_target.is_some() || s.f_result.is_some() || s.only_wrong || s.suspect || !s.find.is_empty()) && ui.small_button("Clear").clicked() {
                        s.suspect = false;
                        s.f_target = None;
                        s.f_result = None;
                        s.only_wrong = false;
                        s.find.clear();
                    }
                }
            });
        });
        // big rate box, like PHC
        if let Some(v) = s.stats.as_ref().and_then(|st| st.rate()) {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (r, resp) = ui.allocate_exact_size(Vec2::new(120.0, 58.0), Sense::click());
                let (bg, fg) = rate_colors(v);
                let p = ui.painter();
                p.rect_filled(r, 4.0, bg);
                p.text(r.center() - Vec2::new(0.0, 7.0), Align2::CENTER_CENTER, format!("{v:.1} %"), FontId::proportional(24.0), fg);
                p.text(r.center() + Vec2::new(0.0, 17.0), Align2::CENTER_CENTER, "Classification Rate", FontId::proportional(10.0), fg);
                if resp.on_hover_text("Right / defects classified with a target class (Unspecified left out, like PHC). > 95 % dark green, > 90 % light green, > 80 % yellow, else red. Click: statistics").clicked() {
                    s.tab = Tab::Stats;
                }
            });
        }
    });
    ui.add_space(3.0);
}

fn combo(ui: &mut egui::Ui, id: &str, label: &str, v: &mut Option<String>, classes: &[String], unspec: bool) {
    ui.label(label);
    let txt = v.as_ref().map(|c| format!("== {c}")).unwrap_or_else(|| "No Filter".into());
    egui::ComboBox::from_id_salt(id).selected_text(txt).width(150.0).show_ui(ui, |ui| {
        ui.selectable_value(v, None, "No Filter");
        for c in classes {
            ui.selectable_value(v, Some(c.clone()), c);
        }
        if unspec {
            ui.selectable_value(v, Some(UNSPEC.to_string()), UNSPEC);
        }
    });
}

/// Scanner type without the "(T 16 / 3) " prefix of a period type name.
fn scanner_type(s: &str) -> &str {
    match (s.starts_with("(T"), s.find(") ")) {
        (true, Some(i)) => &s[i + 2..],
        _ => s,
    }
}

/// A defect that was probably dropped into the wrong target type: the target differs from what the scanner
/// said and from what the recipe says.
fn suspect(r: &Run, x: &ResRow) -> bool {
    !x.target.is_empty() && x.target != scanner_type(&x.scanner) && x.target != r.result(x)
}

/// Rows shown in Defect List and Mosaic View (filters and Find).
fn filtered<'a>(s: &'a SimUi, r: &'a Run) -> Vec<&'a ResRow> {
    let f = s.find.trim().to_lowercase();
    r.rows
        .iter()
        .filter(|x| s.f_target.as_ref().map(|t| *t == x.target).unwrap_or(true))
        .filter(|x| s.f_result.as_ref().map(|t| t == r.result(x)).unwrap_or(true))
        .filter(|x| !s.only_wrong || r.wrong(x))
        .filter(|x| !s.suspect || suspect(r, x))
        .filter(|x| f.is_empty() || x.uuid.to_lowercase().contains(&f) || x.defect_id.to_string().contains(&f) || x.target.to_lowercase().contains(&f) || r.result(x).to_lowercase().contains(&f) || x.scanner.to_lowercase().contains(&f))
        .collect()
}

/// One painted cell of the matrix; returns the click response.
fn cell(ui: &mut egui::Ui, w: f32, h: f32, text: &str, bg: Option<Color32>, strong: bool, align: Align2, click: bool) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, h), if click { Sense::click() } else { Sense::hover() });
    let p = ui.painter();
    let grid = ui.visuals().widgets.noninteractive.bg_stroke.color;
    // black text on a light fill (green / yellow), the theme's text colour otherwise (dark mode headers)
    let fg = match bg {
        Some(c) => {
            p.rect_filled(r, 0.0, c);
            let lum = (c.r() as u32 * 299 + c.g() as u32 * 587 + c.b() as u32 * 114) / 1000;
            if lum > 140 { Color32::BLACK } else { ui.visuals().strong_text_color() }
        }
        None => ui.visuals().text_color(),
    };
    if click && resp.hovered() {
        p.rect_stroke(r.shrink(0.5), 0.0, Stroke::new(1.5_f32, ui.visuals().selection.stroke.color), egui::StrokeKind::Inside);
    } else {
        p.rect_stroke(r, 0.0, Stroke::new(0.5_f32, grid), egui::StrokeKind::Inside);
    }
    let pos = match align {
        Align2::LEFT_CENTER => r.left_center() + Vec2::new(5.0, 0.0),
        Align2::RIGHT_CENTER => r.right_center() - Vec2::new(5.0, 0.0),
        _ => r.center(),
    };
    let font = if strong { FontId::new(13.0, egui::FontFamily::Proportional) } else { FontId::proportional(12.5) };
    let g = p.layout_no_wrap(text.to_string(), font, fg);
    let tl = match align {
        Align2::LEFT_CENTER => pos - Vec2::new(0.0, g.size().y / 2.0),
        Align2::RIGHT_CENTER => pos - Vec2::new(g.size().x, g.size().y / 2.0),
        _ => pos - g.size() / 2.0,
    };
    p.with_clip_rect(r).galley(tl, g, fg);
    resp
}

fn pct(v: Option<f64>) -> String {
    v.map(|v| format!("{v:.1}")).unwrap_or_else(|| "-".into())
}

fn stats_tab(s: &mut SimUi, ui: &mut egui::Ui) {
    let (Some(r), Some(st)) = (&s.run, &s.stats) else { return };
    let n = st.classes.len();
    let (lw, cw, h, tw, kw) = (190.0, 46.0, 21.0, 58.0, 110.0);
    let hdr = Some(ui.visuals().faint_bg_color.gamma_multiply(1.0));
    let no_target: usize = st.no_target.iter().sum();
    let mut go: Option<(Option<String>, Option<String>)> = None;
    ui.label(RichText::new("Rows: result class (recipe)  ·  columns: target class (library). Click a number to see those defects; click a class name to filter by it.").weak().small());
    ui.add_space(2.0);
    egui::ScrollArea::both().id_salt("simstats").auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        // title row
        ui.horizontal(|ui| {
            cell(ui, lw, h, "", hdr, false, Align2::CENTER_CENTER, false);
            cell(ui, cw * n as f32 + tw, h, "Target Class", hdr, true, Align2::CENTER_CENTER, false);
        });
        ui.horizontal(|ui| {
            cell(ui, lw, h * 1.6, "", hdr, false, Align2::CENTER_CENTER, false);
            for b in 0..n {
                if cell(ui, cw, h * 1.6, &(b + 1).to_string(), hdr, true, Align2::CENTER_CENTER, true).on_hover_text(&st.classes[b]).clicked() {
                    go = Some((Some(st.classes[b].clone()), None));
                }
            }
            cell(ui, tw, h * 1.6, "Σ", hdr, true, Align2::CENTER_CENTER, false);
            let ap = Stats::avg((0..n).map(|a| st.purity(a)));
            cell(ui, kw, h * 1.6, &format!("Purity [%]  avg {}", pct(ap)), Some(CELL_KPI), true, Align2::CENTER_CENTER, false).on_hover_text("Right / all defects of the result class (row)");
            if no_target > 0 {
                cell(ui, kw, h * 1.6, "No target class", hdr, true, Align2::CENTER_CENTER, false);
            }
        });
        for a in 0..n {
            ui.horizontal(|ui| {
                if cell(ui, lw, h, &format!("{:>2}  {}", a + 1, st.classes[a]), hdr, false, Align2::LEFT_CENTER, true).clicked() {
                    go = Some((None, Some(st.classes[a].clone())));
                }
                for b in 0..n {
                    let v = st.get(a, b);
                    let bg = if v == 0 { None } else if a == b { Some(CELL_OK) } else { Some(CELL_BAD) };
                    let resp = cell(ui, cw, h, &if v == 0 { String::new() } else { v.to_string() }, bg, a == b && v > 0, Align2::CENTER_CENTER, v > 0);
                    if v > 0 && resp.on_hover_text(format!("target {}  →  result {}: {v}", st.classes[b], st.classes[a])).clicked() {
                        go = Some((Some(st.classes[b].clone()), Some(st.classes[a].clone())));
                    }
                }
                cell(ui, tw, h, &st.row_tot[a].to_string(), hdr, true, Align2::RIGHT_CENTER, false);
                cell(ui, kw, h, &pct(st.purity(a)), Some(CELL_KPI), true, Align2::RIGHT_CENTER, false);
                if no_target > 0 {
                    cell(ui, kw, h, &if st.no_target[a] > 0 { st.no_target[a].to_string() } else { String::new() }, None, false, Align2::RIGHT_CENTER, false);
                }
            });
        }
        // totals
        ui.horizontal(|ui| {
            cell(ui, lw, h, "Σ Total", hdr, true, Align2::CENTER_CENTER, false);
            for b in 0..n {
                cell(ui, cw, h, &st.col_tot[b].to_string(), hdr, true, Align2::CENTER_CENTER, false);
            }
            cell(ui, tw, h, &st.total.to_string(), hdr, true, Align2::RIGHT_CENTER, false);
            cell(ui, kw, h, "-", hdr, false, Align2::CENTER_CENTER, false);
            if no_target > 0 {
                cell(ui, kw, h, &no_target.to_string(), hdr, true, Align2::RIGHT_CENTER, false);
            }
        });
        ui.horizontal(|ui| {
            let aa = Stats::avg((0..n).map(|b| st.accuracy(b)));
            cell(ui, lw, h * 1.6, &format!("Accuracy [%]  avg {}", pct(aa)), Some(CELL_KPI), true, Align2::CENTER_CENTER, false).on_hover_text("Right / all defects of the target class (column), Unspecified left out");
            for b in 0..n {
                cell(ui, cw, h * 1.6, &pct(st.accuracy(b)), Some(CELL_KPI), false, Align2::CENTER_CENTER, false);
            }
            cell(ui, tw, h * 1.6, "-", hdr, false, Align2::CENTER_CENTER, false);
            cell(ui, kw, h * 1.6, &format!("Rate: {} %", pct(st.rate())), Some(CELL_KPI), true, Align2::CENTER_CENTER, false).on_hover_text("Classification Rate: right / Σ Total");
        });
        ui.horizontal(|ui| {
            if cell(ui, lw, h, UNSPEC, hdr, false, Align2::LEFT_CENTER, true).on_hover_text("Defects that match no rule set").clicked() {
                go = Some((None, Some(UNSPEC.to_string())));
            }
            for b in 0..n {
                let v = st.unspec[b];
                if cell(ui, cw, h, &if v == 0 { String::new() } else { v.to_string() }, if v > 0 { Some(CELL_BAD) } else { None }, false, Align2::CENTER_CENTER, v > 0).clicked() && v > 0 {
                    go = Some((Some(st.classes[b].clone()), Some(UNSPEC.to_string())));
                }
            }
            cell(ui, tw, h, &st.unspec.iter().sum::<usize>().to_string(), hdr, true, Align2::RIGHT_CENTER, false);
        });
        ui.add_space(8.0);
        let wrong = r.rows.iter().filter(|x| r.wrong(x)).count();
        ui.label(format!("{} defects: {} right, {} wrong ({} of them match no rule set).", r.rows.len(), r.rows.len() - wrong, wrong, st.unspec.iter().sum::<usize>()));
    });
    if let Some((t, res)) = go {
        s.f_target = t;
        s.f_result = res;
        s.only_wrong = false;
        s.find.clear();
        s.tab = Tab::List;
    }
}

const LIST_COLS: [(&str, f32); 7] = [("No.", 48.0), ("Defect ID", 92.0), ("UUID", 270.0), ("Origin class", 140.0), ("Target class", 140.0), ("Result class", 160.0), ("Reclassification info (matched rule sets)", 0.0)];

fn list_tab(s: &mut SimUi, ui: &mut egui::Ui) {
    let Some(r) = &s.run else { return };
    let mut rows = filtered(s, r);
    let (col, asc) = s.sort;
    let key = |x: &ResRow| -> String {
        match col {
            1 => format!("{:020}", x.defect_id),
            2 => x.uuid.clone(),
            3 => x.scanner.to_lowercase(),
            4 => x.target.to_lowercase(),
            5 => r.result(x).to_lowercase(),
            6 => x.all.len().to_string(),
            _ => String::new(),
        }
    };
    if col > 0 {
        rows.sort_by_key(|x| key(x));
        if !asc {
            rows.reverse();
        }
    }
    let h = ui.text_style_height(&egui::TextStyle::Body) + 5.0;
    let full = ui.available_width();
    let mut new_sort = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (i, (t, w)) in LIST_COLS.iter().enumerate() {
            let w = if *w == 0.0 { (full - LIST_COLS.iter().map(|c| c.1).sum::<f32>()).max(200.0) } else { *w };
            let arrow = if col == i && i > 0 { if asc { " ▲" } else { " ▼" } } else { "" };
            if ui.add_sized([w, h + 2.0], egui::Button::new(RichText::new(format!("{t}{arrow}")).strong()).frame(true)).clicked() {
                new_sort = Some(i);
            }
        }
    });
    let order: Vec<String> = rows.iter().map(|x| x.uuid.clone()).collect();
    let mut click: Option<(usize, egui::Modifiers)> = None;
    let sel_bg = ui.visuals().selection.bg_fill;
    egui::ScrollArea::both().id_salt("simlist").auto_shrink([false, false]).show_rows(ui, h, rows.len(), |ui, range| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        for (n, x) in rows[range.clone()].iter().enumerate() {
            let wrong = r.wrong(x);
            let selected = s.sel.contains(&x.uuid);
            let all: Vec<String> = x.all.iter().map(|&k| sim::tag(&r.sets[k])).collect();
            let res = x.first().map(|k| sim::tag(&r.sets[k])).unwrap_or_else(|| UNSPEC.into());
            let vals = [
                (range.start + n + 1).to_string(),
                if x.defect_id > 0 { x.defect_id.to_string() } else { String::new() },
                x.uuid.clone(),
                x.scanner.clone(),
                x.target.clone(),
                res,
                all.join(",  "),
            ];
            ui.horizontal(|ui| {
                for (i, (_, w)) in LIST_COLS.iter().enumerate() {
                    let w = if *w == 0.0 { (full - LIST_COLS.iter().map(|c| c.1).sum::<f32>()).max(200.0) } else { *w };
                    let (rr, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
                    if resp.clicked() {
                        click = Some((range.start + n, ui.input(|i| i.modifiers)));
                    }
                    let p = ui.painter();
                    if selected {
                        p.rect_filled(rr, 0.0, sel_bg);
                    } else if wrong {
                        p.rect_filled(rr, 0.0, WRONG_BG);
                    }
                    let fg = if selected { ui.visuals().strong_text_color() } else if wrong { Color32::BLACK } else { ui.visuals().text_color() };
                    let font = if i == 2 { FontId::monospace(11.0) } else { FontId::proportional(12.5) };
                    let g = p.layout_no_wrap(vals[i].clone(), font, fg);
                    p.with_clip_rect(rr.shrink2(Vec2::new(3.0, 0.0))).galley(rr.left_center() + Vec2::new(4.0, -g.size().y / 2.0), g, fg);
                }
            });
        }
    });
    ui.label(RichText::new(format!("{} of {} defects shown; wrong rows in red. Click to select (Ctrl / Shift for more).", rows.len(), r.rows.len())).weak().small());
    if let Some((pos, m)) = click {
        select(s, &order, pos, m);
    }
    if let Some(i) = new_sort {
        s.sort = if s.sort.0 == i { (i, !s.sort.1) } else { (i, true) };
    }
}

fn mosaic_tab(app: &mut App, ctx: &egui::Context, ui: &mut egui::Ui) {
    // thumbnails of the library .bin files, same display options as the Library mosaic
    if app.lib.thumbs.stretch != app.mos.stretch {
        app.lib.thumbs.stretch = app.mos.stretch;
        app.lib.thumbs.reset();
    }
    // channel choice of this view (the Library tab sets its own again when shown)
    let labels: Vec<String> = (0..6).map(|k| app.ch_label(k)).collect();
    {
        let s = app.cls.sim.as_mut().unwrap();
        ui.horizontal_wrapped(|ui| {
            ui.label("Channel");
            if ui.selectable_label(s.mos_all, "All 6").clicked() {
                s.mos_all = true;
            }
            for (k, l) in labels.iter().enumerate() {
                if ui.selectable_label(!s.mos_all && s.mos_ch == k, l).clicked() {
                    s.mos_all = false;
                    s.mos_ch = k;
                }
            }
            ui.separator();
            ui.label(RichText::new("Double-click a defect to see its 6 images (Previous / Next go through this list).").weak().small());
        });
        ui.add_space(4.0);
        app.lib.thumbs.ch = s.mos_ch;
        app.lib.thumbs.all = s.mos_all;
    }
    app.lib.thumbs.poll(ctx);
    let s = app.cls.sim.as_ref().unwrap();
    let Some(r) = &s.run else { return };
    let rows = filtered(s, r);
    let (tw, th, img_h) = if s.mos_all { (560.0, 196.0, 130.0) } else { (250.0, 236.0, 170.0) };
    let mut dbl: Option<usize> = None;
    let mut click: Option<(usize, egui::Modifiers)> = None;
    let sel_c = ui.visuals().selection.stroke.color;
    let per = ((ui.available_width() - 10.0) / (tw + 8.0)).floor().max(1.0) as usize;
    let lines = rows.len().div_ceil(per);
    let mut want: Vec<(usize, Option<PathBuf>)> = vec![];
    let lib = app.lib.lib.as_ref();
    egui::ScrollArea::vertical().id_salt("simmosaic").auto_shrink([false, false]).show_rows(ui, th + 8.0, lines, |ui, range| {
        for line in range {
            ui.horizontal(|ui| {
                for (j, x) in rows.iter().enumerate().skip(line * per).take(per) {
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(tw, th), Sense::click());
                    if resp.double_clicked() {
                        dbl = Some(j);
                    } else if resp.clicked() {
                        click = Some((j, ui.input(|i| i.modifiers)));
                    }
                    let p = ui.painter_at(rect);
                    let wrong = r.wrong(x);
                    p.rect_filled(rect, 3.0, ui.visuals().faint_bg_color);
                    let img_r = Rect::from_min_size(rect.min + Vec2::new(6.0, 6.0), Vec2::new(tw - 12.0, img_h));
                    let e = lib.and_then(|l| l.entries.iter().find(|e| e.key == x.key));
                    match e {
                        Some(e) => {
                            want.push((e.key, lib.unwrap().bin_path(e)));
                            app.lib.thumbs.draw_thumb(&p, img_r, e.key, "No image");
                        }
                        None => {
                            p.rect_filled(img_r, 0.0, Color32::BLACK);
                        }
                    }
                    // captions on the image, like PHC
                    let small = FontId::proportional(11.5);
                    let id = if x.defect_id > 0 { format!("Defect ID: {}", x.defect_id) } else { format!("UUID: {}", x.uuid.get(..13).unwrap_or(&x.uuid)) };
                    let top = [id, format!("Origin Class: {}", x.scanner)];
                    for (i, t) in top.iter().enumerate() {
                        let g = p.layout_no_wrap(t.clone(), small.clone(), Color32::BLACK);
                        let at = img_r.min + Vec2::new(0.0, i as f32 * 15.0);
                        p.rect_filled(Rect::from_min_size(at, g.size() + Vec2::new(6.0, 2.0)), 0.0, Color32::from_white_alpha(210));
                        p.galley(at + Vec2::new(3.0, 1.0), g, Color32::BLACK);
                    }
                    let res = x.first().map(|k| sim::tag(&r.sets[k])).unwrap_or_else(|| UNSPEC.into());
                    let bottom = [format!("Target Class: {}", x.target), format!("Result Class: {res}")];
                    for (i, t) in bottom.iter().enumerate() {
                        // white in dark mode, black in light mode (the colour is set when the text is laid out)
                        let fg = if wrong && i == 1 { RED } else { ui.visuals().strong_text_color() };
                        let g = p.layout_no_wrap(t.clone(), small.clone(), fg);
                        let at = egui::pos2(rect.min.x + 6.0, img_r.max.y + 6.0 + i as f32 * 17.0);
                        p.galley(at, g, fg);
                    }
                    let st = if wrong { Stroke::new(3.0_f32, Color32::from_rgb(0xe8, 0x6a, 0x6a)) } else { Stroke::new(1.0_f32, ui.visuals().widgets.noninteractive.bg_stroke.color) };
                    p.rect_stroke(rect.shrink(1.5), 3.0, st, egui::StrokeKind::Inside);
                    if s.sel.contains(&x.uuid) {
                        p.rect_stroke(rect.shrink(5.0), 3.0, Stroke::new(3.0_f32, sel_c), egui::StrokeKind::Inside);
                    }
                }
            });
            ui.add_space(8.0);
        }
    });
    // the 6-image window, Previous / Next through the defects shown here
    let open: Option<(Vec<crate::defwin::Item>, usize)> = dbl.map(|j| (rows.iter().map(|x| crate::defwin::Item::Entry(x.uuid.clone())).collect(), j));
    let order: Vec<String> = rows.iter().map(|x| x.uuid.clone()).collect();
    let n_rows = (rows.len(), r.rows.len());
    if let Some((pos, m)) = click {
        select(app.cls.sim.as_mut().unwrap(), &order, pos, m);
    }
    if !want.is_empty() {
        app.lib.thumbs.want_files(&want);
    }
    if let Some((items, pos)) = open {
        crate::defwin::open(app, items, pos, false);
        return;
    }
    ui.label(RichText::new(format!("{} of {} defects shown; red frame = result class differs from target class; blue frame = selected. Channel / stretch follow the Library mosaic options.", n_rows.0, n_rows.1)).weak().small());
}

// ------------------------------------------------------------------------------------------------ fix targets

/// Click on position `pos` of the shown list: plain = only this one, Ctrl = add/remove, Shift = range.
fn select(s: &mut SimUi, order: &[String], pos: usize, m: egui::Modifiers) {
    let Some(u) = order.get(pos) else { return };
    if m.shift {
        let a = s.anchor.unwrap_or(pos).min(order.len().saturating_sub(1));
        let (lo, hi) = (a.min(pos), a.max(pos));
        if !m.command {
            s.sel.clear();
        }
        s.sel.extend(order[lo..=hi].iter().cloned());
    } else if m.command {
        if !s.sel.remove(u) {
            s.sel.insert(u.clone());
        }
        s.anchor = Some(pos);
    } else {
        s.sel = [u.clone()].into_iter().collect();
        s.anchor = Some(pos);
    }
}

#[derive(Default)]
struct EditAct {
    /// index into libtab types() (shortcut order)
    target: Option<usize>,
    remove: bool,
    undo: bool,
    show: bool,
    clear: bool,
}

/// Bar above Defect List / Mosaic View: fix the target type of the selected defects in the library.
fn edit_bar(app: &mut App, ui: &mut egui::Ui, e: &mut EditAct) {
    let types = app.lib.types();
    let busy = app.lib.busy.is_some();
    let lib_status = app.lib.status.clone();
    let s = app.cls.sim.as_mut().unwrap();
    let n = s.sel.len();
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(format!("{n} selected")).strong());
        ui.add_enabled_ui(n > 0 && !busy, |ui| {
            ui.menu_button("Set target type ⏷", |ui| {
                for (k, t) in types.iter().enumerate() {
                    let key = crate::libtab::TYPE_KEYS.get(k).map(|x| format!("   ({})", x.1)).unwrap_or_default();
                    if ui.button(format!("{t}{key}")).clicked() {
                        e.target = Some(k);
                        ui.close_menu();
                    }
                }
            })
            .response
            .on_hover_text("Put the selected defects into another target type (keys 1-9, 0, a-k like the Library tab)");
            e.remove |= ui.button("Remove from library").on_hover_text("Delete key").clicked();
        });
        e.undo |= ui.button("Undo").on_hover_text("Ctrl+Z: undo the last change of the library").clicked();
        e.show |= ui.add_enabled(n == 1, egui::Button::new("Show in Library")).on_hover_text("Open the Library tab with this defect selected").clicked();
        if n > 0 && ui.small_button("Clear selection").clicked() {
            e.clear = true;
        }
        if !lib_status.is_empty() {
            ui.separator();
            ui.label(RichText::new(lib_status).small());
        }
    });
    ui.add_space(2.0);
}

/// Library indexes of the selected defects.
fn sel_idx(app: &App) -> Vec<usize> {
    let (Some(l), Some(s)) = (app.lib.lib.as_ref(), app.cls.sim.as_ref()) else { return vec![] };
    s.sel.iter().filter_map(|u| l.by_uuid.get(u).copied()).collect()
}

fn do_edit(app: &mut App, e: EditAct) {
    if e.clear {
        if let Some(s) = app.cls.sim.as_mut() {
            s.sel.clear();
            s.anchor = None;
        }
    }
    if let Some(k) = e.target {
        let idx = sel_idx(app);
        if let Some(t) = app.lib.types().get(k).cloned().filter(|_| !idx.is_empty()) {
            // same as a drop in the Library tab: saved at once, Ctrl+Z undoes it; the view runs again
            crate::libtab::assign(app, crate::libtab::Source::Library, idx, t);
        }
    }
    if e.remove {
        let idx = sel_idx(app);
        if !idx.is_empty() {
            // the Library tab's confirm dialog (it is shown on every tab)
            app.lib.dlg = Some(crate::libtab::Dlg::Remove { idx, armed: false });
        }
    }
    if e.undo {
        crate::libtab::undo(app);
    }
    if e.show {
        if let Some(&i) = sel_idx(app).first() {
            app.lib.source = crate::libtab::Source::Library;
            app.lib.show = crate::libtab::Show::All;
            app.lib.scanner_f.clear();
            app.lib.sel = [i].into_iter().collect();
            app.lib.anchor = Some(i);
            app.lib.focus = Some(i);
            app.lib.scroll_to = Some(i);
            app.lib.invalidate();
            app.tab = crate::app::Tab::Library;
        }
    }
}

fn checks_tab(s: &mut SimUi, ui: &mut egui::Ui, a: &mut Acts, off: i64, waiting: bool) {
    egui::ScrollArea::vertical().id_salt("simchecks").auto_shrink([false, false]).show(ui, |ui| {
        ui.heading("Do the recipe numbers point at the right feature values?");
        ui.add_space(4.0);
        // level 1
        ui.label(RichText::new("1. Automatic (every run)").strong());
        match &s.run {
            None => {
                ui.label(RichText::new("Run the simulation first.").weak());
            }
            Some(r) => {
                let (errs, warns) = (r.auto.errors(), r.auto.warnings());
                if errs.is_empty() && warns.is_empty() {
                    ui.colored_label(GREEN, "✔ feature set known to the recipe, same number of values in every defect, every recipe number has a value, layout verified");
                }
                for e in &errs {
                    ui.colored_label(RED, format!("✖ {e}"));
                }
                for w in &warns {
                    ui.colored_label(AMBER, format!("⚠ {w}"));
                }
                egui::CollapsingHeader::new(format!("Recipe numbers used ({})", r.labels.len())).id_salt("simlabels").show(ui, |ui| {
                    ui.label(RichText::new("Labels only: the value is taken by number. A row in amber has another name in the Toolkit list — check it is the same feature.").weak().small());
                    egui::Grid::new("simlabgrid").striped(true).show(ui, |ui| {
                        ui.strong("No.");
                        ui.strong("Lines");
                        ui.strong("Value read (FS5D Viewer name)");
                        ui.strong("Toolkit list name");
                        ui.end_row();
                        for (i, n, mine, tk) in &r.labels {
                            let differ = !tk.is_empty() && sim::norm(tk) != sim::norm(mine.trim_start_matches("record field "));
                            ui.label(i.to_string());
                            ui.label(n.to_string());
                            ui.label(mine);
                            if differ {
                                ui.colored_label(AMBER, tk);
                            } else {
                                ui.label(tk);
                            }
                            ui.end_row();
                        }
                    });
                });
            }
        }
        ui.add_space(8.0);
        // level 2
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("2. Toolkit feature number list").strong());
            a.num = ui.button("Load list…").on_hover_text("The plant's ISRA Toolkit list, \"19 = Dist. Length BB\" per line").clicked();
        });
        if s.numbering.is_none() && waiting {
            ui.label(RichText::new("The list is checked once the feature values of the library are read (press Run).").weak());
        }
        if let Some((f, c)) = &s.numbering {
            match c.offset {
                None => {
                    ui.colored_label(RED, format!("✖ {f}: no name of the list matches a feature name of FS5D Viewer"));
                }
                Some(o) => {
                    let col = if c.moved.is_empty() { GREEN } else { RED };
                    ui.colored_label(col, format!("{} {f}: {} of {} names at number = position + {o}", if c.moved.is_empty() { "✔" } else { "✖" }, c.agree, c.compared));
                    if o != off {
                        ui.horizontal(|ui| {
                            ui.colored_label(RED, format!("The list says offset {o}, the simulation uses {off}."));
                            if ui.button(format!("Use {o}")).clicked() {
                                a.set_off = Some(o);
                            }
                        });
                    }
                    for (p, nm, n) in c.moved.iter().take(15) {
                        ui.colored_label(RED, format!("   position {p} {nm:?} is number {n} in the list (expected {})", *p as i64 + o));
                    }
                    if c.moved.len() > 15 {
                        ui.label(format!("   … {} more", c.moved.len() - 15));
                    }
                    if !c.relabelled.is_empty() {
                        egui::CollapsingHeader::new(format!("{} number(s) with another label (same slot)", c.relabelled.len())).id_salt("simrelab").show(ui, |ui| {
                            for (n, x, y) in &c.relabelled {
                                ui.label(format!("{n}: list {x:?}  ·  FS5D Viewer {y:?}"));
                            }
                        });
                    }
                }
            }
        }
        ui.add_space(8.0);
        // level 3
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("3. By value, against a Toolkit export").strong());
            a.exp = ui.add_enabled(s.busy.is_none(), egui::Button::new("Check with Toolkit export…")).on_hover_text("An .xlsx exported by the ISRA Toolkit (Defect List) with some defects of this library: every feature value is compared by Defect UUID").clicked();
        });
        if let Some((f, c)) = &s.values {
            if c.matched == 0 {
                ui.colored_label(RED, format!("✖ {f}: none of its {} defects is in the library (matched by Defect UUID)", c.defects_in_export));
            } else {
                let ok = c.ok();
                ui.colored_label(if ok { GREEN } else { RED }, format!("{} {f}: {} defects compared, {} of {} features identical on every defect{}", if ok { "✔" } else { "✖" }, c.matched, c.identical(), c.feats.len(), if ok { " — layout saved as verified" } else { "" }));
                for (p, nm, h, eq, n) in c.differing().into_iter().take(15) {
                    let found = c.found_in.get(p).map(|x| format!("; the values are in column {x:?}")).unwrap_or_default();
                    ui.colored_label(RED, format!("   position {p} {nm:?} vs column {:?}: {eq}/{n} equal{found}", h.clone().unwrap_or_default()));
                }
                let nc = c.no_column();
                if !nc.is_empty() {
                    ui.colored_label(AMBER, format!("   {} feature name(s) have no column of that name in the export: {}", nc.len(), nc.iter().take(6).map(|x| x.1.clone()).collect::<Vec<_>>().join(", ")));
                }
            }
        }
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("End to end").strong());
            a.cmp = ui.add_enabled(s.run.is_some() && s.busy.is_none(), egui::Button::new("Compare with FS5D_Simulator result…")).on_hover_text("A FS5D-Analysis .xlsx (Output sheet) made from the same defects").clicked();
        });
        if let Some((f, n, eq, d)) = &s.result_cmp {
            ui.colored_label(if *n > 0 && eq == n { GREEN } else { RED }, format!("{} {f}: {eq} of {n} defects get the same type", if *n > 0 && eq == n { "✔" } else { "✖" }));
            for (u, x, y) in d.iter().take(10) {
                ui.label(format!("   {u}: simulator {x:?}, here {y:?}"));
            }
        }
    });
}
