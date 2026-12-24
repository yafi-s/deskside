//! Runs commands as administrator, after one normal Windows prompt.
//!
//! Deskside starts a second copy of itself with the "Run as administrator"
//! question that Windows shows for any program. Only the person at the PC can
//! answer it. The copy connects back over a private pipe and runs the commands
//! that Deskside sends it, one at a time, until the helper leaves, the friend
//! presses Stop, or nothing has come for a while. It ends with the pipe, so
//! nothing with these rights can outlive the session.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use deskside_core::protocol::FailKind;
use deskside_core::{clean, frame, hex};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions};
use tokio::runtime::Handle;
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};
use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, HANDLE};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Pipes::{GetNamedPipeClientProcessId, GetNamedPipeServerProcessId};
use windows::Win32::System::Threading::{
    GetProcessId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Shell::{SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SW_HIDE};
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

use crate::fail::{Fail, Result};
use crate::shell::{Shell, Wish};

/// First argument that turns the app into the administrator copy.
pub const ARGUMENT: &str = "admin-run";

/// Unused for this long, the administrator copy ends by itself.
const IDLE: Duration = Duration::from_secs(15 * 60);

#[derive(Serialize, Deserialize)]
#[serde(tag = "order", rename_all = "snake_case")]
enum Order {
    Run(Job),
    /// End the command that is running, but stay.
    Stop,
}

#[derive(Serialize, Deserialize)]
struct Job {
    command: String,
    folder: PathBuf,
    seconds: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "note", rename_all = "snake_case")]
enum Note {
    Progress { line: String },
    Done { text: String, exit_code: i32 },
    Failed { kind: FailKind, message: String },
}

/// The administrator copy of one session, once the friend has allowed it.
#[derive(Default)]
pub struct Keeper(Mutex<Option<Link>>);

struct Link {
    pipe: NamedPipeServer,
    _process: Box<dyn Send>,
}

/// Starts the copy with these arguments; returns its process id and something
/// that keeps the process known.
type Start<'a> = &'a dyn Fn(&str) -> Result<(u32, Box<dyn Send>)>;

impl Keeper {
    pub fn run(
        &self,
        command: &str,
        folder: &Path,
        limit: Duration,
        stop: &(dyn Fn() -> bool + Sync),
        progress: impl FnMut(String),
    ) -> Result<(String, i32)> {
        self.run_with(command, folder, limit, stop, progress, &|arguments| {
            let process = launch(arguments)?;
            // SAFETY: the handle is open; the id stays valid while we hold it.
            let id = unsafe { GetProcessId(process.0) };
            Ok((id, Box::new(process)))
        })
    }

    /// Ends the administrator copy. A command that is running there ends too.
    pub fn close(&self) {
        // While a command runs, its own stop check sees to it.
        if let Ok(mut link) = self.0.try_lock() {
            *link = None;
        }
    }

    fn run_with(
        &self,
        command: &str,
        folder: &Path,
        limit: Duration,
        stop: &(dyn Fn() -> bool + Sync),
        mut progress: impl FnMut(String),
        start: Start<'_>,
    ) -> Result<(String, i32)> {
        // One command at a time.
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let runtime = Handle::current();
        let job = || {
            Order::Run(Job {
                command: command.to_owned(),
                folder: folder.to_owned(),
                seconds: limit.as_secs(),
            })
        };
        // It may have ended in the meantime; then Windows asks once more.
        let sent = kept
            .as_mut()
            .is_some_and(|link| runtime.block_on(frame::write(&mut link.pipe, &job())).is_ok());
        if !sent {
            *kept = None;
            let mut link = connect(&runtime, command, start)?;
            runtime
                .block_on(frame::write(&mut link.pipe, &job()))
                .map_err(|e| Fail::error(e.to_string()))?;
            *kept = Some(link);
        }
        let Some(link) = kept.as_mut() else {
            return Err(Fail::error("the administrator copy of Deskside is gone"));
        };
        let result = runtime.block_on(async {
            loop {
                let note = tokio::select! {
                    note = frame::read::<_, Note>(&mut link.pipe) => note,
                    () = cancelled(stop) => {
                        let ended = frame::write(&mut link.pipe, &Order::Stop).await.is_ok()
                            && timeout(Duration::from_secs(4), finished(&mut link.pipe)).await == Ok(true);
                        return (Err(Fail::new(FailKind::Stopped, "the administrator command was stopped")), ended);
                    }
                };
                match note {
                    Ok(Note::Progress { line }) => progress(line),
                    Ok(Note::Done { text, exit_code }) => return (Ok((text, exit_code)), true),
                    Ok(Note::Failed { kind, message }) => return (Err(Fail::new(kind, message)), true),
                    Err(e) => {
                        let text = format!("the administrator copy of Deskside stopped early: {e}");
                        return (Err(Fail::error(text)), false);
                    }
                }
            }
        });
        if !result.1 {
            *kept = None;
        }
        result.0
    }
}

