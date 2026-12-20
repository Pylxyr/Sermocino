//! The Twitch CLI's mock EventSub WebSocket server, driven from tests.
//!
//! The CLI's control commands (`reconnect`, `close`, `trigger`, …) find "the"
//! running server on their own, so a test holds [`CLI_LOCK`] for as long as
//! its server runs and the CLI tests run one at a time.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sermocino_core::twitch::eventsub::{SubscribeError, Subscriber};

/// Taken by every test that starts a server.
pub static CLI_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Set on every `twitch.exe` the tests run. The CLI asks GitHub for a newer
/// version on each command and crashes when GitHub's rate limit refuses it;
/// tests must not touch the network anyway. A proxy that refuses every
/// connection makes that check fail quietly, while the calls to the local
/// mock server go direct.
const OFFLINE: [(&str, &str); 3] = [
    ("HTTPS_PROXY", "http://127.0.0.1:9"),
    ("HTTP_PROXY", "http://127.0.0.1:9"),
    ("NO_PROXY", "127.0.0.1,localhost"),
];

/// How long the server may take to start listening.
const START_TIMEOUT: Duration = Duration::from_secs(15);

/// A running `twitch event websocket start-server`, killed on drop.
pub struct TwitchCli {
    exe: PathBuf,
    port: u16,
    child: Child,
    log: Arc<Mutex<String>>,
}

