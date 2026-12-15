#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod ai;
mod aiui;
mod app;
mod area;
mod classify;
mod cutsim;
mod cuttab;
mod data;
mod defectbin;
mod defwin;
mod dtree;
mod export;
mod features;
mod idxcache;
mod library;
mod login;
mod libtab;
mod map;
mod mosaic;
mod myisam;
mod pack;
mod packexp;
mod plate;
mod profile;
mod recipe;
mod settings;
mod settings_ui;
mod simtab;
mod simulate;
mod stats;
mod symbols;
mod tables;
mod tc;
mod theme;
mod util;
mod xlsx_read;

use eframe::egui;

/// Interface font: Segoe UI on Windows (clear Vietnamese text), the embedded Noto Sans everywhere else and when
/// Segoe UI is missing, so the program looks the same on every machine. DejaVu Sans and egui's fonts stay as
/// fallback (symbols, emoji).
pub fn setup_fonts(ctx: &egui::Context) {
    use std::sync::Arc;
    let mut fonts = egui::FontDefinitions::default();
    let load = |files: &[&str]| -> Option<Vec<u8>> { files.iter().find_map(|f| std::fs::read(f).ok()) };
    let (regular, bold): (Vec<u8>, Vec<u8>) = if cfg!(windows) {
        (
            load(&["C:\\Windows\\Fonts\\segoeui.ttf"]).unwrap_or_else(|| NOTO_REGULAR.to_vec()),
            load(&["C:\\Windows\\Fonts\\seguisb.ttf"]).unwrap_or_else(|| NOTO_BOLD.to_vec()),
        )
    } else {
        (NOTO_REGULAR.to_vec(), NOTO_BOLD.to_vec())
    };
    fonts.font_data.insert("ui".into(), Arc::new(egui::FontData::from_owned(regular)));
    // DejaVu Sans only for the symbols Noto Sans lacks (arrows, ≥ ≤, bullets, check marks)
    fonts.font_data.insert("ui-symbols".into(), Arc::new(egui::FontData::from_static(DEJAVU)));
    let prop = fonts.families.entry(egui::FontFamily::Proportional).or_default();
    prop.insert(0, "ui".into());
    prop.insert(1, "ui-symbols".into());
    // semibold headings
    let mut semibold = fonts.families.get(&egui::FontFamily::Proportional).cloned().unwrap_or_default();
    fonts.font_data.insert("ui-semibold".into(), Arc::new(egui::FontData::from_owned(bold)));
    semibold.insert(0, "ui-semibold".into());
    fonts.families.insert(egui::FontFamily::Name(theme::SEMIBOLD.into()), semibold);
    ctx.set_fonts(fonts);
}

const NOTO_REGULAR: &[u8] = include_bytes!("../assets/fonts/NotoSans-Regular.ttf");
const NOTO_BOLD: &[u8] = include_bytes!("../assets/fonts/NotoSans-Bold.ttf");
const DEJAVU: &[u8] = include_bytes!("../assets/fonts/DejaVuSans.ttf");

fn dump(args: &[String]) {
    use myisam::Value;
    let folder = std::path::Path::new(&args[0]);
    let t = myisam::Table::open(folder, &args[1]).expect("open");
    let mut rd = t.scan_reader().unwrap();
    let n = t.row_count();
    let lim: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(n);
    let mut out = Vec::new();
    for i in 0..n.min(lim) {
        let r = t.row(&mut rd, i, false, None).unwrap();
        let j: Vec<serde_json::Value> = r
            .iter()
            .map(|v| match v {
                Value::Null => serde_json::Value::Null,
                Value::Int(x) => (*x).into(),
                Value::Float(x) => serde_json::Number::from_f64(*x).map(serde_json::Value::Number).unwrap_or(serde_json::Value::Null),
                Value::Str(s) => s.clone().into(),
                Value::Bytes(b) => b.len().into(),
                Value::BlobLen(b) => (*b).into(),
            })
            .collect();
        out.push(serde_json::Value::Array(j));
    }
    println!("{}", serde_json::Value::Array(out));
}

/// The FS5D icon for the window title bar and taskbar (else eframe shows its own "e" icon).
/// fs5d.ico holds PNG images; take the largest one.
fn app_icon() -> Option<egui::IconData> {
    let ico: &[u8] = include_bytes!("../../static/fs5d.ico");
    let n = u16::from_le_bytes([*ico.get(4)?, *ico.get(5)?]) as usize;
    let mut best: Option<(u32, &[u8])> = None;
    for k in 0..n {
        let e = ico.get(6 + 16 * k..6 + 16 * (k + 1))?;
        let w = if e[0] == 0 { 256 } else { e[0] as u32 };
        let size = u32::from_le_bytes([e[8], e[9], e[10], e[11]]) as usize;
        let off = u32::from_le_bytes([e[12], e[13], e[14], e[15]]) as usize;
        let data = ico.get(off..off + size)?;
        if data.starts_with(b"\x89PNG") && best.map(|b| w > b.0).unwrap_or(true) {
            best = Some((w, data));
        }
    }
    eframe::icon_data::from_png_bytes(best?.1).ok()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() > 2 && args[1] == "--bininfo" {
        for f in &args[2..] {
            let b = std::fs::read(f).expect("read");
            match defectbin::parse_bin(&b, true) {
                Ok(x) => {
                    let i = &x.info;
                    let fs = x.features.as_ref().map(|f| (f.name.clone(), f.values.len(), f.values.iter().map(|v| if v.is_finite() { *v } else { 0.0 }).sum::<f64>()));
                    let px: Vec<u64> = x.channels.iter().map(|g| g.px.iter().map(|&p| p as u64).sum()).collect();
                    println!(
                        "{}",
                        serde_json::json!({"time": i.time, "img": i.image_uuid, "def": i.defect_uuid, "type": i.type_name, "class": i.class_name,
                          "w": i.w, "h": i.h, "planes": i.planes, "strings": i.strings, "feat": fs, "px": px})
                    );
                }
                Err(e) => println!("{{\"err\": {:?}}}", e),
            }
        }
        return;
    }
    if args.len() > 1 && args[1] == "--pack" {
        #[cfg(windows)]
        unsafe {
            windows_sys::Win32::System::Console::AttachConsole(windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS);
        }
        std::process::exit(packexp::cli(&args[2..]));
    }
    if args.len() > 1 && args[1] == "--dump" {
        dump(&args[2..]);
        return;
    }
    let start = args.get(1).filter(|a| !a.starts_with("--")).map(std::path::PathBuf::from);
    let mut viewport = egui::ViewportBuilder::default();
    if let Some(icon) = app_icon() {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    let opts = eframe::NativeOptions {
        viewport: viewport.with_title("FS5D Data Viewer").with_inner_size([1400.0, 860.0]).with_min_inner_size([900.0, 560.0]),
        ..Default::default()
    };
    if let Err(e) = eframe::run_native("FS5D Data Viewer", opts, Box::new(move |cc| Ok(Box::new(app::App::new(cc, start))))) {
        eprintln!("{}", e);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn icon_loads() {
        let i = super::app_icon().expect("icon");
        assert_eq!((i.width, i.height), (256, 256));
    }
}
