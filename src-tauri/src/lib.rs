pub mod alerts;
pub mod chart;
pub mod checked;
pub mod clearstreet;
pub mod coach;
pub mod commands;
pub mod config;
pub mod db;
pub mod economic_calendar;
pub mod error;
pub mod expiry;
pub mod exposure;
pub mod guided;
pub mod history;
pub mod keystore;
pub mod learn;
pub mod logging;
pub mod mode;
pub mod omni;
pub mod option_chain;
pub mod orders;
pub mod paper;
pub mod pollers;
pub mod research;
pub mod safety;
pub mod session;
pub mod settings;
pub mod state;
#[cfg(any(test, feature = "coach-live-eval"))]
#[doc(hidden)]
pub mod testing;
pub mod tray;
pub mod updater;

use std::sync::{Arc, OnceLock};

use tauri::{Emitter as _, Manager};
use tauri_plugin_store::StoreExt as _;

use crate::clearstreet::{HttpClient, RateLimiter};
use crate::keystore::KeyBackend;
use crate::orders::reconcile::Reconciler;
use crate::pollers::{HealthEmitter, PollerHub};
use crate::safety::dialog::TauriConfirmDialog;
use crate::safety::live::{LiveTrading, LiveTradingChanged};
use crate::safety::preview::{ContextCache, PreviewStore};
use crate::safety::replace::ReplaceStore;
use crate::session::{Emitter, KeyHolder, Session};
use crate::settings::SettingsService;
use crate::state::AppState;

