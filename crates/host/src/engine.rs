//! Runs the friend's side of a session and keeps the state their window shows.
//!
//! The window only reads a [`View`] and calls the methods on [`Engine`]. All
//! permission checks happen here, on the friend's PC; nothing the helper sends
//! can change them.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use deskside_core::code::{Code, PairingKeys};
use deskside_core::frame::FrameError;
use deskside_core::handshake::{self, HandshakeError};
use deskside_core::net::{self, Link, Route};
use deskside_core::protocol::{
    Accepted, Access, Envelope, FailKind, Mode, Outcome, Reply, Request, Welcome, close, limits,
};
use deskside_core::{clean, frame};
use iroh::endpoint::{Connection, ConnectionError, Incoming, RecvStream, SendStream, VarInt};
use iroh::{Endpoint, EndpointId};
use tokio::io::AsyncReadExt as _;
use tokio::sync::{Notify, mpsc, oneshot};
use tokio::task::{JoinSet, spawn_blocking};
use tokio::time::{sleep, timeout};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::act::{self, Body, Success};
use crate::awake::Awake;
use crate::fail::{Fail, Result};
use crate::feed::{Entry, Feed, Status};
use crate::journal::{Journal, Stop, UndoReport};
use crate::risk::{self, Grants, Kind, Verdict};
use crate::shell::{Shell, Wish};
use crate::{desktop, report, trouble};

/// A helper whose connection dropped can come back this long without asking.
const RESUME: Duration = Duration::from_secs(10 * 60);
/// How long the Allow prompt and other prompts stay up.
const PATIENCE: Duration = Duration::from_secs(5 * 60);
const STEP: Duration = Duration::from_secs(10);
/// Undo copies and records are kept this long.
const KEEP: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// A code is replaced after this many tries at the matching number.
const GUESSES: usize = 5;
/// Strangers who found the address can hold at most this many sockets.
const MAX_VISITORS: usize = 8;

