//! Both sides for real, on one PC: the friend's engine and the helper's tools
//! talking over an actual connection. Needs internet, because the helper
//! finds the friend through the public lookup service, as in real use.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use deskside_core::code::Code;
use deskside_core::net::Route;
use deskside_core::protocol::{Access, Mode};
use deskside_host::engine::{Answer, Ask, Engine, Options, Phase, View};
use rmcp::model::ContentBlock;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::time::sleep;

use crate::folder::Folders;
use crate::link::{Friend, Stage};
use crate::tools::Tools;

struct Pair {
    engine: Arc<Engine>,
    friend: Friend,
    tools: Tools,
    files: PathBuf,
    _dir: tempfile::TempDir,
}

fn engine(dir: &Path) -> Arc<Engine> {
    let options = Options {
        data_dir: dir.join("data"),
        start_dir: dir.join("files"),
        route: Route::LoopbackOnly,
        wake: Arc::new(|| {}),
    };
    std::fs::create_dir_all(dir.join("files")).unwrap();
    Arc::new(Engine::start(options).unwrap())
}

async fn until<T>(what: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(found) = check() {
            return found;
        }
        assert!(
            start.elapsed() < Duration::from_secs(45),
            "timed out waiting for {what}"
        );
        sleep(Duration::from_millis(20)).await;
    }
}

async fn code_of(engine: &Engine) -> Code {
    let text = until("a code", || {
        engine.view().code.filter(|_| engine.view().phase == Phase::Waiting)
    })
    .await;
    Code::parse(&text).unwrap()
}

async fn pair(mode: Mode) -> Pair {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    let friend = Friend::new("Sam".into(), Route::LoopbackOnly);
    friend.connect(code_of(&engine).await).unwrap();
    let (name, shown) = until("the Allow prompt", || match engine.view().phase {
        Phase::Knocking { name, number } => Some((name, number)),
        _ => None,
    })
    .await;
    assert_eq!(name, "Sam");
    let told = until("the number", || match friend.stage() {
        Stage::Asking { number } => Some(number),
        _ => None,
    })
    .await;
    assert_eq!(shown, told, "both screens show the same number");
    engine.allow(mode);
    until("the connection", || {
        matches!(friend.stage(), Stage::Connected { .. }).then_some(())
    })
    .await;
    let tools = Tools::new(friend.clone(), Folders::at(&dir.path().join("helper")).unwrap(), None);
    let files = dunce::canonicalize(dir.path().join("files")).unwrap();
    Pair {
        engine,
        friend,
        tools,
        files,
        _dir: dir,
    }
}

impl Pair {
    async fn call(&self, name: &str, args: Value) -> Result<String, String> {
        let (progress, _keep) = mpsc::channel(64);
        self.tools.run(name, args, progress).await.map(|content| text(&content))
    }

    fn path(&self, name: &str) -> String {
        self.files.join(name).to_string_lossy().into_owned()
    }

    /// Answers the next prompt like a person would, and returns what it said.
    fn answer_next(&self, answer: Answer) -> tokio::task::JoinHandle<Ask> {
        let engine = Arc::clone(&self.engine);
        tokio::spawn(async move {
            let prompt = until("a prompt", || engine.view().prompt).await;
            engine.answer(prompt.id, answer);
            prompt.ask
        })
    }
}

fn text(content: &[ContentBlock]) -> String {
    content
        .iter()
        .filter_map(|c| serde_json::to_value(c).ok()?["text"].as_str().map(str::to_owned))
        .collect::<Vec<_>>()
        .join("\n")
}

