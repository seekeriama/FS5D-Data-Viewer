//! Cut simulation: cut the defects of a period again with a virtual plate size and knife layout.
//! Pure std, no UI. CW in mm (lane 1 = largest CW = leftmost on the map), DW in m.

/// A virtual cutting layout, all in mm.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Layout {
    /// plate width (across the ribbon) and length (along the ribbon)
    pub width: f64,
    pub length: f64,
    /// number of lanes; 0 = as many as fit in the net width
    pub lanes: usize,
    /// shift of the lane block from the centre of the net ribbon, + = towards lane 1 (larger CW)
    pub offset: f64,
    /// DW of the first cross cut, mm after the start of the period (DW 0)
    pub start: f64,
}

impl Default for Layout {
    fn default() -> Self {
        Layout { width: 1200.0, length: 2016.0, lanes: 0, offset: 0.0, start: 0.0 }
    }
}

/// Knife positions resolved for a ribbon: lane intervals (hi, lo) in mm CW, lane 1 first.
#[derive(Clone, Debug, PartialEq)]
pub struct Knives {
    pub lanes: Vec<(f64, f64)>,
}

impl Knives {
    /// Lane block centred on `center` (+ layout offset); `net_width` decides the lane count when layout.lanes = 0.
    pub fn new(l: &Layout, center: f64, net_width: f64) -> Knives {
        if !(l.width > 0.0) || !l.width.is_finite() {
            return Knives { lanes: vec![] };
        }
        let n = if l.lanes > 0 { l.lanes } else { ((net_width / l.width) + 1e-9).floor().max(0.0) as usize }.min(64);
        let left = center + l.offset + n as f64 * l.width / 2.0;
        Knives { lanes: (0..n).map(|i| (left - i as f64 * l.width, left - (i + 1) as f64 * l.width)).collect() }
    }

    /// Lane (1-based) and x inside the plate (mm from its left edge = from `hi`), or None when outside.
    pub fn lane_of(&self, cw: f64) -> Option<(usize, f64)> {
        // x = hi - cw in [0, width): a knife belongs to the lane on its right (on the map)
        self.lanes.iter().position(|&(hi, lo)| lo < cw && cw <= hi).map(|i| (i + 1, self.lanes[i].0 - cw))
    }

    /// Knife positions (mm CW), left to right on the map.
    pub fn positions(&self) -> Vec<f64> {
        let mut v: Vec<f64> = self.lanes.iter().map(|l| l.0).collect();
        if let Some(l) = self.lanes.last() {
            v.push(l.1);
        }
        v
    }
}

/// Cut number (1-based) and y inside the plate (mm from its start) for a DW in m,
/// counting only complete plates between `dw_lo` and `dw_hi` (m). None outside.
pub fn cut_of(l: &Layout, dw: f64, dw_lo: f64, dw_hi: f64) -> Option<(u32, f64)> {
    if !(l.length > 0.0) || !dw.is_finite() {
        return None;
    }
    let mm = dw * 1000.0 - l.start;
    if mm < 0.0 {
        return None;
    }
    let j = (mm / l.length).floor();
    let (a, b) = (l.start + j * l.length, l.start + (j + 1.0) * l.length);
    if a < dw_lo * 1000.0 - 1e-6 || b > dw_hi * 1000.0 + 1e-6 {
        return None;
    }
    Some((j as u32 + 1, mm - j * l.length))
}

/// Cut numbers of the complete plates between dw_lo and dw_hi (m): (first, last), None when there are none.
pub fn cut_range(l: &Layout, dw_lo: f64, dw_hi: f64) -> Option<(u32, u32)> {
    if !(l.length > 0.0) || !(dw_hi > dw_lo) {
        return None;
    }
    let first = ((dw_lo * 1000.0 - l.start) / l.length - 1e-9).ceil().max(0.0);
    let last = ((dw_hi * 1000.0 - l.start) / l.length + 1e-9).floor() - 1.0;
    if last < first {
        None
    } else {
        Some((first as u32 + 1, last as u32 + 1))
    }
}

/// Where a defect falls: lane, cut, x and y inside the plate (mm).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub lane: usize,
    pub cut: u32,
    pub x: f64,
    pub y: f64,
}

pub fn hit(l: &Layout, k: &Knives, cw: f64, dw: f64, dw_lo: f64, dw_hi: f64) -> Option<Hit> {
    let (lane, x) = k.lane_of(cw)?;
    let (cut, y) = cut_of(l, dw, dw_lo, dw_hi)?;
    Some(Hit { lane, cut, x, y })
}

/// Median of the finite values (None when there are none).
pub fn median(mut v: Vec<f64>) -> Option<f64> {
    v.retain(|x| x.is_finite());
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    Some(v[v.len() / 2])
}

/// "0412-2"
pub fn label(cut: u32, lane: usize) -> String {
    format!("{:04}-{}", cut, lane)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knives() {
        let l = Layout { width: 1200.0, length: 2016.0, lanes: 0, offset: 0.0, start: 0.0 };
        let k = Knives::new(&l, 0.0, 3650.0);
        assert_eq!(k.lanes, vec![(1800.0, 600.0), (600.0, -600.0), (-600.0, -1800.0)]);
        assert_eq!(k.positions(), vec![1800.0, 600.0, -600.0, -1800.0]);
        assert_eq!(k.lane_of(1000.0), Some((1, 800.0)));
        assert_eq!(k.lane_of(1800.0), Some((1, 0.0)));
        assert_eq!(k.lane_of(600.0), Some((2, 0.0)));
        assert_eq!(k.lane_of(-1800.0), None);
        assert_eq!(k.lane_of(1900.0), None);
        let k2 = Knives::new(&Layout { lanes: 2, offset: 100.0, ..l }, 50.0, 0.0);
        assert_eq!(k2.lanes, vec![(1350.0, 150.0), (150.0, -1050.0)]);
        assert!(Knives::new(&Layout { width: 0.0, ..l }, 0.0, 3000.0).lanes.is_empty());
    }

    #[test]
    fn cuts() {
        let l = Layout { width: 1000.0, length: 2000.0, lanes: 1, offset: 0.0, start: 500.0 };
        // plates: 0.5-2.5 m (1), 2.5-4.5 (2), 4.5-6.5 (3); ribbon 0..6 m -> plates 1, 2 complete
        assert_eq!(cut_of(&l, 0.4, 0.0, 6.0), None);
        assert_eq!(cut_of(&l, 0.5, 0.0, 6.0), Some((1, 0.0)));
        assert_eq!(cut_of(&l, 3.0, 0.0, 6.0), Some((2, 500.0)));
        assert_eq!(cut_of(&l, 5.0, 0.0, 6.0), None);
        assert_eq!(cut_range(&l, 0.0, 6.0), Some((1, 2)));
        assert_eq!(cut_range(&l, 0.6, 6.0), Some((2, 2)));
        assert_eq!(cut_range(&l, 0.6, 2.0), None);
        assert_eq!(cut_of(&l, 3.0, 0.6, 6.0), Some((2, 500.0)));
        assert_eq!(cut_of(&l, 1.0, 0.6, 6.0), None);
        let k = Knives::new(&l, 0.0, 0.0);
        assert_eq!(hit(&l, &k, 0.0, 3.0, 0.0, 6.0), Some(Hit { lane: 1, cut: 2, x: 500.0, y: 500.0 }));
        assert_eq!(median(vec![3.0, f64::NAN, 1.0, 2.0]), Some(2.0));
        assert_eq!(label(12, 3), "0012-3");
    }
}