pub struct Options {
    /// Where undo copies and session records go.
    pub data_dir: PathBuf,
    /// The folder commands start in.
    pub start_dir: PathBuf,
    pub route: Route,
    /// Called whenever the window should redraw.
    pub wake: Arc<dyn Fn() + Send + Sync>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase {
    Starting,
    /// Cannot get online yet; still trying. Holds advice for the friend.
    Offline {
        why: String,
    },
    Waiting,
    /// Someone with the right code wants in.
    Knocking {
        name: String,
        number: String,
    },
    Connected {
        name: String,
    },
    /// The connection dropped; the helper may come back by themselves.
    Interrupted {
        name: String,
    },
    /// The helper disconnected. The same code still works, with a new prompt.
    Left {
        name: String,
    },
    /// The friend pressed Stop.
    Ended,
}

/// What the window draws.
#[derive(Clone)]
pub struct View {
    pub phase: Phase,
    pub code: Option<String>,
    pub link: Option<Link>,
    pub connected_for: Option<Duration>,
    pub access: Access,
    pub feed: Vec<Entry>,
    /// Entries that no longer fit in the list; the saved log has them.
    pub feed_dropped: usize,
    pub prompt: Option<Prompt>,
    pub waiting_prompts: usize,
    /// The helper is watching the screen live right now.
    pub watched: bool,
    /// File changes that can still be undone.
    pub undoable: usize,
    /// Commands that ran; these cannot be undone.
    pub commands: usize,
    pub notice: Option<String>,
    /// File changes from an earlier session that can still be undone.
    pub earlier: Option<Earlier>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Earlier {
    pub changes: usize,
    /// Such as "December 24".
    pub day: String,
    dir: PathBuf,
}

impl Earlier {
    pub fn new(dir: PathBuf, day: String, changes: usize) -> Self {
        Self { changes, day, dir }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    pub id: u64,
    pub ask: Ask,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    Approve {
        title: String,
        /// The exact command, or the exact text being replaced.
        detail: Option<String>,
        /// Claude's own explanation, shown as such.
        why: Option<String>,
        kind: Kind,
        /// Set when "yes to all" is not on offer, with the reason.
        /// What is special about it.
        always: Option<&'static str>,
        /// Whether a yes may cover the rest of the session.
        lasting: bool,
    },
    Question {
        text: String,
        choices: Vec<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Yes,
    YesToAll,
    No,
    Choice(usize),
}

struct Pending {
    prompt: Prompt,
    reply: oneshot::Sender<Answer>,
}

struct State {
    phase: Phase,
    code: Option<String>,
    link: Option<Link>,
    since: Option<Instant>,
    access: Access,
    grants: Grants,
    feed: Feed,
    prompts: VecDeque<Pending>,
    next_prompt: u64,
    knock: Option<oneshot::Sender<Option<Access>>>,
    watched: Option<Instant>,
    commands: usize,
    notice: Option<String>,
    earlier: Option<Earlier>,
    session: Option<Arc<Session>>,
    stop: CancellationToken,
    /// Go straight to a new code instead of the end screen.
    rotate: bool,
}

struct Inner {
    state: Mutex<State>,
    again: Notify,
    /// Connections that are still saying goodbye.
    closing: TaskTracker,
    options: Options,
}

/// Everything that belongs to one code.
struct Session {
    inner: Arc<Inner>,
    dir: PathBuf,
    journal: Mutex<Option<Journal>>,
    /// Last known number of changes, for while the journal is busy.
    undoable: AtomicUsize,
    /// Set by Stop, so that queued file changes do not go ahead.
    stop: Stop,
    /// How often someone with the right code connected without being let in.
    guesses: AtomicUsize,
    shell: Shell,
    /// Administrator rights, once the friend has given them.
    #[cfg(windows)]
    admin: crate::admin::Keeper,
    /// Only one Allow prompt at a time.
    door: Arc<tokio::sync::Mutex<()>>,
    guest: Mutex<Option<Guest>>,
}

struct Guest {
    id: EndpointId,
    name: String,
    connection: Connection,
    lost: Option<Instant>,
}

/// Handle used by the window. Dropping it ends the session.
pub struct Engine {
    inner: Arc<Inner>,
    runtime: Option<tokio::runtime::Runtime>,
}

impl Engine {
    pub fn start(options: Options) -> std::io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("deskside")
            .build()?;
        let inner = Arc::new(Inner {
            state: Mutex::new(State {
                phase: Phase::Starting,
                code: None,
                link: None,
                since: None,
                access: Access::default(),
                grants: Grants::default(),
                feed: Feed::default(),
                prompts: VecDeque::new(),
                next_prompt: 1,
                knock: None,
                watched: None,
                commands: 0,
                notice: None,
                earlier: None,
                session: None,
                stop: CancellationToken::new(),
                rotate: false,
            }),
            again: Notify::new(),
            closing: TaskTracker::new(),
            options,
        });
        runtime.spawn(run(Arc::clone(&inner)));
        Ok(Self {
            inner,
            runtime: Some(runtime),
        })
    }

    pub fn view(&self) -> View {
        let mut state = self.inner.lock();
        // Requests that were cancelled take their prompts with them.
        state.prompts.retain(|p| !p.reply.is_closed());
        let undoable = state.session.as_ref().map_or(0, |s| s.undoable());
        View {
            phase: state.phase.clone(),
            code: state.code.clone(),
            link: state.link,
            connected_for: state.since.map(|s| s.elapsed()),
            access: state.access,
            feed: state.feed.entries(),
            feed_dropped: state.feed.dropped(),
            prompt: state.prompts.front().map(|p| p.prompt.clone()),
            waiting_prompts: state.prompts.len(),
            watched: state.watched.is_some_and(|w| w.elapsed() < Duration::from_secs(4)),
            undoable,
            commands: state.commands,
            notice: state.notice.clone(),
            earlier: state.earlier.clone(),
        }
    }

    /// Lets the waiting helper in.
    pub fn allow(&self, mode: Mode) {
        // So that the first command does not have to wait for it.
        crate::inspect::warm_up();
        let mut state = self.inner.lock();
        // A new helper starts without anything an earlier one was allowed.
        state.grants.clear();
        state.access = Access {
            mode,
            // The words next to this choice say that it includes them.
            control: mode == Mode::LetClaudeWork,
            ..state.access
        };
        let access = state.access;
        if let Some(knock) = state.knock.take() {
            let _ = knock.send(Some(access));
        }
    }

    pub fn decline(&self) {
        if let Some(knock) = self.inner.lock().knock.take() {
            let _ = knock.send(None);
        }
    }

    /// Answers the prompt with this id; a stale click does nothing.
    pub fn answer(&self, id: u64, answer: Answer) {
        let mut state = self.inner.lock();
        if let Some(at) = state.prompts.iter().position(|p| p.prompt.id == id)
            && let Some(pending) = state.prompts.remove(at)
        {
            let _ = pending.reply.send(answer);
        }
        drop(state);
        self.inner.wake();
    }

    /// Changes what is allowed from now on. Earlier "yes to all" answers are
    /// forgotten.
    pub fn set_access(&self, mut access: Access) {
        let mut state = self.inner.lock();
        if access.mode == Mode::LetClaudeWork && state.access.mode != access.mode {
            access.control = true;
        }
        state.access = access;
        state.grants.clear();
        drop(state);
        if !access.control {
            desktop::release_all();
        }
        self.inner.wake();
    }

    /// Ends the session at once: running commands, input and connection.
    pub fn stop(&self) {
        let (stop, session) = {
            let mut state = self.inner.lock();
            state.prompts.clear();
            state.knock = None;
            (state.stop.clone(), state.session.clone())
        };
        stop.cancel();
        desktop::release_all();
        if let Some(session) = session {
            session.stop.set();
            session.shell.close();
        }
        self.inner.wake();
    }

    /// Makes a new code after the session has ended.
    pub fn new_code(&self) {
        let ended = {
            let mut state = self.inner.lock();
            state.notice = None;
            state.phase == Phase::Ended
        };
        if ended {
            self.inner.again.notify_one();
        } else {
            self.inner.lock().rotate = true;
            self.stop();
        }
    }

    /// Undoes every file change. Works after Stop, too.
    pub fn undo_all(&self) -> UndoReport {
        let session = self.inner.lock().session.clone();
        let report = session.and_then(|s| s.undo(None).ok()).unwrap_or_default();
        self.inner.set(|s| s.notice = Some(summary(&report)));
        report
    }

    /// Undoes the file changes of the session found by [`View::earlier`].
    pub fn undo_earlier(&self) -> UndoReport {
        let Some(earlier) = self.inner.lock().earlier.take() else {
            return UndoReport::default();
        };
        let report = Journal::open(&earlier.dir, Stop::default())
            .and_then(|mut j| j.undo(None))
            .unwrap_or_default();
        self.inner.set(|s| s.notice = Some(summary(&report)));
        report
    }

    /// Writes the session record as a web page and returns where it is.
    pub fn save_report(&self) -> Result<PathBuf> {
        let state = self.inner.lock();
        let session = state
            .session
            .clone()
            .ok_or_else(|| Fail::error("there is no session yet"))?;
        let entries = state.feed.entries();
        drop(state);
        let changes = session.changes();
        report::write(&session.dir, &entries, &changes)
    }

    pub fn dismiss_notice(&self) {
        self.inner.lock().notice = None;
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop();
        let closing = self.inner.closing.clone();
        if let Some(runtime) = self.runtime.take() {
            // Give the goodbye message a moment to leave. A thread of its own
            // makes this work wherever the engine is dropped.
            let goodbye = move || {
                runtime.block_on(async {
                    // Let the session notice that it was stopped.
                    sleep(Duration::from_millis(60)).await;
                    closing.close();
                    let _ = timeout(Duration::from_millis(1_200), closing.wait()).await;
                });
                runtime.shutdown_timeout(Duration::from_millis(300));
            };
            let _ = std::thread::spawn(goodbye).join();
        }
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn wake(&self) {
        (self.options.wake)();
    }

    fn set(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.lock());
        self.wake();
    }
}

/// One turn per code, until the app closes.
async fn run(inner: Arc<Inner>) {
    loop {
        let stop = CancellationToken::new();
        inner.set(|s| {
            s.phase = Phase::Starting;
            s.code = None;
            s.stop = stop.clone();
            s.rotate = false;
        });
        tokio::select! {
            () = one_code(&inner) => {}
            () = stop.cancelled() => {}
        }
        // `one_code` has been dropped, which closed the connection.
        let rotate = inner.lock().rotate;
        inner.set(|s| {
            s.link = None;
            s.since = None;
            s.code = None;
            s.knock = None;
            s.watched = None;
            s.prompts.clear();
            s.grants.clear();
            s.access = Access {
                mode: s.access.mode,
                ..Access::default()
            };
            s.phase = if rotate { Phase::Starting } else { Phase::Ended };
        });
        keep_record(&inner).await;
        if !rotate {
            inner.again.notified().await;
        }
    }
}

/// Saves the list of what happened, if anything did.
async fn keep_record(inner: &Arc<Inner>) {
    let (session, entries) = {
        let state = inner.lock();
        (state.session.clone(), state.feed.entries())
    };
    if let Some(session) = session.filter(|s| s.dir.is_dir() && !entries.is_empty()) {
        let _ = spawn_blocking(move || report::write(&session.dir, &entries, &session.changes())).await;
    }
}

/// Clears out old sessions and finds the newest one with something to undo.
fn earlier_session(data_dir: &std::path::Path) -> Option<Earlier> {
    let mut sessions: Vec<PathBuf> = std::fs::read_dir(data_dir.join("sessions"))
        .ok()?
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.is_dir())
        .collect();
    sessions.sort();
    let mut found = None;
    for dir in sessions.into_iter().rev() {
        let changed = std::fs::metadata(dir.join("changes.jsonl"))
            .and_then(|m| m.modified())
            .ok()?;
        if changed.elapsed().is_ok_and(|age| age > KEEP) {
            let _ = std::fs::remove_dir_all(&dir);
        } else if found.is_none() {
            let changes = Journal::open(&dir, Stop::default()).map_or(0, |j| j.active().count());
            let day = chrono::DateTime::<chrono::Local>::from(changed)
                .format("%B %-d")
                .to_string();
            found = (changes > 0).then(|| Earlier::new(dir, day, changes));
        }
    }
    found
}

fn summary(report: &UndoReport) -> String {
    let count = report.restored.len();
    let mut text = format!("Undid {count} change{}.", if count == 1 { "" } else { "s" });
    if !report.skipped.is_empty() {
        let shown: Vec<String> = report.skipped.iter().take(3).map(|s| clean::truncate(s, 160)).collect();
        let more = if report.skipped.len() > 3 { ", and others" } else { "" };
        text.push_str(&format!(
            " {} could not be undone: {}{more}.",
            report.skipped.len(),
            shown.join("; ")
        ));
    }
    text
}

async fn one_code(inner: &Arc<Inner>) {
    let code = Code::random();
    let stretched = code.clone();
    let Ok(keys) = spawn_blocking(move || stretched.stretch()).await else {
        return;
    };
    let endpoint = loop {
        match net::friend_endpoint(&keys, inner.options.route).await {
            Ok(endpoint) => break endpoint,
            Err(error) => {
                tracing::warn!("{error}");
                let why = trouble::explain().await;
                inner.set(|s| s.phase = Phase::Offline { why });
                sleep(Duration::from_secs(4)).await;
            }
        }
    };
    let endpoint = CloseOnDrop(endpoint, inner.closing.clone());
    // The helper finds this PC through its relay, so wait until it has one.
    while timeout(Duration::from_secs(10), endpoint.0.online()).await.is_err() {
        let why = trouble::explain().await;
        inner.set(|s| s.phase = Phase::Offline { why });
    }

    let dir = inner
        .options
        .data_dir
        .join("sessions")
        .join(chrono::Local::now().format("%Y-%m-%d %H-%M-%S").to_string());
    let session = Arc::new(Session {
        inner: Arc::clone(inner),
        dir,
        journal: Mutex::new(None),
        undoable: AtomicUsize::new(0),
        stop: Stop::default(),
        guesses: AtomicUsize::new(0),
        shell: Shell::new(inner.options.start_dir.clone()),
        #[cfg(windows)]
        admin: crate::admin::Keeper::default(),
        door: Arc::default(),
        guest: Mutex::new(None),
    });
    let look_back = Arc::clone(inner);
    let earlier = spawn_blocking(move || earlier_session(&look_back.options.data_dir))
        .await
        .ok()
        .flatten();
    inner.set(|s| {
        s.earlier = earlier;
        s.phase = Phase::Waiting;
        s.code = Some(code.as_str().to_owned());
        s.feed = Feed::default();
        s.commands = 0;
        s.session = Some(Arc::clone(&session));
    });

    let mut visitors = JoinSet::new();
    loop {
        tokio::select! {
            incoming = endpoint.0.accept() => {
                let Some(incoming) = incoming else { return };
                if visitors.len() >= MAX_VISITORS {
                    incoming.refuse();
                } else {
                    visitors.spawn(visit(Arc::clone(&session), keys.clone(), incoming));
                }
            }
            Some(_) = visitors.join_next() => {}
        }
    }
}

/// Says goodbye properly even when its owner is cancelled.
struct CloseOnDrop(Endpoint, TaskTracker);

impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        let endpoint = self.0.clone();
        self.1.spawn(async move { endpoint.close().await });
    }
}

