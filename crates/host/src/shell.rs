//! Runs PowerShell commands so that nothing outlives the session by accident.
//!
//! Each command runs inside a Windows job object. Pressing Stop, closing
//! Deskside, a timeout, or even a crash of Deskside ends the command together
//! with everything it started. Programs that a finished command left open with
//! a window the friend can see (say, a game launcher) stay when the session
//! ends. Anything it left running out of sight is ended.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use deskside_core::clean;
use deskside_core::protocol::FailKind;

use crate::fail::{Fail, Result};
use crate::job::JobObject;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_TIMEOUT: Duration = Duration::from_secs(60 * 60);
/// Output kept in memory per command; older output goes first.
const KEEP: usize = 4 * 1024 * 1024;
/// Output returned to Claude in one piece.
const SHOW: usize = 28_000;
/// After a command exits, wait this long for the last output of programs that
/// still hold its pipes.
const DRAIN: Duration = Duration::from_millis(400);
const MAX_JOBS: usize = 32;
const MAX_SCRIPT: usize = 1024 * 1024;

/// All commands of one session.
pub struct Shell {
    cwd: Mutex<PathBuf>,
    jobs: Mutex<BTreeMap<u64, Arc<Running>>>,
    /// Finished commands, kept because they may have left programs running.
    done: Mutex<Vec<Arc<Running>>>,
    over: AtomicBool,
    next: AtomicU64,
    marker: String,
}

/// One command, running or finished.
pub struct Running {
    pub id: u64,
    pub command: String,
    started: Instant,
    output: Arc<Mutex<Tail>>,
    state: Mutex<State>,
    job: JobObject,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Running,
    Finished { code: i32 },
    Stopped,
}

#[derive(Default)]
struct Tail {
    bytes: Vec<u8>,
    dropped: usize,
}

impl Tail {
    fn push(&mut self, chunk: &[u8]) {
        self.bytes.extend_from_slice(chunk);
        if self.bytes.len() > KEEP {
            let extra = self.bytes.len() - KEEP / 2;
            self.bytes.drain(..extra);
            self.dropped += extra;
        }
    }
}

/// What the caller of [`Shell::wait`] wants next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wish {
    Continue,
    /// End the command.
    Stop,
    /// Stop waiting, but let the command carry on as a background one.
    Leave,
}

pub struct Finished {
    pub output: String,
    /// `None` when it has not finished by itself.
    pub exit_code: Option<i32>,
    pub running: bool,
}

impl Shell {
    pub fn new(start: PathBuf) -> Self {
        // Only has to be unlikely in ordinary output; it is not a secret.
        let marker = format!("deskside-cwd-{:x}", std::process::id() ^ 0x5f37_59df);
        Self {
            cwd: Mutex::new(start),
            jobs: Mutex::default(),
            done: Mutex::default(),
            over: AtomicBool::new(false),
            next: AtomicU64::new(1),
            marker,
        }
    }

    pub fn cwd(&self) -> PathBuf {
        lock(&self.cwd).clone()
    }

