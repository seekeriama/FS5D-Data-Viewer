//! Read-only reader for worksheets of `.xlsx` files (written by the ISRA Toolkit, Excel, openpyxl).
//!
//! Every cell is returned as text: shared and inline strings as they are, numbers exactly as
//! written in the file (`266303060395`, `0.11861245803804599`). The sheet XML (can be 60 MB) is
//! walked once with a small tag scanner, no DOM is built.

use std::collections::BTreeMap;
use std::path::Path;

/// One worksheet: rows keyed by 1-based row number; each row is cells keyed by 1-based column number, as text.
pub struct SheetData {
    pub name: String,
    pub rows: BTreeMap<u32, BTreeMap<u32, String>>,
}

// ---------------------------------------------------------------- tag scanner

enum Ev<'a> {
    /// local tag name, raw attribute text, self-closing
    Open(&'a [u8], &'a [u8], bool),
    Close(&'a [u8]),
    Text(&'a [u8]),
}

struct Xml<'a> {
    b: &'a [u8],
    p: usize,
}

fn find(b: &[u8], from: usize, pat: &[u8]) -> Option<usize> {
    if from >= b.len() {
        return None;
    }
    let first = pat[0];
    let mut i = from;
    while let Some(k) = b[i..].iter().position(|&c| c == first) {
        let s = i + k;
        if b[s..].starts_with(pat) {
            return Some(s);
        }
        i = s + 1;
    }
    None
}

/// Tag name without namespace prefix.
fn local(name: &[u8]) -> &[u8] {
    match name.iter().rposition(|&c| c == b':') {
        Some(i) => &name[i + 1..],
        None => name,
    }
}

impl<'a> Xml<'a> {
    fn new(b: &'a [u8]) -> Xml<'a> {
        Xml { b, p: 0 }
    }

    fn next(&mut self) -> Option<Ev<'a>> {
        let b = self.b;
        loop {
            if self.p >= b.len() {
                return None;
            }
            if b[self.p] != b'<' {
                let end = b[self.p..].iter().position(|&c| c == b'<').map(|k| self.p + k).unwrap_or(b.len());
                let t = &b[self.p..end];
                self.p = end;
                return Some(Ev::Text(t));
            }
            let rest = &b[self.p..];
            if rest.starts_with(b"<!--") {
                self.p = find(b, self.p + 4, b"-->").map(|k| k + 3).unwrap_or(b.len());
                continue;
            }
            if rest.starts_with(b"<![CDATA[") {
                let s = self.p + 9;
                let e = find(b, s, b"]]>").unwrap_or(b.len());
                self.p = (e + 3).min(b.len());
                return Some(Ev::Text(&b[s..e]));
            }
            if rest.starts_with(b"<?") || rest.starts_with(b"<!") {
                self.p = b[self.p..].iter().position(|&c| c == b'>').map(|k| self.p + k + 1).unwrap_or(b.len());
                continue;
            }
            // find the closing '>' outside attribute quotes
            let s = self.p + 1;
            let mut q = 0u8;
            let mut e = b.len();
            for (i, &c) in b[s..].iter().enumerate() {
                if q != 0 {
                    if c == q {
                        q = 0;
                    }
                } else if c == b'"' || c == b'\'' {
                    q = c;
                } else if c == b'>' {
                    e = s + i;
                    break;
                }
            }
            self.p = (e + 1).min(b.len());
            let inner = &b[s..e];
            if inner.first() == Some(&b'/') {
                let n = &inner[1..];
                let n = &n[..n.iter().position(|c| c.is_ascii_whitespace()).unwrap_or(n.len())];
                return Some(Ev::Close(local(n)));
            }
            let (inner, selfclose) = match inner.last() {
                Some(b'/') => (&inner[..inner.len() - 1], true),
                _ => (inner, false),
            };
            let ne = inner.iter().position(|c| c.is_ascii_whitespace()).unwrap_or(inner.len());
            return Some(Ev::Open(local(&inner[..ne]), &inner[ne..], selfclose));
        }
    }
}

