//! While Claude uses the mouse, the little one runs along next to it, so the
//! friend always sees who is moving it.
//!
//! He has a small see-through window of his own that lets every click through
//! and is left out of screenshots, so he is never in Claude's way.

use std::time::Duration;

use deskside_host::desktop::{Hands, hands};
use eframe::egui::vec2;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC,
    CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP, HDC, SelectObject,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetCursorPos, HWND_TOPMOST, MSG, PM_REMOVE, PeekMessageW,
    RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowDisplayAffinity,
    SetWindowPos, ShowWindow, ULW_ALPHA, UpdateLayeredWindow, WDA_EXCLUDEFROMCAPTURE, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::w;

use crate::buddy::{self, Eyes, Figure, Legs, Prop};

/// His window, in points, and where his feet are in it.
const SIZE_POINTS: (f32, f32) = (104.0, 96.0);
const FEET: (f32, f32) = (46.0, 88.0);
const FRAME: Duration = Duration::from_millis(33);

/// Starts him on a thread of his own. He waits there until Claude moves the
/// mouse, and costs next to nothing until then.
pub fn start() {
    let _ = std::thread::Builder::new().name("companion".into()).spawn(|| {
        if let Some(mut him) = Companion::new() {
            loop {
                him.step();
            }
        }
    });
}

struct Companion {
    window: HWND,
    shown: f32,
    at: (f32, f32),
    facing: f32,
    time: f32,
    visible: bool,
}

extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: passes on exactly what Windows gave us.
    unsafe { DefWindowProcW(window, message, w, l) }
}

