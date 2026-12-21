//! Keeps one account's Twitch token fresh: refreshed shortly before it
//! expires and after Twitch refuses it, checked hourly as Twitch requires,
//! and saved again whenever it changes. A renewal that has begun always
//! finishes and is saved, even when the caller stops waiting.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use thiserror::Error;
use tokio::sync::Mutex;
use tokio::time::Instant;
use twitch_oauth2::tokens::errors::{RefreshTokenError, RetrieveTokenError, ValidationError};
use twitch_oauth2::{
    AccessToken, ClientId, ClientSecret, RefreshToken, RequestParseError, TwitchToken, UserToken,
};

use super::account::{Account, AppCredentials, load_token, save_token};
use super::signin::{saved_token, twitch_said};
use crate::profile::Profile;
use crate::secrets::{SecretError, SecretStore};

/// A token is refreshed once it has less than this left.
const REFRESH_MARGIN: Duration = Duration::from_secs(5 * 60);

/// Whether a token with `expires_in` left should be refreshed before use.
pub fn needs_refresh(expires_in: Duration) -> bool {
    expires_in < REFRESH_MARGIN
}

#[derive(Debug, Error)]
pub enum TokenError {
    /// Twitch no longer accepts the account's sign-in, or there is none.
    #[error("Twitch signed out the {}. Sign it in again in Setup", account.label())]
    SignInAgain { account: Account },
    /// Twitch couldn't be reached, or answered unexpectedly. The text never
    /// holds a token.
    #[error("talking to Twitch failed ({0}). Check the internet connection, then try again")]
    Network(String),
    #[error(transparent)]
    Secrets(#[from] SecretError),
}

/// How long a save that failed again waits before the next try, so a
/// failing Credential Manager isn't asked on every use of the token.
const SAVE_RETRY: Duration = Duration::from_secs(30);

/// The token in use, and the refresh token last saved for it. They differ
/// while a renewed token couldn't be saved yet.
struct Live {
    token: UserToken,
    saved_refresh: String,
    /// When the token in use may be saved again, after a retry failed.
    retry_save_at: Option<Instant>,
}

impl Live {
    fn refresh_token(&self) -> &str {
        self.token.refresh_token.as_ref().map_or("", |r| r.secret())
    }

    fn unsaved(&self) -> bool {
        self.refresh_token() != self.saved_refresh
    }
}

/// One account's live token.
///
/// Its work runs in a task of its own that the caller only waits for: once
/// Twitch has renewed the token, the old refresh token is spent, so a caller
/// that stops waiting (the bot stopping mid-reply) must not lose the new one.
pub struct TokenKeeper {
    inner: Arc<Keeper>,
}

struct Keeper {
    secrets: Arc<dyn SecretStore>,
    profile: Profile,
    account: Account,
    http: reqwest::Client,
    live: Mutex<Live>,
    user_id: String,
    login: String,
}

/// Leaves the token out.
impl fmt::Debug for TokenKeeper {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokenKeeper")
            .field("profile", &self.inner.profile)
            .field("account", &self.inner.account)
            .field("user_id", &self.inner.user_id)
            .field("login", &self.inner.login)
            .finish_non_exhaustive()
    }
}

/// Runs `work` to the end even if the caller stops waiting for it.
async fn finish<T: Send + 'static>(
    work: impl Future<Output = Result<T, TokenError>> + Send + 'static,
) -> Result<T, TokenError> {
    match tokio::spawn(work).await {
        Ok(done) => done,
        Err(err) if err.is_panic() => std::panic::resume_unwind(err.into_panic()),
        // Only when the runtime itself shuts down.
        Err(_) => Err(TokenError::Network("Sermocino is shutting down".to_owned())),
    }
}

impl TokenKeeper {
    /// Loads the saved sign-in of `account`, checks it with Twitch and
    /// refreshes it when Twitch no longer accepts it.
    pub async fn load(
        secrets: Arc<dyn SecretStore>,
        profile: Profile,
        account: Account,
        app: &AppCredentials,
        http: reqwest::Client,
    ) -> Result<Self, TokenError> {
        let app = app.clone();
        let inner = finish(Keeper::load(secrets, profile, account, app, http)).await?;
        Ok(Self {
            inner: Arc::new(inner),
        })
    }

