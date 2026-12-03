//! Type-classification simulation: the rules of an ISRA type recipe (.xml) run on library defects, the same
//! way as FS5D_Simulator (fs5d_sim.py, the Python port of the VBA macros Transact110/150):
//!
//! * a rule set (one `vtDefectRule`) matches when ALL its lines match; rule sets are tried in recipe order
//!   (type blocks by priority, rules inside a block in order) and the FIRST matching set gives the type;
//!   no match = no type;
//! * values and bounds are compared as 32-bit floats (VBA Single); an empty value counts as 0, a value that
//!   is not a number makes the line fail;
//! * tests (eTest): 2 `>` f > lo, -2 `<` f < hi, 0 `=` f == lo, 4 In Range lo <= f <= hi,
//!   -4 Out of Range f <= lo or f >= hi, -10 `<>` f != lo.
//!
//! A line names its value by recipe number (lFeatureValueIndex). Numbers below the feature offset are fields
//! of the defect record (0 = Side, 1 = Bank, 10 = Area, ...); a number >= offset is the feature at position
//! number - offset of the feature block (the ISRA Toolkit list: offset 19, value #0 = "Dist. Length BB").
//!
//! Also the three checks that the numbers point at the right values (see `check_*`).

use crate::recipe::{Doc, El};
use std::collections::{BTreeMap, BTreeSet};

/// Recipe number of feature #0 in the ISRA Toolkit list (19 record fields come first).
pub const DEFAULT_OFFSET: i64 = 19;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Test {
    Gt,
    Lt,
    Eq,
    In,
    Out,
    Ne,
}

