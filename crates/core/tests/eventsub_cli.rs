//! The EventSub loop against the Twitch CLI's mock server. The CLI is
//! required: without it these tests fail. The one frame the CLI can't send,
//! a revocation, comes from a scripted socket.

mod support;

use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use sermocino_core::twitch::eventsub::{
    SessionConfig, SessionError, SessionEvent, SubscribeError, Subscriber, run,
};
use support::twitch_cli::{CLI_LOCK, CliSubscriber, TwitchCli};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;
use tokio_util::sync::CancellationToken;

const WELCOME: &str = include_str!("fixtures/eventsub/welcome.json");
const RECONNECT: &str = include_str!("fixtures/eventsub/session_reconnect.json");
const REVOCATION: &str = include_str!("fixtures/eventsub/revocation.json");

/// How long any one expected event may take to arrive.
const EVENT_TIMEOUT: Duration = Duration::from_secs(10);

/// The keepalive the CLI promises in its welcome.
const CLI_KEEPALIVE: Duration = Duration::from_secs(10);

fn config(cli: &TwitchCli) -> SessionConfig {
    SessionConfig {
        url: cli.ws_url(),
        welcome_timeout: Duration::from_secs(10),
        keepalive_grace: Duration::from_secs(10),
        backoff: |_| Duration::from_millis(50),
    }
}

/// `run` in the background.
struct Running {
    events: mpsc::Receiver<SessionEvent>,
    cancel: CancellationToken,
    task: JoinHandle<Result<(), SessionError>>,
}

impl Running {
    fn start(config: SessionConfig, subscriber: Arc<impl Subscriber + 'static>) -> Running {
        let (tx, events) = mpsc::channel(64);
        let cancel = CancellationToken::new();
        let token = cancel.clone();
        let task = tokio::spawn(async move { run(config, &*subscriber, tx, token).await });
        Running {
            events,
            cancel,
            task,
        }
    }

    /// The next event, failing the test if none comes in time.
    async fn next(&mut self) -> SessionEvent {
        tokio::time::timeout(EVENT_TIMEOUT, self.events.recv())
            .await
            .expect("an event in time")
            .expect("run is still going")
    }

    /// How `run` ended, failing the test if it doesn't end in `within`.
    async fn ended(&mut self, within: Duration) -> Result<(), SessionError> {
        tokio::time::timeout(within, &mut self.task)
            .await
            .expect("run to end in time")
            .expect("run not to panic")
    }

    async fn stop(mut self) {
        self.cancel.cancel();
        assert_eq!(self.ended(Duration::from_secs(3)).await, Ok(()));
    }
}

async fn expect_follow(running: &mut Running) {
    match running.next().await {
        SessionEvent::Notification(n) => assert_eq!(n.subscription_type, "channel.follow"),
        other => panic!("expected a channel.follow notification, got {other:?}"),
    }
}

#[tokio::test]
async fn connects_subscribes_and_delivers_events() {
    let _one_at_a_time = CLI_LOCK.lock().await;
    let cli = TwitchCli::start().await;
    let subscriber = Arc::new(CliSubscriber::new(&cli));
    let mut running = Running::start(config(&cli), Arc::clone(&subscriber));

    assert_eq!(running.next().await, SessionEvent::Connected);
    assert_eq!(subscriber.sessions().len(), 1);
    assert_eq!(subscriber.subscriptions().len(), 1);

    cli.trigger("channel.follow").await;
    expect_follow(&mut running).await;

    running.stop().await;
}

#[tokio::test]
async fn session_reconnect_keeps_the_subscription() {
    let _one_at_a_time = CLI_LOCK.lock().await;
    let cli = TwitchCli::start().await;
    let subscriber = Arc::new(CliSubscriber::new(&cli));
    let mut running = Running::start(config(&cli), Arc::clone(&subscriber));
    assert_eq!(running.next().await, SessionEvent::Connected);

    cli.reconnect().await;

    assert_eq!(running.next().await, SessionEvent::Connected);
    // The old socket is closed once the new one is welcomed.
    cli.wait_for_clients(1, EVENT_TIMEOUT).await;
    cli.trigger("channel.follow").await;
    expect_follow(&mut running).await;
    assert_eq!(subscriber.sessions().len(), 1);

    running.stop().await;
}

