//! Statistics tab: KPIs, defects over time (count or density per N m²) with a table like the ISRA statistics,
//! distribution across the ribbon (CW), Type × Class matrix. Everything follows the map filter.

use crate::app::App;
use crate::area::{self, Curve};
use crate::settings::Settings;
use crate::util::{clock, date_dmy, fmt_int, fmt_num};
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use egui_extras::{Column, TableBuilder};
use serde_json::json;
use std::collections::BTreeMap;

/// Interval choices in seconds; 0 = the whole period in one interval.
const BINS: [(u32, &str, &str); 7] = [
    (600, "10 phút", "10 min"),
    (1800, "30 phút", "30 min"),
    (3600, "1 giờ", "1 hour"),
    (7200, "2 giờ", "2 hours"),
    (14400, "4 giờ", "4 hours"),
    (28800, "8 giờ", "8 hours"),
    (0, "Cả period", "Whole period"),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Group {
    Type,
    Class,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// number of defects
    Count,
    /// defects per `per_m2` m² of inspected glass
    Density,
}

pub struct StatsState {
    pub bin: u32,
    pub group: Group,
    pub mode: Mode,
    pub per_m2: f64,
    pub prec: usize,
    /// heat map inside the real plates: lane shown (0 = all)
    pub heat_lane: u8,
    cache: Option<(u64, u32, Group, Computed)>,
}
impl Default for StatsState {
    fn default() -> Self {
        StatsState { bin: 3600, group: Group::Type, mode: Mode::Count, per_m2: 10.0, prec: 2, heat_lane: 0, cache: None }
    }
}

impl StatsState {
    pub fn load(st: &Settings) -> StatsState {
        let mut s = StatsState::default();
        if let Some(b) = st.get("stats_bin").and_then(|v| v.as_u64()) {
            if BINS.iter().any(|x| x.0 as u64 == b) {
                s.bin = b as u32;
            }
        }
        if st.str("stats_group").as_deref() == Some("class") {
            s.group = Group::Class;
        }
        if st.str("stats_mode").as_deref() == Some("density") {
            s.mode = Mode::Density;
        }
        if let Some(v) = st.get("stats_per_m2").and_then(|v| v.as_f64()).filter(|v| v.is_finite() && *v > 0.0) {
            s.per_m2 = v;
        }
        if let Some(v) = st.get("stats_prec").and_then(|v| v.as_u64()) {
            s.prec = (v as usize).min(6);
        }
        s
    }

    fn save(&self, st: &mut Settings) {
        st.set("stats_bin", json!(self.bin));
        st.set("stats_group", json!(if self.group == Group::Class { "class" } else { "type" }));
        st.set("stats_mode", json!(if self.mode == Mode::Density { "density" } else { "count" }));
        st.set("stats_per_m2", json!(self.per_m2));
        st.set("stats_prec", json!(self.prec));
    }

    /// New period: drop the computed numbers, keep the user's choices.
    pub fn reset(&mut self) {
        self.cache = None;
    }
}

#[derive(Clone)]
struct Computed {
    series: Vec<(String, Color32)>,
    trend: Vec<Vec<u32>>,
    /// per interval: (start, end) seconds from t0 after the time filter, ribbon length m, inspected area m²
    span: Vec<(f64, f64)>,
    len: Vec<f64>,
    area: Vec<f64>,
    cwh: Vec<Vec<u32>>,
    x0: f64,
    mat: Vec<BTreeMap<u8, u32>>,
    tot: usize,
    big: usize,
    tot_len: f64,
    tot_area: f64,
    /// why the area could not be computed (empty = area is fine)
    area_note: String,
    /// the area uses the chosen plates' width instead of the net ribbon width
    lane_area: bool,
    /// filtered defects on a real plate: (lane, Cross ERS / width, Down / length), fractions 0..1
    inplate: Vec<(u8, f32, f32)>,
}

/// Time (s from t0) -> DW (m) of the ribbon: from webposition, or from the defects when it has no times.
pub fn ribbon_curve(app: &App) -> Curve {
    let d = app.d.as_ref().unwrap();
    let c = app.k.as_ref().map(|k| Curve::new(k.edges.iter().filter_map(|e| e.t.map(|t| (t as f64, e.dw as f64))))).filter(|c| !c.is_empty());
    match c {
        Some(c) => c,
        None => {
            // no times in webposition: use the defects (time, DW), thinned out
            let step = (d.order_time.len() / 20000).max(1);
            Curve::new(d.order_time.iter().step_by(step).map(|&i| (d.t[i as usize] as f64, d.dw[i as usize] as f64)))
        }
    }
}

/// DW range (m) covered by the time filter (the whole period without one).
pub fn filtered_dw_range(app: &App) -> (f64, f64) {
    let d = app.d.as_ref().unwrap();
    let c = ribbon_curve(app);
    let span = d.tmax as f64 + 1.0;
    let lo = app.f.trange.0.unwrap_or(0.0).max(0.0);
    let hi = app.f.trange.1.unwrap_or(span).min(span);
    if c.is_empty() {
        return (0.0, d.ymax as f64);
    }
    (c.dw_at(lo), c.dw_at(hi))
}

/// Width step function (dw m, width m) for the area: net ribbon width, or the chosen plates when a plate filter is on.
fn width_rows(app: &App) -> (Vec<(f64, f64)>, bool) {
    let Some(k) = &app.k else { return (vec![], false) };
    let lane_all = app.f.lane_on.values().all(|&x| x);
    if !lane_all {
        let on = |l: u8| app.f.lane_on.get(&l).copied().unwrap_or(false);
        let rows = k
            .len
            .iter()
            .map(|r| {
                let mut p: Vec<f32> = r.left.into_iter().collect();
                p.extend(r.inner.iter().copied());
                p.extend(r.right);
                (r.dw as f64, area::lanes_width(&crate::plate::lanes(&p), &on))
            })
            .collect();
        return (rows, true);
    }
    let rows = k
        .edges
        .iter()
        .map(|e| {
            let net = ((e.e[3] - e.e[2]).abs() as f64) / 1000.0;
            let gross = ((e.e[1] - e.e[0]).abs() as f64) / 1000.0;
            (e.dw as f64, if net > 0.0 { net } else { gross })
        })
        .collect();
    (rows, false)
}

fn compute(app: &App) -> Computed {
    let d = app.d.as_ref().unwrap();
    let mut series: Vec<(String, Color32)> = vec![];
    // series index of each type (by type) or class (by class)
    let mut sidx_t = vec![usize::MAX; d.types.len()];
    let mut sidx_c = [usize::MAX; 256];
    match app.stats.group {
        Group::Type => {
            // every type its own series (no "Other"), most frequent first; the 7 map colours, then extra colours
            let mut extra = 0usize;
            for &t in &app.f.type_rank {
                sidx_t[t] = series.len();
                let c = if app.f.type_slot[t] >= 0 || app.f.hilite.contains(&t) {
                    app.type_color(t)
                } else {
                    extra += 1;
                    extra_color(extra)
                };
                series.push((d.types[t].clone(), c));
            }
        }
        Group::Class => {
            for &k in &app.f.classes {
                sidx_c[k as usize] = series.len();
                series.push((format!("Cl {}", k), app.class_color(k)));
            }
        }
    }
    let span_all = d.tmax as f64 + 1.0;
    let bin = if app.stats.bin == 0 { span_all } else { app.stats.bin as f64 };
    // intervals start on whole clock times (12:00, 13:00…) like the ISRA statistics; base <= 0 = first start
    let base = if app.stats.bin == 0 { 0.0 } else { (d.t0 / bin).floor() * bin - d.t0 };
    let nb = ((span_all - base) / bin).ceil().max(1.0) as usize;
    let mut trend = vec![vec![0u32; series.len()]; nb];
    let x0 = app.m.xr.0;
    let ncw = ((app.m.xr.1 - x0) / 100.0).ceil().max(1.0) as usize;
    let mut cwh = vec![vec![0u32; series.len()]; ncw];
    let mut mat = vec![BTreeMap::new(); d.types.len()];
    let (mut tot, mut big) = (0, 0);
    for i in 0..d.n {
        if !app.f.mask[i] {
            continue;
        }
        tot += 1;
        let t = d.ty[i] as usize;
        let s = match app.stats.group {
            Group::Type => sidx_t[t],
            Group::Class => sidx_c[d.cls[i] as usize],
        };
        *mat[t].entry(d.cls[i]).or_insert(0) += 1;
        if d.cls[i] >= 5 {
            big += 1;
        }
        if s == usize::MAX {
            continue;
        }
        trend[(((d.t[i] as f64 - base) / bin).max(0.0) as usize).min(nb - 1)][s] += 1;
        let k = ((d.cw[i] as f64 - x0) / 100.0).floor();
        if k >= 0.0 && (k as usize) < ncw {
            cwh[k as usize][s] += 1;
        }
    }

    // ---- inspected length and area per interval
    let mut area_note = String::new();
    let curve = ribbon_curve(app);
    let (rows, lane_area) = width_rows(app);
    if rows.is_empty() {
        area_note = if lane_area {
            app.tr("Không có dữ liệu dao cắt dọc (webposition) để tính diện tích tấm.", "No length-knife data (webposition) to compute the plate area.").into()
        } else {
            app.tr("Không có dữ liệu mép băng (webposition) để tính diện tích.", "No ribbon edge data (webposition) to compute the area.").into()
        };
    }
    let lo = app.f.trange.0.unwrap_or(f64::NEG_INFINITY).max(0.0);
    let hi = app.f.trange.1.unwrap_or(f64::INFINITY).min(span_all);
    let mut span = Vec::with_capacity(nb);
    let mut len = Vec::with_capacity(nb);
    let mut ar = Vec::with_capacity(nb);
    for k in 0..nb {
        let a = (base + k as f64 * bin).max(0.0).max(lo);
        let b = (base + (k + 1) as f64 * bin).min(span_all).min(hi);
        if b > a {
            let (y0, y1) = (curve.dw_at(a), curve.dw_at(b));
            len.push((y1 - y0).max(0.0));
            ar.push(area::area(&rows, y0, y1));
        } else {
            len.push(0.0);
            ar.push(0.0);
        }
        span.push((a, b.max(a)));
    }
    // only the intervals inside the time filter
    let inside: Vec<bool> = span.iter().map(|&(a, b)| b > a).collect();
    let keep_k = |v: Vec<f64>| v.into_iter().zip(&inside).filter(|x| *x.1).map(|x| x.0).collect::<Vec<f64>>();
    let len = keep_k(len);
    let ar = keep_k(ar);
    let trend: Vec<Vec<u32>> = trend.into_iter().zip(&inside).filter(|x| *x.1).map(|x| x.0).collect();
    let span: Vec<(f64, f64)> = span.into_iter().zip(&inside).filter(|x| *x.1).map(|x| x.0).collect();
    let tot_len: f64 = len.iter().sum();
    let tot_area: f64 = ar.iter().sum();
    if area_note.is_empty() && tot_area <= 0.0 && lane_area {
        area_note = app.tr("Các tấm đang chọn có diện tích = 0 (chỉ chọn \"Ngoài tấm\"?).", "The chosen plates have no area (only \"No plate\" chosen?).").into();
    }
    if area_note.is_empty() && tot_area <= 0.0 {
        area_note = app.tr("Diện tích kiểm tra = 0 (băng không chạy trong khoảng đã lọc?).", "Inspected area = 0 (ribbon not moving in the filtered time?).").into();
    }

    // drop series with nothing in the current filter
    let keep: Vec<usize> = (0..series.len()).filter(|&s| trend.iter().any(|b| b[s] > 0)).collect();
    let pick = |v: Vec<Vec<u32>>| v.into_iter().map(|b| keep.iter().map(|&s| b[s]).collect()).collect::<Vec<Vec<u32>>>();
    let trend = pick(trend);
    let cwh = pick(cwh);
    let series = keep.iter().map(|&s| series[s].clone()).collect();
    // position inside the real plates (from the knives); lengths 2016 / 2018 / 1202 together as fractions
    let mut inplate = vec![];
    if let Some(k) = &app.k {
        if k.plate.iter().any(|&c| c != 0) {
            let g = k.geometry();
            for i in 0..d.n {
                if !app.f.mask[i] || k.plate.get(i).copied().unwrap_or(0) == 0 {
                    continue;
                }
                if let Some(p) = g.pos(d.cw[i], d.dw[i]) {
                    if p.width > 0.0 && p.length > 0.0 {
                        inplate.push((p.lane, (p.cross_ers / p.width).clamp(0.0, 1.0), (p.down / p.length).clamp(0.0, 1.0)));
                    }
                }
            }
        }
    }
    Computed { series, trend, span, len, area: ar, cwh, x0, mat, tot, big, tot_len, tot_area, area_note, lane_area, inplate }
}

/// Heat map of where the filtered defects sit inside the real plates (all plates on top of each other).
/// X = Cross (ERS) as % of the plate width, drawn like the map (right edge of the plate on the right);
/// Y = Down as % of the plate length (all lengths together).
fn plate_heat(app: &mut App, ui: &mut egui::Ui, pts: &[(u8, f32, f32)]) {
    const NX: usize = 10;
    const NY: usize = 20;
    let vi = app.vi;
    let mut lanes: Vec<u8> = pts.iter().map(|p| p.0).collect();
    lanes.sort();
    lanes.dedup();
    if app.stats.heat_lane != 0 && !lanes.contains(&app.stats.heat_lane) {
        app.stats.heat_lane = 0;
    }
    ui.horizontal(|ui| {
        ui.strong(app.tr("Vị trí lỗi trong tấm kính (dao thật)", "Where defects sit inside the plates (real knives)"));
        let all = app.tr("Tất cả tấm", "All plates").to_string();
        let plate_s = app.tr("Tấm", "Plate").to_string();
        let cur = if app.stats.heat_lane == 0 { all.clone() } else { format!("{} {}", plate_s, app.stats.heat_lane) };
        egui::ComboBox::from_id_salt("st_heat_lane").selected_text(cur).show_ui(ui, |ui| {
            ui.selectable_value(&mut app.stats.heat_lane, 0, all);
            for &l in &lanes {
                ui.selectable_value(&mut app.stats.heat_lane, l, format!("{} {}", plate_s, l));
            }
        });
    });
    ui.label(
        RichText::new(app.tr(
            "Chồng tất cả tấm lên nhau. Ngang = Cross (ERS) theo % bề rộng tấm (mép phải tấm ở bên phải, như bản đồ); dọc = Down theo % chiều dài tấm (gộp 2016 / 2018 / 1202).",
            "All plates on top of each other. Across = Cross (ERS) as % of the plate width (plate's right edge on the right, as on the map); down = Down as % of the plate length (2016 / 2018 / 1202 together).",
        ))
        .weak()
        .small(),
    );
    let lane = app.stats.heat_lane;
    let mut g = [0u32; NX * NY];
    let mut n = 0u32;
    for &(l, fx, fy) in pts {
        if lane != 0 && l != lane {
            continue;
        }
        // ERS is measured from the right edge, so ERS 0 is the rightmost column
        let cx = NX - 1 - ((fx * NX as f32) as usize).min(NX - 1);
        let cy = ((fy * NY as f32) as usize).min(NY - 1);
        g[cy * NX + cx] += 1;
        n += 1;
    }
    let gmax = g.iter().copied().max().unwrap_or(0).max(1) as f32;
    let size = Vec2::new(300.0, 420.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(size.x + 84.0, size.y + 34.0), Sense::hover());
    let plot = Rect::from_min_size(Pos2::new(rect.left() + 72.0, rect.top() + 4.0), size);
    let p = ui.painter_at(rect);
    let tc = ui.visuals().weak_text_color();
    let f = egui::FontId::proportional(11.0);
    let (cw, ch) = (plot.width() / NX as f32, plot.height() / NY as f32);
    for y in 0..NY {
        for x in 0..NX {
            let v = g[y * NX + x];
            let a = v as f32 / gmax;
            let col = if v == 0 {
                Color32::from_gray(245)
            } else if a < 0.5 {
                let t = a * 2.0;
                Color32::from_rgb(255, (255.0 - 55.0 * t) as u8, (230.0 * (1.0 - t)) as u8)
            } else {
                let t = (a - 0.5) * 2.0;
                Color32::from_rgb((255.0 - 55.0 * t) as u8, (200.0 * (1.0 - t)) as u8, 0)
            };
            p.rect_filled(Rect::from_min_size(Pos2::new(plot.left() + x as f32 * cw, plot.top() + y as f32 * ch), Vec2::new(cw, ch)), 0.0, col);
        }
    }
    p.rect_stroke(plot, 0.0, Stroke::new(1.0_f32, Color32::from_gray(90)), egui::StrokeKind::Outside);
    p.text(Pos2::new(plot.right(), plot.bottom() + 4.0), egui::Align2::RIGHT_TOP, "ERS 0 %", f.clone(), tc);
    p.text(Pos2::new(plot.left(), plot.bottom() + 4.0), egui::Align2::LEFT_TOP, "100 %", f.clone(), tc);
    p.text(Pos2::new(plot.left() - 4.0, plot.top()), egui::Align2::RIGHT_TOP, "Down 0 %", f.clone(), tc);
    p.text(Pos2::new(plot.left() - 4.0, plot.bottom()), egui::Align2::RIGHT_BOTTOM, "100 %", f.clone(), tc);
    p.text(Pos2::new(plot.center().x, rect.bottom() - 2.0), egui::Align2::CENTER_BOTTOM, format!("{} {}", fmt_int(n as i64, vi), app.tr("lỗi", "defects")), f.clone(), tc);
    if let Some(hp) = resp.hover_pos().filter(|h| plot.contains(*h)) {
        let x = (((hp.x - plot.left()) / cw) as usize).min(NX - 1);
        let y = (((hp.y - plot.top()) / ch) as usize).min(NY - 1);
        let v = g[y * NX + x];
        let ers0 = (NX - 1 - x) * 100 / NX;
        resp.on_hover_text_at_pointer(format!(
            "Cross (ERS) {} … {} %\nDown {} … {} %\n{} {} ({} %)",
            ers0,
            ers0 + 100 / NX,
            y * 100 / NY,
            (y + 1) * 100 / NY,
            fmt_int(v as i64, vi),
            app.tr("lỗi", "defects"),
            fmt_num(if n > 0 { v as f64 / n as f64 * 100.0 } else { 0.0 }, 1, vi)
        ));
    }
}

/// Distinct colours for types beyond the 7 map colours (golden-angle hues).
fn extra_color(k: usize) -> Color32 {
    let h = ((k as f32 * 137.508 + 20.0) % 360.0) / 360.0;
    let v = if k % 2 == 0 { 0.80 } else { 0.95 };
    egui::ecolor::Hsva::new(h, 0.55, v, 1.0).into()
}

fn nice_step(range: f64, target: f64) -> f64 {
    let raw = (range / target).max(1e-12);
    let p = 10f64.powf(raw.log10().floor());
    let f = raw / p;
    (if f < 1.5 { 1.0 } else if f < 3.0 { 2.0 } else if f < 7.0 { 5.0 } else { 10.0 }) * p
}

/// Value shown for `n` defects on `area` m²: the count, or the density per `per` m² (None when the area is 0).
fn value(mode: Mode, n: f64, area: f64, per: f64) -> Option<f64> {
    match mode {
        Mode::Count => Some(n),
        Mode::Density if area > 1e-9 => Some(n / area * per),
        Mode::Density => None,
    }
}

/// Stacked bar chart. `bins[k][s]` = value of series s in bar k; `dec` = decimals of the values (0 = counts).
#[allow(clippy::too_many_arguments)]
fn stack_chart(ui: &mut egui::Ui, bins: &[Vec<f64>], series: &[(String, Color32)], lab: &dyn Fn(usize) -> String, tip: &dyn Fn(usize) -> String, vi: bool, dec: usize, h: f32) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::hover());
    let p = ui.painter_at(rect);
    let m = (52.0, 10.0, 8.0, 24.0);
    let plot = Rect::from_min_max(Pos2::new(rect.left() + m.0, rect.top() + m.2), Pos2::new(rect.right() - m.1, rect.bottom() - m.3));
    let tots: Vec<f64> = bins.iter().map(|b| b.iter().sum()).collect();
    let ymax = tots.iter().copied().fold(0.0, f64::max);
    let ymax = if ymax > 0.0 { ymax } else { 1.0 };
    let mut st = nice_step(ymax, 5.0);
    if dec == 0 {
        st = st.max(1.0);
    }
    let top = (ymax / st).ceil() * st;
    let adec = if st >= 1.0 { 0 } else { (-st.log10()).ceil() as usize };
    let grid = ui.visuals().widgets.noninteractive.bg_stroke.color;
    let tc = ui.visuals().weak_text_color();
    let f = egui::FontId::proportional(11.0);
    let mut k = 0.0;
    while k * st <= top + st * 1e-6 {
        let y = k * st;
        let py = plot.bottom() - (y / top) as f32 * plot.height();
        p.line_segment([Pos2::new(plot.left(), py), Pos2::new(plot.right(), py)], Stroke::new(1.0_f32, grid));
        p.text(Pos2::new(plot.left() - 6.0, py), egui::Align2::RIGHT_CENTER, fmt_num(y, adec, vi), f.clone(), tc);
        k += 1.0;
    }
    let n = bins.len().max(1);
    let bw = plot.width() / n as f32;
    let gap = if bw > 6.0 { 2.0 } else if bw > 3.0 { 1.0 } else { 0.0 };
    let every = (60.0 / bw).ceil().max(1.0) as usize;
    for (k, b) in bins.iter().enumerate() {
        let x = plot.left() + k as f32 * bw + gap / 2.0;
        let mut acc = 0.0f64;
        for (s, &v) in b.iter().enumerate() {
            if v <= 0.0 {
                continue;
            }
            let y1 = plot.bottom() - ((acc + v) / top) as f32 * plot.height();
            let y0 = plot.bottom() - (acc / top) as f32 * plot.height();
            p.rect_filled(Rect::from_min_max(Pos2::new(x, y1), Pos2::new(x + (bw - gap).max(1.0), y0 - if acc > 0.0 { 1.0 } else { 0.0 })), 0.0, series[s].1);
            acc += v;
        }
        if k % every == 0 {
            p.text(Pos2::new(x + bw / 2.0, rect.bottom() - 4.0), egui::Align2::CENTER_BOTTOM, lab(k), f.clone(), tc);
        }
    }
    p.line_segment([Pos2::new(plot.left(), plot.bottom()), Pos2::new(plot.right(), plot.bottom())], Stroke::new(1.0_f32, grid));
    if let Some(hp) = resp.hover_pos() {
        let k = ((hp.x - plot.left()) / bw).floor();
        if k >= 0.0 && (k as usize) < bins.len() {
            let k = k as usize;
            let b = bins[k].clone();
            let t = tip(k);
            let total = tots[k];
            resp.on_hover_ui_at_pointer(|ui| {
                ui.strong(t);
                ui.label(format!("Σ {}", fmt_num(total, dec, vi)));
                for (s, &v) in b.iter().enumerate() {
                    if v > 0.0 {
                        ui.horizontal(|ui| {
                            crate::map::swatch(ui, series[s].1);
                            ui.label(format!("{}  {}", series[s].0, fmt_num(v, dec, vi)));
                        });
                    }
                }
            });
        }
    }
}