/// Reads until the command that was stopped has reported back.
async fn finished(pipe: &mut NamedPipeServer) -> bool {
    loop {
        match frame::read::<_, Note>(pipe).await {
            Ok(Note::Progress { .. }) => {}
            Ok(_) => return true,
            Err(_) => return false,
        }
    }
}

fn connect(runtime: &Handle, command: &str, start: Start<'_>) -> Result<Link> {
    let mut random = [0u8; 16];
    getrandom::fill(&mut random).map_err(|e| Fail::error(e.to_string()))?;
    let name = format!(r"\\.\pipe\deskside-{}", hex(&random));
    let pipe = {
        let _entered = runtime.enter();
        ServerOptions::new()
            .first_pipe_instance(true)
            .max_instances(1)
            .reject_remote_clients(true)
            .create(&name)
            .map_err(|e| Fail::error(e.to_string()))?
    };
    // Blocks while the friend reads the Windows prompt.
    let (id, process) = start(&format!("{ARGUMENT} {name} {}", fingerprint(command)))?;
    runtime.block_on(async {
        timeout(Duration::from_secs(20), pipe.connect())
            .await
            .map_err(|_| Fail::error("the administrator copy of Deskside did not start"))?
            .map_err(|e| Fail::error(e.to_string()))
    })?;
    if client_of(&pipe) != Some(id) {
        return Err(Fail::error(
            "another program answered instead of Deskside, so nothing was run",
        ));
    }
    Ok(Link {
        pipe,
        _process: process,
    })
}

async fn cancelled(stop: &(dyn Fn() -> bool + Sync)) {
    while !stop() {
        sleep(Duration::from_millis(100)).await;
    }
}

fn fingerprint(command: &str) -> String {
    hex(&Sha256::digest(command.as_bytes()))
}

/// The administrator copy. Returns the process exit code.
pub fn serve(name: &str, expected: &str) -> i32 {
    let Ok(runtime) = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
    else {
        return 1;
    };
    let result = runtime.block_on(serve_on(name, expected));
    runtime.shutdown_timeout(Duration::from_millis(500));
    i32::from(result.is_none())
}

async fn serve_on(name: &str, expected: &str) -> Option<()> {
    if !name.starts_with(r"\\.\pipe\deskside-") {
        return None;
    }
    let pipe = ClientOptions::new().open(name).ok()?;
    // Only take orders from the very same program.
    let mut server = 0;
    // SAFETY: the pipe handle is open and one u32 is written.
    unsafe { GetNamedPipeServerProcessId(raw(&pipe), &raw mut server) }.ok()?;
    if program(server)? != program(std::process::id())? {
        return None;
    }
    let (mut from, mut to) = tokio::io::split(pipe);
    let (forward, mut orders) = mpsc::channel(4);
    tokio::spawn(async move {
        while let Ok(order) = frame::read::<_, Order>(&mut from).await {
            if forward.send(order).await.is_err() {
                break;
            }
        }
        // Dropping `forward` tells the loop below that the pipe has closed.
    });
    let mut first = Some(expected);
    loop {
        let Order::Run(job) = timeout(IDLE, orders.recv()).await.ok()?? else {
            continue;
        };
        // Windows showed this copy's arguments, and they name the first command.
        if first
            .take()
            .is_some_and(|expected| fingerprint(&job.command) != expected)
        {
            return None;
        }
        let (note, open) = perform(job, &mut orders, &mut to).await?;
        frame::write(&mut to, &note).await.ok()?;
        if !open {
            return Some(());
        }
    }
}