/// Closes the connection with a reason when a visit ends for any cause.
struct Goodbye {
    connection: Connection,
    code: u32,
}

impl Drop for Goodbye {
    fn drop(&mut self) {
        self.connection.close(VarInt::from_u32(self.code), b"");
    }
}

/// One incoming connection, from handshake to goodbye.
async fn visit(session: Arc<Session>, keys: PairingKeys, incoming: Incoming) {
    let Ok(accepting) = incoming.accept() else { return };
    let Ok(Ok(connection)) = timeout(STEP, accepting).await else {
        return;
    };
    let mut goodbye = Goodbye {
        connection: connection.clone(),
        code: close::BAD_CODE,
    };
    let Ok(channel) = net::channel_value(&connection) else {
        return;
    };
    let Ok(Ok((mut send, mut recv))) = timeout(STEP, connection.accept_bi()).await else {
        return;
    };
    let id = connection.remote_id();
    let resumed = session.may_resume(id);
    // One stranger at a time gets as far as a matching number, and holds this
    // place until the friend has decided.
    let admit = || match resumed {
        true => Ok(None),
        false if session.is_occupied() => Err(close::BUSY),
        false => Arc::clone(&session.door)
            .try_lock_owned()
            .map(Some)
            .map_err(|_| close::BUSY),
    };
    let (verified, place) = match handshake::as_friend(&mut recv, &mut send, &keys, &channel, admit).await {
        Ok(verified) => verified,
        Err(error) => {
            if matches!(error, HandshakeError::Abandoned) && !resumed {
                session.count_guess();
            }
            if matches!(error, HandshakeError::Refused(close::VERSION)) {
                let text = "Your helper has a different version of Deskside. Both of you need the newest one.";
                session.inner.set(|s| s.notice = Some(text.into()));
            }
            goodbye.code = error.close_code();
            settle(&mut send).await;
            return;
        }
    };
    goodbye.code = close::STOPPED_BY_FRIEND;

    if !resumed {
        match session.knock(&connection, &mut send, &verified).await {
            Decision::Allowed => {}
            Decision::Declined => {
                goodbye.code = close::DECLINED;
                let _ = frame::write(&mut send, &Welcome::Refused { code: close::DECLINED }).await;
                settle(&mut send).await;
                drop(goodbye);
                // An unwanted visitor had the code, so it is no longer good.
                let stop = {
                    let mut state = session.inner.lock();
                    state.rotate = true;
                    state.stop.clone()
                };
                stop.cancel();
                return;
            }
            Decision::Gone => {
                goodbye.code = close::NO_ANSWER;
                session.count_guess();
                return;
            }
        }
    }
    let name = verified.name;
    if let Err(error) = session.open_journal() {
        session.inner.set(|s| s.notice = Some(error.message));
        return;
    }
    session.welcome(id, &name, &connection);
    drop(place);
    let _awake = Awake::new();
    net::open_up(&connection);
    let accepted = Accepted {
        computer_name: computer_name(),
        app_version: env!("CARGO_PKG_VERSION").into(),
        access: session.inner.lock().access,
        resumed,
    };
    if frame::write(&mut send, &Welcome::Accepted(accepted)).await.is_ok() {
        let _ = send.finish();
    }

    let reason = serve(&session, &connection).await;
    if !session.is_current(&connection) {
        return; // a newer connection from the same helper took over
    }
    let left = matches!(&reason, ConnectionError::ApplicationClosed(c) if c.error_code == VarInt::from_u32(close::HELPER_LEFT));
    desktop::release_all();
    if !left {
        session.lost();
        // Give up this place as soon as the helper is back, or many short
        // drops in a row would fill the house with ghosts.
        let since = Instant::now();
        while since.elapsed() < RESUME {
            sleep(Duration::from_secs(1)).await;
            if !session.is_current(&connection) {
                return;
            }
        }
    }
    session.farewell(&name);
}

