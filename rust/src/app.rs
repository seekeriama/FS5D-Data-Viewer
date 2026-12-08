//! Application state, top bar, tabs, period handling, background jobs.

use crate::data::{self, Defects, Images, Knives, LoadState, Period, TableInfo};
use crate::defectbin::{BinInfo, FeatureBlock, Gray};
use crate::myisam::Value;
use crate::settings::Settings;
use eframe::egui::{self, Color32, RichText, TextureHandle};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub type Job = Box<dyn FnOnce(&mut App, &egui::Context) + Send>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Map,
    Mosaic,
    Stats,
    Profile,
    Tables,
    Library,
    Classify,
    CutSim,
    Settings,
}

pub const DEFAULT_ON_TYPES: [&str; 9] =
    ["Bubble", "Stone", "Knot", "Void", "Bubble (non distorting)", "Top_Tin", "Tin Stain", "Tin Oxide", "Tin (Bottom)"];
pub const DEFAULT_CH_NAMES: [&str; 6] = ["Optic", "TBF", "TDF", "RBF", "Faint", "TBF-Raw"];
pub const SLOTS: [Color32; 7] = [
    Color32::from_rgb(0x39, 0x87, 0xe5),
    Color32::from_rgb(0xd9, 0x59, 0x26),
    Color32::from_rgb(0x19, 0x9e, 0x70),
    Color32::from_rgb(0xc9, 0x85, 0x00),
    Color32::from_rgb(0xd5, 0x51, 0x81),
    Color32::from_rgb(0x0c, 0xa3, 0x0c),
    Color32::from_rgb(0x90, 0x85, 0xe9),
];
/// Text colors of messages, shared by every tab: error, warning, success.
pub const ERR_C: Color32 = Color32::from_rgb(0xe6, 0x67, 0x67);
pub const WARN_C: Color32 = Color32::from_rgb(0xd0, 0x80, 0x20);
pub const OK_C: Color32 = Color32::from_rgb(0x2e, 0xa0, 0x43);
pub const OTHER: Color32 = Color32::from_rgb(0x7d, 0x7c, 0x75);

/// FS5D profile tables: number in the table name -> profile name (from the user's system)
pub fn profile_label(t: &str) -> String {
    match t.trim_start_matches("profile_") {
        "1048576" => "Optic Fineline".into(),
        "2097152" => "Optic Zebra".into(),
        "4194304" => "Optic Automotive".into(),
        "8388608" => "Degree Zebra".into(),
        _ => t.to_string(),
    }
}

