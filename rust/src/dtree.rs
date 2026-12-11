//! Decision tree (CART grown by G², ranked by LogWorth, like JMP Partition): a port of the ISRA Toolkit's
//! Decision Tree so the same data gives the same tree.

/// One split condition on the path to a node: feature k, value < t (left) or value > t (right).
/// Both are strict, like the FS5D scanner's Less than / Greater than tests; no row is ever equal to t
/// (see `nice_cut`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cond {
    pub k: usize,
    /// true = right branch (value > t)
    pub gt: bool,
    pub t: f64,
}

#[derive(Clone, Debug)]
pub struct Cand {
    pub k: usize,
    pub g: f64,
    pub lo: f64,
    pub hi: f64,
    pub lw: f64,
    pub t: f64,
}

#[derive(Clone, Debug)]
pub struct Split {
    pub k: usize,
    pub t: f64,
    pub g: f64,
    pub lw: f64,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub id: usize,
    pub idx: Vec<u32>,
    pub counts: Vec<usize>,
    pub parent: Option<usize>,
    pub depth: usize,
    pub cond: Option<Cond>,
    pub split: Option<Split>,
    pub kids: Option<[usize; 2]>,
    pub dead: bool,
    best: Option<Option<Cand>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Opt {
    pub min: usize,
    pub depth: usize,
    pub lw: f64,
}

impl Default for Opt {
    fn default() -> Self {
        Opt { min: 5, depth: 8, lw: 2.0 }
    }
}

pub struct Tree {
    pub n: usize,
    pub nf: usize,
    /// column-major: X[k*n + i]
    x: Vec<f64>,
    pub y: Vec<usize>,
    pub classes: Vec<String>,
    pub names: Vec<String>,
    pub use_: Vec<usize>,
    sorted: Vec<Option<Vec<u32>>>,
    pub nodes: Vec<Node>,
    pub opt: Opt,
}

pub struct Stats {
    /// cm[actual][predicted]
    pub cm: Vec<Vec<usize>>,
    pub acc: f64,
    pub r2: f64,
    pub leaves: usize,
}

fn xlogx(c: f64, n: f64) -> f64 {
    if c > 0.0 {
        c * (c / n).ln()
    } else {
        0.0
    }
}

fn ln_gamma(z: f64) -> f64 {
    const C: [f64; 9] = [
        0.99999999999980993,
        676.5203681218851,
        -1259.1392167224028,
        771.32342877765313,
        -176.61502916214059,
        12.507343278686905,
        -0.13857109526572012,
        9.9843695780195716e-6,
        1.5056327351493116e-7,
    ];
    if z < 0.5 {
        return (std::f64::consts::PI / (std::f64::consts::PI * z).sin()).ln() - ln_gamma(1.0 - z);
    }
    let z = z - 1.0;
    let mut x = C[0];
    for (i, c) in C.iter().enumerate().skip(1) {
        x += c / (z + i as f64);
    }
    let t = z + 7.0 + 0.5;
    0.5 * (2.0 * std::f64::consts::PI).ln() + (z + 0.5) * t.ln() - t + x.ln()
}

/// ln of the regularized upper incomplete gamma Q(a, x).
fn ln_q(a: f64, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    let lpre = -x + a * x.ln() - ln_gamma(a);
    if x < a + 1.0 {
        let mut s = 1.0 / a;
        let mut t = 1.0 / a;
        for n in 1..500 {
            t *= x / (a + n as f64);
            s += t;
            if t < s * 1e-15 {
                break;
            }
        }
        let p = lpre.exp() * s;
        return (1.0 - p).max(1e-300).ln();
    }
    let mut b = x + 1.0 - a;
    let mut c = 1.0 / 1e-300;
    let mut d = 1.0 / b;
    let mut h = d;
    for i in 1..500 {
        let an = -(i as f64) * (i as f64 - a);
        b += 2.0;
        d = an * d + b;
        if d.abs() < 1e-300 {
            d = 1e-300;
        }
        c = b + an / c;
        if c.abs() < 1e-300 {
            c = 1e-300;
        }
        d = 1.0 / d;
        let del = d * c;
        h *= del;
        if (del - 1.0).abs() < 1e-15 {
            break;
        }
    }
    lpre + h.ln()
}

/// LogWorth = -log10(p) of a chi-square value with df degrees of freedom.
pub fn log_worth(g2: f64, df: f64) -> f64 {
    if df < 1.0 || g2 <= 0.0 {
        0.0
    } else {
        -ln_q(df / 2.0, g2 / 2.0) / std::f64::consts::LN_10
    }
}

/// Most decimals the 5D scanner recipe accepts in a rule bound.
pub const DECIMALS: i32 = 3;

/// A round cut value between lo and hi (exclusive) with at most DECIMALS decimals; None if there is none.
/// A cut strictly between two neighbouring values, also after rounding to f32 (the scanner compares
/// Singles), so no row equals the cut: left = value < cut, right = value > cut, as on the FS5D.
fn cut_ok(r: f64, lo: f64, hi: f64) -> bool {
    r > lo && r < hi && (r as f32) > (lo as f32) && (r as f32) < (hi as f32)
}

pub fn nice_cut(lo: f64, hi: f64) -> Option<f64> {
    for d in 0..=DECIMALS {
        let m = 10f64.powi(d);
        let r = ((lo + hi) / 2.0 * m).round() / m;
        if cut_ok(r, lo, hi) {
            return Some(r);
        }
        let r = (lo * m + 1e-9).ceil() / m;
        if cut_ok(r, lo, hi) {
            return Some(r);
        }
    }
    None
}

impl Tree {
    /// rows: (target class, feature values). Features named in `excl` are left out, constant ones too.
    pub fn build(rows: &[(String, Vec<f64>)], names: Vec<String>, excl: &[String], opt: Opt) -> Option<Tree> {
        if rows.len() < 2 {
            return None;
        }
        // the most common number of features
        let mut cnt: Vec<(usize, usize)> = vec![];
        for (_, f) in rows {
            match cnt.iter_mut().find(|c| c.0 == f.len()) {
                Some(c) => c.1 += 1,
                None => cnt.push((f.len(), 1)),
            }
        }
        cnt.sort_by(|a, b| b.1.cmp(&a.1));
        let nf = cnt[0].0;
        let rows: Vec<&(String, Vec<f64>)> = rows.iter().filter(|r| r.1.len() == nf).collect();
        let n = rows.len();
        let mut cc: Vec<(String, usize)> = vec![];
        for (l, _) in &rows {
            match cc.iter_mut().find(|c| &c.0 == l) {
                Some(c) => c.1 += 1,
                None => cc.push((l.clone(), 1)),
            }
        }
        cc.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())).then_with(|| a.0.cmp(&b.0)));
        let classes: Vec<String> = cc.into_iter().map(|c| c.0).collect();
        let y: Vec<usize> = rows.iter().map(|r| classes.iter().position(|c| c == &r.0).unwrap()).collect();
        let mut x = vec![0.0; nf * n];
        for (i, r) in rows.iter().enumerate() {
            for k in 0..nf {
                let v = r.1[k];
                x[k * n + i] = if v.is_finite() { v } else { 0.0 };
            }
        }
        let names: Vec<String> = if names.len() == nf { names } else { (0..nf).map(|k| format!("Feature {}", k + 1)).collect() };
        let mut use_ = vec![];
        for k in 0..nf {
            if excl.iter().any(|e| e == &names[k]) {
                continue;
            }
            let col = &x[k * n..(k + 1) * n];
            let mn = col.iter().cloned().fold(f64::INFINITY, f64::min);
            let mx = col.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
            if mx > mn {
                use_.push(k);
            }
        }
        let mut t = Tree { n, nf, x, y, classes, names, use_, sorted: vec![None; nf], nodes: vec![], opt };
        let idx: Vec<u32> = (0..n as u32).collect();
        t.node(idx, None, 0, None);
        Some(t)
    }

    fn node(&mut self, idx: Vec<u32>, parent: Option<usize>, depth: usize, cond: Option<Cond>) -> usize {
        let mut counts = vec![0; self.classes.len()];
        for &i in &idx {
            counts[self.y[i as usize]] += 1;
        }
        let id = self.nodes.len();
        self.nodes.push(Node { id, idx, counts, parent, depth, cond, split: None, kids: None, dead: false, best: None });
        id
    }

    pub fn x(&self, k: usize, i: usize) -> f64 {
        self.x[k * self.n + i]
    }

    fn order(&mut self, k: usize) -> &Vec<u32> {
        if self.sorted[k].is_none() {
            let n = self.n;
            let col = &self.x[k * n..(k + 1) * n];
            let mut o: Vec<u32> = (0..n as u32).collect();
            o.sort_by(|&a, &b| col[a as usize].partial_cmp(&col[b as usize]).unwrap_or(std::cmp::Ordering::Equal));
            self.sorted[k] = Some(o);
        }
        self.sorted[k].as_ref().unwrap()
    }

    /// Best split of every feature for a node, best first (limit 0 = all).
    pub fn candidates(&mut self, nd: usize, limit: usize) -> Vec<Cand> {
        let n = self.n;
        let kk = self.classes.len();
        let tot = self.nodes[nd].counts.clone();
        let big_n = self.nodes[nd].idx.len();
        let min = self.opt.min.max(1);
        if big_n < 2 * min || tot.iter().filter(|&&c| c > 0).count() < 2 {
            return vec![];
        }
        let mut mark = vec![false; n];
        for &i in &self.nodes[nd].idx {
            mark[i as usize] = true;
        }
        let nf_ = big_n as f64;
        let par: f64 = tot.iter().map(|&c| xlogx(c as f64, nf_)).sum();
        let df = (tot.iter().filter(|&&c| c > 0).count() - 1) as f64;
        let mut out: Vec<Cand> = vec![];
        let use_ = self.use_.clone();
        let mut l = vec![0f64; kk];
        for k in use_ {
            let ord = self.order(k).clone();
            let col = &self.x[k * n..(k + 1) * n];
            l.iter_mut().for_each(|v| *v = 0.0);
            let mut nl = 0usize;
            let mut pv = f64::NAN;
            let mut best: Option<Cand> = None;
            for &i in &ord {
                let i = i as usize;
                if !mark[i] {
                    continue;
                }
                let v = col[i];
                if nl >= min && big_n - nl >= min && v != pv && nice_cut(pv, v).is_some() {
                    let nr = (big_n - nl) as f64;
                    let mut s = 0.0;
                    for c in 0..kk {
                        s += xlogx(l[c], nl as f64) + xlogx(tot[c] as f64 - l[c], nr);
                    }
                    let g = 2.0 * (s - par);
                    if best.as_ref().map(|b| g > b.g).unwrap_or(true) {
                        best = Some(Cand { k, g, lo: pv, hi: v, lw: 0.0, t: 0.0 });
                    }
                }
                l[self.y[i]] += 1.0;
                nl += 1;
                pv = v;
            }
            if let Some(b) = best {
                if b.g > 1e-9 {
                    out.push(b);
                }
            }
        }
        out.sort_by(|a, b| b.g.partial_cmp(&a.g).unwrap_or(std::cmp::Ordering::Equal));
        if limit > 0 {
            out.truncate(limit);
        }
        for c in out.iter_mut() {
            c.lw = log_worth(c.g, df);
            c.t = nice_cut(c.lo, c.hi).unwrap();
        }
        out
    }

    fn best(&mut self, nd: usize) -> Option<Cand> {
        if self.nodes[nd].best.is_none() {
            let c = self.candidates(nd, 1).into_iter().next();
            self.nodes[nd].best = Some(c);
        }
        self.nodes[nd].best.clone().unwrap()
    }

    /// Forget cached best splits (options changed).
    pub fn reset_best(&mut self) {
        for nd in self.nodes.iter_mut() {
            nd.best = None;
        }
    }

    /// Leaves, left first.
    pub fn leaves(&self) -> Vec<usize> {
        let mut out = vec![];
        fn walk(t: &Tree, nd: usize, out: &mut Vec<usize>) {
            match t.nodes[nd].kids {
                Some([a, b]) => {
                    walk(t, a, out);
                    walk(t, b, out);
                }
                None => out.push(nd),
            }
        }
        walk(self, 0, &mut out);
        out
    }

    pub fn split(&mut self, nd: usize, c: &Cand) {
        let mut lx = vec![];
        let mut rx = vec![];
        for &i in &self.nodes[nd].idx {
            // never equal to c.t (see nice_cut), so the right side is value > c.t
            if self.x(c.k, i as usize) < c.t {
                lx.push(i);
            } else {
                rx.push(i);
            }
        }
        let depth = self.nodes[nd].depth;
        self.nodes[nd].split = Some(Split { k: c.k, t: c.t, g: c.g, lw: c.lw });
        let a = self.node(lx, Some(nd), depth + 1, Some(Cond { k: c.k, gt: false, t: c.t }));
        let b = self.node(rx, Some(nd), depth + 1, Some(Cond { k: c.k, gt: true, t: c.t }));
        self.nodes[nd].kids = Some([a, b]);
    }

    /// Split the leaf with the highest LogWorth that meets the limits. Returns the node split.
    pub fn split_best(&mut self) -> Option<usize> {
        let mut best: Option<(usize, Cand)> = None;
        for lf in self.leaves() {
            if self.nodes[lf].depth >= self.opt.depth {
                continue;
            }
            if let Some(c) = self.best(lf) {
                if c.lw >= self.opt.lw {
                    let better = match &best {
                        None => true,
                        Some((_, b)) => c.lw > b.lw || (c.lw == b.lw && c.g > b.g),
                    };
                    if better {
                        best = Some((lf, c));
                    }
                }
            }
        }
        let (nd, c) = best?;
        self.split(nd, &c);
        Some(nd)
    }

    pub fn prune(&mut self, nd: usize) {
        fn rm(t: &mut Tree, x: usize) {
            if let Some([a, b]) = t.nodes[x].kids {
                rm(t, a);
                rm(t, b);
                t.nodes[a].dead = true;
                t.nodes[b].dead = true;
            }
        }
        rm(self, nd);
        let n = &mut self.nodes[nd];
        n.kids = None;
        n.split = None;
        n.best = None;
    }

    /// Remove the split with the lowest LogWorth whose children are both leaves.
    pub fn prune_worst(&mut self) -> Option<usize> {
        let mut c: Vec<usize> = self
            .nodes
            .iter()
            .filter(|x| {
                !x.dead && x.kids.map(|[a, b]| self.nodes[a].kids.is_none() && self.nodes[b].kids.is_none()).unwrap_or(false)
            })
            .map(|x| x.id)
            .collect();
        c.sort_by(|&a, &b| self.nodes[a].split.as_ref().unwrap().lw.partial_cmp(&self.nodes[b].split.as_ref().unwrap().lw).unwrap_or(std::cmp::Ordering::Equal));
        let nd = *c.first()?;
        self.prune(nd);
        Some(nd)
    }

    pub fn predict(&self, nd: usize) -> usize {
        let c = &self.nodes[nd].counts;
        let mx = c.iter().copied().max().unwrap_or(0);
        c.iter().position(|&v| v == mx).unwrap_or(0)
    }

    pub fn path(&self, nd: usize) -> Vec<Cond> {
        let mut p = vec![];
        let mut x = nd;
        while let Some(par) = self.nodes[x].parent {
            p.insert(0, self.nodes[x].cond.unwrap());
            x = par;
        }
        p
    }

    pub fn stats(&self) -> Stats {
        let k = self.classes.len();
        let mut cm = vec![vec![0usize; k]; k];
        let nn = self.n as f64;
        let g2r: f64 = self.nodes[0].counts.iter().map(|&c| -2.0 * xlogx(c as f64, nn)).sum();
        let mut g2l = 0.0;
        let leaves = self.leaves();
        for &lf in &leaves {
            let p = self.predict(lf);
            let m = self.nodes[lf].idx.len() as f64;
            for (j, &c) in self.nodes[lf].counts.iter().enumerate() {
                cm[j][p] += c;
                g2l += -2.0 * xlogx(c as f64, m);
            }
        }
        let ok: usize = (0..k).map(|j| cm[j][j]).sum();
        Stats { cm, acc: ok as f64 / nn, r2: if g2r > 0.0 { 1.0 - g2l / g2r } else { 1.0 }, leaves: leaves.len() }
    }
}

