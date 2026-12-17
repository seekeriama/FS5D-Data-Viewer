//! Mosaic view: images of every defect that passes the map filter, sorted by time.
//! Thumbnails are made by 2 background threads, only for the tiles on screen (newest request first).

use crate::aiui::{self, AiShow};
use crate::app::{App, ImgSet};
use crate::data::{Images, Period};
use crate::defectbin::{self, Gray};
use crate::map;
use crate::symbols;
use crate::util::{clock, fmt_int};
use eframe::egui::{self, Color32, RichText, Sense, Stroke, TextureHandle, Vec2};
use serde_json::json;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};

const THUMB_H: usize = 220;
const CACHE_ROWS: usize = 360;

enum Src {
    Row { p: Arc<Period>, images: Arc<Images>, roots: Vec<PathBuf> },
    File(PathBuf),
}

struct Req {
    src: Src,
    row: usize,
    gen: u64,
    stretch: bool,
}

pub enum Thumb {
    Pending,
    NoImage,
    Ready(Vec<TextureHandle>),
}

pub struct BinFileView {
    pub path: String,
    pub img: Option<ImgSet>,
    pub err: Option<String>,
    pub row: Option<usize>,
}

pub struct Mosaic {
    pub ch: usize,
    pub all: bool,
    pub size: f32,
    pub stretch: bool,
    pub only_view: bool,
    pub list: Vec<u32>,
    pub index: HashMap<u32, usize>,
    pub dirty: bool,
    /// AI filter of this tab only
    pub ai_show: AiShow,
    /// (AI suggestions generation, AI filter) the list was built with
    ai_key: Option<(u64, AiShow)>,
    pub cols: usize,
    /// full rows of tiles that fit in the grid's height (PageUp / PageDown step)
    page_rows: usize,
    thumbs: HashMap<usize, Thumb>,
    lru: VecDeque<usize>,
    queue: Arc<(Mutex<Vec<Req>>, Condvar)>,
    rx: crossbeam_channel::Receiver<(usize, u64, Option<Vec<Gray>>)>,
    gen: u64,
    pub scroll_to: Option<usize>,
    pub bin_file: Option<BinFileView>,
    pub bin_path: String,
}

impl Mosaic {
    pub fn new(repaint: Arc<dyn Fn() + Send + Sync>) -> Mosaic {
        let queue: Arc<(Mutex<Vec<Req>>, Condvar)> = Arc::new((Mutex::new(vec![]), Condvar::new()));
        let (tx, rx) = crossbeam_channel::unbounded();
        for _ in 0..2 {
            let q = queue.clone();
            let tx = tx.clone();
            let rp = repaint.clone();
            std::thread::spawn(move || loop {
                let req = {
                    let (m, cv) = &*q;
                    let mut g = m.lock().unwrap();
                    while g.is_empty() {
                        g = cv.wait(g).unwrap();
                    }
                    g.pop().unwrap()
                };
                let chans = match &req.src {
                    Src::Row { p, images, roots } => {
                        // wait while an image folder is still being indexed, else the tile would be marked "no image"
                        for r in roots {
                            images.ensure(r, rp.clone());
                        }
                        let t0 = std::time::Instant::now();
                        while images.building(roots) && t0.elapsed().as_secs() < 120 {
                            std::thread::sleep(std::time::Duration::from_millis(100));
                        }
                        crate::data::load_defect_images(p, images, roots, req.row, &rp).channels
                    }
                    Src::File(f) => crate::data::load_bin_file(f).map(|d| d.channels).unwrap_or_default(),
                };
                let imgs = crate::data::DefectImages { source: None, path: None, info: None, features: None, channels: chans, image_rows: vec![] };
                let out = if imgs.channels.is_empty() {
                    None
                } else {
                    Some(
                        imgs.channels
                            .iter()
                            .map(|g| {
                                let t = defectbin::thumb(g, THUMB_H);
                                if req.stretch {
                                    defectbin::stretch(&t)
                                } else {
                                    t
                                }
                            })
                            .collect(),
                    )
                };
                let _ = tx.send((req.row, req.gen, out));
                rp();
            });
        }
        Mosaic {
            ch: 0,
            all: false,
            size: 150.0,
            stretch: false,
            only_view: false,
            list: vec![],
            index: HashMap::new(),
            dirty: true,
            ai_show: AiShow::All,
            ai_key: None,
            cols: 1,
            page_rows: 1,
            thumbs: HashMap::new(),
            lru: VecDeque::new(),
            queue,
            rx,
            gen: 0,
            scroll_to: None,
            bin_file: None,
            bin_path: String::new(),
        }
    }

