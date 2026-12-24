//! The friend's window.
//!
//! The top of the window is what is being said, in Claude's own voice where
//! Claude speaks. The dock at the bottom always holds the next thing to do:
//! the words, the request, the controls or the question.
//!
//! Everything it shows comes from a [`View`], and every click goes through
//! [`Backend`], so tests can draw any situation without a connection.

use std::sync::Arc;
use std::time::{Duration, Instant};

use deskside_core::clean;
use deskside_core::protocol::{Access, Mode};
use deskside_host::engine::{Answer, Ask, Engine, Phase, Prompt, View};
use deskside_host::feed::{Entry, Icon, Status};
use deskside_host::risk::Kind;
use eframe::egui::{
    self, Align, CornerRadius, Frame, Layout, Margin, Popup, PopupCloseBehavior, Rect, RectAlign, RichText, ScrollArea,
    Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder, UserAttentionType, ViewportCommand, WidgetInfo, WindowLevel,
    accesskit::Role, pos2, vec2,
};

use crate::icons::Glyph;
use crate::look::{
    self, CARD, CLAY, DOCK, HOVER, IVORY, LINE, NIGHT, Nearness, SOFT, WARN, balanced, body, choice_button, heading,
    main_button, mono, option, pair, quiet_button, row_button, rule, small, soft, strong, switch, voice, words,
};
use crate::sky::Sky;
use crate::stage::{Cheer, Scene, Stage};

/// Between the dock and the window's edge.
const EDGE: f32 = 8.0;
/// The line at the top of the dock that says who is connected.
const STRIP: f32 = 41.0;
/// Around the card inside the dock.
const RIM: f32 = 3.0;
const PAD: f32 = 16.0;
/// How long the dock takes to change its shape.
const CHANGE: f32 = 0.34;
/// New prompts ignore clicks this long, so a click meant for something else
/// cannot say yes.
const ARMING: Duration = Duration::from_millis(700);

pub trait Backend {
    fn view(&self) -> View;
    fn allow(&self, mode: Mode);
    fn decline(&self);
    fn answer(&self, prompt: u64, answer: Answer);
    fn set_access(&self, access: Access);
    fn stop(&self);
    fn new_code(&self);
    fn undo_all(&self);
    fn undo_earlier(&self);
    fn show_report(&self);
    fn dismiss_notice(&self);
    /// Nudges a mouse that rests on the window, so that the window notices it.
    /// Returns whether there was one to nudge.
    fn find_pointer(&self) -> bool;
}

impl Backend for Arc<Engine> {
    fn view(&self) -> View {
        Engine::view(self)
    }
    fn allow(&self, mode: Mode) {
        Engine::allow(self, mode);
    }
    fn decline(&self) {
        Engine::decline(self);
    }
    fn answer(&self, prompt: u64, answer: Answer) {
        Engine::answer(self, prompt, answer);
    }
    fn set_access(&self, access: Access) {
        Engine::set_access(self, access);
    }
    fn stop(&self) {
        Engine::stop(self);
    }
    fn new_code(&self) {
        Engine::new_code(self);
    }
    fn undo_all(&self) {
        let engine = Arc::clone(self);
        std::thread::spawn(move || engine.undo_all());
    }
    fn undo_earlier(&self) {
        let engine = Arc::clone(self);
        std::thread::spawn(move || engine.undo_earlier());
    }
    fn show_report(&self) {
        let engine = Arc::clone(self);
        std::thread::spawn(move || {
            engine
                .save_report()
                .and_then(|page| deskside_host::desktop::open(&page.to_string_lossy()))
        });
    }
    fn dismiss_notice(&self) {
        Engine::dismiss_notice(self);
    }
    fn find_pointer(&self) -> bool {
        deskside_host::desktop::remind_window_of_pointer()
    }
}

pub struct App<B> {
    backend: B,
    mode: Mode,
    /// The prompt on screen and when it appeared.
    shown: Option<(Question, Instant)>,
    copied: Option<Instant>,
    raised: bool,
    nudged: bool,
    sky: Sky,
    stage: Stage,
    /// How many things were finished, to notice the next one.
    finished: usize,
    /// Whether things may move by themselves.
    motion: bool,
    /// Seconds of work per picture, smoothed.
    effort: f32,
    clock: f64,
    dock: Dock,
}

/// The dock grows and shrinks from the shape it had a moment ago.
#[derive(Default)]
struct Dock {
    from: f32,
    /// The height of what is in it now, if it has been measured.
    to: Option<f32>,
    since: f64,
}

