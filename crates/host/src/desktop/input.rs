//! Mouse and keyboard, with the friend always in charge.
//!
//! If the friend touches the mouse or keyboard, Claude's input is refused
//! until they have been idle for a moment. That is detected by comparing the
//! time of the PC's last input with the time of our own, which needs no
//! system-wide keyboard hook.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};

use deskside_core::protocol::{Button, FailKind, InputAction};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetLastInputInfo, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, LASTINPUTINFO, MAPVK_VK_TO_VSC, MOUSE_EVENT_FLAGS,
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN,
    MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK,
    MOUSEEVENTF_WHEEL, MOUSEINPUT, MapVirtualKeyW, SendInput, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetCursorPos, GetForegroundWindow, GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_SWAPBUTTON, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SetCursorPos, WindowFromPoint,
};

use super::Hands;
use super::screen::{is_ours, process_of, require_normal_desktop};
use crate::fail::{Fail, Result};

/// The friend must leave mouse and keyboard alone this long.
const IDLE_MS: u32 = 1_200;
/// How long to wait for that before giving up. Clicking "Yes" is itself a use
/// of the mouse, so an approved action always starts by waiting.
const PATIENCE: Duration = Duration::from_secs(6);

/// Tick of the newest input known to be ours.
static OURS: AtomicU32 = AtomicU32::new(0);
/// Tick of the newest input known to be the friend's.
static THEIRS: AtomicU32 = AtomicU32::new(0);
/// Keys and buttons currently held down by us, as events that release them.
static HELD: Mutex<Vec<Held>> = Mutex::new(Vec::new());
/// One action at a time.
static TURN: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, PartialEq)]
enum Held {
    Key(u16),
    Button(Button),
}

/// Held while anything of ours changes what is in front or what is pressed.
pub fn turn() -> std::sync::MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub fn input(action: &InputAction) -> Result<()> {
    let _turn = turn();
    require_normal_desktop()?;
    wait_for_friend()?;
    if matches!(action, InputAction::Type { .. } | InputAction::Key { .. }) {
        // The friend has just clicked Yes in our window, so it has the
        // keyboard. Give it back to the program they were using.
        super::screen::step_aside();
    }
    note_hands(match action {
        InputAction::Type { .. } | InputAction::Key { .. } | InputAction::Hold { .. } => Hands::Keys,
        _ => Hands::Move,
    });
    let result = perform(action);
    if result.is_ok() {
        note_hands(match action {
            InputAction::Click { .. } | InputAction::Press => Hands::Click,
            InputAction::Type { .. } | InputAction::Key { .. } | InputAction::Hold { .. } => Hands::Keys,
            _ => Hands::Move,
        });
    }
    if result.is_err() {
        release_all();
    }
    result
}

/// The last thing Claude did with the mouse or keyboard, and when.
static LAST: Mutex<Option<(Hands, Instant)>> = Mutex::new(None);

fn note_hands(what: Hands) {
    *LAST.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((what, Instant::now()));
}

/// What Claude last did with the mouse and keyboard, and how long ago.
pub fn hands() -> Option<(Hands, Duration)> {
    let last = *LAST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    last.map(|(what, at)| (what, at.elapsed()))
}