    /// Forget every thumbnail (new period, new image folders, contrast option changed).
    pub fn reset(&mut self) {
        self.gen += 1;
        self.thumbs.clear();
        self.lru.clear();
        self.queue.0.lock().unwrap().clear();
        self.dirty = true;
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        while let Ok((row, gen, out)) = self.rx.try_recv() {
            if gen != self.gen {
                continue;
            }
            let t = match out {
                None => Thumb::NoImage,
                Some(gs) => Thumb::Ready(
                    gs.iter()
                        .enumerate()
                        .map(|(k, g)| ctx.load_texture(format!("t{}_{}", row, k), egui::ColorImage::from_gray([g.w, g.h], &g.px), egui::TextureOptions::LINEAR))
                        .collect(),
                ),
            };
            self.thumbs.insert(row, t);
            self.lru.push_back(row);
        }
        while self.lru.len() > CACHE_ROWS {
            if let Some(r) = self.lru.pop_front() {
                if !self.lru.contains(&r) {
                    self.thumbs.remove(&r);
                }
            }
        }
    }

    /// Ask for the rows on screen; requests for rows that left the screen are dropped.
    pub fn want(&mut self, app_p: &Arc<Period>, images: &Arc<Images>, roots: &[PathBuf], rows: &[usize]) {
        let (m, cv) = &*self.queue;
        let mut q = m.lock().unwrap();
        for r in q.drain(..) {
            if matches!(self.thumbs.get(&r.row), Some(Thumb::Pending)) {
                self.thumbs.remove(&r.row);
            }
        }
        for &row in rows.iter().rev() {
            if self.thumbs.contains_key(&row) {
                continue;
            }
            self.thumbs.insert(row, Thumb::Pending);
            q.push(Req { src: Src::Row { p: app_p.clone(), images: images.clone(), roots: roots.to_vec() }, row, gen: self.gen, stretch: self.stretch });
        }
        cv.notify_all();
    }

    /// Same as `want`, for thumbnails read from .bin files (key -> path; None = no image file).
    pub fn want_files(&mut self, items: &[(usize, Option<PathBuf>)]) {
        let (m, cv) = &*self.queue;
        let mut q = m.lock().unwrap();
        for r in q.drain(..) {
            if matches!(self.thumbs.get(&r.row), Some(Thumb::Pending)) {
                self.thumbs.remove(&r.row);
            }
        }
        for (key, path) in items.iter().rev() {
            if self.thumbs.contains_key(key) {
                continue;
            }
            match path {
                None => {
                    self.thumbs.insert(*key, Thumb::NoImage);
                }
                Some(f) => {
                    self.thumbs.insert(*key, Thumb::Pending);
                    q.push(Req { src: Src::File(f.clone()), row: *key, gen: self.gen, stretch: self.stretch });
                }
            }
        }
        cv.notify_all();
    }

    /// Forget one thumbnail (its file changed).
    pub fn forget(&mut self, key: usize) {
        self.thumbs.remove(&key);
    }

