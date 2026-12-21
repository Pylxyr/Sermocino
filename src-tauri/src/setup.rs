//! Tauri commands for the Twitch setup: the app credentials, signing the two
//! accounts in and out, and who is signed in. The client secret and the
//! tokens never travel back to the window.

use serde::Serialize;
use sermocino_core::bot::setup_complete;
use sermocino_core::profile::Profile;
use sermocino_core::secrets::{SecretError, SecretStore};
use sermocino_core::twitch::REDIRECT_URL;
use sermocino_core::twitch::account::{
    Account, AppCredentials, SavedToken, delete_token, load_app, load_token, save_app, save_token,
};
use sermocino_core::twitch::signin::{self, SignInError, check_not_same};
use tauri::ipc::Channel;
use tauri::{AppHandle, State};
use tokio_util::sync::CancellationToken;

use crate::bot::{refresh_setup, stop_in};
use crate::state::{AppState, lock};

/// A signed-in account, as far as the window needs to know.
#[derive(Debug, Serialize)]
pub struct SignedInDto {
    login: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupDto {
    /// The saved client ID; the secret is never sent.
    client_id: Option<String>,
    bot: Option<SignedInDto>,
    broadcaster: Option<SignedInDto>,
    /// What to list as the OAuth redirect URL in the Twitch developer console.
    redirect_url: String,
    /// The app and both sign-ins are saved, so the bot can start.
    complete: bool,
}

#[tauri::command]
pub fn get_setup(state: State<'_, AppState>) -> Result<SetupDto, String> {
    let profile = *lock(&state.profile);
    setup_of(state.secrets.as_ref(), profile)
}

#[tauri::command]
pub fn save_app_credentials(
    app: AppHandle,
    state: State<'_, AppState>,
    client_id: String,
    client_secret: String,
) -> Result<(), String> {
    save_app_credentials_in(state.secrets.as_ref(), &client_id, &client_secret)?;
    refresh_setup(&app);
    Ok(())
}

fn setup_of(secrets: &dyn SecretStore, profile: Profile) -> Result<SetupDto, String> {
    let app = tolerate_damage(load_app(secrets), "app credentials")?;
    Ok(SetupDto {
        client_id: app.map(|app| app.client_id),
        bot: signed_in(secrets, profile, Account::Bot)?,
        broadcaster: signed_in(secrets, profile, Account::Broadcaster)?,
        redirect_url: REDIRECT_URL.to_owned(),
        complete: setup_complete(secrets, profile),
    })
}

fn signed_in(
    secrets: &dyn SecretStore,
    profile: Profile,
    account: Account,
) -> Result<Option<SignedInDto>, String> {
    let token = tolerate_damage(load_token(secrets, profile, account), account.label())?;
    Ok(token.map(|token| SignedInDto { login: token.login }))
}

/// A damaged entry counts as not set up, so the owner can enter it again and
/// replace it; the log notes it. Any other failure is returned.
fn tolerate_damage<T>(
    loaded: Result<Option<T>, SecretError>,
    what: &str,
) -> Result<Option<T>, String> {
    match loaded {
        Ok(value) => Ok(value),
        Err(SecretError::Damaged { .. }) => {
            tracing::warn!(
                what,
                "the saved entry is damaged; treating it as not set up"
            );
            Ok(None)
        }
        Err(err @ SecretError::Store(_)) => {
            tracing::error!(what, %err, "could not read the saved credentials");
            Err(format!("couldn't read the saved {what}: {err}"))
        }
    }
}

/// Signs in `account` and saves its tokens under the current profile. The
/// link to Twitch's sign-in page goes to the window through `link`, once the
/// callback server listens, for the owner to copy into the browser where that
/// account is signed in; no browser is opened. A sign-in already in progress
/// is stopped first.
#[tauri::command]
pub async fn sign_in(
    app: AppHandle,
    state: State<'_, AppState>,
    account: Account,
    link: Channel<String>,
) -> Result<SignedInDto, String> {
    let profile = *lock(&state.profile);
    let secrets = state.secrets.as_ref();
    let credentials = load_app(secrets)
        .map_err(|err| {
            tracing::error!(%err, "could not read the app credentials");
            format!("couldn't read the saved app credentials: {err}")
        })?
        .ok_or_else(|| "save the Twitch app's client ID and secret first".to_owned())?;

    let cancel = CancellationToken::new();
    if let Some(previous) = lock(&state.sign_in).replace(cancel.clone()) {
        previous.cancel();
    }
    // Waits for a stopped sign-in to free the callback port.
    let _running = state.sign_in_running.lock().await;
    if cancel.is_cancelled() {
        return Err(SignInError::Cancelled.to_string());
    }

    let token = signin::sign_in(
        &credentials,
        account,
        &state.http,
        // The link holds the CSRF state: it goes to this attempt's window
        // only, and is never logged.
        |url| link.send(url.to_string()).map_err(|err| err.to_string()),
        cancel,
    )
    .await
    .map_err(|err| {
        match err {
            SignInError::Cancelled => tracing::info!(account = account.label(), "sign-in stopped"),
            _ => tracing::warn!(account = account.label(), %err, "sign-in failed"),
        }
        err.to_string()
    })?;
    // The bot stops before its sign-in changes, so it never runs on the
    // replaced one; a refused sign-in changes nothing and leaves it running.
    // Held from here, so it can't start again meanwhile, and the profile
    // can't switch.
    let mut bot = state.bot.0.lock().await;
    check_sign_in(secrets, profile, account, &token)?;
    if *lock(&state.profile) == profile {
        stop_in(&app, &mut bot).await;
    }
    let signed_in = save_sign_in(secrets, profile, account, token)?;
    drop(bot);
    refresh_setup(&app);
    Ok(signed_in)
}

/// Stops the sign-in in progress, if any.
#[tauri::command]
pub fn cancel_sign_in(state: State<'_, AppState>) {
    if let Some(cancel) = lock(&state.sign_in).take() {
        cancel.cancel();
    }
}

/// Forgets the sign-in of `account` under the current profile, stopping the
/// bot first: it can't run on a sign-in that is gone.
#[tauri::command]
pub async fn sign_out(
    app: AppHandle,
    state: State<'_, AppState>,
    account: Account,
) -> Result<(), String> {
    let mut bot = state.bot.0.lock().await;
    let profile = *lock(&state.profile);
    stop_in(&app, &mut bot).await;
    sign_out_in(state.secrets.as_ref(), profile, account)?;
    drop(bot);
    refresh_setup(&app);
    Ok(())
}

/// Saves a finished sign-in, unless the same Twitch user is already signed in
/// as the other account.
/// Refuses `token` when it is the account already signed in as the other one.
fn check_sign_in(
    secrets: &dyn SecretStore,
    profile: Profile,
    account: Account,
    token: &SavedToken,
) -> Result<(), String> {
    let other = tolerate_damage(
        load_token(secrets, profile, account.other()),
        account.other().label(),
    )?;
    check_not_same(account, &token.user_id, &token.login, other.as_ref()).map_err(|err| {
        tracing::warn!(
            account = account.label(),
            login = token.login,
            "refused the same account twice"
        );
        err.to_string()
    })
}

fn save_sign_in(
    secrets: &dyn SecretStore,
    profile: Profile,
    account: Account,
    token: SavedToken,
) -> Result<SignedInDto, String> {
    save_token(secrets, profile, account, &token).map_err(|err| {
        tracing::error!(account = account.label(), %err, "could not save the sign-in");
        format!("couldn't save the sign-in: {err}")
    })?;
    tracing::info!(account = account.label(), login = token.login, "signed in");
    Ok(SignedInDto { login: token.login })
}

fn sign_out_in(
    secrets: &dyn SecretStore,
    profile: Profile,
    account: Account,
) -> Result<(), String> {
    delete_token(secrets, profile, account).map_err(|err| {
        tracing::error!(account = account.label(), %err, "could not sign out");
        format!("couldn't sign out the {}: {err}", account.label())
    })?;
    tracing::info!(account = account.label(), "signed out");
    Ok(())
}

fn save_app_credentials_in(
    secrets: &dyn SecretStore,
    client_id: &str,
    client_secret: &str,
) -> Result<(), String> {
    let app = AppCredentials::new(client_id, client_secret).map_err(|err| err.to_string())?;
    save_app(secrets, &app).map_err(|err| {
        tracing::error!(%err, "could not save the app credentials");
        format!("couldn't save the app credentials: {err}")
    })?;
    // The client ID is public; the secret is never logged.
    tracing::info!(client_id = %app.client_id, "saved the app credentials");
    Ok(())
}

#[cfg(test)]
mod tests {
    use sermocino_core::secrets::MemorySecrets;
    use sermocino_core::twitch::account::{SavedToken, save_token};

