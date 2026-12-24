//! Colours, type and the few controls the window is made of.

use std::sync::Arc;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, FontTweak, Id, Margin, Rect,
    Response, RichText, Sense, Stroke, StrokeKind, TextStyle, Ui, Vec2, WidgetInfo, accesskit::Role,
    epaint::text::VariationCoords, pos2, vec2,
};

use crate::icons::Glyph;

pub const NIGHT: Color32 = Color32::from_rgb(0x1b, 0x1b, 0x1a);
/// The dock's frame.
pub const DOCK: Color32 = Color32::from_rgb(0x27, 0x27, 0x25);
/// The card inside the dock, and other raised things.
pub const CARD: Color32 = Color32::from_rgb(0x30, 0x30, 0x2e);
pub const HOVER: Color32 = Color32::from_rgb(0x3d, 0x3d, 0x3a);
pub const LINE: Color32 = Color32::from_rgb(0x42, 0x41, 0x3d);
pub const RIM: Color32 = Color32::from_rgb(0x8f, 0x8c, 0x83);
/// Text, and the main buttons.
pub const IVORY: Color32 = Color32::from_rgb(0xf5, 0xf3, 0xec);
const IVORY_LIT: Color32 = Color32::from_rgb(0xd9, 0xd6, 0xcc);
pub const SOFT: Color32 = Color32::from_rgb(0xb3, 0xb0, 0xa6);
pub const CLAY: Color32 = Color32::from_rgb(0xd9, 0x77, 0x57);
/// For the one thing in a prompt that needs a second look.
pub const WARN: Color32 = Color32::from_rgb(0xf2, 0xa0, 0x82);

/// Line height of body text.
const LINE_HEIGHT: f32 = 20.0;

fn family(name: &str) -> FontFamily {
    FontFamily::Name(name.into())
}

/// Figtree at a heavier weight.
pub fn bold(size: f32) -> FontId {
    FontId::new(size, family("bold"))
}

/// Newsreader, for headlines, the words, and everything Claude says.
fn serif(size: f32) -> FontId {
    FontId::new(size, family(if size >= 24.0 { "display" } else { "serif" }))
}

pub fn install(ctx: &egui::Context) {
    const FIGTREE: &[u8] = include_bytes!("../assets/Figtree.ttf");
    const NEWSREADER: &[u8] = include_bytes!("../assets/Newsreader.ttf");
    let mut fonts = FontDefinitions::default();
    // The built-in fonts stay behind ours for symbols we do not have.
    let fallback = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    for (name, file, coords) in [
        ("body", FIGTREE, VariationCoords::new([(b"wght", 400.0)])),
        ("bold", FIGTREE, VariationCoords::new([(b"wght", 600.0)])),
        (
            "serif",
            NEWSREADER,
            VariationCoords::new([(b"wght", 400.0), (b"opsz", 18.0)]),
        ),
        (
            "display",
            NEWSREADER,
            VariationCoords::new([(b"wght", 400.0), (b"opsz", 48.0)]),
        ),
    ] {
        let tweak = FontTweak {
            coords,
            ..FontTweak::default()
        };
        fonts
            .font_data
            .insert(name.into(), Arc::new(FontData::from_static(file).tweak(tweak)));
        let list = std::iter::once(name.to_owned())
            .chain(fallback.iter().cloned())
            .collect();
        let target = if name == "body" {
            FontFamily::Proportional
        } else {
            family(name)
        };
        fonts.families.insert(target, list);
    }
    ctx.set_fonts(fonts);
    ctx.set_theme(egui::Theme::Dark);

    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Heading, serif(32.0)),
            (TextStyle::Body, FontId::new(15.0, FontFamily::Proportional)),
            (TextStyle::Button, bold(15.0)),
            (TextStyle::Small, FontId::new(13.0, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace)),
        ]
        .into();
        style.spacing.item_spacing = vec2(8.0, 8.0);
        style.interaction.selectable_labels = false;
        style.spacing.scroll = egui::style::ScrollStyle::thin();
        let visuals = &mut style.visuals;
        visuals.override_text_color = Some(IVORY);
        visuals.panel_fill = NIGHT;
        visuals.window_fill = CARD;
        visuals.window_stroke = Stroke::new(1.0, LINE);
        visuals.extreme_bg_color = NIGHT;
        for (state, fill, edge) in [
            (&mut visuals.widgets.inactive, CARD, LINE),
            (&mut visuals.widgets.hovered, HOVER, RIM),
            (&mut visuals.widgets.active, HOVER, IVORY),
            (&mut visuals.widgets.open, HOVER, LINE),
        ] {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
            state.bg_stroke = Stroke::new(1.0, edge);
            state.corner_radius = CornerRadius::same(10);
            state.expansion = 0.0;
        }
    });
}

