//! Draws every screen off-screen, clicks through it, and saves pictures to
//! `target/screens` for people to look at.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use deskside_core::protocol::{Access, Mode};
use deskside_host::engine::{Answer, Ask, Earlier, Phase, Prompt, View};
use deskside_host::feed::{Entry, Icon, Status};
use deskside_host::risk::Kind;
use eframe::egui;
use egui_kittest::{Harness, kittest::Queryable as _};

use crate::ui::{App, Backend};

#[derive(Debug, PartialEq, Clone)]
enum Did {
    Allow(Mode),
    Decline,
    Answer(u64, Answer),
    Access(Access),
    Stop,
    NewCode,
    Undo,
    UndoEarlier,
    Report,
    Dismiss,
}

#[derive(Clone)]
struct Fake {
    view: Rc<RefCell<View>>,
    did: Rc<RefCell<Vec<Did>>>,
    lost_pointer: Rc<RefCell<u32>>,
}

impl Fake {
    fn note(&self, did: Did) {
        self.did.borrow_mut().push(did);
    }
}

impl Backend for Fake {
    fn view(&self) -> View {
        self.view.borrow().clone()
    }
    fn allow(&self, mode: Mode) {
        self.note(Did::Allow(mode));
    }
    fn decline(&self) {
        self.note(Did::Decline);
    }
    fn answer(&self, prompt: u64, answer: Answer) {
        self.note(Did::Answer(prompt, answer));
    }
    fn set_access(&self, access: Access) {
        self.note(Did::Access(access));
    }
    fn stop(&self) {
        self.note(Did::Stop);
    }
    fn new_code(&self) {
        self.note(Did::NewCode);
    }
    fn undo_all(&self) {
        self.note(Did::Undo);
    }
    fn undo_earlier(&self) {
        self.note(Did::UndoEarlier);
    }
    fn show_report(&self) {
        self.note(Did::Report);
    }
    fn dismiss_notice(&self) {
        self.note(Did::Dismiss);
    }
    fn find_pointer(&self) -> bool {
        *self.lost_pointer.borrow_mut() += 1;
        true
    }
}

fn view(phase: Phase) -> View {
    View {
        phase,
        code: Some("maple-otter-violin-comet-lantern".into()),
        link: None,
        connected_for: Some(Duration::from_secs(400)),
        access: Access::default(),
        feed: Vec::new(),
        feed_dropped: 0,
        prompt: None,
        waiting_prompts: 0,
        watched: false,
        undoable: 0,
        commands: 0,
        notice: None,
        earlier: None,
    }
}

fn entry(id: u64, title: &str, detail: Option<&str>, status: Status, count: u32) -> Entry {
    let time = chrono::DateTime::parse_from_rfc3339("2026-12-24T19:42:00-06:00")
        .unwrap()
        .into();
    let icon = match title.split(' ').next() {
        Some("Hi!") => Icon::Message,
        Some("Restart" | "Print") => Icon::Command,
        Some("Edit") => Icon::File,
        _ if title.ends_with("screen") => Icon::Screen,
        _ => Icon::Look,
    };
    Entry {
        id,
        time,
        icon,
        title: title.into(),
        detail: detail.map(Into::into),
        status,
        count,
    }
}

fn sam() -> Phase {
    Phase::Connected { name: "Sam".into() }
}

fn busy() -> View {
    View {
        feed: vec![
            entry(1, "Look at this PC's details", None, Status::Done, 1),
            entry(
                2,
                "Hi! I am going to find out why the printer stopped working.",
                None,
                Status::Done,
                1,
            ),
            entry(3, "Look at your screen", None, Status::Done, 4),
            entry(
                4,
                "Restart the part of Windows that handles printing",
                Some("Restart-Service Spooler"),
                Status::Done,
                1,
            ),
            entry(
                5,
                "Edit C:\\Users\\Jo\\Documents\\printer.ini",
                None,
                Status::Declined,
                1,
            ),
            entry(
                6,
                "Print a test page",
                Some("Get-Printer | Where-Object Default\nInvoke-CimMethod -MethodName PrintTestPage"),
                Status::Working,
                1,
            ),
        ],
        undoable: 2,
        ..view(sam())
    }
}

