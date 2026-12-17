//! Exports: DataViewer-style CSV of one / many defects (defectcsv.py), the filtered list, a defect as .bin
//! (defectbin.build_bin), and a whole table as CSV.

use crate::app::App;
use crate::data::Period;
use crate::defectbin::{self, FeatureBlock, Gray};
use crate::features::{self, NameList};
use crate::myisam::Value;
use crate::util::{clock, date_dmy, guid_to_le_bytes, to_cp1252};
use eframe::egui;
use serde_json::json;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;

type Row = Vec<(String, Value)>;

fn get<'a>(d: &'a Row, k: &str) -> &'a Value {
    d.iter().find(|(n, _)| n == k).map(|(_, v)| v).unwrap_or(&Value::Null)
}
fn gf(d: &Row, k: &str) -> f64 {
    get(d, k).as_f64().filter(|v| v.is_finite()).unwrap_or(0.0)
}
fn gi(d: &Row, k: &str) -> i64 {
    get(d, k).as_i64().unwrap_or(0)
}
fn gs(d: &Row, k: &str) -> String {
    match get(d, k) {
        Value::Null => String::new(),
        v => v.to_text(),
    }
}
fn g15(x: f64) -> f64 {
    format!("{:.14e}", x).parse().unwrap_or(x)
}
fn ff(v: f64, dec: usize) -> String {
    format!("{:.*}", dec, v)
}

/// Python repr() of a float.
pub fn py_repr(v: f64) -> String {
    if v.is_nan() {
        return "nan".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "inf".into() } else { "-inf".into() };
    }
    let a = v.abs();
    if v != 0.0 && !(1e-4..1e16).contains(&a) {
        let s = format!("{:e}", v);
        let (m, e) = s.split_once('e').unwrap();
        let ei: i32 = e.parse().unwrap();
        return format!("{}e{}{:02}", m, if ei < 0 { '-' } else { '+' }, ei.abs());
    }
    let s = format!("{}", v);
    if s.contains('.') {
        s
    } else {
        s + ".0"
    }
}

fn image_rect(d: &Row) -> (f64, f64, f64, f64) {
    let (mcx, mcy) = (g15(gf(d, "MechanicalCenterCW")), g15(gf(d, "MechanicalCenterDW")));
    let (ml, mt) = (g15(gf(d, "MechanicalBoundingBoxLeft")), g15(gf(d, "MechanicalBoundingBoxTop")));
    let (mw, ml2) = (g15(gf(d, "MechanicalBoundingBoxWidth")), g15(gf(d, "MechanicalBoundingBoxLength")));
    let (rx, ry) = (g15(gf(d, "ResolutionCW")), g15(gf(d, "ResolutionDW")));
    let (cx, cy) = (gf(d, "ImageCenterCW"), gf(d, "ImageCenterDW"));
    if rx == 0.0 || ry == 0.0 {
        return (cx, cy, 0.0, 0.0);
    }
    (cx - (mcx - ml) / rx, cy + (mt - mcy) * (1.0 / ry), mw / rx, ml2 * (1.0 / ry))
}

/// The 47 defect fields of the DataViewer export.
fn head_fields(d: &Row, fb: Option<&FeatureBlock>) -> Vec<(&'static str, String)> {
    head_fields_opt(d, fb, false)
}

