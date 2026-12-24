//! deskside-helper: your Claude Code, working on a friend's PC.

mod bridge;
mod claude;
mod computer;
#[cfg(all(test, windows))]
mod end_to_end;
mod folder;
mod link;
mod live;
mod picture;
mod tools;

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use clap::{Args, Parser, Subcommand};
use deskside_core::clean;
use deskside_core::code::Code;
use deskside_core::net::Route;
use deskside_core::protocol::Mode;
use rmcp::ServiceExt as _;
use tokio::process::Command;

use folder::Folders;
use link::{Friend, Stage};
use tools::Tools;

#[derive(Parser)]
#[command(
    version,
    about = "Your Claude Code, working on a friend's PC, with their permission",
    args_conflicts_with_subcommands = true
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Action>,
    #[command(flatten)]
    help: Help,
}

#[derive(Args)]
struct Help {
    /// The five words from your friend's Deskside window. Leave out to be asked.
    code: Vec<String>,
    /// Name your friend sees when you ask to connect.
    #[arg(long, env = "DESKSIDE_NAME")]
    name: Option<String>,
    /// Model for Claude Code, such as opus or sonnet.
    #[arg(long)]
    model: Option<String>,
    /// What Claude should do first.
    #[arg(long)]
    task: Option<String>,
    /// Do the task, print the answer and disconnect. Nobody is there to answer
    /// questions then, so Claude cannot search the web or send your files.
    #[arg(long, requires = "task")]
    once: bool,
    /// Do not let Claude search the web.
    #[arg(long)]
    no_web_search: bool,
    /// Always go through an encrypted relay. Slower, but your friend's PC never
    /// learns your internet, home network or VPN addresses.
    #[arg(long)]
    relay_only: bool,
}

#[derive(Subcommand)]
enum Action {
    /// Check that everything on your side is ready.
    Check,
    /// Run as a plain MCP server, for use in your normal Claude sessions.
    /// Those can also reach your own PC, so prefer running without this.
    Mcp {
        #[arg(long, env = "DESKSIDE_NAME")]
        name: Option<String>,
        #[arg(long)]
        relay_only: bool,
    },
    #[command(hide = true)]
    Bridge,
}

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_env("DESKSIDE_LOG").unwrap_or_else(|_| "off".into()))
        .with_writer(std::io::stderr)
        .init();
    let cli = Cli::parse();
    let result = match cli.command {
        None => help(cli.help).await,
        Some(Action::Check) => check().await,
        Some(Action::Mcp { name, relay_only }) => serve(name, relay_only).await,
        Some(Action::Bridge) => bridge::run()
            .await
            .map(|()| ExitCode::SUCCESS)
            .map_err(|e| e.to_string()),
    };
    let code = result.unwrap_or_else(|error| {
        eprintln!("\n{error}");
        ExitCode::FAILURE
    });
    if opened_by_double_click() {
        // Otherwise the window would vanish with the message in it.
        let _ = read_line("\nPress Enter to close this window.").await;
    }
    code
}

/// True when this program has a console window all to itself.
fn opened_by_double_click() -> bool {
    #[cfg(windows)]
    {
        let mut programs = [0u32; 2];
        // SAFETY: the slice carries its own length.
        let count = unsafe { windows::Win32::System::Console::GetConsoleProcessList(&mut programs) };
        count == 1
    }
    #[cfg(not(windows))]
    false
}

fn my_name(given: Option<String>) -> String {
    let name = given
        .or_else(|| std::env::var("USERNAME").ok())
        .or_else(|| std::env::var("USER").ok())
        .unwrap_or_default();
    Some(clean::line(&name, 40))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "Your friend".into())
}

fn route(relay_only: bool) -> Route {
    if relay_only { Route::RelayOnly } else { Route::Auto }
}

