//! Screenshots, windows, and opening things.

use std::time::{Duration, Instant};

use deskside_core::protocol::FailKind;
use image::RgbImage;
use serde_json::{Value, json};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, DESKTOP_ACCESS_FLAGS, DESKTOP_CONTROL_FLAGS, OpenInputDesktop,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GA_ROOT, GWL_EXSTYLE, GetAncestor, GetCursorPos, GetForegroundWindow, GetWindowLongPtrW,
    GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, SW_RESTORE,
    SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow, SetWindowPos, ShowWindow,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};
use windows::core::{BOOL, HSTRING, PCWSTR, PWSTR, w};
use xcap::Monitor;

use super::{Shot, Target, Want, encode};
use crate::fail::{Fail, Result};

/// Takes a picture of one monitor, one window, or a region.
pub fn screenshot(target: &Target, max_edge: Option<u32>) -> Result<Shot> {
    require_normal_desktop()?;
    let monitors = Monitor::all().map_err(capture_failed)?;
    let bounds: Vec<[i32; 4]> = monitors.iter().map(area_of).collect::<Result<_>>()?;
    if bounds.is_empty() {
        return Err(Fail::error("this PC has no screen attached"));
    }
    let wanted = match (target.region, target.window) {
        (Some(region), _) => Some(region),
        (None, Some(id)) => {
            let window = handle(id)?;
            // SAFETY: `window` was checked to be a window; the call only reads.
            if unsafe { IsIconic(window) }.as_bool() {
                return Err(Fail::error("that window is minimised; bring it to the front first"));
            }
            Some(visible_rect(window)?)
        }
        (None, None) => None,
    };
    let index = match (wanted, target.display) {
        (Some([x, y, w, h]), _) => containing(&bounds, x + w / 2, y + h / 2),
        (None, Some(number)) => (number as usize)
            .checked_sub(1)
            .filter(|i| *i < bounds.len())
            .ok_or_else(|| Fail::not_found(format!("there is no display {number}; this PC has {}", bounds.len())))?,
        (None, None) => foreground_display(&bounds),
    };
    let [mx, my, mw, mh] = bounds[index];
    let [x, y, w, h] = match wanted {
        Some([x, y, w, h]) => {
            let (left, top) = (x.max(mx), y.max(my));
            let (right, bottom) = ((x + w).min(mx + mw), (y + h).min(my + mh));
            if right - left < 4 || bottom - top < 4 {
                return Err(Fail::error("that part of the desktop is not on any screen"));
            }
            [left, top, right - left, bottom - top]
        }
        None => bounds[index],
    };
    let full = capture(&monitors[index])?;
    let black = matches!(target.want, Want::Sharp | Want::Light) && is_black(&full);
    let picture = if [x, y, w, h] == bounds[index] {
        full
    } else {
        image::imageops::crop_imm(&full, (x - mx) as u32, (y - my) as u32, w as u32, h as u32).to_image()
    };
    let mut shot = encode(&picture, max_edge, target.want)?;
    let mut cursor = POINT::default();
    // SAFETY: writes one POINT that outlives the call.
    let _ = unsafe { GetCursorPos(&raw mut cursor) };
    shot.info["area"] = json!([x, y, w, h]);
    shot.info["display"] = json!(index + 1);
    shot.info["displays"] = json!(bounds);
    shot.info["cursor"] = json!([cursor.x, cursor.y]);
    if black {
        shot.info["note"] = json!(
            "the picture is completely black. A game in exclusive fullscreen looks like this; ask your friend to switch it to borderless or windowed mode."
        );
    }
    Ok(shot)
}