impl Companion {
    fn new() -> Option<Self> {
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            lpszClassName: w!("DesksideCompanion"),
            ..Default::default()
        };
        // SAFETY: the class outlives the call; the window belongs to this
        // thread, which never ends before the program does.
        let window = unsafe {
            RegisterClassW(&raw const class);
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("DesksideCompanion"),
                w!(""),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                None,
                None,
            )
        }
        .ok()?;
        // Windows older than 2004 cannot do this. He is small and beside the
        // pointer, so a screenshot with him in it is still useful.
        // Set while filming the app for its own page, where he should be seen.
        if std::env::var_os("DESKSIDE_FILM").is_none() {
            // SAFETY: the window is ours.
            let _ = unsafe { SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE) };
        }
        Some(Self {
            window,
            shown: 0.0,
            at: (0.0, 0.0),
            facing: 1.0,
            time: 0.0,
            visible: false,
        })
    }

    fn step(&mut self) {
        let mut message = MSG::default();
        // SAFETY: handles messages of this thread's own window.
        unsafe {
            while PeekMessageW(&raw mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&raw const message);
            }
        }
        let busy = hands();
        let active = busy.is_some_and(|(_, since)| since < Duration::from_millis(1_800));
        self.shown = (self.shown + if active { 0.2 } else { -0.12 }).clamp(0.0, 1.0);
        if self.shown <= 0.0 {
            if self.visible {
                // SAFETY: the window is ours.
                let _ = unsafe { ShowWindow(self.window, SW_HIDE) };
                self.visible = false;
            }
            std::thread::sleep(Duration::from_millis(120));
            return;
        }
        self.time += FRAME.as_secs_f32();
        let mut pointer = POINT::default();
        // SAFETY: writes one POINT that outlives the call.
        if unsafe { GetCursorPos(&raw mut pointer) }.is_ok() {
            // SAFETY: the window is ours.
            let scale = unsafe { GetDpiForWindow(self.window) }.max(96) as f32 / 96.0;
            self.follow(pointer, scale, busy);
        }
        std::thread::sleep(FRAME);
    }

    fn follow(&mut self, pointer: POINT, scale: f32, busy: Option<(Hands, Duration)>) {
        // Below and to the right of the pointer, where he hides the least.
        let goal = (pointer.x as f32 + 38.0 * scale, pointer.y as f32 + 62.0 * scale);
        if !self.visible {
            self.at = goal;
        }
        let (dx, dy) = (goal.0 - self.at.0, goal.1 - self.at.1);
        self.at = (self.at.0 + dx * 0.32, self.at.1 + dy * 0.32);
        let running = dx.hypot(dy) > 9.0 * scale;
        if dx.abs() > 4.0 * scale {
            self.facing = dx.signum();
        }
        let blocks = buddy::blocks(&self.figure(running, busy));
        let size = ((SIZE_POINTS.0 * scale) as usize, (SIZE_POINTS.1 * scale) as usize);
        let picture = buddy::picture(&blocks, scale, size, vec2(FEET.0, FEET.1));
        let corner = POINT {
            x: (self.at.0 - FEET.0 * scale) as i32,
            y: (self.at.1 - FEET.1 * scale) as i32,
        };
        let bytes: Vec<[u8; 4]> = picture.iter().map(|c| [c.b(), c.g(), c.r(), c.a()]).collect();
        if show(self.window, corner, size, &bytes, (self.shown * 255.0) as u8).is_some() && !self.visible {
            // SAFETY: the window is ours. It comes to the front without
            // taking the keyboard.
            unsafe {
                let _ = ShowWindow(self.window, SW_SHOWNOACTIVATE);
                let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
                let _ = SetWindowPos(self.window, Some(HWND_TOPMOST), 0, 0, 0, 0, keep);
            }
            self.visible = true;
        }
    }

    fn figure(&self, running: bool, busy: Option<(Hands, Duration)>) -> Figure {
        let beat = (self.time * 9.0) % 2.0 < 1.0;
        let mut f = Figure {
            facing: self.facing,
            ..Figure::default()
        };
        if running {
            f.legs = Legs::Step(beat);
            f.lift = if beat { 2.0 } else { 0.0 };
            f.lean = 1.0;
            f.arms = [1.0, 0.0];
            return f;
        }
        match busy {
            Some((Hands::Click, since)) if since < Duration::from_millis(420) => {
                let part = since.as_secs_f32() / 0.42;
                f.lift = (part * std::f32::consts::PI).sin() * 12.0;
                f.legs = Legs::Tuck;
                f.eyes = Eyes::Happy;
                f.arms = [2.0, 2.0];
            }
            Some((Hands::Keys, _)) => {
                f.prop = Some(Prop::Laptop);
                f.arms = if beat { [-1.0, 0.0] } else { [0.0, -1.0] };
            }
            _ => f.squash = if beat { 0.25 } else { 0.0 },
        }
        f
    }
}

/// Puts a picture with see-through parts into the window.
fn show(window: HWND, corner: POINT, (wide, tall): (usize, usize), pixels: &[[u8; 4]], strength: u8) -> Option<()> {
    let header = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: i32::try_from(wide).ok()?,
            // Negative: the first row is the top one.
            biHeight: -i32::try_from(tall).ok()?,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let size = SIZE {
        cx: i32::try_from(wide).ok()?,
        cy: i32::try_from(tall).ok()?,
    };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: strength,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    let mut memory = std::ptr::null_mut();
    // SAFETY: the bitmap holds wide × tall pixels of four bytes, which is what
    // is copied, and everything created here is released again below.
    unsafe {
        let context: HDC = CreateCompatibleDC(None);
        let bitmap: HBITMAP = CreateDIBSection(
            Some(context),
            &raw const header,
            DIB_RGB_COLORS,
            &raw mut memory,
            None,
            0,
        )
        .ok()?;
        if !memory.is_null() && pixels.len() == wide * tall {
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), memory.cast::<[u8; 4]>(), pixels.len());
        }
        let before = SelectObject(context, bitmap.into());
        let done = UpdateLayeredWindow(
            window,
            None,
            Some(&raw const corner),
            Some(&raw const size),
            Some(context),
            Some(&POINT::default()),
            COLORREF(0),
            Some(&raw const blend),
            ULW_ALPHA,
        );
        SelectObject(context, before);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(context);
        done.ok()
    }
}