fn perform(action: &InputAction) -> Result<()> {
    match action {
        InputAction::Move { x, y } => glide_to(*x, *y),
        InputAction::Press => {
            let at = pointer().ok_or_else(|| Fail::error("Windows did not say where the mouse is"))?;
            check_target(at.x, at.y)?;
            button_down(Button::Left)
        }
        InputAction::LetGo => button_up(Button::Left),
        InputAction::Hold { keys, milliseconds } => {
            check_keyboard_target()?;
            let codes = combination(keys)?;
            for key in &codes {
                press(*key)?;
            }
            let until = Instant::now() + Duration::from_millis(u64::from(*milliseconds).min(30_000));
            while Instant::now() < until {
                sleep(Duration::from_millis(20));
                // Another window in front, or the friend, ends it early.
                check_keyboard_target()?;
                check_friend_idle()?;
            }
            for key in codes.iter().rev() {
                release(*key)?;
            }
            Ok(())
        }
        InputAction::Click {
            x,
            y,
            button,
            count,
            modifiers,
        } => {
            check_target(*x, *y)?;
            let modifiers = codes(modifiers)?;
            glide_to(*x, *y)?;
            sleep(Duration::from_millis(30));
            check_target(*x, *y)?;
            for key in &modifiers {
                press(*key)?;
            }
            for turn in 0..(*count).clamp(1, 3) {
                if turn > 0 {
                    sleep(Duration::from_millis(60));
                }
                button_down(*button)?;
                sleep(Duration::from_millis(15));
                button_up(*button)?;
            }
            for key in modifiers.iter().rev() {
                release(*key)?;
            }
            Ok(())
        }
        InputAction::Drag { from, to, modifiers } => {
            check_target(from[0], from[1])?;
            check_target(to[0], to[1])?;
            let modifiers = codes(modifiers)?;
            glide_to(from[0], from[1])?;
            sleep(Duration::from_millis(40));
            for key in &modifiers {
                press(*key)?;
            }
            button_down(Button::Left)?;
            sleep(Duration::from_millis(60));
            const STEPS: i32 = 24;
            for step in 1..=STEPS {
                check_friend_idle()?;
                move_to(
                    from[0] + (to[0] - from[0]) * step / STEPS,
                    from[1] + (to[1] - from[1]) * step / STEPS,
                )?;
                sleep(Duration::from_millis(10));
            }
            check_target(to[0], to[1])?;
            sleep(Duration::from_millis(60));
            button_up(Button::Left)?;
            for key in modifiers.iter().rev() {
                release(*key)?;
            }
            Ok(())
        }
        InputAction::Scroll {
            x,
            y,
            modifiers,
            down,
            right,
        } => {
            check_target(*x, *y)?;
            let modifiers = codes(modifiers)?;
            glide_to(*x, *y)?;
            for key in &modifiers {
                press(*key)?;
            }
            for (amount, flag) in [(-down, MOUSEEVENTF_WHEEL), (*right, MOUSEEVENTF_HWHEEL)] {
                for _ in 0..amount.unsigned_abs().min(50) {
                    send(&[mouse(flag, 0, 0, 120 * amount.signum())])?;
                    sleep(Duration::from_millis(8));
                }
            }
            for key in modifiers.iter().rev() {
                release(*key)?;
            }
            Ok(())
        }
        InputAction::Type { text } => type_text(text),
        InputAction::Key { keys, repeat } => {
            check_keyboard_target()?;
            let codes = combination(keys)?;
            for _ in 0..(*repeat).clamp(1, 100) {
                check_friend_idle()?;
                check_keyboard_target()?;
                for key in &codes {
                    press(*key)?;
                }
                for key in codes.iter().rev() {
                    release(*key)?;
                }
                sleep(Duration::from_millis(12));
            }
            Ok(())
        }
    }
}

fn codes(names: &[String]) -> Result<Vec<u16>> {
    names.iter().map(|name| key_code(name)).collect()
}

fn combination(keys: &str) -> Result<Vec<u16>> {
    // A plus sign by itself, or at the end, is the key and not a separator.
    let (keys, plus) = match keys.strip_suffix('+') {
        Some(rest) => (rest.strip_suffix('+').unwrap_or(rest), true),
        None => (keys, false),
    };
    let names = keys.split('+').map(str::trim).filter(|k| !k.is_empty());
    let codes = names
        .chain(plus.then_some("plus"))
        .map(key_code)
        .collect::<Result<Vec<u16>>>()?;
    if is_reserved(&codes) {
        return Err(Fail::new(
            FailKind::NotAllowed,
            "Windows only accepts Ctrl+Alt+Delete from your friend's own keyboard",
        ));
    }
    Ok(codes)
}

