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
    let mut rows: Vec<usize> = keys.into_iter().filter(|r| !app.ai.rows.contains_key(r) && !app.ai.rows_err.contains(r)).collect();
    // in table order: neighbouring rows share the database read window and the image folder of their minute
    rows.sort_unstable();
    rows.dedup();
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
            // each reader keeps the period tables open (one open per table instead of one per defect)
            let (out, time) = batches_with(&m, &rows, &prog, &cancel, &rp, crate::data::Readers::default, |r, rds| {
                crate::data::load_defect_images_in(&p, rds, &images, &roots, *r, &rp).channels
            });
            (m, Some(p.folder.clone()), out, time)
        },
        |app, _, (m, folder, out, time)| {
            let n = out.len();
            done(app, m, folder, out.into_iter().map(|(r, x)| (Ok(r), x)).collect());
            let (vi, en) = speed_note(n, time);
            let note = app.tr(&vi, &en).to_string();
            app.ai.status += &note;
            // the Library status line is English only
            app.lib.status += &en;
        },
    );
}

/// Model on a list of defects; `channels` reads the images of one (empty = no image). See `batches_with`.
pub fn batches<K: Clone + Send + Sync>(
    m: &ai::Model,
    keys: &[K],
    prog: &AtomicUsize,
    cancel: &AtomicBool,
    rp: &Arc<dyn Fn() + Send + Sync>,
    channels: impl Fn(&K) -> Vec<crate::defectbin::Gray> + Sync,
) -> Vec<(K, Option<ai::Pred>)> {
    batches_with(m, keys, prog, cancel, rp, || (), |k, _| channels(k)).0
}

/// Defects the model runs on at a time (a worker takes up to this many of the inputs already read).
const CHUNK: usize = 32;
/// Numbers of image reader threads tried, one after the other (see `batches_with`). Reading a defect over the
/// network is mostly waiting for the server, so more readers than cores keep the model busy; but how many help
/// depends on the server: a share on a slow disk gave 100 files/s to 8 readers and only 66 files/s to 24.
const READER_LEVELS: [usize; 6] = [2, 4, 8, 16, 32, 64];

/// Time between two looks at the reading speed (a short one in the tests).
fn tune_window() -> std::time::Duration {
    std::time::Duration::from_millis(if cfg!(test) { 120 } else { 4000 })
}

/// Timing of a run, for the status line.
#[derive(Clone, Copy, Default, Debug)]
pub struct RunTime {
    pub secs: f64,
    /// share of the model workers' time spent waiting for images (0..1)
    pub wait: f64,
    /// image files read during the run, their bytes, and the time the readers spent in file reads (summed)
    pub files: u64,
    pub bytes: u64,
    pub read_secs: f64,
    /// reader threads at the end of the run
    pub readers: usize,
}

