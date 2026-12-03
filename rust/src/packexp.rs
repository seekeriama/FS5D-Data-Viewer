//! "Export pack…": pack a period's MySQL files and its DefectImages hour folders into .fs5d.zip
//! files (see pack.rs), reading the source at a limited speed so the network is not flooded.
//!
//! Two ways to pick the images:
//! * by period: hours from the period's time range; only images whose defect UUID is in the
//!   period's defect table (needs the DB; read from the new/existing local DB pack when there is one);
//! * by time range typed in: all images of the minute folders in the range.

use crate::app::App;
use crate::pack::{self, Control, Throttle, Writer};
use crate::util::{dt_to_epoch, epoch_parts, epoch_to_str, find_guid, guid_key};
use eframe::egui::{self, Color32, RichText};
use serde_json::json;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

// ---------------------------------------------------------------- plan + progress

#[derive(Clone, Debug)]
pub struct Plan {
    /// period folder or DB pack (by-period mode, and for the DB pack)
    pub period: Option<PathBuf>,
    pub db: bool,
    pub img_root: Option<PathBuf>,
    /// start (clock seconds) of each hour to pack
    pub hours: Vec<i64>,
    pub from: f64,
    pub to: f64,
    /// keep only images of the period's defects
    pub uuid_filter: bool,
    pub out: PathBuf,
    pub mbps: f64,
    /// hours not picked by hand: recomputed from the exact range once the UUIDs are read
    pub auto_hours: bool,
}

#[derive(Default, Clone)]
pub struct Prog {
    pub running: bool,
    pub done: bool,
    pub step: String,
    pub job: usize,
    pub jobs: usize,
    pub units_done: u64,
    pub units_total: u64,
    pub bytes: u64,
    pub speed: f64,
    pub log: Vec<String>,
    pub error: bool,
}

type Shared = Arc<Mutex<Prog>>;

fn log(p: &Shared, s: String) {
    p.lock().unwrap().log.push(s);
}

/// Period start from the folder name fs5d_YYYYMMDD_HHMM (clock seconds).
fn name_time(name: &str) -> Option<f64> {
    let b: Vec<&str> = name.split('_').collect();
    let k = b.iter().position(|x| x.len() == 8 && x.bytes().all(|c| c.is_ascii_digit()))?;
    let d = b[k];
    let t = b.get(k + 1).filter(|x| x.len() >= 4 && x[..4].bytes().all(|c| c.is_ascii_digit()))?;
    Some(dt_to_epoch(&format!("{}-{}-{} {}:{}:00", &d[..4], &d[4..6], &d[6..8], &t[..2], &t[2..4])))
}

fn mtime(p: &Path) -> Option<i64> {
    std::fs::metadata(p).ok().map(|m| pack::mtime_secs(&m))
}

/// Time range of a period without reading its tables: the pack's manifest, or the folder name
/// (start) + the last change of defect.MYD (end; the clock offset comes from db.opt, written when
/// the period was created).
pub fn quick_range(period: &Path) -> Option<(f64, f64)> {
    if pack::is_pack_name(period) {
        let m: serde_json::Value = serde_json::from_slice(&pack::read(&period.join("manifest.json")).ok()?).ok()?;
        let f = dt_to_epoch(m["from"].as_str()?);
        let t = dt_to_epoch(m["to"].as_str()?);
        return (f > 0.0 && t >= f).then_some((f, t));
    }
    let name = period.file_name()?.to_string_lossy().into_owned();
    let start = name_time(&name)?;
    let created = mtime(&period.join("db.opt")).or_else(|| mtime(&period.join("defect.frm")))?;
    let off = ((start - created as f64) / 900.0).round() * 900.0;
    let end = mtime(&period.join("defect.MYD")).map(|t| t as f64 + off).unwrap_or(start + 12.0 * 3600.0);
    Some((start, end.clamp(start, start + 26.0 * 3600.0)))
}

/// Hour starts covering [from, to].
pub fn hours_of(from: f64, to: f64) -> Vec<i64> {
    let mut v = vec![];
    let mut h = (from / 3600.0).floor() as i64 * 3600;
    while (h as f64) <= to && v.len() < 48 {
        v.push(h);
        h += 3600;
    }
    v
}

/// The DefectImages folder itself when a year/month/day/hour/minute folder inside it was picked
/// (D:\FS5D\DefectImages\2026\11\19 -> D:\FS5D\DefectImages).
pub fn img_base(root: &Path) -> PathBuf {
    let mut r = root.to_path_buf();
    for _ in 0..5 {
        let n = r.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let numeric = (n.len() == 2 || n.len() == 4) && n.bytes().all(|c| c.is_ascii_digit());
        match r.parent() {
            Some(p) if numeric && p.file_name().is_some() => r = p.to_path_buf(),
            _ => break,
        }
    }
    r
}

pub fn hour_dir(root: &Path, h: i64) -> PathBuf {
    let (y, m, d, hh, _, _) = epoch_parts(h as f64);
    root.join(format!("{:04}", y)).join(format!("{:02}", m)).join(format!("{:02}", d)).join(format!("{:02}", hh))
}

