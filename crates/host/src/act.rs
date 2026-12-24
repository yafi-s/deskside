//! Carries out requests that have already been allowed.

use std::fs::File;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use deskside_core::clean;
use deskside_core::protocol::{FailKind, Reply, Request, limits};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;

use crate::effect::Effect;
use crate::fail::{Fail, Result};
use crate::journal::Journal;
use crate::risk::{self, Reason, Topic};
use crate::shell::{Shell, Wish};
use crate::{desktop, look, paths};

pub struct Success {
    pub data: Value,
    pub body: Body,
}

pub enum Body {
    None,
    Bytes(Vec<u8>),
    File { file: File, len: u64 },
}

impl Body {
    pub fn size(&self) -> u64 {
        match self {
            Self::None => 0,
            Self::Bytes(bytes) => bytes.len() as u64,
            Self::File { len, .. } => *len,
        }
    }
}

impl Success {
    pub fn json(data: Value) -> Self {
        Self { data, body: Body::None }
    }

    pub fn text(text: impl Into<String>) -> Self {
        Self::json(json!({ "text": text.into() }))
    }
}

/// A request whose paths are absolute and allowed.
pub struct Plan {
    pub request: Request,
    /// What a command would do. `None` when it could not be read.
    pub effect: Option<Effect>,
    /// Something the friend should know, judged from what is on disk.
    pub found: Option<Reason>,
}

/// Resolves every path and refuses the ones Deskside never opens.
pub fn plan(mut request: Request, cwd: &Path) -> Result<Plan> {
    let fix = |path: &mut String| -> Result<()> {
        let full = paths::resolve(path, cwd)?;
        paths::guard(&full)?;
        *path = full.to_string_lossy().into_owned();
        Ok(())
    };
    match &mut request {
        Request::ListDir { path, .. }
        | Request::ReadFile { path, .. }
        | Request::FetchFile { path }
        | Request::Glob { root: path, .. }
        | Request::Grep { root: path, .. }
        | Request::WriteFile { path, .. }
        | Request::EditFile { path, .. }
        | Request::MakeDir { path }
        | Request::Delete { path } => fix(path)?,
        Request::Move { from, to, .. } | Request::Copy { from, to, .. } => {
            fix(from)?;
            fix(to)?;
        }
        Request::Download { url, path, .. } => {
            // A folder means "keep the file's own name".
            let folder = path.ends_with(['/', '\\']) || paths::resolve(path, cwd)?.is_dir();
            if folder {
                *path = format!("{}\\{}", path.trim_end_matches(['/', '\\']), name_from_url(url));
            }
            fix(path)?;
        }
        Request::RunCommand { cwd: Some(folder), .. } => fix(folder)?,
        Request::Open { target } => {
            let lower = target.trim().to_lowercase();
            let is_link = ["https://", "http://", "ms-settings:"]
                .iter()
                .any(|s| lower.starts_with(s));
            if is_link {
                *target = clean::line(target, 2_000);
            } else {
                fix(target)?;
            }
        }
        _ => {}
    }
    let found = weigh(&request)?;
    let effect = match &request {
        Request::RunCommand {
            command, cwd: folder, ..
        } => {
            let folder = folder.as_deref().map_or(cwd, Path::new);
            crate::inspect::read(command, folder).map(|reading| crate::effect::of(&reading))
        }
        _ => None,
    };
    Ok(Plan { request, effect, found })
}

/// Looks at what a file change would really touch.
fn weigh(request: &Request) -> Result<Option<Reason>> {
    // Deskside keeps a copy, so these can be undone.
    let folder = |text| Reason {
        text,
        topic: Topic::Folders,
        serious: false,
        can_last: true,
    };
    let place = |path: &str| {
        risk::risky_place(path).or_else(|| risk::risky_place(&paths::real(Path::new(path)).to_string_lossy()))
    };
    Ok(match request {
        Request::WriteFile { path, .. } | Request::EditFile { path, .. } | Request::Download { path, .. } => {
            place(path)
        }
        Request::Delete { path } => {
            place(path).or_else(|| Path::new(path).is_dir().then_some(folder("It deletes a whole folder.")))
        }
        Request::Move { from, to, overwrite } => {
            guard_inside(Path::new(from), Path::new(to))?;
            let replaces_folder = *overwrite && Path::new(to).is_dir();
            place(from)
                .or_else(|| place(to))
                .or_else(|| replaces_folder.then_some(folder("It replaces a whole folder.")))
        }
        Request::Copy { from, to, .. } => {
            guard_inside(Path::new(from), Path::new(to))?;
            place(to)
        }
        _ => None,
    })
}

