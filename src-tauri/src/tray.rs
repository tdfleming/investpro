//! Tray mode (docs/TASKS.md P5-04, PLAN.md §6.9 and §11).
//!
//! With `settings.trayMode` on, the app shows a tray / menu-bar icon (menu "Show
//! InvestPro" / "Quit") and closing the main window only hides it: the quotes and
//! portfolio pollers keep running (the poller hub ignores "window hidden" in tray mode),
//! so alerts still fire. While hidden the quote poller fetches only the alerts engine's
//! instruments (`pollers::quotes::set_window_hidden`); the views poll again on show. With it off there is no icon and closing the window behaves as
//! before. The icon is created and removed from Rust only; the webview gets no tray
//! permission.

use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager};

use crate::pollers::PollerHub;
use crate::pollers::quotes::QuoteSubscriptions;
use crate::safety::live::LiveTrading;
use crate::state::AppState;

pub const TRAY_ID: &str = "investpro-tray";
pub const MENU_SHOW: &str = "tray-show";
pub const MENU_QUIT: &str = "tray-quit";
pub const SHOW_LABEL: &str = "Show InvestPro";
pub const QUIT_LABEL: &str = "Quit";
pub const TOOLTIP: &str = "InvestPro";

/// What closing the main window does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseAction {
    /// Hide the window; the app keeps running in the tray.
    HideToTray,
    /// Normal close (unchanged behaviour).
    Close,
}

pub fn close_action(tray_mode: bool) -> CloseAction {
    if tray_mode {
        CloseAction::HideToTray
    } else {
        CloseAction::Close
    }
}

/// What a tray menu item does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuAction {
    Show,
    Quit,
}

pub fn menu_action(id: &str) -> Option<MenuAction> {
    match id {
        MENU_SHOW => Some(MenuAction::Show),
        MENU_QUIT => Some(MenuAction::Quit),
        _ => None,
    }
}

/// Creates the tray icon when `enabled` and removes it otherwise. Idempotent. Blocks
/// until the main thread has built the icon: call from setup or a blocking task.
pub fn sync(app: &AppHandle, enabled: bool) -> tauri::Result<()> {
    if !enabled {
        app.remove_tray_by_id(TRAY_ID);
        return Ok(());
    }
    if app.tray_by_id(TRAY_ID).is_some() {
        return Ok(());
    }
    let show = MenuItem::with_id(app, MENU_SHOW, SHOW_LABEL, true, None::<&str>)?;
    let quit = MenuItem::with_id(app, MENU_QUIT, QUIT_LABEL, true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &quit])?;
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip(TOOLTIP)
        .on_menu_event(|app, event| match menu_action(event.id().as_ref()) {
            Some(MenuAction::Show) => show_main(app),
            Some(MenuAction::Quit) => app.exit(0),
            None => {}
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

/// Shows, restores and focuses the main window, and tells the pollers it is visible.
pub fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        for (what, res) in [
            ("unminimize", window.unminimize()),
            ("show", window.show()),
            ("focus", window.set_focus()),
        ] {
            if let Err(e) = res {
                tracing::warn!(error = %e, what, "couldn't show the main window");
            }
        }
    }
    if let Some(state) = app.try_state::<AppState>() {
        crate::pollers::quotes::set_window_hidden(&state.quotes, &state.pollers, false);
    }
}

/// Hides the main window to the tray.
pub fn hide_main(window: &tauri::Window) {
    if let Err(e) = window.hide() {
        tracing::warn!(error = %e, "couldn't hide the main window");
    }
    if let Some(state) = window.try_state::<AppState>() {
        on_hidden_to_tray(&state.live, &state.quotes, &state.pollers);
        // Alert checking may already be stopped (locked, 401, 429): say so once.
        state
            .alert_pause
            .window_hidden(state.pollers.runs_hidden(), std::time::Instant::now());
    }
}

/// What hiding the main window to the tray does besides hiding it (SAFETY.md §7): live
/// trading is switched off through the same path as a 401 or a lock (emits
/// `live-trading-changed {on:false}` and audits `live_off` if it was on), and the quote
/// poller switches to the alerts engine's instruments only. Showing the window again does
/// **not** turn live trading back on.
pub fn on_hidden_to_tray(live: &LiveTrading, quotes: &QuoteSubscriptions, pollers: &PollerHub) {
    live.force_off("window hidden to the tray");
    crate::pollers::quotes::set_window_hidden(quotes, pollers, true);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_hides_only_in_tray_mode() {
        assert_eq!(close_action(true), CloseAction::HideToTray);
        assert_eq!(close_action(false), CloseAction::Close);
    }

    #[tokio::test]
    async fn hiding_to_the_tray_turns_live_trading_off_and_showing_keeps_it_off() {
        use crate::db::AuditAction;
        use crate::safety::live::test_support::{live, turn_on};
        use std::sync::Arc;

        let (live, rec) = live();
        turn_on(&live).await;
        assert!(live.is_on());
        let quotes = QuoteSubscriptions::new();
        let hub = PollerHub::new(Arc::new(|_| {}));
        hub.set_tray_mode(true);

        on_hidden_to_tray(&live, &quotes, &hub);
        assert!(!live.is_on());
        assert_eq!(rec.emitted().last(), Some(&false), "UI told it is off");
        assert_eq!(rec.actions().last(), Some(&AuditAction::LiveOff));
        assert!(quotes.is_alerts_only());

        crate::pollers::quotes::set_window_hidden(&quotes, &hub, false);
        assert!(!live.is_on(), "showing the window doesn't turn it back on");
        assert!(!quotes.is_alerts_only());

        // Already off: nothing more is emitted or audited.
        let emitted = rec.emitted().len();
        on_hidden_to_tray(&live, &quotes, &hub);
        assert_eq!(rec.emitted().len(), emitted);
    }

    /// Windows/Linux: the turn-on dialog isn't modal to the main window, so the user can
    /// close the window to the tray (live is still off, force_off "does nothing") and then
    /// confirm. The off-epoch guard keeps live trading off.
    #[tokio::test]
    async fn hiding_to_the_tray_while_the_turn_on_dialog_is_open_keeps_live_off() {
        use crate::safety::dialog::ConfirmDialog;
        use crate::safety::live::test_support::{MARGIN, connected, live};
        use crate::safety::live::{FORCED_OFF_MESSAGE, set_live_trading};
        use std::sync::Arc;

        struct HidesThenConfirms(Arc<LiveTrading>);
        impl ConfirmDialog for HidesThenConfirms {
            fn confirm(&self, _: &str, _: &str, _: &str, _: &str) -> bool {
                let quotes = QuoteSubscriptions::new();
                let hub = PollerHub::new(Arc::new(|_| {}));
                on_hidden_to_tray(&self.0, &quotes, &hub);
                true
            }
        }

        let (live, rec) = live();
        live.observe_session(&connected(MARGIN.id));
        let err = set_live_trading(
            &live,
            Arc::new(HidesThenConfirms(live.clone())),
            Some(MARGIN),
            true,
        )
        .await
        .expect_err("hidden meanwhile");
        assert_eq!(err.message, FORCED_OFF_MESSAGE);
        assert!(!live.is_on());
        assert!(rec.emitted().is_empty());
    }

    #[test]
    fn menu_ids_map_to_actions() {
        assert_eq!(menu_action(MENU_SHOW), Some(MenuAction::Show));
        assert_eq!(menu_action(MENU_QUIT), Some(MenuAction::Quit));
        assert_eq!(menu_action("other"), None);
        assert_eq!(SHOW_LABEL, "Show InvestPro");
        assert_eq!(QUIT_LABEL, "Quit");
    }
}