impl Dock {
    fn height(&self, now: f64) -> f32 {
        let to = self.to.unwrap_or(0.0);
        #[expect(clippy::cast_possible_truncation, reason = "a moment ago")]
        let passed = ((now - self.since) as f32 / CHANGE).clamp(0.0, 1.0);
        egui::lerp(self.from..=to, 1.0 - (1.0 - passed).powi(3))
    }

    /// Takes the measured height. True if it was not known before.
    fn measured(&mut self, height: f32, now: f64, calm: bool) -> bool {
        if self.to.is_some_and(|to| (to - height).abs() < 0.5) {
            return false;
        }
        self.from = if calm || self.to.is_none() {
            height
        } else {
            self.height(now)
        };
        self.to = Some(height);
        self.since = now;
        true
    }
}

/// What the friend is being asked, to notice when it changes.
#[derive(Clone, PartialEq)]
enum Question {
    Connect(String),
    Prompt(u64),
}

impl<B: Backend> App<B> {
    /// With `motion` off the snow lies still, for people who turned
    /// animations off and for PCs that would find them hard work.
    pub fn new(ctx: &egui::Context, backend: B, motion: bool) -> Self {
        look::install(ctx);
        Self {
            backend,
            mode: Mode::AskFirst,
            shown: None,
            copied: None,
            raised: false,
            nudged: false,
            sky: Sky::new(),
            stage: Stage::new(),
            finished: 0,
            motion,
            effort: 0.0,
            clock: 0.0,
            dock: Dock::default(),
        }
    }

    #[cfg(test)]
    pub fn stage(&self) -> &Stage {
        &self.stage
    }