/// Keeps the non-blocking log writer alive; dropping it would lose buffered log lines.
struct LogGuard(#[allow(dead_code)] tracing_appender::non_blocking::WorkerGuard);

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let log_dir = app.path().app_log_dir()?;
    let guard = logging::init(&log_dir)?;
    app.manage(LogGuard(guard));
    tracing::info!(
        version = config::VERSION,
        build = config::BUILD,
        host = %config::host(),
        "InvestPro starting"
    );

    let handle = app.handle().clone();
    let backend = KeyBackend::detect(&app.path().app_data_dir()?);
    let uses_key_file = matches!(backend, KeyBackend::File(_));

    let store = app.store(settings::SETTINGS_FILE)?;
    let settings = Arc::new(SettingsService::load(store));

    let health_handle = handle.clone();
    let health_emit: HealthEmitter = Arc::new(move |health| {
        if let Err(e) = health_handle.emit("poller-health", health) {
            tracing::warn!(error = %e, "couldn't emit poller-health");
        }
    });
    // Pollers start paused until the session reaches Connected.
    let pollers = Arc::new(PollerHub::new_paused(health_emit));
    pollers.set_tray_mode(settings.get().tray_mode);

    let db = Arc::new(db::open(&app.path().app_data_dir()?.join(config::DB_FILE))?);
    // SAFETY.md §5: orders whose POST was interrupted by the app stopping are unknown;
    // they are reconciled once the session connects (`Reconciler::resume`).
    db::recover_pending_sends(&db, chrono::Utc::now())?;
    // Same for option instructions: an interrupted POST leaves an UNKNOWN row (shown in
    // the Instructions list until ClearStreet's list shows it; never re-sent).
    db::recover_pending_instructions(&db, chrono::Utc::now())?;
    // DB_SCHEMA.md § Retention: drop old finished rows, off the async runtime. Never
    // touches `pending_send` / `checking` / `not_found` rows or the audit log; a failure is
    // only logged (the app works the same with a few extra old rows).
    let prune_db = db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if let Err(e) = db::prune(&prune_db, chrono::Utc::now()) {
            tracing::warn!(error = %e.message, "couldn't prune the local database");
        }
    });

    // Practice-money gate (SAFETY.md N-9): shared by the live switch and the preview store,
    // closed (practice) until the mode service below loads the persisted money.
    let money_gate = Arc::new(safety::money::MoneyGate::closed());

    // Live trading: off at every start, memory only (SAFETY.md S-3, §7).
    let live_handle = handle.clone();
    let audit_db = db.clone();
    let live = Arc::new(LiveTrading::new(
        Arc::new(move |on| {
            if let Err(e) = live_handle.emit("live-trading-changed", LiveTradingChanged { on }) {
                tracing::warn!(error = %e, "couldn't emit live-trading-changed");
            }
        }),
        Arc::new(move |entry, outcome| {
            // SQLite is blocking IO: keep it off the caller (which may be async code).
            let db = audit_db.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let res = db::audit(&db, &entry)
                    .and_then(|id| db::audit_outcome(&db, id, outcome, None, None));
                if let Err(e) = res {
                    tracing::error!(error = %e.message, action = entry.action.as_str(), "couldn't write audit row");
                }
            });
        }),
        money_gate.clone(),
    ));

    // Preview tokens (SAFETY.md S-6): expire after 60 s, on a newer preview, and on any
    // session change away from the account.
    let preview_handle = handle.clone();
    let previews = Arc::new(PreviewStore::new(
        Arc::new(move |event| {
            if let Err(e) = preview_handle.emit("preview-invalidated", event) {
                tracing::warn!(error = %e, "couldn't emit preview-invalidated");
            }
        }),
        money_gate,
    ));

    let replaces = Arc::new(ReplaceStore::new());

    // Coach conversations and running answers (N4-04), in memory only. The mode emitter and
    // the session emitter below drop them; `coach-response` goes to the main window only.
    let chat_handle = handle.clone();
    let coach_chats = coach::chat::Chats::new(Arc::new(move |event| {
        if let Err(e) = chat_handle.emit_to("main", "coach-response", event) {
            tracing::warn!(error = %e, "couldn't emit coach-response");
        }
    }));

    // Guided/Pro and Practice/Real (SAFETY.md §9.1, N-8): persisted in `kv`; first run is
    // Guided + Practice. Every change forces live trading off and drops every token.
    let mode_handle = handle.clone();
    let mode_chats = coach_chats.clone();
    let mode = Arc::new(mode::ModeService::load(
        db.clone(),
        live.clone(),
        previews.clone(),
        replaces.clone(),
        Arc::new(move |state| {
            mode_chats.clear();
            if let Err(e) = mode_handle.emit_to("main", "mode-changed", state) {
                tracing::warn!(error = %e, "couldn't emit mode-changed");
            }
        }),
    )?);

    // Omni response poller (P4-02): polls responses started by `omni_send`. Its events go
    // to the main window only (the chart window has no use for them). It is scoped to the
    // selected account: the session emitter below clears it on an account switch or when
    // the session leaves `Connected`.
    let omni_handle = handle.clone();
    let omni = Arc::new(omni::poller::OmniPoller::new(Arc::new(move |event| {
        if let Err(e) = omni_handle.emit_to("main", "omni-response", event) {
            tracing::warn!(error = %e, "couldn't emit omni-response");
        }
    })));

    // "Alerts paused" (tray mode): one OS notification per pause episode while the window
    // is hidden and alert checking stops (session or 429). Respects notificationsAlerts.
    let pause_handle = handle.clone();
    let pause_settings = settings.clone();
    let alert_pause = Arc::new(alerts::AlertsPauseNotifier::new(Arc::new(move |reason| {
        if !pause_settings.get().notifications_alerts {
            return;
        }
        use tauri_plugin_notification::NotificationExt as _;
        if let Err(e) = pause_handle
            .notification()
            .builder()
            .title(alerts::PAUSED_TITLE)
            .body(reason.message())
            .show()
        {
            tracing::warn!(error = %e, "couldn't show the alerts-paused notification");
        }
    })));

    let keys = Arc::new(KeyHolder::default());
    let emit_handle = handle.clone();
    let emit_pollers = pollers.clone();
    let emit_live = live.clone();
    let emit_previews = previews.clone();
    let emit_replaces = replaces.clone();
    let emit_omni = omni.clone();
    let emit_chats = coach_chats.clone();
    // Set once the reconciler exists (it needs the HTTP client, which needs the session).
    let reconciler_cell: Arc<OnceLock<Arc<Reconciler>>> = Arc::new(OnceLock::new());
    let emit_reconciler = reconciler_cell.clone();
    // Set once the alerts engine exists. P&L rules follow the selected account: every
    // session change disarms them and drops in-flight results (alerts.rs).
    let alerts_cell: Arc<OnceLock<Arc<alerts::AlertService>>> = Arc::new(OnceLock::new());
    let emit_alerts = alerts_cell.clone();
    let emit_pause = alert_pause.clone();
    let emit: Emitter = Arc::new(move |state| {
        session::apply_state_effects(state, &emit_pollers, &emit_live);
        if let Some(alerts) = emit_alerts.get() {
            alerts.observe_session(state);
        }
        emit_pause.observe_session(state, emit_pollers.runs_hidden(), std::time::Instant::now());
        emit_previews.observe_session(state);
        emit_replaces.observe_session(state);
        emit_omni.observe_session(state);
        emit_chats.observe_session(state);
        // SAFETY.md §5 step 5: resume checking unknown orders once connected (app start
        // and every reconnect; rows already being checked are skipped).
        if matches!(state, session::SessionState::Connected { .. })
            && let Some(reconciler) = emit_reconciler.get()
        {
            let reconciler = reconciler.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(e) = reconciler.resume().await {
                    tracing::error!(error = %e.message, "couldn't resume unknown-order checks");
                }
            });
        }
        if let Err(e) = emit_handle.emit("session-changed", state) {
            tracing::warn!(error = %e, "couldn't emit session-changed");
        }
    });
    let session = Arc::new(Session::new(
        backend,
        keys.clone(),
        emit,
        config::host(),
        config::BUILD.to_string(),
    ));
    session.init()?;
    // Open on the account chosen last time (falls back to the first if it's gone).
    session.set_preferred_account(settings.get().selected_account_id)?;

    let supplier_keys = keys.clone();
    let api = Arc::new(HttpClient::new(
        config::BASE_URL,
        Arc::new(move || supplier_keys.get()),
        Arc::new(RateLimiter::default()),
    )?);
    let hook_session = session.clone();
    let hook_pollers = pollers.clone();
    let hook_live = live.clone();
    api.set_on_unauthorized(Arc::new(move || {
        session::handle_unauthorized(&hook_session, &hook_pollers, &hook_live);
    }));
    // Every guarded (order-changing) request, checked right before it is sent: the
    // session is connected and no pasted key is being validated.
    let precheck_session = session.clone();
    api.set_guarded_precheck(Arc::new(move || precheck_session.guarded_precheck()));

    // Reconciliation: every state change emits a fresh `order-update` for the selected
    // account.
    let order_handle = handle.clone();
    let order_api = api.clone();
    let order_db = db.clone();
    let order_session = session.clone();
    let reconciler = Arc::new(Reconciler::new(
        api.clone(),
        db.clone(),
        Arc::new(move |account_id| {
            if order_session.selected_account_id() != Some(account_id) {
                return;
            }
            let (handle, api, db) = (order_handle.clone(), order_api.clone(), order_db.clone());
            tauri::async_runtime::spawn(async move {
                match orders::reconcile::order_update_event(api.as_ref(), &db, account_id).await {
                    Ok(event) => {
                        if let Err(e) = handle.emit("order-update", event) {
                            tracing::warn!(error = %e, "couldn't emit order-update");
                        }
                    }
                    Err(e) => tracing::warn!(error = %e.message, "couldn't build order-update"),
                }
            });
        }),
    ));
    let _ = reconciler_cell.set(reconciler.clone());

    let rl_handle = handle.clone();
    let rl_pause = alert_pause.clone();
    let rl_pollers = pollers.clone();
    api.set_on_rate_limited(Arc::new(move |pause| {
        rl_pause.paused(
            alerts::PauseReason::RateLimited,
            rl_pollers.runs_hidden(),
            std::time::Instant::now(),
        );
        let event = session::rate_limited_event(chrono::Utc::now(), pause);
        if let Err(e) = rl_handle.emit("rate-limited", event) {
            tracing::warn!(error = %e, "couldn't emit rate-limited");
        }
    }));

    let clock_handle = handle.clone();
    pollers::clock::register_clock_poller(
        pollers.clone(),
        api.clone(),
        Arc::new(move |status| {
            if let Err(e) = clock_handle.emit("market-status", status) {
                tracing::warn!(error = %e, "couldn't emit market-status");
            }
        }),
    );

    let quotes = Arc::new(pollers::quotes::QuoteSubscriptions::new());

    // Practice engine (N2-02): reads ClearStreet only through the read-only view (N-9).
    // Its hooks (events, the `"paper"` quote owner, plan health) are installed below.
    let paper = Arc::new(paper::engine::PaperEngine::new(
        db.clone(),
        Arc::new(clearstreet::read_only::ReadOnlyClient::new(api.clone())),
        Arc::new(chrono::Utc::now),
        // N3-02: the shared N-rules (practice is always Guided).
        paper::engine::guided_rules(),
    ));
    // Every mode/money change drops the paper tokens too (SAFETY.md §9.1).
    let token_paper = paper.clone();
    mode.set_paper_token_drop(Arc::new(move || token_paper.invalidate_tokens()));

    // Alerts engine (P5-03): checks rules on every quote / portfolio poll. Fires are sent
    // to the main window as `alert-fired` plus an OS notification (if the setting is on).
    // It only notifies: it has no API client and never touches an order.
    let alert_handle = handle.clone();
    let alert_settings = settings.clone();
    let alerts = Arc::new(alerts::AlertService::load(
        db.clone(),
        Arc::new(move |event| {
            if alert_settings.get().notifications_alerts {
                use tauri_plugin_notification::NotificationExt as _;
                if let Err(e) = alert_handle
                    .notification()
                    .builder()
                    .title(alerts::NOTIFICATION_TITLE)
                    .body(&event.message)
                    .show()
                {
                    tracing::warn!(error = %e, "couldn't show alert notification");
                }
            }
            if let Err(e) = alert_handle.emit_to("main", "alert-fired", event) {
                tracing::warn!(error = %e, "couldn't emit alert-fired");
            }
        }),
        quotes.clone(),
        pollers.clone(),
    ));
    let _ = alerts_cell.set(alerts.clone());

    let portfolio_handle = handle.clone();
    // Expiry-day reminders (P6-05): from 09:00 New York time on an expiry day, one OS
    // notification per held contract that is ITM or near the money, once per day. Fed by
    // the portfolio poller (so only while connected); respects notificationsExpiry.
    // Read-only: it never touches an order or an instruction.
    let expiry_handle = handle.clone();
    let expiry_settings = settings.clone();
    let expiry = Arc::new(expiry::ExpiryReminders::new(
        api.clone(),
        db.clone(),
        Arc::new(move || expiry_settings.get().notifications_expiry),
        Arc::new(move |message| {
            use tauri_plugin_notification::NotificationExt as _;
            if let Err(e) = expiry_handle
                .notification()
                .builder()
                .title(expiry::NOTIFICATION_TITLE)
                .body(message)
                .show()
            {
                tracing::warn!(error = %e, "couldn't show the expiry reminder");
            }
        }),
    ));

    // Broad-fund list with ids resolved once per run (plan health, `guided_broad_funds`).
    let broad_funds = Arc::new(learn::BroadFunds::new());
    // Guided mode's N-rules (N3-02): the real gate's inputs besides the API (the gate
    // reads the mode from the shared money gate), and the practice engine's broad funds.
    let subtype_session = session.clone();
    previews.set_guided_inputs(safety::guided::GuidedInputs {
        db: db.clone(),
        broad_funds: broad_funds.clone(),
        calendar: Arc::new(history::TradingCalendar::default()),
        subtype: Arc::new(move |account_id| {
            subtype_session
                .accounts()
                .iter()
                .find(|a| a.id == account_id)
                .map(|a| a.subtype)
        }),
    });
    let (paper_funds, paper_funds_api) = (broad_funds.clone(), api.clone());
    paper.set_core_funds(Arc::new(move || {
        let (funds, api) = (paper_funds.clone(), paper_funds_api.clone());
        Box::pin(async move {
            match funds.list(api.as_ref()).await {
                Ok(list) => list,
                Err(e) => {
                    tracing::warn!(error = %e.message, "couldn't read the broad-fund list for practice");
                    Vec::new()
                }
            }
        })
    }));
    // Daily closes recorder (N1-06): once per trading day after 16:15 New York time (or
    // at the next start), one chunked snapshot read into `daily_closes`. Fed by the
    // portfolio poller (only while connected). Read-only. Extra ids: the broad-fund ids
    // that resolved, from the cache only (no lookups of its own), and the practice
    // positions' ids (from the paper engine's memory, N2-02).
    let fund_ids = history::broad_fund_extra_ids(broad_funds.clone());
    let closes_paper = paper.clone();
    let closes = Arc::new(history::DailyCloseRecorder::new(
        api.clone(),
        db.clone(),
        Arc::new(move || {
            let mut ids = fund_ids();
            ids.extend(closes_paper.position_ids());
            ids
        }),
        Arc::new(chrono::Utc::now),
    ));
    // Plan health (N1-04): rules-based, read-only; `plan-health` only when it changes,
    // after `plan_accept` and after every mode change. The current money comes from the
    // mode service (single source of truth). Weak: the mode service holds this service
    // through its after-change hook; if it is gone, practice (the restrictive default).
    let (expiry_session, selected_session) = (session.clone(), session.clone());
    let money_mode = Arc::downgrade(&mode);
    let plan_health = Arc::new(guided::health::HealthService::new(
        db.clone(),
        api.clone(),
        broad_funds.clone(),
        Arc::new(move || {
            money_mode
                .upgrade()
                .map_or(mode::Money::Practice, |m| m.current().1)
        }),
        Arc::new(move || expiry_session.key_expires_at()),
        Arc::new(move || selected_session.selected_account_id()),
    ));
    let health_handle = handle.clone();
    let health_emit: pollers::portfolio::PlanHealthEmitter = Arc::new(move |health| {
        if let Err(e) = health_handle.emit("plan-health", health) {
            tracing::warn!(error = %e, "couldn't emit plan-health");
        }
    });
    // Practice engine hooks: `paper-update` to the main window; the `"paper"` quote owner
    // (polls at once when a new instrument appears); plan health after a practice fill or
    // reset (emitted only when it changed, practice money only).
    let (paper_handle, paper_quotes, paper_pollers) =
        (handle.clone(), quotes.clone(), pollers.clone());
    let (paper_health, paper_health_emit) = (plan_health.clone(), health_emit.clone());
    paper.set_hooks(paper::engine::EngineHooks {
        emit: Arc::new(move |update| {
            if let Err(e) = paper_handle.emit_to("main", "paper-update", update) {
                tracing::warn!(error = %e, "couldn't emit paper-update");
            }
        }),
        watch: Arc::new(move |ids| {
            if paper_quotes.set(paper::engine::QUOTE_OWNER, ids) {
                paper_pollers.trigger(pollers::PollerKind::Quotes);
            }
        }),
        holdings_changed: Arc::new(move || {
            let (health, emit) = (paper_health.clone(), paper_health_emit.clone());
            tauri::async_runtime::spawn(async move {
                if let Some(h) = health.after_paper_change(chrono::Utc::now()).await {
                    emit(&h);
                }
            });
        }),
    });
    // At start: watch the practice instruments, expire DAY orders that ended while the app
    // was closed, then sweep once a minute (DAY orders end at 16:00 New York time).
    let sweep_paper = paper.clone();
    tauri::async_runtime::spawn(async move {
        sweep_paper.refresh_watch().await;
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(60));
        loop {
            tick.tick().await;
            if let Err(e) = sweep_paper.expire_due().await {
                tracing::warn!(error = %e.message, "practice DAY order sweep failed");
            }
        }
    });

    // Mode change → plan health for the new money, emitted after `mode-changed`.
    let (mode_health, mode_health_emit) = (plan_health.clone(), health_emit.clone());
    mode.set_after_change(Arc::new(move |_state| {
        let (health, emit) = (mode_health.clone(), mode_health_emit.clone());
        Box::pin(async move {
            if let Some(h) = health.after_mode_change(chrono::Utc::now()).await {
                emit(&h);
            }
        })
    }));

    let portfolio_session = session.clone();
    let portfolio_alerts = alerts.clone();
    let portfolio_pause = alert_pause.clone();
    let portfolio_health = plan_health.clone();
    pollers::portfolio::register_portfolio_poller(
        &pollers,
        api.clone(),
        Arc::new(move || portfolio_session.selected_account_id()),
        Arc::new(move |update| {
            portfolio_pause.poll_succeeded(std::time::Instant::now());
            portfolio_alerts.on_positions(update.account_id, &update.positions);
            expiry.on_positions(update.account_id, &update.positions);
            closes.on_positions(&update.positions);
            if let Err(e) = portfolio_handle.emit("position-update", update) {
                tracing::warn!(error = %e, "couldn't emit position-update");
            }
            let (health, emit, update) = (
                portfolio_health.clone(),
                health_emit.clone(),
                update.clone(),
            );
            tauri::async_runtime::spawn(async move {
                pollers::portfolio::plan_health_after_poll(&health, &update, &emit).await;
            });
        }),
    );

    // Orders poller (P3-08): read-only GETs, 2 s while orders are open, else 30 s.
    let orders_handle = handle.clone();
    let orders_session = session.clone();
    let orders_db = db.clone();
    pollers::orders::register_orders_poller(
        &pollers,
        api.clone(),
        Arc::new(move || orders_session.selected_account_id()),
        pollers::orders::unknown_from_db(db.clone()),
        Arc::new(move |update| {
            // N3-04: Guided journal entries follow their orders (fills).
            guided::journal::on_order_update(&orders_db, update);
            if let Err(e) = orders_handle.emit("order-update", update) {
                tracing::warn!(error = %e, "couldn't emit order-update");
            }
        }),
    );

    let quotes_handle = handle.clone();
    let quotes_alerts = alerts.clone();
    let quotes_pause = alert_pause.clone();
    let quotes_paper = paper.clone();
    pollers::quotes::register_quote_poller(
        &pollers,
        api.clone(),
        quotes.clone(),
        Arc::new(move |event| {
            quotes_pause.poll_succeeded(std::time::Instant::now());
            quotes_alerts.on_market_data(&event.snapshots);
            // Resting practice limits fill on a crossing quote (N2-02).
            quotes_paper.on_market_data(&event.snapshots);
            if let Err(e) = quotes_handle.emit("market-data", event) {
                tracing::warn!(error = %e, "couldn't emit market-data");
            }
        }),
    );

    pollers::omni::register_omni_poller(&pollers, api.clone(), omni.clone());

    // Tray mode (P5-04): the icon exists only while the setting is on.
    if let Err(e) = tray::sync(&handle, settings.get().tray_mode) {
        tracing::warn!(error = %e, "couldn't create the tray icon");
    }

    // P8-04: one quiet update check at launch, prod build only. Errors are only logged; a
    // newer version shows a status-bar notice. It never downloads or installs.
    #[cfg(feature = "prod")]
    updater::plugin::spawn_startup_check(&handle);

    // Coach (N4): the Anthropic key has its own keychain entry. The client stays inside the
    // gate, which checks consent, key and spend cap before every request (C-10).
    let coach_key = Arc::new(coach::key::CoachKey::open(&app.path().app_data_dir()?));
    let coach = coach::CoachGate::load(
        db.clone(),
        Arc::new(coach::AnthropicClient::new(coach_key.supplier())?),
        coach_key,
        Arc::new(|| chrono::Local::now().fixed_offset()),
    );
    coach_chats.set_basis(coach::chat::basis_of(
        session.clone(),
        mode.clone(),
        coach.clone(),
    ));
    let coach_session = session.clone();
    let (coach_funds, coach_funds_api) = (broad_funds.clone(), api.clone());
    let coach_answers = Arc::new(coach::CoachService {
        gate: coach.clone(),
        chats: coach_chats,
        api: Arc::new(clearstreet::read_only::ReadOnlyClient::new(api.clone())),
        db: db.clone(),
        accounts: Arc::new(move || coach_session.known_accounts()),
        core_funds: Arc::new(move || {
            let (funds, api) = (coach_funds.clone(), coach_funds_api.clone());
            Box::pin(async move { funds.list_with_status(api.as_ref()).await })
        }),
        clock: Arc::new(chrono::Utc::now),
        start_delay: coach::service::START_DELAY,
    });

    app.manage(AppState {
        session,
        api,
        dialog: Arc::new(TauriConfirmDialog(handle)),
        live,
        db,
        previews,
        replaces,
        instructions_in_flight: Arc::new(crate::safety::instruction::InstructionsInFlight::new()),
        order_context: Arc::new(ContextCache::new()),
        reconciler,
        settings,
        pollers,
        quotes,
        omni,
        alerts,
        alert_pause,
        news_links: Arc::new(research::NewsLinks::new()),
        broad_funds,
        mode,
        plan_health,
        paper,
        guided_plans: Arc::new(commands::guided::GuidedPlanner::new()),
        coach,
        coach_answers,
        uses_key_file,
    });
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    // Single instance, **prod build only**: the guard is keyed on the app identifier,
    // which the mock and prod builds share, so in every build it would let a prod window
    // in the tray swallow `pnpm tauri dev` (the user would land on prod thinking it's the
    // mock) and make two dev worktrees block each other. Mock/dev builds never block each
    // other or prod. It must be the first plugin (plugins run in registration order). A
    // second prod launch exits at once; the running app shows and focuses its main window
    // (also when hidden to the tray). The second launch's argv and cwd are ignored and
    // never logged.
    #[cfg(feature = "prod")]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
        tracing::info!("another launch was started; showing the running window");
        tray::show_main(app);
    }));
    // Updater (P7-01), **prod build only**, used from Rust only (`check_for_update` /
    // `install_update`); no updater or process permission is granted to any webview. It
    // never installs by itself; it checks once quietly at launch (P8-04, in `setup`).
    #[cfg(feature = "prod")]
    let builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    builder
        // Last update `check_for_update` found (empty in mock/dev builds).
        .manage(updater::Updates::new())
        // Plugins are used from Rust only. None of their permissions are granted to a
        // webview (capabilities/main.json): dialogs must come from the core so the UI
        // can't fake or skip a confirm, notifications come from the alerts engine, and
        // settings go through get_settings/update_settings.
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_store::Builder::default().build())
        // News links (P6-02): opened from Rust only, by `open_news_link`, after checking
        // the URL is an http(s) link `get_news` returned. No opener permission is granted
        // to any webview.
        .plugin(tauri_plugin_opener::init())
        // The chart window's page, served with its own CSP (chart.rs, PLAN.md §4.5).
        .register_uri_scheme_protocol(chart::SCHEME, |_ctx, request| {
            chart::respond(&request.uri().to_string())
        })
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            let Some(state) = window.try_state::<AppState>() else {
                return;
            };
            match event {
                // Tray mode (P5-04): closing hides the window; pollers keep running. Only
                // when the tray icon really exists, so the window can always come back.
                tauri::WindowEvent::CloseRequested { api, .. }
                    if tray::close_action(
                        state.settings.get().tray_mode
                            && window.app_handle().tray_by_id(tray::TRAY_ID).is_some(),
                    ) == tray::CloseAction::HideToTray =>
                {
                    api.prevent_close();
                    tray::hide_main(window);
                }
                tauri::WindowEvent::Focused(true) => {
                    pollers::quotes::set_window_hidden(&state.quotes, &state.pollers, false)
                }
                tauri::WindowEvent::Focused(false) | tauri::WindowEvent::Resized(_) => {
                    let hidden = !window.is_visible().unwrap_or(true)
                        || window.is_minimized().unwrap_or(false);
                    pollers::quotes::set_window_hidden(&state.quotes, &state.pollers, hidden);
                }
                tauri::WindowEvent::Destroyed => state.pollers.pause_all(),
                _ => {}
            }
        })
        .setup(setup)
        .invoke_handler(tauri::generate_handler![
            commands::accounts::list_accounts,
            commands::accounts::get_balances,
            commands::accounts::get_positions,
            commands::accounts::compute_exposure,
            commands::accounts::get_portfolio_history,
            commands::accounts::get_executions,
            commands::orders::list_orders,
            commands::app::get_build_info,
            commands::app::get_settings,
            commands::app::update_settings,
            commands::app::open_chart_window,
            commands::app::open_logs_folder,
            commands::app::get_poll_intervals,
            commands::live::get_live_trading,
            commands::live::set_live_trading,
            commands::market::get_market_status,
            commands::market::get_economic_events,
            commands::market::get_snapshots,
            commands::market::set_quote_subscriptions,
            commands::market::search_instruments,
            commands::market::get_instrument,
            commands::market::get_borrow_rate,
            commands::market::get_option_expiries,
            commands::market::get_option_chain,
            commands::orders::validate_order,
            commands::orders::preview_batch,
            commands::orders::submit_batch,
            commands::orders::preview_replace,
            commands::orders::submit_replace,
            commands::orders::cancel_order,
            commands::orders::cancel_all_orders,
            commands::orders::check_unknown_order,
            commands::orders::dismiss_unknown_order,
            commands::orders::resubmit_unknown_order,
            commands::session::get_session_state,
            commands::session::connect_account,
            commands::session::set_key_file_passphrase,
            commands::session::unlock_key_file,
            commands::session::forget_key,
            commands::session::select_account,
            commands::watchlists::list_watchlists,
            commands::watchlists::get_watchlist,
            commands::watchlists::create_watchlist,
            commands::watchlists::delete_watchlist,
            commands::watchlists::add_watchlist_item,
            commands::watchlists::remove_watchlist_item,
            commands::screeners::get_screener_catalog,
            commands::screeners::run_screener,
            commands::screeners::list_saved_screeners,
            commands::screeners::save_screener,
            commands::screeners::update_saved_screener,
            commands::screeners::delete_saved_screener,
            commands::omni::omni_entitlement_status,
            commands::omni::omni_agreements,
            commands::omni::omni_enable,
            commands::omni::omni_opt_out,
            commands::omni::omni_list_threads,
            commands::omni::omni_get_messages,
            commands::omni::omni_send,
            commands::omni::omni_cancel,
            commands::omni::omni_feedback,
            commands::omni::omni_action_to_drafts,
            commands::alerts::list_alerts,
            commands::alerts::save_alert,
            commands::alerts::delete_alert,
            commands::research::get_research,
            commands::research::get_news,
            commands::research::open_news_link,
            commands::instructions::list_option_instructions,
            commands::instructions::get_option_positions,
            commands::instructions::submit_option_instruction,
            commands::history::get_daily_closes,
            commands::updates::check_for_update,
            commands::updates::install_update,
            commands::updates::get_available_update,
            commands::learn::learn_glossary,
            commands::learn::learn_lessons,
            commands::learn::learn_lesson,
            commands::learn::learn_mark_done,
            commands::learn::learn_graduation,
            commands::guided::guided_broad_funds,
            commands::guided::guided_plan_order,
            commands::guided::guided_instrument_fit,
            commands::mode::mode_get,
            commands::mode::mode_set_pro,
            commands::mode::mode_set_guided,
            commands::mode::mode_set_money,
            commands::mode::mode_pro_check_questions,
            commands::mode::mode_pro_check_submit,
            commands::profile::profile_get,
            commands::profile::profile_save,
            commands::plan::plan_get,
            commands::plan::plan_list_versions,
            commands::plan::plan_template,
            commands::plan::plan_save_draft,
            commands::plan::plan_accept,
            commands::plan::plan_health,
            commands::paper::paper_get_account,
            commands::paper::paper_create_account,
            commands::paper::paper_reset_account,
            commands::paper::paper_get_positions,
            commands::paper::paper_list_orders,
            commands::paper::paper_list_fills,
            commands::paper::paper_preview,
            commands::paper::paper_submit,
            commands::paper::paper_cancel_order,
            commands::journal::journal_list,
            commands::journal::journal_add,
            commands::journal::journal_update,
            commands::coach::coach_status,
            commands::coach::coach_consent_text,
            commands::coach::coach_consent_accept,
            commands::coach::coach_opt_out,
            commands::coach::coach_set_key,
            commands::coach::coach_forget_key,
            commands::coach::coach_get_settings,
            commands::coach::coach_update_settings,
            commands::coach::coach_usage,
            commands::coach::coach_ask,
            commands::coach::coach_cancel,
            commands::coach::coach_explain_term,
            commands::coach::coach_company_summary,
            commands::coach::coach_pretrade_review,
            commands::coach::coach_daily_brief,
            commands::coach::coach_monthly_review,
            commands::coach::coach_thesis_revisit,
            commands::coach::coach_nl_screener,
            commands::coach::coach_nl_alert,
            commands::coach::coach_rebalance,
            commands::coach::coach_plan_draft,
            commands::rebalance::coach_proposal_to_drafts,
            commands::coach::coach_feedback,
        ])
        .build(tauri::generate_context!())
        .expect("error while running tauri application")
        .run(|_app, _event| {
            // macOS: clicking the Dock icon while the window is hidden to the tray brings
            // it back (P5-04).
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = _event {
                tray::show_main(_app);
            }
        });
}