/// Map filter (shared by the Map, Mosaic and Statistics tabs).
#[derive(Default)]
pub struct Filter {
    pub type_on: Vec<bool>,
    pub classes: Vec<u8>,
    pub class_count: HashMap<u8, usize>,
    pub class_on: HashMap<u8, bool>,
    pub cams: Vec<u8>,
    pub cam_count: HashMap<u8, usize>,
    pub cam_on: HashMap<u8, bool>,
    /// plate lanes found in the period (0 = defect outside every plate), from the plate codes of the knives
    pub lanes: Vec<u8>,
    pub lane_count: HashMap<u8, usize>,
    pub lane_on: HashMap<u8, bool>,
    /// time filter actually applied, seconds from t0: (from, to) — None = no limit on that side
    pub trange: (Option<f64>, Option<f64>),
    pub size_min: String,
    pub t1: String,
    pub t2: String,
    pub mask: Vec<bool>,
    pub count: usize,
    pub version: u64,
    pub type_rank: Vec<usize>,
    pub type_slot: Vec<i32>,
    pub hilite: BTreeSet<usize>,
    pub dirty: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct View {
    pub x0: f64,
    pub x1: f64,
    pub y0: f64,
    pub y1: f64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum YMode {
    Time,
    Dist,
}

pub struct MapState {
    pub view: View,
    pub ymode: YMode,
    pub hist: Vec<View>,
    pub sym_r: f32,
    pub zoom_mode: bool,
    pub visible: Vec<u32>,
    pub visible_key: Option<(View, u64, YMode)>,
    pub kn_len: bool,
    pub kn_cross: bool,
    pub plate_id: bool,
    pub kn_edge: bool,
    pub xr: (f64, f64),
    pub drag_start: Option<egui::Pos2>,
    pub drag_view: Option<View>,
    pub list_scroll_to: Option<usize>,
    pub raster: Option<(u64, TextureHandle)>,
    pub cross_hidden: bool,
}

pub struct ImgSet {
    pub row: Option<usize>,
    pub source: Option<&'static str>,
    pub path: Option<String>,
    pub info: Option<BinInfo>,
    pub features: Option<FeatureBlock>,
    pub grays: Vec<Gray>,
    pub tex: Vec<TextureHandle>,
    pub stretched: bool,
    pub image_rows: Vec<Vec<(String, Value)>>,
}

#[derive(Default)]
pub struct Detail {
    pub row: Option<usize>,
    pub gen: u64,
    pub loading: bool,
    pub fields: Vec<(String, Value)>,
    pub err: Option<String>,
    pub img: Option<ImgSet>,
    pub feats: Option<(Vec<FeatureBlock>, Vec<Vec<(String, f64)>>)>,
    pub feats_loading: bool,
    pub feat_q: String,
    pub feat_hide_zero: bool,
    pub big: Option<usize>,
}

pub struct TcEditor {
    pub cur: Option<String>,
    pub grid: BTreeMap<String, BTreeSet<u8>>,
    pub dirty: bool,
    pub only_period: bool,
    pub name_input: Option<(String, String)>,
    pub msg: String,
}

pub struct App {
    pub st: Settings,
    pub vi: bool,
    pub theme: String,
    pub tab: Tab,
    pub periods: Vec<(PathBuf, String)>,
    pub period: Option<Arc<Period>>,
    pub old_period: Option<Arc<Period>>,
    pub images: Arc<Images>,
    pub repaint: Arc<dyn Fn() + Send + Sync>,
    pub tx: crossbeam_channel::Sender<Job>,
    pub rx: crossbeam_channel::Receiver<Job>,
    pub d: Option<Arc<Defects>>,
    pub k: Option<Arc<Knives>>,
    pub summary: Vec<TableInfo>,
    pub mysql: String,
    pub f: Filter,
    pub m: MapState,
    pub symbols: HashMap<String, String>,
    pub class_colors: HashMap<u8, Color32>,
    pub default_types: Vec<String>,
    pub ch_names: Vec<String>,
    pub tc_presets: BTreeMap<String, BTreeMap<String, Vec<String>>>,
    pub tc_active: Option<String>,
    pub tc_ed: Option<TcEditor>,
    pub detail: Detail,
    pub msel: BTreeSet<usize>,
    pub anchor: Option<usize>,
    pub dl_min: bool,
    pub image_roots_text: String,
    pub open_path: String,
    pub open_list: Vec<PathBuf>,
    pub msg: Option<(String, f64)>,
    pub mos: crate::mosaic::Mosaic,
    pub lib: crate::libtab::LibUi,
    /// AI model and suggestions shared by the Library and Mosaic tabs
    pub ai: crate::aiui::AiUi,
    pub dw: Option<crate::defwin::DefWin>,
    pub cls: crate::classify::ClsUi,
    /// logged in as admin at any level (this run only): the admin Settings
    pub admin: bool,
    /// logged in at the full level (challenge answer): also Library, Classification and library target types
    pub full_admin: bool,
    /// login window: (user, password, error, focus the user name field)
    /// admin login window: (user, typed answer, error, focus, challenge)
    pub login: Option<(String, String, String, bool, String)>,
    /// Help → About window open
    pub about: bool,
    /// wrong answers in a row, and the time (egui seconds) the login is locked until
    login_fails: u32,
    login_lock: f64,
    pub stats: crate::stats::StatsState,
    pub cut: crate::cuttab::CutUi,
    pub prof: crate::profile::ProfState,
    pub tabs: crate::tables::TablesState,
    pub setui: crate::settings_ui::SetUi,
    pub pexp: crate::packexp::ExpUi,
    pub load_err: Option<String>,
    /// a period being opened in the background: (request number, name)
    pub opening: Option<(u64, String)>,
    open_gen: u64,
    /// what the period drop-down was scanned for (data folder + parent of an outside period)
    periods_key: Option<String>,
    pub scanning_periods: bool,
    /// open the last period found when the first scan ends (start without a recent period)
    open_last_after_scan: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext, start: Option<PathBuf>) -> App {
        crate::setup_fonts(&cc.egui_ctx);
        let st = Settings::load();
        let ctx = cc.egui_ctx.clone();
        let repaint: Arc<dyn Fn() + Send + Sync> = Arc::new(move || ctx.request_repaint());
        let (tx, rx) = crossbeam_channel::unbounded();
        let vi = st.str("lang").map(|l| l != "en").unwrap_or(true);
        let theme = st.str("theme").unwrap_or_else(|| "system".into());
        let mut app = App {
            vi,
            theme,
            tab: Tab::Map,
            periods: vec![],
            period: None,
            old_period: None,
            images: Arc::new(Images::new()),
            mos: crate::mosaic::Mosaic::new(repaint.clone()),
            lib: crate::libtab::LibUi::new(repaint.clone()),
            ai: crate::aiui::AiUi::new(),
            dw: None,
            cls: Default::default(),
            admin: false,
            full_admin: false,
            login: None,
            about: false,
            login_fails: 0,
            login_lock: 0.0,
            repaint,
            tx,
            rx,
            d: None,
            k: None,
            summary: vec![],
            mysql: String::new(),
            f: Filter::default(),
            m: MapState {
                view: View { x0: -2100.0, x1: 2100.0, y0: 0.0, y1: 1.0 },
                ymode: YMode::Time,
                hist: vec![],
                sym_r: st.get("sym_r").and_then(|v| v.as_f64()).map(|v| v as f32).filter(|v| (2.0..=14.0).contains(v)).unwrap_or(5.5),
                zoom_mode: true,
                visible: vec![],
                visible_key: None,
                kn_len: st.get("kn_len").and_then(|v| v.as_bool()).unwrap_or(true),
                kn_cross: st.get("kn_cross").and_then(|v| v.as_bool()).unwrap_or(true),
                plate_id: st.get("plate_id").and_then(|v| v.as_bool()).unwrap_or(false),
                kn_edge: st.get("kn_edge").and_then(|v| v.as_bool()).unwrap_or(true),
                xr: (-2100.0, 2100.0),
                drag_start: None,
                drag_view: None,
                list_scroll_to: None,
                raster: None,
                cross_hidden: false,
            },
            symbols: HashMap::new(),
            class_colors: HashMap::new(),
            default_types: vec![],
            ch_names: vec![],
            tc_presets: BTreeMap::new(),
            tc_active: None,
            tc_ed: None,
            detail: Detail::default(),
            msel: BTreeSet::new(),
            anchor: None,
            dl_min: st.bool("dlmin"),
            image_roots_text: st.str_list("image_roots").join("\n"),
            open_path: String::new(),
            open_list: vec![],
            msg: None,
            stats: crate::stats::StatsState::load(&st),
            cut: crate::cuttab::CutUi::load(&st),
            prof: Default::default(),
            tabs: Default::default(),
            setui: Default::default(),
            pexp: Default::default(),
            load_err: None,
            opening: None,
            open_gen: 0,
            periods_key: None,
            scanning_periods: false,
            open_last_after_scan: false,
            st,
        };
        app.load_style();
        app.apply_theme(&cc.egui_ctx);
        // start: the folder given on the command line, else the last recent period of the data folder, else
        // the last period found there. Nothing is read from the disk here (a network share can be slow):
        // the period is checked and opened in the background.
        let folder = start.or_else(|| {
            let root = app.data_root();
            app.st.str_list("recent").into_iter().map(PathBuf::from).find(|p| root.as_ref().map(|r| data::inside(p, r)).unwrap_or(true))
        });
        match folder {
            Some(f) => app.open_period(&f),
            None => {
                app.open_last_after_scan = true;
                app.refresh_periods();
            }
        }
        // FS5D_ADMIN=1 logs in as admin at start (debug builds only, for testing)
        if cfg!(debug_assertions) && std::env::var("FS5D_ADMIN").is_ok() {
            app.admin = true;
            app.full_admin = true;
        }
        // FS5D_TAB=map|mosaic|stats|profile|tables|settings opens that tab first (for testing)
        if let Ok(t) = std::env::var("FS5D_TAB") {
            app.tab = match t.as_str() {
                "mosaic" => Tab::Mosaic,
                "stats" => Tab::Stats,
                "profile" => Tab::Profile,
                "tables" => Tab::Tables,
                "library" => Tab::Library,
                "classify" => Tab::Classify,
                "cutsim" => Tab::CutSim,
                "settings" => Tab::Settings,
                _ => Tab::Map,
            };
        }
        if let Ok(b) = std::env::var("FS5D_BIN") {
            crate::mosaic::open_bin_file(&mut app, b);
        }
        // FS5D_PACK_DLG=1 opens the Export pack dialog (for testing)
        if std::env::var("FS5D_PACK_DLG").is_ok() {
            crate::packexp::show(&mut app);
        }
        app
    }

    pub fn tr<'a>(&self, vi: &'a str, en: &'a str) -> &'a str {
        if self.vi {
            vi
        } else {
            en
        }
    }

    pub fn load_style(&mut self) {
        self.symbols.clear();
        self.class_colors.clear();
        if let Some(s) = self.st.get("style") {
            if let Some(m) = s.get("symbols").and_then(|v| v.as_object()) {
                for (k, v) in m {
                    if let Some(v) = v.as_str() {
                        self.symbols.insert(k.clone(), v.to_string());
                    }
                }
            }
            if let Some(m) = s.get("class_colors").and_then(|v| v.as_object()) {
                for (k, v) in m {
                    if let (Ok(k), Some(c)) = (k.parse::<u8>(), v.as_str().and_then(crate::symbols::hex_color)) {
                        self.class_colors.insert(k, c);
                    }
                }
            }
        }
        self.default_types = match self.st.get("default_types") {
            Some(v) if v.is_array() => self.st.str_list("default_types"),
            _ => DEFAULT_ON_TYPES.iter().map(|s| s.to_string()).collect(),
        };
        let ch = self.st.str_list("channel_names");
        self.ch_names = if ch.is_empty() { DEFAULT_CH_NAMES.iter().map(|s| s.to_string()).collect() } else { ch };
        self.tc_presets.clear();
        if let Some(p) = self.st.get("tc_presets").and_then(|v| v.as_object()) {
            for (name, m) in p {
                let mut tm = BTreeMap::new();
                if let Some(m) = m.as_object() {
                    for (t, cl) in m {
                        let v: Vec<String> = cl
                            .as_array()
                            .map(|a| a.iter().map(|x| x.as_str().map(|s| s.to_string()).unwrap_or_else(|| x.to_string())).collect())
                            .unwrap_or_default();
                        tm.insert(t.clone(), v);
                    }
                }
                self.tc_presets.insert(name.clone(), tm);
            }
        }
        self.tc_active = self.st.str("tc_active").filter(|a| self.tc_presets.contains_key(a));
    }

    pub fn save_style(&mut self) {
        let sym: serde_json::Map<String, serde_json::Value> = self.symbols.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
        let cc: serde_json::Map<String, serde_json::Value> =
            self.class_colors.iter().map(|(k, v)| (k.to_string(), json!(crate::symbols::color_hex(*v)))).collect();
        self.st.set("style", json!({"symbols": sym, "class_colors": cc}));
        self.m.raster = None;
    }

    pub fn save_tc(&mut self) {
        let v: serde_json::Map<String, serde_json::Value> = self.tc_presets.iter().map(|(n, m)| (n.clone(), json!(m))).collect();
        self.st.set("tc_presets", serde_json::Value::Object(v));
        self.st.set("tc_active", self.tc_active.clone().map(|s| json!(s)).unwrap_or(serde_json::Value::Null));
    }

    pub fn apply_theme(&self, ctx: &egui::Context) {
        ctx.set_theme(match self.theme.as_str() {
            "light" => egui::ThemePreference::Light,
            "dark" => egui::ThemePreference::Dark,
            _ => egui::ThemePreference::System,
        });
    }

    pub fn class_color(&self, k: u8) -> Color32 {
        let k = k.min(10);
        self.class_colors.get(&k).copied().unwrap_or_else(|| crate::symbols::hex_color(crate::symbols::DEFAULT_CLASS_COLORS[k as usize]).unwrap())
    }

    pub fn type_symbol(&self, t: usize) -> String {
        let n = self.d.as_ref().and_then(|d| d.types.get(t)).map(|s| s.as_str()).unwrap_or("");
        crate::symbols::symbol_for(&self.symbols, n)
    }

    pub fn type_color(&self, t: usize) -> Color32 {
        if self.f.hilite.contains(&t) {
            return Color32::from_rgb(0xe6, 0x67, 0x67);
        }
        match self.f.type_slot.get(t) {
            Some(&s) if s >= 0 => SLOTS[s as usize],
            _ => OTHER,
        }
    }

    pub fn ch_label(&self, k: usize) -> String {
        match self.ch_names.get(k).filter(|s| !s.is_empty()) {
            Some(n) => format!("{} · {}", k + 1, n),
            None => format!("{} {}", self.tr("Kênh", "Channel"), k + 1),
        }
    }

    pub fn data_root(&self) -> Option<PathBuf> {
        self.st.str("data_root").map(PathBuf::from).filter(|p| p.is_dir())
    }

    pub fn image_roots(&self) -> Vec<PathBuf> {
        data::image_roots(&self.st.str_list("image_roots"), self.period.as_ref().map(|p| p.folder.as_path()))
    }

    /// Periods in the drop-down: those inside the data folder + the siblings of the open period.
    /// Scanned in the background, by name, and only again when those folders change.
    pub fn refresh_periods(&mut self) {
        self.scan_periods(false);
    }

    /// Scan again even if the folders did not change (new periods written there).
    pub fn rescan_periods(&mut self) {
        self.scan_periods(true);
    }

    fn scan_periods(&mut self, force: bool) {
        let root = self.data_root();
        let extra = self.period.as_ref().filter(|p| !root.as_ref().map(|r| data::inside(&p.folder, r)).unwrap_or(false)).and_then(|p| p.folder.parent().map(|x| x.to_path_buf()));
        let key = format!("{:?}|{:?}", root.as_ref().map(|r| data::norm(r)), extra.as_ref().map(|r| data::norm(r)));
        if !force && self.periods_key.as_deref() == Some(key.as_str()) {
            return;
        }
        self.periods_key = Some(key.clone());
        self.scanning_periods = true;
        self.spawn(
            move || {
                let mut paths = root.as_ref().map(|r| data::scan_periods_by_name(r, 3)).unwrap_or_default();
                if let Some(par) = &extra {
                    paths.extend(data::scan_periods_by_name(par, 1));
                }
                (root, paths)
            },
            move |app, _ctx, (root, paths)| {
                if app.periods_key.as_deref() != Some(key.as_str()) {
                    return;
                }
                app.scanning_periods = false;
                app.set_periods(root, paths);
                if app.open_last_after_scan {
                    app.open_last_after_scan = false;
                    match app.periods.last().map(|x| x.0.clone()) {
                        Some(f) if app.period.is_none() && app.opening.is_none() => app.open_period(&f),
                        _ if app.period.is_none() => app.tab = Tab::Settings,
                        _ => {}
                    }
                }
            },
        );
    }

    fn set_periods(&mut self, root: Option<PathBuf>, paths: Vec<PathBuf>) {
        let mut seen = std::collections::HashSet::new();
        self.periods.clear();
        for full in paths {
            if !seen.insert(data::norm(&full)) {
                continue;
            }
            let name = match &root {
                Some(r) if data::inside(&full, r) => full.strip_prefix(r).map(|x| x.display().to_string()).unwrap_or_default(),
                _ => full.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            };
            let name = if name.is_empty() { full.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() } else { name };
            self.periods.push((full, name));
        }
    }

    /// Open a period. The disk work (check the folder, open every table for the summary) runs in the
    /// background so the window keeps responding on a slow network share; a newer choice wins.
    pub fn open_period(&mut self, folder: &Path) {
        self.open_gen += 1;
        let gen = self.open_gen;
        let f = folder.to_path_buf();
        let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| f.display().to_string());
        self.opening = Some((gen, name));
        self.load_err = None;
        self.spawn(
            move || -> Result<(Arc<Period>, Vec<TableInfo>, String), String> {
                let p = Period::open(&f)?;
                let summary = p.summary();
                let mysql = p.mysql_version();
                Ok((p, summary, mysql))
            },
            move |app, _ctx, r| {
                if app.open_gen != gen {
                    return;
                }
                app.opening = None;
                match r {
                    Ok((p, summary, mysql)) => app.finish_open(p, summary, mysql),
                    Err(e) => {
                        app.load_err = Some(e);
                        if app.period.is_none() {
                            app.tab = Tab::Settings;
                        }
                    }
                }
            },
        );
    }

