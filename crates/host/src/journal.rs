//! Every file change goes through here, so every file change can be undone.
//!
//! Before anything is touched, the original is copied (or, for deletes, moved)
//! into this session's undo folder and a line is written to `changes.jsonl`.
//! If the PC loses power half-way, the copy and the record are already there.

use std::fs::{self, File, OpenOptions};
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use walkdir::WalkDir;

use deskside_core::protocol::FailKind;

use crate::fail::{Fail, Result};
use crate::look;
use crate::textfile::TextFile;

/// Largest original kept as an undo copy.
const MAX_BACKUP: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Change {
    pub id: u64,
    pub at: String,
    pub what: What,
    #[serde(default)]
    pub undone: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum What {
    /// Did not exist before. `after` identifies what we wrote.
    Created {
        path: PathBuf,
        after: Option<String>,
    },
    Modified {
        path: PathBuf,
        kept: PathBuf,
        after: String,
    },
    Deleted {
        path: PathBuf,
        kept: PathBuf,
    },
    Moved {
        from: PathBuf,
        to: PathBuf,
    },
    MadeFolder {
        path: PathBuf,
    },
}

impl What {
    /// Whether the file holds something other than what Claude wrote.
    fn has_newer_work(&self) -> bool {
        match self {
            Self::Created {
                path,
                after: Some(after),
            }
            | Self::Modified { path, after, .. } => fingerprint_file(path).is_ok_and(|now| now != *after),
            _ => false,
        }
    }

    /// Where it happened, in a form that can be compared: Windows does not
    /// tell upper and lower case apart.
    fn places(&self) -> Vec<PathBuf> {
        let own = self.paths();
        if cfg!(windows) {
            own.iter()
                .map(|p| PathBuf::from(p.to_string_lossy().to_lowercase()))
                .collect()
        } else {
            own
        }
    }

    fn paths(&self) -> Vec<PathBuf> {
        match self {
            Self::Created { path, .. }
            | Self::Modified { path, .. }
            | Self::Deleted { path, .. }
            | Self::MadeFolder { path } => vec![path.clone()],
            Self::Moved { from, to } => vec![from.clone(), to.clone()],
        }
    }
}

impl Change {
    /// One line for the friend's window and for Claude.
    pub fn describe(&self) -> String {
        match &self.what {
            What::Created { path, .. } => format!("created {}", path.display()),
            What::Modified { path, .. } => format!("changed {}", path.display()),
            What::Deleted { path, .. } => format!("deleted {}", path.display()),
            What::Moved { from, to } => format!("moved {} to {}", from.display(), to.display()),
            What::MadeFolder { path } => format!("made folder {}", path.display()),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "line", rename_all = "snake_case")]
enum Line {
    Change(Change),
    /// The change with this id did not happen, or has been undone.
    Void {
        id: u64,
    },
}

pub struct Journal {
    dir: PathBuf,
    log: File,
    changes: Vec<Change>,
    next: u64,
    /// Set when the session is stopped; long copies watch it.
    stop: Stop,
}

/// Tells a long copy to end.
#[derive(Debug, Clone, Default)]
pub struct Stop(Arc<AtomicBool>);

impl Stop {
    pub fn set(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn check(&self) -> Result<()> {
        if self.0.load(Ordering::Relaxed) {
            Err(Fail::new(FailKind::Stopped, "the session was stopped"))
        } else {
            Ok(())
        }
    }
}

/// What an undo did, per change.
#[derive(Debug, Default)]
pub struct UndoReport {
    pub restored: Vec<String>,
    pub skipped: Vec<String>,
}

impl Journal {
    /// Opens (or continues) the journal in `dir`.
    pub fn open(dir: &Path, stop: Stop) -> Result<Self> {
        fs::create_dir_all(dir.join("kept")).map_err(|e| Fail::io(dir, &e))?;
        let path = dir.join("changes.jsonl");
        let mut changes: Vec<Change> = Vec::new();
        for line in fs::read_to_string(&path).unwrap_or_default().lines() {
            match serde_json::from_str(line) {
                Ok(Line::Change(change)) => changes.push(change),
                Ok(Line::Void { id }) => {
                    if let Some(change) = changes.iter_mut().find(|c| c.id == id) {
                        change.undone = true;
                    }
                }
                Err(_) => {} // a line cut short by a power loss
            }
        }
        let log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|e| Fail::io(&path, &e))?;
        let next = changes.iter().map(|c| c.id).max().unwrap_or(0) + 1;
        Ok(Self {
            dir: dir.to_owned(),
            log,
            changes,
            next,
            stop,
        })
    }

    /// Changes that are still in effect, oldest first.
    pub fn active(&self) -> impl Iterator<Item = &Change> {
        self.changes.iter().filter(|c| !c.undone)
    }

    /// Creates or replaces a file.
    pub fn write(&mut self, path: &Path, content: &[u8], overwrite: bool) -> Result<u64> {
        let after = fingerprint(content);
        match fs::metadata(path) {
            Ok(meta) if meta.is_dir() => Err(Fail::error(format!("{} is a folder", path.display()))),
            Ok(_) if !overwrite => Err(Fail::error(format!(
                "{} already exists; read it first, then edit it or write with overwrite",
                path.display()
            ))),
            Ok(meta) => {
                let kept = self.keep_copy(path, meta.len())?;
                let id = self.record(What::Modified {
                    path: path.to_owned(),
                    kept: kept.clone(),
                    after,
                })?;
                // Writing in place keeps the file's permissions and attributes.
                fs::write(path, content).map_err(|e| {
                    let _ = fs::copy(&kept, path);
                    self.void(id);
                    Fail::io(path, &e)
                })?;
                Ok(id)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.make_parents(path)?;
                let id = self.record(What::Created {
                    path: path.to_owned(),
                    after: Some(after),
                })?;
                let created = OpenOptions::new().write(true).create_new(true).open(path);
                created.and_then(|mut f| f.write_all(content)).map_err(|e| {
                    self.void(id);
                    Fail::io(path, &e)
                })?;
                Ok(id)
            }
            Err(e) => Err(Fail::io(path, &e)),
        }
    }

    /// Puts a finished temporary file at `path`, creating or replacing it.
    pub fn place(&mut self, temporary: &Path, path: &Path, overwrite: bool) -> Result<u64> {
        let after = fingerprint_file(temporary)?;
        match fs::metadata(path) {
            Ok(meta) if meta.is_dir() => Err(Fail::error(format!("{} is a folder", path.display()))),
            Ok(_) if !overwrite => Err(Fail::error(format!(
                "{} already exists; pass overwrite to replace it",
                path.display()
            ))),
            Ok(meta) => {
                let kept = self.keep_copy(path, meta.len())?;
                let id = self.record(What::Modified {
                    path: path.to_owned(),
                    kept: kept.clone(),
                    after,
                })?;
                pour(temporary, path, &self.stop).inspect_err(|_| {
                    // Put the original back even if the session was stopped.
                    if pour(&kept, path, &Stop::default()).is_ok() {
                        self.void(id);
                    }
                })?;
                Ok(id)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.make_parents(path)?;
                let id = self.record(What::Created {
                    path: path.to_owned(),
                    after: Some(after),
                })?;
                self.carry(temporary, path, id)?;
                Ok(id)
            }
            Err(e) => Err(Fail::io(path, &e)),
        }
    }

    /// Replaces exact text, keeping the file's encoding and line endings.
    /// Returns the change and a small preview of the result.
    pub fn edit(&mut self, path: &Path, old: &str, new: &str, all: bool) -> Result<(u64, String)> {
        let mut file = look::load_text(path)?;
        let (old, new) = if file.crlf {
            (old.replace("\r\n", "\n"), new.replace("\r\n", "\n"))
        } else {
            (old.to_owned(), new.to_owned())
        };
        if old.is_empty() {
            return Err(Fail::error("the text to replace is empty"));
        }
        if old == new {
            return Err(Fail::error("the old and new text are the same"));
        }
        let count = file.text.matches(&old).count();
        if count == 0 {
            return Err(Fail::error(format!(
                "the text to replace was not found in {}; read the file again and copy it exactly",
                path.display()
            )));
        }
        if count > 1 && !all {
            return Err(Fail::error(format!(
                "the text to replace appears {count} times in {}; include more of the surrounding text, or set replace_all",
                path.display()
            )));
        }
        let first = file.text.find(&old).unwrap_or(0);
        file.text = if all {
            file.text.replace(&old, &new)
        } else {
            file.text.replacen(&old, &new, 1)
        };
        let bytes = file.encode().ok_or_else(|| {
            Fail::error(format!(
                "{} uses an old Windows text format that cannot hold one of the new characters",
                path.display()
            ))
        })?;
        let id = self.write(path, &bytes, true)?;
        Ok((id, preview(&file, first, new.len())))
    }

    pub fn make_folder(&mut self, path: &Path) -> Result<u64> {
        if path.exists() {
            return Err(Fail::error(format!("{} already exists", path.display())));
        }
        self.make_parents(path)?;
        let id = self.record(What::MadeFolder { path: path.to_owned() })?;
        fs::create_dir(path).map_err(|e| {
            self.void(id);
            Fail::io(path, &e)
        })?;
        Ok(id)
    }

    pub fn copy(&mut self, from: &Path, to: &Path, overwrite: bool) -> Result<u64> {
        let meta = fs::metadata(from).map_err(|e| Fail::io(from, &e))?;
        if meta.is_dir() {
            if to.exists() {
                return Err(Fail::error(format!("{} already exists", to.display())));
            }
            self.make_parents(to)?;
            // No fingerprint: undoing moves the whole copy aside instead.
            let id = self.record(What::Created {
                path: to.to_owned(),
                after: None,
            })?;
            // If this ends early, the record stays, so Undo removes the part
            // that was copied.
            copy_tree(from, to, &self.stop)?;
            return Ok(id);
        }
        if meta.len() > MAX_BACKUP {
            return Err(Fail::error(format!("{} is too large to copy this way", from.display())));
        }
        let content = fs::read(from).map_err(|e| Fail::io(from, &e))?;
        self.write(to, &content, overwrite)
    }

    pub fn rename(&mut self, from: &Path, to: &Path, overwrite: bool) -> Result<u64> {
        fs::symlink_metadata(from).map_err(|e| Fail::io(from, &e))?;
        // Renaming "Mods" to "mods" finds itself at the destination.
        let same = to.exists() && fs::canonicalize(from).ok() == fs::canonicalize(to).ok();
        let mut replaced = None;
        if to.exists() && !same {
            if !overwrite {
                return Err(Fail::error(format!("{} already exists", to.display())));
            }
            replaced = Some(self.delete(to)?);
        }
        let moved = self.make_parents(to).and_then(|()| {
            let id = self.record(What::Moved {
                from: from.to_owned(),
                to: to.to_owned(),
            })?;
            self.carry(from, to, id).map(|()| id)
        });
        if let (Err(_), Some(id)) = (&moved, replaced) {
            // Nothing took its place, so bring the old one back.
            let old = self.changes.iter().find(|c| c.id == id).map(|c| c.what.clone());
            if old.is_some_and(|what| self.revert(&what).is_ok()) {
                self.void(id);
            }
        }
        moved
    }

    /// Moves something for change `id`. If it could not be moved, everything
    /// is put back and the record dropped. If even that fails, the record
    /// stays, so that Undo can still bring back what is missing.
    fn carry(&mut self, from: &Path, to: &Path, id: u64) -> Result<()> {
        match relocate(from, to, &self.stop) {
            Ok(()) => Ok(()),
            Err(Moved::NotAtAll(fail)) => {
                self.void(id);
                Err(fail)
            }
            Err(Moved::Partly(fail)) => Err(fail),
        }
    }

    /// Moves a file or folder into the undo folder.
    pub fn delete(&mut self, path: &Path) -> Result<u64> {
        fs::symlink_metadata(path).map_err(|e| Fail::io(path, &e))?;
        if path.parent().is_none() {
            return Err(Fail::error("a whole drive cannot be deleted"));
        }
        let kept = self.kept_path(path);
        let id = self.record(What::Deleted {
            path: path.to_owned(),
            kept: kept.clone(),
        })?;
        self.carry(path, &kept, id)?;
        Ok(id)
    }

    /// Undoes one change, or everything, newest first.
    pub fn undo(&mut self, only: Option<u64>) -> Result<UndoReport> {
        self.undo_with(only, false)
    }

    /// Like [`Self::undo`], but leaves files alone that somebody has worked on
    /// since. Only the friend's own button may replace the friend's work.
    pub fn undo_for_claude(&mut self, only: Option<u64>) -> Result<UndoReport> {
        self.undo_with(only, true)
    }

    fn undo_with(&mut self, only: Option<u64>, keep_newer: bool) -> Result<UndoReport> {
        let targets: Vec<Change> = match only {
            None => self.active().cloned().collect(),
            Some(id) => self.with_later_ones(id),
        };
        if let (Some(id), true) = (only, targets.is_empty()) {
            return Err(Fail::not_found(format!("there is no change number {id} to undo")));
        }
        let mut report = UndoReport::default();
        for change in targets.iter().rev() {
            if keep_newer && change.what.has_newer_work() {
                let what = change.describe();
                report.skipped.push(format!(
                    "{what}: it was changed since, so only your friend can undo it, with the button in their window"
                ));
                continue;
            }
            match self.revert(&change.what) {
                Ok(()) => {
                    self.void(change.id);
                    report.restored.push(change.describe());
                }
                Err(e) => report.skipped.push(format!("{}: {}", change.describe(), e.message)),
            }
        }
        Ok(report)
    }

    /// A change together with every later one that builds on it. Undoing only
    /// the older one would leave the file in a state that never existed.
    fn with_later_ones(&self, id: u64) -> Vec<Change> {
        let mut places: Vec<PathBuf> = Vec::new();
        let mut found = Vec::new();
        for change in self.active().filter(|c| c.id >= id) {
            let own = change.what.places();
            let related = own
                .iter()
                .any(|p| places.iter().any(|q| p.starts_with(q) || q.starts_with(p)));
            if change.id == id || related {
                places.extend(own);
                found.push(change.clone());
            }
        }
        if found.first().is_some_and(|c| c.id == id) {
            found
        } else {
            Vec::new()
        }
    }

    /// Puts one change back. This also runs after Stop, and to clean up when
    /// Stop interrupts something, so it does not watch the stop flag.
    fn revert(&mut self, what: &What) -> Result<()> {
        let never = Stop::default();
        match what {
            What::Created { path, .. } => {
                if fs::symlink_metadata(path).is_err() {
                    return Ok(()); // already gone
                }
                // Move aside rather than erase, in case it holds newer work.
                let aside = self.kept_path(path);
                relocate(path, &aside, &never).map_err(Moved::into)
            }
            What::Modified { path, kept, after } => {
                if path.exists() && fingerprint_file(path)? != *after {
                    // Someone edited it since. Keep that version too.
                    let aside = self.kept_path(path);
                    fs::copy(path, &aside).map_err(|e| Fail::io(path, &e))?;
                }
                pour(kept, path, &never)
            }
            What::Deleted { path, kept } => {
                if path.is_dir() && kept.is_dir() {
                    // Only part of the folder was removed; fill the gaps.
                    return fill_in(kept, path);
                }
                if path.exists() {
                    return Err(Fail::error("something else is there now"));
                }
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent).map_err(|e| Fail::io(parent, &e))?;
                }
                relocate(kept, path, &never).map_err(Moved::into)
            }
            What::Moved { from, to } => {
                let same = from.exists() && fs::canonicalize(from).ok() == fs::canonicalize(to).ok();
                if from.is_dir() && to.is_dir() && !same {
                    return fill_in(to, from);
                }
                if from.exists() && !same {
                    return Err(Fail::error("something else is at the old location now"));
                }
                relocate(to, from, &never).map_err(Moved::into)
            }
            // Only removes the folder if it is empty again.
            What::MadeFolder { path } => match fs::remove_dir(path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(Fail::io(path, &e)),
                _ => Ok(()),
            },
        }
    }

    fn make_parents(&mut self, path: &Path) -> Result<()> {
        let mut missing = Vec::new();
        let mut current = path.parent();
        while let Some(folder) = current.filter(|f| !f.as_os_str().is_empty() && !f.exists()) {
            missing.push(folder.to_owned());
            current = folder.parent();
        }
        for folder in missing.into_iter().rev() {
            let id = self.record(What::MadeFolder { path: folder.clone() })?;
            fs::create_dir(&folder).map_err(|e| {
                self.void(id);
                Fail::io(&folder, &e)
            })?;
        }
        Ok(())
    }

    fn keep_copy(&self, path: &Path, len: u64) -> Result<PathBuf> {
        if len > MAX_BACKUP {
            return Err(Fail::error(format!(
                "{} is too large to keep an undo copy of, so it was not changed",
                path.display()
            )));
        }
        let kept = self.kept_path(path);
        fs::copy(path, &kept).map_err(|e| Fail::io(path, &e))?;
        Ok(kept)
    }

    /// A unique name in the undo folder that still shows what the file was.
    fn kept_path(&self, path: &Path) -> PathBuf {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let name: String = name
            .chars()
            .rev()
            .take(80)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let mut n = self.next;
        loop {
            let candidate = self.dir.join("kept").join(format!("{n:05}-{name}"));
            if fs::symlink_metadata(&candidate).is_err() {
                return candidate;
            }
            n += 1;
        }
    }

    fn record(&mut self, what: What) -> Result<u64> {
        let change = Change {
            id: self.next,
            at: chrono::Local::now().to_rfc3339(),
            what,
            undone: false,
        };
        self.append(&Line::Change(change.clone()))?;
        self.next += 1;
        self.changes.push(change);
        Ok(self.next - 1)
    }

    fn void(&mut self, id: u64) {
        if let Some(change) = self.changes.iter_mut().find(|c| c.id == id) {
            change.undone = true;
        }
        // The in-memory state is right either way; a lost line only means an
        // already-undone change is offered again after a restart.
        let _ = self.append(&Line::Void { id });
    }

    fn append(&mut self, line: &Line) -> Result<()> {
        let mut json = serde_json::to_string(line).map_err(|e| Fail::error(e.to_string()))?;
        json.push('\n');
        self.log
            .write_all(json.as_bytes())
            .and_then(|()| self.log.sync_data())
            .map_err(|e| Fail::error(format!("could not write the undo record, so nothing was changed: {e}")))
    }
}

