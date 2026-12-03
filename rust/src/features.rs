//! Feature values (defectdata.FeatureSetData / .bin feature block) and the plant's feature name lists.

use crate::app::App;
use crate::defectbin::FeatureBlock;
use eframe::egui::{self, RichText};
use serde_json::{json, Value as J};
use std::collections::BTreeMap;

/// Active name list: (names by number, offset (None = automatic), decimals by number).
pub struct NameList {
    pub name: String,
    pub names: BTreeMap<i64, String>,
    pub offset: Option<i64>,
    pub decimals: BTreeMap<i64, usize>,
}

pub fn lists(app: &App) -> Vec<J> {
    app.st.get("feature_lists").and_then(|v| v.as_array()).cloned().unwrap_or_default()
}

fn parse_list(l: &J) -> Option<NameList> {
    let names: BTreeMap<i64, String> = l
        .get("names")?
        .as_object()?
        .iter()
        .filter_map(|(k, v)| Some((k.parse().ok()?, v.as_str()?.to_string())))
        .collect();
    let decimals = l
        .get("decimals")
        .and_then(|v| v.as_object())
        .map(|m| m.iter().filter_map(|(k, v)| Some((k.parse().ok()?, v.as_u64()? as usize))).collect())
        .unwrap_or_default();
    Some(NameList { name: l.get("name")?.as_str()?.to_string(), names, offset: l.get("offset").and_then(|v| v.as_i64()), decimals })
}

pub fn active(app: &App) -> Option<NameList> {
    let a = app.st.str("feature_list_active")?;
    lists(app).iter().find(|l| l.get("name").and_then(|n| n.as_str()) == Some(a.as_str())).and_then(parse_list)
}

/// Value #k -> (number in the list, name, decimals); only for the image-defect block.
pub fn labeler(nl: &Option<NameList>, b: &FeatureBlock) -> Option<Vec<(i64, Option<String>, Option<usize>)>> {
    let nl = nl.as_ref()?;
    if !(b.name == "FS5D-ImageBlobber" || b.name.is_empty() || b.name == "(file .bin)") {
        return None;
    }
    let off = nl.offset.unwrap_or_else(|| {
        let mx = nl.names.keys().max().copied().unwrap_or(0);
        (mx + 1 - b.values.len() as i64).max(0)
    });
    Some((0..b.values.len()).map(|k| {
        let no = k as i64 + off;
        (no, nl.names.get(&no).cloned(), nl.decimals.get(&no).copied())
    }).collect())
}

pub fn fmt_feat(v: f64) -> String {
    if !v.is_finite() {
        return format!("{}", v);
    }
    if v == 0.0 {
        return "0".into();
    }
    let a = v.abs();
    if !(1e-4..1e6).contains(&a) {
        format!("{:.4e}", v)
    } else {
        let s = format!("{:.7}", v);
        // 7 significant digits, no trailing zeros
        let digits = 7i32 - (a.log10().floor() as i32 + 1);
        let s2 = format!("{:.*}", digits.max(0) as usize, v);
        let s2 = if s2.contains('.') { s2.trim_end_matches('0').trim_end_matches('.').to_string() } else { s2 };
        if s2.is_empty() {
            s
        } else {
            s2
        }
    }
}

/// "Features" section of a detail panel (loaded when opened).
pub fn section(app: &mut App, _ctx: &egui::Context, ui: &mut egui::Ui, mosaic: bool) {
    let open_key = "feat_open";
    let was_open = app.st.bool(open_key);
    let title = match &app.detail.feats {
        Some((b, _)) if !b.is_empty() => format!(
            "{} — {}",
            app.tr("Đặc trưng (features)", "Features"),
            b.iter().map(|x| format!("{} {}", x.values.len(), app.tr("giá trị", "values"))).collect::<Vec<_>>().join(" + ")
        ),
        _ => app.tr("Đặc trưng (features)", "Features").to_string(),
    };
    let r = egui::CollapsingHeader::new(title).id_salt(if mosaic { "mfeat" } else { "feat" }).default_open(was_open).show(ui, |ui| {
        if app.detail.feats.is_none() {
            if !app.detail.feats_loading {
                load(app);
            }
            ui.label(RichText::new(app.tr("Đang tải… (lần đầu mỗi period mất vài giây để lập chỉ mục)", "Loading… (the first time in a period takes a few seconds to build the index)")).weak());
            return;
        }
        let (blocks, fcols) = app.detail.feats.clone().unwrap();
        show_blocks(app, ui, &blocks, &fcols);
    });
    let now_open = r.fully_open() || r.body_returned.is_some();
    if now_open != was_open {
        app.st.set(open_key, json!(now_open));
    }
}

