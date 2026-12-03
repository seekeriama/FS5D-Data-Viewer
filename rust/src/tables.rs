//! Data table tab: every MyISAM table of the period, paged, with a column filter, a BLOB viewer and CSV export.

use crate::app::App;
use crate::myisam::{Column as MCol, Value};
use crate::util::{fmt_bytes, fmt_int};
use eframe::egui::{self, RichText};
use egui_extras::{Column, TableBuilder};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

const PAGE: usize = 100;
const OPS: [&str; 7] = ["contains", "=", "!=", ">", "<", ">=", "<="];

#[derive(Default)]
pub struct TablesState {
    pub table: Option<String>,
    pub cols: Vec<(String, String, bool, bool)>, // name, sql type, blob, numeric
    pub show_schema: bool,
    pub offset: usize,
    pub fcol: String,
    pub fop: String,
    pub fval: String,
    /// active filter (col, op, val) and the matching rows
    pub filter: Option<(String, String, String)>,
    pub hits: Option<Arc<Vec<usize>>>,
    pub filtering: Option<Arc<AtomicU32>>,
    pub page: Option<(usize, u64, Vec<(usize, Vec<Value>)>)>,
    pub total: usize,
    pub loading: bool,
    pub err: Option<String>,
    pub gen: u64,
    pub blob: Option<Blob>,
    pub export_progress: Option<Arc<AtomicU32>>,
}

pub struct Blob {
    pub row: usize,
    pub col: String,
    pub data: Vec<u8>,
    pub fmt: u8, // 0 hex, 1 f64, 2 f32
}

/// Port of the Python _matcher: numeric compare for numeric columns, else text compare / contains.
pub fn matcher(c: &MCol, op: &str, val: &str) -> Box<dyn Fn(&Value) -> bool + Send + Sync> {
    if c.is_numeric() {
        if let Ok(v) = val.trim().parse::<f64>() {
            let op = op.to_string();
            if ["=", "!=", ">", "<", ">=", "<="].contains(&op.as_str()) {
                return Box::new(move |x: &Value| {
                    let x = x.as_f64();
                    match op.as_str() {
                        "=" => x == Some(v),
                        "!=" => x != Some(v),
                        ">" => x.map(|x| x > v).unwrap_or(false),
                        "<" => x.map(|x| x < v).unwrap_or(false),
                        ">=" => x.map(|x| x >= v).unwrap_or(false),
                        _ => x.map(|x| x <= v).unwrap_or(false),
                    }
                });
            }
        }
    }
    let s = val.to_lowercase();
    let raw = val.to_string();
    let op = op.to_string();
    Box::new(move |x: &Value| {
        if x.is_null() {
            return op == "!=";
        }
        let t = x.to_text();
        match op.as_str() {
            "=" => t.to_lowercase() == s,
            "!=" => t.to_lowercase() != s,
            ">" => t.as_str() > raw.as_str(),
            "<" => t.as_str() < raw.as_str(),
            ">=" => t.as_str() >= raw.as_str(),
            "<=" => t.as_str() <= raw.as_str(),
            _ => t.to_lowercase().contains(&s),
        }
    })
}

fn open_table(app: &mut App, t: &str) {
    let Some(p) = app.period.clone() else { return };
    let prog = app.tabs.export_progress.take();
    app.tabs = TablesState { export_progress: prog, ..Default::default() };
    app.tabs.fop = "contains".into();
    app.tabs.table = Some(t.to_string());
    match p.table(t) {
        Ok(tb) => {
            app.tabs.cols = tb.columns.iter().map(|c| (c.name.clone(), c.sql_type(), c.is_blob(), c.is_numeric())).collect();
            app.tabs.fcol = app.tabs.cols.first().map(|c| c.0.clone()).unwrap_or_default();
            app.tabs.total = tb.row_count();
        }
        Err(e) => app.tabs.err = Some(e),
    }
    load_page(app);
}

