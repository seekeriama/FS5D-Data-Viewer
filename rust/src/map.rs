//! Rolling Defect Map tab: filter panel, map, defect detail and the defects list.

use crate::app::{App, ImgSet, View, YMode};
use crate::myisam::Value;
use crate::plate;
use crate::symbols;
use crate::util::{clock, date_dmy, fmt_int, fmt_num};
use eframe::egui::{self, epaint::Mesh, Color32, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use egui_extras::{Column, TableBuilder};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

const MAP_BG: Color32 = Color32::from_rgb(0x6b, 0x6b, 0x6b);
const MAP_ROI: Color32 = Color32::from_rgb(0x8a, 0x8a, 0x8a);
const NEUTRAL_SYM: Color32 = Color32::from_rgb(0xe8, 0xe8, 0xe8);
const KN_OUTER: Color32 = Color32::from_rgb(0xf0, 0xdc, 0x00);
const KN_INNER: Color32 = Color32::from_rgb(0xff, 0x8f, 0xe8);
const SEL_YELLOW: Color32 = Color32::from_rgb(0xf0, 0xdc, 0x00);
pub const ERR: Color32 = Color32::from_rgb(0xe6, 0x67, 0x67);
const M_L: f32 = 64.0;
const M_R: f32 = 18.0;
const M_T: f32 = 8.0;
const M_B: f32 = 30.0;
const VS_W: f32 = 16.0;

// ---------------------------------------------------------------- filter

/// "HH:MM" (also "H", "HH", "HHMM", "H:MM") -> seconds of day. None = empty, Some(None) = invalid.
pub fn parse_hhmm(v: &str) -> Option<Option<f64>> {
    let v = v.trim();
    if v.is_empty() {
        return None;
    }
    let (h, m) = if let Some((a, b)) = v.split_once(':') {
        (a.to_string(), b.to_string())
    } else if v.len() > 2 {
        (v[..v.len() - 2].to_string(), v[v.len() - 2..].to_string())
    } else {
        (v.to_string(), String::new())
    };
    let h: u32 = match h.parse() {
        Ok(x) => x,
        Err(_) => return Some(None),
    };
    let m: u32 = if m.is_empty() { 0 } else { m.parse().unwrap_or(99) };
    if h < 24 && m < 60 && v.len() <= 5 {
        Some(Some((h * 3600 + m * 60) as f64))
    } else {
        Some(None)
    }
}

/// clock time -> seconds from the period start; the occurrence closest to [0, tmax] (a period may span midnight).
fn hhmm_to_rel(app: &App, sec: f64) -> f64 {
    let d = app.d.as_ref().unwrap();
    let sod = d.t0.rem_euclid(86400.0);
    let base = sec - sod;
    let tmax = d.tmax as f64;
    let dist = |x: f64| if x < 0.0 { -x } else if x > tmax { x - tmax } else { 0.0 };
    [base - 86400.0, base, base + 86400.0].into_iter().fold(base - 86400.0, |a, b| if dist(b) < dist(a) { b } else { a })
}

/// Type index -> allowed classes, while an advanced Type x Class preset is active.
pub fn tc_allow(app: &App) -> Option<Vec<Option<HashSet<u8>>>> {
    let name = app.tc_active.as_ref()?;
    let pr = app.tc_presets.get(name)?;
    let d = app.d.as_ref()?;
    let low: HashMap<String, &Vec<String>> = pr.iter().map(|(k, v)| (k.to_lowercase(), v)).collect();
    Some(
        d.types
            .iter()
            .map(|n| {
                low.get(&n.to_lowercase()).filter(|cl| !cl.is_empty()).map(|cl| cl.iter().filter_map(|c| c.trim().parse::<u8>().ok()).collect())
            })
            .collect(),
    )
}

pub fn apply_filter(app: &mut App) {
    let Some(d) = app.d.clone() else { return };
    app.f.dirty = false;
    let n = d.n;
    let mut m = vec![false; n];
    let smin: f32 = app.f.size_min.trim().replace(',', ".").parse().unwrap_or(0.0);
    let t1 = parse_hhmm(&app.f.t1).flatten().map(|s| hhmm_to_rel(app, s));
    let mut t2 = parse_hhmm(&app.f.t2).flatten().map(|s| hhmm_to_rel(app, s));
    if let (Some(a), Some(b)) = (t1, t2) {
        if b < a {
            t2 = Some(b + 86400.0);
        }
    }
    let cam_all = app.f.cam_on.values().all(|&x| x);
    let mut cam_ok = [false; 256];
    for (&k, &on) in &app.f.cam_on {
        cam_ok[k as usize] = on;
    }
    let lane_all = app.f.lane_on.values().all(|&x| x);
    let mut lane_ok = [false; 16];
    for (&k, &on) in &app.f.lane_on {
        lane_ok[(k & 15) as usize] = on;
    }
    let kn = app.k.clone();
    let plate: &[u32] = kn.as_ref().map(|k| k.plate.as_slice()).unwrap_or(&[]);
    let mut cls_ok = [false; 256];
    for (&k, &on) in &app.f.class_on {
        cls_ok[k as usize] = on;
    }
    let tca = tc_allow(app);
    let mut cnt = 0;
    for i in 0..n {
        let t = d.ty[i] as usize;
        if let Some(a) = &tca {
            match &a[t] {
                Some(s) if s.contains(&d.cls[i]) => {}
                _ => continue,
            }
        } else if !app.f.type_on.get(t).copied().unwrap_or(false) || !cls_ok[d.cls[i] as usize] {
            continue;
        }
        if smin > 0.0 && d.w[i].max(d.l[i]) < smin {
            continue;
        }
        if !cam_all && !cam_ok[d.cam[i] as usize] {
            continue;
        }
        if !lane_all && !lane_ok[plate.get(i).map(|&c| (c & 15) as usize).unwrap_or(0)] {
            continue;
        }
        let tt = d.t[i] as f64;
        if let Some(a) = t1 {
            if tt < a {
                continue;
            }
        }
        if let Some(b) = t2 {
            if tt >= b {
                continue;
            }
        }
        m[i] = true;
        cnt += 1;
    }
    app.f.mask = m;
    app.f.count = cnt;
    app.f.trange = (t1, t2);
    app.f.version += 1;
    app.m.visible_key = None;
    app.m.raster = None;
    app.mos.dirty = true;
}

fn reset_filter(app: &mut App) {
    if app.tc_active.is_some() {
        app.tc_active = None;
        app.st.set("tc_active", serde_json::Value::Null);
    }
    app.apply_default_types();
    app.f.class_on.values_mut().for_each(|v| *v = true);
    app.f.cam_on.values_mut().for_each(|v| *v = true);
    app.f.lane_on.values_mut().for_each(|v| *v = true);
    app.f.hilite.clear();
    app.f.size_min.clear();
    app.f.t1.clear();
    app.f.t2.clear();
    app.f.dirty = true;
}

/// Format typing in the time boxes: "1330" -> "13:30", "930" -> "9:30".
fn format_hhmm(raw: &str) -> String {
    let v: String = raw.chars().filter(|c| c.is_ascii_digit() || *c == ':').collect();
    if let Some((h, rest)) = v.split_once(':') {
        let r: String = rest.chars().filter(|c| c.is_ascii_digit()).take(2).collect();
        return format!("{}:{}", &h[..h.len().min(2)], r);
    }
    let d: String = v.chars().take(4).collect();
    if d.len() < 2 {
        return d;
    }
    let hl = if d[..2].parse::<u32>().unwrap_or(0) > 23 { 1 } else { 2 };
    if d.len() <= hl {
        d
    } else {
        format!("{}:{}", &d[..hl], &d[hl..(hl + 2).min(d.len())])
    }
}

/// Char position just after the n-th digit of `s` (0 -> start; past the end -> end).
fn cursor_after_digits(s: &str, n: usize) -> usize {
    if n == 0 {
        return 0;
    }
    let mut seen = 0;
    for (i, c) in s.chars().enumerate() {
        if c.is_ascii_digit() {
            seen += 1;
            if seen == n {
                return i + 1;
            }
        }
    }
    s.chars().count()
}

/// Filter panel (shared by the Map and Mosaic tabs).
pub fn filter_panel(app: &mut App, ui: &mut egui::Ui) {
    let Some(d) = app.d.clone() else { return };
    let vi = app.vi;
    ui.horizontal(|ui| {
        ui.strong(app.tr("Bộ lọc", "Filters"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button(app.tr("Đặt lại", "Reset")).clicked() {
                reset_filter(app);
            }
            if ui
                .small_button(app.tr("Nâng cao…", "Advanced…"))
                .on_hover_text(app.tr(
                    "Bộ lọc nâng cao: chọn Class cho từng loại lỗi (Type × Class), lưu thành bộ lọc có tên",
                    "Advanced filter: pick the classes for each defect type (Type × Class), saved as a named filter",
                ))
                .clicked()
            {
                crate::tc::open(app, app.tc_active.clone());
            }
        });
    });
    ui.separator();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        let tc_on = app.tc_active.is_some();
        if let Some(name) = app.tc_active.clone() {
            egui::Frame::new().fill(ui.visuals().selection.bg_fill.gamma_multiply(0.4)).corner_radius(4.0).inner_margin(6.0).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("{}:", app.tr("Bộ lọc nâng cao", "Advanced filter")));
                    ui.strong(&name);
                });
                ui.horizontal(|ui| {
                    if ui.small_button(app.tr("Sửa", "Edit")).clicked() {
                        crate::tc::open(app, Some(name.clone()));
                    }
                    if ui.small_button(app.tr("Tắt", "Off")).clicked() {
                        app.tc_active = None;
                        app.st.set("tc_active", serde_json::Value::Null);
                        app.f.dirty = true;
                    }
                });
            });
            ui.add_space(4.0);
        }
        // ---- types
        ui.add_enabled_ui(!tc_on, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(app.tr("Loại lỗi (Type)", "Defect type")).small().strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button(app.tr("tất cả / bỏ", "all / none")).clicked() {
                        let all = !app.f.type_on.iter().all(|&x| x);
                        app.f.type_on.iter_mut().for_each(|x| *x = all);
                        app.f.dirty = true;
                    }
                });
            });
            for &t in &app.f.type_rank.clone() {
                ui.horizontal(|ui| {
                    let mut on = app.f.type_on[t];
                    if ui.checkbox(&mut on, "").changed() {
                        app.f.type_on[t] = on;
                        app.f.dirty = true;
                    }
                    symbols::icon(ui, &app.type_symbol(t), NEUTRAL_SYM, 16.0);
                    let name = if d.types[t].is_empty() { app.tr("(trống)", "(empty)").to_string() } else { d.types[t].clone() };
                    if ui.add(egui::Label::new(name).truncate().sense(Sense::click())).clicked() {
                        app.f.type_on[t] = !app.f.type_on[t];
                        app.f.dirty = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(fmt_int(d.type_count[t] as i64, vi)).weak().small());
                    });
                });
            }
            ui.add_space(6.0);
            // ---- classes
            ui.horizontal(|ui| {
                ui.label(RichText::new("Class").small().strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button(app.tr("tất cả / bỏ", "all / none")).clicked() {
                        let all = !app.f.class_on.values().all(|&x| x);
                        app.f.class_on.values_mut().for_each(|x| *x = all);
                        app.f.dirty = true;
                    }
                });
            });
            ui.horizontal_wrapped(|ui| {
                for k in app.f.classes.clone() {
                    let mut on = app.f.class_on[&k];
                    let c = app.class_color(k);
                    ui.allocate_ui_with_layout(egui::vec2(50.0, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        if ui.checkbox(&mut on, "").on_hover_text(format!("{} {}", fmt_int(app.f.class_count[&k] as i64, vi), app.tr("lỗi", "defects"))).changed() {
                            app.f.class_on.insert(k, on);
                            app.f.dirty = true;
                        }
                        swatch(ui, c);
                        ui.label(k.to_string());
                    });
                    ui.add_space(4.0);
                }
            });
        });
        ui.add_space(6.0);
        // ---- size
        ui.label(RichText::new(app.tr("Kích thước (mm)", "Size (mm)")).small().strong());
        ui.horizontal(|ui| {
            ui.label("≥");
            if ui.add(egui::TextEdit::singleline(&mut app.f.size_min).desired_width(70.0).hint_text("0")).changed() {
                app.f.dirty = true;
            }
            ui.label(RichText::new("max(W,L)").weak().small());
        });
        ui.add_space(6.0);
        // ---- cameras
        ui.horizontal(|ui| {
            ui.label(RichText::new("Camera").small().strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button(app.tr("tất cả / bỏ", "all / none")).clicked() {
                    let all = !app.f.cam_on.values().all(|&x| x);
                    app.f.cam_on.values_mut().for_each(|x| *x = all);
                    app.f.dirty = true;
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            for k in app.f.cams.clone() {
                let mut on = app.f.cam_on[&k];
                let n = app.f.cam_count.get(&k).copied().unwrap_or(0);
                if ui.checkbox(&mut on, format!("Cam {}", k)).on_hover_text(format!("{} {}", fmt_int(n as i64, vi), app.tr("lỗi", "defects"))).changed() {
                    app.f.cam_on.insert(k, on);
                    app.f.dirty = true;
                }
            }
        });
        // ---- plate lanes (from the plate codes; lane 1 = leftmost plate on the map)
        if !app.f.lanes.is_empty() {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(app.tr("Tấm kính (làn)", "Plate (lane)")).small().strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button(app.tr("tất cả / bỏ", "all / none")).clicked() {
                        let all = !app.f.lane_on.values().all(|&x| x);
                        app.f.lane_on.values_mut().for_each(|x| *x = all);
                        app.f.dirty = true;
                    }
                });
            });
            ui.horizontal_wrapped(|ui| {
                for k in app.f.lanes.clone() {
                    let mut on = app.f.lane_on[&k];
                    let n = app.f.lane_count.get(&k).copied().unwrap_or(0);
                    let (text, tip) = if k == 0 {
                        (app.tr("Ngoài tấm", "No plate").to_string(), app.tr("Lỗi ngoài dao cắt dọc, hoặc trước dao cắt ngang đầu tiên / sau dao cuối", "Defects outside the length knives, or before the first / after the last cross cut"))
                    } else {
                        (format!("{} {}", app.tr("Tấm", "Plate"), k), app.tr("Tấm 1 = tấm bên trái bản đồ", "Plate 1 = leftmost plate on the map"))
                    };
                    if ui.checkbox(&mut on, text).on_hover_text(format!("{} {} — {}", fmt_int(n as i64, vi), app.tr("lỗi", "defects"), tip)).changed() {
                        app.f.lane_on.insert(k, on);
                        app.f.dirty = true;
                    }
                }
            });
        }
        ui.add_space(6.0);
        // ---- time
        ui.label(RichText::new(app.tr("Thời gian (HH:MM)", "Time (HH:MM)")).small().strong());
        ui.horizontal(|ui| {
            for (k, tip) in [(0, app.tr("Giờ bắt đầu, 24h (ví dụ 13:30)", "Start time, 24h (e.g. 13:30)")), (1, app.tr("Giờ kết thúc, 24h (ví dụ 17:00 = đến đúng 17:00:00)", "End time, 24h (e.g. 17:00 = up to 17:00:00 exactly)"))] {
                let s = if k == 0 { &mut app.f.t1 } else { &mut app.f.t2 };
                let bad = matches!(parse_hhmm(s), Some(None));
                let mut te = egui::TextEdit::singleline(s).desired_width(56.0).hint_text("--:--");
                if bad {
                    te = te.text_color(ERR);
                }
                let mut out = te.show(ui);
                let r = out.response.clone().on_hover_text(tip);
                if r.changed() {
                    let f = format_hhmm(s);
                    if !ui.input(|i| i.key_pressed(egui::Key::Backspace) || i.key_pressed(egui::Key::Delete)) && f != *s {
                        // the ':' added by the formatting must not leave the cursor behind: keep it after the same digit
                        let at = out.state.cursor.char_range().map(|c| c.primary.index).unwrap_or(s.chars().count());
                        let new_at = cursor_after_digits(&f, s.chars().take(at).filter(|c| c.is_ascii_digit()).count());
                        *s = f;
                        out.state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(new_at))));
                        out.state.store(ui.ctx(), r.id);
                    }
                    app.f.dirty = true;
                }
                if r.lost_focus() {
                    if let Some(Some(sec)) = parse_hhmm(s) {
                        *s = format!("{:02}:{:02}", (sec / 3600.0) as u32, (sec / 60.0) as u32 % 60);
                    }
                }
                if k == 0 {
                    ui.label("→");
                }
            }
        });
        ui.label(
            RichText::new(format!("Period: {} – {} (24h)", clock(d.t0, false), clock(d.t0 + d.tmax as f64, false))).weak().small(),
        );
        ui.add_space(6.0);
        // ---- knives
        ui.label(RichText::new(app.tr("Hiển thị trên bản đồ", "Show on map")).small().strong());
        let mut ch = false;
        ui.horizontal(|ui| {
            ch |= ui.checkbox(&mut app.m.kn_len, "").changed();
            swatch(ui, KN_OUTER);
            swatch(ui, KN_INNER);
            ui.label(app.tr("Dao cắt dọc (ngoài / trong)", "Length cuts (outer / inner)"));
        });
        ui.horizontal(|ui| {
            ch |= ui.checkbox(&mut app.m.kn_cross, "").changed();
            swatch(ui, Color32::WHITE);
            ui.label(app.tr("Dao cắt ngang", "Cross cut"));
        });
        ui.horizontal(|ui| {
            ch |= ui.checkbox(&mut app.m.plate_id, "").changed();
            ui.label(app.tr("Mã tấm kính", "Plate ID"));
        });
        ui.horizontal(|ui| {
            ch |= ui.checkbox(&mut app.m.kn_edge, "").changed();
            swatch(ui, Color32::from_rgb(0xe0, 0x20, 0x20));
            swatch(ui, Color32::from_rgb(0x20, 0xd0, 0x20));
            ui.label(app.tr("Mép băng (gross / net)", "Ribbon edges (gross / net)"));
        });
        if ch {
            app.st.set("kn_len", json!(app.m.kn_len));
            app.st.set("kn_cross", json!(app.m.kn_cross));
            app.st.set("plate_id", json!(app.m.plate_id));
            app.st.set("kn_edge", json!(app.m.kn_edge));
        }
        ui.add_space(8.0);
        ui.label(format!("{} {} / {} {}", app.tr("Đang hiển thị", "Showing"), fmt_int(app.f.count as i64, vi), fmt_int(d.n as i64, vi), app.tr("lỗi", "defects")));
    });
}

