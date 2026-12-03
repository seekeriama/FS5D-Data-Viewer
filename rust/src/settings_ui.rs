//! Settings tab: open a period, image folders, channel names, symbols and colours,
//! feature name lists, memory.

use crate::app::{App, DEFAULT_CH_NAMES, DEFAULT_ON_TYPES};
use crate::data;
use crate::symbols::{self, SYMBOLS};
use crate::util::fmt_bytes;
use eframe::egui::{self, RichText};
use serde_json::json;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub struct SetUi {
    pub found: Vec<PathBuf>,
    pub found_root: Option<PathBuf>,
    pub list_name: String,
    pub msg: String,
    pub sym_all: bool,
}

/// A section only the admin can change: shown, but greyed out until the admin logs in.
fn admin_section(ui: &mut egui::Ui, title: &str, admin: bool, vi: bool, body: impl FnOnce(&mut egui::Ui)) {
    section(ui, title, |ui| {
        if !admin {
            ui.label(RichText::new(crate::app::tr(vi, "🔒 Chỉ Admin mới thay đổi được mục này (nút 🔒 Admin ở thanh trên cùng).", "🔒 Only the admin can change this (🔒 Admin button in the top bar).")).small().weak());
        }
        ui.add_enabled_ui(admin, body);
    });
}

/// "5 phút trước" / "3 hours ago" for a unix time.
fn age(t: u64, vi: bool) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(t);
    let s = now.saturating_sub(t);
    let (n, vn, en) = match s {
        0..=59 => return crate::app::tr(vi, "vừa xong", "just now").to_string(),
        60..=3599 => (s / 60, "phút", "min"),
        3600..=86399 => (s / 3600, "giờ", "h"),
        _ => (s / 86400, "ngày", "d"),
    };
    if vi {
        format!("{} {} trước", n, vn)
    } else {
        format!("{} {} ago", n, en)
    }
}

fn section(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new().fill(ui.visuals().faint_bg_color).corner_radius(6.0).inner_margin(12.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.strong(RichText::new(title).size(15.0));
        ui.add_space(4.0);
        body(ui);
    });
    ui.add_space(8.0);
}

/// A folder picked/typed by the user: a period opens directly; a parent folder is searched (3 levels).
/// Searched in the background, by name (a network share can be slow and hold many periods).
fn open_folder(app: &mut App, f: &Path) {
    if data::looks_like_period(f) {
        app.open_period(f);
        return;
    }
    app.setui.msg = app.tr("Đang tìm period trong thư mục này…", "Looking for periods in this folder…").to_string();
    app.setui.found.clear();
    let f = f.to_path_buf();
    app.spawn(
        {
            let f = f.clone();
            move || if data::is_period_dir(&f) { vec![f.clone()] } else { data::scan_periods_by_name(&f, 3) }
        },
        move |app, _ctx, found| {
            if found.len() == 1 && found[0] == f {
                app.setui.msg.clear();
                app.open_period(&f);
                return;
            }
            if found.is_empty() {
                app.setui.msg = app.tr("Không thấy period nào (thư mục có file .frm/.MYD/.MYI) trong thư mục này (tìm sâu 3 cấp).", "No period (folder with .frm/.MYD/.MYI files) found in this folder (searched 3 levels deep).").to_string();
                app.setui.found.clear();
                return;
            }
            app.st.set("data_root", json!(f.display().to_string()));
            app.setui.msg = format!("{} {}", found.len(), app.tr("period tìm thấy. Chọn một period để mở.", "periods found. Pick one to open."));
            app.setui.found = found;
            app.setui.found_root = Some(f.clone());
            app.refresh_periods();
        },
    );
}

