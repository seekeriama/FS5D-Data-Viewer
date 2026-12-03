//! Cut simulation tab (full admin only, English UI): cut the filtered defects of the period again with a virtual
//! plate size and knife layout, and see how they fall on the plates. See cutsim.rs for the geometry.

use crate::app::App;
use crate::cutsim::{self, Hit, Knives, Layout};
use crate::util::{clock, date_dmy, fmt_int, fmt_num};
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use egui_extras::{Column, TableBuilder};
use serde_json::json;
use std::collections::HashMap;

/// Histogram of plates by number of defects: 0 … HIST_MAX-1, and HIST_MAX = "HIST_MAX or more".
const HIST_MAX: usize = 10;

pub struct CutUi {
    pub lay: Layout,
    pub auto_lanes: bool,
    /// heat map cell size, mm
    pub cell: f64,
    /// draw the virtual knives on the Rolling Defect Map
    pub show_map: bool,
    /// heat map for one lane (0 = all lanes)
    pub heat_lane: usize,
    cache: Option<(u64, Res)>,
}

#[derive(Clone)]
pub struct Res {
    pub knives: Knives,
    center: f64,
    net_w: f64,
    dw_lo: f64,
    dw_hi: f64,
    cuts: Option<(u32, u32)>,
    /// (row, where it falls) for the filtered defects on a virtual plate
    hits: Vec<(usize, Hit)>,
    outside: usize,
    /// defects per (cut, lane)
    per_plate: HashMap<(u32, usize), u32>,
}

impl CutUi {
    pub fn load(st: &crate::settings::Settings) -> CutUi {
        let f = |k: &str, d: f64| st.get(k).and_then(|v| v.as_f64()).filter(|v| v.is_finite()).unwrap_or(d);
        let lanes = st.get("cut_lanes").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        CutUi {
            lay: Layout {
                width: f("cut_w", 1200.0).max(10.0),
                length: f("cut_l", 2016.0).max(10.0),
                lanes,
                offset: f("cut_off", 0.0),
                start: f("cut_start", 0.0).max(0.0),
            },
            auto_lanes: lanes == 0,
            cell: f("cut_cell", 100.0).clamp(10.0, 2000.0),
            show_map: false,
            heat_lane: 0,
            cache: None,
        }
    }

    fn save(&self, st: &mut crate::settings::Settings) {
        st.set("cut_w", json!(self.lay.width));
        st.set("cut_l", json!(self.lay.length));
        st.set("cut_lanes", json!(if self.auto_lanes { 0 } else { self.lay.lanes }));
        st.set("cut_off", json!(self.lay.offset));
        st.set("cut_start", json!(self.lay.start));
        st.set("cut_cell", json!(self.cell));
    }

    /// New period: drop the result, keep the layout.
    pub fn reset(&mut self) {
        self.cache = None;
    }

    /// Result of the current layout and filter (None before the defects are loaded).
    pub fn result(app: &mut App) -> Option<Res> {
        app.d.as_ref()?;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        use std::hash::{Hash, Hasher};
        app.f.version.hash(&mut h);
        let l = app.cut.layout();
        for x in [l.width, l.length, l.offset, l.start] {
            x.to_bits().hash(&mut h);
        }
        l.lanes.hash(&mut h);
        let key = h.finish();
        if let Some((k, r)) = &app.cut.cache {
            if *k == key {
                return Some(r.clone());
            }
        }
        let r = compute(app, &l);
        app.cut.cache = Some((key, r.clone()));
        Some(r)
    }

    fn layout(&self) -> Layout {
        Layout { lanes: if self.auto_lanes { 0 } else { self.lay.lanes.max(1) }, ..self.lay }
    }
}

/// Centre and width (mm) of the net ribbon inside dw_lo..dw_hi: medians of webposition, else the defect spread.
fn ribbon(app: &App, dw_lo: f64, dw_hi: f64) -> (f64, f64) {
    let d = app.d.as_ref().unwrap();
    if let Some(k) = &app.k {
        let rows: Vec<&crate::data::EdgeRow> = k.edges.iter().filter(|e| (e.dw as f64) >= dw_lo && (e.dw as f64) <= dw_hi).collect();
        let rows = if rows.is_empty() { k.edges.iter().collect() } else { rows };
        let c = cutsim::median(rows.iter().map(|e| ((e.e[2] + e.e[3]) / 2.0) as f64).collect());
        let w = cutsim::median(rows.iter().map(|e| (e.e[3] - e.e[2]).abs() as f64).collect());
        if let (Some(c), Some(w)) = (c, w) {
            if w > 0.0 {
                return (c, w);
            }
        }
    }
    (((d.xmin + d.xmax) / 2.0) as f64, (d.xmax - d.xmin).max(0.0) as f64)
}

