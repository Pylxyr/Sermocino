//! The tray icon: tooltip, menu and left-click.

use sermocino_core::paths::Profile;
use sermocino_core::store::DbStats;
use tauri::AppHandle;
use tauri::menu::{MenuBuilder, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

use crate::show_main_window;

const TRAY_ID: &str = "main";
const OPEN_ID: &str = "open";
const START_BOT_ID: &str = "start_bot";
const QUIT_ID: &str = "quit";

/// Builds the tray icon. `stats` is `None` when the database is not loaded.
pub fn create(app: &AppHandle, profile: Profile, stats: Option<&DbStats>) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, OPEN_ID, "Open Sermocino", true, None::<&str>)?;
    let start_bot = MenuItem::with_id(app, START_BOT_ID, "Start bot", false, None::<&str>)?;
    let quit = MenuItem::with_id(app, QUIT_ID, "Quit", true, None::<&str>)?;
    let menu = MenuBuilder::new(app)
        .items(&[&open, &start_bot])
        .separator()
        .item(&quit)
        .build()?;

    let mut tray = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip(tooltip_text(profile, stats))
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            OPEN_ID => show_main_window(app),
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
    Ok(())
}

/// Updates the tooltip after the database or the profile changes.
pub fn refresh(app: &AppHandle, profile: Profile, stats: Option<&DbStats>) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        tracing::warn!("no tray icon to update");
        return;
    };
    if let Err(err) = tray.set_tooltip(Some(tooltip_text(profile, stats))) {
        tracing::warn!(%err, "could not update the tray tooltip");
    }
}

/// "Sermocino — 2 viewers", with "(Test)" after the name in the test profile.
fn tooltip_text(profile: Profile, stats: Option<&DbStats>) -> String {
    let name = match profile {
        Profile::Real => "Sermocino",
        Profile::Test => "Sermocino (Test)",
    };
    match stats {
        Some(DbStats { viewers: 1, .. }) => format!("{name} — 1 viewer"),
        Some(stats) => format!("{name} — {} viewers", stats.viewers),
        None => format!("{name} — database not loaded"),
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

    #[test]
    fn tooltip_shows_the_viewer_count_or_that_the_database_is_missing() {
        let real = Profile::Real;
        assert_eq!(tooltip_text(real, Some(&with(0))), "Sermocino — 0 viewers");
        assert_eq!(tooltip_text(real, Some(&with(1))), "Sermocino — 1 viewer");
        assert_eq!(tooltip_text(real, Some(&with(2))), "Sermocino — 2 viewers");
        assert_eq!(tooltip_text(real, None), "Sermocino — database not loaded");
    }

    #[test]
    fn tooltip_names_the_test_profile() {
        assert_eq!(
            tooltip_text(Profile::Test, Some(&with(2))),
            "Sermocino (Test) — 2 viewers"
        );
        assert_eq!(
            tooltip_text(Profile::Test, None),
            "Sermocino (Test) — database not loaded"
        );
        assert_eq!(
            tooltip_text(Profile::Real, Some(&with(2))),
            "Sermocino — 2 viewers"
        );
    }
}
