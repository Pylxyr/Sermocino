//! A chat message read from a `channel.chat.message` notification.

use serde::Deserialize;

use super::Notification;

/// The subscription type of a chat message.
pub const CHAT_MESSAGE: &str = "channel.chat.message";

/// One line someone wrote in the channel's chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatLine {
    /// Twitch's ID of the chat message (the one a reply points at), not the
    /// ID of the EventSub frame that carried it.
    pub message_id: String,
    pub chatter_id: String,
    pub chatter_login: String,
    pub chatter_name: String,
    pub text: String,
    pub is_broadcaster: bool,
    pub is_moderator: bool,
}

impl ChatLine {
    /// The chat line in a `channel.chat.message` notification; `None` for any
    /// other notification, or one whose event is missing a field.
    pub fn from_notification(n: &Notification) -> Option<ChatLine> {
        if n.subscription_type != CHAT_MESSAGE {
            return None;
        }
        let event = ChatEvent::deserialize(&n.event).ok()?;
        let has_badge = |wanted: &[&str]| {
            event
                .badges
                .iter()
                .flatten()
                .any(|badge| wanted.contains(&badge.set_id.as_str()))
        };
        let is_broadcaster =
            event.chatter_user_id == event.broadcaster_user_id || has_badge(&["broadcaster"]);
        // A lead moderator is a moderator with a different badge.
        let is_moderator = has_badge(&["moderator", "lead_moderator"]);
        Some(ChatLine {
            message_id: event.message_id,
            chatter_id: event.chatter_user_id,
            chatter_login: event.chatter_user_login,
            chatter_name: event.chatter_user_name,
            text: event.message.text,
            is_broadcaster,
            is_moderator,
        })
    }
}

/// The fields of a `channel.chat.message` v1 event that a [`ChatLine`] needs.
#[derive(Deserialize)]
struct ChatEvent {
    broadcaster_user_id: String,
    chatter_user_id: String,
    chatter_user_login: String,
    chatter_user_name: String,
    message_id: String,
    message: ChatText,
    badges: Option<Vec<Badge>>,
}

#[derive(Deserialize)]
struct ChatText {
    text: String,
}

#[derive(Deserialize)]
struct Badge {
    set_id: String,
}