fn load(app: &mut App) {
    let Some(i) = app.detail.row else { return };
    let Some(p) = app.period.clone() else { return };
    app.detail.feats_loading = true;
    let gen = app.detail.gen;
    app.spawn(
        move || {
            let (_, did) = p.defect_key(i);
            p.features(did)
        },
        move |app, _, r| {
            if app.detail.gen == gen {
                app.detail.feats = Some(r);
                app.detail.feats_loading = false;
            }
        },
    );
}

pub fn show_blocks(app: &mut App, ui: &mut egui::Ui, blocks: &[FeatureBlock], fcols: &[Vec<(String, f64)>]) {
    if blocks.is_empty() {
        ui.label(RichText::new(app.tr("Lỗi này không có dữ liệu đặc trưng.", "This defect has no feature data.")).weak());
        return;
    }
    let nl = active(app);
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut app.detail.feat_hide_zero, crate::app::tr(app.vi, "Ẩn giá trị 0", "Hide zero values"));
        ui.add(egui::TextEdit::singleline(&mut app.detail.feat_q).hint_text(crate::app::tr(app.vi, "Tìm tên đặc trưng…", "Search feature name…")).desired_width(160.0));
    });
    ui.label(
        RichText::new(match &nl {
            Some(l) => format!("{} {}", app.tr("Tên theo danh sách:", "Names from list:"), l.name),
            None => app.tr("Chưa chọn danh sách tên → đánh số #0, #1… (thêm file .txt trong Cài đặt)", "No name list chosen → numbered #0, #1… (add a .txt file in Settings)").to_string(),
        })
        .weak()
        .small(),
    );
    let q = app.detail.feat_q.to_lowercase();
    for b in blocks {
        let nz = b.values.iter().filter(|&&x| x != 0.0).count();
        ui.label(RichText::new(format!("{} · {} {}, {} {}", if b.name.is_empty() { app.tr("Khối đặc trưng", "Feature block") } else { &b.name }, b.values.len(), app.tr("giá trị", "values"), nz, app.tr("khác 0", "non-zero"))).strong());
        let lab = labeler(&nl, b);
        let rows: Vec<(String, String, f64)> = b
            .values
            .iter()
            .enumerate()
            .filter(|(_, &v)| !(app.detail.feat_hide_zero && v == 0.0))
            .map(|(k, &v)| {
                let (no, name) = match &lab {
                    Some(l) => (l[k].0.to_string(), l[k].1.clone().unwrap_or_else(|| format!("#{}", k))),
                    None => (format!("#{}", k), String::new()),
                };
                (no, name, v)
            })
            .filter(|(no, name, _)| q.is_empty() || name.to_lowercase().contains(&q) || no.contains(&q))
            .collect();
        let rows: Vec<(String, RichText, RichText)> = rows
            .into_iter()
            .map(|(no, name, v)| {
                let t = RichText::new(fmt_feat(v)).monospace();
                (no, RichText::new(name), if v == 0.0 { t.weak() } else { t })
            })
            .collect();
        crate::map::kv_table(ui, &rows);
    }
    for f in fcols {
        if f.iter().any(|(_, v)| *v != 0.0) {
            ui.label(RichText::new(app.tr("Cột F0…F19 (bảng defectdata)", "Columns F0…F19 (defectdata table)")).strong());
            let rows: Vec<(String, RichText, RichText)> =
                f.iter().map(|(k, v)| (String::new(), RichText::new(k).weak(), RichText::new(fmt_feat(*v)).monospace())).collect();
            crate::map::kv_table(ui, &rows);
        }
    }
}