#[cfg(test)]
mod capability_tests {
    //! The command list lives in three places (generate_handler!, build.rs, main.json).
    //! A command missing from build.rs or main.json fails at runtime with a permission
    //! error, so check they agree.

    use std::collections::BTreeSet;

    fn handler_commands() -> BTreeSet<String> {
        let src = include_str!("lib.rs");
        let start = src
            .find("generate_handler![")
            .expect("generate_handler! in lib.rs");
        let body = &src[start..];
        let end = body.find(']').expect("closing bracket");
        body[..end]
            .split(',')
            .filter_map(|item| item.trim().rsplit("::").next())
            .map(str::trim)
            .filter(|name| !name.is_empty() && !name.contains('['))
            .map(String::from)
            .collect()
    }

    fn build_rs_commands() -> BTreeSet<String> {
        let src = include_str!("../build.rs");
        let start = src.find("const COMMANDS").expect("COMMANDS in build.rs");
        let body = &src[start..];
        let end = body.find("];").expect("end of COMMANDS");
        body[..end]
            .lines()
            .filter_map(|l| l.trim().strip_prefix('"'))
            .filter_map(|l| l.split('"').next())
            .map(String::from)
            .collect()
    }

    fn capability(json: &str) -> serde_json::Value {
        serde_json::from_str(json).expect("valid capability JSON")
    }

