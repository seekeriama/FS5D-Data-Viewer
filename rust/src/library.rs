//! Defect library: a folder chosen by the user that keeps copies of the defects put into a target type,
//! so the library still works after the period data is deleted.
//!
//! <library>/library.json            name, description, target types, one light record per defect
//! <library>/drop.csv                the ISRA Toolkit "Save drop" file (Load drop… in the Toolkit reads it)
//! <library>/<Target type>/<base>.bin  copy of the defect image file (6 channels + features), when it has images
//! <library>/<Target type>/<base>.json defect row + feature values (always)
//!
//! The ISRA Toolkit can open the library folder with "Open folder…" and then "Load drop…" drop.csv.

use crate::defectbin::FeatureBlock;
use serde_json::{json, Map, Value as J};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const FORMAT: &str = "FS5D_Library";

/// Target types of the ISRA Toolkit's built-in recipe (Recipe_TypeClassification).
pub const DEFAULT_TYPES: [&str; 23] = [
    "Processing", "Overlapping Defect", "Rollermark", "Noise", "Tin Stain", "Dirt", "Void", "Artifact", "Bubble", "Tin Oxide",
    "Tin (Bottom)", "Optical Line", "Top_Tin", "Airflow", "Point Defect", "Unidentified", "Knot", "Stone", "Bubble (non distorting)",
    "Dirt(Small)", "Processing (LED)", "Top Tin (Test)", "Point Defect (Test)",
];

#[derive(Clone, Debug, Default)]
pub struct Entry {
    /// runtime id (thumbnail cache key), not saved
    pub key: usize,
    /// upper case, with dashes
    pub uuid: String,
    /// .bin path relative to the library folder (None = the defect had no image)
    pub file: Option<String>,
    /// .json path relative to the library folder
    pub side: String,
    pub target: String,
    pub comment: String,
    pub scanner: String,
    pub class: String,
    pub defect_id: i64,
    pub time: String,
    pub period: String,
    pub camera: i64,
    pub length: f64,
    pub width: f64,
    pub area: f64,
    pub added: String,
    /// AI suggestion when the defect was added (empty model = none): model folder name, suggested type, probability
    pub ai_model: String,
    pub ai_type: String,
    pub ai_conf: f64,
}

impl Entry {
    fn to_json(&self) -> J {
        let mut v = json!({
            "uuid": self.uuid, "file": self.file, "side": self.side, "target": self.target, "comment": self.comment,
            "scanner": self.scanner, "class": self.class, "defect_id": self.defect_id, "time": self.time, "period": self.period,
            "camera": self.camera, "length": fnum(self.length), "width": fnum(self.width), "area": fnum(self.area), "added": self.added,
        });
        if !self.ai_model.is_empty() {
            v["ai_model"] = json!(self.ai_model);
            v["ai_type"] = json!(self.ai_type);
            v["ai_conf"] = fnum(self.ai_conf);
        }
        v
    }
    fn from_json(v: &J) -> Option<Entry> {
        let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let f = |k: &str| v.get(k).and_then(|x| x.as_f64()).unwrap_or(f64::NAN);
        let uuid = s("uuid").to_uppercase();
        if uuid.is_empty() {
            return None;
        }
        Some(Entry {
            key: 0,
            uuid,
            // paths that would leave the library folder (.., absolute, drive) are dropped: the files are then
            // treated as missing, never read, moved or deleted
            file: v.get("file").and_then(|x| x.as_str()).filter(|x| is_safe_rel(x)).map(|x| x.to_string()),
            side: Some(s("side")).filter(|x| is_safe_rel(x)).unwrap_or_default(),
            target: s("target"),
            comment: s("comment"),
            scanner: s("scanner"),
            class: s("class"),
            defect_id: v.get("defect_id").and_then(|x| x.as_i64()).unwrap_or(0),
            time: s("time"),
            period: s("period"),
            camera: v.get("camera").and_then(|x| x.as_i64()).unwrap_or(-1),
            length: f("length"),
            width: f("width"),
            area: f("area"),
            added: s("added"),
            ai_model: s("ai_model"),
            ai_type: s("ai_type"),
            ai_conf: f("ai_conf"),
        })
    }
    /// The scanner put it in the same type the user chose.
    pub fn scanner_ok(&self) -> bool {
        self.target.trim().eq_ignore_ascii_case(self.scanner.trim())
    }
}

