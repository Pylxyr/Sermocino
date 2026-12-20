//! Everything Twitch: the saved accounts, the permissions they need, signing
//! them in, keeping their tokens fresh, reading events over EventSub and
//! calling Helix.

pub mod account;
pub mod eventsub;
pub mod helix;
pub mod scopes;
pub mod signin;
pub mod tokens;

/// Where Twitch sends the browser back after a sign-in. It must be listed
/// under the app's OAuth redirect URLs in the Twitch developer console.
/// [`signin::CALLBACK_ADDR`] listens on its port.
pub const REDIRECT_URL: &str = "http://localhost:17386/callback";