#[tokio::test]
async fn a_closed_session_reconnects_and_subscribes_again() {
    let _one_at_a_time = CLI_LOCK.lock().await;
    let cli = TwitchCli::start().await;
    let subscriber = Arc::new(CliSubscriber::new(&cli));
    let mut running = Running::start(config(&cli), Arc::clone(&subscriber));
    assert_eq!(running.next().await, SessionEvent::Connected);

    cli.close(&subscriber.sessions()[0], "4006").await;

    assert_eq!(
        running.next().await,
        SessionEvent::Reconnecting {
            attempt: 1,
            retry_in: Duration::from_millis(50)
        }
    );
    assert_eq!(running.next().await, SessionEvent::Connected);
    assert_eq!(subscriber.sessions().len(), 2);

    running.stop().await;
}

#[tokio::test]
async fn silence_trips_the_keepalive_watchdog() {
    let _one_at_a_time = CLI_LOCK.lock().await;
    let cli = TwitchCli::start().await;
    let subscriber = Arc::new(CliSubscriber::new(&cli));
    let config = SessionConfig {
        keepalive_grace: Duration::from_secs(1),
        ..config(&cli)
    };
    let mut running = Running::start(config, Arc::clone(&subscriber));
    assert_eq!(running.next().await, SessionEvent::Connected);

    let silenced = Instant::now();
    cli.keepalive(&subscriber.sessions()[0], false).await;

    let within = CLI_KEEPALIVE + Duration::from_secs(3);
    let event = tokio::time::timeout(within, running.events.recv())
        .await
        .expect("the watchdog to trip in time");
    assert!(
        matches!(event, Some(SessionEvent::Reconnecting { attempt: 1, .. })),
        "{event:?}"
    );
    assert!(silenced.elapsed() < within);
    assert_eq!(running.next().await, SessionEvent::Connected);

    running.stop().await;
}

/// Subscribes without asking anyone.
struct AlwaysSubscribed;

impl Subscriber for AlwaysSubscribed {
    async fn subscribe(&self, _session_id: &str) -> Result<(), SubscribeError> {
        Ok(())
    }
}

/// A subscribe request that never gets an answer.
struct NeverAnswers;

impl Subscriber for NeverAnswers {
    async fn subscribe(&self, _session_id: &str) -> Result<(), SubscribeError> {
        std::future::pending().await
    }
}

/// A hung subscribe request counts as a drop once the welcome timeout is up.
#[tokio::test]
async fn a_hung_subscribe_reconnects() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/ws", listener.local_addr().unwrap());
    let twitch = tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
                socket.send(Message::text(WELCOME)).await.unwrap();
                while let Some(Ok(_)) = socket.next().await {}
            });
        }
    });
    let welcome_timeout = Duration::from_secs(1);
    let config = SessionConfig {
        url,
        welcome_timeout,
        keepalive_grace: Duration::from_secs(10),
        backoff: |_| Duration::from_millis(50),
    };
    let started = Instant::now();
    let mut running = Running::start(config, Arc::new(NeverAnswers));

    assert_eq!(
        running.next().await,
        SessionEvent::Reconnecting {
            attempt: 1,
            retry_in: Duration::from_millis(50)
        }
    );
    assert!(started.elapsed() < welcome_timeout + Duration::from_secs(2));

    running.stop().await;
    twitch.abort();
}