/// Handles requests until the connection ends.
async fn serve(session: &Arc<Session>, connection: &Connection) -> ConnectionError {
    let mut requests = JoinSet::new();
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            stream = connection.accept_bi() => match stream {
                Ok((send, recv)) => {
                    requests.spawn(answer(Arc::clone(session), send, recv));
                }
                Err(reason) => {
                    if !matches!(reason, ConnectionError::ApplicationClosed(_)) {
                        // Each request notices the loss by itself. Commands
                        // carry on, so a short Wi-Fi drop does not break an
                        // installer half-way.
                        requests.detach_all();
                    }
                    return reason;
                }
            },
            Some(_) = requests.join_next() => {}
            _ = tick.tick() => {
                let link = net::link(connection);
                let changed = {
                    let mut state = session.inner.lock();
                    let changed = state.link.map(|l| l.direct) != link.map(|l| l.direct) || state.watched.is_some();
                    state.link = link;
                    changed
                };
                if changed {
                    session.inner.wake();
                }
            }
        }
    }
}

/// Waits briefly so the last message arrives before the connection closes.
async fn settle(send: &mut SendStream) {
    let _ = send.finish();
    let _ = timeout(Duration::from_secs(1), send.stopped()).await;
}

/// Tells blocking work what to do when its request goes away.
#[derive(Default)]
struct Fate {
    cancel: AtomicBool,
    leave: AtomicBool,
}

