//! `TokenKeeper` against a stand-in for Twitch's OAuth endpoints. The
//! endpoints' address is read once per process from `TWITCH_OAUTH2_URL`, so
//! this file holds a single test.

use std::collections::HashMap;
use std::sync::Arc;

use axum::Router;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use sermocino_core::profile::Profile;
use sermocino_core::secrets::{MemorySecrets, SecretStore};
use sermocino_core::twitch::account::{
    Account, AppCredentials, SavedToken, delete_token, load_token, save_token,
};
use sermocino_core::twitch::tokens::{TokenError, TokenKeeper};
use tokio::net::TcpListener;

const VALID: &[&str] = &["good-access", "fresh-access"];

fn json(status: StatusCode, body: &str) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/json")],
        body.to_owned(),
    )
        .into_response()
}

async fn validate(headers: HeaderMap) -> Response {
    let auth = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    if VALID.iter().any(|t| auth == format!("OAuth {t}")) {
        json(
            StatusCode::OK,
            r#"{"client_id":"cid","login":"somebot","user_id":"42","scopes":["user:read:chat"],"expires_in":14000}"#,
        )
    } else {
        json(
            StatusCode::UNAUTHORIZED,
            r#"{"status":401,"message":"invalid access token"}"#,
        )
    }
}

/// A refresh: the form is in the body.
async fn token(body: String) -> Response {
    let form: HashMap<String, String> = url::form_urlencoded::parse(body.as_bytes())
        .into_owned()
        .collect();
    if form.get("refresh_token").map(String::as_str) == Some("good-refresh") {
        json(
            StatusCode::OK,
            r#"{"access_token":"fresh-access","refresh_token":"fresh-refresh","expires_in":14000,"scope":["user:read:chat"],"token_type":"bearer"}"#,
        )
    } else {
        json(
            StatusCode::BAD_REQUEST,
            r#"{"status":400,"message":"Invalid refresh token"}"#,
        )
    }
}

fn saved(access: &str, refresh: &str) -> SavedToken {
    SavedToken {
        access_token: access.to_owned(),
        refresh_token: refresh.to_owned(),
        user_id: "42".to_owned(),
        login: "somebot".to_owned(),
        scopes: vec!["user:read:chat".to_owned()],
    }
}

async fn keeper(
    secrets: &Arc<MemorySecrets>,
    token: Option<SavedToken>,
) -> Result<TokenKeeper, TokenError> {
    let store: Arc<dyn SecretStore> = secrets.clone();
    match token {
        Some(token) => save_token(store.as_ref(), Profile::Test, Account::Bot, &token).unwrap(),
        None => store.delete("test/twitch-bot").unwrap(),
    }
    let app = AppCredentials::new("cid", "the-client-secret").unwrap();
    TokenKeeper::load(
        store,
        Profile::Test,
        Account::Bot,
        &app,
        reqwest::Client::new(),
    )
    .await
}

fn stored(secrets: &MemorySecrets) -> SavedToken {
    load_token(secrets, Profile::Test, Account::Bot)
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn tokens_are_checked_refreshed_and_saved() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let twitch = Router::new()
        .route("/validate", get(validate))
        .route("/token", post(token));
    tokio::spawn(axum::serve(listener, twitch).into_future());
    // SAFETY: the only test in this binary, set before anything reads it.
    unsafe { std::env::set_var("TWITCH_OAUTH2_URL", format!("http://{addr}/")) };
    let secrets = Arc::new(MemorySecrets::default());

    // A token Twitch accepts is used as saved.
    let kept = keeper(&secrets, Some(saved("good-access", "good-refresh")))
        .await
        .unwrap();
    assert_eq!((kept.user_id(), kept.login()), ("42", "somebot"));
    assert_eq!(
        kept.token().await.unwrap().access_token.secret(),
        "good-access"
    );
    kept.validate().await.unwrap();
    assert_eq!(stored(&secrets).access_token, "good-access");
    let shown = format!("{kept:?}");
    assert!(
        shown.contains("somebot") && !shown.contains("access"),
        "{shown}"
    );

    // After a 401, a refresh replaces it and is saved.
    kept.refresh_now().await.unwrap();
    assert_eq!(
        kept.token().await.unwrap().access_token.secret(),
        "fresh-access"
    );
    let after = stored(&secrets);
    assert_eq!(
        (after.access_token.as_str(), after.refresh_token.as_str()),
        ("fresh-access", "fresh-refresh")
    );
    assert_eq!(after.login, "somebot");

    // An expired token is refreshed on load and saved.
    let kept = keeper(&secrets, Some(saved("expired-access", "good-refresh")))
        .await
        .unwrap();
    assert_eq!(
        kept.token().await.unwrap().access_token.secret(),
        "fresh-access"
    );
    assert_eq!(stored(&secrets).access_token, "fresh-access");

    // Signed out while the token was in use: a refresh never saves it back.
    let kept = keeper(&secrets, Some(saved("good-access", "good-refresh")))
        .await
        .unwrap();
    delete_token(secrets.as_ref(), Profile::Test, Account::Bot).unwrap();
    let err = kept.refresh_now().await.unwrap_err();
    assert!(matches!(err, TokenError::SignInAgain { .. }), "{err:?}");
    assert_eq!(
        load_token(secrets.as_ref(), Profile::Test, Account::Bot).unwrap(),
        None
    );

    // Signed in again meanwhile: the new sign-in is kept, not overwritten.
    let kept = keeper(&secrets, Some(saved("good-access", "good-refresh")))
        .await
        .unwrap();
    let newer = saved("newer-access", "newer-refresh");
    save_token(secrets.as_ref(), Profile::Test, Account::Bot, &newer).unwrap();
    let err = kept.refresh_now().await.unwrap_err();
    assert!(matches!(err, TokenError::SignInAgain { .. }), "{err:?}");
    assert_eq!(stored(&secrets), newer);

    // A refresh Twitch refuses means signing in again; nothing secret is said.
    let err = keeper(&secrets, Some(saved("expired-access", "revoked-refresh")))
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            TokenError::SignInAgain {
                account: Account::Bot
            }
        ),
        "{err:?}"
    );
    assert_eq!(
        err.to_string(),
        "Twitch signed out the bot account. Sign it in again in Setup"
    );
    let said = format!("{err} {err:?}");
    assert!(
        !said.contains("revoked") && !said.contains("secret"),
        "{said}"
    );

    // No saved sign-in at all.
    let err = keeper(&secrets, None).await.unwrap_err();
    assert!(
        matches!(
            err,
            TokenError::SignInAgain {
                account: Account::Bot
            }
        ),
        "{err:?}"
    );
}