pub fn swatch(ui: &mut egui::Ui, c: Color32) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(11.0, 11.0), Sense::hover());
    ui.painter().rect_filled(r, 2.0, c);
    ui.painter().rect_stroke(r, 2.0, Stroke::new(1.0, Color32::from_gray(90)), egui::StrokeKind::Inside);
}

// ---------------------------------------------------------------- selection

pub fn select_defect(app: &mut App, i: usize, scroll_list: bool) {
    app.detail.row = Some(i);
    app.detail.gen += 1;
    app.detail.loading = true;
    app.detail.err = None;
    app.detail.feats = None;
    app.detail.feats_loading = false;
    app.mos.bin_file = None;
    if scroll_list {
        app.m.list_scroll_to = Some(i);
    }
    app.mos.scroll_to = Some(i);
    let Some(p) = app.period.clone() else { return };
    let gen = app.detail.gen;
    let images = app.images.clone();
    let roots = app.image_roots();
    let rp = app.repaint.clone();
    app.spawn(
        move || {
            let fields = p.row_dict("defect", i, false);
            let imgs = crate::data::load_defect_images(&p, &images, &roots, i, &rp);
            (fields, imgs)
        },
        move |app, ctx, (fields, imgs)| {
            if app.detail.gen != gen {
                return;
            }
            app.detail.loading = false;
            match fields {
                Ok(f) => app.detail.fields = f,
                Err(e) => app.detail.err = Some(e),
            }
            app.detail.img = Some(make_imgset(ctx, Some(i), imgs, app.mos.stretch));
        },
    );
}

