//! Library tab: pick defects from the open period (or look through the library) in a mosaic and put them
//! into target types. Every drop is written to the library folder at once (see library.rs).
//! Left: the period filters (or library filters), centre: mosaic, right: the Drop panel.

use crate::ai;
use crate::app::{App, Tab};
use crate::library::{self, Entry, Library, NewItem};
use crate::map;
use crate::mosaic::Mosaic;
use crate::util::{clock, fmt_int};
use eframe::egui::{self, Color32, RichText, Sense, Stroke, Vec2};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

pub const OK_C: Color32 = Color32::from_rgb(0x2e, 0xa0, 0x43);
pub const CHG_C: Color32 = Color32::from_rgb(0xe0, 0x8a, 0x1e);
const SEL_C: Color32 = Color32::from_rgb(57, 135, 229);
const MULTI_C: Color32 = Color32::from_rgb(0xf0, 0xdc, 0x00);
const AI_C: Color32 = Color32::from_rgb(0x7b, 0x4f, 0xc4);
const AI_UNSURE_C: Color32 = Color32::from_rgb(0x80, 0x80, 0x80);
const MAX_DROP: usize = 5000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    Period,
    Library,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Show {
    All,
    NotIn,
    In,
    Corrected,
    ScannerOk,
    Target(String),
}

pub enum Dlg {
    New { name: String, parent: String, err: String },
    Rename { name: String, err: String },
    RenameType { from: String, to: String, err: String },
    Remove { idx: Vec<usize> },
}

/// AI filter of the mosaic.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum AiShow {
    All,
    /// probability above the threshold of the suggested type
    Suggested,
    Uncertain,
    NotRun,
    /// the image could not be read or has no 6 channels
    Failed,
    /// suggested (above threshold) as this type
    Type(String),
    /// suggested (above threshold) as another type than the library target
    Disagree,
}

/// AI model and its suggestions (they belong to the loaded model; a new model clears them).
pub struct AiUi {
    pub model: Option<Arc<ai::Model>>,
    pub loading: bool,
    pub err: String,
    tried: bool,
    /// bumps when the suggestions change (the mosaic list is rebuilt)
    pub gen: u64,
    /// period row -> suggestion, for the period `rows_for`
    pub rows: HashMap<usize, ai::Pred>,
    pub rows_err: HashSet<usize>,
    rows_for: Option<PathBuf>,
    /// library defect UUID -> suggestion
    pub lib: HashMap<String, ai::Pred>,
    pub lib_err: HashSet<String>,
    /// running: (done, total, cancel)
    pub run: Option<(Arc<AtomicUsize>, usize, Arc<AtomicBool>)>,
    pub show: AiShow,
}

impl AiUi {
    fn new() -> AiUi {
        AiUi {
            model: None,
            loading: false,
            err: String::new(),
            tried: false,
            gen: 0,
            rows: HashMap::new(),
            rows_err: HashSet::new(),
            rows_for: None,
            lib: HashMap::new(),
            lib_err: HashSet::new(),
            run: None,
            show: AiShow::All,
        }
    }
    fn clear(&mut self) {
        self.rows.clear();
        self.rows_err.clear();
        self.lib.clear();
        self.lib_err.clear();
        self.gen += 1;
    }
    /// Type name of a suggestion.
    pub fn type_of(&self, p: &ai::Pred) -> String {
        self.model.as_ref().and_then(|m| m.classes.get(p.class).cloned()).unwrap_or_default()
    }
    /// Does a defect pass the AI filter? (pred, failed, library target)
    fn pass(&self, p: Option<&ai::Pred>, failed: bool, target: Option<&str>) -> bool {
        match &self.show {
            AiShow::All => true,
            AiShow::Suggested => p.map(|p| p.accepted).unwrap_or(false),
            AiShow::Uncertain => p.map(|p| !p.accepted).unwrap_or(false),
            AiShow::NotRun => p.is_none() && !failed,
            AiShow::Failed => failed,
            AiShow::Type(t) => p.map(|p| p.accepted && self.type_of(p) == *t).unwrap_or(false),
            AiShow::Disagree => match (p, target) {
                (Some(p), Some(t)) => p.accepted && !self.type_of(p).trim().eq_ignore_ascii_case(t.trim()),
                _ => false,
            },
        }
    }
}

/// Dragged tiles: (source, keys).
#[derive(Clone)]
pub struct DragSel(pub Source, pub Vec<usize>);

pub struct LibUi {
    pub lib: Option<Library>,
    pub source: Source,
    pub show: Show,
    pub scanner_f: String,
    pub scan_off: BTreeSet<String>,
    pub period_off: BTreeSet<String>,
    pub list: Vec<usize>,
    list_key: Option<(u64, u64, Source, Show, String, usize, u64, AiShow)>,
    pub sel: BTreeSet<usize>,
    pub anchor: Option<usize>,
    pub focus: Option<usize>,
    pub comment: String,
    pub new_type: String,
    /// period row -> UUID of the defects that are in the library (for the open period)
    pub row_uuid: HashMap<usize, String>,
    row_map_for: Option<(PathBuf, u64)>,
    pub thumbs: Mosaic,
    pub busy: Option<(String, Arc<AtomicUsize>, usize)>,
    pub dlg: Option<Dlg>,
    pending: Option<(Source, Vec<usize>, String)>,
    band: Option<(egui::Pos2, BTreeSet<usize>)>,
    pub status: String,
    cols: usize,
    pub scroll_to: Option<usize>,
    open_gen: u64,
    tried_last: bool,
    pub ai: AiUi,
    /// drops waiting for the one in progress (Accept suggestions: one drop per type)
    pub queue: VecDeque<QueuedDrop>,
    /// `row_uuid` is complete for the open period and library (worked out in the background)
    pub row_map_ready: bool,
}

/// A drop of Accept suggestions: period rows, valid only for that period and library; only adds new defects.
pub struct QueuedDrop {
    pub rows: Vec<usize>,
    pub target: String,
    pub folder: PathBuf,
    pub open_gen: u64,
}

impl LibUi {
    pub fn new(repaint: Arc<dyn Fn() + Send + Sync>) -> LibUi {
        LibUi {
            lib: None,
            source: Source::Period,
            show: Show::All,
            scanner_f: String::new(),
            scan_off: BTreeSet::new(),
            period_off: BTreeSet::new(),
            list: vec![],
            list_key: None,
            sel: BTreeSet::new(),
            anchor: None,
            focus: None,
            comment: String::new(),
            new_type: String::new(),
            row_uuid: HashMap::new(),
            row_map_for: None,
            thumbs: Mosaic::new(repaint),
            busy: None,
            dlg: None,
            pending: None,
            band: None,
            status: String::new(),
            cols: 1,
            scroll_to: None,
            open_gen: 0,
            tried_last: false,
            ai: AiUi::new(),
            queue: VecDeque::new(),
            row_map_ready: false,
        }
    }

    pub fn invalidate(&mut self) {
        self.list_key = None;
    }

    /// Target type of a period row, if it is in the library.
    pub fn row_target(&self, row: usize) -> Option<&Entry> {
        let u = self.row_uuid.get(&row)?;
        self.lib.as_ref()?.get(u)
    }

    /// Target types in shortcut order: the common types first (keys 1-9, 0), then the rest as listed (a-k).
    pub fn types(&self) -> Vec<String> {
        let t = self.lib.as_ref().map(|l| l.types.clone()).unwrap_or_else(|| library::DEFAULT_TYPES.iter().map(|s| s.to_string()).collect());
        shortcut_order(t)
    }
}

/// Types that get the number keys 1..9, 0 (matched ignoring case, spaces and "_").
pub const FIRST_TYPES: [&str; 10] = ["Bubble", "Stone", "Knot", "Top_Tin", "Tin Stain", "Tin Oxide", "Tin (Bottom)", "Void", "Dirt", "Rollermark"];

fn type_key(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric() || *c == '(' || *c == ')').flat_map(|c| c.to_lowercase()).collect()
}

pub fn shortcut_order(t: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for f in FIRST_TYPES {
        let k = type_key(f);
        if let Some(x) = t.iter().find(|x| type_key(x) == k && !out.contains(x)) {
            out.push(x.clone());
        }
    }
    for x in t {
        if !out.contains(&x) {
            out.push(x);
        }
    }
    out
}

/// Shortcut keys of the target types, in list order: 1..9, 0, then a..k.
pub const TYPE_KEYS: [(egui::Key, &str); 21] = [
    (egui::Key::Num1, "1"),
    (egui::Key::Num2, "2"),
    (egui::Key::Num3, "3"),
    (egui::Key::Num4, "4"),
    (egui::Key::Num5, "5"),
    (egui::Key::Num6, "6"),
    (egui::Key::Num7, "7"),
    (egui::Key::Num8, "8"),
    (egui::Key::Num9, "9"),
    (egui::Key::Num0, "0"),
    (egui::Key::A, "a"),
    (egui::Key::B, "b"),
    (egui::Key::C, "c"),
    (egui::Key::D, "d"),
    (egui::Key::E, "e"),
    (egui::Key::F, "f"),
    (egui::Key::G, "g"),
    (egui::Key::H, "h"),
    (egui::Key::I, "i"),
    (egui::Key::J, "j"),
    (egui::Key::K, "k"),
];

/// Index of the target type whose shortcut was pressed (no modifier keys).
pub fn type_key_pressed(i: &egui::InputState) -> Option<usize> {
    if i.modifiers.any() {
        return None;
    }
    TYPE_KEYS.iter().position(|(k, _)| i.key_pressed(*k))
}

// ---------------------------------------------------------------- open / create

pub fn default_parent(app: &App) -> String {
    if let Some(p) = app.st.str("library_root").filter(|p| Path::new(p).is_dir()) {
        return p;
    }
    if let Some(h) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        let d = PathBuf::from(h).join("Documents");
        let d = if d.is_dir() { d } else { PathBuf::from(std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).unwrap()) };
        return d.join("FS5D_Library").display().to_string();
    }
    String::new()
}

pub fn set_library(app: &mut App, lib: Library) {
    app.st.set("library_last", json!(lib.dir.display().to_string()));
    if let Some(p) = lib.dir.parent() {
        app.st.set("library_root", json!(p.display().to_string()));
    }
    app.lib.status = format!("Library “{}”: {} defects.", lib.name, lib.entries.len());
    app.lib.lib = Some(lib);
    app.lib.open_gen += 1;
    app.lib.queue.clear();
    app.lib.ai.lib.clear();
    app.lib.ai.lib_err.clear();
    app.lib.ai.gen += 1;
    app.lib.row_map_ready = false;
    app.lib.row_map_for = None;
    app.lib.row_uuid.clear();
    app.lib.sel.clear();
    app.lib.thumbs.reset();
    app.lib.invalidate();
}

/// Open the library used last (once).
pub fn open_last(app: &mut App) {
    if app.lib.tried_last || app.lib.lib.is_some() {
        return;
    }
    app.lib.tried_last = true;
    if let Some(d) = app.st.str("library_last") {
        if let Ok(l) = Library::open(Path::new(&d)) {
            set_library(app, l);
        }
    }
    // FS5D_LIB_IMPORT=<drop.csv> imports a Toolkit drop at start (for testing)
    if let Ok(f) = std::env::var("FS5D_LIB_IMPORT") {
        import_drop_file(app, PathBuf::from(f));
    }
}

fn load_dialog(app: &mut App) {
    let mut dlg = rfd::FileDialog::new().set_title("Choose the library folder (it holds library.json)");
    let start = app.lib.lib.as_ref().and_then(|l| l.dir.parent().map(|p| p.to_path_buf())).or_else(|| Some(PathBuf::from(default_parent(app))));
    if let Some(s) = start.filter(|s| s.is_dir()) {
        dlg = dlg.set_directory(s);
    }
    let Some(d) = dlg.pick_folder() else { return };
    match Library::open(&d) {
        Ok(l) => set_library(app, l),
        Err(e) => app.lib.status = e,
    }
}

