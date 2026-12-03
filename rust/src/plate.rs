//! Plate code of a defect: which cut (cross-cut number) and which lane (stream between the length knives).
//! Pure std, no UI. Lane 1 = the plate with the largest CW (left side of the map, whose X axis is reversed).

/// Code 0 = no plate. Otherwise cut * 16 + lane (lane 1..=15).
pub fn encode(cut: u32, lane: u8) -> u32 {
    cut.saturating_mul(16) | (lane.min(15) as u32)
}

/// (cut, lane) or None for 0.
pub fn decode(code: u32) -> Option<(u32, u8)> {
    if code == 0 {
        None
    } else {
        Some((code >> 4, (code & 15) as u8))
    }
}

/// "0412-2"; None for code 0.
pub fn label(code: u32) -> Option<String> {
    decode(code).map(|(c, l)| format!("{:04}-{}", c, l))
}

/// Knife positions of one length-cut row -> lane intervals, lane 1 first: (hi, lo) with hi > lo.
pub fn lanes(positions: &[f32]) -> Vec<(f32, f32)> {
    let mut p: Vec<f32> = positions.iter().copied().filter(|x| x.is_finite()).collect();
    p.sort_by(|a, b| b.total_cmp(a));
    let mut u: Vec<f32> = Vec::with_capacity(p.len());
    for x in p {
        match u.last() {
            Some(&l) if (l - x).abs() < 1e-3 => {}
            _ => u.push(x),
        }
    }
    u.windows(2).take(15).map(|w| (w[0], w[1])).collect()
}

/// Lane (1-based) of a cw inside the intervals from `lanes`, None if outside (bounds inclusive).
pub fn lane_of(lanes: &[(f32, f32)], cw: f32) -> Option<u8> {
    lanes.iter().take(15).position(|&(hi, lo)| lo <= cw && cw <= hi).map(|i| (i + 1) as u8)
}

/// Index of the row in `len_dw` (sorted ascending) whose dw is nearest to `dw` (ties -> the lower index).
pub fn nearest(len_dw: &[f32], dw: f32) -> Option<usize> {
    if len_dw.is_empty() || dw.is_nan() {
        return None;
    }
    let p = len_dw.partition_point(|&x| x < dw);
    if p == 0 {
        return Some(0);
    }
    if p >= len_dw.len() {
        return Some(len_dw.len() - 1);
    }
    // len_dw[p-1] < dw <= len_dw[p]
    if (dw - len_dw[p - 1]) <= (len_dw[p] - dw) {
        Some(p - 1)
    } else {
        Some(p)
    }
}

/// Cut number for a dw: j + 1 where cross[j] <= dw < cross[j+1]; None outside or with fewer than 2 cross cuts.
pub fn cut_of(cross: &[f32], dw: f32) -> Option<u32> {
    if cross.len() < 2 || dw.is_nan() {
        return None;
    }
    let p = cross.partition_point(|&c| c <= dw);
    if p == 0 || p >= cross.len() {
        None
    } else {
        Some(p as u32)
    }
}

/// Plate code of every defect. `len` = (dw, knife positions) per length-cut row, sorted by dw ascending.
pub fn assign(cw: &[f32], dw: &[f32], cross: &[f32], len: &[(f32, Vec<f32>)]) -> Vec<u32> {
    let mut out = vec![0u32; cw.len()];
    if len.is_empty() || cross.len() < 2 {
        return out;
    }
    let len_dw: Vec<f32> = len.iter().map(|r| r.0).collect();
    let ln: Vec<Vec<(f32, f32)>> = len.iter().map(|r| lanes(&r.1)).collect();
    for i in 0..cw.len().min(dw.len()) {
        let (x, y) = (cw[i], dw[i]);
        if !x.is_finite() || !y.is_finite() {
            continue;
        }
        let Some(cut) = cut_of(cross, y) else { continue };
        let Some(r) = nearest(&len_dw, y) else { continue };
        if let Some(lane) = lane_of(&ln[r], x) {
            out[i] = encode(cut, lane);
        }
    }
    out
}

/// Where a defect sits inside its real plate, all in mm (see `Geometry::pos`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pos {
    /// lane (1-based, 1 = leftmost plate on the map)
    pub lane: u8,
    /// from the plate's leading cross cut (the earlier one, top of the map) down to the defect
    pub down: f32,
    /// from the rightmost length knife on the map (the right edge of the last plate) to the defect, across all plates
    pub cross_seq: f32,
    /// the opposite direction: from the leftmost length knife on the map (the left edge of lane 1) to the defect,
    /// across all plates
    pub cross_scanner: f32,
    /// from the right edge of the defect's own plate to the defect
    pub cross_ers: f32,
    /// plate width and length
    pub width: f32,
    pub length: f32,
}