pub fn make_imgset(ctx: &egui::Context, row: Option<usize>, imgs: crate::data::DefectImages, stretch: bool) -> ImgSet {
    let tex = imgs
        .channels
        .iter()
        .enumerate()
        .map(|(k, g)| {
            let g2;
            let g = if stretch {
                g2 = crate::defectbin::stretch(g);
                &g2
            } else {
                g
            };
            ctx.load_texture(format!("det{}", k), egui::ColorImage::from_gray([g.w, g.h], &g.px), egui::TextureOptions::NEAREST)
        })
        .collect();
    ImgSet {
        row,
        source: imgs.source,
        path: imgs.path,
        info: imgs.info,
        features: imgs.features,
        grays: imgs.channels,
        tex,
        stretched: stretch,
        image_rows: imgs.image_rows,
    }
}

/// Rebuild the textures of an image set when the contrast option changed.
pub fn refresh_imgset(ctx: &egui::Context, s: &mut ImgSet, stretch: bool) {
    if s.stretched == stretch {
        return;
    }
    s.stretched = stretch;
    s.tex = s
        .grays
        .iter()
        .enumerate()
        .map(|(k, g)| {
            let g2;
            let g = if stretch {
                g2 = crate::defectbin::stretch(g);
                &g2
            } else {
                g
            };
            ctx.load_texture(format!("det{}", k), egui::ColorImage::from_gray([g.w, g.h], &g.px), egui::TextureOptions::NEAREST)
        })
        .collect();
}

fn toggle_sel(app: &mut App, i: usize) {
    if !app.msel.remove(&i) {
        app.msel.insert(i);
    }
    app.anchor = Some(i);
}

pub fn range_sel(app: &mut App, list: &[u32], i: usize) {
    let b = list.iter().position(|&x| x as usize == i);
    let Some(b) = b else { return };
    let a = app.anchor.and_then(|a| list.iter().position(|&x| x as usize == a)).unwrap_or(b);
    for &x in &list[a.min(b)..=a.max(b)] {
        app.msel.insert(x as usize);
    }
    app.anchor = Some(i);
}

/// Click on a defect in a list/grid/map with Ctrl / Shift handling.
pub fn click_defect(app: &mut App, i: usize, mods: egui::Modifiers, list: &[u32], scroll_list: bool) {
    if mods.shift {
        range_sel(app, list, i);
    } else if mods.command || mods.ctrl {
        toggle_sel(app, i);
    }
    select_defect(app, i, scroll_list);
}

/// "N selected · Export CSV · Clear" bar.
pub fn sel_bar(app: &mut App, ui: &mut egui::Ui) {
    if app.msel.is_empty() {
        return;
    }
    ui.label(format!("{} {} {}", app.tr("Đã chọn", "Selected"), fmt_int(app.msel.len() as i64, app.vi), app.tr("lỗi", "defects")))
        .on_hover_text(app.tr("Ctrl + bấm: thêm/bỏ một lỗi · Shift + bấm: chọn liền một dải", "Ctrl + click: add/remove a defect · Shift + click: select a range"));
    if ui.small_button(app.tr("⬇ Xuất CSV", "⬇ Export CSV")).clicked() {
        let d = app.d.clone().unwrap();
        let mut rows: Vec<usize> = app.msel.iter().copied().collect();
        rows.sort_by(|&a, &b| d.t[a].total_cmp(&d.t[b]));
        crate::export::export_csv(app, ui.ctx(), rows);
    }
    if ui.small_button(app.tr("Bỏ chọn", "Clear selection")).clicked() {
        app.msel.clear();
        app.anchor = None;
    }
}

// ---------------------------------------------------------------- the tab

pub fn ui(app: &mut App, ctx: &egui::Context, ui: &mut egui::Ui) {
    egui::SidePanel::left("filters").resizable(true).default_width(250.0).min_width(200.0).max_width(340.0).show_inside(ui, |ui| filter_panel(app, ui));
    let list_h = if app.dl_min { 34.0 } else { 260.0 };
    egui::TopBottomPanel::bottom("dlist")
        .resizable(!app.dl_min)
        .default_height(list_h)
        .min_height(if app.dl_min { 30.0 } else { 120.0 })
        .max_height(if app.dl_min { 34.0 } else { 900.0 })
        .show_inside(ui, |ui| defect_list(app, ctx, ui));
    let w = panel_width(app, "detail_w", 380.0);
    let r = egui::SidePanel::right("detail").resizable(true).default_width(w).min_width(260.0).max_width(900.0).show_inside(ui, |ui| detail_panel(app, ctx, ui, false));
    remember_width(app, ui, "detail_w", r.response.rect.width());
    egui::CentralPanel::default().frame(egui::Frame::new()).show_inside(ui, |ui| {
        map_toolbar(app, ui);
        map_canvas(app, ctx, ui);
    });
    keys(app, ctx);
}

fn keys(app: &mut App, ctx: &egui::Context) {
    if ctx.wants_keyboard_input() {
        return;
    }
    let (down, up, pgd, pgu, back) = ctx.input(|i| {
        (
            i.key_pressed(egui::Key::ArrowDown),
            i.key_pressed(egui::Key::ArrowUp),
            i.key_pressed(egui::Key::PageDown),
            i.key_pressed(egui::Key::PageUp),
            i.key_pressed(egui::Key::Backspace),
        )
    });
    if down || up {
        if let Some(s) = app.detail.row {
            if let Some(k) = app.m.visible.iter().position(|&x| x as usize == s) {
                let n = if down { k + 1 } else { k.wrapping_sub(1) };
                if n < app.m.visible.len() {
                    let i = app.m.visible[n] as usize;
                    select_defect(app, i, true);
                }
            }
        }
    }
    if pgd || pgu {
        let v = app.m.view;
        scroll_view_by(app, if pgd { 0.9 } else { -0.9 } * (v.y1 - v.y0));
    }
    if back {
        if let Some(v) = app.m.hist.pop() {
            app.m.view = v;
        }
    }
}

fn set_view(app: &mut App, v: View) {
    app.m.hist.push(app.m.view);
    if app.m.hist.len() > 50 {
        app.m.hist.remove(0);
    }
    app.m.view = v;
}

fn scroll_view_by(app: &mut App, dy: f64) {
    let v = app.m.view;
    let f = app.full_view();
    let span = v.y1 - v.y0;
    let y0 = (v.y0 + dy).min(f.y1 - span * 0.98).max(f.y0 - span * 0.02);
    app.m.view = View { y0, y1: y0 + span, ..v };
}

fn set_ymode(app: &mut App, m: YMode) {
    if m == app.m.ymode {
        return;
    }
    let d = app.d.clone().unwrap();
    let v = app.m.view;
    let full = app.full_view();
    let was_full = v.y0 <= 0.0 && v.y1 >= full.y1 - 1.0;
    let (a, b) = {
        let o = if app.m.ymode == YMode::Time { &d.order_time } else { &d.order_dist };
        let lb = |y: f64| o.partition_point(|&i| app.y_of(i as usize) < y);
        let n = o.len();
        if n == 0 {
            (0, 0)
        } else {
            (o[lb(v.y0).min(n - 1)] as usize, o[lb(v.y1).saturating_sub(1)] as usize)
        }
    };
    app.m.ymode = m;
    let full = app.full_view();
    app.m.view = if was_full || d.n == 0 {
        full
    } else {
        let (ya, yb) = (app.y_of(a), app.y_of(b));
        let nv = View { y0: ya.min(yb), y1: ya.max(yb), ..v };
        if nv.y1 - nv.y0 > if m == YMode::Time { 2.0 } else { 0.05 } {
            nv
        } else {
            View { y0: full.y0, y1: full.y1, ..v }
        }
    };
    app.m.hist.clear();
}

fn map_toolbar(app: &mut App, ui: &mut egui::Ui) {
    ui.horizontal_wrapped(|ui| {
        ui.strong(app.tr("Bản đồ lỗi trên băng kính", "Rolling Defect Map"));
        ui.separator();
        if ui.selectable_label(app.m.ymode == YMode::Time, app.tr("Trục Y: Giờ", "Y axis: Time")).on_hover_text(app.tr("Đơn vị trục dọc", "Vertical axis unit")).clicked() {
            set_ymode(app, YMode::Time);
        }
        if ui.selectable_label(app.m.ymode == YMode::Dist, app.tr("Chiều dài", "Length")).clicked() {
            set_ymode(app, YMode::Dist);
        }
        ui.separator();
        ui.label(app.tr("Cỡ", "Size"));
        if ui.add(egui::Slider::new(&mut app.m.sym_r, 2.0..=14.0).step_by(0.5)).on_hover_text(app.tr("Cỡ biểu tượng lỗi trên bản đồ", "Size of the defect symbols on the map")).changed() {
            app.m.raster = None;
            app.st.set("sym_r", json!(app.m.sym_r));
        }
        ui.separator();
        if ui.selectable_label(app.m.zoom_mode, app.tr("⬚ Zoom vùng", "⬚ Box zoom")).on_hover_text(app.tr("Kéo chuột trái để khoanh vùng cần phóng to", "Drag with the left mouse button to box-zoom into an area")).clicked() {
            app.m.zoom_mode = true;
        }
        if ui.selectable_label(!app.m.zoom_mode, app.tr("✋ Kéo", "✋ Pan")).on_hover_text(app.tr("Kéo chuột trái để di chuyển bản đồ (chuột phải luôn kéo được)", "Drag with the left mouse button to pan (the right button always pans)")).clicked() {
            app.m.zoom_mode = false;
        }
        if ui.button(app.tr("↶ Lùi", "↶ Back")).on_hover_text(app.tr("Quay lại vùng xem trước", "Back to the previous view")).clicked() {
            if let Some(v) = app.m.hist.pop() {
                app.m.view = v;
            }
        }
        let zoom = |app: &mut App, f: f64| {
            let v = app.m.view;
            let yc = (v.y0 + v.y1) / 2.0;
            let nh = (v.y1 - v.y0) * f;
            set_view(app, View { y0: yc - nh / 2.0, y1: yc + nh / 2.0, ..v });
        };
        if ui.button("+").on_hover_text(app.tr("Phóng to", "Zoom in")).clicked() {
            zoom(app, 0.5);
        }
        if ui.button("−").on_hover_text(app.tr("Thu nhỏ", "Zoom out")).clicked() {
            zoom(app, 2.0);
        }
        if ui.button(app.tr("Toàn bộ", "All")).on_hover_text(app.tr("Toàn bộ period", "Whole period")).clicked() {
            let f = app.full_view();
            set_view(app, f);
        }
    });
}