    /// Keeps the window in front while it needs an answer.
    fn attention(&mut self, ctx: &egui::Context, view: &View) {
        let question = match (&view.phase, &view.prompt) {
            (Phase::Knocking { number, .. }, _) => Some(Question::Connect(number.clone())),
            (Phase::Connected { .. }, Some(prompt)) => Some(Question::Prompt(prompt.id)),
            _ => None,
        };
        if question != self.shown.as_ref().map(|(q, _)| q.clone()) {
            if matches!(question, Some(Question::Connect(_))) {
                // Start from what the friend chose last, not from an old click.
                self.mode = view.access.mode;
            }
            if question.is_some() {
                ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(UserAttentionType::Critical));
                ctx.request_repaint_after(ARMING);
            }
            self.shown = question.map(|q| (q, Instant::now()));
        }
        if self.raised != self.shown.is_some() {
            self.raised = self.shown.is_some();
            ctx.send_viewport_cmd(ViewportCommand::WindowLevel(if self.raised {
                WindowLevel::AlwaysOnTop
            } else {
                WindowLevel::Normal
            }));
        }
    }

    fn armed(&self) -> bool {
        self.shown.as_ref().is_some_and(|(_, since)| since.elapsed() >= ARMING)
    }

    // What the dock holds.

    /// Fills the dock's card. `room` is how tall it may become.
    fn card(&mut self, ui: &mut Ui, view: &View, room: f32) {
        match (&view.phase, &view.code) {
            (Phase::Waiting, Some(code)) => self.waiting(ui, view, code),
            (Phase::Knocking { name, .. }, _) => self.knocking(ui, name, room),
            (Phase::Connected { .. }, _) => match &view.prompt {
                Some(prompt) => {
                    self.prompt(ui, prompt, view.waiting_prompts, room - 58.0);
                    self.controls(ui, view.access);
                }
                None => self.settings(ui, view),
            },
            (Phase::Interrupted { .. }, _) => {
                self.aftermath(ui, view);
                if main_button(ui, "Stop", None, ui.available_width(), true).clicked() {
                    self.backend.stop();
                }
            }
            (Phase::Left { .. }, _) => {
                self.aftermath(ui, view);
                if main_button(ui, "Finish", None, ui.available_width(), true).clicked() {
                    self.backend.stop();
                }
            }
            (Phase::Ended, _) => {
                self.aftermath(ui, view);
                if main_button(ui, "Get new words", None, ui.available_width(), true).clicked() {
                    self.backend.new_code();
                }
            }
            _ => {}
        }
    }

    fn waiting(&mut self, ui: &mut Ui, view: &View, code: &str) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(10.0, 0.0);
            for word in code.split('-') {
                ui.add(egui::Label::new(voice(word, 36.0).line_height(Some(43.0))).extend());
            }
        });
        ui.add_space(8.0);
        let copied = self.copied.is_some_and(|t| t.elapsed() < Duration::from_secs(3));
        let (text, glyph) = if copied {
            ("Copied. Now paste it in your chat.", Glyph::Tick)
        } else {
            ("Copy the words", Glyph::Copy)
        };
        if main_button(ui, text, Some(glyph), ui.available_width(), true).clicked() {
            ui.copy_text(code.to_owned());
            self.copied = Some(Instant::now());
            ui.request_repaint_after(Duration::from_secs(3));
        }
        if view.undoable > 0 {
            if row_button(ui, Glyph::Undo, &undo_text(view.undoable)).clicked() {
                self.backend.undo_all();
            }
        } else if let Some(earlier) = &view.earlier {
            let files = if earlier.changes == 1 {
                "1 file".to_owned()
            } else {
                format!("{} files", earlier.changes)
            };
            if row_button(ui, Glyph::Undo, &format!("Undo changes from {}", earlier.day))
                .on_hover_text(format!("Puts back {files} the way they were."))
                .clicked()
            {
                self.backend.undo_earlier();
            }
        }
    }

    fn knocking(&mut self, ui: &mut Ui, name: &str, room: f32) {
        let armed = self.armed();
        // The buttons stay in view on small screens; the text scrolls.
        scrolling(ui, room - 60.0, |ui| {
            ui.label(body(&format!("{name} and Claude, an AI made by Anthropic, will be able to see your screen and files. Close anything private first.")).color(SOFT));
            ui.add_space(4.0);
            ui.label(strong("What may Claude do?", 14.0));
            modes(ui, &mut self.mode);
        });
        ui.add_space(4.0);
        let (yes, no) = pair(ui, "Allow", "No", armed);
        if yes {
            self.backend.allow(self.mode);
        } else if no {
            self.backend.decline();
        }
    }

    fn settings(&self, ui: &mut Ui, view: &View) {
        let mut new = view.access;
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add_space(-6.0);
        switch(ui, &mut new.screen, "See my screen");
        switch(ui, &mut new.control, "Use my mouse and keyboard");
        if new != view.access {
            self.backend.set_access(new);
        }
        if view.undoable > 0 && row_button(ui, Glyph::Undo, &undo_text(view.undoable)).clicked() {
            self.backend.undo_all();
        }
        ui.add_space(8.0);
        self.controls(ui, view.access);
    }

    /// The bottom row of the dock while someone is connected. Stop never
    /// moves, whatever happens above it.
    fn controls(&self, ui: &mut Ui, access: Access) {
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 58.0 - PAD), Sense::hover());
        let row = Rect::from_min_max(row.min, pos2(row.right(), row.top() + 58.0)).expand2(vec2(PAD, 0.0));
        ui.painter().hline(row.x_range(), row.top(), Stroke::new(1.0, LINE));
        let middle = row.top() + 29.0;

        let stop = {
            let text = ui.painter().layout_no_wrap("Stop".into(), look::bold(15.0), IVORY);
            let size = vec2(text.size().x + 64.0, 40.0);
            let rect = Rect::from_min_size(pos2(row.right() - 8.0 - size.x, middle - 20.0), size);
            let response = ui.interact(rect, ui.scope_id().with("stop"), Sense::click());
            response.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Stop"));
            if response.hovered() || response.has_focus() {
                ui.painter().rect_filled(rect, 20, HOVER);
            }
            let at = pos2(rect.left() + 14.0, middle - text.size().y / 2.0);
            ui.painter().galley(at, text, IVORY);
            let round = pos2(rect.right() - 20.0, middle);
            ui.painter().circle_filled(round, 20.0, IVORY);
            ui.painter()
                .rect_filled(Rect::from_center_size(round, vec2(12.0, 12.0)), 3, NIGHT);
            response
        };
        if stop.clicked() {
            self.backend.stop();
        }

        let title = title_of(access.mode);
        let text = ui.painter().layout_no_wrap(title.into(), look::bold(14.0), IVORY);
        let size = vec2(text.size().x + 38.0, 36.0);
        let rect = Rect::from_min_size(pos2(row.left() + 8.0, middle - 18.0), size);
        let button = ui.interact(rect, ui.scope_id().with("mode"), Sense::click());
        button.widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, title));
        let open = Popup::is_id_open(ui, Popup::default_response_id(&button));
        if open || button.hovered() || button.has_focus() {
            ui.painter().rect_filled(rect, 10, HOVER);
        }
        let at = pos2(rect.left() + 8.0, middle - text.size().y / 2.0);
        ui.painter().galley(at, text, IVORY);
        let arrow = pos2(rect.right() - 24.0, middle - 8.0);
        Glyph::Down.paint(ui.painter(), arrow, Stroke::new(1.3, IVORY));
        let mut new = access;
        Popup::menu(&button)
            .align(RectAlign::TOP_START)
            .gap(10.0)
            .width(row.width() - 24.0)
            .close_behavior(PopupCloseBehavior::CloseOnClick)
            .frame(
                Frame::popup(ui.style())
                    .fill(CARD)
                    .stroke(Stroke::new(1.0, look::RIM.gamma_multiply(0.6)))
                    .corner_radius(CornerRadius::same(16))
                    .inner_margin(Margin::symmetric(8, 12)),
            )
            .show(|ui| {
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.label(strong("What may Claude do?", 14.0));
                });
                modes(ui, &mut new.mode);
            });
        if new != access {
            self.backend.set_access(new);
        }
    }

    fn prompt(&mut self, ui: &mut Ui, prompt: &Prompt, waiting: usize, room: f32) {
        match &prompt.ask {
            Ask::Approve {
                title,
                detail,
                why,
                kind,
                always,
                lasting,
            } => {
                let facts = Facts {
                    title,
                    detail: detail.as_deref(),
                    why: why.as_deref(),
                    kind: *kind,
                    always: *always,
                    lasting: *lasting,
                    waiting,
                };
                self.approval(ui, prompt.id, &facts, room);
            }
            Ask::Question { text, choices } => self.question(ui, prompt.id, text, choices, room),
        }
        ui.add_space(4.0);
    }

    /// The question comes first and scrolls together with its answers, so it
    /// can never be pushed out of sight by them.
    fn question(&mut self, ui: &mut Ui, id: u64, text: &str, choices: &[String], room: f32) {
        let armed = self.armed();
        scrolling(ui, room, |ui| {
            small(ui, "Claude asks");
            balanced(ui, voice(text, 22.0));
            ui.add_space(4.0);
            for (index, choice) in choices.iter().enumerate() {
                if choice_button(ui, choice, armed).clicked() {
                    self.stage.cheer(Cheer::Yes);
                    self.backend.answer(id, Answer::Choice(index));
                }
            }
            if quiet_button(ui, "Skip this question", ui.available_width(), armed).clicked() {
                self.backend.answer(id, Answer::No);
            }
        });
    }

    fn approval(&mut self, ui: &mut Ui, id: u64, facts: &Facts<'_>, room: f32) {
        let armed = self.armed();
        let offer_all = facts.lasting;
        let buttons = if offer_all { 104.0 } else { 62.0 };
        scrolling(ui, room - buttons, |ui| {
            small(ui, "Claude asks");
            balanced(ui, voice(facts.title, 22.0));
            if facts.kind == Kind::Control {
                ui.label(body("Claude can then click and type by itself. When you touch the mouse, it waits. You can turn this off at any time.").color(SOFT));
            }
            if let Some(why) = facts.why.filter(|why| *why != facts.title) {
                ui.label(body(why).color(SOFT));
            }
            if let Some(always) = facts.always {
                ui.label(strong(always, 14.0).color(WARN));
            }
            if let Some(detail) = facts.detail {
                small(ui, "Exactly this:");
                mono(ui, detail);
            }
            if facts.waiting > 1 {
                small(ui, &format!("{} more after this", facts.waiting - 1));
            }
        });
        ui.add_space(4.0);
        let (yes, no) = pair(ui, "Yes", "No", armed);
        if yes {
            self.stage.cheer(Cheer::Yes);
            self.backend.answer(id, Answer::Yes);
        } else if no {
            self.stage.cheer(Cheer::No);
            self.backend.answer(id, Answer::No);
        }
        if offer_all {
            let text = if facts.always.is_some() {
                "Yes, and do not ask about this again".to_owned()
            } else {
                format!("Yes to all {}", facts.kind.plural())
            };
            if quiet_button(ui, &text, ui.available_width(), armed).clicked() {
                self.stage.cheer(Cheer::Yes);
                self.backend.answer(id, Answer::YesToAll);
            }
        }
    }

    /// Undo and the record, for after a session.
    fn aftermath(&self, ui: &mut Ui, view: &View) {
        if view.feed.is_empty() {
            return;
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add_space(-6.0);
        if row_button(ui, Glyph::List, "See everything that happened").clicked() {
            self.backend.show_report();
        }
        if view.undoable > 0 {
            let text = if view.undoable == 1 {
                "Undo Claude's 1 file change".to_owned()
            } else {
                format!("Undo all {} of Claude's file changes", view.undoable)
            };
            if row_button(ui, Glyph::Undo, &text).clicked() {
                self.backend.undo_all();
            }
        }
        ui.add_space(8.0);
    }
}