async fn serve(name: Option<String>, relay_only: bool) -> Result<ExitCode, String> {
    let friend = Friend::new(my_name(name), route(relay_only));
    let page = live::serve(friend.clone()).await.ok();
    let tools = Tools::new(friend.clone(), Folders::standard()?, page);
    let service = tools.serve(rmcp::transport::stdio()).await.map_err(|e| e.to_string())?;
    let _ = service.waiting().await;
    friend.disconnect().await;
    // A pending read on standard input cannot be cancelled.
    std::process::exit(0)
}

async fn help(options: Help) -> Result<ExitCode, String> {
    let claude = claude::find()
        .ok_or("Claude Code is not installed, or not on your PATH. Get it from https://claude.com/claude-code")?;
    let folder = home()?;
    claude::tidy_old(&folder);
    // Runs while the code is being typed, so it costs no time.
    let verified = tokio::spawn({
        let (claude, folder) = (claude.clone(), folder.clone());
        async move { claude::verify(&claude, &folder).await }
    });
    let folders = Folders::standard()?;
    let code = match options.code.is_empty() {
        false => Code::parse(&options.code.join(" ")).map_err(|e| e.to_string())?,
        true => ask_code().await?,
    };
    let helper = my_name(options.name);
    verified.await.map_err(|e| e.to_string())??;
    let friend = Friend::new(helper.clone(), route(options.relay_only));
    friend.connect(code).map_err(|f| f.message)?;

    tokio::select! {
        joined = follow(&friend) => joined?,
        _ = tokio::signal::ctrl_c() => {
            friend.disconnect().await;
            return Err("Cancelled.".into());
        }
    }

    let page = live::serve(friend.clone()).await.map_err(|e| e.to_string())?;
    let tools = Tools::new(friend.clone(), folders.clone(), Some(page.clone()));
    println!("{}\n", tools.headline());
    println!("  Watch their screen   {page}");
    println!(
        "  Files you get        {}",
        folders.to_send().with_file_name("received").display()
    );
    println!("  Files to send        {}\n", folders.to_send().display());
    let bridge = bridge::listen(tools).await.map_err(|e| e.to_string())?;

    let accepted = friend.accepted().ok_or("the friend's PC did not introduce itself")?;
    let system_prompt = include_str!("prompt.md")
        .replace("{helper}", &helper)
        .replace("{computer}", &accepted.computer_name)
        .replace(
            "{access}",
            match accepted.access.mode {
                Mode::LookOnly => "you may look but not change anything",
                Mode::AskFirst => "ask me before each change",
                Mode::LetClaudeWork => "go ahead with ordinary changes, but ask before risky ones",
            },
        );
    let mut task = options.task;
    let status = loop {
        // Again each time, because Claude Code updates itself in between.
        if let Err(error) = claude::verify(&claude, &folder).await {
            friend.disconnect().await;
            claude::tidy(&folder);
            return Err(error);
        }
        let launch = claude::Launch {
            claude: &claude,
            folder: &folder,
            bridge: &bridge,
            model: options.model.as_deref(),
            web_search: !options.no_web_search,
            task: task.as_deref(),
            once: options.once,
            system_prompt: &system_prompt,
        };
        let mut command = claude::command(&launch).map_err(|e| e.to_string())?;
        if options.once {
            command.stdin(std::process::Stdio::null());
        }
        let status = run_claude(command).await?;
        task = None;
        if options.once || !matches!(friend.stage(), Stage::Connected { .. } | Stage::Reconnecting { .. }) {
            break status;
        }
        println!(
            "\nClaude has closed, and you are still connected to {}.",
            accepted.computer_name
        );
        let choice = read_line("Press Enter to start Claude again, or type q to disconnect: ").await?;
        if choice.trim().eq_ignore_ascii_case("q") {
            break status;
        }
    };
    if let Stage::Over { why } = friend.stage() {
        println!("\nThe session is over: {why}.");
    } else {
        friend.disconnect().await;
        println!("Disconnected.");
    }
    claude::tidy(&folder);
    Ok(status)
}

async fn ask_code() -> Result<Code, String> {
    println!("Ask your friend to open Deskside and send you the five words it shows.\n");
    loop {
        let line = read_line("Code: ").await?;
        if line.is_empty() {
            return Err("Cancelled.".into());
        }
        match Code::parse(&line) {
            Ok(code) => return Ok(code),
            Err(error) => println!("That does not look right: {error}\n"),
        }
    }
}