fn nice_step(range: f64, target: f64) -> f64 {
    let raw = (range / target).max(1e-12);
    let p = 10f64.powf(raw.log10().floor());
    let f = raw / p;
    (if f < 1.5 {
        1.0
    } else if f < 3.0 {
        2.0
    } else if f < 7.0 {
        5.0
    } else {
        10.0
    }) * p
}

fn time_step(range: f64, target: f64) -> f64 {
    let st = [1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1800.0, 3600.0, 7200.0, 10800.0];
    let raw = range / target;
    st.iter().copied().find(|&x| x >= raw).unwrap_or(10800.0)
}

/// Defects in the view (filtered), in Y order.
fn compute_visible(app: &mut App) {
    let key = (app.m.view, app.f.version, app.m.ymode);
    if app.m.visible_key == Some(key) {
        return;
    }
    let d = app.d.clone().unwrap();
    let v = app.m.view;
    let o = if app.m.ymode == YMode::Time { &d.order_time } else { &d.order_dist };
    let ya: &Vec<f32> = if app.m.ymode == YMode::Time { &d.t } else { &d.dw };
    let lo = o.partition_point(|&i| (ya[i as usize] as f64) < v.y0);
    let hi = o.partition_point(|&i| (ya[i as usize] as f64) < v.y1);
    let mut vis = Vec::new();
    for &i in &o[lo..hi] {
        let iu = i as usize;
        if !app.f.mask[iu] {
            continue;
        }
        let x = d.cw[iu] as f64;
        if x < v.x0 || x > v.x1 {
            continue;
        }
        vis.push(i);
    }
    app.m.visible = vis;
    app.m.visible_key = Some(key);
}

struct Xf {
    plot: Rect,
    v: View,
}
impl Xf {
    fn x(&self, x: f64) -> f32 {
        // CD axis like the plant viewer: +2000 on the left, -2000 on the right
        self.plot.left() + ((self.v.x1 - x) / (self.v.x1 - self.v.x0)) as f32 * self.plot.width()
    }
    fn y(&self, y: f64) -> f32 {
        self.plot.top() + ((y - self.v.y0) / (self.v.y1 - self.v.y0)) as f32 * self.plot.height()
    }
    fn to_data(&self, p: Pos2) -> (f64, f64) {
        let fx = 1.0 - ((p.x - self.plot.left()) / self.plot.width()) as f64;
        let fy = ((p.y - self.plot.top()) / self.plot.height()) as f64;
        (self.v.x0 + fx * (self.v.x1 - self.v.x0), self.v.y0 + fy * (self.v.y1 - self.v.y0))
    }
}

fn hit_test(app: &App, xf: &Xf, p: Pos2) -> Option<usize> {
    let d = app.d.as_ref()?;
    let mut best = None;
    let mut bd = 14.0f32 * 14.0;
    for &i in &app.m.visible {
        let i = i as usize;
        let dx = xf.x(d.cw[i] as f64) - p.x;
        let dy = xf.y(app.y_of(i)) - p.y;
        let dd = dx * dx + dy * dy;
        if dd < bd {
            bd = dd;
            best = Some(i);
        }
    }
    best
}

