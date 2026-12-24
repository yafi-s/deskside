//! The helper's end of the connection.
//!
//! This side only ever dials and asks. Everything that comes back is treated
//! as untrusted: sizes are capped, text is cleaned, pictures are decoded and
//! encoded again before anything else sees them.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use deskside_core::code::{Code, PairingKeys};
use deskside_core::handshake::{self, HandshakeError};
use deskside_core::net::{self, Route};
use deskside_core::protocol::{ALPN, Accepted, Envelope, FailKind, Outcome, Reply, Request, close, limits};
use deskside_core::{clean, frame};
use iroh::Endpoint;
use iroh::endpoint::{Connection, ConnectionError, VarInt};
use serde_json::Value;
use tokio::sync::{mpsc, watch};
use tokio::time::{sleep, timeout};
use tokio_util::sync::CancellationToken;

/// Keep trying to find the friend's PC this long.
const DIAL: Duration = Duration::from_secs(60);
const REDIAL: Duration = Duration::from_secs(10 * 60);

/// Where things stand, for tool results and the live page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stage {
    Idle,
    /// Looking for the friend's PC.
    Dialing,
    /// The Allow prompt is on their screen, with this number.
    Asking {
        number: String,
    },
    Connected {
        computer: String,
    },
    /// Lost, and trying to get back.
    Reconnecting {
        computer: String,
    },
    Over {
        why: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub kind: Option<FailKind>,
    pub message: String,
}

impl Failure {
    /// A failure on our side. Its text may quote the other side, so it is
    /// cleaned like everything else.
    fn new(message: impl AsRef<str>) -> Self {
        Self {
            kind: None,
            message: clean::line(message.as_ref(), 400),
        }
    }
}

/// Why one attempt to connect did not work.
enum Dial {
    /// The network's fault; trying again may help.
    Dropped(Failure),
    /// A refusal, or nobody is there.
    Final(Failure),
}

/// A finished request.
pub struct Answer {
    pub data: Value,
    pub body: Vec<u8>,
}

/// Something that happened, for the live page.
#[derive(Debug, Clone)]
pub struct Event {
    pub id: u64,
    pub text: String,
    pub state: &'static str,
}

#[derive(Clone)]
pub struct Friend {
    inner: Arc<Inner>,
}

