//! The messages that cross the wire.
//!
//! The protocol is deliberately one-way. The helper opens a stream, sends one
//! [`Request`], and reads [`Reply`] frames until [`Reply::Done`]. The friend's
//! app has no way to start a request: there is no message type for it, and the
//! helper's endpoint refuses streams opened by the other side.

use serde::{Deserialize, Serialize};

/// Bumped whenever an older peer could misunderstand a newer one.
pub const PROTOCOL_VERSION: u32 = 1;

/// Identifies the protocol during the QUIC handshake.
pub const ALPN: &[u8] = b"deskside/1";

/// Close codes the friend's app uses so the helper can explain what happened.
pub mod close {
    pub const STOPPED_BY_FRIEND: u32 = 1;
    pub const DECLINED: u32 = 2;
    pub const BUSY: u32 = 3;
    pub const BAD_CODE: u32 = 4;
    pub const VERSION: u32 = 5;
    pub const HELPER_LEFT: u32 = 6;
    pub const NO_ANSWER: u32 = 7;

    /// A plain-language explanation of a close code.
    pub fn explain(code: u64) -> &'static str {
        match u32::try_from(code).unwrap_or(0) {
            STOPPED_BY_FRIEND => "your friend pressed Stop or closed Deskside",
            DECLINED => "your friend declined the connection",
            BUSY => "another helper is already connected to this friend",
            BAD_CODE => "the code was not accepted",
            VERSION => "the two sides run incompatible Deskside versions; update both",
            HELPER_LEFT => "the helper disconnected",
            NO_ANSWER => "your friend did not answer in time; they can still use the same code",
            _ => "the connection was closed",
        }
    }
}