    fn permissions(cap: &serde_json::Value) -> Vec<String> {
        cap["permissions"]
            .as_array()
            .expect("permissions array")
            .iter()
            .filter_map(|p| p.as_str().map(String::from))
            .collect()
    }

    #[test]
    fn handler_build_rs_and_main_capability_agree() {
        let handlers = handler_commands();
        assert!(handlers.contains("get_settings"), "parser sanity check");
        assert_eq!(handlers, build_rs_commands(), "build.rs COMMANDS");

        let main = capability(include_str!("../capabilities/main.json"));
        let granted: BTreeSet<String> = permissions(&main)
            .iter()
            .filter_map(|p| p.strip_prefix("allow-"))
            .map(|p| p.replace('-', "_"))
            .collect();
        assert_eq!(handlers, granted, "capabilities/main.json allow-* entries");
    }

    #[test]
    fn main_window_gets_no_plugin_permissions() {
        let main = capability(include_str!("../capabilities/main.json"));
        assert_eq!(main["windows"], serde_json::json!(["main"]));
        // `core:default` minus `core:tray:default`: the tray icon (P5-04) is built from
        // Rust only, so the webview can't add or remove tray icons.
        const CORE: &[&str] = &[
            "core:path:default",
            "core:event:default",
            "core:window:default",
            "core:webview:default",
            "core:app:default",
            "core:image:default",
            "core:resources:default",
            "core:menu:default",
        ];
        let perms = permissions(&main);
        for core in CORE {
            assert!(perms.iter().any(|p| p == core), "missing {core}");
        }
        for p in perms {
            assert!(
                CORE.contains(&p.as_str()) || p.starts_with("allow-"),
                "unexpected permission {p}"
            );
        }
    }

    #[test]
    fn chart_window_gets_nothing() {
        let chart = capability(include_str!("../capabilities/chart.json"));
        assert_eq!(chart["windows"], serde_json::json!(["chart"]));
        assert!(permissions(&chart).is_empty());
        assert!(
            chart.get("remote").is_none(),
            "no remote URLs may reach IPC"
        );
    }

    #[test]
    fn csp_matches_ipc_md_and_has_no_remote_hosts() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).expect("valid config");
        let csp = conf["app"]["security"]["csp"].as_str().expect("csp set");
        assert_eq!(
            csp,
            "default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; \
             font-src 'self'; script-src 'self'; connect-src ipc: http://ipc.localhost"
        );
        // Desktop `tauri dev` loads the page straight from Vite, so Tauri can't apply a
        // CSP there; a devCsp would be inert and only mislead. The CSP is enforced on
        // the built app, which serves assets via tauri://localhost.
        assert!(conf["app"]["security"].get("devCsp").is_none());
        assert!(!csp.contains("https:"));
        assert!(!csp.to_lowercase().contains("tradingview"));
    }
}
