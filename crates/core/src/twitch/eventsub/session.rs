//! The EventSub session as a state machine: each frame Twitch sends becomes
//! one [`Action`] for the I/O loop in [`super::run`] to carry out. Nothing
//! here touches the network, so it is tested with Twitch's own example frames.

use std::collections::{HashSet, VecDeque};
use std::time::Duration;

use serde::Deserialize;
use twitch_api::eventsub::{Event, EventsubWebsocketData};

use super::{Notification, SessionError, SessionEvent};

/// How many notification IDs are remembered to drop a redelivered one.
const REMEMBERED: usize = 500;

/// The parts of every frame that decide what it is. Notifications and
/// revocations are read from here, so an event type `twitch_api` doesn't
/// know still arrives, as raw JSON; session frames go through `twitch_api`.
#[derive(Deserialize)]
struct Envelope {
    metadata: Metadata,
    payload: serde_json::Value,
}

#[derive(Deserialize)]
struct Metadata {
    message_type: String,
    message_id: String,
    subscription_type: Option<String>,
}

/// What the I/O loop does with a frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Create the subscriptions for this new session, then report `Connected`.
    Subscribe { session_id: String },
    /// Pass the event on.
    Emit(SessionEvent),
    /// Open the given URL, then close the current socket once it welcomes us.
    MoveTo { reconnect_url: String },
    /// End the session with this error.
    Fail(SessionError),
    /// Nothing to do.
    Ignore,
}

/// The state kept across frames and across connections.
#[derive(Debug, Default)]
pub struct Session {
    /// Notification IDs in the order they arrived, oldest first.
    seen_order: VecDeque<String>,
    seen: HashSet<String>,
    keepalive: Option<Duration>,
}

impl Session {
    pub fn new() -> Self {
        Self::default()
    }

    /// The action for one text frame. `fresh` is true on a connection opened
    /// from scratch and false on one opened from a `reconnect_url`.
    pub fn on_frame(&mut self, frame: &str, fresh: bool) -> Action {
        let envelope: Envelope = match serde_json::from_str(frame) {
            Ok(envelope) => envelope,
            Err(e) => {
                tracing::warn!(error = %e, "ignored an EventSub frame that isn't valid JSON");
                return Action::Ignore;
            }
        };
        let metadata = envelope.metadata;
        match metadata.message_type.as_str() {
            "session_welcome" | "session_keepalive" | "session_reconnect" => {
                self.on_session_frame(frame, fresh)
            }
            "notification" => {
                let (Some(subscription_type), Some(event)) =
                    (metadata.subscription_type, envelope.payload.get("event"))
                else {
                    tracing::warn!(
                        message_id = %metadata.message_id,
                        "ignored an EventSub notification without a type or an event"
                    );
                    return Action::Ignore;
                };
                if !self.remember(&metadata.message_id) {
                    tracing::debug!(message_id = %metadata.message_id, "dropped a redelivered notification");
                    return Action::Ignore;
                }
                Action::Emit(SessionEvent::Notification(Notification {
                    message_id: metadata.message_id,
                    subscription_type,
                    event: event.clone(),
                }))
            }
            "revocation" => {
                let status = envelope.payload["subscription"]["status"]
                    .as_str()
                    .unwrap_or("unknown")
                    .to_owned();
                tracing::warn!(
                    message_id = %metadata.message_id,
                    subscription_type = metadata.subscription_type.as_deref().unwrap_or("unknown"),
                    %status,
                    "Twitch revoked a subscription"
                );
                Action::Fail(SessionError::Revoked(status))
            }
            other => {
                tracing::warn!(
                    message_type = other,
                    "ignored an unknown EventSub message type"
                );
                Action::Ignore
            }
        }
    }

    /// A welcome, keepalive or reconnect frame, read with `twitch_api`.
    fn on_session_frame(&mut self, frame: &str, fresh: bool) -> Action {
        let data = match Event::parse_websocket(frame) {
            Ok(data) => data,
            Err(e) => {
                tracing::warn!(error = %e, "ignored an EventSub session frame that couldn't be read");
                return Action::Ignore;
            }
        };
        match data {
            EventsubWebsocketData::Welcome { payload, .. } => {
                let session = payload.session;
                self.keepalive = session
                    .keepalive_timeout_seconds
                    .and_then(|seconds| u64::try_from(seconds).ok())
                    .map(Duration::from_secs);
                tracing::info!(session_id = %session.id, fresh, "EventSub session welcomed");
                if fresh {
                    Action::Subscribe {
                        session_id: session.id.into_owned(),
                    }
                } else {
                    Action::Emit(SessionEvent::Connected)
                }
            }
            EventsubWebsocketData::Reconnect { payload, .. } => match payload.session.reconnect_url
            {
                Some(url) => {
                    tracing::info!("Twitch asked to move the EventSub session");
                    Action::MoveTo {
                        reconnect_url: url.into_owned(),
                    }
                }
                None => {
                    tracing::warn!("ignored an EventSub reconnect without a URL");
                    Action::Ignore
                }
            },
            _ => Action::Ignore,
        }
    }