    /// The token to use, refreshed first when it is about to expire.
    /// A renewed token that couldn't be saved is saved again first.
    pub async fn token(&self) -> Result<UserToken, TokenError> {
        let inner = Arc::clone(&self.inner);
        finish(async move { inner.token().await }).await
    }

    /// Refreshes the token now, after Twitch refused it.
    pub async fn refresh_now(&self) -> Result<(), TokenError> {
        let inner = Arc::clone(&self.inner);
        finish(async move { inner.refresh_now().await }).await
    }

    /// Checks the token with Twitch, which asks for this hourly, and
    /// refreshes it when Twitch no longer accepts it.
    pub async fn validate(&self) -> Result<(), TokenError> {
        let inner = Arc::clone(&self.inner);
        finish(async move { inner.validate().await }).await
    }

    pub fn user_id(&self) -> &str {
        &self.inner.user_id
    }

    pub fn login(&self) -> &str {
        &self.inner.login
    }
}

impl Keeper {
    async fn load(
        secrets: Arc<dyn SecretStore>,
        profile: Profile,
        account: Account,
        app: AppCredentials,
        http: reqwest::Client,
    ) -> Result<Self, TokenError> {
        let saved = load_token(secrets.as_ref(), profile, account)?
            .ok_or(TokenError::SignInAgain { account })?;
        let token = UserToken::from_existing_or_refresh_token(
            &http,
            AccessToken::from(saved.access_token.as_str()),
            RefreshToken::from(saved.refresh_token.as_str()),
            ClientId::from(app.client_id.as_str()),
            ClientSecret::from(app.client_secret.as_str()),
        )
        .await
        .map_err(|err| retrieve_error(account, err))?;

        let renewed = token.access_token.secret() != saved.access_token;
        let keeper = Self {
            user_id: token.user_id.as_str().to_owned(),
            login: token.login.as_str().to_owned(),
            secrets,
            profile,
            account,
            http,
            live: Mutex::new(Live {
                token,
                saved_refresh: saved.refresh_token,
                retry_save_at: None,
            }),
        };
        if renewed {
            tracing::info!(
                account = account.label(),
                login = keeper.login,
                "refreshed the Twitch token"
            );
            let mut live = keeper.live.lock().await;
            keeper.save(&mut live);
        }
        Ok(keeper)
    }

    async fn token(&self) -> Result<UserToken, TokenError> {
        let mut live = self.live.lock().await;
        if needs_refresh(live.token.expires_in()) {
            self.refresh(&mut live).await?;
        } else if live.unsaved() {
            self.save_again(&mut live)?;
        }
        Ok(live.token.clone())
    }

    async fn refresh_now(&self) -> Result<(), TokenError> {
        let mut live = self.live.lock().await;
        self.refresh(&mut live).await
    }

    async fn validate(&self) -> Result<(), TokenError> {
        let mut live = self.live.lock().await;
        match live.token.validate_token(&self.http).await {
            Ok(_) => Ok(()),
            Err(ValidationError::NotAuthorized) => self.refresh(&mut live).await,
            Err(err) => Err(validation_error(self.account, err)),
        }
    }

    /// Refreshes a copy, so a failed attempt keeps the refresh token for the
    /// next one; the new token replaces the old and is saved. Twitch has
    /// spent the old refresh token by then, so the new one is kept even when
    /// saving it fails, and saved with the next renewal.
    async fn refresh(&self, live: &mut Live) -> Result<(), TokenError> {
        let mut fresh = live.token.clone();
        fresh
            .refresh_token(&self.http)
            .await
            .map_err(|err| refresh_error(self.account, err))?;
        // Signed out or signed in again in Setup meanwhile: this sign-in is
        // over, and must never be saved back over what Setup left. When the
        // saved sign-in can't be read, the new token is kept unsaved.
        let still_saved = self.still_saved(live);
        if matches!(still_saved, Ok(false)) {
            return Err(signed_out(self.account, "the sign-in changed in Setup"));
        }
        live.token = fresh;
        live.retry_save_at = None;
        tracing::info!(
            account = self.account.label(),
            login = self.login,
            "refreshed the Twitch token"
        );
        if still_saved.is_ok() {
            self.save(live);
        }
        Ok(())
    }

