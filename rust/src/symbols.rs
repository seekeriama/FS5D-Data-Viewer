//! Defect symbols like the plant DataViewer: symbol = defect type, colour = class.
//! Drawn straight into one mesh (one draw call for thousands of defects).

use eframe::egui::{epaint::Mesh, Color32, Pos2, Vec2};
use std::collections::HashMap;

pub const SYMBOLS: [(&str, &str, &str); 21] = [
    ("circle", "Tròn đặc", "Filled circle"),
    ("ring", "Tròn rỗng", "Ring"),
    ("ringDot", "Tròn có chấm", "Ring with dot"),
    ("square", "Vuông đặc", "Filled square"),
    ("squareO", "Vuông rỗng", "Open square"),
    ("diamond", "Thoi đặc", "Filled diamond"),
    ("diamondO", "Thoi rỗng", "Open diamond"),
    ("triangle", "Tam giác đặc", "Filled triangle"),
    ("triangleO", "Tam giác rỗng", "Open triangle"),
    ("triangleDown", "Tam giác ngược", "Down triangle"),
    ("plus", "Chữ thập đặc", "Plus"),
    ("x", "Chữ X mảnh", "Thin X"),
    ("xfill", "Chữ X đặc", "Filled X"),
    ("hourglass", "Đồng hồ cát đặc", "Filled hourglass"),
    ("hourglassO", "Đồng hồ cát rỗng", "Open hourglass"),
    ("flower", "Hoa 4 cánh", "Four-leaf flower"),
    ("asterisk", "Dấu sao *", "Asterisk *"),
    ("star", "Ngôi sao", "Star"),
    ("barV", "Vạch dọc", "Vertical bar"),
    ("barH", "Vạch ngang", "Horizontal bar"),
    ("dot", "Chấm nhỏ", "Small dot"),
];

/// From the plant FS5D DataViewer legend (screenshot 17.11.2026).
pub fn confirmed_symbol(t: &str) -> Option<&'static str> {
    Some(match t {
        "Bubble" => "circle",
        "Bubble (non distorting)" => "ring",
        "Knot" => "diamondO",
        "Point Defect" => "square",
        "Stone" => "plus",
        "Tin (Bottom)" => "hourglassO",
        "Tin (Top)" => "hourglass",
        "Tin_oxide" | "Tin Oxide" => "xfill",
        "Top_Tin" => "triangle",
        "Void" => "flower",
        _ => return None,
    })
}

/// Not in that legend: placeholders the user can change in Settings.
pub fn placeholder_symbol(t: &str) -> Option<&'static str> {
    Some(match t {
        "Dirt" => "asterisk",
        "Optic Automotive" => "squareO",
        "Optic Fineline" => "barV",
        "Optic Zebra" => "barH",
        "Optical Line" => "x",
        "Overlapping Defect" => "star",
        "Artifact" => "triangleDown",
        "Airflow" => "triangleO",
        "Rollermark" => "diamond",
        "Tin Stain" => "ringDot",
        "Unidentified" | "Processing" => "dot",
        _ => return None,
    })
}

pub fn default_symbol(t: &str) -> &'static str {
    confirmed_symbol(t).or_else(|| placeholder_symbol(t)).unwrap_or("dot")
}

pub fn symbol_for(user: &HashMap<String, String>, t: &str) -> String {
    user.get(t).cloned().unwrap_or_else(|| default_symbol(t).to_string())
}

pub const DEFAULT_CLASS_COLORS: [&str; 11] =
    ["#c0c0c0", "#ffffff", "#00ffff", "#800000", "#00ff00", "#ffff00", "#0000ff", "#ff00ff", "#ff0000", "#ff0000", "#ff0000"];