    fn finish_open(&mut self, p: Arc<Period>, summary: Vec<TableInfo>, mysql: String) {
        self.load_err = None;
        // remember it; a period outside the data folder makes its parent the data folder
        let mut rec = self.st.str_list("recent");
        let fs = p.folder.display().to_string();
        rec.retain(|r| data::norm(Path::new(r)) != data::norm(&p.folder));
        rec.insert(0, fs);
        rec.truncate(10);
        self.st.set("recent", json!(rec));
        if !self.data_root().map(|r| data::inside(&p.folder, &r)).unwrap_or(false) {
            if let Some(par) = p.folder.parent() {
                self.st.set("data_root", json!(par.display().to_string()));
            }
        }
        // keep at most 2 periods: the open one and the one before
        if let Some(cur) = self.period.take() {
            if !Arc::ptr_eq(&cur, &p) {
                self.old_period = Some(cur);
            }
        }
        // reuse the previous period if it is the same folder
        let p = match &self.old_period {
            Some(o) if o.folder == p.folder => self.old_period.take().unwrap(),
            _ => p,
        };
        self.d = None;
        self.k = None;
        self.detail = Detail::default();
        self.msel.clear();
        self.anchor = None;
        self.m.hist.clear();
        self.m.raster = None;
        self.m.visible.clear();
        self.m.visible_key = None;
        self.mos.reset();
        self.lib.invalidate();
        self.lib.sel.clear();
        self.lib.focus = None;
        self.dw = None;
        self.prof = Default::default();
        self.tabs = Default::default();
        self.stats.reset();
        self.cut.reset();
        self.summary = summary;
        self.mysql = mysql;
        let r = self.repaint.clone();
        p.start_load(move || r());
        self.period = Some(p);
        self.refresh_periods();
        if self.tab == Tab::Settings {
            self.tab = Tab::Map;
        }
    }

