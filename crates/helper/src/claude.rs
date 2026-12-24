//! Starts Claude Code so that the session can touch the friend's PC and
//! nothing on the helper's.
//!
//! Turning tools off is not enough by itself: a plain start would still load
//! the helper's instructions, memory, hooks, plugins, connected accounts and
//! permission mode. Something misleading on the friend's PC could then reach
//! all of that. These settings keep every one of them out, while the helper's
//! normal Claude sign-in keeps working.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use deskside_core::clean;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt as _, BufReader};
use tokio::process::Command;
use tokio::time::timeout;

pub struct Launch<'a> {
    pub claude: &'a Path,
    /// A folder of our own, always the same one, so that Claude Code asks only
    /// once whether to trust it.
    pub folder: &'a Path,
    /// Where the tool server is reached.
    pub bridge: &'a str,
    pub model: Option<&'a str>,
    pub web_search: bool,
    pub task: Option<&'a str>,
    /// Print the answer and exit instead of opening a conversation.
    pub once: bool,
    pub system_prompt: &'a str,
}

/// Settings that must not leak in from the shell this was started from.
/// Sign-in and provider choices stay.
const KEEP: [&str; 7] = [
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
    "CLAUDE_CODE_GIT_BASH_PATH",
    "CLAUDE_CODE_CLIENT_CERT",
    "CLAUDE_CODE_CLIENT_KEY",
];

pub fn command(launch: &Launch<'_>) -> std::io::Result<Command> {
    let server = serde_json::json!({ "mcpServers": { "deskside": {
        "type": "stdio",
        "command": std::env::current_exe()?,
        "args": ["bridge"],
        // The friend may take a while to answer; progress messages keep the
        // call alive in the meantime.
        "timeout": 3_900_000,
        "alwaysLoad": true,
    } } });
    build(launch, &server)
}

fn build(launch: &Launch<'_>, servers: &Value) -> std::io::Result<Command> {
    // Several sessions may run at once, so each writes its own two files.
    let own = launch.folder.join(format!("session-{}", std::process::id()));
    let work = launch.folder.join("empty");
    std::fs::create_dir_all(&own)?;
    std::fs::create_dir_all(&work)?;
    let config = own.join("tools.json");
    let prompt = own.join("briefing.md");
    std::fs::write(&config, servers.to_string())?;
    std::fs::write(&prompt, launch.system_prompt)?;

    let mut command = Command::new(launch.claude);
    command.current_dir(&work);
    for (name, _) in std::env::vars_os() {
        let text = name.to_string_lossy().to_uppercase();
        if (text.starts_with("CLAUDE_CODE_") || text == "CLAUDECODE" || text == "CLAUDE_EFFORT")
            && !KEEP.contains(&text.as_str())
        {
            command.env_remove(&name);
        }
    }
    command.args(arguments(launch, &config, &prompt));
    command
        .env("DESKSIDE_BRIDGE", launch.bridge)
        .env("ENABLE_CLAUDEAI_MCP_SERVERS", "false")
        .env("CLAUDE_CODE_DISABLE_ARTIFACT", "1")
        .env("CLAUDE_CODE_DISABLE_CLAUDE_MDS", "1")
        .env("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1")
        // What Claude saw on the friend's PC is not kept on this one.
        .env("CLAUDE_CODE_SKIP_PROMPT_HISTORY", "1")
        .env("CLAUDE_CODE_MCP_AUTO_BACKGROUND_MS", "0");
    Ok(command)
}

