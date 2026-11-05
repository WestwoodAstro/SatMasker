//! Look and feel: color palettes for dark and light mode, widget styling,
//! and system fonts (Segoe UI / Cascadia Mono on Windows) when available.

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Shadow, Stroke, TextStyle, Theme,
    Visuals, vec2,
};
use std::sync::Arc;

#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: Color32,
    pub header: Color32,
    pub card: Color32,
    pub raised: Color32,
    pub border: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub danger: Color32,
    pub log_bg: Color32,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

/// Night-sky dark theme.
pub const DARK: Palette = Palette {
    bg: rgb(0x0c, 0x0f, 0x16),
    header: rgb(0x10, 0x14, 0x1e),
    card: rgb(0x15, 0x1a, 0x26),
    raised: rgb(0x1d, 0x24, 0x33),
    border: rgb(0x26, 0x2f, 0x42),
    text: rgb(0xe7, 0xea, 0xf1),
    muted: rgb(0x8b, 0x95, 0xa9),
    accent: rgb(0x5b, 0x8c, 0xff),
    accent_hover: rgb(0x7a, 0xa3, 0xff),
    success: rgb(0x36, 0xc5, 0x92),
    warning: rgb(0xf5, 0xa8, 0x2a),
    danger: rgb(0xf2, 0x5c, 0x61),
    log_bg: rgb(0x0a, 0x0d, 0x13),
};

pub const LIGHT: Palette = Palette {
    bg: rgb(0xf3, 0xf5, 0xf9),
    header: rgb(0xff, 0xff, 0xff),
    card: rgb(0xff, 0xff, 0xff),
    raised: rgb(0xee, 0xf1, 0xf7),
    border: rgb(0xe0, 0xe5, 0xee),
    text: rgb(0x18, 0x1f, 0x2d),
    muted: rgb(0x67, 0x70, 0x84),
    accent: rgb(0x3a, 0x67, 0xf5),
    accent_hover: rgb(0x2c, 0x56, 0xe0),
    success: rgb(0x16, 0xa3, 0x6c),
    warning: rgb(0xc9, 0x7c, 0x00),
    danger: rgb(0xd8, 0x3a, 0x40),
    log_bg: rgb(0xf7, 0xf8, 0xfb),
};

pub fn palette(ctx: &egui::Context) -> Palette {
    if ctx.theme() == Theme::Dark { DARK } else { LIGHT }
}

/// `c` at the given opacity (0-255), for tinted chips and highlights.
pub fn tint(c: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha)
}

fn visuals(p: &Palette, dark: bool) -> Visuals {
    let mut v = if dark { Visuals::dark() } else { Visuals::light() };
    v.panel_fill = p.bg;
    v.window_fill = p.card;
    v.window_stroke = Stroke::new(1.0, p.border);
    v.window_corner_radius = CornerRadius::same(14);
    v.menu_corner_radius = CornerRadius::same(10);
    v.window_shadow = Shadow { offset: [0, 10], blur: 30, spread: 0, color: Color32::from_black_alpha(if dark { 140 } else { 45 }) };
    v.popup_shadow = Shadow { offset: [0, 6], blur: 16, spread: 0, color: Color32::from_black_alpha(if dark { 110 } else { 35 }) };
    v.extreme_bg_color = p.log_bg;
    v.faint_bg_color = p.raised;
    v.code_bg_color = p.raised;
    v.hyperlink_color = p.accent;
    v.warn_fg_color = p.warning;
    v.error_fg_color = p.danger;
    v.selection.bg_fill = tint(p.accent, if dark { 90 } else { 70 });
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.slider_trailing_fill = true;

    let r = CornerRadius::same(8);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.card;
    w.noninteractive.weak_bg_fill = p.card;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    w.noninteractive.corner_radius = r;

    w.inactive.bg_fill = p.raised;
    w.inactive.weak_bg_fill = p.raised;
    w.inactive.bg_stroke = Stroke::new(1.0, p.border);
    w.inactive.fg_stroke = Stroke::new(1.0, p.text);
    w.inactive.corner_radius = r;

    w.hovered.bg_fill = p.raised;
    w.hovered.weak_bg_fill = tint(p.accent, if dark { 40 } else { 28 });
    w.hovered.bg_stroke = Stroke::new(1.0, tint(p.accent, 160));
    w.hovered.fg_stroke = Stroke::new(1.5, p.text);
    w.hovered.corner_radius = r;
    w.hovered.expansion = 0.0;

    w.active.bg_fill = p.accent;
    w.active.weak_bg_fill = tint(p.accent, if dark { 70 } else { 50 });
    w.active.bg_stroke = Stroke::new(1.0, p.accent);
    w.active.fg_stroke = Stroke::new(1.5, p.text);
    w.active.corner_radius = r;
    w.active.expansion = 0.0;

    w.open = w.active;
    v
}

/// Try a few font files and return the bytes of the first that exists.
fn first_font(candidates: &[&str]) -> Option<Vec<u8>> {
    candidates.iter().find_map(|p| std::fs::read(p).ok())
}

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let f = |name: &str| format!("{windir}\\Fonts\\{name}");
    let regular = first_font(&[&f("segoeui.ttf"), "/System/Library/Fonts/SFNS.ttf"]);
    let bold = first_font(&[&f("seguisb.ttf"), &f("segoeuib.ttf")]);
    let mono = first_font(&[&f("CascadiaMono.ttf"), &f("consola.ttf"), "/System/Library/Fonts/SFNSMono.ttf"]);

    let mut add = |key: &str, bytes: Option<Vec<u8>>, family: FontFamily| {
        if let Some(b) = bytes {
            fonts.font_data.insert(key.into(), Arc::new(FontData::from_owned(b)));
            fonts.families.entry(family).or_default().insert(0, key.into());
        }
    };
    add("ui", regular, FontFamily::Proportional);
    add("mono", mono, FontFamily::Monospace);
    // "bold" family: the semibold UI font if present, then the regular stack.
    let mut bold_stack = Vec::new();
    if let Some(b) = bold {
        fonts.font_data.insert("ui-bold".into(), Arc::new(FontData::from_owned(b)));
        bold_stack.push("ui-bold".to_string());
    }
    bold_stack.extend(fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
    fonts.families.insert(bold_family(), bold_stack);
    ctx.set_fonts(fonts);
}

pub fn bold_family() -> FontFamily {
    FontFamily::Name("bold".into())
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, bold_family())
}

pub fn install(ctx: &egui::Context) {
    install_fonts(ctx);
    ctx.set_visuals_of(Theme::Dark, visuals(&DARK, true));
    ctx.set_visuals_of(Theme::Light, visuals(&LIGHT, false));
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(12.0, 6.0);
        s.spacing.interact_size.y = 30.0;
        s.spacing.slider_width = 200.0;
        s.spacing.slider_rail_height = 6.0;
        s.text_styles.insert(TextStyle::Heading, bold(20.0));
        s.text_styles.insert(TextStyle::Body, FontId::new(14.5, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Button, FontId::new(14.5, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Small, FontId::new(12.0, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace));
    });
}

/// Rounded tinted label, e.g. "Trail masked" / "Clean" / "Failed".
pub fn chip(ui: &mut egui::Ui, text: &str, color: Color32) {
    let galley = ui.painter().layout_no_wrap(text.to_string(), bold(12.0), color);
    let size = galley.size() + egui::vec2(16.0, 6.0);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().rect_filled(rect, egui::CornerRadius::same((size.y / 2.0) as u8), tint(color, 38));
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, color);
}
