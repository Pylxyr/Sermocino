use sermocino_core::profile::Profile;
use sermocino_core::secrets::{MemorySecrets, SecretError, SecretStore};
use sermocino_core::twitch::account::{
    Account, AppCredentials, CredentialsError, SavedToken, delete_token, load_app, load_token,
    save_app, save_token,
};
use sermocino_core::twitch::scopes::{self, BOT_SCOPES};

fn token(login: &str) -> SavedToken {
    SavedToken {
        access_token: "a".repeat(30),
        refresh_token: "r".repeat(30),
        user_id: "123456789".to_owned(),
        login: login.to_owned(),
        scopes: BOT_SCOPES.iter().map(|s| (*s).to_owned()).collect(),
    }
}

#[test]
fn app_credentials_round_trip() {
    let secrets = MemorySecrets::default();
    assert_eq!(load_app(&secrets).unwrap(), None);

    let app = AppCredentials::new("client-id", "client-secret").unwrap();
    save_app(&secrets, &app).unwrap();

    assert_eq!(load_app(&secrets).unwrap(), Some(app));
    assert!(secrets.get("twitch-app").unwrap().is_some());
}

#[test]
fn tokens_are_kept_per_profile_and_account() {
    let secrets = MemorySecrets::default();
    let saved = token("somebot");
    save_token(&secrets, Profile::Test, Account::Bot, &saved).unwrap();

    assert_eq!(
        load_token(&secrets, Profile::Test, Account::Bot).unwrap(),
        Some(saved)
    );
    assert_eq!(
        load_token(&secrets, Profile::Real, Account::Bot).unwrap(),
        None
    );
    assert_eq!(
        load_token(&secrets, Profile::Test, Account::Broadcaster).unwrap(),
        None
    );
    assert!(secrets.get("test/twitch-bot").unwrap().is_some());
}

#[test]
fn deleting_a_token_removes_only_that_one() {
    let secrets = MemorySecrets::default();
    save_token(&secrets, Profile::Test, Account::Bot, &token("bot")).unwrap();
    save_token(
        &secrets,
        Profile::Test,
        Account::Broadcaster,
        &token("chan"),
    )
    .unwrap();

    delete_token(&secrets, Profile::Test, Account::Bot).unwrap();

    assert_eq!(
        load_token(&secrets, Profile::Test, Account::Bot).unwrap(),
        None
    );
    assert!(
        load_token(&secrets, Profile::Test, Account::Broadcaster)
            .unwrap()
            .is_some()
    );
}

#[test]
fn deleting_a_missing_token_is_ok() {
    let secrets = MemorySecrets::default();
    delete_token(&secrets, Profile::Real, Account::Broadcaster).unwrap();
}

#[test]
fn damaged_json_is_reported() {
    let secrets = MemorySecrets::default();
    secrets.set("test/twitch-bot", "{").unwrap();
    secrets.set("real/twitch-broadcaster", "[]").unwrap();
    secrets.set("twitch-app", "nope").unwrap();

    assert!(matches!(
        load_token(&secrets, Profile::Test, Account::Bot),
        Err(SecretError::Damaged {
            what: "bot sign-in"
        })
    ));
    assert!(matches!(
        load_token(&secrets, Profile::Real, Account::Broadcaster),
        Err(SecretError::Damaged {
            what: "channel sign-in"
        })
    ));
    assert!(matches!(
        load_app(&secrets),
        Err(SecretError::Damaged {
            what: "app credentials"
        })
    ));
}

#[test]
fn a_full_token_fits_credential_manager() {
    let saved = SavedToken {
        login: "l".repeat(25),
        ..token("")
    };
    let json = serde_json::to_string(&saved).unwrap();
    // Windows allows 2560 bytes as UTF-16, so 1280 characters; keep clear of it.
    assert!(json.chars().count() <= 1200, "{} characters", json.len());
}

