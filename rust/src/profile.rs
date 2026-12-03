//! Profile tab: the profile_* tables (one measured profile across the ribbon per row).

use crate::app::{profile_label, App};
use crate::myisam::Value;
use crate::util::fmt_num;
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use egui_extras::{Column, TableBuilder};
use std::collections::HashMap;

const COLS: [&str; 10] = ["ProfileId", "Time", "PosYStart", "Channel", "Min", "Max", "Mean", "StdDev", "StartPos", "EndPos"];

pub struct Prof {
    pub fields: Vec<(String, Value)>,
    pub values: Vec<f64>,
    pub positions: Option<Vec<f64>>,
}

#[derive(Default)]
pub struct ProfState {
    pub table: Option<String>,
    pub rows: Option<Vec<Vec<Value>>>,
    pub loading: bool,
    pub err: Option<String>,
    pub sel: Option<usize>,
    pub prof: Option<(usize, Prof)>,
    pub prof_loading: bool,
    pub scroll_to: Option<usize>,
    /// Y scale per profile table: [profile chart, trend chart]; kept for the session only
    pub yscale: HashMap<String, [YScale; 2]>,
    /// Y range drawn last frame per chart (start values when switching to Manual)
    pub shown: [Option<(f64, f64)>; 2],
}

/// How the Y axis of a chart is scaled.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum YScale {
    /// full data range (min..max)
    #[default]
    Auto,
    /// data range without outliers (Tukey fences Q1 - 3 IQR .. Q3 + 3 IQR, clipped to the data)
    Robust,
    /// fixed Y min / Y max
    Manual(f64, f64),
}

const PROFILE: usize = 0;
const TREND: usize = 1;

fn f64s(b: &[u8]) -> Vec<f64> {
    b.chunks_exact(8).map(|c| f64::from_le_bytes(c.try_into().unwrap())).collect()
}

fn load_rows(app: &mut App, t: String) {
    let Some(p) = app.period.clone() else { return };
    app.prof.table = Some(t.clone());
    app.prof.rows = None;
    app.prof.sel = None;
    app.prof.prof = None;
    app.prof.err = None;
    app.prof.loading = true;
    let t2 = t.clone();
    app.spawn(
        move || -> Result<Vec<Vec<Value>>, String> {
            let tb = p.table(&t2)?;
            let ix: Vec<usize> = COLS.iter().map(|n| tb.col_index(n).unwrap_or(usize::MAX)).collect();
            let have: Vec<usize> = ix.iter().copied().filter(|&k| k != usize::MAX).collect();
            let mut rd = tb.scan_reader()?;
            let mut out = Vec::with_capacity(tb.row_count());
            for i in 0..tb.row_count() {
                let r = tb.row(&mut rd, i, false, Some(&have))?;
                let mut it = r.into_iter();
                out.push(ix.iter().map(|&k| if k == usize::MAX { Value::Null } else { it.next().unwrap_or(Value::Null) }).collect());
            }
            Ok(out)
        },
        move |app, _, r| {
            if app.prof.table.as_deref() != Some(t.as_str()) {
                return;
            }
            app.prof.loading = false;
            match r {
                Ok(v) => {
                    app.prof.rows = Some(v);
                    if app.prof.rows.as_ref().map(|r| !r.is_empty()).unwrap_or(false) {
                        select(app, 0);
                    }
                }
                Err(e) => app.prof.err = Some(e),
            }
        },
    );
}

