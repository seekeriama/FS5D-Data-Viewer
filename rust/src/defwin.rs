//! Defect window (double-click a tile): all channel images, key sizes, features and the record,
//! Previous / Next through the grid, and the target type of the defect library.

use crate::app::{App, ImgSet};
use crate::defectbin::{FeatureBlock, Gray};
use crate::map;
use eframe::egui::{self, Color32, RichText, Sense, Stroke, Vec2};

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    /// row of the open period
    Row(usize),
    /// library entry (UUID)
    Entry(String),
}

struct Loaded {
    fields: Vec<(String, String)>,
    feats: Option<FeatureBlock>,
    img: Option<ImgSet>,
    err: Option<String>,
}

pub struct DefWin {
    pub items: Vec<Item>,
    pub pos: usize,
    /// opened from the Library tab (number keys assign there)
    pub lib_tab: bool,
    gen: u64,
    data: Option<Loaded>,
    tab: u8,
    stretch: bool,
    big: Option<usize>,
}

pub fn open(app: &mut App, items: Vec<Item>, pos: usize, lib_tab: bool) {
    if items.is_empty() {
        return;
    }
    let stretch = app.dw.as_ref().map(|w| w.stretch).unwrap_or(false);
    let tab = app.dw.as_ref().map(|w| w.tab).unwrap_or(0);
    app.dw = Some(DefWin { items, pos: pos.min(usize::MAX), lib_tab, gen: 0, data: None, tab, stretch, big: None });
    load(app);
}

fn load(app: &mut App) {
    let Some(w) = app.dw.as_mut() else { return };
    w.gen += 1;
    w.data = None;
    w.big = None;
    let gen = w.gen;
    let it = w.items[w.pos].clone();
    match it {
        Item::Row(r) => {
            let Some(p) = app.period.clone() else { return };
            let images = app.images.clone();
            let roots = app.image_roots();
            let rp = app.repaint.clone();
            app.spawn(
                move || {
                    let f = p.row_dict("defect", r, false);
                    let imgs = crate::data::load_defect_images(&p, &images, &roots, r, &rp);
                    let did = f.as_ref().ok().and_then(|f| f.iter().find(|(k, _)| k == "DefectId").and_then(|(_, v)| v.as_i64())).unwrap_or(0);
                    let fb = crate::export::defect_features(&p, did).or(imgs.features.clone());
                    (f, imgs, fb)
                },
                move |app, ctx, (f, imgs, fb)| {
                    let Some(w) = app.dw.as_mut() else { return };
                    if w.gen != gen {
                        return;
                    }
                    let (fields, err) = match f {
                        Ok(f) => (f.iter().map(|(k, v)| (k.clone(), map::val_text(v))).collect(), None),
                        Err(e) => (vec![], Some(e)),
                    };
                    let img = Some(map::make_imgset(ctx, Some(r), imgs, false));
                    w.data = Some(Loaded { fields, feats: fb, img, err });
                },
            );
        }
        Item::Entry(u) => {
            let Some(lib) = &app.lib.lib else { return };
            let Some(e) = lib.get(&u).cloned() else { return };
            let side_path = if e.side.is_empty() { None } else { Some(lib.path(&e.side)) };
            let bin = lib.bin_path(&e);
            app.spawn(
                move || {
                    let side = side_path.and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
                    let imgs = bin.as_ref().map(|b| crate::data::load_bin_file(b));
                    (e, side, imgs)
                },
                move |app, ctx, (e, side, imgs)| {
                    let Some(w) = app.dw.as_mut() else { return };
                    if w.gen != gen {
                        return;
                    }
                    let mut fields = side.as_ref().map(crate::library::side_fields).unwrap_or_default();
                    // side files keep floats at full precision; show 4 decimals like the period detail panel
                    for (_, v) in fields.iter_mut() {
                        if v.split_once('.').is_some_and(|(_, d)| d.len() > 4) {
                            if let Ok(x) = v.parse::<f64>() {
                                *v = format!("{:.4}", x);
                            }
                        }
                    }
                    if fields.is_empty() {
                        fields = vec![
                            ("UUID".into(), e.uuid.clone()),
                            ("Time".into(), e.time.clone()),
                            ("TypeName".into(), e.scanner.clone()),
                            ("ClassName".into(), e.class.clone()),
                            ("Camera".into(), e.camera.to_string()),
                        ];
                    }
                    fields.insert(0, ("Library target type".into(), e.target.clone()));
                    fields.insert(1, ("Library comment".into(), e.comment.clone()));
                    fields.insert(2, ("Period".into(), e.period.clone()));
                    let mut feats = side.as_ref().and_then(crate::library::side_features);
                    let (img, err) = match imgs {
                        None => (None, None),
                        Some(Ok(d)) => {
                            if feats.is_none() {
                                feats = d.features.clone();
                            }
                            (Some(map::make_imgset(ctx, None, d, false)), None)
                        }
                        Some(Err(x)) => (None, Some(x)),
                    };
                    w.data = Some(Loaded { fields, feats, img, err });
                },
            );
        }
    }
}

