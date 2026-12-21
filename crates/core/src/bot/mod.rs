//! The bot: between Start and Stop it reads the channel's chat over EventSub
//! and answers commands. Stopped means no socket, no timers, nothing.

pub mod ping;

use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, MissedTickBehavior};
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::profile::Profile;
use crate::secrets::{SecretError, SecretStore};
use crate::store::and_list;
use crate::twitch::account::{Account, AppCredentials, SavedToken, load_app, load_token};
use crate::twitch::eventsub::{
    self, ChatLine, SessionConfig, SessionError, SessionEvent, Subscriber,
};
use crate::twitch::helix::{ChatSender, Helix};
use crate::twitch::scopes;
use crate::twitch::tokens::{TokenError, TokenKeeper};

/// How often both tokens are checked with Twitch, which asks for it hourly.
const VALIDATE_EVERY: Duration = Duration::from_secs(60 * 60);

/// How many session events may wait for the bot to handle them.
const EVENTS_WAITING: usize = 64;

/// Where the bot is, as the window and the tray show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum BotState {
    Stopped,
    Starting,
    Connected {
        channel: String,
        bot: String,
    },
    Reconnecting {
        attempt: u32,
        retry_in_secs: u64,
    },
    /// Stopped on its own. `sign_in_again` names the account to sign in
    /// again in Setup, when that is the way out.
    Failed {
        reason: String,
        sign_in_again: Option<Account>,
    },
}

impl BotState {
    /// Starting, connected or reconnecting: there is a bot to stop.
    pub fn is_running(&self) -> bool {
        matches!(
            self,
            BotState::Starting | BotState::Connected { .. } | BotState::Reconnecting { .. }
        )
    }
}

/// Turns the session's events into states and answers chat. `names` are the
/// channel's and the bot's logins. Ends when `events` closes or `cancel`
/// fires, even in the middle of a reply.
pub async fn run_bot(
    mut events: mpsc::Receiver<SessionEvent>,
    chat: &impl ChatSender,
    names: (String, String),
    bot_user_id: &str,
    state: watch::Sender<BotState>,
    cancel: CancellationToken,
) {
    let (channel, bot) = names;
    loop {
        let event = tokio::select! {
            () = cancel.cancelled() => return,
            event = events.recv() => match event {
                Some(event) => event,
                None => return,
            },
        };
        match event {
            SessionEvent::Connected => {
                tracing::info!(channel, bot, "the bot is reading chat");
                state.send_replace(BotState::Connected {
                    channel: channel.clone(),
                    bot: bot.clone(),
                });
            }
            SessionEvent::Reconnecting { attempt, retry_in } => {
                state.send_replace(BotState::Reconnecting {
                    attempt,
                    retry_in_secs: retry_in.as_secs(),
                });
            }
            SessionEvent::Notification(notification) => {
                let Some(line) = ChatLine::from_notification(&notification) else {
                    continue;
                };
                let Some(reply) = ping::reply_for(&line, bot_user_id) else {
                    continue;
                };
                // A reply stuck on a dropped connection would hold up Stop.
                let said = tokio::select! {
                    () = cancel.cancelled() => return,
                    said = chat.say(reply) => said,
                };
                match said {
                    Ok(()) => tracing::info!(
                        message_id = line.message_id,
                        chatter = line.chatter_login,
                        "answered in chat"
                    ),
                    Err(err) => tracing::warn!(
                        message_id = line.message_id,
                        chatter = line.chatter_login,
                        %err,
                        "couldn't answer in chat"
                    ),
                }
            }
        }
    }
}

/// Whether the Twitch app and both sign-ins are saved for `profile`, so the
/// bot can be started. A damaged entry counts as missing.
pub fn setup_complete(secrets: &dyn SecretStore, profile: Profile) -> bool {
    load_setup(secrets, profile).is_ok()
}

/// The bot running in the background, from [`Bot::start`] until
/// [`Bot::stop`]. Dropping it stops the bot too, without waiting.
pub struct Bot {
    state: watch::Receiver<BotState>,
    stop: DropGuard,
    task: JoinHandle<()>,
}