fn open(view: View) -> (Harness<'static, App<Fake>>, Fake) {
    open_with(view, true)
}

fn open_with(view: View, motion: bool) -> (Harness<'static, App<Fake>>, Fake) {
    let fake = Fake {
        view: Rc::new(RefCell::new(view)),
        did: Rc::default(),
        lost_pointer: Rc::default(),
    };
    let backend = fake.clone();
    let mut harness = Harness::builder()
        .with_size(egui::vec2(440.0, 620.0))
        .with_pixels_per_point(1.5)
        .with_theme(egui::Theme::Dark)
        .wgpu()
        .build_eframe(move |creation| App::new(&creation.egui_ctx, backend, motion));
    harness.run_steps(40);
    (harness, fake)
}

fn save(harness: &mut Harness<'static, App<Fake>>, name: &str) {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/screens");
    std::fs::create_dir_all(&folder).unwrap();
    harness
        .render()
        .unwrap()
        .save(folder.join(format!("{name}.png")))
        .unwrap();
}

fn click(harness: &mut Harness<'static, App<Fake>>, label: &str) {
    harness.get_by_label(label).click();
    harness.run_steps(4);
}

/// Past the moment in which new prompts ignore clicks.
fn wait_until_armed(harness: &mut Harness<'static, App<Fake>>) {
    std::thread::sleep(Duration::from_millis(750));
    harness.run_steps(3);
}

#[test]
fn the_words_can_be_copied() {
    let (mut harness, _) = open(view(Phase::Waiting));
    save(&mut harness, "1-waiting");
    harness.get_by_label("maple");
    harness.get_by_label("Copy the words").click();
    let mut copied = false;
    for _ in 0..4 {
        harness.step();
        copied |= harness
            .output()
            .platform_output
            .commands
            .iter()
            .any(|c| matches!(c, egui::OutputCommand::CopyText(t) if t == "maple-otter-violin-comet-lantern"));
    }
    assert!(copied);
}

#[test]
fn changes_from_last_time_can_still_be_undone() {
    let earlier = Earlier::new("x".into(), "December 24".into(), 3);
    let (mut harness, fake) = open(View {
        earlier: Some(earlier),
        ..view(Phase::Waiting)
    });
    save(&mut harness, "11-earlier");
    click(&mut harness, "Undo changes from December 24");
    assert_eq!(fake.did.borrow()[..], [Did::UndoEarlier]);
}

#[test]
fn letting_someone_in_takes_one_deliberate_click() {
    let (mut harness, fake) = open(view(Phase::Knocking {
        name: "Sam".into(),
        number: "4821".into(),
    }));
    click(&mut harness, "Allow");
    harness.event(egui::Event::PointerGone);
    assert!(
        fake.did.borrow().is_empty(),
        "a click right as the prompt appears does nothing"
    );
    wait_until_armed(&mut harness);
    save(&mut harness, "2-allow");
    harness.get_by_label("4821");
    click(&mut harness, "Let Claude work");
    click(&mut harness, "Allow");
    assert_eq!(fake.did.borrow()[..], [Did::Allow(Mode::LetClaudeWork)]);
    click(&mut harness, "No");
    assert_eq!(fake.did.borrow()[1], Did::Decline);
}

#[test]
fn stop_and_undo_are_always_there() {
    let (mut harness, fake) = open(busy());
    save(&mut harness, "3-connected");
    click(&mut harness, "Undo 2 changes");
    click(&mut harness, "Use my mouse and keyboard");
    click(&mut harness, "Stop");
    assert_eq!(
        fake.did.borrow()[..],
        [
            Did::Undo,
            Did::Access(Access {
                control: true,
                ..Access::default()
            }),
            Did::Stop
        ]
    );
}