/// Many private files are recognised by the folders they are in. Refuses to
/// copy or move a folder when that would take such a file out of protection.
fn guard_inside(from: &Path, to: &Path) -> Result<()> {
    if !from.is_dir() {
        return Ok(());
    }
    let deadline = Instant::now() + Duration::from_secs(20);
    for entry in walkdir::WalkDir::new(from)
        .follow_links(false)
        .into_iter()
        .filter_map(std::result::Result::ok)
    {
        if let Some(what) = paths::exposed(entry.path(), from, to) {
            return Err(Fail::new(
                FailKind::Protected,
                format!(
                    "{} contains {what} ({}), which has to stay where it is. Pick the parts you need.",
                    from.display(),
                    entry.path().display()
                ),
            ));
        }
        if Instant::now() > deadline {
            return Err(Fail::error(format!(
                "{} is too large to check for private files; work on a smaller folder",
                from.display()
            )));
        }
    }
    Ok(())
}

fn name_from_url(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or("");
    let raw = path.rsplit('/').next().unwrap_or("");
    let name: String = clean::line(&raw.replace("%20", " "), 120)
        .chars()
        .map(|c| if "<>:\"/\\|?*%".contains(c) { '_' } else { c })
        .collect();
    Some(name.trim_matches([' ', '.']).to_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "download".into())
}

/// Longer than any command that can run, so only huge edits are cut.
const SHOWN: usize = 31_000;

/// What exactly is about to happen, for the approval prompt.
pub fn detail(request: &Request, body_len: u64) -> Option<String> {
    let text = match request {
        Request::RunCommand { command, cwd, .. } => match cwd {
            Some(folder) => format!("{command}\n\nin {folder}"),
            None => command.clone(),
        },
        Request::EditFile { old, new, .. } => format!("Replace:\n{old}\n\nWith:\n{new}"),
        Request::WriteFile { overwrite, .. } => {
            format!(
                "{}{}",
                look::size(body_len),
                if *overwrite {
                    ", replacing the file if it exists. A copy of the old one is kept."
                } else {
                    ", as a new file."
                }
            )
        }
        Request::Delete { .. } => "A copy is kept for 30 days, so you can undo this.".into(),
        Request::Input {
            action: deskside_core::protocol::InputAction::Type { text },
        } => text.clone(),
        _ => return None,
    };
    // Never cut silently: what is not shown here has not been approved.
    let text = clean::reveal(&text);
    let extra = text.chars().count().saturating_sub(SHOWN);
    Some(if extra > 0 {
        format!(
            "There are {extra} more characters than fit here. Say No unless you trust this.\n\n{}",
            clean::truncate(&text, SHOWN)
        )
    } else {
        text
    })
}

/// Claude's own explanation, if it gave one.
pub fn reason(request: &Request) -> Option<String> {
    match request {
        Request::RunCommand { why: Some(why), .. } => Some(clean::line(why, 300)).filter(|w| !w.is_empty()),
        _ => None,
    }
}

/// Requests that only read. `None` means it is not one of them.
/// `slow` says that the link has little room for pictures.
pub fn look(request: &Request, slow: bool) -> Option<Result<Success>> {
    Some(match request {
        Request::ListDir { path, depth } => look::list(Path::new(path), *depth).map(Success::text),
        Request::ReadFile { path, offset, limit } => {
            let path = Path::new(path);
            if desktop::is_picture(path) {
                desktop::read_picture(path).map(picture)
            } else {
                look::read(path, *offset, *limit).map(Success::text)
            }
        }
        Request::FetchFile { path } => fetch(Path::new(path)),
        Request::Glob { root, pattern } => look::find(Path::new(root), pattern).map(Success::text),
        Request::Grep {
            root,
            pattern,
            glob,
            ignore_case,
            context,
        } => {
            let options = look::GrepOptions {
                pattern,
                glob: glob.as_deref(),
                ignore_case: *ignore_case,
                context: *context,
            };
            look::grep(Path::new(root), &options).map(Success::text)
        }
        Request::Screenshot {
            display,
            window,
            max_edge,
            region,
            live,
            settled,
        } => {
            if *settled {
                desktop::settle();
            }
            let target = desktop::Target {
                display: *display,
                window: *window,
                region: *region,
                want: match (*live, slow) {
                    (false, false) => desktop::Want::Sharp,
                    (false, true) => desktop::Want::Light,
                    (true, false) => desktop::Want::Live,
                    (true, true) => desktop::Want::LightLive,
                },
            };
            desktop::screenshot(&target, *max_edge).map(picture)
        }
        Request::ListWindows => desktop::windows().map(Success::json),
        Request::UiTree { window } => desktop::ui_tree(*window).map(Success::text),
        Request::Open { target } => desktop::open(target).map(|()| Success::text(format!("opened {target}"))),
        Request::Input { action } => desktop::input(action).map(|()| Success::text("done")),
        Request::UiAct { element, action } => desktop::ui_act(*element, action).map(Success::text),
        Request::FocusWindow { window } => desktop::focus(*window).map(|()| Success::text("done")),
        _ => return None,
    })
}