/// Reads one line; an empty string means the input has ended.
async fn read_line(prompt: &str) -> Result<String, String> {
    print!("{prompt}");
    let _ = std::io::stdout().flush();
    tokio::task::spawn_blocking(|| {
        let mut line = String::new();
        std::io::stdin()
            .read_line(&mut line)
            .map(|_| line)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Prints progress until the friend has let us in.
async fn follow(friend: &Friend) -> Result<(), String> {
    let mut stage = friend.watch();
    println!("Looking for your friend's PC…");
    loop {
        match stage.borrow_and_update().clone() {
            Stage::Asking { number } => {
                println!("Found it. Your friend now sees your name and the number {number}.");
                println!(
                    "If they read you a different number, tell them to click No.\nWaiting for them to click Allow…"
                );
            }
            Stage::Connected { .. } => return Ok(()),
            Stage::Over { why } => return Err(capitalise(&why)),
            _ => {}
        }
        if stage.changed().await.is_err() {
            return Err("The connection task stopped.".into());
        }
    }
}

fn capitalise(text: &str) -> String {
    let mut chars = text.chars();
    let first = chars
        .next()
        .map(|c| c.to_uppercase().collect::<String>())
        .unwrap_or_default();
    format!(
        "{first}{}{}",
        chars.as_str(),
        if text.ends_with('.') { "" } else { "." }
    )
}

async fn run_claude(mut command: Command) -> Result<ExitCode, String> {
    let mut child = command.spawn().map_err(|e| format!("Claude Code did not start: {e}"))?;
    loop {
        tokio::select! {
            status = child.wait() => {
                let code = status.map_err(|e| e.to_string())?.code().unwrap_or(1);
                return Ok(ExitCode::from(u8::try_from(code).unwrap_or(1)));
            }
            // Ctrl+C belongs to Claude while it runs.
            _ = tokio::signal::ctrl_c() => {}
        }
    }
}

/// Deskside's own folder for starting Claude in.
fn home() -> Result<PathBuf, String> {
    let folder = dirs::data_local_dir()
        .ok_or("could not find a place for Deskside's own files")?
        .join("Deskside")
        .join("helper");
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    Ok(folder)
}

async fn check() -> Result<ExitCode, String> {
    let mut good = true;
    let mut line = |ok: bool, text: String| {
        good &= ok;
        println!("{}  {text}", if ok { "ok  " } else { "FAIL" });
    };
    match claude::find() {
        Some(path) => {
            let version = claude::version(&path).await;
            line(
                version.is_some(),
                format!(
                    "Claude Code {} at {}",
                    version.unwrap_or_else(|| "did not answer".into()),
                    path.display()
                ),
            );
            let folder = home()?;
            let verified = claude::verify(&path, &folder).await;
            claude::tidy(&folder);
            line(
                verified.is_ok(),
                verified
                    .err()
                    .unwrap_or_else(|| "Claude starts without access to this PC".into()),
            );
        }
        None => line(
            false,
            "Claude Code was not found. Get it from https://claude.com/claude-code".into(),
        ),
    }
    match Folders::standard() {
        Ok(folders) => line(
            true,
            format!(
                "Your Deskside folder is {}",
                folders.to_send().parent().unwrap_or(Path::new("")).display()
            ),
        ),
        Err(error) => line(false, error),
    }
    match deskside_core::net::helper_endpoint(Route::RelayOnly).await {
        Ok(endpoint) => {
            let online = tokio::time::timeout(Duration::from_secs(15), endpoint.online())
                .await
                .is_ok();
            line(
                online,
                if online {
                    "The connection service can be reached".into()
                } else {
                    "The connection service cannot be reached. A firewall or proxy may block it.".to_owned()
                },
            );
            endpoint.close().await;
        }
        Err(error) => line(false, error.to_string()),
    }
    Ok(if good { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}
