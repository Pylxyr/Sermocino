//! The permissions each Twitch sign-in asks for.

use super::account::Account;

/// What the bot account is asked to allow.
pub const BOT_SCOPES: &[&str] = &[
    "user:read:chat",
    "user:write:chat",
    "user:bot",
    "moderator:read:followers",
    "moderator:manage:chat_messages",
    "moderator:manage:banned_users",
    "moderator:manage:warnings",
    "moderator:manage:chat_settings",
    "moderator:manage:shield_mode",
    "moderator:manage:shoutouts",
];

/// What the channel (broadcaster) account is asked to allow.
pub const BROADCASTER_SCOPES: &[&str] = &[
    "channel:bot",
    "channel:read:subscriptions",
    "bits:read",
    "channel:read:hype_train",
    "channel:manage:polls",
    "channel:manage:predictions",
    "channel:manage:redemptions",
    "channel:read:ads",
    "channel:edit:commercial",
    "channel:manage:broadcast",
    "clips:edit",
    "moderation:read",
];

/// The permissions `account` has to grant.
pub fn required(account: Account) -> &'static [&'static str] {
    match account {
        Account::Bot => BOT_SCOPES,
        Account::Broadcaster => BROADCASTER_SCOPES,
    }
}

/// The permissions `account` needs that are not in `granted`, in the order
/// they are asked for.
pub fn missing(account: Account, granted: &[String]) -> Vec<&'static str> {
    required(account)
        .iter()
        .copied()
        .filter(|scope| !granted.iter().any(|g| g == scope))
        .collect()
}