fn picture(shot: desktop::Shot) -> Success {
    Success {
        data: shot.info,
        body: Body::Bytes(shot.bytes),
    }
}

fn fetch(path: &Path) -> Result<Success> {
    let file = File::open(path).map_err(|e| Fail::io(path, &e))?;
    let meta = file.metadata().map_err(|e| Fail::io(path, &e))?;
    if meta.is_dir() {
        return Err(Fail::error(format!(
            "{} is a folder; compress it into a zip first",
            path.display()
        )));
    }
    if meta.len() > limits::BODY {
        return Err(Fail::error(format!(
            "{} is {}, over the {} limit",
            path.display(),
            look::size(meta.len()),
            look::size(limits::BODY)
        )));
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    Ok(Success {
        data: json!({ "name": name, "size": meta.len() }),
        body: Body::File { file, len: meta.len() },
    })
}

/// File changes, all recorded for undo.
pub fn change(request: &Request, journal: &mut Journal) -> Result<Success> {
    let (id, text) = match request {
        Request::EditFile {
            path,
            old,
            new,
            replace_all,
        } => {
            let (id, preview) = journal.edit(Path::new(path), old, new, *replace_all)?;
            (id, format!("edited {path}\n{preview}"))
        }
        Request::MakeDir { path } => (journal.make_folder(Path::new(path))?, format!("made {path}")),
        Request::Move { from, to, overwrite } => (
            journal.rename(Path::new(from), Path::new(to), *overwrite)?,
            format!("moved {from} to {to}"),
        ),
        Request::Copy { from, to, overwrite } => (
            journal.copy(Path::new(from), Path::new(to), *overwrite)?,
            format!("copied {from} to {to}"),
        ),
        Request::Delete { path } => (
            journal.delete(Path::new(path))?,
            format!("deleted {path} (it can be undone)"),
        ),
        _ => return Err(Fail::error("this version of Deskside cannot do that")),
    };
    Ok(Success::json(json!({ "text": text, "change": id })))
}

/// A file being received. It is removed again unless something takes it.
pub struct Temporary {
    path: PathBuf,
    file: Option<File>,
    hash: Sha256,
    pub len: u64,
    pub sha256: String,
}

impl Temporary {
    pub fn create(dir: &Path) -> Result<Self> {
        let mut name = [0u8; 8];
        getrandom::fill(&mut name).map_err(|e| Fail::error(e.to_string()))?;
        let path = dir.join(format!("{}.part", deskside_core::hex(&name)));
        let file = File::create_new(&path).map_err(|e| Fail::io(&path, &e))?;
        Ok(Self {
            path,
            file: Some(file),
            hash: Sha256::new(),
            len: 0,
            sha256: String::new(),
        })
    }

    pub fn write(&mut self, chunk: &[u8]) -> Result<()> {
        self.hash.update(chunk);
        self.len += chunk.len() as u64;
        match &mut self.file {
            Some(file) => file.write_all(chunk).map_err(|e| Fail::io(&self.path, &e)),
            None => Err(Fail::error("the file was already finished")),
        }
    }

    pub fn finish(mut self) -> Result<Self> {
        if let Some(file) = self.file.take() {
            file.sync_all().map_err(|e| Fail::io(&self.path, &e))?;
        }
        self.sha256 = deskside_core::hex(&self.hash.finalize_reset());
        Ok(self)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        self.file = None;
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Downloads over HTTPS into the session folder, checking the hash if given.
pub async fn download(
    url: &str,
    dir: &Path,
    sha256: Option<&str>,
    progress: &mpsc::Sender<Reply>,
) -> Result<Temporary> {
    const LIMIT: u64 = 8 * 1024 * 1024 * 1024;
    let fail = |e: reqwest::Error| Fail::error(format!("the download failed: {}", e.without_url()));
    if !url.to_lowercase().starts_with("https://") {
        return Err(Fail::new(FailKind::NotAllowed, "only https:// downloads are allowed"));
    }
    let client = reqwest::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::limited(10))
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
        .user_agent(concat!("Deskside/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(fail)?;
    let mut response = client.get(url).send().await.map_err(fail)?;
    if !response.status().is_success() {
        return Err(Fail::error(format!("the server answered {}", response.status())));
    }
    let total = response.content_length();
    let is_page = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|t| t.starts_with("text/html"));
    let mut file = Temporary::create(dir)?;
    let mut last = Instant::now();
    while let Some(chunk) = response.chunk().await.map_err(fail)? {
        file.write(&chunk)?;
        if file.len > LIMIT {
            return Err(Fail::error("the download is too large"));
        }
        if last.elapsed() > Duration::from_secs(1) {
            last = Instant::now();
            let text = match total.filter(|t| *t > 0) {
                Some(total) => format!("{}% of {}", file.len * 100 / total, look::size(total)),
                None => look::size(file.len),
            };
            let _ = progress.try_send(Reply::Progress { text });
        }
    }
    let file = file.finish()?;
    match sha256 {
        Some(wanted) if !wanted.eq_ignore_ascii_case(&file.sha256) => Err(Fail::error(format!(
            "the file does not match: expected sha256 {wanted}, got {}. It was thrown away.",
            file.sha256
        ))),
        None if is_page && file.len < 2 * 1024 * 1024 && !url.to_lowercase().contains(".htm") => Err(Fail::error(
            "the server sent a web page, not a file. The link probably leads to a download page; find the direct link.",
        )),
        _ => Ok(file),
    }
}

/// Lets Windows treat the file as downloaded, so its usual checks apply.
pub fn mark_from_internet(path: &Path) {
    if cfg!(windows) {
        let mut stream = path.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        let _ = std::fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n");
    }
}

/// Runs one command with administrator rights. Windows asks the first time.
#[cfg(windows)]
pub fn run_as_admin(
    keeper: &crate::admin::Keeper,
    command: &str,
    folder: &Path,
    timeout: Option<u64>,
    stop: &(dyn Fn() -> bool + Sync),
    progress: impl FnMut(String),
) -> Result<Success> {
    let limit = Duration::from_secs(timeout.unwrap_or(300).clamp(5, 3_600));
    keeper
        .run(command, folder, limit, stop, progress)
        .map(|(text, code)| Success::json(json!({ "text": text, "exit_code": code })))
}

pub fn system_info(shell: &Shell) -> Result<Success> {
    const SCRIPT: &str = r#"
$os = Get-CimInstance Win32_OperatingSystem; $pc = Get-CimInstance Win32_ComputerSystem
$ver = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion'
"Windows: $($os.Caption) $($ver.DisplayVersion) (build $($os.BuildNumber).$($ver.UBR)), $($os.OSArchitecture)"
"PC: $($pc.Manufacturer) $($pc.Model)"
"Processor: $((Get-CimInstance Win32_Processor | Select-Object -First 1).Name.Trim())"
"Memory: {0:N1} GB, {1:N1} GB free" -f ($pc.TotalPhysicalMemory/1GB), ($os.FreePhysicalMemory/1MB)
Get-CimInstance Win32_VideoController | ForEach-Object { "Graphics: $($_.Name), driver $($_.DriverVersion)" }
Get-CimInstance Win32_LogicalDisk -Filter 'DriveType=3' | ForEach-Object { "Drive $($_.DeviceID) {0:N0} GB, {1:N0} GB free" -f ($_.Size/1GB), ($_.FreeSpace/1GB) }
"Up for: {0:N1} hours" -f ((Get-Date) - $os.LastBootUpTime).TotalHours
"Language: $((Get-Culture).Name), time zone $((Get-TimeZone).Id)"
$me = [Security.Principal.WindowsIdentity]::GetCurrent()
"Can approve administrator prompts: $([bool]($me.Groups -match 'S-1-5-32-544' -or (whoami /groups | Select-String 'S-1-5-32-544')))"
foreach ($t in 'winget','git','python','node','java') { $c = Get-Command $t -ErrorAction SilentlyContinue | Select-Object -First 1; if ($c) { "Has ${t}: $($c.Source)" } }
"#;
    let running = shell.start(SCRIPT, None)?;
    let finished = shell.wait(&running, Some(Duration::from_secs(45)), |_| Wish::Continue)?;
    let folder = |name: &str, path: Option<PathBuf>| path.map(|p| format!("{name}: {}", p.display()));
    let folders = [
        folder("Home", dirs::home_dir()),
        folder("Desktop", dirs::desktop_dir()),
        folder("Documents", dirs::document_dir()),
        folder("Downloads", dirs::download_dir()),
        folder("App data", dirs::config_dir()),
    ];
    let folders: Vec<String> = folders.into_iter().flatten().collect();
    Ok(Success::text(format!("{}\n{}", finished.output, folders.join("\n"))))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn plans_resolve_and_refuse() {
        let cwd = Path::new(r"C:\work");
        let made = plan(
            Request::ReadFile {
                path: "a.txt".into(),
                offset: None,
                limit: None,
            },
            cwd,
        )
        .unwrap();
        assert!(matches!(made.request, Request::ReadFile { path, .. } if path == r"C:\work\a.txt"));
        let refused = plan(
            Request::FetchFile {
                path: "~/.ssh/id_ed25519".into(),
            },
            cwd,
        );
        assert_eq!(refused.err().unwrap().kind, FailKind::Protected);
        let refused = plan(
            Request::Copy {
                from: "~/.ssh/id_ed25519".into(),
                to: "a".into(),
                overwrite: false,
            },
            cwd,
        );
        assert_eq!(refused.err().unwrap().kind, FailKind::Protected);
        assert!(
            plan(
                Request::Open {
                    target: "\\\\evil\\x.exe".into()
                },
                cwd
            )
            .is_err()
        );
    }

    #[test]
    fn the_prompt_shows_everything_that_will_run() {
        let run = |command: &str| Request::RunCommand {
            command: command.into(),
            cwd: None,
            timeout_secs: None,
            background: false,
            admin: false,
            why: None,
        };
        let shown = detail(&run("'a';'\u{1b}]';calc;'\u{7}'"), 0).unwrap();
        assert!(shown.contains("calc") && shown.contains("[U+001B]"), "{shown}");
        assert_eq!(detail(&run(&"x".repeat(29_000)), 0).unwrap().len(), 29_000);
    }

    #[test]
    fn private_files_cannot_be_carried_out_of_protection() {
        let dir = tempfile::tempdir().unwrap();
        let text = |p: &Path| p.to_string_lossy().into_owned();
        // An ordinary project with a .env keeps its protection by name.
        let project = dir.path().join("site");
        std::fs::create_dir(&project).unwrap();
        std::fs::write(project.join(".env"), "KEY=1").unwrap();
        let copy = Request::Copy {
            from: text(&project),
            to: text(&dir.path().join("site2")),
            overwrite: false,
        };
        assert!(plan(copy, dir.path()).is_ok());
        // Here the protection comes from the folder that is left behind.
        let config = dir.path().join(".config");
        std::fs::create_dir_all(config.join("gh")).unwrap();
        std::fs::write(config.join("gh/hosts.yml"), "token").unwrap();
        let (from, to) = (text(&config), text(&dir.path().join("x")));
        for request in [
            Request::Copy {
                from: from.clone(),
                to: to.clone(),
                overwrite: false,
            },
            Request::Move {
                from,
                to,
                overwrite: false,
            },
        ] {
            assert_eq!(plan(request, dir.path()).err().unwrap().kind, FailKind::Protected);
        }
    }

    #[test]
    fn deleting_a_folder_always_asks() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "").unwrap();
        let folder = Request::Delete {
            path: dir.path().to_string_lossy().into_owned(),
        };
        assert!(plan(folder, dir.path()).unwrap().found.is_some());
        assert!(
            plan(Request::Delete { path: "a.txt".into() }, dir.path())
                .unwrap()
                .found
                .is_none()
        );
    }

    #[test]
    fn a_download_into_a_folder_keeps_its_name() {
        let request = Request::Download {
            url: "https://x.test/a/My%20Mod-1.2.jar?token=1".into(),
            path: "D:\\mods\\".into(),
            sha256: None,
            overwrite: false,
        };
        let made = plan(request, Path::new(r"C:\work")).unwrap();
        assert!(matches!(made.request, Request::Download { path, .. } if path == r"D:\mods\My Mod-1.2.jar"));
        assert_eq!(name_from_url("https://x.test/"), "download");
        assert_eq!(name_from_url("https://x.test/..%5C..%5Cevil"), "_5C.._5Cevil");
    }

    #[test]
    fn an_unfinished_transfer_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut file = Temporary::create(dir.path()).unwrap();
        file.write(b"half").unwrap();
        drop(file);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