    pub fn free_memory(&mut self) {
        self.old_period = None;
        self.images.clear();
        self.mos.reset();
        self.m.raster = None;
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::System::ProcessStatus::EmptyWorkingSet;
            use windows_sys::Win32::System::Threading::GetCurrentProcess;
            EmptyWorkingSet(GetCurrentProcess());
        }
    }

    /// Run `work` in a background thread, then `done` on the UI thread.
    pub fn spawn<R: Send + 'static>(
        &self,
        work: impl FnOnce() -> R + Send + 'static,
        done: impl FnOnce(&mut App, &egui::Context, R) + Send + 'static,
    ) {
        let tx = self.tx.clone();
        let rp = self.repaint.clone();
        std::thread::spawn(move || {
            let r = work();
            let _ = tx.send(Box::new(move |a: &mut App, c: &egui::Context| done(a, c, r)));
            rp();
        });
    }

    pub fn toast(&mut self, ctx: &egui::Context, s: impl Into<String>) {
        self.msg = Some((s.into(), ctx.input(|i| i.time) + 4.0));
    }

    /// When the defect table is ready: build filter lists, colours and the full view.
    fn setup_defects(&mut self, d: Arc<Defects>) {
        let nt = d.types.len();
        let mut rank: Vec<usize> = (0..nt).collect();
        rank.sort_by(|&a, &b| d.type_count[b].cmp(&d.type_count[a]));
        self.f.type_slot = vec![-1; nt];
        for (k, &t) in rank.iter().take(7).enumerate() {
            self.f.type_slot[t] = k as i32;
        }
        self.f.type_rank = rank;
        self.f.hilite.clear();
        let mut cc: HashMap<u8, usize> = HashMap::new();
        let mut cam: HashMap<u8, usize> = HashMap::new();
        for i in 0..d.n {
            *cc.entry(d.cls[i]).or_default() += 1;
            *cam.entry(d.cam[i]).or_default() += 1;
        }
        let mut cls: Vec<u8> = cc.keys().copied().collect();
        cls.sort();
        self.f.class_on = cls.iter().map(|&k| (k, true)).collect();
        self.f.classes = cls;
        self.f.class_count = cc;
        let mut cams: Vec<u8> = cam.keys().copied().filter(|&k| k != 255).collect();
        cams.sort();
        self.f.cam_on = cams.iter().map(|&k| (k, true)).collect();
        self.f.cams = cams;
        self.f.cam_count = cam;
        self.f.size_min.clear();
        self.f.t1.clear();
        self.f.t2.clear();
        self.d = Some(d.clone());
        self.apply_default_types();
        let x0 = ((d.xmin.min(-1900.0) as f64) / 100.0).floor() * 100.0 - 100.0;
        let x1 = ((d.xmax.max(1900.0) as f64) / 100.0).ceil() * 100.0 + 100.0;
        self.m.xr = (x0, x1);
        self.m.view = self.full_view();
        self.f.dirty = true;
    }

    /// Plate lane filter list, from the plate codes of the knives (empty when there are no plate codes).
    fn setup_lanes(&mut self) {
        let mut cnt: HashMap<u8, usize> = HashMap::new();
        if let Some(k) = &self.k {
            if k.plate.iter().any(|&c| c != 0) {
                for &c in &k.plate {
                    *cnt.entry((c & 15) as u8).or_default() += 1;
                }
            }
        }
        let mut lanes: Vec<u8> = cnt.keys().copied().filter(|&l| l != 0).collect();
        lanes.sort();
        if cnt.contains_key(&0) {
            lanes.push(0);
        }
        self.f.lane_on = lanes.iter().map(|&l| (l, true)).collect();
        self.f.lanes = lanes;
        self.f.lane_count = cnt;
        self.f.dirty = true;
    }

    pub fn apply_default_types(&mut self) {
        let Some(d) = &self.d else { return };
        let on: std::collections::HashSet<String> = self.default_types.iter().map(|x| x.to_lowercase()).collect();
        self.f.type_on = d.types.iter().map(|n| on.contains(&n.to_lowercase())).collect();
        if !self.f.type_on.iter().any(|&x| x) {
            self.f.type_on.iter_mut().for_each(|x| *x = true);
        }
    }

    pub fn full_view(&self) -> View {
        let m = match (&self.d, self.m.ymode) {
            (Some(d), YMode::Time) => d.tmax as f64 + 1.0,
            (Some(d), YMode::Dist) => d.ymax as f64 + 1.0,
            _ => 1.0,
        };
        View { x0: self.m.xr.0, x1: self.m.xr.1, y0: 0.0, y1: m }
    }

    pub fn y_of(&self, i: usize) -> f64 {
        let d = self.d.as_ref().unwrap();
        match self.m.ymode {
            YMode::Time => d.t[i] as f64,
            YMode::Dist => d.dw[i] as f64,
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        while let Ok(job) = self.rx.try_recv() {
            job(self, ctx);
        }
        if self.d.is_none() {
            if let Some(p) = self.period.clone() {
                if p.load_state().0 == LoadState::Ready {
                    if let Some(d) = p.defects.get() {
                        self.setup_defects(d.clone());
                        self.k = p.knives.get().cloned();
                        self.setup_lanes();
                    }
                }
            }
        }
        self.mos.poll(ctx);
    }

    fn top_bar(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("FS5D").strong().size(16.0));
            ui.label(RichText::new("Data Viewer").size(16.0).weak());
            ui.add_space(8.0);
            let cur = self.period.as_ref().map(|p| p.folder.clone());
            let cur_name = cur
                .as_ref()
                .and_then(|c| self.periods.iter().find(|(p, _)| data::norm(p) == data::norm(c)).map(|x| x.1.clone()))
                .or_else(|| self.period.as_ref().map(|p| p.name.clone()))
                .unwrap_or_else(|| self.tr("(chưa chọn period)", "(no period)").to_string());
            let mut pick: Option<PathBuf> = None;
            egui::ComboBox::from_id_salt("period")
                .selected_text(cur_name)
                .width(260.0)
                .show_ui(ui, |ui| {
                    for (p, n) in &self.periods {
                        let on = cur.as_ref().map(|c| data::norm(c) == data::norm(p)).unwrap_or(false);
                        if ui.selectable_label(on, n).clicked() && !on {
                            pick = Some(p.clone());
                        }
                    }
                })
                .response
                .on_hover_text(self.tr("Chọn period dữ liệu", "Select data period"));
            if let Some(p) = pick {
                self.open_period(&p);
            }
            if let Some((_, n)) = &self.opening {
                ui.spinner();
                ui.label(RichText::new(format!("{} {n}…", self.tr("Đang mở", "Opening"))).weak());
            } else if self.scanning_periods {
                ui.spinner().on_hover_text(self.tr("Đang tìm các period trong thư mục dữ liệu…", "Looking for periods in the data folder…"));
            }
            if let Some(d) = self.d.clone() {
                let vi = self.vi;
                let chip = |ui: &mut egui::Ui, k: &str, v: String| {
                    egui::Frame::new().fill(ui.visuals().faint_bg_color).corner_radius(6.0).inner_margin(egui::Margin::symmetric(8, 2)).show(ui, |ui| {
                        ui.label(RichText::new(k).weak().small());
                        ui.label(RichText::new(v).strong().small());
                    })
                    .response
                };
                let dt = |t: f64| format!("{} {}", crate::util::date_dmy(t), crate::util::clock(t, true));
                chip(ui, self.tr("Bắt đầu", "Start"), dt(d.t0));
                chip(ui, self.tr("Kết thúc", "End"), dt(d.t0 + d.tmax as f64));
                chip(ui, self.tr("Chiều dài", "Length"), format!("{} km", crate::util::fmt_num(d.ymax as f64 / 1000.0, 2, vi)));
                chip(ui, self.tr("Tổng lỗi", "Total defects"), crate::util::fmt_int(d.n as i64, vi));
                chip(ui, "MySQL", self.mysql.clone());
                let ph = data::pack_hours(&self.image_roots());
                if !ph.is_empty() {
                    let n = crate::packexp::hours_of(d.t0, d.t0 + d.tmax as f64).len();
                    let list = if ph.len() <= 4 { ph.join(" ") } else { format!("{} … {}", ph[0], ph[ph.len() - 1]) };
                    chip(ui, self.tr("Ảnh (pack)", "Images (pack)"), format!("{} ({}/{} {})", list, ph.len(), n, self.tr("giờ", "h")))
                        .on_hover_text(ph.join(", "));
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.menu_button(self.tr("Trợ giúp", "Help"), |ui| {
                    if ui.button(self.tr("Giới thiệu", "About")).clicked() {
                        self.about = true;
                        ui.close_menu();
                    }
                });
                ui.add_space(8.0);
                for (k, icon, vi, en) in [
                    ("dark", "🌙", "Giao diện tối", "Dark theme"),
                    ("light", "☀", "Giao diện sáng", "Light theme"),
                    ("system", "🖥", "Giao diện theo hệ thống", "Theme: follow system"),
                ] {
                    let on = self.theme == k;
                    if ui.selectable_label(on, icon).on_hover_text(if self.vi { vi } else { en }).clicked() && !on {
                        self.theme = k.to_string();
                        self.st.set("theme", json!(k));
                        self.apply_theme(ctx);
                    }
                }
                ui.add_space(8.0);
                if self.admin {
                    if ui.button(self.tr("🔓 Admin · Đăng xuất", "🔓 Admin · Log out")).on_hover_text(self.tr("Đang đăng nhập Admin (QA)", "Logged in as admin (QA)")).clicked() {
                        self.admin = false;
                        self.full_admin = false;
                        if matches!(self.tab, Tab::Library | Tab::Classify | Tab::CutSim) {
                            self.tab = Tab::Map;
                        }
                    }
                } else if ui.button("🔒 Admin").on_hover_text(self.tr("Đăng nhập Admin", "Admin login")).clicked() {
                    self.login = Some((String::new(), String::new(), String::new(), true, crate::login::new_challenge()));
                }
                ui.add_space(8.0);
                if ui.selectable_label(self.vi, "VN").clicked() && !self.vi {
                    self.vi = true;
                    self.st.set("lang", json!("vi"));
                }
                if ui.selectable_label(!self.vi, "EN").clicked() && self.vi {
                    self.vi = false;
                    self.st.set("lang", json!("en"));
                }
            });
        });
    }

    fn tab_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            for (t, vi, en) in [
                (Tab::Map, "Bản đồ lỗi", "Rolling Defect Map"),
                (Tab::Mosaic, "Danh sách ảnh", "Mosaic view"),
                (Tab::Stats, "Thống kê", "Statistics"),
                (Tab::Profile, "Profile", "Profile"),
                (Tab::Tables, "Bảng dữ liệu", "Data tables"),
                (Tab::Library, "Library", "Library"),
                (Tab::Classify, "Classification", "Classification"),
                (Tab::CutSim, "Cut simulation", "Cut simulation"),
                (Tab::Settings, "Cài đặt", "Settings"),
            ] {
                if !self.full_admin && matches!(t, Tab::Library | Tab::Classify | Tab::CutSim) {
                    continue;
                }
                let txt = RichText::new(if self.vi { vi } else { en }).size(14.0);
                if ui.selectable_label(self.tab == t, txt).clicked() {
                    self.tab = t;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(self.tr("Đóng gói (Export pack)…", "Export pack…")).on_hover_text(self.tr("Gộp MySQL + ảnh lỗi thành file .fs5d.zip để chép sang máy khác", "Pack MySQL + defect images into .fs5d.zip files to copy to another PC")).clicked() {
                    crate::packexp::show(self);
                }
            });
        });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll(ctx);
        if !self.full_admin && matches!(self.tab, Tab::Library | Tab::Classify | Tab::CutSim) {
            self.tab = Tab::Map;
        }
        if self.f.dirty && self.d.is_some() {
            crate::map::apply_filter(self);
        }
        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.add_space(3.0);
            self.top_bar(ctx, ui);
            ui.add_space(2.0);
            self.tab_bar(ui);
            ui.add_space(2.0);
        });
        if let Some((m, until)) = self.msg.clone() {
            if ctx.input(|i| i.time) < until {
                egui::TopBottomPanel::bottom("toast").show(ctx, |ui| ui.label(m));
                ctx.request_repaint_after(std::time::Duration::from_millis(500));
            } else {
                self.msg = None;
            }
        }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(ctx.style().visuals.panel_fill).inner_margin(4.0)).show(ctx, |ui| {
            let loading = self.period.as_ref().map(|p| p.load_state()).filter(|s| s.0 != LoadState::Ready);
            let needs_data = matches!(self.tab, Tab::Map | Tab::Mosaic | Tab::Stats | Tab::CutSim);
            if needs_data && (self.period.is_none() || loading.is_some()) {
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height() / 3.0);
                    if let Some(e) = &self.load_err {
                        ui.colored_label(ERR_C, e);
                    }
                    match (&self.period, loading) {
                        (None, _) if self.opening.is_some() => {
                            ui.spinner();
                            ui.label(format!("{} {}…", self.tr("Đang mở period", "Opening period"), self.opening.as_ref().map(|o| o.1.as_str()).unwrap_or("")));
                        }
                        (None, _) => {
                            ui.label(self.tr("Chưa chọn period dữ liệu. Vào Cài đặt → Mở mốc thời gian khác.", "No data period yet. Go to Settings → Open another period."));
                            if ui.button(self.tr("Cài đặt", "Settings")).clicked() {
                                self.tab = Tab::Settings;
                            }
                        }
                        (Some(_), Some((LoadState::Error, e))) => {
                            ui.colored_label(ERR_C, format!("{} {}", self.tr("Lỗi đọc defect:", "Error reading defects:"), e.unwrap_or_default()));
                        }
                        (Some(p), _) => {
                            let pr = p.progress.load(std::sync::atomic::Ordering::Relaxed) as f32 / 1000.0;
                            ui.label(format!("{} {}%", self.tr("Đang đọc bảng defect…", "Reading the defect table…"), (pr * 100.0).round()));
                            ui.add(egui::ProgressBar::new(pr).desired_width(320.0));
                            ctx.request_repaint_after(std::time::Duration::from_millis(200));
                        }
                    }
                });
                return;
            }
            match self.tab {
                Tab::Map => crate::map::ui(self, ctx, ui),
                Tab::Mosaic => crate::mosaic::ui(self, ctx, ui),
                Tab::Stats => crate::stats::ui(self, ctx, ui),
                Tab::Profile => crate::profile::ui(self, ctx, ui),
                Tab::Tables => crate::tables::ui(self, ctx, ui),
                Tab::Library => crate::libtab::ui(self, ctx, ui),
                Tab::Classify => crate::classify::ui(self, ctx, ui),
                Tab::CutSim => crate::cuttab::ui(self, ctx, ui),
                Tab::Settings => crate::settings_ui::ui(self, ctx, ui),
            }
        });
        crate::tc::window(self, ctx);
        crate::map::big_image_window(self, ctx);
        crate::defwin::window(self, ctx);
        crate::libtab::dialogs(self, ctx);
        crate::packexp::window(self, ctx);
        self.login_window(ctx);
        self.about_window(ctx);
    }
}

