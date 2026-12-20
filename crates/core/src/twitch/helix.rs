//! Twitch's Helix API, as the bot uses it: creating the chat subscription for
//! an EventSub session, and writing in chat. Both use the bot's token; when
//! Twitch refuses it, it is refreshed once and the call is tried once more.

use std::sync::Arc;

use thiserror::Error;
use twitch_api::eventsub::Transport;
use twitch_api::eventsub::channel::ChannelChatMessageV1;
use twitch_api::helix::chat::SendChatMessageResponse;
use twitch_api::helix::{ClientRequestError, HelixRequestPostError};
use twitch_api::types::UserId;
use twitch_api::{HelixClient, HttpClient};
use twitch_oauth2::UserToken;

use super::eventsub::{SubscribeError, Subscriber};
use super::tokens::{TokenError, TokenKeeper};

/// Why a chat message wasn't posted.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SendError {
    #[error("Twitch no longer accepts the bot's sign-in")]
    Unauthorized,
    /// Twitch took the request but held the message back (AutoMod, a
    /// duplicate, slow mode, …).
    #[error("Twitch held the message back: {0}")]
    Dropped(String),
    #[error("{0}")]
    Other(String),
}

/// Writes in the channel's chat as the bot.
pub trait ChatSender: Send + Sync {
    fn say(&self, text: &str) -> impl Future<Output = Result<(), SendError>> + Send;
}

/// The Helix calls the bot makes, with the bot's token.
pub struct Helix {
    client: HelixClient<'static, reqwest::Client>,
    bot: Arc<TokenKeeper>,
    broadcaster_id: UserId,
    bot_id: UserId,
}

impl Helix {
    /// Calls Helix with `http` as the bot signed in to `bot`, in the chat of
    /// the channel `broadcaster_id`.
    pub fn new(http: reqwest::Client, bot: Arc<TokenKeeper>, broadcaster_id: &str) -> Helix {
        let bot_id = UserId::from(bot.user_id());
        Helix {
            client: HelixClient::with_client(http),
            bot,
            broadcaster_id: UserId::from(broadcaster_id),
            bot_id,
        }
    }
}

/// How Twitch refused a call.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Refusal {
    /// 401, or the bot's sign-in is over.
    Unauthorized,
    /// 403: usually a missing scope or a missing permission in the channel.
    Forbidden(String),
    Other(String),
}

type ClientError = ClientRequestError<<reqwest::Client as HttpClient>::Error>;

/// Reads Twitch's answer. Only the status and Twitch's own message are kept;
/// the request is never quoted.
fn refusal(err: &ClientError) -> Refusal {
    match err {
        ClientRequestError::HelixRequestPostError(HelixRequestPostError::Error {
            status,
            message,
            ..
        }) => refusal_for(status.as_u16(), message),
        ClientRequestError::RequestError(_) => Refusal::Other("no answer from Twitch".to_owned()),
        _ => Refusal::Other("Twitch's answer couldn't be read".to_owned()),
    }
}

/// The refusal for an error answer with `status` and Twitch's `message`.
fn refusal_for(status: u16, message: &str) -> Refusal {
    match status {
        401 => Refusal::Unauthorized,
        403 => Refusal::Forbidden(message.to_owned()),
        _ => Refusal::Other(format!("Twitch answered {status}: {message}")),
    }
}

/// The bot's token couldn't be had or refreshed.
fn token_refusal(err: TokenError) -> Refusal {
    match err {
        TokenError::SignInAgain { .. } => Refusal::Unauthorized,
        other => Refusal::Other(other.to_string()),
    }
}

/// Where the bot's token comes from: its [`TokenKeeper`].
trait BotToken: Sync {
    type Token: Send;
    fn token(&self) -> impl Future<Output = Result<Self::Token, TokenError>> + Send;
    fn refresh_now(&self) -> impl Future<Output = Result<(), TokenError>> + Send;
}

impl BotToken for TokenKeeper {
    type Token = UserToken;

    fn token(&self) -> impl Future<Output = Result<UserToken, TokenError>> + Send {
        TokenKeeper::token(self)
    }

    fn refresh_now(&self) -> impl Future<Output = Result<(), TokenError>> + Send {
        TokenKeeper::refresh_now(self)
    }
}