struct Facts<'a> {
    title: &'a str,
    detail: Option<&'a str>,
    why: Option<&'a str>,
    kind: Kind,
    always: Option<&'a str>,
    lasting: bool,
    waiting: usize,
}

const MODES: [(Mode, &str, &str); 3] = [
    (
        Mode::AskFirst,
        "Ask me before each change",
        "Looking around is fine. You click Yes or No for the rest.",
    ),
    (
        Mode::LetClaudeWork,
        "Let Claude work",
        "Includes your mouse and keyboard. Only asks about serious things.",
    ),
    (Mode::LookOnly, "Just look", "Nothing can be changed."),
];

fn undo_text(changes: usize) -> String {
    match changes {
        0 => "Nothing to undo".to_owned(),
        1 => "Undo 1 change".to_owned(),
        n => format!("Undo {n} changes"),
    }
}

fn title_of(mode: Mode) -> &'static str {
    MODES
        .iter()
        .find(|(m, ..)| *m == mode)
        .map_or("", |(_, title, _)| title)
}

fn modes(ui: &mut Ui, current: &mut Mode) {
    ui.spacing_mut().item_spacing.y = 2.0;
    for (mode, title, text) in MODES {
        if option(ui, *current == mode, title, text).clicked() {
            *current = mode;
        }
    }
}

