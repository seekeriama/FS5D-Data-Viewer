//! AI type suggestion shared by the Library and the Mosaic tab: one model, its suggestions, the background run.
//! The functions here do not depend on the Library tab (its status line is only written to).

use crate::ai;
use crate::app::App;
use eframe::egui::{self, Color32, Vec2};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

pub const AI_C: Color32 = Color32::from_rgb(0x7b, 0x4f, 0xc4);
pub const AI_UNSURE_C: Color32 = Color32::from_rgb(0x80, 0x80, 0x80);

/// AI filter of a mosaic (the Library and the Mosaic tab each keep their own value).
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum AiShow {
    All,
    /// probability above the threshold of the suggested type
    Suggested,
    Uncertain,
    /// uncertain, with this type as the best guess
    UncertainType(String),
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
    /// bumps when the suggestions change (the mosaic lists are rebuilt)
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
    /// last message for the Mosaic tab (the Library has its own status line)
    pub status: String,
}

impl AiUi {
    pub fn new() -> AiUi {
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
            status: String::new(),
        }
    }
    pub fn clear(&mut self) {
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
    /// Does a defect pass this AI filter? (pred, failed, library target)
    pub fn pass(&self, show: &AiShow, p: Option<&ai::Pred>, failed: bool, target: Option<&str>) -> bool {
        match show {
            AiShow::All => true,
            AiShow::Suggested => p.map(|p| p.accepted).unwrap_or(false),
            AiShow::Uncertain => p.map(|p| !p.accepted).unwrap_or(false),
            AiShow::UncertainType(t) => p.map(|p| !p.accepted && self.type_of(p) == *t).unwrap_or(false),
            AiShow::NotRun => p.is_none() && !failed,
            AiShow::Failed => failed,
            AiShow::Type(t) => p.map(|p| p.accepted && self.type_of(p) == *t).unwrap_or(false),
            AiShow::Disagree => match (p, target) {
                (Some(p), Some(t)) => p.accepted && !self.type_of(p).trim().eq_ignore_ascii_case(t.trim()),
                _ => false,
            },
        }
    }
    /// CSV cells of a period row (see `AI_COLS`); empty when there is no model or no suggestion.
    pub fn csv_cells(&self, row: usize) -> [String; 4] {
        match (&self.model, self.rows.get(&row)) {
            (Some(m), Some(p)) => cells(Some(&m.name), &self.type_of(p), Some(p)),
            _ => cells(None, "", None),
        }
    }
}

/// CSV columns added to the exports.
pub const AI_COLS: [&str; 4] = ["AI model", "AI type", "AI confidence (%)", "AI accepted"];

/// Cells for `AI_COLS`: model folder name, type, confidence in % (1 decimal), yes / no. All empty without a model
/// or a suggestion.
pub fn cells(model: Option<&str>, ty: &str, p: Option<&ai::Pred>) -> [String; 4] {
    match (model, p) {
        (Some(m), Some(p)) => [m.to_string(), ty.to_string(), format!("{:.1}", p.conf * 100.0), if p.accepted { "yes" } else { "no" }.to_string()],
        _ => Default::default(),
    }
}

/// Set the status line: the Library one in English, the Mosaic one in the UI language.
fn set_status(app: &mut App, vi: &str, en: &str) {
    app.lib.status = en.to_string();
    app.ai.status = app.tr(vi, en).to_string();
}

/// Paint the suggestion at the top right of a tile image: purple above the threshold, grey (with "?") when uncertain.
pub fn draw_badge(p: &egui::Painter, img_r: egui::Rect, a: &ai::Pred, ty: &str) {
    let t = format!("{}{} {:.0}%", if a.accepted { "AI " } else { "AI ? " }, ty, a.conf * 100.0);
    let g = p.layout_no_wrap(t, egui::FontId::proportional(11.0), Color32::WHITE);
    let tr = egui::Rect::from_min_size(egui::pos2(img_r.right() - g.size().x - 8.0, img_r.top()), g.size() + Vec2::new(8.0, 4.0));
    p.rect_filled(tr, 2.0, if a.accepted { AI_C } else { AI_UNSURE_C }.gamma_multiply(0.9));
    p.galley(tr.min + Vec2::new(4.0, 2.0), g, Color32::WHITE);
}

