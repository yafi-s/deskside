//! Deskside: the window a friend opens to let someone help with their PC.

#![cfg_attr(not(test), windows_subsystem = "windows")]

mod buddy;
#[cfg(windows)]
mod companion;
mod icons;
mod look;
mod sky;
mod stage;
mod ui;

use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use deskside_core::net::Route;
use deskside_host::engine::{Engine, Options};
use eframe::{egui, egui_wgpu, wgpu};

/// Ways to draw the window, tried in order until one works on this PC.
#[derive(Clone, Copy)]
enum Graphics {
    Normal,
    /// Windows' own software renderer, for broken graphics drivers.
    Software,
    /// Plain OpenGL, for very old PCs.
    OpenGl,
}

const LADDER: [Graphics; 3] = [Graphics::Normal, Graphics::Software, Graphics::OpenGl];

/// After the window has opened once, a failure must never open another.
static OPENED: AtomicBool = AtomicBool::new(false);

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(windows)]
    if let [first, pipe, expected] = &arguments[..]
        && first == deskside_host::admin::ARGUMENT
    {
        std::process::exit(deskside_host::admin::serve(pipe, expected));
    }
    let step = arguments
        .iter()
        .find_map(|a| a.strip_prefix("--graphics=")?.parse::<usize>().ok())
        .unwrap_or(0)
        .min(LADDER.len() - 1);

    std::panic::set_hook(Box::new(|info| {
        if OPENED.load(Ordering::SeqCst) && std::thread::current().name() == Some("main") {
            message(&format!(
                "Deskside had a problem and closed. Nobody is connected to this PC.\n\n{info}"
            ));
            std::process::exit(1);
        }
    }));
    let result = std::panic::catch_unwind(|| open(LADDER[step]));
    let error = match result {
        Ok(Ok(())) => return,
        Ok(Err(error)) => error.to_string(),
        Err(_) => "the graphics driver failed".to_owned(),
    };
    let next = step + 1;
    let relaunched = !OPENED.load(Ordering::SeqCst)
        && next < LADDER.len()
        && std::env::current_exe()
            .and_then(|exe| Command::new(exe).arg(format!("--graphics={next}")).spawn())
            .is_ok();
    if !relaunched {
        message(&format!("Deskside could not open its window on this PC.\n\n{error}"));
        std::process::exit(1);
    }
}

fn open(graphics: Graphics) -> eframe::Result {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).unwrap_or_default();
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Deskside")
            .with_app_id("deskside")
            .with_inner_size([440.0, 620.0])
            .with_min_inner_size([400.0, 500.0])
            .with_icon(Arc::new(icon)),
        centered: true,
        renderer: if matches!(graphics, Graphics::OpenGl) {
            eframe::Renderer::Glow
        } else {
            eframe::Renderer::Wgpu
        },
        ..Default::default()
    };
    if let egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup {
        setup.instance_descriptor.backends = wgpu::Backends::DX12 | wgpu::Backends::GL;
        setup.power_preference = wgpu::PowerPreference::LowPower;
        if matches!(graphics, Graphics::Software) {
            setup.instance_descriptor.backends = wgpu::Backends::DX12;
            setup.native_adapter_selector = Some(Arc::new(|adapters, _| {
                adapters
                    .iter()
                    .find(|a| a.get_info().device_type == wgpu::DeviceType::Cpu)
                    .cloned()
                    .ok_or_else(|| "no software renderer".to_owned())
            }));
        }
    }
    eframe::run_native(
        "Deskside",
        options,
        Box::new(|creation| {
            OPENED.store(true, Ordering::SeqCst);
            let context: Arc<OnceLock<egui::Context>> = Arc::default();
            let _ = context.set(creation.egui_ctx.clone());
            #[cfg(windows)]
            {
                darken_title_bar(creation);
                companion::start();
            }
            let motion = matches!(graphics, Graphics::Normal) && animations_wanted();
            let engine = Engine::start(Options {
                data_dir: dirs::data_local_dir()
                    .unwrap_or_else(std::env::temp_dir)
                    .join("Deskside"),
                start_dir: dirs::home_dir().unwrap_or_else(std::env::temp_dir),
                route: Route::Auto,
                wake: Arc::new(move || {
                    if let Some(context) = context.get() {
                        context.request_repaint();
                    }
                }),
            })?;
            Ok(Box::new(ui::App::new(&creation.egui_ctx, Arc::new(engine), motion)))
        }),
    )
}

/// False when this person turned animations off, or looks at this PC through
/// a remote desktop, where every moving pixel costs time.
#[cfg(windows)]
fn animations_wanted() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_REMOTESESSION, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
        SystemParametersInfoW,
    };
    let mut wanted = 1i32;
    let none = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
    // SAFETY: writes one BOOL that outlives the call.
    let asked = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&raw mut wanted).cast()), none) };
    // SAFETY: only reads a setting.
    let remote = unsafe { GetSystemMetrics(SM_REMOTESESSION) } != 0;
    (asked.is_err() || wanted != 0) && !remote
}

#[cfg(not(windows))]
fn animations_wanted() -> bool {
    true
}

/// Gives the title bar the colour of the window. Older versions of Windows
/// ignore the parts they do not know.
#[cfg(windows)]
fn darken_title_bar(creation: &eframe::CreationContext<'_>) {
    use raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
    };
    let Ok(handle) = creation.window_handle() else { return };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    let window = HWND(handle.hwnd.get() as *mut _);
    let bgr = |c: egui::Color32| u32::from_le_bytes([c.r(), c.g(), c.b(), 0]);
    for (attribute, value) in [
        (DWMWA_USE_IMMERSIVE_DARK_MODE, 1),
        (DWMWA_CAPTION_COLOR, bgr(look::NIGHT)),
        (DWMWA_TEXT_COLOR, bgr(look::IVORY)),
    ] {
        // SAFETY: the window is ours, and four bytes are read from `value`.
        let _ = unsafe { DwmSetWindowAttribute(window, attribute, (&raw const value).cast(), 4) };
    }
}

/// The last resort when there is no window to show anything in.
fn message(text: &str) {
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
        use windows::core::{HSTRING, w};
        // SAFETY: both strings outlive the call, and no owner window is needed.
        unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Deskside"), MB_OK | MB_ICONERROR) };
    }
    #[cfg(not(windows))]
    eprintln!("{text}");
}

#[cfg(test)]
mod tests;
