//! Decides, on the friend's PC, whether a request runs, asks, or is refused.
//!
//! What a command would do is judged in `effect.rs`, from what PowerShell's own
//! parser finds in it. That is a guard against mistakes and surprises, not a
//! sandbox: a command that is allowed to run can do whatever the friend's own
//! account can. The friend's window says so.

use std::collections::HashSet;

use deskside_core::protocol::{Access, FailKind, InputAction, Mode, Request, UiAction};

use crate::effect::Effect;
use crate::fail::Fail;

/// Groups of actions the friend can allow for the rest of the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Files,
    Commands,
    Downloads,
    Open,
    Control,
}

impl Kind {
    /// Finishes the sentence "Yes to all …".
    pub fn plural(self) -> &'static str {
        match self {
            Self::Files => "file changes",
            Self::Commands => "commands",
            Self::Downloads => "downloads",
            Self::Open => "opening things",
            Self::Control => "mouse and keyboard use",
        }
    }
}

/// What one "yes" can cover for the rest of a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Topic {
    Kind(Kind),
    Effect(Effect),
    /// Administrator rights. Windows asks as well, the first time.
    Admin,
    /// Programs, and links that start one.
    Programs,
    /// Places where files do something by themselves.
    Places,
    /// Whole folders at once, with the tools that can undo it.
    Folders,
    /// Files that are copied to the helper.
    Copies,
}

/// Something about a request that the friend should know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reason {
    pub text: &'static str,
    pub topic: Topic,
    /// Asked about even when the friend lets Claude work.
    pub serious: bool,
    /// One yes may cover the rest of the session.
    pub can_last: bool,
}

#[derive(Debug, PartialEq)]
pub enum Verdict {
    Run,
    Ask {
        kind: Kind,
        /// What is special about it, if anything.
        always: Option<&'static str>,
        /// What a "yes" for the rest of the session would cover.
        lasting: Option<Topic>,
    },
    Refuse(Fail),
}

/// What the friend has already agreed to in this session.
#[derive(Debug, Default)]
pub struct Grants(HashSet<Topic>);