fn map_canvas(app: &mut App, ctx: &egui::Context, ui: &mut egui::Ui) {
    let d = app.d.clone().unwrap();
    let vi = app.vi;
    let avail = ui.available_rect_before_wrap();
    let (rect, resp) = ui.allocate_exact_size(avail.size(), Sense::click_and_drag());
    let vs_rect = Rect::from_min_max(Pos2::new(rect.right() - VS_W, rect.top() + M_T), Pos2::new(rect.right(), rect.bottom() - M_B));
    let plot = Rect::from_min_max(Pos2::new(rect.left() + M_L, rect.top() + M_T), Pos2::new(rect.right() - M_R - VS_W, rect.bottom() - M_B));
    if plot.width() < 20.0 || plot.height() < 20.0 {
        return;
    }
    let is_t = app.m.ymode == YMode::Time;
    // ---- input: wheel scroll (Alt + wheel zoom), drag (box zoom / pan), click
    let xf0 = Xf { plot, v: app.m.view };
    if let Some(hp) = resp.hover_pos() {
        let (scroll, zoom, mods) = ui.input(|i| (i.raw_scroll_delta, i.zoom_delta(), i.modifiers));
        if vs_rect.contains(hp) {
            if scroll.y != 0.0 {
                let v = app.m.view;
                scroll_view_by(app, if scroll.y < 0.0 { 0.2 } else { -0.2 } * (v.y1 - v.y0));
            }
        } else if plot.contains(hp) && !mods.alt && zoom == 1.0 && (scroll.y != 0.0 || scroll.x != 0.0) {
            // wheel without Alt: wheel down = move down the map, wheel up = up; Shift + wheel = sideways
            let v = app.m.view;
            if scroll.y != 0.0 {
                scroll_view_by(app, if scroll.y < 0.0 { 0.15 } else { -0.15 } * (v.y1 - v.y0));
            } else {
                let dx = if scroll.x < 0.0 { 0.1 } else { -0.1 } * (v.x1 - v.x0);
                app.m.view = View { x0: v.x0 + dx, x1: v.x1 + dx, ..v };
            }
        } else if plot.contains(hp) && (scroll.y != 0.0 || scroll.x != 0.0 || zoom != 1.0) {
            // Alt + wheel: zoom along the map (Y); Alt + Shift + wheel: across (X); pinch / Ctrl + wheel: X
            let v = app.m.view;
            let up = if zoom != 1.0 { zoom > 1.0 } else { scroll.y + scroll.x > 0.0 };
            let f = if up { 0.8 } else { 1.25 };
            if mods.shift || mods.ctrl || zoom != 1.0 {
                let fx = 1.0 - ((hp.x - plot.left()) / plot.width()) as f64;
                let xc = v.x0 + fx * (v.x1 - v.x0);
                let nw = (v.x1 - v.x0) * f;
                app.m.view = View { x0: xc - fx * nw, x1: xc + (1.0 - fx) * nw, ..v };
            } else {
                let fy = ((hp.y - plot.top()) / plot.height()) as f64;
                let yc = v.y0 + fy * (v.y1 - v.y0);
                let nh = ((v.y1 - v.y0) * f).max(if is_t { 2.0 } else { 0.05 });
                app.m.view = View { y0: yc - fy * nh, y1: yc + (1.0 - fy) * nh, ..v };
            }
        }
    }
    let primary = ui.input(|i| i.pointer.primary_down());
    if resp.drag_started() {
        app.m.drag_start = resp.interact_pointer_pos();
        app.m.drag_view = Some(app.m.view);
    }
    let in_vs = app.m.drag_start.map(|p| vs_rect.contains(p)).unwrap_or(false);
    let box_mode = app.m.zoom_mode && resp.dragged_by(egui::PointerButton::Primary) && !in_vs;
    if resp.dragged() && !box_mode {
        if let (Some(s), Some(p), Some(v)) = (app.m.drag_start, resp.interact_pointer_pos(), app.m.drag_view) {
            if in_vs {
                let f = app.full_view();
                let dy = ((p.y - s.y) / vs_rect.height()) as f64 * (f.y1 - f.y0);
                app.m.view = View { y0: v.y0 + dy, y1: v.y1 + dy, ..v };
            } else {
                let dx = ((p.x - s.x) / plot.width()) as f64 * (v.x1 - v.x0);
                let dy = ((p.y - s.y) / plot.height()) as f64 * (v.y1 - v.y0);
                app.m.view = View { x0: v.x0 + dx, x1: v.x1 + dx, y0: v.y0 - dy, y1: v.y1 - dy };
            }
        }
    }
    if resp.drag_stopped() {
        if let (Some(s), Some(v)) = (app.m.drag_start, app.m.drag_view) {
            let p = resp.interact_pointer_pos().or(ui.input(|i| i.pointer.latest_pos())).unwrap_or(s);
            if app.m.zoom_mode && !in_vs && !primary && ui.input(|i| i.pointer.button_released(egui::PointerButton::Primary)) {
                // box zoom; a thin box (< 12 px on one side) zooms only the other axis
                let cl = |q: Pos2| Pos2::new(q.x.clamp(plot.left(), plot.right()), q.y.clamp(plot.top(), plot.bottom()));
                let (a, b) = (cl(s), cl(p));
                let (w, h) = ((a.x - b.x).abs(), (a.y - b.y).abs());
                if w >= 6.0 || h >= 6.0 {
                    let xf = Xf { plot, v };
                    let p1 = xf.to_data(Pos2::new(a.x.min(b.x), a.y.min(b.y)));
                    let p2 = xf.to_data(Pos2::new(a.x.max(b.x), a.y.max(b.y)));
                    let mut nv = v;
                    if w >= 12.0 {
                        nv.x0 = p1.0.min(p2.0);
                        nv.x1 = p1.0.max(p2.0);
                    }
                    if h >= 12.0 {
                        nv.y0 = p1.1;
                        nv.y1 = p2.1.max(p1.1 + if is_t { 2.0 } else { 0.05 });
                    }
                    let f = app.full_view();
                    if !(nv.y1 < f.y0 || nv.y0 > f.y1) {
                        app.m.view = v;
                        set_view(app, nv);
                    }
                }
            } else {
                app.m.hist.push(v);
            }
        }
        app.m.drag_start = None;
        app.m.drag_view = None;
    }
    compute_visible(app);
    let xf = Xf { plot, v: app.m.view };
    let hover = if resp.dragged() { None } else { resp.hover_pos().filter(|p| plot.contains(*p)).and_then(|p| hit_test(app, &xf, p)) };
    if resp.clicked() {
        if let Some(p) = resp.interact_pointer_pos() {
            if vs_rect.contains(p) {
                // jump: centre the view on the clicked point
                let f = app.full_view();
                let c = f.y0 + ((p.y - vs_rect.top()) / vs_rect.height()) as f64 * (f.y1 - f.y0);
                let v = app.m.view;
                let span = v.y1 - v.y0;
                set_view(app, View { y0: c - span / 2.0, y1: c + span / 2.0, ..v });
            } else if let Some(i) = hit_test(app, &xf, p) {
                let mods = ui.input(|i| i.modifiers);
                if mods.ctrl || mods.command {
                    toggle_sel(app, i);
                }
                select_defect(app, i, true);
            }
        }
    }
    let _ = xf0;
    let xf = Xf { plot, v: app.m.view };
    compute_visible(app);
    let v = app.m.view;
    let painter = ui.painter_at(rect);
    let vis_bg = ui.visuals().extreme_bg_color;
    painter.rect_filled(rect, 0.0, vis_bg);
    let text_col = ui.visuals().weak_text_color();
    let font = egui::FontId::proportional(11.0);
    // ---- axes
    let xs = nice_step(v.x1 - v.x0, 8.0);
    let mut x = (v.x0 / xs).ceil() * xs;
    while x <= v.x1 {
        let px = xf.x(x);
        painter.line_segment([Pos2::new(px, plot.bottom()), Pos2::new(px, plot.bottom() + 4.0)], Stroke::new(1.0, text_col));
        painter.text(Pos2::new(px, plot.bottom() + 6.0), egui::Align2::CENTER_TOP, fmt_int(x.round() as i64, vi), font.clone(), text_col);
        x += xs;
    }
    painter.text(
        Pos2::new(plot.center().x, rect.bottom() - 1.0),
        egui::Align2::CENTER_BOTTOM,
        app.tr("CD (mm) — bề ngang băng kính", "CD (mm) — across the glass ribbon"),
        font.clone(),
        text_col,
    );
    let ys = if is_t { time_step(v.y1 - v.y0, 10.0) } else { nice_step(v.y1 - v.y0, 10.0) };
    let off = if is_t { (d.t0 % ys + ys) % ys } else { 0.0 };
    let mut y = ((v.y0 + off) / ys).ceil() * ys - off;
    while y <= v.y1 {
        let py = xf.y(y);
        painter.line_segment([Pos2::new(plot.left() - 4.0, py), Pos2::new(plot.left(), py)], Stroke::new(1.0, text_col));
        let lab = if is_t {
            clock(d.t0 + y, ys < 60.0)
        } else if y >= 1000.0 {
            format!("{} km", fmt_num(y / 1000.0, if ys < 100.0 { 2 } else { 1 }, vi))
        } else {
            format!("{} m", fmt_num(y, if ys < 1.0 { 2 } else { 0 }, vi))
        };
        painter.text(Pos2::new(plot.left() - 6.0, py), egui::Align2::RIGHT_CENTER, lab, font.clone(), text_col);
        y += ys;
    }
    // ---- plot: darker outside the net edges, lighter inside
    let pp = ui.painter_at(plot);
    pp.rect_filled(plot, 0.0, MAP_BG);
    let mg = (v.y1 - v.y0) * 0.05;
    let edge_y = |e: &crate::data::EdgeRow| if is_t { e.t.map(|t| t as f64) } else { Some(e.dw as f64) };
    let k = app.k.clone();
    let er: Vec<&crate::data::EdgeRow> = k
        .as_ref()
        .map(|k| {
            let mut v2: Vec<&crate::data::EdgeRow> = k.edges.iter().filter(|e| edge_y(e).map(|y| y >= v.y0 - mg && y <= v.y1 + mg).unwrap_or(false)).collect();
            v2.sort_by(|a, b| edge_y(a).unwrap().total_cmp(&edge_y(b).unwrap()));
            v2
        })
        .unwrap_or_default();
    if er.len() > 1 {
        let mut mesh = Mesh::default();
        for w in er.windows(2) {
            let (a, b) = (w[0], w[1]);
            let (ya, yb) = (xf.y(edge_y(a).unwrap()), xf.y(edge_y(b).unwrap()));
            let base = mesh.vertices.len() as u32;
            mesh.colored_vertex(Pos2::new(xf.x(a.e[2] as f64), ya), MAP_ROI);
            mesh.colored_vertex(Pos2::new(xf.x(a.e[3] as f64), ya), MAP_ROI);
            mesh.colored_vertex(Pos2::new(xf.x(b.e[3] as f64), yb), MAP_ROI);
            mesh.colored_vertex(Pos2::new(xf.x(b.e[2] as f64), yb), MAP_ROI);
            mesh.add_triangle(base, base + 1, base + 2);
            mesh.add_triangle(base, base + 2, base + 3);
        }
        pp.add(mesh);
        if app.m.kn_edge {
            for (k, col) in [(0, Color32::from_rgb(0xe0, 0x20, 0x20)), (1, Color32::from_rgb(0xe0, 0x20, 0x20)), (2, Color32::from_rgb(0x20, 0xd0, 0x20)), (3, Color32::from_rgb(0x20, 0xd0, 0x20))] {
                let pts: Vec<Pos2> = er.iter().map(|e| Pos2::new(xf.x(e.e[k] as f64), xf.y(edge_y(e).unwrap()))).collect();
                pp.add(egui::Shape::line(pts, Stroke::new(1.5, col)));
            }
        }
    } else {
        pp.rect_filled(plot, 0.0, MAP_ROI);
    }
    // ---- knives: outer length cut = yellow, inner = pink, cross cut = white
    app.m.cross_hidden = false;
    let mut cross_drawn: Vec<(f32, f64, String, f32)> = vec![];
    if let Some(k) = &k {
        let ky = |t: Option<f32>, dw: f32| if is_t { t.map(|t| t as f64) } else { Some(dw as f64) };
        let mut lc: Vec<&crate::data::LenCut> = k.len.iter().filter(|r| ky(r.t, r.dw).map(|y| y >= v.y0 - mg && y <= v.y1 + mg).unwrap_or(false)).collect();
        lc.sort_by(|a, b| ky(a.t, a.dw).unwrap().total_cmp(&ky(b.t, b.dw).unwrap()));
        let knife = |get: &dyn Fn(&crate::data::LenCut) -> Option<f32>, col: Color32| {
            let mut run: Vec<Pos2> = vec![];
            for r in &lc {
                match get(r) {
                    Some(x) => run.push(Pos2::new(xf.x(x as f64), xf.y(ky(r.t, r.dw).unwrap()))),
                    None => {
                        if run.len() > 1 {
                            pp.add(egui::Shape::line(std::mem::take(&mut run), Stroke::new(1.6, col)));
                        }
                        run.clear();
                    }
                }
            }
            if run.len() > 1 {
                pp.add(egui::Shape::line(run, Stroke::new(1.6, col)));
            }
        };
        if app.m.kn_len && lc.len() > 1 {
            knife(&|r| r.left, KN_OUTER);
            knife(&|r| r.right, KN_OUTER);
            let ni = lc.iter().map(|r| r.inner.len()).max().unwrap_or(0);
            for kk in 0..ni {
                knife(&|r| r.inner.get(kk).copied(), KN_INNER);
            }
        }
        if app.m.kn_cross {
            let cc: Vec<&crate::data::CrossCut> = k.cross.iter().filter(|r| ky(r.t, r.dw).map(|y| y >= v.y0 && y <= v.y1).unwrap_or(false)).collect();
            if cc.len() > 1 && plot.height() / (cc.len() as f32) < 3.0 {
                app.m.cross_hidden = true;
            } else if !cc.is_empty() {
                let r0 = lc.get(lc.len() / 2);
                let (xl, xr) = match r0 {
                    Some(r) => (r.left.map(|x| xf.x(x as f64)).unwrap_or(plot.left()), r.right.map(|x| xf.x(x as f64)).unwrap_or(plot.right())),
                    None => (plot.left(), plot.right()),
                };
                for r in cc {
                    let py = xf.y(ky(r.t, r.dw).unwrap()).round() + 0.5;
                    pp.line_segment([Pos2::new(xl.min(xr), py), Pos2::new(xl.max(xr), py)], Stroke::new(1.2, Color32::from_white_alpha(230)));
                    cross_drawn.push((py, r.value, r.time.clone(), r.dw));
                }
            }
        }
        // plate ID labels (inside each visible plate)
        if app.m.plate_id && k.cross.len() > 1 {
            const PLATE_LABEL_MAX_CROSS: usize = 31;
            let ys: Vec<Option<f64>> = k.cross.iter().map(|c| ky(c.t, c.dw)).collect();
            let inside = ys.iter().filter(|y| y.map(|y| y >= v.y0 && y <= v.y1).unwrap_or(false)).count();
            if inside <= PLATE_LABEL_MAX_CROSS {
                let len_dw: Vec<f32> = k.len.iter().map(|r| r.dw).collect();
                let font = egui::FontId::proportional(11.0);
                for j in 0..k.cross.len() - 1 {
                    let (Some(ya), Some(yb)) = (ys[j], ys[j + 1]) else { continue };
                    if ya.max(yb) < v.y0 || ya.min(yb) > v.y1 {
                        continue;
                    }
                    let (sa, sb) = (xf.y(ya), xf.y(yb));
                    let sy = (sa + sb) * 0.5;
                    let Some(ri) = plate::nearest(&len_dw, (k.cross[j].dw + k.cross[j + 1].dw) * 0.5) else { continue };
                    let r = &k.len[ri];
                    let mut pos: Vec<f32> = r.left.into_iter().collect();
                    pos.extend(r.inner.iter().copied());
                    pos.extend(r.right);
                    for (li, (hi, lo)) in plate::lanes(&pos).into_iter().enumerate() {
                        let Some(text) = plate::label(plate::encode(j as u32 + 1, li as u8 + 1)) else { continue };
                        let (xa, xb) = (xf.x(hi as f64), xf.x(lo as f64));
                        let g = pp.layout_no_wrap(text, font.clone(), Color32::from_white_alpha(230));
                        if g.size().x > (xa - xb).abs() - 4.0 || g.size().y > (sa - sb).abs() {
                            continue;
                        }
                        pp.galley(Pos2::new((xa + xb) * 0.5 - g.size().x / 2.0, sy - g.size().y / 2.0), g, Color32::from_white_alpha(230));
                    }
                }
            }
        }
    }
    // ---- virtual knives of the Cut simulation tab (dashed cyan)
    if app.full_admin && app.cut.show_map {
        let (dw0, dw1) = if is_t {
            let c = crate::stats::ribbon_curve(app);
            (c.dw_at(v.y0), c.dw_at(v.y1))
        } else {
            (v.y0, v.y1)
        };
        if let Some((xs, ys)) = crate::cuttab::map_overlay(app, dw0.min(dw1), dw0.max(dw1)) {
            let pp = ui.painter_at(plot);
            let col = Color32::from_rgb(0x00, 0xe5, 0xff);
            for x in &xs {
                let px = xf.x(*x);
                pp.extend(egui::Shape::dashed_line(&[Pos2::new(px, plot.top()), Pos2::new(px, plot.bottom())], Stroke::new(1.4_f32, col), 6.0, 4.0));
            }
            if ys.len() > 1 {
                // DW -> map Y; in time mode through the inverse of the ribbon curve
                let inv = if is_t {
                    let c = crate::stats::ribbon_curve(app);
                    let n = 400;
                    Some(crate::area::Curve::new((0..=n).map(|k| {
                        let t = d.tmax as f64 * k as f64 / n as f64;
                        (c.dw_at(t), t)
                    })))
                } else {
                    None
                };
                let my = |dw: f64| inv.as_ref().map(|c| c.dw_at(dw)).unwrap_or(dw);
                let spacing = (xf.y(my(ys[1])) - xf.y(my(ys[0]))).abs();
                if spacing >= 3.0 {
                    let (xl, xr) = (xf.x(xs[0]), xf.x(xs[xs.len() - 1]));
                    for y in &ys {
                        let py = xf.y(my(*y));
                        pp.extend(egui::Shape::dashed_line(&[Pos2::new(xl.min(xr), py), Pos2::new(xl.max(xr), py)], Stroke::new(1.2_f32, col), 6.0, 4.0));
                    }
                }
            }
        }
    }
    // ---- defects: higher classes drawn last = on top
    let nvis = app.m.visible.len();
    let crowded = nvis > 25000;
    let r = app.m.sym_r * if nvis > 8000 { 0.75 } else { 1.0 };
    let mut layers: Vec<Vec<usize>> = vec![vec![]; 11];
    for &i in &app.m.visible {
        layers[d.cls[i as usize].min(10) as usize].push(i as usize);
    }
    let class_cols: Vec<Color32> = (0..=10u8).map(|k| app.class_color(k)).collect();
    if crowded {
        // plain dots in class colour, rasterised once per view
        let ppp = ctx.pixels_per_point();
        let (w, h) = ((plot.width() * ppp) as usize, (plot.height() * ppp) as usize);
        let key = {
            use std::hash::{Hash, Hasher};
            let mut hs = std::collections::hash_map::DefaultHasher::new();
            (v.x0.to_bits(), v.x1.to_bits(), v.y0.to_bits(), v.y1.to_bits(), app.f.version, w, h, app.m.sym_r.to_bits(), is_t).hash(&mut hs);
            for c in &class_cols {
                c.to_array().hash(&mut hs);
            }
            hs.finish()
        };
        if app.m.raster.as_ref().map(|x| x.0) != Some(key) {
            let mut img = egui::ColorImage::new([w.max(1), h.max(1)], Color32::TRANSPARENT);
            let dot = ((app.m.sym_r * 0.55).clamp(1.5, 6.0) * ppp).round().max(1.0) as i64;
            for (kl, layer) in layers.iter().enumerate() {
                let col = class_cols[kl];
                for &i in layer {
                    let px = ((xf.x(d.cw[i] as f64) - plot.left()) * ppp) as i64 - dot / 2;
                    let py = ((xf.y(app.y_of(i)) - plot.top()) * ppp) as i64 - dot / 2;
                    for yy in py.max(0)..(py + dot).min(h as i64) {
                        for xx in px.max(0)..(px + dot).min(w as i64) {
                            img.pixels[yy as usize * w + xx as usize] = col;
                        }
                    }
                }
            }
            let tex = ctx.load_texture("map_raster", img, egui::TextureOptions::NEAREST);
            app.m.raster = Some((key, tex));
        }
        if let Some((_, tex)) = &app.m.raster {
            pp.image(tex.id(), plot, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        }
    } else {
        let mut mesh = Mesh::default();
        let px_per_m = if is_t { 0.0 } else { plot.height() as f64 / (v.y1 - v.y0) };
        let px_per_mm = plot.width() as f64 / (v.x1 - v.x0);
        let syms: Vec<String> = (0..d.types.len()).map(|t| app.type_symbol(t)).collect();
        for (kl, layer) in layers.iter().enumerate() {
            let col = class_cols[kl];
            for &i in layer {
                let c = Pos2::new(xf.x(d.cw[i] as f64), xf.y(app.y_of(i)));
                // a defect bigger than its symbol is also outlined at its true W x L
                let rw = (d.w[i] as f64 * px_per_mm) as f32;
                let rh = (d.l[i] as f64 / 1000.0 * px_per_m) as f32;
                if rw > 2.2 * r || rh > 2.2 * r {
                    let (ww, hh) = (rw.min(800.0).max(1.0), rh.min(800.0).max(1.0));
                    pp.rect_stroke(Rect::from_center_size(c, Vec2::new(ww, hh)), 0.0, Stroke::new(1.0, col), egui::StrokeKind::Middle);
                }
                symbols::draw(&mut mesh, &syms[d.ty[i] as usize], c, r, col);
            }
        }
        pp.add(mesh);
    }
    // ---- selection
    for &i in &app.msel {
        let yy = app.y_of(i);
        if yy < v.y0 || yy > v.y1 || (d.cw[i] as f64) < v.x0 || (d.cw[i] as f64) > v.x1 {
            continue;
        }
        pp.circle_stroke(Pos2::new(xf.x(d.cw[i] as f64), xf.y(yy)), 8.0, Stroke::new(2.0, SEL_YELLOW));
    }
    if let Some(i) = app.detail.row {
        let c = Pos2::new(xf.x(d.cw[i] as f64), xf.y(app.y_of(i)));
        pp.circle_stroke(c, 11.0, Stroke::new(3.0, Color32::BLACK));
        pp.circle_stroke(c, 11.0, Stroke::new(1.5, Color32::WHITE));
    }
    painter.rect_stroke(plot, 0.0, Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color), egui::StrokeKind::Outside);
    // ---- box being dragged
    if box_mode {
        if let (Some(s), Some(p)) = (app.m.drag_start, resp.interact_pointer_pos()) {
            let b = Rect::from_two_pos(s, p);
            painter.rect_filled(b, 0.0, Color32::from_rgba_unmultiplied(57, 135, 229, 40));
            painter.rect_stroke(b, 0.0, Stroke::new(1.0, Color32::from_rgb(57, 135, 229)), egui::StrokeKind::Middle);
        }
    }
    // ---- time scrollbar with defect density
    draw_vscroll(app, &painter, vs_rect);
    // ---- tooltips
    if let Some(i) = hover {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        let sym = app.type_symbol(d.ty[i] as usize);
        let col = app.class_color(d.cls[i]);
        let tn = d.types[d.ty[i] as usize].clone();
        let plate_line = if app.m.plate_id {
            app.k.as_ref().and_then(|k| k.plate.get(i)).and_then(|&c| plate::label(c)).map(|l| format!("{} {}", app.tr("Tấm", "Plate"), l))
        } else {
            None
        };
        resp.clone().on_hover_ui_at_pointer(|ui| {
            ui.horizontal(|ui| {
                symbols::icon(ui, &sym, col, 18.0);
                ui.strong(format!("{} · class {}", tn, d.cls[i]));
            });
            ui.label(RichText::new(format!("ID {} · {} {}", d.id[i], clock(d.t0 + d.t[i] as f64, true), date_dmy(d.t0 + d.t[i] as f64))).weak());
            if let Some(pl) = &plate_line {
                ui.label(pl);
            }
            ui.label(format!("CW {} mm · DW {} m", fmt_num(d.cw[i] as f64, 1, vi), fmt_num(d.dw[i] as f64, 2, vi)));
            ui.label(format!("W×L {} × {} mm", fmt_num(d.w[i] as f64, 2, vi), fmt_num(d.l[i] as f64, 2, vi)));
        });
    } else if let Some(hp) = resp.hover_pos() {
        if let Some(c) = cross_drawn.iter().find(|c| (c.0 - hp.y).abs() < 5.0) {
            let (val, tm, dw) = (c.1, c.2.clone(), c.3);
            let lab = app.tr("Dao cắt ngang", "Cross cut").to_string();
            let lab2 = app.tr("Tấm vừa cắt dài", "Plate just cut, length").to_string();
            resp.clone().on_hover_ui_at_pointer(|ui| {
                ui.strong(lab);
                ui.label(format!("{} {} mm", lab2, fmt_num(val, 0, vi)));
                ui.label(RichText::new(format!("{} · DW {} m", tm, fmt_num(dw as f64, 2, vi))).weak());
            });
        }
        if plot.contains(hp) {
            ui.ctx().set_cursor_icon(if app.m.zoom_mode { egui::CursorIcon::Crosshair } else { egui::CursorIcon::Grab });
        }
    }
    // ---- view info line
    let info = format!(
        "{} {} · {} {}{}",
        app.tr("Vùng xem:", "View:"),
        if is_t {
            format!("{} – {}", clock(d.t0 + v.y0.max(0.0), true), clock(d.t0 + v.y1, true))
        } else {
            format!("{} – {} m", fmt_num(v.y0, 0, vi), fmt_num(v.y1, 0, vi))
        },
        fmt_int(nvis as i64, vi),
        app.tr("lỗi", "defects"),
        if app.m.cross_hidden { format!(" · {}", app.tr("dao cắt ngang: phóng to để thấy", "cross cuts: zoom in to see them")) } else { String::new() }
    );
    let g = painter.layout_no_wrap(info, font, Color32::from_gray(235));
    let r = egui::Align2::RIGHT_TOP.anchor_size(Pos2::new(plot.right() - 4.0, plot.top() + 4.0), g.size()).expand(3.0);
    painter.rect_filled(r, 3.0, Color32::from_black_alpha(170));
    painter.galley(r.min + egui::vec2(3.0, 3.0), g, Color32::from_gray(235));
}

