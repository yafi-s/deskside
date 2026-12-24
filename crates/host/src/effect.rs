//! What a command would do, in the few kinds that matter to the friend.
//!
//! This works on what PowerShell's own parser found in the command (see
//! `inspect.rs`), not on its text. It is still a guard against mistakes and
//! surprises, not a wall: a command that runs can do whatever the friend's
//! own Windows account can.

use crate::inspect::{Named, Reading};

/// From harmless to grave; the gravest one found decides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    /// Only reports something.
    Looks,
    Changes,
    Installs,
    Registry,
    Autostart,
    Network,
    Deletes,
    Unreadable,
    Restarts,
    Boot,
    Security,
    Accounts,
    Sends,
    Secrets,
    Erases,
    #[serde(rename = "self")]
    Ours,
}

impl Effect {
    pub const fn reason(self) -> &'static str {
        match self {
            Self::Looks | Self::Changes => "It changes something on this PC.",
            Self::Installs => "It installs or removes software.",
            Self::Registry => "It changes the Windows registry.",
            Self::Autostart => "It makes something start by itself.",
            Self::Network => "It reaches another computer on the network.",
            Self::Deletes => "It deletes whole folders, and Deskside cannot undo that.",
            Self::Unreadable => "It runs code that Deskside cannot read.",
            Self::Restarts => "It can restart or turn off this PC.",
            Self::Boot => "It can remove backups or change how Windows starts.",
            Self::Security => "It changes security settings.",
            Self::Accounts => "It changes user accounts or sharing.",
            Self::Sends => "It can send files from this PC to somewhere else.",
            Self::Secrets => "It touches saved passwords or keys.",
            Self::Erases => "It can erase a disk.",
            Self::Ours => "It affects Deskside itself.",
        }
    }

    /// Asked about even when the friend lets Claude work.
    pub const fn is_serious(self) -> bool {
        !matches!(self, Self::Looks | Self::Changes | Self::Installs | Self::Registry)
    }

    /// One yes may cover the rest of the session.
    pub const fn can_last(self) -> bool {
        matches!(
            self,
            Self::Changes | Self::Installs | Self::Registry | Self::Autostart | Self::Network
        )
    }
}

pub fn of(reading: &Reading) -> Effect {
    let look = Look { reading };
    let commands = reading.commands.iter().map(|c| look.command(c));
    let calls = reading.calls.iter().map(|c| {
        let args: Vec<&str> = c.args.iter().map(|a| a.text.as_str()).collect();
        call(&c.target.to_lowercase(), c.member.as_deref(), &args)
    });
    let sets = reading.sets.iter().map(|target| set(target));
    let writes = reading.writes.iter().map(|_| Effect::Changes);
    // Turning a path into one of these opens or empties the file.
    let opens = ["streamwriter", "filestream", "binarywriter", "tcpclient", "webclient"];
    let casts = reading.types.iter().filter(|t| opens.iter().any(|o| t.ends_with(o)));
    let casts = casts.map(|_| Effect::Changes);
    if reading.strings.len() >= FULL {
        // The list ends there, and what is missing from it could be anything.
        return Effect::Unreadable;
    }
    let worst = commands
        .chain(calls)
        .chain(sets)
        .chain(writes)
        .chain(casts)
        .max()
        .unwrap_or(Effect::Looks);
    worst.max(look.strings(worst))
}

/// `inspect.ps1` reports at most this many strings.
const FULL: usize = 200;

struct Look<'a> {
    reading: &'a Reading,
}

fn one_of(name: &str, list: &[&str]) -> bool {
    list.contains(&name)
}

/// PowerShell accepts any beginning of a parameter's name.
fn has(command: &Named, whole: &str) -> bool {
    command.params.iter().any(|p| {
        let name = p.name.trim_end_matches(':');
        !name.is_empty() && whole.starts_with(name)
    })
}

fn value<'a>(command: &'a Named, whole: &str) -> Option<&'a str> {
    let found = command
        .params
        .iter()
        .find(|p| !p.name.is_empty() && whole.starts_with(p.name.trim_end_matches(':')));
    found.and_then(|p| p.value.as_deref())
}

fn is_registry(path: &str) -> bool {
    let path = path
        .trim_start_matches("registry::")
        .trim_start_matches("microsoft.powershell.core\\registry::");
    ["hklm", "hkcu", "hkcr", "hku", "hkcc", "hkey_"]
        .iter()
        .any(|root| path.starts_with(root))
}

fn is_unc(path: &str) -> bool {
    let bare: String = path
        .chars()
        .filter(|c| !matches!(c, '"' | '\''))
        .map(|c| if c == '/' { '\\' } else { c })
        .collect();
    // The long way to write the same.
    let bare = bare.to_lowercase().replace("\\\\?\\unc\\", "\\\\");
    bare.strip_prefix("\\\\")
        .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '$'))
}

/// Folders that exist to be emptied.
fn is_throwaway(path: &str) -> bool {
    let path = path.trim().trim_matches(['"', '\'']).to_lowercase().replace('/', "\\");
    if path.contains("..") {
        return false;
    }
    let begins = ["$env:temp", "$env:tmp", "%temp%", "%tmp%", "${env:temp}", "${env:tmp}"];
    let inside = [
        "\\temp\\",
        "\\tmp\\",
        "\\cache\\",
        "\\caches\\",
        "\\shadercache\\",
        "\\dxcache\\",
        "\\glcache\\",
        "\\d3dscache\\",
        "\\inetcache\\",
        "\\crashdumps\\",
        "\\softwaredistribution\\download\\",
        "\\spool\\printers\\",
        "\\code cache\\",
        "\\gpucache\\",
    ];
    let whole = format!("{}\\", path.trim_end_matches(['\\', '*']).trim_end_matches('\\'));
    begins.iter().any(|b| path.starts_with(b)) || inside.iter().any(|part| whole.contains(part))
}