fn select(app: &mut App, i: usize) {
    let (Some(p), Some(t)) = (app.period.clone(), app.prof.table.clone()) else { return };
    app.prof.sel = Some(i);
    app.prof.scroll_to = Some(i);
    if app.prof.prof.as_ref().map(|x| x.0) == Some(i) {
        return;
    }
    app.prof.prof_loading = true;
    app.spawn(
        move || -> Result<Prof, String> {
            let tb = p.table(&t)?;
            let mut rd = tb.reader()?;
            let r = tb.row(&mut rd, i, true, None)?;
            let mut fields = vec![];
            let (mut values, mut positions) = (vec![], None);
            for (c, v) in tb.columns.iter().zip(r) {
                match c.name.as_str() {
                    "Data" => values = f64s(v.bytes()),
                    "PosXorY" => {
                        let b = v.bytes();
                        if !b.is_empty() {
                            positions = Some(f64s(b))
                        }
                    }
                    _ => fields.push((c.name.clone(), v)),
                }
            }
            Ok(Prof { fields, values, positions })
        },
        move |app, _, r| {
            if app.prof.sel != Some(i) {
                return;
            }
            app.prof.prof_loading = false;
            match r {
                Ok(p) => app.prof.prof = Some((i, p)),
                Err(e) => app.prof.err = Some(e),
            }
        },
    );
}

fn nice_step(range: f64, target: f64) -> f64 {
    let raw = (range / target).max(1e-12);
    let p = 10f64.powf(raw.log10().floor());
    let f = raw / p;
    (if f < 1.5 { 1.0 } else if f < 3.0 { 2.0 } else if f < 7.0 { 5.0 } else { 10.0 }) * p
}

struct Axes {
    plot: Rect,
    x: (f64, f64),
    y: (f64, f64),
}
impl Axes {
    fn px(&self, x: f64, y: f64) -> Pos2 {
        Pos2::new(
            self.plot.left() + ((x - self.x.0) / (self.x.1 - self.x.0).max(1e-12)) as f32 * self.plot.width(),
            self.plot.bottom() - ((y - self.y.0) / (self.y.1 - self.y.0).max(1e-12)) as f32 * self.plot.height(),
        )
    }
}

fn axes(ui: &egui::Ui, p: &egui::Painter, rect: Rect, x: (f64, f64), y: (f64, f64), xlab: &dyn Fn(f64) -> String, vi: bool) -> Axes {
    let plot = Rect::from_min_max(Pos2::new(rect.left() + 64.0, rect.top() + 8.0), Pos2::new(rect.right() - 10.0, rect.bottom() - 22.0));
    let mut y = y;
    if y.1 - y.0 < 1e-12 {
        y = (y.0 - 1.0, y.1 + 1.0);
    }
    let a = Axes { plot, x, y };
    let grid = ui.visuals().widgets.noninteractive.bg_stroke.color;
    let tc = ui.visuals().weak_text_color();
    let f = egui::FontId::proportional(11.0);
    let st = nice_step(y.1 - y.0, 5.0);
    let mut v = (y.0 / st).ceil() * st;
    let dec = if st >= 1.0 { 0 } else { (-st.log10().floor()) as usize };
    while v <= y.1 + 1e-12 {
        let q = a.px(x.0, v);
        p.line_segment([Pos2::new(plot.left(), q.y), Pos2::new(plot.right(), q.y)], Stroke::new(1.0, grid));
        p.text(Pos2::new(plot.left() - 6.0, q.y), egui::Align2::RIGHT_CENTER, fmt_num(v, dec, vi), f.clone(), tc);
        v += st;
    }
    let sx = nice_step(x.1 - x.0, (plot.width() / 90.0).max(2.0) as f64);
    let mut v = (x.0 / sx).ceil() * sx;
    while v <= x.1 + 1e-12 {
        let q = a.px(v, y.0);
        p.line_segment([Pos2::new(q.x, plot.bottom()), Pos2::new(q.x, plot.bottom() + 4.0)], Stroke::new(1.0, grid));
        p.text(Pos2::new(q.x, rect.bottom() - 4.0), egui::Align2::CENTER_BOTTOM, xlab(v), f.clone(), tc);
        v += sx;
    }
    p.rect_stroke(plot, 0.0, Stroke::new(1.0, grid), egui::StrokeKind::Inside);
    a
}

fn padded((lo, hi): (f64, f64)) -> (f64, f64) {
    let pad = (hi - lo).abs() * 0.05;
    (lo - pad, hi + pad)
}

