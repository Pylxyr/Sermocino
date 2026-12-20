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
pub fn create(app: &AppHandle, stats: Option<&DbStats>) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, OPEN_ID, "Open Sermocino", true, None::<&str>)?;
    let start_bot = MenuItem::with_id(app, START_BOT_ID, "Start bot", false, None::<&str>)?;
    let quit = MenuItem::with_id(app, QUIT_ID, "Quit", true, None::<&str>)?;
    let menu = MenuBuilder::new(app)
        .items(&[&open, &start_bot])
        .separator()
        .item(&quit)
        .build()?;

    let mut tray = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip(tooltip_text(stats))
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

/// Updates the tooltip after the database changes. The profile is not shown
/// yet; it is taken now so every caller already passes the one in use.
pub fn refresh(app: &AppHandle, _profile: Profile, stats: Option<&DbStats>) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        tracing::warn!("no tray icon to update");
        return;
    };
    if let Err(err) = tray.set_tooltip(Some(tooltip_text(stats))) {
        tracing::warn!(%err, "could not update the tray tooltip");
    }
}

fn tooltip_text(stats: Option<&DbStats>) -> String {
    match stats {
        Some(DbStats { viewers: 1, .. }) => "Sermocino — 1 viewer".to_owned(),
        Some(stats) => format!("Sermocino — {} viewers", stats.viewers),
        None => "Sermocino — database not loaded".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tooltip_shows_the_viewer_count_or_that_the_database_is_missing() {
        let with = |viewers| DbStats {
            viewers,
            total_points: 0,
            timers: 0,
            schema_version: 1,
        };
        assert_eq!(tooltip_text(Some(&with(0))), "Sermocino — 0 viewers");
        assert_eq!(tooltip_text(Some(&with(1))), "Sermocino — 1 viewer");
        assert_eq!(tooltip_text(Some(&with(2))), "Sermocino — 2 viewers");
        assert_eq!(tooltip_text(None), "Sermocino — database not loaded");
    }
}