/// Runs `call` with the bot's token; on a 401, refreshes the token once and
/// runs it once more.
async fn with_token<S, T, F, Fut>(bot: &S, call: F) -> Result<T, Refusal>
where
    S: BotToken,
    F: Fn(S::Token) -> Fut,
    Fut: Future<Output = Result<T, Refusal>>,
{
    let mut refreshed = false;
    loop {
        let token = bot.token().await.map_err(token_refusal)?;
        match call(token).await {
            Err(Refusal::Unauthorized) if !refreshed => {
                refreshed = true;
                tracing::info!("Twitch refused the bot's token; refreshing it");
                bot.refresh_now().await.map_err(token_refusal)?;
            }
            answered => return answered,
        }
    }
}

/// What a subscription attempt means for the EventSub session.
fn subscribed<T>(created: Result<T, Refusal>) -> Result<(), SubscribeError> {
    match created {
        Ok(_) => Ok(()),
        Err(Refusal::Unauthorized) => Err(SubscribeError::Unauthorized),
        Err(Refusal::Forbidden(message)) => Err(SubscribeError::Forbidden(message)),
        Err(Refusal::Other(message)) => Err(SubscribeError::Other(message)),
    }
}

/// Whether a chat message was posted.
fn sent(answer: Result<SendChatMessageResponse, Refusal>) -> Result<(), SendError> {
    match answer {
        Ok(answer) if answer.is_sent => Ok(()),
        Ok(answer) => Err(SendError::Dropped(
            answer
                .drop_reason
                .map_or_else(|| "no reason given".to_owned(), |reason| reason.message),
        )),
        Err(Refusal::Unauthorized) => Err(SendError::Unauthorized),
        Err(Refusal::Forbidden(message)) => Err(SendError::Other(format!(
            "Twitch refused the message: {message}"
        ))),
        Err(Refusal::Other(message)) => Err(SendError::Other(message)),
    }
}

impl Subscriber for Helix {
    /// Subscribes to `channel.chat.message` in the channel, read as the bot.
    async fn subscribe(&self, session_id: &str) -> Result<(), SubscribeError> {
        let created = with_token(self.bot.as_ref(), |token| async move {
            let chat = ChannelChatMessageV1::new(self.broadcaster_id.clone(), self.bot_id.clone());
            self.client
                .create_eventsub_subscription(chat, Transport::websocket(session_id), &token)
                .await
                .map_err(|err| refusal(&err))
        })
        .await;
        subscribed(created)
    }
}