fn period_name(p: &Path) -> String {
    if pack::is_pack_name(p) {
        pack::stem(p)
    } else {
        p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }
}

pub fn db_out(plan: &Plan) -> Option<PathBuf> {
    plan.period.as_ref().map(|p| plan.out.join(format!("{}{}", period_name(p), pack::DB_EXT)))
}

pub fn hour_out(plan: &Plan, h: i64) -> PathBuf {
    let (y, m, d, hh, _, _) = epoch_parts(h as f64);
    let prefix = match (&plan.period, plan.uuid_filter) {
        (Some(p), true) => format!("{}.img", period_name(p)),
        _ => "DefectImages".to_string(),
    };
    plan.out.join(format!("{}_{:04}{:02}{:02}_{:02}h{}", prefix, y, m, d, hh, pack::EXT))
}

/// Write `out` through a .part file, renamed when complete.
fn with_part(out: &Path, f: impl FnOnce(&Path) -> Result<String, String>) -> Result<String, String> {
    let part = PathBuf::from(format!("{}.part", out.display()));
    match f(&part) {
        Ok(s) => {
            std::fs::rename(&part, out).map_err(|e| format!("{}: {}", out.display(), e))?;
            Ok(s)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            Err(e)
        }
    }
}

fn pack_db(period: &Path, out: &Path, th: &mut Throttle, prog: &Shared) -> Result<String, String> {
    let mut files: Vec<(PathBuf, u64, i64)> = std::fs::read_dir(period)
        .map_err(|e| format!("{}: {}", period.display(), e))?
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .filter_map(|e| e.metadata().ok().map(|m| (e.path(), m.len(), pack::mtime_secs(&m))))
        .collect();
    files.sort();
    let total: u64 = files.iter().map(|f| f.1).sum();
    {
        let mut p = prog.lock().unwrap();
        p.step = format!("Database → {}", out.file_name().unwrap_or_default().to_string_lossy());
        p.units_done = 0;
        p.units_total = total;
    }
    let range = quick_range(period);
    with_part(out, |part| {
        let mut w = Writer::create(part)?;
        let man = json!({
            "kind": "fs5d-db",
            "period": period_name(period),
            "source": period.display().to_string(),
            "from": range.map(|r| epoch_to_str(r.0)),
            "to": range.map(|r| epoch_to_str(r.1)),
            "files": files.len(),
            "bytes": total,
        });
        w.add_bytes("manifest.json", serde_json::to_string_pretty(&man).unwrap().as_bytes(), true, 0)?;
        for (path, size, mt) in &files {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let mut f = std::fs::File::open(path).map_err(|e| format!("{}: {}", path.display(), e))?;
            let sp = th.speed();
            w.add_stream(&name, &mut f, *size, *mt, th, |n| {
                let mut p = prog.lock().unwrap();
                p.units_done += n;
                p.bytes += n;
                p.speed = sp;
            })?;
            prog.lock().unwrap().speed = th.speed();
        }
        w.finish()?;
        Ok(format!("{} file, {}", files.len(), crate::util::fmt_bytes(total, true)))
    })
}

/// UUIDs and the time range of the defects of a period (folder or DB pack).
fn scan_defects(period: &Path, prog: &Shared) -> Result<(HashSet<[u8; 16]>, f64, f64), String> {
    let t = crate::myisam::Table::open(period, "defect")?;
    let (Some(cu), ct) = (t.col_index("UUID"), t.col_index("Time")) else { return Err("defect table has no UUID column".into()) };
    {
        let mut p = prog.lock().unwrap();
        p.step = format!("Đọc UUID / reading UUIDs: {}", period_name(period));
        p.units_done = 0;
        p.units_total = t.n_rows();
    }
    let cols: Vec<usize> = std::iter::once(cu).chain(ct).collect();
    let mut rd = t.scan_reader()?;
    let n = t.row_count();
    let mut set = HashSet::with_capacity(n);
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for i in 0..n {
        let r = t.row(&mut rd, i, false, Some(&cols))?;
        if let Some(k) = guid_key(r[0].as_str()) {
            set.insert(k);
        }
        if r.len() > 1 {
            let x = dt_to_epoch(r[1].as_str());
            if x > 0.0 {
                lo = lo.min(x);
                hi = hi.max(x);
            }
        }
        if i % 5000 == 0 {
            prog.lock().unwrap().units_done = i as u64;
        }
    }
    Ok((set, lo, hi))
}

