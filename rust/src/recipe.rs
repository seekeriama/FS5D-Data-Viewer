//! ISRA type-classification recipe (.xml): a small element tree, written back the way the ISRA Toolkit
//! writes it (one element per line, CRLF, prolog kept), plus the rule and class elements a decision tree adds.

use crate::dtree::RuleItem;

#[derive(Clone, Debug, PartialEq)]
pub struct El {
    pub tag: String,
    pub attrs: Vec<(String, String)>,
    pub kids: Vec<El>,
    pub text: String,
}

impl El {
    pub fn new(tag: &str) -> El {
        El { tag: tag.into(), attrs: vec![], kids: vec![], text: String::new() }
    }
    pub fn leaf(tag: &str, text: &str) -> El {
        El { text: text.into(), ..El::new(tag) }
    }
    pub fn attr(mut self, k: &str, v: &str) -> El {
        self.set_attr(k, v);
        self
    }
    pub fn with(mut self, kids: Vec<El>) -> El {
        self.kids = kids;
        self
    }
    pub fn get_attr(&self, k: &str) -> Option<&str> {
        self.attrs.iter().find(|a| a.0 == k).map(|a| a.1.as_str())
    }
    pub fn set_attr(&mut self, k: &str, v: &str) {
        match self.attrs.iter_mut().find(|a| a.0 == k) {
            Some(a) => a.1 = v.into(),
            None => self.attrs.push((k.into(), v.into())),
        }
    }
    pub fn kid(&self, t: &str) -> Option<&El> {
        self.kids.iter().find(|c| c.tag == t)
    }
    pub fn kid_mut(&mut self, t: &str) -> Option<&mut El> {
        self.kids.iter_mut().find(|c| c.tag == t)
    }
    pub fn kids_of<'a>(&'a self, t: &'a str) -> impl Iterator<Item = &'a El> + 'a {
        self.kids.iter().filter(move |c| c.tag == t)
    }
    /// Text of an element (all text below it, like DOM textContent).
    pub fn text_content(&self) -> String {
        if self.kids.is_empty() {
            self.text.clone()
        } else {
            let mut s = self.text.clone();
            for k in &self.kids {
                s += &k.text_content();
            }
            s
        }
    }
    pub fn kid_text(&self, t: &str) -> String {
        self.kid(t).map(|e| e.text_content().trim().to_string()).unwrap_or_default()
    }
}

pub struct Doc {
    pub root: El,
    pub prolog: String,
}

fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(p) = rest.find('&') {
        out += &rest[..p];
        rest = &rest[p..];
        let Some(e) = rest.find(';') else {
            out += rest;
            return out;
        };
        let ent = &rest[1..e];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if ent.starts_with("#x") || ent.starts_with("#X") => u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32),
            _ if ent.starts_with('#') => ent[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

struct P<'a> {
    s: &'a str,
    i: usize,
}