/// The CLI can't send a `revocation` frame (its `websocket subscription`
/// command only changes the stored status), so a scripted socket sends
/// Twitch's example welcome and revocation instead.
#[tokio::test]
async fn revocation_ends_the_session() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/ws", listener.local_addr().unwrap());
    let twitch = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
        socket.send(Message::text(WELCOME)).await.unwrap();
        socket.send(Message::text(REVOCATION)).await.unwrap();
        // What the client sends until it closes.
        let mut received = Vec::new();
        while let Some(Ok(message)) = socket.next().await {
            received.push(message);
        }
        received
    });
    let config = SessionConfig {
        url,
        ..SessionConfig::default()
    };
    let mut running = Running::start(config, Arc::new(AlwaysSubscribed));

    assert_eq!(running.next().await, SessionEvent::Connected);
    assert_eq!(
        running.ended(EVENT_TIMEOUT).await,
        Err(SessionError::Revoked("authorization_revoked".into()))
    );
    let received = tokio::time::timeout(Duration::from_secs(3), twitch)
        .await
        .expect("the socket to close")
        .unwrap();
    assert!(
        matches!(received.last(), Some(Message::Close(_))),
        "{received:?}"
    );
}

/// The CLI's reconnect URL always works, so a scripted socket sends one that
/// doesn't: the loop starts over from the configured URL.
#[tokio::test]
async fn a_failed_move_starts_over() {
    let nowhere = {
        let unused = TcpListener::bind("127.0.0.1:0").await.unwrap();
        format!("ws://{}/ws", unused.local_addr().unwrap())
    };
    let reconnect = RECONNECT.replace("wss://eventsub.wss.twitch.tv?...", &nowhere);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/ws", listener.local_addr().unwrap());
    let twitch = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut first = tokio_tungstenite::accept_async(stream).await.unwrap();
        first.send(Message::text(WELCOME)).await.unwrap();
        first.send(Message::text(reconnect)).await.unwrap();
        let (stream, _) = listener.accept().await.unwrap();
        let mut second = tokio_tungstenite::accept_async(stream).await.unwrap();
        second.send(Message::text(WELCOME)).await.unwrap();
        while let Some(Ok(_)) = second.next().await {}
    });
    let config = SessionConfig {
        url,
        backoff: |_| Duration::from_millis(50),
        ..SessionConfig::default()
    };
    let mut running = Running::start(config, Arc::new(AlwaysSubscribed));

    assert_eq!(running.next().await, SessionEvent::Connected);
    assert_eq!(
        running.next().await,
        SessionEvent::Reconnecting {
            attempt: 1,
            retry_in: Duration::from_millis(50)
        }
    );
    assert_eq!(running.next().await, SessionEvent::Connected);

    running.stop().await;
    tokio::time::timeout(Duration::from_secs(3), twitch)
        .await
        .expect("the socket to close")
        .unwrap();
}

#[tokio::test]
async fn unauthorized_subscribe_ends_the_session() {
    let _one_at_a_time = CLI_LOCK.lock().await;
    let cli = TwitchCli::start().await;
    let subscriber = Arc::new(CliSubscriber::new(&cli));
    subscriber.answer_unauthorized();
    let mut running = Running::start(config(&cli), Arc::clone(&subscriber));

    assert_eq!(
        running.ended(EVENT_TIMEOUT).await,
        Err(SessionError::Unauthorized)
    );
    assert_eq!(running.events.try_recv().ok(), None, "nothing was reported");
    assert_eq!(subscriber.sessions().len(), 1);
}

#[tokio::test]
async fn cancel_closes_the_socket() {
    let _one_at_a_time = CLI_LOCK.lock().await;
    let cli = TwitchCli::start().await;
    let subscriber = Arc::new(CliSubscriber::new(&cli));
    let mut running = Running::start(config(&cli), Arc::clone(&subscriber));
    assert_eq!(running.next().await, SessionEvent::Connected);
    cli.wait_for_clients(1, EVENT_TIMEOUT).await;

    let cancelled = Instant::now();
    running.cancel.cancel();

    assert_eq!(running.ended(Duration::from_secs(3)).await, Ok(()));
    assert!(cancelled.elapsed() < Duration::from_secs(3));
    cli.wait_for_clients(0, Duration::from_secs(3)).await;
}