fn compute(app: &App, l: &Layout) -> Res {
    let d = app.d.as_ref().unwrap();
    let (dw_lo, dw_hi) = crate::stats::filtered_dw_range(app);
    let (center, net_w) = ribbon(app, dw_lo, dw_hi);
    let knives = Knives::new(l, center, net_w);
    let cuts = cutsim::cut_range(l, dw_lo, dw_hi);
    let mut hits = vec![];
    let mut outside = 0;
    let mut per_plate: HashMap<(u32, usize), u32> = HashMap::new();
    for i in 0..d.n {
        if !app.f.mask[i] {
            continue;
        }
        match cutsim::hit(l, &knives, d.cw[i] as f64, d.dw[i] as f64, dw_lo, dw_hi) {
            Some(h) => {
                *per_plate.entry((h.cut, h.lane)).or_default() += 1;
                hits.push((i, h));
            }
            None => outside += 1,
        }
    }
    Res { knives, center, net_w, dw_lo, dw_hi, cuts, hits, outside, per_plate }
}

/// Virtual knife positions (mm CW) and cross-cut DWs (m) inside dw0..dw1, for the map (None when off).
pub fn map_overlay(app: &mut App, dw0: f64, dw1: f64) -> Option<(Vec<f64>, Vec<f64>)> {
    if !app.full_admin || !app.cut.show_map {
        return None;
    }
    let r = CutUi::result(app)?;
    let l = app.cut.layout();
    let mut ys = vec![];
    if let Some((a, b)) = r.cuts {
        let first = (((dw0 * 1000.0 - l.start) / l.length).floor().max(a as f64 - 1.0)) as u32;
        let last = (((dw1 * 1000.0 - l.start) / l.length).ceil().min(b as f64)) as u32;
        if last >= first && last - first <= 400 {
            for j in first..=last {
                ys.push((l.start + j as f64 * l.length) / 1000.0);
            }
        }
    }
    Some((r.knives.positions(), ys))
}

fn csv_name(app: &App, what: &str) -> String {
    let p = app.period.as_ref().map(|p| p.name.clone()).unwrap_or_default();
    let l = app.cut.layout();
    format!("cutsim_{}_{}x{}_{}.csv", p, l.width.round(), l.length.round(), what)
}

fn export_defects(app: &mut App, ctx: &egui::Context, r: &Res) {
    let Some(d) = app.d.clone() else { return };
    let Some(path) = crate::export::save_dialog(app, &csv_name(app, "defects"), ("CSV", &["csv"])) else { return };
    let mut s = String::from("\u{feff}DefectId;Time;Type;Class;CW_mm;DW_m;Plate;Lane;Cut;X_in_plate_mm;Y_in_plate_mm\r\n");
    let mut hits = r.hits.clone();
    hits.sort_by(|a, b| (a.1.cut, a.1.lane).cmp(&(b.1.cut, b.1.lane)).then(d.dw[a.0].total_cmp(&d.dw[b.0])));
    for (i, h) in hits {
        let t = d.t0 + d.t[i] as f64;
        s += &format!(
            "{};{} {};{};{};{:.2};{:.3};{};{};{};{:.1};{:.1}\r\n",
            d.id[i],
            clock(t, true),
            date_dmy(t),
            d.types[d.ty[i] as usize],
            d.cls[i],
            d.cw[i],
            d.dw[i],
            cutsim::label(h.cut, h.lane),
            h.lane,
            h.cut,
            h.x,
            h.y
        );
    }
    write(app, ctx, path, s);
}