impl Test {
    pub fn from_code(e: &str) -> Option<Test> {
        Some(match e.trim() {
            "2" => Test::Gt,
            "-2" => Test::Lt,
            "0" => Test::Eq,
            "4" => Test::In,
            "-4" => Test::Out,
            "-10" => Test::Ne,
            _ => return None,
        })
    }
    /// fs5d_sim.py `_TESTS` (on Singles).
    pub fn eval(self, f: f32, lo: f32, hi: f32) -> bool {
        match self {
            Test::Gt => f > lo,
            Test::Lt => f < hi,
            Test::Eq => f == lo,
            Test::In => !(f < lo) && !(f > hi),
            Test::Out => f <= lo || f >= hi,
            Test::Ne => f != lo,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Line {
    pub idx: i64,
    pub test: Test,
    pub lo: f32,
    pub hi: f32,
}

/// One rule set ("Overall Serial No." of the Toolkit sheet).
#[derive(Clone, Debug)]
pub struct RuleSet {
    pub serial: usize,
    pub type_name: String,
    pub lines: Vec<Line>,
}

fn valid(e: &El) -> bool {
    e.kid("bValid").map(|v| v.text_content().trim() != "0").unwrap_or(true)
}

/// Feature sets of the recipe: (aucFeatureSet hex, number of type blocks).
pub fn feature_sets(d: &Doc) -> Vec<(String, usize)> {
    let Some(s) = d.root.kid("variant").and_then(|v| v.kid("saDefectTypeFeatureSet2")) else { return vec![] };
    s.kids_of("item")
        .map(|it| (it.kid_text("aucFeatureSet").to_lowercase(), it.kid("saDefectTypeClass2").map(|c| c.kids_of("item").count()).unwrap_or(0)))
        .collect()
}

/// Rule sets of feature set `si`, in recipe order. Rules, rows and items with bValid = 0 and rules without
/// lines are left out (the Toolkit's Type Details sheet does not list them).
pub fn rule_sets(d: &Doc, si: usize) -> Result<Vec<RuleSet>, String> {
    let set = d
        .root
        .kid("variant")
        .and_then(|v| v.kid("saDefectTypeFeatureSet2"))
        .and_then(|s| s.kids_of("item").nth(si))
        .ok_or_else(|| format!("recipe has no feature set #{}", si + 1))?;
    let Some(classes) = set.kid("saDefectTypeClass2") else { return Ok(vec![]) };
    let mut out = vec![];
    for t in classes.kids_of("item") {
        if !valid(t) {
            continue;
        }
        let name = t.kid_text("sasDefectTypeName");
        let Some(rules) = t.kid("saRules") else { continue };
        for r in rules.kids_of("item").filter(|r| valid(r)) {
            let mut lines = vec![];
            for row in r.kid("saDefectRuleRows").into_iter().flat_map(|x| x.kids_of("item")).filter(|x| valid(x)) {
                for it in row.kid("saDefectRuleItems").into_iter().flat_map(|x| x.kids_of("item")).filter(|x| valid(x)) {
                    let num = |k: &str| it.kid_text(k).parse::<f64>().map_err(|_| format!("type {name:?}: bad {k} {:?}", it.kid_text(k)));
                    let idx = it.kid_text("lFeatureValueIndex");
                    let idx: i64 = idx.parse().map_err(|_| format!("type {name:?}: feature number {idx:?} is not a number"))?;
                    let e = it.kid_text("eTest");
                    let test = Test::from_code(&e).ok_or_else(|| format!("type {name:?}: unknown test eTest = {e}"))?;
                    lines.push(Line { idx, test, lo: num("dLBound")? as f32, hi: num("dUBound")? as f32 });
                }
            }
            if !lines.is_empty() {
                out.push(RuleSet { serial: out.len() + 1, type_name: name.clone(), lines });
            }
        }
    }
    Ok(out)
}

/// Recipe numbers used by the rule sets, with the number of lines using each.
pub fn used_numbers(sets: &[RuleSet]) -> BTreeMap<i64, usize> {
    let mut m = BTreeMap::new();
    for s in sets {
        for l in &s.lines {
            *m.entry(l.idx).or_insert(0) += 1;
        }
    }
    m
}

/// Record fields below the offset: (recipe number, ISRA name, field names in a library side file).
/// Period defects keep the MySQL column names, defects imported from a Toolkit drop keep the .bin names.
pub const RECORD_FIELDS: &[(i64, &str, &[&str])] = &[
    (0, "Side", &["Side"]),
    (1, "Bank", &["Bank"]),
    (2, "Camera", &["Camera"]),
    (3, "Type", &["Type"]),
    (5, "Channel", &["Channel"]),
    (6, "Mechanical Pos. CD", &["MechanicalCenterCW", "Mechanical Pos. CD"]),
    (7, "Mechanical Pos. MD", &["MechanicalCenterDW", "Mechanical Pos. MD"]),
    (8, "Width", &["MechanicalBoundingBoxWidth", "Width"]),
    (9, "Length", &["MechanicalBoundingBoxLength", "Length"]),
    (10, "Area", &["MechanicalArea", "Area"]),
    (11, "Diagonal", &["MechanicalDiagonal", "Diagonal"]),
    (12, "Image Center CD", &["ImageCenterCW", "Image Center CD"]),
    (15, "Image Area", &["ImageArea", "Image Area"]),
    (16, "Image Diagonal", &["ImageDiagonal", "Image Diagonal"]),
    (17, "Material Pos.CD", &["MaterialCenterCW", "Material Pos. CD"]),
    (18, "Material Pos.MD", &["MaterialCenterDW", "Material Pos. MD"]),
];

pub fn record_field(idx: i64) -> Option<&'static (i64, &'static str, &'static [&'static str])> {
    RECORD_FIELDS.iter().find(|r| r.0 == idx)
}

/// One defect as the simulation sees it.
pub struct Defect<'a> {
    pub feats: &'a [f64],
    pub fields: &'a [(String, String)],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Val {
    Num(f64),
    /// empty cell: counts as 0
    Blank,
    /// not a number: the line fails
    Text,
    /// the library has no such value (no field / short feature block): counts as 0 like an empty cell,
    /// reported by the checks
    Missing,
}

pub fn value(idx: i64, offset: i64, d: &Defect) -> Val {
    if idx >= offset {
        return match d.feats.get((idx - offset) as usize) {
            Some(v) if v.is_finite() => Val::Num(*v),
            Some(_) => Val::Text,
            None => Val::Missing,
        };
    }
    let Some((_, _, keys)) = record_field(idx) else { return Val::Missing };
    for k in keys.iter() {
        if let Some((_, v)) = d.fields.iter().find(|f| f.0.eq_ignore_ascii_case(k)) {
            let v = v.trim();
            if v.is_empty() {
                return Val::Blank;
            }
            return match v.replace(',', ".").parse::<f64>() {
                Ok(x) if x.is_finite() => Val::Num(x),
                _ => Val::Text,
            };
        }
    }
    Val::Missing
}