impl Fate {
    fn wish(&self) -> Wish {
        if self.leave.load(Ordering::Relaxed) {
            Wish::Leave
        } else if self.cancel.load(Ordering::Relaxed) {
            Wish::Stop
        } else {
            Wish::Continue
        }
    }
}

struct CancelOnDrop(Arc<Fate>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel.store(true, Ordering::Relaxed);
    }
}

/// One request on its own stream.
async fn answer(session: Arc<Session>, mut send: SendStream, mut recv: RecvStream) {
    let envelope: Envelope = match timeout(STEP, frame::read(&mut recv)).await {
        Ok(Ok(envelope)) => envelope,
        _ => return,
    };
    if matches!(envelope.request, Request::Screenshot { live: true, .. }) {
        // The live view is a nicety. What Claude waits for goes first.
        let _ = send.set_priority(-1);
    }
    let (progress, mut updates) = mpsc::channel(32);
    let cancel = CancelOnDrop(Arc::default());
    let fate = Arc::clone(&cancel.0);
    let mut gone = std::pin::pin!(send.stopped());
    let result = {
        let mut work = std::pin::pin!(session.perform(envelope, recv, progress, fate));
        loop {
            tokio::select! {
                result = &mut work => break result,
                Some(update) = updates.recv() => {
                    if frame::write(&mut send, &update).await.is_err() {
                        return;
                    }
                }
                // The helper cancelled, or the connection is gone.
                end = &mut gone => {
                    if end.is_err() {
                        cancel.0.leave.store(true, Ordering::Relaxed);
                    }
                    return;
                }
            }
        }
    };
    let (outcome, body) = match result {
        Ok(Success { data, body }) => (Outcome::Ok { data }, body),
        Err(fail) => (fail.into(), Body::None),
    };
    let done = Reply::Done {
        outcome,
        body_len: body.size(),
    };
    match frame::write(&mut send, &done).await {
        Ok(()) => {}
        Err(FrameError::TooLarge(_)) => {
            let fail = Fail::error("the result is too large to send in one piece; ask for a smaller part");
            let _ = frame::write(
                &mut send,
                &Reply::Done {
                    outcome: fail.into(),
                    body_len: 0,
                },
            )
            .await;
            settle(&mut send).await;
            return;
        }
        Err(_) => return,
    }
    let sent = match body {
        Body::None => true,
        Body::Bytes(bytes) => send.write_all(&bytes).await.is_ok(),
        Body::File { file, len } => {
            let mut file = tokio::fs::File::from_std(file).take(len);
            tokio::io::copy(&mut file, &mut send).await.is_ok_and(|n| n == len)
        }
    };
    if sent {
        let _ = send.finish();
        // Keep the stream alive until everything has been received.
        let _ = timeout(Duration::from_secs(60), send.stopped()).await;
    }
}

enum Decision {
    Allowed,
    Declined,
    Gone,
}

impl Session {
    fn guest(&self) -> MutexGuard<'_, Option<Guest>> {
        self.guest.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The approved helper may return after a dropped connection.
    fn may_resume(&self, id: EndpointId) -> bool {
        self.guest()
            .as_ref()
            .is_some_and(|g| g.id == id && g.lost.is_none_or(|t| t.elapsed() < RESUME))
    }

    fn is_occupied(&self) -> bool {
        self.guest().as_ref().is_some_and(|g| g.lost.is_none())
    }

    fn is_current(&self, connection: &Connection) -> bool {
        self.guest()
            .as_ref()
            .is_some_and(|g| g.connection.stable_id() == connection.stable_id())
    }

    /// Someone who has the code could connect again and again until the
    /// matching number happens to fit, so after a few times it is replaced.
    fn count_guess(&self) {
        if self.guesses.fetch_add(1, Ordering::Relaxed) + 1 < GUESSES {
            return;
        }
        let stop = {
            let mut state = self.inner.lock();
            state.rotate = true;
            state.notice = Some(
                "Someone tried to connect several times. Here are new words. Send them only to your helper.".into(),
            );
            state.stop.clone()
        };
        stop.cancel();
    }