/// Where this frame's lines of text are, so that nothing decorative is ever
/// drawn over or right behind them.
#[derive(Clone, Default)]
struct Words(Vec<Rect>);

pub fn take_words(ctx: &egui::Context) -> Vec<Rect> {
    ctx.data_mut(|d| std::mem::take(&mut d.get_temp_mut_or_default::<Words>(Id::NULL).0))
}

/// A label that remembers where its lines are.
pub fn words(ui: &mut Ui, text: impl Into<egui::WidgetText>) -> Response {
    let text = text.into();
    let said = text.text().to_owned();
    let (at, galley, response) = egui::Label::new(text).wrap().layout_in_ui(ui);
    response.widget_info(|| WidgetInfo::labeled(Role::Label, ui.is_enabled(), &said));
    let clip = ui.clip_rect();
    ui.data_mut(|d| {
        let list = d.get_temp_mut_or_default::<Words>(Id::NULL);
        for row in &galley.rows {
            let line = row.rect().translate(at.to_vec2()).intersect(clip);
            if line.is_positive() {
                list.0.push(line);
            }
        }
    });
    if ui.is_rect_visible(response.rect) {
        ui.painter().galley(at, galley, IVORY);
    }
    response
}

pub fn heading(ui: &mut Ui, text: &str) {
    balanced(
        ui,
        RichText::new(text)
            .heading()
            .extra_letter_spacing(-0.3)
            .line_height(Some(37.0)),
    );
}

/// Wraps into lines of similar length, so that no single word is left alone
/// on the last one.
pub fn balanced(ui: &mut Ui, text: RichText) -> Response {
    let full = ui.available_width();
    let rows = |ui: &Ui, width: f32| wrapped(ui, text.clone(), width).rows.len();
    let most = rows(ui, full);
    let (mut narrow, mut wide) = (full / 2.0, full);
    if (2..=3).contains(&most) {
        for _ in 0..7 {
            let middle = f32::midpoint(narrow, wide);
            if rows(ui, middle) > most {
                narrow = middle;
            } else {
                wide = middle;
            }
        }
    }
    ui.scope(|ui| {
        ui.set_max_width(wide.ceil());
        words(ui, text)
    })
    .inner
}

/// The voice Claude speaks in.
pub fn voice(text: &str, size: f32) -> RichText {
    RichText::new(text)
        .font(serif(size))
        .line_height(Some((size * 1.38).round()))
}

pub fn body(text: &str) -> RichText {
    RichText::new(text).size(14.0).line_height(Some(LINE_HEIGHT))
}

/// Text in the heavier weight, at any size.
pub fn strong(text: &str, size: f32) -> RichText {
    RichText::new(text)
        .font(bold(size))
        .line_height(Some((size * 1.36).round()))
}

pub fn soft(ui: &mut Ui, text: &str) -> Response {
    words(ui, body(text).color(SOFT))
}

pub fn small(ui: &mut Ui, text: &str) -> Response {
    words(ui, RichText::new(text).small().line_height(Some(18.0)).color(SOFT))
}

pub fn rule(ui: &mut Ui) {
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(line, 0.0, LINE);
}

fn focus_ring(ui: &Ui, response: &Response, rect: Rect, radius: u8) {
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(2.0),
            radius + 2,
            Stroke::new(2.0, IVORY),
            StrokeKind::Outside,
        );
    }
}

fn wrapped(ui: &Ui, text: RichText, width: f32) -> Arc<egui::Galley> {
    egui::WidgetText::from(text).into_galley(ui, Some(egui::TextWrapMode::Wrap), width, TextStyle::Button)
}