// ---------------------------------------------------------------- period rows <-> library

/// Which rows of the open period are in the library (worked out in the background).
pub fn refresh_row_map(app: &mut App) {
    let (Some(p), Some(lib)) = (app.period.clone(), app.lib.lib.as_ref()) else { return };
    let key = (p.folder.clone(), app.lib.open_gen);
    if app.lib.row_map_for.as_ref() == Some(&key) {
        return;
    }
    app.lib.row_map_for = Some(key.clone());
    app.lib.row_uuid.clear();
    app.lib.row_map_ready = false;
    let uuids: Vec<String> = lib.entries.iter().map(|e| e.uuid.clone()).collect();
    app.spawn(
        move || uuids.into_iter().filter_map(|u| p.row_by_uuid(&u).map(|r| (r, u))).collect::<Vec<_>>(),
        move |app, _, v| {
            if app.lib.row_map_for.as_ref() == Some(&key) {
                app.lib.row_uuid.extend(v);
                app.lib.row_map_ready = true;
                app.lib.invalidate();
            }
        },
    );
}

// ---------------------------------------------------------------- assign / remove

fn comment(app: &App) -> String {
    app.lib.comment.trim().to_string()
}

/// Put defects (period rows or library indexes) into a target type.
pub fn assign(app: &mut App, src: Source, keys: Vec<usize>, target: String) {
    assign_ex(app, src, keys, target, false);
}

/// `add_only`: only new defects are added; one already in the library (found when the files are written) keeps its
/// target type. Used by Accept suggestions so that it never changes what the user has set.
fn assign_ex(app: &mut App, src: Source, keys: Vec<usize>, target: String, add_only: bool) {
    if keys.is_empty() || target.is_empty() {
        return;
    }
    ai_sync_period(app);
    if app.lib.lib.is_none() {
        app.lib.pending = Some((src, keys, target));
        let parent = default_parent(app);
        app.lib.dlg = Some(Dlg::New { name: String::new(), parent, err: "Name the library first: every drop is saved into it.".into() });
        return;
    }
    if app.lib.busy.is_some() {
        app.lib.status = "Still adding the previous drop… try again in a moment.".into();
        return;
    }
    let cmt = comment(app);
    advance(app, src, &keys);
    match src {
        Source::Library => {
            let lib = app.lib.lib.as_mut().unwrap();
            let (n, errs) = lib.retype(&keys, &target, &cmt);
            app.lib.status = msg(n, &target, &errs);
        }
        Source::Period => {
            let Some(p) = app.period.clone() else { return };
            let lib = app.lib.lib.as_ref().unwrap();
            let mut have = vec![];
            let mut new_rows = vec![];
            for &r in &keys {
                match app.lib.row_uuid.get(&r).and_then(|u| lib.by_uuid.get(u)) {
                    Some(&i) => have.push(i),
                    None => new_rows.push(r),
                }
            }
            if !have.is_empty() && !add_only {
                let lib = app.lib.lib.as_mut().unwrap();
                let (n, errs) = lib.retype(&have, &target, &cmt);
                app.lib.status = msg(n, &target, &errs);
            }
            if new_rows.is_empty() {
                app.lib.invalidate();
                return;
            }
            if new_rows.len() > MAX_DROP {
                app.lib.status = format!("{} defects is too many for one drop; at most {} at a time.", new_rows.len(), MAX_DROP);
                return;
            }
            // the AI suggestion of each new defect is kept with it (model, type, probability)
            let ai_info: HashMap<usize, (String, String, f64)> = match &app.lib.ai.model {
                Some(m) => new_rows
                    .iter()
                    .filter_map(|r| app.lib.ai.rows.get(r).map(|p| (*r, (m.name.clone(), app.lib.ai.type_of(p), p.conf as f64))))
                    .collect(),
                None => HashMap::new(),
            };
            let prog = Arc::new(AtomicUsize::new(0));
            app.lib.busy = Some((format!("Adding {} defects to {}…", new_rows.len(), target), prog.clone(), new_rows.len()));
            let images = app.images.clone();
            let roots = app.image_roots();
            let rp = app.repaint.clone();
            let t2 = target.clone();
            app.spawn(
                move || {
                    for r in &roots {
                        images.ensure(r, rp.clone());
                    }
                    let t0 = std::time::Instant::now();
                    while images.building(&roots) && t0.elapsed().as_secs() < 120 {
                        std::thread::sleep(std::time::Duration::from_millis(100));
                    }
                    let mut out = vec![];
                    let mut errs = vec![];
                    for r in new_rows {
                        match build_item(&p, &images, &roots, r, &rp, &t2, &cmt) {
                            Ok(mut it) => {
                                if let Some((m, t, c)) = ai_info.get(&r) {
                                    it.entry.ai_model = m.clone();
                                    it.entry.ai_type = t.clone();
                                    it.entry.ai_conf = *c;
                                }
                                out.push((r, it))
                            }
                            Err(e) => errs.push(e),
                        }
                        prog.fetch_add(1, Ordering::Relaxed);
                        rp();
                    }
                    (p.folder.clone(), out, errs)
                },
                move |app, _, (folder, mut out, mut errs)| {
                    app.lib.busy = None;
                    let same = app.period.as_ref().map(|p| p.folder == folder).unwrap_or(false);
                    let Some(lib) = app.lib.lib.as_mut() else { return };
                    let mut kept = 0;
                    if add_only {
                        let n0 = out.len();
                        out.retain(|(_, it)| !lib.by_uuid.contains_key(&it.entry.uuid));
                        kept = n0 - out.len();
                    }
                    let rows: Vec<(usize, String)> = out.iter().map(|(r, it)| (*r, it.entry.uuid.clone())).collect();
                    let noimg = out.iter().filter(|(_, it)| it.bin.is_none()).count();
                    let (n, e2) = lib.put(out.into_iter().map(|x| x.1).collect());
                    errs.extend(e2);
                    if same {
                        app.lib.row_uuid.extend(rows);
                    }
                    let mut m = msg(n, &target, &errs);
                    if noimg > 0 {
                        m += &format!(" {} had no image file (kept with features only).", noimg);
                    }
                    if kept > 0 {
                        m += &format!(" {} already in the library kept their target type.", kept);
                    }
                    app.lib.status = m;
                    app.lib.invalidate();
                },
            );
        }
    }
    app.lib.invalidate();
}

fn msg(n: usize, target: &str, errs: &[String]) -> String {
    let mut m = format!("{} defect{} → {}. Ctrl+Z undoes.", n, if n == 1 { "" } else { "s" }, target);
    if !errs.is_empty() {
        m += &format!(" Problems: {}{}", errs.iter().take(3).cloned().collect::<Vec<_>>().join("; "), if errs.len() > 3 { "; …" } else { "" });
    }
    m
}

/// After a single defect is assigned, move the focus to the next tile (fast sorting with number keys).
fn advance(app: &mut App, src: Source, keys: &[usize]) {
    if keys.len() != 1 || src != app.lib.source {
        return;
    }
    if let Some(pos) = app.lib.list.iter().position(|&k| k == keys[0]) {
        if let Some(&next) = app.lib.list.get(pos + 1) {
            app.lib.sel = [next].into_iter().collect();
            app.lib.anchor = Some(next);
            app.lib.focus = Some(next);
            app.lib.scroll_to = Some(next);
        }
    }
}

/// Everything kept for a period defect: the .bin (original, or built from .bmp), the defect row and features.
pub fn build_item(
    p: &crate::data::Period,
    images: &Arc<crate::data::Images>,
    roots: &[PathBuf],
    row: usize,
    rp: &Arc<dyn Fn() + Send + Sync>,
    target: &str,
    cmt: &str,
) -> Result<NewItem, String> {
    let fields = p.row_dict("defect", row, false)?;
    let get = |k: &str| fields.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()).unwrap_or(crate::myisam::Value::Null);
    let txt = |k: &str| match get(k) {
        crate::myisam::Value::Null => String::new(),
        v => v.to_text(),
    };
    let uuid = txt("UUID").to_uppercase();
    if uuid.is_empty() {
        return Err(format!("row {} has no UUID", row));
    }
    let imgs = crate::data::load_defect_images(p, images, roots, row, rp);
    let bin = if imgs.channels.is_empty() {
        None
    } else {
        crate::export::build_bin(p, &fields, imgs.path.as_deref(), imgs.source, &imgs.channels, &imgs.image_rows).ok().map(|x| x.0)
    };
    let fb = crate::export::defect_features(p, get("DefectId").as_i64().unwrap_or(0)).or(imgs.features.clone());
    let ftxt: Vec<(String, String)> = fields.iter().map(|(k, v)| (k.clone(), map::val_text(v))).collect();
    let f = |k: &str| get(k).as_f64().unwrap_or(f64::NAN);
    let entry = Entry {
        uuid: uuid.clone(),
        target: target.to_string(),
        comment: cmt.to_string(),
        scanner: txt("TypeName"),
        class: txt("ClassName"),
        defect_id: get("DefectId").as_i64().unwrap_or(0),
        time: txt("Time"),
        period: p.name.clone(),
        camera: get("Camera").as_i64().unwrap_or(-1),
        length: f("UserSizeLength"),
        width: f("UserSizeWidth"),
        area: f("MechanicalArea"),
        ..Default::default()
    };
    Ok(NewItem { side: library::side_json(&uuid, &p.name, &ftxt, fb.as_ref()), entry, bin })
}

fn ask_remove(app: &mut App) {
    if app.lib.lib.is_none() || app.lib.sel.is_empty() {
        return;
    }
    let lib = app.lib.lib.as_ref().unwrap();
    let idx: Vec<usize> = match app.lib.source {
        Source::Library => app.lib.sel.iter().copied().collect(),
        Source::Period => app.lib.sel.iter().filter_map(|r| app.lib.row_uuid.get(r).and_then(|u| lib.by_uuid.get(u)).copied()).collect(),
    };
    if idx.is_empty() {
        app.lib.status = "None of the selected defects is in the library.".into();
        return;
    }
    app.lib.dlg = Some(Dlg::Remove { idx });
}

pub fn undo(app: &mut App) {
    let Some(lib) = app.lib.lib.as_mut() else { return };
    app.lib.status = lib.undo_last().unwrap_or_else(|| "Nothing to undo.".into());
    if app.lib.source == Source::Library {
        app.lib.sel.clear();
    }
    app.lib.invalidate();
}

// ---------------------------------------------------------------- list