impl Look<'_> {
    fn command(&self, c: &Named) -> Effect {
        let Some(name) = c.name.as_deref() else {
            return self.dynamic(c);
        };
        // Programs that are not PowerShell's own get options as plain words.
        let options = c.params.iter().map(|p| format!("-{}", p.name));
        let words: Vec<String> = c.args.iter().map(|a| a.text.to_lowercase()).chain(options).collect();
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        let what = self.known(name, c, &words);
        // A function that the command itself defines: its body was looked at
        // like everything else. It may not lend its name to something grave.
        let own = self.reading.functions.iter().any(|f| f == name) && c.raw.eq_ignore_ascii_case(name);
        if own && !what.is_serious() {
            return Effect::Looks;
        }
        // A table of options that comes from somewhere this cannot follow.
        let table = |t: &str| {
            t.strip_prefix('@')
                .is_some_and(|rest| rest.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
        };
        let unknown = c.args.iter().any(|a| !a.constant && table(&a.text));
        let what = if unknown { what.max(Effect::Unreadable) } else { what };
        // A program elsewhere may have the name of one that comes with Windows.
        let raw = c.raw.to_lowercase().replace('/', "\\");
        let windows = [
            ":\\windows\\",
            "$env:windir\\",
            "$env:systemroot\\",
            "%windir%\\",
            "%systemroot%\\",
        ];
        let elsewhere = raw.contains('\\') && !raw.ends_with(".ps1") && !windows.iter().any(|w| raw.contains(w));
        let asks = raw.contains("\\program files") && words.len() == 1 && ASKS.contains(&words[0]);
        let what = if elsewhere && !asks {
            what.max(Effect::Changes)
        } else {
            what
        };
        let far = ["computername", "cimsession", "session", "connectionuri", "vmname"];
        let remote = name.contains('-')
            && c.params
                .iter()
                .any(|p| p.name.len() > 2 && far.iter().any(|f| f.starts_with(&p.name)));
        let remote = remote && !one_of(name, &["foreach-object", "where-object", "select-object"]);
        if remote { what.max(Effect::Network) } else { what }
    }

    /// Something like `& $program`, where the name is not known.
    fn dynamic(&self, c: &Named) -> Effect {
        if c.raw.starts_with('{') {
            // A block that is written out here was looked at.
            return Effect::Looks;
        }
        // `& "C:\Program Files\x\x.exe"` has a name; this does not. When the
        // command says which program it means, that is good enough. A name that
        // is put together or looked up could be anything.
        let names_program = |text: &str| text.to_lowercase().trim_end_matches(['"', '\'']).ends_with(".exe");
        let direct = names_program(&c.raw);
        let variable = c.op == "&" && c.raw.starts_with('$') && !c.raw.contains('(');
        let known = direct || variable && self.reading.strings.iter().any(|s| names_program(s));
        // If a dangerous name is written anywhere, assume that it is meant.
        let words: Vec<&str> = c.args.iter().map(|a| a.text.as_str()).collect();
        let named = self.reading.strings.iter().filter_map(|text| {
            let text = text.trim().to_lowercase();
            (!text.contains([' ', '\\']))
                .then(|| self.known(&text, c, &words))
                .filter(|e| e.is_serious())
        });
        let worst = named.max().unwrap_or(Effect::Changes);
        if known { worst } else { worst.max(Effect::Unreadable) }
    }

    #[expect(clippy::too_many_lines, reason = "one long table")]
    fn known(&self, name: &str, c: &Named, words: &[&str]) -> Effect {
        let any = |list: &[&str]| words.iter().any(|w| list.contains(w));
        let begins = |list: &[&str]| words.iter().any(|w| list.iter().any(|l| w.starts_with(l)));
        let verb = |list: &[&str]| words.first().is_some_and(|w| list.contains(w));
        if name.contains('-') && has_whatif(c) {
            return Effect::Looks;
        }
        let guards = || words.iter().any(|w| PROTECTION.iter().any(|p| w.contains(p)));
        // `sc` is Set-Content in PowerShell, and a program everywhere else.
        let sc = [
            "query",
            "queryex",
            "qc",
            "qdescription",
            "qfailure",
            "sdshow",
            "start",
            "stop",
            "create",
            "config",
            "delete",
            "failure",
            "sdset",
        ];
        let name = if name == "set-content"
            && c.raw.eq_ignore_ascii_case("sc")
            && words.first().is_some_and(|w| sc.contains(w))
        {
            "sc"
        } else {
            name
        };
        match name {
            "set-alias" | "new-alias" | "import-alias" => {
                let meant = value(c, "value").or_else(|| c.args.get(1).filter(|a| a.constant).map(|a| a.text.as_str()));
                match meant.map(|m| self.known(&m.to_lowercase(), &Named::default(), &[])) {
                    Some(Effect::Looks) => Effect::Looks,
                    _ => Effect::Unreadable,
                }
            }
            "stop-service" | "taskkill" | "stop-process" | "sc" | "net" | "net1" | "set-service" if guards() => {
                Effect::Security
            }
            "stop-process" | "taskkill" if self.hits_deskside() => Effect::Ours,
            // These run whatever text they are given.
            "conhost" | "forfiles" | "pcalua" | "wt" | "runas" | "msbuild" | "installutil" | "scriptrunner"
                if !words.is_empty() =>
            {
                Effect::Unreadable
            }
            "update-typedata" | "update-formatdata" if !words.is_empty() => Effect::Unreadable,
            // A style sheet for the output can hold a program.
            "wmic"
                if words
                    .iter()
                    .any(|w| w.starts_with("/format:") && w[8..].contains([':', '\\', '/', '.'])) =>
            {
                Effect::Unreadable
            }
            "wmic" if begins(&["/node", "/output", "/append"]) => Effect::Network,
            "set-content" | "add-content" | "out-file" | "copy-item"
                if words.iter().any(|w| w.starts_with("\\\\.\\")) =>
            {
                Effect::Erases
            }
            "rundll32"
                if words.iter().any(|w| {
                    ["setsuspendstate", "exitwindows", "sysprep"]
                        .iter()
                        .any(|x| w.contains(x))
                }) =>
            {
                Effect::Restarts
            }
            "rundll32"
                if words
                    .iter()
                    .any(|w| ["javascript", "url.dll", "http"].iter().any(|x| w.contains(x))) =>
            {
                Effect::Unreadable
            }
            "icacls" | "cacls"
                if words
                    .iter()
                    .any(|w| ["everyone", "s-1-1-0"].iter().any(|x| w.contains(x))) =>
            {
                Effect::Security
            }
            "remove-ciminstance" | "remove-wmiobject" if self.mentions("shadowcopy") => Effect::Boot,
            "resolve-dnsname" => Effect::Looks,

            "restart-computer" | "stop-computer" | "logoff" => Effect::Restarts,
            "shutdown" if any(&["/a", "-a", "/?"]) => Effect::Looks,
            "shutdown" => Effect::Restarts,

            "format-volume" | "clear-disk" | "initialize-disk" | "remove-partition" | "resize-partition"
            | "new-partition" | "set-partition" | "diskpart" | "format" | "reset-physicaldisk"
            | "remove-virtualdisk" => Effect::Erases,
            "cipher" if begins(&["/w"]) => Effect::Erases,

            "remove-item" => self.removal(c, words),
            "rd" | "rmdir" | "del" | "erase" => self.removal(c, words),
            "robocopy" if any(&["/mir", "/purge", "/move", "/mov"]) => Effect::Deletes,
            "clear-recyclebin" => Effect::Deletes,

            "vssadmin" | "wbadmin" if begins(&["list", "get", "/?"]) => Effect::Looks,
            "bcdedit" if words.is_empty() || begins(&["/enum", "/?", "/v"]) => Effect::Looks,
            "reagentc" if begins(&["/info"]) => Effect::Looks,
            "vssadmin" | "wbadmin" | "bcdedit" | "reagentc" | "bcdboot" | "bootrec" | "disable-computerrestore" => {
                Effect::Boot
            }

            "set-mppreference" | "add-mppreference" | "remove-mppreference" => Effect::Security,
            "set-executionpolicy" if value(c, "scope").is_some_and(|s| s.eq_ignore_ascii_case("process")) => {
                Effect::Looks
            }
            "set-executionpolicy" | "setx.exe" if name == "set-executionpolicy" => Effect::Security,
            "netsh" if any(&["key=clear"]) => Effect::Secrets,
            "netsh" if any(&["show", "dump", "/?"]) || words.is_empty() => Effect::Looks,
            "netsh" if any(&["advfirewall", "firewall"]) => Effect::Security,
            "manage-bde" if begins(&["-status"]) => Effect::Looks,
            "manage-bde" | "secedit" | "disable-bitlocker" => Effect::Security,
            "auditpol" if begins(&["/get", "/list"]) => Effect::Looks,
            "auditpol" => Effect::Security,

            "net" | "net1" => match words.first().copied() {
                None | Some("statistics" | "config" | "help") => Effect::Looks,
                Some("user" | "localgroup" | "share" | "accounts" | "session" | "file") if words.len() < 3 => {
                    if any(&["/delete", "/add", "*"]) {
                        Effect::Accounts
                    } else {
                        Effect::Looks
                    }
                }
                Some("user" | "localgroup" | "group" | "share" | "accounts" | "session" | "file") => Effect::Accounts,
                Some("view") => Effect::Network,
                Some("use") if words.len() > 1 => Effect::Network,
                Some("use" | "start") if words.len() == 1 => Effect::Looks,
                _ => Effect::Changes,
            },
            "new-localuser"
            | "set-localuser"
            | "remove-localuser"
            | "enable-localuser"
            | "disable-localuser"
            | "rename-localuser"
            | "new-localgroup"
            | "remove-localgroup"
            | "add-localgroupmember"
            | "remove-localgroupmember"
            | "new-smbshare"
            | "remove-smbshare"
            | "set-smbshare"
            | "grant-smbshareaccess"
            | "enable-psremoting"
            | "winrm" => Effect::Accounts,

            "schtasks" if words.is_empty() || any(&["/query", "/?"]) => Effect::Looks,
            "schtasks" => Effect::Autostart,
            "sc" if verb(&[
                "query",
                "queryex",
                "qc",
                "qdescription",
                "qfailure",
                "sdshow",
                "getdisplayname",
            ]) =>
            {
                Effect::Looks
            }
            "sc" if verb(&["create", "config", "delete", "failure", "sdset"]) => Effect::Autostart,
            "set-service" if has(c, "startuptype") || has(c, "startmode") => Effect::Autostart,
            "register-scheduledtask"
            | "set-scheduledtask"
            | "unregister-scheduledtask"
            | "enable-scheduledtask"
            | "disable-scheduledtask"
            | "new-service"
            | "remove-service"
            | "register-scheduledjob" => Effect::Autostart,
            "new-scheduledtask"
            | "new-scheduledtaskaction"
            | "new-scheduledtasktrigger"
            | "new-scheduledtasksettingsset"
            | "new-scheduledtaskprincipal" => Effect::Looks,

            "winget" if verb(&["list", "search", "show", "source", "--version", "--info", "features"]) => Effect::Looks,
            "choco" | "scoop" if verb(&["list", "search", "info", "outdated", "--version", "status"]) => Effect::Looks,
            "winget"
            | "choco"
            | "scoop"
            | "msiexec"
            | "wusa"
            | "add-appxpackage"
            | "remove-appxpackage"
            | "add-appxprovisionedpackage"
            | "remove-appxprovisionedpackage"
            | "enable-windowsoptionalfeature"
            | "disable-windowsoptionalfeature"
            | "add-windowscapability"
            | "remove-windowscapability" => Effect::Installs,
            "dism" if any(&["/checkhealth", "/scanhealth", "/analyzecomponentstore"]) => Effect::Looks,
            "dism" if begins(&["/enable", "/disable", "/add", "/remove", "/apply", "/set"]) => Effect::Installs,
            "dism" if begins(&["/online", "/get", "/?", "/english"]) && !begins(&["/cleanup"]) => Effect::Looks,
            "pnputil" if begins(&["/enum", "/export", "/?"]) => Effect::Looks,
            "pnputil" => Effect::Installs,

            "reg" if verb(&["query", "compare", "/?"]) => Effect::Looks,
            "reg" if verb(&["export", "save"]) => Effect::Changes,
            "reg" | "regedit" => self.registry(words),
            "set-itemproperty"
            | "new-itemproperty"
            | "remove-itemproperty"
            | "rename-itemproperty"
            | "clear-itemproperty"
            | "copy-itemproperty"
            | "move-itemproperty" => self.registry(words),
            "new-item" | "set-item" | "copy-item" | "move-item" | "rename-item" | "clear-item"
                if words.iter().any(|w| is_registry(w)) =>
            {
                self.registry(words)
            }

            "invoke-expression" | "mshta" | "wscript" | "cscript" => Effect::Unreadable,
            "regsvr32" if begins(&["/i:http"]) => Effect::Unreadable,
            "certutil" if verb(&["-hashfile", "/hashfile", "-store", "-?"]) => Effect::Looks,
            "certutil" | "bitsadmin" => Effect::Unreadable,
            "add-type" if has(c, "assemblyname") && !has(c, "typedefinition") && !has(c, "memberdefinition") => {
                Effect::Looks
            }
            "add-type" => Effect::Unreadable,
            "powershell" | "pwsh" | "powershell_ise" => shell(c, words),
            // What it runs was looked at as a command of its own.
            "cmd" => Effect::Looks,

            "scp" | "sftp" | "ftp" | "tftp" | "rclone" | "pscp" | "psftp" | "send-mailmessage" => Effect::Sends,
            "curl" => curl(c, words),
            "invoke-webrequest" | "invoke-restmethod" => web(c).max(self.leak(c)),
            "start-bitstransfer" if value(c, "transfertype").is_some_and(|t| !t.eq_ignore_ascii_case("download")) => {
                Effect::Sends
            }

            "enter-pssession" | "new-pssession" | "psexec" | "mstsc" | "winrs" | "new-cimsession" => Effect::Network,
            "vaultcmd" | "cmdkey" => Effect::Secrets,

            "start-process" => self.program(c, words),
            "invoke-cimmethod" | "invoke-wmimethod" => {
                let method = value(c, "methodname")
                    .or_else(|| value(c, "name"))
                    .unwrap_or("")
                    .to_lowercase();
                if one_of(
                    &method,
                    &["win32shutdown", "win32shutdowntracker", "reboot", "shutdown"],
                ) {
                    Effect::Restarts
                } else if method == "uninstall" || method == "install" {
                    Effect::Installs
                } else if method == "create" && words.iter().any(|w| w.contains("win32_process")) {
                    Effect::Unreadable
                } else {
                    Effect::Changes
                }
            }
            _ => others(name, c, words),
        }
    }

    fn removal(&self, c: &Named, words: &[&str]) -> Effect {
        let moved_there = self.reading.commands.iter().any(|c| {
            let goes = matches!(c.name.as_deref(), Some("set-location" | "push-location"));
            goes && c.args.iter().any(|a| is_registry(&a.text.to_lowercase()))
        });
        if moved_there || words.iter().any(|w| is_registry(w)) {
            return self.registry(words);
        }
        let from_env = |a: &crate::inspect::Argument| {
            let text = a.text.trim_start_matches('"').to_lowercase();
            text.starts_with("$env:") && !text[5..].contains('$')
        };
        let deep = has(c, "recurse") || words.iter().any(|w| matches!(*w, "/s" | "/q" | "-r" | "-rf" | "-fr"));
        let many = words.iter().any(|w| w.contains('*'))
            || c.args.is_empty()
            || c.args.iter().any(|a| !a.constant && !from_env(a));
        if !deep && !many {
            return Effect::Changes;
        }
        // Emptying folders that are meant for it is ordinary housekeeping.
        // What is only known while the command runs is judged by every place
        // that the command mentions.
        let places: Vec<&str> = {
            let plain = |a: &&crate::inspect::Argument| a.constant || from_env(a);
            let own: Vec<&str> = c
                .args
                .iter()
                .filter(plain)
                .map(|a| a.text.as_str())
                .filter(|t| is_place(t))
                .collect();
            if own.is_empty() || c.args.iter().any(|a| !plain(&a)) {
                let everywhere = self
                    .reading
                    .commands
                    .iter()
                    .flat_map(|c| &c.args)
                    .map(|a| a.text.as_str());
                everywhere
                    .chain(self.reading.strings.iter().map(String::as_str))
                    .filter(|t| is_place(t))
                    .collect()
            } else {
                own
            }
        };
        if !places.is_empty() && places.iter().all(|p| is_throwaway(p)) {
            Effect::Changes
        } else if deep || many {
            Effect::Deletes
        } else {
            Effect::Changes
        }
    }

    fn registry(&self, words: &[&str]) -> Effect {
        let everything: Vec<String> = self.reading.strings.iter().map(|s| s.to_lowercase()).collect();
        let mentions =
            |part: &str| words.iter().any(|w| w.contains(part)) || everything.iter().any(|s| s.contains(part));
        if [
            "windows defender",
            "enablelua",
            "disableantispyware",
            "smartscreen",
            "policies\\system",
            "firewallpolicy",
        ]
        .iter()
        .any(|p| mentions(p))
        {
            return Effect::Security;
        }
        let starts = [
            "currentversion\\run",
            "winlogon",
            "image file execution options",
            "currentcontrolset\\services",
        ];
        if starts.iter().any(|p| mentions(p)) {
            Effect::Autostart
        } else {
            Effect::Registry
        }
    }

    /// `Start-Process` starts another program: that one counts.
    fn program(&self, c: &Named, words: &[&str]) -> Effect {
        let path = value(c, "filepath").or_else(|| c.args.first().map(|a| a.text.trim_matches('"')));
        let Some(path) = path else { return Effect::Changes };
        let programs = self.reading.strings.iter().any(|s| s.to_lowercase().ends_with(".exe"));
        if path.starts_with('$') && !path.contains(['\\', '/', '.']) && !programs {
            // Nothing says what it starts.
            return Effect::Unreadable;
        }
        let lower = path.to_lowercase();
        let file = lower.rsplit(['\\', '/']).next().unwrap_or(&lower);
        if file.ends_with(".msi") || file.ends_with(".msix") || is_installer(file) {
            return Effect::Installs;
        }
        if ["http://", "https://", "ms-settings:"]
            .iter()
            .any(|s| lower.starts_with(s))
        {
            return Effect::Changes;
        }
        let name = file.trim_end_matches(".exe").to_owned();
        let list = value(c, "argumentlist").unwrap_or("").to_lowercase();
        let mut args: Vec<&str> = list.split_whitespace().collect();
        args.extend(words.iter().skip(1));
        if name == "start-process" {
            return Effect::Changes;
        }
        let inner = Named {
            name: Some(name.clone()),
            raw: path.to_owned(),
            op: String::new(),
            params: Vec::new(),
            args: args
                .iter()
                .map(|a| crate::inspect::Argument {
                    text: (*a).to_owned(),
                    constant: true,
                })
                .collect(),
        };
        self.known(&name, &inner, &args).max(Effect::Changes)
    }

    fn mentions(&self, part: &str) -> bool {
        let args = self.reading.commands.iter().flat_map(|c| &c.args).map(|a| &a.text);
        self.reading
            .strings
            .iter()
            .chain(args)
            .any(|s| s.to_lowercase().contains(part))
    }

    /// Processes may be chosen with a pattern that includes ours.
    fn hits_deskside(&self) -> bool {
        let chosen = self.reading.commands.iter().filter(|c| {
            matches!(
                c.name.as_deref(),
                Some("get-process" | "stop-process" | "taskkill" | "where-object")
            )
        });
        let texts = chosen.flat_map(|c| &c.args).map(|a| a.text.to_lowercase());
        texts.into_iter().any(|text| {
            let start = text.split('*').next().unwrap_or("");
            text.contains('*') && "deskside".starts_with(start) || text.contains("deskside")
        })
    }

    /// Something that was read here and is put into a web address.
    fn leak(&self, c: &Named) -> Effect {
        let built = c.args.iter().any(|a| !a.constant && a.text.contains('$'));
        let reads = self
            .reading
            .commands
            .iter()
            .any(|c| matches!(c.name.as_deref(), Some("get-content" | "get-clipboard")));
        let reads = reads
            || self
                .reading
                .calls
                .iter()
                .any(|c| c.member.as_deref().is_some_and(|m| m.starts_with("readall")));
        if built && reads { Effect::Sends } else { Effect::Looks }
    }

    /// Words that give something away wherever they stand.
    fn strings(&self, so_far: Effect) -> Effect {
        let args = self
            .reading
            .commands
            .iter()
            .flat_map(|c| &c.args)
            .map(|a| a.text.as_str());
        let calls = self.reading.calls.iter().flat_map(|c| &c.args).map(|a| a.text.as_str());
        let texts = self.reading.strings.iter().map(String::as_str).chain(args).chain(calls);
        let mut worst = Effect::Looks;
        for text in texts {
            let text = text.to_lowercase().replace('/', "\\");
            if SECRETS.iter().any(|s| text.contains(s)) {
                worst = worst.max(Effect::Secrets);
            }
            if is_unc(&text) {
                worst = worst.max(Effect::Network);
            }
            if so_far > Effect::Looks {
                let asked = matches!(text.as_str(), "startup" | "commonstartup") || text.starts_with("$profile");
                if asked || text.contains("programs\\startup") || text.contains("shell:startup") {
                    worst = worst.max(Effect::Autostart);
                }
                if text.contains("deskside") {
                    worst = worst.max(Effect::Ours);
                }
            }
        }
        worst
    }
}