fn scrolling(ui: &mut Ui, room: f32, add: impl FnOnce(&mut Ui)) {
    ScrollArea::vertical()
        .max_height(room.max(80.0))
        .auto_shrink([false, true])
        .show(ui, add);
}

/// Who is connected: always in words, always in the same place.
fn status(view: &View) -> (Nearness, String, String) {
    let nobody = || (Nearness::Apart, "Nobody is connected.".to_owned(), String::new());
    match &view.phase {
        Phase::Starting => (
            Nearness::Apart,
            "Getting ready.".into(),
            "This takes a few seconds.".into(),
        ),
        Phase::Offline { .. } => (Nearness::Apart, "Cannot connect yet.".into(), "Still trying.".into()),
        Phase::Waiting | Phase::Left { .. } | Phase::Ended => nobody(),
        Phase::Knocking { .. } => (Nearness::Asking, "Nobody is connected yet.".into(), String::new()),
        Phase::Connected { name } => {
            let detail = if view.watched {
                "and watching your screen".into()
            } else {
                match view.connected_for.map(|d| d.as_secs() / 60) {
                    None | Some(0) => "since just now".into(),
                    Some(1) => "for 1 minute".into(),
                    Some(minutes) => format!("for {minutes} minutes"),
                }
            };
            (Nearness::Joined, format!("{name} is connected"), detail)
        }
        Phase::Interrupted { name } => (
            Nearness::Apart,
            format!("Lost {name}."),
            "They can come back for 10 minutes.".into(),
        ),
    }
}

fn scene(view: &View) -> Scene {
    match &view.phase {
        Phase::Knocking { .. } => Scene::Knock,
        Phase::Connected { .. } if view.prompt.is_some() => Scene::Asking,
        // The newest thing that is still going on.
        Phase::Connected { .. } if let Some(entry) = view.feed.iter().rev().find(|e| e.status == Status::Working) => {
            Scene::Working(entry.icon)
        }
        Phase::Connected { .. } => Scene::Idle,
        _ => Scene::Quiet,
    }
}

// What the page above the dock says.

fn page(ui: &mut Ui, view: &View, moving: bool) {
    match &view.phase {
        Phase::Starting => {
            heading(ui, "Getting ready");
            words(ui, voice("Making your private words…", 17.0).color(SOFT));
        }
        Phase::Waiting => {
            heading(ui, "Send these words to your helper");
            words(
                ui,
                voice("Deskside will ask you before anyone connects.", 17.0).color(SOFT),
            );
            ui.add_space(10.0);
            rule(ui);
            ui.add_space(8.0);
            balanced(
                ui,
                strong("Only send them to someone you know, who you asked for help.", 14.0),
            );
            soft(
                ui,
                "Microsoft, your bank and the police never ask for this. If a stranger told you to open Deskside, close this window.",
            );
        }
        Phase::Offline { why } => {
            heading(ui, "Deskside cannot connect");
            words(ui, voice(why, 17.0));
        }
        Phase::Knocking { name, number } => {
            heading(ui, &format!("{name} wants to help"));
            words(
                ui,
                voice(&format!("Does {name} see this number? If not, click No."), 17.0),
            );
            words(ui, voice(number, 84.0).line_height(Some(80.0)));
        }
        Phase::Connected { .. } => feed(ui, view, moving),
        Phase::Interrupted { name } => {
            heading(ui, "The connection dropped");
            words(
                ui,
                voice(
                    &format!("{name}'s internet or yours was interrupted. Nobody can see this PC right now."),
                    19.0,
                ),
            );
            soft(
                ui,
                &format!("If {name} comes back within 10 minutes, they are connected again without asking."),
            );
            done(ui, view);
        }
        Phase::Left { name } => {
            heading(ui, &format!("{name} has left"));
            words(
                ui,
                voice(
                    &format!("Nobody can see this PC now. If {name} comes back, you will be asked again."),
                    19.0,
                ),
            );
            if let Some(code) = &view.code {
                soft(ui, "The words are still:");
                words(ui, voice(&code.replace('-', "  "), 19.0));
            }
            done(ui, view);
        }
        Phase::Ended => {
            heading(ui, "It is over");
            balanced(
                ui,
                voice("Nobody can see or change this PC through Deskside anymore.", 19.0),
            );
            soft(
                ui,
                "Commands that were running have been stopped. You can close this window.",
            );
            done(ui, view);
        }
    }
}

