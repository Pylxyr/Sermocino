//! The Twitch app and the two accounts Sermocino signs in with, and how they
//! are saved. Secrets live only in the [`SecretStore`]; nothing here is ever
//! written to a file or shown by `Debug`.

use std::fmt;

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use thiserror::Error;

use crate::profile::Profile;
use crate::secrets::{SecretError, SecretStore};

/// Twitch's own limit on a client ID and a client secret.
const MAX_LEN: usize = 100;

const APP_KEY: &str = "twitch-app";

/// The two Twitch accounts: the one that writes in chat, and the channel's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Account {
    Bot,
    Broadcaster,
}

impl Account {
    /// How the owner knows it: `bot account` or `channel account`.
    pub fn label(self) -> &'static str {
        match self {
            Account::Bot => "bot account",
            Account::Broadcaster => "channel account",
        }
    }

    /// The other one of the two.
    pub fn other(self) -> Account {
        match self {
            Account::Bot => Account::Broadcaster,
            Account::Broadcaster => Account::Bot,
        }
    }

    /// The part of the saved key that names it.
    fn key_name(self) -> &'static str {
        match self {
            Account::Bot => "bot",
            Account::Broadcaster => "broadcaster",
        }
    }

    /// What a damaged saved sign-in is called in a message.
    fn sign_in_name(self) -> &'static str {
        match self {
            Account::Bot => "bot sign-in",
            Account::Broadcaster => "channel sign-in",
        }
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CredentialsError {
    #[error("paste the client ID from your app in the Twitch developer console")]
    EmptyClientId,
    #[error("paste the client secret from the same app")]
    EmptyClientSecret,
    #[error("the {field} can't contain spaces")]
    Whitespace { field: &'static str },
    #[error("the {field} is longer than Twitch's (100 characters)")]
    TooLong { field: &'static str },
}

/// The Twitch app, shared by both profiles.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppCredentials {
    pub client_id: String,
    pub client_secret: String,
}

impl AppCredentials {
    /// Checks and trims what the owner pasted. The messages say what to do.
    pub fn new(client_id: &str, client_secret: &str) -> Result<Self, CredentialsError> {
        let client_id = checked(client_id, "client ID", CredentialsError::EmptyClientId)?;
        let client_secret = checked(
            client_secret,
            "client secret",
            CredentialsError::EmptyClientSecret,
        )?;
        Ok(Self {
            client_id,
            client_secret,
        })
    }
}

fn checked(
    value: &str,
    field: &'static str,
    empty: CredentialsError,
) -> Result<String, CredentialsError> {
    let value = value.trim();
    if value.is_empty() {
        return Err(empty);
    }
    if value.chars().any(char::is_whitespace) {
        return Err(CredentialsError::Whitespace { field });
    }
    if value.chars().count() > MAX_LEN {
        return Err(CredentialsError::TooLong { field });
    }
    Ok(value.to_owned())
}

/// Leaves the secret out.
impl fmt::Debug for AppCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppCredentials")
            .field("client_id", &self.client_id)
            .finish_non_exhaustive()
    }
}

/// One account's sign-in, as saved.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedToken {
    pub access_token: String,
    pub refresh_token: String,
    pub user_id: String,
    pub login: String,
    pub scopes: Vec<String>,
}

/// Leaves both tokens out.
impl fmt::Debug for SavedToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SavedToken")
            .field("user_id", &self.user_id)
            .field("login", &self.login)
            .field("scopes", &self.scopes)
            .finish_non_exhaustive()
    }
}

fn token_key(profile: Profile, account: Account) -> String {
    format!("{}/twitch-{}", profile.name(), account.key_name())
}

/// Reads and decodes `key`. The decode error is dropped on purpose: serde's
/// messages can quote the value.
fn load_json<T: DeserializeOwned>(
    store: &dyn SecretStore,
    key: &str,
    what: &'static str,
) -> Result<Option<T>, SecretError> {
    let Some(text) = store.get(key)? else {
        return Ok(None);
    };
    serde_json::from_str(&text)
        .map(Some)
        .map_err(|_| SecretError::Damaged { what })
}

fn save_json<T: Serialize>(
    store: &dyn SecretStore,
    key: &str,
    value: &T,
    what: &'static str,
) -> Result<(), SecretError> {
    let text = serde_json::to_string(value).map_err(|_| SecretError::Damaged { what })?;
    store.set(key, &text)
}

/// The saved app, if there is one.
pub fn load_app(store: &dyn SecretStore) -> Result<Option<AppCredentials>, SecretError> {
    load_json(store, APP_KEY, "app credentials")
}

pub fn save_app(store: &dyn SecretStore, app: &AppCredentials) -> Result<(), SecretError> {
    save_json(store, APP_KEY, app, "app credentials")
}

/// The saved sign-in of `account` under `profile`, if there is one.
pub fn load_token(
    store: &dyn SecretStore,
    profile: Profile,
    account: Account,
) -> Result<Option<SavedToken>, SecretError> {
    load_json(store, &token_key(profile, account), account.sign_in_name())
}

pub fn save_token(
    store: &dyn SecretStore,
    profile: Profile,
    account: Account,
    token: &SavedToken,
) -> Result<(), SecretError> {
    save_json(
        store,
        &token_key(profile, account),
        token,
        account.sign_in_name(),
    )
}

/// Forgets a sign-in. One that isn't saved is fine.
pub fn delete_token(
    store: &dyn SecretStore,
    profile: Profile,
    account: Account,
) -> Result<(), SecretError> {
    store.delete(&token_key(profile, account))
}