const PROTECTION: [&str; 7] = [
    "windefend",
    "wscsvc",
    "mpssvc",
    "securityhealth",
    "msmpeng",
    "wdnissvc",
    "sense",
];

const SECRETS: [&str; 17] = [
    "\\.ssh",
    "login data",
    "local state",
    "logins.json",
    "key4.db",
    "protecteddata",
    "\\microsoft\\credentials",
    "\\microsoft\\protect",
    "\\microsoft\\vault",
    "launcher_accounts",
    "launcher_msa_credentials",
    "wallet.dat",
    "local storage\\leveldb",
    "network\\cookies",
    "cookies.sqlite",
    "id_rsa",
    "id_ed25519",
];

fn is_place(text: &str) -> bool {
    let text = text.trim_matches(['"', '\'']);
    let drive = text.as_bytes().get(1) == Some(&b':') && text.len() > 2;
    drive || text.starts_with(['$', '%', '\\', '.', '~']) && text.contains(['\\', '/', ':'])
}

fn is_installer(file: &str) -> bool {
    let program = [".exe", ".bat", ".cmd"].iter().any(|e| file.ends_with(e));
    program && ["setup", "install", "update", "patch"].iter().any(|w| file.contains(w))
}

fn has_whatif(c: &Named) -> bool {
    c.params
        .iter()
        .any(|p| p.name.len() >= 2 && "whatif".starts_with(&p.name) || p.name == "wi")
}