/// The friend's final answer to the handshake (see [`crate::handshake`]).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Welcome {
    /// The Allow prompt is on the friend's screen.
    WaitingForFriend,
    Accepted(Accepted),
    Refused {
        code: u32,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Accepted {
    pub computer_name: String,
    pub app_version: String,
    pub access: Access,
    /// True when this continues a session the friend approved earlier.
    pub resumed: bool,
}

/// How much the friend lets Claude do without asking.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Nothing can be changed.
    LookOnly,
    /// Looking is free, each change needs a click.
    AskFirst,
    /// Ordinary changes go ahead; risky ones still ask.
    LetClaudeWork,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Access {
    pub mode: Mode,
    /// Whether Claude may see the screen at all.
    pub screen: bool,
    /// Whether Claude may move the mouse and type.
    pub control: bool,
}

impl Default for Access {
    fn default() -> Self {
        Self {
            mode: Mode::AskFirst,
            screen: true,
            control: false,
        }
    }
}

/// One thing the helper asks the friend's PC to do.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    // --- looking ---
    SystemInfo,
    ListDir {
        path: String,
        #[serde(default)]
        depth: u32,
    },
    /// Text comes back as numbered lines (`offset` is a 1-based line number);
    /// a picture comes back as the reply body.
    ReadFile {
        path: String,
        #[serde(default)]
        offset: Option<u64>,
        #[serde(default)]
        limit: Option<u64>,
    },
    /// Raw bytes, returned as the reply body.
    FetchFile {
        path: String,
    },
    Glob {
        root: String,
        pattern: String,
    },
    Grep {
        root: String,
        pattern: String,
        #[serde(default)]
        glob: Option<String>,
        #[serde(default)]
        ignore_case: bool,
        #[serde(default)]
        context: u32,
    },
    Screenshot {
        #[serde(default)]
        display: Option<u32>,
        #[serde(default)]
        window: Option<u64>,
        /// Longest edge of the returned image in pixels. Left out, the image
        /// has the largest size that Claude sees unchanged.
        #[serde(default)]
        max_edge: Option<u32>,
        /// Region in screen pixels: x, y, width, height.
        #[serde(default)]
        region: Option<[i32; 4]>,
        /// Wait until the screen has stopped changing, but not for long.
        #[serde(default)]
        settled: bool,
        /// A passive frame for the helper's live view. It is not logged as an
        /// action, but the friend's window shows that the screen is shared.
        #[serde(default)]
        live: bool,
    },
    ListWindows,
    /// Reads the accessibility tree of a window (the focused one by default).
    UiTree {
        #[serde(default)]
        window: Option<u64>,
    },
    JobOutput {
        job: u64,
    },
    Changes,

    // --- changing ---
    /// The reply is sent after the body (the file's bytes) has been received.
    WriteFile {
        path: String,
        #[serde(default)]
        overwrite: bool,
    },
    EditFile {
        path: String,
        old: String,
        new: String,
        #[serde(default)]
        replace_all: bool,
    },
    MakeDir {
        path: String,
    },
    Move {
        from: String,
        to: String,
        #[serde(default)]
        overwrite: bool,
    },
    Copy {
        from: String,
        to: String,
        #[serde(default)]
        overwrite: bool,
    },
    /// Moves to the Recycle Bin; there is no permanent delete.
    Delete {
        path: String,
    },
    Download {
        url: String,
        path: String,
        #[serde(default)]
        sha256: Option<String>,
        #[serde(default)]
        overwrite: bool,
    },
    /// Runs in PowerShell. The working folder carries over between commands,
    /// as it does in Claude Code's own shell.
    RunCommand {
        command: String,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        timeout_secs: Option<u64>,
        /// Keep running and return a job number straight away.
        #[serde(default)]
        background: bool,
        /// Goes through the normal Windows administrator prompt.
        #[serde(default)]
        admin: bool,
        /// Shown to the friend next to the command.
        #[serde(default)]
        why: Option<String>,
    },
    StopJob {
        job: u64,
    },
    /// Opens a file, folder, program or web address the normal Windows way.
    Open {
        target: String,
    },
    Input {
        action: InputAction,
    },
    /// Brings a window to the front, restoring it if minimised.
    FocusWindow {
        window: u64,
    },
    /// Uses an element from the last [`Request::UiTree`] by its number.
    UiAct {
        element: u32,
        action: UiAction,
    },
    Undo {
        /// `None` undoes everything from this session.
        #[serde(default)]
        change: Option<u64>,
    },

    // --- people ---
    /// Shows a short message in the friend's window.
    Tell {
        message: String,
    },
    /// Shows a question with buttons. The friend can only pick one of
    /// `choices`; there is no free-text answer.
    Ask {
        question: String,
        choices: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum InputAction {
    Move {
        x: i32,
        y: i32,
    },
    Click {
        x: i32,
        y: i32,
        #[serde(default)]
        button: Button,
        #[serde(default = "one")]
        count: u8,
        #[serde(default)]
        modifiers: Vec<String>,
    },
    Drag {
        from: [i32; 2],
        to: [i32; 2],
        #[serde(default)]
        modifiers: Vec<String>,
    },
    /// Presses the left button where the mouse is, or lets go of it, for
    /// movements that `Drag` cannot express.
    Press,
    LetGo,
    Scroll {
        x: i32,
        y: i32,
        #[serde(default)]
        modifiers: Vec<String>,
        /// Positive scrolls down, in wheel notches.
        #[serde(default)]
        down: i32,
        #[serde(default)]
        right: i32,
    },
    Type {
        text: String,
    },
    /// A combination such as `ctrl+shift+esc`.
    Key {
        keys: String,
        #[serde(default = "one")]
        repeat: u8,
    },
    /// Holds a key or combination down, for games and the like.
    Hold {
        keys: String,
        milliseconds: u32,
    },
}

const fn one() -> u8 {
    1
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Button {
    #[default]
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum UiAction {
    /// Presses the control directly, or clicks it if it has no direct action.
    Invoke,
    /// Clicks the middle of the element with the real mouse.
    Click,
    Focus,
    SetText {
        text: String,
    },
    Toggle,
    Select,
    Expand,
    Collapse,
}

/// Wraps a request with its body length.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Envelope {
    pub request: Request,
    /// Bytes that follow this frame (only used by `WriteFile`).
    #[serde(default)]
    pub body_len: u64,
}

/// What the friend's app sends back on the same stream.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "reply", rename_all = "snake_case")]
pub enum Reply {
    /// The friend has an approval prompt or question on screen.
    WaitingForFriend { what: String },
    /// The command got this job number. If the connection drops, it keeps
    /// running and can be followed by that number.
    Started { job: u64 },
    /// Still working; carries the latest output or progress line.
    Progress { text: String },
    Done {
        outcome: Outcome,
        /// Bytes that follow this frame (images, fetched files).
        #[serde(default)]
        body_len: u64,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Outcome {
    Ok { data: serde_json::Value },
    Failed { kind: FailKind, message: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailKind {
    /// The friend clicked No.
    Declined,
    /// The friend's current settings do not allow this kind of action.
    NotAllowed,
    /// A file Deskside never opens, such as saved passwords.
    Protected,
    /// The friend is using the mouse or keyboard right now.
    FriendIsBusy,
    NotFound,
    TimedOut,
    Stopped,
    Error,
}

/// Limits that both sides enforce on whatever the other side sends.
pub mod limits {
    /// Largest JSON frame once connected.
    pub const FRAME: usize = 4 * 1024 * 1024;
    /// Largest frame before the other side has proven it knows the code.
    pub const HANDSHAKE_FRAME: usize = 4 * 1024;
    /// Largest file sent or fetched in one request.
    pub const BODY: u64 = 512 * 1024 * 1024;
    /// Largest screenshot.
    pub const IMAGE: u64 = 16 * 1024 * 1024;
    /// Longest helper name shown to the friend.
    pub const NAME: usize = 40;
    /// Longest message or question shown to the friend.
    pub const MESSAGE: usize = 600;
    pub const CHOICES: usize = 6;
    pub const CHOICE: usize = 60;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_round_trip_as_json() {
        let request = Request::RunCommand {
            command: "Get-Date".into(),
            cwd: None,
            timeout_secs: Some(5),
            background: false,
            admin: false,
            why: Some("check the clock".into()),
        };
        let json = serde_json::to_string(&request).unwrap();
        assert!(json.contains("\"op\":\"run_command\""));
        let back: Request = serde_json::from_str(&json).unwrap();
        assert!(matches!(
            back,
            Request::RunCommand {
                timeout_secs: Some(5),
                ..
            }
        ));
    }

    #[test]
    fn unknown_operations_are_rejected() {
        assert!(serde_json::from_str::<Request>(r#"{"op":"format_disk"}"#).is_err());
    }

    #[test]
    fn safest_useful_access_is_the_default() {
        let access = Access::default();
        assert_eq!(access.mode, Mode::AskFirst);
        assert!(!access.control);
    }
}
