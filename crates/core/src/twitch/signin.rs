//! Signing in a Twitch account: the owner opens the link to Twitch's page in
//! the browser of their choice, and the browser comes back to a small server
//! on `127.0.0.1` with a one-time code that is exchanged for the account's
//! tokens.
//!
//! The link (it holds the CSRF state), the code and the tokens are never
//! logged, never put in an error and never shown by `Debug`.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::Router;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use thiserror::Error;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use twitch_oauth2::tokens::UserTokenBuilder;
use twitch_oauth2::tokens::errors::UserTokenExchangeError;
use twitch_oauth2::{RequestParseError, Scope, TwitchToken, UserToken};
use url::Url;

use super::REDIRECT_URL;
use super::account::{Account, AppCredentials, SavedToken};
use super::scopes::required;
use crate::secrets::SecretError;

/// Where the callback server listens: the port of [`REDIRECT_URL`], on the
/// loopback address only.
pub const CALLBACK_ADDR: SocketAddr =
    SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, CALLBACK_PORT));

const CALLBACK_PORT: u16 = 17386;

/// The path of [`REDIRECT_URL`].
const CALLBACK_PATH: &str = "/callback";

/// How long Sermocino waits for the browser to come back.
pub const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// How long the server may take to finish the last page once the wait is over.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

#[derive(Debug, Error)]
pub enum SignInError {
    #[error(
        "port {CALLBACK_PORT} is in use by another program, so Twitch can't send you back to Sermocino. Close the other program, then try again"
    )]
    PortInUse,
    #[error("the sign-in was cancelled on Twitch. Start it again to try once more")]
    Denied,
    #[error(
        "Twitch didn't send you back within 5 minutes. Check that {REDIRECT_URL} is an OAuth Redirect URL of your app in the Twitch developer console"
    )]
    TimedOut,
    #[error("the sign-in was stopped in Sermocino. Start it again when you're ready")]
    Cancelled,
    #[error(
        "couldn't pass the sign-in link to the window ({0}). Open the window again from the tray icon, then try again"
    )]
    Link(String),
    #[error("Twitch didn't accept the sign-in ({0}). Check the client ID and secret")]
    Exchange(String),
    #[error(
        "{login} is already signed in as the {}. Sign in the {} with its own Twitch account",
        other.label(),
        other.other().label()
    )]
    SameAccount { login: String, other: Account },
    #[error(transparent)]
    Secrets(#[from] SecretError),
}

/// What the browser was sent back with.
type Outcome = Result<String, SignInError>;

/// The one-route server the browser comes back to.
pub struct CallbackServer {
    listener: TcpListener,
    addr: SocketAddr,
}

impl CallbackServer {
    /// Listens on `addr`. A port that can't be had (taken, or reserved by
    /// Windows) is reported as in use; the reason goes to the log.
    pub async fn bind(addr: SocketAddr) -> Result<Self, SignInError> {
        let listener = TcpListener::bind(addr).await.map_err(|err| {
            tracing::warn!(%addr, %err, "could not listen for the Twitch sign-in");
            SignInError::PortInUse
        })?;
        let addr = listener.local_addr().map_err(|err| {
            tracing::warn!(%err, "could not read the sign-in listener's address");
            SignInError::PortInUse
        })?;
        Ok(Self { listener, addr })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// Waits for the browser to come back with `state`, and returns the code
    /// it brought. A visit with another state gets an "out of date" page and
    /// the wait goes on. Ends early on a denial, on `cancel`, or after
    /// `timeout`; the server is closed before this returns.
    pub async fn wait(
        self,
        state: &str,
        timeout: Duration,
        cancel: CancellationToken,
    ) -> Result<String, SignInError> {
        let (sender, outcome) = oneshot::channel();
        let shared = Arc::new(Callback {
            state: state.to_owned(),
            sender: Mutex::new(Some(sender)),
        });
        let app = Router::new()
            .route(CALLBACK_PATH, get(callback))
            .with_state(shared);

        let stop = CancellationToken::new();
        let server = tokio::spawn(
            axum::serve(self.listener, app)
                .with_graceful_shutdown(stop.clone().cancelled_owned())
                .into_future(),
        );

        let result = tokio::select! {
            outcome = outcome => outcome.unwrap_or(Err(SignInError::Cancelled)),
            () = tokio::time::sleep(timeout) => Err(SignInError::TimedOut),
            () = cancel.cancelled() => Err(SignInError::Cancelled),
        };

        // Lets the last page reach the browser, then frees the port.
        stop.cancel();
        match tokio::time::timeout(SHUTDOWN_GRACE, server).await {
            Ok(Ok(Ok(()))) => {}
            Ok(Ok(Err(err))) => tracing::warn!(%err, "the sign-in server failed"),
            Ok(Err(err)) => tracing::warn!(%err, "the sign-in server stopped unexpectedly"),
            Err(_) => tracing::warn!("the sign-in server took too long to close"),
        }
        result
    }
}

/// What the route needs: the expected state and where to send the outcome.
struct Callback {
    state: String,
    sender: Mutex<Option<oneshot::Sender<Outcome>>>,
}

impl Callback {
    /// Ends the wait with `outcome`; `false` when it has already ended.
    fn finish(&self, outcome: Outcome) -> bool {
        let sender = self
            .sender
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        sender.is_some_and(|sender| sender.send(outcome).is_ok())
    }
}

async fn callback(
    State(shared): State<Arc<Callback>>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    if query.get("state").map(String::as_str) != Some(shared.state.as_str()) {
        tracing::warn!("the browser came back from an older sign-in; still waiting");
        return out_of_date();
    }
    if let Some(error) = query.get("error") {
        // Twitch's error name (such as `access_denied`) holds no secret.
        tracing::info!(
            error = error.as_str(),
            "the sign-in was not allowed on Twitch"
        );
        return if shared.finish(Err(SignInError::Denied)) {
            page(
                StatusCode::OK,
                "Sign-in was cancelled",
                "Go back to Sermocino to try again. You can close this tab.",
            )
        } else {
            out_of_date()
        };
    }
    let Some(code) = query.get("code") else {
        tracing::warn!("the browser came back without a code; still waiting");
        return out_of_date();
    };
    if shared.finish(Ok(code.clone())) {
        page(
            StatusCode::OK,
            "You're signed in",
            "Go back to Sermocino to finish. You can close this tab.",
        )
    } else {
        out_of_date()
    }
}

fn out_of_date() -> Response {
    page(
        StatusCode::BAD_REQUEST,
        "This sign-in link is out of date",
        "Start the sign-in again from Sermocino.",
    )
}

fn page(status: StatusCode, title: &str, text: &str) -> Response {
    let body = format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>{title} - Sermocino</title>\
         <style>body{{font-family:system-ui,sans-serif;margin:4rem auto;max-width:32rem;padding:0 1rem;line-height:1.5}}</style>\
         </head><body><h1>{title}</h1><p>{text}</p></body></html>"
    );
    (status, Html(body)).into_response()
}

