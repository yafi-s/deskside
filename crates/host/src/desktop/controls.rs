//! Reads and operates buttons, fields and menus through the interface Windows
//! offers to screen readers. This is more reliable than clicking pixels and
//! works even when a window is partly covered.

use std::fmt::Write as _;
use std::sync::OnceLock;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use deskside_core::clean;
use deskside_core::protocol::{Button, FailKind, InputAction, UiAction};

use uiautomation::patterns::{
    UIExpandCollapsePattern, UIInvokePattern, UISelectionItemPattern, UITogglePattern, UIValuePattern,
};
use uiautomation::types::{ControlType, UIProperty};
use uiautomation::{UIAutomation, UIElement};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::UI::Accessibility::{CUIAutomation8, IUIAutomation, IUIAutomation2};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
use windows::core::Interface as _;

use super::screen::{handle, is_ours, require_normal_desktop};
use crate::fail::{Fail, Result};

const MAX_ELEMENTS: usize = 600;
const MAX_DEPTH: usize = 40;
const MAX_CHILDREN: usize = 200;
const BUDGET: Duration = Duration::from_secs(6);
/// A control that opens a dialog may not return until the dialog closes.
const PATIENCE: Duration = Duration::from_secs(8);

enum Job {
    Tree {
        window: Option<u64>,
        reply: Sender<Result<String>>,
    },
    Act {
        element: u32,
        action: UiAction,
        reply: Sender<Result<Next>>,
    },
}

/// What remains to be done with ordinary mouse input.
enum Next {
    Done(String),
    Click(i32, i32),
}

pub fn tree(window: Option<u64>) -> Result<String> {
    require_normal_desktop()?;
    let (reply, answer) = channel();
    ask(Job::Tree { window, reply }, &answer)
}

pub fn act(element: u32, action: &UiAction) -> Result<String> {
    require_normal_desktop()?;
    super::input::wait_for_friend()?;
    let (reply, answer) = channel();
    match ask(
        Job::Act {
            element,
            action: action.clone(),
            reply,
        },
        &answer,
    )? {
        Next::Done(text) => Ok(text),
        Next::Click(x, y) => {
            super::input::input(&InputAction::Click {
                x,
                y,
                button: Button::Left,
                count: 1,
                modifiers: Vec::new(),
            })?;
            Ok("clicked it".into())
        }
    }
}

fn ask<T>(job: Job, answer: &Receiver<Result<T>>) -> Result<T> {
    static WORKER: OnceLock<std::sync::Mutex<Sender<Job>>> = OnceLock::new();
    let start = || {
        let (jobs, inbox) = channel();
        std::thread::spawn(move || work(&inbox));
        jobs
    };
    let worker = WORKER.get_or_init(|| std::sync::Mutex::new(start()));
    {
        let mut worker = worker.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Err(returned) = worker.send(job) {
            *worker = start();
            let _ = worker.send(returned.0);
        }
    }
    match answer.recv_timeout(PATIENCE) {
        Ok(result) => result,
        Err(_) => {
            // The worker is stuck inside another program. Leave it behind and
            // use a new one next time.
            *worker.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = start();
            Err(Fail::new(
                FailKind::TimedOut,
                "that program is not responding, or it opened a dialog. Take a screenshot to see.",
            ))
        }
    }
}

/// Element handles belong to this thread, so everything about them stays here.
fn work(inbox: &Receiver<Job>) {
    // SAFETY: this thread owns no windows and stays multithreaded for its
    // whole life, as UI Automation requires.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let automation = connect();
    let mut elements: Vec<UIElement> = Vec::new();
    while let Ok(job) = inbox.recv() {
        match (&automation, job) {
            (Ok(automation), Job::Tree { window, reply }) => {
                let _ = reply.send(read(automation, window, &mut elements));
            }
            (Ok(_), Job::Act { element, action, reply }) => {
                let _ = reply.send(operate(&elements, element, &action));
            }
            (Err(e), Job::Tree { reply, .. }) => drop(reply.send(Err(e.clone()))),
            (Err(e), Job::Act { reply, .. }) => drop(reply.send(Err(e.clone()))),
        }
    }
}