struct Inner {
    name: String,
    route: Route,
    stage: watch::Sender<Stage>,
    /// Belongs to the current attempt. An older attempt finds its own one
    /// cancelled and may no longer change anything here.
    attempt: Mutex<CancellationToken>,
    connection: Mutex<Option<Connection>>,
    events: Mutex<Vec<Event>>,
    accepted: Mutex<Option<Accepted>>,
    /// Fetched files are held in memory, so only one at a time.
    fetching: tokio::sync::Mutex<()>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Friend {
    pub fn new(name: String, route: Route) -> Self {
        Self {
            inner: Arc::new(Inner {
                name,
                route,
                stage: watch::Sender::new(Stage::Idle),
                attempt: Mutex::default(),
                connection: Mutex::default(),
                events: Mutex::default(),
                accepted: Mutex::default(),
                fetching: tokio::sync::Mutex::default(),
            }),
        }
    }

    pub fn stage(&self) -> Stage {
        self.inner.stage.borrow().clone()
    }

    pub fn watch(&self) -> watch::Receiver<Stage> {
        self.inner.stage.subscribe()
    }

    pub fn accepted(&self) -> Option<Accepted> {
        lock(&self.inner.accepted).clone()
    }

    pub fn events(&self) -> Vec<Event> {
        lock(&self.inner.events).clone()
    }

    pub fn network(&self) -> Option<net::Link> {
        lock(&self.inner.connection).as_ref().and_then(net::link)
    }

    /// Starts connecting in the background. Follow it with [`Self::watch`].
    /// A session that is only trying to reconnect gives way to the new code.
    pub fn connect(&self, code: Code) -> Result<(), Failure> {
        let mine = {
            let mut attempt = lock(&self.inner.attempt);
            if !matches!(
                self.stage(),
                Stage::Idle | Stage::Over { .. } | Stage::Reconnecting { .. }
            ) {
                return Err(Failure::new("already connected or connecting; disconnect first"));
            }
            attempt.cancel();
            *attempt = CancellationToken::new();
            *lock(&self.inner.connection) = None;
            self.inner.stage.send_replace(Stage::Dialing);
            attempt.clone()
        };
        let friend = self.clone();
        tokio::spawn(async move {
            let why = match friend.run(code, &mine).await {
                Ok(why) => why,
                Err(failure) => failure.message,
            };
            friend.if_current(&mine, || {
                *lock(&friend.inner.connection) = None;
                friend.inner.stage.send_replace(Stage::Over { why });
            });
        });
        Ok(())
    }

    /// Runs `change` unless a newer attempt has taken over.
    fn if_current(&self, mine: &CancellationToken, change: impl FnOnce()) {
        let _attempt = lock(&self.inner.attempt);
        if !mine.is_cancelled() {
            change();
        }
    }

    pub async fn disconnect(&self) {
        let connection = {
            let attempt = lock(&self.inner.attempt);
            let connection = lock(&self.inner.connection).take();
            // Close first: cancelling ends the task that holds the endpoint.
            if let Some(connection) = &connection {
                connection.close(VarInt::from_u32(close::HELPER_LEFT), b"");
            }
            attempt.cancel();
            self.inner.stage.send_replace(Stage::Over {
                why: "you disconnected".into(),
            });
            connection
        };
        if connection.is_some() {
            // `close` only queues the message.
            sleep(Duration::from_millis(300)).await;
        }
    }

    /// Dials, then keeps the session alive across dropped connections.
    async fn run(&self, code: Code, mine: &CancellationToken) -> Result<String, Failure> {
        let keys = tokio::task::spawn_blocking(move || code.stretch())
            .await
            .map_err(|_| Failure::new("could not prepare the code"))?;
        let endpoint = net::helper_endpoint(self.inner.route)
            .await
            .map_err(|e| Failure::new(e.to_string()))?;
        // Turn away anyone who finds this address, without replying.
        let door = endpoint.clone();
        let bouncer = tokio::spawn(async move {
            while let Some(incoming) = door.accept().await {
                incoming.ignore();
            }
        });
        let result = tokio::select! {
            result = self.keep_up(&endpoint, &keys, mine) => result,
            () = mine.cancelled() => Ok("you disconnected".into()),
        };
        bouncer.abort();
        endpoint.close().await;
        result
    }

    async fn keep_up(
        &self,
        endpoint: &Endpoint,
        keys: &PairingKeys,
        mine: &CancellationToken,
    ) -> Result<String, Failure> {
        let mut patience = DIAL;
        loop {
            let (connection, accepted) = match self.dial(endpoint, keys, patience, mine).await {
                Ok(connected) => connected,
                Err(failure) if patience == REDIAL => {
                    return Err(Failure::new(format!(
                        "the connection was lost and could not be restored: {}",
                        failure.message
                    )));
                }
                Err(failure) => return Err(failure),
            };
            let computer = accepted.computer_name.clone();
            self.if_current(mine, || {
                *lock(&self.inner.accepted) = Some(accepted);
                *lock(&self.inner.connection) = Some(connection.clone());
                self.inner.stage.send_replace(Stage::Connected {
                    computer: computer.clone(),
                });
            });
            let reason = connection.closed().await;
            if let ConnectionError::ApplicationClosed(closed) = &reason {
                return Ok(close::explain(closed.error_code.into_inner()).into());
            }
            tracing::info!("connection lost: {reason}");
            self.if_current(mine, || {
                *lock(&self.inner.connection) = None;
                self.inner.stage.send_replace(Stage::Reconnecting { computer });
            });
            patience = REDIAL;
        }
    }

    /// Finds the friend's PC, proves we know the code, and waits for Allow.
    async fn dial(
        &self,
        endpoint: &Endpoint,
        keys: &PairingKeys,
        patience: Duration,
        mine: &CancellationToken,
    ) -> Result<(Connection, Accepted), Failure> {
        let start = Instant::now();
        loop {
            match self
                .dial_once(endpoint, keys, patience.saturating_sub(start.elapsed()), mine)
                .await
            {
                // On a weak network the connection can drop again half-way
                // through. That is worth another try, a refusal is not.
                Err(Dial::Dropped(failure)) if start.elapsed() < patience => {
                    tracing::debug!("trying again: {}", failure.message);
                    sleep(Duration::from_millis(700)).await;
                }
                Err(Dial::Dropped(failure) | Dial::Final(failure)) => return Err(failure),
                Ok(connected) => return Ok(connected),
            }
        }
    }

    async fn dial_once(
        &self,
        endpoint: &Endpoint,
        keys: &PairingKeys,
        patience: Duration,
        mine: &CancellationToken,
    ) -> Result<(Connection, Accepted), Dial> {
        let friend = net::friend_id(keys);
        let returning = matches!(self.stage(), Stage::Reconnecting { .. });
        let start = Instant::now();
        let connection = loop {
            let left = patience.saturating_sub(start.elapsed());
            match timeout(left.min(Duration::from_secs(20)), endpoint.connect(friend, ALPN)).await {
                Ok(Ok(connection)) => break connection,
                Ok(Err(error)) => tracing::debug!("dial: {error:#}"),
                Err(_) => tracing::debug!("dial: timed out"),
            }
            if start.elapsed() >= patience {
                return Err(Dial::Final(Failure::new(
                    "nobody is waiting with that code. Check that your friend's Deskside window is open, that it shows this exact code, and that both of you are online.",
                )));
            }
            sleep(Duration::from_millis(700)).await;
        };
        let fail = |error: HandshakeError| {
            // The reason usually arrives as the close code of the connection.
            match (connection.close_reason(), &error) {
                // This code was accepted before, so now it only means that the
                // network got in the way.
                (Some(ConnectionError::ApplicationClosed(c)), _)
                    if returning && c.error_code == VarInt::from_u32(close::BAD_CODE) =>
                {
                    Dial::Dropped(Failure::new("the connection dropped while it was being set up"))
                }
                (Some(ConnectionError::ApplicationClosed(c)), _) => {
                    Dial::Final(Failure::new(close::explain(c.error_code.into_inner())))
                }
                (_, HandshakeError::Refused(_) | HandshakeError::BadProof) => {
                    Dial::Final(Failure::new(error.to_string()))
                }
                // The details could quote the other side, so they stay out.
                _ => Dial::Dropped(Failure::new("the connection dropped while it was being set up")),
            }
        };
        let dropped = |_| Dial::Dropped(Failure::new("the connection dropped while it was being set up"));
        let channel = net::channel_value(&connection).map_err(|_| dropped(()))?;
        let (mut send, mut recv) = connection.open_bi().await.map_err(|_| dropped(()))?;
        let number = handshake::as_helper(&mut recv, &mut send, keys, &channel, &self.inner.name)
            .await
            .map_err(fail)?;
        let accepted = handshake::decision(&mut recv, || {
            self.if_current(mine, || {
                self.inner.stage.send_replace(Stage::Asking { number: number.clone() });
            });
        })
        .await
        .map_err(fail)?;
        Ok((connection, accepted))
    }

    /// Runs one request. Dropping the future cancels it on the friend's PC.
    pub async fn ask(
        &self,
        request: Request,
        body: &[u8],
        progress: Option<mpsc::Sender<String>>,
    ) -> Result<Answer, Failure> {
        let connection = self.connection().await?;
        let _turn = match request {
            Request::FetchFile { .. } => Some(self.inner.fetching.lock().await),
            _ => None,
        };
        let ticket = self.note(&request);
        let result = self.exchange(&connection, request, body, progress).await;
        if let Some(ticket) = ticket {
            ticket.finish(match &result {
                Ok(_) => "done",
                Err(f) if f.kind == Some(FailKind::Declined) => "declined",
                Err(_) => "failed",
            });
        }
        result
    }

    async fn exchange(
        &self,
        connection: &Connection,
        request: Request,
        body: &[u8],
        progress: Option<mpsc::Sender<String>>,
    ) -> Result<Answer, Failure> {
        // Only these two kinds of request have a reason to return bytes.
        let largest = match request {
            Request::FetchFile { .. } => limits::BODY,
            Request::Screenshot { .. } | Request::ReadFile { .. } => limits::IMAGE,
            _ => 0,
        };
        let job = AtomicU64::new(0);
        let broken = |_: String| match (
            connection.close_reason(),
            Some(job.load(Ordering::Relaxed)).filter(|j| *j > 0),
        ) {
            (Some(ConnectionError::ApplicationClosed(c)), _) => Failure::new(close::explain(c.error_code.into_inner())),
            (_, Some(job)) => Failure::new(format!(
                "the connection to the friend's PC was lost, and Deskside is reconnecting. The command keeps running there: follow it with command_output and job {job}."
            )),
            (Some(_), None) => Failure::new(
                "the connection to the friend's PC was lost; Deskside is reconnecting, so try again shortly. If this was a change, check whether it happened first.",
            ),
            (None, None) => Failure::new("the friend's PC sent an answer that Deskside could not read"),
        };
        let (mut send, mut recv) = connection.open_bi().await.map_err(|e| broken(e.to_string()))?;
        let envelope = Envelope {
            request,
            body_len: body.len() as u64,
        };
        frame::write(&mut send, &envelope)
            .await
            .map_err(|e| broken(e.to_string()))?;
        // The body and the reply overlap: the friend may refuse early.
        let upload = async {
            if !body.is_empty() && send.write_all(body).await.is_err() {
                return;
            }
            let _ = send.finish();
        };
        let reply = async {
            loop {
                match frame::read::<_, Reply>(&mut recv)
                    .await
                    .map_err(|e| broken(e.to_string()))?
                {
                    Reply::WaitingForFriend { what } => {
                        if let Some(progress) = &progress {
                            let _ = progress.try_send(format!(
                                "waiting for your friend to answer: {}",
                                clean::line(&what, 200)
                            ));
                        }
                    }
                    Reply::Started { job: number } => job.store(number, Ordering::Relaxed),
                    Reply::Progress { text } => {
                        if let Some(progress) = &progress {
                            let _ = progress.try_send(clean::line(&text, 200));
                        }
                    }
                    Reply::Done {
                        outcome: Outcome::Failed { kind, message },
                        ..
                    } => {
                        return Err(Failure {
                            kind: Some(kind),
                            message: clean::truncate(&clean::text(&message), 30_000),
                        });
                    }
                    Reply::Done {
                        outcome: Outcome::Ok { data },
                        body_len,
                    } => {
                        let body = frame::read_body(&mut recv, body_len, largest)
                            .await
                            .map_err(|e| broken(e.to_string()))?;
                        return Ok(Answer {
                            data: clean::json(data),
                            body,
                        });
                    }
                }
            }
        };
        let (_, answer) = tokio::join!(upload, reply);
        answer
    }

    /// The live connection, waiting a little if it is being restored.
    async fn connection(&self) -> Result<Connection, Failure> {
        let mut stage = self.watch();
        let ready = timeout(
            Duration::from_secs(25),
            stage.wait_for(|s| !matches!(s, Stage::Reconnecting { .. })),
        )
        .await;
        drop(ready);
        if let Some(connection) = lock(&self.inner.connection).clone() {
            return Ok(connection);
        }
        Err(Failure::new(match self.stage() {
            Stage::Idle => {
                "not connected to anyone yet; ask the user for their friend's five-word code and call connect"
                    .to_owned()
            }
            Stage::Dialing => "still looking for the friend's PC; call connection_status to follow along".to_owned(),
            Stage::Asking { number } => format!("the friend has to click Allow first (matching number {number})"),
            Stage::Reconnecting { .. } => {
                "the friend's PC dropped off the network; still trying to get back".to_owned()
            }
            Stage::Over { why } => {
                format!("the session is over: {why}. When the user gives you a new code, call connect with it.")
            }
            Stage::Connected { .. } => "the connection is just being replaced; try again".to_owned(),
        }))
    }

    fn note(&self, request: &Request) -> Option<Ticket> {
        let text = match request {
            Request::Screenshot { live: true, .. } => return None,
            Request::RunCommand { command, .. } => command.clone(),
            other => serde_json::to_value(other).ok().map(summary)?,
        };
        let mut events = lock(&self.inner.events);
        let id = events.last().map_or(1, |e| e.id + 1);
        events.push(Event {
            id,
            text: clean::truncate(&clean::text(&text), 1_500),
            state: "working",
        });
        if events.len() > 1_000 {
            events.remove(0);
        }
        Some(Ticket {
            friend: self.clone(),
            id,
            settled: false,
        })
    }
}

/// `{"op":"list_dir","path":"C:\\x"}` becomes `list dir: C:\x`.
fn summary(value: Value) -> String {
    let op = value["op"].as_str().unwrap_or("").replace('_', " ");
    let detail: Vec<String> = [
        "path", "root", "pattern", "from", "to", "url", "target", "message", "question",
    ]
    .iter()
    .filter_map(|k| value[*k].as_str().map(str::to_owned))
    .collect();
    if detail.is_empty() {
        op
    } else {
        format!("{op}: {}", detail.join("  "))
    }
}

struct Ticket {
    friend: Friend,
    id: u64,
    settled: bool,
}

impl Ticket {
    fn set(&self, state: &'static str) {
        if let Some(event) = lock(&self.friend.inner.events)
            .iter_mut()
            .rev()
            .find(|e| e.id == self.id)
        {
            event.state = state;
        }
    }

    fn finish(mut self, state: &'static str) {
        self.settled = true;
        self.set(state);
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        if !self.settled {
            self.set("cancelled");
        }
    }
}