/// What Claude changed, for after a session.
fn done(ui: &mut Ui, view: &View) {
    const MOST: usize = 5;
    let deeds: Vec<&Entry> = view
        .feed
        .iter()
        .filter(|e| e.status == Status::Done && !matches!(e.icon, Icon::Look | Icon::Screen | Icon::Message))
        .collect();
    if !deeds.is_empty() {
        ui.add_space(10.0);
        rule(ui);
        ui.add_space(4.0);
        words(ui, strong("What Claude did", 14.0));
        let mut last = None;
        for entry in &deeds[deeds.len().saturating_sub(MOST)..] {
            step(ui, entry, &mut last, false, true);
        }
        if deeds.len() > MOST {
            soft(ui, &format!("And {} more before that.", deeds.len() - MOST));
        }
    }
    if view.commands > 0 {
        let commands = if view.commands == 1 {
            "1 command".to_owned()
        } else {
            format!("{} commands", view.commands)
        };
        ui.add_space(4.0);
        small(
            ui,
            &format!(
                "Claude ran {commands}. Deskside can undo file changes, but not commands, installed programs or Windows settings."
            ),
        );
    }
}

fn feed(ui: &mut Ui, view: &View, moving: bool) {
    if view.feed.is_empty() {
        let text = "Everything Claude does will be listed here as it happens.";
        words(ui, voice(text, 19.0).color(SOFT));
        return;
    }
    if view.feed_dropped > 0 {
        let older = format!("{} older entries are only in the saved record.", view.feed_dropped);
        small(ui, &older);
    }
    let mut last = None;
    for entry in &view.feed {
        if entry.icon == Icon::Message {
            last = None;
            ui.add_space(4.0);
            words(ui, voice(&entry.title, 19.0)).on_hover_text(clock(entry));
            ui.add_space(4.0);
        } else {
            step(ui, entry, &mut last, moving, false);
        }
    }
}

fn clock(entry: &Entry) -> String {
    entry.time.format("%-I:%M %p").to_string()
}

/// One thing Claude did. Steps in a row are joined by a fine line; `last` is
/// where the step before this one ended.
fn step(ui: &mut Ui, entry: &Entry, last: &mut Option<f32>, moving: bool, brief: bool) {
    let busy = matches!(entry.status, Status::Working | Status::Waiting);
    let row = ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let (mark, _) = ui.allocate_exact_size(vec2(16.0, 20.0), Sense::hover());
        let centre = mark.center();
        if let Some(from) = *last
            && mark.top() - from > 4.0
        {
            ui.painter().vline(
                centre.x,
                from + 2.0..=mark.top() - 1.0,
                Stroke::new(1.0, look::RIM.gamma_multiply(0.5)),
            );
        }
        if busy {
            ui.painter().circle_filled(centre, 5.0, CLAY);
        } else {
            Glyph::of(entry.icon).paint(ui.painter(), centre - vec2(8.0, 8.0), Stroke::new(1.3, SOFT));
        }
        *last = Some(mark.bottom());
        ui.with_layout(Layout::top_down(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let count = if entry.count > 1 {
                format!(" ({} times)", entry.count)
            } else {
                String::new()
            };
            let title = format!("{}{count}", entry.title);
            let title = if busy {
                strong(&title, 14.0)
            } else {
                body(&title).color(if brief { IVORY } else { SOFT })
            };
            words(ui, title).on_hover_text(clock(entry));
            if !brief && let Some(detail) = &entry.detail {
                let lines = || detail.lines().filter(|l| !l.trim().is_empty());
                let short: Vec<String> = lines().take(2).map(|l| clean::truncate(l, 90)).collect();
                let more = if lines().count() > 2 { "\n…" } else { "" };
                let text = RichText::new(format!("{}{more}", short.join("\n")));
                words(ui, text.monospace().size(12.0).color(look::RIM))
                    .on_hover_text(RichText::new(detail).monospace());
            }
            match &entry.status {
                Status::Working => {
                    let verb = if moving { verb(ui) } else { "Working…" };
                    words(ui, voice(verb, 16.0).color(SOFT));
                }
                Status::Waiting => {
                    words(ui, voice("Waiting for your answer", 16.0).color(SOFT));
                }
                Status::Done => {}
                Status::Declined => {
                    small(ui, "You said no");
                }
                Status::Stopped => {
                    small(ui, "Stopped");
                }
                Status::Failed(why) => {
                    small(ui, &format!("Did not work: {why}"));
                }
            }
        });
    });
    if row.response.rect.height() > 24.0 {
        // The line would cross the extra text under this step otherwise.
        *last = last.map(|_| row.response.rect.bottom());
    }
}