/// Runs one job. Also returns whether the pipe is still open.
async fn perform(
    job: Job,
    orders: &mut mpsc::Receiver<Order>,
    to: &mut (impl tokio::io::AsyncWrite + Unpin),
) -> Option<(Note, bool)> {
    let stop = Arc::new(AtomicBool::new(false));
    let asked = Arc::clone(&stop);
    let (lines, mut inbox) = mpsc::channel(16);
    let mut work = tokio::task::spawn_blocking(move || {
        let shell = Shell::new(job.folder);
        let running = shell.start(&job.command, None)?;
        shell.wait(&running, Some(Duration::from_secs(job.seconds)), |line| {
            let _ = lines.try_send(line);
            if asked.load(Ordering::Relaxed) {
                Wish::Stop
            } else {
                Wish::Continue
            }
        })
    });
    let mut open = true;
    loop {
        tokio::select! {
            result = &mut work => return Some((match result.ok()? {
                Ok(done) => Note::Done { text: done.output, exit_code: done.exit_code.unwrap_or(-1) },
                Err(fail) => Note::Failed { kind: fail.kind, message: fail.message },
            }, open)),
            Some(line) = inbox.recv() => {
                if !line.is_empty() {
                    let _ = frame::write(to, &Note::Progress { line: clean::line(&line, 200) }).await;
                }
            }
            order = orders.recv(), if open => {
                stop.store(true, Ordering::Relaxed);
                open = order.is_some();
            }
        }
    }
}

fn raw<T: std::os::windows::io::AsRawHandle>(pipe: &T) -> HANDLE {
    HANDLE(pipe.as_raw_handle())
}

fn client_of(pipe: &NamedPipeServer) -> Option<u32> {
    let mut id = 0;
    // SAFETY: the pipe handle is open and one u32 is written.
    unsafe { GetNamedPipeClientProcessId(raw(pipe), &raw mut id) }.ok()?;
    Some(id)
}

/// Full path of a running program, in lower case.
fn program(id: u32) -> Option<String> {
    let mut buffer = [0u16; 2_048];
    let mut len = buffer.len() as u32;
    // SAFETY: the buffer matches its length and the handle is closed here.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?;
        let read = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &raw mut len);
        let _ = CloseHandle(process);
        read.ok()?;
    }
    Some(String::from_utf16_lossy(&buffer[..len as usize]).to_lowercase())
}

struct Process(HANDLE);