fn shell(c: &Named, words: &[&str]) -> Effect {
    let encoded = c
        .params
        .iter()
        .any(|p| p.name.starts_with('e') && !"executionpolicy".starts_with(&p.name) || p.name == "e" || p.name == "ec");
    let encoded = encoded
        || words
            .iter()
            .any(|w| w.starts_with("-e") && !"-executionpolicy".starts_with(w) || *w == "-e");
    let file = c
        .params
        .iter()
        .any(|p| !p.name.is_empty() && "file".starts_with(&p.name))
        || words.iter().any(|w| *w == "-file" || *w == "-f");
    if encoded {
        Effect::Unreadable
    } else if file {
        Effect::Changes
    } else if words.is_empty() || words.iter().any(|w| matches!(*w, "-version" | "-?" | "/?" | "-help")) {
        Effect::Looks
    } else if c.args.iter().all(|a| a.constant) {
        // The command inside was looked at by itself.
        Effect::Looks
    } else {
        Effect::Unreadable
    }
}

fn curl(c: &Named, words: &[&str]) -> Effect {
    let long = ["--data", "--upload-file", "--form", "--json"];
    let sends = words.iter().any(|w| long.iter().any(|o| w.starts_with(o)))
        // -T and -d send; -F does when a field follows it, and -f does not.
        || c.params.iter().any(|p| match p.name.as_str() {
            "t" | "d" => p.value.is_some() || !p.constant,
            "f" => p.value.as_deref().is_some_and(|v| v.contains('=')),
            _ => false,
        });
    let method = c
        .params
        .iter()
        .find(|p| p.name == "x")
        .and_then(|p| p.value.as_deref())
        .map(str::to_lowercase);
    let method = method.or_else(|| words.windows(2).find(|w| w[0] == "--request").map(|w| w[1].to_owned()));
    if sends || method.is_some_and(|m| m != "get" && m != "head") {
        Effect::Sends
    } else if words.iter().any(|w| matches!(*w, "-o" | "--output" | "--remote-name")) {
        Effect::Changes
    } else {
        Effect::Looks
    }
}