/// `blank_missing`: a field that is not in `d` gives an empty cell instead of 0 (library defects imported from a
/// Toolkit drop have only the few fields of their .bin file).
fn head_fields_opt(d: &Row, fb: Option<&FeatureBlock>, blank_missing: bool) -> Vec<(&'static str, String)> {
    let has = |k: &str| !blank_missing || d.iter().any(|(n, v)| n == k && !matches!(v, Value::Null));
    let geo = has("MechanicalCenterCW") && has("MechanicalCenterDW");
    let (il, it, iw, ih) = image_rect(d);
    let pr = gi(d, "Priority");
    let tn = gs(d, "TypeName");
    let dt = gs(d, "Time").replace('-', ".");
    let (mcx, mcy) = (gf(d, "MechanicalCenterCW"), gf(d, "MechanicalCenterDW"));
    let i = |k: &str| if has(k) { gi(d, k).to_string() } else { String::new() };
    let f = |k: &str, n: usize| if has(k) { ff(gf(d, k), n) } else { String::new() };
    let g = |v: f64, n: usize| if geo { ff(v, n) } else { String::new() };
    let gb = |k: &str, v: f64| if geo && has(k) { ff(v, 2) } else { String::new() };
    let img = geo && has("ImageCenterCW");
    let ir = |v: f64| if img { ff(v, 2) } else { String::new() };
    vec![
        ("Date and Time", dt.clone()),
        ("Date", dt.chars().take(10).collect()),
        ("Time", dt.chars().skip(11).collect()),
        ("Side", i("Side")),
        ("Bank", i("Bank")),
        ("Camera", i("Camera")),
        ("Type", i("Type")),
        ("Panel UUID", gs(d, "PanelUUID").to_lowercase()),
        ("Defect UUID", gs(d, "UUID").to_lowercase()),
        ("Camera Bank ID", f("Reserved3", 3)),
        ("Camera ID", f("Reserved4", 3)),
        ("Mechanical Pos. CD", g(mcx, 2)),
        ("Mechanical Pos. MD", g(mcy, 2)),
        ("Mechanical B.Box Left", f("MechanicalBoundingBoxLeft", 2)),
        ("Mechanical B.Box Top", f("MechanicalBoundingBoxTop", 2)),
        ("Material Pos. CD", f("MaterialCenterCW", 2)),
        ("Material Pos. MD", f("MaterialCenterDW", 2)),
        ("Material B.Box Left", gb("MechanicalBoundingBoxLeft", gf(d, "MechanicalBoundingBoxLeft") - mcx)),
        ("Material B.Box Top", gb("MechanicalBoundingBoxTop", gf(d, "MechanicalBoundingBoxTop") - mcy)),
        ("Width", f("MechanicalBoundingBoxWidth", 2)),
        ("Length", f("MechanicalBoundingBoxLength", 2)),
        ("Area", f("MechanicalArea", 2)),
        ("Diagonal", f("MechanicalDiagonal", 2)),
        ("Type Name", if pr != 0 { format!("(T {} / {}) {}", pr & 0xffff, pr >> 16, tn) } else { tn }),
        ("Type ID", gs(d, "TypeUUID").to_lowercase()),
        ("Class Name", gs(d, "ClassName")),
        ("Class ID", gs(d, "ClassUUID").to_lowercase()),
        ("Image Center CD", f("ImageCenterCW", 2)),
        ("Image Center MD", f("ImageCenterDW", 2)),
        ("Image B.Box Left", ir(il)),
        ("Image B.Box Top", ir(it)),
        ("Image B.Box Width", ir(iw)),
        ("Image B.Box Length", ir(ih)),
        ("Image Area", f("ImageArea", 2)),
        ("Image Diagonal", f("ImageDiagonal", 2)),
        ("Channel", i("Channel")),
        ("Generator", fb.map(|b| b.name.clone()).unwrap_or_default()),
        ("Feature Set UUID", fb.map(|b| b.type_guid.to_lowercase()).unwrap_or_default()),
        ("Resolution CD", f("ResolutionCW", 3)),
        ("Resolution MD", f("ResolutionDW", 3)),
        ("Flags", i("Flags")),
        ("No.", i("BlobId")),
        ("No0", i("BlobId0")),
        ("Sensitivity Area", i("RegionId")),
        ("Quality-relevant", i("QualityRelevant")),
        ("Reject", i("ExceedsQuality")),
        ("Angle aligned BBox", f("TiltedSizeAngle", 3)),
    ]
}