fn export_plates(app: &mut App, ctx: &egui::Context, r: &Res) {
    let Some(d) = app.d.clone() else { return };
    let Some((a, b)) = r.cuts else { return };
    let Some(path) = crate::export::save_dialog(app, &csv_name(app, "plates"), ("CSV", &["csv"])) else { return };
    let l = app.cut.layout();
    // types present among the hits, most frequent first
    let mut tc: HashMap<u16, usize> = HashMap::new();
    let mut by: HashMap<(u32, usize, u16), u32> = HashMap::new();
    for (i, h) in &r.hits {
        *tc.entry(d.ty[*i]).or_default() += 1;
        *by.entry((h.cut, h.lane, d.ty[*i])).or_default() += 1;
    }
    let mut types: Vec<u16> = tc.keys().copied().collect();
    types.sort_by(|x, y| tc[y].cmp(&tc[x]).then(x.cmp(y)));
    let mut s = String::from("\u{feff}Plate;Cut;Lane;DW_start_m;DW_end_m;CW_left_mm;CW_right_mm;Defects");
    for &t in &types {
        s += &format!(";{}", d.types[t as usize]);
    }
    s += "\r\n";
    for cut in a..=b {
        let y0 = (l.start + (cut - 1) as f64 * l.length) / 1000.0;
        for (li, &(hi, lo)) in r.knives.lanes.iter().enumerate() {
            let lane = li + 1;
            s += &format!(
                "{};{};{};{:.3};{:.3};{:.1};{:.1};{}",
                cutsim::label(cut, lane),
                cut,
                lane,
                y0,
                y0 + l.length / 1000.0,
                hi,
                lo,
                r.per_plate.get(&(cut, lane)).copied().unwrap_or(0)
            );
            for &t in &types {
                s += &format!(";{}", by.get(&(cut, lane, t)).copied().unwrap_or(0));
            }
            s += "\r\n";
        }
    }
    write(app, ctx, path, s);
}

fn write(app: &mut App, ctx: &egui::Context, path: std::path::PathBuf, s: String) {
    let m = match std::fs::write(&path, s.as_bytes()) {
        Ok(_) => format!("✓ Saved {}", path.display()),
        Err(e) => format!("Could not save the file: {}", e),
    };
    app.toast(ctx, m);
}

fn bar_chart(ui: &mut egui::Ui, vals: &[u32], labels: &[String], vi: bool, h: f32) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width().min(520.0), h), Sense::hover());
    let p = ui.painter_at(rect);
    let plot = Rect::from_min_max(Pos2::new(rect.left() + 44.0, rect.top() + 6.0), Pos2::new(rect.right() - 6.0, rect.bottom() - 20.0));
    let grid = ui.visuals().widgets.noninteractive.bg_stroke.color;
    let tc = ui.visuals().weak_text_color();
    let f = egui::FontId::proportional(11.0);
    let ymax = vals.iter().copied().max().unwrap_or(0).max(1) as f64;
    for k in 0..=4 {
        let y = ymax * k as f64 / 4.0;
        let py = plot.bottom() - (k as f32 / 4.0) * plot.height();
        p.line_segment([Pos2::new(plot.left(), py), Pos2::new(plot.right(), py)], Stroke::new(1.0_f32, grid));
        p.text(Pos2::new(plot.left() - 4.0, py), egui::Align2::RIGHT_CENTER, fmt_int(y.round() as i64, vi), f.clone(), tc);
    }
    let n = vals.len().max(1);
    let bw = plot.width() / n as f32;
    for (k, &v) in vals.iter().enumerate() {
        let x = plot.left() + k as f32 * bw;
        let top = plot.bottom() - (v as f64 / ymax) as f32 * plot.height();
        let col = if k == 0 { Color32::from_rgb(0x19, 0x9e, 0x70) } else { Color32::from_rgb(0x39, 0x87, 0xe5) };
        p.rect_filled(Rect::from_min_max(Pos2::new(x + 2.0, top), Pos2::new(x + bw - 2.0, plot.bottom())), 0.0, col);
        p.text(Pos2::new(x + bw / 2.0, rect.bottom() - 4.0), egui::Align2::CENTER_BOTTOM, &labels[k], f.clone(), tc);
    }
    if let Some(hp) = resp.hover_pos() {
        let k = ((hp.x - plot.left()) / bw).floor();
        if k >= 0.0 && (k as usize) < vals.len() {
            let k = k as usize;
            let t = format!("{} defects: {} plates", labels[k], fmt_int(vals[k] as i64, vi));
            resp.on_hover_text_at_pointer(t);
        }
    }
}

