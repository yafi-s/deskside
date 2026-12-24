//! Read-only file operations.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use globset::{GlobBuilder, GlobMatcher};
use regex::RegexBuilder;
use walkdir::WalkDir;

use crate::fail::{Fail, Result};
use crate::paths;
use crate::textfile::TextFile;

/// Largest text file read into memory.
const MAX_TEXT: u64 = 64 * 1024 * 1024;
/// Longest single line returned; minified files would otherwise flood Claude.
const MAX_LINE: usize = 2_000;
const DEFAULT_LINES: u64 = 2_000;
/// Most text returned at once; Claude is shown less than this anyway.
const MAX_READ: usize = 40_000;
const MAX_ENTRIES: usize = 1_000;
const MAX_MATCHES: usize = 300;
/// Searches give up after this long and say so.
const SEARCH_TIME: Duration = Duration::from_secs(25);

/// Numbered lines from a text file, like `cat -n`.
pub fn read(path: &Path, offset: Option<u64>, limit: Option<u64>) -> Result<String> {
    let file = load_text(path)?;
    let start = offset.unwrap_or(1).max(1);
    let limit = limit.unwrap_or(DEFAULT_LINES).clamp(1, 10_000);
    let total = file.text.lines().count() as u64;
    let mut out = String::new();
    let mut last = start - 1;
    for (index, line) in file
        .text
        .lines()
        .enumerate()
        .skip(start as usize - 1)
        .take(limit as usize)
    {
        if out.len() > MAX_READ {
            break;
        }
        last = index as u64 + 1;
        let _ = writeln!(
            out,
            "{:>6}\t{}",
            index + 1,
            deskside_core::clean::truncate(line, MAX_LINE)
        );
    }
    if total == 0 {
        return Ok("(the file is empty)".into());
    }
    if start > total {
        return Err(Fail::error(format!("the file has only {total} lines")));
    }
    if last < total {
        let _ = writeln!(
            out,
            "… lines {start}-{last} of {total}; pass offset {} for more",
            last + 1
        );
    }
    Ok(out)
}

/// Reads and decodes a text file, refusing folders, binaries and huge files.
pub fn load_text(path: &Path) -> Result<TextFile> {
    let meta = fs::metadata(path).map_err(|e| Fail::io(path, &e))?;
    if meta.is_dir() {
        return Err(Fail::error(format!("{} is a folder; list it instead", path.display())));
    }
    if meta.len() > MAX_TEXT {
        return Err(Fail::error(format!(
            "{} is {}, too large to read as text; search it or read part of it with a command",
            path.display(),
            size(meta.len())
        )));
    }
    let bytes = fs::read(path).map_err(|e| Fail::io(path, &e))?;
    TextFile::decode(&bytes)
        .ok_or_else(|| Fail::error(format!("{} is not a text file ({})", path.display(), size(meta.len()))))
}

/// A folder listing, folders first, with sizes and dates.
pub fn list(root: &Path, depth: u32) -> Result<String> {
    let meta = fs::metadata(root).map_err(|e| Fail::io(root, &e))?;
    if !meta.is_dir() {
        return Ok(describe(root, &meta));
    }
    // Reading the folder itself first gives a clear error for "access denied".
    fs::read_dir(root).map_err(|e| Fail::io(root, &e))?;
    let deadline = Instant::now() + SEARCH_TIME;
    let mut out = format!("{}\n", root.display());
    let mut shown = 0;
    let walk = WalkDir::new(root)
        .min_depth(1)
        .max_depth(depth.clamp(0, 6) as usize + 1)
        .follow_links(false)
        .sort_by(|a, b| {
            b.file_type().is_dir().cmp(&a.file_type().is_dir()).then_with(|| {
                a.file_name()
                    .to_string_lossy()
                    .to_lowercase()
                    .cmp(&b.file_name().to_string_lossy().to_lowercase())
            })
        });
    for entry in walk {
        if shown == MAX_ENTRIES || Instant::now() > deadline {
            let _ = writeln!(
                out,
                "… stopped after {shown} entries; list a subfolder or use find_files"
            );
            break;
        }
        match entry {
            Ok(entry) => {
                let indent = "  ".repeat(entry.depth());
                let name = entry.file_name().to_string_lossy();
                if entry.file_type().is_dir() {
                    let _ = writeln!(out, "{indent}{name}\\");
                } else {
                    let detail = entry
                        .metadata()
                        .map(|m| format!("{}  {}", size(m.len()), when(m.modified().ok())));
                    let _ = writeln!(
                        out,
                        "{indent}{name}  ({})",
                        detail.unwrap_or_else(|_| "unreadable".into())
                    );
                }
                shown += 1;
            }
            Err(error) => {
                let _ = writeln!(out, "  (skipped: {error})");
            }
        }
    }
    if shown == 0 {
        out.push_str("  (empty folder)\n");
    }
    Ok(out)
}

