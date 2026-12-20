//! The tray icon: tooltip, menu and left-click.

use std::sync::Mutex;

use sermocino_core::bot::BotState;
use sermocino_core::paths::Profile;
use sermocino_core::store::DbStats;
use tauri::menu::{MenuBuilder, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Wry};

use crate::show_main_window;
use crate::state::lock;

const TRAY_ID: &str = "main";
const OPEN_ID: &str = "open";
const START_BOT_ID: &str = "start_bot";
const QUIT_ID: &str = "quit";

/// The tray's changing parts, kept by the app.
pub struct Tray {
    start_bot: MenuItem<Wry>,
    view: Mutex<View>,
}

/// What the tray shows. Each part is updated on its own.
#[derive(Debug, Clone)]
struct View {
    profile: Profile,
    /// `None` when the database is not loaded.
    stats: Option<DbStats>,
    bot: BotState,
    setup_complete: bool,
}

/// Builds the tray icon. `stats` is `None` when the database is not loaded.
pub fn create(
    app: &AppHandle,
    profile: Profile,
    stats: Option<&DbStats>,
    setup_complete: bool,
) -> tauri::Result<()> {
    let view = View {
        profile,
        stats: stats.copied(),
        bot: BotState::Stopped,
        setup_complete,
    };
    let (label, enabled) = bot_item(&view.bot, setup_complete);
    let open = MenuItem::with_id(app, OPEN_ID, "Open Sermocino", true, None::<&str>)?;
    let start_bot = MenuItem::with_id(app, START_BOT_ID, label, enabled, None::<&str>)?;
    let quit = MenuItem::with_id(app, QUIT_ID, "Quit", true, None::<&str>)?;
    let menu = MenuBuilder::new(app)
        .items(&[&open, &start_bot])
        .separator()
        .item(&quit)
        .build()?;

    let mut tray = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip(tooltip_text(&view))
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            OPEN_ID => show_main_window(app),
            START_BOT_ID => {
                let app = app.clone();
                tauri::async_runtime::spawn(async move { crate::bot::toggle(&app).await });
            }
            QUIT_ID => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    app.manage(Tray {
        start_bot,
        view: Mutex::new(view),
    });
    Ok(())
}

/// Updates the tooltip after the database or the profile changes.
pub fn refresh(app: &AppHandle, profile: Profile, stats: Option<&DbStats>) {
    update(app, |view| {
        view.profile = profile;
        view.stats = stats.copied();
    });
}

/// Shows the bot's state: the tooltip while it is connected, and the Start /
/// Stop item.
pub fn set_bot(app: &AppHandle, bot: &BotState) {
    update(app, |view| view.bot = bot.clone());
}

/// Enables Start bot once the setup is complete.
pub fn set_setup_complete(app: &AppHandle, complete: bool) {
    update(app, |view| view.setup_complete = complete);
}

/// Changes the view, then shows it. The tray is drawn on the main thread, in
/// the order of the changes, so the last change always wins and no other
/// thread ever waits on the main one.
fn update(app: &AppHandle, change: impl FnOnce(&mut View)) {
    let Some(tray) = app.try_state::<Tray>() else {
        tracing::warn!("no tray icon to update");
        return;
    };
    change(&mut lock(&tray.view));
    let handle = app.clone();
    if let Err(err) = app.run_on_main_thread(move || render(&handle)) {
        tracing::warn!(%err, "could not update the tray");
    }
}

/// Shows the latest view.
fn render(app: &AppHandle) {
    let (Some(tray), Some(icon)) = (app.try_state::<Tray>(), app.tray_by_id(TRAY_ID)) else {
        return;
    };
    let view = lock(&tray.view).clone();
    if let Err(err) = icon.set_tooltip(Some(tooltip_text(&view))) {
        tracing::warn!(%err, "could not update the tray tooltip");
    }
    let (label, enabled) = bot_item(&view.bot, view.setup_complete);
    let shown = tray
        .start_bot
        .set_text(label)
        .and_then(|()| tray.start_bot.set_enabled(enabled));
    if let Err(err) = shown {
        tracing::warn!(%err, "could not update the tray menu");
    }
}