pub fn hex_color(s: &str) -> Option<Color32> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some(Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

pub fn color_hex(c: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

fn fan(m: &mut Mesh, c: Pos2, pts: &[Pos2], col: Color32) {
    let base = m.vertices.len() as u32;
    m.colored_vertex(c, col);
    for p in pts {
        m.colored_vertex(*p, col);
    }
    let n = pts.len() as u32;
    for k in 0..n {
        m.add_triangle(base, base + 1 + k, base + 1 + (k + 1) % n);
    }
}

fn seg(m: &mut Mesh, a: Pos2, b: Pos2, w: f32, col: Color32) {
    let d = b - a;
    let len = d.length();
    if len <= 0.0 {
        return;
    }
    let nrm = Vec2::new(-d.y, d.x) / len * (w / 2.0);
    let base = m.vertices.len() as u32;
    m.colored_vertex(a + nrm, col);
    m.colored_vertex(b + nrm, col);
    m.colored_vertex(b - nrm, col);
    m.colored_vertex(a - nrm, col);
    m.add_triangle(base, base + 1, base + 2);
    m.add_triangle(base, base + 2, base + 3);
}

fn poly_line(m: &mut Mesh, pts: &[Pos2], closed: bool, w: f32, col: Color32) {
    let n = pts.len();
    for k in 0..n {
        if k + 1 < n {
            seg(m, pts[k], pts[k + 1], w, col);
        } else if closed {
            seg(m, pts[k], pts[0], w, col);
        }
    }
}

fn circle_pts(c: Pos2, r: f32) -> Vec<Pos2> {
    let n = if r < 4.0 { 10 } else if r < 8.0 { 16 } else { 24 };
    (0..n).map(|k| {
        let a = k as f32 / n as f32 * std::f32::consts::TAU;
        c + Vec2::new(a.cos() * r, a.sin() * r)
    }).collect()
}

fn rect(m: &mut Mesh, c: Pos2, hw: f32, hh: f32, col: Color32) {
    let pts = [c + Vec2::new(-hw, -hh), c + Vec2::new(hw, -hh), c + Vec2::new(hw, hh), c + Vec2::new(-hw, hh)];
    fan(m, c, &pts, col);
}

/// Add one symbol of radius r at c.
pub fn draw(m: &mut Mesh, sym: &str, c: Pos2, r: f32, col: Color32) {
    let lw = (r * 0.32).max(1.5);
    let p = |pts: &[[f32; 2]]| -> Vec<Pos2> { pts.iter().map(|q| c + Vec2::new(q[0] * r, q[1] * r)).collect() };
    match sym {
        "circle" => fan(m, c, &circle_pts(c, r), col),
        "ring" => poly_line(m, &circle_pts(c, r * 0.85), true, lw, col),
        "ringDot" => {
            poly_line(m, &circle_pts(c, r * 0.85), true, lw, col);
            fan(m, c, &circle_pts(c, r * 0.3), col);
        }
        "square" => rect(m, c, r * 0.9, r * 0.9, col),
        "squareO" => poly_line(m, &p(&[[-0.8, -0.8], [0.8, -0.8], [0.8, 0.8], [-0.8, 0.8]]), true, lw, col),
        "diamond" => fan(m, c, &p(&[[0.0, -1.1], [1.1, 0.0], [0.0, 1.1], [-1.1, 0.0]]), col),
        "diamondO" => poly_line(m, &p(&[[0.0, -1.0], [1.0, 0.0], [0.0, 1.0], [-1.0, 0.0]]), true, lw, col),
        "triangle" => fan(m, c, &p(&[[0.0, -1.05], [1.0, 0.8], [-1.0, 0.8]]), col),
        "triangleO" => poly_line(m, &p(&[[0.0, -0.95], [0.9, 0.7], [-0.9, 0.7]]), true, lw, col),
        "triangleDown" => fan(m, c, &p(&[[0.0, 1.05], [1.0, -0.8], [-1.0, -0.8]]), col),
        "plus" => {
            rect(m, c, r * 0.35, r, col);
            rect(m, c, r, r * 0.35, col);
        }
        "x" => {
            let w = (r * 0.25).max(1.5);
            let q = p(&[[-0.8, -0.8], [0.8, 0.8], [0.8, -0.8], [-0.8, 0.8]]);
            seg(m, q[0], q[1], w, col);
            seg(m, q[2], q[3], w, col);
        }
        "xfill" => fan(
            m,
            c,
            &p(&[
                [-1.0, -1.0], [-0.45, -1.0], [0.0, -0.45], [0.45, -1.0], [1.0, -1.0], [1.0, -0.45], [0.45, 0.0], [1.0, 0.45],
                [1.0, 1.0], [0.45, 1.0], [0.0, 0.45], [-0.45, 1.0], [-1.0, 1.0], [-1.0, 0.45], [-0.45, 0.0], [-1.0, -0.45],
            ]),
            col,
        ),
        "hourglass" => {
            fan(m, c, &p(&[[-1.0, -1.0], [1.0, -1.0], [0.0, 0.0]]), col);
            fan(m, c, &p(&[[0.0, 0.0], [1.0, 1.0], [-1.0, 1.0]]), col);
        }
        "hourglassO" => poly_line(m, &p(&[[-0.9, -0.9], [0.9, -0.9], [-0.9, 0.9], [0.9, 0.9]]), true, (r * 0.22).max(1.3), col),
        "flower" => {
            for q in [[0.0, -0.58], [0.58, 0.0], [0.0, 0.58], [-0.58, 0.0]] {
                let cc = c + Vec2::new(q[0] * r, q[1] * r);
                fan(m, cc, &circle_pts(cc, r * 0.42), col);
            }
        }
        "asterisk" => {
            let w = (r * 0.22).max(1.4);
            for k in 0..4 {
                let a = k as f32 * std::f32::consts::FRAC_PI_4;
                let d = Vec2::new(a.cos() * r, a.sin() * r);
                seg(m, c - d, c + d, w, col);
            }
        }
        "star" => {
            let pts: Vec<Pos2> = (0..10)
                .map(|k| {
                    let a = -std::f32::consts::FRAC_PI_2 + k as f32 * std::f32::consts::PI / 5.0;
                    let rr = if k % 2 == 1 { r * 0.45 } else { r * 1.1 };
                    c + Vec2::new(a.cos() * rr, a.sin() * rr)
                })
                .collect();
            fan(m, c, &pts, col);
        }
        "barV" => rect(m, c, r * 0.25, r, col),
        "barH" => rect(m, c, r, r * 0.25, col),
        _ => fan(m, c, &circle_pts(c, r * 0.5), col),
    }
}

/// A small symbol icon on the map's grey, for lists and legends.
pub fn icon(ui: &mut eframe::egui::Ui, sym: &str, col: Color32, size: f32) -> eframe::egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), eframe::egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 3.0, Color32::from_rgb(0x8a, 0x8a, 0x8a));
    let mut m = Mesh::default();
    draw(&mut m, sym, rect.center(), size * 0.33, col);
    p.add(m);
    resp
}
