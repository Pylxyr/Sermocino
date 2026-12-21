//! The bot: answering `!ping` from the session's events, the states it
//! reports, and starting and stopping it against the Twitch CLI's mock
//! EventSub server. The CLI is required: without it these tests fail.

mod support;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use sermocino_core::bot::ping::PONG;
use sermocino_core::bot::{Bot, BotState, run_bot};
use sermocino_core::twitch::account::Account;
use sermocino_core::twitch::eventsub::{
    CHAT_MESSAGE, Notification, SessionConfig, SessionEvent, SubscribeError, Subscriber,
};
use sermocino_core::twitch::helix::{ChatSender, SendError};
use sermocino_core::twitch::tokens::TokenError;
use support::twitch_cli::{CLI_LOCK, CliSubscriber, TwitchCli};
use tokio::sync::{Notify, mpsc, watch};
use tokio_util::sync::CancellationToken;

const BOT_ID: &str = "900";

/// How long any one expected change may take.
const TIMEOUT: Duration = Duration::from_secs(10);

/// Records what the bot says; fails the first `failures` messages.
#[derive(Default)]
struct FakeChat {
    said: Mutex<Vec<String>>,
    failures: Mutex<usize>,
}

impl FakeChat {
    fn failing(failures: usize) -> FakeChat {
        FakeChat {
            failures: Mutex::new(failures),
            ..FakeChat::default()
        }
    }

    fn said(&self) -> Vec<String> {
        self.said.lock().unwrap().clone()
    }
}

impl ChatSender for FakeChat {
    async fn say(&self, text: &str) -> Result<(), SendError> {
        let mut failures = self.failures.lock().unwrap();
        if *failures > 0 {
            *failures -= 1;
            return Err(SendError::Other("Twitch answered 500".to_owned()));
        }
        self.said.lock().unwrap().push(text.to_owned());
        Ok(())
    }
}

/// A chat message notification; `badge` is the chatter's one badge, if any.
fn chat_line(frame_id: &str, message_id: &str, text: &str, badge: Option<&str>) -> SessionEvent {
    let badges: Vec<_> = badge
        .map(|set_id| serde_json::json!({ "set_id": set_id, "id": "1", "info": "" }))
        .into_iter()
        .collect();
    SessionEvent::Notification(Notification {
        message_id: frame_id.to_owned(),
        subscription_type: CHAT_MESSAGE.to_owned(),
        event: serde_json::json!({
            "broadcaster_user_id": "1",
            "chatter_user_id": "100",
            "chatter_user_login": "amod",
            "chatter_user_name": "AMod",
            "message_id": message_id,
            "message": { "text": text },
            "badges": badges,
        }),
    })
}

fn names() -> (String, String) {
    ("thechannel".to_owned(), "thebot".to_owned())
}

fn connected() -> BotState {
    BotState::Connected {
        channel: "thechannel".to_owned(),
        bot: "thebot".to_owned(),
    }
}

/// Feeds `events` to `run_bot` and waits for it to end.
async fn answers(chat: &FakeChat, events: Vec<SessionEvent>) {
    let (tx, rx) = mpsc::channel(16);
    let (state, _watching) = watch::channel(BotState::Starting);
    for event in events {
        tx.send(event).await.unwrap();
    }
    drop(tx);
    tokio::time::timeout(
        TIMEOUT,
        run_bot(rx, chat, names(), BOT_ID, state, CancellationToken::new()),
    )
    .await
    .expect("run_bot to end once the events end");
}

#[tokio::test]
async fn ping_is_answered_once_per_chat_line() {
    let chat = FakeChat::default();

    answers(
        &chat,
        vec![
            SessionEvent::Connected,
            chat_line("f1", "id1", "!ping", Some("moderator")),
            SessionEvent::Reconnecting {
                attempt: 1,
                retry_in: Duration::from_secs(1),
            },
            SessionEvent::Connected,
            chat_line("f2", "id2", "!ping", Some("moderator")),
            chat_line("f3", "id3", "hello", Some("moderator")),
            chat_line("f4", "id4", "!ping", None),
        ],
    )
    .await;

    assert_eq!(chat.said(), [PONG, PONG]);
}

#[tokio::test]
async fn a_failed_reply_does_not_stop_the_bot() {
    let chat = FakeChat::failing(1);

    answers(
        &chat,
        vec![
            SessionEvent::Connected,
            chat_line("f1", "id1", "!ping", Some("moderator")),
            chat_line("f2", "id2", "!ping", Some("broadcaster")),
        ],
    )
    .await;

    assert_eq!(chat.said(), [PONG]);
}

#[tokio::test]
async fn states_follow_the_session() {
    let (tx, rx) = mpsc::channel(16);
    let (state, mut watching) = watch::channel(BotState::Starting);
    let chat = FakeChat::default();
    let bot = tokio::spawn(async move {
        run_bot(rx, &chat, names(), BOT_ID, state, CancellationToken::new()).await
    });

    let mut seen = vec![watching.borrow_and_update().clone()];
    for event in [
        SessionEvent::Connected,
        SessionEvent::Reconnecting {
            attempt: 1,
            retry_in: Duration::from_secs(2),
        },
        SessionEvent::Connected,
    ] {
        tx.send(event).await.unwrap();
        tokio::time::timeout(TIMEOUT, watching.changed())
            .await
            .expect("a new state in time")
            .expect("run_bot still reports");
        seen.push(watching.borrow_and_update().clone());
    }
    drop(tx);
    tokio::time::timeout(TIMEOUT, bot)
        .await
        .expect("run_bot to end")
        .unwrap();

    assert_eq!(
        seen,
        [
            BotState::Starting,
            connected(),
            BotState::Reconnecting {
                attempt: 1,
                retry_in_secs: 2
            },
            connected(),
        ]
    );
}