#[test]
fn a_prompt_shows_exactly_what_will_run() {
    let ask = Ask::Approve {
        title: "Restart the part of Windows that handles printing".into(),
        detail: Some("Restart-Service Spooler -Force".into()),
        why: Some("Restart the part of Windows that handles printing".into()),
        kind: Kind::Commands,
        always: None,
        lasting: true,
    };
    let (mut harness, fake) = open(View {
        prompt: Some(Prompt { id: 7, ask }),
        waiting_prompts: 2,
        ..busy()
    });
    wait_until_armed(&mut harness);
    save(&mut harness, "4-prompt");
    harness.get_by_label("Restart-Service Spooler -Force");
    click(&mut harness, "Yes to all commands");
    click(&mut harness, "No");
    harness.get_by_label("Stop");
    assert_eq!(
        fake.did.borrow()[..],
        [Did::Answer(7, Answer::YesToAll), Did::Answer(7, Answer::No)]
    );
}

#[test]
fn a_risky_prompt_offers_no_yes_to_all() {
    let ask = Ask::Approve {
        title: "Install the printer driver".into(),
        detail: Some("Start-Process .\\driver-setup.exe -ArgumentList '/quiet' -Wait".into()),
        why: Some("The driver on this PC is from 2019 and no longer works.".into()),
        kind: Kind::Commands,
        always: Some("It can restart or turn off this PC."),
        lasting: false,
    };
    let (mut harness, _) = open(View {
        prompt: Some(Prompt { id: 8, ask }),
        waiting_prompts: 1,
        ..busy()
    });
    wait_until_armed(&mut harness);
    save(&mut harness, "5-risky");
    assert!(harness.query_by_label("Yes to all commands").is_none());
    harness.get_by_label("It can restart or turn off this PC.");
}

#[test]
fn one_yes_can_cover_a_whole_session() {
    let ask = Ask::Approve {
        title: "Update the graphics driver".into(),
        detail: Some("pnputil /add-driver nv.inf /install".into()),
        why: None,
        kind: Kind::Commands,
        always: Some("It uses administrator rights."),
        lasting: true,
    };
    let (mut harness, fake) = open(View {
        prompt: Some(Prompt { id: 3, ask }),
        waiting_prompts: 1,
        ..busy()
    });
    wait_until_armed(&mut harness);
    save(&mut harness, "17-lasting");
    click(&mut harness, "Yes, and do not ask about this again");
    assert_eq!(fake.did.borrow()[..], [Did::Answer(3, Answer::YesToAll)]);
}

#[test]
fn the_mouse_is_asked_about_once_in_plain_words() {
    let ask = Ask::Approve {
        title: "Let Claude use your mouse and keyboard?".into(),
        detail: None,
        why: None,
        kind: Kind::Control,
        always: None,
        lasting: false,
    };
    let (mut harness, _) = open(View {
        prompt: Some(Prompt { id: 5, ask }),
        waiting_prompts: 1,
        ..busy()
    });
    wait_until_armed(&mut harness);
    save(&mut harness, "12-mouse");
    assert!(harness.query_by_label_contains("Yes to all").is_none());
}

#[test]
fn a_question_with_many_answers_stays_readable() {
    let ask = Ask::Question {
        text: "Which of these is yours?".into(),
        choices: (1..=6)
            .map(|n| format!("Number {n}, which has quite a long description next to it"))
            .collect(),
    };
    let (mut harness, _) = open(View {
        prompt: Some(Prompt { id: 6, ask }),
        waiting_prompts: 1,
        ..busy()
    });
    save(&mut harness, "13-many");
    let question = harness.get_by_label("Which of these is yours?").rect();
    assert!(question.top() > 60.0 && question.bottom() < 300.0, "{question:?}");
}