fn legend(ui: &mut egui::Ui, series: &[(String, Color32)]) {
    ui.horizontal_wrapped(|ui| {
        for (n, c) in series {
            crate::map::swatch(ui, *c);
            ui.label(RichText::new(n).small());
            ui.add_space(6.0);
        }
    });
}

/// Number for the copied table: no thousands separator, decimal comma in Vietnamese.
fn plain(v: Option<f64>, dec: usize, vi: bool) -> String {
    match v {
        Some(v) if v.is_finite() => {
            let s = format!("{:.*}", dec, v);
            if vi {
                s.replace('.', ",")
            } else {
                s
            }
        }
        _ => String::new(),
    }
}

pub fn ui(app: &mut App, _ctx: &egui::Context, ui: &mut egui::Ui) {
    let Some(d) = app.d.clone() else { return };
    // same filter panel as the map and the mosaic (Type, Class, size, camera, plate, start / end time)
    egui::SidePanel::left("filters").resizable(true).default_width(250.0).min_width(200.0).max_width(340.0).show_inside(ui, |ui| crate::map::filter_panel(app, ui));
    if app.f.dirty {
        crate::map::apply_filter(app);
    }
    egui::CentralPanel::default().frame(egui::Frame::new().inner_margin(4.0)).show_inside(ui, |ui| body(app, d, ui));
}