/// Value of attribute `key` (exact name, e.g. `r` or `r:id`) in raw attribute text.
fn attr(a: &[u8], key: &str) -> Option<String> {
    let mut i = 0;
    while i < a.len() {
        while i < a.len() && a[i].is_ascii_whitespace() {
            i += 1;
        }
        let ks = i;
        while i < a.len() && a[i] != b'=' && !a[i].is_ascii_whitespace() {
            i += 1;
        }
        let k = &a[ks..i];
        while i < a.len() && (a[i].is_ascii_whitespace() || a[i] == b'=') {
            i += 1;
        }
        if i >= a.len() {
            return None;
        }
        let q = a[i];
        if q != b'"' && q != b'\'' {
            return None;
        }
        let vs = i + 1;
        let ve = a[vs..].iter().position(|&c| c == q).map(|k| vs + k)?;
        if k == key.as_bytes() {
            let mut s = String::new();
            decode(&a[vs..ve], &mut s);
            return Some(s);
        }
        i = ve + 1;
    }
    None
}

/// Append `t` to `out`, resolving XML entities (named and numeric).
fn decode(t: &[u8], out: &mut String) {
    if !t.contains(&b'&') {
        out.push_str(&String::from_utf8_lossy(t));
        return;
    }
    let mut i = 0;
    while i < t.len() {
        match t[i..].iter().position(|&c| c == b'&') {
            None => {
                out.push_str(&String::from_utf8_lossy(&t[i..]));
                break;
            }
            Some(k) => {
                out.push_str(&String::from_utf8_lossy(&t[i..i + k]));
                i += k;
                let semi = t[i..].iter().take(12).position(|&c| c == b';');
                let ent = semi.map(|s| &t[i + 1..i + s]);
                let ch = ent.and_then(|e| match e {
                    b"amp" => Some('&'),
                    b"lt" => Some('<'),
                    b"gt" => Some('>'),
                    b"quot" => Some('"'),
                    b"apos" => Some('\''),
                    [b'#', b'x' | b'X', h @ ..] => std::str::from_utf8(h).ok().and_then(|s| u32::from_str_radix(s, 16).ok()).and_then(char::from_u32),
                    [b'#', d @ ..] => std::str::from_utf8(d).ok().and_then(|s| s.parse::<u32>().ok()).and_then(char::from_u32),
                    _ => None,
                });
                match (ch, semi) {
                    (Some(c), Some(s)) => {
                        out.push(c);
                        i += s + 1;
                    }
                    _ => {
                        out.push('&');
                        i += 1;
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------- workbook parts

fn read_part(path: &Path, pack: &crate::pack::Pack, inner: &str) -> Result<Vec<u8>, String> {
    pack.read(inner).map_err(|e| if e.starts_with(&path.display().to_string()) { e } else { format!("{}: {}", path.display(), e) })
}

/// (sheet name, relationship id) in workbook order.
fn workbook_sheets(xml: &[u8]) -> Vec<(String, String)> {
    let mut v = vec![];
    let mut x = Xml::new(xml);
    while let Some(ev) = x.next() {
        if let Ev::Open(b"sheet", a, _) = ev {
            let name = attr(a, "name").unwrap_or_default();
            let id = attr(a, "r:id").or_else(|| attr(a, "id")).unwrap_or_default();
            v.push((name, id));
        }
    }
    v
}

/// Relationship Id -> part path inside the zip (no leading slash).
fn rels(xml: &[u8]) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    let mut x = Xml::new(xml);
    while let Some(ev) = x.next() {
        if let Ev::Open(b"Relationship", a, _) = ev {
            if let (Some(id), Some(t)) = (attr(a, "Id"), attr(a, "Target")) {
                let t = t.replace('\\', "/");
                let full = match t.strip_prefix('/') {
                    Some(abs) => abs.to_string(),
                    None => format!("xl/{}", t),
                };
                m.insert(id, full);
            }
        }
    }
    m
}

fn shared_strings(xml: &[u8]) -> Vec<String> {
    let mut v = vec![];
    let mut x = Xml::new(xml);
    let (mut in_si, mut in_t, mut in_ph) = (false, false, false);
    let mut cur = String::new();
    while let Some(ev) = x.next() {
        match ev {
            Ev::Open(b"si", _, sc) => {
                cur.clear();
                if sc {
                    v.push(String::new());
                } else {
                    in_si = true;
                }
            }
            Ev::Open(b"rPh", _, sc) => in_ph = !sc,
            Ev::Open(b"t", _, sc) => in_t = in_si && !sc,
            Ev::Close(b"t") => in_t = false,
            Ev::Close(b"rPh") => in_ph = false,
            Ev::Close(b"si") => {
                in_si = false;
                in_ph = false;
                v.push(std::mem::take(&mut cur));
            }
            Ev::Text(t) if in_t && !in_ph => decode(t, &mut cur),
            _ => {}
        }
    }
    v
}

/// "B12" -> 2 (column number of a cell reference).
fn ref_col(r: &str) -> u32 {
    let mut n = 0u32;
    for c in r.bytes() {
        if c.is_ascii_alphabetic() {
            n = n.saturating_mul(26).saturating_add((c.to_ascii_uppercase() - b'A') as u32 + 1);
        } else {
            break;
        }
    }
    n
}

fn parse_sheet(xml: &[u8], sst: &[String]) -> BTreeMap<u32, BTreeMap<u32, String>> {
    let mut rows: BTreeMap<u32, BTreeMap<u32, String>> = BTreeMap::new();
    let mut x = Xml::new(xml);
    let mut row_no = 0u32;
    let mut col_no = 0u32;
    let mut in_c = false;
    let (mut in_v, mut in_is, mut in_t, mut in_ph) = (false, false, false, false);
    let mut ty = String::new();
    let mut v = String::new();
    let mut is = String::new();
    while let Some(ev) = x.next() {
        match ev {
            Ev::Open(b"row", a, _) => {
                row_no = attr(a, "r").and_then(|s| s.trim().parse().ok()).unwrap_or(row_no + 1);
                col_no = 0;
            }
            Ev::Open(b"c", a, sc) => {
                col_no = match attr(a, "r") {
                    Some(r) if ref_col(&r) > 0 => ref_col(&r),
                    _ => col_no + 1,
                };
                if !sc {
                    in_c = true;
                    ty = attr(a, "t").unwrap_or_default();
                    v.clear();
                    is.clear();
                }
            }
            Ev::Open(b"v", _, sc) => in_v = in_c && !sc,
            Ev::Open(b"is", _, sc) => in_is = in_c && !sc,
            Ev::Open(b"rPh", _, sc) => in_ph = !sc,
            Ev::Open(b"t", _, sc) => in_t = in_is && !sc,
            Ev::Close(b"v") => in_v = false,
            Ev::Close(b"t") => in_t = false,
            Ev::Close(b"rPh") => in_ph = false,
            Ev::Close(b"is") => in_is = false,
            Ev::Close(b"c") => {
                if in_c {
                    in_c = false;
                    let val = match ty.as_str() {
                        "s" => v.trim().parse::<usize>().ok().and_then(|i| sst.get(i)).cloned().unwrap_or_default(),
                        "inlineStr" => std::mem::take(&mut is),
                        _ => std::mem::take(&mut v),
                    };
                    if !val.is_empty() && row_no > 0 {
                        rows.entry(row_no).or_default().insert(col_no, val);
                    }
                }
            }
            Ev::Text(t) => {
                if in_v {
                    decode(t, &mut v);
                } else if in_t && !in_ph {
                    decode(t, &mut is);
                }
            }
            _ => {}
        }
    }
    rows
}

// ---------------------------------------------------------------- public API

/// Names of the worksheets in workbook order.
pub fn sheet_names(path: &Path) -> Result<Vec<String>, String> {
    let pack = crate::pack::open(path)?;
    let wb = read_part(path, &pack, "xl/workbook.xml")?;
    Ok(workbook_sheets(&wb).into_iter().map(|(n, _)| n).collect())
}

/// Read one worksheet by name (case-insensitive) or, if `name` is None, the first sheet.
pub fn read_sheet(path: &Path, name: Option<&str>) -> Result<SheetData, String> {
    let pack = crate::pack::open(path)?;
    let wb = read_part(path, &pack, "xl/workbook.xml")?;
    let sheets = workbook_sheets(&wb);
    let (sname, rid) = match name {
        None => sheets.first().cloned().ok_or_else(|| format!("{}: workbook has no sheets", path.display()))?,
        Some(n) => {
            let l = n.to_lowercase();
            sheets.iter().find(|(s, _)| s.to_lowercase() == l).cloned().ok_or_else(|| format!("{}: no sheet named '{}'", path.display(), n))?
        }
    };
    let rel = rels(&read_part(path, &pack, "xl/_rels/workbook.xml.rels")?);
    let part = rel.get(&rid).ok_or_else(|| format!("{}: sheet '{}' has no relationship {}", path.display(), sname, rid))?;
    let sst = match pack.entry("xl/sharedStrings.xml") {
        Some(_) => shared_strings(&read_part(path, &pack, "xl/sharedStrings.xml")?),
        None => vec![],
    };
    let xml = read_part(path, &pack, part)?;
    Ok(SheetData { name: sname, rows: parse_sheet(&xml, &sst) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recipe::{xlsx, zip, Cell, Sheet};

    fn tmp(tag: &str, data: &[u8]) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("fs5d_xlsx_read_{}_{}", tag, std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("t.xlsx");
        std::fs::write(&p, data).unwrap();
        p
    }

    #[test]
    fn written_by_recipe() {
        let a = Sheet { name: "Output".into(), head: vec!["Name".into(), "Value".into(), "Num".into()], rows: vec![vec![Cell::S("A & <B>".into()), Cell::S("x".into()), Cell::N(0.25)], vec![Cell::S("n".into()), Cell::S(String::new()), Cell::N(266303060395.0)]] };
        let b = Sheet { name: "Drop".into(), head: vec!["H".into()], rows: vec![] };
        let p = tmp("a", &xlsx(&[a, b]));
        assert_eq!(sheet_names(&p).unwrap(), vec!["Output", "Drop"]);
        let s = read_sheet(&p, Some("output")).unwrap();
        assert_eq!(s.name, "Output");
        assert_eq!(s.rows[&1][&1], "Name");
        assert_eq!(s.rows[&2][&1], "A & <B>");
        assert_eq!(s.rows[&2][&3], "0.25");
        assert_eq!(s.rows[&3][&3], "266303060395");
        assert!(s.rows[&3].get(&2).is_none());
        assert_eq!(read_sheet(&p, None).unwrap().name, "Output");
        assert_eq!(read_sheet(&p, Some("DROP")).unwrap().rows[&1][&1], "H");
        assert!(read_sheet(&p, Some("nope")).is_err());
        std::fs::remove_dir_all(p.parent().unwrap()).ok();
    }

    #[test]
    fn shared_strings_and_missing_refs() {
        let ns = "xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"";
        let files: Vec<(String, Vec<u8>)> = vec![
            ("xl/workbook.xml".into(), format!("<workbook {ns}><sheets><sheet name=\"S&amp;1\" sheetId=\"1\" r:id=\"rId7\"/></sheets></workbook>").into_bytes()),
            ("xl/_rels/workbook.xml.rels".into(), b"<Relationships><Relationship Id=\"rId7\" Type=\"x\" Target=\"/xl/worksheets/sheet1.xml\"/></Relationships>".to_vec()),
            ("xl/sharedStrings.xml".into(), format!("<sst {ns}><si><t>plain</t></si><si><r><t>ri</t></r><r><rPr/><t xml:space=\"preserve\">ch &#65;&#x42;</t></r><rPh sb=\"0\"><t>PHON</t></rPh></si></sst>").into_bytes()),
            ("xl/worksheets/sheet1.xml".into(), format!("<worksheet {ns}><sheetData><row r=\"2\"><c r=\"B2\" t=\"s\"><v>1</v></c><c t=\"s\"><v>0</v></c><c r=\"E2\" t=\"b\"><v>1</v></c><c r=\"F2\" t=\"str\"><f>1+1</f><v>2</v></c></row><row><c t=\"inlineStr\"><is><t>in</t></is></c><c/><c><v>1.5</v></c></row></sheetData></worksheet>").into_bytes()),
        ];
        let p = tmp("b", &zip(&files));
        assert_eq!(sheet_names(&p).unwrap(), vec!["S&1"]);
        let s = read_sheet(&p, None).unwrap();
        assert_eq!(s.rows[&2][&2], "rich AB");
        assert_eq!(s.rows[&2][&3], "plain");
        assert_eq!(s.rows[&2][&5], "1");
        assert_eq!(s.rows[&2][&6], "2");
        assert_eq!(s.rows[&3][&1], "in");
        assert_eq!(s.rows[&3][&3], "1.5");
        std::fs::remove_dir_all(p.parent().unwrap()).ok();
    }
}