    async fn knock(&self, connection: &Connection, send: &mut SendStream, who: &handshake::Verified) -> Decision {
        let (reply, answer) = oneshot::channel();
        self.inner.set(|s| {
            s.phase = Phase::Knocking {
                name: who.name.clone(),
                number: who.number.clone(),
            };
            s.knock = Some(reply);
        });
        let decision = async {
            if frame::write(send, &Welcome::WaitingForFriend).await.is_err() {
                return Decision::Gone;
            }
            tokio::select! {
                choice = answer => match choice {
                    Ok(Some(_)) => Decision::Allowed,
                    Ok(None) => Decision::Declined,
                    Err(_) => Decision::Gone,
                },
                _ = connection.closed() => Decision::Gone,
                () = sleep(PATIENCE) => Decision::Gone,
            }
        }
        .await;
        if matches!(decision, Decision::Gone) {
            self.inner.set(|s| {
                s.knock = None;
                s.phase = Phase::Waiting;
            });
        }
        decision
    }

    fn welcome(&self, id: EndpointId, name: &str, connection: &Connection) {
        let old = self.guest().replace(Guest {
            id,
            name: name.to_owned(),
            connection: connection.clone(),
            lost: None,
        });
        if let Some(old) = old {
            old.connection.close(VarInt::from_u32(close::HELPER_LEFT), b"");
        }
        self.inner.set(|s| {
            s.phase = Phase::Connected { name: name.to_owned() };
            s.since.get_or_insert_with(Instant::now);
            s.link = net::link(connection);
        });
    }

    fn lost(&self) {
        let name = {
            let mut guest = self.guest();
            let Some(guest) = guest.as_mut() else { return };
            guest.lost = Some(Instant::now());
            guest.name.clone()
        };
        self.inner.set(|s| {
            s.phase = Phase::Interrupted { name };
            s.link = None;
            s.watched = None;
        });
    }

    fn farewell(&self, name: &str) {
        *self.guest() = None;
        self.shell.stop_all();
        #[cfg(windows)]
        self.admin.close();
        self.inner.set(|s| {
            s.phase = Phase::Left { name: name.to_owned() };
            s.link = None;
            s.since = None;
            s.watched = None;
            s.grants.clear();
            s.access.control = false;
        });
    }

    /// The journal is created with the first approved helper, so that opening
    /// and closing the app leaves nothing behind.
    fn open_journal(&self) -> Result<()> {
        let mut journal = self.journal.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if journal.is_none() {
            *journal = Some(Journal::open(&self.dir, self.stop.clone())?);
        }
        Ok(())
    }

    fn with_journal<T>(&self, work: impl FnOnce(&mut Journal) -> Result<T>) -> Result<T> {
        let mut journal = self.journal.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        work(
            journal
                .as_mut()
                .ok_or_else(|| Fail::error("the session has not started"))?,
        )
    }

    /// Like [`Self::with_journal`], but not once the session was stopped,
    /// even if this was already waiting for its turn.
    fn change<T>(&self, work: impl FnOnce(&mut Journal) -> Result<T>) -> Result<T> {
        self.with_journal(|journal| {
            self.stop.check()?;
            work(journal)
        })
    }

    fn undoable(&self) -> usize {
        // Called on every redraw: never wait for a long copy.
        if let Ok(journal) = self.journal.try_lock() {
            self.undoable
                .store(journal.as_ref().map_or(0, |j| j.active().count()), Ordering::Relaxed);
        }
        self.undoable.load(Ordering::Relaxed)
    }

    fn changes(&self) -> Vec<String> {
        self.with_journal(|j| Ok(j.active().map(crate::journal::Change::describe).collect()))
            .unwrap_or_default()
    }

    fn undo(&self, change: Option<u64>) -> Result<UndoReport> {
        self.with_journal(|j| j.undo(change))
    }

    /// Checks, asks if needed, then does it.
    async fn perform(
        self: &Arc<Self>,
        envelope: Envelope,
        body: RecvStream,
        progress: mpsc::Sender<Reply>,
        fate: Arc<Fate>,
    ) -> Result<Success> {
        let Envelope { request, body_len } = envelope;
        let live = matches!(request, Request::Screenshot { live: true, .. });
        if live {
            self.inner.lock().watched = Some(Instant::now());
        }
        // Refuse protected files before bothering the friend about them. This
        // may look through a whole folder, so it runs off the network threads.
        let raw = request.clone();
        let plan = self.blocking(move |s| act::plan(raw, &s.shell.cwd())).await;
        // The friend's list shows full paths, as they will really be used.
        let shown = plan.as_ref().map_or(&request, |plan| &plan.request);
        let ticket = (!live).then(|| Ticket::new(&self.inner, shown));
        let result = match plan {
            Ok(plan) => {
                self.checked(plan, body_len, body, progress, fate, ticket.as_ref())
                    .await
            }
            Err(fail) => Err(fail),
        };
        if let Some(ticket) = ticket {
            ticket.finish(match &result {
                Ok(_) => Status::Done,
                Err(f) if f.kind == FailKind::Declined => Status::Declined,
                Err(f) if f.kind == FailKind::Stopped => Status::Stopped,
                Err(f) => Status::Failed(clean::line(&f.message, 200)),
            });
        }
        result
    }