/// One rule item of a leaf: feature k, test "2" Greater than (value > lo) or "-2" Less than (value < hi).
/// `recipe::rule_el` can also write "4" In Range (lo <= value <= hi), but leaf rules do not use it.
#[derive(Clone, Debug, PartialEq)]
pub struct RuleItem {
    pub k: usize,
    pub e: &'static str,
    pub lo: f64,
    pub hi: f64,
}

/// The path of a leaf as recipe rule items: per feature one lower and/or one upper strict bound. A feature
/// bounded on both sides gives two items ("2" and "-2"), not In Range, because In Range includes its limits.
pub fn leaf_rule(t: &Tree, lf: usize) -> Vec<RuleItem> {
    let mut m: Vec<(usize, Option<f64>, Option<f64>)> = vec![];
    for c in t.path(lf) {
        let pos = match m.iter().position(|e| e.0 == c.k) {
            Some(p) => p,
            None => {
                m.push((c.k, None, None));
                m.len() - 1
            }
        };
        let e = &mut m[pos];
        if c.gt {
            e.1 = Some(e.1.map(|v| v.max(c.t)).unwrap_or(c.t));
        } else {
            e.2 = Some(e.2.map(|v| v.min(c.t)).unwrap_or(c.t));
        }
    }
    let mut out = vec![];
    for (k, lo, hi) in m {
        if let Some(lo) = lo {
            out.push(RuleItem { k, e: "2", lo, hi: 0.0 });
        }
        if let Some(hi) = hi {
            out.push(RuleItem { k, e: "-2", lo: 0.0, hi });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grows_like_the_toolkit() {
        // two classes separated by feature 1 at 5; feature 0 is noise, feature 2 constant
        let mut rows = vec![];
        for i in 0..40 {
            let a = i < 20;
            rows.push((if a { "A".to_string() } else { "B".to_string() }, vec![(i * 7 % 11) as f64, if a { 1.0 + i as f64 * 0.1 } else { 8.0 + i as f64 * 0.1 }, 3.0]));
        }
        let names = vec!["f0".into(), "f1".into(), "f2".into()];
        let mut t = Tree::build(&rows, names, &[], Opt::default()).unwrap();
        assert_eq!(t.use_, vec![0, 1]);
        let c = t.candidates(0, 0);
        assert_eq!(c[0].k, 1);
        assert!(c[0].t > 2.9 && c[0].t < 10.0);
        assert!(c[0].lw > 2.0);
        assert_eq!(t.split_best(), Some(0));
        let s = t.stats();
        assert_eq!(s.acc, 1.0);
        assert_eq!(s.leaves, 2);
        assert_eq!(t.split_best(), None); // pure leaves
        let r = leaf_rule(&t, t.leaves()[1]);
        assert_eq!(r[0].e, "2");
        assert_eq!(t.prune_worst(), Some(0));
        assert_eq!(t.leaves().len(), 1);
    }

    #[test]
    fn logworth_and_cut() {
        // chi-square 3.841 with 1 df -> p = 0.05 -> LogWorth 1.301
        assert!((log_worth(3.841459, 1.0) - 1.30103).abs() < 1e-3);
        assert!((log_worth(20.0, 3.0) - 3.770).abs() < 0.01);
        assert_eq!(nice_cut(1.234, 1.9), Some(1.6));
        assert_eq!(nice_cut(2.0, 3.0), Some(2.5));
        assert_eq!(nice_cut(0.12341, 0.12349), None); // no 3-decimal cut in between
        assert_eq!(nice_cut(0.1231, 0.1239), None);
        assert_eq!(nice_cut(0.1231, 0.1241), Some(0.124));
        // 0.123 rounds to the same f32 as a neighbour stored as an f32 -> not a strict cut on the scanner
        assert_eq!(nice_cut(0.123f32 as f64, 0.1231), None);
    }

    #[test]
    fn leaf_rule_is_strict() {
        // class "a" has f0 in (2, 4), class "b" outside: the "a" leaf is bounded on both sides of f0
        let mut rows = vec![];
        for i in 0..60 {
            let v = i as f64 * 0.1;
            rows.push((if v > 2.0 && v < 4.0 { "a" } else { "b" }.to_string(), vec![v, 1.0 + (i % 2) as f64]));
        }
        let mut t = Tree::build(&rows, vec!["f0".into(), "f1".into()], &[], Opt::default()).unwrap();
        while t.split_best().is_some() {}
        let a = t.classes.iter().position(|c| c == "a").unwrap();
        let lf = t.leaves().into_iter().find(|&l| t.predict(l) == a).unwrap();
        let r = leaf_rule(&t, lf);
        assert!(r.iter().all(|c| c.e == "2" || c.e == "-2"), "{r:?}");
        let lo = r.iter().find(|c| c.k == 0 && c.e == "2").unwrap().lo;
        let hi = r.iter().find(|c| c.k == 0 && c.e == "-2").unwrap().hi;
        // every row of the leaf passes the strict tests, no row sits on a bound
        for &i in &t.nodes[lf].idx {
            let v = rows[i as usize].1[0];
            assert!(v > lo && v < hi);
        }
    }

    /// Compare with the ISRA Toolkit's JavaScript on the same data: DTREE_CMP=<cmp.json> cargo test dtree
    #[test]
    fn matches_toolkit_js() {
        let Ok(p) = std::env::var("DTREE_CMP") else { return };
        let j: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
        let rows: Vec<(String, Vec<f64>)> = j["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| (r[0].as_str().unwrap().to_string(), r[1].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect()))
            .collect();
        let excl: Vec<String> = j["excl"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
        let mut t = Tree::build(&rows, vec![], &excl, Opt::default()).unwrap();
        let cls: Vec<String> = j["classes"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
        assert_eq!(t.classes, cls);
        let c0 = t.candidates(0, 0);
        let jc = j["c0"].as_array().unwrap();
        assert_eq!(c0.len(), jc.len());
        for (a, b) in c0.iter().zip(jc) {
            assert_eq!(a.k as u64, b[0].as_u64().unwrap());
            assert_eq!(a.t, b[1].as_f64().unwrap());
            assert!((a.lw - b[3].as_f64().unwrap()).abs() < 1e-6);
        }
        let mut n = 0;
        while n < 200 && t.split_best().is_some() {
            n += 1;
        }
        let sp: Vec<(usize, usize, f64)> = t.nodes.iter().filter(|x| !x.dead && x.split.is_some()).map(|x| (x.id, x.split.as_ref().unwrap().k, x.split.as_ref().unwrap().t)).collect();
        let js: Vec<(usize, usize, f64)> = j["splits"].as_array().unwrap().iter().map(|s| (s[0].as_u64().unwrap() as usize, s[1].as_u64().unwrap() as usize, s[2].as_f64().unwrap())).collect();
        assert_eq!(sp, js);
        t.prune_worst();
        t.prune_worst();
        let lv: Vec<(usize, Vec<usize>)> = t.leaves().into_iter().map(|l| (l, t.nodes[l].counts.clone())).collect();
        let jl: Vec<(usize, Vec<usize>)> = j["leaves"].as_array().unwrap().iter().map(|l| (l[0].as_u64().unwrap() as usize, l[1].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as usize).collect())).collect();
        assert_eq!(lv, jl);
        let st = t.stats();
        assert!((st.acc - j["acc"].as_f64().unwrap()).abs() < 1e-12);
        assert!((st.r2 - j["r2"].as_f64().unwrap()).abs() < 1e-9);
    }
}
