//! Advanced filter: Type × Class grid (like "Types - Classes" of the plant Data Viewer), with named presets.
//! A preset is {typeName: [class, ...]} keyed by NAME, so it works for every period. While a preset is active
//! it replaces the Type and Class tick boxes: a defect is shown only if its (Type, Class) cell is ticked.

use crate::app::{App, TcEditor};
use crate::util::fmt_int;
use eframe::egui::{self, RichText};
use std::collections::{BTreeMap, BTreeSet};

fn from_preset(p: &BTreeMap<String, Vec<String>>) -> BTreeMap<String, BTreeSet<u8>> {
    p.iter().map(|(t, cl)| (t.clone(), cl.iter().filter_map(|c| c.trim().parse().ok()).collect())).collect()
}

fn from_simple(app: &App) -> BTreeMap<String, BTreeSet<u8>> {
    let mut m = BTreeMap::new();
    let Some(d) = &app.d else { return m };
    let cls: BTreeSet<u8> = app.f.classes.iter().copied().filter(|k| app.f.class_on.get(k).copied().unwrap_or(false)).collect();
    for (t, n) in d.types.iter().enumerate() {
        if !n.is_empty() && app.f.type_on.get(t).copied().unwrap_or(false) {
            m.insert(n.clone(), cls.clone());
        }
    }
    m
}

fn to_obj(g: &BTreeMap<String, BTreeSet<u8>>) -> BTreeMap<String, Vec<String>> {
    g.iter().filter(|(_, s)| !s.is_empty()).map(|(n, s)| (n.clone(), s.iter().map(|c| c.to_string()).collect())).collect()
}

pub fn open(app: &mut App, name: Option<String>) {
    if app.d.is_none() {
        return;
    }
    let cur = name.filter(|n| app.tc_presets.contains_key(n));
    let grid = match &cur {
        Some(n) => from_preset(&app.tc_presets[n]),
        None => from_simple(app),
    };
    app.tc_ed = Some(TcEditor { cur, grid, dirty: false, only_period: false, name_input: None, msg: String::new() });
}

fn class_cols(app: &App) -> Vec<u8> {
    let mut s: BTreeSet<u8> = (0..=10).collect();
    s.extend(app.f.classes.iter().copied());
    for p in app.tc_presets.values() {
        for cl in p.values() {
            s.extend(cl.iter().filter_map(|c| c.trim().parse::<u8>().ok()));
        }
    }
    s.into_iter().collect()
}