impl ChatSender for Helix {
    async fn say(&self, text: &str) -> Result<(), SendError> {
        let answer = with_token(self.bot.as_ref(), |token| async move {
            self.client
                .send_chat_message(&self.broadcaster_id, &self.bot_id, text, &token)
                .await
                .map_err(|err| refusal(&err))
        })
        .await;
        sent(answer)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use super::*;
    use crate::twitch::account::Account;

    /// Hands out `token-1`, `token-2`, … (one more after each refresh) and
    /// answers refreshes from a script.
    #[derive(Default)]
    struct StubToken {
        refreshes: Mutex<VecDeque<Result<(), TokenError>>>,
        refreshed: Mutex<u32>,
    }

    impl StubToken {
        fn refreshing(answers: Vec<Result<(), TokenError>>) -> StubToken {
            StubToken {
                refreshes: Mutex::new(answers.into()),
                ..StubToken::default()
            }
        }

        fn refreshed(&self) -> u32 {
            *self.refreshed.lock().unwrap()
        }
    }

    impl BotToken for StubToken {
        type Token = String;

        async fn token(&self) -> Result<String, TokenError> {
            Ok(format!("token-{}", self.refreshed() + 1))
        }

        async fn refresh_now(&self) -> Result<(), TokenError> {
            *self.refreshed.lock().unwrap() += 1;
            let mut answers = self.refreshes.lock().unwrap();
            answers.pop_front().expect("a scripted refresh")
        }
    }

    /// Runs `with_token` with a call that answers from `answers` in turn and
    /// records the token each try used.
    async fn calls(
        bot: &StubToken,
        answers: Vec<Result<&str, Refusal>>,
    ) -> (Result<String, Refusal>, Vec<String>) {
        let answers = Mutex::new(VecDeque::from(answers));
        let used = Mutex::new(Vec::new());
        let result = with_token(bot, |token| {
            used.lock().unwrap().push(token);
            let answer = answers
                .lock()
                .unwrap()
                .pop_front()
                .expect("a scripted answer");
            async move { answer.map(str::to_owned) }
        })
        .await;
        (result, used.into_inner().unwrap())
    }

    fn signed_out() -> TokenError {
        TokenError::SignInAgain {
            account: Account::Bot,
        }
    }

    #[tokio::test]
    async fn a_refused_token_is_refreshed_and_the_call_tried_again() {
        let bot = StubToken::refreshing(vec![Ok(())]);

        let (result, used) = calls(&bot, vec![Err(Refusal::Unauthorized), Ok("done")]).await;

        assert_eq!(result, Ok("done".to_owned()));
        assert_eq!(used, ["token-1", "token-2"]);
        assert_eq!(bot.refreshed(), 1);
    }

    #[tokio::test]
    async fn a_refresh_twitch_refuses_means_signing_in_again() {
        let bot = StubToken::refreshing(vec![Err(signed_out())]);

        let (result, used) = calls(&bot, vec![Err(Refusal::Unauthorized)]).await;

        assert_eq!(result, Err(Refusal::Unauthorized));
        assert_eq!(used, ["token-1"]);
        assert_eq!(
            subscribed(result.clone()),
            Err(SubscribeError::Unauthorized)
        );
    }

    #[tokio::test]
    async fn a_second_refusal_after_the_refresh_is_final() {
        let bot = StubToken::refreshing(vec![Ok(())]);

        let (result, used) = calls(
            &bot,
            vec![Err(Refusal::Unauthorized), Err(Refusal::Unauthorized)],
        )
        .await;

        assert_eq!(result, Err(Refusal::Unauthorized));
        assert_eq!(used.len(), 2);
        assert_eq!(bot.refreshed(), 1);
    }

    #[tokio::test]
    async fn other_refusals_are_not_retried() {
        let bot = StubToken::default();

        let (result, used) = calls(
            &bot,
            vec![Err(Refusal::Forbidden("missing scope".to_owned()))],
        )
        .await;

        assert_eq!(result, Err(Refusal::Forbidden("missing scope".to_owned())));
        assert_eq!(used.len(), 1);
        assert_eq!(bot.refreshed(), 0);
    }

    #[tokio::test]
    async fn a_refresh_without_internet_is_not_a_sign_out() {
        let bot = StubToken::refreshing(vec![Err(TokenError::Network(
            "no answer from Twitch".to_owned(),
        ))]);

        let (result, _) = calls(&bot, vec![Err(Refusal::Unauthorized)]).await;

        // The session treats it like a drop and reconnects.
        assert!(matches!(subscribed(result), Err(SubscribeError::Other(_))));
    }

    #[test]
    fn statuses_become_refusals() {
        assert_eq!(refusal_for(401, "invalid token"), Refusal::Unauthorized);
        assert_eq!(
            refusal_for(403, "missing scope"),
            Refusal::Forbidden("missing scope".to_owned())
        );
        assert_eq!(
            refusal_for(500, "oops"),
            Refusal::Other("Twitch answered 500: oops".to_owned())
        );
    }

    #[test]
    fn subscription_answers_map_to_the_session() {
        assert_eq!(subscribed(Ok(())), Ok(()));
        assert_eq!(
            subscribed::<()>(Err(Refusal::Forbidden("no".to_owned()))),
            Err(SubscribeError::Forbidden("no".to_owned()))
        );
        assert_eq!(
            subscribed::<()>(Err(Refusal::Other("busy".to_owned()))),
            Err(SubscribeError::Other("busy".to_owned()))
        );
    }

    fn answer(json: &str) -> SendChatMessageResponse {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn a_held_back_message_is_dropped_with_twitch_reason() {
        let posted = answer(r#"{"message_id":"abc","is_sent":true,"drop_reason":null}"#);
        assert_eq!(sent(Ok(posted)), Ok(()));

        let held = answer(
            r#"{"message_id":"","is_sent":false,"drop_reason":{"code":"msg_duplicate","message":"Your message is identical to the previous one"}}"#,
        );
        assert_eq!(
            sent(Ok(held)),
            Err(SendError::Dropped(
                "Your message is identical to the previous one".to_owned()
            ))
        );

        assert_eq!(
            sent(Err(Refusal::Unauthorized)),
            Err(SendError::Unauthorized)
        );
        assert_eq!(
            sent(Err(Refusal::Forbidden("banned".to_owned()))),
            Err(SendError::Other(
                "Twitch refused the message: banned".to_owned()
            ))
        );
    }
}