impl Bot {
    /// Starts the bot for `profile`: checks the setup and the permissions,
    /// loads both sign-ins, then reads chat until stopped. Every failure ends
    /// in [`BotState::Failed`].
    pub fn start(secrets: Arc<dyn SecretStore>, profile: Profile, http: reqwest::Client) -> Bot {
        tracing::info!(profile = profile.name(), "starting the bot");
        Bot::spawn(move |state, cancel| async move {
            run_signed_in(secrets, profile, http, &state, cancel).await
        })
    }

    /// The state now, and every change from here on.
    pub fn state(&self) -> watch::Receiver<BotState> {
        self.state.clone()
    }

    /// Stops the bot and waits until it has closed its connection to Twitch.
    pub async fn stop(self) {
        let Bot { stop, task, .. } = self;
        drop(stop);
        if let Err(err) = task.await {
            tracing::error!(%err, "the bot ended with a panic");
        }
        tracing::info!("bot stopped");
    }

    /// Starts the bot on `twitch` without loading sign-ins or checking
    /// permissions, for tests. Twitch refusing the token is not followed by
    /// a refresh, and the logins it reports are empty.
    #[doc(hidden)]
    pub fn start_with(
        config: SessionConfig,
        twitch: Arc<impl Subscriber + ChatSender + 'static>,
        bot_user_id: String,
    ) -> Bot {
        Bot::spawn(move |state, cancel| async move {
            let names = (String::new(), String::new());
            serve(config, &*twitch, names, &bot_user_id, None, &state, cancel).await
        })
    }

    /// Runs `body` in the background, then reports how it ended.
    fn spawn<F, Fut>(body: F) -> Bot
    where
        F: FnOnce(watch::Sender<BotState>, CancellationToken) -> Fut,
        Fut: Future<Output = Result<(), Failure>> + Send + 'static,
    {
        let (state, watching) = watch::channel(BotState::Starting);
        let cancel = CancellationToken::new();
        let ended = body(state.clone(), cancel.clone());
        let task = tokio::spawn(async move {
            let last = match ended.await {
                Ok(()) => BotState::Stopped,
                Err(failure) => {
                    tracing::error!(reason = failure.reason, "the bot stopped on its own");
                    failure.into_state()
                }
            };
            state.send_replace(last);
        });
        Bot {
            state: watching,
            stop: cancel.drop_guard(),
            task,
        }
    }
}

/// Why the bot stopped on its own.
#[derive(Debug)]
struct Failure {
    reason: String,
    sign_in_again: Option<Account>,
}

impl Failure {
    fn new(reason: impl Into<String>) -> Failure {
        Failure {
            reason: reason.into(),
            sign_in_again: None,
        }
    }

    fn into_state(self) -> BotState {
        BotState::Failed {
            reason: self.reason,
            sign_in_again: self.sign_in_again,
        }
    }
}

impl From<TokenError> for Failure {
    fn from(err: TokenError) -> Failure {
        let sign_in_again = match err {
            TokenError::SignInAgain { account } => Some(account),
            _ => None,
        };
        Failure {
            reason: err.to_string(),
            sign_in_again,
        }
    }
}

/// Why the session couldn't go on, and who signs in again. The chat
/// subscription is made with the bot's token, so the bot is the one.
fn session_failure(err: SessionError) -> Failure {
    let reason = match err {
        SessionError::Unauthorized => {
            return TokenError::SignInAgain {
                account: Account::Bot,
            }
            .into();
        }
        SessionError::MissingScope(said) => {
            format!("Twitch refused to send chat ({said}). Sign the bot in again in Setup")
        }
        SessionError::Revoked(reason) => {
            format!("Twitch stopped sending chat ({reason}). Sign the bot in again in Setup")
        }
    };
    Failure {
        reason,
        sign_in_again: Some(Account::Bot),
    }
}

/// What setup saved for one profile.
struct Setup {
    app: AppCredentials,
    bot: SavedToken,
    channel: SavedToken,
}