/// Range of the finite values without outliers: Tukey fences Q1 - 3 IQR .. Q3 + 3 IQR, clipped to min..max.
fn robust_range(v: &[f64]) -> Option<(f64, f64)> {
    let mut s: Vec<f64> = v.iter().copied().filter(|x| x.is_finite()).collect();
    if s.is_empty() {
        return None;
    }
    s.sort_by(f64::total_cmp);
    let q = |p: f64| {
        let i = p * (s.len() - 1) as f64;
        let (a, b) = (i.floor() as usize, i.ceil() as usize);
        s[a] + (s[b] - s[a]) * (i - a as f64)
    };
    let (q1, q3) = (q(0.25), q(0.75));
    let (min, max) = (s[0], s[s.len() - 1]);
    let iqr = q3 - q1;
    if !(iqr > 0.0) {
        return Some((min, max));
    }
    Some(((q1 - 3.0 * iqr).max(min), (q3 + 3.0 * iqr).min(max)))
}

/// Y range to draw for a scale mode; `full` is the data min..max, `robust` is only computed when needed.
fn resolve(sc: YScale, full: (f64, f64), robust: impl FnOnce() -> Option<(f64, f64)>) -> (f64, f64) {
    match sc {
        YScale::Auto => padded(full),
        YScale::Robust => padded(robust().unwrap_or(full)),
        YScale::Manual(a, b) => (a.min(b), a.max(b)),
    }
}

fn ysc(app: &App, w: usize) -> YScale {
    app.prof.table.as_ref().and_then(|t| app.prof.yscale.get(t)).map(|s| s[w]).unwrap_or_default()
}

fn set_ysc(app: &mut App, w: usize, s: YScale) {
    if let Some(t) = app.prof.table.clone() {
        app.prof.yscale.entry(t).or_default()[w] = s;
    }
}

/// Y scale controls of one chart; `shown` is the Y range drawn last frame (start values of Manual).
fn y_controls(app: &App, ui: &mut egui::Ui, w: usize, shown: Option<(f64, f64)>) -> Option<YScale> {
    let cur = ysc(app, w);
    let mut out = None;
    ui.label(RichText::new(app.tr("Trục Y:", "Y axis:")).weak());
    if ui.selectable_label(cur == YScale::Auto, "Auto").on_hover_text(app.tr("Theo toàn bộ dữ liệu (min…max)", "Full data range (min…max)")).clicked() {
        out = Some(YScale::Auto);
    }
    if ui
        .selectable_label(cur == YScale::Robust, app.tr("Bỏ ngoại lai", "Ignore outliers"))
        .on_hover_text(app.tr("Tự động, bỏ các điểm ngoài Q1 − 3·IQR … Q3 + 3·IQR", "Automatic, without the points outside Q1 − 3·IQR … Q3 + 3·IQR"))
        .clicked()
    {
        out = Some(YScale::Robust);
    }
    let manual = matches!(cur, YScale::Manual(..));
    if ui.selectable_label(manual, app.tr("Thủ công", "Manual")).on_hover_text(app.tr("Nhập Y min / Y max", "Enter Y min / Y max")).clicked() && !manual {
        if let Some((a, b)) = shown {
            out = Some(YScale::Manual(a, b));
        }
    }
    if let YScale::Manual(mut a, mut b) = cur {
        let sp = ((b - a).abs() * 0.005).max(1e-6);
        ui.label("Y min");
        let c1 = ui.add(egui::DragValue::new(&mut a).speed(sp).max_decimals(4)).changed();
        ui.label("Y max");
        let c2 = ui.add(egui::DragValue::new(&mut b).speed(sp).max_decimals(4)).changed();
        if c1 || c2 {
            out = Some(YScale::Manual(a, b));
        }
    }
    ui.label(RichText::new(app.tr("Alt + lăn chuột: zoom Y · kéo: dời Y · nhấp đúp: Auto", "Alt + wheel: zoom Y · drag: pan Y · double-click: Auto")).weak().small());
    out
}