// SAFETY: a process handle can be used from any thread.
unsafe impl Send for Process {}

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: this is the only owner of the handle.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn launch(arguments: &str) -> Result<Process> {
    let program = std::env::current_exe().map_err(|e| Fail::error(e.to_string()))?;
    let program = HSTRING::from(program.as_os_str());
    let arguments = HSTRING::from(arguments);
    let start = move || {
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
            lpVerb: w!("runas"),
            lpFile: PCWSTR(program.as_ptr()),
            lpParameters: PCWSTR(arguments.as_ptr()),
            nShow: SW_HIDE.0,
            // Without a window in front, Windows hides the question behind a
            // blinking taskbar button.
            // SAFETY: takes no arguments.
            hwnd: unsafe { GetForegroundWindow() },
            ..Default::default()
        };
        // SAFETY: COM calls are paired on this fresh thread, and every string
        // in `info` outlives the call.
        unsafe {
            let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
            let result = ShellExecuteExW(&raw mut info);
            if com.is_ok() {
                CoUninitialize();
            }
            result.map(|()| Process(info.hProcess))
        }
    };
    match std::thread::spawn(start)
        .join()
        .map_err(|_| Fail::error("could not ask Windows for administrator rights"))?
    {
        Ok(process) if !process.0.is_invalid() => Ok(process),
        Ok(_) => Err(Fail::error("Windows did not start the administrator command")),
        Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => Err(Fail::new(
            FailKind::Declined,
            "your friend said no to the Windows administrator prompt",
        )),
        Err(e) => Err(Fail::error(format!("could not get administrator rights: {e}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs the "administrator copy" inside this process, without a prompt.
    fn in_process(arguments: &str) -> Result<(u32, Box<dyn Send>)> {
        let words: Vec<String> = arguments.split(' ').map(str::to_owned).collect();
        assert_eq!(words[0], ARGUMENT);
        std::thread::spawn(move || serve(&words[1], &words[2]));
        Ok((std::process::id(), Box::new(())))
    }

    async fn try_run(command: &'static str, cancel: Arc<AtomicBool>) -> Result<(String, i32)> {
        tokio::task::spawn_blocking(move || {
            Keeper::default().run_with(
                command,
                &std::env::temp_dir(),
                Duration::from_secs(30),
                &|| cancel.load(Ordering::Relaxed),
                |_| {},
                &in_process,
            )
        })
        .await
        .unwrap()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_command_travels_over_the_pipe_and_back() {
        let (text, code) = try_run("\"héllo\"; cmd /c exit 5", Arc::default()).await.unwrap();
        assert_eq!((text.as_str(), code), ("héllo", 5));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn windows_asks_only_once_in_a_session() {
        tokio::task::spawn_blocking(|| {
            let keeper = Keeper::default();
            let prompts = std::cell::Cell::new(0);
            let start = |arguments: &str| {
                prompts.set(prompts.get() + 1);
                in_process(arguments)
            };
            let run = |command: &str, stop: &(dyn Fn() -> bool + Sync)| {
                let limit = Duration::from_secs(30);
                keeper.run_with(command, &std::env::temp_dir(), limit, stop, |_| {}, &start)
            };
            assert_eq!(run("'one'", &|| false).unwrap().0, "one");
            assert_eq!(run("'two'", &|| false).unwrap().0, "two");
            // Stopping one command does not cost the friend another prompt.
            let begun = std::time::Instant::now();
            let stopped = run("Start-Sleep 25", &|| begun.elapsed() > Duration::from_secs(2));
            assert_eq!(stopped.unwrap_err().kind, FailKind::Stopped);
            assert_eq!(run("'three'", &|| false).unwrap().0, "three");
            assert_eq!(prompts.get(), 1);
            keeper.close();
            assert_eq!(run("'four'", &|| false).unwrap().0, "four");
            assert_eq!(prompts.get(), 2, "a new session has to ask again");
        })
        .await
        .unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn stopping_ends_it() {
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        tokio::spawn(async move {
            sleep(Duration::from_secs(2)).await;
            flag.store(true, Ordering::Relaxed);
        });
        let start = std::time::Instant::now();
        assert_eq!(
            try_run("Start-Sleep 25", cancel).await.unwrap_err().kind,
            FailKind::Stopped
        );
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_swapped_command_is_not_run() {
        let swap = |arguments: &str| {
            let changed = arguments.rsplit_once(' ').unwrap().0.to_owned() + " " + &fingerprint("something else");
            in_process(&changed)
        };
        let result = tokio::task::spawn_blocking(move || {
            Keeper::default().run_with(
                "'x'",
                &std::env::temp_dir(),
                Duration::from_secs(5),
                &|| false,
                |_| {},
                &swap,
            )
        });
        assert!(result.await.unwrap().is_err());
    }
}