/// A filled button. Every choice on a screen gets the same weight, so the
/// window never steers anyone towards yes.
pub fn main_button(ui: &mut Ui, text: &str, glyph: Option<Glyph>, width: f32, enabled: bool) -> Response {
    ui.add_enabled_ui(enabled, |ui| {
        let gap = if glyph.is_some() { 24.0 } else { 0.0 };
        let galley = wrapped(ui, strong(text, 15.0).color(NIGHT), width - 24.0 - gap);
        let size = vec2(width, (galley.size().y + 20.0).max(46.0));
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), text));
        let fill = if response.is_pointer_button_down_on() {
            SOFT
        } else if response.hovered() {
            IVORY_LIT
        } else {
            IVORY
        };
        ui.painter().rect_filled(rect, 12, fill);
        let left = rect.center().x - (galley.size().x + gap) / 2.0;
        if let Some(glyph) = glyph {
            glyph.paint(ui.painter(), pos2(left, rect.center().y - 8.0), Stroke::new(1.7, NIGHT));
        }
        let at = pos2(left + gap, rect.center().y - galley.size().y / 2.0);
        ui.painter().galley(at, galley, NIGHT);
        focus_ring(ui, &response, rect, 12);
        response
    })
    .inner
}

/// Two main buttons side by side, equally big.
pub fn pair(ui: &mut Ui, yes: &str, no: &str, enabled: bool) -> (bool, bool) {
    ui.horizontal(|ui| {
        let half = (ui.available_width() - 8.0) / 2.0;
        let yes = main_button(ui, yes, Some(Glyph::Tick), half, enabled).clicked();
        let no = main_button(ui, no, Some(Glyph::Cross), half, enabled).clicked();
        (yes, no)
    })
    .inner
}

/// An outlined button for one of several answers.
pub fn choice_button(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    ui.add_enabled_ui(enabled, |ui| {
        let width = ui.available_width();
        let galley = wrapped(ui, strong(text, 15.0), width - 28.0);
        let (rect, response) = ui.allocate_exact_size(vec2(width, galley.size().y + 24.0), Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), text));
        let (fill, edge) = if response.hovered() { (HOVER, SOFT) } else { (CARD, RIM) };
        ui.painter()
            .rect(rect, 12, fill, Stroke::new(1.0, edge), StrokeKind::Inside);
        ui.painter().galley(rect.min + vec2(14.0, 12.0), galley, IVORY);
        focus_ring(ui, &response, rect, 12);
        response
    })
    .inner
}

/// A quiet button that is only text.
pub fn quiet_button(ui: &mut Ui, text: &str, width: f32, enabled: bool) -> Response {
    ui.add_enabled_ui(enabled, |ui| {
        let (rect, response) = ui.allocate_exact_size(vec2(width, 34.0), Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), text));
        let colour = if response.hovered() {
            ui.painter().rect_filled(rect, 10, HOVER);
            IVORY
        } else {
            SOFT
        };
        ui.painter()
            .text(rect.center(), Align2::CENTER_CENTER, text, bold(14.0), colour);
        focus_ring(ui, &response, rect, 10);
        response
    })
    .inner
}

/// A full-width row with a small drawing in front.
pub fn row_button(ui: &mut Ui, glyph: Glyph, text: &str) -> Response {
    let galley = wrapped(ui, strong(text, 14.0), ui.available_width() - 28.0);
    let size = vec2(ui.available_width(), (galley.size().y + 18.0).max(40.0));
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), text));
    let wide = rect.expand2(vec2(8.0, 0.0));
    if response.hovered() {
        ui.painter().rect_filled(wide, 10, HOVER);
    }
    glyph.paint(
        ui.painter(),
        pos2(rect.left(), rect.center().y - 8.0),
        Stroke::new(1.3, SOFT),
    );
    let at = pos2(rect.left() + 28.0, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(at, galley, IVORY);
    focus_ring(ui, &response, wide, 10);
    response
}

