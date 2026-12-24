//! The friend's window.
//!
//! Everything it shows comes from a [`View`], and every click goes through
//! [`Backend`], so tests can draw any situation without a connection.

use std::sync::Arc;
use std::time::{Duration, Instant};

use deskside_core::clean;
use deskside_core::protocol::{Access, Mode};
use deskside_host::engine::{Answer, Ask, Engine, Phase, Prompt, View};
use deskside_host::feed::{Entry, Status};
use deskside_host::risk::Kind;
use eframe::egui::{
    self, Align, Color32, Layout, Margin, RichText, ScrollArea, Stroke, Ui, UserAttentionType, ViewportCommand,
    WindowLevel, vec2,
};

use crate::lamp;
use crate::look::{
    BLUE, DESK, EDGE, INK, SOFT, STOP, code_font, heading, main_button, paper, plain_button, soft, strong,
};

const SIDE: f32 = 22.0;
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
}

/// What the friend is being asked, to notice when it changes.
#[derive(Clone, PartialEq)]
enum Question {
    Connect(String),
    Prompt(u64),
}

impl<B: Backend> App<B> {
    pub fn new(ctx: &egui::Context, backend: B) -> Self {
        crate::look::install(ctx);
        Self {
            backend,
            mode: Mode::AskFirst,
            shown: None,
            copied: None,
            raised: false,
            nudged: false,
        }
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

    fn header(&self, ui: &mut Ui, view: &View) {
        let (title, detail) = status(view);
        let on = matches!(view.phase, Phase::Connected { .. });
        let glow = ui.ctx().animate_bool_with_time(ui.scope_id().with("lamp"), on, 0.45);
        egui::Panel::top("wall")
            .exact_size(118.0)
            .frame(egui::Frame::new())
            .show_separator_line(false)
            .show(ui, |ui| {
                let wall = ui.max_rect();
                lamp::paint(ui.painter(), wall, glow);
                let text = egui::Rect::from_min_max(wall.min + vec2(SIDE, 0.0), wall.max - vec2(142.0, 16.0));
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(text)
                        .layout(Layout::bottom_up(Align::Min)),
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.label(
                            RichText::new(detail)
                                .size(15.0)
                                .color(Color32::from_rgb(0xdb, 0xe4, 0xf3)),
                        );
                        ui.label(RichText::new(title).heading().color(Color32::WHITE));
                    },
                );
            });
    }

    fn waiting(&mut self, ui: &mut Ui, view: &View, code: &str) {
        heading(ui, "Send these words to your helper");
        ui.add_space(4.0);
        paper(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 1.0;
            for word in code.split('-') {
                ui.label(RichText::new(word).font(code_font()));
            }
        });
        ui.add_space(2.0);
        let copied = self.copied.is_some_and(|t| t.elapsed() < Duration::from_secs(3));
        if main_button(
            ui,
            if copied {
                "Copied. Now paste it in your chat."
            } else {
                "Copy the words"
            },
            BLUE,
            ui.available_width(),
            true,
        )
        .clicked()
        {
            ui.ctx().copy_text(code.to_owned());
            self.copied = Some(Instant::now());
            ui.ctx().request_repaint_after(Duration::from_secs(3));
        }
        ui.add_space(6.0);
        soft(
            ui,
            "Only send them to someone you know, who you asked for help. Microsoft, your bank and the police never ask for this. If a stranger told you to open Deskside, close this window.",
        );
        if view.undoable > 0 {
            ui.add_space(6.0);
            if plain_button(ui, &undo_text(view.undoable), ui.available_width(), true).clicked() {
                self.backend.undo_all();
            }
        } else if let Some(earlier) = &view.earlier {
            ui.add_space(6.0);
            let files = if earlier.changes == 1 {
                "1 file".to_owned()
            } else {
                format!("{} files", earlier.changes)
            };
            if plain_button(
                ui,
                &format!("Undo changes from {}", earlier.day),
                ui.available_width(),
                true,
            )
            .on_hover_text(format!("Puts back {files} the way they were."))
            .clicked()
            {
                self.backend.undo_earlier();
            }
        }
    }

    fn knocking(&mut self, ui: &mut Ui, name: &str, number: &str) {
        let armed = self.armed();
        // The buttons stay in view on small screens; the text scrolls.
        egui::Panel::bottom("answer")
            .frame(egui::Frame::new().inner_margin(Margin {
                top: 10,
                ..Margin::ZERO
            }))
            .show_separator_line(false)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let half = (ui.available_width() - 10.0) / 2.0;
                    if plain_button(ui, "No", half, armed).clicked() {
                        self.backend.decline();
                    }
                    if main_button(ui, "Allow", BLUE, half, armed).clicked() {
                        self.backend.allow(self.mode);
                    }
                });
            });
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            paper(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(number).font(code_font()));
                    ui.add_space(6.0);
                    ui.vertical(|ui| {
                        ui.label(format!("Does {name} see this number?"));
                        soft(ui, "If not, click No.");
                    });
                });
            });
            ui.add_space(6.0);
            ui.label(format!("{name} and Claude, an AI made by Anthropic, will be able to see your screen and files. Close anything private first."));
            ui.add_space(8.0);
            ui.label(strong("What may Claude do?", 17.0));
            for (mode, title, text) in MODES {
                choice(ui, &mut self.mode, mode, title, text);
            }
        });
    }

    fn connected(&mut self, ui: &mut Ui, view: &View) {
        egui::Panel::bottom("controls")
            .frame(egui::Frame::new().inner_margin(Margin {
                top: 10,
                ..Margin::ZERO
            }))
            .show_separator_line(false)
            .show(ui, |ui| {
                if view.prompt.is_none() {
                    self.settings(ui, view.access);
                    ui.add_space(4.0);
                }
                ui.horizontal(|ui| {
                    let half = (ui.available_width() - 10.0) / 2.0;
                    let undo = undo_text(view.undoable);
                    if plain_button(ui, &undo, half, view.undoable > 0).clicked() {
                        self.backend.undo_all();
                    }
                    if main_button(ui, "Stop", STOP, half, true).clicked() {
                        self.backend.stop();
                    }
                });
            });
        match &view.prompt {
            Some(prompt) => self.prompt(ui, prompt, view.waiting_prompts),
            None => feed(ui, &view.feed, view.feed_dropped),
        }
    }

    fn settings(&self, ui: &mut Ui, access: Access) {
        let mut new = access;
        ui.horizontal(|ui| {
            ui.set_min_height(38.0);
            let label = soft(ui, "Claude may");
            let menu = egui::ComboBox::from_id_salt("mode")
                .selected_text(title_of(access.mode))
                .width(ui.available_width() - 12.0)
                .show_ui(ui, |ui| {
                    for (mode, title, _) in MODES {
                        ui.selectable_value(&mut new.mode, mode, title);
                    }
                });
            menu.response.labelled_by(label.id);
        });
        ui.horizontal(|ui| {
            ui.checkbox(&mut new.screen, "See my screen");
            ui.checkbox(&mut new.control, "Use my mouse and keyboard");
        });
        if new != access {
            self.backend.set_access(new);
        }
    }

    fn prompt(&self, ui: &mut Ui, prompt: &Prompt, waiting: usize) {
        match &prompt.ask {
            Ask::Approve {
                title,
                detail,
                why,
                kind,
                always,
            } => self.approval(
                ui,
                prompt.id,
                title,
                detail.as_deref(),
                why.as_deref(),
                *kind,
                *always,
                waiting,
            ),
            Ask::Question { text, choices } => self.question(ui, prompt.id, text, choices),
        }
    }

    /// The question comes first and scrolls together with its answers, so it
    /// can never be pushed out of sight by them.
    fn question(&self, ui: &mut Ui, id: u64, text: &str, choices: &[String]) {
        let armed = self.armed();
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            paper(ui, |ui| {
                ui.set_width(ui.available_width());
                soft(ui, "Claude asks");
                ui.label(RichText::new(text).heading());
            });
            ui.add_space(4.0);
            for (index, choice) in choices.iter().enumerate() {
                if plain_button(ui, choice, ui.available_width(), armed).clicked() {
                    self.backend.answer(id, Answer::Choice(index));
                }
            }
            if ui
                .add_enabled(
                    armed,
                    egui::Button::new(RichText::new("Skip this question").color(SOFT)).frame(false),
                )
                .clicked()
            {
                self.backend.answer(id, Answer::No);
            }
        });
    }

    #[expect(clippy::too_many_arguments, reason = "the parts of one prompt")]
    fn approval(
        &self,
        ui: &mut Ui,
        id: u64,
        title: &str,
        detail: Option<&str>,
        why: Option<&str>,
        kind: Kind,
        always: Option<&str>,
        waiting: usize,
    ) {
        let armed = self.armed();
        egui::Panel::bottom("reply")
            .frame(egui::Frame::new().inner_margin(Margin { top: 8, ..Margin::ZERO }))
            .show_separator_line(false)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let half = (ui.available_width() - 10.0) / 2.0;
                    if plain_button(ui, "No", half, armed).clicked() {
                        self.backend.answer(id, Answer::No);
                    }
                    if main_button(ui, "Yes", BLUE, half, armed).clicked() {
                        self.backend.answer(id, Answer::Yes);
                    }
                });
                let offer_all = always.is_none() && kind != Kind::Control;
                if offer_all
                    && plain_button(
                        ui,
                        &format!("Yes to all {}", kind.plural()),
                        ui.available_width(),
                        armed,
                    )
                    .clicked()
                {
                    self.backend.answer(id, Answer::YesToAll);
                }
            });
        paper(ui, |ui| {
            ui.set_width(ui.available_width());
            ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                soft(ui, "Claude asks");
                ui.label(RichText::new(title).heading());
                if kind == Kind::Control {
                    ui.label("Claude can then click and type by itself. When you touch the mouse, it waits. You can turn this off at any time.");
                }
                if let Some(why) = why.filter(|w| *w != title) {
                    ui.label(why);
                }
                if let Some(always) = always {
                    ui.label(strong(always, 16.0).color(STOP));
                }
                if let Some(detail) = detail {
                    ui.add_space(4.0);
                    soft(ui, "Exactly this:");
                    mono(ui, detail);
                }
                if waiting > 1 {
                    soft(ui, &format!("{} more after this", waiting - 1));
                }
            });
        });
    }

    fn ended(&self, ui: &mut Ui, view: &View) {
        heading(ui, "It is over");
        ui.label(
            "Nobody can see or change this PC through Deskside anymore. Commands that were running have been stopped.",
        );
        self.aftermath(ui, view);
        ui.add_space(4.0);
        if main_button(ui, "Get new words", BLUE, ui.available_width(), true).clicked() {
            self.backend.new_code();
        }
        soft(ui, "Or just close this window.");
    }

    fn left(&self, ui: &mut Ui, view: &View, name: &str) {
        heading(ui, &format!("{name} has left"));
        ui.label(format!(
            "Nobody can see this PC now. If {name} comes back, you will be asked again."
        ));
        self.aftermath(ui, view);
        if let Some(code) = &view.code {
            ui.add_space(4.0);
            soft(ui, "The words are still:");
            ui.label(strong(&code.replace('-', "  "), 16.0));
        }
        ui.add_space(4.0);
        if main_button(ui, "Finish", STOP, ui.available_width(), true).clicked() {
            self.backend.stop();
        }
    }

    /// Undo and the record, for after a session.
    fn aftermath(&self, ui: &mut Ui, view: &View) {
        if view.feed.is_empty() {
            return;
        }
        ui.add_space(6.0);
        if view.undoable > 0 {
            let text = if view.undoable == 1 {
                "Undo Claude's 1 file change".to_owned()
            } else {
                format!("Undo all {} of Claude's file changes", view.undoable)
            };
            if plain_button(ui, &text, ui.available_width(), true).clicked() {
                self.backend.undo_all();
            }
        }
        if plain_button(ui, "See everything that happened", ui.available_width(), true).clicked() {
            self.backend.show_report();
        }
        if view.commands > 0 {
            let commands = if view.commands == 1 {
                "1 command".to_owned()
            } else {
                format!("{} commands", view.commands)
            };
            soft(
                ui,
                &format!(
                    "Claude also ran {commands}. Deskside can undo file changes, but not commands, installed programs or Windows settings."
                ),
            );
        }
    }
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
        "Only asks about risky things. Fewer clicks for you.",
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