    /// Records a notification ID; false if it was already recorded.
    fn remember(&mut self, message_id: &str) -> bool {
        if self.seen.contains(message_id) {
            return false;
        }
        if self.seen_order.len() == REMEMBERED
            && let Some(oldest) = self.seen_order.pop_front()
        {
            self.seen.remove(&oldest);
        }
        self.seen_order.push_back(message_id.to_owned());
        self.seen.insert(message_id.to_owned());
        true
    }

    /// The longest silence Twitch promised in its last welcome.
    pub fn keepalive(&self) -> Option<Duration> {
        self.keepalive
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::twitch::eventsub::{ChatLine, backoff};

    const WELCOME: &str = include_str!("../../../tests/fixtures/eventsub/welcome.json");
    const KEEPALIVE: &str = include_str!("../../../tests/fixtures/eventsub/keepalive.json");
    const CHAT: &str = include_str!("../../../tests/fixtures/eventsub/chat_notification.json");
    const RECONNECT: &str = include_str!("../../../tests/fixtures/eventsub/session_reconnect.json");
    const REVOCATION: &str = include_str!("../../../tests/fixtures/eventsub/revocation.json");

    fn notification(action: Action) -> Notification {
        match action {
            Action::Emit(SessionEvent::Notification(n)) => n,
            other => panic!("expected a notification, got {other:?}"),
        }
    }

    #[test]
    fn backoff_doubles_to_thirty_seconds() {
        let seconds: Vec<u64> = (1..=7).map(|attempt| backoff(attempt).as_secs()).collect();
        assert_eq!(seconds, [1, 2, 4, 8, 16, 30, 30]);
    }

    #[test]
    fn a_fresh_welcome_asks_to_subscribe() {
        let mut session = Session::new();

        let action = session.on_frame(WELCOME, true);

        assert_eq!(
            action,
            Action::Subscribe {
                session_id: "AQoQILE98gtqShGmLD7AM6yJThAB".into()
            }
        );
        assert_eq!(session.keepalive(), Some(Duration::from_secs(10)));
    }

    #[test]
    fn a_welcome_after_a_move_does_not_subscribe() {
        let mut session = Session::new();

        assert_eq!(
            session.on_frame(WELCOME, false),
            Action::Emit(SessionEvent::Connected)
        );
    }

    #[test]
    fn a_keepalive_is_ignored() {
        // Read, not just ignored as unreadable (which would log a warning).
        assert!(matches!(
            Event::parse_websocket(KEEPALIVE),
            Ok(EventsubWebsocketData::Keepalive { .. })
        ));
        assert_eq!(Session::new().on_frame(KEEPALIVE, true), Action::Ignore);
    }

    #[test]
    fn chat_becomes_a_chat_line() {
        let n = notification(Session::new().on_frame(CHAT, true));
        assert_eq!(n.message_id, "befa7b53-d79d-478f-86b9-120f112b044e");
        assert_eq!(n.subscription_type, "channel.chat.message");

        let line = ChatLine::from_notification(&n).expect("a chat line");

        assert_eq!(
            line,
            ChatLine {
                message_id: "cc106a89-1814-919d-454c-f4f2f970aae7".into(),
                chatter_id: "4145994".into(),
                chatter_login: "viewer32".into(),
                chatter_name: "viewer32".into(),
                text: "!ping".into(),
                is_broadcaster: false,
                is_moderator: true,
            }
        );
    }

    #[test]
    fn only_chat_notifications_are_chat_lines() {
        let mut n = notification(Session::new().on_frame(CHAT, true));
        n.subscription_type = "channel.follow".into();

        assert_eq!(ChatLine::from_notification(&n), None);
    }

    #[test]
    fn duplicate_message_ids_are_delivered_once() {
        let mut session = Session::new();
        session.on_frame(WELCOME, true);
        assert!(matches!(
            session.on_frame(CHAT, true),
            Action::Emit(SessionEvent::Notification(_))
        ));

        // A new connection: the IDs seen on the old one still count.
        session.on_frame(WELCOME, true);

        assert_eq!(session.on_frame(CHAT, true), Action::Ignore);
    }

    #[test]
    fn only_the_last_500_ids_are_remembered() {
        let mut session = Session::new();
        let with_id =
            |id: usize| CHAT.replace("befa7b53-d79d-478f-86b9-120f112b044e", &id.to_string());
        for id in 0..=REMEMBERED {
            notification(session.on_frame(&with_id(id), true));
        }

        // Id 0 has been forgotten; id 2 is still remembered.
        notification(session.on_frame(&with_id(0), true));
        assert_eq!(session.on_frame(&with_id(2), true), Action::Ignore);
    }

    #[test]
    fn reconnect_frame_moves_to_its_url() {
        assert_eq!(
            Session::new().on_frame(RECONNECT, true),
            Action::MoveTo {
                reconnect_url: "wss://eventsub.wss.twitch.tv?...".into()
            }
        );
    }

    #[test]
    fn revocation_fails_the_session() {
        assert_eq!(
            Session::new().on_frame(REVOCATION, true),
            Action::Fail(SessionError::Revoked("authorization_revoked".into()))
        );
    }

    #[test]
    fn garbage_is_ignored() {
        let mut session = Session::new();
        assert_eq!(session.on_frame("{", true), Action::Ignore);
        assert_eq!(
            session.on_frame(
                r#"{"metadata":{"message_type":"mystery","message_id":"1"},"payload":{}}"#,
                true
            ),
            Action::Ignore
        );
    }
}
