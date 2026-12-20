//! Everything Twitch: the saved accounts and the permissions they need.

pub mod account;
pub mod scopes;

/// Where Twitch sends the browser back after a sign-in. It must be listed
/// under the app's OAuth redirect URLs in the Twitch developer console.
pub const REDIRECT_URL: &str = "http://localhost:17386/callback";