/// Files whose path under `root` matches a glob, newest first.
pub fn find(root: &Path, pattern: &str) -> Result<String> {
    let matcher = glob(pattern)?;
    let mut hits: Vec<(SystemTime, PathBuf, u64)> = Vec::new();
    let complete = walk_files(root, |path, relative| {
        if matcher.is_match(relative)
            && let Ok(meta) = fs::metadata(path)
        {
            hits.push((
                meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                path.to_owned(),
                meta.len(),
            ));
        }
        hits.len() < 20_000
    })?;
    hits.sort_by_key(|hit| std::cmp::Reverse(hit.0));
    if hits.is_empty() {
        return Ok(match complete {
            true => format!("no files match {pattern}"),
            false => format!("no files match {pattern} so far, but the search ran out of time; use a narrower folder"),
        });
    }
    let mut out = String::new();
    for (time, path, len) in hits.iter().take(MAX_MATCHES) {
        let _ = writeln!(out, "{}  ({}  {})", path.display(), size(*len), when(Some(*time)));
    }
    if hits.len() > MAX_MATCHES {
        let _ = writeln!(out, "… {} more", hits.len() - MAX_MATCHES);
    }
    if !complete {
        out.push_str("(the search ran out of time, so there may be more)\n");
    }
    Ok(out)
}

pub struct GrepOptions<'a> {
    pub pattern: &'a str,
    pub glob: Option<&'a str>,
    pub ignore_case: bool,
    pub context: u32,
}

/// Regex search through text files.
pub fn grep(root: &Path, options: &GrepOptions<'_>) -> Result<String> {
    let regex = RegexBuilder::new(options.pattern)
        .case_insensitive(options.ignore_case)
        .size_limit(4 * 1024 * 1024)
        .build()
        .map_err(|e| Fail::error(format!("not a valid search pattern: {e}")))?;
    let matcher = options.glob.map(glob).transpose()?;
    let context = options.context.min(10) as usize;
    let mut out = String::new();
    let mut matches = 0;
    // Returns false once there are enough matches.
    let mut search_file = |path: &Path| -> bool {
        if fs::metadata(path).map_or(true, |m| m.len() > 8 * 1024 * 1024) || paths::is_protected(path).is_some() {
            return true;
        }
        let Some(file) = fs::read(path).ok().and_then(|bytes| TextFile::decode(&bytes)) else {
            return true;
        };
        let lines: Vec<&str> = file.text.lines().collect();
        let mut printed = 0; // first line not yet printed, so context never repeats
        for (index, line) in lines.iter().enumerate() {
            if matches >= MAX_MATCHES || !regex.is_match(line) {
                continue;
            }
            matches += 1;
            let first = index.saturating_sub(context).max(printed);
            let last = (index + context).min(lines.len() - 1);
            for (number, text) in lines.iter().enumerate().take(last + 1).skip(first) {
                let mark = if regex.is_match(text) { ':' } else { '-' };
                let _ = writeln!(
                    out,
                    "{}{mark}{}{mark}{}",
                    path.display(),
                    number + 1,
                    deskside_core::clean::truncate(text, 400)
                );
            }
            printed = printed.max(last + 1);
        }
        matches < MAX_MATCHES
    };
    let meta = fs::metadata(root).map_err(|e| Fail::io(root, &e))?;
    let complete = if meta.is_file() {
        search_file(root);
        true
    } else {
        walk_files(root, |path, relative| {
            !matcher.as_ref().is_none_or(|m| m.is_match(relative)) || search_file(path)
        })?
    };
    if matches == 0 {
        out.push_str("no matches\n");
    }
    if matches >= MAX_MATCHES {
        let _ = writeln!(out, "… stopped at {MAX_MATCHES} matches");
    } else if !complete {
        out.push_str("(the search ran out of time, so there may be more)\n");
    }
    Ok(out)
}

