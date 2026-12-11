//! Shared app state handed to commands via `tauri::State`.

use std::sync::Arc;

use crate::alerts::{AlertService, AlertsPauseNotifier};
use crate::clearstreet::HttpClient;
use crate::db::Db;
use crate::omni::poller::OmniPoller;
use crate::orders::reconcile::Reconciler;
use crate::pollers::PollerHub;
use crate::pollers::quotes::QuoteSubscriptions;
use crate::safety::dialog::ConfirmDialog;
use crate::safety::live::LiveTrading;
use crate::safety::preview::{ContextCache, PreviewStore};
use crate::safety::replace::ReplaceStore;
use crate::session::Session;
use crate::settings::SettingsService;

pub struct AppState {
    pub session: Arc<Session>,
    pub api: Arc<HttpClient>,
    pub dialog: Arc<dyn ConfirmDialog>,
    /// Live trading switch (SAFETY.md §7): off at every start, memory only.
    pub live: Arc<LiveTrading>,
    /// Local SQLite database (docs/DB_SCHEMA.md); audit rows for now.
    pub db: Arc<Db>,
    /// One-time preview tokens (SAFETY.md S-5, S-6).
    pub previews: Arc<PreviewStore>,
    /// One-time replace tokens (`preview_replace` → `submit_replace`).
    pub replaces: Arc<ReplaceStore>,
    /// One `submit_option_instruction` at a time per account.
    pub instructions_in_flight: Arc<crate::safety::instruction::InstructionsInFlight>,
    /// Short-lived data for `validate_order` (never used by `preview_batch`, S-8).
    pub order_context: Arc<ContextCache>,
    /// Looks up orders whose submit outcome is unknown (SAFETY.md §5).
    pub reconciler: Arc<Reconciler>,
    pub settings: Arc<SettingsService>,
    pub pollers: Arc<PollerHub>,
    /// What each view has on screen; read by the quote poller (P2-03).
    pub quotes: Arc<QuoteSubscriptions>,
    /// Active Omni responses and their stored parts (P4-02, P4-03).
    pub omni: Arc<OmniPoller>,
    /// Client-side alert rules engine (P5-03).
    pub alerts: Arc<AlertService>,
    /// One "Alerts paused" OS notification per pause episode while hidden in tray mode.
    pub alert_pause: Arc<AlertsPauseNotifier>,
    /// News links `get_news` returned recently; `open_news_link` opens only these (P6-02).
    pub news_links: Arc<crate::research::NewsLinks>,
    /// Shipped broad-fund list, instrument ids resolved once per run (N1-05).
    pub broad_funds: Arc<crate::learn::BroadFunds>,
    /// Guided/Pro and Practice/Real (SAFETY.md §9.1, N-8).
    pub mode: Arc<crate::mode::ModeService>,
    /// Rules-based plan health (N1-04): `plan_health`, `plan_accept`, portfolio poller.
    pub plan_health: Arc<crate::guided::health::HealthService>,
    /// Practice (paper) engine (N2-02): paper tokens, fills, DAY expiry, `paper-update`.
    pub paper: Arc<crate::paper::engine::PaperEngine>,
    /// Guided order plans kept 10 minutes (`guided_plan_order`, N3-03).
    pub guided_plans: Arc<crate::commands::guided::GuidedPlanner>,
    /// The coach (SAFETY.md §9.4): consent, key, settings, spend, and the only way to send
    /// a coach request.
    pub coach: Arc<crate::coach::CoachGate>,
    /// The coach's answers: `coach_ask` and the cached routes (N4-04, N4-05).
    pub coach_answers: Arc<crate::coach::CoachService>,
    /// True when the key lives in the Linux encrypted file (changes dialog wording).
    pub uses_key_file: bool,
}