/// Words on the left, a switch on the right.
pub fn switch(ui: &mut Ui, on: &mut bool, text: &str) {
    let (rect, mut response) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| WidgetInfo::selected(Role::CheckBox, ui.is_enabled(), *on, text));
    let wide = rect.expand2(vec2(8.0, 0.0));
    if response.hovered() {
        ui.painter().rect_filled(wide, 10, HOVER);
    }
    let (left, right) = (rect.left_center(), rect.right_center());
    ui.painter()
        .text(left, Align2::LEFT_CENTER, text, FontId::proportional(14.0), IVORY);
    let word = if *on { "On" } else { "Off" };
    ui.painter().text(
        right - vec2(46.0, 0.0),
        Align2::RIGHT_CENTER,
        word,
        FontId::proportional(13.0),
        SOFT,
    );
    let slide = ui.ctx().animate_bool_with_time(response.id, *on, 0.16);
    let track = Rect::from_center_size(right - vec2(18.0, 0.0), vec2(36.0, 20.0));
    ui.painter().rect(
        track,
        10,
        CARD.lerp_to_gamma(IVORY, slide),
        Stroke::new(1.5, RIM.lerp_to_gamma(IVORY, slide)),
        StrokeKind::Inside,
    );
    let knob = pos2(track.left() + 10.0 + 16.0 * slide, track.center().y);
    ui.painter().circle_filled(knob, 5.5, SOFT.lerp_to_gamma(NIGHT, slide));
    focus_ring(ui, &response, wide, 10);
}

/// One of several options, with a line that explains it.
pub fn option(ui: &mut Ui, chosen: bool, title: &str, text: &str) -> Response {
    let width = ui.available_width();
    let explain = wrapped(
        ui,
        RichText::new(text).small().line_height(Some(18.0)).color(SOFT),
        width - 42.0,
    );
    let size = vec2(width, 36.0 + explain.size().y);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::RadioButton, ui.is_enabled(), chosen, title));
    ui.ctx()
        .accesskit_node_builder(response.id, |node| node.set_description(text.to_owned()));
    if chosen || response.hovered() {
        ui.painter()
            .rect_filled(rect, 10, if chosen { HOVER } else { HOVER.gamma_multiply(0.6) });
    }
    let ring = rect.min + vec2(16.0, 18.0);
    if chosen {
        ui.painter().circle_filled(ring, 8.0, IVORY);
        ui.painter().circle_filled(ring, 3.0, NIGHT);
    } else {
        ui.painter().circle_stroke(ring, 7.25, Stroke::new(1.5, RIM));
    }
    ui.painter().text(
        rect.min + vec2(34.0, 18.0),
        Align2::LEFT_CENTER,
        title,
        bold(14.0),
        IVORY,
    );
    ui.painter().galley(rect.min + vec2(34.0, 28.0), explain, SOFT);
    focus_ring(ui, &response, rect, 10);
    response
}

/// Exactly what will run, in a dark block.
pub fn mono(ui: &mut Ui, text: &str) {
    egui::Frame::new()
        .fill(NIGHT)
        .corner_radius(12)
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(RichText::new(text).monospace().line_height(Some(18.0))).wrap());
        });
}

/// The size of the drawing for "how close is the helper".
pub const LINK: Vec2 = vec2(30.0, 16.0);

/// How the PC and the helper stand to each other.
#[derive(Clone, Copy, PartialEq)]
pub enum Nearness {
    Apart,
    Asking,
    Joined,
}

/// The PC is a square, the helper a circle. Apart, near or joined: the shape
/// says it, not just the colour.
pub fn link(ui: &mut Ui, nearness: Nearness) {
    let (rect, _) = ui.allocate_exact_size(LINK, Sense::hover());
    let painter = ui.painter();
    let pc = Rect::from_min_size(rect.min + vec2(1.0, 1.0), vec2(14.0, 14.0));
    let helper = rect.min + vec2(24.5, 8.0);
    painter.rect_filled(pc, 4, IVORY);
    match nearness {
        Nearness::Apart => {
            let dot = |n: u8| {
                let turn = f32::from(n) * std::f32::consts::TAU / 8.0;
                helper + Vec2::angled(turn) * 4.3
            };
            for n in 0..8 {
                painter.circle_filled(dot(n), 0.85, SOFT);
            }
        }
        Nearness::Asking => {
            painter.circle_filled(helper, 5.0, CLAY);
        }
        Nearness::Joined => {
            painter.line_segment([pc.right_center(), helper], Stroke::new(2.0, IVORY));
            painter.circle_filled(helper, 5.0, IVORY);
        }
    }
}