/// Lets text that has scrolled up vanish softly at the top.
fn fade_out(ui: &Ui, page: Rect) {
    let mut mesh = egui::Mesh::default();
    for (y, colour) in [(0.0, NIGHT), (8.0, NIGHT), (30.0, NIGHT.gamma_multiply(0.0))] {
        for x in [page.left(), page.right() - 12.0] {
            mesh.colored_vertex(pos2(x, page.top() + y), colour);
        }
    }
    for first in [0, 2] {
        mesh.add_triangle(first, first + 1, first + 2);
        mesh.add_triangle(first + 1, first + 3, first + 2);
    }
    ui.painter().add(mesh);
}

/// Something is happening, in a word that changes every few seconds.
fn verb(ui: &Ui) -> &'static str {
    const VERBS: [&str; 6] = [
        "Untangling…",
        "Tinkering…",
        "Working…",
        "Fiddling…",
        "Sorting…",
        "Puzzling…",
    ];
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "counts steps")]
    let step = (ui.input(|i| i.time) / 3.2) as usize;
    VERBS[step % VERBS.len()]
}

impl<B: Backend> App<B> {
    /// Nothing moves by itself for people and PCs that are better off without
    /// it, nor while the helper watches the screen: every change on the screen
    /// has to go through the connection.
    fn calm(&mut self, view: &View, frame: &eframe::Frame) -> bool {
        if let Some(seconds) = frame.info().cpu_usage {
            self.effort += (seconds - self.effort) * 0.02;
            if !cfg!(debug_assertions) && self.effort > 0.012 {
                self.motion = false;
            }
        }
        !self.motion || view.watched
    }

    fn strip(ui: &mut Ui, dock: Rect, view: &View) {
        let (nearness, who, detail) = status(view);
        let line = Rect::from_min_size(dock.min + vec2(RIM + PAD - 2.0, 0.0), vec2(dock.width() - 34.0, STRIP));
        let layout = Layout::left_to_right(Align::Center);
        ui.scope_builder(UiBuilder::new().max_rect(line).layout(layout), |ui| {
            look::link(ui, nearness);
            ui.label(strong(&who, 15.0));
            ui.spacing_mut().item_spacing.x = 5.0;
            if !detail.is_empty() {
                ui.add(egui::Label::new(RichText::new(detail).color(SOFT)).truncate());
            }
        });
    }

    fn notice(&self, ui: &mut Ui, text: &str) {
        Frame::new()
            .fill(CARD)
            .stroke(Stroke::new(1.0, LINE))
            .corner_radius(14)
            .outer_margin(Margin::symmetric(16, 12))
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ScrollArea::vertical()
                    .id_salt("notice")
                    .max_height(100.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| words(ui, body(text)));
                if quiet_button(ui, "OK", ui.available_width(), true).clicked() {
                    self.backend.dismiss_notice();
                }
            });
    }
}