fn draw_vscroll(app: &App, painter: &egui::Painter, r: Rect) {
    let d = app.d.as_ref().unwrap();
    if r.height() < 10.0 {
        return;
    }
    painter.rect_filled(r, 2.0, painter.ctx().style().visuals.faint_bg_color);
    let nb = (r.height() as usize).max(10);
    let f = app.full_view();
    let span = f.y1 - f.y0;
    let mut dens = vec![0u32; nb];
    let ya: &Vec<f32> = if app.m.ymode == YMode::Time { &d.t } else { &d.dw };
    for i in 0..d.n {
        if app.f.mask[i] {
            let k = (((ya[i] as f64) - f.y0) / span * nb as f64) as usize;
            if k < nb {
                dens[k] += 1;
            }
        }
    }
    let mx = dens.iter().copied().max().unwrap_or(1).max(1) as f32;
    for (k, &c) in dens.iter().enumerate() {
        if c == 0 {
            continue;
        }
        let bw = ((c as f32 / mx).sqrt() * (r.width() - 4.0)).max(1.0);
        let y = r.top() + k as f32 * r.height() / nb as f32;
        painter.rect_filled(Rect::from_min_size(Pos2::new(r.right() - 2.0 - bw, y), Vec2::new(bw, (r.height() / nb as f32).max(1.0))), 0.0, Color32::from_rgb(0x8d, 0x8c, 0x84));
    }
    let v = app.m.view;
    let yf = |y: f64| r.top() + ((y - f.y0) / span) as f32 * r.height();
    let (mut a, mut b) = (yf(v.y0.max(f.y0)), yf(v.y1.min(f.y1)));
    if b - a < 12.0 {
        let c = (a + b) / 2.0;
        a = c - 6.0;
        b = c + 6.0;
    }
    let th = Rect::from_min_max(Pos2::new(r.left() + 1.0, a), Pos2::new(r.right() - 1.0, b));
    painter.rect_filled(th, 0.0, Color32::from_rgba_unmultiplied(57, 135, 229, 90));
    painter.rect_stroke(th, 0.0, Stroke::new(2.0, Color32::from_rgb(57, 135, 229)), egui::StrokeKind::Middle);
}

