//! Inspected glass area for defect density (defects per N m²). Pure std, no UI.
//!
//! Length of ribbon in a time range comes from a time -> DW (m) curve (webposition rows, or the defects as fallback).
//! Width along DW is a step function: each row gives the width (m) from its DW until the next row.

/// Time (s) -> DW (m) curve, sorted by time, DW never decreasing.
pub struct Curve {
    pts: Vec<(f64, f64)>,
}

impl Curve {
    /// Points (t, dw) in any order; non-finite points are dropped. A DW that goes back is held at the previous maximum.
    pub fn new(pts: impl IntoIterator<Item = (f64, f64)>) -> Curve {
        let mut p: Vec<(f64, f64)> = pts.into_iter().filter(|(t, y)| t.is_finite() && y.is_finite()).collect();
        p.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut out: Vec<(f64, f64)> = Vec::with_capacity(p.len());
        for (t, y) in p {
            let y = out.last().map(|l| y.max(l.1)).unwrap_or(y);
            match out.last_mut() {
                Some(l) if (l.0 - t).abs() < 1e-9 => l.1 = y,
                _ => out.push((t, y)),
            }
        }
        Curve { pts: out }
    }

    pub fn is_empty(&self) -> bool {
        self.pts.len() < 2
    }

    /// DW at time t, linear between points, held flat before the first and after the last point.
    pub fn dw_at(&self, t: f64) -> f64 {
        let p = &self.pts;
        if p.is_empty() {
            return 0.0;
        }
        let k = p.partition_point(|x| x.0 <= t);
        if k == 0 {
            return p[0].1;
        }
        if k >= p.len() {
            return p[p.len() - 1].1;
        }
        let (a, b) = (p[k - 1], p[k]);
        a.1 + (b.1 - a.1) * (t - a.0) / (b.0 - a.0)
    }
}

/// Area (m²) between dw0 and dw1 (m) for a width step function `rows` = (dw, width m) sorted by dw.
/// Before the first row the first width is used. Empty rows -> 0.
pub fn area(rows: &[(f64, f64)], dw0: f64, dw1: f64) -> f64 {
    if rows.is_empty() || !(dw1 > dw0) {
        return 0.0;
    }
    let mut k = rows.partition_point(|r| r.0 <= dw0);
    let mut x = dw0;
    let mut w = rows[k.saturating_sub(1)].1;
    let mut acc = 0.0;
    while k < rows.len() && rows[k].0 < dw1 {
        acc += w.max(0.0) * (rows[k].0 - x);
        x = rows[k].0;
        w = rows[k].1;
        k += 1;
    }
    acc + w.max(0.0) * (dw1 - x)
}

/// Total width (m) of the chosen lanes of one length-cut row. `lanes` = (hi, lo) in mm, lane 1 first
/// (see plate::lanes); `on(lane)` says whether lane (1-based) is chosen.
pub fn lanes_width(lanes: &[(f32, f32)], on: &dyn Fn(u8) -> bool) -> f64 {
    lanes.iter().enumerate().filter(|(i, _)| on(*i as u8 + 1)).map(|(_, &(hi, lo))| ((hi - lo) as f64 / 1000.0).max(0.0)).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curve() {
        let c = Curve::new([(10.0, 5.0), (0.0, 0.0), (20.0, 4.0), (f64::NAN, 1.0)]);
        assert_eq!(c.dw_at(-5.0), 0.0);
        assert_eq!(c.dw_at(5.0), 2.5);
        assert_eq!(c.dw_at(15.0), 5.0); // DW going back is held
        assert_eq!(c.dw_at(99.0), 5.0);
        assert!(Curve::new([(1.0, 1.0)]).is_empty());
    }

    #[test]
    fn steps() {
        let rows = [(0.0, 3.0), (10.0, 2.0), (20.0, 0.0)];
        assert_eq!(area(&rows, 0.0, 10.0), 30.0);
        assert_eq!(area(&rows, 5.0, 15.0), 25.0);
        assert_eq!(area(&rows, -5.0, 0.0), 15.0);
        assert_eq!(area(&rows, 15.0, 30.0), 10.0);
        assert_eq!(area(&rows, 10.0, 10.0), 0.0);
        assert_eq!(area(&[], 0.0, 1.0), 0.0);
        let l = [(1800.0, 600.0), (600.0, -600.0), (-600.0, -1800.0)];
        assert!((lanes_width(&l, &|k| k != 2) - 2.4).abs() < 1e-9);
        assert_eq!(lanes_width(&l, &|_| false), 0.0);
    }
}
