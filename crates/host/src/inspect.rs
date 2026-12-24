//! What a PowerShell command contains, according to PowerShell itself.
//!
//! `inspect.ps1` reads commands with PowerShell's own parser and never runs
//! them. It lives in one hidden PowerShell process that starts with the first
//! command and ends with Deskside.

use std::io::{BufRead as _, BufReader, Write as _};
use std::path::Path;
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;

const SCRIPT: &str = include_str!("inspect.ps1");
/// Takes the script from the lines up to "#end", and answers those after it.
/// Every request and every answer begins with a number, so that no command can
/// ever get the answer that belongs to another one.
const LOADER: &str = "$full = $ExecutionContext.SessionState.LanguageMode -eq 'FullLanguage'; $input | ForEach-Object { if ($ready) { $number, $line = $_ -split ' '; if ($full) { [Console]::Out.Write($number + ' '); Write-Answer $line } else { $number + ' {}' } } elseif ($_ -cne '#end') { $text += $_ + [char]10 } else { $ready = $true; if ($full) { . ([scriptblock]::Create($text)) } } }";
/// Longer than any command needs, even while the PC is busy.
const PATIENCE: Duration = Duration::from_secs(12);
/// Commands inside commands are followed this deep.
const DEPTH: u8 = 4;

/// A part that is missing from the answer makes the whole answer useless: it
/// must never look like a command that does nothing.
#[derive(Debug, Clone, Deserialize)]
pub struct Reading {
    ok: bool,
    pub commands: Vec<Named>,
    pub calls: Vec<Call>,
    pub sets: Vec<String>,
    pub writes: Vec<String>,
    pub functions: Vec<String>,
    pub types: Vec<String>,
    pub strings: Vec<String>,
    pub nested: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Named {
    /// `None` when the name is only known while the command runs.
    pub name: Option<String>,
    pub raw: String,
    /// "&", "." or nothing.
    pub op: String,
    pub params: Vec<Parameter>,
    pub args: Vec<Argument>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Parameter {
    pub name: String,
    pub value: Option<String>,
    pub constant: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Argument {
    pub text: String,
    pub constant: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Call {
    pub target: String,
    pub member: Option<String>,
    pub args: Vec<Argument>,
}

struct Reader {
    child: Child,
    input: ChildStdin,
    answers: Receiver<String>,
    number: u64,
}

static READER: Mutex<Option<Reader>> = Mutex::new(None);

/// Everything in a command and in the commands inside it. `None` when it
/// cannot be read, which must count as the worst case.
///
/// `folder` is where it will run, to find the scripts that it starts.
pub fn read(command: &str, folder: &Path) -> Option<Reading> {
    let mut whole = once(command)?;
    let mut inner: Vec<(String, u8)> = whole.nested.drain(..).map(|n| (n, 1)).collect();
    inner.extend(scripts(&whole, folder).map(|text| (text, 1)));
    while let Some((text, depth)) = inner.pop() {
        if depth > DEPTH {
            return None;
        }
        let mut part = once(&text)?;
        inner.extend(part.nested.drain(..).map(|n| (n, depth + 1)));
        inner.extend(scripts(&part, folder).map(|text| (text, depth + 1)));
        whole.commands.append(&mut part.commands);
        whole.calls.append(&mut part.calls);
        whole.sets.append(&mut part.sets);
        whole.writes.append(&mut part.writes);
        whole.functions.append(&mut part.functions);
        whole.types.append(&mut part.types);
        whole.strings.append(&mut part.strings);
    }
    Some(whole)
}

/// The PowerShell scripts that a command starts, as they are on disk now.
fn scripts(reading: &Reading, folder: &Path) -> impl Iterator<Item = String> {
    const LARGEST: u64 = 1024 * 1024;
    // A command that also writes files or changes the folder may start a script
    // that is not on disk yet, or another one than this would find.
    const SHIFTS: [&str; 10] = [
        "set-location",
        "push-location",
        "set-content",
        "add-content",
        "out-file",
        "copy-item",
        "move-item",
        "rename-item",
        "invoke-webrequest",
        "new-item",
    ];
    let named = |c: &Named| c.name.as_deref().is_some_and(|n| SHIFTS.contains(&n));
    let shifting = !reading.writes.is_empty() || reading.commands.iter().any(named);
    let found: Vec<String> = reading
        .commands
        .iter()
        .map(|c| c.raw.trim_matches(['"', '\'']))
        .filter_map(|raw| {
            if raw.to_lowercase().ends_with(".ps1") {
                return Some(raw.to_owned());
            }
            // PowerShell finds a.ps1 for .\a as well.
            let longer = format!("{raw}.ps1");
            (raw.contains(['\\', '/']) && folder.join(&longer).is_file()).then_some(longer)
        })
        .map(|raw| {
            let path = folder.join(raw);
            let small = !shifting && std::fs::metadata(&path).is_ok_and(|m| m.len() <= LARGEST);
            // What cannot be read here is handed on as something unreadable.
            small.then(|| std::fs::read(&path).ok()).flatten().map_or_else(
                || "(".to_owned(),
                |bytes| crate::textfile::TextFile::decode(&bytes).map_or_else(|| "(".to_owned(), |t| t.text),
            )
        })
        .collect();
    found.into_iter()
}

fn once(command: &str) -> Option<Reading> {
    let mut reader = READER.lock().unwrap_or_else(PoisonError::into_inner);
    if reader.is_none() {
        *reader = Reader::start();
    }
    let answer = reader.as_mut().and_then(|r| r.ask(command));
    if answer.is_none() {
        // Stuck or gone: the next command gets a new one.
        *reader = None;
    }
    serde_json::from_str::<Reading>(&answer?).ok().filter(|r| r.ok)
}

/// Gets it going early, so that the first command does not have to wait.
pub fn warm_up() {
    std::thread::spawn(|| once("Get-Date"));
}

impl Reader {
    fn start() -> Option<Self> {
        let mut child = crate::shell::hidden_powershell()
            .args(["-NoProfile", "-NonInteractive", "-Command", LOADER])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let (send, answers) = channel();
        let output = child.stdout.take()?;
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines() {
                let Ok(line) = line else { break };
                if send.send(line).is_err() {
                    break;
                }
            }
        });
        let mut input = child.stdin.take()?;
        // The script ends with "#end" itself.
        let sent = input
            .write_all(format!("{}\n", SCRIPT.replace("\r\n", "\n").trim_end()).as_bytes())
            .and_then(|()| input.flush());
        let reader = Self {
            child,
            input,
            answers,
            number: 0,
        };
        sent.is_ok().then_some(reader)
    }

    fn ask(&mut self, command: &str) -> Option<String> {
        self.number += 1;
        let request = format!("{} {}\n", self.number, STANDARD.encode(command));
        self.input.write_all(request.as_bytes()).ok()?;
        self.input.flush().ok()?;
        let answer = self.answers.recv_timeout(PATIENCE).ok()?;
        let answer = answer.strip_prefix(&format!("{} ", self.number))?;
        Some(answer.to_owned())
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn every_command_gets_its_own_answer() {
        assert!(SCRIPT.trim_end().ends_with("\n#end"));
        std::thread::scope(|threads| {
            for n in 0..24 {
                threads.spawn(move || {
                    let reading = once(&format!("Get-Item place{n}")).unwrap();
                    assert_eq!(reading.commands[0].args[0].text, format!("place{n}"));
                    assert!(once("Get-Item (").is_none(), "this is not PowerShell");
                });
            }
        });
        let reading = read("echo hello > b.txt", Path::new(".")).unwrap();
        assert_eq!(reading.writes, ["b.txt"]);
        let inner = read("cmd /c \"rd /s /q C:\\x\"", Path::new(".")).unwrap();
        assert!(inner.commands.len() >= 2, "{inner:?}");
    }

    #[test]
    fn scripts_are_read_too() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("fix me.ps1"), "Remove-Item C:\\Users -Recurse").unwrap();
        let reading = read("& '.\\fix me.ps1' -Verbose", folder.path()).unwrap();
        assert!(
            reading
                .commands
                .iter()
                .any(|c| c.name.as_deref() == Some("remove-item")),
            "{reading:?}"
        );
        assert!(
            read(".\\missing.ps1", folder.path()).is_none(),
            "a script that cannot be read"
        );
    }

    #[test]
    fn an_incomplete_answer_is_no_answer() {
        assert!(serde_json::from_str::<Reading>(r#"{"ok":true}"#).is_err());
        assert!(serde_json::from_str::<Reading>(r#"{"ok":true,"commands":[]}"#).is_err());
    }
}