// ---------------------------------------------------------------- defects list

fn defect_list(app: &mut App, ctx: &egui::Context, ui: &mut egui::Ui) {
    let d = app.d.clone().unwrap();
    let vi = app.vi;
    ui.horizontal(|ui| {
        ui.strong(app.tr("Danh sách lỗi trong vùng xem", "Defects list"));
        let lab = if app.dl_min { app.tr("▴ Mở rộng", "▴ Expand") } else { app.tr("▾ Thu nhỏ", "▾ Collapse") };
        if ui.small_button(lab).on_hover_text(app.tr("Thu nhỏ / mở rộng danh sách để bản đồ rộng hơn", "Collapse / expand the list to give the map more room")).clicked() {
            app.dl_min = !app.dl_min;
            app.st.set("dlmin", json!(app.dl_min));
        }
        sel_bar(app, ui);
        if ui.small_button(app.tr("Chọn hết vùng xem", "Select all in view")).on_hover_text(app.tr("Chọn tất cả lỗi đang nằm trong vùng xem của bản đồ", "Select every defect in the current map view")).clicked() {
            for &i in &app.m.visible {
                app.msel.insert(i as usize);
            }
        }
        ui.label(RichText::new(format!("{} {}", fmt_int(app.m.visible.len() as i64, vi), app.tr("lỗi", "defects"))).weak());
        if ui.small_button(app.tr("Xuất CSV (đã lọc)", "Export CSV (filtered)")).clicked() {
            crate::export::export_filtered_list(app, ctx);
        }
    });
    if app.dl_min {
        return;
    }
    let vis = app.m.visible.clone();
    let scroll_to = app.m.list_scroll_to.take().and_then(|i| vis.iter().position(|&x| x as usize == i));
    let sel = app.detail.row;
    let mut clicked: Option<(usize, egui::Modifiers)> = None;
    let mut tb = TableBuilder::new(ui)
        .striped(true)
        .resizable(true)
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Column::initial(70.0))
        .column(Column::initial(130.0))
        .column(Column::initial(170.0))
        .column(Column::initial(55.0))
        .columns(Column::initial(72.0), 5)
        .column(Column::remainder())
        .sense(Sense::click());
    if let Some(k) = scroll_to {
        tb = tb.scroll_to_row(k, Some(egui::Align::Center));
    }
    let headers = ["DefectId", app.tr("Thời gian", "Time"), "Type", "Class", "CW (mm)", "DW (m)", "W (mm)", "L (mm)", "Area (mm²)", "Cam"];
    tb.header(20.0, |mut h| {
        for t in headers {
            h.col(|ui| {
                ui.strong(t);
            });
        }
    })
    .body(|body| {
        body.rows(21.0, vis.len(), |mut row| {
            let i = vis[row.index()] as usize;
            row.set_selected(sel == Some(i) || app.msel.contains(&i));
            row.col(|ui| {
                ui.label(d.id[i].to_string());
            });
            row.col(|ui| {
                let t = d.t0 + d.t[i] as f64;
                ui.label(format!("{} {}", clock(t, true), date_dmy(t)));
            });
            row.col(|ui| {
                symbols::icon(ui, &app.type_symbol(d.ty[i] as usize), app.class_color(d.cls[i]), 15.0);
                ui.add(egui::Label::new(&d.types[d.ty[i] as usize]).truncate());
            });
            row.col(|ui| {
                swatch(ui, app.class_color(d.cls[i]));
                ui.label(d.cls[i].to_string());
            });
            for (v, dec) in [(d.cw[i], 1), (d.dw[i], 2), (d.w[i], 2), (d.l[i], 2), (d.area[i], 2)] {
                row.col(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(fmt_num(v as f64, dec, vi));
                    });
                });
            }
            row.col(|ui| {
                ui.label(if d.cam[i] == 255 { "–".to_string() } else { d.cam[i].to_string() });
            });
            if row.response().clicked() {
                clicked = Some((i, row.response().ctx.input(|x| x.modifiers)));
            }
        });
    });
    if let Some((i, mods)) = clicked {
        click_defect(app, i, mods, &vis, false);
    }
}

// ---------------------------------------------------------------- detail panel

/// Width of a side panel the user set before (saved in the settings), else `def`.
pub fn panel_width(app: &App, key: &str, def: f32) -> f32 {
    app.st.get(key).and_then(|v| v.as_f64()).map(|v| v as f32).unwrap_or(def)
}

/// Save the width of a side panel once the user lets go of its edge.
pub fn remember_width(app: &mut App, ui: &egui::Ui, key: &str, w: f32) {
    if (w - panel_width(app, key, -100.0)).abs() > 1.0 && !ui.input(|i| i.pointer.any_down()) {
        app.st.set(key, serde_json::json!(w.round()));
    }
}

pub fn kv_grid(ui: &mut egui::Ui, _id: &str, rows: &[(String, String)]) {
    let rows: Vec<(String, RichText, RichText)> = rows.iter().map(|(k, v)| (String::new(), RichText::new(k).weak(), RichText::new(v).monospace())).collect();
    kv_table(ui, &rows);
}

/// Rows "(number) name | value" of a detail panel. The value column starts at the same x in every table of the
/// panel (half of the visible width, measured from the panel edge, so tables inside a collapsed section line up
/// too); a name or value longer than its column wraps onto more lines.
pub fn kv_table(ui: &mut egui::Ui, rows: &[(String, RichText, RichText)]) {
    let gap = 10.0;
    let right = ui.max_rect().right();
    let full = ui.clip_rect().width().max(1.0);
    let name_end = right - full + (full * 0.5).clamp(110.0, (full - 80.0).max(110.0));
    let x0 = ui.cursor().left();
    let small = egui::TextStyle::Small.resolve(ui.style());
    let no_w = ui.fonts(|f| rows.iter().map(|r| f.layout_no_wrap(r.0.clone(), small.clone(), egui::Color32::WHITE).size().x).fold(0.0f32, f32::max));
    let no_cell = if no_w > 0.0 { no_w + 6.0 } else { 0.0 };
    let name_w = (name_end - x0 - no_cell).max(60.0);
    let val_w = (right - (x0 + no_cell + name_w + gap)).max(60.0);
    let stripe = ui.visuals().faint_bg_color;
    let spacing = ui.spacing().item_spacing;
    ui.spacing_mut().item_spacing = egui::vec2(0.0, 1.0);
    let top = egui::Layout::top_down(egui::Align::Min);
    for (i, (no, name, val)) in rows.iter().enumerate() {
        let bg = ui.painter().add(egui::Shape::Noop);
        let r = ui.horizontal_top(|ui| {
            if no_cell > 0.0 {
                ui.allocate_ui_with_layout(egui::vec2(no_cell, 0.0), top, |ui| {
                    ui.set_width(no_cell);
                    ui.label(RichText::new(no).weak().small());
                });
            }
            ui.allocate_ui_with_layout(egui::vec2(name_w, 0.0), top, |ui| {
                ui.set_width(name_w);
                ui.add(egui::Label::new(name.clone()).wrap());
            });
            ui.add_space(gap);
            ui.allocate_ui_with_layout(egui::vec2(val_w, 0.0), top, |ui| {
                ui.set_width(val_w);
                ui.add(egui::Label::new(val.clone()).wrap());
            });
        });
        if i % 2 == 1 {
            ui.painter().set(bg, egui::Shape::rect_filled(r.response.rect.expand2(egui::vec2(2.0, 0.5)), 0.0, stripe));
        }
    }
    ui.spacing_mut().item_spacing = spacing;
}