pub fn ui(app: &mut App, ctx: &egui::Context, ui: &mut egui::Ui) {
    let vi = app.vi;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.set_max_width(980.0);
        if let Some(e) = &app.load_err {
            ui.colored_label(egui::Color32::from_rgb(0xd0, 0x3b, 0x3b), e);
        }
        // ---------- open a period ----------
        let t = app.tr("Mở dữ liệu", "Open data");
        section(ui, t, |ui| {
            ui.label(RichText::new(app.tr(
                "Chọn thư mục một period (chứa các file .frm/.MYD/.MYI), file pack <period>.db.fs5d.zip, hoặc thư mục cha chứa nhiều period — chương trình tìm sâu 3 cấp. Pack ảnh (.fs5d.zip) cạnh period được tự dùng.",
                "Pick a period folder (with .frm/.MYD/.MYI files), a <period>.db.fs5d.zip pack, or a parent folder that holds many periods — searched 3 levels deep. Image packs (.fs5d.zip) next to the period are used automatically.",
            )).weak());
            ui.horizontal(|ui| {
                if ui.button(app.tr("📂 Chọn thư mục…", "📂 Choose folder…")).clicked() {
                    let mut d = rfd::FileDialog::new();
                    if let Some(r) = app.data_root() {
                        d = d.set_directory(r);
                    }
                    if let Some(f) = d.pick_folder() {
                        open_folder(app, &f);
                    }
                }
                if ui.button(app.tr("📦 Mở file pack…", "📦 Open pack file…")).on_hover_text(app.tr("Mở file <period>.db.fs5d.zip trực tiếp, không cần giải nén", "Open a <period>.db.fs5d.zip file directly, no extracting")).clicked() {
                    let mut d = rfd::FileDialog::new().add_filter("FS5D pack", &["zip"]);
                    if let Some(r) = app.data_root() {
                        d = d.set_directory(r);
                    }
                    if let Some(f) = d.pick_file() {
                        open_folder(app, &f);
                    }
                }
                ui.add(egui::TextEdit::singleline(&mut app.open_path).hint_text(crate::app::tr(app.vi, "…hoặc dán đường dẫn", "…or paste a path")).desired_width(420.0));
                if ui.button(app.tr("Mở", "Open")).clicked() && !app.open_path.trim().is_empty() {
                    let p = PathBuf::from(app.open_path.trim().trim_matches('"'));
                    if p.is_dir() || data::is_period_dir(&p) {
                        open_folder(app, &p);
                    } else {
                        app.setui.msg = app.tr("Không tìm thấy thư mục này.", "This folder was not found.").to_string();
                    }
                }
            });
            if let Some(r) = app.data_root() {
                ui.label(RichText::new(format!("{} {}", app.tr("Thư mục dữ liệu:", "Data folder:"), r.display())).small());
            }
            if !app.setui.msg.is_empty() {
                ui.label(&app.setui.msg);
            }
            let found = app.setui.found.clone();
            let root = app.setui.found_root.clone();
            if !found.is_empty() {
                egui::ScrollArea::vertical().id_salt("found").max_height(220.0).show(ui, |ui| {
                    for f in found.iter().rev() {
                        let name = root.as_ref().and_then(|r| f.strip_prefix(r).ok()).map(|x| x.display().to_string()).unwrap_or_else(|| f.display().to_string());
                        let cur = app.period.as_ref().map(|p| data::norm(&p.folder) == data::norm(f)).unwrap_or(false);
                        if ui.selectable_label(cur, name).clicked() {
                            app.open_period(f);
                        }
                    }
                });
            }
        });

        // ---------- image folders ----------
        let t = app.tr("Thư mục ảnh lỗi (.bin, .bmp, pack)", "Defect image folders (.bin, .bmp, pack)");
        section(ui, t, |ui| {
            ui.label(RichText::new(app.tr(
                "Mỗi dòng một thư mục. Thư mục DefectImages cạnh period (tới 3 cấp trên) và các file pack ảnh .fs5d.zip được tự thêm.",
                "One folder per line. A DefectImages folder next to the period (up to 3 levels up) and image packs (.fs5d.zip) are added automatically.",
            )).weak());
            ui.add(egui::TextEdit::multiline(&mut app.image_roots_text).desired_rows(3).desired_width(f32::INFINITY));
            ui.horizontal(|ui| {
                if ui.button(app.tr("➕ Thêm thư mục…", "➕ Add folder…")).clicked() {
                    if let Some(f) = rfd::FileDialog::new().pick_folder() {
                        if !app.image_roots_text.trim().is_empty() {
                            app.image_roots_text.push('\n');
                        }
                        app.image_roots_text.push_str(&f.display().to_string());
                    }
                }
                if ui.button(app.tr("Lưu", "Save")).clicked() {
                    let v: Vec<String> = app.image_roots_text.lines().map(|l| l.trim().trim_matches('"').to_string()).filter(|l| !l.is_empty()).collect();
                    app.st.set("image_roots", json!(v));
                    // only new folders are indexed; the others keep their index
                    app.images.retain(&app.image_roots());
                    app.mos.reset();
                    app.toast(ctx, app.tr("Đã lưu thư mục ảnh.", "Image folders saved.").to_string());
                }
            });
            for r in app.image_roots() {
                let st = match app.images.status(&r) {
                    None => app.tr("chưa lập chỉ mục", "not indexed yet").to_string(),
                    Some(None) => app.tr("đang lập chỉ mục…", "indexing…").to_string(),
                    Some(Some((n, built, _))) => format!(
                        "{} {} · {} {}",
                        crate::util::fmt_int(n as i64, vi),
                        app.tr("file", "files"),
                        app.tr("chỉ mục lập", "indexed"),
                        age(built, vi)
                    ),
                };
                ui.horizontal(|ui| {
                    ui.label(RichText::new(r.display().to_string()).monospace().small());
                    ui.label(RichText::new(if r.exists() { st } else { app.tr("không tồn tại", "does not exist").to_string() }).weak().small());
                    if ui.small_button(app.tr("Lập lại", "Re-index")).clicked() {
                        app.images.forget(&r);
                        app.mos.reset();
                    }
                });
            }
        });

        // ---------- channel names ----------
        let t = app.tr("Tên kênh ảnh", "Image channel names");
        let adm = app.admin;
        admin_section(ui, t, adm, vi, |ui| {
            let mut changed = false;
            egui::Grid::new("chn").show(ui, |ui| {
                for k in 0..app.ch_names.len().max(DEFAULT_CH_NAMES.len()) {
                    if app.ch_names.len() <= k {
                        app.ch_names.push(String::new());
                    }
                    ui.label(format!("{} {}", app.tr("Kênh", "Channel"), k + 1));
                    changed |= ui.add_sized([220.0, 20.0], egui::TextEdit::singleline(&mut app.ch_names[k])).changed();
                    ui.end_row();
                }
            });
            ui.horizontal(|ui| {
                if ui.button(app.tr("Mặc định", "Defaults")).clicked() {
                    app.ch_names = DEFAULT_CH_NAMES.iter().map(|s| s.to_string()).collect();
                    changed = true;
                }
            });
            if changed {
                app.st.set("channel_names", json!(app.ch_names));
            }
        });

        // ---------- symbols / colours / default types ----------
        let t = app.tr("Ký hiệu, màu class và loại lỗi hiện khi mở", "Symbols, class colours and types shown on open");
        let adm = app.admin;
        admin_section(ui, t, adm, vi, |ui| {
            ui.label(RichText::new(app.tr("Ký hiệu = loại lỗi, màu = class (giống DataViewer của máy).", "Symbol = defect type, colour = class (like the plant DataViewer).")).weak());
            ui.horizontal_wrapped(|ui| {
                let mut ch = false;
                for k in 0..=10u8 {
                    let mut c = app.class_color(k);
                    ui.label(format!("Cl {}", k));
                    if ui.color_edit_button_srgba(&mut c).changed() {
                        app.class_colors.insert(k, c);
                        ch = true;
                    }
                    ui.add_space(6.0);
                }
                if ch {
                    app.save_style();
                }
                if ui.button(app.tr("Màu mặc định", "Default colours")).clicked() {
                    app.class_colors.clear();
                    app.save_style();
                }
            });
            ui.separator();
            let types: Vec<String> = match &app.d {
                Some(d) if !app.setui.sym_all => app.f.type_rank.iter().map(|&t| d.types[t].clone()).collect(),
                _ => {
                    let mut v: Vec<String> = app.symbols.keys().cloned().collect();
                    for t in DEFAULT_ON_TYPES {
                        if !v.iter().any(|x| x == t) {
                            v.push(t.to_string());
                        }
                    }
                    if let Some(d) = &app.d {
                        for t in &d.types {
                            if !v.contains(t) {
                                v.push(t.clone());
                            }
                        }
                    }
                    v.sort();
                    v
                }
            };
            ui.checkbox(&mut app.setui.sym_all, crate::app::tr(app.vi, "Hiện cả loại không có trong period này", "Also show types not in this period"));
            let mut sym_changed = false;
            let mut def_changed = false;
            let lower: Vec<String> = app.default_types.iter().map(|x| x.to_lowercase()).collect();
            egui::Grid::new("syms").striped(true).num_columns(3).show(ui, |ui| {
                ui.strong(app.tr("Loại lỗi", "Defect type"));
                ui.strong(app.tr("Ký hiệu", "Symbol"));
                ui.strong(app.tr("Hiện khi mở", "Show on open"));
                ui.end_row();
                for t in &types {
                    let cur = symbols::symbol_for(&app.symbols, t);
                    ui.horizontal(|ui| {
                        symbols::icon(ui, &cur, ui.visuals().text_color(), 14.0);
                        ui.label(t);
                    });
                    let mut pick = cur.clone();
                    egui::ComboBox::from_id_salt(("sym", t)).selected_text(SYMBOLS.iter().find(|s| s.0 == cur).map(|s| if vi { s.1 } else { s.2 }).unwrap_or(&cur)).width(170.0).show_ui(ui, |ui| {
                        for s in SYMBOLS {
                            ui.horizontal(|ui| {
                                symbols::icon(ui, s.0, ui.visuals().text_color(), 14.0);
                                ui.selectable_value(&mut pick, s.0.to_string(), if vi { s.1 } else { s.2 });
                            });
                        }
                    });
                    if pick != cur {
                        app.symbols.insert(t.clone(), pick);
                        sym_changed = true;
                    }
                    let mut on = lower.contains(&t.to_lowercase());
                    if ui.checkbox(&mut on, "").changed() {
                        if on {
                            app.default_types.push(t.clone());
                        } else {
                            app.default_types.retain(|x| x.to_lowercase() != t.to_lowercase());
                        }
                        def_changed = true;
                    }
                    ui.end_row();
                }
            });
            ui.horizontal(|ui| {
                if ui.button(app.tr("Ký hiệu mặc định", "Default symbols")).clicked() {
                    app.symbols.clear();
                    sym_changed = true;
                }
                if ui.button(app.tr("Loại hiện khi mở: mặc định", "Types on open: defaults")).clicked() {
                    app.default_types = DEFAULT_ON_TYPES.iter().map(|s| s.to_string()).collect();
                    def_changed = true;
                }
                if ui.button(app.tr("Áp dụng cho bản đồ ngay", "Apply to the map now")).clicked() {
                    app.apply_default_types();
                    app.f.dirty = true;
                }
            });
            if sym_changed {
                app.save_style();
            }
            if def_changed {
                app.st.set("default_types", json!(app.default_types));
            }
        });

        // ---------- feature name lists ----------
        let t = app.tr("Danh sách tên đặc trưng (features)", "Feature name lists");
        let adm = app.admin;
        admin_section(ui, t, adm, vi, |ui| {
            ui.label(RichText::new(app.tr(
                "File .txt mỗi dòng \"số = tên\" (ví dụ \"19 = Dist. Length BB\"), hoặc file CSV xuất từ DataViewer của máy.",
                "A .txt file with \"number = name\" per line (e.g. \"19 = Dist. Length BB\"), or a CSV exported from the plant DataViewer.",
            )).weak());
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut app.setui.list_name).hint_text(crate::app::tr(app.vi, "Tên danh sách (tùy chọn)", "List name (optional)")).desired_width(200.0));
                if ui.button(app.tr("➕ Thêm file…", "➕ Add file…")).clicked() {
                    if let Some(f) = rfd::FileDialog::new().add_filter("Text / CSV", &["txt", "csv"]).pick_file() {
                        match std::fs::read(&f) {
                            Ok(b) => {
                                let text = crate::util::decode_text_file(&b);
                                let name = if app.setui.list_name.trim().is_empty() {
                                    f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
                                } else {
                                    app.setui.list_name.trim().to_string()
                                };
                                match crate::features::add_list(app, &name, &text) {
                                    Ok(n) => {
                                        app.toast(ctx, format!("{}: {} {}", name, n, app.tr("tên", "names")));
                                        app.setui.list_name.clear();
                                    }
                                    Err(e) => app.toast(ctx, e),
                                }
                            }
                            Err(e) => app.toast(ctx, e.to_string()),
                        }
                    }
                }
            });
            let ls = crate::features::lists(app);
            let act = app.st.str("feature_list_active");
            let mut set_active: Option<Option<String>> = None;
            let mut delete = None;
            let mut new_off: Option<(usize, Option<i64>)> = None;
            let mut export = None;
            egui::Grid::new("fls").striped(true).show(ui, |ui| {
                if ui.radio(act.is_none(), app.tr("(không dùng — đánh số #0, #1…)", "(none — numbered #0, #1…)")).clicked() {
                    set_active = Some(None);
                }
                ui.end_row();
                for (k, l) in ls.iter().enumerate() {
                    let n = l.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let cnt = l.get("names").and_then(|v| v.as_object()).map(|m| m.len()).unwrap_or(0);
                    if ui.radio(act.as_deref() == Some(n.as_str()), format!("{}  ({} {})", n, cnt, app.tr("tên", "names"))).clicked() {
                        set_active = Some(Some(n.clone()));
                    }
                    let off = l.get("offset").and_then(|v| v.as_i64());
                    let mut auto = off.is_none();
                    ui.horizontal(|ui| {
                        if ui.checkbox(&mut auto, app.tr("Lệch tự động", "Auto offset")).changed() {
                            new_off = Some((k, if auto { None } else { Some(0) }));
                        }
                        if let Some(mut o) = off {
                            if ui.add(egui::DragValue::new(&mut o).range(-1000..=1000).prefix(app.tr("lệch ", "offset "))).changed() {
                                new_off = Some((k, Some(o)));
                            }
                        }
                    });
                    if ui.small_button(app.tr("Xuất", "Export")).clicked() {
                        export = Some(k);
                    }
                    if ui.small_button(app.tr("Xóa", "Delete")).clicked() {
                        delete = Some(k);
                    }
                    ui.end_row();
                }
            });
            if let Some(a) = set_active {
                app.st.set("feature_list_active", a.map(|s| json!(s)).unwrap_or(serde_json::Value::Null));
            }
            if let Some((k, o)) = new_off {
                let mut ls = ls.clone();
                ls[k]["offset"] = o.map(|v| json!(v)).unwrap_or(serde_json::Value::Null);
                app.st.set("feature_lists", serde_json::Value::Array(ls));
            }
            if let Some(k) = delete {
                let mut ls = ls.clone();
                let n = ls[k].get("name").and_then(|v| v.as_str()).map(|s| s.to_string());
                ls.remove(k);
                app.st.set("feature_lists", serde_json::Value::Array(ls));
                if n.is_some() && n == act {
                    app.st.set("feature_list_active", serde_json::Value::Null);
                }
            }
            if let Some(k) = export {
                let l = &ls[k];
                let n = l.get("name").and_then(|v| v.as_str()).unwrap_or("features").to_string();
                let mut names: Vec<(i64, String)> = l
                    .get("names")
                    .and_then(|v| v.as_object())
                    .map(|m| m.iter().filter_map(|(k, v)| Some((k.parse().ok()?, v.as_str()?.to_string()))).collect())
                    .unwrap_or_default();
                names.sort();
                if let Some(p) = crate::export::save_dialog(app, &format!("{}.txt", n), ("Text", &["txt"])) {
                    let s: String = names.iter().map(|(k, v)| format!("{} = {}\r\n", k, v)).collect();
                    match std::fs::write(&p, s) {
                        Ok(_) => app.toast(ctx, format!("{} {}", app.tr("Đã lưu", "Saved"), p.display())),
                        Err(e) => app.toast(ctx, e.to_string()),
                    }
                }
            }
        });

        // ---------- one .bin file ----------
        let t = app.tr("Xem một file .bin", "View one .bin file");
        section(ui, t, |ui| {
            if ui.button(app.tr("📄 Chọn file .bin…", "📄 Choose a .bin file…")).clicked() {
                if let Some(f) = rfd::FileDialog::new().add_filter("FS5D defect", &["bin"]).pick_file() {
                    crate::mosaic::open_bin_file(app, f.display().to_string());
                }
            }
        });

        // ---------- memory ----------
        let t = app.tr("Bộ nhớ", "Memory");
        section(ui, t, |ui| {
            ctx.request_repaint_after(std::time::Duration::from_secs(2));
            match crate::util::process_memory() {
                Some((ws, pr)) => {
                    ui.label(format!(
                        "{} {}{}",
                        app.tr("RAM chương trình đang dùng:", "RAM used by the program:"),
                        fmt_bytes(ws, vi),
                        pr.map(|p| format!(" ({} {})", app.tr("riêng", "private"), fmt_bytes(p, vi))).unwrap_or_default()
                    ));
                }
                None => {
                    ui.label("RAM: ?");
                }
            }
            ui.horizontal(|ui| {
                if ui.button(app.tr("Giải phóng bộ nhớ", "Free memory")).clicked() {
                    app.free_memory();
                    app.toast(ctx, app.tr("Đã giải phóng ảnh và period cũ.", "Freed images and the previous period.").to_string());
                }
                ui.label(RichText::new(app.tr("Bỏ ảnh đã đọc, chỉ mục thư mục ảnh và period mở trước đó.", "Drops loaded images, image folder indexes and the previously opened period.")).weak().small());
            });
            ui.separator();
            ui.label(app.tr("Period mở gần đây:", "Recently opened periods:"));
            let rec = app.st.str_list("recent");
            let mut forget = None;
            for r in &rec {
                ui.horizontal(|ui| {
                    if ui.link(r).clicked() {
                        app.open_period(Path::new(r));
                    }
                    if ui.small_button("✖").on_hover_text(app.tr("Quên", "Forget")).clicked() {
                        forget = Some(r.clone());
                    }
                });
            }
            if let Some(f) = forget {
                let v: Vec<String> = rec.iter().filter(|x| **x != f).cloned().collect();
                app.st.set("recent", json!(v));
            }
            if !rec.is_empty() && ui.button(app.tr("Quên tất cả", "Forget all")).clicked() {
                app.st.set("recent", json!([]));
            }
            ui.add_space(6.0);
            ui.label(RichText::new(format!("{} {}", app.tr("Cài đặt lưu tại:", "Settings are stored in:"), app.st.store_location())).weak().small());
            ui.label(RichText::new(format!("FS5D Data Viewer (Rust) {}", env!("CARGO_PKG_VERSION"))).weak().small());
        });
    });
}
