//! One look for the whole program: a neutral graphite ramp, one cobalt accent and compact spacing.
//! Sizes stay small because this program shows a lot per screen.
//! Design pass after "unslop" by Damir Sokolovsky (@heydamir), CC BY 4.0.

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle, Theme};

/// font family of the headings; `setup_fonts` must define it
pub const SEMIBOLD: &str = "semibold";

struct Palette {
    /// plots, image areas, text fields
    bg: Color32,
    /// panels, bars, windows
    card: Color32,
    /// buttons, chips, table stripes
    raised: Color32,
    hover: Color32,
    line: Color32,
    text: Color32,
    muted: Color32,
    accent: Color32,
    accent_soft: Color32,
}

const fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            bg: rgb(0x141415),
            card: rgb(0x19191b),
            raised: rgb(0x232325),
            hover: rgb(0x2c2c2f),
            line: rgb(0x2e2e31),
            text: rgb(0xededed),
            muted: rgb(0x85858b),
            accent: rgb(0x7aa2ff),
            accent_soft: rgb(0x243357),
        }
    } else {
        Palette {
            bg: rgb(0xf7f7f8),
            card: rgb(0xffffff),
            raised: rgb(0xf1f1f3),
            hover: rgb(0xe8e8eb),
            line: rgb(0xe4e4e7),
            text: rgb(0x171717),
            muted: rgb(0x6e6e75),
            accent: rgb(0x1d4ed8),
            accent_soft: rgb(0xdbe6ff),
        }
    }
}

/// Colours, sizes and spacing for both themes; `apply_theme` only chooses which of the two is shown.
pub fn install(ctx: &egui::Context) {
    for theme in [Theme::Light, Theme::Dark] {
        let p = palette(theme == Theme::Dark);
        ctx.style_mut_of(theme, |s| {
            s.text_styles = [
                (TextStyle::Small, FontId::proportional(11.0)),
                (TextStyle::Body, FontId::proportional(13.0)),
                (TextStyle::Button, FontId::proportional(13.0)),
                (TextStyle::Monospace, FontId::monospace(12.0)),
                (TextStyle::Heading, FontId::new(16.0, FontFamily::Name(SEMIBOLD.into()))),
            ]
            .into();
            s.spacing.item_spacing = egui::vec2(8.0, 4.0);
            s.spacing.button_padding = egui::vec2(8.0, 4.0);
            s.spacing.interact_size.y = 24.0;
            s.spacing.window_margin = egui::Margin::same(12);

            let v = &mut s.visuals;
            v.panel_fill = p.card;
            v.window_fill = p.card;
            v.window_stroke = Stroke::new(1.0_f32, p.line);
            v.window_corner_radius = CornerRadius::same(10);
            v.menu_corner_radius = CornerRadius::same(8);
            v.extreme_bg_color = p.bg;
            v.faint_bg_color = p.raised;
            v.selection.bg_fill = p.accent_soft;
            v.selection.stroke = Stroke::new(1.0_f32, p.accent);
            v.hyperlink_color = p.accent;

            let w = &mut v.widgets;
            for (state, fill, edge) in [
                (&mut w.noninteractive, p.card, p.line),
                (&mut w.inactive, p.raised, p.line),
                (&mut w.hovered, p.hover, p.muted),
                (&mut w.active, p.hover, p.accent),
                (&mut w.open, p.raised, p.line),
            ] {
                state.bg_fill = fill;
                state.weak_bg_fill = fill;
                state.bg_stroke = Stroke::new(1.0_f32, edge);
                state.fg_stroke = Stroke::new(1.0_f32, p.text);
                state.corner_radius = CornerRadius::same(6);
                state.expansion = 0.0;
            }
        });
    }
}

/// Selection colour on images and the map (the accent of the dark theme: those areas are dark in both themes).
pub const SEL_C: Color32 = rgb(0x7aa2ff);

/// One line of text cut with "…" when it does not fit `max_w`, never running into what is next to it.
pub fn one_line(p: &egui::Painter, text: String, font: FontId, color: Color32, max_w: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text, font, color);
    job.wrap.max_width = max_w.max(10.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    p.layout_job(job)
}

/// Button with a small status dot before the text (the dot is the only colour). The dot is drawn, not typed: a
/// glyph sits on the baseline and looks low next to the text.
pub fn dot_button(ui: &mut egui::Ui, color: Color32, text: &str) -> egui::Response {
    let mut job = egui::text::LayoutJob::default();
    // 14 px of room for the dot
    job.append(text, 14.0, egui::TextFormat::simple(FontId::proportional(13.0), ui.visuals().text_color()));
    let r = ui.button(job);
    let at = egui::pos2(r.rect.left() + ui.spacing().button_padding.x + 3.5, r.rect.center().y);
    ui.painter().circle_filled(at, 3.0, color);
    r
}

/// Muted semibold title of a filter section.
pub fn section(ui: &mut egui::Ui, title: &str) {
    let color = ui.visuals().weak_text_color();
    ui.label(egui::RichText::new(title).font(FontId::new(12.0, FontFamily::Name(SEMIBOLD.into()))).color(color));
}

/// Section title with "all" and "none" buttons; returns Some(true) for all, Some(false) for none.
pub fn all_none(ui: &mut egui::Ui, title: &str, all: &str, none: &str) -> Option<bool> {
    let mut out = None;
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        section(ui, title);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // clear of the scroll bar
            ui.add_space(12.0);
            if ui.small_button(none).clicked() {
                out = Some(false);
            }
            if ui.small_button(all).clicked() {
                out = Some(true);
            }
        });
    });
    out
}

/// On / off value shown as a chip; `color` adds a small square of that colour before the text.
pub fn chip(ui: &mut egui::Ui, on: bool, text: &str, color: Option<Color32>) -> egui::Response {
    let v = ui.visuals();
    let (fill, edge, ink) = if on {
        (v.selection.bg_fill, v.selection.bg_fill, v.widgets.noninteractive.fg_stroke.color)
    } else {
        (v.panel_fill, v.widgets.noninteractive.bg_stroke.color, v.weak_text_color())
    };
    // the spaces leave room for the square
    let text = if color.is_some() { format!("    {text}") } else { text.to_string() };
    let button = egui::Button::new(egui::RichText::new(text).color(ink))
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, edge))
        // one width for all colour chips, narrow enough for five in a row (6 … 10)
        .min_size(egui::vec2(if color.is_some() { 38.0 } else { 32.0 }, 24.0));
    // not in a child ui: the chip must still wrap with the row
    let padding = ui.spacing().button_padding;
    if color.is_some() {
        ui.spacing_mut().button_padding.x = 4.0;
    }
    let response = ui.add(button);
    ui.spacing_mut().button_padding = padding;
    if let Some(c) = color {
        let at = egui::pos2(response.rect.left() + 9.0, response.rect.center().y);
        ui.painter().rect_filled(egui::Rect::from_center_size(at, egui::vec2(9.0, 9.0)), 2.0, c);
    }
    response
}

/// A wrapping row of chips.
pub fn chip_row(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
        ui.spacing_mut().button_padding = egui::vec2(8.0, 4.0);
        add(ui);
    });
}