#[test]
fn credentials_are_trimmed_and_checked() {
    let app = AppCredentials::new("  abc  ", "\tsecret\n").unwrap();
    assert_eq!(app.client_id, "abc");
    assert_eq!(app.client_secret, "secret");

    assert!(matches!(
        AppCredentials::new("", "s"),
        Err(CredentialsError::EmptyClientId)
    ));
    assert!(matches!(
        AppCredentials::new("   ", "s"),
        Err(CredentialsError::EmptyClientId)
    ));
    assert!(matches!(
        AppCredentials::new("a", ""),
        Err(CredentialsError::EmptyClientSecret)
    ));
    assert!(matches!(
        AppCredentials::new("a b", "s"),
        Err(CredentialsError::Whitespace { field: "client ID" })
    ));
    assert!(matches!(
        AppCredentials::new("a", "s\ts"),
        Err(CredentialsError::Whitespace {
            field: "client secret"
        })
    ));
    assert!(matches!(
        AppCredentials::new(&"x".repeat(101), "s"),
        Err(CredentialsError::TooLong { field: "client ID" })
    ));
    assert!(AppCredentials::new(&"x".repeat(100), "s").is_ok());
}

#[test]
fn credential_errors_say_what_to_do() {
    let text = |r: Result<AppCredentials, CredentialsError>| r.unwrap_err().to_string();
    assert_eq!(
        text(AppCredentials::new("", "s")),
        "paste the client ID from your app in the Twitch developer console"
    );
    assert_eq!(
        text(AppCredentials::new("a", "")),
        "paste the client secret from the same app"
    );
    assert_eq!(
        text(AppCredentials::new("a b", "s")),
        "the client ID can't contain spaces"
    );
    assert_eq!(
        text(AppCredentials::new("a", &"x".repeat(101))),
        "the client secret is longer than Twitch's (100 characters)"
    );
}

#[test]
fn missing_scopes_lists_what_was_not_granted() {
    let missing = scopes::missing(Account::Bot, &["user:read:chat".to_owned()]);
    assert!(!missing.contains(&"user:read:chat"));
    assert!(missing.contains(&"user:write:chat"));
    assert_eq!(missing.len(), BOT_SCOPES.len() - 1);

    let all: Vec<String> = scopes::BROADCASTER_SCOPES
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    assert!(scopes::missing(Account::Broadcaster, &all).is_empty());
}

#[test]
fn each_account_requires_its_own_scopes() {
    assert_eq!(scopes::required(Account::Bot), BOT_SCOPES);
    assert_eq!(
        scopes::required(Account::Broadcaster),
        scopes::BROADCASTER_SCOPES
    );
    assert_eq!(BOT_SCOPES.len(), 10);
    assert_eq!(scopes::BROADCASTER_SCOPES.len(), 12);
    assert_eq!(Account::Bot.label(), "bot account");
    assert_eq!(Account::Broadcaster.label(), "channel account");
}

#[test]
fn secrets_never_show_in_debug_output() {
    let saved = token("somebot");
    let app = AppCredentials::new("client-id", "very-secret").unwrap();
    let secrets = MemorySecrets::default();
    secrets.set("k", "very-secret").unwrap();

    let shown = format!("{saved:?} {app:?} {secrets:?}");
    assert!(!shown.contains("very-secret"));
    assert!(!shown.contains(&saved.access_token));
    assert!(!shown.contains(&saved.refresh_token));
    assert!(shown.contains("somebot"));
    assert!(shown.contains("client-id"));
}

#[test]
fn secret_errors_offer_a_next_step() {
    assert_eq!(
        SecretError::Store("locked".to_owned()).to_string(),
        "Windows Credential Manager failed: locked; try again, and if it keeps happening, restart Sermocino"
    );
    assert_eq!(
        SecretError::Damaged {
            what: "bot sign-in"
        }
        .to_string(),
        "the saved bot sign-in can't be read; sign in again"
    );
    assert_eq!(
        SecretError::Damaged {
            what: "channel sign-in"
        }
        .to_string(),
        "the saved channel sign-in can't be read; sign in again"
    );
    assert_eq!(
        SecretError::Damaged {
            what: "app credentials"
        }
        .to_string(),
        "the saved app credentials can't be read; enter them again in setup"
    );
}