fn status(view: &View) -> (String, String) {
    let text = |a: &str, b: &str| (a.to_owned(), b.to_owned());
    match &view.phase {
        Phase::Starting => text("Getting ready", "This takes a few seconds."),
        Phase::Offline { .. } => text("Cannot connect yet", "Still trying."),
        Phase::Waiting => text("Nobody is connected", "The lamp turns on when someone is."),
        Phase::Knocking { name, .. } => (format!("{name} wants to help"), "Nobody is connected yet.".into()),
        Phase::Connected { name } => {
            let detail = if view.watched {
                format!("{name} is watching your screen.")
            } else if view.prompt.is_some() {
                "Claude is waiting for you.".into()
            } else if view.feed.iter().any(|e| e.status == Status::Working) {
                "Claude is working.".into()
            } else {
                match view.connected_for.map(|d| d.as_secs() / 60) {
                    None | Some(0) => "Since just now.".into(),
                    Some(1) => "For 1 minute.".into(),
                    Some(minutes) => format!("For {minutes} minutes."),
                }
            };
            (format!("{name} is connected"), detail)
        }
        Phase::Interrupted { name } => (format!("Lost {name}"), "They can come back for 10 minutes.".into()),
        Phase::Left { .. } | Phase::Ended => text("Nobody is connected", "The lamp is off."),
    }
}