/// Moves the mouse like a hand would, so that the friend can follow it and
/// programs notice it on its way.
fn glide_to(x: i32, y: i32) -> Result<()> {
    let Some(from) = pointer() else { return move_to(x, y) };
    let far = f64::from(x - from.x).hypot(f64::from(y - from.y));
    if far < 6.0 {
        return move_to(x, y);
    }
    let whole =
        Duration::from_millis(110) + Duration::from_micros((far * 170.0) as u64).min(Duration::from_millis(240));
    let start = Instant::now();
    loop {
        let part = (start.elapsed().as_secs_f64() / whole.as_secs_f64()).min(1.0);
        if part >= 1.0 {
            return move_to(x, y);
        }
        check_friend_idle()?;
        // Quick at first, then settling on the target.
        let eased = 1.0 - (1.0 - part).powi(3);
        let between = |a: i32, b: i32| a + (f64::from(b - a) * eased).round() as i32;
        move_to(between(from.x, x), between(from.y, y))?;
        sleep(Duration::from_millis(8));
    }
}

fn type_text(text: &str) -> Result<()> {
    let text = text.replace("\r\n", "\n");
    for (index, c) in text.chars().enumerate() {
        // Focus can move while typing, for example to Deskside's own prompt.
        check_keyboard_target()?;
        if index % 16 == 0 {
            check_friend_idle()?;
        }
        match c {
            '\n' | '\r' => tap(0x0d)?,
            '\t' => tap(0x09)?,
            c => {
                let mut units = [0u16; 2];
                let events: Vec<INPUT> = c
                    .encode_utf16(&mut units)
                    .iter()
                    .flat_map(|u| {
                        [
                            key(0, *u, KEYEVENTF_UNICODE),
                            key(0, *u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
                        ]
                    })
                    .collect();
                send(&events)?;
            }
        }
        // Some programs drop characters that arrive all at once.
        sleep(Duration::from_millis(2));
    }
    Ok(())
}

fn tap(code: u16) -> Result<()> {
    press(code)?;
    release(code)
}

/// Waits until the friend has stopped using the mouse and keyboard.
pub fn wait_for_friend() -> Result<()> {
    let start = Instant::now();
    loop {
        match check_friend_idle() {
            Err(_) if start.elapsed() < PATIENCE => sleep(Duration::from_millis(100)),
            result => return result,
        }
    }
}

/// Refuses while the friend is using the PC themselves.
pub fn check_friend_idle() -> Result<()> {
    note_friend();
    // SAFETY: takes no arguments.
    let now = unsafe { GetTickCount() };
    let theirs = THEIRS.load(Ordering::Relaxed);
    if theirs != 0 && now.wrapping_sub(theirs) < IDLE_MS {
        return Err(Fail::new(
            FailKind::FriendIsBusy,
            "your friend is using the mouse or keyboard right now; wait a few seconds and take a new screenshot",
        ));
    }
    Ok(())
}

/// Attributes the PC's latest input to the friend unless we caused it.
fn note_friend() {
    let latest = last_input();
    if latest != OURS.load(Ordering::Relaxed) {
        THEIRS.store(latest.max(1), Ordering::Relaxed);
    }
}

fn last_input() -> u32 {
    let mut info = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: the size field is set as required and the struct outlives the call.
    let _ = unsafe { GetLastInputInfo(&raw mut info) };
    info.dwTime
}

fn send(events: &[INPUT]) -> Result<()> {
    // Look for the friend's input first; ours would hide it.
    note_friend();
    // SAFETY: the slice holds fully initialised INPUT values of the given size.
    let sent = unsafe { SendInput(events, size_of::<INPUT>() as i32) } as usize;
    OURS.store(last_input(), Ordering::Relaxed);
    if sent == events.len() {
        Ok(())
    } else {
        Err(Fail::error(
            "Windows blocked the input; a program running as administrator may be in front",
        ))
    }
}

/// An event that does nothing but counts as our input.
pub fn nudge() {
    let _ = send(&[mouse(MOUSEEVENTF_MOVE, 0, 0, 0)]);
}

/// Moves the pointer one pixel and back, if it rests inside Deskside's own
/// window. Returns whether it did.
///
/// The window library only learns where the pointer is when it moves. If
/// another window covered ours and went away under a resting hand, it would
/// drop the friend's next click without a sign. This tells it again.
pub fn remind_window_of_pointer() -> bool {
    let Some(at) = pointer() else { return false };
    if !is_inside_ours(at) {
        return false;
    }
    note_friend();
    let place = move |x: i32| {
        // SAFETY: only moves the pointer.
        let _ = unsafe { SetCursorPos(x, at.y) };
        // If Windows counts this as input, it is ours and not the friend's.
        OURS.store(last_input(), Ordering::Relaxed);
    };
    place(at.x + 1);
    let aside = match pointer() {
        Some(now) if now.x != at.x => now.x,
        _ => {
            // At the right edge of the screen.
            place(at.x - 1);
            at.x - 1
        }
    };
    // Back again, once the window has seen the first step, and only if the
    // friend has not moved the mouse in the meantime.
    std::thread::spawn(move || {
        sleep(Duration::from_millis(60));
        if pointer().is_some_and(|now| (now.x, now.y) == (aside, at.y)) {
            place(at.x);
        }
    });
    true
}

fn pointer() -> Option<POINT> {
    let mut at = POINT::default();
    // SAFETY: writes one POINT that outlives the call.
    unsafe { GetCursorPos(&raw mut at) }.ok().map(|()| at)
}

/// Inside the drawn part of our window; the title bar does not count.
fn is_inside_ours(at: POINT) -> bool {
    let (mut inside, mut area) = (at, RECT::default());
    // SAFETY: looks up a window and converts between coordinates, writing
    // only to the two locals.
    unsafe {
        let window = WindowFromPoint(at);
        is_ours(window)
            && ScreenToClient(window, &raw mut inside).as_bool()
            && GetClientRect(window, &raw mut area).is_ok()
            && (0..area.right).contains(&inside.x)
            && (0..area.bottom).contains(&inside.y)
    }
}

fn mouse(flags: MOUSE_EVENT_FLAGS, dx: i32, dy: i32, data: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data as u32,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn key(code: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(code),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn move_to(x: i32, y: i32) -> Result<()> {
    // SAFETY: only reads system metrics.
    let [left, top, width, height] = [
        SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
        SM_CXVIRTUALSCREEN,
        SM_CYVIRTUALSCREEN,
    ]
    .map(|m| unsafe { GetSystemMetrics(m) });
    if !(left..left + width).contains(&x) || !(top..top + height).contains(&y) {
        return Err(Fail::error(format!("({x}, {y}) is outside the screen")));
    }
    let flags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
    send(&[mouse(flags, scaled(x, left, width), scaled(y, top, height), 0)])?;
    let mut at = POINT::default();
    // SAFETY: writes one POINT that outlives the call.
    if unsafe { GetCursorPos(&raw mut at) }.is_ok()
        && (at.x, at.y) != (x, y)
        && (at.x - x).abs() <= 2
        && (at.y - y).abs() <= 2
    {
        // Rounding put the pointer a pixel away; correct it.
        send(&[mouse(
            flags,
            scaled(2 * x - at.x, left, width),
            scaled(2 * y - at.y, top, height),
            0,
        )])?;
    }
    Ok(())
}

/// Maps a pixel to Windows' 0..65535 range over the whole desktop.
fn scaled(at: i32, origin: i32, length: i32) -> i32 {
    let (offset, length) = (i64::from(at - origin), i64::from(length.max(1)));
    ((offset * 65_536 + length - 1) / length).clamp(0, 65_535) as i32
}

fn button_events(button: Button) -> (MOUSE_EVENT_FLAGS, MOUSE_EVENT_FLAGS) {
    // SAFETY: only reads a system metric.
    let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
    match (button, swapped) {
        (Button::Left, false) | (Button::Right, true) => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        (Button::Right, false) | (Button::Left, true) => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        (Button::Middle, _) => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
    }
}

fn held() -> std::sync::MutexGuard<'static, Vec<Held>> {
    HELD.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn button_down(button: Button) -> Result<()> {
    held().push(Held::Button(button));
    send(&[mouse(button_events(button).0, 0, 0, 0)])
}

fn button_up(button: Button) -> Result<()> {
    held().retain(|h| *h != Held::Button(button));
    send(&[mouse(button_events(button).1, 0, 0, 0)])
}

fn press(code: u16) -> Result<()> {
    held().push(Held::Key(code));
    send(&[plain_key(code, KEYBD_EVENT_FLAGS(0))])
}

fn release(code: u16) -> Result<()> {
    held().retain(|h| *h != Held::Key(code));
    send(&[plain_key(code, KEYEVENTF_KEYUP)])
}

fn plain_key(code: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    // Arrows, navigation keys, the Windows keys and a few others.
    let extended = matches!(code, 0x21..=0x28 | 0x2d | 0x2e | 0x5b..=0x5d | 0x6f | 0x90 | 0xa3 | 0xa5);
    // SAFETY: a pure lookup.
    let scan = unsafe { MapVirtualKeyW(u32::from(code), MAPVK_VK_TO_VSC) } as u16;
    key(code, scan, if extended { flags | KEYEVENTF_EXTENDEDKEY } else { flags })
}

/// Lets go of everything, for Stop and for errors half-way.
pub fn release_all() {
    let all = std::mem::take(&mut *held());
    for item in all.into_iter().rev() {
        let _ = match item {
            Held::Key(code) => send(&[plain_key(code, KEYEVENTF_KEYUP)]),
            Held::Button(button) => send(&[mouse(button_events(button).1, 0, 0, 0)]),
        };
    }
}

fn check_target(x: i32, y: i32) -> Result<()> {
    // SAFETY: a pure lookup; null is handled by the callee.
    let window = unsafe { WindowFromPoint(POINT { x, y }) };
    if !window.is_invalid() && is_ours(window) && super::screen::make_room(window, x, y) {
        // What was under it is not what Claude saw there.
        return Err(Fail::error(
            "the Deskside window was in the way and has just moved aside; take a new look before you click there",
        ));
    }
    check_window(window)
}

fn check_keyboard_target() -> Result<()> {
    // SAFETY: takes no arguments.
    check_window(unsafe { GetForegroundWindow() })
}

/// Claude may not click its own Allow button, and Windows ignores input aimed
/// at administrator programs without saying so.
fn check_window(window: HWND) -> Result<()> {
    if window.is_invalid() {
        return Ok(());
    }
    if is_ours(window) {
        return Err(Fail::new(
            FailKind::NotAllowed,
            "the Deskside window is there, and only your friend can use it. Work around it or ask them to move it.",
        ));
    }
    if is_admin_program(window) && !is_elevated(None) {
        return Err(Fail::error(
            "that program runs as administrator, so Windows ignores remote input to it. Ask your friend to do this step.",
        ));
    }
    Ok(())
}

fn is_admin_program(window: HWND) -> bool {
    is_elevated(Some(process_of(window)))
}

/// `None` asks about Deskside itself.
fn is_elevated(pid: Option<u32>) -> bool {
    // SAFETY: every handle opened here is closed here, and the token query
    // writes one TOKEN_ELEVATION of the size given.
    unsafe {
        let process = match pid {
            Some(pid) => match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                Ok(process) => process,
                Err(_) => return true, // not even allowed to look
            },
            None => GetCurrentProcess(),
        };
        let mut token = HANDLE::default();
        let opened = OpenProcessToken(process, TOKEN_QUERY, &raw mut token);
        if pid.is_some() {
            let _ = CloseHandle(process);
        }
        if opened.is_err() {
            return true;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut len = 0;
        let read = GetTokenInformation(
            token,
            TokenElevation,
            Some((&raw mut elevation).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &raw mut len,
        );
        let _ = CloseHandle(token);
        read.is_err() || elevation.TokenIsElevated != 0
    }
}

fn is_reserved(codes: &[u16]) -> bool {
    codes.contains(&0x11) && codes.contains(&0x12) && codes.contains(&0x2e)
}

fn key_code(name: &str) -> Result<u16> {
    let lower = name.to_lowercase();
    Ok(match lower.as_str() {
        "ctrl" | "control" => 0x11,
        "alt" => 0x12,
        "shift" => 0x10,
        "win" | "windows" | "super" | "super_l" | "cmd" | "meta" => 0x5b,
        "enter" | "return" | "kp_enter" => 0x0d,
        "tab" => 0x09,
        "esc" | "escape" => 0x1b,
        "space" => 0x20,
        "backspace" => 0x08,
        "delete" | "del" => 0x2e,
        "insert" | "ins" => 0x2d,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" | "page_up" | "pgup" | "prior" => 0x21,
        "pagedown" | "page_down" | "pgdn" | "next" => 0x22,
        "left" => 0x25,
        "up" => 0x26,
        "right" => 0x27,
        "down" => 0x28,
        "printscreen" | "print" | "prtsc" => 0x2c,
        "capslock" | "caps_lock" => 0x14,
        "numlock" => 0x90,
        "menu" | "apps" => 0x5d,
        "plus" | "=" | "equal" => 0xbb,
        "minus" | "-" => 0xbd,
        "," | "comma" => 0xbc,
        "." | "period" => 0xbe,
        "/" | "slash" => 0xbf,
        "`" | "~" => 0xc0,
        ";" => 0xba,
        "'" => 0xde,
        "[" => 0xdb,
        "]" => 0xdd,
        "\\" => 0xdc,
        _ => {
            let bytes = lower.as_bytes();
            match bytes {
                [c @ b'a'..=b'z'] => u16::from(c.to_ascii_uppercase()),
                [c @ b'0'..=b'9'] => u16::from(*c),
                [b'f', digits @ ..] => match std::str::from_utf8(digits).ok().and_then(|d| d.parse::<u16>().ok()) {
                    Some(n @ 1..=24) => 0x6f + n,
                    _ => return Err(unknown_key(name)),
                },
                _ => return Err(unknown_key(name)),
            }
        }
    })
}

fn unknown_key(name: &str) -> Fail {
    Fail::error(format!(
        "\"{name}\" is not a key Deskside knows; use names like ctrl, enter, f5 or a"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Nothing here sends input: tests must not move anyone's mouse.

    #[test]
    fn keys_have_the_right_codes() {
        for (name, code) in [
            ("ctrl", 0x11),
            ("a", 0x41),
            ("Z", 0x5a),
            ("7", 0x37),
            ("f1", 0x70),
            ("F12", 0x7b),
            ("Enter", 0x0d),
        ] {
            assert_eq!(key_code(name).unwrap(), code, "{name}");
        }
        assert!(key_code("f25").is_err() && key_code("hyper").is_err() && key_code("").is_err());
        assert!(is_reserved(&[0x11, 0x12, 0x2e]));
    }

    #[test]
    fn pixels_map_across_monitors_and_back() {
        // Windows turns the value back into a pixel by truncating.
        let back = |v: i32, origin: i32, len: i32| origin + (i64::from(v) * i64::from(len) / 65_536) as i32;
        for (origin, len) in [(0, 1920), (-1920, 4480), (-2560, 7680), (0, 1366)] {
            for at in origin..origin + len {
                assert_eq!(back(scaled(at, origin, len), origin, len), at, "{at} in {origin}+{len}");
            }
        }
    }
}