/// Waits until the screen has stopped changing after an action, so that a menu
/// that is still opening is not missed. A video never stops, so there is an
/// end to it.
pub fn settle() {
    const LONGEST: Duration = Duration::from_millis(1_600);
    let start = Instant::now();
    std::thread::sleep(Duration::from_millis(140));
    let Some(monitor) = Monitor::all().ok().and_then(|monitors| {
        let bounds: Vec<[i32; 4]> = monitors.iter().map(area_of).collect::<Result<_>>().ok()?;
        let index = foreground_display(&bounds);
        monitors.into_iter().nth(index)
    }) else {
        return;
    };
    let mut before: Option<Vec<u8>> = None;
    while start.elapsed() < LONGEST {
        let Ok(now) = capture(&monitor).map(|picture| outline(&picture)) else {
            return;
        };
        if before.as_deref().is_some_and(|before| alike(before, &now)) {
            return;
        }
        before = Some(now);
        std::thread::sleep(Duration::from_millis(90));
    }
}

/// The screen as a few hundred average brightnesses.
fn outline(picture: &RgbImage) -> Vec<u8> {
    let small = image::imageops::thumbnail(picture, 96, 54);
    small
        .pixels()
        .map(|p| ((u16::from(p[0]) + u16::from(p[1]) + u16::from(p[2])) / 3) as u8)
        .collect()
}

/// Small things may keep moving: a blinking cursor, the snow in our window.
fn alike(a: &[u8], b: &[u8]) -> bool {
    a.iter().zip(b).filter(|(a, b)| a.abs_diff(**b) > 10).count() <= 8
}

fn capture_failed(error: xcap::XCapError) -> Fail {
    Fail::error(format!("could not capture the screen: {error}"))
}

fn capture(monitor: &Monitor) -> Result<RgbImage> {
    // The HDR route reports "not supported" on ordinary screens.
    let picture = match monitor.capture_image_hdr_with_preview() {
        Ok(hdr) => hdr.rgba,
        Err(_) => monitor.capture_image().map_err(capture_failed)?,
    };
    let (width, height) = picture.dimensions();
    // Drop alpha: Windows leaves it at zero, which would look transparent.
    let rgb: Vec<u8> = picture
        .as_raw()
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    RgbImage::from_raw(width, height, rgb).ok_or_else(|| Fail::error("the screen changed while capturing; try again"))
}

fn is_black(picture: &RgbImage) -> bool {
    picture.as_raw().iter().step_by(97).all(|v| *v < 4)
}

fn area_of(monitor: &Monitor) -> Result<[i32; 4]> {
    let read = || {
        Ok::<_, xcap::XCapError>([
            monitor.x()?,
            monitor.y()?,
            monitor.width()? as i32,
            monitor.height()? as i32,
        ])
    };
    read().map_err(capture_failed)
}

fn containing(bounds: &[[i32; 4]], x: i32, y: i32) -> usize {
    bounds
        .iter()
        .position(|[mx, my, mw, mh]| (*mx..mx + mw).contains(&x) && (*my..my + mh).contains(&y))
        .unwrap_or(0)
}

fn foreground_display(bounds: &[[i32; 4]]) -> usize {
    // SAFETY: takes no arguments and may return null, which is handled.
    let window = unsafe { GetForegroundWindow() };
    visible_rect(window).map_or(0, |[x, y, w, h]| containing(bounds, x + w / 2, y + h / 2))
}

/// The lock screen and administrator prompts cannot be captured or clicked.
pub fn require_normal_desktop() -> Result<()> {
    // SAFETY: opens the current input desktop with read access and closes it.
    match unsafe { OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_ACCESS_FLAGS(1)) } {
        Ok(desktop) => {
            // SAFETY: the handle came from the call above.
            let _ = unsafe { CloseDesktop(desktop) };
            Ok(())
        }
        Err(_) => Err(Fail::error(
            "Windows is showing the lock screen or an administrator prompt, which only your friend can see and answer. Ask them, then try again.",
        )),
    }
}

/// Checks that an id from the window list is still a window.
pub fn handle(id: u64) -> Result<HWND> {
    let window = HWND(id as usize as *mut _);
    // SAFETY: IsWindow accepts any value and reports whether it is a window.
    if unsafe { IsWindow(Some(window)) }.as_bool() {
        Ok(window)
    } else {
        Err(Fail::not_found("that window is gone; list the windows again"))
    }
}