    /// Starts a command. `cwd` applies to this command and, like `cd`, to the
    /// ones after it.
    pub fn start(&self, command: &str, cwd: Option<PathBuf>) -> Result<Arc<Running>> {
        let folder = cwd.unwrap_or_else(|| self.cwd());
        if !folder.is_dir() {
            return Err(Fail::not_found(format!(
                "the folder {} does not exist",
                folder.display()
            )));
        }
        let script = self.script(command);
        if script.len() > MAX_SCRIPT {
            return Err(Fail::error(
                "the command is too long; write it to a .ps1 file and run that",
            ));
        }
        {
            let mut jobs = lock(&self.jobs);
            if jobs.len() >= MAX_JOBS {
                let done = jobs
                    .iter()
                    .find(|(_, j)| j.exit_code().is_some() || j.is_stopped())
                    .map(|(id, _)| *id);
                match done {
                    Some(id) => lock(&self.done).extend(jobs.remove(&id)),
                    None => return Err(Fail::error("too many commands are running; stop one first")),
                }
            }
        }
        let mut child = powershell(&folder)
            .spawn()
            .map_err(|e| Fail::error(format!("could not start PowerShell: {e}")))?;
        let job = JobObject::holding(&child).inspect_err(|_| {
            let _ = child.kill();
        })?;
        if let Some(mut input) = child.stdin.take() {
            // On a thread of its own: a long script does not fit into the pipe
            // at once. Closing the pipe is what starts it.
            std::thread::spawn(move || {
                use std::io::Write as _;
                let _ = input.write_all(script.as_bytes());
            });
        }
        let running = Arc::new(Running {
            id: self.next.fetch_add(1, Ordering::Relaxed),
            command: command.to_owned(),
            started: Instant::now(),
            output: Arc::default(),
            state: Mutex::new(State::Running),
            job,
        });
        // The pipe readers are not joined: a program left open by the command
        // may keep a pipe alive for hours.
        for pipe in [child.stdout.take().map(boxed), child.stderr.take().map(boxed)]
            .into_iter()
            .flatten()
        {
            let output = Arc::clone(&running.output);
            std::thread::spawn(move || pump(pipe, &output));
        }
        let waiting = Arc::clone(&running);
        std::thread::spawn(move || {
            let code = child.wait().ok().and_then(|status| status.code()).unwrap_or(-1);
            waiting.settle();
            let mut state = lock(&waiting.state);
            if *state == State::Running {
                *state = State::Finished { code };
            }
        });
        lock(&self.jobs).insert(running.id, Arc::clone(&running));
        // Stop may have come between starting the command and listing it.
        if self.over.load(Ordering::SeqCst) {
            self.stop_all();
            return Err(Fail::new(FailKind::Stopped, "the session was stopped"));
        }
        Ok(running)
    }