fn build_list(app: &mut App) {
    let lv = app.lib.lib.as_ref().map(|l| l.version).unwrap_or(0);
    let key = (
        app.f.version,
        lv,
        app.lib.source,
        app.lib.show.clone(),
        app.lib.scanner_f.clone(),
        app.lib.row_uuid.len() + app.lib.scan_off.len() * 7919 + app.lib.period_off.len() * 104729,
        app.lib.ai.gen,
        app.lib.ai.show.clone(),
    );
    if app.lib.list_key.as_ref() == Some(&key) {
        return;
    }
    app.lib.list_key = Some(key);
    let show = app.lib.show.clone();
    let pass = |e: Option<&Entry>| -> bool {
        match &show {
            Show::All => true,
            Show::NotIn => e.is_none(),
            Show::In => e.is_some(),
            Show::Corrected => e.map(|e| !e.scanner_ok()).unwrap_or(false),
            Show::ScannerOk => e.map(|e| e.scanner_ok()).unwrap_or(false),
            Show::Target(t) => e.map(|e| &e.target == t).unwrap_or(false),
        }
    };
    let mut list = vec![];
    match app.lib.source {
        Source::Period => {
            if let Some(d) = app.d.clone() {
                let sf = app.lib.scanner_f.clone();
                for &i in &d.order_time {
                    let iu = i as usize;
                    if !app.f.mask.get(iu).copied().unwrap_or(false) {
                        continue;
                    }
                    if !sf.is_empty() && d.types[d.ty[iu] as usize] != sf {
                        continue;
                    }
                    let e = app.lib.row_target(iu);
                    if !pass(e) {
                        continue;
                    }
                    let ai = &app.lib.ai;
                    if !ai.pass(ai.rows.get(&iu), ai.rows_err.contains(&iu), e.map(|e| e.target.as_str())) {
                        continue;
                    }
                    list.push(iu);
                }
            }
        }
        Source::Library => {
            if let Some(lib) = &app.lib.lib {
                let mut v: Vec<usize> = (0..lib.entries.len())
                    .filter(|&i| {
                        let e = &lib.entries[i];
                        (app.lib.scanner_f.is_empty() || e.scanner == app.lib.scanner_f)
                            && !app.lib.scan_off.contains(&e.scanner)
                            && !app.lib.period_off.contains(&e.period)
                            && pass(Some(e))
                            && app.lib.ai.pass(app.lib.ai.lib.get(&e.uuid), app.lib.ai.lib_err.contains(&e.uuid), Some(&e.target))
                    })
                    .collect();
                v.sort_by(|&a, &b| lib.entries[a].time.cmp(&lib.entries[b].time).then(a.cmp(&b)));
                list = v;
            }
        }
    }
    let set: BTreeSet<usize> = list.iter().copied().collect();
    app.lib.sel.retain(|k| set.contains(k));
    app.lib.list = list;
}

// ---------------------------------------------------------------- the tab

pub fn ui(app: &mut App, ctx: &egui::Context, ui: &mut egui::Ui) {
    open_last(app);
    ai_open_last(app);
    refresh_row_map(app);
    ai_sync_period(app);
    // queued Accept drops: only while the same period and library are open
    if app.lib.busy.is_none() && app.lib.row_map_ready {
        if let Some(q) = app.lib.queue.pop_front() {
            let same = app.period.as_ref().map(|p| p.folder == q.folder).unwrap_or(false) && q.open_gen == app.lib.open_gen;
            if same {
                assign_ex(app, Source::Period, q.rows, q.target, true);
            } else {
                app.lib.queue.clear();
                app.lib.status = "Accept suggestions stopped: another period or library was opened.".into();
            }
        }
    }
    // thumbnails of library files follow the mosaic display options
    if app.lib.thumbs.stretch != app.mos.stretch {
        app.lib.thumbs.stretch = app.mos.stretch;
        app.lib.thumbs.reset();
    }
    app.lib.thumbs.ch = app.mos.ch;
    app.lib.thumbs.all = app.mos.all;
    app.lib.thumbs.poll(ctx);
    build_list(app);
    egui::SidePanel::left("lfilters").resizable(true).default_width(250.0).min_width(200.0).max_width(340.0).show_inside(ui, |ui| {
        if app.lib.source == Source::Period {
            if app.d.is_some() {
                map::filter_panel(app, ui)
            } else {
                ui.label(RichText::new("No period open.").weak());
            }
        } else {
            library_filters(app, ui)
        }
    });
    egui::SidePanel::right("ldrop").resizable(true).default_width(380.0).min_width(300.0).max_width(620.0).show_inside(ui, |ui| drop_panel(app, ctx, ui));
    egui::CentralPanel::default().frame(egui::Frame::new().inner_margin(4.0)).show_inside(ui, |ui| grid(app, ctx, ui));
    keys(app, ctx);
    drag_label(app, ctx);
    if app.lib.busy.is_some() || app.lib.ai.run.is_some() || !app.lib.queue.is_empty() || app.lib.ai.loading {
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }
}

fn library_filters(app: &mut App, ui: &mut egui::Ui) {
    ui.strong("Library filters");
    ui.separator();
    let Some(lib) = &app.lib.lib else {
        ui.label(RichText::new("No library open. Use New or Load on the right.").weak());
        return;
    };
    let mut sc: BTreeMap<String, usize> = BTreeMap::new();
    let mut pe: BTreeMap<String, usize> = BTreeMap::new();
    for e in &lib.entries {
        *sc.entry(e.scanner.clone()).or_default() += 1;
        *pe.entry(e.period.clone()).or_default() += 1;
    }
    let mut changed = false;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        for (title, m, off) in [("Scanner type", &sc, &mut app.lib.scan_off), ("Period", &pe, &mut app.lib.period_off)] {
            ui.horizontal(|ui| {
                ui.label(RichText::new(title).strong().small());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("all / none").clicked() {
                        if off.is_empty() {
                            off.extend(m.keys().cloned());
                        } else {
                            off.clear();
                        }
                        changed = true;
                    }
                });
            });
            for (k, n) in m {
                let mut on = !off.contains(k);
                let lab = if k.is_empty() { "(none)".to_string() } else { k.clone() };
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut on, lab).changed() {
                        if on {
                            off.remove(k);
                        } else {
                            off.insert(k.clone());
                        }
                        changed = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(RichText::new(n.to_string()).weak().small()));
                });
            }
            ui.add_space(8.0);
        }
        ui.label(RichText::new(format!("{} of {} defects shown", app.lib.list.len(), lib.entries.len())).weak().small());
    });
    if changed {
        app.lib.invalidate();
    }
}

fn status_of(e: Option<&Entry>) -> Option<(String, Color32)> {
    e.map(|e| (e.target.clone(), if e.scanner_ok() { OK_C } else { CHG_C }))
}