fn feature_labels(fb: &FeatureBlock, nl: &Option<NameList>) -> Vec<(String, Option<usize>)> {
    match features::labeler(nl, fb) {
        Some(l) => l.into_iter().enumerate().map(|(k, (_, n, dec))| (n.unwrap_or_else(|| format!("#{}", k)), dec)).collect(),
        None => {
            let pre = if fb.name.is_empty() { "Feature".to_string() } else { fb.name.clone() };
            (0..fb.values.len()).map(|k| (format!("{} #{}", pre, k), None)).collect()
        }
    }
}

fn fv(v: f64, dec: Option<usize>) -> String {
    match dec {
        None => py_repr(v),
        Some(d) => ff(v, d),
    }
}

fn esc(s: &str) -> String {
    if s.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// Plate columns added when the Plate ID option is on (values from `plate_labels`).
pub const PLATE_COLS: [&str; 5] = ["Plate", "Down_mm", "Cross_Seq_mm", "Cross_Scanner_mm", "Cross_ERS_mm"];

/// `plate`: Some(plate cells, "" if none) when the Plate ID option is on; added after everything else so the
/// DataViewer layout stays the same.
/// `ai`: AI cells (`aiui::AI_COLS`) of the defect; the lines are added only when the defect has a suggestion.
pub fn single_csv(d: &Row, fb: Option<&FeatureBlock>, nl: &Option<NameList>, plate: Option<&[String]>, ai: Option<&[String; 4]>) -> Vec<u8> {
    let mut lines: Vec<String> = head_fields(d, fb).into_iter().map(|(k, v)| format!("{},{}", k, v)).collect();
    if let Some(b) = fb {
        for ((name, dec), v) in feature_labels(b, nl).into_iter().zip(&b.values) {
            lines.push(format!("{},{}", name, fv(*v, dec)));
        }
    }
    if let Some(pl) = plate {
        for (h, v) in PLATE_COLS.iter().zip(pl) {
            lines.push(format!("{},{}", h, esc(v)));
        }
    }
    if let Some(a) = ai.filter(|a| !a[0].is_empty()) {
        for (h, v) in crate::aiui::AI_COLS.iter().zip(a) {
            lines.push(format!("{},{}", h, esc(v)));
        }
    }
    lines.push(",".into());
    to_cp1252(&(lines.join("\r\n") + "\r\n"))
}

/// `plates`: plate cells per item ("" if none) when the Plate ID option is on; `ai`: AI cells per item (missing = empty),
/// always the last columns.
pub fn table_csv(items: &[(Row, Option<FeatureBlock>)], nl: &Option<NameList>, plates: Option<&[Vec<String>]>, ai: &[[String; 4]]) -> Vec<u8> {
    to_cp1252(&table_csv_ext(items, nl, plates, ai, &[], &[], false))
}

/// `table_csv` with `extra` columns (`extra_hdr`, one cell list per item) after the AI columns; `blank_missing` see
/// `head_fields_opt`. Used by the Library export so its columns line up with the image-list export.
pub fn table_csv_ext(
    items: &[(Row, Option<FeatureBlock>)],
    nl: &Option<NameList>,
    plates: Option<&[Vec<String>]>,
    ai: &[[String; 4]],
    extra_hdr: &[&str],
    extra: &[Vec<String>],
    blank_missing: bool,
) -> String {
    let head: Vec<&str> = head_fields(&vec![], None).into_iter().map(|(k, _)| k).collect();
    let mut cols: Vec<(String, usize, Vec<(String, Option<usize>)>)> = vec![];
    for (_, fb) in items {
        if let Some(b) = fb {
            if !cols.iter().any(|c| c.0 == b.name && c.1 == b.values.len()) {
                cols.push((b.name.clone(), b.values.len(), feature_labels(b, nl)));
            }
        }
    }
    let mut hdr: Vec<String> = head.iter().map(|s| esc(s)).collect();
    for c in &cols {
        hdr.extend(c.2.iter().map(|(l, _)| esc(l)));
    }
    if plates.is_some() {
        hdr.extend(PLATE_COLS.iter().map(|s| s.to_string()));
    }
    hdr.extend(crate::aiui::AI_COLS.iter().map(|s| s.to_string()));
    hdr.extend(extra_hdr.iter().map(|s| esc(s)));
    let mut out = vec![hdr.join(",")];
    for (k, (d, fb)) in items.iter().enumerate() {
        let mut row: Vec<String> = head_fields_opt(d, fb.as_ref(), blank_missing).into_iter().map(|(_, v)| esc(&v)).collect();
        for (name, n, labs) in &cols {
            match fb {
                Some(b) if &b.name == name && b.values.len() == *n => row.extend(labs.iter().zip(&b.values).map(|((_, dec), v)| fv(*v, *dec))),
                _ => row.extend(std::iter::repeat_n(String::new(), *n)),
            }
        }
        if let Some(pl) = plates {
            match pl.get(k) {
                Some(c) => row.extend(c.iter().map(|v| esc(v))),
                None => row.extend(std::iter::repeat_n(String::new(), PLATE_COLS.len())),
            }
        }
        match ai.get(k) {
            Some(c) => row.extend(c.iter().map(|v| esc(v))),
            None => row.extend(std::iter::repeat_n(String::new(), crate::aiui::AI_COLS.len())),
        }
        if !extra_hdr.is_empty() {
            let c = extra.get(k);
            row.extend((0..extra_hdr.len()).map(|j| c.and_then(|c| c.get(j)).map(|v| esc(v)).unwrap_or_default()));
        }
        out.push(row.join(","));
    }
    out.join("\r\n") + "\r\n"
}

pub fn defect_features(p: &Period, did: i64) -> Option<FeatureBlock> {
    let (blocks, _) = p.features(did);
    blocks.into_iter().find(|b| !b.values.is_empty())
}

/// "Save as" dialog that starts in the folder used last.
pub fn save_dialog(app: &mut App, name: &str, filter: (&str, &[&str])) -> Option<PathBuf> {
    let mut dlg = rfd::FileDialog::new().set_file_name(name).add_filter(filter.0, filter.1);
    if let Some(d) = app.st.str("save_dir").filter(|d| std::path::Path::new(d).is_dir()) {
        dlg = dlg.set_directory(d);
    }
    let p = dlg.save_file()?;
    if let Some(par) = p.parent() {
        app.st.set("save_dir", json!(par.display().to_string()));
    }
    Some(p)
}

fn done_msg(app: &mut App, ctx: &egui::Context, r: Result<PathBuf, String>) {
    match r {
        Ok(p) => {
            let m = format!("{} {}", app.tr("✔ Đã lưu", "✔ Saved"), p.display());
            app.toast(ctx, m)
        }
        Err(e) => {
            let m = format!("{} {}", app.tr("Không lưu được file:", "Could not save the file:"), e);
            app.toast(ctx, m)
        }
    }
}

/// One defect -> the DataViewer layout ("name,value" lines); several -> one table, a row per defect.
pub fn export_csv(app: &mut App, ctx: &egui::Context, rows: Vec<usize>) {
    if rows.is_empty() {
        return;
    }
    let Some(p) = app.period.clone() else { return };
    let name = if rows.len() == 1 {
        let d = p.row_dict("defect", rows[0], false).unwrap_or_default();
        format!("{}_{}.csv", gs(&d, "Time").replace(' ', "_").replace(':', ""), gs(&d, "UUID").to_uppercase())
    } else {
        // default file name in the UI language ("loi" = Vietnamese for "defects")
        format!("{}_{}_{}.csv", p.name, rows.len(), if app.vi { "loi" } else { "defects" })
    };
    let Some(path) = save_dialog(app, &name, ("CSV", &["csv"])) else { return };
    let nl = features::active(app);
    let plates = plate_labels(app, &rows);
    let ai: Vec<[String; 4]> = rows.iter().map(|&r| app.ai.csv_cells(r)).collect();
    app.toast(ctx, app.tr("Đang tạo file…", "Creating the file…").to_string());
    app.spawn(
        move || -> Result<PathBuf, String> {
            let mut items = vec![];
            for &r in rows.iter().take(200000) {
                let d = p.row_dict("defect", r, false)?;
                let fb = defect_features(&p, gi(&d, "DefectId"));
                items.push((d, fb));
            }
            let body = if items.len() == 1 {
                single_csv(&items[0].0, items[0].1.as_ref(), &nl, plates.as_ref().map(|v| v[0].as_slice()), ai.first())
            } else {
                table_csv(&items, &nl, plates.as_deref(), &ai)
            };
            std::fs::write(&path, body).map_err(|e| e.to_string())?;
            Ok(path)
        },
        done_msg,
    );
}

/// Plate cells per defect row (PLATE_COLS: label, Down, Cross Seq, Cross Scanner, Cross ERS in mm; "" = no plate) when the
/// Plate ID option is on and the knives are loaded.
fn plate_labels(app: &App, rows: &[usize]) -> Option<Vec<Vec<String>>> {
    if !app.m.plate_id {
        return None;
    }
    let k = app.k.as_ref()?;
    let d = app.d.as_ref()?;
    let g = k.geometry();
    Some(
        rows.iter()
            .map(|&r| {
                let label = k.plate.get(r).and_then(|&c| crate::plate::label(c)).unwrap_or_default();
                match (label.is_empty(), g.pos(d.cw[r], d.dw[r])) {
                    (false, Some(p)) => vec![label, format!("{:.1}", p.down), format!("{:.1}", p.cross_seq), format!("{:.1}", p.cross_scanner), format!("{:.1}", p.cross_ers)],
                    _ => {
                        let mut v = vec![String::new(); PLATE_COLS.len()];
                        v[0] = label;
                        v
                    }
                }
            })
            .collect(),
    )
}

pub fn export_filtered_list(app: &mut App, ctx: &egui::Context) {
    let (Some(d), Some(p)) = (app.d.clone(), app.period.clone()) else { return };
    let Some(path) = save_dialog(app, &format!("defects_{}.csv", p.name), ("CSV", &["csv"])) else { return };
    let o = if app.m.ymode == crate::app::YMode::Time { &d.order_time } else { &d.order_dist };
    let rows: Vec<usize> = o.iter().map(|&i| i as usize).filter(|&i| app.f.mask[i]).collect();
    let plates = plate_labels(app, &rows);
    let mut s = String::from(if plates.is_some() {
        "\u{feff}DefectId;Plate;Down_mm;Cross_Seq_mm;Cross_Scanner_mm;Cross_ERS_mm;Time;Type;Class;CW_mm;DW_m;W_mm;L_mm;Area_mm2;Camera;AI model;AI type;AI confidence (%);AI accepted\r\n"
    } else {
        "\u{feff}DefectId;Time;Type;Class;CW_mm;DW_m;W_mm;L_mm;Area_mm2;Camera;AI model;AI type;AI confidence (%);AI accepted\r\n"
    });
    for (k, &i) in rows.iter().enumerate() {
        let t = d.t0 + d.t[i] as f64;
        s += &format!(
            "{}{};{} {};{};{};{:.2};{:.3};{:.3};{:.3};{:.3};{};{}\r\n",
            d.id[i],
            plates.as_ref().map(|v| format!(";{}", v[k].join(";"))).unwrap_or_default(),
            clock(t, true),
            date_dmy(t),
            d.types[d.ty[i] as usize],
            d.cls[i],
            d.cw[i],
            d.dw[i],
            d.w[i],
            d.l[i],
            d.area[i],
            if d.cam[i] == 255 { -1 } else { d.cam[i] as i32 },
            app.ai.csv_cells(i).join(";")
        );
    }
    let r = std::fs::write(&path, s.as_bytes()).map(|_| path).map_err(|e| e.to_string());
    done_msg(app, ctx, r);
}

// ---------------------------------------------------------------- .bin

fn oadate(time: &str) -> f64 {
    crate::util::dt_to_epoch(time) / 86400.0 + 25569.0
}

fn build_header(ir: &Row, img_uuid: &str, oa: f64, w: usize, h: usize, nplanes: usize) -> Vec<u8> {
    let mut b = vec![0u8; defectbin::HDR];
    b[0] = 0;
    b[1] = 1;
    b[0x02..0x06].copy_from_slice(&(gi(ir, "Bank") as u32).to_le_bytes());
    b[0x06..0x0a].copy_from_slice(&(gi(ir, "Camera") as u32).to_le_bytes());
    let sx = gf(ir, "ScaleX");
    let sy = gf(ir, "ScaleY");
    for (k, v) in [gf(ir, "ImagePixelCWmin"), gf(ir, "ImagePixelDWmin"), if sx != 0.0 { sx } else { 1.0 }, if sy != 0.0 { sy } else { 1.0 }].iter().enumerate() {
        b[0x0a + 8 * k..0x12 + 8 * k].copy_from_slice(&v.to_le_bytes());
    }
    b[0x2a] = 1;
    if let Some(g) = guid_to_le_bytes(img_uuid) {
        b[0x2b..0x3b].copy_from_slice(&g);
    }
    b[0x3b..0x43].copy_from_slice(&oa.to_le_bytes());
    let bo = gi(ir, "ByteOrder");
    let nc = gi(ir, "NumChannels");
    let vals = [if bo != 0 { bo } else { 1 } as u32, if nc != 0 { nc } else { 1 } as u32, 8, w as u32, w as u32, h as u32, (w * h * nplanes) as u32];
    for (k, v) in vals.iter().enumerate() {
        b[0x43 + 4 * k..0x47 + 4 * k].copy_from_slice(&v.to_le_bytes());
    }
    b
}

fn build_feature_block(fb: &FeatureBlock) -> Vec<u8> {
    let mut o = vec![1u8, 1, 0, 0, 0, 1];
    o.extend_from_slice(&guid_to_le_bytes(&fb.type_guid).unwrap_or([0; 16]));
    o.extend_from_slice(&0u32.to_le_bytes());
    o.extend_from_slice(&(fb.values.len() as u32).to_le_bytes());
    for v in &fb.values {
        o.extend_from_slice(&v.to_le_bytes());
    }
    o
}

fn strbuf(s: &str) -> Vec<u8> {
    let b: Vec<u8> = s.chars().map(|c| if c.is_ascii() { c as u8 } else { b'?' }).collect();
    let n = 2 * b.len();
    let mut body = b.clone();
    body.push(0);
    body.truncate(n);
    let mut o = (n as i32).to_le_bytes().to_vec();
    o.extend_from_slice(&body);
    o.extend(std::iter::repeat_n(0xfdu8, n - body.len()));
    o
}

/// Defect record from a row of the defect table (see defectbin.build_record).
fn build_record(d: &Row, oa: f64) -> Vec<u8> {
    let (mcx, mcy) = (g15(gf(d, "MechanicalCenterCW")), g15(gf(d, "MechanicalCenterDW")));
    let (ml, mt) = (g15(gf(d, "MechanicalBoundingBoxLeft")), g15(gf(d, "MechanicalBoundingBoxTop")));
    let (mw, ml2) = (g15(gf(d, "MechanicalBoundingBoxWidth")), g15(gf(d, "MechanicalBoundingBoxLength")));
    let (ma, md) = (g15(gf(d, "MechanicalArea")), g15(gf(d, "MechanicalDiagonal")));
    let (rx, ry) = (g15(gf(d, "ResolutionCW")), g15(gf(d, "ResolutionDW")));
    let w = if rx != 0.0 { mw / rx } else { 0.0 };
    let l = if ry != 0.0 { ml2 * (1.0 / ry) } else { 0.0 };
    let diag = (w * w + l * l).sqrt();
    let px_rect = |cx: f64, cy: f64, area: f64, dg: f64| -> [f64; 8] {
        let left = if rx != 0.0 { cx - (mcx - ml) / rx } else { cx };
        let top = if ry != 0.0 { cy + (mt - mcy) * (1.0 / ry) } else { cy };
        [cx, cy, left, top, w, l, area, dg]
    };
    let mut rec = vec![0u8; 569];
    let put_i = |rec: &mut Vec<u8>, o: usize, v: i32| rec[o..o + 4].copy_from_slice(&v.to_le_bytes());
    let put_d = |rec: &mut Vec<u8>, o: usize, v: &[f64]| {
        for (k, x) in v.iter().enumerate() {
            rec[o + 8 * k..o + 8 * k + 8].copy_from_slice(&x.to_le_bytes());
        }
    };
    let ver = gi(d, "Version");
    put_i(&mut rec, 0, if ver != 0 { ver as i32 } else { 3 });
    for o in [4, 16, 84, 152, 220, 288, 372, 424, 476, 500] {
        put_i(&mut rec, o, 1);
    }
    rec[524] = 1;
    let (icx, icy) = (gf(d, "IndexCenterCW"), gf(d, "IndexCenterDW"));
    let (gcx, gcy) = (gf(d, "ImageCenterCW"), gf(d, "ImageCenterDW"));
    put_d(&mut rec, 20, &px_rect(icx, icy, if rx != 0.0 && ry != 0.0 { ma / (rx * ry) } else { 0.0 }, diag));
    put_d(&mut rec, 88, &px_rect(gcx, gcy, gf(d, "ImageArea"), g15(gf(d, "ImageDiagonal"))));
    put_d(&mut rec, 156, &[mcx, mcy, ml, mt, mw, ml2, ma, md]);
    let rel = [0.0, 0.0, ml - mcx, mt - mcy, mw, ml2, ma, md];
    put_d(&mut rec, 224, &rel);
    put_d(&mut rec, 292, &rel);
    put_d(&mut rec, 356, &[rx, ry]);
    put_d(&mut rec, 484, &[mw, ml2]);
    for (o, k) in [(525, "TypeUUID"), (541, "ClassUUID")] {
        if let Some(g) = guid_to_le_bytes(&gs(d, k)) {
            rec[o..o + 16].copy_from_slice(&g);
        }
    }
    put_i(&mut rec, 557, gi(d, "Priority") as i32);
    let mut suf = vec![0u8; 138];
    put_i(&mut suf, 4, 1);
    suf[25] = 1;
    if let Some(g) = guid_to_le_bytes(&gs(d, "UUID")) {
        suf[26..42].copy_from_slice(&g);
    }
    put_d(&mut suf, 42, &[oa]);
    put_d(&mut suf, 90, &[oa]);
    for (o, k, dflt) in [(58, "Camera", 0), (62, "Type", -1), (66, "Description", -1), (78, "Channel", 0), (82, "BlobId", 0), (98, "BlobId0", 0)] {
        let v = match get(d, k) {
            Value::Null => dflt,
            v => v.as_i64().unwrap_or(dflt),
        };
        put_i(&mut suf, o, v as i32);
    }
    let mut out = rec;
    out.extend(strbuf(&gs(d, "TypeName")));
    out.extend(strbuf(&gs(d, "ClassName")));
    out.extend(suf);
    out
}

/// The defect as a .bin: the original file when the images are a .bin, otherwise one built from the
/// .bmp channels + defectimage + defectdata + the defect row, in the scanner's layout.
pub fn build_bin(p: &Period, d: &Row, src_path: Option<&str>, source: Option<&str>, chans: &[Gray], image_rows: &[Row]) -> Result<(Vec<u8>, bool), String> {
    if source == Some("bin") {
        if let Some(sp) = src_path {
            return std::fs::read(sp).map(|b| (b, true)).map_err(|e| e.to_string());
        }
    }
    if chans.is_empty() {
        return Err("Lỗi này không có ảnh nên không xuất được .bin / this defect has no images".into());
    }
    let empty = vec![];
    let ir = image_rows.first().unwrap_or(&empty);
    let time = match gs(ir, "Time") {
        t if !t.is_empty() => t,
        _ => gs(d, "Time"),
    };
    let oa = oadate(&time);
    let (w, h) = (chans[0].w, chans[0].h);
    let planes: Vec<&Gray> = chans.iter().filter(|g| g.w == w && g.h == h).collect();
    let mut out = build_header(ir, &gs(ir, "UUID"), oa, w, h, planes.len());
    for g in &planes {
        out.extend_from_slice(&g.px);
    }
    if let Some(fb) = defect_features(p, gi(d, "DefectId")) {
        out.extend(build_feature_block(&fb));
    }
    out.extend(build_record(d, oa));
    Ok((out, false))
}

pub fn export_bin(app: &mut App, ctx: &egui::Context, row: usize) {
    let Some(p) = app.period.clone() else { return };
    let Some(img) = &app.detail.img else { return };
    let d = app.detail.fields.clone();
    let name = format!(
        "{}_{}.bin",
        (if gs(&d, "Time").is_empty() { "0000-00-00 00:00:00".to_string() } else { gs(&d, "Time") }).replace(' ', "_").replace(':', ""),
        gs(&d, "UUID").to_uppercase()
    );
    let (src, source, chans, irs) = (img.path.clone(), img.source, img.grays.clone(), img.image_rows.clone());
    let Some(path) = save_dialog(app, &name, ("FS5D defect image", &["bin"])) else { return };
    let _ = row;
    app.spawn(
        move || -> Result<PathBuf, String> {
            let (body, _orig) = build_bin(&p, &d, src.as_deref(), source, &chans, &irs)?;
            std::fs::write(&path, body).map_err(|e| e.to_string())?;
            Ok(path)
        },
        done_msg,
    );
}

/// A whole table as CSV (UTF-8 with BOM), written in the background.
pub fn export_table(app: &mut App, ctx: &egui::Context, table: &str) {
    let Some(p) = app.period.clone() else { return };
    let Some(path) = save_dialog(app, &format!("{}_{}.csv", p.name, table), ("CSV", &["csv"])) else { return };
    let t = table.to_string();
    app.toast(ctx, app.tr("Đang xuất bảng…", "Exporting the table…").to_string());
    let progress = Arc::new(std::sync::atomic::AtomicU32::new(0));
    app.tabs.export_progress = Some(progress.clone());
    app.spawn(
        move || -> Result<PathBuf, String> {
            let tb = p.table(&t)?;
            let mut rd = tb.scan_reader()?;
            let f = std::fs::File::create(&path).map_err(|e| e.to_string())?;
            let mut w = std::io::BufWriter::new(f);
            let csv = |s: &str| esc(s);
            w.write_all("\u{feff}".as_bytes()).map_err(|e| e.to_string())?;
            writeln!(w, "{}", tb.columns.iter().map(|c| csv(&c.name)).collect::<Vec<_>>().join(",")).map_err(|e| e.to_string())?;
            let n = tb.row_count();
            for i in 0..n {
                let r = tb.row(&mut rd, i, false, None)?;
                let line: Vec<String> = r
                    .iter()
                    .map(|v| match v {
                        Value::Float(x) => py_repr(*x),
                        _ => csv(&v.to_text()),
                    })
                    .collect();
                w.write_all(line.join(",").as_bytes()).map_err(|e| e.to_string())?;
                w.write_all(b"\r\n").map_err(|e| e.to_string())?;
                if i % 5000 == 0 {
                    progress.store((i as f64 / n.max(1) as f64 * 1000.0) as u32, std::sync::atomic::Ordering::Relaxed);
                }
            }
            w.flush().map_err(|e| e.to_string())?;
            Ok(path)
        },
        |app, ctx, r| {
            app.tabs.export_progress = None;
            done_msg(app, ctx, r)
        },
    );
}