#[test]
fn questions_have_buttons_and_no_typing() {
    let ask = Ask::Question {
        text: "Which printer do you use at home?".into(),
        choices: vec!["The black HP".into(), "The white Canon".into(), "I am not sure".into()],
    };
    let (mut harness, fake) = open(View {
        prompt: Some(Prompt { id: 9, ask }),
        waiting_prompts: 1,
        ..busy()
    });
    wait_until_armed(&mut harness);
    save(&mut harness, "6-question");
    click(&mut harness, "The white Canon");
    assert_eq!(fake.did.borrow()[..], [Did::Answer(9, Answer::Choice(1))]);
}

#[test]
fn afterwards_everything_can_be_reviewed_and_undone() {
    let (mut harness, fake) = open(View {
        commands: 3,
        ..View {
            phase: Phase::Ended,
            code: None,
            ..busy()
        }
    });
    save(&mut harness, "7-ended");
    click(&mut harness, "Undo all 2 of Claude's file changes");
    click(&mut harness, "See everything that happened");
    click(&mut harness, "Get new words");
    assert_eq!(fake.did.borrow()[..], [Did::Undo, Did::Report, Did::NewCode]);
}

#[test]
fn trouble_is_explained() {
    let why = "This PC's clock is wrong, which blocks secure connections. Right-click the clock, choose \"Adjust date and time\", then \"Sync now\".";
    let (mut harness, _) = open(view(Phase::Offline { why: why.into() }));
    save(&mut harness, "8-offline");
    harness.get_by_label(why);
    let (mut harness, _) = open(View {
        commands: 1,
        ..View {
            phase: Phase::Left { name: "Sam".into() },
            ..busy()
        }
    });
    save(&mut harness, "9-left");
    let (mut harness, _) = open(View {
        watched: true,
        notice: Some("Undid 2 changes.".into()),
        ..busy()
    });
    save(&mut harness, "10-watched");
}

/// A real pointer: move there, press, wait like a hand does, release.
fn point_and_click(harness: &mut Harness<'static, App<Fake>>, label: &str) {
    let at = harness.get_by_label(label).rect().center();
    harness.event(egui::Event::PointerMoved(at));
    harness.run_steps(3);
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        harness.run_steps(3);
    }
}

#[test]
fn a_real_mouse_can_answer_one_prompt_after_another() {
    let ask = |kind, always, detail: Option<&str>| Ask::Approve {
        title: "Run a command as administrator".into(),
        detail: detail.map(Into::into),
        why: Some("Check administrator rights".into()),
        kind,
        always,
        lasting: false,
    };
    let first = Prompt {
        id: 1,
        ask: ask(Kind::Control, None, None),
    };
    let (mut harness, fake) = open(View {
        prompt: Some(first),
        waiting_prompts: 1,
        ..busy()
    });
    wait_until_armed(&mut harness);
    point_and_click(&mut harness, "Yes");
    fake.view.borrow_mut().prompt = None;
    harness.run_steps(5);
    let second = Prompt {
        id: 2,
        ask: ask(
            Kind::Commands,
            Some("It uses administrator rights."),
            Some("whoami /groups"),
        ),
    };
    fake.view.borrow_mut().prompt = Some(second);
    harness.run_steps(3);
    wait_until_armed(&mut harness);
    point_and_click(&mut harness, "Yes");
    assert_eq!(
        fake.did.borrow()[..],
        [Did::Answer(1, Answer::Yes), Did::Answer(2, Answer::Yes)]
    );
}

#[test]
fn a_lost_pointer_is_looked_for_once() {
    let (mut harness, fake) = open(busy());
    let moved = egui::Event::PointerMoved(egui::pos2(200.0, 300.0));
    harness.event(moved.clone());
    harness.run_steps(3);
    let before = *fake.lost_pointer.borrow();
    harness.run_steps(5);
    assert_eq!(*fake.lost_pointer.borrow(), before, "a known pointer is left alone");
    // Another window covers this one and goes away again.
    harness.event(egui::Event::PointerGone);
    harness.run_steps(8);
    assert_eq!(*fake.lost_pointer.borrow(), before + 1, "once, not on every frame");
    harness.event(moved);
    harness.run_steps(3);
    harness.event(egui::Event::PointerGone);
    harness.run_steps(3);
    assert_eq!(*fake.lost_pointer.borrow(), before + 2, "and again the next time");
}