fn fnum(v: f64) -> J {
    if v.is_finite() {
        json!(v)
    } else {
        J::Null
    }
}

/// A defect to add: its files and its record.
pub struct NewItem {
    pub entry: Entry,
    pub bin: Option<Vec<u8>>,
    pub side: J,
}

/// One step of the undo list.
pub enum Undo {
    /// added: remove it again
    Added(String),
    /// target type / comment changed
    Retyped { uuid: String, target: String, comment: String },
    /// removed: put the record and files back
    Removed { entry: Entry, bin: Option<Vec<u8>>, side: Option<Vec<u8>> },
    /// target type renamed
    TypeRenamed { from: String, to: String },
}

pub struct Library {
    pub dir: PathBuf,
    pub name: String,
    pub description: String,
    pub types: Vec<String>,
    pub recipe: String,
    pub created: String,
    pub entries: Vec<Entry>,
    pub by_uuid: HashMap<String, usize>,
    pub undo: Vec<Vec<Undo>>,
    /// bumps on every change (lists and counts are rebuilt)
    pub version: u64,
    next_key: usize,
}

pub fn now_text() -> String {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
    // local time is not known without extra crates; UTC is clear enough for "added"
    crate::util::epoch_to_str(t) + " UTC"
}

/// File / folder name without characters Windows does not allow.
/// A path relative to the library folder that stays inside it: not empty, only plain names (no `..`, `.`,
/// root, drive or UNC prefix, no `:` for drive-relative or alternate-stream names).
pub fn is_safe_rel(rel: &str) -> bool {
    let r = rel.replace('\\', "/");
    !r.trim().is_empty() && !r.contains(':') && Path::new(&r).components().all(|c| matches!(c, std::path::Component::Normal(_)))
}

pub fn safe_name(s: &str) -> String {
    let t: String = s.chars().map(|c| if "\\/:*?\"<>|".contains(c) || (c as u32) < 32 { '_' } else { c }).collect();
    let t = t.trim().trim_start_matches('.').trim_end_matches(['.', ' ']).to_string();
    if t.is_empty() {
        "_".into()
    } else {
        t
    }
}

fn write_atomic(path: &Path, data: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data).map_err(|e| format!("{}: {}", tmp.display(), e))?;
    std::fs::rename(&tmp, path).or_else(|_| {
        let _ = std::fs::remove_file(path);
        std::fs::rename(&tmp, path)
    })
    .map_err(|e| format!("{}: {}", path.display(), e))
}