fn connect() -> Result<UIAutomation> {
    // SAFETY: COM is initialised on this thread, and the interfaces are
    // reference counted by the wrappers.
    unsafe {
        let raw: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| Fail::error(format!("Windows' accessibility service is unavailable: {e}")))?;
        if let Ok(tuned) = raw.cast::<IUIAutomation2>() {
            let _ = tuned.SetConnectionTimeout(1_000);
            let _ = tuned.SetTransactionTimeout(2_000);
        }
        Ok(UIAutomation::from(raw))
    }
}

fn read(automation: &UIAutomation, window: Option<u64>, elements: &mut Vec<UIElement>) -> Result<String> {
    let failed = |e: uiautomation::Error| Fail::error(format!("could not read that window: {e}"));
    let window = match window {
        Some(id) => handle(id)?,
        // SAFETY: takes no arguments; null is rejected below.
        None => unsafe { GetForegroundWindow() },
    };
    if window.is_invalid() {
        return Err(Fail::error("no window is in front"));
    }
    if is_ours(window) {
        return Err(Fail::new(
            FailKind::NotAllowed,
            "that is the Deskside window, which only your friend can use",
        ));
    }
    let cache = automation.create_cache_request().map_err(failed)?;
    for property in [
        UIProperty::Name,
        UIProperty::ControlType,
        UIProperty::IsEnabled,
        UIProperty::IsOffscreen,
        UIProperty::IsPassword,
        UIProperty::HasKeyboardFocus,
    ] {
        cache.add_property(property).map_err(failed)?;
    }
    let walker = automation.get_control_view_walker().map_err(failed)?;
    let root = automation
        .element_from_handle_build_cache(window.into(), &cache)
        .map_err(failed)?;

    elements.clear();
    let start = Instant::now();
    let mut out = String::new();
    let mut cut = false;
    let mut stack = vec![(root, 0usize)];
    while let Some((element, depth)) = stack.pop() {
        if elements.len() >= MAX_ELEMENTS || start.elapsed() > BUDGET {
            cut = true;
            break;
        }
        let hidden = depth > 0 && element.is_cached_offscreen().unwrap_or(false);
        let shown = !hidden && describe(&element, elements.len(), depth, &mut out);
        if depth < MAX_DEPTH && !hidden {
            let mut children = Vec::new();
            let mut next = walker.get_first_child_build_cache(&element, &cache);
            while let Ok(child) = next {
                if children.len() >= MAX_CHILDREN || start.elapsed() > BUDGET {
                    cut = true;
                    break;
                }
                next = walker.get_next_sibling_build_cache(&child, &cache);
                children.push(child);
            }
            // Unnamed containers do not indent, which keeps the list short.
            let inner = if shown { depth + 1 } else { depth.max(1) };
            stack.extend(children.into_iter().rev().map(|c| (c, inner)));
        }
        if shown {
            elements.push(element);
        }
    }
    if elements.len() <= 1 {
        out.push_str(
            "(this program does not describe its controls, as many games do not; use a screenshot and click instead)\n",
        );
    }
    if cut {
        out.push_str("(there is more; this list was cut short)\n");
    }
    Ok(out)
}

/// Writes one line, or returns false for elements that say nothing useful.
fn describe(element: &UIElement, number: usize, depth: usize, out: &mut String) -> bool {
    let name = clean::line(&element.get_cached_name().unwrap_or_default(), 160);
    let kind = element.get_cached_control_type().unwrap_or(ControlType::Custom);
    let is_container = matches!(
        kind,
        ControlType::Pane
            | ControlType::Group
            | ControlType::Custom
            | ControlType::Window
            | ControlType::Image
            | ControlType::Separator
    );
    if depth > 0 && name.is_empty() && is_container {
        return false;
    }
    let _ = write!(out, "{}[{number}] {kind:?}", "  ".repeat(depth.min(12)));
    if !name.is_empty() {
        let _ = write!(out, " \"{name}\"");
    }
    if element.is_cached_password().unwrap_or(false) {
        out.push_str(" (password field)");
    } else if matches!(kind, ControlType::Edit | ControlType::ComboBox)
        && let Ok(value) = element.get_pattern::<UIValuePattern>().and_then(|p| p.get_value())
    {
        let value = clean::line(&value, 200);
        if !value.is_empty() && value != name {
            let _ = write!(out, " = \"{value}\"");
        }
    }
    if matches!(kind, ControlType::CheckBox)
        && let Ok(state) = element
            .get_pattern::<UITogglePattern>()
            .and_then(|p| p.get_toggle_state())
    {
        let _ = write!(out, " ({state:?})");
    }
    if !element.is_cached_enabled().unwrap_or(true) {
        out.push_str(" (disabled)");
    }
    if element.has_cached_keyboard_focus().unwrap_or(false) {
        out.push_str(" (focused)");
    }
    out.push('\n');
    true
}