#[allow(clippy::too_many_arguments)]
fn pack_hour(root: &Path, h: i64, from: f64, to: f64, uuids: Option<&HashSet<[u8; 16]>>, out: &Path, th: &mut Throttle, prog: &Shared) -> Result<String, String> {
    let hd = hour_dir(root, h);
    let rel = hd.strip_prefix(root).unwrap().components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
    // minute folders inside the range (1 minute margin each side), and files right in the hour folder
    let mut items: Vec<(PathBuf, String)> = vec![];
    let mut skipped = 0usize;
    let rd = std::fs::read_dir(&hd).map_err(|e| format!("{}: {}", hd.display(), e))?;
    let mut ents: Vec<std::fs::DirEntry> = rd.flatten().collect();
    ents.sort_by_key(|e| e.file_name());
    let keep = |name: &str, skipped: &mut usize| -> bool {
        match uuids {
            Some(set) => {
                let ok = find_guid(name).and_then(guid_key).map(|k| set.contains(&k)).unwrap_or(false);
                if !ok {
                    *skipped += 1;
                }
                ok
            }
            None => true,
        }
    };
    for e in ents {
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_file() {
            if keep(&name, &mut skipped) {
                items.push((e.path(), format!("{}/{}", rel, name)));
            }
            continue;
        }
        if !ft.is_dir() {
            continue;
        }
        let Ok(mm) = name.parse::<i64>() else { continue };
        let t0 = (h + mm * 60) as f64;
        if t0 + 60.0 < from - 60.0 || t0 > to + 60.0 {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(e.path()) else { continue };
        let mut fs: Vec<std::fs::DirEntry> = rd.flatten().filter(|x| x.file_type().map(|t| t.is_file()).unwrap_or(false)).collect();
        fs.sort_by_key(|x| x.file_name());
        for f in fs {
            let n = f.file_name().to_string_lossy().into_owned();
            if keep(&n, &mut skipped) {
                items.push((f.path(), format!("{}/{}/{}", rel, name, n)));
            }
        }
    }
    {
        let mut p = prog.lock().unwrap();
        p.step = format!("{} → {}", hd.display(), out.file_name().unwrap_or_default().to_string_lossy());
        p.units_done = 0;
        p.units_total = items.len() as u64;
    }
    if items.is_empty() {
        return Err(format!("{}: không có ảnh trong khoảng / no images in range", hd.display()));
    }
    with_part(out, |part| {
        let mut w = Writer::create(part)?;
        let mut raw = 0u64;
        let mut failed = 0usize;
        for (path, inner) in &items {
            let md = std::fs::metadata(path).ok();
            let data = match std::fs::read(path) {
                Ok(d) => d,
                Err(_) => {
                    failed += 1;
                    continue;
                }
            };
            th.add(data.len() as u64)?;
            raw += data.len() as u64;
            w.add_bytes(inner, &data, true, md.as_ref().map(pack::mtime_secs).unwrap_or(0))?;
            let mut p = prog.lock().unwrap();
            p.units_done += 1;
            p.bytes += data.len() as u64;
            p.speed = th.speed();
        }
        let (y, m, d, hh, _, _) = epoch_parts(h as f64);
        let man = json!({
            "kind": "fs5d-images",
            "hour": format!("{:04}-{:02}-{:02} {:02}h", y, m, d, hh),
            "from": epoch_to_str(from.max(h as f64)),
            "to": epoch_to_str(to.min((h + 3600) as f64)),
            "source": hd.display().to_string(),
            "files": items.len() - failed,
            "unreadable": failed,
            "other_period_skipped": skipped,
            "bytes": raw,
        });
        w.add_bytes("manifest.json", serde_json::to_string_pretty(&man).unwrap().as_bytes(), true, 0)?;
        w.finish()?;
        let sz = std::fs::metadata(part).map(|m| m.len()).unwrap_or(0);
        let mut s = format!("{} ảnh/images, {} → {}", items.len() - failed, crate::util::fmt_bytes(raw, true), crate::util::fmt_bytes(sz, true));
        if skipped > 0 {
            s += &format!(", bỏ {} ảnh của period khác / {} of other periods skipped", skipped, skipped);
        }
        if failed > 0 {
            s += &format!(", {} file không đọc được / unreadable", failed);
        }
        Ok(s)
    })
}

/// Run a plan (in a background thread).
pub fn run(plan: Plan, prog: Shared, ctl: Arc<Control>) {
    let mut th = Throttle::new(plan.mbps, ctl.clone());
    let _ = std::fs::create_dir_all(&plan.out);
    {
        let mut p = prog.lock().unwrap();
        p.running = true;
        p.jobs = plan.db as usize + plan.hours.len();
    }
    let mut ok = true;
    let mut db_pack: Option<PathBuf> = None;
    if plan.db {
        if let (Some(period), Some(out)) = (&plan.period, db_out(&plan)) {
            prog.lock().unwrap().job += 1;
            if out.exists() {
                log(&prog, format!("= {} (đã có / exists)", out.display()));
            } else if pack::is_pack_name(period) {
                log(&prog, format!("= {} là pack rồi / is already a pack", period.display()));
            } else {
                match pack_db(period, &out, &mut th, &prog) {
                    Ok(s) => log(&prog, format!("✔ {} — {}", out.display(), s)),
                    Err(e) => {
                        ok = false;
                        log(&prog, format!("✖ {} — {}", out.display(), e));
                    }
                }
            }
        }
    }
    if let Some(o) = db_out(&plan).filter(|o| o.is_file()) {
        db_pack = Some(o);
    }
    let mut from = plan.from;
    let mut to = plan.to;
    let mut uuids: Option<HashSet<[u8; 16]>> = None;
    let mut hours = plan.hours.clone();
    if !plan.hours.is_empty() && plan.uuid_filter && !ctl.cancel.load(Ordering::Relaxed) {
        // the local DB pack when there is one, so the scanner's database is not read again
        let src = db_pack.clone().or(plan.period.clone());
        if let Some(src) = src {
            match scan_defects(&src, &prog) {
                Ok((set, lo, hi)) => {
                    log(&prog, format!("UUID: {} defect ({} – {}) từ / from {}", set.len(), epoch_to_str(lo), epoch_to_str(hi), src.display()));
                    if lo.is_finite() {
                        from = lo;
                        to = hi;
                        if plan.auto_hours {
                            hours = hours_of(lo, hi);
                            prog.lock().unwrap().jobs = plan.db as usize + hours.len();
                        }
                    }
                    uuids = Some(set);
                }
                Err(e) => {
                    ok = false;
                    log(&prog, format!("✖ UUID: {}", e));
                }
            }
        }
    }
    if let Some(root) = &plan.img_root {
        if !(plan.uuid_filter && uuids.is_none()) {
            for &h in &hours {
                if ctl.cancel.load(Ordering::Relaxed) {
                    break;
                }
                prog.lock().unwrap().job += 1;
                let out = hour_out(&plan, h);
                if out.exists() {
                    log(&prog, format!("= {} (đã có / exists)", out.display()));
                    continue;
                }
                if (h as f64) + 3600.0 < from - 60.0 || (h as f64) > to + 60.0 {
                    log(&prog, format!("= {} ngoài khoảng thời gian / outside the time range", hour_dir(root, h).display()));
                    continue;
                }
                match pack_hour(root, h, from, to, uuids.as_ref(), &out, &mut th, &prog) {
                    Ok(s) => log(&prog, format!("✔ {} — {}", out.display(), s)),
                    Err(e) => {
                        ok = false;
                        log(&prog, format!("✖ {} — {}", out.display(), e));
                    }
                }
            }
        }
    }
    let mut p = prog.lock().unwrap();
    if ctl.cancel.load(Ordering::Relaxed) {
        p.log.push("Đã huỷ / cancelled".into());
        ok = false;
    }
    p.running = false;
    p.done = true;
    p.error = !ok;
    p.step = if ok { "Xong / done".into() } else { "Xong, có lỗi / done with errors".into() };
}

// ---------------------------------------------------------------- dialog

pub struct HourItem {
    pub h: i64,
    pub exists: bool,
    pub packed: bool,
    pub on: bool,
}

pub struct ExpUi {
    pub open: bool,
    by_period: bool,
    period: String,
    img_root: String,
    out: String,
    mbps: f64,
    db: bool,
    uuid_filter: bool,
    from_txt: String,
    to_txt: String,
    range: Option<(f64, f64)>,
    range_exact: bool,
    hours: Vec<HourItem>,
    key: String,
    busy_warn: bool,
    prog: Option<Shared>,
    ctl: Arc<Control>,
}

impl Default for ExpUi {
    fn default() -> Self {
        ExpUi {
            open: false,
            by_period: true,
            period: String::new(),
            img_root: String::new(),
            out: String::new(),
            mbps: 20.0,
            db: true,
            uuid_filter: true,
            from_txt: String::new(),
            to_txt: String::new(),
            range: None,
            range_exact: false,
            hours: vec![],
            key: String::new(),
            busy_warn: false,
            prog: None,
            ctl: Arc::new(Control::default()),
        }
    }
}

fn parse_dt(s: &str) -> Option<f64> {
    let s = s.trim().replace('T', " ").replace('/', "-");
    let s = match s.len() {
        16 => format!("{}:00", s),
        13 => format!("{}:00:00", s),
        _ => s,
    };
    let t = dt_to_epoch(&s);
    (t > 0.0).then_some(t)
}

fn short(t: f64) -> String {
    epoch_to_str(t)[..16].to_string()
}

/// Open the dialog with fields filled from the open period and the settings.
pub fn show(app: &mut App) {
    let data_root = app.data_root();
    let cfg_roots = app.st.str_list("image_roots");
    let st_out = app.st.str("pack_out");
    let st_mbps = app.st.get("pack_mbps").and_then(|v| v.as_f64());
    let st_img = app.st.str("pack_img_root");
    let cur = app.period.as_ref().map(|p| p.folder.display().to_string());
    let e = &mut app.pexp;
    e.open = true;
    if e.prog.as_ref().map(|p| p.lock().unwrap().running).unwrap_or(false) {
        return;
    }
    if let Some(c) = cur {
        e.period = c;
    }
    if e.out.is_empty() {
        e.out = st_out.or_else(|| data_root.map(|r| r.display().to_string())).unwrap_or_default();
    }
    if let Some(v) = st_mbps {
        e.mbps = v;
    }
    if e.img_root.is_empty() || !Path::new(&e.img_root).is_dir() {
        e.img_root = st_img.filter(|r| Path::new(r).is_dir()).unwrap_or_default();
    }
    if e.img_root.is_empty() {
        let per = (!e.period.is_empty()).then(|| PathBuf::from(&e.period));
        if let Some(r) = crate::data::image_roots(&cfg_roots, per.as_deref()).into_iter().find(|r| r.is_dir()) {
            e.img_root = r.display().to_string();
        }
    }
    e.key.clear();
}

fn refresh(app: &mut App) {
    let e = &mut app.pexp;
    let key = format!("{}|{}|{}|{}|{}|{}|{}|{}", e.by_period, e.period, e.img_root, e.out, e.from_txt, e.to_txt, e.uuid_filter, e.db);
    if key == e.key {
        return;
    }
    e.key = key;
    let per = PathBuf::from(e.period.trim().trim_matches('"'));
    e.range = None;
    e.range_exact = false;
    e.busy_warn = false;
    if e.by_period {
        if !e.period.trim().is_empty() && crate::data::is_period_dir(&per) {
            // exact range when this period is open and loaded
            let open = app.period.as_ref().filter(|p| crate::data::norm(&p.folder) == crate::data::norm(&per));
            if let Some(d) = open.and_then(|p| p.defects.get()) {
                e.range = Some((d.t0, d.t0 + d.tmax as f64));
                e.range_exact = true;
            } else {
                e.range = quick_range(&per);
            }
            if !pack::is_pack_name(&per) {
                if let Some(t) = mtime(&per.join("defect.MYD")) {
                    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
                    e.busy_warn = now - t < 600;
                }
            }
        }
        if let Some(r) = e.range {
            e.from_txt = short(r.0);
            e.to_txt = short(r.1);
            e.key = format!("{}|{}|{}|{}|{}|{}|{}|{}", e.by_period, e.period, e.img_root, e.out, e.from_txt, e.to_txt, e.uuid_filter, e.db);
        }
    } else if let (Some(a), Some(b)) = (parse_dt(&e.from_txt), parse_dt(&e.to_txt)) {
        if b >= a {
            e.range = Some((a, b));
            e.range_exact = true;
        }
    }
    let old: Vec<(i64, bool)> = e.hours.iter().map(|h| (h.h, h.on)).collect();
    e.hours.clear();
    if let Some((a, b)) = e.range {
        let plan = plan_of(e, vec![]);
        let root = img_base(Path::new(e.img_root.trim().trim_matches('"')));
        for h in hours_of(a, b) {
            let exists = !e.img_root.trim().is_empty() && hour_dir(&root, h).is_dir();
            let packed = plan.as_ref().map(|p| hour_out(p, h).exists()).unwrap_or(false);
            let on = old.iter().find(|o| o.0 == h).map(|o| o.1).unwrap_or(exists && !packed);
            e.hours.push(HourItem { h, exists, packed, on: on && exists && !packed });
        }
    }
}

fn plan_of(e: &ExpUi, hours: Vec<i64>) -> Option<Plan> {
    let (from, to) = e.range?;
    let per = PathBuf::from(e.period.trim().trim_matches('"'));
    let has_period = e.by_period && !e.period.trim().is_empty();
    Some(Plan {
        period: has_period.then_some(per),
        db: has_period && e.db,
        img_root: (!e.img_root.trim().is_empty()).then(|| img_base(Path::new(e.img_root.trim().trim_matches('"')))),
        hours,
        from,
        to,
        uuid_filter: has_period && e.uuid_filter,
        out: PathBuf::from(e.out.trim().trim_matches('"')),
        mbps: e.mbps,
        auto_hours: false,
    })
}

pub fn window(app: &mut App, ctx: &egui::Context) {
    if !app.pexp.open {
        return;
    }
    refresh(app);
    let vi = app.vi;
    let tr = |a: &'static str, b: &'static str| if vi { a } else { b };
    let mut open = true;
    let running = app.pexp.prog.as_ref().map(|p| p.lock().unwrap().running).unwrap_or(false);
    let mut start: Option<Plan> = None;
    let mut save_st: Vec<(&str, serde_json::Value)> = vec![];
    let cur_period = app.period.as_ref().map(|p| p.folder.display().to_string());
    egui::Window::new(tr("📦 Đóng gói dữ liệu (Export pack)", "📦 Export pack"))
        .open(&mut open)
        .default_width(640.0)
        .resizable(true)
        .show(ctx, |ui| {
            let e = &mut app.pexp;
            ui.add_enabled_ui(!running, |ui| {
                ui.horizontal(|ui| {
                    ui.radio_value(&mut e.by_period, true, tr("Theo period (lọc theo DB)", "By period (filtered by the DB)"));
                    ui.radio_value(&mut e.by_period, false, tr("Theo khung giờ tự nhập", "By a time range typed in"));
                });
                ui.separator();
                egui::Grid::new("pexp").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                    if e.by_period {
                        ui.label(tr("Period:", "Period:"));
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut e.period).desired_width(380.0).hint_text(tr("thư mục period hoặc file .db.fs5d.zip", "period folder or .db.fs5d.zip file")));
                            if ui.button(tr("Thư mục…", "Folder…")).clicked() {
                                if let Some(f) = rfd::FileDialog::new().pick_folder() {
                                    e.period = f.display().to_string();
                                }
                            }
                            if let Some(c) = &cur_period {
                                if ui.button(tr("Period đang mở", "Open period")).clicked() {
                                    e.period = c.clone();
                                }
                            }
                        });
                        ui.end_row();
                        ui.label("");
                        ui.vertical(|ui| {
                            let per = PathBuf::from(e.period.trim().trim_matches('"'));
                            let is_pack = pack::is_pack_name(&per);
                            ui.add_enabled_ui(!is_pack, |ui| {
                                ui.checkbox(&mut e.db, tr("Đóng gói Database (MySQL) → <period>.db.fs5d.zip", "Pack the database (MySQL) → <period>.db.fs5d.zip"));
                            });
                            ui.checkbox(&mut e.uuid_filter, tr("Chỉ ảnh của defect thuộc period này (so UUID)", "Only images of this period's defects (UUID match)"));
                            if e.uuid_filter && !is_pack && !e.db {
                                ui.label(RichText::new(tr(
                                    "Không có pack DB: bảng defect sẽ được đọc từ thư mục period (không giới hạn tốc độ). Nên tích Database hoặc chọn file .db.fs5d.zip.",
                                    "No DB pack: the defect table is read from the period folder (no speed limit). Better tick Database or pick the .db.fs5d.zip file.",
                                )).small().color(Color32::from_rgb(0xd0, 0x90, 0x20)));
                            }
                            if e.busy_warn {
                                ui.label(RichText::new(tr(
                                    "⚠ defect.MYD vừa thay đổi trong 10 phút qua: period có thể đang được scanner ghi. Nên đóng gói period đã kết thúc.",
                                    "⚠ defect.MYD changed in the last 10 minutes: the scanner may still be writing this period. Better pack a finished period.",
                                )).small().color(Color32::from_rgb(0xd0, 0x50, 0x30)));
                            }
                        });
                        ui.end_row();
                        ui.label(tr("Khung giờ:", "Time range:"));
                        ui.label(match e.range {
                            Some(r) => format!(
                                "{} → {}{}",
                                short(r.0),
                                short(r.1),
                                if e.range_exact { "" } else { tr("  (ước tính từ tên period; chính xác khi đọc UUID)", "  (estimated from the period name; exact once UUIDs are read)") }
                            ),
                            None => tr("— chọn period", "— pick a period").to_string(),
                        });
                        ui.end_row();
                    } else {
                        ui.label(tr("Từ:", "From:"));
                        ui.add(egui::TextEdit::singleline(&mut e.from_txt).desired_width(160.0).hint_text("2026-11-19 05:46"));
                        ui.end_row();
                        ui.label(tr("Đến:", "To:"));
                        ui.add(egui::TextEdit::singleline(&mut e.to_txt).desired_width(160.0).hint_text("2026-11-19 17:46"));
                        ui.end_row();
                    }
                    ui.label("DefectImages:");
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut e.img_root).desired_width(380.0).hint_text(tr("thư mục DefectImages (chứa năm/tháng/ngày/giờ)", "DefectImages folder (holds year/month/day/hour)")));
                        if ui.button(tr("Chọn…", "Browse…")).clicked() {
                            if let Some(f) = rfd::FileDialog::new().pick_folder() {
                                e.img_root = f.display().to_string();
                            }
                        }
                    });
                    ui.end_row();
                    ui.label(tr("Giờ ảnh:", "Image hours:"));
                    ui.vertical(|ui| {
                        if e.hours.is_empty() {
                            ui.label(RichText::new(tr("(chưa có khung giờ)", "(no time range yet)")).weak());
                        }
                        ui.horizontal_wrapped(|ui| {
                            for h in e.hours.iter_mut() {
                                let (_, _, d, hh, _, _) = epoch_parts(h.h as f64);
                                let label = format!("{:02}h", hh);
                                let resp = ui.add_enabled(h.exists && !h.packed, egui::Checkbox::new(&mut h.on, label));
                                let tip = if h.packed {
                                    tr("đã có pack", "already packed")
                                } else if !h.exists {
                                    tr("không có thư mục", "no folder")
                                } else {
                                    ""
                                };
                                resp.on_hover_text(format!("{} {:02} {}", tr("ngày", "day"), d, tip));
                            }
                        });
                        ui.horizontal(|ui| {
                            if ui.small_button(tr("Chọn hết", "All")).clicked() {
                                for h in e.hours.iter_mut() {
                                    h.on = h.exists && !h.packed;
                                }
                            }
                            if ui.small_button(tr("Bỏ hết", "None")).clicked() {
                                for h in e.hours.iter_mut() {
                                    h.on = false;
                                }
                            }
                            if !e.hours.is_empty() && !e.hours.iter().any(|h| h.exists) && !e.img_root.trim().is_empty() {
                                let b = img_base(Path::new(e.img_root.trim().trim_matches('"')));
                                ui.label(RichText::new(format!(
                                    "{} {}",
                                    tr("⚠ Không thấy thư mục năm\\tháng\\ngày\\giờ của khung giờ này trong", "⚠ No year\\month\\day\\hour folders of this time range in"),
                                    b.display()
                                ))
                                .small()
                                .color(Color32::from_rgb(0xd0, 0x50, 0x30)));
                            }
                            let np = e.hours.iter().filter(|h| h.packed).count();
                            if np > 0 {
                                ui.label(RichText::new(format!("{} {}", np, tr("giờ đã có pack (bỏ qua)", "hours already packed (skipped)"))).weak().small());
                            }
                        });
                    });
                    ui.end_row();
                    ui.label(tr("Lưu vào:", "Save to:"));
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut e.out).desired_width(380.0));
                        if ui.button(tr("Chọn…", "Browse…")).clicked() {
                            if let Some(f) = rfd::FileDialog::new().pick_folder() {
                                e.out = f.display().to_string();
                            }
                        }
                    });
                    ui.end_row();
                    ui.label(tr("Giới hạn tốc độ:", "Speed limit:"));
                    ui.horizontal(|ui| {
                        ui.add(egui::DragValue::new(&mut e.mbps).range(0.0..=1000.0).speed(1.0).suffix(" MB/s"));
                        ui.label(RichText::new(tr("(đọc từ nguồn; 0 = không giới hạn)", "(reading the source; 0 = no limit)")).weak().small());
                    });
                    ui.end_row();
                });
                ui.add_space(6.0);
                let hours: Vec<i64> = e.hours.iter().filter(|h| h.on).map(|h| h.h).collect();
                let plan = plan_of(e, hours.clone());
                let can = plan.as_ref().map(|p| !p.out.as_os_str().is_empty() && (p.db || (!hours.is_empty() && p.img_root.is_some()))).unwrap_or(false);
                if ui.add_enabled(can, egui::Button::new(RichText::new(tr("▶ Bắt đầu đóng gói", "▶ Start packing")).strong())).clicked() {
                    start = plan;
                }
            });
            // progress
            if let Some(p) = e.prog.clone() {
                let g = p.lock().unwrap().clone();
                ui.separator();
                ui.label(RichText::new(&g.step).strong());
                if g.units_total > 0 {
                    let f = g.units_done as f32 / g.units_total as f32;
                    ui.add(egui::ProgressBar::new(f.min(1.0)).show_percentage().desired_width(560.0));
                }
                ui.label(format!(
                    "{} {}/{} · {} {} · {:.1} MB/s",
                    tr("Việc", "Job"),
                    g.job,
                    g.jobs,
                    tr("đã đọc", "read"),
                    crate::util::fmt_bytes(g.bytes, vi),
                    g.speed / 1e6
                ));
                if g.running {
                    ui.horizontal(|ui| {
                        let paused = e.ctl.pause.load(Ordering::Relaxed);
                        if ui.button(if paused { tr("▶ Tiếp tục", "▶ Resume") } else { tr("⏸ Tạm dừng", "⏸ Pause") }).clicked() {
                            e.ctl.pause.store(!paused, Ordering::Relaxed);
                        }
                        if ui.button(tr("✖ Huỷ", "✖ Cancel")).clicked() {
                            e.ctl.cancel.store(true, Ordering::Relaxed);
                            e.ctl.pause.store(false, Ordering::Relaxed);
                        }
                    });
                    ctx.request_repaint_after(std::time::Duration::from_millis(300));
                }
                egui::ScrollArea::vertical().max_height(160.0).stick_to_bottom(true).show(ui, |ui| {
                    for l in &g.log {
                        let c = if l.starts_with('✖') { Color32::from_rgb(0xd0, 0x40, 0x40) } else { ui.visuals().text_color() };
                        ui.label(RichText::new(l).small().color(c));
                    }
                });
            }
        });
    if let Some(plan) = start {
        save_st.push(("pack_out", json!(plan.out.display().to_string())));
        save_st.push(("pack_mbps", json!(plan.mbps)));
        if let Some(r) = &plan.img_root {
            save_st.push(("pack_img_root", json!(r.display().to_string())));
        }
        let prog: Shared = Arc::new(Mutex::new(Prog::default()));
        let ctl = Arc::new(Control::default());
        app.pexp.prog = Some(prog.clone());
        app.pexp.ctl = ctl.clone();
        let rp = app.repaint.clone();
        std::thread::spawn(move || {
            run(plan, prog, ctl);
            rp();
        });
    }
    for (k, v) in save_st {
        app.st.set(k, v);
    }
    // a finished run: new packs may be there
    if let Some(p) = &app.pexp.prog {
        let mut g = p.lock().unwrap();
        if g.done {
            g.done = false;
            drop(g);
            app.images.forget_packs();
            app.pexp.key.clear();
            app.rescan_periods();
        }
    }
    if !open {
        app.pexp.open = false;
    }
}

