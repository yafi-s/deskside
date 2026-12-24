//! Turns the paths Claude writes into real locations, and recognises the ones
//! Deskside never opens.

use std::path::{Component, Path, PathBuf};

use deskside_core::protocol::FailKind;

use crate::fail::{Fail, Result};

/// Resolves `~`, `%APPDATA%`, `Desktop\…` and paths relative to `cwd`.
pub fn resolve(input: &str, cwd: &Path) -> Result<PathBuf> {
    let text = input
        .trim()
        .trim_matches('"')
        .replace('/', std::path::MAIN_SEPARATOR_STR);
    if text.is_empty() {
        return Err(Fail::error("the path is empty"));
    }
    if text.contains('\0') {
        return Err(Fail::error("the path is not valid"));
    }
    let text = expand_variables(&text)?;
    if cfg!(windows) && text.starts_with(r"\\") {
        // Opening \\server\share would also send this PC's sign-in hash there.
        return Err(Fail::new(
            FailKind::NotAllowed,
            "network and device paths (starting with \\\\) are not supported; use a drive letter",
        ));
    }
    let path = PathBuf::from(&text);
    let mut parts = path.components();
    let full = match parts.next() {
        Some(Component::Normal(first)) => {
            let rest = parts.as_path();
            match known_folder(&first.to_string_lossy()) {
                Some(folder) => folder.join(rest),
                None => cwd.join(&path),
            }
        }
        Some(Component::ParentDir | Component::CurDir) => cwd.join(&path),
        // "\folder" or "C:folder" depend on hidden state, so refuse them.
        Some(Component::RootDir) if cfg!(windows) => {
            return Err(Fail::error(format!("{input} has no drive letter")));
        }
        Some(Component::Prefix(_)) if !path.has_root() => {
            return Err(Fail::error(format!("{input} is missing a \\ after the drive letter")));
        }
        _ => path,
    };
    let clean = normalise(&full);
    if cfg!(windows) {
        for part in clean.components() {
            if let Component::Normal(name) = part {
                check_name(&name.to_string_lossy())?;
            }
        }
    }
    Ok(clean)
}

fn known_folder(name: &str) -> Option<PathBuf> {
    match name.to_lowercase().as_str() {
        "~" => dirs::home_dir(),
        // These follow OneDrive's redirection.
        "desktop" => dirs::desktop_dir(),
        "documents" => dirs::document_dir(),
        "downloads" => dirs::download_dir(),
        "pictures" => dirs::picture_dir(),
        "videos" => dirs::video_dir(),
        "music" => dirs::audio_dir(),
        _ => None,
    }
}

fn expand_variables(text: &str) -> Result<String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        let Some(len) = rest[start + 1..].find('%') else { break };
        let name = &rest[start + 1..start + 1 + len];
        out.push_str(&rest[..start]);
        match std::env::var(name) {
            Ok(value) => out.push_str(&value),
            Err(_) => return Err(Fail::error(format!("this PC has no variable called %{name}%"))),
        }
        rest = &rest[start + len + 2..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Removes `.` and `..` without touching the disk.
fn normalise(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// Refuses names Windows treats specially: devices, hidden streams, and
/// endings it silently drops.
fn check_name(name: &str) -> Result<()> {
    let bad = |why: &str| Err(Fail::error(format!("\"{name}\" is not a usable file name: {why}")));
    if name.contains(':') {
        return bad("it contains a colon");
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return bad("it ends with a dot or space");
    }
    let stem = name.split('.').next().unwrap_or("").trim_end().to_uppercase();
    let numbered =
        stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit();
    if numbered || matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") {
        return bad("Windows reserves it for a device");
    }
    Ok(())
}

/// Where a path really leads once links and short names are followed. Parts
/// that do not exist yet are kept as written.
pub fn real(path: &Path) -> PathBuf {
    let mut missing = Vec::new();
    let mut current = path;
    loop {
        if let Ok(found) = dunce::canonicalize(current) {
            return missing.iter().rev().fold(found, |p, name| p.join(name));
        }
        match (current.parent(), current.file_name()) {
            (Some(parent), Some(name)) => {
                missing.push(name.to_owned());
                current = parent;
            }
            _ => return path.to_owned(),
        }
    }
}

/// Says why a path is off limits, checking both the name used and the place
/// it really leads to.
pub fn is_protected(path: &Path) -> Option<&'static str> {
    protected_name(path).or_else(|| protected_name(&real(path)))
}

/// Whether a file that is protected where it is would no longer be after its
/// folder `from` became `to`.
pub fn exposed(path: &Path, from: &Path, to: &Path) -> Option<&'static str> {
    let what = protected_name(path)?;
    let after = path
        .strip_prefix(from)
        .map_or_else(|_| to.to_owned(), |rest| to.join(rest));
    protected_name(&after).is_none().then_some(what)
}