fn fingerprint(content: &[u8]) -> String {
    deskside_core::hex(&Sha256::digest(content))
}

fn fingerprint_file(path: &Path) -> Result<String> {
    let mut file = File::open(path).map_err(|e| Fail::io(path, &e))?;
    let mut hash = Sha256::new();
    let mut chunk = vec![0u8; 256 * 1024];
    loop {
        match file.read(&mut chunk).map_err(|e| Fail::io(path, &e))? {
            0 => return Ok(deskside_core::hex(&hash.finalize())),
            n => hash.update(&chunk[..n]),
        }
    }
}

/// Writes one file's content into another in place, which keeps the target's
/// permissions and attributes.
fn pour(from: &Path, to: &Path, stop: &Stop) -> Result<()> {
    let mut source = File::open(from).map_err(|e| Fail::io(from, &e))?;
    let mut target = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(to)
        .map_err(|e| Fail::io(to, &e))?;
    let mut chunk = vec![0u8; 1024 * 1024];
    loop {
        stop.check()?;
        match source.read(&mut chunk).map_err(|e| Fail::io(from, &e))? {
            0 => return Ok(()),
            n => target.write_all(&chunk[..n]).map_err(|e| Fail::io(to, &e))?,
        }
    }
}

/// Why something was not moved, and what state it is in now.
enum Moved {
    /// Everything is where it was.
    NotAtAll(Fail),
    /// Some of it may be missing from the old place; the new place has it all.
    Partly(Fail),
}