fn body(app: &mut App, d: std::sync::Arc<crate::data::Defects>, ui: &mut egui::Ui) {
    let vi = app.vi;
    let key = app.f.version ^ ((app.f.hilite.len() as u64) << 40);
    let c = match &app.stats.cache {
        Some((k, b, g, c)) if *k == key && *b == app.stats.bin && *g == app.stats.group => c.clone(),
        _ => {
            let c = compute(app);
            app.stats.cache = Some((key, app.stats.bin, app.stats.group, c.clone()));
            c
        }
    };
    let mode = app.stats.mode;
    let per = app.stats.per_m2;
    let dec = if mode == Mode::Count { 0 } else { app.stats.prec };
    let per_txt = fmt_num(per, if per.fract() == 0.0 { 0 } else { 2 }, vi);
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        // KPIs
        let km = d.ymax as f64 / 1000.0;
        let hours = d.tmax as f64 / 3600.0;
        let top_t = app.f.type_rank.iter().map(|&t| (t, c.mat[t].values().sum::<u32>())).max_by_key(|x| x.1);
        let mut kp: Vec<(String, String)> = vec![];
        kp.push((fmt_int(c.tot as i64, vi), app.tr("Lỗi (theo bộ lọc)", "Defects (filtered)").into()));
        kp.push((fmt_num(c.tot as f64 / km.max(1e-9), 0, vi), format!("{} ({} km)", app.tr("Lỗi / km băng", "Defects / km"), fmt_num(km, 2, vi))));
        kp.push((fmt_num(c.tot as f64 / hours.max(1e-9), 0, vi), app.tr("Lỗi / giờ", "Defects / hour").into()));
        let dens = value(Mode::Density, c.tot as f64, c.tot_area, per).map(|v| fmt_num(v, app.stats.prec, vi)).unwrap_or_else(|| "–".into());
        kp.push((dens, format!("{} {} m²", app.tr("Lỗi /", "Defects /"), per_txt)));
        kp.push((
            if c.tot_area > 0.0 { fmt_num(c.tot_area, 0, vi) } else { "–".into() },
            if c.lane_area { app.tr("m² kiểm tra (các tấm đã chọn)", "m² inspected (chosen plates)") } else { app.tr("m² kiểm tra", "m² inspected") }.into(),
        ));
        kp.push((fmt_int(c.big as i64, vi), app.tr("Lỗi class ≥ 5", "Defects class ≥ 5").into()));
        match top_t {
            Some((t, n)) if n > 0 => kp.push((d.types[t].clone(), format!("{} ({})", app.tr("Loại nhiều nhất", "Most frequent type"), fmt_int(n as i64, vi)))),
            _ => kp.push(("–".into(), app.tr("Loại nhiều nhất", "Most frequent type").into())),
        }
        // fixed-width boxes, as many per row as fit (horizontal_wrapped does not wrap frames reliably)
        let per_row = ((ui.available_width() + 6.0) / 176.0).floor().max(1.0) as usize;
        for row in kp.chunks(per_row) {
            ui.horizontal(|ui| {
                for (v, l) in row {
                    egui::Frame::new().fill(ui.visuals().faint_bg_color).corner_radius(6.0).inner_margin(10.0).show(ui, |ui| {
                        ui.set_width(150.0);
                        ui.label(RichText::new(v).size(20.0).strong());
                        ui.add(egui::Label::new(RichText::new(l).weak().small()).truncate());
                    });
                }
            });
        }
        ui.add_space(8.0);

        // ---- options (like the ISRA statistics bar)
        let mut ch = false;
        ui.horizontal_wrapped(|ui| {
            ui.label(app.tr("Nhóm theo:", "Group by:"));
            let mut g = app.stats.group;
            egui::ComboBox::from_id_salt("st_group").width(80.0).selected_text(if g == Group::Type { "Type" } else { "Class" }).show_ui(ui, |ui| {
                ch |= ui.selectable_value(&mut g, Group::Type, "Type").changed();
                ch |= ui.selectable_value(&mut g, Group::Class, "Class").changed();
            });
            app.stats.group = g;
            ui.add_space(8.0);
            ui.label(app.tr("Khoảng:", "Interval:"));
            let cur = BINS.iter().find(|x| x.0 == app.stats.bin).map(|x| if vi { x.1 } else { x.2 }).unwrap_or("");
            let mut b = app.stats.bin;
            egui::ComboBox::from_id_salt("st_bin").width(100.0).selected_text(cur).show_ui(ui, |ui| {
                for (v, a, e) in BINS {
                    ch |= ui.selectable_value(&mut b, v, if vi { a } else { e }).changed();
                }
            });
            app.stats.bin = b;
            ui.add_space(8.0);
            ui.label(app.tr("Chế độ:", "Mode:"));
            let mut m = app.stats.mode;
            let (cn, dn) = (app.tr("Số lượng", "Count"), app.tr("Mật độ", "Density"));
            egui::ComboBox::from_id_salt("st_mode").width(90.0).selected_text(if m == Mode::Count { cn } else { dn }).show_ui(ui, |ui| {
                ch |= ui.selectable_value(&mut m, Mode::Count, cn).changed();
                ch |= ui.selectable_value(&mut m, Mode::Density, dn).changed();
            });
            app.stats.mode = m;
            if m == Mode::Density {
                ui.label(app.tr("lỗi /", "defects per"));
                let r = ui.add(egui::DragValue::new(&mut app.stats.per_m2).range(0.01..=1.0e6).speed(1.0).max_decimals(2));
                ch |= r.changed();
                ui.label("m²");
                ui.add_space(8.0);
                ui.label(app.tr("Số lẻ:", "Precision:"));
                ch |= ui.add(egui::DragValue::new(&mut app.stats.prec).range(0..=6)).changed();
            }
        });
        if ch {
            app.stats.save(&mut app.st);
        }
        if mode == Mode::Density {
            let how = if c.lane_area {
                app.tr(
                    "Diện tích = chiều dài băng × tổng bề rộng các tấm đang chọn (theo dao cắt dọc).",
                    "Area = ribbon length × total width of the chosen plates (from the length knives).",
                )
            } else {
                app.tr("Diện tích = chiều dài băng × bề rộng net (giữa hai mép băng).", "Area = ribbon length × net width (between the ribbon edges).")
            };
            ui.label(RichText::new(how).weak().small());
            if !c.area_note.is_empty() {
                ui.colored_label(Color32::from_rgb(0xd0, 0x80, 0x20), &c.area_note);
            }
        }
        ui.add_space(4.0);

        // ---- values per interval
        let vals: Vec<Vec<Option<f64>>> =
            c.trend.iter().enumerate().map(|(k, b)| b.iter().map(|&n| value(mode, n as f64, c.area[k], per)).collect()).collect();
        let tot_of = |k: usize| value(mode, c.trend[k].iter().sum::<u32>() as f64, c.area[k], per);
        let title = match mode {
            Mode::Count => app.tr("Số lỗi theo thời gian", "Defects over time").to_string(),
            Mode::Density => format!("{} {} m² {}", app.tr("Mật độ lỗi (lỗi /", "Defect density (defects per"), per_txt, app.tr("theo thời gian)", "over time)")),
        };
        ui.strong(title);
        legend(ui, &c.series);
        let t0 = d.t0;
        let bins: Vec<Vec<f64>> = vals.iter().map(|b| b.iter().map(|v| v.unwrap_or(0.0)).collect()).collect();
        let sp = c.span.clone();
        stack_chart(
            ui,
            &bins,
            &c.series,
            &|k| clock(t0 + sp[k].0, false),
            &|k| format!("{} – {}", clock(t0 + sp[k].0, false), clock(t0 + sp[k].1, false)),
            vi,
            dec,
            240.0,
        );

        // ---- table like the ISRA statistics
        let tcol = app.tr("Ngày/giờ", "Date/Time").to_string();
        let total_s = app.tr("Tổng", "Total").to_string();
        let len_s = app.tr("Dài (m)", "Length (m)").to_string();
        let row_txt = |k: usize| format!("{} {}", date_dmy(t0 + c.span[k].0), clock(t0 + c.span[k].0, false));
        let cell = |v: Option<f64>| v.map(|v| fmt_num(v, dec, vi)).unwrap_or_else(|| "–".into());
        let all_n: Vec<u32> = (0..c.series.len()).map(|s| c.trend.iter().map(|b| b[s]).sum()).collect();
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.strong(app.tr("Bảng số liệu", "Table"));
            if ui.small_button(app.tr("Copy bảng (dán vào Excel)", "Copy table (paste into Excel)")).clicked() {
                let mut out = String::new();
                let mut head = vec![tcol.clone(), total_s.clone()];
                head.extend(c.series.iter().map(|s| s.0.clone()));
                head.push(len_s.clone());
                head.push("m²".into());
                out.push_str(&head.join("\t"));
                out.push('\n');
                for k in 0..c.trend.len() {
                    let mut r = vec![row_txt(k), plain(tot_of(k), dec, vi)];
                    r.extend(vals[k].iter().map(|v| plain(*v, dec, vi)));
                    r.push(plain(Some(c.len[k]), 1, vi));
                    r.push(plain(Some(c.area[k]), 1, vi));
                    out.push_str(&r.join("\t"));
                    out.push('\n');
                }
                let mut r = vec![total_s.clone(), plain(value(mode, c.tot as f64, c.tot_area, per), dec, vi)];
                r.extend(all_n.iter().map(|&n| plain(value(mode, n as f64, c.tot_area, per), dec, vi)));
                r.push(plain(Some(c.tot_len), 1, vi));
                r.push(plain(Some(c.tot_area), 1, vi));
                out.push_str(&r.join("\t"));
                out.push('\n');
                ui.ctx().copy_text(out);
            }
        });
        egui::ScrollArea::horizontal().id_salt("st_table_h").max_width(ui.available_width()).show(ui, |ui| {
            TableBuilder::new(ui)
                .striped(true)
                .vscroll(true)
                .max_scroll_height(260.0)
                .column(Column::initial(130.0))
                .column(Column::initial(70.0))
                .columns(Column::initial(70.0), c.series.len())
                .column(Column::initial(80.0))
                .column(Column::initial(80.0))
                .header(20.0, |mut h| {
                    h.col(|ui| {
                        ui.strong(&tcol);
                    });
                    h.col(|ui| {
                        ui.strong(&total_s);
                    });
                    for (n, col) in &c.series {
                        h.col(|ui| {
                            ui.horizontal(|ui| {
                                crate::map::swatch(ui, *col);
                                ui.strong(n);
                            });
                        });
                    }
                    h.col(|ui| {
                        ui.strong(&len_s);
                    });
                    h.col(|ui| {
                        ui.strong("m²");
                    });
                })
                .body(|mut body| {
                    for k in 0..c.trend.len() {
                        body.row(18.0, |mut row| {
                            row.col(|ui| {
                                ui.label(row_txt(k));
                            });
                            row.col(|ui| {
                                ui.strong(cell(tot_of(k)));
                            });
                            for v in &vals[k] {
                                row.col(|ui| {
                                    ui.label(cell(*v));
                                });
                            }
                            row.col(|ui| {
                                ui.label(fmt_num(c.len[k], 0, vi));
                            });
                            row.col(|ui| {
                                ui.label(fmt_num(c.area[k], 0, vi));
                            });
                        });
                    }
                    body.row(20.0, |mut row| {
                        row.col(|ui| {
                            ui.strong(&total_s);
                        });
                        row.col(|ui| {
                            ui.strong(cell(value(mode, c.tot as f64, c.tot_area, per)));
                        });
                        for &n in &all_n {
                            row.col(|ui| {
                                ui.strong(cell(value(mode, n as f64, c.tot_area, per)));
                            });
                        }
                        row.col(|ui| {
                            ui.strong(fmt_num(c.tot_len, 0, vi));
                        });
                        row.col(|ui| {
                            ui.strong(fmt_num(c.tot_area, 0, vi));
                        });
                    });
                });
        });
        ui.add_space(10.0);

        // ---- across the ribbon: 100 mm strips; density uses strip area = filtered ribbon length × 0.1 m
        ui.horizontal(|ui| {
            ui.strong(app.tr("Phân bố theo bề ngang băng (CW)", "Distribution across the ribbon (CW)"));
            let note = match mode {
                Mode::Count => app.tr("ô 100 mm", "100 mm bins").to_string(),
                Mode::Density => format!("{} {} m² ({})", app.tr("ô 100 mm, lỗi /", "100 mm bins, defects per"), per_txt, app.tr("diện tích ô = chiều dài × 0,1 m", "strip area = length × 0.1 m")),
            };
            ui.label(RichText::new(note).weak());
        });
        legend(ui, &c.series);
        let strip = c.tot_len * 0.1;
        let cwb: Vec<Vec<f64>> = c.cwh.iter().map(|b| b.iter().map(|&n| value(mode, n as f64, strip, per).unwrap_or(0.0)).collect()).collect();
        let x0 = c.x0;
        stack_chart(
            ui,
            &cwb,
            &c.series,
            &|k| fmt_int((x0 + k as f64 * 100.0) as i64, vi),
            &|k| format!("CW {} … {} mm", fmt_int((x0 + k as f64 * 100.0) as i64, vi), fmt_int((x0 + (k + 1) as f64 * 100.0) as i64, vi)),
            vi,
            dec,
            240.0,
        );
        ui.add_space(10.0);
        if !c.inplate.is_empty() {
            plate_heat(app, ui, &c.inplate);
            ui.add_space(10.0);
        }
        ui.strong(app.tr("Ma trận Type × Class (theo bộ lọc hiện tại)", "Type × Class matrix (current filter)"));
        let cls = app.f.classes.clone();
        let rows: Vec<usize> = app.f.type_rank.iter().copied().filter(|&t| c.mat[t].values().sum::<u32>() > 0).collect();
        let mut col_tot: BTreeMap<u8, u32> = BTreeMap::new();
        for &t in &rows {
            for (&k, &v) in &c.mat[t] {
                *col_tot.entry(k).or_default() += v;
            }
        }
        ui.push_id("matrix", |ui| {
            TableBuilder::new(ui)
                .striped(true)
                .vscroll(false)
                .column(Column::initial(200.0))
                .columns(Column::initial(64.0), cls.len() + 1)
                .header(20.0, |mut h| {
                    h.col(|ui| {
                        ui.strong("Type");
                    });
                    for k in &cls {
                        h.col(|ui| {
                            ui.strong(format!("Cl {}", k));
                        });
                    }
                    h.col(|ui| {
                        ui.strong(app.tr("Tổng", "Total"));
                    });
                })
                .body(|mut body| {
                    for &t in &rows {
                        body.row(20.0, |mut row| {
                            row.col(|ui| {
                                ui.horizontal(|ui| {
                                    crate::map::swatch(ui, app.type_color(t));
                                    ui.label(&d.types[t]);
                                });
                            });
                            for k in &cls {
                                row.col(|ui| {
                                    match c.mat[t].get(k) {
                                        Some(v) => ui.label(fmt_int(*v as i64, vi)),
                                        None => ui.label(RichText::new("·").weak()),
                                    };
                                });
                            }
                            row.col(|ui| {
                                ui.strong(fmt_int(c.mat[t].values().sum::<u32>() as i64, vi));
                            });
                        });
                    }
                    body.row(20.0, |mut row| {
                        row.col(|ui| {
                            ui.strong(app.tr("Tổng", "Total"));
                        });
                        for k in &cls {
                            row.col(|ui| {
                                ui.strong(fmt_int(col_tot.get(k).copied().unwrap_or(0) as i64, vi));
                            });
                        }
                        row.col(|ui| {
                            ui.strong(fmt_int(c.tot as i64, vi));
                        });
                    });
                });
        });
    });
}