fn operate(elements: &[UIElement], number: u32, action: &UiAction) -> Result<Next> {
    let element = elements
        .get(number as usize)
        .ok_or_else(|| Fail::not_found("there is no such number in the last list; read the window again"))?;
    let gone = |e: uiautomation::Error| {
        Fail::error(format!(
            "that did not work ({e}). The window may have changed; read it again."
        ))
    };
    let owner = element.get_process_id().map_err(gone)?;
    if owner == std::process::id() {
        return Err(Fail::new(
            FailKind::NotAllowed,
            "that belongs to the Deskside window, which only your friend can use",
        ));
    }
    if !element.is_enabled().map_err(gone)? {
        return Err(Fail::error("that control is disabled right now"));
    }
    let done = |text: &str| Ok(Next::Done(text.into()));
    match action {
        UiAction::Invoke => {
            if let Ok(pattern) = element.get_pattern::<UIInvokePattern>() {
                pattern.invoke().map_err(gone)?;
                return done("pressed it");
            }
            if let Ok(pattern) = element.get_pattern::<UISelectionItemPattern>() {
                pattern.select().map_err(gone)?;
                return done("selected it");
            }
            if let Ok(pattern) = element.get_pattern::<UITogglePattern>() {
                pattern.toggle().map_err(gone)?;
                return done("toggled it");
            }
            centre(element)
        }
        UiAction::Click => centre(element),
        UiAction::Focus => element.set_focus().map_err(gone).and_then(|()| done("focused it")),
        UiAction::SetText { text } => {
            if element.is_password().unwrap_or(false) {
                return Err(Fail::new(
                    FailKind::NotAllowed,
                    "Claude does not fill in password fields; ask your friend to type it",
                ));
            }
            let pattern = element
                .get_pattern::<UIValuePattern>()
                .map_err(|_| Fail::error("that control cannot be filled in directly; click it and type instead"))?;
            pattern.set_value(text).map_err(gone)?;
            done("filled it in")
        }
        UiAction::Toggle => element
            .get_pattern::<UITogglePattern>()
            .and_then(|p| p.toggle())
            .map_err(gone)
            .and_then(|()| done("toggled it")),
        UiAction::Select => element
            .get_pattern::<UISelectionItemPattern>()
            .and_then(|p| p.select())
            .map_err(gone)
            .and_then(|()| done("selected it")),
        UiAction::Expand => element
            .get_pattern::<UIExpandCollapsePattern>()
            .and_then(|p| p.expand())
            .map_err(gone)
            .and_then(|()| done("expanded it")),
        UiAction::Collapse => element
            .get_pattern::<UIExpandCollapsePattern>()
            .and_then(|p| p.collapse())
            .map_err(gone)
            .and_then(|()| done("collapsed it")),
    }
}

fn centre(element: &UIElement) -> Result<Next> {
    let area = element
        .get_bounding_rectangle()
        .map_err(|e| Fail::error(format!("could not find that control on screen: {e}")))?;
    let (width, height) = (area.get_right() - area.get_left(), area.get_bottom() - area.get_top());
    if width <= 0 || height <= 0 {
        return Err(Fail::error("that control is not visible right now"));
    }
    Ok(Next::Click(area.get_left() + width / 2, area.get_top() + height / 2))
}
