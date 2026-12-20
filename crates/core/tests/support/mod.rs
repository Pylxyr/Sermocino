//! Helpers shared by integration tests. Each test file that needs them says
//! `mod support;` and uses only some, hence the `allow`.

#[allow(dead_code)]
pub mod twitch_cli;