/// The saved app and sign-ins, or a failure that says what is missing.
fn load_setup(secrets: &dyn SecretStore, profile: Profile) -> Result<Setup, Failure> {
    let app = saved(load_app(secrets))?;
    let bot = saved(load_token(secrets, profile, Account::Bot))?;
    let channel = saved(load_token(secrets, profile, Account::Broadcaster))?;
    match (app, bot, channel) {
        (Some(app), Some(bot), Some(channel)) => Ok(Setup { app, bot, channel }),
        (app, bot, channel) => {
            let missing = [
                (app.is_none(), "the Twitch app's client ID and secret"),
                (bot.is_none(), "the bot sign-in"),
                (channel.is_none(), "the channel sign-in"),
            ]
            .into_iter()
            .filter_map(|(missing, what)| missing.then_some(what));
            Err(Failure::new(format!(
                "finish setup first: {}",
                and_list(missing)
            )))
        }
    }
}

/// A damaged entry counts as missing, as it does in Setup; a store that
/// fails is a failure.
fn saved<T>(loaded: Result<Option<T>, SecretError>) -> Result<Option<T>, Failure> {
    match loaded {
        Ok(value) => Ok(value),
        Err(SecretError::Damaged { what }) => {
            tracing::warn!(
                what,
                "the saved entry is damaged; treating it as not set up"
            );
            Ok(None)
        }
        Err(err) => {
            tracing::error!(%err, "could not read the saved Twitch setup");
            Err(Failure::new(err.to_string()))
        }
    }
}

/// Fails, naming the account, when a sign-in lacks a permission the bot needs.
fn check_scopes(setup: &Setup) -> Result<(), Failure> {
    for (account, token) in [
        (Account::Bot, &setup.bot),
        (Account::Broadcaster, &setup.channel),
    ] {
        let missing = scopes::missing(account, &token.scopes);
        if !missing.is_empty() {
            tracing::warn!(
                account = account.label(),
                login = token.login,
                ?missing,
                "the sign-in lacks permissions"
            );
            return Err(Failure {
                reason: format!(
                    "the {} is missing permissions Sermocino needs ({}). Sign it in again in Setup",
                    account.label(),
                    missing.join(", ")
                ),
                sign_in_again: Some(account),
            });
        }
    }
    Ok(())
}

/// The bot with the saved sign-ins, checked with Twitch hourly.
async fn run_signed_in(
    secrets: Arc<dyn SecretStore>,
    profile: Profile,
    http: reqwest::Client,
    state: &watch::Sender<BotState>,
    cancel: CancellationToken,
) -> Result<(), Failure> {
    let setup = load_setup(secrets.as_ref(), profile)?;
    check_scopes(&setup)?;
    let load = |account| {
        TokenKeeper::load(
            Arc::clone(&secrets),
            profile,
            account,
            &setup.app,
            http.clone(),
        )
    };
    // Twitch out of reach, even right at Start, is waited out like a drop.
    let showing = |attempt, retry_in: Duration| {
        state.send_replace(BotState::Reconnecting {
            attempt,
            retry_in_secs: retry_in.as_secs(),
        });
        std::future::ready(())
    };
    let both = || async { tokio::try_join!(load(Account::Bot), load(Account::Broadcaster)) };
    let Some((bot, channel)) = keep_trying(eventsub::backoff, &cancel, showing, both).await? else {
        return Ok(());
    };
    let bot = Arc::new(bot);
    let helix = Helix::new(http.clone(), Arc::clone(&bot), channel.user_id());
    let names = (channel.login().to_owned(), bot.login().to_owned());

    // Its own token, so a failed check can end the session cleanly.
    let session_cancel = cancel.child_token();
    let session = serve(
        SessionConfig::default(),
        &helix,
        names,
        bot.user_id(),
        Some(&bot),
        state,
        session_cancel.clone(),
    );
    let mut session = std::pin::pin!(session);
    tokio::select! {
        ended = &mut session => ended,
        failure = validate_hourly(&bot, &channel) => {
            session_cancel.cancel();
            // The session ends cleanly; the failed check is the reason.
            let _ = session.await;
            Err(failure)
        }
    }
}