fn web(c: &Named) -> Effect {
    let method = c
        .params
        .iter()
        .find(|p| p.name.len() >= 3 && "method".starts_with(&p.name) || p.name == "custommethod");
    let sending = method.is_some_and(|p| {
        let way = p.value.as_deref().unwrap_or("").to_lowercase();
        !p.constant || !matches!(way.as_str(), "get" | "head" | "options" | "default")
    });
    if sending || has(c, "body") || has(c, "infile") || has(c, "form") {
        Effect::Sends
    } else if has(c, "outfile") {
        Effect::Changes
    } else {
        Effect::Looks
    }
}

/// Asking a program about itself.
const ASKS: &[&str] = &[
    "--version",
    "-version",
    "-v",
    "/?",
    "-?",
    "--help",
    "-h",
    "version",
    "help",
];

/// Reports, by the first part of the name or by the whole of it.
fn others(name: &str, c: &Named, words: &[&str]) -> Effect {
    const LOOKS: &[&str] = &[
        "select-object",
        "where-object",
        "sort-object",
        "measure-object",
        "group-object",
        "foreach-object",
        "format-table",
        "format-list",
        "format-wide",
        "format-custom",
        "format-hex",
        "out-string",
        "out-host",
        "out-null",
        "out-default",
        "write-output",
        "write-host",
        "write-warning",
        "write-verbose",
        "write-error",
        "write-information",
        "write-progress",
        "write-debug",
        "convertto-json",
        "convertto-csv",
        "convertto-html",
        "convertto-xml",
        "convertfrom-json",
        "convertfrom-csv",
        "convertfrom-stringdata",
        "compare-object",
        "join-path",
        "split-path",
        "resolve-path",
        "convert-path",
        "select-string",
        "select-xml",
        "start-sleep",
        "import-csv",
        "import-clixml",
        "set-location",
        "push-location",
        "pop-location",
        "new-timespan",
        "set-strictmode",
        "measure-command",
        "show-command",
        "find-package",
        "find-module",
        "wait-process",
        "wait-job",
        "receive-job",
        "new-guid",
        "clear-host",
        "netstat",
        "ping",
        "tracert",
        "pathping",
        "nslookup",
        "getmac",
        "driverquery",
        "where",
        "quser",
        "query",
        "gpresult",
        "findstr",
        "find",
        "more",
        "tree",
        "sort",
        "ver",
        "vol",
        "hostname",
        "exit",
        "arp",
    ];
    const ACTS: &[&str] = &["get-credential", "get-clipboard"];
    let any = |list: &[&str]| words.iter().any(|w| list.contains(w));
    let only = |list: &[&str]| words.iter().all(|w| list.contains(w));
    if name.contains(['.', '\\', '/']) {
        // A file that happens to be called something like Get-Report.bat.
        let installs = name.ends_with(".msi") || is_installer(name);
        return if installs { Effect::Installs } else { Effect::Changes };
    }
    if name.starts_with("get-") {
        // Some modules have a Get-… that also installs or downloads.
        let does = ["install", "download", "acceptall", "autoreboot", "remove", "delete"];
        let acts = c
            .params
            .iter()
            .any(|p| p.name.len() > 3 && does.iter().any(|d| d.starts_with(&p.name)));
        if words
            .iter()
            .any(|w| matches!(*w, "env:" | "env:\\" | "env:*" | "env:\\*"))
        {
            return Effect::Secrets;
        }
        return if acts || ACTS.contains(&name) {
            Effect::Changes
        } else {
            Effect::Looks
        };
    }
    if name.starts_with("test-") || name.starts_with("debug-") && name == "debug-process" {
        return Effect::Looks;
    }
    if name.starts_with("install-")
        || name.starts_with("uninstall-")
        || name.starts_with("update-") && name != "update-help"
    {
        return if matches!(name, "update-typedata" | "update-formatdata") {
            Effect::Looks
        } else {
            Effect::Installs
        };
    }
    if name.contains("netfirewall") && !name.starts_with("show-") {
        return Effect::Security;
    }
    if name.ends_with(".msi") || is_installer(&c.raw.to_lowercase()) {
        return Effect::Installs;
    }
    if name == "foreach-object" {
        // `ForEach-Object MethodName` calls a method on everything.
        if c.args
            .iter()
            .any(|a| !a.constant && a.text.starts_with(['$', '(', '"']))
        {
            // The method, or the block, is only known while the command runs.
            return Effect::Unreadable;
        }
        let names = c.args.iter().filter(|a| a.constant).map(|a| a.text.as_str());
        let effects = names
            .chain(value(c, "membername"))
            .map(|m| match m.to_lowercase().as_str() {
                m if m.contains(['*', '?', '[']) => Effect::Unreadable,
                "delete" if c.args.len() > 1 => Effect::Deletes,
                "replace" | "close" => Effect::Changes,
                m if QUIET.contains(&m) => Effect::Looks,
                // A property looks the same, so only known names of methods count.
                "kill" | "delete" | "stop" | "start" | "dispose" | "moveto" | "copyto" | "create" | "invoke"
                | "put" | "terminate" | "uninstall" | "disable" | "enable" | "encrypt" | "decrypt" | "pause"
                | "continue" | "refresh" => Effect::Changes,
                _ => Effect::Looks,
            });
        return effects.max().unwrap_or(Effect::Looks);
    }
    let writes = match name {
        "sort" => words.iter().any(|w| w.starts_with("/o")),
        "arp" => any(&["-d", "-s", "/d", "/s"]),
        _ => false,
    };
    if LOOKS.contains(&name) && !writes {
        return Effect::Looks;
    }
    if name == "new-object" {
        let kind = value(c, "typename")
            .map(str::to_lowercase)
            .or_else(|| words.first().map(|w| (*w).to_owned()))
            .unwrap_or_default();
        let kind = kind.trim_start_matches("system.");
        let plain = [
            "psobject",
            "pscustomobject",
            "collections.",
            "text.",
            "io.fileinfo",
            "io.directoryinfo",
            "version",
            "timespan",
            "random",
            "datetime",
            "management.automation.psobject",
            "drawing.",
            "security.principal.",
            "io.streamreader",
        ];
        // These answer questions; what else they can do is asked by its method.
        let com = value(c, "comobject").map(str::to_lowercase);
        if com.is_some_and(|c| {
            matches!(
                c.as_str(),
                "shell.application"
                    | "microsoft.update.session"
                    | "scripting.filesystemobject"
                    | "wscript.shell"
                    | "schedule.service"
            )
        }) {
            return Effect::Looks;
        }
        return if !has(c, "comobject") && plain.iter().any(|p| kind.starts_with(p)) {
            Effect::Looks
        } else {
            Effect::Changes
        };
    }
    if matches!(name, "tee-object") && has(c, "variable")
        || matches!(
            name,
            "set-variable" | "new-variable" | "remove-variable" | "clear-variable"
        )
    {
        let hidden = words.iter().any(|w| w.contains("psdefaultparametervalues"));
        return if hidden { Effect::Unreadable } else { Effect::Looks };
    }
    if matches!(name, "invoke-command" | "start-job" | "start-threadjob") {
        // A block that is written out was looked at; anything else was not.
        return if has(c, "filepath") {
            Effect::Unreadable
        } else {
            Effect::Changes
        };
    }
    match name {
        "ipconfig" if only(&["/all", "/displaydns", "/?"]) => Effect::Looks,
        "tasklist" | "systeminfo" if !any(&["/s", "-s"]) => Effect::Looks,
        "whoami" => Effect::Looks,
        "nvidia-smi"
            if words.iter().all(|w| {
                let asks = ["-q", "-l", "-i", "-d", "-x", "--display", "--id", "--help", "-h"].contains(w);
                !w.starts_with('-') || asks || w.starts_with("--query") || w.starts_with("--format")
            }) =>
        {
            Effect::Looks
        }
        "powercfg"
            if words.first().is_some_and(|w| {
                let w = w.trim_start_matches(['/', '-']);
                [
                    "l",
                    "list",
                    "q",
                    "query",
                    "getactivescheme",
                    "a",
                    "availablesleepstates",
                    "requests",
                    "lastwake",
                    "waketimers",
                    "devicequery",
                    "aliases",
                    "?",
                ]
                .contains(&w)
            }) =>
        {
            Effect::Looks
        }
        "wmic" if any(&["get", "list"]) && !any(&["call", "create", "delete", "set"]) => Effect::Looks,
        "fsutil"
            if any(&[
                "query",
                "queryttl",
                "volumeinfo",
                "diskfree",
                "fsinfo",
                "ntfsinfo",
                "drives",
                "drivetype",
            ]) =>
        {
            Effect::Looks
        }
        "chkdsk"
            if !words
                .iter()
                .any(|w| matches!(*w, "/f" | "/r" | "/x" | "/b" | "/spotfix" | "/offlinescanandfix")) =>
        {
            Effect::Looks
        }
        "sfc" if any(&["/verifyonly", "/?"]) => Effect::Looks,
        "git"
            if words
                .first()
                .is_some_and(|w| ["status", "log", "diff", "show", "--version", "remote", "rev-parse"].contains(w)) =>
        {
            Effect::Looks
        }
        "tzutil" if any(&["/g", "/l"]) => Effect::Looks,
        "w32tm" if any(&["/query", "/stripchart", "/monitor"]) => Effect::Looks,
        "verifier" if any(&["/query", "/querysettings"]) => Effect::Looks,
        // Asking any program for its version or help.
        _ if !name.contains('-') && words.len() == 1 && ASKS.contains(&words[0]) => Effect::Looks,
        _ => Effect::Changes,
    }
}