fn csv_q(s: &str) -> String {
    if s.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

impl Library {
    pub fn is_library(dir: &Path) -> bool {
        dir.join("library.json").is_file()
    }

    pub fn create(parent: &Path, name: &str) -> Result<Library, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Give the library a name first.".into());
        }
        let dir = parent.join(safe_name(name));
        if dir.join("library.json").exists() {
            return Err(format!("A library already exists in {}. Use Load to open it.", dir.display()));
        }
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {}", dir.display(), e))?;
        let lib = Library {
            dir,
            name: name.to_string(),
            description: String::new(),
            types: DEFAULT_TYPES.iter().map(|s| s.to_string()).collect(),
            recipe: String::new(),
            created: now_text(),
            entries: vec![],
            by_uuid: HashMap::new(),
            undo: vec![],
            version: 1,
            next_key: 1,
        };
        lib.save()?;
        Ok(lib)
    }

    pub fn open(dir: &Path) -> Result<Library, String> {
        let p = dir.join("library.json");
        let b = std::fs::read(&p).map_err(|e| format!("{}: {}", p.display(), e))?;
        let v: J = serde_json::from_slice(&b).map_err(|e| format!("{}: {}", p.display(), e))?;
        if v.get("format").and_then(|x| x.as_str()) != Some(FORMAT) {
            return Err(format!("{} is not an FS5D library file.", p.display()));
        }
        let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let mut lib = Library {
            dir: dir.to_path_buf(),
            name: s("name"),
            description: s("description"),
            types: v.get("types").and_then(|x| x.as_array()).map(|a| a.iter().filter_map(|t| t.as_str().map(|t| t.to_string())).collect()).unwrap_or_default(),
            recipe: s("recipe"),
            created: s("created"),
            entries: vec![],
            by_uuid: HashMap::new(),
            undo: vec![],
            version: 1,
            next_key: 1,
        };
        if lib.name.is_empty() {
            lib.name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        }
        if let Some(a) = v.get("entries").and_then(|x| x.as_array()) {
            for e in a {
                if let Some(mut e) = Entry::from_json(e) {
                    if lib.by_uuid.contains_key(&e.uuid) {
                        continue;
                    }
                    e.key = lib.next_key;
                    lib.next_key += 1;
                    lib.by_uuid.insert(e.uuid.clone(), lib.entries.len());
                    lib.entries.push(e);
                }
            }
        }
        // a type used by a record but missing from the list (edited by hand) is added at the end
        let used: Vec<String> = lib.entries.iter().map(|e| e.target.clone()).collect();
        for t in used {
            if !t.is_empty() && !lib.types.contains(&t) {
                lib.types.push(t);
            }
        }
        Ok(lib)
    }

    pub fn save(&self) -> Result<(), String> {
        let v = json!({
            "format": FORMAT,
            "version": 1,
            "name": self.name,
            "description": self.description,
            "types": self.types,
            "recipe": self.recipe,
            "created": self.created,
            "saved": now_text(),
            "entries": self.entries.iter().map(|e| e.to_json()).collect::<Vec<_>>(),
        });
        write_atomic(&self.dir.join("library.json"), serde_json::to_string_pretty(&v).unwrap_or_default().as_bytes())?;
        // ISRA Toolkit drop file (Load drop… matches by Defect UUID)
        let mut s = String::from("\u{feff}Defect UUID,File,Scanner type,Target type,Comment\r\n");
        let top = self.dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        for e in &self.entries {
            let f = e.file.as_ref().map(|f| format!("{}/{}", top, f)).unwrap_or_default();
            s += &format!("{},{},{},{},{}\r\n", e.uuid.to_lowercase(), csv_q(&f), csv_q(&e.scanner), csv_q(&e.target), csv_q(&e.comment));
        }
        write_atomic(&self.dir.join("drop.csv"), s.as_bytes())
    }

    pub fn get(&self, uuid: &str) -> Option<&Entry> {
        self.by_uuid.get(&uuid.to_uppercase()).map(|&i| &self.entries[i])
    }

    /// Absolute path of a file of the library. Always inside the library folder: a relative path that would leave
    /// it (.., absolute, drive) becomes one flat file name in the folder, which normally does not exist.
    pub fn path(&self, rel: &str) -> PathBuf {
        if is_safe_rel(rel) {
            self.dir.join(rel.replace('\\', "/"))
        } else {
            self.dir.join(safe_name(rel))
        }
    }

    pub fn bin_path(&self, e: &Entry) -> Option<PathBuf> {
        e.file.as_ref().map(|f| self.path(f))
    }

    pub fn count(&self, t: &str) -> usize {
        self.entries.iter().filter(|e| e.target == t).count()
    }

    fn reindex(&mut self) {
        self.by_uuid = self.entries.iter().enumerate().map(|(i, e)| (e.uuid.clone(), i)).collect();
        self.version += 1;
    }

    pub fn add_type(&mut self, t: &str) -> bool {
        let t = t.trim();
        if t.is_empty() || self.types.iter().any(|x| x == t) {
            return false;
        }
        self.types.push(t.to_string());
        self.version += 1;
        true
    }

    /// Base file name: <time>_<UUID>
    fn base(e: &Entry) -> String {
        let t = if e.time.is_empty() { "0000-00-00 00:00:00".to_string() } else { e.time.clone() };
        safe_name(&format!("{}_{}", t.replace(' ', "_").replace(':', ""), e.uuid))
    }

    /// Free relative path "<type folder>/<base>.<ext>".
    fn rel_for(&self, target: &str, base: &str, ext: &str) -> String {
        format!("{}/{}.{}", safe_name(target), base, ext)
    }

    fn move_file(&self, from: &str, to: &str) -> Result<(), String> {
        if from == to {
            return Ok(());
        }
        let (a, b) = (self.path(from), self.path(to));
        if let Some(par) = b.parent() {
            std::fs::create_dir_all(par).map_err(|e| format!("{}: {}", par.display(), e))?;
        }
        if !a.exists() {
            return Ok(());
        }
        std::fs::rename(&a, &b).or_else(|_| std::fs::copy(&a, &b).map(|_| ()).and_then(|_| std::fs::remove_file(&a))).map_err(|e| format!("{} → {}: {}", a.display(), b.display(), e))?;
        if let Some(par) = a.parent() {
            let _ = std::fs::remove_dir(par); // only when empty
        }
        Ok(())
    }

    /// Put a new defect in (its files are written now). An existing UUID only changes type.
    fn add_one(&mut self, it: NewItem, undo: &mut Vec<Undo>) -> Result<(), String> {
        if let Some(&i) = self.by_uuid.get(&it.entry.uuid) {
            let (t, c) = (it.entry.target.clone(), it.entry.comment.clone());
            return self.retype_one(i, &t, &c, undo);
        }
        let mut e = it.entry;
        let base = Self::base(&e);
        let dir = self.dir.join(safe_name(&e.target));
        std::fs::create_dir_all(&dir).map_err(|x| format!("{}: {}", dir.display(), x))?;
        if let Some(b) = &it.bin {
            let rel = self.rel_for(&e.target, &base, "bin");
            std::fs::write(self.path(&rel), b).map_err(|x| format!("{}: {}", rel, x))?;
            e.file = Some(rel);
        } else {
            e.file = None;
        }
        let rel = self.rel_for(&e.target, &base, "json");
        std::fs::write(self.path(&rel), serde_json::to_string(&it.side).unwrap_or_default()).map_err(|x| format!("{}: {}", rel, x))?;
        e.side = rel;
        if e.added.is_empty() {
            e.added = now_text();
        }
        e.key = self.next_key;
        self.next_key += 1;
        if !e.target.is_empty() && !self.types.contains(&e.target) {
            self.types.push(e.target.clone());
        }
        undo.push(Undo::Added(e.uuid.clone()));
        self.by_uuid.insert(e.uuid.clone(), self.entries.len());
        self.entries.push(e);
        self.version += 1;
        Ok(())
    }

    fn retype_one(&mut self, i: usize, target: &str, comment: &str, undo: &mut Vec<Undo>) -> Result<(), String> {
        let e = self.entries[i].clone();
        let new_comment = if comment.trim().is_empty() { e.comment.clone() } else { comment.trim().to_string() };
        if e.target == target && e.comment == new_comment {
            return Ok(());
        }
        let base = Self::base(&e);
        let mut ne = e.clone();
        if e.target != target {
            if let Some(f) = &e.file {
                let to = self.rel_for(target, &base, "bin");
                self.move_file(f, &to)?;
                ne.file = Some(to);
            }
            if !e.side.is_empty() {
                let to = self.rel_for(target, &base, "json");
                self.move_file(&e.side, &to)?;
                ne.side = to;
            }
            ne.target = target.to_string();
        }
        ne.comment = new_comment;
        undo.push(Undo::Retyped { uuid: e.uuid.clone(), target: e.target.clone(), comment: e.comment.clone() });
        self.entries[i] = ne;
        if !target.is_empty() && !self.types.iter().any(|t| t == target) {
            self.types.push(target.to_string());
        }
        self.version += 1;
        Ok(())
    }

    /// Add new defects / change the type of ones already in. One undo step. Saves.
    pub fn put(&mut self, items: Vec<NewItem>) -> (usize, Vec<String>) {
        let mut undo = vec![];
        let mut errs = vec![];
        let mut n = 0;
        for it in items {
            match self.add_one(it, &mut undo) {
                Ok(()) => n += 1,
                Err(e) => errs.push(e),
            }
        }
        self.finish(undo, &mut errs);
        (n, errs)
    }

    /// Change the target type of defects in the library (by index). One undo step. Saves.
    pub fn retype(&mut self, idx: &[usize], target: &str, comment: &str) -> (usize, Vec<String>) {
        let mut undo = vec![];
        let mut errs = vec![];
        let mut n = 0;
        for &i in idx {
            if i < self.entries.len() {
                match self.retype_one(i, target, comment, &mut undo) {
                    Ok(()) => n += 1,
                    Err(e) => errs.push(e),
                }
            }
        }
        self.finish(undo, &mut errs);
        (n, errs)
    }

    /// Remove defects (by index) and their files. One undo step (the files are kept in memory for it). Saves.
    pub fn remove(&mut self, idx: &[usize]) -> (usize, Vec<String>) {
        let mut undo = vec![];
        let mut errs = vec![];
        let mut gone: Vec<usize> = idx.iter().copied().filter(|&i| i < self.entries.len()).collect();
        gone.sort();
        gone.dedup();
        for &i in &gone {
            let e = self.entries[i].clone();
            let bin = e.file.as_ref().and_then(|f| std::fs::read(self.path(f)).ok());
            let side = if e.side.is_empty() { None } else { std::fs::read(self.path(&e.side)).ok() };
            for rel in e.file.iter().chain(std::iter::once(&e.side)).filter(|r| !r.is_empty()) {
                let p = self.path(rel);
                if p.exists() {
                    if let Err(x) = std::fs::remove_file(&p) {
                        errs.push(format!("{}: {}", p.display(), x));
                    }
                }
                if let Some(par) = p.parent() {
                    let _ = std::fs::remove_dir(par);
                }
            }
            undo.push(Undo::Removed { entry: e, bin, side });
        }
        let n = gone.len();
        let set: std::collections::HashSet<usize> = gone.into_iter().collect();
        let mut k = 0;
        self.entries.retain(|_| {
            let keep = !set.contains(&k);
            k += 1;
            keep
        });
        self.reindex();
        self.finish(undo, &mut errs);
        (n, errs)
    }

    /// Rename a target type (folder and records). One undo step.
    pub fn rename_type(&mut self, from: &str, to: &str) -> Result<(), String> {
        let to = to.trim();
        if to.is_empty() || from == to {
            return Ok(());
        }
        if self.types.iter().any(|t| t == to) {
            return Err(format!("“{}” already exists.", to));
        }
        let idx: Vec<usize> = (0..self.entries.len()).filter(|&i| self.entries[i].target == from).collect();
        if let Some(t) = self.types.iter_mut().find(|t| t.as_str() == from) {
            *t = to.to_string();
        }
        let mut undo = vec![];
        for i in idx {
            self.retype_one(i, to, "", &mut undo)?;
        }
        undo.clear(); // one step for the whole rename
        undo.push(Undo::TypeRenamed { from: from.to_string(), to: to.to_string() });
        let mut errs = vec![];
        self.finish(undo, &mut errs);
        errs.into_iter().next().map(Err).unwrap_or(Ok(()))
    }

    /// Remove an empty target type from the list.
    pub fn delete_type(&mut self, t: &str) -> bool {
        if self.count(t) > 0 {
            return false;
        }
        self.types.retain(|x| x != t);
        self.version += 1;
        let _ = self.save();
        true
    }

    fn finish(&mut self, undo: Vec<Undo>, errs: &mut Vec<String>) {
        if !undo.is_empty() {
            self.undo.push(undo);
            if self.undo.len() > 200 {
                self.undo.remove(0);
            }
        }
        self.version += 1;
        if let Err(e) = self.save() {
            errs.push(e);
        }
    }

    /// Undo the last step. Returns a message.
    pub fn undo_last(&mut self) -> Option<String> {
        let step = self.undo.pop()?;
        let n = step.len();
        let mut tmp = vec![];
        let mut errs = vec![];
        for u in step.into_iter().rev() {
            match u {
                Undo::Added(uuid) => {
                    if let Some(&i) = self.by_uuid.get(&uuid) {
                        let e = self.entries[i].clone();
                        for rel in e.file.iter().chain(std::iter::once(&e.side)).filter(|r| !r.is_empty()) {
                            let p = self.path(rel);
                            let _ = std::fs::remove_file(&p);
                            if let Some(par) = p.parent() {
                                let _ = std::fs::remove_dir(par);
                            }
                        }
                        self.entries.remove(i);
                        self.reindex();
                    }
                }
                Undo::Retyped { uuid, target, comment } => {
                    if let Some(&i) = self.by_uuid.get(&uuid) {
                        // comment "" means keep: set it directly afterwards
                        if let Err(e) = self.retype_one(i, &target, "", &mut tmp) {
                            errs.push(e);
                        }
                        self.entries[i].comment = comment;
                    }
                }
                Undo::Removed { mut entry, bin, side } => {
                    if self.by_uuid.contains_key(&entry.uuid) {
                        continue;
                    }
                    if let (Some(f), Some(b)) = (&entry.file, &bin) {
                        let p = self.path(f);
                        if let Some(par) = p.parent() {
                            let _ = std::fs::create_dir_all(par);
                        }
                        if let Err(e) = std::fs::write(&p, b) {
                            errs.push(e.to_string());
                        }
                    }
                    if let Some(s) = &side {
                        let p = self.path(&entry.side);
                        if let Some(par) = p.parent() {
                            let _ = std::fs::create_dir_all(par);
                        }
                        let _ = std::fs::write(&p, s);
                    }
                    entry.key = self.next_key;
                    self.next_key += 1;
                    self.entries.push(entry);
                    self.reindex();
                }
                Undo::TypeRenamed { from, to } => {
                    if let Some(t) = self.types.iter_mut().find(|t| t.as_str() == to) {
                        *t = from.clone();
                    }
                    let idx: Vec<usize> = (0..self.entries.len()).filter(|&i| self.entries[i].target == to).collect();
                    for i in idx {
                        if let Err(e) = self.retype_one(i, &from, "", &mut tmp) {
                            errs.push(e);
                        }
                    }
                }
            }
        }
        self.version += 1;
        if let Err(e) = self.save() {
            errs.push(e);
        }
        Some(if errs.is_empty() { format!("Undone ({} defect{}).", n, if n == 1 { "" } else { "s" }) } else { format!("Undone with problems: {}", errs.join("; ")) })
    }

    /// Rename the library (its folder too). The folder must not be in use by another program.
    pub fn rename(&mut self, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Give a name.".into());
        }
        let par = self.dir.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let nd = par.join(safe_name(name));
        if nd != self.dir {
            if nd.exists() {
                return Err(format!("{} already exists.", nd.display()));
            }
            std::fs::rename(&self.dir, &nd).map_err(|e| format!("Could not rename the folder (close any program using it): {}", e))?;
            self.dir = nd;
        }
        self.name = name.to_string();
        self.version += 1;
        self.save()
    }

    /// Side file (defect row + features) of an entry.
    pub fn side(&self, e: &Entry) -> Option<J> {
        if e.side.is_empty() {
            return None;
        }
        std::fs::read(self.path(&e.side)).ok().and_then(|b| serde_json::from_slice(&b).ok())
    }
}