/// Visits files under `root`. Returns false when time ran out or the visitor
/// asked to stop. Links are not followed, so a link cannot lead elsewhere.
fn walk_files(root: &Path, mut visit: impl FnMut(&Path, &Path) -> bool) -> Result<bool> {
    fs::read_dir(root).map_err(|e| Fail::io(root, &e))?;
    let deadline = Instant::now() + SEARCH_TIME;
    for entry in WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        if Instant::now() > deadline {
            return Ok(false);
        }
        if entry.file_type().is_file() {
            let relative = entry.path().strip_prefix(root).unwrap_or(entry.path());
            if !visit(entry.path(), relative) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

fn glob(pattern: &str) -> Result<GlobMatcher> {
    // A bare name such as "*.jar" should match at any depth.
    let pattern = pattern.replace('\\', "/");
    let pattern = if pattern.contains('/') {
        pattern
    } else {
        format!("**/{pattern}")
    };
    GlobBuilder::new(&pattern)
        .case_insensitive(true)
        .literal_separator(true)
        .build()
        .map(|g| g.compile_matcher())
        .map_err(|e| Fail::error(format!("not a valid file pattern: {e}")))
}

fn describe(path: &Path, meta: &fs::Metadata) -> String {
    format!(
        "{}  ({}  {})",
        path.display(),
        size(meta.len()),
        when(meta.modified().ok())
    )
}

pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

pub fn when(time: Option<SystemTime>) -> String {
    time.map_or_else(
        || "unknown date".into(),
        |t| {
            chrono::DateTime::<chrono::Local>::from(t)
                .format("%Y-%m-%d %I:%M %p")
                .to_string()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sandbox() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("mods/old")).unwrap();
        fs::write(dir.path().join("mods/sodium.jar"), b"PK\0\0").unwrap();
        fs::write(dir.path().join("mods/old/iris.jar"), b"PK\0\0").unwrap();
        fs::write(dir.path().join("log.txt"), "one\ntwo ERROR here\nthree\nfour\n").unwrap();
        dir
    }

    #[test]
    fn a_bare_pattern_matches_at_any_depth() {
        let dir = sandbox();
        let out = find(dir.path(), "*.jar").unwrap();
        assert!(out.contains("sodium.jar") && out.contains("iris.jar"), "{out}");
        let out = find(dir.path(), "mods/*.jar").unwrap();
        assert!(out.contains("sodium.jar") && !out.contains("iris.jar"), "{out}");
        let out = find(dir.path(), "MODS\\*.JAR").unwrap();
        assert!(out.contains("sodium.jar"), "{out}");
    }

    #[test]
    fn grep_shows_numbers_and_context_once() {
        let dir = sandbox();
        let options = GrepOptions {
            pattern: "error",
            glob: None,
            ignore_case: true,
            context: 1,
        };
        let out = grep(dir.path(), &options).unwrap();
        assert!(out.contains("log.txt:2:two ERROR here"), "{out}");
        assert_eq!(out.matches("one").count(), 1, "{out}");
        assert!(!out.contains("four"), "{out}");
    }

    #[test]
    fn reading_pages_through_a_file() {
        let dir = sandbox();
        let log = dir.path().join("log.txt");
        let out = read(&log, Some(2), Some(1)).unwrap();
        assert!(out.contains("     2\ttwo ERROR here"), "{out}");
        assert!(out.contains("lines 2-2 of 4; pass offset 3"), "{out}");
        assert!(read(&log, Some(99), None).is_err());
        assert!(read(dir.path(), None, None).unwrap_err().message.contains("folder"));
    }

    #[test]
    fn sizes_read_naturally() {
        assert_eq!(size(12), "12 B");
        assert_eq!(size(1536), "1.5 KB");
    }
}