/// The part of a window people see, without its invisible resize border.
fn visible_rect(window: HWND) -> Result<[i32; 4]> {
    let mut rect = RECT::default();
    // SAFETY: both calls write at most one RECT, with the matching size.
    let read = unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut rect).cast(),
            size_of::<RECT>() as u32,
        )
        .or_else(|_| GetWindowRect(window, &raw mut rect))
    };
    read.map_err(|e| Fail::error(format!("could not find that window: {e}")))?;
    Ok([rect.left, rect.top, rect.right - rect.left, rect.bottom - rect.top])
}

pub fn process_of(window: HWND) -> u32 {
    let mut pid = 0;
    // SAFETY: writes one u32; an invalid window leaves it at zero.
    unsafe { GetWindowThreadProcessId(window, Some(&raw mut pid)) };
    pid
}

/// True for Deskside's own windows, which Claude must never operate.
pub fn is_ours(window: HWND) -> bool {
    // SAFETY: GetAncestor accepts any window handle.
    let root = unsafe { GetAncestor(window, GA_ROOT) };
    let window = if root.is_invalid() { window } else { root };
    process_of(window) == std::process::id()
}

fn program_of(window: HWND) -> String {
    let mut buffer = [0u16; 1_024];
    let mut len = buffer.len() as u32;
    // SAFETY: the buffer and its length match, and the handle is closed below.
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_of(window)) else {
            return String::new();
        };
        let read = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &raw mut len);
        let _ = CloseHandle(process);
        if read.is_err() {
            return String::new();
        }
    }
    let path = String::from_utf16_lossy(&buffer[..len as usize]);
    path.rsplit('\\').next().unwrap_or("").to_owned()
}

/// Every top-level window, front to back.
fn every_window() -> Result<Vec<HWND>> {
    unsafe extern "system" fn collect(window: HWND, out: LPARAM) -> BOOL {
        // SAFETY: `out` is the Vec passed below, alive for the whole call.
        unsafe { (*(out.0 as *mut Vec<HWND>)).push(window) };
        true.into()
    }
    let mut all: Vec<HWND> = Vec::new();
    // SAFETY: the callback only runs during this call and only pushes to `all`.
    unsafe { EnumWindows(Some(collect), LPARAM(&raw mut all as isize)) }
        .map_err(|e| Fail::error(format!("could not list the windows: {e}")))?;
    Ok(all)
}

/// The windows a person would see in the taskbar, front to back.
pub fn windows() -> Result<Value> {
    let all = every_window()?;
    // SAFETY: takes no arguments.
    let front = unsafe { GetForegroundWindow() };
    let list: Vec<Value> = all
        .into_iter()
        .filter(|w| is_shown(*w))
        .map(|w| {
            let mut title = [0u16; 512];
            // SAFETY: the buffer is passed with its length.
            let len = unsafe { GetWindowTextW(w, &mut title) } as usize;
            // SAFETY: only reads the window's state.
            let minimised = unsafe { IsIconic(w) }.as_bool();
            json!({
                "window": w.0 as usize,
                "title": String::from_utf16_lossy(&title[..len]),
                "program": program_of(w),
                "area": visible_rect(w).ok(),
                "minimised": minimised,
                "in_front": w == front,
            })
        })
        .filter(|v| v["title"] != "")
        .collect();
    Ok(json!({ "windows": list }))
}

fn is_shown(window: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: reads window state; the attribute is a u32 as documented.
    unsafe {
        let _ = DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        );
        IsWindowVisible(window).as_bool()
            && cloaked == 0
            && GetWindowLongPtrW(window, GWL_EXSTYLE) & WS_EX_TOOLWINDOW.0 as isize == 0
    }
}