/// A chat whose replies never get through, as with the internet gone.
#[derive(Default)]
struct StuckChat {
    replying: Notify,
}

impl ChatSender for StuckChat {
    async fn say(&self, _text: &str) -> Result<(), SendError> {
        self.replying.notify_one();
        std::future::pending().await
    }
}

#[tokio::test]
async fn stopping_ends_a_reply_in_flight() {
    let (tx, rx) = mpsc::channel(16);
    let (state, _watching) = watch::channel(BotState::Starting);
    let chat = Arc::new(StuckChat::default());
    let cancel = CancellationToken::new();
    let bot = tokio::spawn({
        let chat = Arc::clone(&chat);
        let cancel = cancel.clone();
        async move { run_bot(rx, &*chat, names(), BOT_ID, state, cancel).await }
    });
    tx.send(SessionEvent::Connected).await.unwrap();
    tx.send(chat_line("f1", "id1", "!ping", Some("moderator")))
        .await
        .unwrap();
    tokio::time::timeout(TIMEOUT, chat.replying.notified())
        .await
        .expect("the reply to start");

    cancel.cancel();

    tokio::time::timeout(Duration::from_secs(2), bot)
        .await
        .expect("run_bot to end promptly")
        .unwrap();
    drop(tx);
}

#[tokio::test]
async fn stopping_ends_the_wait_for_chat() {
    let (tx, rx) = mpsc::channel(16);
    let (state, _watching) = watch::channel(BotState::Starting);
    let cancel = CancellationToken::new();
    let bot = tokio::spawn({
        let cancel = cancel.clone();
        async move {
            run_bot(rx, &FakeChat::default(), names(), BOT_ID, state, cancel).await;
        }
    });
    tx.send(SessionEvent::Connected).await.unwrap();

    cancel.cancel();

    tokio::time::timeout(Duration::from_secs(2), bot)
        .await
        .expect("run_bot to end promptly")
        .unwrap();
    drop(tx);
}

/// The CLI's mock server for subscriptions, and a fake chat.
struct CliTwitch {
    subscriber: CliSubscriber,
    chat: FakeChat,
}

impl Subscriber for CliTwitch {
    async fn subscribe(&self, session_id: &str) -> Result<(), SubscribeError> {
        self.subscriber.subscribe(session_id).await
    }
}

impl ChatSender for CliTwitch {
    async fn say(&self, text: &str) -> Result<(), SendError> {
        self.chat.say(text).await
    }
}

fn config(cli: &TwitchCli) -> SessionConfig {
    SessionConfig {
        url: cli.ws_url(),
        welcome_timeout: Duration::from_secs(10),
        keepalive_grace: Duration::from_secs(10),
        backoff: |_| Duration::from_millis(50),
    }
}

/// Waits until the bot reports a state that `wanted` accepts, and returns it.
async fn wait_for(
    state: &mut watch::Receiver<BotState>,
    wanted: impl Fn(&BotState) -> bool,
) -> BotState {
    let reached = tokio::time::timeout(TIMEOUT, state.wait_for(wanted)).await;
    reached
        .expect("the state in time")
        .expect("the bot still reports")
        .clone()
}

#[tokio::test]
async fn unauthorized_twice_fails_with_sign_in_again() {
    let _cli_lock = CLI_LOCK.lock().await;
    let cli = TwitchCli::start().await;
    let twitch = Arc::new(CliTwitch {
        subscriber: CliSubscriber::new(&cli),
        chat: FakeChat::default(),
    });
    twitch.subscriber.answer_unauthorized();
    let bot = Bot::start_with(config(&cli), Arc::clone(&twitch), BOT_ID.to_owned());
    let mut state = bot.state();

    let failed = wait_for(&mut state, |s| matches!(s, BotState::Failed { .. })).await;

    assert_eq!(
        failed,
        BotState::Failed {
            reason: TokenError::SignInAgain {
                account: Account::Bot
            }
            .to_string(),
            sign_in_again: Some(Account::Bot),
        }
    );
    assert_eq!(twitch.subscriber.sessions().len(), 2);
    bot.stop().await;
    assert!(matches!(*state.borrow(), BotState::Failed { .. }));
}

#[tokio::test]
async fn stop_waits_for_the_socket_to_close() {
    let _cli_lock = CLI_LOCK.lock().await;
    let cli = TwitchCli::start().await;
    let twitch = Arc::new(CliTwitch {
        subscriber: CliSubscriber::new(&cli),
        chat: FakeChat::default(),
    });
    let bot = Bot::start_with(config(&cli), Arc::clone(&twitch), BOT_ID.to_owned());
    let mut state = bot.state();
    wait_for(&mut state, |s| matches!(s, BotState::Connected { .. })).await;
    cli.wait_for_clients(1, TIMEOUT).await;

    bot.stop().await;

    assert_eq!(cli.connected_clients(), 0, "{}", cli.log());
    assert_eq!(*state.borrow(), BotState::Stopped);
    assert_eq!(twitch.subscriber.subscriptions().len(), 1);
}