    /// Paint the thumbnail of `key` (one channel or all) into `img_r`.
    pub fn draw_thumb(&self, p: &egui::Painter, img_r: egui::Rect, key: usize, no_image: &str) {
        p.rect_filled(img_r, 0.0, Color32::BLACK);
        match self.thumbs.get(&key) {
            Some(Thumb::Ready(tex)) => {
                let chs: Vec<usize> = if self.all { (0..tex.len()).collect() } else { vec![self.ch] };
                let cw = img_r.width() / chs.len() as f32;
                for (j, &ch) in chs.iter().enumerate() {
                    let cell = egui::Rect::from_min_size(img_r.min + Vec2::new(j as f32 * cw, 0.0), Vec2::new(cw - if chs.len() > 1 { 2.0 } else { 0.0 }, img_r.height()));
                    match tex.get(ch) {
                        Some(t) => {
                            let sz = t.size_vec2();
                            let s = (cell.width() / sz.x).min(cell.height() / sz.y);
                            let r2 = egui::Rect::from_center_size(cell.center(), sz * s);
                            p.image(t.id(), r2, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                        }
                        None => {
                            p.text(cell.center(), egui::Align2::CENTER_CENTER, "–", egui::FontId::proportional(11.0), Color32::GRAY);
                        }
                    }
                }
            }
            Some(Thumb::NoImage) => {
                p.text(img_r.center(), egui::Align2::CENTER_CENTER, no_image, egui::FontId::proportional(11.0), Color32::GRAY);
            }
            _ => {
                p.text(img_r.center(), egui::Align2::CENTER_CENTER, "…", egui::FontId::proportional(14.0), Color32::GRAY);
            }
        }
    }
}

fn build_list(app: &mut App) {
    let d = app.d.clone().unwrap();
    let v = app.m.view;
    let mut list = vec![];
    for &i in &d.order_time {
        let iu = i as usize;
        if !app.f.mask[iu] {
            continue;
        }
        if app.mos.only_view {
            let y = app.y_of(iu);
            let x = d.cw[iu] as f64;
            if y < v.y0 || y > v.y1 || x < v.x0 || x > v.x1 {
                continue;
            }
        }
        if app.mos.ai_show != AiShow::All && !app.ai.pass(&app.mos.ai_show, app.ai.rows.get(&iu), app.ai.rows_err.contains(&iu), None) {
            continue;
        }
        list.push(i);
    }
    app.mos.ai_key = Some((app.ai.gen, app.mos.ai_show.clone()));
    app.mos.index = list.iter().enumerate().map(|(k, &i)| (i, k)).collect();
    app.mos.list = list;
    app.mos.dirty = false;
}

pub fn ui(app: &mut App, ctx: &egui::Context, ui: &mut egui::Ui) {
    aiui::open_last(app);
    aiui::sync_period(app);
    if app.mos.dirty || app.mos.ai_key != Some((app.ai.gen, app.mos.ai_show.clone())) {
        build_list(app);
    }
    if app.ai.run.is_some() || app.ai.loading {
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }
    egui::SidePanel::left("filters").resizable(true).default_width(250.0).min_width(200.0).max_width(340.0).show_inside(ui, |ui| map::filter_panel(app, ui));
    let w = map::panel_width(app, "mdetail_w", 420.0);
    let r = egui::SidePanel::right("mdetail").resizable(true).default_width(w).min_width(280.0).max_width(900.0).show_inside(ui, |ui| map::detail_panel(app, ctx, ui, true));
    map::remember_width(app, ui, "mdetail_w", r.response.rect.width());
    egui::CentralPanel::default().frame(egui::Frame::new().inner_margin(4.0)).show_inside(ui, |ui| grid(app, ctx, ui));
    keys(app, ctx);
}

fn keys(app: &mut App, ctx: &egui::Context) {
    if ctx.wants_keyboard_input() || app.mos.list.is_empty() || app.dw.is_some() {
        return;
    }
    let cols = app.mos.cols as isize;
    let page = cols * app.mos.page_rows as isize;
    let all = app.mos.list.len() as isize;
    let d = ctx.input(|i| {
        if i.key_pressed(egui::Key::PageDown) {
            page
        } else if i.key_pressed(egui::Key::PageUp) {
            -page
        } else if i.key_pressed(egui::Key::End) {
            all
        } else if i.key_pressed(egui::Key::Home) {
            -all
        } else if i.key_pressed(egui::Key::ArrowRight) {
            1
        } else if i.key_pressed(egui::Key::ArrowLeft) {
            -1
        } else if i.key_pressed(egui::Key::ArrowDown) {
            cols
        } else if i.key_pressed(egui::Key::ArrowUp) {
            -cols
        } else {
            0
        }
    });
    if d == 0 {
        return;
    }
    let k = app.detail.row.and_then(|r| app.mos.index.get(&(r as u32)).copied());
    let nk = match k {
        None => 0,
        Some(k) => (k as isize + d).clamp(0, app.mos.list.len() as isize - 1) as usize,
    };
    let i = app.mos.list[nk] as usize;
    map::select_defect(app, i, true);
}

/// AI suggestion bar: model, run (selected tiles or the whole list), filter, progress. No admin login needed.
fn ai_bar(app: &mut App, ui: &mut egui::Ui) {
    let busy = app.ai.loading || app.ai.run.is_some();
    ui.horizontal_wrapped(|ui| {
        ui.strong("AI");
        if ui
            .add_enabled(!busy, egui::Button::new("Model…"))
            .on_hover_text(app.tr("Chọn thư mục model đã huấn luyện (defect_model.onnx + model.json)", "Choose a model folder made by the training (defect_model.onnx + model.json)"))
            .clicked()
        {
            aiui::pick(app);
        }
        if app.ai.loading {
            ui.spinner();
            ui.label(app.tr("Đang nạp model…", "Loading the model…"));
        } else if let Some(m) = &app.ai.model {
            ui.label(RichText::new(format!("{} · {}", m.name, m.device)).monospace().small()).on_hover_text(format!("{}\n{}", m.summary(), m.dir.display()));
        } else {
            ui.label(RichText::new(app.tr("Chưa nạp model AI", "No AI model loaded")).weak());
        }
        if app.ai.model.is_some() {
            let sel: Vec<usize> = {
                let mut v: Vec<usize> = app.msel.iter().copied().filter(|r| app.mos.index.contains_key(&(*r as u32))).collect();
                v.sort_by_key(|r| app.mos.index.get(&(*r as u32)).copied().unwrap_or(0));
                v
            };
            let n = if app.msel.is_empty() { app.mos.list.len() } else { sel.len() };
            let what = if app.msel.is_empty() { format!("{} {}", n, app.tr("trong lưới", "in the grid")) } else { format!("{} {}", n, app.tr("đang chọn", "selected")) };
            let tip = format!("{} {}{}", app.tr("Chạy model AI trên", "Run the AI model on the"), what, app.tr(" lỗi (chỉ những lỗi AI chưa xem)", " defects (only those it has not looked at yet)"));
            if ui.add_enabled(!busy && n > 0, egui::Button::new(app.tr("AI gợi ý", "AI suggest"))).on_hover_text(tip).clicked() {
                let keys: Vec<usize> = if app.msel.is_empty() { app.mos.list.iter().map(|&r| r as usize).collect() } else { sel };
                aiui::run_rows(app, keys);
            }
            if let Some((_, _, c)) = &app.ai.run {
                if ui.button(app.tr("Hủy", "Cancel")).clicked() {
                    c.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
            ui.label(app.tr("Lọc AI:", "AI filter:"));
            let vi = app.vi;
            let txt = |s: &AiShow| match s {
                AiShow::All => crate::app::tr(vi, "Tất cả", "All").to_string(),
                AiShow::Suggested => crate::app::tr(vi, "Chắc chắn (trên ngưỡng)", "Suggested (above threshold)").to_string(),
                AiShow::Uncertain => crate::app::tr(vi, "Chưa chắc", "Uncertain").to_string(),
                AiShow::UncertainType(t) => format!("{} {}", crate::app::tr(vi, "Chưa chắc", "Uncertain"), t),
                AiShow::NotRun => crate::app::tr(vi, "Chưa chạy", "Not run yet").to_string(),
                AiShow::Failed => crate::app::tr(vi, "Không có ảnh dùng được", "No usable image").to_string(),
                AiShow::Type(t) => format!("{} {}", crate::app::tr(vi, "Gợi ý", "Suggests"), t),
                AiShow::Disagree => String::new(),
            };
            let classes = app.ai.model.as_ref().map(|m| m.classes.clone()).unwrap_or_default();
            let mut a = app.mos.ai_show.clone();
            egui::ComboBox::from_id_salt("maishow").selected_text(txt(&a)).width(190.0).height(500.0).show_ui(ui, |ui| {
                for o in [AiShow::All, AiShow::Suggested, AiShow::Uncertain, AiShow::NotRun, AiShow::Failed] {
                    let t = txt(&o);
                    ui.selectable_value(&mut a, o, t);
                }
                ui.separator();
                for c in &classes {
                    let o = AiShow::Type(c.clone());
                    let t = txt(&o);
                    ui.selectable_value(&mut a, o, t);
                }
                ui.separator();
                for c in &classes {
                    let o = AiShow::UncertainType(c.clone());
                    let t = txt(&o);
                    ui.selectable_value(&mut a, o, t);
                }
            });
            if a != app.mos.ai_show {
                app.mos.ai_show = a;
            }
        }
    });
    if !app.ai.err.is_empty() {
        ui.colored_label(crate::app::WARN_C, RichText::new(&app.ai.err).small());
    }
    if let Some((p, n, _)) = &app.ai.run {
        let k = p.load(std::sync::atomic::Ordering::Relaxed);
        ui.add(egui::ProgressBar::new(k as f32 / (*n).max(1) as f32).text(format!("AI: {} / {}", k, n)));
    } else if !app.ai.status.is_empty() {
        ui.label(RichText::new(&app.ai.status).small().weak());
    }
}

fn grid(app: &mut App, ctx: &egui::Context, ui: &mut egui::Ui) {
    let vi = app.vi;
    ui.horizontal_wrapped(|ui| {
        ui.strong(app.tr("Danh sách ảnh (Mosaic)", "Mosaic view"));
        map::sel_bar(app, ui);
        if ui.small_button(app.tr("Chọn hết lưới", "Select all")).on_hover_text(app.tr("Chọn tất cả lỗi trong lưới (theo bộ lọc)", "Select every defect in the grid (current filter)")).clicked() {
            for &i in &app.mos.list {
                app.msel.insert(i as usize);
            }
        }
        ui.label(RichText::new(format!("{} {} · {}", fmt_int(app.mos.list.len() as i64, vi), app.tr("lỗi", "defects"), app.tr("sắp theo thời gian", "sorted by time"))).weak());
    });
    ui.horizontal_wrapped(|ui| {
        ui.label(app.tr("Kênh:", "Channel:"));
        for k in 0..6 {
            let lab = app.ch_label(k);
            if ui.selectable_label(!app.mos.all && app.mos.ch == k, lab).clicked() {
                app.mos.all = false;
                app.mos.ch = k;
            }
        }
        if ui.selectable_label(app.mos.all, app.tr("Cả 6", "All 6")).on_hover_text(app.tr("Hiện cả 6 kênh trong mỗi ô", "Show all 6 channels in each tile")).clicked() {
            app.mos.all = true;
        }
        ui.separator();
        ui.label(app.tr("Cỡ ô", "Tile size"));
        ui.add(egui::Slider::new(&mut app.mos.size, 70.0..=320.0).step_by(10.0).show_value(false));
        if ui.checkbox(&mut app.mos.stretch, crate::app::tr(app.vi, "Tăng tương phản", "Boost contrast")).changed() {
            app.mos.reset();
        }
        if ui
            .checkbox(&mut app.mos.only_view, crate::app::tr(app.vi, "Chỉ vùng xem bản đồ", "Only the map view"))
            .on_hover_text(crate::app::tr(app.vi, "Chỉ hiện các lỗi đang nằm trong vùng xem của Bản đồ lỗi", "Only defects inside the current Defect map view"))
            .changed()
        {
            app.mos.dirty = true;
            build_list(app);
        }
    });
    ai_bar(app, ui);
    let roots = app.image_roots();
    if roots.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(crate::app::WARN_C, app.tr("Chưa khai báo thư mục ảnh lỗi nên chưa hiện được ảnh.", "No defect image folder set yet, so no images can be shown."));
            if ui.link(app.tr("Cài đặt", "Settings")).clicked() {
                app.tab = crate::app::Tab::Settings;
            }
        });
    } else if app.images.building(&roots) {
        ui.label(RichText::new(app.tr("Đang quét tên file trong thư mục ảnh… ảnh sẽ hiện dần.", "Scanning file names in the image folders… images appear as they are found.")).weak());
    }
    ui.separator();
    let Some(d) = app.d.clone() else { return };
    let gap = 8.0;
    let h_img = app.mos.size;
    let tile_w = if app.mos.all { (h_img * 2.3).round() } else { (h_img * 0.62).round() + 20.0 };
    let tile_h = h_img + 22.0;
    let cols = ((ui.available_width() - gap) / (tile_w + gap)).floor().max(1.0) as usize;
    app.mos.cols = cols;
    app.mos.page_rows = ((ui.available_height() + gap) / (tile_h + gap)).floor().max(1.0) as usize;
    let n = app.mos.list.len();
    let nrows = n.div_ceil(cols);
    let mut sa = egui::ScrollArea::vertical().auto_shrink([false, false]);
    if let Some(i) = app.mos.scroll_to.take() {
        if let Some(&k) = app.mos.index.get(&(i as u32)) {
            let y = (k / cols) as f32 * (tile_h + gap);
            sa = sa.vertical_scroll_offset((y - ui.available_height() / 2.0 + tile_h / 2.0).max(0.0));
        }
    }
    let mut clicked: Option<(usize, egui::Modifiers)> = None;
    let mut dbl: Option<usize> = None;
    let mut want: Vec<usize> = vec![];
    let sel = app.detail.row;
    sa.show_rows(ui, tile_h + gap, nrows, |ui, range| {
        for r in range {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for c in 0..cols {
                    let k = r * cols + c;
                    if k >= n {
                        break;
                    }
                    let i = app.mos.list[k] as usize;
                    want.push(i);
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(tile_w, tile_h), Sense::click());
                    let p = ui.painter_at(rect);
                    p.rect_filled(rect, 4.0, ui.visuals().faint_bg_color);
                    let img_r = egui::Rect::from_min_size(rect.min + Vec2::new(4.0, 4.0), Vec2::new(tile_w - 8.0, h_img - 4.0));
                    app.mos.draw_thumb(&p, img_r, i, app.tr("Không có ảnh", "No image"));
                    if let Some(a) = app.ai.rows.get(&i).copied().filter(|_| app.ai.model.is_some()) {
                        aiui::draw_badge(&p, img_r, &a, &app.ai.type_of(&a));
                    }
                    // caption
                    let cap_y = rect.bottom() - 11.0;
                    let mut mesh = egui::epaint::Mesh::default();
                    symbols::draw(&mut mesh, &app.type_symbol(d.ty[i] as usize), egui::pos2(rect.left() + 10.0, cap_y), 4.5, app.class_color(d.cls[i]));
                    p.add(mesh);
                    let f = egui::FontId::proportional(11.0);
                    let tc = ui.visuals().text_color();
                    let idtxt = if app.m.plate_id && app.k.is_some() {
                        app.k.as_ref().and_then(|k| k.plate.get(i)).and_then(|&c| crate::plate::label(c)).unwrap_or_else(|| "—".to_string())
                    } else {
                        d.id[i].to_string()
                    };
                    let g = p.layout_no_wrap(format!("{}  {}", idtxt, d.types[d.ty[i] as usize]), f.clone(), tc);
                    let tm = clock(d.t0 + d.t[i] as f64, true);
                    let gt = p.layout_no_wrap(tm, f, ui.visuals().weak_text_color());
                    let tx = rect.left() + 18.0;
                    let maxw = rect.width() - 24.0 - gt.size().x;
                    p.with_clip_rect(egui::Rect::from_min_size(egui::pos2(tx, rect.top()), Vec2::new(maxw.max(10.0), rect.height())))
                        .galley(egui::pos2(tx, cap_y - g.size().y / 2.0), g, tc);
                    p.galley(egui::pos2(rect.right() - 4.0 - gt.size().x, cap_y - gt.size().y / 2.0), gt, tc);
                    if sel == Some(i) {
                        p.rect_stroke(rect, 4.0, Stroke::new(2.5, Color32::from_rgb(57, 135, 229)), egui::StrokeKind::Inside);
                    } else if app.msel.contains(&i) {
                        p.rect_stroke(rect, 4.0, Stroke::new(2.0, Color32::from_rgb(0xf0, 0xdc, 0x00)), egui::StrokeKind::Inside);
                    }
                    if resp.double_clicked() {
                        dbl = Some(i);
                    } else if resp.clicked() {
                        clicked = Some((i, ui.input(|x| x.modifiers)));
                    }
                }
            });
        }
    });
    if let Some(p) = app.period.clone() {
        let images = app.images.clone();
        app.mos.want(&p, &images, &roots, &want);
    }
    if let Some((i, mods)) = clicked {
        let list = app.mos.list.clone();
        map::click_defect(app, i, mods, &list, true);
        app.mos.scroll_to = None;
    }
    if let Some(i) = dbl {
        // all channels, features, record + library target type
        if app.full_admin {
            crate::libtab::open_last(app);
            crate::libtab::refresh_row_map(app);
        }
        let items: Vec<crate::defwin::Item> = app.mos.list.iter().map(|&r| crate::defwin::Item::Row(r as usize)).collect();
        let pos = app.mos.index.get(&(i as u32)).copied().unwrap_or(0);
        crate::defwin::open(app, items, pos, false);
    }
    let _ = ctx;
}