// ---------------------------------------------------------------- command line

/// FS5D_Viewer.exe --pack --out <folder> [--period <folder|pack>] [--db] [--images <DefectImages>]
///                 [--from "YYYY-MM-DD HH:MM" --to "..."] [--hours 5,6,7] [--all] [--mbps 20]
pub fn cli(args: &[String]) -> i32 {
    let mut period = None;
    let mut out = None;
    let mut db = false;
    let mut img = None;
    let mut from = None;
    let mut to = None;
    let mut hours_sel: Option<Vec<i64>> = None;
    let mut all = false;
    let mut mbps = 20.0;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let v = args.get(i + 1).cloned();
        match a {
            "--period" => period = v.map(PathBuf::from),
            "--out" => out = v.map(PathBuf::from),
            "--images" => img = v.map(PathBuf::from),
            "--from" => from = v.as_deref().and_then(parse_dt),
            "--to" => to = v.as_deref().and_then(parse_dt),
            "--hours" => hours_sel = v.map(|s| s.split(',').filter_map(|x| x.trim().trim_end_matches('h').parse().ok()).collect()),
            "--mbps" => mbps = v.and_then(|s| s.parse().ok()).unwrap_or(mbps),
            "--db" => {
                db = true;
                i += 1;
                continue;
            }
            "--all" => {
                all = true;
                i += 1;
                continue;
            }
            _ => {
                eprintln!("unknown option {}", a);
                return 2;
            }
        }
        i += 2;
    }
    let Some(out) = out else {
        eprintln!("usage: FS5D_Viewer --pack --out <folder> [--period <folder|pack>] [--db] [--images <DefectImages>] [--from \"YYYY-MM-DD HH:MM\" --to \"...\"] [--hours 5,6] [--all] [--mbps 20]");
        return 2;
    };
    let range_given = match (from, to) {
        (Some(a), Some(b)) => Some((a, b)),
        _ => None,
    };
    let range = range_given.or_else(|| period.as_deref().and_then(quick_range));
    let Some((from, to)) = range.or(if db { Some((0.0, 0.0)) } else { None }) else {
        eprintln!("no time range: give --period or --from/--to");
        return 2;
    };
    let mut hours = if img.is_some() { hours_of(from, to) } else { vec![] };
    let auto_hours = img.is_some() && hours_sel.is_none() && range_given.is_none();
    if let Some(sel) = hours_sel {
        hours.retain(|h| sel.contains(&epoch_parts(*h as f64).3));
    }
    let img = img.map(|r| img_base(&r));
    let plan = Plan { uuid_filter: period.is_some() && !all, period, db, img_root: img, hours, from, to, out, mbps, auto_hours };
    let prog: Shared = Arc::new(Mutex::new(Prog::default()));
    let ctl = Arc::new(Control::default());
    let p2 = prog.clone();
    let h = std::thread::spawn(move || run(plan, p2, ctl));
    let mut shown = 0;
    let mut last = String::new();
    loop {
        let fin = h.is_finished();
        {
            let g = prog.lock().unwrap();
            for l in &g.log[shown..] {
                println!("{}", l);
            }
            shown = g.log.len();
            let s = format!("[{}/{}] {} {}/{} {:.1} MB/s", g.job, g.jobs, g.step, g.units_done, g.units_total, g.speed / 1e6);
            if s != last && !fin {
                println!("{}", s);
                last = s;
            }
        }
        if fin {
            break;
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
    let _ = h.join();
    let g = prog.lock().unwrap();
    for l in &g.log[shown..] {
        println!("{}", l);
    }
    println!("{}", g.step);
    if g.error {
        1
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_and_hours() {
        let t = name_time("fs5d_20261119_0524").unwrap();
        assert_eq!(epoch_to_str(t), "2026-11-19 05:24:00");
        let h = hours_of(dt_to_epoch("2026-11-19 05:46:00"), dt_to_epoch("2026-11-19 17:46:00"));
        assert_eq!(h.len(), 13);
        assert_eq!(epoch_parts(h[0] as f64).3, 5);
        let d = hour_dir(Path::new("/x"), h[0]);
        assert_eq!(d, Path::new("/x/2026/11/19/05"));
        assert_eq!(img_base(Path::new("/x/DefectImages/2026/11/19")), Path::new("/x/DefectImages"));
        assert_eq!(img_base(Path::new("/x/DefectImages/2026/11/19/05/46")), Path::new("/x/DefectImages"));
        assert_eq!(img_base(Path::new("/x/DefectImages")), Path::new("/x/DefectImages"));
        assert_eq!(parse_dt("2026-11-19 05:46").map(epoch_to_str).unwrap(), "2026-11-19 05:46:00");
    }
}