fn load_page(app: &mut App) {
    let (Some(p), Some(t)) = (app.period.clone(), app.tabs.table.clone()) else { return };
    app.tabs.gen += 1;
    let gen = app.tabs.gen;
    app.tabs.loading = true;
    let off = app.tabs.offset;
    let hits = app.tabs.hits.clone();
    app.spawn(
        move || -> Result<Vec<(usize, Vec<Value>)>, String> {
            let tb = p.table(&t)?;
            let mut rd = tb.reader()?;
            let sel: Vec<usize> = match &hits {
                Some(h) => h.iter().skip(off).take(PAGE).copied().collect(),
                None => (off..(off + PAGE).min(tb.row_count())).collect(),
            };
            sel.into_iter().map(|i| Ok((i, tb.row(&mut rd, i, false, None)?))).collect()
        },
        move |app, _, r| {
            if app.tabs.gen != gen {
                return;
            }
            app.tabs.loading = false;
            match r {
                Ok(v) => app.tabs.page = Some((off, gen, v)),
                Err(e) => app.tabs.err = Some(e),
            }
        },
    );
}

fn apply_filter(app: &mut App) {
    let (Some(p), Some(t)) = (app.period.clone(), app.tabs.table.clone()) else { return };
    app.tabs.offset = 0;
    if app.tabs.fval.is_empty() && app.tabs.fop == "contains" {
        app.tabs.filter = None;
        app.tabs.hits = None;
        app.tabs.total = p.table(&t).map(|t| t.row_count()).unwrap_or(0);
        load_page(app);
        return;
    }
    let key = (app.tabs.fcol.clone(), app.tabs.fop.clone(), app.tabs.fval.clone());
    app.tabs.filter = Some(key.clone());
    app.tabs.hits = None;
    app.tabs.page = None;
    app.tabs.gen += 1;
    let gen = app.tabs.gen;
    let prog = Arc::new(AtomicU32::new(0));
    app.tabs.filtering = Some(prog.clone());
    app.spawn(
        move || -> Result<Vec<usize>, String> {
            let tb = p.table(&t)?;
            let ci = tb.col_index(&key.0).ok_or("column?")?;
            let m = matcher(&tb.columns[ci], &key.1, &key.2);
            let mut rd = tb.scan_reader()?;
            let n = tb.row_count();
            let mut out = vec![];
            let blob = tb.columns[ci].is_blob();
            for i in 0..n {
                let v = if blob { tb.row(&mut rd, i, false, Some(&[ci]))? } else { tb.row_prefix(&mut rd, i, &[ci])? };
                if m(&v[0]) {
                    out.push(i);
                }
                if i % 4096 == 0 {
                    prog.store((i as f64 / n.max(1) as f64 * 1000.0) as u32, Ordering::Relaxed);
                }
            }
            Ok(out)
        },
        move |app, _, r| {
            if app.tabs.gen != gen {
                return;
            }
            app.tabs.filtering = None;
            match r {
                Ok(h) => {
                    app.tabs.total = h.len();
                    app.tabs.hits = Some(Arc::new(h));
                    load_page(app);
                }
                Err(e) => app.tabs.err = Some(e),
            }
        },
    );
}

fn open_blob(app: &mut App, row: usize, col: String) {
    let (Some(p), Some(t)) = (app.period.clone(), app.tabs.table.clone()) else { return };
    app.spawn(
        move || -> Result<Vec<u8>, String> {
            let tb = p.table(&t)?;
            let ci = tb.col_index(&col).ok_or("column?")?;
            let mut rd = tb.reader()?;
            Ok(tb.row(&mut rd, row, true, Some(&[ci]))?.remove(0).bytes().to_vec())
        },
        move |app, _, r| match r {
            Ok(data) => {
                let fmt = if data.len() % 8 == 0 && !data.is_empty() { 1 } else { 0 };
                app.tabs.blob = Some(Blob { row, col: String::new(), data, fmt });
            }
            Err(e) => app.tabs.err = Some(e),
        },
    );
    // the column name is filled in now so the window title is right even before the data arrives
    app.tabs.blob = None;
}

fn blob_window(app: &mut App, ctx: &egui::Context) {
    let Some(b) = &mut app.tabs.blob else { return };
    let mut open = true;
    let vi = app.vi;
    let title = format!("BLOB · {} {} · {}", if vi { "dòng" } else { "row" }, b.row, fmt_bytes(b.data.len() as u64, vi));
    egui::Window::new(title).id(egui::Id::new("blobwin")).open(&mut open).default_size([560.0, 420.0]).show(ctx, |ui| {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut b.fmt, 0, "hex");
            ui.selectable_value(&mut b.fmt, 1, "double (f64)");
            ui.selectable_value(&mut b.fmt, 2, "float (f32)");
            if ui.button(if vi { "Sao chép" } else { "Copy" }).clicked() {
                ctx.copy_text(blob_text(b));
            }
        });
        egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
            let s = blob_text(b);
            let mut s2 = s.as_str();
            ui.add(egui::TextEdit::multiline(&mut s2).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY));
        });
    });
    if !open {
        app.tabs.blob = None;
    }
}