impl Grants {
    pub fn allow(&mut self, topic: Topic) {
        self.0.insert(topic);
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

/// `effect` is what a command would do, and `found` a reason found by looking
/// at the files involved.
pub fn judge(
    request: &Request,
    access: Access,
    grants: &Grants,
    effect: Option<Effect>,
    found: Option<Reason>,
) -> Verdict {
    let looks_at_screen = matches!(
        request,
        Request::Screenshot { .. } | Request::UiTree { .. } | Request::ListWindows
    );
    if looks_at_screen && !access.screen {
        return Verdict::Refuse(Fail::new(
            FailKind::NotAllowed,
            "your friend has turned screen sharing off",
        ));
    }
    let granted = |topic: Topic| grants.0.contains(&topic);
    if matches!(request, Request::FetchFile { .. }) {
        // Nothing changes here, but a file leaves this PC.
        return if access.mode == Mode::LetClaudeWork && granted(Topic::Copies) {
            Verdict::Run
        } else {
            Verdict::Ask {
                kind: Kind::Files,
                always: Some("A copy of this file goes to your helper's PC."),
                lasting: (access.mode == Mode::LetClaudeWork).then_some(Topic::Copies),
            }
        };
    }
    let only_looks = matches!(request, Request::RunCommand { admin: false, .. }) && effect == Some(Effect::Looks);
    let Some(kind) = kind_of_change(request).filter(|_| !only_looks) else {
        return Verdict::Run;
    };
    if access.mode == Mode::LookOnly {
        return Verdict::Refuse(Fail::new(
            FailKind::NotAllowed,
            "your friend chose \"Just look\", so nothing can be changed. Ask them to switch if a change is needed.",
        ));
    }
    if kind == Kind::Control {
        // The mouse and keyboard have their own switch, which one Yes turns on.
        return if access.control || granted(Topic::Kind(kind)) {
            Verdict::Run
        } else {
            Verdict::Ask {
                kind,
                always: None,
                lasting: None,
            }
        };
    }
    let works = access.mode == Mode::LetClaudeWork;
    let mut open = reasons(request, effect).into_iter().chain(found).filter(|reason| {
        let settled = reason.can_last && granted(reason.topic);
        !settled && (reason.serious || !works)
    });
    if let Some(reason) = open.next() {
        // More than one thing to say: the friend hears the gravest, which is
        // first, and is asked every time.
        let alone = open.next().is_none();
        return Verdict::Ask {
            kind,
            always: Some(reason.text),
            lasting: (reason.can_last && alone).then_some(reason.topic),
        };
    }
    if works || granted(Topic::Kind(kind)) || reasons(request, effect).iter().any(|r| granted(r.topic)) {
        return Verdict::Run;
    }
    Verdict::Ask {
        kind,
        always: None,
        lasting: Some(Topic::Kind(kind)),
    }
}

/// What is special about a request, the gravest first.
fn reasons(request: &Request, effect: Option<Effect>) -> Vec<Reason> {
    match request {
        Request::RunCommand { admin, .. } => {
            // A command that could not be read counts as unreadable.
            let effect = effect.unwrap_or(Effect::Unreadable);
            let special = (effect > Effect::Changes).then(|| Reason {
                text: effect.reason(),
                topic: Topic::Effect(effect),
                serious: effect.is_serious(),
                can_last: effect.can_last(),
            });
            let rights = admin.then_some(Reason {
                text: "It uses administrator rights.",
                topic: Topic::Admin,
                serious: true,
                can_last: true,
            });
            special.into_iter().chain(rights).collect()
        }
        Request::Open { target } => risky_open(target).into_iter().collect(),
        _ => Vec::new(),
    }
}

fn risky_open(target: &str) -> Option<Reason> {
    // Runs text files as programs, or changes settings without asking.
    const SCRIPTS: [&str; 8] = [".reg", ".hta", ".vbs", ".js", ".jse", ".wsf", ".scr", ".vbe"];
    const PROGRAMS: [&str; 11] = [
        ".exe", ".msi", ".msix", ".appx", ".bat", ".cmd", ".com", ".ps1", ".jar", ".lnk", ".url",
    ];
    let lower = target.trim().trim_matches('"').to_lowercase();
    // A web page, or a page of the Settings app, only shows something.
    if ["https://", "http://", "ms-settings:"]
        .iter()
        .any(|s| lower.starts_with(s))
    {
        return None;
    }
    let reason = |text, serious| Reason {
        text,
        topic: Topic::Programs,
        serious,
        can_last: !serious,
    };
    if SCRIPTS.iter().any(|end| lower.ends_with(end)) || lower.ends_with(".cpl") {
        return Some(reason("It runs a script.", true));
    }
    if PROGRAMS.iter().any(|end| lower.ends_with(end)) {
        return Some(reason("It starts a program.", false));
    }
    let scheme = lower.split(':').next().unwrap_or("");
    (lower.contains(':') && scheme.len() > 1)
        .then_some(reason("It opens a special link that can start a program.", false))
}

/// `None` means the request only looks.
fn kind_of_change(request: &Request) -> Option<Kind> {
    Some(match request {
        Request::SystemInfo
        | Request::ListDir { .. }
        | Request::ReadFile { .. }
        | Request::FetchFile { .. }
        | Request::Glob { .. }
        | Request::Grep { .. }
        | Request::Screenshot { .. }
        | Request::ListWindows
        | Request::UiTree { .. }
        | Request::JobOutput { .. }
        | Request::Changes
        | Request::Tell { .. }
        | Request::Ask { .. }
        // Stopping our own command changes nothing by itself.
        | Request::StopJob { .. } => return None,
        Request::RunCommand { .. } => Kind::Commands,
        Request::WriteFile { .. }
        | Request::EditFile { .. }
        | Request::MakeDir { .. }
        | Request::Move { .. }
        | Request::Copy { .. }
        | Request::Delete { .. }
        | Request::Undo { .. } => Kind::Files,
        Request::Download { .. } => Kind::Downloads,
        Request::Open { .. } => Kind::Open,
        Request::Input { .. } => Kind::Control,
        Request::UiAct { .. } | Request::FocusWindow { .. } => Kind::Control,
    })
}

pub fn risky_place(path: &str) -> Option<Reason> {
    risky_words(path).map(|text| Reason {
        text,
        topic: Topic::Places,
        serious: true,
        can_last: true,
    })
}

fn risky_words(path: &str) -> Option<&'static str> {
    let lower = path.to_lowercase().replace('/', "\\");
    if lower.contains("\\start menu\\programs\\startup") {
        return Some("Files there start by themselves when Windows starts.");
    }
    if lower.contains(":\\windows\\")
        || lower.ends_with(":\\windows")
        || lower.contains("%windir%")
        || lower.contains("%systemroot%")
    {
        return Some("It changes Windows system files.");
    }
    if lower.contains("powershell\\") && lower.ends_with("profile.ps1") {
        return Some("That file runs whenever PowerShell starts.");
    }
    None
}

/// Short, plain sentence for the friend: what is about to happen.
pub fn describe(request: &Request) -> String {
    match request {
        Request::SystemInfo => "Look at this PC's details".into(),
        Request::ListDir { path, .. } => format!("Look in {path}"),
        Request::ReadFile { path, .. } => format!("Read {path}"),
        Request::FetchFile { path } => format!("Send {path} to your helper"),
        Request::Glob { root, pattern } => format!("Find {pattern} in {root}"),
        Request::Grep { root, pattern, .. } => format!("Search for \"{pattern}\" in {root}"),
        Request::Screenshot { window: Some(_), .. } => "Look at a window".into(),
        Request::Screenshot { .. } => "Look at your screen".into(),
        Request::ListWindows => "See which windows are open".into(),
        Request::UiTree { .. } => "Read the buttons and text in a window".into(),
        Request::JobOutput { .. } => "Check on a running command".into(),
        Request::Changes => "Review what has changed".into(),
        Request::WriteFile { path, .. } => format!("Write {path}"),
        Request::EditFile { path, .. } => format!("Edit {path}"),
        Request::MakeDir { path } => format!("Make the folder {path}"),
        Request::Move { from, to, .. } => format!("Move {from} to {to}"),
        Request::Copy { from, to, .. } => format!("Copy {from} to {to}"),
        Request::Delete { path } => format!("Delete {path}"),
        Request::Download { url, path, .. } => format!("Download {url} to {path}"),
        Request::RunCommand { why: Some(why), .. } if !why.trim().is_empty() => why.clone(),
        Request::RunCommand { admin: true, .. } => "Run a command as administrator".into(),
        Request::RunCommand { .. } => "Run a command".into(),
        Request::StopJob { .. } => "Stop a running command".into(),
        Request::Open { target } => format!("Open {target}"),
        Request::Input { action } => match action {
            InputAction::Move { .. } => "Move the mouse".into(),
            InputAction::Click { .. } => "Click the mouse".into(),
            InputAction::Drag { .. } => "Drag with the mouse".into(),
            InputAction::Scroll { .. } => "Scroll".into(),
            InputAction::Press => "Press the mouse button".into(),
            InputAction::LetGo => "Let go of the mouse button".into(),
            InputAction::Hold { keys, .. } => format!("Hold {keys}"),
            InputAction::Type { text } => format!("Type \"{text}\""),
            InputAction::Key { keys, .. } => format!("Press {keys}"),
        },
        Request::FocusWindow { .. } => "Bring a window to the front".into(),
        Request::UiAct { action, .. } => match action {
            UiAction::SetText { text } => format!("Fill in \"{text}\""),
            _ => "Use a button or control".into(),
        },
        Request::Undo { change: None } => "Undo everything Claude changed".into(),
        Request::Undo { .. } => "Undo a change".into(),
        Request::Tell { .. } => "Send you a message".into(),
        Request::Ask { .. } => "Ask you a question".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(admin: bool) -> Request {
        Request::RunCommand {
            command: "x".into(),
            cwd: None,
            timeout_secs: None,
            background: false,
            admin,
            why: None,
        }
    }

    fn access(mode: Mode) -> Access {
        Access {
            mode,
            screen: true,
            control: false,
        }
    }

    fn asks(verdict: &Verdict) -> bool {
        matches!(verdict, Verdict::Ask { .. })
    }

    #[test]
    fn just_look_blocks_every_change() {
        let none = Grants::default();
        for (request, effect) in [
            (run(false), Some(Effect::Changes)),
            (run(false), None),
            (run(true), Some(Effect::Looks)),
            (Request::Undo { change: None }, None),
            (Request::Delete { path: "a".into() }, None),
            (
                Request::Input {
                    action: InputAction::Type { text: "x".into() },
                },
                None,
            ),
        ] {
            let verdict = judge(&request, access(Mode::LookOnly), &none, effect, None);
            assert!(matches!(verdict, Verdict::Refuse(_)), "{request:?}");
        }
        let look = judge(&run(false), access(Mode::LookOnly), &none, Some(Effect::Looks), None);
        assert_eq!(look, Verdict::Run);
    }

    #[test]
    fn a_file_never_leaves_without_a_click() {
        let mut grants = Grants::default();
        grants.allow(Topic::Kind(Kind::Files));
        let fetch = Request::FetchFile { path: "a".into() };
        for mode in [Mode::LookOnly, Mode::AskFirst, Mode::LetClaudeWork] {
            assert!(asks(&judge(&fetch, access(mode), &grants, None, None)));
        }
    }

    #[test]
    fn letting_claude_work_only_asks_about_serious_things() {
        let none = Grants::default();
        let work = |effect| judge(&run(false), access(Mode::LetClaudeWork), &none, Some(effect), None);
        for effect in [Effect::Looks, Effect::Changes, Effect::Installs, Effect::Registry] {
            assert_eq!(work(effect), Verdict::Run, "{effect:?}");
        }
        for effect in [
            Effect::Deletes,
            Effect::Unreadable,
            Effect::Restarts,
            Effect::Boot,
            Effect::Security,
            Effect::Accounts,
            Effect::Sends,
            Effect::Secrets,
            Effect::Erases,
            Effect::Ours,
        ] {
            assert!(
                matches!(
                    work(effect),
                    Verdict::Ask {
                        always: Some(_),
                        lasting: None,
                        ..
                    }
                ),
                "{effect:?}"
            );
        }
        assert!(
            asks(&judge(&run(false), access(Mode::LetClaudeWork), &none, None, None)),
            "what cannot be read asks"
        );
    }

    #[test]
    fn one_yes_covers_administrator_rights_but_not_more() {
        let mut grants = Grants::default();
        let ask = |grants: &Grants, effect| judge(&run(true), access(Mode::LetClaudeWork), grants, Some(effect), None);
        let Verdict::Ask {
            lasting: Some(topic), ..
        } = ask(&grants, Effect::Changes)
        else {
            panic!("administrator rights ask the first time");
        };
        grants.allow(topic);
        assert_eq!(ask(&grants, Effect::Changes), Verdict::Run);
        assert_eq!(ask(&grants, Effect::Registry), Verdict::Run);
        assert!(asks(&ask(&grants, Effect::Security)));
        assert!(asks(&ask(&grants, Effect::Erases)));
    }

    #[test]
    fn asking_first_asks_about_every_kind_once() {
        let mut grants = Grants::default();
        let ask = |grants: &Grants, effect| judge(&run(false), access(Mode::AskFirst), grants, Some(effect), None);
        assert!(matches!(
            ask(&grants, Effect::Changes),
            Verdict::Ask {
                always: None,
                lasting: Some(_),
                ..
            }
        ));
        grants.allow(Topic::Kind(Kind::Commands));
        assert_eq!(ask(&grants, Effect::Changes), Verdict::Run);
        assert!(
            asks(&ask(&grants, Effect::Installs)),
            "software is a question of its own"
        );
        grants.allow(Topic::Effect(Effect::Installs));
        assert_eq!(ask(&grants, Effect::Installs), Verdict::Run);
        assert!(asks(&ask(&grants, Effect::Restarts)));
    }

    #[test]
    fn mouse_and_keyboard_follow_their_switch() {
        let click = Request::Input {
            action: InputAction::Move { x: 1, y: 1 },
        };
        let none = Grants::default();
        let off = judge(&click, access(Mode::LetClaudeWork), &none, None, None);
        assert!(matches!(
            off,
            Verdict::Ask {
                kind: Kind::Control,
                ..
            }
        ));
        let on = Access {
            control: true,
            ..access(Mode::AskFirst)
        };
        assert_eq!(judge(&click, on, &none, None, None), Verdict::Run);
    }

    #[test]
    fn opening_a_program_asks_and_a_web_page_does_not() {
        assert!(risky_open("https://example.com").is_none());
        assert!(risky_open("C:\\a\\notes.txt").is_none());
        assert!(risky_open("ms-settings:display").is_none());
        assert!(risky_open("C:\\a\\setup.EXE").is_some_and(|r| !r.serious));
        assert!(risky_open("steam://run/1").is_some_and(|r| !r.serious));
        assert!(risky_open("C:\\a\\fix.reg").is_some_and(|r| r.serious));
    }

    #[test]
    fn autostart_and_windows_folders_ask() {
        assert!(
            risky_place(r"C:\Users\a\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Startup\x.bat").is_some()
        );
        assert!(risky_place(r"C:\Windows\System32\drivers\etc\hosts").is_some());
        assert!(risky_place(r"C:\Users\a\Documents\WindowsPowerShell\profile.ps1").is_some());
        assert!(risky_place(r"C:\Users\a\Documents\x.txt").is_none());
    }
}