/// '19 = Dist. Length BB' (also tab ; , :) per line, or a plant DataViewer CSV export ("name,value" per line).
pub fn parse_feature_names(text: &str) -> BTreeMap<i64, String> {
    let mut out = BTreeMap::new();
    for line in text.lines() {
        let l = line.trim();
        let digits: String = l.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() {
            continue;
        }
        let rest = l[digits.len()..].trim_start();
        if let Some(c) = rest.chars().next() {
            if "=\t;,:".contains(c) {
                let name = rest[c.len_utf8()..].trim();
                if !name.is_empty() {
                    out.insert(digits.parse().unwrap_or(0), name.to_string());
                }
            }
        }
    }
    if out.len() >= 10 {
        return out;
    }
    // a defect exported from the plant DataViewer as CSV: names numbered by line
    out.clear();
    for line in text.lines() {
        let l = line.trim();
        if let Some(k) = l.rfind([',', ';', '\t']) {
            let name = l[..k].trim();
            if !name.is_empty() {
                let n = out.len() as i64;
                out.insert(n, name.to_string());
            }
        }
    }
    if out.len() >= 50 {
        out
    } else {
        BTreeMap::new()
    }
}

/// Decimals of each value line of a DataViewer CSV export, by line number.
pub fn csv_decimals(text: &str) -> BTreeMap<i64, usize> {
    let mut dec = BTreeMap::new();
    let mut n = 0i64;
    for line in text.lines() {
        let l = line.trim();
        let Some(k) = l.rfind(',') else { continue };
        let (name, val) = (&l[..k], l[k + 1..].trim());
        if name.trim().is_empty() {
            continue;
        }
        if val.parse::<f64>().is_ok() {
            dec.insert(n, val.split_once('.').map(|x| x.1.len()).unwrap_or(0));
        }
        n += 1;
    }
    dec
}

pub fn add_list(app: &mut App, name: &str, text: &str) -> Result<usize, String> {
    let names = parse_feature_names(text);
    if names.is_empty() {
        return Err(app
            .tr(
                "Không đọc được tên đặc trưng nào. Mỗi dòng cần dạng \"số = tên\" (ví dụ \"19 = Dist. Length BB\").",
                "No feature names found. Each line needs \"number = name\" (e.g. \"19 = Dist. Length BB\").",
            )
            .to_string());
    }
    let mut ls = lists(app);
    ls.retain(|l| l.get("name").and_then(|n| n.as_str()) != Some(name));
    let mut entry = json!({"name": name, "names": names.iter().map(|(k, v)| (k.to_string(), json!(v))).collect::<serde_json::Map<_, _>>(), "offset": null});
    let numbered = text.lines().any(|l| {
        let t = l.trim_start();
        let d: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
        !d.is_empty() && t[d.len()..].trim_start().starts_with('=')
    });
    if !numbered {
        entry["decimals"] = json!(csv_decimals(text).iter().map(|(k, v)| (k.to_string(), json!(v))).collect::<serde_json::Map<_, _>>());
    }
    let n = names.len();
    ls.push(entry);
    app.st.set("feature_lists", J::Array(ls));
    app.st.set("feature_list_active", json!(name));
    Ok(n)
}

/// Feature names of the ISRA Toolkit (564 values of the FS5D-ImageBlobber block, value #0 = "Dist. Length BB").
pub const DEFAULT_NAMES_TXT: &str = include_str!("default_feature_names.txt");

/// A name for every value of a block: the active name list, else the Toolkit's list (564 values), else "Feature k".
pub fn names_for(nl: &Option<NameList>, b: &FeatureBlock) -> Vec<String> {
    let def: Vec<&str> = DEFAULT_NAMES_TXT.lines().collect();
    let lab = labeler(nl, b);
    (0..b.values.len())
        .map(|k| {
            if let Some(n) = lab.as_ref().and_then(|l| l[k].1.clone()) {
                return n;
            }
            if def.len() == b.values.len() {
                return def[k].to_string();
            }
            format!("Feature {}", k + 1)
        })
        .collect()
}