/// Refuses a sign-in of `account` by the Twitch user that is already signed in
/// as the other account (`other`).
pub fn check_not_same(
    account: Account,
    user_id: &str,
    login: &str,
    other: Option<&SavedToken>,
) -> Result<(), SignInError> {
    match other {
        Some(other) if other.user_id == user_id => Err(SignInError::SameAccount {
            login: login.to_owned(),
            other: account.other(),
        }),
        _ => Ok(()),
    }
}

/// Signs in `account`: hands the link to Twitch's page to `hand_over`, for
/// the owner to open in a browser, waits for the browser to come back, and
/// exchanges the code for the account's tokens. The callback server listens
/// before the link is handed over.
pub async fn sign_in(
    app: &AppCredentials,
    account: Account,
    http: &reqwest::Client,
    hand_over: impl FnOnce(&Url) -> Result<(), String>,
    cancel: CancellationToken,
) -> Result<SavedToken, SignInError> {
    let redirect = Url::parse(REDIRECT_URL).expect("REDIRECT_URL is a valid URL");
    let scopes = required(account)
        .iter()
        .map(|scope| Scope::parse(*scope))
        .collect();
    let mut builder =
        UserTokenBuilder::new(app.client_id.as_str(), app.client_secret.as_str(), redirect)
            .set_scopes(scopes)
            .force_verify(true);
    let (url, csrf) = builder.generate_url();

    let server = CallbackServer::bind(CALLBACK_ADDR).await?;
    hand_over(&url).map_err(SignInError::Link)?;
    tracing::info!(account = account.label(), "waiting for the Twitch sign-in");
    let code = server
        .wait(csrf.secret(), SIGN_IN_TIMEOUT, cancel.clone())
        .await?;

    let token = tokio::select! {
        token = builder.get_user_token(http, csrf.secret(), &code) => token.map_err(exchange_error)?,
        () = cancel.cancelled() => return Err(SignInError::Cancelled),
    };
    Ok(saved_token(&token))
}

/// What is saved of `token`.
pub(crate) fn saved_token(token: &UserToken) -> SavedToken {
    SavedToken {
        access_token: token.access_token.secret().to_owned(),
        refresh_token: token
            .refresh_token
            .as_ref()
            .map(|t| t.secret().to_owned())
            .unwrap_or_default(),
        user_id: token.user_id.as_str().to_owned(),
        login: token.login.as_str().to_owned(),
        scopes: token
            .scopes()
            .iter()
            .map(|s| s.as_str().to_owned())
            .collect(),
    }
}

/// Why the exchange failed, without the request: its URL holds the code and
/// the client secret, so a request error's own text is never used.
fn exchange_error(err: UserTokenExchangeError<reqwest::Error>) -> SignInError {
    let detail = match &err {
        UserTokenExchangeError::RequestError(_) => "no answer from Twitch".to_owned(),
        UserTokenExchangeError::RequestParseError(parse) => twitch_said(parse),
        UserTokenExchangeError::StateMismatch => "the sign-in link was out of date".to_owned(),
        _ => "the new sign-in couldn't be checked".to_owned(),
    };
    tracing::warn!(detail, "Twitch did not accept the sign-in");
    SignInError::Exchange(detail)
}

/// Twitch's own message for a refused request, or a plain description.
/// Decoding errors are not quoted: they can repeat what was received.
pub(crate) fn twitch_said(err: &RequestParseError) -> String {
    match err {
        RequestParseError::TwitchError(reply) => {
            format!("{}: {}", reply.status.as_u16(), reply.message)
        }
        RequestParseError::Other(status) => format!("Twitch answered {}", status.as_u16()),
        _ => "Twitch's answer couldn't be read".to_owned(),
    }
}