/// Model on a list of defects. Reader threads (each with its own state, e.g. open database readers made by
/// `state`) read the images with `channels` and prepare the model inputs one defect at a time, in list order, while
/// the model runs on the inputs already read: the model on one CPU core per worker, all cores but one (kept for the
/// UI). Reading and the model overlap, so a slow source (a network share: each file costs several round trips) no
/// longer leaves the CPU idle. The number of readers goes through `READER_LEVELS` (2, 4, 8...) one level per window
/// of a few seconds, as long as the number of defects read per second grows by 10% or more; at the first level that
/// does not help, the one before is used for the rest of the run (more readers can be slower: a busy server
/// answers each of them later).
pub fn batches_with<K: Clone + Send + Sync, S>(
    m: &ai::Model,
    keys: &[K],
    prog: &AtomicUsize,
    cancel: &AtomicBool,
    rp: &Arc<dyn Fn() + Send + Sync>,
    state: impl Fn() -> S + Sync,
    channels: impl Fn(&K, &mut S) -> Vec<crate::defectbin::Gray> + Sync,
) -> (Vec<(K, Option<ai::Pred>)>, RunTime) {
    let t0 = std::time::Instant::now();
    use crate::data::{IMG_BYTES, IMG_FILES, IMG_NANOS};
    let (b0, f0, n0) = (IMG_BYTES.load(Ordering::Relaxed), IMG_FILES.load(Ordering::Relaxed), IMG_NANOS.load(Ordering::Relaxed));
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    let workers = cores.saturating_sub(1).clamp(1, 16).min(keys.len().div_ceil(CHUNK).max(1));
    // levels that are not more than the number of defects
    let levels: Vec<usize> = READER_LEVELS.iter().copied().filter(|&n| n <= keys.len().max(1)).collect();
    let levels = if levels.is_empty() { vec![1] } else { levels };
    let max_readers = *levels.last().unwrap_or(&1);
    let active = AtomicUsize::new(levels[0]);
    let next = AtomicUsize::new(0);
    let read_done = AtomicUsize::new(0);
    let finished = AtomicBool::new(false);
    let waited = std::sync::atomic::AtomicU64::new(0);
    // inputs queued: a few chunks per worker, enough to hide the reading (one input is ~300 KB)
    let (tx, rx) = std::sync::mpsc::sync_channel::<(K, Result<ai::Input, String>)>(workers * CHUNK * 2);
    let rx = std::sync::Mutex::new(rx);
    let parts: Vec<Vec<(K, Option<ai::Pred>)>> = std::thread::scope(|s| {
        for id in 0..max_readers {
            let tx = tx.clone();
            let (next, read_done, active, finished, state, channels) = (&next, &read_done, &active, &finished, &state, &channels);
            s.spawn(move || {
                let mut st: Option<S> = None;
                loop {
                    // a reader that is not (yet) needed waits
                    while id >= active.load(Ordering::Relaxed) {
                        if finished.load(Ordering::Relaxed) || cancel.load(Ordering::Relaxed) || next.load(Ordering::Relaxed) >= keys.len() {
                            return;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(20));
                    }
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= keys.len() || cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    let k = &keys[i];
                    let item = (k.clone(), m.input(&channels(k, st.get_or_insert_with(state))));
                    read_done.fetch_add(1, Ordering::Relaxed);
                    if tx.send(item).is_err() {
                        return;
                    }
                }
            });
        }
        // the workers stop when every reader has finished (all senders dropped)
        drop(tx);
        // the controller of the number of readers
        {
            let (active, read_done, finished, levels) = (&active, &read_done, &finished, &levels);
            s.spawn(move || {
                let (mut idx, mut last_rate, mut last_done, mut tuning) = (0usize, 0f64, 0usize, true);
                let mut t = std::time::Instant::now();
                while !finished.load(Ordering::Relaxed) {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    let dt = t.elapsed();
                    if !tuning || dt < tune_window() {
                        continue;
                    }
                    let done = read_done.load(Ordering::Relaxed);
                    let rate = (done - last_done) as f64 / dt.as_secs_f64();
                    if last_rate == 0.0 || rate >= last_rate * 1.1 {
                        // the first window has nothing to compare with; later ones: more readers helped
                        last_rate = rate;
                        if idx + 1 < levels.len() {
                            idx += 1;
                        } else {
                            tuning = false;
                        }
                    } else {
                        // no gain: back to the level before (it is the same speed or faster) and stay there
                        idx = idx.saturating_sub(1);
                        tuning = false;
                    }
                    active.store(levels[idx], Ordering::Relaxed);
                    (last_done, t) = (done, std::time::Instant::now());
                }
            });
        }
        let hs: Vec<_> = (0..workers)
            .map(|_| {
                s.spawn(|| {
                    let mut out = vec![];
                    loop {
                        let w0 = std::time::Instant::now();
                        // one worker at a time waits for the next input; then it takes what is already there
                        let mut part = vec![];
                        {
                            let rx = rx.lock().unwrap_or_else(|p| p.into_inner());
                            match rx.recv() {
                                Ok(x) => part.push(x),
                                Err(_) => break,
                            }
                            while part.len() < CHUNK {
                                match rx.try_recv() {
                                    Ok(x) => part.push(x),
                                    Err(_) => break,
                                }
                            }
                        }
                        waited.fetch_add(w0.elapsed().as_micros() as u64, Ordering::Relaxed);
                        if cancel.load(Ordering::Relaxed) {
                            // keep draining, so the readers are never blocked on a full queue
                            continue;
                        }
                        out.extend(chunk(m, part, prog));
                        rp();
                    }
                    out
                })
            })
            .collect();
        // a worker that panicked (never expected) just loses its defects: they stay "not run"
        let parts = hs.into_iter().filter_map(|h| h.join().ok()).collect();
        finished.store(true, Ordering::Relaxed);
        parts
    });
    let mut out: Vec<(K, Option<ai::Pred>)> = parts.into_iter().flatten().collect();
    // defects without a usable image first, as before
    out.sort_by_key(|(_, p)| p.is_some());
    let secs = t0.elapsed().as_secs_f64();
    let wait = if secs > 0.0 { (waited.load(Ordering::Relaxed) as f64 / 1e6 / (secs * workers as f64)).clamp(0.0, 1.0) } else { 0.0 };
    let t = RunTime {
        secs,
        wait,
        files: IMG_FILES.load(Ordering::Relaxed).saturating_sub(f0),
        bytes: IMG_BYTES.load(Ordering::Relaxed).saturating_sub(b0),
        read_secs: IMG_NANOS.load(Ordering::Relaxed).saturating_sub(n0) as f64 / 1e9,
        readers: active.load(Ordering::Relaxed),
    };
    (out, t)
}