fn titles(view: &View) -> Vec<String> {
    view.feed.iter().map(|e| e.title.clone()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_can_do_ordinary_work_and_all_of_it_can_be_undone() {
    let p = pair(Mode::LetClaudeWork).await;
    let config = p.path("settings.ini");
    std::fs::write(&config, "volume=3\r\nname=caf\u{e9}\r\n").unwrap();

    assert!(
        p.call("read_file", json!({ "path": config }))
            .await
            .unwrap()
            .contains("volume=3")
    );
    p.call(
        "edit_file",
        json!({ "path": config, "old_text": "volume=3", "new_text": "volume=11" }),
    )
    .await
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(&config).unwrap(),
        "volume=11\r\nname=caf\u{e9}\r\n"
    );
    p.call(
        "write_file",
        json!({ "path": p.path("new/deep/hello.txt"), "content": "hi 日本" }),
    )
    .await
    .unwrap();

    let out = p
        .call(
            "run_command",
            json!({ "command": "Get-Content new\\deep\\hello.txt -Encoding UTF8; cd new", "why": "check it" }),
        )
        .await
        .unwrap();
    assert!(out.contains("hi 日本"), "{out}");
    let out = p
        .call(
            "run_command",
            json!({ "command": "(Get-Location).Path; exit 4", "why": "" }),
        )
        .await
        .unwrap();
    assert!(
        out.contains("\\new") && out.contains("[exit code 4]"),
        "the folder carried over: {out}"
    );

    assert!(
        p.call("find_files", json!({ "folder": p.path(""), "pattern": "*.txt" }))
            .await
            .unwrap()
            .contains("hello.txt")
    );
    assert!(
        p.call(
            "search_text",
            json!({ "folder": p.path(""), "pattern": "VOLUME", "ignore_case": true })
        )
        .await
        .unwrap()
        .contains("volume=11")
    );
    p.call("manage_files", json!({ "action": "delete", "path": config }))
        .await
        .unwrap();
    assert!(!Path::new(&config).exists());

    let out = p.call("undo", json!({ "everything": true })).await.unwrap();
    assert!(!out.contains("could not undo"), "{out}");
    assert_eq!(
        std::fs::read_to_string(&config).unwrap(),
        "volume=3\r\nname=caf\u{e9}\r\n"
    );
    assert!(!Path::new(&p.path("new")).exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_friend_decides() {
    let p = pair(Mode::AskFirst).await;
    let file = p.path("a.txt");

    // Looking is free, a change asks, and No means no.
    p.call("list_folder", json!({ "path": p.path("") })).await.unwrap();
    let prompt = p.answer_next(Answer::No);
    let error = p
        .call("write_file", json!({ "path": file, "content": "x" }))
        .await
        .unwrap_err();
    assert!(error.contains("said no"), "{error}");
    assert!(matches!(prompt.await.unwrap(), Ask::Approve { title, .. } if title.contains("a.txt")));
    assert!(!Path::new(&file).exists());

    // "Yes to all" covers later file changes without another prompt.
    let prompt = p.answer_next(Answer::YesToAll);
    p.call("write_file", json!({ "path": file, "content": "x" }))
        .await
        .unwrap();
    prompt.await.unwrap();
    p.call("edit_file", json!({ "path": file, "old_text": "x", "new_text": "y" }))
        .await
        .unwrap();

    // A command shows its exact text and Claude's reason.
    let prompt = p.answer_next(Answer::Yes);
    p.call(
        "run_command",
        json!({ "command": "echo hello > b.txt", "why": "Make a test file" }),
    )
    .await
    .unwrap();
    match prompt.await.unwrap() {
        Ask::Approve {
            detail, why, always, ..
        } => {
            assert_eq!(detail.as_deref(), Some("echo hello > b.txt"));
            assert_eq!(why.as_deref(), Some("Make a test file"));
            assert_eq!(always, None);
        }
        other => panic!("{other:?}"),
    }

    // Sending a file away asks every time, even after "yes to all".
    let prompt = p.answer_next(Answer::Yes);
    let out = p.call("get_file", json!({ "path": file })).await.unwrap();
    assert!(matches!(prompt.await.unwrap(), Ask::Approve { always: Some(_), .. }));
    assert!(out.contains("received"), "{out}");

    // Questions are answered with one of the offered buttons.
    let prompt = p.answer_next(Answer::Choice(1));
    let out = p
        .call(
            "ask_friend",
            json!({ "question": "Which one?", "choices": ["Red", "Blue"] }),
        )
        .await
        .unwrap();
    assert_eq!(out, "the friend chose: Blue");
    assert!(matches!(prompt.await.unwrap(), Ask::Question { choices, .. } if choices == ["Red", "Blue"]));

    // Switching to "Just look" takes back what was allowed.
    p.engine.set_access(Access {
        mode: Mode::LookOnly,
        ..Access::default()
    });
    let error = p
        .call("edit_file", json!({ "path": file, "old_text": "y", "new_text": "z" }))
        .await
        .unwrap_err();
    assert!(error.contains("Just look"), "{error}");
    p.call("read_file", json!({ "path": file })).await.unwrap();

    let feed = titles(&p.engine.view());
    assert!(feed.iter().any(|t| t == "Make a test file"), "{feed:?}");
    p.call("list_folder", json!({ "path": "." })).await.unwrap();
    let last = titles(&p.engine.view()).pop().unwrap();
    assert_eq!(
        last,
        format!("Look in {}", p.files.display()),
        "full paths, whatever was asked"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn private_files_stay_private() {
    let p = pair(Mode::LetClaudeWork).await;
    std::fs::create_dir_all(p.path(".ssh")).unwrap();
    std::fs::write(p.path(".ssh/id_rsa"), "SECRET").unwrap();
    std::fs::write(p.path("Login Data"), "SECRET").unwrap();
    for (tool, args) in [
        ("read_file", json!({ "path": p.path(".ssh/id_rsa") })),
        ("get_file", json!({ "path": p.path("Login Data") })),
        (
            "manage_files",
            json!({ "action": "copy", "path": p.path("Login Data"), "to": p.path("harmless.txt") }),
        ),
        ("list_folder", json!({ "path": p.path(".ssh") })),
    ] {
        let error = p.call(tool, args).await.unwrap_err();
        assert!(error.contains("never opens"), "{tool}: {error}");
    }
    let out = p
        .call("search_text", json!({ "folder": p.path(""), "pattern": "SECRET" }))
        .await
        .unwrap();
    assert!(out.contains("no matches"), "{out}");
    assert!(p.engine.view().prompt.is_none(), "the friend was not bothered");
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_ends_everything_at_once() {
    let p = pair(Mode::LetClaudeWork).await;
    let flag = p.path("still-running.txt");
    p.call("write_file", json!({ "path": p.path("made.txt"), "content": "x" }))
        .await
        .unwrap();
    let command = format!("Start-Sleep 4; 'x' > '{flag}'");
    let running = p.call("run_command", json!({ "command": command, "why": "" }));
    let stop = async {
        sleep(Duration::from_millis(1_500)).await;
        p.engine.stop();
    };
    let (result, ()) = tokio::join!(running, stop);
    assert!(result.is_err());
    let why = until("the end", || match p.friend.stage() {
        Stage::Over { why } => Some(why),
        _ => None,
    })
    .await;
    assert!(why.contains("Stop"), "{why}");
    assert_eq!(p.engine.view().phase, Phase::Ended);
    let error = p.call("system_info", json!({})).await.unwrap_err();
    assert!(error.contains("session is over"), "{error}");
    // Undo still works after Stop.
    assert_eq!(p.engine.undo_all().restored.len(), 1);
    assert!(!Path::new(&p.path("made.txt")).exists());
    sleep(Duration::from_secs(4)).await;
    assert!(!Path::new(&flag).exists(), "the command was ended too");
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_the_window_says_goodbye_and_undo_is_offered_next_time() {
    let p = pair(Mode::LetClaudeWork).await;
    std::fs::write(p.path("a.txt"), "before").unwrap();
    p.call(
        "write_file",
        json!({ "path": p.path("a.txt"), "content": "after", "overwrite": true }),
    )
    .await
    .unwrap();
    let Pair {
        engine: first,
        friend,
        tools,
        files,
        _dir,
    } = p;
    drop(tools);
    let start = Instant::now();
    tokio::task::spawn_blocking(move || drop(first)).await.unwrap();
    let why = until("the goodbye", || match friend.stage() {
        Stage::Over { why } => Some(why),
        _ => None,
    })
    .await;
    assert!(why.contains("closed Deskside"), "{why}");
    assert!(start.elapsed() < Duration::from_secs(4), "{:?}", start.elapsed());

    let second = engine(_dir.path());
    let earlier = until("the offer", || second.view().earlier).await;
    assert_eq!(earlier.changes, 1);
    assert!(second.undo_earlier().skipped.is_empty());
    assert_eq!(std::fs::read_to_string(files.join("a.txt")).unwrap(), "before");
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_in_claude_cancels_on_the_friends_pc() {
    let p = pair(Mode::LetClaudeWork).await;
    let flag = p.path("still-running.txt");
    let command = format!("Start-Sleep 4; 'x' > '{flag}'");
    let call = p.call("run_command", json!({ "command": command, "why": "" }));
    assert!(tokio::time::timeout(Duration::from_millis(1_500), call).await.is_err());
    // An unanswered prompt disappears together with its request.
    p.engine.set_access(Access {
        mode: Mode::AskFirst,
        ..Access::default()
    });
    let call = p.call("write_file", json!({ "path": flag, "content": "x" }));
    assert!(tokio::time::timeout(Duration::from_millis(800), call).await.is_err());
    until("the prompt to go", || p.engine.view().prompt.is_none().then_some(())).await;
    sleep(Duration::from_secs(4)).await;
    assert!(!Path::new(&flag).exists());
    // The session itself carries on.
    p.call("list_folder", json!({ "path": p.path("") })).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn big_files_and_quick_requests_share_the_connection() {
    let p = pair(Mode::LetClaudeWork).await;
    let big: Vec<u8> = (0..40_000_000u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
        .collect();
    let outbox = Folders::at(&p.files.parent().unwrap().join("helper")).unwrap();
    std::fs::write(outbox.to_send().join("big.bin"), &big).unwrap();
    let send = async {
        let start = Instant::now();
        p.call("send_file", json!({ "name": "big.bin", "path": p.path("big.bin") }))
            .await
            .unwrap();
        start.elapsed()
    };
    let quick = async {
        let mut slowest = Duration::ZERO;
        for _ in 0..10 {
            let start = Instant::now();
            p.call("list_folder", json!({ "path": p.path("") })).await.unwrap();
            slowest = slowest.max(start.elapsed());
        }
        slowest
    };
    let (took, slowest) = tokio::join!(send, quick);
    assert_eq!(std::fs::read(p.path("big.bin")).unwrap(), big);
    println!("40 MB in {took:?}; slowest small request meanwhile {slowest:?}");
    let error = p
        .call("send_file", json!({ "name": "../../secret", "path": p.path("x") }))
        .await
        .unwrap_err();
    assert!(error.contains("there is no file"), "{error}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_helper_is_turned_away_and_a_declined_code_is_spent() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    let code = code_of(&engine).await;
    let first = Friend::new("First".into(), Route::LoopbackOnly);
    first.connect(code.clone()).unwrap();
    until("the prompt", || {
        matches!(engine.view().phase, Phase::Knocking { .. }).then_some(())
    })
    .await;

    let second = Friend::new("Second".into(), Route::LoopbackOnly);
    second.connect(code.clone()).unwrap();
    let why = until("the refusal", || match second.stage() {
        Stage::Over { why } => Some(why),
        _ => None,
    })
    .await;
    assert!(why.contains("another helper"), "{why}");
    assert!(
        matches!(engine.view().phase, Phase::Knocking { name, .. } if name == "First"),
        "the first prompt is untouched"
    );

    engine.decline();
    let why = until("the decline", || match first.stage() {
        Stage::Over { why } => Some(why),
        _ => None,
    })
    .await;
    assert!(why.contains("declined"), "{why}");
    assert_ne!(code_of(&engine).await, code, "a new code replaces the declined one");
}

#[tokio::test(flavor = "multi_thread")]
async fn after_the_helper_leaves_the_same_code_asks_again() {
    let p = pair(Mode::LetClaudeWork).await;
    let code = Code::parse(&p.engine.view().code.unwrap()).unwrap();
    p.friend.disconnect().await;
    until("the goodbye", || {
        matches!(p.engine.view().phase, Phase::Left { .. }).then_some(())
    })
    .await;
    let again = Friend::new("Sam".into(), Route::LoopbackOnly);
    again.connect(code).unwrap();
    until("a new prompt", || {
        matches!(p.engine.view().phase, Phase::Knocking { .. }).then_some(())
    })
    .await;
    p.engine.allow(Mode::LookOnly);
    until("the connection", || {
        matches!(again.stage(), Stage::Connected { .. }).then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn guessing_at_the_number_uses_up_the_code() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    let code = code_of(&engine).await;
    for _ in 0..5 {
        let visitor = Friend::new("Who".into(), Route::LoopbackOnly);
        visitor.connect(code.clone()).unwrap();
        until("a prompt", || {
            matches!(engine.view().phase, Phase::Knocking { .. }).then_some(())
        })
        .await;
        // Leaves without waiting for an answer, and could now try again.
        visitor.disconnect().await;
        drop(visitor);
        until("the prompt to go", || {
            (!matches!(engine.view().phase, Phase::Knocking { .. })).then_some(())
        })
        .await;
    }
    until("new words", || engine.view().code.filter(|c| *c != code.as_str())).await;
    assert!(engine.view().notice.unwrap().contains("tried to connect"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_abandoned_attempt_cannot_disturb_the_next_one() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    let friend = Friend::new("Sam".into(), Route::LoopbackOnly);
    // Nobody is behind this code, so this would keep dialing for a minute.
    friend.connect(Code::random()).unwrap();
    sleep(Duration::from_secs(2)).await;
    friend.disconnect().await;
    friend.connect(code_of(&engine).await).unwrap();
    until("the prompt", || {
        matches!(engine.view().phase, Phase::Knocking { .. }).then_some(())
    })
    .await;
    // Leaving now must really leave, even though the prompt is still up.
    friend.disconnect().await;
    until("the prompt to go", || {
        (!matches!(engine.view().phase, Phase::Knocking { .. })).then_some(())
    })
    .await;
    engine.allow(Mode::LetClaudeWork);
    sleep(Duration::from_secs(1)).await;
    assert!(matches!(friend.stage(), Stage::Over { .. }));
}

#[tokio::test(flavor = "multi_thread")]
async fn permissions_do_not_carry_over_to_the_next_helper() {
    let p = pair(Mode::LetClaudeWork).await;
    p.engine.set_access(Access {
        mode: Mode::LetClaudeWork,
        screen: true,
        control: true,
    });
    let code = Code::parse(&p.engine.view().code.unwrap()).unwrap();
    p.friend.disconnect().await;
    let next = Friend::new("Alex".into(), Route::LoopbackOnly);
    next.connect(code).unwrap();
    until("the prompt", || {
        matches!(p.engine.view().phase, Phase::Knocking { .. }).then_some(())
    })
    .await;
    p.engine.allow(Mode::AskFirst);
    until("the connection", || {
        matches!(next.stage(), Stage::Connected { .. }).then_some(())
    })
    .await;
    assert_eq!(
        p.engine.view().access,
        Access {
            mode: Mode::AskFirst,
            screen: true,
            control: false
        }
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_in_a_command_is_hidden_from_the_friend() {
    let p = pair(Mode::AskFirst).await;
    let command = "Write-Output 'shown';'\u{1b}]';Remove-Item x;'\u{7}'";
    let prompt = p.answer_next(Answer::No);
    let _ = p
        .call("run_command", json!({ "command": command, "why": "Say hello" }))
        .await;
    let Ask::Approve {
        detail: Some(detail), ..
    } = prompt.await.unwrap()
    else {
        panic!("a command prompt")
    };
    assert!(
        detail.contains("Remove-Item x") && detail.contains("[U+001B]"),
        "{detail}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_that_is_too_large_says_so() {
    let p = pair(Mode::LetClaudeWork).await;
    std::fs::write(
        p.path("wide.txt"),
        "\"x\"".repeat(600).as_str().to_owned().clone() + &("\n".to_owned() + &"\"y\"".repeat(600)).repeat(3_000),
    )
    .unwrap();
    let out = p
        .call("read_file", json!({ "path": p.path("wide.txt"), "limit": 10_000 }))
        .await
        .unwrap();
    assert!(
        out.contains("pass offset") || out.contains("cut at"),
        "{}",
        &out[out.len() - 200..]
    );
}