/// Heat map of defect positions inside the plate (all plates laid on top of each other).
fn heat_map(ui: &mut egui::Ui, l: &Layout, cell: f64, hits: &[(usize, Hit)], lane: usize, nplates: usize, vi: bool) {
    let nx = ((l.width / cell).ceil() as usize).clamp(1, 200);
    let ny = ((l.length / cell).ceil() as usize).clamp(1, 200);
    let mut g = vec![0u32; nx * ny];
    for (_, h) in hits {
        if lane != 0 && h.lane != lane {
            continue;
        }
        let cx = ((h.x / cell) as usize).min(nx - 1);
        let cy = ((h.y / cell) as usize).min(ny - 1);
        g[cy * nx + cx] += 1;
    }
    let gmax = g.iter().copied().max().unwrap_or(0).max(1) as f32;
    let avail = Vec2::new(ui.available_width().min(560.0), 520.0);
    let s = ((avail.x - 60.0) / l.width as f32).min((avail.y - 30.0) / l.length as f32);
    let size = Vec2::new(l.width as f32 * s, l.length as f32 * s);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(size.x + 60.0, size.y + 30.0), Sense::hover());
    let plot = Rect::from_min_size(Pos2::new(rect.left() + 50.0, rect.top() + 4.0), size);
    let p = ui.painter_at(rect);
    let tc = ui.visuals().weak_text_color();
    let f = egui::FontId::proportional(11.0);
    for y in 0..ny {
        for x in 0..nx {
            let v = g[y * nx + x];
            let a = v as f32 / gmax;
            // white -> yellow -> red
            let col = if v == 0 {
                Color32::from_gray(245)
            } else if a < 0.5 {
                let t = a * 2.0;
                Color32::from_rgb(255, (255.0 - 55.0 * t) as u8, (230.0 * (1.0 - t)) as u8)
            } else {
                let t = (a - 0.5) * 2.0;
                Color32::from_rgb((255.0 - 55.0 * t) as u8, (200.0 * (1.0 - t)) as u8, 0)
            };
            // the last row / column can be narrower than a cell (e.g. 2016 mm with 100 mm cells)
            let (x0, x1) = (x as f64 * cell, ((x + 1) as f64 * cell).min(l.width));
            let (y0, y1) = (y as f64 * cell, ((y + 1) as f64 * cell).min(l.length));
            let r = Rect::from_min_max(
                Pos2::new(plot.left() + x0 as f32 * s, plot.top() + y0 as f32 * s),
                Pos2::new(plot.left() + x1 as f32 * s, plot.top() + y1 as f32 * s),
            );
            p.rect_filled(r, 0.0, col);
        }
    }
    p.rect_stroke(plot, 0.0, Stroke::new(1.0_f32, Color32::from_gray(90)), egui::StrokeKind::Outside);
    p.text(Pos2::new(plot.left(), plot.bottom() + 4.0), egui::Align2::LEFT_TOP, "0", f.clone(), tc);
    p.text(Pos2::new(plot.right(), plot.bottom() + 4.0), egui::Align2::RIGHT_TOP, format!("{} mm", fmt_int(l.width.round() as i64, vi)), f.clone(), tc);
    p.text(Pos2::new(plot.left() - 4.0, plot.top()), egui::Align2::RIGHT_TOP, "0", f.clone(), tc);
    p.text(Pos2::new(plot.left() - 4.0, plot.bottom()), egui::Align2::RIGHT_BOTTOM, format!("{}", fmt_int(l.length.round() as i64, vi)), f.clone(), tc);
    if let Some(hp) = resp.hover_pos().filter(|h| plot.contains(*h)) {
        let x = ((((hp.x - plot.left()) / s) as f64 / cell) as usize).min(nx - 1);
        let y = ((((hp.y - plot.top()) / s) as f64 / cell) as usize).min(ny - 1);
        let v = g[y * nx + x];
        let per = if nplates > 0 { v as f64 / nplates as f64 * 1000.0 } else { 0.0 };
        resp.on_hover_text_at_pointer(format!(
            "X {} … {} mm, Y {} … {} mm\n{} defects ({} per 1,000 plates)",
            fmt_int((x as f64 * cell) as i64, vi),
            fmt_int(((x + 1) as f64 * cell).min(l.width) as i64, vi),
            fmt_int((y as f64 * cell) as i64, vi),
            fmt_int(((y + 1) as f64 * cell).min(l.length) as i64, vi),
            fmt_int(v as i64, vi),
            fmt_num(per, 1, vi)
        ));
    }
}