pub fn focus(id: u64) -> Result<()> {
    let window = handle(id)?;
    if is_ours(window) {
        return Err(Fail::new(
            FailKind::NotAllowed,
            "that is the Deskside window, which only your friend can use",
        ));
    }
    let _turn = super::input::turn();
    super::input::wait_for_friend()?;
    // SAFETY: `window` is a valid window; these calls only change its state.
    unsafe {
        if IsIconic(window).as_bool() {
            let _ = ShowWindow(window, SW_RESTORE);
        }
        // Windows only lets the program with the latest input change the front
        // window, so tap a key that does nothing first.
        super::input::nudge();
        let _ = SetForegroundWindow(window);
    }
    std::thread::sleep(Duration::from_millis(120));
    // SAFETY: takes no arguments.
    if unsafe { GetForegroundWindow() } == window {
        Ok(())
    } else {
        Err(Fail::error(
            "Windows did not bring that window to the front; click it instead",
        ))
    }
}

/// If Deskside is in front, brings the window behind it to the front.
pub fn step_aside() {
    // SAFETY: takes no arguments.
    let front = unsafe { GetForegroundWindow() };
    if front.is_invalid() || !is_ours(front) {
        return;
    }
    let Ok(all) = every_window() else { return };
    // SAFETY: only reads the state of each window.
    let next = all
        .into_iter()
        .find(|w| is_shown(*w) && !is_ours(*w) && !unsafe { IsIconic(*w) }.as_bool());
    if let Some(next) = next {
        // SAFETY: `next` was just listed as a window.
        let _ = unsafe { SetForegroundWindow(next) };
        std::thread::sleep(Duration::from_millis(120));
    }
}

/// Moves Deskside's own window to a corner of its screen, away from a point
/// that Claude wants to use. It stays where it is while it asks something.
pub fn make_room(window: HWND, x: i32, y: i32) -> bool {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mut rect = RECT::default();
    // SAFETY: only reads about our own window, into structs of the right size.
    let window = unsafe {
        let window = GetAncestor(window, GA_ROOT);
        let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        let known = GetWindowRect(window, &raw mut rect).is_ok() && GetMonitorInfoW(monitor, &raw mut info).as_bool();
        let asking = GetWindowLongPtrW(window, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
        if !known || asking {
            return false;
        }
        window
    };
    let (wide, tall) = (rect.right - rect.left, rect.bottom - rect.top);
    let area = info.rcWork;
    let corners = [
        (area.right - wide, area.bottom - tall),
        (area.left, area.bottom - tall),
        (area.right - wide, area.top),
        (area.left, area.top),
    ];
    let free = |(left, top): &(i32, i32)| {
        const NEAR: i32 = 24;
        x < left - NEAR || x > left + wide + NEAR || y < top - NEAR || y > top + tall + NEAR
    };
    let Some((left, top)) = corners.into_iter().find(free) else {
        return false;
    };
    // SAFETY: moves our own window and nothing else.
    unsafe {
        SetWindowPos(
            window,
            None,
            left,
            top,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
    }
    .is_ok()
}

/// Opens a file, folder, program or link as if double-clicked.
pub fn open(target: &str) -> Result<()> {
    let folder = std::path::Path::new(target)
        .parent()
        .filter(|p| p.is_dir())
        .map(|p| HSTRING::from(p.as_os_str()));
    let target = HSTRING::from(target);
    // ShellExecute needs its own single-threaded COM apartment.
    let result = std::thread::spawn(move || {
        // SAFETY: COM is initialised and uninitialised in pairs on this thread,
        // and every string outlives the call.
        unsafe {
            let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
            let folder = folder.as_ref().map_or(PCWSTR::null(), |f| PCWSTR(f.as_ptr()));
            let code = ShellExecuteW(None, w!("open"), &target, PCWSTR::null(), folder, SW_SHOWNORMAL).0 as isize;
            if com.is_ok() {
                CoUninitialize();
            }
            code
        }
    })
    .join()
    .map_err(|_| Fail::error("Windows could not open it"))?;
    match result {
        33.. => Ok(()),
        2 | 3 => Err(Fail::not_found("Windows could not find it")),
        5 => Err(Fail::error(
            "Windows refused, or your friend said no to an administrator prompt",
        )),
        31 => Err(Fail::error("no program on this PC opens that kind of file")),
        code => Err(Fail::error(format!("Windows could not open it (code {code})"))),
    }
}
