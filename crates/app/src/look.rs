//! Colours, type and the few controls the window is made of.

use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, FontTweak, Margin, Response, RichText,
    Stroke, TextStyle, Ui, epaint::text::VariationCoords, vec2,
};

pub const WALL: Color32 = Color32::from_rgb(0x26, 0x34, 0x4f);
pub const WALL_LIT: Color32 = Color32::from_rgb(0x34, 0x47, 0x6b);
pub const LAMP: Color32 = Color32::from_rgb(0xff, 0xc9, 0x4a);
pub const DESK: Color32 = Color32::from_rgb(0xe8, 0xed, 0xf4);
pub const PAPER: Color32 = Color32::WHITE;
pub const INK: Color32 = Color32::from_rgb(0x1a, 0x24, 0x38);
pub const SOFT: Color32 = Color32::from_rgb(0x52, 0x60, 0x7a);
pub const EDGE: Color32 = Color32::from_rgb(0xc3, 0xcd, 0xdc);
pub const BLUE: Color32 = Color32::from_rgb(0x23, 0x4f, 0xb5);
pub const STOP: Color32 = Color32::from_rgb(0xc0, 0x2f, 0x27);

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let blend = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color32::from_rgb(blend(a.r(), b.r()), blend(a.g(), b.g()), blend(a.b(), b.b()))
}

fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    for (name, weight) in [("body", 420.0), ("bold", 700.0)] {
        let tweak = FontTweak {
            coords: VariationCoords::new([(b"wght", weight)]),
            ..FontTweak::default()
        };
        let data = FontData::from_static(include_bytes!("../assets/AtkinsonHyperlegibleNext.ttf")).tweak(tweak);
        fonts.font_data.insert(name.into(), Arc::new(data));
    }
    // The built-in fonts stay behind ours for symbols we do not have.
    let fallback = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    for (family, first) in [(FontFamily::Proportional, "body"), (bold(), "bold")] {
        let list = std::iter::once(first.to_owned())
            .chain(fallback.iter().cloned())
            .collect();
        fonts.families.insert(family, list);
    }
    ctx.set_fonts(fonts);
    ctx.set_theme(egui::Theme::Light);

    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Heading, FontId::new(23.0, bold())),
            (TextStyle::Body, FontId::new(16.0, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(16.0, bold())),
            (TextStyle::Small, FontId::new(14.0, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace)),
        ]
        .into();
        style.spacing.item_spacing = vec2(10.0, 8.0);
        style.spacing.button_padding = vec2(16.0, 9.0);
        style.interaction.selectable_labels = false;
        let visuals = &mut style.visuals;
        visuals.override_text_color = Some(INK);
        visuals.panel_fill = DESK;
        visuals.window_fill = PAPER;
        visuals.selection.bg_fill = Color32::from_rgb(0xc9, 0xd8, 0xf7);
        for (state, fill, edge) in [
            (&mut visuals.widgets.inactive, PAPER, EDGE),
            (&mut visuals.widgets.hovered, Color32::from_rgb(0xf3, 0xf6, 0xfb), SOFT),
            (&mut visuals.widgets.active, Color32::from_rgb(0xdd, 0xe5, 0xf1), INK),
            (&mut visuals.widgets.open, PAPER, SOFT),
        ] {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
            state.bg_stroke = Stroke::new(1.0, edge);
            state.corner_radius = CornerRadius::same(7);
            state.expansion = 0.0;
        }
    });
}

pub fn heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).heading());
}

pub fn soft(ui: &mut Ui, text: &str) -> Response {
    ui.label(RichText::new(text).small().color(SOFT))
}

/// Text in the bold weight, at any size.
pub fn strong(text: &str, size: f32) -> RichText {
    RichText::new(text).font(FontId::new(size, bold()))
}

/// A filled button for the one main action on a screen.
pub fn main_button(ui: &mut Ui, text: &str, fill: Color32, width: f32, enabled: bool) -> Response {
    let button = egui::Button::new(strong(text, 17.0).color(Color32::WHITE))
        .fill(fill)
        .stroke(Stroke::NONE);
    centred(ui, button, width, enabled)
}

pub fn plain_button(ui: &mut Ui, text: &str, width: f32, enabled: bool) -> Response {
    centred(ui, egui::Button::new(strong(text, 16.0)), width, enabled)
}

/// A row of its own centres the text; in a column it would sit at the left.
fn centred(ui: &mut Ui, button: egui::Button<'_>, width: f32, enabled: bool) -> Response {
    let button = button.min_size(vec2(width, 44.0)).wrap();
    if ui.layout().is_horizontal() {
        return ui.add_enabled(enabled, button);
    }
    ui.horizontal(|ui| ui.add_enabled(enabled, button)).inner
}

/// White paper on the desk.
pub fn paper<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .fill(PAPER)
        .stroke(Stroke::new(1.0, EDGE))
        .corner_radius(8)
        .inner_margin(Margin::symmetric(18, 14))
        .show(ui, add)
        .inner
}

pub fn code_font() -> FontId {
    FontId::new(29.0, bold())
}