pub fn window(app: &mut App, ctx: &egui::Context) {
    let Some(mut ed) = app.tc_ed.take() else { return };
    let Some(d) = app.d.clone() else { return };
    let vi = app.vi;
    let mut open = true;
    let mut close = false;
    let cols = class_cols(app);
    let mut cnt: BTreeMap<String, usize> = BTreeMap::new();
    for (t, n) in d.types.iter().enumerate() {
        if !n.is_empty() {
            *cnt.entry(n.clone()).or_default() += d.type_count[t];
        }
    }
    egui::Window::new(app.tr("Bộ lọc nâng cao — Type × Class", "Advanced filter — Type × Class"))
        .open(&mut open)
        .resizable(true)
        .default_size([900.0, 620.0])
        .show(ctx, |ui| {
            // ---- preset row
            ui.horizontal_wrapped(|ui| {
                let label = ed.cur.clone().unwrap_or_else(|| app.tr("(bộ lọc chưa lưu)", "(unsaved filter)").to_string());
                let mut pick: Option<Option<String>> = None;
                egui::ComboBox::from_id_salt("tcsel").selected_text(label).width(240.0).show_ui(ui, |ui| {
                    if ui.selectable_label(ed.cur.is_none(), app.tr("(bộ lọc chưa lưu)", "(unsaved filter)")).clicked() {
                        pick = Some(None);
                    }
                    for n in app.tc_presets.keys() {
                        let lab = if Some(n) == app.tc_active.as_ref() { format!("{}  ✓", n) } else { n.clone() };
                        if ui.selectable_label(ed.cur.as_ref() == Some(n), lab).clicked() {
                            pick = Some(Some(n.clone()));
                        }
                    }
                });
                if let Some(p) = pick {
                    if p != ed.cur {
                        if ed.dirty {
                            ed.msg = app.tr("Đã bỏ các thay đổi chưa lưu.", "Unsaved changes were discarded.").into();
                        }
                        ed.grid = match &p {
                            Some(n) => from_preset(&app.tc_presets[n]),
                            None => from_simple(app),
                        };
                        ed.cur = p;
                        ed.dirty = false;
                    }
                }
                if ui.button(app.tr("Mới…", "New…")).clicked() {
                    ed.name_input = Some(("new".into(), String::new()));
                }
                if ui.add_enabled(ed.cur.is_some(), egui::Button::new(app.tr("Đổi tên…", "Rename…"))).clicked() {
                    ed.name_input = Some(("rename".into(), ed.cur.clone().unwrap_or_default()));
                }
                if ui.add_enabled(ed.cur.is_some(), egui::Button::new(app.tr("Xóa", "Delete"))).clicked() {
                    ed.name_input = Some(("delete".into(), ed.cur.clone().unwrap_or_default()));
                }
                ui.checkbox(&mut ed.only_period, app.tr("Chỉ loại có trong period", "Only types in this period"));
            });
            // ---- name prompt (new / rename / save as) and delete confirmation, inline
            if let Some((kind, mut text)) = ed.name_input.take() {
                let mut keep = true;
                egui::Frame::new().fill(ui.visuals().faint_bg_color).inner_margin(6.0).corner_radius(4.0).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if kind == "delete" {
                            ui.label(format!("{} \"{}\"?", app.tr("Xóa bộ lọc", "Delete filter"), text));
                            if ui.button(app.tr("Xóa", "Delete")).clicked() {
                                app.tc_presets.remove(&text);
                                if app.tc_active.as_ref() == Some(&text) {
                                    app.tc_active = None;
                                }
                                ed.cur = None;
                                ed.grid = from_simple(app);
                                ed.dirty = false;
                                app.save_tc();
                                app.f.dirty = true;
                                keep = false;
                            }
                        } else {
                            ui.label(match kind.as_str() {
                                "new" => app.tr("Tên bộ lọc mới:", "New filter name:"),
                                "rename" => app.tr("Tên mới:", "New name:"),
                                _ => app.tr("Tên bộ lọc:", "Filter name:"),
                            });
                            let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(220.0));
                            r.request_focus();
                            let exists = app.tc_presets.contains_key(text.trim()) && Some(text.trim().to_string()) != ed.cur;
                            if exists {
                                ui.colored_label(crate::map::ERR, app.tr("Đã có bộ lọc tên này — OK sẽ ghi đè.", "A filter with this name exists — OK overwrites it."));
                            }
                            let ok = ui.button("OK").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                            let n = text.trim().to_string();
                            if ok && !n.is_empty() {
                                match kind.as_str() {
                                    "rename" => {
                                        if let Some(old) = ed.cur.clone() {
                                            if let Some(v) = app.tc_presets.remove(&old) {
                                                app.tc_presets.insert(n.clone(), v);
                                            }
                                            if app.tc_active.as_ref() == Some(&old) {
                                                app.tc_active = Some(n.clone());
                                            }
                                        }
                                    }
                                    "apply" => {
                                        app.tc_presets.insert(n.clone(), to_obj(&ed.grid));
                                        app.tc_active = Some(n.clone());
                                        close = true;
                                    }
                                    _ => {
                                        app.tc_presets.insert(n.clone(), to_obj(&ed.grid));
                                    }
                                }
                                ed.cur = Some(n);
                                ed.dirty = false;
                                app.save_tc();
                                app.f.dirty = true;
                                keep = false;
                            }
                        }
                        if ui.button(app.tr("Hủy", "Cancel")).clicked() {
                            keep = false;
                        }
                    });
                });
                if keep {
                    ed.name_input = Some((kind, text));
                }
            }
            ui.separator();
            // ---- grid
            let mut names: BTreeSet<String> = cnt.keys().cloned().collect();
            names.extend(ed.grid.keys().cloned());
            let mut names: Vec<String> = names.into_iter().filter(|n| !ed.only_period || cnt.contains_key(n)).collect();
            names.sort_by_key(|a| a.to_lowercase());
            let foot = 40.0;
            egui::ScrollArea::both().max_height(ui.available_height() - foot).auto_shrink([false, false]).show(ui, |ui| {
                egui::Grid::new("tcgrid").striped(true).spacing([6.0, 3.0]).show(ui, |ui| {
                    ui.strong("Type Name");
                    ui.label("");
                    ui.strong(app.tr("Số lỗi", "Defects"));
                    ui.label("");
                    ui.label("");
                    for k in &cols {
                        ui.strong(format!("Cl {}", k));
                    }
                    ui.end_row();
                    // fill / erase all, per column
                    if ui.small_button(app.tr("Tích hết", "Fill all")).clicked() {
                        for n in &names {
                            ed.grid.insert(n.clone(), cols.iter().copied().collect());
                        }
                        ed.dirty = true;
                    }
                    for _ in 0..4 {
                        ui.label("");
                    }
                    for &k in &cols {
                        if ui.small_button(app.tr("Tích", "Fill")).clicked() {
                            for n in &names {
                                ed.grid.entry(n.clone()).or_default().insert(k);
                            }
                            ed.dirty = true;
                        }
                    }
                    ui.end_row();
                    if ui.small_button(app.tr("Bỏ tích hết", "Erase all")).clicked() {
                        for n in &names {
                            ed.grid.remove(n);
                        }
                        ed.dirty = true;
                    }
                    for _ in 0..4 {
                        ui.label("");
                    }
                    for &k in &cols {
                        if ui.small_button(app.tr("Bỏ tích", "Erase")).clicked() {
                            for n in &names {
                                if let Some(g) = ed.grid.get_mut(n) {
                                    g.remove(&k);
                                }
                            }
                            ed.dirty = true;
                        }
                    }
                    ui.end_row();
                    for n in &names {
                        let c = cnt.get(n).copied().unwrap_or(0);
                        let mut lab = RichText::new(n);
                        if c == 0 {
                            lab = lab.weak();
                        }
                        ui.label(lab);
                        match d.types.iter().position(|x| x == n) {
                            Some(t) => {
                                crate::symbols::icon(ui, &app.type_symbol(t), egui::Color32::from_rgb(0xe8, 0xe8, 0xe8), 16.0);
                            }
                            None => {
                                ui.label("");
                            }
                        }
                        ui.label(if c > 0 { fmt_int(c as i64, vi) } else { String::new() });
                        if ui.small_button(app.tr("Tích", "Fill")).clicked() {
                            ed.grid.insert(n.clone(), cols.iter().copied().collect());
                            ed.dirty = true;
                        }
                        if ui.small_button(app.tr("Bỏ tích", "Erase")).clicked() {
                            ed.grid.remove(n);
                            ed.dirty = true;
                        }
                        for &k in &cols {
                            let mut on = ed.grid.get(n).map(|g| g.contains(&k)).unwrap_or(false);
                            if ui.checkbox(&mut on, "").changed() {
                                let g = ed.grid.entry(n.clone()).or_default();
                                if on {
                                    g.insert(k);
                                } else {
                                    g.remove(&k);
                                }
                                ed.dirty = true;
                            }
                        }
                        ui.end_row();
                    }
                });
            });
            ed.grid.retain(|_, g| !g.is_empty());
            // ---- footer
            ui.separator();
            ui.horizontal(|ui| {
                let mut n = 0usize;
                for i in 0..d.n {
                    if let Some(g) = ed.grid.get(&d.types[d.ty[i] as usize]) {
                        if g.contains(&d.cls[i]) {
                            n += 1;
                        }
                    }
                }
                ui.label(
                    RichText::new(format!(
                        "{} {} / {} {}{}{}",
                        app.tr("Bộ lọc này giữ", "This filter keeps"),
                        fmt_int(n as i64, vi),
                        fmt_int(d.n as i64, vi),
                        app.tr("lỗi của period", "defects of the period"),
                        if ed.dirty { format!(" · {}", app.tr("chưa lưu", "not saved")) } else { String::new() },
                        if ed.msg.is_empty() { String::new() } else { format!(" · {}", ed.msg) }
                    ))
                    .weak(),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let apply = ui.add(egui::Button::new(app.tr("Lưu & áp dụng", "Save & apply")).fill(ui.visuals().selection.bg_fill)).clicked();
                    let save = ui.button(app.tr("Lưu", "Save")).clicked();
                    if apply || save {
                        match ed.cur.clone() {
                            Some(n) => {
                                app.tc_presets.insert(n.clone(), to_obj(&ed.grid));
                                if apply {
                                    app.tc_active = Some(n);
                                    close = true;
                                }
                                ed.dirty = false;
                                app.save_tc();
                                app.f.dirty = true;
                            }
                            None => ed.name_input = Some((if apply { "apply" } else { "save" }.into(), String::new())),
                        }
                    }
                });
            });
        });
    if open && !close {
        app.tc_ed = Some(ed);
    }
}