pub fn ui(app: &mut App, ctx: &egui::Context, ui: &mut egui::Ui) {
    let Some(d) = app.d.clone() else { return };
    let vi = app.vi;
    let mut ch = false;
    // ---- layout inputs
    egui::Frame::new().fill(ui.visuals().faint_bg_color).corner_radius(6.0).inner_margin(8.0).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.strong("Plate size");
            ch |= ui.add(egui::DragValue::new(&mut app.cut.lay.width).range(10.0..=10000.0).speed(1.0).suffix(" mm")).on_hover_text("Width across the ribbon").changed();
            ui.label("×");
            ch |= ui.add(egui::DragValue::new(&mut app.cut.lay.length).range(10.0..=20000.0).speed(1.0).suffix(" mm")).on_hover_text("Length along the ribbon").changed();
            for (n, v) in [("2016", 2016.0), ("2018", 2018.0), ("SQC 1202", 1202.0)] {
                if ui.small_button(n).on_hover_text(format!("Length = {} mm", v)).clicked() {
                    app.cut.lay.length = v;
                    ch = true;
                }
            }
            ui.add_space(10.0);
            ui.strong("Lanes");
            ch |= ui.checkbox(&mut app.cut.auto_lanes, "as many as fit").changed();
            if !app.cut.auto_lanes {
                if app.cut.lay.lanes == 0 {
                    app.cut.lay.lanes = 1;
                }
                ch |= ui.add(egui::DragValue::new(&mut app.cut.lay.lanes).range(1..=15)).changed();
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.strong("Knife block offset");
            ch |= ui
                .add(egui::DragValue::new(&mut app.cut.lay.offset).range(-5000.0..=5000.0).speed(1.0).suffix(" mm"))
                .on_hover_text("Shift of the lanes from the centre of the net ribbon; + = towards lane 1 (left on the map)")
                .changed();
            ui.add_space(10.0);
            ui.strong("First cross cut at");
            ch |= ui
                .add(egui::DragValue::new(&mut app.cut.lay.start).range(0.0..=1.0e8).speed(10.0).suffix(" mm"))
                .on_hover_text("Distance along the ribbon from the start of the period (DW 0)")
                .changed();
            ui.add_space(10.0);
            if ui.button("From the period's knives").on_hover_text("Take plate width, lane count, offset and length from the real length knives and cross cuts of this period").clicked() {
                if let Some(k) = app.k.clone() {
                    let (dw_lo, dw_hi) = crate::stats::filtered_dw_range(app);
                    let (center, _) = ribbon(app, dw_lo, dw_hi);
                    // the most common knife row
                    let mut rows: HashMap<Vec<i64>, (usize, Vec<(f32, f32)>)> = HashMap::new();
                    for r in &k.len {
                        let mut p: Vec<f32> = r.left.into_iter().collect();
                        p.extend(r.inner.iter().copied());
                        p.extend(r.right);
                        let ln = crate::plate::lanes(&p);
                        let key: Vec<i64> = ln.iter().flat_map(|x| [x.0.round() as i64, x.1.round() as i64]).collect();
                        rows.entry(key).or_insert((0, ln)).0 += 1;
                    }
                    if let Some((_, (_, ln))) = rows.into_iter().filter(|x| !x.1 .1.is_empty()).max_by_key(|x| x.1 .0) {
                        let n = ln.len();
                        let w = ln.iter().map(|x| (x.0 - x.1) as f64).sum::<f64>() / n as f64;
                        let mid = (ln[0].0 as f64 + ln[n - 1].1 as f64) / 2.0;
                        app.cut.lay.width = (w * 10.0).round() / 10.0;
                        app.cut.lay.lanes = n;
                        app.cut.auto_lanes = false;
                        app.cut.lay.offset = ((mid - center) * 10.0).round() / 10.0;
                    }
                    let gaps: Vec<f64> = k.cross.windows(2).map(|w| ((w[1].dw - w[0].dw) as f64) * 1000.0).filter(|g| *g > 1.0).collect();
                    if let Some(g) = cutsim::median(gaps) {
                        app.cut.lay.length = g.round();
                    }
                    if let Some(c) = k.cross.first() {
                        let len = app.cut.lay.length;
                        app.cut.lay.start = ((c.dw as f64 * 1000.0) % len + len) % len;
                    }
                    ch = true;
                } else {
                    app.toast(ctx, "No knife data in this period");
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            if ui.checkbox(&mut app.cut.show_map, "Show the virtual knives on the Rolling Defect Map").changed() {
                app.m.raster = None;
            }
            ui.add_space(10.0);
            ui.label("Heat map cell");
            ch |= ui.add(egui::DragValue::new(&mut app.cut.cell).range(10.0..=2000.0).speed(1.0).suffix(" mm")).changed();
        });
    });
    if ch {
        app.cut.save(&mut app.st);
    }
    let lane_filter = !app.f.lane_on.values().all(|&x| x);
    let Some(r) = CutUi::result(app) else { return };
    let l = app.cut.layout();
    let nlanes = r.knives.lanes.len();
    let ncuts = r.cuts.map(|(a, b)| (b - a + 1) as usize).unwrap_or(0);
    let nplates = ncuts * nlanes;
    ui.add_space(4.0);
    ui.label(
        RichText::new(format!(
            "Net ribbon: width {} mm, centre CW {} mm. Knives (left → right): {}. Ribbon used: DW {} … {} m (time filter), complete plates only. Filters for Type, Class, camera, size and time apply.",
            fmt_num(r.net_w, 0, vi),
            fmt_num(r.center, 0, vi),
            r.knives.positions().iter().map(|x| fmt_num(*x, 0, vi)).collect::<Vec<_>>().join(" | "),
            fmt_num(r.dw_lo, 1, vi),
            fmt_num(r.dw_hi, 1, vi),
        ))
        .weak()
        .small(),
    );
    if lane_filter {
        ui.horizontal(|ui| {
            ui.colored_label(Color32::from_rgb(0xd0, 0x80, 0x20), "The Plate filter (real knives) is on, so some defects are missing here.");
            if ui.small_button("Show all plates").clicked() {
                app.f.lane_on.values_mut().for_each(|v| *v = true);
                app.f.dirty = true;
            }
        });
    }
    if nlanes == 0 || nplates == 0 {
        ui.colored_label(Color32::from_rgb(0xd0, 0x80, 0x20), "No complete plate fits: check the plate size, lanes and the time filter.");
        return;
    }
    let edge_out = r.knives.lanes.first().map(|f| f.0 > r.center + r.net_w / 2.0 + 0.5).unwrap_or(false)
        || r.knives.lanes.last().map(|f| f.1 < r.center - r.net_w / 2.0 - 0.5).unwrap_or(false);
    if edge_out {
        ui.colored_label(Color32::from_rgb(0xd0, 0x80, 0x20), "The lane block is wider than the net ribbon: the outer plates are partly outside the inspected glass.");
    }

    // ---- KPIs
    let on_plates = r.hits.len();
    let clean_total = nplates - r.per_plate.len();
    ui.horizontal_wrapped(|ui| {
        let kpi = |ui: &mut egui::Ui, v: String, lab: &str| {
            egui::Frame::new().fill(ui.visuals().faint_bg_color).corner_radius(6.0).inner_margin(10.0).show(ui, |ui| {
                ui.set_min_width(140.0);
                ui.label(RichText::new(v).size(20.0).strong());
                ui.label(RichText::new(lab).weak().small());
            });
        };
        kpi(ui, fmt_int(nplates as i64, vi), &format!("plates ({} lanes × {} cuts)", nlanes, fmt_int(ncuts as i64, vi)));
        kpi(ui, fmt_int(on_plates as i64, vi), "defects on plates");
        kpi(ui, fmt_int(r.outside as i64, vi), "defects in trim / partial plates");
        kpi(ui, fmt_num(on_plates as f64 / nplates as f64, 2, vi), "defects per plate");
        kpi(ui, format!("{} %", fmt_num(clean_total as f64 / nplates as f64 * 100.0, 1, vi)), "plates without defects");
        kpi(ui, fmt_num(on_plates as f64 / (nplates as f64 * l.width * l.length / 1.0e6), 3, vi), "defects per m² of plate");
    });
    ui.horizontal(|ui| {
        if ui.button("Export defects (.csv)").on_hover_text("One row per defect on a virtual plate: plate, lane, cut, X / Y inside the plate").clicked() {
            export_defects(app, ctx, &r);
        }
        if ui.button("Export plates (.csv)").on_hover_text("One row per virtual plate (also those without defects): defects per type").clicked() {
            export_plates(app, ctx, &r);
        }
    });
    ui.add_space(6.0);
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.strong("Per lane (lane 1 = left on the map)");
            let mut lane_def = vec![0usize; nlanes];
            let mut lane_clean = vec![ncuts; nlanes];
            for (_, h) in &r.hits {
                lane_def[h.lane - 1] += 1;
            }
            for (&(_, lane), _) in &r.per_plate {
                lane_clean[lane - 1] -= 1;
            }
            ui.push_id("cut_lanes", |ui| {
                TableBuilder::new(ui)
                    .striped(true)
                    .vscroll(false)
                    .column(Column::initial(50.0))
                    .column(Column::initial(120.0))
                    .columns(Column::initial(70.0), 4)
                    .header(20.0, |mut h| {
                        for t in ["Lane", "CW (mm)", "Plates", "Defects", "Def./plate", "Clean %"] {
                            h.col(|ui| {
                                ui.strong(t);
                            });
                        }
                    })
                    .body(|mut body| {
                        for (k, &(hi, lo)) in r.knives.lanes.iter().enumerate() {
                            body.row(18.0, |mut row| {
                                row.col(|ui| {
                                    ui.label((k + 1).to_string());
                                });
                                row.col(|ui| {
                                    ui.label(format!("{} … {}", fmt_num(hi, 0, vi), fmt_num(lo, 0, vi)));
                                });
                                row.col(|ui| {
                                    ui.label(fmt_int(ncuts as i64, vi));
                                });
                                row.col(|ui| {
                                    ui.label(fmt_int(lane_def[k] as i64, vi));
                                });
                                row.col(|ui| {
                                    ui.label(fmt_num(lane_def[k] as f64 / ncuts as f64, 2, vi));
                                });
                                row.col(|ui| {
                                    ui.label(fmt_num(lane_clean[k] as f64 / ncuts as f64 * 100.0, 1, vi));
                                });
                            });
                        }
                    });
            });
            ui.add_space(10.0);
            ui.strong("Plates by number of defects");
            let mut hist = vec![0u32; HIST_MAX + 1];
            hist[0] = clean_total as u32;
            for &v in r.per_plate.values() {
                hist[(v as usize).min(HIST_MAX)] += 1;
            }
            let labels: Vec<String> = (0..=HIST_MAX).map(|k| if k == HIST_MAX { format!("{}+", k) } else { k.to_string() }).collect();
            bar_chart(ui, &hist, &labels, vi, 200.0);

            let ui = &mut cols[1];
            ui.horizontal(|ui| {
                ui.strong("Where defects fall inside the plate");
                let cur = if app.cut.heat_lane == 0 { "All lanes".to_string() } else { format!("Lane {}", app.cut.heat_lane) };
                egui::ComboBox::from_id_salt("cut_heat_lane").selected_text(cur).show_ui(ui, |ui| {
                    ui.selectable_value(&mut app.cut.heat_lane, 0, "All lanes");
                    for k in 1..=nlanes {
                        ui.selectable_value(&mut app.cut.heat_lane, k, format!("Lane {}", k));
                    }
                });
            });
            if app.cut.heat_lane > nlanes {
                app.cut.heat_lane = 0;
            }
            ui.label(RichText::new("All plates on top of each other; X from the plate's left edge (as on the map), Y along the ribbon.").weak().small());
            let np = if app.cut.heat_lane == 0 { nplates } else { ncuts };
            heat_map(ui, &l, app.cut.cell, &r.hits, app.cut.heat_lane, np, vi);
        });
    });
    let _ = d;
}
