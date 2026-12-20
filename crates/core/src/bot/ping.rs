//! `!ping`: the broadcaster and moderators check that the bot is listening.

use crate::twitch::eventsub::ChatLine;

/// What the bot answers to `!ping`.
pub const PONG: &str = "Pong — Sermocino is connected.";

/// The bot's answer to `line`, if any: [`PONG`] when the broadcaster or a
/// moderator writes `!ping` (in any case, as the first word), never to the
/// bot's own lines.
pub fn reply_for(line: &ChatLine, bot_user_id: &str) -> Option<&'static str> {
    if line.chatter_id == bot_user_id || !(line.is_broadcaster || line.is_moderator) {
        return None;
    }
    let command = line.text.split_whitespace().next()?;
    command.eq_ignore_ascii_case("!ping").then_some(PONG)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOT: &str = "900";

    /// A chat line from a moderator with user ID 100 in channel 1.
    fn line(text: &str) -> ChatLine {
        ChatLine {
            message_id: "m-1".to_owned(),
            chatter_id: "100".to_owned(),
            chatter_login: "amod".to_owned(),
            chatter_name: "AMod".to_owned(),
            text: text.to_owned(),
            is_broadcaster: false,
            is_moderator: true,
        }
    }

    fn viewer(text: &str) -> ChatLine {
        ChatLine {
            is_moderator: false,
            ..line(text)
        }
    }

    fn broadcaster(text: &str) -> ChatLine {
        ChatLine {
            chatter_id: "1".to_owned(),
            is_broadcaster: true,
            is_moderator: false,
            ..line(text)
        }
    }

    #[test]
    fn a_moderator_gets_pong() {
        assert_eq!(reply_for(&line("!ping"), BOT), Some(PONG));
    }

    #[test]
    fn the_broadcaster_gets_pong() {
        assert_eq!(reply_for(&broadcaster("!ping"), BOT), Some(PONG));
    }

    #[test]
    fn viewers_are_ignored() {
        assert_eq!(reply_for(&viewer("!ping"), BOT), None);
    }

    #[test]
    fn the_bot_never_answers_itself() {
        let own = ChatLine {
            chatter_id: BOT.to_owned(),
            ..line("!ping")
        };
        assert_eq!(reply_for(&own, BOT), None);
    }

    #[test]
    fn only_the_exact_command_counts() {
        assert_eq!(reply_for(&line("!PING"), BOT), Some(PONG));
        assert_eq!(reply_for(&line("  !ping now"), BOT), Some(PONG));
        assert_eq!(reply_for(&line("!pingpong"), BOT), None);
        assert_eq!(reply_for(&line("ping"), BOT), None);
        assert_eq!(reply_for(&line(""), BOT), None);
    }
}