fn grid(app: &mut App, ctx: &egui::Context, ui: &mut egui::Ui) {
    let vi = app.vi;
    // source + filters
    ui.horizontal_wrapped(|ui| {
        ui.strong("Library");
        ui.separator();
        ui.label("Show defects from:");
        for (s, t) in [(Source::Period, "Open period"), (Source::Library, "Library")] {
            if ui.selectable_label(app.lib.source == s, t).clicked() && app.lib.source != s {
                app.lib.source = s;
                app.lib.sel.clear();
                app.lib.focus = None;
                app.lib.invalidate();
            }
        }
        ui.separator();
        let show_txt = |s: &Show| match s {
            Show::All => "All".to_string(),
            Show::NotIn => "Not in the library".to_string(),
            Show::In => "In the library".to_string(),
            Show::Corrected => "Corrected (target ≠ scanner)".to_string(),
            Show::ScannerOk => "Scanner correct".to_string(),
            Show::Target(t) => format!("Target type: {}", t),
        };
        let mut show = app.lib.show.clone();
        egui::ComboBox::from_id_salt("lshow").selected_text(show_txt(&show)).width(200.0).show_ui(ui, |ui| {
            let mut opts = vec![Show::All];
            if app.lib.source == Source::Period {
                opts.push(Show::NotIn);
                opts.push(Show::In);
            }
            opts.push(Show::Corrected);
            opts.push(Show::ScannerOk);
            for o in opts {
                let t = show_txt(&o);
                ui.selectable_value(&mut show, o, t);
            }
            ui.separator();
            for t in app.lib.types() {
                let o = Show::Target(t.clone());
                let txt = show_txt(&o);
                ui.selectable_value(&mut show, o, txt);
            }
        });
        if show != app.lib.show {
            app.lib.show = show;
            app.lib.invalidate();
        }
        ui.label("Scanner type:");
        let mut names: Vec<String> = match app.lib.source {
            Source::Period => app.d.as_ref().map(|d| d.types.clone()).unwrap_or_default(),
            Source::Library => app.lib.lib.as_ref().map(|l| l.entries.iter().map(|e| e.scanner.clone()).collect::<BTreeSet<_>>().into_iter().collect()).unwrap_or_default(),
        };
        names.sort();
        let mut sf = app.lib.scanner_f.clone();
        egui::ComboBox::from_id_salt("lscan").selected_text(if sf.is_empty() { "All".to_string() } else { sf.clone() }).width(150.0).show_ui(ui, |ui| {
            ui.selectable_value(&mut sf, String::new(), "All");
            for n in names {
                ui.selectable_value(&mut sf, n.clone(), n);
            }
        });
        if sf != app.lib.scanner_f {
            app.lib.scanner_f = sf;
            app.lib.invalidate();
        }
        if let Some(m) = app.lib.ai.model.clone() {
            ui.label("AI:");
            let ai_txt = |s: &AiShow| match s {
                AiShow::All => "All".to_string(),
                AiShow::Suggested => "Suggested (above threshold)".to_string(),
                AiShow::Uncertain => "Uncertain".to_string(),
                AiShow::NotRun => "Not run yet".to_string(),
                AiShow::Failed => "No usable image".to_string(),
                AiShow::Type(t) => format!("Suggests {}", t),
                AiShow::Disagree => "Suggests another type than the library".to_string(),
            };
            let mut a = app.lib.ai.show.clone();
            egui::ComboBox::from_id_salt("laishow").selected_text(ai_txt(&a)).width(180.0).show_ui(ui, |ui| {
                for o in [AiShow::All, AiShow::Suggested, AiShow::Uncertain, AiShow::NotRun, AiShow::Failed, AiShow::Disagree] {
                    let t = ai_txt(&o);
                    ui.selectable_value(&mut a, o, t);
                }
                ui.separator();
                for c in &m.classes {
                    let o = AiShow::Type(c.clone());
                    let t = ai_txt(&o);
                    ui.selectable_value(&mut a, o, t);
                }
            });
            if a != app.lib.ai.show {
                app.lib.ai.show = a;
                app.lib.invalidate();
            }
        }
        if ui.small_button("Select all").clicked() {
            app.lib.sel = app.lib.list.iter().copied().collect();
        }
        if !app.lib.sel.is_empty() && ui.small_button("Clear selection").clicked() {
            app.lib.sel.clear();
        }
        ui.label(RichText::new(format!("{} defects{}", fmt_int(app.lib.list.len() as i64, vi), if app.lib.sel.is_empty() { String::new() } else { format!(" · {} selected", app.lib.sel.len()) })).weak());
    });
    ui.horizontal_wrapped(|ui| {
        ui.label("Channel:");
        for k in 0..6 {
            let lab = app.ch_label(k);
            if ui.selectable_label(!app.mos.all && app.mos.ch == k, lab).clicked() {
                app.mos.all = false;
                app.mos.ch = k;
            }
        }
        if ui.selectable_label(app.mos.all, "All 6").clicked() {
            app.mos.all = true;
        }
        ui.separator();
        ui.label("Tile size");
        ui.add(egui::Slider::new(&mut app.mos.size, 70.0..=320.0).step_by(10.0).show_value(false));
        if ui.checkbox(&mut app.mos.stretch, "Boost contrast").changed() {
            app.mos.reset();
        }
    });
    // the toolbar may have changed the source or filters: rebuild before drawing tiles
    build_list(app);
    if app.lib.source == Source::Period && app.period.is_none() {
        ui.label(RichText::new("No period is open. Open one in Settings, or show the Library.").weak());
        return;
    }
    let roots = app.image_roots();
    if app.lib.source == Source::Period && roots.is_empty() {
        ui.colored_label(CHG_C, "No defect image folder set yet (Settings), so no images can be shown or copied.");
    }
    ui.separator();
    let gap = 8.0;
    let h_img = app.mos.size;
    let tile_w = if app.mos.all { (h_img * 2.3).round() } else { (h_img * 0.62).round() + 20.0 };
    let tile_h = h_img + 22.0;
    let cols = ((ui.available_width() - gap) / (tile_w + gap)).floor().max(1.0) as usize;
    app.lib.cols = cols;
    let n = app.lib.list.len();
    if n == 0 {
        let t = match (app.lib.source, app.lib.lib.is_some()) {
            (Source::Library, false) => "No library open. Click New (or Load) in the Drop panel.",
            (Source::Library, true) => "Nothing in the library matches the filters yet. Show the open period, select defects and drop them on a target type.",
            _ => "No defect matches the filters.",
        };
        ui.label(RichText::new(t).weak());
        return;
    }
    let nrows = n.div_ceil(cols);
    let mut sa = egui::ScrollArea::vertical().auto_shrink([false, false]).drag_to_scroll(false).id_salt("lgrid");
    if let Some(k) = app.lib.scroll_to.take() {
        if let Some(pos) = app.lib.list.iter().position(|&x| x == k) {
            let y = (pos / cols) as f32 * (tile_h + gap);
            sa = sa.vertical_scroll_offset((y - ui.available_height() / 2.0 + tile_h / 2.0).max(0.0));
        }
    }
    let d = app.d.clone();
    let src = app.lib.source;
    let mut clicked: Option<(usize, egui::Modifiers)> = None;
    let mut dbl: Option<usize> = None;
    let mut drag_from: Option<usize> = None;
    let mut want_rows: Vec<usize> = vec![];
    let mut want_files: Vec<(usize, Option<PathBuf>)> = vec![];
    let mut band_hits: BTreeSet<usize> = BTreeSet::new();
    let band_rect = app.lib.band.as_ref().and_then(|(a, _)| ctx.pointer_latest_pos().map(|b| egui::Rect::from_two_pos(*a, b)));
    let no_img = "No image";
    let mut tile_rects: Vec<egui::Rect> = vec![];
    let mut grid_area = egui::Rect::NOTHING;
    ui.spacing_mut().item_spacing.y = gap;
    sa.show_rows(ui, tile_h, nrows, |ui, range| {
        // rubber band: a press that does not land on a tile (checked against the tile rects below)
        let grid_clip = ui.clip_rect();
        if !ui.input(|i| i.pointer.any_down()) {
            app.lib.band = None;
        }
        grid_area = grid_clip;
        for r in range {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for c in 0..cols {
                    let k = r * cols + c;
                    if k >= n {
                        break;
                    }
                    let key = app.lib.list[k];
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(tile_w, tile_h), Sense::click_and_drag());
                    let p = ui.painter_at(rect);
                    p.rect_filled(rect, 4.0, ui.visuals().faint_bg_color);
                    let img_r = egui::Rect::from_min_size(rect.min + Vec2::new(4.0, 4.0), Vec2::new(tile_w - 8.0, h_img - 4.0));
                    // what to show
                    let (tag, cap, tm, aip) = match src {
                        Source::Period => {
                            want_rows.push(key);
                            app.mos.draw_thumb(&p, img_r, key, no_img);
                            let Some(d) = d.as_ref().filter(|d| key < d.n) else { continue };
                            (
                                status_of(app.lib.row_target(key)),
                                format!("{}  {}", d.id[key], d.types[d.ty[key] as usize]),
                                clock(d.t0 + d.t[key] as f64, true),
                                app.lib.ai.rows.get(&key).copied(),
                            )
                        }
                        Source::Library => {
                            let lib = app.lib.lib.as_ref().unwrap();
                            let Some(e) = lib.entries.get(key) else { continue };
                            want_files.push((e.key, lib.bin_path(e)));
                            app.lib.thumbs.draw_thumb(&p, img_r, e.key, no_img);
                            (
                                status_of(Some(e)),
                                if e.defect_id > 0 { format!("{}  {}", e.defect_id, e.scanner) } else { e.scanner.clone() },
                                e.time.get(11..19).unwrap_or(&e.time).to_string(),
                                app.lib.ai.lib.get(&e.uuid).copied(),
                            )
                        }
                    };
                    // AI suggestion, top right: purple above the threshold, grey (with "?") when uncertain
                    if let Some(a) = aip {
                        let t = format!("{}{} {:.0}%", if a.accepted { "AI " } else { "AI ? " }, app.lib.ai.type_of(&a), a.conf * 100.0);
                        let g = p.layout_no_wrap(t, egui::FontId::proportional(11.0), Color32::WHITE);
                        let tr = egui::Rect::from_min_size(egui::pos2(img_r.right() - g.size().x - 8.0, img_r.top()), g.size() + Vec2::new(8.0, 4.0));
                        p.rect_filled(tr, 2.0, if a.accepted { AI_C } else { AI_UNSURE_C }.gamma_multiply(0.9));
                        p.galley(tr.min + Vec2::new(4.0, 2.0), g, Color32::WHITE);
                    }
                    if let Some((t, col)) = tag {
                        let f = egui::FontId::proportional(11.0);
                        let g = p.layout_no_wrap(t, f, Color32::WHITE);
                        let tr = egui::Rect::from_min_size(img_r.min, g.size() + Vec2::new(8.0, 4.0));
                        p.rect_filled(tr, 2.0, col.gamma_multiply(0.9));
                        p.galley(tr.min + Vec2::new(4.0, 2.0), g, Color32::WHITE);
                    }
                    let cap_y = rect.bottom() - 11.0;
                    let f = egui::FontId::proportional(11.0);
                    let tc = ui.visuals().text_color();
                    let g = p.layout_no_wrap(cap, f.clone(), tc);
                    let gt = p.layout_no_wrap(tm, f, ui.visuals().weak_text_color());
                    let tx = rect.left() + 6.0;
                    let maxw = rect.width() - 12.0 - gt.size().x;
                    p.with_clip_rect(egui::Rect::from_min_size(egui::pos2(tx, rect.top()), Vec2::new(maxw.max(10.0), rect.height()))).galley(egui::pos2(tx, cap_y - g.size().y / 2.0), g, tc);
                    p.galley(egui::pos2(rect.right() - 4.0 - gt.size().x, cap_y - gt.size().y / 2.0), gt, tc);
                    tile_rects.push(rect);
                    if let Some(br) = band_rect {
                        if br.intersects(rect) {
                            band_hits.insert(key);
                        }
                    }
                    if app.lib.focus == Some(key) {
                        p.rect_stroke(rect, 4.0, Stroke::new(2.5, SEL_C), egui::StrokeKind::Inside);
                    } else if app.lib.sel.contains(&key) || band_hits.contains(&key) {
                        p.rect_stroke(rect, 4.0, Stroke::new(2.0, MULTI_C), egui::StrokeKind::Inside);
                    }
                    if app.lib.sel.contains(&key) && app.lib.focus == Some(key) && app.lib.sel.len() > 1 {
                        p.rect_stroke(rect.shrink(3.0), 3.0, Stroke::new(1.5, MULTI_C), egui::StrokeKind::Inside);
                    }
                    if resp.double_clicked() {
                        dbl = Some(key);
                    } else if resp.clicked() {
                        clicked = Some((key, ui.input(|x| x.modifiers)));
                    }
                    if resp.drag_started() {
                        drag_from = Some(key);
                    }
                }
            });
        }
    });
    if let Some(p) = ui.input(|i| if i.pointer.primary_pressed() { i.pointer.press_origin() } else { None }) {
        if grid_area.contains(p) && !tile_rects.iter().any(|r| r.contains(p)) && egui::DragAndDrop::payload::<DragSel>(ctx).is_none() {
            let keep = ui.input(|i| i.modifiers.command || i.modifiers.ctrl || i.modifiers.shift);
            app.lib.band = Some((p, if keep { app.lib.sel.clone() } else { BTreeSet::new() }));
        }
    }
    if let Some((_, base)) = &app.lib.band {
        let mut s = base.clone();
        s.extend(band_hits.iter().copied());
        app.lib.sel = s;
        if let Some(br) = band_rect {
            ui.painter().rect(br, 0.0, SEL_C.gamma_multiply(0.15), Stroke::new(1.0, SEL_C), egui::StrokeKind::Inside);
        }
    }
    if let Some(p) = app.period.clone() {
        if !want_rows.is_empty() {
            let images = app.images.clone();
            app.mos.want(&p, &images, &roots, &want_rows);
        }
    }
    if !want_files.is_empty() {
        app.lib.thumbs.want_files(&want_files);
    }
    if let Some((k, mods)) = clicked {
        if mods.shift {
            let list = &app.lib.list;
            let b = list.iter().position(|&x| x == k).unwrap_or(0);
            let a = app.lib.anchor.and_then(|a| list.iter().position(|&x| x == a)).unwrap_or(b);
            for &x in &list[a.min(b)..=a.max(b)] {
                app.lib.sel.insert(x);
            }
        } else if mods.command || mods.ctrl {
            if !app.lib.sel.remove(&k) {
                app.lib.sel.insert(k);
            }
            app.lib.anchor = Some(k);
        } else {
            app.lib.sel = [k].into_iter().collect();
            app.lib.anchor = Some(k);
        }
        app.lib.focus = Some(k);
    }
    if let Some(k) = drag_from.filter(|_| app.lib.band.is_none()) {
        if !app.lib.sel.contains(&k) {
            app.lib.sel = [k].into_iter().collect();
            app.lib.anchor = Some(k);
            app.lib.focus = Some(k);
        }
        egui::DragAndDrop::set_payload(ctx, DragSel(src, app.lib.sel.iter().copied().collect()));
    }
    if let Some(k) = dbl {
        app.lib.sel = [k].into_iter().collect();
        app.lib.focus = Some(k);
        open_window(app, k);
    }
}

/// Open the 6-image window on a tile of this tab (Previous / Next go through the grid).
pub fn open_window(app: &mut App, k: usize) {
    let items: Vec<crate::defwin::Item> = match app.lib.source {
        Source::Period => app.lib.list.iter().map(|&r| crate::defwin::Item::Row(r)).collect(),
        Source::Library => {
            let lib = app.lib.lib.as_ref().unwrap();
            app.lib.list.iter().filter_map(|&i| lib.entries.get(i).map(|e| crate::defwin::Item::Entry(e.uuid.clone()))).collect()
        }
    };
    let pos = app.lib.list.iter().position(|&x| x == k).unwrap_or(0);
    crate::defwin::open(app, items, pos, true);
}

fn drag_label(app: &App, ctx: &egui::Context) {
    let Some(p) = egui::DragAndDrop::payload::<DragSel>(ctx) else { return };
    let Some(pos) = ctx.pointer_latest_pos() else { return };
    egui::Area::new(egui::Id::new("ldraglab")).order(egui::Order::Tooltip).fixed_pos(pos + Vec2::new(14.0, 10.0)).interactable(false).show(ctx, |ui| {
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            ui.label(format!("{} defect{} → drop on a target type", p.1.len(), if p.1.len() == 1 { "" } else { "s" }));
        });
    });
    let _ = app;
}

fn keys(app: &mut App, ctx: &egui::Context) {
    if ctx.wants_keyboard_input() || app.lib.dlg.is_some() || app.dw.is_some() {
        return;
    }
    let types = app.lib.types();
    let undo_k = ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Z));
    let all = ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::A));
    let (num, del, esc, enter, dir) = ctx.input(|i| {
        let num = type_key_pressed(i);
        let cols = app.lib.cols as isize;
        let dir = if i.key_pressed(egui::Key::ArrowRight) {
            1
        } else if i.key_pressed(egui::Key::ArrowLeft) {
            -1
        } else if i.key_pressed(egui::Key::ArrowDown) {
            cols
        } else if i.key_pressed(egui::Key::ArrowUp) {
            -cols
        } else {
            0
        };
        (
            num,
            i.key_pressed(egui::Key::Delete),
            i.key_pressed(egui::Key::Escape),
            i.key_pressed(egui::Key::Enter),
            dir,
        )
    });
    if let Some(k) = num {
        if let Some(t) = types.get(k) {
            let keys: Vec<usize> = app.lib.sel.iter().copied().collect();
            if !keys.is_empty() {
                assign(app, app.lib.source, keys, t.clone());
            }
        }
    }
    if del {
        ask_remove(app);
    }
    if undo_k {
        undo(app);
    }
    if all {
        app.lib.sel = app.lib.list.iter().copied().collect();
    }
    if esc {
        app.lib.sel.clear();
    }
    if enter {
        if let Some(f) = app.lib.focus {
            open_window(app, f);
        }
    }
    if dir != 0 && !app.lib.list.is_empty() {
        let pos = app.lib.focus.and_then(|f| app.lib.list.iter().position(|&x| x == f));
        let np = match pos {
            None => 0,
            Some(p) => (p as isize + dir).clamp(0, app.lib.list.len() as isize - 1) as usize,
        };
        let k = app.lib.list[np];
        app.lib.focus = Some(k);
        app.lib.anchor = Some(k);
        app.lib.sel = [k].into_iter().collect();
        app.lib.scroll_to = Some(k);
    }
}