const F32MAX: f64 = 3.4028234663852886e38;

fn line_ok(l: &Line, v: Val) -> bool {
    let f = match v {
        Val::Num(x) if x.abs() <= F32MAX => x as f32,
        Val::Num(_) | Val::Text => return false,
        Val::Blank | Val::Missing => 0.0,
    };
    l.test.eval(f, l.lo, l.hi)
}

pub fn set_matches(s: &RuleSet, offset: i64, d: &Defect) -> bool {
    s.lines.iter().all(|l| line_ok(l, value(l.idx, offset, d)))
}

/// Indices (into `sets`) of every matching rule set, in order; the first one gives the type.
pub fn matches(sets: &[RuleSet], offset: i64, d: &Defect) -> Vec<usize> {
    (0..sets.len()).filter(|&k| set_matches(&sets[k], offset, d)).collect()
}

/// "92:Stone" like column F of the simulator's Output sheet.
pub fn tag(s: &RuleSet) -> String {
    format!("{}:{}", s.serial, s.type_name)
}

// ------------------------------------------------------------------------------------------------ checks

pub fn norm(s: &str) -> String {
    let s: String = s.chars().map(|c| match c {
        '\u{b2}' => '2',
        // ² read through a wrong code page
        '\u{fffd}' => '2',
        '\u{b3}' => '3',
        c => c,
    }).collect();
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// Level 1 (every run, no extra file): what can be seen from the recipe and the library alone.
#[derive(Default, Debug)]
pub struct AutoCheck {
    /// feature set hex -> defects (library) and whether the recipe has that set
    pub sets: Vec<(String, usize, bool)>,
    /// feature count -> defects
    pub counts: BTreeMap<usize, usize>,
    /// recipe numbers that are neither a known record field nor inside the feature block
    pub unknown_numbers: Vec<(i64, usize)>,
    /// record fields used by the recipe: (number, name, defects that miss it)
    pub fields: Vec<(i64, &'static str, usize)>,
    /// fingerprint (feature set, count, offset) not yet verified by value (level 3)
    pub unverified: Vec<String>,
}

impl AutoCheck {
    /// Problems that make the result wrong (the run still shows them).
    pub fn errors(&self) -> Vec<String> {
        let mut v = vec![];
        for (fs, n, ok) in &self.sets {
            if !ok {
                v.push(format!("{n} defect(s) use feature set {fs}, which the recipe does not have"));
            }
        }
        for (i, n) in &self.unknown_numbers {
            v.push(format!("recipe number {i} ({n} line(s)) is outside the defects' values"));
        }
        for (i, nm, miss) in &self.fields {
            if *miss > 0 {
                v.push(format!("{miss} defect(s) have no {nm} (recipe number {i}); counted as 0"));
            }
        }
        v
    }
    pub fn warnings(&self) -> Vec<String> {
        let mut v = vec![];
        if self.counts.len() > 1 {
            let t: Vec<String> = self.counts.iter().map(|(c, n)| format!("{n} with {c}")).collect();
            v.push(format!("defects have different numbers of feature values: {}", t.join(", ")));
        }
        for f in &self.unverified {
            v.push(format!("feature layout {f} not verified by value yet (Check with Toolkit export…)"));
        }
        v
    }
}

pub fn fingerprint(fs_hex: &str, count: usize, offset: i64) -> String {
    format!("{fs_hex}/{count}/{offset}")
}

/// `defects`: (feature set hex, feature values, record fields). `recipe_sets`: hex of the recipe's feature sets.
pub fn auto_check(sets: &[RuleSet], recipe_sets: &[String], offset: i64, defects: &[(&str, &[f64], &[(String, String)])], verified: &BTreeSet<String>) -> AutoCheck {
    let mut c = AutoCheck::default();
    let mut by_fs: BTreeMap<String, usize> = BTreeMap::new();
    let mut prints: BTreeSet<String> = BTreeSet::new();
    for (fs, v, _) in defects {
        *by_fs.entry(fs.to_string()).or_default() += 1;
        *c.counts.entry(v.len()).or_default() += 1;
        prints.insert(fingerprint(fs, v.len(), offset));
    }
    c.sets = by_fs.into_iter().map(|(fs, n)| {
        let ok = recipe_sets.iter().any(|r| *r == fs);
        (fs, n, ok)
    }).collect();
    let max_feats = c.counts.keys().max().copied().unwrap_or(0) as i64;
    for (i, n) in used_numbers(sets) {
        if i >= offset {
            if i - offset >= max_feats {
                c.unknown_numbers.push((i, n));
            }
        } else if let Some((_, nm, _)) = record_field(i) {
            let miss = defects.iter().filter(|(_, f, fl)| value(i, offset, &Defect { feats: f, fields: fl }) == Val::Missing).count();
            c.fields.push((i, nm, miss));
        } else {
            c.unknown_numbers.push((i, n));
        }
    }
    c.unverified = prints.into_iter().filter(|p| !verified.contains(p)).collect();
    c
}

/// Parse a feature number list ("19 = Dist. Length BB" per line; tab ; , : also accepted).
pub fn parse_number_list(text: &str) -> BTreeMap<i64, String> {
    let mut m = BTreeMap::new();
    for line in text.lines() {
        let l = line.trim().trim_start_matches('\u{feff}');
        let Some(p) = l.find(|c: char| c == '=' || c == '\t' || c == ';' || c == ',' || c == ':') else { continue };
        if let Ok(n) = l[..p].trim().parse::<i64>() {
            let name = l[p + 1..].trim();
            if !name.is_empty() {
                m.insert(n, name.to_string());
            }
        }
    }
    m
}

/// Level 2: the plant's Toolkit number list against the names the app gives the feature block.
#[derive(Debug, Default)]
pub struct NumberingCheck {
    /// number - position found for most names
    pub offset: Option<i64>,
    /// names found in both lists
    pub compared: usize,
    /// of those, how many sit at number = position + offset
    pub agree: usize,
    /// names at another distance: (position, app name, number in the list)
    pub moved: Vec<(usize, String, i64)>,
    /// same slot, other label: (number, list name, app name)
    pub relabelled: Vec<(i64, String, String)>,
}

pub fn check_numbering(list: &BTreeMap<i64, String>, app_names: &[String]) -> NumberingCheck {
    let mut by_name: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    for (n, s) in list {
        by_name.entry(norm(s)).or_default().push(*n);
    }
    let mut pairs = vec![];
    let mut hist: BTreeMap<i64, usize> = BTreeMap::new();
    for (p, nm) in app_names.iter().enumerate() {
        if let Some(ns) = by_name.get(&norm(nm)) {
            if ns.len() == 1 {
                pairs.push((p, nm.clone(), ns[0]));
                *hist.entry(ns[0] - p as i64).or_default() += 1;
            }
        }
    }
    let mut c = NumberingCheck { compared: pairs.len(), ..Default::default() };
    c.offset = hist.iter().max_by_key(|(_, k)| **k).map(|(d, _)| *d);
    let Some(off) = c.offset else { return c };
    for (p, nm, n) in pairs {
        if n - p as i64 == off {
            c.agree += 1;
        } else {
            c.moved.push((p, nm, n));
        }
    }
    let moved: BTreeSet<usize> = c.moved.iter().map(|m| m.0).collect();
    for (p, nm) in app_names.iter().enumerate() {
        let n = p as i64 + off;
        if let Some(s) = list.get(&n) {
            if norm(s) != norm(nm) && !moved.contains(&p) {
                c.relabelled.push((n, s.clone(), nm.clone()));
            }
        }
    }
    c
}

/// Level 3: feature values of library defects against a Toolkit export of the same defects.
#[derive(Debug, Default)]
pub struct ValueCheck {
    pub defects_in_export: usize,
    pub matched: usize,
    /// per position: (position, app name, export column header if found, equal, compared)
    pub feats: Vec<(usize, String, Option<String>, usize, usize)>,
    /// for a differing position: the export column whose values match it on every matched defect
    pub found_in: BTreeMap<usize, String>,
}

impl ValueCheck {
    pub fn identical(&self) -> usize {
        self.feats.iter().filter(|f| f.2.is_some() && f.3 == f.4 && f.4 > 0).count()
    }
    pub fn differing(&self) -> Vec<&(usize, String, Option<String>, usize, usize)> {
        self.feats.iter().filter(|f| f.2.is_some() && f.3 < f.4).collect()
    }
    pub fn no_column(&self) -> Vec<&(usize, String, Option<String>, usize, usize)> {
        self.feats.iter().filter(|f| f.2.is_none()).collect()
    }
    pub fn ok(&self) -> bool {
        self.matched > 0 && self.differing().is_empty() && self.no_column().is_empty() && self.identical() > 0
    }
}

fn same(a: f64, cell: Option<&String>) -> bool {
    let b = match cell.map(|s| s.trim()) {
        None | Some("") => return a == 0.0 || a.is_nan(),
        Some(s) => match s.replace(',', ".").parse::<f64>() {
            Ok(b) => b,
            Err(_) => return false,
        },
    };
    a == b || (a - b).abs() <= 1e-9 * 1f64.max(a.abs()).max(b.abs())
}

/// `rows`: 1-based rows of the export sheet (row 1 = headers). `lib`: (defect UUID, feature values).
pub fn check_values(rows: &BTreeMap<u32, BTreeMap<u32, String>>, lib: &[(String, &[f64])], app_names: &[String]) -> ValueCheck {
    let mut c = ValueCheck::default();
    let Some(head) = rows.get(&1) else { return c };
    let mut col_of: BTreeMap<String, u32> = BTreeMap::new();
    for (k, h) in head {
        if !h.trim().is_empty() {
            col_of.entry(norm(h)).or_insert(*k);
        }
    }
    let Some(&ucol) = col_of.get("defect uuid") else { return c };
    let by_uuid: BTreeMap<String, &BTreeMap<u32, String>> = rows.iter().filter(|(r, _)| **r > 1).filter_map(|(_, v)| v.get(&ucol).map(|u| (u.trim().to_lowercase(), v))).filter(|(u, _)| !u.is_empty()).collect();
    c.defects_in_export = by_uuid.len();
    let mut seen = BTreeSet::new();
    let pairs: Vec<(&[f64], &BTreeMap<u32, String>)> = lib
        .iter()
        .filter_map(|(u, v)| {
            let u = u.trim().to_lowercase();
            if !seen.insert(u.clone()) {
                return None;
            }
            by_uuid.get(&u).map(|r| (*v, *r))
        })
        .collect();
    c.matched = pairs.len();
    let nf = pairs.iter().map(|p| p.0.len()).max().unwrap_or(0);
    for p in 0..nf {
        let name = app_names.get(p).cloned().unwrap_or_else(|| format!("Feature {p}"));
        let col = col_of.get(&norm(&name)).copied();
        let (mut eq, mut n) = (0, 0);
        if let Some(k) = col {
            for (v, r) in &pairs {
                if let Some(a) = v.get(p) {
                    n += 1;
                    if same(*a, r.get(&k)) {
                        eq += 1;
                    }
                }
            }
        }
        c.feats.push((p, name, col.and_then(|k| head.get(&k).cloned()), eq, n));
    }
    // where do the values of a differing position really sit?
    let sample: Vec<_> = pairs.iter().take(60).collect();
    let diff: Vec<usize> = c.feats.iter().filter(|f| f.2.is_none() || f.3 < f.4).map(|f| f.0).collect();
    for p in diff {
        for (k, h) in head {
            if sample.iter().all(|(v, r)| v.get(p).map(|a| same(*a, r.get(k))).unwrap_or(false)) && !sample.is_empty() {
                c.found_in.insert(p, h.clone());
                break;
            }
        }
    }
    c
}

/// End-to-end: a FS5D_Simulator result (Output sheet: C = UUID, F = simulated type "92:Stone") against the
/// simulated types here (UUID -> tag). Returns (compared, equal, differences (uuid, simulator, here)).
pub fn compare_result(rows: &BTreeMap<u32, BTreeMap<u32, String>>, mine: &BTreeMap<String, String>) -> (usize, usize, Vec<(String, String, String)>) {
    let (mut n, mut eq, mut diff) = (0, 0, vec![]);
    for (r, v) in rows {
        if *r < 3 {
            continue;
        }
        let Some(u) = v.get(&3).map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()) else { continue };
        let Some(m) = mine.get(&u) else { continue };
        let theirs = v.get(&6).cloned().unwrap_or_default();
        n += 1;
        if theirs.trim() == m.trim() {
            eq += 1;
        } else {
            diff.push((u, theirs, m.clone()));
        }
    }
    (n, eq, diff)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rs(lines: Vec<Line>) -> RuleSet {
        RuleSet { serial: 1, type_name: "T".into(), lines }
    }

    #[test]
    fn tests_like_the_simulator() {
        assert!(Test::Gt.eval(1.0, 0.5, 0.0) && !Test::Gt.eval(0.5, 0.5, 0.0));
        assert!(Test::Lt.eval(0.2, 0.0, 0.25) && !Test::Lt.eval(0.25, 0.0, 0.25));
        assert!(Test::In.eval(1.0, 1.0, 2.0) && Test::In.eval(2.0, 1.0, 2.0) && !Test::In.eval(2.1, 1.0, 2.0));
        assert!(Test::Out.eval(1.0, 1.0, 2.0) && Test::Out.eval(2.0, 1.0, 2.0) && !Test::Out.eval(1.5, 1.0, 2.0));
        assert!(Test::Ne.eval(3.0, 2.0, 0.0) && Test::Eq.eval(2.0, 2.0, 0.0));
    }

    #[test]
    fn values_and_fields() {
        let feats = [5.0, f64::NAN];
        let fields = vec![("Side".to_string(), "2097152".to_string()), ("MechanicalArea".to_string(), "".to_string())];
        let d = Defect { feats: &feats, fields: &fields };
        assert_eq!(value(19, 19, &d), Val::Num(5.0));
        assert_eq!(value(20, 19, &d), Val::Text);
        assert_eq!(value(21, 19, &d), Val::Missing);
        assert_eq!(value(0, 19, &d), Val::Num(2097152.0));
        assert_eq!(value(10, 19, &d), Val::Blank);
        assert_eq!(value(1, 19, &d), Val::Missing);
        // blank and missing count as 0, text fails
        assert!(set_matches(&rs(vec![Line { idx: 10, test: Test::Eq, lo: 0.0, hi: 0.0 }]), 19, &d));
        assert!(!set_matches(&rs(vec![Line { idx: 20, test: Test::Ne, lo: 1.0, hi: 0.0 }]), 19, &d));
        // float32 compare: 0.1 (f64) as f32 == 0.1f32
        let f2 = [0.1];
        let d2 = Defect { feats: &f2, fields: &[] };
        assert!(set_matches(&rs(vec![Line { idx: 19, test: Test::Eq, lo: 0.1f32, hi: 0.0 }]), 19, &d2));
    }

    #[test]
    fn numbering() {
        let list = parse_number_list("0 = Side\r\n19 = A\r\n20 = B\r\n21 = User_Feature_1\r\n22 = D\r\n");
        let app = vec!["A".to_string(), "B".to_string(), "Nice name (UF1)".to_string(), "D".to_string()];
        let c = check_numbering(&list, &app);
        assert_eq!(c.offset, Some(19));
        assert_eq!((c.compared, c.agree), (3, 3));
        assert_eq!(c.relabelled, vec![(21, "User_Feature_1".to_string(), "Nice name (UF1)".to_string())]);
        // one inserted feature in the plant's list shifts everything after it
        let list2 = parse_number_list("19 = A\n20 = X\n21 = B\n22 = User_Feature_1\n23 = D\n24 = E\n");
        let app2 = vec!["A".to_string(), "B".to_string(), "U".to_string(), "D".to_string(), "E".to_string()];
        let c2 = check_numbering(&list2, &app2);
        assert_eq!(c2.offset, Some(20));
        assert_eq!(c2.moved.len(), 1);
    }

    #[test]
    fn values_against_export() {
        let mut rows = BTreeMap::new();
        let row = |v: &[&str]| v.iter().enumerate().map(|(k, s)| (k as u32 + 1, s.to_string())).collect::<BTreeMap<u32, String>>();
        rows.insert(1, row(&["Defect UUID", "A", "B"]));
        rows.insert(2, row(&["u1", "1.5", "7"]));
        rows.insert(3, row(&["u2", "2.5", "8"]));
        let (a, b) = (vec![1.5, 8.0], vec![2.5, 7.0]);
        // position 1 named "B" holds swapped values on purpose
        let lib = vec![("U1".to_string(), &a[..]), ("u2".to_string(), &b[..])];
        let c = check_values(&rows, &lib, &["A".to_string(), "B".to_string()]);
        assert_eq!(c.matched, 2);
        assert_eq!(c.identical(), 1);
        assert_eq!(c.differing().len(), 1);
        assert!(!c.ok());
    }
}