/// Alt + wheel zooms Y around the pointer, a drag pans Y, a double-click goes back to Auto.
/// `y` is the Y range drawn this frame.
fn y_interact(ui: &egui::Ui, resp: &egui::Response, plot: Rect, y: (f64, f64)) -> Option<YScale> {
    if resp.double_clicked() {
        return Some(YScale::Auto);
    }
    let range = y.1 - y.0;
    if !(range > 0.0) {
        return None;
    }
    if let Some(hp) = resp.hover_pos() {
        let (scroll, alt) = ui.input(|i| (i.raw_scroll_delta, i.modifiers.alt));
        let d = scroll.y + scroll.x;
        if alt && d != 0.0 && plot.contains(hp) {
            let f = if d > 0.0 { 0.8 } else { 1.25 };
            let fy = (((plot.bottom() - hp.y) / plot.height()) as f64).clamp(0.0, 1.0);
            let yc = y.0 + fy * range;
            let nh = range * f;
            return Some(YScale::Manual(yc - fy * nh, yc + (1.0 - fy) * nh));
        }
    }
    if resp.dragged_by(egui::PointerButton::Primary) {
        let dy = resp.drag_delta().y as f64;
        if dy != 0.0 {
            let s = dy / plot.height().max(1.0) as f64 * range;
            return Some(YScale::Manual(y.0 + s, y.1 + s));
        }
    }
    None
}