fn choice(ui: &mut Ui, current: &mut Mode, mode: Mode, title: &str, text: &str) {
    ui.radio_value(current, mode, strong(title, 16.0));
    ui.horizontal(|ui| {
        ui.add_space(12.0);
        soft(ui, text);
    });
}

fn mono(ui: &mut Ui, text: &str) {
    egui::Frame::new()
        .fill(DESK)
        .corner_radius(5)
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(RichText::new(text).monospace()).wrap());
        });
}

fn feed(ui: &mut Ui, entries: &[Entry], dropped: usize) {
    if entries.is_empty() {
        ui.label("Everything Claude does will be listed here as it happens.");
        return;
    }
    ScrollArea::vertical()
        .auto_shrink(false)
        .stick_to_bottom(true)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 5.0;
            if dropped > 0 {
                soft(ui, &format!("{dropped} older entries are only in the saved record."));
            }
            for entry in entries {
                row(ui, entry);
            }
        });
}

fn row(ui: &mut Ui, entry: &Entry) {
    let (note, colour) = match &entry.status {
        Status::Done => (String::new(), INK),
        Status::Working => ("Working…".into(), BLUE),
        Status::Waiting => ("Waiting for you".into(), BLUE),
        Status::Declined => ("You said no".into(), SOFT),
        Status::Stopped => ("Stopped".into(), SOFT),
        Status::Failed(why) => (format!("Did not work: {why}"), SOFT),
    };
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(vec2(62.0, 20.0), Layout::left_to_right(Align::Min), |ui| {
            ui.set_width(62.0);
            soft(ui, &entry.time.format("%-I:%M %p").to_string());
        });
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let count = if entry.count > 1 {
                format!(" ({} times)", entry.count)
            } else {
                String::new()
            };
            ui.label(format!("{}{count}", entry.title));
            if let Some(detail) = &entry.detail {
                let short: Vec<String> = detail
                    .lines()
                    .filter(|l| !l.trim().is_empty())
                    .take(3)
                    .map(|l| clean::truncate(l, 90))
                    .collect();
                let more = detail.lines().filter(|l| !l.trim().is_empty()).count() > 3;
                let text = format!("{}{}", short.join("\n"), if more { "\n…" } else { "" });
                ui.label(RichText::new(text).monospace().size(12.0).color(SOFT))
                    .on_hover_text(RichText::new(detail).monospace());
            }
            if !note.is_empty() {
                ui.label(RichText::new(note).small().color(colour));
            }
        });
    });
    let line = ui.available_rect_before_wrap();
    ui.painter().hline(line.x_range(), line.top(), Stroke::new(1.0, EDGE));
    ui.add_space(3.0);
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

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let view = self.backend.view();
        self.header(ui, &view);
        let margin = Margin {
            left: SIDE as i8,
            right: SIDE as i8,
            top: 16,
            bottom: 16,
        };
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(DESK).inner_margin(margin))
            .show(ui, |ui| {
                if let Some(notice) = &view.notice {
                    paper(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ScrollArea::vertical()
                            .max_height(110.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| ui.label(notice));
                        if ui.button("OK").clicked() {
                            self.backend.dismiss_notice();
                        }
                    });
                }
                match (&view.phase, &view.code) {
                    // These two keep their buttons in place and scroll the rest.
                    (Phase::Knocking { name, number }, _) => self.knocking(ui, name, number),
                    (Phase::Connected { .. }, _) => self.connected(ui, &view),
                    // The others scroll as a whole on small screens.
                    _ => {
                        ScrollArea::vertical()
                            .auto_shrink(false)
                            .show(ui, |ui| self.simple(ui, &view));
                    }
                }
            });
    }
}

impl<B: Backend> App<B> {
    fn simple(&mut self, ui: &mut Ui, view: &View) {
        match (&view.phase, &view.code) {
            (Phase::Waiting, Some(code)) => self.waiting(ui, view, code),
            (Phase::Offline { why }, _) => {
                heading(ui, "Deskside cannot connect");
                ui.label(why);
            }
            (Phase::Interrupted { name }, _) => {
                heading(ui, "The connection dropped");
                ui.label(format!("{name}'s internet or yours was interrupted. Nobody can see this PC right now. If {name} comes back within 10 minutes, they are connected again without asking."));
                self.aftermath(ui, view);
                if main_button(ui, "Stop", STOP, ui.available_width(), true).clicked() {
                    self.backend.stop();
                }
            }
            (Phase::Left { name }, _) => self.left(ui, view, name),
            (Phase::Ended, _) => self.ended(ui, view),
            _ => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Making your private words…");
                });
            }
        }
    }
}