fn arguments(launch: &Launch<'_>, config: &Path, prompt: &Path) -> Vec<OsString> {
    let mut all: Vec<OsString> = Vec::new();
    let mut add = |items: &[&str]| all.extend(items.iter().map(OsString::from));
    // Several options take a list, so the task goes before all of them.
    if launch.once {
        add(&["-p"]);
    }
    if let Some(task) = launch.task {
        add(&[task]);
    }
    add(&[
        "--restricted",
        "--strict-mcp-config",
        "--disable-slash-commands",
        "--no-chrome",
    ]);
    add(&["--permission-mode", "manual"]);
    add(&["--tools", if launch.web_search { "WebSearch" } else { "" }]);
    // Web searches are not listed, so each one asks: a query could carry
    // private text away.
    add(&["--allowedTools", &crate::tools::approved()]);
    if let Some(model) = launch.model {
        add(&["--model", model]);
    }
    if launch.once {
        add(&["--no-session-persistence"]);
    }
    all.push("--mcp-config".into());
    all.push(config.into());
    all.push("--system-prompt-file".into());
    all.push(prompt.into());
    all
}

/// Removes what sessions that were cut off left behind, after a day.
pub fn tidy_old(folder: &Path) {
    let old = |entry: &std::fs::DirEntry| {
        let ours = entry.file_name().to_string_lossy().starts_with("session-");
        let changed = entry.metadata().and_then(|m| m.modified()).ok();
        ours && changed
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > Duration::from_secs(24 * 60 * 60))
    };
    for entry in std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(old)
    {
        let _ = std::fs::remove_dir_all(entry.path());
    }
}

/// Removes this session's two files.
pub fn tidy(folder: &Path) {
    let _ = std::fs::remove_dir_all(folder.join(format!("session-{}", std::process::id())));
}

pub async fn version(claude: &Path) -> Option<String> {
    let run = Command::new(claude).arg("--version").output();
    let output = timeout(Duration::from_secs(20), run).await.ok()?.ok()?;
    Some(clean::line(&String::from_utf8_lossy(&output.stdout), 60)).filter(|v| !v.is_empty())
}

/// Starts Claude Code once with these settings and reads what it says it has
/// loaded, before anything is sent to a model. The result is remembered per
/// version, because an update could change what the settings mean.
pub async fn verify(claude: &Path, folder: &Path) -> Result<(), String> {
    let version = version(claude)
        .await
        .ok_or("Claude Code did not start. Try running claude by itself first.")?;
    let stamp = folder.join("checked.txt");
    let wanted = format!("{}\n{version}\n{}", claude.display(), env!("CARGO_PKG_VERSION"));
    if std::fs::read_to_string(&stamp).is_ok_and(|s| s == wanted) {
        return Ok(());
    }
    let launch = Launch {
        claude,
        folder,
        bridge: "",
        model: Some("haiku"),
        web_search: true,
        task: Some("Say ok."),
        once: true,
        system_prompt: "Say ok.",
    };
    let mut command = build(&launch, &serde_json::json!({ "mcpServers": {} })).map_err(|e| e.to_string())?;
    command.args(["--output-format", "stream-json", "--verbose"]);
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut lines = BufReader::new(child.stdout.take().ok_or("no output")?).lines();
    let first = async {
        while let Ok(Some(line)) = lines.next_line().await {
            if let Ok(event) = serde_json::from_str::<Value>(&line)
                && event["type"] == "system"
                && event["subtype"] == "init"
            {
                return Some(event);
            }
        }
        None
    };
    let event = timeout(Duration::from_secs(60), first).await.ok().flatten();
    let _ = child.kill().await;
    let Some(event) = event else {
        return Err(format!(
            "{version} does not accept the settings that keep it away from your own PC. Update it with: claude update"
        ));
    };
    judge(&event).map_err(|what| format!("{version} started with {what} even though Deskside turned that off, so Deskside will not use it. Please report this."))?;
    let _ = std::fs::write(stamp, wanted);
    Ok(())
}