    async fn checked(
        self: &Arc<Self>,
        plan: act::Plan,
        body_len: u64,
        body: RecvStream,
        progress: mpsc::Sender<Reply>,
        fate: Arc<Fate>,
        ticket: Option<&Ticket>,
    ) -> Result<Success> {
        let verdict = |s: &State| risk::judge(&plan.request, s.access, &s.grants, plan.effect, plan.found);
        let first = verdict(&self.inner.lock());
        match first {
            Verdict::Run => {}
            Verdict::Refuse(fail) => return Err(fail),
            Verdict::Ask { kind, always, lasting } => {
                if let Some(ticket) = ticket {
                    ticket.set(Status::Waiting);
                }
                let _ = progress
                    .send(Reply::WaitingForFriend {
                        what: risk::describe(&plan.request),
                    })
                    .await;
                // One Yes covers the mouse and keyboard, so ask about that and
                // not about a single click.
                let control = kind == Kind::Control;
                let ask = Ask::Approve {
                    title: if control {
                        "Let Claude use your mouse and keyboard?".into()
                    } else {
                        clean::line(&risk::describe(&plan.request), 300)
                    },
                    detail: if control {
                        None
                    } else {
                        act::detail(&plan.request, body_len)
                    },
                    why: act::reason(&plan.request),
                    kind,
                    always,
                    lasting: lasting.is_some(),
                };
                match self.ask(ask).await? {
                    Answer::Yes | Answer::YesToAll if control => self.inner.set(|s| s.access.control = true),
                    Answer::Yes | Answer::Choice(_) => {}
                    Answer::YesToAll => self
                        .inner
                        .set(|s| lasting.into_iter().for_each(|topic| s.grants.allow(topic))),
                    Answer::No => return Err(Fail::new(FailKind::Declined, "your friend said no to this")),
                }
                // The friend may have switched to "Just look" in the meantime.
                if let Verdict::Refuse(fail) = verdict(&self.inner.lock()) {
                    return Err(fail);
                }
                if let Some(ticket) = ticket {
                    ticket.set(Status::Working);
                }
            }
        }
        match plan.request {
            Request::Ask { question, choices } => {
                let choices: Vec<String> = choices
                    .iter()
                    .take(limits::CHOICES)
                    .map(|c| clean::line(c, limits::CHOICE))
                    .filter(|c| !c.is_empty())
                    .collect();
                if choices.len() < 2 {
                    return Err(Fail::error("give the friend at least two choices"));
                }
                let _ = progress
                    .send(Reply::WaitingForFriend {
                        what: "a question".into(),
                    })
                    .await;
                let text = clean::truncate(&clean::text(&question), limits::MESSAGE);
                match self
                    .ask(Ask::Question {
                        text,
                        choices: choices.clone(),
                    })
                    .await?
                {
                    Answer::Choice(i) if i < choices.len() => {
                        Ok(Success::json(serde_json::json!({ "choice": choices[i], "index": i })))
                    }
                    _ => Err(Fail::new(
                        FailKind::Declined,
                        "your friend closed the question without answering",
                    )),
                }
            }
            Request::Tell { .. } => Ok(Success::text("shown in the friend's window")),
            Request::WriteFile { path, overwrite } => {
                if body_len > limits::BODY {
                    return Err(Fail::error("the file is too large to send"));
                }
                let temporary = self.receive(body, body_len, &progress).await?;
                self.blocking(move |s| {
                    let path = std::path::Path::new(&path);
                    let id = s.change(|j| j.place(temporary.path(), path, overwrite))?;
                    Ok(Success::json(
                        serde_json::json!({ "text": format!("wrote {}", path.display()), "change": id }),
                    ))
                })
                .await
            }
            Request::Download {
                url,
                path,
                sha256,
                overwrite,
            } => {
                let temporary = act::download(&url, &self.temp()?, sha256.as_deref(), &progress).await?;
                self.blocking(move |s| {
                    let path = std::path::Path::new(&path);
                    let id = s.change(|j| j.place(temporary.path(), path, overwrite))?;
                    act::mark_from_internet(path);
                    Ok(Success::json(serde_json::json!({
                        "text": format!("saved {} ({}, sha256 {})", path.display(), crate::look::size(temporary.len), temporary.sha256),
                        "change": id,
                    })))
                })
                .await
            }
            request => {
                let counts = matches!(request, Request::RunCommand { .. });
                let result = self.blocking(move |s| s.act(request, &progress, &fate)).await;
                if counts {
                    self.inner.lock().commands += 1;
                }
                result
            }
        }
    }