/// Open a stand-alone .bin file (Settings → "View one .bin file").
pub fn open_bin_file(app: &mut App, path: String) {
    app.tab = crate::app::Tab::Mosaic;
    app.mos.bin_file = Some(BinFileView { path: path.clone(), img: None, err: None, row: None });
    let p = app.period.clone();
    app.spawn(
        move || {
            let r = crate::data::load_bin_file(std::path::Path::new(&path));
            let row = match (&r, &p) {
                (Ok(d), Some(p)) => {
                    let g = d
                        .info
                        .as_ref()
                        .and_then(|i| i.defect_uuid.clone())
                        .or_else(|| crate::util::find_guid(std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default().as_str()).map(|s| s.to_string()));
                    g.and_then(|g| p.row_by_uuid(&g))
                }
                _ => None,
            };
            (r, row)
        },
        |app, ctx, (r, row)| {
            let Some(bf) = &mut app.mos.bin_file else { return };
            match r {
                Ok(d) => {
                    bf.img = Some(map::make_imgset(ctx, row, d, app.mos.stretch));
                    bf.row = row;
                }
                Err(e) => bf.err = Some(e),
            }
            if let Some(r) = row {
                // select it on the map too, keep the file shown here
                let keep = app.mos.bin_file.take();
                map::select_defect(app, r, true);
                app.mos.bin_file = keep;
            }
        },
    );
}