/// Knife geometry of a period, prepared once for many `pos` calls.
pub struct Geometry {
    cross: Vec<f32>,
    len_dw: Vec<f32>,
    lanes: Vec<Vec<(f32, f32)>>,
}

impl Geometry {
    /// `cross` = cross-cut DWs (m) sorted ascending; `len` = (dw, knife positions mm) per length-cut row, sorted by dw.
    pub fn new(cross: &[f32], len: &[(f32, Vec<f32>)]) -> Geometry {
        Geometry { cross: cross.to_vec(), len_dw: len.iter().map(|r| r.0).collect(), lanes: len.iter().map(|r| lanes(&r.1)).collect() }
    }

    /// Position inside the plate for a defect at cw (mm) / dw (m); None outside every plate (same rule as `assign`).
    pub fn pos(&self, cw: f32, dw: f32) -> Option<Pos> {
        if !cw.is_finite() || !dw.is_finite() {
            return None;
        }
        let cut = cut_of(&self.cross, dw)? as usize;
        let (c0, c1) = (self.cross[cut - 1], self.cross[cut]);
        let ln = &self.lanes[nearest(&self.len_dw, dw)?];
        let lane = lane_of(ln, cw)?;
        let (hi, lo) = ln[lane as usize - 1];
        let right = ln.last()?.1;
        let left = ln.first()?.0;
        Some(Pos {
            lane,
            down: (dw - c0) * 1000.0,
            cross_seq: cw - right,
            cross_scanner: left - cw,
            cross_ers: cw - lo,
            width: hi - lo,
            length: (c1 - c0) * 1000.0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example() {
        let cross = [10.0, 14.0, 18.0];
        let len = vec![(0.0, vec![1800.0, 600.0, -600.0, -1800.0])];
        let a = assign(&[1000.0, 0.0, -1000.0, 1900.0, 0.0, 0.0, 600.0], &[11.0, 15.0, 14.0, 11.0, 9.0, 18.0, 11.0], &cross, &len);
        assert_eq!(label(a[0]).as_deref(), Some("0001-1"));
        assert_eq!(label(a[1]).as_deref(), Some("0002-2"));
        assert_eq!(label(a[2]).as_deref(), Some("0002-3"));
        assert_eq!(&a[3..6], &[0, 0, 0]);
        assert_eq!(decode(a[6]), Some((1, 1)));
    }

    #[test]
    fn position() {
        let g = Geometry::new(&[10.0, 12.016, 14.032], &[(0.0, vec![1800.0, 600.0, -600.0, -1800.0])]);
        let p = g.pos(1000.0, 10.5).unwrap();
        assert_eq!(p.lane, 1);
        assert!((p.down - 500.0).abs() < 0.01);
        assert!((p.cross_seq - 2800.0).abs() < 0.01);
        assert!((p.cross_scanner - 800.0).abs() < 0.01);
        assert!((p.cross_ers - 400.0).abs() < 0.01);
        assert!((p.width - 1200.0).abs() < 0.01 && (p.length - 2016.0).abs() < 0.05);
        let p = g.pos(-1000.0, 13.0).unwrap();
        assert_eq!((p.lane, p.cross_seq, p.cross_ers), (3, 800.0, 800.0));
        assert!((p.cross_scanner - 2800.0).abs() < 0.01);
        assert!((p.down - 984.0).abs() < 0.05);
        assert_eq!(g.pos(1900.0, 11.0), None);
        assert_eq!(g.pos(0.0, 9.0), None);
        assert_eq!(g.pos(0.0, 15.0), None);
    }

    #[test]
    fn misc() {
        assert_eq!(label(encode(12345, 1)).as_deref(), Some("12345-1"));
        assert_eq!(label(0), None);
        assert_eq!(lanes(&[1.0]), vec![]);
        assert_eq!(lanes(&[f32::NAN, 5.0, 5.0, 0.0]), vec![(5.0, 0.0)]);
        assert_eq!(nearest(&[1.0, 3.0], 2.0), Some(0));
        assert_eq!(nearest(&[], 2.0), None);
        assert_eq!(assign(&[1.0, 2.0], &[1.0], &[0.0, 5.0], &[(0.0, vec![5.0, -5.0])]), vec![encode(1, 1), 0]);
    }
}