fn chunk<K>(m: &ai::Model, part: Vec<(K, Result<ai::Input, String>)>, prog: &AtomicUsize) -> Vec<(K, Option<ai::Pred>)> {
    let n = part.len();
    let mut out = Vec::with_capacity(n);
    let mut inputs = vec![];
    let mut ok = vec![];
    for (k, x) in part {
        match x {
            Ok(x) => {
                inputs.push(x);
                ok.push(k);
            }
            Err(_) => out.push((k, None)),
        }
    }
    match m.predict(&inputs) {
        Ok(ps) => out.extend(ok.into_iter().zip(ps).map(|(k, p)| (k, m.pred(&p)))),
        Err(_) => out.extend(ok.into_iter().map(|k| (k, None))),
    }
    prog.fetch_add(n, Ordering::Relaxed);
    out
}

/// Status line suffix (Vietnamese, English) with the speed of a run: defects per second and how long the model
/// waited for the images (high = the reading is the bottleneck, e.g. a slow share).
fn speed_note(n: usize, t: RunTime) -> (String, String) {
    if t.secs < 0.05 {
        return Default::default();
    }
    let rate = n as f64 / t.secs;
    let w = (t.wait * 100.0).round();
    let (mb, files) = (t.bytes as f64 / 1e6, t.files);
    let mbs = mb / t.secs;
    // average time of one file read, and how many readers were busy on average
    let per_file = if files > 0 { t.read_secs * 1000.0 / files as f64 } else { 0.0 };
    let busy = t.read_secs / t.secs;
    (
        format!(
            " {} lỗi trong {:.1} s ({:.0} lỗi/s; model chờ đọc ảnh {:.0}% thời gian). Ảnh: {} file, {:.0} MB ({:.1} MB/s), {:.0} ms/file, {:.1} luồng đọc bận (dùng {} luồng).",
            n, t.secs, rate, w, files, mb, mbs, per_file, busy, t.readers
        ),
        format!(
            " {} defects in {:.1} s ({:.0} defects/s; the model waited for images {:.0}% of the time). Images: {} files, {:.0} MB ({:.1} MB/s), {:.0} ms/file, {:.1} readers busy (up to {} readers).",
            n, t.secs, rate, w, files, mb, mbs, per_file, busy, t.readers
        ),
    )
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

    fn tiny_model() -> ai::Model {
        ai::Model::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/testdata/tiny_model")).unwrap()
    }

    fn gray(level: u8) -> Vec<crate::defectbin::Gray> {
        (0..6).map(|_| crate::defectbin::Gray { w: 10, h: 6, px: vec![level; 60] }).collect()
    }

    /// Every defect comes back once with the right answer; reading (2 ms per defect, like a share) overlaps.
    #[test]
    fn batches_reads_in_parallel() {
        let m = tiny_model();
        let keys: Vec<usize> = (0..300).collect();
        let (prog, cancel) = (AtomicUsize::new(0), AtomicBool::new(false));
        let rp: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        let opened = AtomicUsize::new(0);
        let (out, t) = batches_with(
            &m,
            &keys,
            &prog,
            &cancel,
            &rp,
            || opened.fetch_add(1, Ordering::Relaxed),
            |k, _| {
                std::thread::sleep(std::time::Duration::from_millis(2));
                match k % 10 {
                    0 => vec![],
                    k if k % 2 == 0 => gray(20),
                    _ => gray(230),
                }
            },
        );
        eprintln!("{} defects in {:.3} s, model waited {:.0}%", out.len(), t.secs, t.wait * 100.0);
        assert_eq!(prog.load(Ordering::Relaxed), 300);
        let mut seen: Vec<usize> = out.iter().map(|(k, _)| *k).collect();
        seen.sort_unstable();
        assert_eq!(seen, keys, "each defect exactly once");
        for (k, p) in &out {
            match (k % 10, p) {
                (0, None) => {}
                (d, Some(p)) if d % 2 == 0 => assert_eq!(m.classes[p.class], "Dark", "{k}"),
                (_, Some(p)) => assert_eq!(m.classes[p.class], "Bright", "{k}"),
                _ => panic!("defect {k}: {p:?}"),
            }
        }
        assert!(opened.load(Ordering::Relaxed) <= READER_LEVELS[READER_LEVELS.len() - 1], "one state per reader, not per defect");
        // one thread reading then running the model would take 0.6 s
        assert!(t.secs < 0.45, "{} s", t.secs);
        // the old entry point gives the same answers
        let old = batches(&m, &keys, &AtomicUsize::new(0), &cancel, &rp, |k| if k % 10 == 0 { vec![] } else { gray(if k % 2 == 0 { 20 } else { 230 }) });
        let mut a: Vec<_> = out.iter().map(|(k, p)| (*k, p.map(|p| p.class))).collect();
        let mut b: Vec<_> = old.iter().map(|(k, p)| (*k, p.map(|p| p.class))).collect();
        a.sort_unstable();
        b.sort_unstable();
        assert_eq!(a, b);
    }

    /// Pure latency (a share with many files in flight at once): readers are added while the speed grows.
    #[test]
    fn readers_grow_when_latency_bound() {
        let m = tiny_model();
        let keys: Vec<usize> = (0..1500).collect();
        let rp: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        let (out, t) = batches_with(&m, &keys, &AtomicUsize::new(0), &AtomicBool::new(false), &rp, || (), |_, _| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            gray(20)
        });
        eprintln!("latency bound: {} defects in {:.2} s, {} readers", out.len(), t.secs, t.readers);
        assert_eq!(out.len(), 1500);
        assert!(t.readers > READER_LEVELS[0], "readers {}", t.readers);
    }

    /// A server that answers one file at a time: the speed does not grow with more readers, so no more are added
    /// than the one step that showed it.
    #[test]
    fn readers_stop_when_server_is_the_limit() {
        let m = tiny_model();
        let keys: Vec<usize> = (0..400).collect();
        let rp: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        let server = std::sync::Mutex::new(());
        let (out, t) = batches_with(&m, &keys, &AtomicUsize::new(0), &AtomicBool::new(false), &rp, || (), |_, _| {
            let _g = server.lock().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(3));
            gray(20)
        });
        eprintln!("server bound: {} defects in {:.2} s, {} readers", out.len(), t.secs, t.readers);
        assert_eq!(out.len(), 400);
        assert!(t.readers <= READER_LEVELS[1], "readers {}", t.readers);
    }

    #[test]
    fn batches_cancel_returns() {
        let m = tiny_model();
        let keys: Vec<usize> = (0..200).collect();
        let cancel = AtomicBool::new(true);
        let rp: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        let (out, _) = batches_with(&m, &keys, &AtomicUsize::new(0), &cancel, &rp, || (), |_, _| gray(20));
        assert!(out.is_empty());
        assert!(batches_with(&m, &[] as &[usize], &AtomicUsize::new(0), &AtomicBool::new(false), &rp, || (), |_, _| gray(20)).0.is_empty());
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
