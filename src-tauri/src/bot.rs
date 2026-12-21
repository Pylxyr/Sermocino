//! Starting and stopping the bot from the window and the tray, and telling
//! both where it is: every change goes out as the `bot-state` event and to
//! the tray.

use std::sync::Arc;

use sermocino_core::bot::{Bot, BotState, setup_complete};
use tauri::async_runtime::{JoinHandle, Mutex};
use tauri::{AppHandle, Emitter, Manager};

use crate::state::{AppState, lock};
use crate::tray;

/// The event that carries every change of [`BotState`] to the window.
pub const BOT_STATE_EVENT: &str = "bot-state";

/// The bot, while there is one: running, or failed and not yet stopped.
/// Held while the bot starts or stops, so the two never overlap.
#[derive(Default)]
pub struct BotSlot(pub Mutex<Option<Running>>);

pub struct Running {
    bot: Bot,
    /// Passes the bot's changes on; ends after its last one.
    forwarder: JoinHandle<()>,
}

#[tauri::command]
pub async fn start_bot(app: AppHandle) {
    let state = app.state::<AppState>();
    let mut slot = state.bot.0.lock().await;
    start_in(&app, &mut slot).await;
}

#[tauri::command]
pub async fn stop_bot(app: AppHandle) {
    let state = app.state::<AppState>();
    let mut slot = state.bot.0.lock().await;
    stop_in(&app, &mut slot).await;
}

#[tauri::command]
pub async fn get_bot_state(app: AppHandle) -> BotState {
    let state = app.state::<AppState>();
    let slot = state.bot.0.lock().await;
    slot.as_ref().map_or(BotState::Stopped, |running| {
        running.bot.state().borrow().clone()
    })
}

/// Stops a running bot, or starts one: the tray's Start / Stop item.
pub async fn toggle(app: &AppHandle) {
    let state = app.state::<AppState>();
    let mut slot = state.bot.0.lock().await;
    if is_running(&slot) {
        stop_in(app, &mut slot).await;
    } else {
        start_in(app, &mut slot).await;
    }
}

fn is_running(slot: &Option<Running>) -> bool {
    slot.as_ref()
        .is_some_and(|running| running.bot.state().borrow().is_running())
}

/// Starts the bot for the current profile, unless it runs already. A bot
/// that failed is cleared away first.
async fn start_in(app: &AppHandle, slot: &mut Option<Running>) {
    if is_running(slot) {
        return;
    }
    if let Some(failed) = slot.take() {
        failed.bot.stop().await;
        let _ = failed.forwarder.await;
    }
    let state = app.state::<AppState>();
    let profile = *lock(&state.profile);
    let bot = Bot::start(Arc::clone(&state.secrets), profile, state.http.clone());
    let forwarder = forward(app.clone(), &bot);
    *slot = Some(Running { bot, forwarder });
}

/// Stops the bot, if there is one, and waits until it has closed its
/// connection to Twitch and its last state has gone out.
pub async fn stop_in(app: &AppHandle, slot: &mut Option<Running>) {
    let Some(Running { bot, forwarder }) = slot.take() else {
        return;
    };
    let last = bot.state();
    bot.stop().await;
    let _ = forwarder.await;
    // A bot that failed on its own ended as failed; stopping clears that.
    if *last.borrow() != BotState::Stopped {
        publish(app, &BotState::Stopped);
    }
}

/// Stops the bot as Sermocino quits, without touching the tray or the
/// window, which are going away: this runs on the thread they would need.
///
/// A Start or Stop in progress is waited for first. That is safe here because
/// no holder of the slot waits for this thread: the window event and the tray
/// update a holder may send are queued to it, never awaited (see `publish`).
pub fn stop_on_exit(app: &AppHandle) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    tauri::async_runtime::block_on(async {
        let mut slot = state.bot.0.lock().await;
        let Some(Running { bot, forwarder }) = slot.take() else {
            return;
        };
        forwarder.abort();
        bot.stop().await;
    });
}

/// Tells the tray whether the current profile's setup is complete, after the
/// setup or the profile changes.
pub fn refresh_setup(app: &AppHandle) {
    let state = app.state::<AppState>();
    let profile = *lock(&state.profile);
    tray::set_setup_complete(app, setup_complete(state.secrets.as_ref(), profile));
}

/// Passes every change of the bot's state to the window and the tray,
/// starting with the current one, until the bot has ended.
fn forward(app: AppHandle, bot: &Bot) -> JoinHandle<()> {
    let mut changes = bot.state();
    tauri::async_runtime::spawn(async move {
        loop {
            let current = changes.borrow_and_update().clone();
            publish(&app, &current);
            if changes.changed().await.is_err() {
                break;
            }
        }
    })
}

/// Tells the window and the tray. Both are updated on the main thread, in
/// the order of the changes, and never waited for: a holder of the slot may
/// call this while the main thread waits for the slot in [`stop_on_exit`].
fn publish(app: &AppHandle, state: &BotState) {
    let handle = app.clone();
    let event = state.clone();
    let queued = app.run_on_main_thread(move || {
        if let Err(err) = handle.emit(BOT_STATE_EVENT, event) {
            tracing::warn!(%err, "could not tell the window about the bot");
        }
    });
    if let Err(err) = queued {
        tracing::warn!(%err, "could not tell the window about the bot");
    }
    tray::set_bot(app, state);
}