#[test]
fn the_buttons_turn_on_by_themselves() {
    let ask = Ask::Approve {
        title: "Do it".into(),
        detail: None,
        why: None,
        kind: Kind::Files,
        always: None,
        lasting: false,
    };
    // Without the snow, which asks for that all the time.
    let (mut harness, _) = open_with(
        View {
            prompt: Some(Prompt { id: 1, ask }),
            waiting_prompts: 1,
            ..busy()
        },
        false,
    );
    // While they are off, the window asks to be drawn again soon.
    harness.step();
    let next = harness.output().viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    assert!(next <= Duration::from_millis(100), "{next:?}");
}

#[test]
fn he_comes_with_claude_and_covers_no_words() {
    let (mut harness, fake) = open(view(Phase::Knocking {
        name: "Sam".into(),
        number: "4821".into(),
    }));
    harness.run_steps(160);
    save(&mut harness, "15-knock");
    let dock = |harness: &Harness<'static, App<Fake>>, label: &str| {
        let line = harness.get_by_label(label).rect().center().y;
        egui::Rect::from_min_size(egui::pos2(8.0, line - 20.5), egui::vec2(424.0, 300.0))
    };
    let number = harness.get_by_label("4821").rect();
    let place = harness
        .state()
        .stage()
        .standing(dock(&harness, "Nobody is connected yet."));
    assert!(
        place.is_some_and(|p| !p.intersects(number)),
        "{place:?} covers {number:?}"
    );
    *fake.view.borrow_mut() = busy();
    harness.run_steps(200);
    save(&mut harness, "16-together");
    let place = harness.state().stage().standing(dock(&harness, "Sam is connected"));
    assert!(place.is_some(), "he is there while Claude works");
}