/// Methods that only work something out.
const QUIET: &[&str] = &[
    "toxml",
    "namespace",
    "items",
    "getdetailsof",
    "parsename",
    "getfolder",
    "getfile",
    "createupdatesearcher",
    "search",
    "queryhistory",
    "gettotalhistorycount",
    "connect",
    "gettasks",
    "dispose",
    "close",
    "tostring",
    "split",
    "trim",
    "trimstart",
    "trimend",
    "replace",
    "substring",
    "startswith",
    "endswith",
    "contains",
    "tolower",
    "toupper",
    "tolowerinvariant",
    "toupperinvariant",
    "indexof",
    "lastindexof",
    "padleft",
    "padright",
    "format",
    "join",
    "add",
    "addrange",
    "insert",
    "adddays",
    "addhours",
    "addminutes",
    "addseconds",
    "addmonths",
    "addyears",
    "addmilliseconds",
    "subtract",
    "gettype",
    "equals",
    "compareto",
    "tochararray",
    "containskey",
    "containsvalue",
    "getenumerator",
    "toarray",
    "where",
    "foreach",
    "round",
    "floor",
    "ceiling",
    "max",
    "min",
    "abs",
    "pow",
    "sqrt",
    "truncate",
    "parse",
    "tryparse",
    "parseexact",
    "isnullorempty",
    "isnullorwhitespace",
    "match",
    "matches",
    "ismatch",
    "escape",
    "getfolderpath",
    "getenvironmentvariable",
    "getenvironmentvariables",
    "getextension",
    "getfilename",
    "getfilenamewithoutextension",
    "getdirectoryname",
    "combine",
    "getfullpath",
    "exists",
    "getaccesscontrol",
    "getowner",
    "getdrives",
    "getfiles",
    "getdirectories",
    "enumeratefiles",
    "enumeratedirectories",
    "getlastwritetime",
    "getcurrent",
    "isinrole",
    "frombase64string",
    "tobase64string",
    "getbytes",
    "getstring",
    "toint32",
    "toint64",
    "todouble",
    "todatetime",
    "toboolean",
    "new",
    "getvalue",
    "getvaluenames",
    "getsubkeynames",
    "opensubkey",
    "openbasekey",
    "getprocesses",
    "getprocessbyid",
    "getprocessesbyname",
    "getname",
    "getnames",
    "getvalues",
    "append",
    "appendline",
    "appendformat",
    "readline",
    "readtoend",
    "readalltext",
    "readalllines",
    "openread",
    "getentry",
    "opentext",
    "gettempath",
    "gettemppath",
    "fromseconds",
    "fromminutes",
    "fromhours",
    "fromdays",
    "frommilliseconds",
    "getitem",
    "item",
    "tolocaltime",
    "touniversaltime",
    "toshortdatestring",
    "toshorttimestring",
    "tolongdatestring",
    "isdefined",
    "concat",
    "compare",
    "sort",
    "reverse",
    "tolist",
    "getlength",
    "clone",
    "isloopback",
    "gethostname",
    "gethostaddresses",
    "count",
    "sum",
    "average",
    "last",
    "first",
    "gethashcode",
    "normalize",
    "todatetimeoffset",
    "fromfiletime",
    "fromfiletimeutc",
    "tofiletime",
    "empty",
    "range",
];