pub fn bin_file_detail(app: &mut App, ctx: &egui::Context, ui: &mut egui::Ui) {
    let Some(mut bf) = app.mos.bin_file.take() else { return };
    let mut close = false;
    egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("binf").show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(app.tr("File .bin", ".bin file")).strong());
            if ui.small_button("✖").clicked() {
                close = true;
            }
        });
        ui.label(RichText::new(&bf.path).monospace().small());
        if let Some(e) = &bf.err {
            ui.colored_label(map::ERR, e);
            return;
        }
        let Some(img) = &mut bf.img else {
            ui.label(RichText::new(app.tr("Đang đọc file…", "Reading the file…")).weak());
            return;
        };
        map::refresh_imgset(ctx, img, app.mos.stretch);
        if bf.row.is_none() {
            ui.label(RichText::new(app.tr("Lỗi này không có trong period đang mở", "This defect is not in the open period")).weak());
        }
        let w = (ui.available_width() - 16.0) / 3.0;
        egui::Grid::new("bingrid").num_columns(3).spacing([8.0, 8.0]).show(ui, |ui| {
            for (k, t) in img.tex.iter().enumerate() {
                ui.vertical(|ui| {
                    let sz = t.size_vec2();
                    ui.add(egui::Image::new((t.id(), Vec2::new(w, (w * sz.y / sz.x.max(1.0)).min(w * 1.6)))).bg_fill(Color32::BLACK));
                    ui.label(RichText::new(app.ch_label(k)).small().weak());
                });
                if (k + 1) % 3 == 0 {
                    ui.end_row();
                }
            }
        });
        if let Some(inf) = &img.info {
            let rows: Vec<(String, String)> = inf.rows().into_iter().map(|(k, v)| (k.to_string(), v)).collect();
            map::kv_grid(ui, "binkv", &rows);
        }
        if let Some(fb) = img.features.clone() {
            egui::CollapsingHeader::new(app.tr("Đặc trưng (features)", "Features")).id_salt("binfeat").show(ui, |ui| {
                let mut b = fb.clone();
                if b.name.is_empty() {
                    b.name = "(file .bin)".into();
                }
                crate::features::show_blocks(app, ui, &[b], &[]);
            });
        }
    });
    if !close {
        app.mos.bin_file = Some(bf);
    }
    let _ = json!(null);
}
