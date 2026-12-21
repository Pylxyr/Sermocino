//! Reading Twitch events over an EventSub WebSocket.
//!
//! [`run`] keeps one session open until it is cancelled: it subscribes on
//! every new session, follows Twitch's `session_reconnect` to a new URL
//! without subscribing again, and after a drop connects from scratch with a
//! growing pause. The frames themselves are interpreted by the pure
//! [`session::Session`].

mod chat;
mod session;

use std::time::Duration;

use futures_util::StreamExt;
use thiserror::Error;
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep_until, timeout};
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};
use tokio_util::sync::CancellationToken;

use session::{Action, Session};

pub use chat::{CHAT_MESSAGE, ChatLine};

/// The state machine, for tests.
#[doc(hidden)]
pub mod testing {
    pub use super::session::{Action, Session};
}

/// Twitch's EventSub WebSocket. Twitch sends a keepalive after this many
/// quiet seconds (it allows 10 to 600); the shortest, plus
/// [`SessionConfig::keepalive_grace`], notices a lost connection within 20.
pub const EVENTSUB_URL: &str = "wss://eventsub.wss.twitch.tv/ws?keepalive_timeout_seconds=10";

/// One event Twitch sent for a subscription.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    /// The ID of the frame. Twitch resends a frame with the same ID when it
    /// isn't sure it arrived.
    pub message_id: String,
    /// For example `channel.chat.message`.
    pub subscription_type: String,
    /// The `event` object, as Twitch sent it.
    pub event: serde_json::Value,
}

/// What [`run`] reports while it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionEvent {
    /// Subscribed and reading events, after a start, a drop or a move.
    Connected,
    /// The connection dropped; the next try starts in `retry_in`.
    Reconnecting {
        attempt: u32,
        retry_in: Duration,
    },
    Notification(Notification),
}

/// Why creating the subscriptions failed.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SubscribeError {
    /// Twitch answered 401: the token is no longer valid.
    #[error("Twitch didn't accept the token")]
    Unauthorized,
    /// Twitch answered 403, usually because a scope is missing.
    #[error("Twitch refused the subscription: {0}")]
    Forbidden(String),
    /// Anything else, worth another try after a reconnect.
    #[error("{0}")]
    Other(String),
}

/// Creates the subscriptions for a new EventSub session.
pub trait Subscriber: Send + Sync {
    fn subscribe(
        &self,
        session_id: &str,
    ) -> impl Future<Output = Result<(), SubscribeError>> + Send;
}

/// Where to connect and how long to wait.
#[derive(Debug, Clone)]
pub struct SessionConfig {
    pub url: String,
    /// How long a new connection may take to open and send its welcome, and
    /// how long the subscriber may take to subscribe after it.
    pub welcome_timeout: Duration,
    /// Extra silence allowed on top of the keepalive Twitch promised.
    pub keepalive_grace: Duration,
    /// The pause before reconnect attempt `n` (from 1).
    pub backoff: fn(u32) -> Duration,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            url: EVENTSUB_URL.to_owned(),
            welcome_timeout: Duration::from_secs(10),
            keepalive_grace: Duration::from_secs(10),
            backoff,
        }
    }
}

/// The pause before reconnect attempt `attempt`: 1, 2, 4, 8 and 16 seconds,
/// then 30 seconds.
pub fn backoff(attempt: u32) -> Duration {
    match attempt {
        0..=5 => Duration::from_secs(1 << attempt.saturating_sub(1)),
        _ => Duration::from_secs(30),
    }
}

/// Why [`run`] ended on its own.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SessionError {
    #[error("Twitch no longer accepts the bot's sign-in. Sign in the bot again")]
    Unauthorized,
    #[error("Twitch refused to send chat ({0}). Sign in again to grant the missing permission")]
    MissingScope(String),
    #[error("Twitch ended the subscription ({0}). Sign in again, then start the bot")]
    Revoked(String),
}