/// Side file content.
pub fn side_json(uuid: &str, period: &str, fields: &[(String, String)], fb: Option<&FeatureBlock>) -> J {
    let f: Map<String, J> = fields.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
    let feats = fb.map(|b| json!({"name": b.name, "type_guid": b.type_guid, "values": b.values.iter().map(|&v| fnum(v)).collect::<Vec<_>>()}));
    json!({"uuid": uuid, "period": period, "fields": f, "features": feats})
}

/// Feature values from a side file.
pub fn side_features(v: &J) -> Option<FeatureBlock> {
    let f = v.get("features")?;
    Some(FeatureBlock {
        name: f.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string(),
        type_guid: f.get("type_guid").and_then(|x| x.as_str()).unwrap_or("").to_string(),
        values: f.get("values")?.as_array()?.iter().map(|x| x.as_f64().unwrap_or(f64::NAN)).collect(),
    })
}

/// Fields from a side file, in file order.
pub fn side_fields(v: &J) -> Vec<(String, String)> {
    v.get("fields").and_then(|x| x.as_object()).map(|m| m.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string())).collect()).unwrap_or_default()
}

/// Defect type names of an ISRA type-classification recipe (.xml), in recipe order.
pub fn recipe_types(xml: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let tag = "<sasDefectTypeName>";
    let mut rest = xml;
    while let Some(a) = rest.find(tag) {
        rest = &rest[a + tag.len()..];
        let Some(b) = rest.find('<') else { break };
        let n = rest[..b].replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").trim().to_string();
        if !n.is_empty() && !out.contains(&n) {
            out.push(n);
        }
        rest = &rest[b..];
    }
    out
}