/// Suggestions of period rows belong to the period they were made for: forget them (and the queued Accept drops)
/// when another period is open. Called by the tabs and before every drop (drops also come from the defect window).
pub fn sync_period(app: &mut App) {
    let pf = app.period.as_ref().map(|p| p.folder.clone());
    if app.ai.rows_for != pf {
        app.ai.rows_for = pf;
        app.ai.rows.clear();
        app.ai.rows_err.clear();
        app.ai.gen += 1;
        app.lib.queue.clear();
    }
}

/// Load the model used last (once).
pub fn open_last(app: &mut App) {
    if app.ai.tried {
        return;
    }
    app.ai.tried = true;
    if let Some(d) = app.st.str("ai_model") {
        load(app, PathBuf::from(d));
    }
}

pub fn pick(app: &mut App) {
    let title = "Chọn thư mục model AI (có defect_model.onnx và model.json) / Choose the AI model folder (it holds defect_model.onnx and model.json)";
    let mut dlg = rfd::FileDialog::new().set_title(title);
    if let Some(s) = app.ai.model.as_ref().and_then(|m| m.dir.parent().map(|p| p.to_path_buf())).or_else(|| app.st.str("ai_model").map(PathBuf::from)) {
        dlg = dlg.set_directory(s);
    }
    if let Some(d) = dlg.pick_folder() {
        load(app, d);
    }
}

/// Load a model folder in the background; on success it replaces the current model (and its suggestions).
pub fn load(app: &mut App, dir: PathBuf) {
    if app.ai.run.is_some() {
        set_status(app, "Đợi AI chạy xong (hoặc hủy).", "Wait until the AI run is finished (or cancel it).");
        return;
    }
    app.ai.loading = true;
    app.ai.err.clear();
    app.spawn(
        move || ai::Model::load(&dir).map(Arc::new),
        |app, _, r| {
            app.ai.loading = false;
            match r {
                Ok(m) => {
                    app.st.set("ai_model", json!(m.dir.display().to_string()));
                    let (name, dev) = (m.name.clone(), m.device.clone());
                    app.ai.model = Some(m);
                    app.ai.clear();
                    app.lib.ai_show = AiShow::All;
                    app.mos.ai_show = AiShow::All;
                    set_status(app, &format!("Đã nạp model AI {}, chạy trên {}.", name, dev), &format!("AI model {} loaded, runs on {}.", name, dev));
                    app.lib.invalidate();
                    app.mos.dirty = true;
                }
                Err(e) => app.ai.err = e,
            }
        },
    );
}

/// Run the model on period rows that have no suggestion yet (background; results go to `done`).
pub fn run_rows(app: &mut App, keys: Vec<usize>) {
    let Some(m) = app.ai.model.clone() else { return };
    if app.ai.run.is_some() {
        return;
    }
    let Some(p) = app.period.clone() else { return };
    let rows: Vec<usize> = keys.into_iter().filter(|r| !app.ai.rows.contains_key(r) && !app.ai.rows_err.contains(r)).collect();
    if rows.is_empty() {
        set_status(app, "AI đã xem các lỗi này rồi.", "The AI has already looked at these defects.");
        return;
    }
    let prog = Arc::new(AtomicUsize::new(0));
    let cancel = Arc::new(AtomicBool::new(false));
    let rp = app.repaint.clone();
    app.ai.run = Some((prog.clone(), rows.len(), cancel.clone()));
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
            let out = batches(&m, &rows, &prog, &cancel, &rp, |r| crate::data::load_defect_images(&p, &images, &roots, *r, &rp).channels);
            (m, Some(p.folder.clone()), out)
        },
        |app, _, (m, folder, out)| done(app, m, folder, out.into_iter().map(|(r, x)| (Ok(r), x)).collect()),
    );
}