pub fn val_text(v: &Value) -> String {
    match v {
        Value::Float(f) if f.fract() != 0.0 => format!("{:.4}", f),
        Value::Float(f) => format!("{}", f),
        Value::Null => "NULL".into(),
        _ => v.to_text(),
    }
}

/// Channel images: click = enlarge.
pub fn channel_grid(app: &mut App, ui: &mut egui::Ui, cols: usize) {
    let Some(img) = &app.detail.img else { return };
    if img.tex.is_empty() {
        return;
    }
    let w = (ui.available_width() - 8.0 * (cols as f32 - 1.0)) / cols as f32;
    let mut big = None;
    let labels: Vec<String> = (0..img.tex.len()).map(|k| app.ch_label(k)).collect();
    let tex: Vec<(egui::TextureId, Vec2)> = img.tex.iter().map(|t| (t.id(), t.size_vec2())).collect();
    egui::Grid::new("chgrid").num_columns(cols).spacing([8.0, 8.0]).show(ui, |ui| {
        for (k, (id, sz)) in tex.iter().enumerate() {
            ui.vertical(|ui| {
                let h = (w * sz.y / sz.x.max(1.0)).min(w * 1.6);
                let r = ui.add(egui::Image::new((*id, Vec2::new(w, h))).sense(Sense::click()).bg_fill(Color32::BLACK));
                if r.on_hover_text(app.tr("Phóng to: nhấn", "Click to enlarge")).clicked() {
                    big = Some(k);
                }
                ui.label(RichText::new(&labels[k]).small().weak());
            });
            if (k + 1) % cols == 0 {
                ui.end_row();
            }
        }
    });
    if big.is_some() {
        app.detail.big = big;
    }
}

pub fn big_image_window(app: &mut App, ctx: &egui::Context) {
    let Some(focus) = app.detail.big else { return };
    let Some(img) = &app.detail.img else { return };
    let mut open = true;
    let title = format!(
        "{} {} — {} {}",
        app.tr("Ảnh lỗi", "Defect images"),
        app.detail.fields.iter().find(|(k, _)| k == "DefectId").map(|(_, v)| v.to_text()).unwrap_or_default(),
        img.tex.len(),
        app.tr("kênh", "channels")
    );
    let labels: Vec<String> = (0..img.tex.len()).map(|k| app.ch_label(k)).collect();
    egui::Window::new(title).open(&mut open).resizable(true).default_size([1100.0, 600.0]).show(ctx, |ui| {
        egui::ScrollArea::both().show(ui, |ui| {
            ui.horizontal(|ui| {
                let hmax = (ui.available_height() - 30.0).max(200.0).min(ctx.screen_rect().height() * 0.68);
                for (k, t) in img.tex.iter().enumerate() {
                    ui.vertical(|ui| {
                        let sz = t.size_vec2();
                        let h = hmax.min(sz.y * 2.0);
                        let r = ui.add(egui::Image::new((t.id(), Vec2::new(h * sz.x / sz.y.max(1.0), h))));
                        if k == focus {
                            ui.painter().rect_stroke(r.rect, 0.0, Stroke::new(2.0, Color32::from_rgb(57, 135, 229)), egui::StrokeKind::Outside);
                        }
                        ui.label(RichText::new(&labels[k]).small());
                    });
                }
            });
        });
    });
    if !open {
        app.detail.big = None;
    }
}

pub fn detail_panel(app: &mut App, ctx: &egui::Context, ui: &mut egui::Ui, mosaic: bool) {
    let vi = app.vi;
    ui.horizontal(|ui| {
        ui.strong(if mosaic { app.tr("Ảnh & thông tin lỗi", "Images & defect information") } else { app.tr("Chi tiết lỗi", "Defect details") });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(if mosaic { app.tr("←/→ để chuyển", "←/→ to move") } else { app.tr("↑/↓ để chuyển", "↑/↓ to move") }).weak().small());
        });
    });
    ui.separator();
    if mosaic && app.mos.bin_file.is_some() {
        crate::mosaic::bin_file_detail(app, ctx, ui);
        return;
    }
    let Some(i) = app.detail.row else {
        ui.label(RichText::new(app.tr("Nhấn vào một lỗi trên bản đồ hoặc trong danh sách.", "Click a defect on the map or in the list.")).weak());
        return;
    };
    if let Some(e) = &app.detail.err {
        ui.colored_label(ERR, e);
        return;
    }
    if app.detail.loading && app.detail.fields.is_empty() {
        ui.label(RichText::new(app.tr("Đang tải…", "Loading…")).weak());
        return;
    }
    if let Some(img) = &mut app.detail.img {
        refresh_imgset(ctx, img, app.mos.stretch);
    }
    let d = app.d.clone().unwrap();
    let fields = app.detail.fields.clone();
    let get = |k: &str| fields.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()).unwrap_or(Value::Null);
    // both directions: a long line (image path, field value) scrolls sideways instead of widening the panel
    egui::ScrollArea::both().auto_shrink([false, false]).id_salt(if mosaic { "mdet" } else { "det" }).show(ui, |ui| {
        ui.horizontal(|ui| {
            symbols::icon(ui, &app.type_symbol(d.ty[i] as usize), app.class_color(d.cls[i]), 22.0);
            ui.label(RichText::new(get("TypeName").to_text()).strong().size(15.0));
            ui.label(RichText::new(format!("· Class {}", get("ClassName").to_text())).weak());
        });
        ui.label(
            RichText::new(format!(
                "DefectId {} · {} · {} {} m",
                get("DefectId").to_text(),
                get("Time").to_text(),
                app.tr("DW từ đầu period", "DW from period start"),
                fmt_num(d.dw[i] as f64, 2, vi)
            ))
            .weak(),
        );
        ui.horizontal(|ui| {
            let has_img = app.detail.img.as_ref().map(|x| !x.tex.is_empty()).unwrap_or(false);
            if has_img && ui.button(app.tr("⬇ Xuất .bin", "⬇ Export .bin")).on_hover_text(app.tr("Tải về file .bin của lỗi này (6 kênh ảnh + đặc trưng)", "Save this defect as a .bin file (6 image channels + features)")).clicked() {
                crate::export::export_bin(app, ctx, i);
            }
            if ui.button(app.tr("⬇ Xuất CSV", "⬇ Export CSV")).on_hover_text(app.tr("Tải về file CSV của lỗi này, giống file xuất từ DataViewer nhà máy", "Download this defect as CSV, like the plant DataViewer export")).clicked() {
                crate::export::export_csv(app, ctx, vec![i]);
            }
        });
        ui.add_space(4.0);
        // images
        match &app.detail.img {
            None => {
                ui.label(RichText::new(app.tr("Đang tìm ảnh…", "Looking for images…")).weak());
            }
            Some(img) if img.tex.is_empty() => {
                let roots = app.image_roots();
                let mut t = if img.image_rows.is_empty() {
                    app.tr("Không có bản ghi ảnh cho lỗi này.", "No image record for this defect.").to_string()
                } else {
                    app.tr("Không tìm thấy file ảnh.", "Image file not found.").to_string()
                };
                for ir in &img.image_rows {
                    if let Some((_, u)) = ir.iter().find(|(k, _)| k == "URL") {
                        t += &format!("\n{}", u.to_text());
                    }
                }
                if roots.is_empty() {
                    t += &format!("\n{}", app.tr("Chưa khai báo thư mục ảnh (tab Cài đặt).", "No image folder set yet (Settings tab)."));
                } else if app.images.building(&roots) {
                    t += &format!("\n{}", app.tr("Đang quét thư mục ảnh, thử lại sau ít giây.", "Scanning the image folders, try again in a few seconds."));
                }
                egui::Frame::new().fill(ui.visuals().faint_bg_color).inner_margin(8.0).corner_radius(4.0).show(ui, |ui| {
                    ui.label(RichText::new(t).weak());
                    if roots.is_empty() && ui.link(app.tr("Cài đặt thư mục ảnh…", "Set the image folders…")).clicked() {
                        app.tab = crate::app::Tab::Settings;
                    }
                });
            }
            Some(_) => channel_grid(app, ui, 3),
        }
        ui.add_space(6.0);
        let keys = [
            "DefectId", "Time", "TypeName", "ClassName", "MechanicalCenterCW", "MechanicalCenterDW", "UserSizeWidth", "UserSizeLength", "MechanicalArea",
            "MechanicalDiagonal", "ImageArea", "Camera", "Bank", "Side", "PanelIdx", "QualityRelevant", "ExceedsQuality", "UUID",
        ];
        let rows: Vec<(String, String)> =
            keys.iter().filter_map(|k| app.detail.fields.iter().find(|(n, _)| n == k)).map(|(k, v)| (k.clone(), val_text(v))).collect();
        kv_grid(ui, if mosaic { "mkv" } else { "kv" }, &rows);
        if let Some(img) = &app.detail.img {
            if img.source.is_some() {
                ui.add_space(4.0);
                let mut r = vec![(app.tr("Đường dẫn", "Path").to_string(), img.path.clone().unwrap_or_default())];
                if let Some(inf) = &img.info {
                    r.extend(inf.rows().into_iter().map(|(k, v)| (k.to_string(), v)));
                }
                egui::CollapsingHeader::new(format!("{} ({})", app.tr("File ảnh", "Image file"), img.source.unwrap_or("").to_uppercase()))
                    .id_salt(if mosaic { "mimgf" } else { "imgf" })
                    .default_open(mosaic)
                    .show(ui, |ui| kv_grid(ui, if mosaic { "mimgkv" } else { "imgkv" }, &r));
            }
        }
        let all: Vec<(String, String)> = app.detail.fields.iter().map(|(k, v)| (k.clone(), val_text(v))).collect();
        egui::CollapsingHeader::new(format!("{} {} {}", app.tr("Tất cả", "All"), all.len(), app.tr("trường của bảng defect", "fields of the defect table")))
            .id_salt(if mosaic { "mall" } else { "all" })
            .show(ui, |ui| kv_grid(ui, if mosaic { "mallkv" } else { "allkv" }, &all));
        crate::features::section(app, ctx, ui, mosaic);
    });
}

pub fn repaint_arc(app: &App) -> Arc<dyn Fn() + Send + Sync> {
    app.repaint.clone()
}