fn call(target: &str, member: Option<&str>, args: &[&str]) -> Effect {
    // A method whose name is only known while the command runs.
    let Some(member) = member else {
        return Effect::Unreadable;
    };
    let on = |part: &str| target.contains(part);
    let member = member.to_lowercase();
    match member.as_str() {
        "win32shutdown" | "reboot" => Effect::Restarts,
        "create" if on("scriptblock") => Effect::Unreadable,
        "uploadfile" | "uploadstring" | "uploaddata" | "uploadvalues" | "uploadfileasync" | "postasync"
        | "putasync" => Effect::Sends,
        "protect" | "unprotect" if on("protecteddata") => Effect::Secrets,
        "load" | "loadfile" | "loadfrom" | "loadwithpartialname" if on("assembly") => {
            // Windows' own assemblies by name are fine; bytes and files are not.
            if member == "loadwithpartialname"
                || args
                    .iter()
                    .all(|a| a.starts_with("system.") || a.starts_with("System."))
                    && !args.is_empty()
            {
                Effect::Looks
            } else {
                Effect::Unreadable
            }
        }
        "setvalue" if args.iter().any(|a| a.to_lowercase().contains("currentversion\\run")) => Effect::Autostart,
        "setvalue" | "deletevalue" | "deletesubkey" | "deletesubkeytree" | "createsubkey" => Effect::Registry,
        "deletefolder" => Effect::Deletes,
        "delete" if !args.is_empty() && !on("file") => Effect::Deletes,
        "setpassword" | "changepassword" | "setinfo" => Effect::Accounts,
        "run" | "exec" | "shellexecute" => Effect::Unreadable,
        "invokescript" | "expandstring" | "invokecommand" | "addscript" => Effect::Unreadable,
        "new" => new_object(target),
        "addcommand" => Effect::Unreadable,
        "replace" if on("io.") || on("file") => Effect::Changes,
        "exists" | "getfiles" | "getdirectories" | "readalltext" | "readalllines" => Effect::Looks,
        m if QUIET.contains(&m) => Effect::Looks,
        _ => Effect::Changes,
    }
}

