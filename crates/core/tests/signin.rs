use std::net::{Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

use sermocino_core::twitch::account::{Account, SavedToken};
use sermocino_core::twitch::signin::{
    CALLBACK_ADDR, CallbackServer, SIGN_IN_TIMEOUT, SignInError, check_not_same,
};
use sermocino_core::twitch::tokens::needs_refresh;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

const ANY_PORT: SocketAddr = SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::LOCALHOST), 0);

/// A server on a free port, waiting for state `s1` in the background.
async fn waiting(
    timeout: Duration,
    cancel: CancellationToken,
) -> (String, JoinHandle<Result<String, SignInError>>) {
    let server = CallbackServer::bind(ANY_PORT).await.unwrap();
    let base = format!("http://{}", server.local_addr());
    let wait = tokio::spawn(async move { server.wait("s1", timeout, cancel).await });
    (base, wait)
}

async fn visit(url: &str) -> (u16, String) {
    let response = reqwest::get(url).await.unwrap();
    let status = response.status().as_u16();
    (status, response.text().await.unwrap())
}

#[test]
fn the_listener_matches_the_redirect_url() {
    assert_eq!(CALLBACK_ADDR.to_string(), "127.0.0.1:17386");
    assert_eq!(SIGN_IN_TIMEOUT, Duration::from_secs(300));
}

#[tokio::test]
async fn right_state_returns_the_code() {
    let (base, wait) = waiting(Duration::from_secs(10), CancellationToken::new()).await;

    let (status, page) = visit(&format!("{base}/callback?code=abc&state=s1")).await;

    assert_eq!(status, 200);
    assert!(page.contains("You're signed in"), "{page}");
    assert_eq!(wait.await.unwrap().unwrap(), "abc");
}

#[tokio::test]
async fn wrong_state_is_rejected_and_keeps_waiting() {
    let (base, wait) = waiting(Duration::from_secs(10), CancellationToken::new()).await;

    let (status, page) = visit(&format!("{base}/callback?code=abc&state=bad")).await;
    assert_eq!(status, 400);
    assert!(page.contains("This sign-in link is out of date"), "{page}");
    assert!(!wait.is_finished());

    let (status, _) = visit(&format!("{base}/callback?code=xyz&state=s1")).await;
    assert_eq!(status, 200);
    assert_eq!(wait.await.unwrap().unwrap(), "xyz");
}

#[tokio::test]
async fn denial_ends_the_wait() {
    let (base, wait) = waiting(Duration::from_secs(10), CancellationToken::new()).await;

    let (status, page) = visit(&format!(
        "{base}/callback?error=access_denied&error_description=The+user+denied+you+access&state=s1"
    ))
    .await;

    assert_eq!(status, 200);
    assert!(page.contains("Sign-in was cancelled"), "{page}");
    let err = wait.await.unwrap().unwrap_err();
    assert!(matches!(err, SignInError::Denied), "{err:?}");
    assert_eq!(
        err.to_string(),
        "the sign-in was cancelled on Twitch. Start it again to try once more"
    );
}

#[tokio::test]
async fn wait_times_out() {
    let (_base, wait) = waiting(Duration::from_millis(200), CancellationToken::new()).await;

    let err = wait.await.unwrap().unwrap_err();

    assert!(matches!(err, SignInError::TimedOut), "{err:?}");
    assert_eq!(
        err.to_string(),
        "Twitch didn't send you back within 5 minutes. Check that http://localhost:17386/callback is an OAuth Redirect URL of your app in the Twitch developer console"
    );
}

#[tokio::test]
async fn cancel_ends_the_wait() {
    let cancel = CancellationToken::new();
    let (_base, wait) = waiting(SIGN_IN_TIMEOUT, cancel.clone()).await;
    let started = Instant::now();

    tokio::time::sleep(Duration::from_millis(50)).await;
    cancel.cancel();
    let err = wait.await.unwrap().unwrap_err();

    assert!(matches!(err, SignInError::Cancelled), "{err:?}");
    assert!(started.elapsed() < Duration::from_secs(1));
    assert_eq!(
        err.to_string(),
        "the sign-in was stopped in Sermocino. Start it again when you're ready"
    );
}

#[tokio::test]
async fn the_port_is_free_once_the_wait_ends() {
    let server = CallbackServer::bind(ANY_PORT).await.unwrap();
    let addr = server.local_addr();
    let cancel = CancellationToken::new();
    cancel.cancel();

    let _ = server.wait("s1", SIGN_IN_TIMEOUT, cancel).await;

    CallbackServer::bind(addr).await.unwrap();
}

#[tokio::test]
async fn a_taken_port_is_reported() {
    let taken = tokio::net::TcpListener::bind(ANY_PORT).await.unwrap();

    let Err(err) = CallbackServer::bind(taken.local_addr().unwrap()).await else {
        panic!("the taken port was bound again");
    };

    assert!(matches!(err, SignInError::PortInUse), "{err:?}");
    assert_eq!(
        err.to_string(),
        "port 17386 is in use by another program, so Twitch can't send you back to Sermocino. Close the other program, then try again"
    );
}

#[tokio::test]
async fn other_paths_are_not_found() {
    let (base, wait) = waiting(Duration::from_secs(10), CancellationToken::new()).await;

    let (status, _) = visit(&format!("{base}/favicon.ico")).await;
    assert_eq!(status, 404);
    assert!(!wait.is_finished());

    visit(&format!("{base}/callback?code=abc&state=s1")).await;
    assert_eq!(wait.await.unwrap().unwrap(), "abc");
}

#[tokio::test]
async fn a_missing_code_keeps_waiting() {
    let (base, wait) = waiting(Duration::from_secs(10), CancellationToken::new()).await;

    let (status, _) = visit(&format!("{base}/callback?state=s1")).await;
    assert_eq!(status, 400);
    assert!(!wait.is_finished());

    visit(&format!("{base}/callback?code=abc&state=s1")).await;
    assert_eq!(wait.await.unwrap().unwrap(), "abc");
}

fn token(user_id: &str, login: &str) -> SavedToken {
    SavedToken {
        access_token: "a".repeat(30),
        refresh_token: "r".repeat(30),
        user_id: user_id.to_owned(),
        login: login.to_owned(),
        scopes: Vec::new(),
    }
}

#[test]
fn same_account_for_bot_and_channel_is_refused() {
    let other = token("1", "pyx");

    let err = check_not_same(Account::Broadcaster, "1", "pyx", Some(&other)).unwrap_err();

    let SignInError::SameAccount { login, other } = &err else {
        panic!("expected SameAccount, got {err:?}");
    };
    assert_eq!(login, "pyx");
    assert_eq!(*other, Account::Bot);
    assert_eq!(
        err.to_string(),
        "pyx is already signed in as the bot account. Sign in the channel account with its own Twitch account"
    );
}

#[test]
fn a_different_account_or_none_is_fine() {
    let other = token("1", "pyx");
    assert!(check_not_same(Account::Bot, "2", "chan", Some(&other)).is_ok());
    assert!(check_not_same(Account::Bot, "2", "chan", None).is_ok());
}

#[test]
fn refresh_happens_in_the_last_five_minutes() {
    assert!(needs_refresh(Duration::from_secs(299)));
    assert!(!needs_refresh(Duration::from_secs(300)));
}

#[test]
fn a_link_that_cannot_reach_the_window_says_what_to_do() {
    let err = SignInError::Link("the window is closed".to_owned());

    assert_eq!(
        err.to_string(),
        "couldn't pass the sign-in link to the window (the window is closed). Open the window again from the tray icon, then try again"
    );
}