/// Reads events until `cancel` fires (then `Ok`) or the session can't go on.
///
/// A drop, a close, a read error or a silence longer than the keepalive plus
/// [`SessionConfig::keepalive_grace`] reports [`SessionEvent::Reconnecting`]
/// and connects again from scratch after [`SessionConfig::backoff`].
pub async fn run(
    config: SessionConfig,
    subscriber: &impl Subscriber,
    events: mpsc::Sender<SessionEvent>,
    cancel: CancellationToken,
) -> Result<(), SessionError> {
    let mut session = Session::new();
    let mut attempt: u32 = 0;
    loop {
        if attempt > 0 {
            let retry_in = (config.backoff)(attempt);
            tracing::info!(attempt, ?retry_in, "reconnecting to EventSub");
            let reconnecting = SessionEvent::Reconnecting { attempt, retry_in };
            if emit(&events, &cancel, reconnecting).await.is_err() {
                return Ok(());
            }
            tokio::select! {
                () = cancel.cancelled() => return Ok(()),
                () = tokio::time::sleep(retry_in) => {}
            }
        }
        let mut connection = Connection {
            config: &config,
            session: &mut session,
            subscriber,
            events: &events,
            cancel: &cancel,
            connected: false,
        };
        match connection.serve().await {
            End::Stopped => return Ok(()),
            End::Failed(e) => return Err(e),
            End::Dropped if connection.connected => attempt = 1,
            End::Dropped => attempt = attempt.saturating_add(1),
        }
    }
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// How long a closing socket may take to finish its close handshake.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);

/// How one connection ended.
enum End {
    /// Dropped, silent, refused or unreachable: connect again from scratch.
    Dropped,
    /// Cancelled, or no one reads the events any more.
    Stopped,
    Failed(SessionError),
}

/// What happened while waiting.
enum Step {
    Cancelled,
    /// Nothing from Twitch in time.
    Silent,
    /// The socket opened from a `reconnect_url` sent no welcome in time.
    NextLate,
    /// From the socket in use.
    Current(Option<Result<Message, WsError>>),
    /// From the socket opened from a `reconnect_url`.
    Next(Option<Result<Message, WsError>>),
}

/// What an action left for [`Connection::serve`] to do.
enum Done {
    Nothing,
    Connected,
    MoveTo(String),
}

/// One connection from scratch, including the moves Twitch asks for.
struct Connection<'a, S> {
    config: &'a SessionConfig,
    session: &'a mut Session,
    subscriber: &'a S,
    events: &'a mpsc::Sender<SessionEvent>,
    cancel: &'a CancellationToken,
    /// Whether `Connected` was reported on this connection.
    connected: bool,
}

impl<S: Subscriber> Connection<'_, S> {
    async fn serve(&mut self) -> End {
        let mut current = match self.open(&self.config.url).await {
            Ok(socket) => socket,
            Err(end) => return end,
        };
        // False once `current` was opened from a `reconnect_url`.
        let mut fresh = true;
        let mut deadline = Instant::now() + self.config.welcome_timeout;
        let mut next: Option<Socket> = None;
        let mut next_deadline = deadline;
        loop {
            let moving = next.is_some();
            let step = tokio::select! {
                biased;
                () = self.cancel.cancelled() => Step::Cancelled,
                message = current.next() => Step::Current(message),
                message = next_message(&mut next) => Step::Next(message),
                () = sleep_until(deadline) => Step::Silent,
                () = sleep_until(next_deadline), if moving => Step::NextLate,
            };
            let (from_next, text) = match step {
                Step::Cancelled => return finish(End::Stopped, current, next).await,
                Step::Silent => {
                    tracing::warn!("EventSub went silent for longer than its keepalive");
                    return End::Dropped;
                }
                Step::NextLate => {
                    tracing::warn!("the new EventSub connection sent no welcome; starting over");
                    return End::Dropped;
                }
                Step::Current(Some(Ok(Message::Text(text)))) => (false, text),
                Step::Next(Some(Ok(Message::Text(text)))) => (true, text),
                Step::Current(ended @ (Some(Ok(Message::Close(_)) | Err(_)) | None)) => {
                    log_end("the EventSub connection", ended);
                    let Some(moved) = next.take() else {
                        return End::Dropped;
                    };
                    // Twitch closed the old socket first; the new one's
                    // welcome is still due.
                    (current, fresh, deadline) = (moved, false, next_deadline);
                    continue;
                }
                Step::Next(ended @ (Some(Ok(Message::Close(_)) | Err(_)) | None)) => {
                    log_end("the new EventSub connection", ended);
                    return End::Dropped;
                }
                // Pings are answered by tungstenite. They don't feed the
                // watchdog: only Twitch's own messages show the session works.
                Step::Current(Some(Ok(_))) | Step::Next(Some(Ok(_))) => continue,
            };

            let action = self.session.on_frame(text.as_str(), fresh && !from_next);
            if !from_next {
                deadline = self.watchdog();
            }
            match self.act(action).await {
                Err(end) => return finish(end, current, next).await,
                Ok(Done::Nothing) => {}
                Ok(Done::Connected) => {
                    if from_next && let Some(moved) = next.take() {
                        let old = std::mem::replace(&mut current, moved);
                        fresh = false;
                        deadline = self.watchdog();
                        tracing::info!("moved the EventSub session; closing the old connection");
                        let _ = timeout(CLOSE_TIMEOUT, close_frame(old)).await;
                    }
                }
                Ok(Done::MoveTo(url)) => {
                    if from_next || next.is_some() {
                        tracing::warn!("ignored a second move while moving the EventSub session");
                        continue;
                    }
                    match self.open(&url).await {
                        Ok(socket) => {
                            next = Some(socket);
                            next_deadline = Instant::now() + self.config.welcome_timeout;
                        }
                        Err(End::Dropped) => {
                            tracing::warn!("couldn't open the new EventSub URL; starting over");
                            return End::Dropped;
                        }
                        Err(end) => return finish(end, current, next).await,
                    }
                }
            }
        }
    }

    /// Carries out an action; `Err` ends this connection.
    async fn act(&mut self, action: Action) -> Result<Done, End> {
        match action {
            Action::Ignore => Ok(Done::Nothing),
            Action::Emit(SessionEvent::Connected) => {
                self.connected = true;
                self.emit(SessionEvent::Connected).await?;
                Ok(Done::Connected)
            }
            Action::Emit(event) => {
                self.emit(event).await?;
                Ok(Done::Nothing)
            }
            Action::Subscribe { session_id } => {
                // Twitch closes a session with no subscription after about
                // 10 s, and a hung request must not stall the loop.
                let limit = self.config.welcome_timeout;
                let subscribed = tokio::select! {
                    () = self.cancel.cancelled() => return Err(End::Stopped),
                    subscribed = timeout(limit, self.subscriber.subscribe(&session_id)) => {
                        subscribed.unwrap_or_else(|_| {
                            Err(SubscribeError::Other(format!("no answer within {limit:?}")))
                        })
                    }
                };
                match subscribed {
                    Ok(()) => {
                        tracing::info!(%session_id, "subscribed to EventSub");
                        self.connected = true;
                        self.emit(SessionEvent::Connected).await?;
                        Ok(Done::Connected)
                    }
                    Err(SubscribeError::Unauthorized) => {
                        Err(End::Failed(SessionError::Unauthorized))
                    }
                    Err(SubscribeError::Forbidden(text)) => {
                        Err(End::Failed(SessionError::MissingScope(text)))
                    }
                    Err(SubscribeError::Other(text)) => {
                        tracing::warn!(error = %text, "couldn't subscribe to EventSub; reconnecting");
                        Err(End::Dropped)
                    }
                }
            }
            Action::MoveTo { reconnect_url } => Ok(Done::MoveTo(reconnect_url)),
            Action::Fail(e) => Err(End::Failed(e)),
        }
    }

    /// Opens a WebSocket, giving up after the welcome timeout.
    async fn open(&self, url: &str) -> Result<Socket, End> {
        tokio::select! {
            () = self.cancel.cancelled() => Err(End::Stopped),
            opened = timeout(self.config.welcome_timeout, connect_async(url)) => match opened {
                Ok(Ok((socket, _response))) => Ok(socket),
                Ok(Err(e)) => {
                    tracing::warn!(error = %e, "couldn't connect to EventSub");
                    Err(End::Dropped)
                }
                Err(_) => {
                    tracing::warn!("connecting to EventSub timed out");
                    Err(End::Dropped)
                }
            },
        }
    }

    async fn emit(&self, event: SessionEvent) -> Result<(), End> {
        emit(self.events, self.cancel, event).await
    }

    /// When the socket in use counts as silent, from now.
    fn watchdog(&self) -> Instant {
        let keepalive = self
            .session
            .keepalive()
            .unwrap_or(self.config.welcome_timeout);
        Instant::now() + keepalive + self.config.keepalive_grace
    }
}