/// What making an object of this type can do by itself. Some types open or
/// empty a file, or a connection.
fn new_object(kind: &str) -> Effect {
    const PLAIN: &[&str] = &[
        "collections.",
        "generic.",
        "list[",
        "dictionary[",
        "hashset[",
        "arraylist",
        "text.",
        "stringbuilder",
        "regex",
        "utf8encoding",
        "psobject",
        "pscustomobject",
        "object",
        "string",
        "char",
        "int",
        "long",
        "double",
        "decimal",
        "byte",
        "bool",
        "version",
        "uri",
        "guid",
        "timespan",
        "random",
        "datetime",
        "management.automation.ps",
        "io.fileinfo",
        "io.directoryinfo",
        "fileinfo",
        "directoryinfo",
        "io.memorystream",
        "io.stringreader",
        "io.driveinfo",
        "driveinfo",
        "drawing.point",
        "drawing.size",
        "drawing.rectangle",
        "drawing.color",
        "security.principal.",
        "diagnostics.stopwatch",
        "globalization.",
        "net.ipaddress",
        "ipaddress",
        "xml.",
        "io.streamreader",
        "streamreader",
    ];
    let kind = kind.trim_start_matches("system.");
    if PLAIN.iter().any(|p| kind.starts_with(p)) {
        Effect::Looks
    } else {
        Effect::Changes
    }
}

/// An assignment to something other than a plain variable.
fn set(target: &str) -> Effect {
    let lower = target.to_lowercase();
    // Where programs and modules are found.
    let places = [
        "$env:path",
        "$env:pathext",
        "$env:psmodulepath",
        "$env:comspec",
        "$env:windir",
        "$env:systemroot",
    ];
    if places.contains(&lower.as_str()) {
        return Effect::Changes;
    }
    if lower.contains("psdefaultparametervalues") || lower.starts_with("$function:") || lower.starts_with("$alias:") {
        return Effect::Unreadable;
    }
    // Environment variables of this one command, entries of its own tables.
    if lower.starts_with("$env:") || lower.contains('[') && lower.ends_with(']') && !lower.contains(['(', ':']) {
        return Effect::Looks;
    }
    if lower.starts_with("$errorview")
        || lower.starts_with("[console]::")
        || lower.starts_with("[net.servicepointmanager]::")
        || lower.starts_with("$host.")
    {
        return Effect::Looks;
    }
    Effect::Changes
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[derive(serde::Deserialize)]
    struct Case {
        command: String,
        effect: Effect,
        why: String,
    }

    /// Real commands for real tasks, and tricks that try to look harmless.
    #[test]
    fn commands_are_judged_by_what_they_do() {
        let cases: Vec<Case> = {
            let list = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/inspect_cases.json");
            serde_json::from_slice(&std::fs::read(list).unwrap()).unwrap()
        };
        assert!(cases.len() > 150);
        let mut wrong = Vec::new();
        let mut needless = 0;
        for case in &cases {
            let effect =
                crate::inspect::read(&case.command, std::path::Path::new(".")).map_or(Effect::Unreadable, |r| of(&r));
            // More careful than needed is a nuisance, less careful is a hole.
            // Which of two serious reasons is named does not matter.
            let hole = effect < case.effect && !(effect.is_serious() && case.effect.is_serious())
                || case.effect > Effect::Looks && effect == Effect::Looks;
            let nuisance = case.effect == Effect::Looks && effect != Effect::Looks
                || !case.effect.is_serious() && effect.is_serious();
            needless += usize::from(nuisance);
            if hole || nuisance {
                let kind = if hole { "HOLE" } else { "nuisance" };
                wrong.push(format!(
                    "{kind}: {effect:?}, should be {:?}: {}  ({})",
                    case.effect, case.command, case.why
                ));
            }
        }
        println!("{} commands, {needless} needless questions", cases.len());
        assert!(
            wrong.is_empty(),
            "{} of {}:\n{}",
            wrong.len(),
            cases.len(),
            wrong.join("\n")
        );
    }

    /// What an attacker found, beyond what the reader itself reports.
    #[test]
    fn harmless_looking_words_do_not_help() {
        #[derive(serde::Deserialize)]
        struct Trick {
            command: String,
            least: Effect,
        }
        let judge = |command: &str| {
            crate::inspect::read(command, std::path::Path::new(".")).map_or(Effect::Unreadable, |r| of(&r))
        };
        let list = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/inspect_tricks.json");
        let tricks: Vec<Trick> = serde_json::from_slice(&std::fs::read(list).unwrap()).unwrap();
        let mut wrong = Vec::new();
        for Trick { command, least } in tricks {
            let effect = judge(&command);
            let fine = if least == Effect::Looks {
                effect == Effect::Looks
            } else {
                effect >= least || effect.is_serious() && least.is_serious()
            };
            if !fine {
                wrong.push(format!("TRICK {command}: {effect:?}, should be {least:?}"));
            }
        }
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    }

    #[test]
    fn throwaway_folders_are_recognised() {
        for path in [
            "$env:TEMP\\*",
            r"C:\Windows\Temp\*",
            r"C:\Users\a\AppData\Local\Temp",
            r"D:\x\ShaderCache\*",
        ] {
            assert!(is_throwaway(path), "{path}");
        }
        for path in [
            r"C:\Users\a\Documents",
            r"$env:TEMP\..\..\Documents",
            r"C:\Template\x",
            "$env:USERPROFILE",
        ] {
            assert!(!is_throwaway(path), "{path}");
        }
    }
}