fn blob_text(b: &Blob) -> String {
    match b.fmt {
        1 => b.data.chunks_exact(8).enumerate().map(|(k, c)| format!("{:>6}  {}", k, crate::myisam::fmt_repr(f64::from_le_bytes(c.try_into().unwrap())))).collect::<Vec<_>>().join("\n"),
        2 => b.data.chunks_exact(4).enumerate().map(|(k, c)| format!("{:>6}  {}", k, f32::from_le_bytes(c.try_into().unwrap()))).collect::<Vec<_>>().join("\n"),
        _ => {
            let d = &b.data[..b.data.len().min(4096)];
            let mut s = String::new();
            for (k, ch) in d.chunks(16).enumerate() {
                s += &format!("{:06x}  ", k * 16);
                for x in ch {
                    s += &format!("{:02x} ", x);
                }
                s.push('\n');
            }
            if b.data.len() > 4096 {
                s += "…";
            }
            s
        }
    }
}

pub fn ui(app: &mut App, ctx: &egui::Context, ui: &mut egui::Ui) {
    let vi = app.vi;
    blob_window(app, ctx);
    let summary = app.summary.clone();
    if app.tabs.table.is_none() {
        if let Some(t) = summary.iter().find(|t| t.name == "defect").or(summary.first()) {
            open_table(app, &t.name.clone());
        }
    }
    egui::SidePanel::left("tablelist").resizable(true).default_width(260.0).show_inside(ui, |ui| {
        ui.strong(app.tr("Bảng", "Tables"));
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for t in &summary {
                let sel = app.tabs.table.as_deref() == Some(t.name.as_str());
                let txt = format!("{}  ·  {}", t.name, fmt_int(t.rows as i64, vi));
                let r = ui.selectable_label(sel, if t.rows == 0 { RichText::new(txt).weak() } else { RichText::new(txt) });
                let r = r.on_hover_text(format!(
                    "{} {} · {} {} · {} · {}{}",
                    fmt_int(t.rows as i64, vi),
                    app.tr("dòng", "rows"),
                    t.columns,
                    app.tr("cột", "columns"),
                    if t.dynamic { "dynamic" } else { "fixed" },
                    fmt_bytes(t.size, vi),
                    t.error.as_ref().map(|e| format!("\n{}", e)).unwrap_or_default()
                ));
                if r.clicked() && !sel {
                    open_table(app, &t.name);
                }
            }
        });
    });
    egui::CentralPanel::default().show_inside(ui, |ui| {
        let Some(tn) = app.tabs.table.clone() else {
            ui.label(RichText::new(app.tr("Chọn một bảng bên trái.", "Pick a table on the left.")).weak());
            return;
        };
        ui.horizontal_wrapped(|ui| {
            ui.heading(&tn);
            ui.label(RichText::new(format!("{} {}", fmt_int(app.tabs.total as i64, vi), app.tr(if app.tabs.filter.is_some() { "dòng khớp" } else { "dòng" }, if app.tabs.filter.is_some() { "matching rows" } else { "rows" }))).weak());
            ui.checkbox(&mut app.tabs.show_schema, crate::app::tr(app.vi, "Cấu trúc", "Schema"));
            match &app.tabs.export_progress {
                Some(p) => {
                    let v = p.load(Ordering::Relaxed);
                    ui.add(egui::ProgressBar::new(v as f32 / 1000.0).desired_width(120.0).show_percentage());
                    if v >= 1000 {
                        app.tabs.export_progress = None;
                    }
                }
                None => {
                    if ui.button(app.tr("Xuất CSV cả bảng", "Export whole table to CSV")).clicked() {
                        crate::export::export_table(app, ctx, &tn);
                    }
                }
            }
        });
        if app.tabs.show_schema {
            egui::Grid::new("schema").striped(true).show(ui, |ui| {
                for (n, t, _, _) in &app.tabs.cols {
                    ui.label(n);
                    ui.label(RichText::new(t).weak().monospace());
                    ui.end_row();
                }
            });
            ui.separator();
        }
        // filter
        let mut go = false;
        ui.horizontal(|ui| {
            ui.label(app.tr("Lọc:", "Filter:"));
            egui::ComboBox::from_id_salt("fcol").selected_text(app.tabs.fcol.clone()).width(160.0).show_ui(ui, |ui| {
                for (n, ..) in app.tabs.cols.clone() {
                    ui.selectable_value(&mut app.tabs.fcol, n.clone(), n);
                }
            });
            let opl = |o: &str| if o == "contains" { if vi { "chứa" } else { "contains" }.to_string() } else { o.to_string() };
            egui::ComboBox::from_id_salt("fop").selected_text(opl(&app.tabs.fop)).width(80.0).show_ui(ui, |ui| {
                for o in OPS {
                    ui.selectable_value(&mut app.tabs.fop, o.to_string(), opl(o));
                }
            });
            let r = ui.add(egui::TextEdit::singleline(&mut app.tabs.fval).desired_width(180.0));
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                go = true;
            }
            if ui.button(app.tr("Áp dụng", "Apply")).clicked() {
                go = true;
            }
            if app.tabs.filter.is_some() && ui.button(app.tr("Bỏ lọc", "Clear")).clicked() {
                app.tabs.fval.clear();
                app.tabs.fop = "contains".into();
                go = true;
            }
            if let Some(p) = &app.tabs.filtering {
                ui.add(egui::ProgressBar::new(p.load(Ordering::Relaxed) as f32 / 1000.0).desired_width(120.0).show_percentage());
            }
        });
        if go {
            apply_filter(app);
        }
        // pager
        let total = app.tabs.total;
        let mut nav = None;
        ui.horizontal(|ui| {
            let off = app.tabs.offset;
            if ui.add_enabled(off > 0, egui::Button::new("⏮")).clicked() {
                nav = Some(0);
            }
            if ui.add_enabled(off > 0, egui::Button::new("◀")).clicked() {
                nav = Some(off.saturating_sub(PAGE));
            }
            ui.label(format!("{}–{} / {}", if total == 0 { 0 } else { off + 1 }, (off + PAGE).min(total), fmt_int(total as i64, vi)));
            if ui.add_enabled(off + PAGE < total, egui::Button::new("▶")).clicked() {
                nav = Some(off + PAGE);
            }
            if ui.add_enabled(off + PAGE < total, egui::Button::new("⏭")).clicked() {
                nav = Some((total.saturating_sub(1)) / PAGE * PAGE);
            }
            if app.tabs.loading {
                ui.spinner();
            }
        });
        if let Some(o) = nav {
            app.tabs.offset = o;
            load_page(app);
        }
        if let Some(e) = &app.tabs.err {
            ui.colored_label(egui::Color32::from_rgb(0xd0, 0x3b, 0x3b), e);
        }
        let Some((_, _, rows)) = &app.tabs.page else { return };
        let rows = rows.clone();
        let cols = app.tabs.cols.clone();
        let mut open = None;
        egui::ScrollArea::horizontal().auto_shrink([false, false]).show(ui, |ui| {
            TableBuilder::new(ui)
                .striped(true)
                .resizable(true)
                .column(Column::initial(60.0).at_least(40.0))
                .columns(Column::initial(110.0).at_least(40.0).clip(true), cols.len())
                .auto_shrink([false, false])
                .header(20.0, |mut h| {
                    h.col(|ui| {
                        ui.strong("#");
                    });
                    for (n, t, ..) in &cols {
                        h.col(|ui| {
                            ui.strong(n).on_hover_text(t);
                        });
                    }
                })
                .body(|body| {
                    body.rows(18.0, rows.len(), |mut row| {
                        let (i, r) = &rows[row.index()];
                        row.col(|ui| {
                            ui.label(RichText::new(i.to_string()).weak());
                        });
                        for (k, v) in r.iter().enumerate() {
                            row.col(|ui| {
                                if cols[k].2 {
                                    if let Value::BlobLen(n) = v {
                                        if *n > 0 && ui.link(format!("BLOB {}", fmt_bytes(*n as u64, vi))).clicked() {
                                            open = Some((*i, cols[k].0.clone()));
                                        } else if *n == 0 {
                                            ui.label(RichText::new("–").weak());
                                        }
                                        return;
                                    }
                                }
                                let s = v.to_text();
                                if cols[k].3 {
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        ui.label(s);
                                    });
                                } else {
                                    ui.label(s);
                                }
                            });
                        }
                    });
                });
        });
        if let Some((i, c)) = open {
            open_blob(app, i, c);
        }
    });
}
