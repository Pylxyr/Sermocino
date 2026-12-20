//! Tauri commands for the Twitch setup: the app credentials and who is signed
//! in. The client secret and the tokens never travel back to the window.

use serde::Serialize;
use sermocino_core::profile::Profile;
use sermocino_core::secrets::{SecretError, SecretStore};
use sermocino_core::twitch::REDIRECT_URL;
use sermocino_core::twitch::account::{Account, AppCredentials, load_app, load_token, save_app};
use tauri::State;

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
}

#[tauri::command]
pub fn get_setup(state: State<'_, AppState>) -> Result<SetupDto, String> {
    let profile = *lock(&state.profile);
    setup_of(state.secrets.as_ref(), profile)
}

#[tauri::command]
pub fn save_app_credentials(
    state: State<'_, AppState>,
    client_id: String,
    client_secret: String,
) -> Result<(), String> {
    save_app_credentials_in(state.secrets.as_ref(), &client_id, &client_secret)
}

fn setup_of(secrets: &dyn SecretStore, profile: Profile) -> Result<SetupDto, String> {
    let app = tolerate_damage(load_app(secrets), "app credentials")?;
    Ok(SetupDto {
        client_id: app.map(|app| app.client_id),
        bot: signed_in(secrets, profile, Account::Bot)?,
        broadcaster: signed_in(secrets, profile, Account::Broadcaster)?,
        redirect_url: REDIRECT_URL.to_owned(),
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