impl TwitchCli {
    /// Starts the server on a free port and waits until it accepts
    /// connections. Fails the test when the CLI isn't installed.
    pub async fn start() -> TwitchCli {
        let exe = find_cli();
        let port = free_port();
        let mut child = Command::new(&exe)
            .envs(OFFLINE)
            .args(["event", "websocket", "start-server", "--port"])
            .arg(port.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|e| panic!("couldn't start {}: {e}", exe.display()));
        let log = Arc::new(Mutex::new(String::new()));
        if let Some(out) = child.stdout.take() {
            collect(out, Arc::clone(&log));
        }
        if let Some(err) = child.stderr.take() {
            collect(err, Arc::clone(&log));
        }
        let cli = TwitchCli {
            exe,
            port,
            child,
            log,
        };

        let started = Instant::now();
        while tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_err()
        {
            assert!(
                started.elapsed() < START_TIMEOUT,
                "the Twitch CLI server didn't start on port {port}:\n{}",
                cli.log()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        cli
    }

    pub fn ws_url(&self) -> String {
        format!("ws://127.0.0.1:{}/ws", self.port)
    }

    pub fn subscriptions_url(&self) -> String {
        format!("http://127.0.0.1:{}/eventsub/subscriptions", self.port)
    }

    /// Everything the server printed so far.
    pub fn log(&self) -> String {
        self.log.lock().unwrap().clone()
    }

    /// Clients connected right now, from the latest `[server] Connections: (N)`
    /// line of each server instance (a reconnect starts a new instance).
    pub fn connected_clients(&self) -> usize {
        let mut latest = HashMap::new();
        for line in self.log().lines() {
            let Some((before, after)) = line.split_once("] Connections: (") else {
                continue;
            };
            let Some(server) = before.rsplit('[').next() else {
                continue;
            };
            let Some(count) = after.split(')').next().and_then(|n| n.parse().ok()) else {
                continue;
            };
            latest.insert(server.to_owned(), count);
        }
        latest.values().sum()
    }

    /// Waits up to `timeout` for exactly `count` connected clients.
    pub async fn wait_for_clients(&self, count: usize, timeout: Duration) {
        let started = Instant::now();
        while self.connected_clients() != count {
            assert!(
                started.elapsed() < timeout,
                "expected {count} connected clients, the server says {}:\n{}",
                self.connected_clients(),
                self.log()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Sends `session_reconnect` to every client.
    pub async fn reconnect(&self) {
        self.command(&["event", "websocket", "reconnect"]).await;
    }

    /// Closes a session with a close code such as `4006`.
    pub async fn close(&self, session: &str, reason: &str) {
        self.command(&[
            "event",
            "websocket",
            "close",
            &format!("--session={session}"),
            &format!("--reason={reason}"),
        ])
        .await;
    }

    /// Turns a session's keepalive messages on or off.
    pub async fn keepalive(&self, session: &str, enabled: bool) {
        self.command(&[
            "event",
            "websocket",
            "keepalive",
            &format!("--session={session}"),
            &format!("--enabled={enabled}"),
        ])
        .await;
    }

    /// Sends a mock event (`channel.follow`, …) over the WebSocket.
    pub async fn trigger(&self, event: &str) {
        self.command(&["event", "trigger", event, "--transport=websocket"])
            .await;
    }

    async fn command(&self, args: &[&str]) {
        let output = tokio::process::Command::new(&self.exe)
            .envs(OFFLINE)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .await
            .unwrap_or_else(|e| panic!("couldn't run twitch {args:?}: {e}"));
        assert!(
            output.status.success(),
            "twitch {args:?} failed: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

impl Drop for TwitchCli {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// `TWITCH_CLI`, or `twitch.exe` on `PATH`.
fn find_cli() -> PathBuf {
    if let Some(path) = std::env::var_os("TWITCH_CLI") {
        let path = PathBuf::from(path);
        assert!(
            path.is_file(),
            "TWITCH_CLI is set to {}, which isn't a file",
            path.display()
        );
        return path;
    }
    std::env::var_os("PATH")
        .iter()
        .flat_map(std::env::split_paths)
        .map(|dir| dir.join("twitch.exe"))
        .find(|candidate| candidate.is_file())
        .expect("Twitch CLI not found: install it with winget install Twitch.TwitchCLI")
}

fn free_port() -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("a free port");
    listener.local_addr().expect("its address").port()
}

/// Appends every line of `stream` to `log` on a background thread, which
/// ends when the server exits.
fn collect(stream: impl Read + Send + 'static, log: Arc<Mutex<String>>) {
    std::thread::spawn(move || {
        for line in BufReader::new(stream).lines() {
            let Ok(line) = line else { break };
            let mut log = log.lock().unwrap();
            log.push_str(&line);
            log.push('\n');
        }
    });
}

/// Subscribes to `channel.follow` v2 on the mock server, as Twitch's API would.
pub struct CliSubscriber {
    url: String,
    client: reqwest::Client,
    sessions: Mutex<Vec<String>>,
    subscriptions: Mutex<Vec<String>>,
    unauthorized: AtomicBool,
}

impl CliSubscriber {
    pub fn new(cli: &TwitchCli) -> Self {
        Self {
            url: cli.subscriptions_url(),
            client: reqwest::Client::new(),
            sessions: Mutex::default(),
            subscriptions: Mutex::default(),
            unauthorized: AtomicBool::new(false),
        }
    }

    /// From now on, answer every subscription with `Unauthorized`.
    pub fn answer_unauthorized(&self) {
        self.unauthorized.store(true, Ordering::SeqCst);
    }

    /// Every session ID it was asked to subscribe for, in order.
    pub fn sessions(&self) -> Vec<String> {
        self.sessions.lock().unwrap().clone()
    }

    /// The IDs of the subscriptions the server created, in order.
    pub fn subscriptions(&self) -> Vec<String> {
        self.subscriptions.lock().unwrap().clone()
    }
}

impl Subscriber for CliSubscriber {
    async fn subscribe(&self, session_id: &str) -> Result<(), SubscribeError> {
        self.sessions.lock().unwrap().push(session_id.to_owned());
        if self.unauthorized.load(Ordering::SeqCst) {
            return Err(SubscribeError::Unauthorized);
        }
        let body = serde_json::json!({
            "type": "channel.follow",
            "version": "2",
            "condition": { "broadcaster_user_id": "1", "moderator_user_id": "1" },
            "transport": { "method": "websocket", "session_id": session_id },
        });
        let response = self
            .client
            .post(&self.url)
            .header("Client-Id", "x")
            .header("Authorization", "Bearer x")
            .header("Content-Type", "application/json")
            .body(body.to_string())
            .send()
            .await
            .map_err(|e| SubscribeError::Other(e.to_string()))?;
        let status = response.status();
        let text = response
            .text()
            .await
            .map_err(|e| SubscribeError::Other(e.to_string()))?;
        match status.as_u16() {
            200..=299 => {}
            401 => return Err(SubscribeError::Unauthorized),
            403 => return Err(SubscribeError::Forbidden(text)),
            _ => return Err(SubscribeError::Other(format!("{status}: {text}"))),
        }
        let created: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| SubscribeError::Other(e.to_string()))?;
        let id = created["data"][0]["id"]
            .as_str()
            .ok_or_else(|| SubscribeError::Other(format!("no subscription id in {text}")))?;
        self.subscriptions.lock().unwrap().push(id.to_owned());
        Ok(())
    }
}