const CONTACT_EMAIL: &str = "kutnt@duck.com";
const HOMEPAGE: &str = "https://github.com/seekeriama";

impl App {
    fn about_window(&mut self, ctx: &egui::Context) {
        if !self.about {
            return;
        }
        let vi = self.vi;
        let mut open = true;
        let mut close = false;
        egui::Window::new(tr(vi, "Giới thiệu", "About"))
            .id(egui::Id::new("about"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("FS5D Data Viewer").strong().size(20.0));
                    ui.label(format!("{} {}", tr(vi, "Phiên bản", "Version"), env!("CARGO_PKG_VERSION")));
                    ui.label(RichText::new(tr(vi, "Xem dữ liệu máy quét ISRA FS5D", "Viewer for ISRA FS5D scanner data")).weak());
                });
                ui.separator();
                ui.label(tr(
                    vi,
                    "Mọi góp ý hoặc đề xuất cải tiến, xin gửi email cho tôi:",
                    "For feedback or suggestions for improvement, please email me:",
                ));
                egui::Grid::new("about_grid").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                    ui.label("Email");
                    ui.hyperlink_to(CONTACT_EMAIL, format!("mailto:{CONTACT_EMAIL}"));
                    ui.end_row();
                    ui.label("Homepage");
                    ui.hyperlink_to(HOMEPAGE, HOMEPAGE);
                    ui.end_row();
                });
                ui.add_space(6.0);
                ui.vertical_centered(|ui| {
                    if ui.button(tr(vi, "Đóng", "Close")).clicked() {
                        close = true;
                    }
                });
            });
        if !open || close {
            self.about = false;
        }
    }
}