/// Runs `attempt` until it works, `cancel` fires (`None`) or Twitch refuses.
/// While Twitch is out of reach, each failed try is reported to `showing`
/// with the pause before the next, as a dropped connection is.
async fn keep_trying<T, Fut, Shown>(
    backoff: fn(u32) -> Duration,
    cancel: &CancellationToken,
    mut showing: impl FnMut(u32, Duration) -> Shown,
    mut attempt: impl FnMut() -> Fut,
) -> Result<Option<T>, Failure>
where
    Fut: Future<Output = Result<T, TokenError>>,
    Shown: Future<Output = ()>,
{
    let mut tries: u32 = 0;
    loop {
        let tried = tokio::select! {
            () = cancel.cancelled() => return Ok(None),
            tried = attempt() => tried,
        };
        match tried {
            Ok(done) => return Ok(Some(done)),
            Err(TokenError::Network(detail)) => {
                tries = tries.saturating_add(1);
                let retry_in = backoff(tries);
                tracing::warn!(
                    attempt = tries,
                    ?retry_in,
                    error = %detail,
                    "couldn't reach Twitch for the sign-in; trying again"
                );
                showing(tries, retry_in).await;
                tokio::select! {
                    () = cancel.cancelled() => return Ok(None),
                    () = tokio::time::sleep(retry_in) => {}
                }
            }
            Err(err) => return Err(err.into()),
        }
    }
}

/// Checks both tokens with Twitch every hour, as Twitch asks. Returns only
/// when one of the accounts has to sign in again.
async fn validate_hourly(bot: &TokenKeeper, channel: &TokenKeeper) -> Failure {
    let mut every = tokio::time::interval_at(Instant::now() + VALIDATE_EVERY, VALIDATE_EVERY);
    every.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        every.tick().await;
        for keeper in [bot, channel] {
            // Any other failure (Twitch out of reach) is logged by the keeper
            // and checked again next hour.
            if let Err(err @ TokenError::SignInAgain { .. }) = keeper.validate().await {
                return err.into();
            }
        }
    }
}