fn get<'a>(f: &'a [(String, String)], k: &str) -> &'a str {
    f.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str()).unwrap_or("")
}

fn feat_by_name(names: &[String], fb: &FeatureBlock, want: &str) -> Option<f64> {
    let w = want.to_lowercase();
    names.iter().position(|n| n.to_lowercase() == w).and_then(|k| fb.values.get(k).copied()).filter(|v| v.is_finite())
}

fn chan_range(g: &Gray) -> (u8, u8) {
    let mut a = 255u8;
    let mut b = 0u8;
    for &p in &g.px {
        a = a.min(p);
        b = b.max(p);
    }
    (a, b)
}

pub fn window(app: &mut App, ctx: &egui::Context) {
    let Some(mut w) = app.dw.take() else { return };
    let mut open = true;
    let mut go: Option<usize> = None;
    let mut set_target: Option<String> = None;
    let n = w.items.len();
    let it = w.items[w.pos].clone();
    let has_lib = app.lib.lib.is_some();
    let is_admin = app.full_admin;
    let cur_target = crate::libtab::target_of(app, &it);
    let types = app.lib.types();
    let nl = crate::features::active(app);
    let title = match &w.data {
        Some(d) => format!("Defect · {} · {}", get(&d.fields, "Time"), get(&d.fields, "UUID")),
        None => "Defect".to_string(),
    };
    let ch_labels: Vec<String> = (0..6).map(|k| app.ch_label(k)).collect();
    // keys: ←/→ previous/next, 1-9,0 and a-k target type (then next), Esc closes
    if !ctx.wants_keyboard_input() {
        ctx.input(|i| {
            if i.key_pressed(egui::Key::ArrowRight) || i.key_pressed(egui::Key::PageDown) {
                go = Some((w.pos + 1).min(n - 1));
            }
            if i.key_pressed(egui::Key::ArrowLeft) || i.key_pressed(egui::Key::PageUp) {
                go = Some(w.pos.saturating_sub(1));
            }
            if i.key_pressed(egui::Key::Escape) {
                open = false;
            }
            if let Some(k) = crate::libtab::type_key_pressed(i).filter(|_| is_admin) {
                if let Some(t) = types.get(k) {
                    set_target = Some(t.clone());
                }
            }
        });
    }
    egui::Window::new(title).id(egui::Id::new("defwin")).open(&mut open).resizable(true).collapsible(false).default_size([1180.0, 470.0]).show(ctx, |ui| {
        // header
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(w.pos > 0, egui::Button::new("◀ Previous")).clicked() {
                go = Some(w.pos - 1);
            }
            ui.label(format!("{} / {}", w.pos + 1, n));
            if ui.add_enabled(w.pos + 1 < n, egui::Button::new("Next ▶")).clicked() {
                go = Some(w.pos + 1);
            }
            ui.separator();
            if let Some(d) = &w.data {
                ui.label("Scanner:");
                ui.label(RichText::new(get(&d.fields, "TypeName")).strong());
                ui.label(format!("· Class {} · Camera {} · No. {}", get(&d.fields, "ClassName"), get(&d.fields, "Camera"), get(&d.fields, "DefectId")));
            }
            if !is_admin {
                return;
            }
            ui.separator();
            ui.label("Target type:");
            let mut sel = cur_target.clone().unwrap_or_default();
            ui.add_enabled_ui(true, |ui| {
                egui::ComboBox::from_id_salt("dwtc").selected_text(if sel.is_empty() { "(not in library)".to_string() } else { sel.clone() }).width(200.0).show_ui(ui, |ui| {
                    for (k, t) in types.iter().enumerate() {
                        let lab = if k < 10 { format!("{}  {}", (k + 1) % 10, t) } else { format!("    {}", t) };
                        ui.selectable_value(&mut sel, t.clone(), lab);
                    }
                });
            });
            if !sel.is_empty() && Some(&sel) != cur_target.as_ref() {
                set_target = Some(sel);
            }
            if !has_lib {
                ui.label(RichText::new("(you are asked to name a library first)").weak().small());
            }
        });
        ui.separator();
        let Some(d) = &mut w.data else {
            ui.label(RichText::new("Loading…").weak());
            return;
        };
        if let Some(e) = &d.err {
            ui.colored_label(map::ERR, e);
        }
        // key sizes
        let names = d.feats.as_ref().map(|b| crate::features::names_for(&nl, b)).unwrap_or_default();
        let fnum = |k: &str| get(&d.fields, k).replace(',', ".").parse::<f64>().ok();
        let mut chips: Vec<(&str, Option<f64>, &str)> = vec![("Length", fnum("UserSizeLength"), "mm"), ("Width", fnum("UserSizeWidth"), "mm")];
        if let Some(fb) = &d.feats {
            for (lab, nm, u) in [
                ("Core L 75%", "Core Length 75%", "mm"),
                ("Core W 75%", "Core Width 75%", "mm"),
                ("Adapted optic L", "Adapted Optic Length (UF 32)", "mm"),
                ("Adapted core L", "Adapted Core Length (UF34)", "mm"),
                ("Adapted core W", "Adapted Core Width (UF35)", "mm"),
            ] {
                chips.push((lab, feat_by_name(&names, fb, nm), u));
            }
        }
        chips.push(("Area", fnum("MechanicalArea"), "mm²"));
        if let Some(fb) = &d.feats {
            chips.push(("Thickness", feat_by_name(&names, fb, "Thickness"), "mm"));
            chips.push(("Height", feat_by_name(&names, fb, "Height"), ""));
        }
        ui.horizontal_wrapped(|ui| {
            for (lab, v, u) in chips {
                let Some(v) = v else { continue };
                egui::Frame::new().inner_margin(egui::Margin::symmetric(8, 3)).stroke(Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color)).show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(format!("{:.2} {}", v, u)).strong().size(15.0).color(Color32::from_rgb(0x2a, 0x7a, 0xd0)));
                        ui.label(RichText::new(lab).small().weak());
                    });
                });
            }
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            for (k, t) in ["Images", "Features", "Record"].iter().enumerate() {
                if ui.selectable_label(w.tab == k as u8, *t).clicked() {
                    w.tab = k as u8;
                }
            }
        });
        ui.separator();
        match w.tab {
            0 => {
                ui.horizontal(|ui| {
                    if ui.selectable_label(w.stretch, "Contrast stretched").clicked() {
                        w.stretch = true;
                    }
                    if ui.selectable_label(!w.stretch, "Raw values").clicked() {
                        w.stretch = false;
                    }
                    ui.label(RichText::new("Click a channel to enlarge it and read pixel values.").weak());
                });
                let Some(img) = &mut d.img else {
                    ui.label(RichText::new("This defect has no image file.").weak());
                    return;
                };
                map::refresh_imgset(ctx, img, w.stretch);
                if img.tex.is_empty() {
                    ui.label(RichText::new("Image file not found (check the image folders in Settings).").weak());
                    return;
                }
                let k = img.tex.len();
                egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                    if let Some(b) = w.big.filter(|&b| b < k) {
                        let t = &img.tex[b];
                        let g = &img.grays[b];
                        let sz = t.size_vec2();
                        let h = (ui.available_height() - 30.0).max(240.0);
                        let s = (h / sz.y).min((ui.available_width() - 10.0) / sz.x).max(0.5);
                        let r = ui.add(egui::Image::new((t.id(), sz * s)).sense(Sense::click()));
                        let mut info = format!("{} · {}×{} px · click to go back", ch_labels.get(b).cloned().unwrap_or_default(), g.w, g.h);
                        if let Some(p) = r.hover_pos() {
                            let x = ((p.x - r.rect.left()) / s) as usize;
                            let y = ((p.y - r.rect.top()) / s) as usize;
                            if x < g.w && y < g.h {
                                info = format!("x {} · y {} · value {}   ({})", x, y, g.px[y * g.w + x], info);
                            }
                        }
                        ui.label(RichText::new(info).small());
                        if r.clicked() {
                            w.big = None;
                        }
                    } else {
                        let gap = 8.0;
                        let cw = ((ui.available_width() - gap * (k as f32 - 1.0)) / k as f32).max(80.0);
                        let maxh = (ui.available_height() - 30.0).max(120.0);
                        ui.horizontal(|ui| {
                            for (c, t) in img.tex.iter().enumerate() {
                                ui.vertical(|ui| {
                                    let sz = t.size_vec2();
                                    let s = (cw / sz.x.max(1.0)).min(maxh / sz.y.max(1.0));
                                    let r = ui.add(egui::Image::new((t.id(), sz * s)).sense(Sense::click()).bg_fill(Color32::BLACK));
                                    let (a, b) = chan_range(&img.grays[c]);
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new(format!("Ch {}", c + 1)).strong().small());
                                        ui.label(RichText::new(format!("{}–{}", a, b)).small().weak());
                                    });
                                    if r.on_hover_text(ch_labels.get(c).cloned().unwrap_or_default()).clicked() {
                                        w.big = Some(c);
                                    }
                                });
                            }
                        });
                    }
                });
            }
            1 => {
                let fb = d.feats.clone();
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| match fb {
                    Some(b) => crate::features::show_blocks(app, ui, &[b], &[]),
                    None => {
                        ui.label(RichText::new("No feature values for this defect.").weak());
                    }
                });
            }
            _ => {
                let rows = d.fields.clone();
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| map::kv_grid(ui, "dwrec", &rows));
            }
        }
    });
    if let Some(t) = set_target {
        crate::libtab::assign_item(app, &it, t);
        if app.lib.lib.is_some() && w.pos + 1 < n {
            go = Some(w.pos + 1);
        }
        app.lib.invalidate();
    }
    if !open {
        return;
    }
    let moved = go.filter(|&g| g != w.pos);
    if let Some(g) = moved {
        w.pos = g;
    }
    app.dw = Some(w);
    if moved.is_some() {
        if let Some(Item::Row(r)) = app.dw.as_ref().map(|w| w.items[w.pos].clone()) {
            if app.tab == crate::app::Tab::Mosaic {
                app.mos.scroll_to = Some(r);
            }
        }
        if app.tab == crate::app::Tab::Library {
            if let Some(w) = &app.dw {
                let k = app.lib.list.get(w.pos).copied();
                if let Some(k) = k {
                    app.lib.focus = Some(k);
                    app.lib.sel = [k].into_iter().collect();
                    app.lib.scroll_to = Some(k);
                }
            }
        }
        load(app);
    }
}