/// A whole session as a film for the README. Run it with
/// `cargo test -p deskside film -- --ignored`; the pictures land in
/// `target/film`.
#[test]
#[ignore = "takes a minute and is only needed when the window changes"]
fn film_a_session() {
    struct Film {
        harness: Harness<'static, App<Fake>>,
        fake: Fake,
        folder: std::path::PathBuf,
        frame: u32,
        hand: egui::Pos2,
    }
    impl Film {
        fn roll(&mut self, seconds: f32) {
            for _ in 0..(seconds * 30.0) as u32 {
                self.harness.step();
                let file = self.folder.join(format!("{:05}.png", self.frame));
                self.harness.render().unwrap().save(file).unwrap();
                self.frame += 1;
            }
        }
        /// Time that passes without being filmed.
        fn cut(&mut self, seconds: f32) {
            self.harness.run_steps((seconds * 30.0) as usize);
        }
        fn show(&mut self, change: impl FnOnce(&mut View)) {
            change(&mut self.fake.view.borrow_mut());
        }
        fn click(&mut self, label: &str) {
            let to = self.harness.get_by_label(label).rect().center();
            let from = self.hand;
            for part in 1..=16u8 {
                let p = f32::from(part) / 16.0;
                self.harness
                    .event(egui::Event::PointerMoved(from.lerp(to, p * p * (3.0 - 2.0 * p))));
                self.roll(1.01 / 30.0);
            }
            self.hand = to;
            self.roll(0.25);
            for pressed in [true, false] {
                self.harness.event(egui::Event::PointerButton {
                    pos: to,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
                self.roll(0.08);
            }
        }
        /// One thing that Claude does, from its start to its end.
        fn deed(&mut self, icon: Icon, title: &str, detail: Option<&str>, seconds: f32) {
            let id = self.fake.view.borrow().feed.len() as u64 + 1;
            let mut new = entry(id, title, detail, Status::Working, 1);
            new.icon = icon;
            if icon == Icon::Message {
                new.status = Status::Done;
            }
            self.show(|v| v.feed.push(new));
            self.roll(seconds);
            self.show(|v| v.feed.last_mut().unwrap().status = Status::Done);
            self.roll(0.3);
        }
    }

    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/film");
    std::fs::create_dir_all(&folder).unwrap();
    let fake = Fake {
        view: Rc::new(RefCell::new(view(Phase::Waiting))),
        did: Rc::default(),
        lost_pointer: Rc::default(),
    };
    let backend = fake.clone();
    let harness = Harness::builder()
        .with_size(egui::vec2(440.0, 620.0))
        .with_pixels_per_point(1.5)
        .with_step_dt(1.0 / 30.0)
        .with_theme(egui::Theme::Dark)
        .wgpu()
        .build_eframe(move |creation| App::new(&creation.egui_ctx, backend, true));
    let mut film = Film {
        harness,
        fake,
        folder,
        frame: 0,
        hand: egui::pos2(410.0, 330.0),
    };
    film.cut(1.0);
    film.roll(1.4);
    film.click("Copy the words");
    film.roll(1.4);

    film.show(|v| {
        v.phase = Phase::Knocking {
            name: "Sam".into(),
            number: "4821".into(),
        };
    });
    film.roll(2.4);
    std::thread::sleep(Duration::from_millis(800));
    film.click("Let Claude work");
    film.roll(0.4);
    film.click("Allow");
    film.show(|v| {
        v.phase = sam();
        v.connected_for = Some(Duration::ZERO);
        v.access = Access {
            mode: Mode::LetClaudeWork,
            control: true,
            ..Access::default()
        };
    });
    film.roll(1.0);
    film.deed(
        Icon::Message,
        "Hi! I am going to find out why your printer stopped working.",
        None,
        1.9,
    );
    film.deed(Icon::Look, "Look at this PC's details", None, 1.9);
    film.deed(
        Icon::Command,
        "See what is waiting to be printed",
        Some("Get-PrintJob -PrinterName 'Canon TS3500'"),
        2.4,
    );
    film.deed(Icon::File, "Move three stuck jobs out of the way", None, 2.8);
    film.show(|v| v.undoable = 3);
    film.deed(Icon::Hand, "Click the mouse", None, 2.4);

    let title = "Restart the part of Windows that handles printing";
    let command = "Restart-Service Spooler -Force";
    let mut waiting = entry(90, title, Some(command), Status::Waiting, 1);
    waiting.icon = Icon::Command;
    film.show(|v| {
        v.feed.push(waiting);
        v.prompt = Some(Prompt {
            id: 90,
            ask: Ask::Approve {
                title: title.into(),
                detail: Some(command.into()),
                why: None,
                kind: Kind::Commands,
                always: Some("It uses administrator rights."),
                lasting: true,
            },
        });
        v.waiting_prompts = 1;
    });
    film.roll(2.3);
    std::thread::sleep(Duration::from_millis(800));
    film.click("Yes");
    film.show(|v| {
        v.prompt = None;
        v.commands = 1;
        v.feed.last_mut().unwrap().status = Status::Working;
    });
    film.roll(2.2);
    film.show(|v| v.feed.last_mut().unwrap().status = Status::Done);
    film.deed(Icon::Command, "Print a test page", None, 1.6);
    // He passes the time while something takes longer.
    film.show(|v| v.feed.last_mut().unwrap().status = Status::Working);
    for _ in 0..40 {
        film.cut(0.5);
        if film.harness.state().stage().is_skating() {
            break;
        }
    }
    film.roll(5.2);
    film.show(|v| v.feed.last_mut().unwrap().status = Status::Done);
    film.deed(
        Icon::Message,
        "Your printer works again. Have a lovely evening!",
        None,
        2.4,
    );
    film.show(|v| {
        v.phase = Phase::Ended;
        v.code = None;
    });
    film.roll(4.0);
    println!("{} pictures", film.frame);
}