    use super::*;

    /// A sign-in as `sign_in` keeps it: checked, then saved.
    fn keep_sign_in(
        secrets: &dyn SecretStore,
        profile: Profile,
        account: Account,
        token: SavedToken,
    ) -> Result<SignedInDto, String> {
        check_sign_in(secrets, profile, account, &token)?;
        save_sign_in(secrets, profile, account, token)
    }

    fn token(login: &str) -> SavedToken {
        SavedToken {
            access_token: "access-token-value".to_owned(),
            refresh_token: "refresh-token-value".to_owned(),
            user_id: "42".to_owned(),
            login: login.to_owned(),
            scopes: vec!["user:read:chat".to_owned()],
        }
    }

    #[test]
    fn nothing_is_set_up_at_first() {
        let secrets = MemorySecrets::default();
        let setup = setup_of(&secrets, Profile::Real).unwrap();
        assert_eq!(setup.client_id, None);
        assert!(setup.bot.is_none() && setup.broadcaster.is_none());
        assert_eq!(setup.redirect_url, "http://localhost:17386/callback");
        assert!(!setup.complete);
    }

    #[test]
    fn setup_is_complete_with_the_app_and_both_sign_ins() {
        let secrets = MemorySecrets::default();
        save_app_credentials_in(&secrets, "my-client", "my-secret-value").unwrap();
        keep_sign_in(
            &secrets,
            Profile::Test,
            Account::Bot,
            signed_in_as("1", "bot"),
        )
        .unwrap();
        assert!(!setup_of(&secrets, Profile::Test).unwrap().complete);

        keep_sign_in(
            &secrets,
            Profile::Test,
            Account::Broadcaster,
            signed_in_as("2", "chan"),
        )
        .unwrap();

        let setup = setup_of(&secrets, Profile::Test).unwrap();
        assert!(setup.complete);
        assert!(
            serde_json::to_string(&setup)
                .unwrap()
                .contains(r#""complete":true"#)
        );
        assert!(!setup_of(&secrets, Profile::Real).unwrap().complete);
    }

    #[test]
    fn saved_credentials_show_the_id_and_never_the_secret() {
        let secrets = MemorySecrets::default();
        save_app_credentials_in(&secrets, "  my-client  ", "my-secret-value").unwrap();
        save_token(&secrets, Profile::Test, Account::Bot, &token("somebot")).unwrap();

        let setup = setup_of(&secrets, Profile::Test).unwrap();
        assert_eq!(setup.client_id.as_deref(), Some("my-client"));
        assert_eq!(
            setup.bot.as_ref().map(|b| b.login.as_str()),
            Some("somebot")
        );
        assert!(setup.broadcaster.is_none());

        let sent = serde_json::to_string(&setup).unwrap();
        assert!(sent.contains(r#""clientId":"my-client""#));
        assert!(sent.contains(r#""redirectUrl""#));
        assert!(!sent.contains("my-secret-value"));
        assert!(!sent.contains("token-value"));
    }

    #[test]
    fn sign_ins_belong_to_one_profile() {
        let secrets = MemorySecrets::default();
        save_token(
            &secrets,
            Profile::Test,
            Account::Broadcaster,
            &token("chan"),
        )
        .unwrap();

        let real = setup_of(&secrets, Profile::Real).unwrap();
        assert!(real.broadcaster.is_none());
        let test = setup_of(&secrets, Profile::Test).unwrap();
        assert!(test.broadcaster.is_some());
    }

    #[test]
    fn rejected_credentials_say_what_to_fix() {
        let secrets = MemorySecrets::default();
        let err = save_app_credentials_in(&secrets, "", "secret").unwrap_err();
        assert_eq!(
            err,
            "paste the client ID from your app in the Twitch developer console"
        );
        assert_eq!(secrets.get("twitch-app").unwrap(), None);
    }

    #[test]
    fn a_damaged_entry_counts_as_not_set_up() {
        let secrets = MemorySecrets::default();
        secrets.set("twitch-app", "{").unwrap();
        secrets.set("real/twitch-bot", "{").unwrap();

        let setup = setup_of(&secrets, Profile::Real).unwrap();
        assert_eq!(setup.client_id, None);
        assert!(setup.bot.is_none());
    }

    fn signed_in_as(user_id: &str, login: &str) -> SavedToken {
        SavedToken {
            user_id: user_id.to_owned(),
            ..token(login)
        }
    }

    #[test]
    fn a_sign_in_is_saved_under_the_profile() {
        let secrets = MemorySecrets::default();

        let shown = keep_sign_in(&secrets, Profile::Test, Account::Bot, token("somebot")).unwrap();

        assert_eq!(shown.login, "somebot");
        let saved = load_token(&secrets, Profile::Test, Account::Bot).unwrap();
        assert_eq!(saved, Some(token("somebot")));
        assert_eq!(
            load_token(&secrets, Profile::Real, Account::Bot).unwrap(),
            None
        );
    }

    #[test]
    fn the_bot_account_is_refused_as_the_channel() {
        let secrets = MemorySecrets::default();
        keep_sign_in(
            &secrets,
            Profile::Real,
            Account::Bot,
            signed_in_as("1", "pyx"),
        )
        .unwrap();

        let err = keep_sign_in(
            &secrets,
            Profile::Real,
            Account::Broadcaster,
            signed_in_as("1", "pyx"),
        )
        .unwrap_err();

        assert_eq!(
            err,
            "pyx is already signed in as the bot account. Sign in the channel account with its own Twitch account"
        );
        assert_eq!(
            load_token(&secrets, Profile::Real, Account::Broadcaster).unwrap(),
            None
        );
        // Another user is fine.
        keep_sign_in(
            &secrets,
            Profile::Real,
            Account::Broadcaster,
            signed_in_as("2", "chan"),
        )
        .unwrap();
    }

    #[test]
    fn signing_out_forgets_only_that_account() {
        let secrets = MemorySecrets::default();
        keep_sign_in(
            &secrets,
            Profile::Real,
            Account::Bot,
            signed_in_as("1", "bot"),
        )
        .unwrap();
        keep_sign_in(
            &secrets,
            Profile::Real,
            Account::Broadcaster,
            signed_in_as("2", "chan"),
        )
        .unwrap();

        sign_out_in(&secrets, Profile::Real, Account::Bot).unwrap();
        sign_out_in(&secrets, Profile::Real, Account::Bot).unwrap();

        let setup = setup_of(&secrets, Profile::Real).unwrap();
        assert!(setup.bot.is_none());
        assert_eq!(setup.broadcaster.map(|b| b.login).as_deref(), Some("chan"));
    }

    #[test]
    fn a_store_failure_is_reported() {
        struct Broken;
        impl SecretStore for Broken {
            fn get(&self, _: &str) -> Result<Option<String>, SecretError> {
                Err(SecretError::Store("locked".to_owned()))
            }
            fn set(&self, _: &str, _: &str) -> Result<(), SecretError> {
                Err(SecretError::Store("locked".to_owned()))
            }
            fn delete(&self, _: &str) -> Result<(), SecretError> {
                Ok(())
            }
        }

        assert_eq!(
            setup_of(&Broken, Profile::Real).unwrap_err(),
            "couldn't read the saved app credentials: Windows Credential Manager failed: locked; try again, and if it keeps happening, restart Sermocino"
        );
        assert_eq!(
            save_app_credentials_in(&Broken, "id", "secret").unwrap_err(),
            "couldn't save the app credentials: Windows Credential Manager failed: locked; try again, and if it keeps happening, restart Sermocino"
        );
    }
}