    async fn blocking<T: Send + 'static>(
        self: &Arc<Self>,
        work: impl FnOnce(&Self) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let session = Arc::clone(self);
        spawn_blocking(move || work(&session))
            .await
            .map_err(|_| Fail::error("Deskside hit an internal error doing this"))?
    }

    /// The parts that need the shell, the journal or the desktop.
    fn act(&self, request: Request, progress: &mpsc::Sender<Reply>, fate: &Fate) -> Result<Success> {
        match request {
            Request::RunCommand {
                command,
                cwd,
                timeout_secs,
                background,
                admin,
                ..
            } => {
                let folder = cwd.map(PathBuf::from);
                #[cfg(not(windows))]
                if admin {
                    return Err(Fail::error("administrator commands only work on Windows"));
                }
                #[cfg(windows)]
                if admin {
                    return act::run_as_admin(
                        &self.admin,
                        &command,
                        &folder.unwrap_or_else(|| self.shell.cwd()),
                        timeout_secs,
                        // Like other commands, it carries on through a lost
                        // connection, but not through Stop.
                        &|| self.stop.check().is_err() || fate.wish() == Wish::Stop,
                        |line| {
                            let _ = progress.try_send(Reply::Progress { text: line });
                        },
                    );
                }
                let running = self.shell.start(&command, folder)?;
                let _ = progress.try_send(Reply::Started { job: running.id });
                if background {
                    return Ok(Success::json(
                        serde_json::json!({ "job": running.id, "text": "running in the background" }),
                    ));
                }
                let finished = self
                    .shell
                    .wait(&running, timeout_secs.map(Duration::from_secs), |line| {
                        if !line.is_empty() {
                            let _ = progress.try_send(Reply::Progress { text: line });
                        }
                        fate.wish()
                    })?;
                Ok(Success::json(serde_json::json!({
                    "text": finished.output,
                    "exit_code": finished.exit_code,
                    "folder": self.shell.cwd(),
                })))
            }
            Request::JobOutput { job } => {
                let finished = self.shell.peek(job)?;
                Ok(Success::json(
                    serde_json::json!({ "text": finished.output, "exit_code": finished.exit_code, "running": finished.running }),
                ))
            }
            Request::StopJob { job } => self.shell.stop(job).map(|()| Success::text("stopped")),
            Request::SystemInfo => act::system_info(&self.shell),
            Request::Undo { change } => {
                let report = self.change(|j| j.undo_for_claude(change))?;
                Ok(Success::json(
                    serde_json::json!({ "restored": report.restored, "skipped": report.skipped }),
                ))
            }
            Request::Changes => self.with_journal(|j| {
                let list: Vec<_> = j
                    .active()
                    .map(|c| serde_json::json!({ "change": c.id, "what": c.describe() }))
                    .collect();
                Ok(Success::json(serde_json::json!({ "changes": list })))
            }),
            other => self.with_journal_or_look(other),
        }
    }

    fn with_journal_or_look(&self, request: Request) -> Result<Success> {
        let slow = self.inner.lock().link.is_some_and(|l| !l.direct);
        match act::look(&request, slow) {
            Some(result) => result,
            None => self.change(|j| act::change(&request, j)),
        }
    }

    /// Puts a prompt in the friend's window and waits for the click.
    async fn ask(&self, ask: Ask) -> Result<Answer> {
        let (reply, answer) = oneshot::channel();
        self.inner.set(|s| {
            let id = s.next_prompt;
            s.next_prompt += 1;
            s.prompts.push_back(Pending {
                prompt: Prompt { id, ask },
                reply,
            });
        });
        match timeout(PATIENCE, answer).await {
            Ok(Ok(answer)) => Ok(answer),
            Ok(Err(_)) => Err(Fail::new(FailKind::Stopped, "your friend ended the session")),
            Err(_) => Err(Fail::new(
                FailKind::TimedOut,
                "your friend did not answer within five minutes; they may be away",
            )),
        }
    }

    /// Receives a file into the session's own folder first.
    async fn receive(&self, mut body: RecvStream, len: u64, progress: &mpsc::Sender<Reply>) -> Result<act::Temporary> {
        let mut file = act::Temporary::create(&self.temp()?)?;
        let mut left = len;
        let mut last = Instant::now();
        while left > 0 {
            let chunk = body
                .read_chunk(left.min(256 * 1024) as usize)
                .await
                .map_err(|e| Fail::error(format!("the transfer was interrupted: {e}")))?;
            let Some(chunk) = chunk else {
                return Err(Fail::error("the transfer ended early"));
            };
            file.write(&chunk)?;
            left -= chunk.len() as u64;
            if last.elapsed() > Duration::from_secs(1) {
                last = Instant::now();
                let _ = progress.try_send(Reply::Progress {
                    text: format!("{}%", 100 * (len - left) / len),
                });
            }
        }
        file.finish()
    }

    fn temp(&self) -> Result<PathBuf> {
        let dir = self.dir.join("incoming");
        std::fs::create_dir_all(&dir).map_err(|e| Fail::io(&dir, &e))?;
        Ok(dir)
    }
}

/// Keeps one feed entry truthful, even if its request is dropped half-way.
struct Ticket {
    inner: Arc<Inner>,
    id: u64,
    settled: AtomicBool,
}

impl Ticket {
    fn new(inner: &Arc<Inner>, request: &Request) -> Self {
        let id = inner.lock().feed.start(request);
        inner.wake();
        Self {
            inner: Arc::clone(inner),
            id,
            settled: AtomicBool::new(false),
        }
    }

    fn set(&self, status: Status) {
        self.inner.lock().feed.update(self.id, status);
        self.inner.wake();
    }

    fn finish(&self, status: Status) {
        self.settled.store(true, Ordering::Relaxed);
        self.set(status);
        self.log();
    }

    /// Adds the entry to a file next to the undo copies, so that the record
    /// survives even if the list in the window gets too long.
    fn log(&self) {
        let (line, session) = {
            let state = self.inner.lock();
            (state.feed.log_line(self.id), state.session.clone())
        };
        if let (Some(line), Some(session)) = (line, session) {
            let file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(session.dir.join("log.txt"));
            let _ = file.and_then(|mut f| std::io::Write::write_all(&mut f, line.as_bytes()));
        }
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        if !self.settled.load(Ordering::Relaxed) {
            self.set(Status::Stopped);
            self.log();
        }
    }
}

fn computer_name() -> String {
    let name = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_default();
    Some(clean::line(&name, 60))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "this PC".into())
}