impl<'a> P<'a> {
    fn err<T>(&self, m: &str) -> Result<T, String> {
        let line = self.s[..self.i.min(self.s.len())].matches('\n').count() + 1;
        Err(format!("not valid XML ({m}, line {line})"))
    }
    fn rest(&self) -> &'a str {
        &self.s[self.i..]
    }
    /// Skip comments, processing instructions and doctype.
    fn skip_misc(&mut self) -> Result<(), String> {
        loop {
            let r = self.rest();
            let t = r.trim_start();
            self.i += r.len() - t.len();
            if t.starts_with("<!--") {
                match t.find("-->") {
                    Some(e) => self.i += e + 3,
                    None => return self.err("comment not closed"),
                }
            } else if t.starts_with("<?") {
                match t.find("?>") {
                    Some(e) => self.i += e + 2,
                    None => return self.err("<? not closed"),
                }
            } else if t.starts_with("<!DOCTYPE") || t.starts_with("<!doctype") {
                match t.find('>') {
                    Some(e) => self.i += e + 1,
                    None => return self.err("doctype not closed"),
                }
            } else {
                return Ok(());
            }
        }
    }
    fn name(&mut self) -> &'a str {
        let r = self.rest();
        let n = r.find(|c: char| c.is_whitespace() || c == '>' || c == '/' || c == '=').unwrap_or(r.len());
        self.i += n;
        &r[..n]
    }
    fn ws(&mut self) {
        let r = self.rest();
        self.i += r.len() - r.trim_start().len();
    }
    fn element(&mut self) -> Result<El, String> {
        if !self.rest().starts_with('<') {
            return self.err("expected an element");
        }
        self.i += 1;
        let tag = self.name().to_string();
        if tag.is_empty() {
            return self.err("empty tag name");
        }
        let mut el = El::new(&tag);
        loop {
            self.ws();
            let r = self.rest();
            if r.starts_with("/>") {
                self.i += 2;
                return Ok(el);
            }
            if r.starts_with('>') {
                self.i += 1;
                break;
            }
            let k = self.name().to_string();
            if k.is_empty() {
                return self.err("bad attribute");
            }
            self.ws();
            if !self.rest().starts_with('=') {
                return self.err("attribute without value");
            }
            self.i += 1;
            self.ws();
            let q = self.rest().chars().next();
            let Some(q @ ('"' | '\'')) = q else { return self.err("attribute value not quoted") };
            self.i += 1;
            let Some(e) = self.rest().find(q) else { return self.err("attribute value not closed") };
            let v = unescape(&self.rest()[..e]);
            self.i += e + 1;
            el.attrs.push((k, v));
        }
        // content
        loop {
            let r = self.rest();
            let Some(p) = r.find('<') else { return self.err(&format!("<{tag}> not closed")) };
            if p > 0 {
                el.text += &unescape(&r[..p]);
                self.i += p;
            }
            let r = self.rest();
            if r.starts_with("</") {
                self.i += 2;
                let n = self.name();
                if n != tag {
                    return self.err(&format!("</{n}> closes <{tag}>"));
                }
                self.ws();
                if !self.rest().starts_with('>') {
                    return self.err("bad end tag");
                }
                self.i += 1;
                return Ok(el);
            } else if r.starts_with("<!--") {
                match r.find("-->") {
                    Some(e) => self.i += e + 3,
                    None => return self.err("comment not closed"),
                }
            } else if r.starts_with("<![CDATA[") {
                match r.find("]]>") {
                    Some(e) => {
                        el.text += &r[9..e];
                        self.i += e + 3;
                    }
                    None => return self.err("CDATA not closed"),
                }
            } else if r.starts_with("<?") {
                match r.find("?>") {
                    Some(e) => self.i += e + 2,
                    None => return self.err("<? not closed"),
                }
            } else {
                let k = self.element()?;
                el.kids.push(k);
            }
        }
    }
}

/// Parse a recipe. Line ends are read as \n, like an XML parser does.
pub fn parse(text: &str) -> Result<Doc, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let norm = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut p = P { s: &norm, i: 0 };
    p.skip_misc()?;
    let root = p.element()?;
    p.skip_misc()?;
    if !p.rest().trim().is_empty() {
        return p.err("text after the root element");
    }
    // the prolog as written in the file (before the root tag)
    let at = text.find(&format!("<{}", root.tag)).unwrap_or(0);
    let prolog = if at > 0 { text[..at].to_string() } else { "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\" ?>\n".to_string() };
    let prolog = prolog.replace("\r\n", "\n").replace('\n', "\r\n");
    Ok(Doc { root, prolog })
}

