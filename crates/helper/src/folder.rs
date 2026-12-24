//! The only two folders on the helper's PC that Deskside touches.
//!
//! Files from the friend land in `received`, under names chosen here. Files
//! for the friend are read only from `to send`, where the helper puts them by
//! hand. No tool can name any other place on this PC.

use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};

use deskside_core::clean;

#[derive(Clone)]
pub struct Folders {
    received: PathBuf,
    to_send: PathBuf,
}

impl Folders {
    pub fn standard() -> Result<Self, String> {
        let base = dirs::document_dir()
            .or_else(dirs::home_dir)
            .ok_or("could not find your documents folder")?;
        Self::at(&base.join("Deskside"))
    }

    pub fn at(base: &Path) -> Result<Self, String> {
        let folders = Self {
            received: base.join("received"),
            to_send: base.join("to send"),
        };
        for folder in [&folders.received, &folders.to_send] {
            fs::create_dir_all(folder).map_err(|e| format!("could not make {}: {e}", folder.display()))?;
        }
        Ok(folders)
    }

    pub fn to_send(&self) -> &Path {
        &self.to_send
    }

    /// Saves a file from the friend's PC without ever replacing one.
    pub fn receive(&self, name: &str, content: &[u8]) -> Result<PathBuf, String> {
        let name = safe_name(name);
        let (stem, end) = name
            .rsplit_once('.')
            .map_or((name.as_str(), String::new()), |(s, e)| (s, format!(".{e}")));
        for n in 1..1_000 {
            let candidate = if n == 1 {
                name.clone()
            } else {
                format!("{stem} ({n}){end}")
            };
            let path = self.received.join(candidate);
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut file) => {
                    file.write_all(content)
                        .map_err(|e| format!("could not save the file: {e}"))?;
                    drop(file);
                    if cfg!(windows) {
                        // Windows then treats it like any downloaded file.
                        let mut mark = path.clone().into_os_string();
                        mark.push(":Zone.Identifier");
                        let _ = fs::write(mark, "[ZoneTransfer]\r\nZoneId=3\r\n");
                    }
                    return Ok(path);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(format!("could not save the file: {e}")),
            }
        }
        Err("there are too many files with that name already".into())
    }

    /// Reads a file the helper placed in `to send`. Only plain names work.
    pub fn outgoing(&self, name: &str) -> Result<Vec<u8>, String> {
        let missing = || {
            let names: Vec<String> = fs::read_dir(&self.to_send)
                .into_iter()
                .flatten()
                .filter_map(|e| Some(e.ok()?.file_name().to_string_lossy().into_owned()))
                .collect();
            let has = if names.is_empty() {
                "It is empty.".into()
            } else {
                format!("It has: {}", names.join(", "))
            };
            format!(
                "there is no file \"{}\" in the user's folder {}. {has}",
                clean::line(name, 80),
                self.to_send.display()
            )
        };
        // Match against the real listing, so separators and ".." cannot work.
        let entry = fs::read_dir(&self.to_send)
            .map_err(|e| e.to_string())?
            .filter_map(Result::ok)
            .find(|e| e.file_name().to_string_lossy() == name)
            .ok_or_else(missing)?;
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if !kind.is_file() {
            return Err("only plain files can be sent; zip a folder first".into());
        }
        let size = entry.metadata().map_err(|e| e.to_string())?.len();
        if size > deskside_core::protocol::limits::BODY {
            return Err("that file is too large to send".into());
        }
        fs::read(entry.path()).map_err(|e| e.to_string())
    }
}

/// Turns any name into a harmless file name on every system.
fn safe_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or("");
    let plain: String = clean::line(last, 100)
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let plain = plain.trim_matches([' ', '.']).to_owned();
    let stem = plain.split('.').next().unwrap_or("").trim_end().to_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || (stem.chars().count() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")));
    if plain.is_empty() || device {
        format!("file_{plain}")
    } else {
        plain
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_the_friend_cannot_escape() {
        for (name, safe) in [
            ("..\\..\\Startup\\evil.bat", "evil.bat"),
            ("C:\\Windows\\x.dll", "x.dll"),
            ("a/b/../../c", "c"),
            ("NUL.txt", "file_NUL.txt"),
            ("a:stream", "a_stream"),
            ("..", "file_"),
            ("photo\u{202e}gpj.exe", "photogpj.exe"),
        ] {
            assert_eq!(safe_name(name), safe, "{name}");
        }
    }

    #[test]
    fn received_files_never_replace_each_other() {
        let dir = tempfile::tempdir().unwrap();
        let folders = Folders::at(dir.path()).unwrap();
        let first = folders.receive("a.txt", b"1").unwrap();
        let second = folders.receive("a.txt", b"2").unwrap();
        assert_eq!(fs::read(first).unwrap(), b"1");
        assert!(second.ends_with("a (2).txt"));
    }

    #[test]
    fn only_files_placed_by_hand_can_be_sent() {
        let dir = tempfile::tempdir().unwrap();
        let folders = Folders::at(dir.path()).unwrap();
        fs::write(dir.path().join("secret.txt"), "no").unwrap();
        fs::write(folders.to_send().join("ok.txt"), "yes").unwrap();
        assert_eq!(folders.outgoing("ok.txt").unwrap(), b"yes");
        for name in [
            "../secret.txt",
            "..\\secret.txt",
            "secret.txt",
            "",
            ".",
            "C:\\Windows\\win.ini",
        ] {
            assert!(folders.outgoing(name).is_err(), "{name}");
        }
    }
}