/// Names the first thing in the start-up report that should not be there. A
/// report that is missing a part counts as a failure, not as a pass.
fn judge(event: &Value) -> Result<(), String> {
    // Ways to end a chat, and the plugins that are part of Claude Code.
    let harmless = |item: &Value| {
        matches!(item.as_str(), Some("WebSearch" | "EndConversation"))
            || (item["path"] == "builtin" && item["source"].as_str().is_some_and(|s| s.ends_with("@builtin")))
    };
    for (key, what, required) in [
        ("tools", "the tool", true),
        ("mcp_servers", "the tool server", true),
        ("plugins", "the plugin", false),
        ("skills", "the skill", false),
        ("slash_commands", "the command", false),
    ] {
        match &event[key] {
            Value::Array(items) => {
                if let Some(item) = items.iter().find(|i| !harmless(i)) {
                    let name = item
                        .as_str()
                        .or_else(|| item["name"].as_str())
                        .unwrap_or("without a name");
                    return Err(format!("{what} {}", clean::line(name, 60)));
                }
            }
            Value::Null if !required => {}
            _ => return Err(format!("no readable list of {key}")),
        }
    }
    match event["permissionMode"].as_str() {
        Some("default" | "manual") => Ok(()),
        other => Err(format!(
            "the permission mode {}",
            clean::line(other.unwrap_or("unknown"), 40)
        )),
    }
}

/// Finds the real program, past the small npm wrapper that Windows cannot
/// start directly.
pub fn find() -> Option<PathBuf> {
    let program = if cfg!(windows) { "claude.exe" } else { "claude" };
    let mut folders: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).filter(|d| d.is_absolute()).collect())
        .unwrap_or_default();
    folders.extend(dirs::home_dir().map(|h| h.join(".local").join("bin")));
    let mut wrapper = None;
    for folder in folders {
        let direct = folder.join(program);
        if direct.is_file() {
            return Some(direct);
        }
        if cfg!(windows) && folder.join("claude.cmd").is_file() {
            let inside = folder.join("node_modules\\@anthropic-ai\\claude-code\\bin\\claude.exe");
            if inside.is_file() {
                return Some(inside);
            }
            wrapper.get_or_insert(folder.join("claude.cmd"));
        }
    }
    wrapper
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anything_unexpected_at_start_is_caught() {
        let good = serde_json::json!({ "tools": ["WebSearch"], "mcp_servers": [], "plugins": [{ "name": "cc-plugin-x", "path": "builtin", "source": "cc-plugin-x@builtin" }], "skills": [], "permissionMode": "default" });
        assert_eq!(judge(&good), Ok(()));
        for (key, value) in [
            ("tools", serde_json::json!(["WebSearch", "Bash"])),
            ("mcp_servers", serde_json::json!([{ "name": "gmail" }])),
            ("plugins", serde_json::json!([{ "name": "mine" }])),
            ("permissionMode", serde_json::json!("bypassPermissions")),
            ("permissionMode", Value::Null),
            ("tools", serde_json::json!({ "Bash": {} })),
            ("mcp_servers", Value::Null),
            (
                "plugins",
                serde_json::json!([{ "name": "cc-plugin-fake", "path": "C:\\x", "source": "x" }]),
            ),
        ] {
            let mut bad = good.clone();
            bad[key] = value;
            assert!(judge(&bad).is_err(), "{key}");
        }
        assert!(judge(&serde_json::json!({})).is_err());
    }

    #[test]
    fn the_start_is_always_locked_down() {
        let launch = Launch {
            claude: Path::new("claude"),
            folder: Path::new("x"),
            bridge: "b",
            model: Some("opus"),
            web_search: false,
            task: Some("fix it"),
            once: true,
            system_prompt: "",
        };
        let all: Vec<String> = arguments(&launch, Path::new("c"), Path::new("p"))
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        for needed in [
            "--restricted",
            "--strict-mcp-config",
            "--disable-slash-commands",
            "--no-chrome",
            "--no-session-persistence",
        ] {
            assert!(all.iter().any(|a| a == needed), "{needed}");
        }
        let tools = all.iter().position(|a| a == "--tools").unwrap();
        assert_eq!(all[tools + 1], "");
        assert_eq!(
            &all[..2],
            ["-p", "fix it"],
            "the task cannot be swallowed by a list option"
        );
        assert!(!all.iter().any(|a| a.contains("dangerously") || a.contains("bypass")));
    }
}