/// Refuses protected paths with a message Claude can act on.
pub fn guard(path: &Path) -> Result<()> {
    match is_protected(path) {
        Some(what) => Err(Fail::new(
            FailKind::Protected,
            format!(
                "{} holds {what}. Deskside never opens these, and nobody can turn that off remotely.",
                path.display()
            ),
        )),
        None => Ok(()),
    }
}

const PASSWORDS: &str = "saved passwords or sign-ins";
const KEYS: &str = "private keys or access tokens";
const WALLET: &str = "a crypto wallet";
const WINDOWS: &str = "Windows' own password store";

/// Judges a path by its text alone.
pub fn protected_name(path: &Path) -> Option<&'static str> {
    let full = path.to_string_lossy().to_lowercase().replace('/', "\\");
    // Trailing separator so that a folder itself matches a folder rule.
    let inside = format!("{full}\\");
    let name = full.rsplit('\\').next().unwrap_or("");

    const FOLDERS: &[(&str, &str)] = &[
        ("\\.ssh\\", KEYS),
        ("\\.gnupg\\", KEYS),
        ("\\.aws\\", KEYS),
        ("\\.azure\\", KEYS),
        ("\\.kube\\", KEYS),
        ("\\gcloud\\", KEYS),
        ("\\.docker\\", KEYS),
        ("\\rclone\\", KEYS),
        ("\\filezilla\\", PASSWORDS),
        ("\\.claude\\", KEYS),
        ("\\.codex\\", KEYS),
        ("\\.config\\gh\\", KEYS),
        ("\\mozilla\\firefox\\profiles\\", PASSWORDS),
        ("\\thunderbird\\profiles\\", PASSWORDS),
        ("\\roaming\\signal\\", PASSWORDS),
        ("\\microsoft\\systemcertificates\\", WINDOWS),
        ("\\microsoft\\oneauth\\", WINDOWS),
        ("\\monero\\", WALLET),
        ("\\zcash\\", WALLET),
        ("\\armory\\", WALLET),
        ("\\github cli\\", KEYS),
        ("\\microsoft\\credentials\\", WINDOWS),
        ("\\microsoft\\protect\\", WINDOWS),
        ("\\microsoft\\vault\\", WINDOWS),
        ("\\microsoft\\crypto\\", WINDOWS),
        ("\\microsoft\\tokenbroker\\", WINDOWS),
        ("\\microsoft\\identitycache\\", WINDOWS),
        ("\\windows\\system32\\config\\", WINDOWS),
        ("\\1password\\", PASSWORDS),
        ("\\bitwarden\\", PASSWORDS),
        ("\\keepass\\", PASSWORDS),
        ("\\keepassxc\\", PASSWORDS),
        ("\\dashlane\\", PASSWORDS),
        ("\\lastpass\\", PASSWORDS),
        ("\\nordpass\\", PASSWORDS),
        ("\\proton pass\\", PASSWORDS),
        ("\\telegram desktop\\tdata\\", PASSWORDS),
        ("\\exodus\\", WALLET),
        ("\\electrum\\", WALLET),
        ("\\atomic\\", WALLET),
        ("\\ledger live\\", WALLET),
        ("\\ethereum\\keystore\\", WALLET),
        ("\\bitcoin\\", WALLET),
    ];
    // Undo copies may hold anything, so they stay between the friend and the
    // Undo button.
    if inside.contains("\\deskside\\sessions\\") {
        return Some("Deskside's own undo copies");
    }
    if let Some((_, what)) = FOLDERS.iter().find(|(folder, _)| inside.contains(folder)) {
        return Some(what);
    }
    // Discord, Slack and similar apps keep sign-in tokens in these stores, and
    // browsers keep wallet extensions and site sign-ins in them.
    let app_storage = [
        "\\local storage\\",
        "\\session storage\\",
        "\\indexeddb\\",
        "\\local extension settings\\",
        "\\network\\",
    ];
    if inside.contains("\\appdata\\") && app_storage.iter().any(|s| inside.contains(s)) {
        return Some(PASSWORDS);
    }
    const NAMES: &[(&str, &str)] = &[
        ("login data", PASSWORDS),
        ("login data for account", PASSWORDS),
        ("web data", PASSWORDS),
        ("cookies", PASSWORDS),
        ("cookies.sqlite", PASSWORDS),
        ("logins.json", PASSWORDS),
        ("logins-backup.json", PASSWORDS),
        ("key3.db", PASSWORDS),
        ("key4.db", PASSWORDS),
        ("signons.sqlite", PASSWORDS),
        ("launcher_accounts.json", PASSWORDS),
        ("launcher_accounts_microsoft_store.json", PASSWORDS),
        ("launcher_msa_credentials.bin", PASSWORDS),
        ("accounts.json", PASSWORDS),
        ("loginusers.vdf", PASSWORDS),
        ("launcher_msa_credentials_microsoft_store.bin", PASSWORDS),
        ("app.db", PASSWORDS),
        ("local.vdf", PASSWORDS),
        (".git-credentials", KEYS),
        (".claude.json", KEYS),
        (".modal.toml", KEYS),
        (".env", KEYS),
        ("winscp.ini", PASSWORDS),
        ("rclone.conf", KEYS),
        (".netrc", KEYS),
        ("_netrc", KEYS),
        (".npmrc", KEYS),
        (".pypirc", KEYS),
        ("id_rsa", KEYS),
        ("id_ed25519", KEYS),
        ("id_ecdsa", KEYS),
        ("wallet.dat", WALLET),
        ("ntuser.dat", WINDOWS),
        ("ntds.dit", WINDOWS),
    ];
    if let Some((_, what)) = NAMES.iter().find(|(file, _)| name == *file) {
        return Some(what);
    }
    if name.starts_with(".env.")
        && !name.ends_with("example")
        && !name.ends_with("sample")
        && !name.ends_with("template")
    {
        return Some(KEYS);
    }
    // "Local State" holds the key that unlocks Chromium's saved passwords.
    if name == "local state" && full.contains("\\appdata\\") {
        return Some(PASSWORDS);
    }
    const ENDINGS: &[(&str, &str)] = &[
        (".kdbx", PASSWORDS),
        (".kdb", PASSWORDS),
        (".opvault", PASSWORDS),
        (".1pux", PASSWORDS),
        (".wallet", WALLET),
        (".pem", KEYS),
        (".key", KEYS),
        (".ovpn", KEYS),
        (".ppk", KEYS),
        (".pfx", KEYS),
        (".p12", KEYS),
    ];
    ENDINGS
        .iter()
        .find(|(end, _)| name.ends_with(end))
        .map(|(_, what)| *what)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn friendly_paths_resolve() {
        let cwd = Path::new(r"C:\work");
        assert_eq!(resolve("notes.txt", cwd).unwrap(), Path::new(r"C:\work\notes.txt"));
        assert_eq!(resolve(r"..\x\.\y", cwd).unwrap(), Path::new(r"C:\x\y"));
        assert_eq!(resolve("D:/games/a", cwd).unwrap(), Path::new(r"D:\games\a"));
        assert_eq!(resolve("~/a", cwd).unwrap(), dirs::home_dir().unwrap().join("a"));
        assert_eq!(
            resolve("downloads/a", cwd).unwrap(),
            dirs::download_dir().unwrap().join("a")
        );
        assert!(resolve("%APPDATA%\\x", cwd).unwrap().is_absolute());
    }

    #[cfg(windows)]
    #[test]
    fn tricky_paths_are_refused() {
        let cwd = Path::new(r"C:\work");
        for bad in [
            r"\\evil\share\x",
            r"\\?\C:\x",
            r"\\.\PhysicalDrive0",
            "//evil/share",
            r"C:x",
            r"\x",
            "a.txt:hidden",
            "NUL",
            "com1.txt",
            "x.",
            "",
            "%NO_SUCH_VARIABLE%\\x",
        ] {
            assert!(resolve(bad, cwd).is_err(), "{bad} should be refused");
        }
    }

    #[test]
    fn password_stores_are_protected() {
        for path in [
            r"C:\Users\a\AppData\Local\Google\Chrome\User Data\Default\Login Data",
            r"C:\Users\a\AppData\Local\Microsoft\Edge\User Data\Local State",
            r"C:\Users\a\AppData\Local\Google\Chrome\User Data\Default\Network\Cookies",
            r"C:\Users\a\AppData\Roaming\discord\Local Storage\leveldb\000005.ldb",
            r"C:\Users\a\AppData\Roaming\Mozilla\Firefox\Profiles\x\key4.db",
            r"C:\Users\a\.ssh",
            r"C:\Users\a\.SSH\id_custom",
            r"C:\Users\a\Documents\Passwords.kdbx",
            r"C:\Windows\System32\config\SAM",
            r"C:\Users\a\AppData\Roaming\Microsoft\Protect",
            r"C:\Users\a\AppData\Roaming\FileZilla\sitemanager.xml",
            r"C:\code\site\.env.production",
            r"C:\Users\a\AppData\Local\Deskside\sessions\x\kept\00001-a.txt",
        ] {
            assert!(protected_name(Path::new(path)).is_some(), "{path}");
        }
        for path in [
            r"C:\Users\a\Documents\cookies recipe.txt",
            r"C:\Users\a\AppData\Roaming\.minecraft\options.txt",
            r"C:\Users\a\Desktop\network\notes.txt",
            r"C:\code\site\.env.example",
        ] {
            assert!(protected_name(Path::new(path)).is_none(), "{path}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_junction_does_not_hide_a_protected_folder() {
        let dir = tempfile::tempdir().unwrap();
        let secret = dir.path().join(".ssh");
        std::fs::create_dir(&secret).unwrap();
        let link = dir.path().join("innocent");
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&link)
            .arg(&secret)
            .output()
            .unwrap();
        assert!(made.status.success());
        assert!(is_protected(&link.join("key")).is_some());
        assert!(guard(&link).is_err());
    }
}