/// The Start / Stop item: Stop while the bot runs, otherwise Start, which
/// needs a complete setup.
fn bot_item(bot: &BotState, setup_complete: bool) -> (&'static str, bool) {
    if bot.is_running() {
        ("Stop bot", true)
    } else {
        ("Start bot", setup_complete)
    }
}

/// "Sermocino — 2 viewers", with "(Test)" after the name in the test profile
/// and " · bot on" while the bot is connected.
fn tooltip_text(view: &View) -> String {
    let name = match view.profile {
        Profile::Real => "Sermocino",
        Profile::Test => "Sermocino (Test)",
    };
    let database = match view.stats {
        Some(DbStats { viewers: 1, .. }) => format!("{name} — 1 viewer"),
        Some(stats) => format!("{name} — {} viewers", stats.viewers),
        None => format!("{name} — database not loaded"),
    };
    match view.bot {
        BotState::Connected { .. } => format!("{database} · bot on"),
        _ => database,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(viewers: u64) -> DbStats {
        DbStats {
            viewers,
            total_points: 0,
            timers: 0,
            schema_version: 1,
        }
    }

    fn view(profile: Profile, stats: Option<DbStats>) -> View {
        View {
            profile,
            stats,
            bot: BotState::Stopped,
            setup_complete: true,
        }
    }

    fn tooltip(profile: Profile, stats: Option<DbStats>) -> String {
        tooltip_text(&view(profile, stats))
    }

    #[test]
    fn tooltip_shows_the_viewer_count_or_that_the_database_is_missing() {
        let real = Profile::Real;
        assert_eq!(tooltip(real, Some(with(0))), "Sermocino — 0 viewers");
        assert_eq!(tooltip(real, Some(with(1))), "Sermocino — 1 viewer");
        assert_eq!(tooltip(real, Some(with(2))), "Sermocino — 2 viewers");
        assert_eq!(tooltip(real, None), "Sermocino — database not loaded");
    }

    #[test]
    fn tooltip_names_the_test_profile() {
        assert_eq!(
            tooltip(Profile::Test, Some(with(2))),
            "Sermocino (Test) — 2 viewers"
        );
        assert_eq!(
            tooltip(Profile::Test, None),
            "Sermocino (Test) — database not loaded"
        );
        assert_eq!(
            tooltip(Profile::Real, Some(with(2))),
            "Sermocino — 2 viewers"
        );
    }

    #[test]
    fn tooltip_says_the_bot_is_on_only_while_connected() {
        let mut shown = view(Profile::Test, Some(with(2)));
        shown.bot = BotState::Connected {
            channel: "chan".to_owned(),
            bot: "bot".to_owned(),
        };
        assert_eq!(
            tooltip_text(&shown),
            "Sermocino (Test) — 2 viewers · bot on"
        );

        shown.bot = BotState::Reconnecting {
            attempt: 1,
            retry_in_secs: 1,
        };
        assert_eq!(tooltip_text(&shown), "Sermocino (Test) — 2 viewers");
    }

    #[test]
    fn the_bot_item_starts_after_setup_and_always_stops() {
        assert_eq!(bot_item(&BotState::Stopped, false), ("Start bot", false));
        assert_eq!(bot_item(&BotState::Stopped, true), ("Start bot", true));
        let failed = BotState::Failed {
            reason: "x".to_owned(),
            sign_in_again: None,
        };
        assert_eq!(bot_item(&failed, true), ("Start bot", true));
        assert_eq!(bot_item(&BotState::Starting, false), ("Stop bot", true));
        let reconnecting = BotState::Reconnecting {
            attempt: 2,
            retry_in_secs: 2,
        };
        assert_eq!(bot_item(&reconnecting, true), ("Stop bot", true));
    }
}