impl<B: Backend> eframe::App for App<B> {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        let view = self.backend.view();
        self.attention(ctx, &view);
        if self.shown.is_some() && !self.armed() {
            // Keep looking until the buttons turn on, and not just once at
            // the exact moment, which could come a hair too early.
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        // Once each time the window has lost track of the mouse, not again and
        // again while it rests somewhere the window never hears about.
        if ctx.input(|i| i.pointer.latest_pos().is_some()) {
            self.nudged = false;
        } else if !self.nudged {
            self.nudged = self.backend.find_pointer();
        }
        if matches!(view.phase, Phase::Connected { .. }) {
            ctx.request_repaint_after(Duration::from_secs(5));
        }
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let view = self.backend.view();
        let window = ui.max_rect();
        let now = ui.input(|i| i.time);
        #[expect(clippy::cast_possible_truncation, reason = "a fraction of a second")]
        let seconds = (now - self.clock).clamp(0.0, 0.1) as f32;
        self.clock = now;
        let calm = self.calm(&view, frame);

        ui.painter().rect_filled(window, 0, NIGHT);
        let sky = ui.painter().add(Shape::Noop);
        look::take_words(ui);

        let empty = matches!(view.phase, Phase::Starting | Phase::Offline { .. })
            || matches!(view.phase, Phase::Waiting) && view.code.is_none();
        let bottom = window.bottom() - EDGE;
        let dock = Rect::from_min_max(
            pos2(window.left() + EDGE, bottom - STRIP - self.dock.height(now)),
            pos2(window.right() - EDGE, bottom),
        );

        // The page.
        let above = Rect::from_min_max(window.min, pos2(window.right(), dock.top()));
        let mut top = ui.new_child(UiBuilder::new().id_salt("page").max_rect(above));
        top.shrink_clip_rect(above);
        if let Some(notice) = &view.notice {
            self.notice(&mut top, notice);
        }
        let live = matches!(view.phase, Phase::Connected { .. });
        // A question may need nearly the whole window. A cut-off line of the
        // list above it would only distract.
        let listed = view.prompt.is_none() || above.height() > 96.0;
        let page = ScrollArea::vertical()
            .id_salt(std::mem::discriminant(&view.phase))
            .auto_shrink(false)
            .stick_to_bottom(live)
            .show(&mut top, |ui| {
                let margin = Margin {
                    left: 28,
                    right: 28,
                    top: 22,
                    // Room for whoever stands on the dock.
                    bottom: if live && above.height() > 150.0 { 64 } else { 24 },
                };
                Frame::new().inner_margin(margin).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 10.0;
                    if listed {
                        page(ui, &view, !calm);
                    }
                });
            });
        if page.state.clamped_offset().y > 1.0 {
            fade_out(ui, page.inner_rect);
        }

        // The dock.
        ui.painter().rect(
            dock,
            20,
            DOCK,
            Stroke::new(1.0, LINE.gamma_multiply(0.7)),
            StrokeKind::Inside,
        );
        Self::strip(ui, dock, &view);
        let room = window.height() - EDGE - STRIP - RIM - 24.0 - 2.0 * PAD;
        let mut height = 0.0;
        if !empty {
            let card = Rect::from_min_max(dock.min + vec2(RIM, STRIP), dock.max - vec2(RIM, RIM));
            ui.painter()
                .rect(card, 16, CARD, Stroke::new(1.0, LINE), StrokeKind::Inside);
            // The content hangs from the bottom edge, so that the buttons do
            // not travel while the dock changes its shape.
            let tall = self.dock.to.unwrap_or(0.0) - RIM - 2.0 * PAD;
            let start = pos2(card.left() + PAD, card.bottom() - PAD - tall);
            let place = Rect::from_min_max(start, pos2(card.right() - PAD, window.bottom() + 1000.0));
            let salt = view.prompt.as_ref().map_or(0, |p| p.id);
            let layout = Layout::top_down(Align::Min);
            let builder = UiBuilder::new()
                .id_salt(("card", std::mem::discriminant(&view.phase), salt))
                .max_rect(place)
                .layout(layout);
            let mut inside = ui.new_child(builder);
            inside.shrink_clip_rect(card);
            self.card(&mut inside, &view, room);
            height = inside.min_rect().height() + 2.0 * PAD + RIM;
        }
        if self.dock.measured(height, now, calm) {
            ui.request_discard("the dock has a new size");
        }

        // The snow, and who works on the dock.
        let lines = look::take_words(ui);
        if !calm {
            self.sky.step(window, seconds);
            ui.painter().set(sky, self.sky.shape(window, dock.top(), &lines));
        }
        let finished = view.feed.iter().filter(|e| e.status == Status::Done).count();
        if finished > std::mem::replace(&mut self.finished, finished) && view.prompt.is_none() {
            self.stage.cheer(Cheer::Step);
        }
        self.stage.step(scene(&view), &lines, dock, seconds, calm);
        self.stage.touch(ui, dock);
        self.stage.paint(ui.painter(), dock);

        let (hidden, focused) = ui.input(|i| {
            let window = i.viewport();
            let hidden = window.minimized == Some(true) || window.occluded == Some(true);
            (hidden, i.focused)
        });
        let changing = self.dock.height(now) != self.dock.to.unwrap_or(0.0);
        if changing {
            ui.request_repaint();
        } else if !calm && !hidden {
            ui.request_repaint_after(Duration::from_millis(if focused { 33 } else { 50 }));
        }
    }
}