    /// Waits for a command. On timeout the command is stopped, not left behind.
    pub fn wait(
        &self,
        running: &Running,
        timeout: Option<Duration>,
        mut progress: impl FnMut(String) -> Wish,
    ) -> Result<Finished> {
        let limit = timeout
            .unwrap_or(DEFAULT_TIMEOUT)
            .clamp(Duration::from_secs(1), MAX_TIMEOUT);
        let mut seen = 0;
        let mut last = Instant::now();
        loop {
            if let Some(code) = running.exit_code() {
                let output = self.take_cwd(&running.text(), true);
                let finished = lock(&self.jobs).remove(&running.id);
                lock(&self.done).extend(finished);
                return Ok(Finished {
                    output: shorten(&output),
                    exit_code: Some(code),
                    running: false,
                });
            }
            if running.is_stopped() {
                return Err(Fail::new(FailKind::Stopped, "the command was stopped"));
            }
            if running.started.elapsed() > limit {
                running.stop();
                lock(&self.jobs).remove(&running.id);
                let output = shorten(&self.take_cwd(&running.text(), false));
                return Err(Fail::new(
                    FailKind::TimedOut,
                    format!(
                        "stopped after {} seconds; use a longer timeout or run it in the background\n{output}",
                        limit.as_secs()
                    ),
                ));
            }
            if last.elapsed() > Duration::from_millis(500) {
                last = Instant::now();
                let text = running.text();
                let new = text.get(seen..).unwrap_or("").trim();
                let line = new.lines().last().map(|l| clean::line(l, 200)).unwrap_or_default();
                seen = text.len();
                match progress(line) {
                    Wish::Continue => {}
                    Wish::Leave => return Err(Fail::new(FailKind::Stopped, "still running in the background")),
                    Wish::Stop => {
                        running.stop();
                        lock(&self.jobs).remove(&running.id);
                        return Err(Fail::new(FailKind::Stopped, "cancelled"));
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    }

    /// Output so far of a background command.
    pub fn peek(&self, id: u64) -> Result<Finished> {
        let running = self.find(id)?;
        let exit_code = running.exit_code();
        let mut output = shorten(&self.take_cwd(&running.text(), false));
        if running.is_stopped() {
            output.push_str("\n(this command was stopped)");
        }
        Ok(Finished {
            output,
            exit_code,
            running: exit_code.is_none() && !running.is_stopped(),
        })
    }

    pub fn stop(&self, id: u64) -> Result<()> {
        self.find(id)?.stop();
        Ok(())
    }

    /// Ends every command that is still running, and everything that finished
    /// ones left running out of sight.
    pub fn stop_all(&self) {
        for running in std::mem::take(&mut *lock(&self.jobs)).into_values() {
            running.stop();
            lock(&self.done).push(running);
        }
        for finished in std::mem::take(&mut *lock(&self.done)) {
            if finished.exit_code().is_some() && finished.job.has_window() {
                finished.job.let_go();
            } else {
                finished.job.terminate();
            }
        }
    }

    /// Like [`Self::stop_all`], and refuses new commands from now on.
    pub fn close(&self) {
        self.over.store(true, Ordering::SeqCst);
        self.stop_all();
    }

    pub fn running(&self) -> Vec<Arc<Running>> {
        lock(&self.jobs)
            .values()
            .filter(|j| j.exit_code().is_none() && !j.is_stopped())
            .cloned()
            .collect()
    }

    fn find(&self, id: u64) -> Result<Arc<Running>> {
        lock(&self.jobs)
            .get(&id)
            .cloned()
            .ok_or_else(|| Fail::not_found(format!("there is no command with job number {id}")))
    }

    /// Wraps a command so its output is UTF-8 and its final folder and exit
    /// code come back.
    fn script(&self, command: &str) -> String {
        format!(
            "[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false);$OutputEncoding=[Console]::OutputEncoding;$ProgressPreference='SilentlyContinue'\n\
             {command}\n\
             $deskside_ok=$?;[Console]::Out.WriteLine();[Console]::Out.WriteLine('{}'+(Get-Location -PSProvider FileSystem).ProviderPath);\
             if($global:LASTEXITCODE){{exit $global:LASTEXITCODE}};if(-not $deskside_ok){{exit 1}}",
            self.marker
        )
    }

    /// Removes the line with the final folder and, if asked, moves there.
    fn take_cwd(&self, output: &str, follow: bool) -> String {
        let Some(at) = output.rfind(&self.marker) else {
            return output.trim_end().to_owned();
        };
        let after = &output[at + self.marker.len()..];
        let folder = after.lines().next().unwrap_or("").trim();
        if follow && Path::new(folder).is_dir() {
            *lock(&self.cwd) = PathBuf::from(folder);
        }
        let rest = after.split_once('\n').map_or("", |(_, rest)| rest);
        format!(
            "{}{}",
            output[..at].trim_end(),
            if rest.trim().is_empty() {
                String::new()
            } else {
                format!("\n{}", rest.trim_end())
            }
        )
    }
}

impl Running {
    pub fn exit_code(&self) -> Option<i32> {
        match *lock(&self.state) {
            State::Finished { code } => Some(code),
            _ => None,
        }
    }

    fn is_stopped(&self) -> bool {
        *lock(&self.state) == State::Stopped
    }

    pub fn stop(&self) {
        let mut state = lock(&self.state);
        if *state == State::Running {
            *state = State::Stopped;
            self.job.terminate();
        }
    }

    /// Lets the pipe readers catch up after the command has exited.
    fn settle(&self) {
        let start = Instant::now();
        let mut size = usize::MAX;
        while start.elapsed() < DRAIN {
            let now = {
                let output = lock(&self.output);
                output.bytes.len() + output.dropped
            };
            if now == size {
                break;
            }
            size = now;
            std::thread::sleep(Duration::from_millis(40));
        }
    }

    fn text(&self) -> String {
        let output = lock(&self.output);
        let text = clean::text(&String::from_utf8_lossy(&output.bytes));
        if output.dropped > 0 {
            format!("[{} earlier bytes not kept]\n{text}", output.dropped)
        } else {
            text
        }
    }
}

/// Windows PowerShell without a window, and without anything else set.
pub fn hidden_powershell() -> Command {
    let mut command = if cfg!(windows) {
        Command::new(system32("WindowsPowerShell\\v1.0\\powershell.exe"))
    } else {
        Command::new("pwsh")
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command.arg("-NoLogo");
    command
}

/// Reads the script from its input and runs it as if it had been typed.
///
/// The command line is no place for it: it has a length limit, other programs
/// on the PC can read it, and Windows' virus protection mistakes long PowerShell
/// command lines for an attack. The protection still checks every script when
/// PowerShell runs it.
const RUNNER: &str = ". ([scriptblock]::Create([IO.StreamReader]::new([Console]::OpenStandardInput(), [Text.UTF8Encoding]::new($false)).ReadToEnd()))";

fn powershell(cwd: &Path) -> Command {
    let mut command = hidden_powershell();
    command.args(["-NoProfile", "-NonInteractive"]);
    if cfg!(windows) {
        // Scripts that were made on this PC may run. Downloaded ones only when
        // they are signed or have been unblocked.
        command.args(["-ExecutionPolicy", "RemoteSigned", "-OutputFormat", "Text"]);
    }
    command
        .args(["-Command", RUNNER])
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

/// Full path, so a planted `powershell.exe` elsewhere is never picked up.
pub fn system32(program: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from("C:\\Windows"), PathBuf::from);
    root.join("System32").join(program)
}

fn boxed(pipe: impl Read + Send + 'static) -> Box<dyn Read + Send> {
    Box::new(pipe)
}

fn pump(mut pipe: Box<dyn Read + Send>, output: &Mutex<Tail>) {
    let mut chunk = [0u8; 16 * 1024];
    while let Ok(n) = pipe.read(&mut chunk) {
        if n == 0 {
            break;
        }
        lock(output).push(&chunk[..n]);
    }
}

/// Keeps the start and, more generously, the end of long output.
fn shorten(output: &str) -> String {
    let count = output.chars().count();
    if count <= SHOW {
        return output.to_owned();
    }
    let head: String = output.chars().take(SHOW / 4).collect();
    let tail: String = output.chars().skip(count - SHOW * 3 / 4).collect();
    format!(
        "{head}\n[… {} characters cut from the middle; send long output to a file and read that …]\n{tail}",
        count - SHOW
    )
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn run(shell: &Shell, command: &str) -> Finished {
        let running = shell.start(command, None).unwrap();
        shell
            .wait(&running, Some(Duration::from_secs(60)), |_| Wish::Continue)
            .unwrap()
    }

    fn shell() -> (tempfile::TempDir, Shell) {
        let dir = tempfile::tempdir().unwrap();
        let start = dunce::canonicalize(dir.path()).unwrap();
        (dir, Shell::new(start))
    }

    #[test]
    fn output_encoding_and_exit_codes() {
        let (_dir, shell) = shell();
        let done = run(
            &shell,
            "Write-Output 'héllo 日本 \"quoted\"'; [Console]::Error.WriteLine('oops')",
        );
        assert!(done.output.contains("héllo 日本 \"quoted\""), "{}", done.output);
        assert!(done.output.contains("oops"), "{}", done.output);
        assert!(!done.output.contains("deskside-cwd"), "{}", done.output);
        assert_eq!(done.exit_code, Some(0));
        assert_eq!(run(&shell, "cmd /c exit 7").exit_code, Some(7));
        assert_eq!(run(&shell, "exit 3").exit_code, Some(3));
        let failed = run(&shell, "Get-Item C:\\no\\such\\thing");
        assert_eq!(failed.exit_code, Some(1));
        assert!(failed.output.contains("Cannot find path"), "{}", failed.output);
    }

    #[test]
    fn the_folder_carries_over() {
        let (_dir, shell) = shell();
        run(&shell, "mkdir sub | Out-Null; cd sub");
        assert!(shell.cwd().ends_with("sub"));
        assert!(run(&shell, "(Get-Location).Path").output.ends_with("sub"));
    }

    #[test]
    fn a_timeout_stops_the_whole_process_tree() {
        let (dir, shell) = shell();
        let flag = dir.path().join("grandchild-survived");
        let command = format!(
            "cmd /c \"ping -n 4 127.0.0.1 >nul & echo x > \"\"{}\"\"\"",
            flag.display()
        );
        let running = shell.start(&command, None).unwrap();
        let error = shell
            .wait(&running, Some(Duration::from_secs(1)), |_| Wish::Continue)
            .err()
            .unwrap();
        assert_eq!(error.kind, FailKind::TimedOut);
        std::thread::sleep(Duration::from_secs(4));
        assert!(!flag.exists());
    }

    #[test]
    fn a_program_left_open_does_not_block_the_result() {
        let (_dir, shell) = shell();
        let start = Instant::now();
        // The grandchild inherits our pipes and lives for ten more seconds.
        let done = run(&shell, "Start-Process -NoNewWindow ping '-n 10 127.0.0.1'; 'done'");
        assert!(done.output.contains("done"), "{}", done.output);
        assert!(start.elapsed() < Duration::from_secs(8), "{:?}", start.elapsed());
    }

    #[test]
    fn nothing_hidden_outlives_the_session() {
        let (dir, shell) = shell();
        let flag = dir.path().join("still-here");
        // The command itself finishes at once and leaves this behind.
        let command = format!(
            "Start-Process -WindowStyle Hidden cmd '/c ping -n 5 127.0.0.1 >nul & echo x > \"{}\"'",
            flag.display()
        );
        assert_eq!(run(&shell, &command).exit_code, Some(0));
        shell.close();
        std::thread::sleep(Duration::from_secs(5));
        assert!(!flag.exists());
        assert!(shell.start("'x'", None).is_err(), "nothing new starts after the end");
    }

    #[test]
    fn background_commands_can_be_followed_and_stopped() {
        let (_dir, shell) = shell();
        let running = shell.start("'started'; Start-Sleep 60", None).unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        while !shell.peek(running.id).unwrap().output.contains("started") {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(shell.running().len(), 1);
        shell.stop(running.id).unwrap();
        assert!(shell.running().is_empty());
        assert!(!shell.peek(running.id).unwrap().running);
        assert!(shell.stop(99).is_err());
    }

    #[test]
    fn cancelling_stops_the_command() {
        let (_dir, shell) = shell();
        let running = shell.start("Start-Sleep 60", None).unwrap();
        let error = shell.wait(&running, None, |_| Wish::Stop).err().unwrap();
        assert_eq!(error.kind, FailKind::Stopped);
    }

    #[test]
    fn a_command_can_be_left_running_and_found_again() {
        let (_dir, shell) = shell();
        let running = shell.start("Start-Sleep 2; 'finished'", None).unwrap();
        assert!(shell.wait(&running, None, |_| Wish::Leave).is_err());
        assert!(shell.peek(running.id).unwrap().running);
        std::thread::sleep(Duration::from_secs(4));
        let later = shell.peek(running.id).unwrap();
        assert_eq!(
            (later.output.as_str(), later.exit_code, later.running),
            ("finished", Some(0), false)
        );
    }

    #[test]
    fn long_output_keeps_both_ends() {
        let text = format!("START{}END", "x".repeat(100_000));
        let short = shorten(&text);
        assert!(short.starts_with("START") && short.ends_with("END"));
        assert!(short.chars().count() < SHOW + 200);
    }
}