// ---------------------------------------------------------------- Drop panel (right)

fn drop_panel(app: &mut App, ctx: &egui::Context, ui: &mut egui::Ui) {
    // toolbar
    ui.horizontal_wrapped(|ui| {
        if ui.button("🗋 New").on_hover_text("Create a new library (a folder)").clicked() {
            let parent = default_parent(app);
            app.lib.dlg = Some(Dlg::New { name: String::new(), parent, err: String::new() });
        }
        if ui.button("📂 Load").on_hover_text("Open an existing library folder").clicked() {
            load_dialog(app);
        }
        let has = app.lib.lib.is_some();
        if ui.add_enabled(has, egui::Button::new("✏ Rename")).clicked() {
            let name = app.lib.lib.as_ref().map(|l| l.name.clone()).unwrap_or_default();
            app.lib.dlg = Some(Dlg::Rename { name, err: String::new() });
        }
        ui.add_enabled_ui(has, |ui| {
            ui.menu_button("⬇ Export", |ui| {
                if ui.button("Defect list with features (.csv)…").clicked() {
                    ui.close_menu();
                    export_csv(app, ctx);
                }
                if ui.button("Open the library folder").on_hover_text("The ISRA Toolkit opens this folder with Open folder…, then Load drop… drop.csv").clicked() {
                    ui.close_menu();
                    if let Some(l) = &app.lib.lib {
                        open_folder(&l.dir);
                    }
                }
                ui.separator();
                if ui.button("Import an ISRA Toolkit drop (.csv)…").on_hover_text("A drop.csv saved by the Toolkit (Save drop or Sorted files .zip, unzipped); the .bin files are searched next to it").clicked() {
                    ui.close_menu();
                    import_drop(app);
                }
            });
            ui.menu_button("🏷 Classes", |ui| {
                if ui.button("Load recipe (.xml)…").on_hover_text("Take the target types from an ISRA type-classification recipe").clicked() {
                    ui.close_menu();
                    load_recipe(app);
                }
                if ui.button("Use the built-in list").clicked() {
                    ui.close_menu();
                    if let Some(l) = app.lib.lib.as_mut() {
                        let mut t: Vec<String> = library::DEFAULT_TYPES.iter().map(|s| s.to_string()).collect();
                        for e in &l.entries {
                            if !t.contains(&e.target) {
                                t.push(e.target.clone());
                            }
                        }
                        l.types = t;
                        l.recipe.clear();
                        l.version += 1;
                        let _ = l.save();
                    }
                }
            });
        });
        let can_undo = app.lib.lib.as_ref().map(|l| !l.undo.is_empty()).unwrap_or(false);
        if ui.add_enabled(can_undo, egui::Button::new("↶ Undo drop")).on_hover_text("Ctrl+Z").clicked() {
            undo(app);
        }
        if ui.add_enabled(has && !app.lib.sel.is_empty(), egui::Button::new("🗑 Remove")).on_hover_text("Remove the selected defects from the library (Delete key)").clicked() {
            ask_remove(app);
        }
    });
    ui.separator();
    egui::Grid::new("libhead").num_columns(2).spacing([6.0, 4.0]).show(ui, |ui| {
        ui.label("Library:");
        match &app.lib.lib {
            Some(l) => {
                ui.label(RichText::new(l.dir.display().to_string()).monospace().small()).on_hover_text(format!("{} defects · created {}", l.entries.len(), l.created));
            }
            None => {
                ui.label(RichText::new("(none — New or Load)").weak());
            }
        }
        ui.end_row();
        ui.label("Description:");
        if let Some(l) = app.lib.lib.as_mut() {
            let r = ui.add(egui::TextEdit::singleline(&mut l.description).desired_width(f32::INFINITY));
            if r.lost_focus() {
                let _ = l.save();
            }
        } else {
            ui.label("");
        }
        ui.end_row();
        ui.label("Comment:");
        ui.add(egui::TextEdit::singleline(&mut app.lib.comment).hint_text("Saved with each defect you drop").desired_width(f32::INFINITY));
        ui.end_row();
    });
    ui.separator();
    ai_section(app, ui);
    ui.add_space(4.0);
    // bottom part first (fixed), table fills the rest
    egui::TopBottomPanel::bottom("ldropfoot").show_separator_line(false).show_inside(ui, |ui| {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut app.lib.new_type).hint_text("Add a target type").desired_width(ui.available_width() - 60.0));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui.button("Add").clicked() || enter) && !app.lib.new_type.trim().is_empty() {
                let t = app.lib.new_type.trim().to_string();
                match app.lib.lib.as_mut() {
                    Some(l) => {
                        if l.add_type(&t) {
                            let _ = l.save();
                        }
                        app.lib.new_type.clear();
                    }
                    None => app.lib.status = "Create or load a library first.".into(),
                }
            }
        });
        let ns = app.lib.sel.len();
        let hint = if ns > 0 {
            format!("{} selected: drag onto a target type, click one, or press its number key.", ns)
        } else {
            "Select defects in the mosaic (Ctrl / Shift + click, or drag a box), then drop them on a target type. Double-click opens all 6 images.".into()
        };
        ui.label(RichText::new(hint).small());
        if let Some(l) = &app.lib.lib {
            ui.label(RichText::new(if l.recipe.is_empty() { "Types: built-in list (ISRA Toolkit). Classes → Load recipe… to use another.".to_string() } else { format!("Types from {}. Classes → Load recipe… to use another.", l.recipe) }).small().weak());
        }
        if let Some((t, p, n)) = &app.lib.busy {
            let k = p.load(Ordering::Relaxed);
            ui.label(t);
            ui.add(egui::ProgressBar::new(k as f32 / (*n).max(1) as f32).show_percentage());
        }
        if !app.lib.status.is_empty() {
            ui.label(RichText::new(&app.lib.status).small().color(ui.visuals().weak_text_color()));
        }
        ui.add_space(2.0);
    });
    egui::CentralPanel::default().frame(egui::Frame::new()).show_inside(ui, |ui| type_table(app, ui));
}