/// Model on a list of defects; `channels` reads the images of one (empty = no image). The model runs on one CPU
/// core per call, so the defects are shared out over all cores but one (kept for the UI), 64 at a time.
pub fn batches<K: Clone + Send + Sync>(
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
                        out.extend(chunk(m, &keys[i..(i + 64).min(keys.len())], prog, &channels));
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

fn chunk<K: Clone>(m: &ai::Model, chunk: &[K], prog: &AtomicUsize, channels: &impl Fn(&K) -> Vec<crate::defectbin::Gray>) -> Vec<(K, Option<ai::Pred>)> {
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
pub fn done(app: &mut App, m: Arc<ai::Model>, folder: Option<PathBuf>, out: Vec<(Result<usize, String>, Option<ai::Pred>)>) {
    let cancelled = app.ai.run.as_ref().map(|r| r.2.load(Ordering::Relaxed)).unwrap_or(false);
    app.ai.run = None;
    // the model or the period changed meanwhile: these suggestions do not belong here any more
    let same_model = app.ai.model.as_ref().map(|x| Arc::ptr_eq(x, &m)).unwrap_or(false);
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
        let ai = &mut app.ai;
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
    app.ai.gen += 1;
    let (cv, ce) = if cancelled { (" (đã hủy)", " (cancelled)") } else { ("", "") };
    let en = format!("AI{}: {} suggested, {} uncertain{}.", ce, sug, unsure, if failed > 0 { format!(", {} without a usable image", failed) } else { String::new() });
    let vi = format!("AI{}: {} chắc chắn, {} chưa chắc{}.", cv, sug, unsure, if failed > 0 { format!(", {} không có ảnh dùng được", failed) } else { String::new() });
    set_status(app, &vi, &en);
    app.lib.invalidate();
    app.mos.dirty = true;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::Pred;

    #[test]
    fn ai_filter() {
        // no model: type names are empty, so only the model-free filters are checked here
        let a = AiUi::new();
        let sure = Pred { class: 0, conf: 0.97, accepted: true };
        let unsure = Pred { class: 0, conf: 0.5, accepted: false };
        assert!(a.pass(&AiShow::All, None, false, None));
        assert!(a.pass(&AiShow::All, Some(&sure), true, None));
        let s = AiShow::Suggested;
        assert!(a.pass(&s, Some(&sure), false, None) && !a.pass(&s, Some(&unsure), false, None) && !a.pass(&s, None, false, None) && !a.pass(&s, None, true, None));
        let u = AiShow::Uncertain;
        assert!(!a.pass(&u, Some(&sure), false, None) && a.pass(&u, Some(&unsure), false, None) && !a.pass(&u, None, false, None));
        let n = AiShow::NotRun;
        assert!(a.pass(&n, None, false, None) && !a.pass(&n, None, true, None) && !a.pass(&n, Some(&sure), false, None) && !a.pass(&n, Some(&unsure), false, None));
        let f = AiShow::Failed;
        assert!(a.pass(&f, None, true, None) && !a.pass(&f, None, false, None) && !a.pass(&f, Some(&sure), false, None));
        // a class of the model; without a model its name is ""
        assert!(a.pass(&AiShow::Type(String::new()), Some(&sure), false, None));
        assert!(!a.pass(&AiShow::Type(String::new()), Some(&unsure), false, None), "uncertain ones are not counted");
        assert!(!a.pass(&AiShow::Type("Void".into()), Some(&sure), false, None) && !a.pass(&AiShow::Type("Void".into()), None, false, None));
        let ut = AiShow::UncertainType(String::new());
        assert!(a.pass(&ut, Some(&unsure), false, None) && !a.pass(&ut, Some(&sure), false, None) && !a.pass(&ut, None, false, None));
        assert!(!a.pass(&AiShow::UncertainType("Void".into()), Some(&unsure), false, None));
        let d = AiShow::Disagree;
        assert!(!a.pass(&d, Some(&sure), false, None), "not in the library: no disagreement");
        assert!(a.pass(&d, Some(&sure), false, Some("Void")), "type \"\" differs from Void");
        assert!(!a.pass(&d, Some(&unsure), false, Some("Void")), "uncertain ones are not counted");
    }

    #[test]
    fn csv_cells() {
        let sure = Pred { class: 1, conf: 0.9731, accepted: true };
        let unsure = Pred { class: 0, conf: 0.5, accepted: false };
        assert_eq!(cells(Some("m1"), "Bubble", Some(&sure)), ["m1", "Bubble", "97.3", "yes"].map(String::from));
        assert_eq!(cells(Some("m1"), "Stone", Some(&unsure)), ["m1", "Stone", "50.0", "no"].map(String::from));
        let empty: [String; 4] = Default::default();
        assert_eq!(cells(Some("m1"), "", None), empty, "no prediction for the row");
        assert_eq!(cells(None, "", Some(&sure)), empty, "no model");
        // no model loaded: AiUi gives empty cells too
        assert_eq!(AiUi::new().csv_cells(3), empty);
    }
}