/// Reads chat over EventSub and answers it until `cancel` fires (`Ok`) or
/// the session can't go on. When Twitch refuses the bot's token, `bot_token`
/// is refreshed once and the session starts over; a second refusal fails.
async fn serve<T: Subscriber + ChatSender>(
    config: SessionConfig,
    twitch: &T,
    names: (String, String),
    bot_user_id: &str,
    bot_token: Option<&TokenKeeper>,
    state: &watch::Sender<BotState>,
    cancel: CancellationToken,
) -> Result<(), Failure> {
    let (events, received) = mpsc::channel(EVENTS_WAITING);
    let bot_cancel = cancel.clone();
    // Owns `events`, so `run_bot` ends once the session does.
    let session = async move {
        let mut refreshed = false;
        loop {
            match eventsub::run(config.clone(), twitch, events.clone(), cancel.clone()).await {
                Ok(()) => return Ok(()),
                Err(SessionError::Unauthorized) if !refreshed => {
                    refreshed = true;
                    tracing::warn!(
                        "Twitch refused the bot's token; refreshing it and starting over"
                    );
                    if let Some(keeper) = bot_token {
                        let showing = |attempt, retry_in| {
                            let events = events.clone();
                            async move {
                                let reconnecting = SessionEvent::Reconnecting { attempt, retry_in };
                                let _ = events.send(reconnecting).await;
                            }
                        };
                        let refresh = || keeper.refresh_now();
                        if keep_trying(config.backoff, &cancel, showing, refresh)
                            .await?
                            .is_none()
                        {
                            return Ok(());
                        }
                    }
                }
                Err(err) => {
                    tracing::warn!(%err, "the EventSub session ended");
                    return Err(session_failure(err));
                }
            }
        }
    };
    let (ended, ()) = tokio::join!(
        session,
        run_bot(
            received,
            twitch,
            names,
            bot_user_id,
            state.clone(),
            bot_cancel
        )
    );
    ended
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quick(_attempt: u32) -> Duration {
        Duration::from_millis(1)
    }

    /// Runs `keep_trying` over scripted answers; returns its result, the
    /// attempts it reported and how many tries it made.
    async fn trying(
        answers: Vec<Result<&'static str, TokenError>>,
    ) -> (Result<Option<&'static str>, Failure>, Vec<u32>, usize) {
        let answers = std::sync::Mutex::new(std::collections::VecDeque::from(answers));
        let tries = std::sync::Mutex::new(0);
        let mut shown = Vec::new();
        let result = keep_trying(
            quick,
            &CancellationToken::new(),
            |attempt, _| {
                shown.push(attempt);
                std::future::ready(())
            },
            || {
                *tries.lock().unwrap() += 1;
                let answer = answers
                    .lock()
                    .unwrap()
                    .pop_front()
                    .expect("a scripted answer");
                std::future::ready(answer)
            },
        )
        .await;
        (result, shown, tries.into_inner().unwrap())
    }

    fn offline() -> TokenError {
        TokenError::Network("no answer from Twitch".to_owned())
    }

    #[tokio::test]
    async fn twitch_out_of_reach_is_waited_out_like_a_drop() {
        let (result, shown, tries) =
            trying(vec![Err(offline()), Err(offline()), Ok("fresh")]).await;

        assert!(matches!(result, Ok(Some("fresh"))));
        assert_eq!(shown, [1, 2]);
        assert_eq!(tries, 3);
    }

    #[tokio::test]
    async fn only_twitch_refusing_the_sign_in_ends_the_run() {
        let refused = TokenError::SignInAgain {
            account: Account::Bot,
        };
        let (result, shown, _) = trying(vec![Err(offline()), Err(refused)]).await;

        let Err(failure) = result else {
            panic!("expected a failure, got {result:?}");
        };
        assert_eq!(
            failure.into_state(),
            BotState::Failed {
                reason: "Twitch signed out the bot account. Sign it in again in Setup".to_owned(),
                sign_in_again: Some(Account::Bot),
            }
        );
        assert_eq!(shown, [1]);
    }

    #[tokio::test]
    async fn stopping_ends_the_wait() {
        let cancel = CancellationToken::new();
        let slow = |_| Duration::from_secs(3600);
        let tried = keep_trying(
            slow,
            &cancel,
            |_, _| {
                cancel.cancel();
                std::future::ready(())
            },
            || std::future::ready(Err::<(), _>(offline())),
        );
        let result = tokio::time::timeout(Duration::from_secs(5), tried).await;

        assert!(matches!(result, Ok(Ok(None))), "{result:?}");
    }

    #[tokio::test]
    async fn a_refresh_without_internet_shows_reconnecting() {
        let cancel = CancellationToken::new();
        let (events, mut received) = mpsc::channel(4);
        let mut answers = vec![Ok(()), Err(offline())];
        let refreshed = keep_trying(
            quick,
            &cancel,
            |attempt, retry_in| {
                let events = events.clone();
                async move {
                    let _ = events
                        .send(SessionEvent::Reconnecting { attempt, retry_in })
                        .await;
                }
            },
            || std::future::ready(answers.pop().unwrap()),
        )
        .await;

        assert!(matches!(refreshed, Ok(Some(()))));
        assert_eq!(
            received.try_recv().unwrap(),
            SessionEvent::Reconnecting {
                attempt: 1,
                retry_in: Duration::from_millis(1)
            }
        );
    }

    #[test]
    fn state_serialises_for_the_ui() {
        let state = BotState::Reconnecting {
            attempt: 2,
            retry_in_secs: 4,
        };
        assert_eq!(
            serde_json::to_string(&state).unwrap(),
            r#"{"kind":"reconnecting","attempt":2,"retryInSecs":4}"#
        );
        let failed = BotState::Failed {
            reason: "x".to_owned(),
            sign_in_again: Some(Account::Bot),
        };
        assert_eq!(
            serde_json::to_string(&failed).unwrap(),
            r#"{"kind":"failed","reason":"x","signInAgain":"bot"}"#
        );
        assert_eq!(
            serde_json::to_string(&BotState::Stopped).unwrap(),
            r#"{"kind":"stopped"}"#
        );
    }

    use crate::secrets::MemorySecrets;
    use crate::twitch::account::{AppCredentials, SavedToken, save_app, save_token};
    use crate::twitch::scopes;

    fn signed_in(login: &str, granted: &[&str]) -> SavedToken {
        SavedToken {
            access_token: "access-token-value".to_owned(),
            refresh_token: "refresh-token-value".to_owned(),
            user_id: format!("id-{login}"),
            login: login.to_owned(),
            scopes: granted.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    /// The app and both sign-ins saved under the test profile.
    fn set_up(bot_scopes: &[&str]) -> Arc<MemorySecrets> {
        let secrets = Arc::new(MemorySecrets::default());
        let app = AppCredentials::new("client", "secret").unwrap();
        save_app(secrets.as_ref(), &app).unwrap();
        let bot = signed_in("thebot", bot_scopes);
        save_token(secrets.as_ref(), Profile::Test, Account::Bot, &bot).unwrap();
        let channel = signed_in("thechannel", scopes::BROADCASTER_SCOPES);
        save_token(
            secrets.as_ref(),
            Profile::Test,
            Account::Broadcaster,
            &channel,
        )
        .unwrap();
        secrets
    }

    /// Starts the bot and returns the state it ends in on its own.
    async fn fails_with(secrets: Arc<MemorySecrets>) -> BotState {
        let bot = Bot::start(secrets, Profile::Test, reqwest::Client::new());
        let mut state = bot.state();
        let failed = state
            .wait_for(|s| matches!(s, BotState::Failed { .. }))
            .await
            .expect("the bot reports")
            .clone();
        bot.stop().await;
        failed
    }

    #[test]
    fn setup_is_complete_with_the_app_and_both_sign_ins() {
        let secrets = set_up(scopes::BOT_SCOPES);
        assert!(setup_complete(secrets.as_ref(), Profile::Test));
        assert!(!setup_complete(secrets.as_ref(), Profile::Real));

        secrets.delete("twitch-app").unwrap();
        assert!(!setup_complete(secrets.as_ref(), Profile::Test));
    }

    #[test]
    fn a_damaged_sign_in_leaves_setup_unfinished() {
        let secrets = set_up(scopes::BOT_SCOPES);
        secrets.set("test/twitch-bot", "{").unwrap();
        assert!(!setup_complete(secrets.as_ref(), Profile::Test));
    }

    #[tokio::test]
    async fn starting_before_setup_says_what_is_missing() {
        let secrets = Arc::new(MemorySecrets::default());
        let app = AppCredentials::new("client", "secret").unwrap();
        save_app(secrets.as_ref(), &app).unwrap();

        assert_eq!(
            fails_with(secrets).await,
            BotState::Failed {
                reason: "finish setup first: the bot sign-in and the channel sign-in".to_owned(),
                sign_in_again: None,
            }
        );
        assert_eq!(
            fails_with(Arc::new(MemorySecrets::default())).await,
            BotState::Failed {
                reason: "finish setup first: the Twitch app's client ID and secret, the bot sign-in and the channel sign-in".to_owned(),
                sign_in_again: None,
            }
        );
    }

    #[tokio::test]
    async fn missing_permissions_are_listed_with_the_account_to_sign_in() {
        let granted: Vec<&str> = scopes::BOT_SCOPES
            .iter()
            .copied()
            .filter(|s| !matches!(*s, "user:bot" | "user:write:chat"))
            .collect();

        assert_eq!(
            fails_with(set_up(&granted)).await,
            BotState::Failed {
                reason: "the bot account is missing permissions Sermocino needs (user:write:chat, user:bot). Sign it in again in Setup".to_owned(),
                sign_in_again: Some(Account::Bot),
            }
        );
    }
}