pub fn ui(app: &mut App, ctx: &egui::Context, ui: &mut egui::Ui) {
    let vi = app.vi;
    let tables: Vec<(String, u64)> = app.summary.iter().filter(|t| t.name.starts_with("profile_") && t.rows > 0).map(|t| (t.name.clone(), t.rows)).collect();
    if tables.is_empty() {
        ui.label(RichText::new(app.tr("Period này không có bảng profile nào có dữ liệu.", "This period has no profile table with data.")).weak());
        return;
    }
    if app.prof.table.as_ref().map(|t| !tables.iter().any(|x| &x.0 == t)).unwrap_or(true) && !app.prof.loading {
        load_rows(app, tables[0].0.clone());
    }
    ui.horizontal(|ui| {
        ui.label(app.tr("Bảng profile:", "Profile table:"));
        let cur = app.prof.table.clone().unwrap_or_default();
        let mut pick = None;
        egui::ComboBox::from_id_salt("proftab").selected_text(profile_label(&cur)).width(240.0).show_ui(ui, |ui| {
            for (t, n) in &tables {
                if ui.selectable_label(*t == cur, format!("{}  ({} {})", profile_label(t), crate::util::fmt_int(*n as i64, vi), app.tr("dòng", "rows"))).clicked() {
                    pick = Some(t.clone());
                }
            }
        });
        if let Some(t) = pick {
            if t != cur {
                load_rows(app, t);
            }
        }
        ui.label(RichText::new(&cur).weak().small());
        ui.label(RichText::new(app.tr("↑/↓ để chuyển dòng", "↑/↓ to move between rows")).weak().small());
    });
    if let Some(e) = &app.prof.err {
        ui.colored_label(Color32::from_rgb(0xd0, 0x3b, 0x3b), e);
    }
    let Some(rows) = app.prof.rows.clone() else {
        ui.spinner();
        return;
    };
    // keyboard: up/down moves the selected row
    if !ctx.wants_keyboard_input() && !rows.is_empty() {
        let (up, down) = ctx.input(|i| (i.key_pressed(egui::Key::ArrowUp), i.key_pressed(egui::Key::ArrowDown)));
        let cur = app.prof.sel.unwrap_or(0);
        if up && cur > 0 {
            select(app, cur - 1);
        }
        if down && cur + 1 < rows.len() {
            select(app, cur + 1);
        }
    }
    egui::SidePanel::left("proflist").resizable(true).default_width(430.0).show_inside(ui, |ui| {
        let scroll = app.prof.scroll_to.take();
        let mut clicked = None;
        let mut tb = TableBuilder::new(ui)
            .striped(true)
            .sense(Sense::click())
            .column(Column::initial(60.0))
            .column(Column::initial(140.0))
            .columns(Column::initial(70.0).at_least(40.0), 3)
            .auto_shrink([false, false]);
        if let Some(i) = scroll {
            tb = tb.scroll_to_row(i, None);
        }
        tb.header(20.0, |mut h| {
            for n in ["ID", "Time", "Mean", "Min", "Max"] {
                h.col(|ui| {
                    ui.strong(n);
                });
            }
        })
        .body(|body| {
            body.rows(18.0, rows.len(), |mut row| {
                let i = row.index();
                let r = &rows[i];
                row.set_selected(app.prof.sel == Some(i));
                row.col(|ui| {
                    ui.label(r[0].to_text());
                });
                row.col(|ui| {
                    ui.label(r[1].to_text());
                });
                for k in [6, 4, 5] {
                    row.col(|ui| {
                        ui.label(r[k].as_f64().map(|v| fmt_num(v, 3, vi)).unwrap_or_default());
                    });
                }
                if row.response().clicked() {
                    clicked = Some(i);
                }
            });
        });
        if let Some(i) = clicked {
            select(app, i);
        }
    });
    egui::CentralPanel::default().show_inside(ui, |ui| {
        // Y scale changes are collected while app.prof.prof is borrowed and applied at the end
        let mut yset: Vec<(usize, YScale)> = vec![];
        let mut shown = app.prof.shown;
        // Alt + wheel zooms a chart's Y axis, so the page must not scroll then
        let alt = ui.input(|i| i.modifiers.alt);
        egui::ScrollArea::vertical().auto_shrink([false, false]).enable_scrolling(!alt).show(ui, |ui| {
            // profile of the selected row
            match &app.prof.prof {
                Some((i, pr)) if Some(*i) == app.prof.sel => {
                    let r = &rows[*i];
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(format!("{} #{}", app.tr("Profile", "Profile"), r[0].to_text()));
                        ui.label(r[1].to_text());
                        for (k, n) in [(6, "Mean"), (4, "Min"), (5, "Max"), (7, "StdDev")] {
                            if let Some(v) = r[k].as_f64() {
                                ui.label(format!("{} {}", n, fmt_num(v, 3, vi)));
                            }
                        }
                        ui.label(RichText::new(format!("{} {}", pr.values.len(), app.tr("điểm", "points"))).weak());
                    });
                    ui.horizontal_wrapped(|ui| {
                        if let Some(s) = y_controls(app, ui, PROFILE, shown[PROFILE]) {
                            yset.push((PROFILE, s));
                        }
                    });
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 300.0), Sense::click_and_drag());
                    let p = ui.painter_at(rect);
                    let n = pr.values.len();
                    if n > 0 {
                        let xs: Vec<f64> = match &pr.positions {
                            Some(ps) if ps.len() == n => ps.clone(),
                            _ => {
                                let (s, e) = (r[8].as_f64().unwrap_or(0.0), r[9].as_f64().unwrap_or(n as f64 - 1.0));
                                (0..n).map(|k| if n > 1 { s + (e - s) * k as f64 / (n - 1) as f64 } else { s }).collect()
                            }
                        };
                        let fin = |v: &&f64| v.is_finite();
                        let xmin = xs.iter().filter(fin).cloned().fold(f64::INFINITY, f64::min);
                        let xmax = xs.iter().filter(fin).cloned().fold(f64::NEG_INFINITY, f64::max);
                        let (mut ymin, mut ymax) = (r[4].as_f64().unwrap_or(f64::NAN), r[5].as_f64().unwrap_or(f64::NAN));
                        if !(ymin.is_finite() && ymax.is_finite() && ymax > ymin) {
                            ymin = pr.values.iter().filter(fin).cloned().fold(f64::INFINITY, f64::min);
                            ymax = pr.values.iter().filter(fin).cloned().fold(f64::NEG_INFINITY, f64::max);
                        }
                        let yr = resolve(ysc(app, PROFILE), (ymin, ymax), || robust_range(&pr.values));
                        let a = axes(ui, &p, rect, (xmin, xmax.max(xmin + 1e-9)), yr, &|v| fmt_num(v, 0, vi), vi);
                        shown[PROFILE] = Some(a.y);
                        if let Some(s) = y_interact(ui, &resp, a.plot, a.y) {
                            yset.push((PROFILE, s));
                        }
                        // data drawn inside the plot only (a manual Y range may cut it)
                        let pc = p.with_clip_rect(a.plot);
                        let col = ui.visuals().hyperlink_color;
                        // at most ~2 points per pixel: min/max per column
                        let pts: Vec<Pos2> = xs.iter().zip(&pr.values).filter(|(x, y)| x.is_finite() && y.is_finite()).map(|(&x, &y)| a.px(x, y)).collect();
                        pc.add(egui::Shape::line(pts, Stroke::new(1.2, col)));
                        if let Some(h) = resp.hover_pos() {
                            if a.plot.contains(h) {
                                let xv = a.x.0 + ((h.x - a.plot.left()) / a.plot.width()) as f64 * (a.x.1 - a.x.0);
                                let k = xs.iter().enumerate().filter(|(_, x)| x.is_finite()).min_by(|a, b| (a.1 - xv).abs().total_cmp(&(b.1 - xv).abs())).map(|x| x.0);
                                if let Some(k) = k {
                                    let q = a.px(xs[k], pr.values[k]);
                                    pc.circle_filled(q, 3.5, col);
                                    let (x, y) = (xs[k], pr.values[k]);
                                    resp.on_hover_text_at_pointer(format!("{} {}\n{} {}", app.tr("Vị trí", "Position"), fmt_num(x, 1, vi), app.tr("Giá trị", "Value"), fmt_num(y, 4, vi)));
                                }
                            }
                        }
                    } else {
                        p.text(rect.center(), egui::Align2::CENTER_CENTER, app.tr("Dòng này không có dữ liệu profile.", "This row has no profile data."), egui::FontId::proportional(13.0), ui.visuals().weak_text_color());
                    }
                    egui::CollapsingHeader::new(app.tr("Các trường của dòng", "Row fields")).id_salt("proffields").show(ui, |ui| {
                        egui::Grid::new("pfg").striped(true).show(ui, |ui| {
                            for (k, v) in &pr.fields {
                                ui.label(RichText::new(k).weak());
                                ui.label(v.to_text());
                                ui.end_row();
                            }
                        });
                    });
                }
                _ => {
                    if app.prof.prof_loading {
                        ui.spinner();
                    }
                }
            }
            ui.add_space(10.0);
            // Mean trend with Min..Max band; click selects the nearest row
            ui.horizontal_wrapped(|ui| {
                ui.strong(app.tr("Xu hướng Mean (dải Min…Max) theo thứ tự đo", "Mean trend (Min…Max band) in measuring order"));
                ui.add_space(16.0);
                if let Some(s) = y_controls(app, ui, TREND, shown[TREND]) {
                    yset.push((TREND, s));
                }
            });
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 220.0), Sense::click_and_drag());
            let p = ui.painter_at(rect);
            let n = rows.len();
            let fin = |v: &f64| v.is_finite();
            let mean: Vec<f64> = rows.iter().map(|r| r[6].as_f64().unwrap_or(f64::NAN)).collect();
            let mn: Vec<f64> = rows.iter().map(|r| r[4].as_f64().unwrap_or(f64::NAN)).collect();
            let mx: Vec<f64> = rows.iter().map(|r| r[5].as_f64().unwrap_or(f64::NAN)).collect();
            let lo = mn.iter().chain(&mean).copied().filter(fin).fold(f64::INFINITY, f64::min);
            let hi = mx.iter().chain(&mean).copied().filter(fin).fold(f64::NEG_INFINITY, f64::max);
            if n > 0 && lo.is_finite() && hi.is_finite() {
                let yr = resolve(ysc(app, TREND), (lo, hi), || {
                    // the band's low side from Min, high side from Max, each without its own outliers
                    let (l, h) = (robust_range(&mn)?, robust_range(&mx)?);
                    let m = robust_range(&mean).unwrap_or((l.0, h.1));
                    Some((l.0.min(m.0), h.1.max(m.1)))
                });
                let rr = rows.clone();
                let a = axes(ui, &p, rect, (0.0, (n.max(2) - 1) as f64), yr, &|v| {
                    let k = v.round() as usize;
                    rr.get(k).map(|r| {
                        let s = r[1].to_text();
                        s.get(11..16).map(|x| x.to_string()).unwrap_or(s)
                    }).unwrap_or_default()
                }, vi);
                shown[TREND] = Some(a.y);
                if let Some(s) = y_interact(ui, &resp, a.plot, a.y) {
                    yset.push((TREND, s));
                }
                let p = p.with_clip_rect(a.plot);
                let band = ui.visuals().hyperlink_color.gamma_multiply(0.18);
                // band as vertical segments (works for any n)
                let step = ((n as f32) / a.plot.width()).max(1.0) as usize;
                let mut k = 0;
                while k < n {
                    let e = (k + step).min(n);
                    let l = mn[k..e].iter().copied().filter(fin).fold(f64::INFINITY, f64::min);
                    let h = mx[k..e].iter().copied().filter(fin).fold(f64::NEG_INFINITY, f64::max);
                    if l.is_finite() && h.is_finite() {
                        let x = a.px(k as f64, 0.0).x;
                        let w = (a.plot.width() / n as f32 * step as f32).max(1.0);
                        p.rect_filled(Rect::from_min_max(Pos2::new(x - w / 2.0, a.px(0.0, h).y), Pos2::new(x + w / 2.0, a.px(0.0, l).y)), 0.0, band);
                    }
                    k = e;
                }
                let pts: Vec<Pos2> = mean.iter().enumerate().filter(|(_, v)| v.is_finite()).map(|(k, &v)| a.px(k as f64, v)).collect();
                p.add(egui::Shape::line(pts, Stroke::new(1.3, ui.visuals().hyperlink_color)));
                if let Some(s) = app.prof.sel {
                    let x = a.px(s as f64, 0.0).x;
                    p.line_segment([Pos2::new(x, a.plot.top()), Pos2::new(x, a.plot.bottom())], Stroke::new(1.5, Color32::from_rgb(0xd9, 0x59, 0x26)));
                }
                let hov = resp.hover_pos();
                let clicked = resp.clicked();
                if let Some(h) = hov {
                    if a.plot.contains(h) {
                        let k = (((h.x - a.plot.left()) / a.plot.width()) as f64 * (n.max(2) - 1) as f64).round().clamp(0.0, (n - 1) as f64) as usize;
                        let r = &rows[k];
                        let tip = format!(
                            "#{}  {}\nMean {}  Min {}  Max {}",
                            r[0].to_text(),
                            r[1].to_text(),
                            fmt_num(mean[k], 3, vi),
                            fmt_num(mn[k], 3, vi),
                            fmt_num(mx[k], 3, vi)
                        );
                        resp.on_hover_text_at_pointer(tip);
                        if clicked {
                            select(app, k);
                        }
                    }
                }
            }
        });
        app.prof.shown = shown;
        for (w, s) in yset {
            set_ysc(app, w, s);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn robust_range_drops_outliers() {
        let mut v: Vec<f64> = (0..100).map(|k| 70.0 + (k % 10) as f64 * 0.5).collect();
        v.push(-100.0);
        v.push(f64::NAN);
        let (lo, hi) = robust_range(&v).unwrap();
        assert!(lo > 50.0 && lo <= 70.0, "lo {lo}");
        assert_eq!(hi, 74.5);
    }

    #[test]
    fn robust_range_edge_cases() {
        assert_eq!(robust_range(&[]), None);
        assert_eq!(robust_range(&[f64::NAN]), None);
        assert_eq!(robust_range(&[5.0, 5.0, 5.0, -1.0]), Some((-1.0, 5.0)));
    }

    #[test]
    fn resolve_modes() {
        assert_eq!(resolve(YScale::Auto, (0.0, 100.0), || None), (-5.0, 105.0));
        assert_eq!(resolve(YScale::Robust, (0.0, 100.0), || Some((10.0, 20.0))), (9.5, 20.5));
        assert_eq!(resolve(YScale::Robust, (0.0, 100.0), || None), (-5.0, 105.0));
        assert_eq!(resolve(YScale::Manual(80.0, 40.0), (0.0, 100.0), || None), (40.0, 80.0));
    }
}