/// Admin account (asked by the plant QA): user QA; the password is the answer to the challenge shown in the
/// login window (see login.rs). 5 wrong answers in a row lock the login for a minute.
const ADMIN_USER: &str = "QA";
const MAX_FAILS: u32 = 5;
const LOCK_SECS: f64 = 60.0;

impl App {
    fn login_window(&mut self, ctx: &egui::Context) {
        let Some((mut user, mut pass, mut err, focus, mut code)) = self.login.take() else { return };
        let now = ctx.input(|i| i.time);
        let locked = (self.login_lock - now).max(0.0);
        if locked > 0.0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
        let mut open = true;
        let mut ok = false;
        let mut cancel = false;
        let vi = self.vi;
        egui::Window::new(tr(vi, "Đăng nhập Admin", "Admin login"))
            .id(egui::Id::new("admin_login"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                egui::Grid::new("login").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
                    ui.label(tr(vi, "Tên đăng nhập", "User name"));
                    let r = ui.add(egui::TextEdit::singleline(&mut user).password(true).desired_width(200.0));
                    no_ime(&r);
                    if focus {
                        r.request_focus();
                    }
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        ok = true;
                    }
                    ui.end_row();
                    ui.label(tr(vi, "Mã", "Code"));
                    ui.label(RichText::new(&code).monospace().size(22.0).strong());
                    ui.end_row();
                    ui.label(tr(vi, "Mật khẩu", "Password"));
                    let r = ui.add_enabled(locked <= 0.0, egui::TextEdit::singleline(&mut pass).password(true).desired_width(200.0));
                    no_ime(&r);
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        ok = true;
                    }
                    ui.end_row();
                });
                if locked > 0.0 {
                    ui.colored_label(ERR_C, format!("{} {:.0} s", tr(vi, "Sai quá nhiều lần. Thử lại sau", "Too many wrong answers. Try again in"), locked.ceil()));
                } else if !err.is_empty() {
                    ui.colored_label(ERR_C, &err);
                }
                ui.horizontal(|ui| {
                    ok |= ui.add_enabled(locked <= 0.0, egui::Button::new(tr(vi, "Đăng nhập", "Log in"))).clicked();
                    cancel = ui.button(tr(vi, "Hủy", "Cancel")).clicked();
                });
            });
        if ok && locked <= 0.0 {
            let level = if user.trim().eq_ignore_ascii_case(ADMIN_USER) { crate::login::level(&code, &pass) } else { crate::login::Level::None };
            if level != crate::login::Level::None {
                // both levels get the same message, so the basic level looks like a normal admin login
                self.admin = true;
                self.full_admin = level == crate::login::Level::Full;
                self.login_fails = 0;
                self.toast(ctx, tr(vi, "Đã đăng nhập Admin.", "Logged in as admin."));
                return;
            }
            // a new code after every wrong answer; too many in a row lock the login for a while
            self.login_fails += 1;
            if self.login_fails >= MAX_FAILS {
                self.login_fails = 0;
                self.login_lock = now + LOCK_SECS;
            }
            err = tr(vi, "Sai tên đăng nhập hoặc mật khẩu. Đã đổi mã mới.", "Wrong user name or password. A new code is shown.").to_string();
            pass.clear();
            code = crate::login::new_challenge();
        }
        if open && !cancel {
            self.login = Some((user, pass, err, false, code));
        }
    }
}

/// Turn the input method (IBus / Fcitx on Linux) off while a password field has focus: its pre-edit popup
/// would show the typed text in clear. egui-winit allows IME only while `ime` is set in the output.
fn no_ime(r: &egui::Response) {
    if r.has_focus() {
        r.ctx.output_mut(|o| o.ime = None);
    }
}

/// Same as App::tr, for use while a field of the app is borrowed mutably.
pub fn tr<'a>(vi: bool, a: &'a str, b: &'a str) -> &'a str {
    if vi {
        a
    } else {
        b
    }
}