impl From<Moved> for Fail {
    fn from(moved: Moved) -> Self {
        match moved {
            Moved::NotAtAll(fail) | Moved::Partly(fail) => fail,
        }
    }
}

/// Renames, or copies and removes when the destination is on another drive.
fn relocate(from: &Path, to: &Path, stop: &Stop) -> std::result::Result<(), Moved> {
    stop.check().map_err(Moved::NotAtAll)?;
    match fs::rename(from, to) {
        Ok(()) => return Ok(()),
        Err(e) if e.kind() != std::io::ErrorKind::CrossesDevices => return Err(Moved::NotAtAll(Fail::io(from, &e))),
        Err(_) => {}
    }
    transfer(from, to, stop)
}

fn transfer(from: &Path, to: &Path, stop: &Stop) -> std::result::Result<(), Moved> {
    let meta = fs::symlink_metadata(from).map_err(|e| Moved::NotAtAll(Fail::io(from, &e)))?;
    let total: u64 = WalkDir::new(from)
        .into_iter()
        .filter_map(|e| e.ok()?.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum();
    if total > MAX_BACKUP {
        return Err(Moved::NotAtAll(Fail::error(format!(
            "{} holds {} and the other place is on another drive, which is too much to move safely this way",
            from.display(),
            look::size(total)
        ))));
    }
    let copied = if meta.is_dir() {
        copy_tree(from, to, stop)
    } else {
        pour(from, to, stop)
    };
    if let Err(fail) = copied {
        discard(to);
        return Err(Moved::NotAtAll(fail));
    }
    let removed = if meta.is_dir() {
        fs::remove_dir_all(from)
    } else {
        fs::remove_file(from)
    };
    let Err(error) = removed else { return Ok(()) };
    // Usually a file inside is open in another program. Put back whatever was
    // already removed.
    let fail = Fail::io(from, &error);
    if meta.is_dir() && fill_in(to, from).is_err() {
        return Err(Moved::Partly(fail));
    }
    discard(to);
    Err(Moved::NotAtAll(fail))
}

/// Removes a copy that this module made a moment ago.
fn discard(copy: &Path) {
    let _ = if copy.is_dir() {
        fs::remove_dir_all(copy)
    } else {
        fs::remove_file(copy)
    };
}

/// Copies whatever is missing in `to` from `from`, touching nothing else.
fn fill_in(from: &Path, to: &Path) -> Result<()> {
    for entry in WalkDir::new(from).follow_links(false) {
        let entry = entry.map_err(|e| Fail::error(e.to_string()))?;
        let target = to.join(entry.path().strip_prefix(from).unwrap_or(entry.path()));
        if target.exists() {
            continue;
        }
        if entry.file_type().is_dir() {
            fs::create_dir_all(&target).map_err(|e| Fail::io(&target, &e))?;
        } else {
            fs::copy(entry.path(), &target).map_err(|e| Fail::io(&target, &e))?;
        }
    }
    Ok(())
}

/// Copies a folder. Stops with an error on links, which would otherwise be
/// followed out of the folder or silently dropped, and on private files.
fn copy_tree(from: &Path, to: &Path, stop: &Stop) -> Result<()> {
    if to.starts_with(from) {
        return Err(Fail::error("a folder cannot be copied into itself"));
    }
    for entry in WalkDir::new(from).follow_links(false) {
        stop.check()?;
        let entry = entry.map_err(|e| Fail::error(e.to_string()))?;
        let target = to.join(entry.path().strip_prefix(from).unwrap_or(entry.path()));
        let kind = entry.file_type();
        if kind.is_dir() {
            fs::create_dir_all(&target).map_err(|e| Fail::io(&target, &e))?;
        } else if kind.is_file() {
            fs::copy(entry.path(), &target).map_err(|e| Fail::io(entry.path(), &e))?;
        } else {
            return Err(Fail::error(format!(
                "{} is a link, so the folder was not fully copied",
                entry.path().display()
            )));
        }
    }
    Ok(())
}

/// The edited lines with two lines around them.
fn preview(file: &TextFile, start: usize, len: usize) -> String {
    let first = file.text[..start].matches('\n').count();
    let last = first
        + file.text[start..(start + len).min(file.text.len())]
            .matches('\n')
            .count();
    file.text
        .lines()
        .enumerate()
        .skip(first.saturating_sub(2))
        .take((last - first + 5).min(40))
        .map(|(i, l)| format!("{:>6}\t{}\n", i + 1, deskside_core::clean::truncate(l, 400)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        _dir: tempfile::TempDir,
        files: PathBuf,
        journal: Journal,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let files = dir.path().join("files");
        fs::create_dir(&files).unwrap();
        let journal = Journal::open(&dir.path().join("undo"), Stop::default()).unwrap();
        Fixture {
            files,
            journal,
            _dir: dir,
        }
    }

    #[test]
    fn undoing_everything_restores_the_starting_point() {
        let mut f = fixture();
        let (a, b, folder) = (f.files.join("a.txt"), f.files.join("b.txt"), f.files.join("folder"));
        fs::write(&a, "one\r\ntwo\r\n").unwrap();
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("x"), "x").unwrap();

        f.journal.edit(&a, "two", "2\n3", false).unwrap();
        assert_eq!(fs::read(&a).unwrap(), b"one\r\n2\r\n3\r\n");
        f.journal.rename(&a, &b, false).unwrap();
        f.journal.write(&a, b"new file in the old place", false).unwrap();
        f.journal.delete(&folder).unwrap();
        f.journal.write(&f.files.join("deep/er/new.txt"), b"hi", false).unwrap();
        f.journal.copy(&b, &f.files.join("c.txt"), false).unwrap();
        assert!(!folder.exists());

        let report = f.journal.undo(None).unwrap();
        assert!(report.skipped.is_empty(), "{report:?}");
        assert_eq!(fs::read(&a).unwrap(), b"one\r\ntwo\r\n");
        assert_eq!(fs::read(folder.join("x")).unwrap(), b"x");
        let mut left: Vec<_> = fs::read_dir(&f.files)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        left.sort();
        assert_eq!(left, ["a.txt", "folder"]);
        assert_eq!(f.journal.active().count(), 0);
    }

    #[test]
    fn undoing_an_older_change_takes_the_later_ones_with_it() {
        let mut f = fixture();
        let (a, b) = (f.files.join("a.txt"), f.files.join("b.txt"));
        fs::write(&a, "original").unwrap();
        let first = f.journal.write(&a, b"one", true).unwrap();
        f.journal.write(&b, b"unrelated", false).unwrap();
        // The same file, spelled differently.
        let shouted = f.files.join(if cfg!(windows) { "A.TXT" } else { "a.txt" });
        f.journal.write(&shouted, b"two", true).unwrap();
        assert_eq!(f.journal.undo(Some(first)).unwrap().restored.len(), 2);
        assert_eq!(fs::read_to_string(&a).unwrap(), "original");
        assert!(b.exists());
        f.journal.undo(None).unwrap();
        assert_eq!(fs::read_to_string(&a).unwrap(), "original");
    }

    #[cfg(windows)]
    #[test]
    fn a_failed_move_does_not_lose_what_it_would_have_replaced() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let mut f = fixture();
        let (a, b) = (f.files.join("a.txt"), f.files.join("b.txt"));
        fs::write(&a, "a").unwrap();
        fs::write(&b, "b").unwrap();
        let open = OpenOptions::new().read(true).share_mode(1).open(&a).unwrap();
        assert!(f.journal.rename(&a, &b, true).is_err());
        drop(open);
        assert_eq!(fs::read_to_string(&b).unwrap(), "b");
        assert_eq!(f.journal.active().count(), 0);
    }

    #[test]
    fn undo_survives_a_restart() {
        let mut f = fixture();
        let a = f.files.join("a.txt");
        fs::write(&a, "before").unwrap();
        f.journal.write(&a, b"after", true).unwrap();
        let mut reopened = Journal::open(&f.journal.dir, Stop::default()).unwrap();
        reopened.undo(None).unwrap();
        assert_eq!(fs::read_to_string(&a).unwrap(), "before");
        assert_eq!(
            Journal::open(&f.journal.dir, Stop::default()).unwrap().active().count(),
            0
        );
    }

    #[test]
    fn newer_edits_by_the_friend_are_kept_when_undoing() {
        let mut f = fixture();
        let a = f.files.join("a.txt");
        fs::write(&a, "before").unwrap();
        f.journal.write(&a, b"after", true).unwrap();
        fs::write(&a, "the friend's own work").unwrap();
        f.journal.undo(None).unwrap();
        assert_eq!(fs::read_to_string(&a).unwrap(), "before");
        let kept: Vec<String> = fs::read_dir(f.journal.dir.join("kept"))
            .unwrap()
            .filter_map(|e| fs::read_to_string(e.unwrap().path()).ok())
            .collect();
        assert!(kept.iter().any(|k| k == "the friend's own work"), "{kept:?}");
    }

    #[cfg(windows)]
    #[test]
    fn a_folder_that_cannot_be_fully_moved_is_put_back() {
        let f = fixture();
        let (from, to) = (f.files.join("photos"), f.files.join("elsewhere"));
        fs::create_dir_all(from.join("a")).unwrap();
        for name in ["a/1.jpg", "a/2.jpg", "z.jpg"] {
            fs::write(from.join(name), name).unwrap();
        }
        // Another program has a file open, so removing the source fails late.
        use std::os::windows::fs::OpenOptionsExt as _;
        let open = OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(from.join("z.jpg"))
            .unwrap();
        assert!(matches!(
            transfer(&from, &to, &Stop::default()),
            Err(Moved::NotAtAll(_))
        ));
        drop(open);
        for name in ["a/1.jpg", "a/2.jpg", "z.jpg"] {
            assert_eq!(fs::read_to_string(from.join(name)).unwrap(), name);
        }
        assert!(!to.exists());
    }

    #[test]
    fn stopping_prevents_later_changes_but_not_undo() {
        let mut f = fixture();
        let a = f.files.join("a.txt");
        f.journal.write(&a, b"x", false).unwrap();
        f.journal.stop.set();
        assert_eq!(f.journal.delete(&a).unwrap_err().kind, FailKind::Stopped);
        assert!(a.exists());
        assert!(f.journal.undo(None).unwrap().skipped.is_empty());
        assert!(!a.exists());
    }

    #[test]
    fn claude_cannot_undo_over_the_friends_own_work() {
        let mut f = fixture();
        let a = f.files.join("a.txt");
        f.journal.write(&a, b"from claude", false).unwrap();
        fs::write(&a, "the friend's own work").unwrap();
        assert_eq!(f.journal.undo_for_claude(None).unwrap().skipped.len(), 1);
        assert_eq!(fs::read_to_string(&a).unwrap(), "the friend's own work");
        assert!(f.journal.undo(None).unwrap().skipped.is_empty());
        assert!(!a.exists());
    }

    #[test]
    fn existing_files_are_not_overwritten_by_accident() {
        let mut f = fixture();
        let (a, b) = (f.files.join("a.txt"), f.files.join("b.txt"));
        fs::write(&a, "a").unwrap();
        fs::write(&b, "b").unwrap();
        assert!(f.journal.write(&a, b"x", false).is_err());
        assert!(f.journal.rename(&a, &b, false).is_err());
        assert!(f.journal.copy(&a, &b, false).is_err());
        f.journal.rename(&a, &b, true).unwrap();
        assert_eq!(fs::read_to_string(&b).unwrap(), "a");
        f.journal.undo(None).unwrap();
        assert_eq!(
            (fs::read_to_string(&a).unwrap(), fs::read_to_string(&b).unwrap()),
            ("a".into(), "b".into())
        );
    }

    #[test]
    fn a_received_file_can_replace_and_be_undone() {
        let mut f = fixture();
        let (a, temporary) = (f.files.join("a.bin"), f.files.join("t.part"));
        fs::write(&a, "old").unwrap();
        fs::write(&temporary, "new").unwrap();
        assert!(f.journal.place(&temporary, &a, false).is_err());
        f.journal.place(&temporary, &a, true).unwrap();
        f.journal
            .place(&temporary, &f.files.join("fresh/b.bin"), false)
            .unwrap();
        assert_eq!(fs::read_to_string(&a).unwrap(), "new");
        assert_eq!(fs::read_to_string(f.files.join("fresh/b.bin")).unwrap(), "new");
        f.journal.undo(None).unwrap();
        assert_eq!(fs::read_to_string(&a).unwrap(), "old");
        assert!(!f.files.join("fresh").exists());
    }

    #[test]
    fn an_edit_must_be_unambiguous() {
        let mut f = fixture();
        let a = f.files.join("a.txt");
        fs::write(&a, "x x x").unwrap();
        assert!(
            f.journal
                .edit(&a, "x", "y", false)
                .unwrap_err()
                .message
                .contains("3 times")
        );
        assert!(
            f.journal
                .edit(&a, "nope", "y", false)
                .unwrap_err()
                .message
                .contains("not found")
        );
        f.journal.edit(&a, "x", "y", true).unwrap();
        assert_eq!(fs::read_to_string(&a).unwrap(), "y y y");
    }

    #[test]
    fn renaming_only_the_letter_case_works() {
        let mut f = fixture();
        fs::write(f.files.join("Readme.txt"), "r").unwrap();
        f.journal
            .rename(&f.files.join("Readme.txt"), &f.files.join("README.txt"), false)
            .unwrap();
        let name = fs::read_dir(&f.files).unwrap().next().unwrap().unwrap().file_name();
        assert_eq!(name, "README.txt");
    }
}