fn type_table(app: &mut App, ui: &mut egui::Ui) {
    let types = app.lib.types();
    let counts: Vec<usize> = types.iter().map(|t| app.lib.lib.as_ref().map(|l| l.count(t)).unwrap_or(0)).collect();
    let total = app.lib.lib.as_ref().map(|l| l.entries.len()).unwrap_or(0);
    let mut drop_on: Option<(String, DragSel)> = None;
    let mut click_on: Option<String> = None;
    let mut ctx_act: Option<(u8, String)> = None;
    let row_h = 20.0;
    let w = ui.available_width();
    let (hr, _) = ui.allocate_exact_size(Vec2::new(w, row_h), Sense::hover());
    let hf = egui::FontId::proportional(13.0);
    let hc = ui.visuals().strong_text_color();
    ui.painter().text(hr.left_center() + Vec2::new(20.0, 0.0), egui::Align2::LEFT_CENTER, "Target Type", hf.clone(), hc);
    ui.painter().text(hr.right_center() - Vec2::new(6.0, 0.0), egui::Align2::RIGHT_CENTER, "Count", hf, hc);
    ui.separator();
    egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("ltypes").show(ui, |ui| {
        let w = ui.available_width();
        for (k, t) in types.iter().enumerate() {
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, row_h), Sense::click());
            let p = ui.painter_at(rect);
            let hov_drop = resp.dnd_hover_payload::<DragSel>().is_some();
            let showing = app.lib.show == Show::Target(t.clone());
            if hov_drop {
                p.rect_filled(rect, 2.0, Color32::from_rgb(0xff, 0xe9, 0xb3));
                p.rect_stroke(rect, 2.0, Stroke::new(1.0, CHG_C), egui::StrokeKind::Inside);
            } else if showing {
                p.rect_filled(rect, 2.0, ui.visuals().selection.bg_fill.gamma_multiply(0.5));
            } else if resp.hovered() {
                p.rect_filled(rect, 2.0, ui.visuals().widgets.hovered.weak_bg_fill);
            } else if k % 2 == 1 {
                p.rect_filled(rect, 0.0, ui.visuals().faint_bg_color);
            }
            let tc = if hov_drop { Color32::BLACK } else { ui.visuals().text_color() };
            let f = egui::FontId::proportional(13.0);
            if let Some((_, l)) = TYPE_KEYS.get(k) {
                p.text(rect.left_center() + Vec2::new(4.0, 0.0), egui::Align2::LEFT_CENTER, *l, egui::FontId::monospace(11.0), ui.visuals().weak_text_color());
            }
            p.text(rect.left_center() + Vec2::new(20.0, 0.0), egui::Align2::LEFT_CENTER, t, f.clone(), tc);
            let c = counts[k];
            p.text(rect.right_center() - Vec2::new(6.0, 0.0), egui::Align2::RIGHT_CENTER, c.to_string(), f, if c == 0 { ui.visuals().weak_text_color() } else { tc });
            if let Some(pl) = resp.dnd_release_payload::<DragSel>() {
                drop_on = Some((t.clone(), (*pl).clone()));
            }
            let resp = resp.on_hover_text(format!("Click: put the selected defects here{}. Right-click: more.", TYPE_KEYS.get(k).map(|(_, l)| format!(" (key {l})")).unwrap_or_default()));
            if resp.clicked() {
                click_on = Some(t.clone());
            }
            resp.context_menu(|ui| {
                if ui.button("Show only this type").clicked() {
                    ctx_act = Some((0, t.clone()));
                    ui.close_menu();
                }
                if ui.button("Rename…").clicked() {
                    ctx_act = Some((1, t.clone()));
                    ui.close_menu();
                }
                if ui.add_enabled(c == 0, egui::Button::new("Delete (empty types only)")).clicked() {
                    ctx_act = Some((2, t.clone()));
                    ui.close_menu();
                }
            });
        }
        ui.add_space(4.0);
        ui.label(RichText::new(format!("Total in library: {}", total)).weak().small());
    });
    if let Some((t, DragSel(src, keys))) = drop_on {
        assign(app, src, keys, t);
    } else if let Some(t) = click_on {
        if app.lib.sel.is_empty() {
            app.lib.status = format!("Select defects first, then click “{}”. Right-click → Show only this type to look at it.", t);
        } else {
            let keys: Vec<usize> = app.lib.sel.iter().copied().collect();
            assign(app, app.lib.source, keys, t);
        }
    }
    match ctx_act {
        Some((0, t)) => {
            app.lib.show = Show::Target(t);
            if app.lib.source == Source::Period && app.lib.row_uuid.is_empty() {
                app.lib.source = Source::Library;
            }
            app.lib.invalidate();
        }
        Some((1, t)) => {
            if app.lib.lib.is_some() {
                app.lib.dlg = Some(Dlg::RenameType { to: t.clone(), from: t, err: String::new() });
            }
        }
        Some((2, t)) => {
            if let Some(l) = app.lib.lib.as_mut() {
                l.delete_type(&t);
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------- AI suggestion

/// Suggestions of period rows belong to the period they were made for: forget them (and the queued Accept drops)
/// when another period is open. Called by the tab and before every drop (drops also come from the defect window).
fn ai_sync_period(app: &mut App) {
    let pf = app.period.as_ref().map(|p| p.folder.clone());
    if app.lib.ai.rows_for != pf {
        app.lib.ai.rows_for = pf;
        app.lib.ai.rows.clear();
        app.lib.ai.rows_err.clear();
        app.lib.ai.gen += 1;
        app.lib.queue.clear();
    }
}

/// Load the model used last (once).
fn ai_open_last(app: &mut App) {
    if app.lib.ai.tried {
        return;
    }
    app.lib.ai.tried = true;
    if let Some(d) = app.st.str("ai_model") {
        ai_load(app, PathBuf::from(d));
    }
}

fn ai_pick(app: &mut App) {
    let mut dlg = rfd::FileDialog::new().set_title("Choose the AI model folder (it holds defect_model.onnx and model.json)");
    if let Some(s) = app.lib.ai.model.as_ref().and_then(|m| m.dir.parent().map(|p| p.to_path_buf())).or_else(|| app.st.str("ai_model").map(PathBuf::from)) {
        dlg = dlg.set_directory(s);
    }
    if let Some(d) = dlg.pick_folder() {
        ai_load(app, d);
    }
}

/// Load a model folder in the background; on success it replaces the current model (and its suggestions).
fn ai_load(app: &mut App, dir: PathBuf) {
    if app.lib.ai.run.is_some() {
        app.lib.status = "Wait until the AI run is finished (or cancel it).".into();
        return;
    }
    app.lib.ai.loading = true;
    app.lib.ai.err.clear();
    app.spawn(
        move || ai::Model::load(&dir).map(Arc::new),
        |app, _, r| {
            app.lib.ai.loading = false;
            match r {
                Ok(m) => {
                    app.st.set("ai_model", json!(m.dir.display().to_string()));
                    app.lib.status = format!("AI model {} loaded, runs on {}.", m.name, m.device);
                    app.lib.ai.model = Some(m);
                    app.lib.ai.clear();
                    app.lib.ai.show = AiShow::All;
                    app.lib.invalidate();
                }
                Err(e) => app.lib.ai.err = e,
            }
        },
    );
}

/// Run the model on the selected defects (or all shown) that have no suggestion yet.
fn ai_run(app: &mut App) {
    let Some(m) = app.lib.ai.model.clone() else { return };
    if app.lib.ai.run.is_some() {
        return;
    }
    let keys: Vec<usize> = if app.lib.sel.is_empty() { app.lib.list.clone() } else { app.lib.sel.iter().copied().collect() };
    let prog = Arc::new(AtomicUsize::new(0));
    let cancel = Arc::new(AtomicBool::new(false));
    let rp = app.repaint.clone();
    match app.lib.source {
        Source::Period => {
            let Some(p) = app.period.clone() else { return };
            let rows: Vec<usize> = keys.into_iter().filter(|r| !app.lib.ai.rows.contains_key(r) && !app.lib.ai.rows_err.contains(r)).collect();
            if rows.is_empty() {
                app.lib.status = "The AI has already looked at these defects.".into();
                return;
            }
            app.lib.ai.run = Some((prog.clone(), rows.len(), cancel.clone()));
            let images = app.images.clone();
            let roots = app.image_roots();
            app.spawn(
                move || {
                    for r in &roots {
                        images.ensure(r, rp.clone());
                    }
                    let t0 = std::time::Instant::now();
                    while images.building(&roots) && t0.elapsed().as_secs() < 120 && !cancel.load(Ordering::Relaxed) {
                        std::thread::sleep(std::time::Duration::from_millis(100));
                    }
                    let out = ai_batches(&m, &rows, &prog, &cancel, &rp, |r| crate::data::load_defect_images(&p, &images, &roots, *r, &rp).channels);
                    (m, Some(p.folder.clone()), out)
                },
                |app, _, (m, folder, out)| ai_done(app, m, folder, out.into_iter().map(|(r, x)| (Ok(r), x)).collect()),
            );
        }
        Source::Library => {
            let Some(lib) = app.lib.lib.as_ref() else { return };
            let items: Vec<(String, Option<PathBuf>)> = keys
                .iter()
                .filter_map(|&i| lib.entries.get(i))
                .filter(|e| !app.lib.ai.lib.contains_key(&e.uuid) && !app.lib.ai.lib_err.contains(&e.uuid))
                .map(|e| (e.uuid.clone(), lib.bin_path(e)))
                .collect();
            if items.is_empty() {
                app.lib.status = "The AI has already looked at these defects.".into();
                return;
            }
            app.lib.ai.run = Some((prog.clone(), items.len(), cancel.clone()));
            app.spawn(
                move || {
                    let out = ai_batches(&m, &items, &prog, &cancel, &rp, |(_, f)| {
                        f.as_ref().and_then(|f| std::fs::read(f).ok()).and_then(|b| crate::defectbin::parse_bin(&b, true).ok()).map(|b| b.channels).unwrap_or_default()
                    });
                    (m, None, out)
                },
                |app, _, (m, folder, out)| ai_done(app, m, folder, out.into_iter().map(|((u, _), x)| (Err(u), x)).collect()),
            );
        }
    }
}

/// Model on a list of defects; `channels` reads the images of one (empty = no image). The model runs on one CPU
/// core per call, so the defects are shared out over all cores but one (kept for the UI), 64 at a time.
fn ai_batches<K: Clone + Send + Sync>(
    m: &ai::Model,
    keys: &[K],
    prog: &AtomicUsize,
    cancel: &AtomicBool,
    rp: &Arc<dyn Fn() + Send + Sync>,
    channels: impl Fn(&K) -> Vec<crate::defectbin::Gray> + Sync,
) -> Vec<(K, Option<ai::Pred>)> {
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    let workers = cores.saturating_sub(1).clamp(1, 16).min(keys.len().div_ceil(64).max(1));
    let next = AtomicUsize::new(0);
    let parts: Vec<Vec<(K, Option<ai::Pred>)>> = std::thread::scope(|s| {
        let hs: Vec<_> = (0..workers)
            .map(|_| {
                s.spawn(|| {
                    let mut out = vec![];
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed) * 64;
                        if i >= keys.len() || cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        out.extend(ai_chunk(m, &keys[i..(i + 64).min(keys.len())], prog, &channels));
                        rp();
                    }
                    out
                })
            })
            .collect();
        // a worker that panicked (never expected) just loses its defects: they stay "not run"
        hs.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    let mut out: Vec<(K, Option<ai::Pred>)> = parts.into_iter().flatten().collect();
    // defects without a usable image first, as before
    out.sort_by_key(|(_, p)| p.is_some());
    out
}

fn ai_chunk<K: Clone>(m: &ai::Model, chunk: &[K], prog: &AtomicUsize, channels: &impl Fn(&K) -> Vec<crate::defectbin::Gray>) -> Vec<(K, Option<ai::Pred>)> {
    let mut out = Vec::with_capacity(chunk.len());
    let mut inputs = vec![];
    let mut ok = vec![];
    for k in chunk {
        match m.input(&channels(k)) {
            Ok(x) => {
                inputs.push(x);
                ok.push(k.clone());
            }
            Err(_) => out.push((k.clone(), None)),
        }
    }
    match m.predict(&inputs) {
        Ok(ps) => out.extend(ok.into_iter().zip(ps).map(|(k, p)| (k, m.pred(&p)))),
        Err(_) => out.extend(ok.into_iter().map(|k| (k, None))),
    }
    prog.fetch_add(chunk.len(), Ordering::Relaxed);
    out
}

/// Store the results of a run (Ok = period row, Err = library UUID; None = no usable image).
fn ai_done(app: &mut App, m: Arc<ai::Model>, folder: Option<PathBuf>, out: Vec<(Result<usize, String>, Option<ai::Pred>)>) {
    let cancelled = app.lib.ai.run.as_ref().map(|r| r.2.load(Ordering::Relaxed)).unwrap_or(false);
    app.lib.ai.run = None;
    // the model or the period changed meanwhile: these suggestions do not belong here any more
    let same_model = app.lib.ai.model.as_ref().map(|x| Arc::ptr_eq(x, &m)).unwrap_or(false);
    let same_period = folder.is_none() || app.period.as_ref().map(|p| Some(&p.folder) == folder.as_ref()).unwrap_or(false);
    if !same_model || !same_period {
        return;
    }
    let (mut sug, mut unsure, mut failed) = (0, 0, 0);
    for (k, p) in out {
        match (&p, p.map(|p| p.accepted)) {
            (None, _) => failed += 1,
            (_, Some(true)) => sug += 1,
            _ => unsure += 1,
        }
        let ai = &mut app.lib.ai;
        match (k, p) {
            (Ok(r), Some(p)) => {
                ai.rows.insert(r, p);
            }
            (Ok(r), None) => {
                ai.rows_err.insert(r);
            }
            (Err(u), Some(p)) => {
                ai.lib.insert(u, p);
            }
            (Err(u), None) => {
                ai.lib_err.insert(u);
            }
        }
    }
    app.lib.ai.gen += 1;
    app.lib.status = format!(
        "AI{}: {} suggested, {} uncertain{}.",
        if cancelled { " (cancelled)" } else { "" },
        sug,
        unsure,
        if failed > 0 { format!(", {} without a usable image", failed) } else { String::new() }
    );
    app.lib.invalidate();
}

/// Put the selected (or all shown) period defects whose suggestion is above the threshold into the suggested
/// target type: one drop per type (each can be undone with Ctrl+Z). Defects already in the library are left alone.
fn ai_accept(app: &mut App) {
    if app.lib.ai.model.is_none() || app.lib.source != Source::Period {
        return;
    }
    let Some(lib) = app.lib.lib.as_ref() else {
        app.lib.status = "Create or load a library first.".into();
        return;
    };
    if app.lib.busy.is_some() || !app.lib.queue.is_empty() {
        app.lib.status = "Still adding the previous drop… try again in a moment.".into();
        return;
    }
    if !app.lib.row_map_ready {
        app.lib.status = "Still checking which defects of this period are in the library… try again in a moment.".into();
        return;
    }
    let Some(folder) = app.period.as_ref().map(|p| p.folder.clone()) else { return };
    let keys: Vec<usize> = if app.lib.sel.is_empty() { app.lib.list.clone() } else { app.lib.sel.iter().copied().collect() };
    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut in_lib = 0;
    let mut not_type: BTreeSet<String> = BTreeSet::new();
    for r in keys {
        let Some(p) = app.lib.ai.rows.get(&r).filter(|p| p.accepted) else { continue };
        if app.lib.row_target(r).is_some() {
            in_lib += 1;
            continue;
        }
        let t = app.lib.ai.type_of(p);
        match lib.types.iter().find(|x| x.trim().eq_ignore_ascii_case(t.trim())) {
            Some(x) => groups.entry(x.clone()).or_default().push(r),
            None => {
                not_type.insert(t);
            }
        }
    }
    let n: usize = groups.values().map(|v| v.len()).sum();
    for (t, rows) in &groups {
        for c in rows.chunks(MAX_DROP) {
            app.lib.queue.push_back(QueuedDrop { rows: c.to_vec(), target: t.clone(), folder: folder.clone(), open_gen: app.lib.open_gen });
        }
    }
    let mut m = if n == 0 {
        "No suggestion above the threshold to accept (run AI suggest first).".to_string()
    } else {
        format!("Accepting {} suggestions: {}.", n, groups.iter().map(|(t, v)| format!("{} {}", v.len(), t)).collect::<Vec<_>>().join(", "))
    };
    if in_lib > 0 {
        m += &format!(" {} already in the library were left as they are.", in_lib);
    }
    if !not_type.is_empty() {
        m += &format!(" Not target types of this library (add them first): {}.", not_type.into_iter().collect::<Vec<_>>().join(", "));
    }
    app.lib.status = m;
}

/// AI part of the Drop panel: model, run, accept, counts of the shown defects.
fn ai_section(app: &mut App, ui: &mut egui::Ui) {
    ui.horizontal_wrapped(|ui| {
        ui.strong("AI");
        let busy = app.lib.ai.loading || app.lib.ai.run.is_some();
        if ui.add_enabled(!busy, egui::Button::new("📂 Model…")).on_hover_text("Choose a model folder made by the training (defect_model.onnx + model.json)").clicked() {
            ai_pick(app);
        }
        if app.lib.ai.loading {
            ui.spinner();
            ui.label("Loading the model…");
        } else if let Some(m) = &app.lib.ai.model {
            ui.label(RichText::new(format!("{} · {}", m.name, m.device)).monospace().small()).on_hover_text(format!("{}\n{}", m.summary(), m.dir.display()));
        } else {
            ui.label(RichText::new("no model").weak());
        }
    });
    if !app.lib.ai.err.is_empty() {
        ui.colored_label(CHG_C, RichText::new(&app.lib.ai.err).small());
    }
    let Some(m) = app.lib.ai.model.clone() else { return };
    if let Some(l) = &app.lib.lib {
        let miss: Vec<&String> = m.classes.iter().filter(|c| !l.types.iter().any(|t| t.trim().eq_ignore_ascii_case(c.trim()))).collect();
        if !miss.is_empty() {
            ui.colored_label(CHG_C, RichText::new(format!("Model types that are not target types of this library: {} (add or rename them, or these suggestions cannot be accepted).", miss.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "))).small());
        }
    }
    let running = app.lib.ai.run.is_some();
    let what = if app.lib.sel.is_empty() { format!("{} shown", app.lib.list.len()) } else { format!("{} selected", app.lib.sel.len()) };
    ui.horizontal_wrapped(|ui| {
        let n = if app.lib.sel.is_empty() { app.lib.list.len() } else { app.lib.sel.len() };
        if ui.add_enabled(!running && !app.lib.ai.loading && n > 0, egui::Button::new("🤖 AI suggest")).on_hover_text(format!("Run the model on the {} defects (those it has not looked at yet)", what)).clicked() {
            ai_run(app);
        }
        let can_acc = !running && !app.lib.ai.loading && app.lib.source == Source::Period && app.lib.lib.is_some() && app.lib.row_map_ready;
        let tip = if app.lib.source == Source::Period {
            format!("Put the {} defects whose suggestion is above the threshold into the suggested target type (one drop per type, Ctrl+Z undoes). Defects already in the library are not changed.", what)
        } else {
            "Works on the open period: in the library, check the suggestions and drop the defects on a type yourself.".to_string()
        };
        if ui.add_enabled(can_acc, egui::Button::new("✔ Accept suggestions")).on_hover_text(tip).clicked() {
            ai_accept(app);
        }
        if let Some((_, _, c)) = &app.lib.ai.run {
            if ui.button("Cancel").clicked() {
                c.store(true, Ordering::Relaxed);
            }
        }
    });
    if let Some((p, n, _)) = &app.lib.ai.run {
        let k = p.load(Ordering::Relaxed);
        ui.add(egui::ProgressBar::new(k as f32 / (*n).max(1) as f32).text(format!("AI: {} / {}", k, n)));
    }
    // counts over the shown defects
    let ai = &app.lib.ai;
    let (mut sug, mut unsure, mut failed, mut todo) = (0, 0, 0, 0);
    for &k in &app.lib.list {
        let (p, f) = match app.lib.source {
            Source::Period => (ai.rows.get(&k), ai.rows_err.contains(&k)),
            Source::Library => match app.lib.lib.as_ref().and_then(|l| l.entries.get(k)) {
                Some(e) => (ai.lib.get(&e.uuid), ai.lib_err.contains(&e.uuid)),
                None => (None, false),
            },
        };
        match p {
            Some(p) if p.accepted => sug += 1,
            Some(_) => unsure += 1,
            None if f => failed += 1,
            None => todo += 1,
        }
    }
    if sug + unsure + failed > 0 {
        let mut t = format!("Shown: {} suggested, {} uncertain, {} not run", sug, unsure, todo);
        if failed > 0 {
            t += &format!(", {} without a usable image", failed);
        }
        ui.label(RichText::new(t).small().weak());
    }
}

// ---------------------------------------------------------------- dialogs

pub fn dialogs(app: &mut App, ctx: &egui::Context) {
    let Some(mut dlg) = app.lib.dlg.take() else { return };
    let mut close = false;
    let screen = ctx.screen_rect();
    let win = |t: &str| egui::Window::new(t.to_string()).collapsible(false).resizable(false).default_pos(screen.center() - Vec2::new(200.0, 100.0));
    match &mut dlg {
        Dlg::New { name, parent, err } => {
            win("New library").show(ctx, |ui| {
                if !err.is_empty() {
                    ui.colored_label(CHG_C, err.as_str());
                }
                egui::Grid::new("newlib").num_columns(2).show(ui, |ui| {
                    ui.label("Name:");
                    let r = ui.add(egui::TextEdit::singleline(name).hint_text("e.g. Bubble vs Void 2026").desired_width(300.0));
                    if r.gained_focus() || name.is_empty() {
                        r.request_focus();
                    }
                    ui.end_row();
                    ui.label("Location:");
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(parent).desired_width(240.0));
                        if ui.button("…").clicked() {
                            if let Some(d) = rfd::FileDialog::new().pick_folder() {
                                *parent = d.display().to_string();
                            }
                        }
                    });
                    ui.end_row();
                });
                ui.label(RichText::new(format!("Folder: {}", Path::new(parent.as_str()).join(library::safe_name(name)).display())).small().weak());
                ui.horizontal(|ui| {
                    let go = ui.button("Create").clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if go {
                        let pd = PathBuf::from(parent.trim());
                        match std::fs::create_dir_all(&pd).map_err(|e| e.to_string()).and_then(|_| Library::create(&pd, name)) {
                            Ok(l) => {
                                close = true;
                                set_library(app, l);
                            }
                            Err(e) => *err = e,
                        }
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                        app.lib.pending = None;
                    }
                });
            });
            if close && app.lib.lib.is_some() {
                if let Some((src, keys, t)) = app.lib.pending.take() {
                    refresh_row_map(app);
                    assign(app, src, keys, t);
                }
            }
        }
        Dlg::Rename { name, err } => {
            win("Rename library").show(ctx, |ui| {
                if !err.is_empty() {
                    ui.colored_label(CHG_C, err.as_str());
                }
                ui.add(egui::TextEdit::singleline(name).desired_width(300.0));
                ui.label(RichText::new("The folder is renamed too.").small().weak());
                ui.horizontal(|ui| {
                    if ui.button("Rename").clicked() {
                        if let Some(l) = app.lib.lib.as_mut() {
                            match l.rename(name) {
                                Ok(()) => {
                                    close = true;
                                    let d = l.dir.display().to_string();
                                    app.st.set("library_last", json!(d));
                                    app.lib.thumbs.reset();
                                }
                                Err(e) => *err = e,
                            }
                        }
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
            });
        }
        Dlg::RenameType { from, to, err } => {
            win("Rename target type").show(ctx, |ui| {
                if !err.is_empty() {
                    ui.colored_label(CHG_C, err.as_str());
                }
                ui.label(format!("“{}” →", from));
                ui.add(egui::TextEdit::singleline(to).desired_width(260.0));
                ui.horizontal(|ui| {
                    if ui.button("Rename").clicked() {
                        if let Some(l) = app.lib.lib.as_mut() {
                            match l.rename_type(from, to) {
                                Ok(()) => {
                                    close = true;
                                    if app.lib.show == Show::Target(from.clone()) {
                                        app.lib.show = Show::Target(to.trim().to_string());
                                    }
                                    app.lib.invalidate();
                                }
                                Err(e) => *err = e,
                            }
                        }
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
            });
        }
        Dlg::Remove { idx } => {
            win("Remove from library").show(ctx, |ui| {
                ui.label(format!("Remove {} defect{} from the library? Their copied files are deleted.", idx.len(), if idx.len() == 1 { "" } else { "s" }));
                ui.label(RichText::new("Undo drop (Ctrl+Z) can bring them back while the program is open.").small().weak());
                ui.horizontal(|ui| {
                    if ui.button(RichText::new("Remove").color(Color32::from_rgb(0xe6, 0x67, 0x67))).clicked() {
                        if let Some(l) = app.lib.lib.as_mut() {
                            let (n, errs) = l.remove(idx);
                            app.lib.status = format!("Removed {} defect{}. Ctrl+Z undoes.{}", n, if n == 1 { "" } else { "s" }, if errs.is_empty() { String::new() } else { format!(" Problems: {}", errs.join("; ")) });
                        }
                        app.lib.sel.clear();
                        app.lib.invalidate();
                        close = true;
                    }
                    if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        close = true;
                    }
                });
            });
        }
    }
    if !close {
        app.lib.dlg = Some(dlg);
    }
}

// ---------------------------------------------------------------- recipe, export, import

fn load_recipe(app: &mut App) {
    let Some(f) = rfd::FileDialog::new().add_filter("ISRA recipe", &["xml"]).pick_file() else { return };
    let txt = match std::fs::read(&f) {
        Ok(b) => crate::util::decode_text_file(&b),
        Err(e) => {
            app.lib.status = e.to_string();
            return;
        }
    };
    let names = library::recipe_types(&txt);
    if names.is_empty() {
        app.lib.status = format!("{} has no defect classes (sasDefectTypeName).", f.display());
        return;
    }
    let Some(l) = app.lib.lib.as_mut() else { return };
    let mut t = names.clone();
    for e in &l.entries {
        if !t.contains(&e.target) {
            t.push(e.target.clone());
        }
    }
    l.types = t;
    l.recipe = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    l.version += 1;
    let _ = l.save();
    app.lib.status = format!("Target types now come from {}: {} types.", l.recipe, names.len());
}

pub fn open_folder(p: &Path) {
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer").arg(p).spawn();
    #[cfg(not(windows))]
    let _ = std::process::Command::new("xdg-open").arg(p).spawn();
}

fn csv_q(s: &str) -> String {
    if s.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn export_csv(app: &mut App, ctx: &egui::Context) {
    let Some(l) = &app.lib.lib else { return };
    let name = format!("{}_defects.csv", library::safe_name(&l.name));
    let Some(path) = crate::export::save_dialog(app, &name, ("CSV", &["csv"])) else { return };
    let l = app.lib.lib.as_ref().unwrap();
    let dir = l.dir.clone();
    let entries = l.entries.clone();
    let nl = crate::features::active(app);
    app.toast(ctx, "Creating the file…");
    app.spawn(
        move || -> Result<PathBuf, String> {
            let mut names: Option<Vec<String>> = None;
            let mut rows = vec![];
            for e in &entries {
                let side = if e.side.is_empty() { None } else { std::fs::read(dir.join(&e.side)).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) };
                let fb = side.as_ref().and_then(library::side_features);
                if names.is_none() {
                    if let Some(b) = &fb {
                        names = Some(crate::features::names_for(&nl, b));
                    }
                }
                rows.push((e, fb));
            }
            let names = names.unwrap_or_default();
            let mut s = String::from("\u{feff}Defect UUID,File,Date and Time,Period,DefectId,Scanner type,Class,Target type,Comment,Camera,Length,Width,Area");
            for n in &names {
                s += ",";
                s += &csv_q(n);
            }
            s += "\r\n";
            let num = |v: f64| if v.is_finite() { format!("{}", v) } else { String::new() };
            for (e, fb) in rows {
                s += &[
                    e.uuid.to_lowercase(),
                    csv_q(e.file.as_deref().unwrap_or("")),
                    csv_q(&e.time),
                    csv_q(&e.period),
                    e.defect_id.to_string(),
                    csv_q(&e.scanner),
                    csv_q(&e.class),
                    csv_q(&e.target),
                    csv_q(&e.comment),
                    e.camera.to_string(),
                    num(e.length),
                    num(e.width),
                    num(e.area),
                ]
                .join(",");
                if let Some(b) = fb {
                    if b.values.len() == names.len() {
                        for v in &b.values {
                            s += ",";
                            s += &num(*v);
                        }
                    }
                }
                s += "\r\n";
            }
            std::fs::write(&path, s.as_bytes()).map_err(|e| e.to_string())?;
            Ok(path)
        },
        |app, ctx, r| {
            let m = match r {
                Ok(p) => format!("✓ Saved {}", p.display()),
                Err(e) => format!("Could not save the file: {}", e),
            };
            app.lib.status = m.clone();
            app.toast(ctx, m);
        },
    );
}

/// ISRA Toolkit drop.csv (+ the .bin files in its folder) -> library.
fn import_drop(app: &mut App) {
    if app.lib.lib.is_none() {
        return;
    }
    let Some(f) = rfd::FileDialog::new().set_title("ISRA Toolkit drop file").add_filter("CSV", &["csv"]).pick_file() else { return };
    import_drop_file(app, f);
}

pub fn import_drop_file(app: &mut App, f: PathBuf) {
    if app.lib.lib.is_none() {
        return;
    }
    let text = match std::fs::read(&f) {
        Ok(b) => crate::util::decode_text_file(&b),
        Err(e) => {
            app.lib.status = e.to_string();
            return;
        }
    };
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let head: Vec<String> = lines.next().map(library::csv_line).unwrap_or_default().iter().map(|h| h.trim().trim_start_matches('\u{feff}').to_lowercase()).collect();
    let iu = head.iter().position(|h| h == "defect uuid");
    let ic = ["target type", "target class", "your class", "corrected class"].iter().find_map(|w| head.iter().position(|h| h == w));
    let im = head.iter().position(|h| h == "comment");
    let (Some(iu), Some(ic)) = (iu, ic) else {
        app.lib.status = "That CSV has no “Defect UUID” and “Target type” columns. Use a file made with Save drop in the Toolkit.".into();
        return;
    };
    let want: Vec<(String, String, String)> = lines
        .map(library::csv_line)
        .filter_map(|c| {
            let u = c.get(iu)?.trim().to_uppercase();
            let t = c.get(ic)?.trim().to_string();
            if u.is_empty() || t.is_empty() {
                return None;
            }
            Some((u, t, im.and_then(|i| c.get(i)).map(|s| s.trim().to_string()).unwrap_or_default()))
        })
        .collect();
    let root = f.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let prog = Arc::new(AtomicUsize::new(0));
    app.lib.busy = Some((format!("Importing {} defects from {}…", want.len(), f.display()), prog.clone(), want.len()));
    let rp = app.repaint.clone();
    app.spawn(
        move || {
            // index the .bin files around the drop file by their defect UUID
            let mut idx: HashMap<String, PathBuf> = HashMap::new();
            fn walk(d: &Path, left: usize, out: &mut Vec<PathBuf>) {
                let Ok(rd) = std::fs::read_dir(d) else { return };
                for e in rd.flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        if left > 0 {
                            walk(&p, left - 1, out);
                        }
                    } else if p.extension().map(|x| x.eq_ignore_ascii_case("bin")).unwrap_or(false) {
                        out.push(p);
                    }
                }
            }
            let mut files = vec![];
            walk(&root, 4, &mut files);
            for p in files {
                let Ok(b) = std::fs::read(&p) else { continue };
                if let Ok(x) = crate::defectbin::parse_bin(&b, false) {
                    if let Some(u) = x.info.defect_uuid {
                        idx.entry(u.to_uppercase()).or_insert(p);
                    }
                }
            }
            let mut out = vec![];
            let mut missing = 0;
            for (u, t, c) in want {
                prog.fetch_add(1, Ordering::Relaxed);
                rp();
                let Some(p) = idx.get(&u) else {
                    missing += 1;
                    continue;
                };
                let Ok(b) = std::fs::read(p) else {
                    missing += 1;
                    continue;
                };
                let Ok(x) = crate::defectbin::parse_bin(&b, false) else {
                    missing += 1;
                    continue;
                };
                let i = &x.info;
                let entry = Entry {
                    uuid: u.clone(),
                    target: t,
                    comment: c,
                    scanner: i.type_name.clone().unwrap_or_default(),
                    class: i.class_name.clone().unwrap_or_default(),
                    time: i.time.clone().unwrap_or_default(),
                    period: "(ISRA Toolkit import)".into(),
                    camera: i.camera as i64,
                    length: f64::NAN,
                    width: f64::NAN,
                    area: f64::NAN,
                    ..Default::default()
                };
                let fields: Vec<(String, String)> = i.rows().into_iter().map(|(k, v)| (k.to_string(), v)).chain(std::iter::once(("Source file".to_string(), p.display().to_string()))).collect();
                out.push(NewItem { side: library::side_json(&u, &entry.period, &fields, x.features.as_ref()), entry, bin: Some(b) });
            }
            (out, missing)
        },
        |app, _, (out, missing)| {
            app.lib.busy = None;
            let Some(l) = app.lib.lib.as_mut() else { return };
            let (n, errs) = l.put(out);
            app.lib.status = format!("Imported {} defects.{}{}", n, if missing > 0 { format!(" {} .bin files were not found next to the drop file.", missing) } else { String::new() }, if errs.is_empty() { String::new() } else { format!(" Problems: {}", errs.iter().take(3).cloned().collect::<Vec<_>>().join("; ")) });
            app.lib.row_map_for = None;
            app.lib.invalidate();
        },
    );
}

/// Used by the defect window: the library's target types and the current target of an item.
pub fn target_of(app: &App, it: &crate::defwin::Item) -> Option<String> {
    match it {
        crate::defwin::Item::Row(r) => app.lib.row_target(*r).map(|e| e.target.clone()),
        crate::defwin::Item::Entry(u) => app.lib.lib.as_ref().and_then(|l| l.get(u)).map(|e| e.target.clone()),
    }
}

/// Assign one item from the defect window.
pub fn assign_item(app: &mut App, it: &crate::defwin::Item, target: String) {
    match it {
        crate::defwin::Item::Row(r) => assign(app, Source::Period, vec![*r], target),
        crate::defwin::Item::Entry(u) => {
            if let Some(&i) = app.lib.lib.as_ref().and_then(|l| l.by_uuid.get(u)) {
                assign(app, Source::Library, vec![i], target)
            }
        }
    }
}

pub fn goto_tab(app: &mut App) {
    app.tab = Tab::Library;
}

#[cfg(test)]
mod tests {
    #[test]
    fn shortcut_order() {
        let t: Vec<String> = crate::library::DEFAULT_TYPES.iter().map(|s| s.to_string()).collect();
        let o = super::shortcut_order(t.clone());
        assert_eq!(&o[..10], &["Bubble", "Stone", "Knot", "Top_Tin", "Tin Stain", "Tin Oxide", "Tin (Bottom)", "Void", "Dirt", "Rollermark"]);
        assert_eq!(o.len(), t.len());
        assert_eq!(o[10], "Processing");
        let o = super::shortcut_order(vec!["Roller mark".into(), "X".into(), "top tin".into()]);
        assert_eq!(o, vec!["top tin", "Roller mark", "X"]);
    }

    #[test]
    fn ai_filter() {
        use super::{AiShow, AiUi};
        use crate::ai::Pred;
        // no model: type names are empty, so only the model-free filters are checked here
        let mut a = AiUi::new();
        let sure = Pred { class: 0, conf: 0.97, accepted: true };
        let unsure = Pred { class: 0, conf: 0.5, accepted: false };
        a.show = AiShow::All;
        assert!(a.pass(None, false, None));
        a.show = AiShow::Suggested;
        assert!(a.pass(Some(&sure), false, None) && !a.pass(Some(&unsure), false, None) && !a.pass(None, false, None));
        a.show = AiShow::Uncertain;
        assert!(!a.pass(Some(&sure), false, None) && a.pass(Some(&unsure), false, None));
        a.show = AiShow::NotRun;
        assert!(a.pass(None, false, None) && !a.pass(None, true, None) && !a.pass(Some(&sure), false, None));
        a.show = AiShow::Failed;
        assert!(a.pass(None, true, None) && !a.pass(None, false, None));
        a.show = AiShow::Disagree;
        assert!(!a.pass(Some(&sure), false, None), "not in the library: no disagreement");
        assert!(a.pass(Some(&sure), false, Some("Void")), "type \"\" differs from Void");
        assert!(!a.pass(Some(&unsure), false, Some("Void")), "uncertain ones are not counted");
    }

    /// Library .bin files through the same path as AI suggest on the library (FS5D_AI_MODEL, FS5D_AI_EXPECT as in
    /// ai.rs); skipped when the variables are not set.
    #[test]
    fn ai_batches_library_files() {
        use std::sync::atomic::{AtomicBool, AtomicUsize};
        use std::sync::Arc;
        let (Ok(dir), Ok(csv)) = (std::env::var("FS5D_AI_MODEL"), std::env::var("FS5D_AI_EXPECT")) else { return };
        let m = crate::ai::Model::load(std::path::Path::new(&dir)).unwrap();
        let txt = std::fs::read_to_string(&csv).unwrap();
        let mut keys: Vec<(String, Option<std::path::PathBuf>)> = vec![];
        let mut want = vec![];
        for l in txt.lines().filter(|l| !l.trim().is_empty()) {
            let f: Vec<&str> = l.split(',').collect();
            keys.push((f[0].to_string(), Some(f[0].into())));
            want.push(f[1..].iter().map(|x| x.trim().parse::<f32>().unwrap()).collect::<Vec<_>>());
        }
        keys.push(("missing".into(), Some("no/such/file.bin".into())));
        let (prog, cancel) = (AtomicUsize::new(0), AtomicBool::new(false));
        let rp: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        let out = super::ai_batches(&m, &keys, &prog, &cancel, &rp, |(_, f)| {
            f.as_ref().and_then(|f| std::fs::read(f).ok()).and_then(|b| crate::defectbin::parse_bin(&b, true).ok()).map(|b| b.channels).unwrap_or_default()
        });
        assert_eq!(out.len(), keys.len());
        assert_eq!(prog.load(std::sync::atomic::Ordering::Relaxed), keys.len());
        // results come back by key (defects without a usable image are listed first)
        let by: std::collections::HashMap<&str, Option<crate::ai::Pred>> = out.iter().map(|(k, p)| (k.0.as_str(), *p)).collect();
        for (k, w) in keys.iter().zip(&want) {
            let p = by[k.0.as_str()].unwrap_or_else(|| panic!("no prediction for {}", k.0));
            let (wc, wv) = w.iter().copied().enumerate().fold((0, f32::MIN), |b, (i, v)| if v > b.1 { (i, v) } else { b });
            assert_eq!(p.class, wc, "{}", k.0);
            assert!((p.conf - wv).abs() < 1e-4, "{}", k.0);
            assert_eq!(p.accepted, wv >= m.thresholds[wc]);
        }
        assert!(by["missing"].is_none(), "a missing file gives no prediction");
    }

}