fn esc_t(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Write the recipe like the ISRA software: each element on its own line, CRLF.
pub fn serialize(d: &Doc) -> String {
    let mut out: Vec<String> = vec![];
    fn w(el: &El, out: &mut Vec<String>) {
        let mut a = String::new();
        for (k, v) in &el.attrs {
            a += &format!(" {}=\"{}\"", k, esc_t(v).replace('"', "&quot;"));
        }
        if el.kids.is_empty() {
            out.push(format!("<{}{}>{}</{}>", el.tag, a, esc_t(&el.text), el.tag));
            return;
        }
        out.push(format!("<{}{}>", el.tag, a));
        for c in &el.kids {
            w(c, out);
        }
        out.push(format!("</{}>", el.tag));
    }
    w(&d.root, &mut out);
    d.prolog.clone() + &out.join("\r\n") + "\r\n"
}

/// JavaScript Number.toFixed(6): ties round away from zero.
pub fn to_fixed6(v: f64) -> String {
    let s = format!("{:.6}", v);
    let long = format!("{:.40}", v.abs());
    if let Some(d) = long.find('.') {
        let tail = &long[d + 7..];
        if tail.starts_with('5') && tail[1..].bytes().all(|b| b == b'0') {
            let up = (v.abs() * 1e6).floor() + 1.0;
            let s = format!("{:.6}", up / 1e6);
            return if v < 0.0 { format!("-{s}") } else { s };
        }
    }
    if s == "-0.000000" {
        return "-0.000000".into();
    }
    s
}

/// One defect type block (class) of the recipe.
#[derive(Clone, Debug)]
pub struct Block {
    pub prio: usize,
    pub name: String,
    pub rules: usize,
    pub symbol: Option<i64>,
}

/// Path to the feature set used: variant > saDefectTypeFeatureSet2 > item whose aucFeatureSet = fs_hex (else the first).
pub fn set_index(d: &Doc, fs_hex: Option<&str>) -> Option<usize> {
    let sets: Vec<&El> = d.root.kid("variant")?.kid("saDefectTypeFeatureSet2")?.kids_of("item").collect();
    if sets.is_empty() {
        return None;
    }
    Some(fs_hex.and_then(|w| sets.iter().position(|x| x.kid_text("aucFeatureSet").to_lowercase() == w)).unwrap_or(0))
}

fn set_el(d: &mut Doc, si: usize) -> Option<&mut El> {
    d.root.kid_mut("variant")?.kid_mut("saDefectTypeFeatureSet2")?.kids.iter_mut().filter(|c| c.tag == "item").nth(si)
}

fn set_ref(d: &Doc, si: usize) -> Option<&El> {
    d.root.kid("variant")?.kid("saDefectTypeFeatureSet2")?.kids_of("item").nth(si)
}

pub fn blocks(d: &Doc, si: usize) -> Vec<Block> {
    let Some(s) = set_ref(d, si) else { return vec![] };
    let Some(c) = s.kid("saDefectTypeClass2") else { return vec![] };
    c.kids_of("item")
        .enumerate()
        .map(|(i, el)| Block {
            prio: i + 1,
            name: el.kid_text("sasDefectTypeName"),
            rules: el.kid("saRules").map(|r| r.kids_of("item").count()).unwrap_or(0),
            symbol: el.kid("lSymbol").and_then(|e| e.text_content().trim().parse().ok()),
        })
        .collect()
}

/// A decision tree rule (one leaf): vtDefectRule with one row per condition.
pub fn rule_el(rule: &[RuleItem], fnum: &dyn Fn(usize) -> Option<i64>, cmt: &str) -> El {
    let rows: Vec<El> = rule
        .iter()
        .map(|c| {
            let fv = fnum(c.k).map(|v| v.to_string()).unwrap_or_else(|| "null".into());
            El::new("item").attr("type_name", "vtDefectRuleRow").with(vec![
                El::leaf("bValid", "1"),
                El::new("saDefectRuleItems").attr("size", "1").with(vec![El::new("item").attr("type_name", "vtDefectRuleItem").with(vec![
                    El::leaf("bValid", "1"),
                    El::leaf("lFeatureValueIndex", &fv),
                    El::leaf("sasQuickteachClassName", &format!(";{cmt}")),
                    El::leaf("eTest", c.e),
                    El::leaf("dLBound", &to_fixed6(c.lo)),
                    El::leaf("dUBound", &to_fixed6(c.hi)),
                ])]),
            ])
        })
        .collect();
    El::new("item").attr("type_name", "vtDefectRule").with(vec![
        El::leaf("bValid", "1"),
        El::leaf("lPriority", "0"),
        El::leaf("Mode", "0"),
        El::new("saDefectRuleRows").attr("size", &rule.len().to_string()).with(rows),
    ])
}

/// Defect type id from the name, like the Toolkit: lower case, no spaces, 16 chars as hex, made unique.
pub fn class_id(name: &str, used: &[String]) -> String {
    let s: String = name.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    // JS works on UTF-16 units: every unit outside printable ASCII becomes "_"
    let units: Vec<u16> = s.encode_utf16().collect();
    let mut hex: String = units.iter().take(16).map(|&u| if (0x20..=0x7e).contains(&u) { format!("{:02x}", u) } else { "5f".into() }).collect();
    while hex.len() < 32 {
        hex.push('0');
    }
    let mut n = 0;
    while used.iter().any(|u| u == &hex) {
        n += 1;
        hex = format!("{}{:04x}", &hex[..28], n);
    }
    hex
}

pub fn new_class_el(name: &str, sym: i64, rel: bool, used: &[String]) -> El {
    El::new("item").attr("type_name", "vtDefectTypeClass2").with(vec![
        El::leaf("bValid", "1"),
        El::leaf("sasDefectTypeName", name),
        El::leaf("aucDefectTypeId", &class_id(name, used)).attr("size", "16"),
        El::leaf("lSymbol", &sym.to_string()),
        El::leaf("bRelevant4Quality", if rel { "1" } else { "0" }),
        El::leaf("bUseQuickteach", "0"),
        El::leaf("aucExternalDefectId", "00000000000000000000000000000000").attr("size", "16"),
        El::new("saRules").attr("size", "0"),
    ])
}

pub enum Target {
    Block(usize),
    New { name: String, prio: usize, sym: i64, rel: bool },
}

/// Put rules into a block (prio from 1) or a new class. Returns (block name, priority, rules now).
pub fn apply(d: &mut Doc, si: usize, tgt: &Target, replace: bool, rules: Vec<El>) -> Result<(String, usize, usize), String> {
    let s = set_el(d, si).ok_or("the recipe has no defect type feature set")?;
    let cont = s.kid_mut("saDefectTypeClass2").ok_or("the feature set has no saDefectTypeClass2")?;
    let idx: Vec<usize> = cont.kids.iter().enumerate().filter(|(_, c)| c.tag == "item").map(|(i, _)| i).collect();
    let (pos, prio) = match tgt {
        Target::Block(p) => (*idx.get(p - 1).ok_or("no such block")?, *p),
        Target::New { name, prio, sym, rel } => {
            let used: Vec<String> = cont.kids_of("item").map(|e| e.kid_text("aucDefectTypeId").to_lowercase()).collect();
            let el = new_class_el(name, *sym, *rel, &used);
            let at = idx.get(prio - 1).copied().unwrap_or(cont.kids.len());
            cont.kids.insert(at, el);
            if cont.get_attr("size").is_some() {
                cont.set_attr("size", &(idx.len() + 1).to_string());
            }
            (at, *prio)
        }
    };
    let b = &mut cont.kids[pos];
    let name = b.kid_text("sasDefectTypeName");
    if b.kid("saRules").is_none() {
        b.kids.push(El::new("saRules").attr("size", "0"));
    }
    let sr = b.kid_mut("saRules").unwrap();
    if replace {
        sr.kids.retain(|c| c.tag != "item");
    }
    sr.kids.extend(rules);
    sr.text.clear();
    let total = sr.kids.iter().filter(|c| c.tag == "item").count();
    sr.set_attr("size", &total.to_string());
    Ok((name, prio, total))
}

// ---------- .xlsx (stored zip, like the Toolkit) ----------

#[derive(Clone)]
pub enum Cell {
    S(String),
    N(f64),
}

pub struct Sheet {
    pub name: String,
    pub head: Vec<String>,
    pub rows: Vec<Vec<Cell>>,
}

fn crc32(d: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in d {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

pub fn zip(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = vec![];
    let mut cen = vec![];
    for (name, data) in files {
        let crc = crc32(data);
        let off = out.len() as u32;
        let n = name.as_bytes();
        let mut lh = vec![0u8; 30];
        lh[0..4].copy_from_slice(&0x04034b50u32.to_le_bytes());
        lh[4..6].copy_from_slice(&20u16.to_le_bytes());
        lh[6..8].copy_from_slice(&0x0800u16.to_le_bytes());
        lh[12..14].copy_from_slice(&0x21u16.to_le_bytes());
        lh[14..18].copy_from_slice(&crc.to_le_bytes());
        lh[18..22].copy_from_slice(&(data.len() as u32).to_le_bytes());
        lh[22..26].copy_from_slice(&(data.len() as u32).to_le_bytes());
        lh[26..28].copy_from_slice(&(n.len() as u16).to_le_bytes());
        out.extend(lh);
        out.extend(n);
        out.extend(data);
        let mut ch = vec![0u8; 46];
        ch[0..4].copy_from_slice(&0x02014b50u32.to_le_bytes());
        ch[4..6].copy_from_slice(&20u16.to_le_bytes());
        ch[6..8].copy_from_slice(&20u16.to_le_bytes());
        ch[8..10].copy_from_slice(&0x0800u16.to_le_bytes());
        ch[14..16].copy_from_slice(&0x21u16.to_le_bytes());
        ch[16..20].copy_from_slice(&crc.to_le_bytes());
        ch[20..24].copy_from_slice(&(data.len() as u32).to_le_bytes());
        ch[24..28].copy_from_slice(&(data.len() as u32).to_le_bytes());
        ch[28..30].copy_from_slice(&(n.len() as u16).to_le_bytes());
        ch[42..46].copy_from_slice(&off.to_le_bytes());
        cen.extend(ch);
        cen.extend(n);
    }
    let cd_off = out.len() as u32;
    let cd_len = cen.len() as u32;
    out.extend(cen);
    let mut end = vec![0u8; 22];
    end[0..4].copy_from_slice(&0x06054b50u32.to_le_bytes());
    end[8..10].copy_from_slice(&(files.len() as u16).to_le_bytes());
    end[10..12].copy_from_slice(&(files.len() as u16).to_le_bytes());
    end[12..16].copy_from_slice(&cd_len.to_le_bytes());
    end[16..20].copy_from_slice(&cd_off.to_le_bytes());
    out.extend(end);
    out
}

fn col_name(i: usize) -> String {
    let mut s = String::new();
    let mut i = i + 1;
    while i > 0 {
        let m = (i - 1) % 26;
        s.insert(0, (b'A' + m as u8) as char);
        i = (i - 1) / 26;
    }
    s
}

fn xml_esc(s: &str) -> String {
    esc_t(s).replace('"', "&quot;").chars().filter(|&c| !matches!(c as u32, 0..=8 | 11 | 12 | 14..=31)).collect()
}

pub fn xlsx(sheets: &[Sheet]) -> Vec<u8> {
    const X: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
    let names: Vec<String> = sheets.iter().map(|s| xml_esc(&s.name.replace(['\\', '/', '?', '*', '[', ']', ':'], " ").chars().take(31).collect::<String>())).collect();
    let mut built = vec![];
    let mut dn = String::new();
    for (k, t) in sheets.iter().enumerate() {
        let cols: Vec<String> = (0..t.head.len().max(1)).map(col_name).collect();
        let last = cols.last().unwrap().clone();
        let mut o = format!("{X}<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetViews><sheetView workbookViewId=\"0\"><pane xSplit=\"1\" ySplit=\"1\" topLeftCell=\"B2\" activePane=\"bottomRight\" state=\"frozen\"/></sheetView></sheetViews><cols><col min=\"1\" max=\"1\" width=\"30\" customWidth=\"1\"/></cols><sheetData>");
        o += "<row r=\"1\">";
        for (i, h) in t.head.iter().enumerate() {
            if !h.is_empty() {
                o += &format!("<c r=\"{}1\" s=\"1\" t=\"inlineStr\"><is><t>{}</t></is></c>", cols[i], xml_esc(h));
            }
        }
        o += "</row>";
        for (ri, r) in t.rows.iter().enumerate() {
            let rn = ri + 2;
            o += &format!("<row r=\"{rn}\">");
            for (i, v) in r.iter().enumerate() {
                let c = cols.get(i).cloned().unwrap_or_else(|| col_name(i));
                match v {
                    Cell::N(x) if x.is_finite() => o += &format!("<c r=\"{c}{rn}\"><v>{x}</v></c>"),
                    Cell::N(_) => {}
                    Cell::S(s) if s.is_empty() => {}
                    Cell::S(s) => o += &format!("<c r=\"{c}{rn}\" t=\"inlineStr\"><is><t>{}</t></is></c>", xml_esc(s)),
                }
            }
            o += "</row>";
        }
        o += "</sheetData>";
        if !t.rows.is_empty() {
            o += &format!("<autoFilter ref=\"A1:{last}{}\"/>", t.rows.len() + 1);
            dn += &format!("<definedName name=\"_xlnm._FilterDatabase\" localSheetId=\"{k}\" hidden=\"1\">'{}'!$A$1:${last}${}</definedName>", names[k].replace('\'', "''"), t.rows.len() + 1);
        }
        o += "</worksheet>";
        built.push(o);
    }
    let ov: String = (0..sheets.len()).map(|k| format!("<Override PartName=\"/xl/worksheets/sheet{}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>", k + 1)).collect();
    let sh: String = names.iter().enumerate().map(|(k, n)| format!("<sheet name=\"{n}\" sheetId=\"{}\" r:id=\"rId{}\"/>", k + 1, k + 1)).collect();
    let rels: String = (0..sheets.len()).map(|k| format!("<Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{}.xml\"/>", k + 1, k + 1)).collect();
    let mut files: Vec<(String, Vec<u8>)> = vec![
        ("[Content_Types].xml".into(), format!("{X}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>{ov}<Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/></Types>").into_bytes()),
        ("_rels/.rels".into(), format!("{X}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>").into_bytes()),
        ("xl/workbook.xml".into(), format!("{X}<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets>{sh}</sheets>{}</workbook>", if dn.is_empty() { String::new() } else { format!("<definedNames>{dn}</definedNames>") }).into_bytes()),
        ("xl/_rels/workbook.xml.rels".into(), format!("{X}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{rels}<Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/></Relationships>", sheets.len() + 1).into_bytes()),
        ("xl/styles.xml".into(), format!("{X}<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><fonts count=\"2\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font><font><b/><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts><fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills><borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs><cellXfs count=\"2\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/><xf numFmtId=\"0\" fontId=\"1\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyFont=\"1\"/></cellXfs><cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles></styleSheet>").into_bytes()),
    ];
    for (k, b) in built.into_iter().enumerate() {
        files.push((format!("xl/worksheets/sheet{}.xml", k + 1), b.into_bytes()));
    }
    zip(&files)
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\" ?>\r\n<vtRecipe type_name=\"x\">\r\n<variant>\r\n<saDefectTypeFeatureSet2 size=\"1\">\r\n<item>\r\n<aucFeatureSet size=\"16\">00AB</aucFeatureSet>\r\n<saDefectTypeClass2 size=\"2\">\r\n<item type_name=\"vtDefectTypeClass2\">\r\n<sasDefectTypeName>Bubble</sasDefectTypeName>\r\n<lSymbol>3</lSymbol>\r\n<saRules size=\"0\"></saRules>\r\n</item>\r\n<item type_name=\"vtDefectTypeClass2\">\r\n<sasDefectTypeName>A &amp; B</sasDefectTypeName>\r\n<lSymbol>7</lSymbol>\r\n<saRules size=\"0\"></saRules>\r\n</item>\r\n</saDefectTypeClass2>\r\n</item>\r\n</saDefectTypeFeatureSet2>\r\n</variant>\r\n</vtRecipe>\r\n";

    #[test]
    fn round_trip_and_apply() {
        let mut d = parse(R).unwrap();
        assert_eq!(serialize(&d), R);
        assert_eq!(set_index(&d, Some("00ab")), Some(0));
        let b = blocks(&d, 0);
        assert_eq!(b.len(), 2);
        assert_eq!(b[1].name, "A & B");
        assert_eq!(b[1].symbol, Some(7));
        let rule = vec![RuleItem { k: 3, e: "4", lo: 1.5, hi: 2.25 }];
        let el = rule_el(&rule, &|k| Some(k as i64 + 519), "dt");
        let r = apply(&mut d, 0, &Target::Block(1), false, vec![el.clone()]).unwrap();
        assert_eq!(r, ("Bubble".into(), 1, 1));
        let r = apply(&mut d, 0, &Target::New { name: "Big Void".into(), prio: 2, sym: 8, rel: true }, false, vec![el]).unwrap();
        assert_eq!(r, ("Big Void".into(), 2, 1));
        let b = blocks(&d, 0);
        assert_eq!(b.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), vec!["Bubble", "Big Void", "A & B"]);
        let s = serialize(&d);
        assert!(s.contains("<saDefectTypeClass2 size=\"3\">\r\n"));
        assert!(s.contains("<lFeatureValueIndex>522</lFeatureValueIndex>\r\n<sasQuickteachClassName>;dt</sasQuickteachClassName>\r\n<eTest>4</eTest>\r\n<dLBound>1.500000</dLBound>\r\n<dUBound>2.250000</dUBound>"));
        assert!(s.contains("<aucDefectTypeId size=\"16\">626967766f6964000000000000000000</aucDefectTypeId>"));
        assert!(s.contains("<saRules size=\"0\"></saRules>") == false || s.matches("<saRules size=\"0\"></saRules>").count() == 1);
        let d2 = parse(&s).unwrap();
        assert_eq!(serialize(&d2), s);
    }

    #[test]
    fn fixed_and_ids() {
        assert_eq!(to_fixed6(0.0078125), "0.007813");
        assert_eq!(to_fixed6(-0.0078125), "-0.007813");
        assert_eq!(to_fixed6(2.5), "2.500000");
        assert_eq!(to_fixed6(0.0), "0.000000");
        assert_eq!(class_id("Void", &[]), "766f6964000000000000000000000000");
        let u = vec!["766f6964000000000000000000000000".to_string()];
        assert_eq!(class_id("VOID", &u), "766f6964000000000000000000000001");
        // non-ASCII class name ("Bọt" = Vietnamese for "Bubble")
        assert_eq!(class_id("Bọt", &[]), "625f7400000000000000000000000000");
        let z = xlsx(&[Sheet { name: "A".into(), head: vec!["x".into()], rows: vec![vec![Cell::N(1.0)]] }]);
        assert_eq!(&z[0..4], b"PK\x03\x04");
    }

    /// RECIPE_RT=<file.xml> cargo test recipe: an ISRA-written file must come back byte for byte.
    #[test]
    fn real_file_round_trip() {
        let Ok(p) = std::env::var("RECIPE_RT") else { return };
        for f in p.split(';') {
            let t = String::from_utf8_lossy(&std::fs::read(f).unwrap()).to_string();
            let d = parse(&t).unwrap();
            let s = serialize(&d);
            if s != t {
                let i = s.bytes().zip(t.bytes()).position(|(a, b)| a != b).unwrap_or(s.len().min(t.len()));
                panic!("{f}: differs at {i}: {:?} vs {:?}", &s[i.saturating_sub(40)..(i + 40).min(s.len())], &t[i.saturating_sub(40)..(i + 40).min(t.len())]);
            }
        }
    }
}