/// Parse one line of a CSV file (quotes, "" inside quotes).
pub fn csv_line(l: &str) -> Vec<String> {
    let mut out = vec![];
    let mut c = String::new();
    let mut q = false;
    let mut it = l.chars().peekable();
    while let Some(ch) = it.next() {
        if q {
            if ch == '"' {
                if it.peek() == Some(&'"') {
                    c.push('"');
                    it.next();
                } else {
                    q = false;
                }
            } else {
                c.push(ch);
            }
        } else if ch == '"' {
            q = true;
        } else if ch == ',' {
            out.push(std::mem::take(&mut c));
        } else {
            c.push(ch);
        }
    }
    out.push(c);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(uuid: &str, t: &str) -> NewItem {
        NewItem {
            entry: Entry { uuid: uuid.into(), target: t.into(), scanner: "Bubble".into(), time: "2026-11-19 05:25:00".into(), ..Default::default() },
            bin: Some(vec![1, 2, 3]),
            side: json!({"uuid": uuid}),
        }
    }

    #[test]
    fn ai_fields_round_trip() {
        let mut e = item("A", "Void").entry;
        let v = e.to_json();
        assert!(v.get("ai_model").is_none(), "no AI fields without a suggestion");
        e.ai_model = "20261204_1328".into();
        e.ai_type = "Dirt".into();
        e.ai_conf = 0.875;
        let back = Entry::from_json(&e.to_json()).unwrap();
        assert_eq!((back.ai_model.as_str(), back.ai_type.as_str(), back.ai_conf), ("20261204_1328", "Dirt", 0.875));
        let old = Entry::from_json(&item("B", "Void").entry.to_json()).unwrap();
        assert!(old.ai_model.is_empty() && old.ai_conf.is_nan());
    }

    #[test]
    fn add_retype_remove_undo() {
        let root = std::env::temp_dir().join(format!("fs5dlib_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut l = Library::create(&root, "Test lib").unwrap();
        let (n, e) = l.put(vec![item("AAAA-1", "Bubble"), item("BBBB-2", "Void")]);
        assert_eq!((n, e.len()), (2, 0));
        assert!(l.dir.join("Bubble").read_dir().unwrap().count() == 2);
        l.retype(&[0], "Stone", "phantom");
        assert_eq!(l.entries[0].target, "Stone");
        assert!(l.path(l.entries[0].file.as_ref().unwrap()).exists());
        assert!(!l.dir.join("Bubble").exists());
        l.remove(&[1]);
        assert_eq!(l.entries.len(), 1);
        l.undo_last();
        assert_eq!(l.entries.len(), 2);
        assert!(l.path(l.get("BBBB-2").unwrap().file.as_ref().unwrap()).exists());
        l.undo_last();
        assert_eq!(l.get("AAAA-1").unwrap().target, "Bubble");
        l.undo_last();
        assert!(l.entries.is_empty());
        let l2 = Library::open(&l.dir).unwrap();
        assert_eq!(l2.name, "Test lib");
        let drop = std::fs::read_to_string(l.dir.join("drop.csv")).unwrap();
        assert!(drop.starts_with("\u{feff}Defect UUID"));
        l.put(vec![item("CCCC-3", "Knot")]);
        l.rename_type("Knot", "Knot big").unwrap();
        assert!(l.dir.join("Knot big").is_dir());
        l.undo_last();
        assert_eq!(l.entries[0].target, "Knot");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn paths_stay_inside_the_library() {
        for ok in ["Bubble/2026-11-19_052500_A.bin", "Knot big\\x.json", "a.json"] {
            assert!(is_safe_rel(ok), "{ok}");
        }
        for bad in ["", " ", "..", "../x.bin", "Bubble/../../x", "..\\..\\x", "/etc/passwd", "\\x", "C:\\Windows\\x.dll", "C:x", "\\\\srv\\share\\x", "a.bin:stream", "./x"] {
            assert!(!is_safe_rel(bad), "{bad}");
        }
        // a library.json written by someone else: the outside file must survive Remove
        let root = std::env::temp_dir().join(format!("fs5dlib_trav_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("lib");
        std::fs::create_dir_all(&dir).unwrap();
        let victim = root.join("victim.txt");
        std::fs::write(&victim, b"keep").unwrap();
        let j = json!({"format": FORMAT, "name": "evil", "types": ["Bubble"], "entries": [
            {"uuid": "E1", "file": "../victim.txt", "side": victim.display().to_string(), "target": "Bubble"}]});
        std::fs::write(dir.join("library.json"), j.to_string()).unwrap();
        let mut l = Library::open(&dir).unwrap();
        assert_eq!(l.entries.len(), 1);
        assert!(l.entries[0].file.is_none() && l.entries[0].side.is_empty(), "unsafe paths dropped on load");
        for rel in ["../victim.txt", victim.to_str().unwrap()] {
            assert!(l.path(rel).starts_with(&dir), "{rel}");
        }
        l.remove(&[0]);
        l.undo_last();
        l.retype(&[0], "Stone", "");
        assert_eq!(std::fs::read(&victim).unwrap(), b"keep");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn recipe_names() {
        let x = "<a><sasDefectTypeName>Stone</sasDefectTypeName><b/><sasDefectTypeName>Bubble &amp; x</sasDefectTypeName><sasDefectTypeName>Stone</sasDefectTypeName></a>";
        assert_eq!(recipe_types(x), vec!["Stone", "Bubble & x"]);
        assert_eq!(csv_line("a,\"b,\"\"c\"\"\",d"), vec!["a", "b,\"c\"", "d"]);
    }
}