    /// Saves a renewed token that couldn't be saved before, unless Setup
    /// changed the sign-in meanwhile. After a retry fails, the next waits
    /// [`SAVE_RETRY`].
    fn save_again(&self, live: &mut Live) -> Result<(), TokenError> {
        if live.retry_save_at.is_some_and(|at| Instant::now() < at) {
            return Ok(());
        }
        let saved = match self.still_saved(live) {
            Ok(true) => self.save(live),
            Ok(false) => return Err(signed_out(self.account, "the sign-in changed in Setup")),
            // Logged; tried again later.
            Err(_) => false,
        };
        live.retry_save_at = (!saved).then(|| Instant::now() + SAVE_RETRY);
        Ok(())
    }

    /// Whether the saved sign-in is still the one last saved from here. A
    /// damaged entry isn't.
    fn still_saved(&self, live: &Live) -> Result<bool, TokenError> {
        let saved = match load_token(self.secrets.as_ref(), self.profile, self.account) {
            Ok(saved) => saved,
            Err(SecretError::Damaged { .. }) => None,
            Err(err) => {
                tracing::error!(account = self.account.label(), %err, "could not read the saved sign-in");
                return Err(TokenError::Secrets(err));
            }
        };
        Ok(saved.is_some_and(|saved| saved.refresh_token == live.saved_refresh))
    }

    /// Saves the token in use, and says whether it worked. A failure is
    /// logged and leaves it unsaved, to be saved again later.
    fn save(&self, live: &mut Live) -> bool {
        match save_token(
            self.secrets.as_ref(),
            self.profile,
            self.account,
            &saved_token(&live.token),
        ) {
            Ok(()) => {
                live.saved_refresh = live.refresh_token().to_owned();
                true
            }
            Err(err) => {
                tracing::error!(
                    account = self.account.label(),
                    %err,
                    "could not save the refreshed token; keeping it and trying again later"
                );
                false
            }
        }
    }
}

/// The text of a request that failed. The request itself is never quoted:
/// its URL can hold the refresh token and the client secret.
const NO_ANSWER: &str = "no answer from Twitch";

fn retrieve_error(account: Account, err: RetrieveTokenError<reqwest::Error>) -> TokenError {
    match err {
        RetrieveTokenError::ValidationError { error, .. } => validation_error(account, error),
        RetrieveTokenError::RefreshTokenError { error, .. } => refresh_error(account, error),
        _ => network(account, "Twitch's answer couldn't be read".to_owned()),
    }
}

fn validation_error(account: Account, err: ValidationError<reqwest::Error>) -> TokenError {
    match err {
        ValidationError::NotAuthorized | ValidationError::InvalidToken(_) => {
            signed_out(account, "Twitch no longer accepts the token")
        }
        ValidationError::Request(_) => network(account, NO_ANSWER.to_owned()),
        ValidationError::RequestParseError(parse) => network(account, twitch_said(&parse)),
        _ => network(account, "Twitch's answer couldn't be read".to_owned()),
    }
}

/// A refresh Twitch refuses (a 4xx answer) means the sign-in is over.
fn refresh_error(account: Account, err: RefreshTokenError<reqwest::Error>) -> TokenError {
    match err {
        RefreshTokenError::RequestParseError(RequestParseError::TwitchError(reply))
            if reply.status.is_client_error() =>
        {
            signed_out(account, &reply.message)
        }
        RefreshTokenError::NoRefreshToken | RefreshTokenError::NoClientSecretFound => {
            signed_out(account, "nothing to refresh with")
        }
        RefreshTokenError::RequestError(_) => network(account, NO_ANSWER.to_owned()),
        RefreshTokenError::RequestParseError(parse) => network(account, twitch_said(&parse)),
        _ => network(account, "Twitch's answer couldn't be read".to_owned()),
    }
}

fn signed_out(account: Account, reason: &str) -> TokenError {
    tracing::warn!(
        account = account.label(),
        reason,
        "Twitch signed the account out"
    );
    TokenError::SignInAgain { account }
}

fn network(account: Account, detail: String) -> TokenError {
    tracing::warn!(
        account = account.label(),
        detail,
        "could not refresh or check the Twitch token"
    );
    TokenError::Network(detail)
}
