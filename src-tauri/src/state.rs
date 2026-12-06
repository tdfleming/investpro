//! Shared app state handed to commands via `tauri::State`.

use std::sync::Arc;

use crate::clearstreet::HttpClient;
use crate::pollers::PollerHub;
use crate::pollers::quotes::QuoteSubscriptions;
use crate::safety::dialog::ConfirmDialog;
use crate::session::Session;
use crate::settings::SettingsService;

pub struct AppState {
    pub session: Arc<Session>,
    pub api: Arc<HttpClient>,
    pub dialog: Arc<dyn ConfirmDialog>,
    pub settings: Arc<SettingsService>,
    pub pollers: Arc<PollerHub>,
    /// What each view has on screen; read by the quote poller (P2-03).
    pub quotes: Arc<QuoteSubscriptions>,
    /// True when the key lives in the Linux encrypted file (changes dialog wording).
    pub uses_key_file: bool,
}