/// Sends an event, unless `cancel` fires first or no one reads them.
async fn emit(
    events: &mpsc::Sender<SessionEvent>,
    cancel: &CancellationToken,
    event: SessionEvent,
) -> Result<(), End> {
    tokio::select! {
        () = cancel.cancelled() => Err(End::Stopped),
        sent = events.send(event) => sent.map_err(|_| End::Stopped),
    }
}

/// Logs how a socket ended: a close frame, a read error or end of stream.
fn log_end(which: &str, ended: Option<Result<Message, WsError>>) {
    match ended {
        Some(Ok(Message::Close(frame))) => {
            let code = frame.as_ref().map(|f| u16::from(f.code));
            tracing::info!(?code, "Twitch closed {which}");
        }
        Some(Err(e)) => tracing::warn!(error = %e, "lost {which}"),
        _ => tracing::warn!("{which} ended"),
    }
}

async fn next_message(socket: &mut Option<Socket>) -> Option<Result<Message, WsError>> {
    match socket {
        Some(socket) => socket.next().await,
        None => std::future::pending().await,
    }
}

/// Closes the sockets of a connection that won't go on: each sends a close
/// frame and both together wait at most [`CLOSE_TIMEOUT`] for Twitch to close.
async fn finish(end: End, current: Socket, next: Option<Socket>) -> End {
    let close_both = async {
        tokio::join!(close(current), async {
            if let Some(next) = next {
                close(next).await;
            }
        })
    };
    let _ = timeout(CLOSE_TIMEOUT, close_both).await;
    end
}

/// Sends a close frame, then reads until the other side closes too.
async fn close(mut socket: Socket) {
    if socket.close(None).await.is_err() {
        return;
    }
    while let Some(Ok(_)) = socket.next().await {}
}

/// Sends a close frame without waiting for the answer.
async fn close_frame(mut socket: Socket) {
    let _ = socket.close(None).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lost_connection_is_noticed_within_20_seconds() {
        let config = SessionConfig::default();
        let (_, asked) = config
            .url
            .split_once("keepalive_timeout_seconds=")
            .expect("the URL asks for a keepalive");
        let keepalive = Duration::from_secs(asked.parse().unwrap());

        assert!(keepalive >= Duration::from_secs(10), "Twitch's least");
        assert!(keepalive + config.keepalive_grace <= Duration::from_secs(20));
    }
}
