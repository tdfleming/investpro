//! Local SQLite database owned by the Rust core (docs/DB_SCHEMA.md). The webview never
//! touches it. Never store the API key, passphrase or raw `Authorization` headers here.
//!
//! All functions are synchronous; call them from async code via
//! `tokio::task::spawn_blocking`.

use std::path::Path;
use std::str::FromStr;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use chrono::{DateTime, Months, NaiveDate, SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, Row, params};
use rust_decimal::Decimal;

use crate::coach::api::CoachModel;
use crate::coach::cache::CacheRow;
use crate::coach::prompts::PROMPT_VERSION;
use crate::coach::route::CoachRoute;
use crate::error::AppError;

/// Embedded migrations, applied in order. Never edit an applied one; add a new file.
const MIGRATIONS: &[(i32, &str)] = &[
    (1, include_str!("../migrations/0001_init.sql")),
    (2, include_str!("../migrations/0002_pending_send.sql")),
    (3, include_str!("../migrations/0003_guided_foundations.sql")),
    (4, include_str!("../migrations/0004_paper.sql")),
    (5, include_str!("../migrations/0005_journal.sql")),
    (6, include_str!("../migrations/0006_coach.sql")),
    (7, include_str!("../migrations/0007_reason_tag.sql")),
    (8, include_str!("../migrations/0008_lessons.sql")),
];

/// Unknown-order rows in these final states are pruned after this many days.
const UNKNOWN_ORDER_RETENTION_DAYS: i64 = 30;
/// Option instruction rows are kept this long.
const INSTRUCTION_RETENTION_DAYS: i64 = 365;
/// Local daily closes are kept this long (DB_SCHEMA.md § Retention).
pub const DAILY_CLOSE_RETENTION_DAYS: i64 = 400;
/// `coach_usage` rows are kept this many months (DB_SCHEMA.md § Retention).
const COACH_USAGE_RETENTION_MONTHS: u32 = 24;

impl From<rusqlite::Error> for AppError {
    fn from(err: rusqlite::Error) -> Self {
        tracing::error!(error = %err, "database error");
        AppError::internal("Local database error. Restart the app; if it persists, report it.")
    }
}

/// Handle to the database. Low traffic, so one connection behind a mutex.
pub struct Db(Mutex<Connection>);

impl Db {
    fn conn(&self) -> Result<MutexGuard<'_, Connection>, AppError> {
        self.0
            .lock()
            .map_err(|_| AppError::internal("Local database lock was poisoned. Restart the app."))
    }

    /// Runs `f` inside one transaction, committed only if `f` returns `Ok` (dropping the
    /// transaction on `Err` rolls everything back). For modules that own their tables'
    /// SQL, e.g. the paper ledger (`paper/ledger.rs`).
    pub(crate) fn with_transaction<T>(
        &self,
        f: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<T, AppError>,
    ) -> Result<T, AppError> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let out = f(&tx)?;
        tx.commit()?;
        Ok(out)
    }

    /// Runs raw SQL (tests only, e.g. to simulate an unreadable table).
    #[cfg(any(test, feature = "coach-live-eval"))]
    pub(crate) fn execute_batch_for_test(&self, sql: &str) -> Result<(), AppError> {
        self.conn()?.execute_batch(sql)?;
        Ok(())
    }

    /// In-memory database with migrations applied (tests).
    pub fn open_in_memory() -> Result<Self, AppError> {
        let mut conn = Connection::open_in_memory()?;
        configure(&conn)?;
        migrate(&mut conn)?;
        Ok(Self(Mutex::new(conn)))
    }
}

/// RFC 3339 UTC with milliseconds; one fixed format so text comparison orders by time.
pub fn ts(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub(crate) fn parse_ts(s: &str) -> Result<DateTime<Utc>, AppError> {
    DateTime::parse_from_rfc3339(s)
        .map(|d| d.with_timezone(&Utc))
        .map_err(|e| AppError::bug(format_args!("bad timestamp in local database: {s} ({e})")))
}

fn parse_ts_opt(s: Option<String>) -> Result<Option<DateTime<Utc>>, AppError> {
    s.as_deref().map(parse_ts).transpose()
}

fn configure(conn: &Connection) -> Result<(), AppError> {
    conn.busy_timeout(Duration::from_millis(5000))?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    // In-memory databases answer "memory" here; that's fine.
    let _mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
    Ok(())
}

/// Opens (creating if needed) the database at `path`, applies migrations, and on Unix
/// restricts the file to the current user (0600).
pub fn open(path: &Path) -> Result<Db, AppError> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| AppError::internal_with_cause("Couldn't create the app's data folder. Check the disk isn't full or read-only, then restart the app.", e))?;
    }
    let mut conn = Connection::open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).map_err(|e| {
            AppError::internal_with_cause("Couldn't secure the local database file. Restart the app; if it persists, report it.", e)
        })?;
    }
    configure(&conn)?;
    migrate(&mut conn)?;
    Ok(Db(Mutex::new(conn)))
}

/// Applies every migration newer than `PRAGMA user_version`, in one transaction.
pub fn migrate(conn: &mut Connection) -> Result<(), AppError> {
    let current: i32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let tx = conn.transaction()?;
    for (version, sql) in MIGRATIONS.iter().filter(|(v, _)| *v > current) {
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", version)?;
        tracing::info!(version, "applied database migration");
    }
    tx.commit()?;
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Row types
// ---------------------------------------------------------------------------------------

macro_rules! text_enum {
    ($(#[$m:meta])* $name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name { $($variant),+ }

        impl $name {
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $text),+ }
            }

            pub fn parse(s: &str) -> Result<Self, AppError> {
                match s {
                    $($text => Ok(Self::$variant),)+
                    other => Err(AppError::bug(format_args!(
                        concat!("unknown ", stringify!($name), " in local database: {}"), other
                    ))),
                }
            }
        }
    };
}

text_enum!(
    /// State of an order whose submit outcome was unknown (SAFETY.md §5). `PendingSend`
    /// rows are written just before `POST /orders` and are never shown or reconciled:
    /// they become `Checking` if the outcome is unknown (or the app restarts), and are
    /// deleted once the outcome is known.
    UnknownState {
        PendingSend => "pending_send",
        Checking => "checking",
        Found => "found",
        NotFound => "not_found",
        Dismissed => "dismissed",
        Resubmitted => "resubmitted",
    }
);

text_enum!(AlertKind {
    PriceAbove => "price_above",
    PriceBelow => "price_below",
    PctMove => "pct_move",
    PositionPnlAbove => "position_pnl_above",
    PositionPnlBelow => "position_pnl_below",
});

text_enum!(AlertRepeat {
    Once => "once",
    EveryTime => "every_time",
});

text_enum!(AuditAction {
    Preview => "preview",
    SubmitStarted => "submit_started",
    SubmitFinished => "submit_finished",
    Replace => "replace",
    Cancel => "cancel",
    CancelAll => "cancel_all",
    Instruction => "instruction",
    LiveOn => "live_on",
    LiveOff => "live_off",
    DialogDeclined => "dialog_declined",
    Reconcile => "reconcile",
    KeyConnected => "key_connected",
    KeyForgotten => "key_forgotten",
    // Novice redesign (migration 0003).
    ModeChange => "mode_change",
    GuidedAck => "guided_ack",
    CoachKeySet => "coach_key_set",
    CoachKeyForgotten => "coach_key_forgotten",
    PaperReset => "paper_reset",
});

text_enum!(
    /// `plan_versions.status`. At most one `Draft` and one `Accepted` row at a time.
    PlanStatus {
        Draft => "draft",
        Accepted => "accepted",
        Superseded => "superseded",
    }
);

text_enum!(
    /// `plan_versions.source` (IPC.md `PlanInput.source`).
    PlanSource {
        Template => "template",
        Coach => "coach",
        User => "user",
    }
);

text_enum!(
    /// `daily_closes.source`: the day's `last_trade.price`, or the next day's
    /// `previous_close` (the official close). `PreviousClose` replaces `LastTrade`; never
    /// the other way round.
    CloseSource {
        LastTrade => "last_trade",
        PreviousClose => "previous_close",
    }
);

#[derive(Debug, Clone, PartialEq)]
pub struct UnknownOrder {
    pub client_order_id: String,
    pub account_id: i64,
    pub draft_json: String,
    pub request_json: String,
    pub summary: String,
    pub state: UnknownState,
    pub attempts: u32,
    pub broker_order_id: Option<String>,
    pub last_error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OptionInstructionRow {
    pub client_instruction_id: String,
    pub account_id: i64,
    pub instrument_id: String,
    /// Exact, padded OSI symbol.
    pub osi_symbol: String,
    /// `EXERCISE` | `DO_NOT_EXERCISE` | `CONTRARY_EXERCISE`.
    pub instruction_type: String,
    /// Decimal string.
    pub quantity: String,
    pub status: String,
    pub broker_instruction_id: Option<String>,
    pub rejection_reason: Option<String>,
    pub rejection_description: Option<String>,
    pub request_id: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AlertRule {
    pub id: String,
    pub instrument_id: Option<String>,
    pub symbol: Option<String>,
    pub kind: AlertKind,
    /// Decimal string (price, percent as "5" for 5 %, or money).
    pub value: String,
    pub repeat: AlertRepeat,
    pub enabled: bool,
    pub last_fired_at: Option<DateTime<Utc>>,
    pub last_value: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AuditEntry {
    pub at: DateTime<Utc>,
    pub account_id: Option<i64>,
    pub action: AuditAction,
    pub token: Option<String>,
    pub client_ids: Vec<String>,
    pub summary: Option<String>,
}

/// The single `investor_profile` row ("About you", UI_SPEC §10.2).
#[derive(Debug, Clone, PartialEq)]
pub struct InvestorProfileRow {
    /// `InvestorProfileInput` JSON (IPC.md).
    pub profile_json: String,
    /// 0–100, computed in Rust from the answers.
    pub risk_score: u8,
    pub updated_at: DateTime<Utc>,
}

/// One `plan_versions` row.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanVersionRow {
    pub version: i64,
    pub status: PlanStatus,
    /// `PlanInput` JSON (IPC.md); limits as decimal strings.
    pub plan_json: String,
    pub source: PlanSource,
    pub created_at: DateTime<Utc>,
    pub accepted_at: Option<DateTime<Utc>>,
}

/// The plan versions that matter now (`plan_get`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CurrentPlans {
    pub accepted: Option<PlanVersionRow>,
    pub draft: Option<PlanVersionRow>,
}

/// One `daily_closes` row.
#[derive(Debug, Clone, PartialEq)]
pub struct DailyClose {
    pub instrument_id: String,
    /// New York trading date.
    pub date: NaiveDate,
    pub close: Decimal,
    pub source: CloseSource,
    pub recorded_at: DateTime<Utc>,
}

// ---------------------------------------------------------------------------------------
// Unknown orders
// ---------------------------------------------------------------------------------------

pub fn insert_unknown_order(db: &Db, row: &UnknownOrder) -> Result<(), AppError> {
    db.conn()?.execute(
        "INSERT INTO unknown_orders (client_order_id, account_id, draft_json, request_json, summary,
            state, attempts, broker_order_id, last_error, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            row.client_order_id,
            row.account_id,
            row.draft_json,
            row.request_json,
            row.summary,
            row.state.as_str(),
            row.attempts,
            row.broker_order_id,
            row.last_error,
            ts(row.created_at),
            ts(row.updated_at),
        ],
    )?;
    Ok(())
}

/// Inserts all `rows` in one transaction: either every row is written or none is.
pub fn insert_unknown_orders(db: &Db, rows: &[UnknownOrder]) -> Result<(), AppError> {
    let mut conn = db.conn()?;
    let tx = conn.transaction()?;
    for row in rows {
        tx.execute(
            "INSERT INTO unknown_orders (client_order_id, account_id, draft_json, request_json,
                summary, state, attempts, broker_order_id, last_error, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                row.client_order_id,
                row.account_id,
                row.draft_json,
                row.request_json,
                row.summary,
                row.state.as_str(),
                row.attempts,
                row.broker_order_id,
                row.last_error,
                ts(row.created_at),
                ts(row.updated_at),
            ],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// Deletes the `pending_send` rows among `client_order_ids` (their submit outcome is
/// known). Rows in any other state are left alone. Returns how many were deleted.
pub fn delete_pending_sends(db: &Db, client_order_ids: &[String]) -> Result<usize, AppError> {
    let conn = db.conn()?;
    let mut deleted = 0;
    for id in client_order_ids {
        deleted += conn.execute(
            "DELETE FROM unknown_orders WHERE client_order_id = ?1 AND state = 'pending_send'",
            [id],
        )?;
    }
    Ok(deleted)
}

/// App start: a `pending_send` row means the app stopped during (or right before) its
/// `POST /orders`, so the outcome is unknown: every such row becomes `checking` and is
/// reconciled once the session connects (SAFETY.md §5 step 5). Returns how many moved.
pub fn recover_pending_sends(db: &Db, now: DateTime<Utc>) -> Result<usize, AppError> {
    let conn = db.conn()?;
    // N3-04: a journal entry written for an interrupted send doesn't know its outcome.
    conn.execute(
        "UPDATE journal_entries SET outcome = 'unknown', updated_at = ?1
          WHERE kind = 'trade' AND money = 'real' AND outcome = 'submitted'
            AND EXISTS (SELECT 1 FROM json_each(journal_entries.client_order_ids) j
                          JOIN unknown_orders u ON u.client_order_id = j.value
                         WHERE u.state = 'pending_send')",
        [ts(now)],
    )?;
    // Review fix 4: an entry written right before the app stopped, before its
    // `submit_started` audit row was finished and before any `pending_send` row, was
    // never sent: `not_sent`. Every send leaves a trace that keeps an entry as it is: a
    // `pending_send` / unknown row for its orders (written before `POST …/orders`), a
    // broker id, or a **finished** `submit_started` / `submit_finished` audit row naming
    // its orders (written after the response, even if recording the outcome on the entry
    // failed). Runs only at app start, when nothing is being sent.
    let unsent = conn.execute(
        "UPDATE journal_entries SET outcome = 'not_sent', updated_at = ?1
          WHERE kind = 'trade' AND money = 'real' AND outcome = 'submitted'
            AND json_array_length(broker_order_ids) = 0
            AND json_array_length(client_order_ids) > 0
            AND NOT EXISTS (SELECT 1 FROM json_each(journal_entries.client_order_ids) j
                              JOIN unknown_orders u ON u.client_order_id = j.value)
            AND NOT EXISTS (SELECT 1 FROM audit_log a, json_each(a.client_ids) ac,
                                          json_each(journal_entries.client_order_ids) j
                             WHERE a.action IN ('submit_started', 'submit_finished')
                               AND a.outcome IS NOT NULL
                               AND a.at >= strftime('%Y-%m-%dT%H:%M:%fZ',
                                                    journal_entries.created_at, '-1 day')
                               AND ac.value = j.value)",
        [ts(now)],
    )?;
    if unsent > 0 {
        tracing::warn!(
            unsent,
            "journal entries of submits stopped before sending are now not sent"
        );
    }
    let moved = conn.execute(
        "UPDATE unknown_orders SET state = 'checking', updated_at = ?1
          WHERE state = 'pending_send'",
        [ts(now)],
    )?;
    if moved > 0 {
        tracing::warn!(
            moved,
            "orders whose send was interrupted are now being checked"
        );
    }
    Ok(moved)
}

pub fn update_unknown_order_state(
    db: &Db,
    client_order_id: &str,
    state: UnknownState,
    broker_order_id: Option<&str>,
    attempts: u32,
) -> Result<(), AppError> {
    let changed = db.conn()?.execute(
        "UPDATE unknown_orders
            SET state = ?2, broker_order_id = COALESCE(?3, broker_order_id), attempts = ?4,
                updated_at = ?5
          WHERE client_order_id = ?1",
        params![
            client_order_id,
            state.as_str(),
            broker_order_id,
            attempts,
            ts(Utc::now())
        ],
    )?;
    if changed == 0 {
        tracing::warn!(client_order_id, "no such unknown order");
        return Err(AppError::internal(
            "That order is no longer in the unknown list. Check the order list.",
        ));
    }
    Ok(())
}

fn unknown_order_from_row(r: &Row<'_>) -> rusqlite::Result<(UnknownOrder, String, String, String)> {
    Ok((
        UnknownOrder {
            client_order_id: r.get(0)?,
            account_id: r.get(1)?,
            draft_json: r.get(2)?,
            request_json: r.get(3)?,
            summary: r.get(4)?,
            state: UnknownState::Checking, // replaced below
            attempts: r.get(6)?,
            broker_order_id: r.get(7)?,
            last_error: r.get(8)?,
            created_at: DateTime::<Utc>::MIN_UTC,
            updated_at: DateTime::<Utc>::MIN_UTC,
        },
        r.get(5)?,
        r.get(9)?,
        r.get(10)?,
    ))
}

pub fn list_unknown_orders(
    db: &Db,
    states: &[UnknownState],
) -> Result<Vec<UnknownOrder>, AppError> {
    let conn = db.conn()?;
    let mut stmt = conn.prepare(
        "SELECT client_order_id, account_id, draft_json, request_json, summary, state, attempts,
                broker_order_id, last_error, created_at, updated_at
           FROM unknown_orders ORDER BY created_at",
    )?;
    let rows = stmt.query_map([], unknown_order_from_row)?;
    let mut out = Vec::new();
    for row in rows {
        let (mut order, state, created, updated) = row?;
        order.state = UnknownState::parse(&state)?;
        order.created_at = parse_ts(&created)?;
        order.updated_at = parse_ts(&updated)?;
        if states.is_empty() || states.contains(&order.state) {
            out.push(order);
        }
    }
    Ok(out)
}

/// One unknown-order row, or `None`.
pub fn get_unknown_order(db: &Db, client_order_id: &str) -> Result<Option<UnknownOrder>, AppError> {
    Ok(list_unknown_orders(db, &[])?
        .into_iter()
        .find(|o| o.client_order_id == client_order_id))
}

/// Moves a row to `to` only if it is currently in one of `from` (so a late automatic
/// check can't overwrite what a manual check or the user already decided). Sets
/// `attempts`, the broker id (when given) and `last_error`. Returns whether it changed.
pub fn transition_unknown_order(
    db: &Db,
    client_order_id: &str,
    from: &[UnknownState],
    to: UnknownState,
    broker_order_id: Option<&str>,
    attempts: u32,
    last_error: Option<&str>,
) -> Result<bool, AppError> {
    let conn = db.conn()?;
    let current: Option<String> = conn
        .query_row(
            "SELECT state FROM unknown_orders WHERE client_order_id = ?1",
            [client_order_id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(current) = current else {
        return Ok(false);
    };
    if !from.contains(&UnknownState::parse(&current)?) {
        return Ok(false);
    }
    let changed = conn.execute(
        "UPDATE unknown_orders
            SET state = ?2, broker_order_id = COALESCE(?3, broker_order_id), attempts = ?4,
                last_error = ?5, updated_at = ?6
          WHERE client_order_id = ?1 AND state = ?7",
        params![
            client_order_id,
            to.as_str(),
            broker_order_id,
            attempts,
            last_error,
            ts(Utc::now()),
            current
        ],
    )?;
    if changed == 1 && to == UnknownState::Found {
        // The journal follows reconciliation (N3-04). Logged only: the order state above
        // is what matters for safety.
        let found = broker_order_id.map(str::to_owned).or_else(|| {
            conn.query_row(
                "SELECT broker_order_id FROM unknown_orders WHERE client_order_id = ?1",
                [client_order_id],
                |r| r.get::<_, Option<String>>(0),
            )
            .ok()
            .flatten()
        });
        if let Err(e) = journal_order_found(&conn, client_order_id, found.as_deref()) {
            tracing::error!(error = %e.message, client_order_id, "couldn't update the journal for a found order");
        }
    }
    Ok(changed == 1)
}

// ---------------------------------------------------------------------------------------
// Option instructions
// ---------------------------------------------------------------------------------------

pub fn insert_instruction(db: &Db, row: &OptionInstructionRow) -> Result<(), AppError> {
    db.conn()?.execute(
        "INSERT INTO option_instructions (client_instruction_id, account_id, instrument_id,
            osi_symbol, instruction_type, quantity, status, broker_instruction_id,
            rejection_reason, rejection_description, request_id, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            row.client_instruction_id,
            row.account_id,
            row.instrument_id,
            row.osi_symbol,
            row.instruction_type,
            row.quantity,
            row.status,
            row.broker_instruction_id,
            row.rejection_reason,
            row.rejection_description,
            row.request_id,
            ts(row.created_at),
            ts(row.updated_at),
        ],
    )?;
    Ok(())
}

/// `rejection` is `(reason, description)`.
pub fn update_instruction(
    db: &Db,
    client_instruction_id: &str,
    status: &str,
    broker_id: Option<&str>,
    rejection: Option<(&str, &str)>,
) -> Result<(), AppError> {
    let (reason, description) = rejection.unzip();
    let changed = db.conn()?.execute(
        "UPDATE option_instructions
            SET status = ?2,
                broker_instruction_id = COALESCE(?3, broker_instruction_id),
                rejection_reason = COALESCE(?4, rejection_reason),
                rejection_description = COALESCE(?5, rejection_description),
                updated_at = ?6
          WHERE client_instruction_id = ?1",
        params![
            client_instruction_id,
            status,
            broker_id,
            reason,
            description,
            ts(Utc::now())
        ],
    )?;
    if changed == 0 {
        tracing::warn!(client_instruction_id, "no such instruction");
        return Err(AppError::internal(
            "That instruction is no longer stored. Check Option instructions on the Orders page.",
        ));
    }
    Ok(())
}

pub fn list_instructions(db: &Db, account_id: i64) -> Result<Vec<OptionInstructionRow>, AppError> {
    let conn = db.conn()?;
    let mut stmt = conn.prepare(
        "SELECT client_instruction_id, account_id, instrument_id, osi_symbol, instruction_type,
                quantity, status, broker_instruction_id, rejection_reason, rejection_description,
                request_id, created_at, updated_at
           FROM option_instructions WHERE account_id = ?1 ORDER BY created_at DESC",
    )?;
    let rows = stmt.query_map([account_id], |r| {
        Ok((
            OptionInstructionRow {
                client_instruction_id: r.get(0)?,
                account_id: r.get(1)?,
                instrument_id: r.get(2)?,
                osi_symbol: r.get(3)?,
                instruction_type: r.get(4)?,
                quantity: r.get(5)?,
                status: r.get(6)?,
                broker_instruction_id: r.get(7)?,
                rejection_reason: r.get(8)?,
                rejection_description: r.get(9)?,
                request_id: r.get(10)?,
                created_at: DateTime::<Utc>::MIN_UTC,
                updated_at: DateTime::<Utc>::MIN_UTC,
            },
            r.get::<_, String>(11)?,
            r.get::<_, String>(12)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (mut ins, created, updated) = row?;
        ins.created_at = parse_ts(&created)?;
        ins.updated_at = parse_ts(&updated)?;
        out.push(ins);
    }
    Ok(out)
}

/// Status of an instruction row written just before its `POST …/positions/instructions`
/// (SAFETY.md §5). Never shown; replaced by the outcome once the response is mapped.
pub const INSTRUCTION_PENDING_SEND: &str = "PENDING_SEND";
/// Status of an instruction whose outcome couldn't be determined (timeout, crash).
pub const INSTRUCTION_UNKNOWN: &str = "UNKNOWN";

/// Like [`update_instruction`], and also records ClearStreet's `request_id` (when there
/// was a response). Used once the POST's outcome is known.
pub fn settle_instruction(
    db: &Db,
    client_instruction_id: &str,
    status: &str,
    broker_id: Option<&str>,
    rejection: Option<(&str, &str)>,
    request_id: Option<&str>,
) -> Result<(), AppError> {
    update_instruction(db, client_instruction_id, status, broker_id, rejection)?;
    if let Some(rid) = request_id {
        db.conn()?.execute(
            "UPDATE option_instructions SET request_id = ?2 WHERE client_instruction_id = ?1",
            params![client_instruction_id, rid],
        )?;
    }
    Ok(())
}

/// Deletes a `PENDING_SEND` row whose request provably never left the app (the client
/// refused it). Rows in any other status are kept. Returns whether one was deleted.
pub fn delete_unsent_instruction(db: &Db, client_instruction_id: &str) -> Result<bool, AppError> {
    let deleted = db.conn()?.execute(
        "DELETE FROM option_instructions WHERE client_instruction_id = ?1 AND status = ?2",
        params![client_instruction_id, INSTRUCTION_PENDING_SEND],
    )?;
    Ok(deleted == 1)
}

/// App start: a `PENDING_SEND` instruction means the app stopped during (or right before)
/// its POST, so its outcome is unknown: it becomes `UNKNOWN` (shown in the Instructions
/// list until ClearStreet's list shows it). Returns how many moved.
pub fn recover_pending_instructions(db: &Db, now: DateTime<Utc>) -> Result<usize, AppError> {
    let moved = db.conn()?.execute(
        "UPDATE option_instructions SET status = ?1, updated_at = ?2 WHERE status = ?3",
        params![INSTRUCTION_UNKNOWN, ts(now), INSTRUCTION_PENDING_SEND],
    )?;
    if moved > 0 {
        tracing::warn!(
            moved,
            "option instructions whose send was interrupted are now unknown"
        );
    }
    Ok(moved)
}

// ---------------------------------------------------------------------------------------
// Alert rules
// ---------------------------------------------------------------------------------------

pub fn list_alerts(db: &Db) -> Result<Vec<AlertRule>, AppError> {
    let conn = db.conn()?;
    let mut stmt = conn.prepare(
        "SELECT id, instrument_id, symbol, kind, value, repeat, enabled, last_fired_at, last_value,
                created_at, updated_at
           FROM alert_rules ORDER BY created_at",
    )?;
    type Raw = (
        String,
        Option<String>,
        Option<String>,
        String,
        String,
        String,
        bool,
        Option<String>,
        Option<String>,
        String,
        String,
    );
    let rows = stmt.query_map([], |r| -> rusqlite::Result<Raw> {
        Ok((
            r.get(0)?,
            r.get(1)?,
            r.get(2)?,
            r.get(3)?,
            r.get(4)?,
            r.get(5)?,
            r.get(6)?,
            r.get(7)?,
            r.get(8)?,
            r.get(9)?,
            r.get(10)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, instrument_id, symbol, kind, value, repeat, enabled, fired, last_value, c, u) =
            row?;
        out.push(AlertRule {
            id,
            instrument_id,
            symbol,
            kind: AlertKind::parse(&kind)?,
            value,
            repeat: AlertRepeat::parse(&repeat)?,
            enabled,
            last_fired_at: parse_ts_opt(fired)?,
            last_value,
            created_at: parse_ts(&c)?,
            updated_at: parse_ts(&u)?,
        });
    }
    Ok(out)
}

pub fn upsert_alert(db: &Db, rule: &AlertRule) -> Result<(), AppError> {
    db.conn()?.execute(
        "INSERT INTO alert_rules (id, instrument_id, symbol, kind, value, repeat, enabled,
            last_fired_at, last_value, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
         ON CONFLICT(id) DO UPDATE SET
            instrument_id = excluded.instrument_id, symbol = excluded.symbol,
            kind = excluded.kind, value = excluded.value, repeat = excluded.repeat,
            enabled = excluded.enabled, last_fired_at = excluded.last_fired_at,
            last_value = excluded.last_value, updated_at = excluded.updated_at",
        params![
            rule.id,
            rule.instrument_id,
            rule.symbol,
            rule.kind.as_str(),
            rule.value,
            rule.repeat.as_str(),
            rule.enabled,
            rule.last_fired_at.map(ts),
            rule.last_value,
            ts(rule.created_at),
            ts(rule.updated_at),
        ],
    )?;
    Ok(())
}

/// Saves an edit: only the user-editable columns (`instrument_id`, `symbol`, `kind`,
/// `value`, `repeat`, `updated_at`, and `enabled` when `enabled` is `Some`).
/// `last_fired_at` / `last_value` are never written here, so a fire recorded while the
/// form was open isn't overwritten; with `enabled: None` the column is left as it is, in
/// one statement, so a `once` rule disabled by a concurrent fire stays disabled. Returns
/// false when the rule no longer exists.
pub fn update_alert_definition(
    db: &Db,
    rule: &AlertRule,
    enabled: Option<bool>,
) -> Result<bool, AppError> {
    let n = db.conn()?.execute(
        "UPDATE alert_rules
            SET instrument_id = ?2, symbol = ?3, kind = ?4, value = ?5, repeat = ?6,
                enabled = COALESCE(?7, enabled), updated_at = ?8
          WHERE id = ?1",
        params![
            rule.id,
            rule.instrument_id,
            rule.symbol,
            rule.kind.as_str(),
            rule.value,
            rule.repeat.as_str(),
            enabled,
            ts(rule.updated_at),
        ],
    )?;
    Ok(n > 0)
}

pub fn delete_alert(db: &Db, id: &str) -> Result<(), AppError> {
    db.conn()?
        .execute("DELETE FROM alert_rules WHERE id = ?1", [id])?;
    Ok(())
}

/// Records a fire; a `once` rule is disabled at the same time. Returns false when the
/// rule no longer exists (deleted while the fire was on its way).
pub fn mark_alert_fired(db: &Db, id: &str, at: &str, value: &str) -> Result<bool, AppError> {
    let at = ts(parse_ts(at)?);
    let n = db.conn()?.execute(
        "UPDATE alert_rules
            SET last_fired_at = ?2, last_value = ?3, updated_at = ?2,
                enabled = CASE WHEN repeat = 'once' THEN 0 ELSE enabled END
          WHERE id = ?1",
        params![id, at, value],
    )?;
    Ok(n > 0)
}

// ---------------------------------------------------------------------------------------
// Audit log
// ---------------------------------------------------------------------------------------

/// Appends an audit row and returns its id (fill the outcome later with `audit_outcome`).
pub fn audit(db: &Db, entry: &AuditEntry) -> Result<i64, AppError> {
    let client_ids = serde_json::to_string(&entry.client_ids)?;
    let conn = db.conn()?;
    conn.execute(
        "INSERT INTO audit_log (at, account_id, action, token, client_ids, summary)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            ts(entry.at),
            entry.account_id,
            entry.action.as_str(),
            entry.token,
            client_ids,
            entry.summary
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Fills the outcome of a row written by `audit`. Only rows without an outcome can be
/// updated, which keeps the log append-only in practice.
pub fn audit_outcome(
    db: &Db,
    id: i64,
    outcome: &str,
    request_id: Option<&str>,
    detail_json: Option<&str>,
) -> Result<(), AppError> {
    let changed = db.conn()?.execute(
        "UPDATE audit_log SET outcome = ?2, request_id = ?3, detail_json = ?4
          WHERE id = ?1 AND outcome IS NULL",
        params![id, outcome, request_id, detail_json],
    )?;
    if changed == 0 {
        return Err(AppError::bug(format_args!(
            "audit row {id} doesn't exist or already has an outcome"
        )));
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Investor profile (migration 0003)
// ---------------------------------------------------------------------------------------

/// The saved "About you" profile, if the user has answered it.
pub fn get_investor_profile(db: &Db) -> Result<Option<InvestorProfileRow>, AppError> {
    let row: Option<(String, i64, String)> = db
        .conn()?
        .query_row(
            "SELECT profile_json, risk_score, updated_at FROM investor_profile WHERE id = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    row.map(|(profile_json, risk_score, updated_at)| {
        let risk_score = u8::try_from(risk_score)
            .ok()
            .filter(|s| *s <= 100)
            .ok_or_else(|| {
                AppError::bug(format_args!(
                    "bad risk_score in local database: {risk_score}"
                ))
            })?;
        Ok(InvestorProfileRow {
            profile_json,
            risk_score,
            updated_at: parse_ts(&updated_at)?,
        })
    })
    .transpose()
}

/// Creates or replaces the single profile row.
pub fn save_investor_profile(db: &Db, row: &InvestorProfileRow) -> Result<(), AppError> {
    if row.risk_score > 100 {
        return Err(AppError::bug(format_args!(
            "risk_score {} is out of range 0–100",
            row.risk_score
        )));
    }
    db.conn()?.execute(
        "INSERT INTO investor_profile (id, profile_json, risk_score, updated_at)
         VALUES (1, ?1, ?2, ?3)
         ON CONFLICT(id) DO UPDATE SET profile_json = excluded.profile_json,
             risk_score = excluded.risk_score, updated_at = excluded.updated_at",
        params![row.profile_json, row.risk_score, ts(row.updated_at)],
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Plan versions (migration 0003)
// ---------------------------------------------------------------------------------------

type RawPlanVersion = (i64, String, String, String, String, Option<String>);

fn query_plan_versions(
    conn: &Connection,
    where_sql: &str,
    args: impl rusqlite::Params,
) -> Result<Vec<PlanVersionRow>, AppError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT version, status, plan_json, source, created_at, accepted_at
           FROM plan_versions {where_sql} ORDER BY version DESC"
    ))?;
    let raw = stmt
        .query_map(args, |r| -> rusqlite::Result<RawPlanVersion> {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    raw.into_iter()
        .map(
            |(version, status, plan_json, source, created_at, accepted_at)| {
                Ok(PlanVersionRow {
                    version,
                    status: PlanStatus::parse(&status)?,
                    plan_json,
                    source: PlanSource::parse(&source)?,
                    created_at: parse_ts(&created_at)?,
                    accepted_at: parse_ts_opt(accepted_at)?,
                })
            },
        )
        .collect()
}

/// Saves `plan_json` as the draft (one draft at a time): replaces the existing draft's
/// content in place (same version number, `created_at = now`), or creates the next
/// version. Returns the saved row.
/// `plan_accept` with a `createdAt` that isn't the draft's any more (IPC.md, exact).
pub const PLAN_DRAFT_CHANGED_MESSAGE: &str = "Your draft changed. Review it and accept again.";

pub fn save_plan_draft(
    db: &Db,
    plan_json: &str,
    source: PlanSource,
    now: DateTime<Utc>,
) -> Result<PlanVersionRow, AppError> {
    let mut conn = db.conn()?;
    let tx = conn.transaction()?;
    let existing: Option<(i64, String)> = tx
        .query_row(
            "SELECT version, created_at FROM plan_versions WHERE status = 'draft'
              ORDER BY version DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let version = match existing {
        Some((version, prev)) => {
            // `created_at` identifies the draft's content for `plan_accept`: every save
            // gets a strictly later timestamp (ms), even two saves in the same millisecond.
            let prev = parse_ts(&prev)?;
            let at = if now > prev {
                now
            } else {
                prev + chrono::Duration::milliseconds(1)
            };
            tx.execute(
                "UPDATE plan_versions SET plan_json = ?2, source = ?3, created_at = ?4
                  WHERE version = ?1",
                params![version, plan_json, source.as_str(), ts(at)],
            )?;
            version
        }
        None => {
            let next: i64 = tx.query_row(
                "SELECT COALESCE(MAX(version), 0) + 1 FROM plan_versions",
                [],
                |r| r.get(0),
            )?;
            tx.execute(
                "INSERT INTO plan_versions (version, status, plan_json, source, created_at)
                 VALUES (?1, 'draft', ?2, ?3, ?4)",
                params![next, plan_json, source.as_str(), ts(now)],
            )?;
            next
        }
    };
    let saved = query_plan_versions(&tx, "WHERE version = ?1", [version])?.pop();
    tx.commit()?;
    saved.ok_or_else(|| AppError::bug(format_args!("plan version {version} vanished on save")))
}

/// Accepts the draft `version` in one transaction: the previously accepted version (if
/// any) becomes `superseded`, the draft becomes `accepted` with `accepted_at = now`.
/// Only the draft can be accepted; any other version is `blocked` and nothing changes.
/// `expected_created_at` is the draft's `created_at` as the user saw it: if the draft was
/// saved again since (other content), `blocked` [`PLAN_DRAFT_CHANGED_MESSAGE`].
pub fn accept_plan_version(
    db: &Db,
    version: i64,
    expected_created_at: DateTime<Utc>,
    now: DateTime<Utc>,
) -> Result<PlanVersionRow, AppError> {
    let mut conn = db.conn()?;
    let tx = conn.transaction()?;
    let row: Option<(String, String)> = tx
        .query_row(
            "SELECT status, created_at FROM plan_versions WHERE version = ?1",
            [version],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((_, created_at)) = row.filter(|(s, _)| s == PlanStatus::Draft.as_str()) else {
        return Err(AppError::blocked(
            "Only the current draft plan can be accepted. Reload the plan and try again.",
        ));
    };
    if parse_ts(&created_at)? != expected_created_at {
        return Err(AppError::blocked(PLAN_DRAFT_CHANGED_MESSAGE));
    }
    tx.execute(
        "UPDATE plan_versions SET status = 'superseded' WHERE status = 'accepted'",
        [],
    )?;
    tx.execute(
        "UPDATE plan_versions SET status = 'accepted', accepted_at = ?2 WHERE version = ?1",
        params![version, ts(now)],
    )?;
    let accepted = query_plan_versions(&tx, "WHERE version = ?1", [version])?.pop();
    tx.commit()?;
    accepted.ok_or_else(|| AppError::bug(format_args!("plan version {version} vanished on accept")))
}

/// One plan version by number.
pub fn get_plan_version(db: &Db, version: i64) -> Result<Option<PlanVersionRow>, AppError> {
    let conn = db.conn()?;
    Ok(query_plan_versions(&conn, "WHERE version = ?1", [version])?.pop())
}

/// The accepted plan and the draft, each if present (`plan_get`).
pub fn get_current_plans(db: &Db) -> Result<CurrentPlans, AppError> {
    let conn = db.conn()?;
    let rows = query_plan_versions(&conn, "WHERE status IN ('accepted','draft')", [])?;
    let mut current = CurrentPlans::default();
    // Newest first, so the first row of each status wins.
    for row in rows {
        match row.status {
            PlanStatus::Accepted if current.accepted.is_none() => current.accepted = Some(row),
            PlanStatus::Draft if current.draft.is_none() => current.draft = Some(row),
            _ => {}
        }
    }
    Ok(current)
}

/// Every plan version, newest first (`plan_list_versions`).
pub fn list_plan_versions(db: &Db) -> Result<Vec<PlanVersionRow>, AppError> {
    let conn = db.conn()?;
    query_plan_versions(&conn, "", [])
}

// ---------------------------------------------------------------------------------------
// Daily closes (migration 0003)
// ---------------------------------------------------------------------------------------

const DATE_FORMAT: &str = "%Y-%m-%d";

fn date_text(d: NaiveDate) -> String {
    d.format(DATE_FORMAT).to_string()
}

/// Writes closes in one transaction (all or none). The official close is authoritative
/// (user decision 2026-12-10): a `previous_close` row replaces an existing row for the
/// same instrument and date, including a `last_trade` one (so an after-hours print
/// recorded after 16:15 is corrected by the next day's official close). A `last_trade`
/// row never replaces an existing row. Returns how many rows were inserted or replaced.
pub fn upsert_daily_closes(db: &Db, rows: &[DailyClose]) -> Result<usize, AppError> {
    let mut conn = db.conn()?;
    let tx = conn.transaction()?;
    let mut changed = 0;
    {
        let mut stmt = tx.prepare(
            "INSERT INTO daily_closes (instrument_id, date, close, source, recorded_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(instrument_id, date) DO UPDATE SET close = excluded.close,
                 source = excluded.source, recorded_at = excluded.recorded_at
              WHERE excluded.source = 'previous_close'",
        )?;
        for row in rows {
            changed += stmt.execute(params![
                row.instrument_id,
                date_text(row.date),
                row.close.to_string(),
                row.source.as_str(),
                ts(row.recorded_at),
            ])?;
        }
    }
    tx.commit()?;
    Ok(changed)
}

type RawDailyClose = (String, String, String, String, String);

/// Closes for one instrument with `from <= date <= to`, oldest first.
pub fn get_daily_closes(
    db: &Db,
    instrument_id: &str,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Vec<DailyClose>, AppError> {
    let conn = db.conn()?;
    let mut stmt = conn.prepare(
        "SELECT instrument_id, date, close, source, recorded_at FROM daily_closes
          WHERE instrument_id = ?1 AND date >= ?2 AND date <= ?3
          ORDER BY date",
    )?;
    let raw = stmt
        .query_map(
            params![instrument_id, date_text(from), date_text(to)],
            |r| -> rusqlite::Result<RawDailyClose> {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    raw.into_iter()
        .map(|(instrument_id, date, close, source, recorded_at)| {
            Ok(DailyClose {
                date: NaiveDate::parse_from_str(&date, DATE_FORMAT).map_err(|e| {
                    AppError::bug(format_args!("bad date in local database: {date} ({e})"))
                })?,
                close: Decimal::from_str(&close).map_err(|e| {
                    AppError::bug(format_args!("bad close in local database: {close} ({e})"))
                })?,
                source: CloseSource::parse(&source)?,
                recorded_at: parse_ts(&recorded_at)?,
                instrument_id,
            })
        })
        .collect()
}

/// Deletes closes dated more than [`DAILY_CLOSE_RETENTION_DAYS`] days before `today` (a
/// New York date). Returns how many rows were removed.
pub fn prune_daily_closes(db: &Db, today: NaiveDate) -> Result<usize, AppError> {
    let cutoff = today - chrono::Duration::days(DAILY_CLOSE_RETENTION_DAYS);
    Ok(db.conn()?.execute(
        "DELETE FROM daily_closes WHERE date < ?1",
        [date_text(cutoff)],
    )?)
}

// ---------------------------------------------------------------------------------------
// Key/value and pruning
// ---------------------------------------------------------------------------------------

/// True if `audit_log` has any row (the mode service's "existing install" signal, L4).
pub fn has_audit_rows(db: &Db) -> Result<bool, AppError> {
    Ok(db
        .conn()?
        .query_row("SELECT EXISTS (SELECT 1 FROM audit_log)", [], |r| r.get(0))?)
}

pub fn kv_get(db: &Db, key: &str) -> Result<Option<String>, AppError> {
    Ok(db
        .conn()?
        .query_row("SELECT value FROM kv WHERE key = ?1", [key], |r| r.get(0))
        .optional()?)
}

pub fn kv_set(db: &Db, key: &str, value: &str) -> Result<(), AppError> {
    db.conn()?.execute(
        "INSERT INTO kv (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

/// Retention (DB_SCHEMA.md): finished unknown orders (`found`, `dismissed`,
/// `resubmitted`) after 30 days, instructions after a year. Rows still in play
/// (`pending_send`, `checking`, `not_found`) and the audit log are kept forever. Daily
/// closes after 400 days (the UTC date is close enough to the New York one at that
/// range). Cached coach answers once expired, coach usage after 24 months. Called once at startup (`lib.rs`, on a blocking thread).
pub fn prune(db: &Db, now: DateTime<Utc>) -> Result<(), AppError> {
    let removed_closes = prune_daily_closes(db, now.date_naive())?;
    if removed_closes > 0 {
        tracing::info!(removed_closes, "pruned local daily closes");
    }
    let conn = db.conn()?;
    let unknown_cutoff = ts(now - chrono::Duration::days(UNKNOWN_ORDER_RETENTION_DAYS));
    let removed_orders = conn.execute(
        "DELETE FROM unknown_orders
          WHERE state IN ('found','dismissed','resubmitted') AND updated_at < ?1",
        [unknown_cutoff],
    )?;
    let instruction_cutoff = ts(now - chrono::Duration::days(INSTRUCTION_RETENTION_DAYS));
    let removed_instructions = conn.execute(
        "DELETE FROM option_instructions WHERE created_at < ?1",
        [instruction_cutoff],
    )?;
    let removed_answers =
        conn.execute("DELETE FROM coach_cache WHERE expires_at < ?1", [ts(now)])?;
    let removed_usage = match now.checked_sub_months(Months::new(COACH_USAGE_RETENTION_MONTHS)) {
        Some(cutoff) => conn.execute(
            "DELETE FROM coach_usage WHERE month < ?1",
            [cutoff.format("%Y-%m").to_string()],
        )?,
        None => 0,
    };
    if removed_orders + removed_instructions + removed_answers + removed_usage > 0 {
        tracing::info!(
            removed_orders,
            removed_instructions,
            removed_answers,
            removed_usage,
            "pruned local database"
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Journal (0005_journal.sql, N3-04). The typed view is `guided::journal`.
// ---------------------------------------------------------------------------------------

text_enum!(JournalMoney {
    Practice => "practice",
    Real => "real",
});

text_enum!(JournalKind {
    Trade => "trade",
    Note => "note",
});

text_enum!(
    /// `journal_entries.outcome`. A trade entry starts `Submitted` (written after the
    /// native dialog, before the request) and then follows the submit result and
    /// reconciliation.
    JournalOutcome {
        Submitted => "submitted",
        NotSent => "not_sent",
        Cancelled => "cancelled",
        Filled => "filled",
        Unknown => "unknown",
    }
);

/// One `journal_entries` row. `facts_json` is the `PretradeFact[]` JSON as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalRow {
    pub id: String,
    pub money: JournalMoney,
    pub kind: JournalKind,
    pub account_id: Option<i64>,
    pub instrument_id: Option<String>,
    pub symbol: Option<String>,
    /// `BUY` / `SELL`.
    pub side: Option<String>,
    pub reason: Option<String>,
    pub reason_note: Option<String>,
    pub note: Option<String>,
    pub facts_json: String,
    pub coach_summary: Option<String>,
    pub price_at_time: Option<String>,
    pub quantity: Option<String>,
    pub estimated_amount: Option<String>,
    pub plan_version: Option<i64>,
    pub client_order_ids: Vec<String>,
    /// ClearStreet order ids of accepted (or found) real orders: how fills are matched.
    pub broker_order_ids: Vec<String>,
    pub outcome: Option<JournalOutcome>,
    pub outcome_note: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// The coach's reading of `reason_note` (0007_reason_tag.sql).
    pub reason_tag: Option<String>,
}

/// `journal_list` filter. `before_id` is the keyset cursor (ids are uuid v7, so they sort
/// by creation time).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JournalQuery {
    pub money: Option<JournalMoney>,
    pub instrument_id: Option<String>,
    pub from: Option<DateTime<Utc>>,
    /// Exclusive.
    pub to: Option<DateTime<Utc>>,
    pub before_id: Option<String>,
    /// `Some(a)`: only entries of account `a` or of no account (a free note, a practice
    /// trade). `Some(None)`: only entries of no account.
    pub account: Option<Option<i64>>,
    pub limit: u32,
}

const JOURNAL_COLUMNS: &str = "id, money, kind, account_id, instrument_id, symbol, side, \
     reason, reason_note, note, facts_json, coach_summary, price_at_time, quantity, \
     estimated_amount, plan_version, client_order_ids, broker_order_ids, outcome, \
     outcome_note, created_at, updated_at, reason_tag";

fn json_ids(ids: &[String]) -> String {
    serde_json::to_string(ids).unwrap_or_else(|_| "[]".to_string())
}

fn parse_json_ids(s: &str) -> Result<Vec<String>, AppError> {
    serde_json::from_str(s)
        .map_err(|e| AppError::bug(format_args!("bad order ids in local journal: {s} ({e})")))
}

/// The raw columns of one row, in [`JOURNAL_COLUMNS`] order.
struct RawJournal {
    text: [Option<String>; 21],
    account_id: Option<i64>,
    plan_version: Option<i64>,
}

fn raw_journal(r: &Row<'_>) -> rusqlite::Result<RawJournal> {
    let mut text: [Option<String>; 21] = Default::default();
    let mut slot = 0;
    let mut account_id = None;
    let mut plan_version = None;
    for i in 0..23 {
        match i {
            3 => account_id = r.get(i)?,
            15 => plan_version = r.get(i)?,
            _ => {
                text[slot] = r.get(i)?;
                slot += 1;
            }
        }
    }
    Ok(RawJournal {
        text,
        account_id,
        plan_version,
    })
}

fn journal_from(raw: RawJournal) -> Result<JournalRow, AppError> {
    let [
        id,
        money,
        kind,
        instrument_id,
        symbol,
        side,
        reason,
        reason_note,
        note,
        facts_json,
        coach_summary,
        price_at_time,
        quantity,
        estimated_amount,
        client_order_ids,
        broker_order_ids,
        outcome,
        outcome_note,
        created_at,
        updated_at,
        reason_tag,
    ] = raw.text;
    let need = |v: Option<String>, what: &str| {
        v.ok_or_else(|| AppError::bug(format_args!("journal row without {what}")))
    };
    Ok(JournalRow {
        id: need(id, "id")?,
        money: JournalMoney::parse(&need(money, "money")?)?,
        kind: JournalKind::parse(&need(kind, "kind")?)?,
        account_id: raw.account_id,
        instrument_id,
        symbol,
        side,
        reason,
        reason_note,
        note,
        facts_json: facts_json.unwrap_or_else(|| "[]".to_string()),
        coach_summary,
        price_at_time,
        quantity,
        estimated_amount,
        plan_version: raw.plan_version,
        client_order_ids: parse_json_ids(client_order_ids.as_deref().unwrap_or("[]"))?,
        broker_order_ids: parse_json_ids(broker_order_ids.as_deref().unwrap_or("[]"))?,
        outcome: outcome.as_deref().map(JournalOutcome::parse).transpose()?,
        outcome_note,
        created_at: parse_ts(&need(created_at, "created_at")?)?,
        updated_at: parse_ts(&need(updated_at, "updated_at")?)?,
        reason_tag,
    })
}

fn journal_select(
    conn: &Connection,
    where_sql: &str,
    args: &[&dyn rusqlite::ToSql],
) -> Result<Vec<JournalRow>, AppError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {JOURNAL_COLUMNS} FROM journal_entries {where_sql}"
    ))?;
    let rows = stmt
        .query_map(args, raw_journal)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter().map(journal_from).collect()
}

// ---------------------------------------------------------------------------------------
// coach_cache
// ---------------------------------------------------------------------------------------

/// The cached answer for `cache_key`, unless it has expired at `now`. A row that no longer
/// parses (an older app wrote it) counts as a miss.
pub fn get_coach_answer(
    db: &Db,
    cache_key: &str,
    now: DateTime<Utc>,
) -> Result<Option<CacheRow>, AppError> {
    let row: Option<[String; 8]> = db
        .conn()?
        .query_row(
            "SELECT route, prompt_version, model, input_hash, as_of_date, answer_json,
                    created_at, expires_at
               FROM coach_cache WHERE cache_key = ?1 AND expires_at > ?2",
            [cache_key, &ts(now)],
            |r| {
                Ok([
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                ])
            },
        )
        .optional()?;
    let Some(
        [
            route,
            prompt_version,
            model,
            input_hash,
            day,
            answer,
            created,
            expires,
        ],
    ) = row
    else {
        return Ok(None);
    };
    let parsed = (
        CoachRoute::parse(&route),
        CoachModel::from_id(&model),
        day.parse::<NaiveDate>().ok(),
        serde_json::from_str(&answer).ok(),
    );
    let (Some(route), Some(model), Some(as_of_date), Some(answer)) = parsed else {
        tracing::warn!("a cached coach answer couldn't be read");
        return Ok(None);
    };
    Ok(Some(CacheRow {
        cache_key: cache_key.to_owned(),
        route,
        prompt_version,
        model,
        input_hash,
        as_of_date,
        answer,
        created_at: parse_ts(&created)?,
        expires_at: parse_ts(&expires)?,
    }))
}

/// Adds the answer, replacing the one with the same key together with its feedback.
pub fn put_coach_answer(db: &Db, row: &CacheRow) -> Result<(), AppError> {
    db.conn()?.execute(
        "INSERT OR REPLACE INTO coach_cache (cache_key, route, prompt_version, model,
           input_hash, as_of_date, answer_json, created_at, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            row.cache_key,
            row.route.as_str(),
            row.prompt_version,
            row.model.id(),
            row.input_hash,
            row.as_of_date.to_string(),
            serde_json::to_string(&row.answer)?,
            ts(row.created_at),
            ts(row.expires_at),
        ],
    )?;
    Ok(())
}

/// The user's rating of one answer (IPC.md `coach_feedback`).
pub struct CoachFeedback<'a> {
    pub answer_id: &'a str,
    /// `up` or `down`.
    pub rating: &'a str,
    pub comment: Option<&'a str>,
}

/// Rates the stored answer with this id, replacing an earlier rating. `false`: there is no
/// such row.
pub fn rate_coach_answer(db: &Db, f: &CoachFeedback<'_>) -> Result<bool, AppError> {
    // CASE: json_extract would fail the whole statement on a row that isn't JSON.
    let changed = db.conn()?.execute(
        "UPDATE coach_cache SET feedback = ?2, feedback_note = ?3
          WHERE CASE WHEN json_valid(answer_json)
                     THEN json_extract(answer_json, '$.answerId') END = ?1",
        params![f.answer_id, f.rating, f.comment],
    )?;
    Ok(changed > 0)
}

/// Keeps the rating of an `ask` answer, which isn't stored itself: a row with its id and no
/// text. No request ever has this `cache_key`, so it is never served as an answer.
pub fn put_ask_feedback(
    db: &Db,
    f: &CoachFeedback<'_>,
    model: CoachModel,
    today: NaiveDate,
    now: DateTime<Utc>,
    keep: chrono::Duration,
) -> Result<(), AppError> {
    db.conn()?.execute(
        "INSERT OR REPLACE INTO coach_cache (cache_key, route, prompt_version, model,
           input_hash, as_of_date, answer_json, feedback, feedback_note, created_at, expires_at)
         VALUES (?1, ?2, ?3, ?4, '', ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            format!("feedback:{}", f.answer_id),
            CoachRoute::Ask.as_str(),
            PROMPT_VERSION,
            model.id(),
            today.to_string(),
            serde_json::json!({ "answerId": f.answer_id }).to_string(),
            f.rating,
            f.comment,
            ts(now),
            ts(now + keep),
        ],
    )?;
    Ok(())
}

/// Every ClearStreet account number in the local tables. (The paper tables have ids of their
/// own.)
pub fn known_account_ids(db: &Db) -> Result<Vec<i64>, AppError> {
    let conn = db.conn()?;
    let mut stmt = conn.prepare(
        "SELECT account_id FROM journal_entries WHERE account_id IS NOT NULL
         UNION SELECT account_id FROM audit_log WHERE account_id IS NOT NULL
         UNION SELECT account_id FROM unknown_orders WHERE account_id IS NOT NULL
         UNION SELECT account_id FROM option_instructions WHERE account_id IS NOT NULL",
    )?;
    let ids = stmt.query_map([], |r| r.get(0))?;
    Ok(ids.collect::<rusqlite::Result<_>>()?)
}

/// Inserts one journal entry (trade or note).
pub fn insert_journal_entry(db: &Db, row: &JournalRow) -> Result<(), AppError> {
    insert_journal_entries(db, std::slice::from_ref(row))
}

/// All of `rows` or, when one fails, none.
pub fn insert_journal_entries(db: &Db, rows: &[JournalRow]) -> Result<(), AppError> {
    db.with_transaction(|tx| rows.iter().try_for_each(|row| insert_journal_row(tx, row)))
}

fn insert_journal_row(conn: &Connection, row: &JournalRow) -> Result<(), AppError> {
    conn.execute(
        &format!(
            "INSERT INTO journal_entries ({JOURNAL_COLUMNS})
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                     ?17, ?18, ?19, ?20, ?21, ?22, ?23)"
        ),
        params![
            row.id,
            row.money.as_str(),
            row.kind.as_str(),
            row.account_id,
            row.instrument_id,
            row.symbol,
            row.side,
            row.reason,
            row.reason_note,
            row.note,
            row.facts_json,
            row.coach_summary,
            row.price_at_time,
            row.quantity,
            row.estimated_amount,
            row.plan_version,
            json_ids(&row.client_order_ids),
            json_ids(&row.broker_order_ids),
            row.outcome.map(JournalOutcome::as_str),
            row.outcome_note,
            ts(row.created_at),
            ts(row.updated_at),
            row.reason_tag,
        ],
    )?;
    Ok(())
}

pub fn get_journal_entry(db: &Db, id: &str) -> Result<Option<JournalRow>, AppError> {
    let conn = db.conn()?;
    Ok(journal_select(&conn, "WHERE id = ?1", &[&id])?
        .into_iter()
        .next())
}

/// Newest first (by id, uuid v7), at most `q.limit` rows.
pub fn list_journal_entries(db: &Db, q: &JournalQuery) -> Result<Vec<JournalRow>, AppError> {
    let conn = db.conn()?;
    let from = q.from.map(ts);
    let to = q.to.map(ts);
    let money = q.money.map(JournalMoney::as_str);
    journal_select(
        &conn,
        "WHERE (?1 IS NULL OR money = ?1)
           AND (?2 IS NULL OR instrument_id = ?2)
           AND (?3 IS NULL OR created_at >= ?3)
           AND (?4 IS NULL OR created_at < ?4)
           AND (?5 IS NULL OR id < ?5)
           AND (NOT ?7 OR account_id IS NULL OR account_id = ?8)
         ORDER BY id DESC LIMIT ?6",
        &[
            &money,
            &q.instrument_id,
            &from,
            &to,
            &q.before_id,
            &i64::from(q.limit),
            &q.account.is_some(),
            &q.account.flatten(),
        ],
    )
}

/// `journal_update`: changes **only** `note` and/or `outcome_note` (`None` = leave as is,
/// `Some(None)` = clear). Reason, facts, prices, links and the outcome are never touched
/// here. Returns false when there is no such entry.
pub fn update_journal_text(
    db: &Db,
    id: &str,
    note: Option<Option<&str>>,
    outcome_note: Option<Option<&str>>,
    now: DateTime<Utc>,
) -> Result<bool, AppError> {
    let changed = db.conn()?.execute(
        "UPDATE journal_entries
            SET note = CASE WHEN ?2 THEN ?3 ELSE note END,
                outcome_note = CASE WHEN ?4 THEN ?5 ELSE outcome_note END,
                updated_at = ?6
          WHERE id = ?1",
        params![
            id,
            note.is_some(),
            note.flatten(),
            outcome_note.is_some(),
            outcome_note.flatten(),
            ts(now),
        ],
    )?;
    Ok(changed == 1)
}

/// The trade entries that hold one of these client order ids.
pub fn journal_trades_of_orders(
    db: &Db,
    client_order_ids: &[String],
) -> Result<Vec<JournalRow>, AppError> {
    let conn = db.conn()?;
    journal_select(
        &conn,
        "WHERE kind = 'trade'
           AND EXISTS (SELECT 1 FROM json_each(journal_entries.client_order_ids) j
                         JOIN json_each(?1) wanted ON wanted.value = j.value)",
        &[&json_ids(client_order_ids)],
    )
}

/// Fills in the empty `reason_tag` of one trade entry with the reason "other", and only if it
/// belongs to this money and account. Returns whether it changed.
pub fn set_journal_reason_tag(
    db: &Db,
    id: &str,
    money: JournalMoney,
    account_id: Option<i64>,
    tag: &str,
    now: DateTime<Utc>,
) -> Result<bool, AppError> {
    let changed = db.conn()?.execute(
        "UPDATE journal_entries SET reason_tag = ?4, updated_at = ?5
          WHERE id = ?1 AND money = ?2 AND account_id IS ?3
            AND kind = 'trade' AND reason = 'other' AND reason_tag IS NULL",
        params![id, money.as_str(), account_id, tag, ts(now)],
    )?;
    Ok(changed == 1)
}

/// Sets a trade entry's outcome when it currently is one of `from` (so a late automatic
/// result never overrides a final one), adding `broker_ids` to its broker order ids.
/// Returns whether it changed.
pub fn set_journal_outcome(
    db: &Db,
    id: &str,
    from: &[JournalOutcome],
    to: JournalOutcome,
    broker_ids: &[String],
    now: DateTime<Utc>,
) -> Result<bool, AppError> {
    let conn = db.conn()?;
    set_journal_outcome_on(&conn, id, from, to, broker_ids, now)
}

fn set_journal_outcome_on(
    conn: &Connection,
    id: &str,
    from: &[JournalOutcome],
    to: JournalOutcome,
    broker_ids: &[String],
    now: DateTime<Utc>,
) -> Result<bool, AppError> {
    let Some(row) = journal_select(conn, "WHERE id = ?1 AND kind = 'trade'", &[&id])?
        .into_iter()
        .next()
    else {
        return Ok(false);
    };
    let Some(current) = row.outcome.filter(|o| from.contains(o)) else {
        return Ok(false);
    };
    let mut brokers = row.broker_order_ids;
    for b in broker_ids {
        if !brokers.contains(b) {
            brokers.push(b.clone());
        }
    }
    let changed = conn.execute(
        "UPDATE journal_entries SET outcome = ?2, broker_order_ids = ?3, updated_at = ?4
          WHERE id = ?1 AND outcome = ?5",
        params![
            id,
            to.as_str(),
            json_ids(&brokers),
            ts(now),
            current.as_str()
        ],
    )?;
    Ok(changed == 1)
}

/// Trade entries of `money` whose outcome is one of `outcomes` (and of `account_id` when
/// given): the ones still waiting for a result.
///
/// Bounded (each `order-update` and practice sync rescans it): only entries created at
/// or after `since`, newest first, at most `max`.
pub fn journal_trades_waiting(
    db: &Db,
    money: JournalMoney,
    outcomes: &[JournalOutcome],
    account_id: Option<i64>,
    since: DateTime<Utc>,
    max: u32,
) -> Result<Vec<JournalRow>, AppError> {
    let conn = db.conn()?;
    let rows = journal_select(
        &conn,
        "WHERE kind = 'trade' AND money = ?1 AND (?2 IS NULL OR account_id = ?2)
           AND outcome IN ('submitted','unknown') AND created_at >= ?3
         ORDER BY id DESC LIMIT ?4",
        &[&money.as_str(), &account_id, &ts(since), &max],
    )?;
    Ok(rows
        .into_iter()
        .filter(|r| r.outcome.is_some_and(|o| outcomes.contains(&o)))
        .collect())
}

/// Real trade entries linked to `client_order_id` (JSON array membership).
fn journal_ids_for_client_order(
    conn: &Connection,
    client_order_id: &str,
) -> Result<Vec<String>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT id FROM journal_entries
          WHERE kind = 'trade' AND money = 'real'
            AND EXISTS (SELECT 1 FROM json_each(journal_entries.client_order_ids) j
                         WHERE j.value = ?1)",
    )?;
    let ids = stmt
        .query_map([client_order_id], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(ids)
}

/// Reconciliation found `client_order_id` at ClearStreet: a linked journal entry whose
/// outcome was `unknown` (or still `submitted` after an interrupted send) is `submitted`
/// and learns the broker order id (so its fills are seen).
fn journal_order_found(
    conn: &Connection,
    client_order_id: &str,
    broker_order_id: Option<&str>,
) -> Result<(), AppError> {
    let brokers: Vec<String> = broker_order_id.map(str::to_owned).into_iter().collect();
    for id in journal_ids_for_client_order(conn, client_order_id)? {
        set_journal_outcome_on(
            conn,
            &id,
            &[JournalOutcome::Unknown, JournalOutcome::Submitted],
            JournalOutcome::Submitted,
            &brokers,
            Utc::now(),
        )?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Lessons and the graduation checklist (0008_lessons.sql, N6)
// ---------------------------------------------------------------------------------------

/// Ids of the lessons marked done (any id, shipped or not).
pub fn lessons_done(db: &Db) -> Result<Vec<String>, AppError> {
    let conn = db.conn()?;
    let mut stmt = conn.prepare("SELECT lesson_id FROM lesson_progress WHERE done = 1")?;
    let ids = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(ids)
}

/// Records a quiz attempt: `quiz_json` becomes these answers. A lesson once done stays done
/// (a later wrong attempt doesn't undo it), and `completed_at` keeps the first time.
pub fn save_lesson_attempt(
    db: &Db,
    lesson_id: &str,
    passed: bool,
    quiz_json: &str,
    now: DateTime<Utc>,
) -> Result<(), AppError> {
    let conn = db.conn()?;
    conn.execute(
        "INSERT INTO lesson_progress (lesson_id, done, quiz_json, completed_at, updated_at)
         VALUES (?1, ?2, ?3, CASE WHEN ?2 = 1 THEN ?4 END, ?4)
         ON CONFLICT(lesson_id) DO UPDATE SET
           done = MAX(done, excluded.done),
           quiz_json = excluded.quiz_json,
           completed_at = COALESCE(completed_at, excluded.completed_at),
           updated_at = excluded.updated_at",
        params![lesson_id, passed, quiz_json, ts(now)],
    )?;
    Ok(())
}

/// A lesson's stored answers (tests).
#[cfg(test)]
pub fn lesson_quiz_json(db: &Db, lesson_id: &str) -> Option<String> {
    db.conn()
        .expect("conn")
        .query_row(
            "SELECT quiz_json FROM lesson_progress WHERE lesson_id = ?1",
            [lesson_id],
            |r| r.get(0),
        )
        .optional()
        .expect("query")
        .flatten()
}

/// What the graduation checklist reads from the plan, practice and journal tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraduationFacts {
    /// A plan is accepted now.
    pub plan_accepted: bool,
    /// Filled practice orders: the ledger's while it has them, plus one for each practice
    /// journal entry recorded as filled whose orders the ledger no longer has (journal entries
    /// survive a practice reset; an entry is filled when any of its orders filled, so only
    /// one is known). Each order counts once.
    pub practice_fills: u32,
    /// A practice trade with the reason `rebalancing` that filled.
    pub practice_rebalance: bool,
}

/// Every order id of a practice journal trade, with whether the ledger has it (and filled
/// it). A row whose `client_order_ids` isn't a JSON array is skipped, not an error.
const PRACTICE_ORDER_IDS: &str = "
    WITH ids AS (
      SELECT e.id AS entry, e.reason, e.outcome, j.value AS order_id,
             EXISTS (SELECT 1 FROM paper_orders o WHERE o.id = j.value) AS in_ledger,
             EXISTS (SELECT 1 FROM paper_orders o
                      WHERE o.id = j.value AND o.status = 'filled') AS filled_in_ledger
        FROM journal_entries e,
             json_each(CASE WHEN json_valid(e.client_order_ids)
                            THEN CASE WHEN json_type(e.client_order_ids) = 'array'
                                      THEN e.client_order_ids END END) j
       WHERE e.money = 'practice' AND e.kind = 'trade' AND j.type = 'text')";

pub fn graduation_facts(db: &Db) -> Result<GraduationFacts, AppError> {
    let conn = db.conn()?;
    let plan_accepted: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM plan_versions WHERE status = 'accepted')",
        [],
        |r| r.get(0),
    )?;
    let practice_fills: u32 = conn.query_row(
        &format!(
            "{PRACTICE_ORDER_IDS}
             SELECT (SELECT COUNT(*) FROM paper_orders WHERE status = 'filled')
                  + (SELECT COUNT(DISTINCT first) FROM (
                       SELECT MIN(order_id) AS first FROM ids
                        WHERE outcome = 'filled' AND NOT in_ledger
                          AND entry NOT IN (SELECT entry FROM ids WHERE filled_in_ledger)
                        GROUP BY entry))"
        ),
        [],
        |r| r.get(0),
    )?;
    let practice_rebalance: bool = conn.query_row(
        &format!(
            "{PRACTICE_ORDER_IDS}
             SELECT EXISTS (
               SELECT 1 FROM ids
                WHERE reason = 'rebalancing'
                  AND (filled_in_ledger OR (outcome = 'filled' AND NOT in_ledger)))"
        ),
        [],
        |r| r.get(0),
    )?;
    Ok(GraduationFacts {
        plan_accepted,
        practice_fills,
        practice_rebalance,
    })
}

/// `(action, outcome)` of every audit row, oldest first (tests).
#[cfg(test)]
pub fn audit_rows(db: &Db) -> Vec<(String, Option<String>)> {
    let conn = db.conn().expect("conn");
    let mut stmt = conn
        .prepare("SELECT action, outcome FROM audit_log ORDER BY id")
        .expect("prepare");
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .expect("query")
        .map(|r| r.expect("row"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn t(day: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, day, 14, 0, 0)
            .single()
            .expect("valid date")
    }

    fn unknown(id: &str, state: UnknownState, at: DateTime<Utc>) -> UnknownOrder {
        UnknownOrder {
            client_order_id: id.into(),
            account_id: 19816,
            draft_json: "{}".into(),
            request_json: r#"{"id":"ip-1"}"#.into(),
            summary: "SELL 10 SPY LMT 575.00 GTC · CLOSE".into(),
            state,
            attempts: 0,
            broker_order_id: None,
            last_error: None,
            created_at: at,
            updated_at: at,
        }
    }

    fn instruction(id: &str, at: DateTime<Utc>) -> OptionInstructionRow {
        OptionInstructionRow {
            client_instruction_id: id.into(),
            account_id: 19816,
            instrument_id: "d4d5".into(),
            osi_symbol: "TSLA  250117C00190000".into(),
            instruction_type: "EXERCISE".into(),
            quantity: "2".into(),
            status: "SENT".into(),
            broker_instruction_id: None,
            rejection_reason: None,
            rejection_description: None,
            request_id: Some("rid".into()),
            created_at: at,
            updated_at: at,
        }
    }

    fn alert(id: &str, repeat: AlertRepeat) -> AlertRule {
        AlertRule {
            id: id.into(),
            instrument_id: Some("d4d5".into()),
            symbol: Some("AAPL".into()),
            kind: AlertKind::PriceAbove,
            value: "215.00".into(),
            repeat,
            enabled: true,
            last_fired_at: None,
            last_value: None,
            created_at: t(1),
            updated_at: t(1),
        }
    }

    const LATEST: i32 = 8;

    fn user_version(db: &Db) -> i32 {
        db.conn()
            .expect("conn")
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .expect("pragma")
    }

    #[test]
    fn migrations_set_user_version_and_rerun_is_a_no_op() {
        let db = Db::open_in_memory().expect("open");
        assert_eq!(user_version(&db), LATEST);
        migrate(&mut db.conn().expect("conn")).expect("second migrate");
        assert_eq!(user_version(&db), LATEST);
        kv_set(&db, "k", "v").expect("tables still usable");
    }

    fn entry(action: AuditAction, at: DateTime<Utc>) -> AuditEntry {
        AuditEntry {
            at,
            account_id: Some(19816),
            action,
            token: None,
            client_ids: vec!["ip-1".into()],
            summary: Some("line".into()),
        }
    }

    #[test]
    fn migration_3_keeps_audit_rows_and_ids_and_allows_new_actions() {
        let conn = Connection::open_in_memory().expect("open");
        configure(&conn).expect("configure");
        conn.execute_batch(MIGRATIONS[0].1).expect("v1");
        conn.execute_batch(MIGRATIONS[1].1).expect("v2");
        conn.pragma_update(None, "user_version", 2).expect("v2");
        let db = Db(Mutex::new(conn));

        // Rows under version 2, with a gap in the ids (an id the sequence already used).
        let a = audit(&db, &entry(AuditAction::Preview, t(1))).expect("a");
        audit_outcome(&db, a, "ok", Some("rid-a"), Some(r#"{"x":1}"#)).expect("outcome");
        let b = audit(&db, &entry(AuditAction::SubmitStarted, t(2))).expect("b");
        let c = audit(&db, &entry(AuditAction::LiveOff, t(3))).expect("c");
        db.execute_batch_for_test(&format!("DELETE FROM audit_log WHERE id = {c}"))
            .expect("simulate a used id");
        let d = audit(&db, &entry(AuditAction::KeyForgotten, t(4))).expect("d");
        // The highest id ever used is gone from the table but stays in the sequence.
        let e = audit(&db, &entry(AuditAction::Reconcile, t(4))).expect("e");
        db.execute_batch_for_test(&format!("DELETE FROM audit_log WHERE id = {e}"))
            .expect("simulate a used high id");
        assert!(
            audit(&db, &entry(AuditAction::ModeChange, t(4))).is_err(),
            "v2 doesn't know mode_change"
        );
        insert_unknown_order(&db, &unknown("ip-old", UnknownState::Checking, t(1)))
            .expect("other tables untouched");

        migrate(&mut db.conn().expect("conn")).expect("to latest");
        assert_eq!(user_version(&db), LATEST);

        type AuditRow = (i64, String, Option<String>, Option<String>, Option<String>);
        let rows: Vec<AuditRow> = {
            let conn = db.conn().expect("conn");
            let mut stmt = conn
                .prepare(
                    "SELECT id, action, outcome, request_id, detail_json FROM audit_log ORDER BY id",
                )
                .expect("prepare");
            stmt.query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })
            .expect("query")
            .map(|r| r.expect("row"))
            .collect()
        };
        assert_eq!(
            rows,
            vec![
                (
                    a,
                    "preview".into(),
                    Some("ok".into()),
                    Some("rid-a".into()),
                    Some(r#"{"x":1}"#.into())
                ),
                (b, "submit_started".into(), None, None, None),
                (d, "key_forgotten".into(), None, None, None),
            ]
        );
        // The outcome of a copied row can still be filled once.
        audit_outcome(&db, b, "ok", None, None).expect("fill copied row");

        for action in [
            AuditAction::ModeChange,
            AuditAction::GuidedAck,
            AuditAction::CoachKeySet,
            AuditAction::CoachKeyForgotten,
            AuditAction::PaperReset,
        ] {
            let id = audit(&db, &entry(action, t(5))).expect("new action allowed");
            assert!(id > e, "ids are never reused");
        }
        let bogus = db.execute_batch_for_test(
            "INSERT INTO audit_log (at, action) VALUES ('2026-11-01T00:00:00.000Z', 'nonsense')",
        );
        assert!(bogus.is_err(), "the CHECK is still there");
        let index: i64 = db
            .conn()
            .expect("conn")
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'idx_audit_at'",
                [],
                |r| r.get(0),
            )
            .expect("index");
        assert_eq!(index, 1);
        assert!(get_unknown_order(&db, "ip-old").expect("get").is_some());
    }

    #[test]
    fn migration_3_empty_audit_log_starts_at_one() {
        let db = Db::open_in_memory().expect("open");
        assert_eq!(
            audit(&db, &entry(AuditAction::Preview, t(1))).expect("a"),
            1
        );
    }

    fn profile(score: u8, at: DateTime<Utc>) -> InvestorProfileRow {
        InvestorProfileRow {
            profile_json: format!(r#"{{"horizonYears":{score}}}"#),
            risk_score: score,
            updated_at: at,
        }
    }

    #[test]
    fn investor_profile_get_and_save_replaces_the_one_row() {
        let db = Db::open_in_memory().expect("open");
        assert_eq!(get_investor_profile(&db).expect("get"), None);
        save_investor_profile(&db, &profile(40, t(1))).expect("save");
        assert_eq!(
            get_investor_profile(&db).expect("get"),
            Some(profile(40, t(1)))
        );
        save_investor_profile(&db, &profile(100, t(2))).expect("replace");
        assert_eq!(
            get_investor_profile(&db).expect("get"),
            Some(profile(100, t(2)))
        );
        let count: i64 = db
            .conn()
            .expect("conn")
            .query_row("SELECT COUNT(*) FROM investor_profile", [], |r| r.get(0))
            .expect("count");
        assert_eq!(count, 1);
        assert!(save_investor_profile(&db, &profile(101, t(3))).is_err());
        assert_eq!(
            get_investor_profile(&db).expect("get"),
            Some(profile(100, t(2))),
            "a rejected save changes nothing"
        );
    }

    #[test]
    fn plan_drafts_replace_in_place_and_accept_supersedes() {
        let db = Db::open_in_memory().expect("open");
        assert_eq!(
            get_current_plans(&db).expect("get"),
            CurrentPlans::default()
        );
        assert!(list_plan_versions(&db).expect("list").is_empty());

        let v1 = save_plan_draft(&db, r#"{"title":"A"}"#, PlanSource::Template, t(1)).expect("d");
        assert_eq!(v1.version, 1);
        assert_eq!(v1.status, PlanStatus::Draft);
        assert_eq!(v1.accepted_at, None);
        // One draft at a time: saving again replaces it.
        let v1b = save_plan_draft(&db, r#"{"title":"A2"}"#, PlanSource::User, t(2)).expect("d");
        assert_eq!(v1b.version, 1);
        assert_eq!(v1b.plan_json, r#"{"title":"A2"}"#);
        assert_eq!(v1b.source, PlanSource::User);
        assert_eq!(v1b.created_at, t(2));
        assert_eq!(list_plan_versions(&db).expect("list").len(), 1);

        let acc1 = accept_plan_version(&db, 1, t(2), t(3)).expect("accept");
        assert_eq!(acc1.status, PlanStatus::Accepted);
        assert_eq!(acc1.accepted_at, Some(t(3)));
        // Accepting it again (no longer a draft) is refused.
        assert!(accept_plan_version(&db, 1, t(2), t(3)).is_err());
        assert!(accept_plan_version(&db, 99, t(2), t(3)).is_err());

        let v2 = save_plan_draft(&db, r#"{"title":"B"}"#, PlanSource::Coach, t(4)).expect("d");
        assert_eq!(v2.version, 2);
        let current = get_current_plans(&db).expect("get");
        assert_eq!(current.accepted.as_ref().map(|p| p.version), Some(1));
        assert_eq!(current.draft.as_ref().map(|p| p.version), Some(2));

        accept_plan_version(&db, 2, t(4), t(5)).expect("accept 2");
        let v1_now = get_plan_version(&db, 1).expect("get").expect("v1");
        assert_eq!(v1_now.status, PlanStatus::Superseded);
        assert_eq!(
            v1_now.accepted_at,
            Some(t(3)),
            "history keeps its accept time"
        );
        let current = get_current_plans(&db).expect("get");
        assert_eq!(current.accepted.map(|p| p.version), Some(2));
        assert_eq!(current.draft, None);

        let v3 = save_plan_draft(&db, r#"{"title":"C"}"#, PlanSource::User, t(6)).expect("d");
        assert_eq!(v3.version, 3);
        let list: Vec<(i64, PlanStatus)> = list_plan_versions(&db)
            .expect("list")
            .into_iter()
            .map(|p| (p.version, p.status))
            .collect();
        assert_eq!(
            list,
            vec![
                (3, PlanStatus::Draft),
                (2, PlanStatus::Accepted),
                (1, PlanStatus::Superseded),
            ]
        );
        assert_eq!(get_plan_version(&db, 42).expect("get"), None);
    }

    #[test]
    fn plan_accept_is_one_transaction() {
        let db = Db::open_in_memory().expect("open");
        save_plan_draft(&db, "{}", PlanSource::User, t(1)).expect("d1");
        accept_plan_version(&db, 1, t(1), t(2)).expect("a1");
        save_plan_draft(&db, "{}", PlanSource::User, t(3)).expect("d2");
        // Make the second UPDATE fail; the supersede before it must roll back.
        db.execute_batch_for_test(
            "CREATE TRIGGER fail_accept BEFORE UPDATE OF accepted_at ON plan_versions
               WHEN NEW.version = 2 BEGIN SELECT RAISE(ABORT, 'boom'); END;",
        )
        .expect("trigger");
        assert!(accept_plan_version(&db, 2, t(3), t(4)).is_err());
        let current = get_current_plans(&db).expect("get");
        assert_eq!(current.accepted.map(|p| p.version), Some(1));
        assert_eq!(current.draft.map(|p| p.version), Some(2));
    }

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).expect("valid date")
    }

    fn close(id: &str, date: NaiveDate, price: &str, source: CloseSource) -> DailyClose {
        DailyClose {
            instrument_id: id.into(),
            date,
            close: Decimal::from_str(price).expect("decimal"),
            source,
            recorded_at: t(20),
        }
    }

    #[test]
    fn daily_closes_previous_close_replaces_last_trade_never_the_reverse() {
        let db = Db::open_in_memory().expect("open");
        let n = upsert_daily_closes(
            &db,
            &[
                close(
                    "spy",
                    day(2026, 11, 18),
                    "580.10",
                    CloseSource::PreviousClose,
                ),
                close("spy", day(2026, 11, 19), "581.25", CloseSource::LastTrade),
                close("spy", day(2026, 11, 20), "582.00", CloseSource::LastTrade),
            ],
        )
        .expect("upsert");
        assert_eq!(n, 3);
        // The official close (previous_close) replaces an after-hours last_trade row and
        // an older previous_close row; a last_trade never replaces anything.
        let n = upsert_daily_closes(
            &db,
            &[
                close("spy", day(2026, 11, 18), "580.20", CloseSource::LastTrade),
                close(
                    "spy",
                    day(2026, 11, 19),
                    "581.00",
                    CloseSource::PreviousClose,
                ),
                close("spy", day(2026, 11, 19), "998", CloseSource::LastTrade),
                close("spy", day(2026, 11, 20), "999", CloseSource::LastTrade),
            ],
        )
        .expect("upsert");
        assert_eq!(n, 1);
        let n = upsert_daily_closes(
            &db,
            &[close(
                "spy",
                day(2026, 11, 18),
                "580.15",
                CloseSource::PreviousClose,
            )],
        )
        .expect("upsert");
        assert_eq!(n, 1);
        let rows = get_daily_closes(&db, "spy", day(2026, 11, 1), day(2026, 11, 30)).expect("r");
        assert_eq!(
            rows,
            vec![
                close(
                    "spy",
                    day(2026, 11, 18),
                    "580.15",
                    CloseSource::PreviousClose
                ),
                close(
                    "spy",
                    day(2026, 11, 19),
                    "581.00",
                    CloseSource::PreviousClose
                ),
                close("spy", day(2026, 11, 20), "582.00", CloseSource::LastTrade),
            ]
        );
        // Scale is kept (stored as decimal text).
        assert_eq!(rows[1].close.to_string(), "581.00");
    }

    #[test]
    fn daily_closes_batch_is_all_or_none() {
        let db = Db::open_in_memory().expect("open");
        db.execute_batch_for_test(
            "CREATE TRIGGER fail_close BEFORE INSERT ON daily_closes
               WHEN NEW.instrument_id = 'bad' BEGIN SELECT RAISE(ABORT, 'boom'); END;",
        )
        .expect("trigger");
        let res = upsert_daily_closes(
            &db,
            &[
                close("spy", day(2026, 11, 18), "1", CloseSource::LastTrade),
                close("bad", day(2026, 11, 18), "1", CloseSource::LastTrade),
            ],
        );
        assert!(res.is_err());
        assert!(
            get_daily_closes(&db, "spy", day(2026, 1, 1), day(2026, 12, 31))
                .expect("r")
                .is_empty()
        );
    }

    #[test]
    fn daily_closes_range_is_inclusive_oldest_first_per_instrument() {
        let db = Db::open_in_memory().expect("open");
        upsert_daily_closes(
            &db,
            &[
                close("spy", day(2026, 11, 20), "3", CloseSource::LastTrade),
                close("spy", day(2026, 11, 17), "1", CloseSource::LastTrade),
                close("spy", day(2026, 11, 18), "2", CloseSource::LastTrade),
                close("spy", day(2026, 11, 21), "4", CloseSource::LastTrade),
                close("qqq", day(2026, 11, 18), "9", CloseSource::LastTrade),
            ],
        )
        .expect("upsert");
        let dates: Vec<NaiveDate> =
            get_daily_closes(&db, "spy", day(2026, 11, 18), day(2026, 11, 20))
                .expect("r")
                .into_iter()
                .map(|c| c.date)
                .collect();
        assert_eq!(dates, vec![day(2026, 11, 18), day(2026, 11, 20)]);
        assert!(
            get_daily_closes(&db, "none", day(2026, 1, 1), day(2026, 12, 31))
                .expect("r")
                .is_empty()
        );
    }

    #[test]
    fn daily_closes_prune_keeps_400_days() {
        let db = Db::open_in_memory().expect("open");
        let today = day(2026, 11, 23);
        let edge = today - chrono::Duration::days(DAILY_CLOSE_RETENTION_DAYS);
        upsert_daily_closes(
            &db,
            &[
                close(
                    "spy",
                    edge - chrono::Duration::days(1),
                    "1",
                    CloseSource::LastTrade,
                ),
                close("spy", edge, "2", CloseSource::LastTrade),
                close("spy", today, "3", CloseSource::LastTrade),
            ],
        )
        .expect("upsert");
        assert_eq!(prune_daily_closes(&db, today).expect("prune"), 1);
        let dates: Vec<NaiveDate> = get_daily_closes(&db, "spy", day(2000, 1, 1), today)
            .expect("r")
            .into_iter()
            .map(|c| c.date)
            .collect();
        assert_eq!(dates, vec![edge, today]);
        // db::prune at startup applies the same retention.
        let later = today + chrono::Duration::days(1);
        upsert_daily_closes(&db, &[close("qqq", edge, "5", CloseSource::LastTrade)])
            .expect("upsert");
        prune(
            &db,
            Utc.from_utc_datetime(&later.and_hms_opt(12, 0, 0).expect("time")),
        )
        .expect("prune");
        assert!(
            get_daily_closes(&db, "qqq", day(2000, 1, 1), later)
                .expect("r")
                .is_empty()
        );
    }

    #[test]
    fn migration_2_keeps_unknown_rows_and_allows_pending_send() {
        let conn = Connection::open_in_memory().expect("open");
        configure(&conn).expect("configure");
        conn.execute_batch(MIGRATIONS[0].1).expect("v1");
        conn.pragma_update(None, "user_version", 1).expect("v1");
        let db = Db(Mutex::new(conn));
        insert_unknown_order(&db, &unknown("ip-old", UnknownState::NotFound, t(1)))
            .expect("v1 row");
        assert!(
            insert_unknown_order(&db, &unknown("ip-p", UnknownState::PendingSend, t(1))).is_err(),
            "v1 doesn't know pending_send"
        );
        migrate(&mut db.conn().expect("conn")).expect("to latest");
        assert_eq!(user_version(&db), LATEST);
        let old = get_unknown_order(&db, "ip-old")
            .expect("get")
            .expect("kept");
        assert_eq!(old.state, UnknownState::NotFound);
        insert_unknown_order(&db, &unknown("ip-p", UnknownState::PendingSend, t(1)))
            .expect("v2 knows pending_send");
    }

    #[test]
    fn pending_send_rows_insert_atomically_delete_and_recover() {
        let db = Db::open_in_memory().expect("open");
        insert_unknown_order(&db, &unknown("ip-dup", UnknownState::Checking, t(1))).expect("i");
        // One bad row (duplicate id): nothing of the batch is written.
        let err = insert_unknown_orders(
            &db,
            &[
                unknown("ip-a", UnknownState::PendingSend, t(2)),
                unknown("ip-dup", UnknownState::PendingSend, t(2)),
            ],
        );
        assert!(err.is_err());
        assert!(get_unknown_order(&db, "ip-a").expect("get").is_none());

        insert_unknown_orders(
            &db,
            &[
                unknown("ip-a", UnknownState::PendingSend, t(2)),
                unknown("ip-b", UnknownState::PendingSend, t(2)),
                unknown("ip-c", UnknownState::PendingSend, t(2)),
            ],
        )
        .expect("batch");
        // Only pending_send rows are deleted.
        let n = delete_pending_sends(&db, &["ip-a".into(), "ip-dup".into()]).expect("delete");
        assert_eq!(n, 1);
        assert!(get_unknown_order(&db, "ip-a").expect("get").is_none());
        assert!(get_unknown_order(&db, "ip-dup").expect("get").is_some());
        // App start: the rest become checking.
        assert_eq!(recover_pending_sends(&db, t(3)).expect("recover"), 2);
        let checking = list_unknown_orders(&db, &[UnknownState::Checking]).expect("list");
        let mut ids: Vec<&str> = checking
            .iter()
            .map(|r| r.client_order_id.as_str())
            .collect();
        ids.sort_unstable();
        assert_eq!(ids, vec!["ip-b", "ip-c", "ip-dup"]);
        assert_eq!(recover_pending_sends(&db, t(3)).expect("again"), 0);
    }

    #[test]
    fn open_creates_a_private_file_and_reopens() {
        let dir = std::env::temp_dir().join(format!("investpro-db-test-{}", uuid::Uuid::now_v7()));
        let path = dir.join("investpro.sqlite3");
        {
            let db = open(&path).expect("open");
            kv_set(&db, "k", "v").expect("write");
        }
        let db = open(&path).expect("reopen");
        assert_eq!(kv_get(&db, "k").expect("read").as_deref(), Some("v"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn unknown_orders_insert_update_list() {
        let db = Db::open_in_memory().expect("open");
        insert_unknown_order(&db, &unknown("ip-1", UnknownState::Checking, t(1))).expect("insert");
        insert_unknown_order(&db, &unknown("ip-2", UnknownState::Checking, t(2))).expect("insert");
        update_unknown_order_state(&db, "ip-1", UnknownState::Found, Some("0195f6d0"), 2)
            .expect("update");

        let checking = list_unknown_orders(&db, &[UnknownState::Checking]).expect("list");
        assert_eq!(checking.len(), 1);
        assert_eq!(checking[0].client_order_id, "ip-2");

        let all = list_unknown_orders(&db, &[]).expect("list");
        let found = all
            .iter()
            .find(|o| o.client_order_id == "ip-1")
            .expect("ip-1");
        assert_eq!(found.state, UnknownState::Found);
        assert_eq!(found.broker_order_id.as_deref(), Some("0195f6d0"));
        assert_eq!(found.attempts, 2);
        assert_eq!(found.created_at, t(1));
    }

    #[test]
    fn transition_only_from_the_expected_states() {
        let db = Db::open_in_memory().expect("open");
        insert_unknown_order(&db, &unknown("ip-1", UnknownState::Checking, t(1))).expect("insert");
        assert!(
            transition_unknown_order(
                &db,
                "ip-1",
                &[UnknownState::Checking],
                UnknownState::Found,
                Some("b-1"),
                2,
                None
            )
            .expect("ok")
        );
        // A late automatic "not found" can't overwrite Found.
        assert!(
            !transition_unknown_order(
                &db,
                "ip-1",
                &[UnknownState::Checking],
                UnknownState::NotFound,
                None,
                6,
                Some("x")
            )
            .expect("ok")
        );
        let row = get_unknown_order(&db, "ip-1").expect("get").expect("row");
        assert_eq!(row.state, UnknownState::Found);
        assert_eq!(row.broker_order_id.as_deref(), Some("b-1"));
        assert!(
            !transition_unknown_order(
                &db,
                "nope",
                &[UnknownState::Checking],
                UnknownState::Found,
                None,
                1,
                None
            )
            .expect("ok")
        );
        assert!(get_unknown_order(&db, "nope").expect("get").is_none());
    }

    #[test]
    fn duplicate_client_order_id_is_rejected() {
        let db = Db::open_in_memory().expect("open");
        insert_unknown_order(&db, &unknown("ip-1", UnknownState::Checking, t(1))).expect("insert");
        assert!(insert_unknown_order(&db, &unknown("ip-1", UnknownState::Checking, t(1))).is_err());
    }

    #[test]
    fn updating_a_missing_unknown_order_errors() {
        let db = Db::open_in_memory().expect("open");
        assert!(update_unknown_order_state(&db, "nope", UnknownState::Found, None, 1).is_err());
    }

    #[test]
    fn instructions_keep_rejections_and_padded_symbols() {
        let db = Db::open_in_memory().expect("open");
        insert_instruction(&db, &instruction("ipi-1", t(1))).expect("insert");
        update_instruction(
            &db,
            "ipi-1",
            "REJECTED",
            None,
            Some(("DUPLICATE", "Already instructed")),
        )
        .expect("update");
        let rows = list_instructions(&db, 19816).expect("list");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].status, "REJECTED");
        assert_eq!(rows[0].rejection_reason.as_deref(), Some("DUPLICATE"));
        assert_eq!(rows[0].osi_symbol, "TSLA  250117C00190000");
        assert!(list_instructions(&db, 1).expect("other account").is_empty());
    }

    #[test]
    fn pending_instructions_become_unknown_or_are_deleted_when_unsent() {
        let db = Db::open_in_memory().expect("open");
        let mut pending = instruction("ipi-p", t(1));
        pending.status = INSTRUCTION_PENDING_SEND.into();
        insert_instruction(&db, &pending).expect("insert");
        let mut unsent = instruction("ipi-u", t(1));
        unsent.status = INSTRUCTION_PENDING_SEND.into();
        insert_instruction(&db, &unsent).expect("insert");
        insert_instruction(&db, &instruction("ipi-s", t(1))).expect("insert sent");

        assert!(delete_unsent_instruction(&db, "ipi-u").expect("delete"));
        // Only PENDING_SEND rows can be deleted this way.
        assert!(!delete_unsent_instruction(&db, "ipi-s").expect("kept"));
        assert_eq!(recover_pending_instructions(&db, t(2)).expect("recover"), 1);
        let rows = list_instructions(&db, 19816).expect("list");
        let status = |id: &str| {
            rows.iter()
                .find(|r| r.client_instruction_id == id)
                .map(|r| r.status.clone())
        };
        assert_eq!(status("ipi-p").as_deref(), Some(INSTRUCTION_UNKNOWN));
        assert_eq!(status("ipi-u"), None);
        assert_eq!(status("ipi-s").as_deref(), Some("SENT"));
    }

    #[test]
    fn alerts_upsert_fire_and_delete() {
        let db = Db::open_in_memory().expect("open");
        upsert_alert(&db, &alert("a1", AlertRepeat::Once)).expect("insert");
        upsert_alert(&db, &alert("a2", AlertRepeat::EveryTime)).expect("insert");
        let mut edited = alert("a2", AlertRepeat::EveryTime);
        edited.value = "220.00".into();
        upsert_alert(&db, &edited).expect("update");

        assert!(mark_alert_fired(&db, "a1", &ts(t(3)), "215.10").expect("fire once"));
        assert!(mark_alert_fired(&db, "a2", &ts(t(3)), "221.00").expect("fire every"));
        assert!(!mark_alert_fired(&db, "gone", &ts(t(3)), "1").expect("no row"));

        // An edit writes only the editable columns: the fire above is kept.
        let mut edit = alert("a2", AlertRepeat::EveryTime);
        edit.value = "220.00".into();
        edit.last_fired_at = None;
        edit.last_value = None;
        assert!(update_alert_definition(&db, &edit, None).expect("edit"));
        assert!(
            !update_alert_definition(&db, &alert("gone", AlertRepeat::Once), Some(true))
                .expect("no row")
        );
        // `enabled: None` leaves a once rule that fired (now off) off.
        let mut a1 = alert("a1", AlertRepeat::Once);
        a1.value = "1".into();
        assert!(update_alert_definition(&db, &a1, None).expect("edit a1"));
        assert!(
            !list_alerts(&db)
                .expect("list")
                .iter()
                .any(|r| r.id == "a1" && r.enabled)
        );

        let rules = list_alerts(&db).expect("list");
        assert_eq!(rules.len(), 2);
        let a1 = rules.iter().find(|r| r.id == "a1").expect("a1");
        assert!(!a1.enabled, "once rules disable after firing");
        assert_eq!(a1.last_fired_at, Some(t(3)));
        let a2 = rules.iter().find(|r| r.id == "a2").expect("a2");
        assert!(a2.enabled);
        assert_eq!(a2.value, "220.00");
        assert_eq!(a2.last_value.as_deref(), Some("221.00"));

        delete_alert(&db, "a1").expect("delete");
        assert_eq!(list_alerts(&db).expect("list").len(), 1);
    }

    #[test]
    fn s16_audit_rows_get_one_outcome_only() {
        let db = Db::open_in_memory().expect("open");
        let id = audit(
            &db,
            &AuditEntry {
                at: t(1),
                account_id: Some(19816),
                action: AuditAction::SubmitStarted,
                token: Some("tok".into()),
                client_ids: vec!["ip-1".into(), "ip-2".into()],
                summary: Some("SELL 40 XLE LMT 89.40 DAY · CLOSE".into()),
            },
        )
        .expect("audit");
        audit_outcome(&db, id, "ok", Some("rid-1"), Some(r#"{"accepted":2}"#)).expect("outcome");
        assert!(
            audit_outcome(&db, id, "error", None, None).is_err(),
            "outcome is write-once"
        );

        let (ids, outcome): (String, String) = db
            .conn()
            .expect("conn")
            .query_row(
                "SELECT client_ids, outcome FROM audit_log WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .expect("row");
        assert_eq!(ids, r#"["ip-1","ip-2"]"#);
        assert_eq!(outcome, "ok");
    }

    #[test]
    fn kv_get_set_overwrite() {
        let db = Db::open_in_memory().expect("open");
        assert_eq!(kv_get(&db, "last_expiry_reminder_date").expect("get"), None);
        kv_set(&db, "last_expiry_reminder_date", "2026-11-20").expect("set");
        kv_set(&db, "last_expiry_reminder_date", "2026-11-23").expect("overwrite");
        assert_eq!(
            kv_get(&db, "last_expiry_reminder_date")
                .expect("get")
                .as_deref(),
            Some("2026-11-23")
        );
    }

    #[test]
    fn prune_removes_only_old_finished_rows() {
        let db = Db::open_in_memory().expect("open");
        let now = t(23);
        let old = now - chrono::Duration::days(31);
        let recent = now - chrono::Duration::days(5);
        insert_unknown_order(&db, &unknown("old-found", UnknownState::Found, old)).expect("i");
        insert_unknown_order(&db, &unknown("old-checking", UnknownState::Checking, old))
            .expect("i");
        // Rows still in play are never pruned, however old.
        for (id, state) in [
            ("old-pending", UnknownState::PendingSend),
            ("old-not-found", UnknownState::NotFound),
        ] {
            insert_unknown_order(&db, &unknown(id, state, old - chrono::Duration::days(400)))
                .expect("i");
        }
        insert_unknown_order(&db, &unknown("old-dismissed", UnknownState::Dismissed, old))
            .expect("i");
        insert_unknown_order(
            &db,
            &unknown("old-resubmitted", UnknownState::Resubmitted, old),
        )
        .expect("i");
        insert_unknown_order(&db, &unknown("recent-found", UnknownState::Found, recent))
            .expect("i");
        insert_unknown_order(
            &db,
            &unknown("recent-dismissed", UnknownState::Dismissed, recent),
        )
        .expect("i");
        insert_instruction(
            &db,
            &instruction("ipi-old", now - chrono::Duration::days(400)),
        )
        .expect("i");
        insert_instruction(&db, &instruction("ipi-new", recent)).expect("i");

        prune(&db, now).expect("prune");

        let mut left: Vec<String> = list_unknown_orders(&db, &[])
            .expect("list")
            .into_iter()
            .map(|o| o.client_order_id)
            .collect();
        left.sort();
        assert_eq!(
            left,
            vec![
                "old-checking".to_string(),
                "old-not-found".to_string(),
                "old-pending".to_string(),
                "recent-dismissed".to_string(),
                "recent-found".to_string(),
            ]
        );
        // The audit log is never pruned.
        audit(
            &db,
            &AuditEntry {
                at: now - chrono::Duration::days(4000),
                account_id: Some(19816),
                action: AuditAction::Cancel,
                token: None,
                client_ids: vec![],
                summary: None,
            },
        )
        .expect("audit");
        prune(&db, now).expect("prune again");
        assert_eq!(audit_rows(&db).len(), 1);
        let ins: Vec<String> = list_instructions(&db, 19816)
            .expect("list")
            .into_iter()
            .map(|i| i.client_instruction_id)
            .collect();
        assert_eq!(ins, vec!["ipi-new".to_string()]);
    }

    /// N4-02: v5 → v6 keeps every v5 row and adds the coach tables with their checks.
    #[test]
    fn migration_6_keeps_v5_rows_and_adds_the_coach_tables() {
        let conn = Connection::open_in_memory().expect("open");
        configure(&conn).expect("configure");
        for (_, sql) in &MIGRATIONS[..5] {
            conn.execute_batch(sql).expect("v1..v5");
        }
        conn.pragma_update(None, "user_version", 5).expect("v5");
        let db = Db(Mutex::new(conn));
        insert_unknown_order(&db, &unknown("ip-old", UnknownState::Checking, t(1)))
            .expect("unknown row");
        audit(&db, &entry(AuditAction::CoachKeySet, t(1))).expect("audit");
        kv_set(&db, "mode", "guided").expect("kv");
        db.execute_batch_for_test(
            "INSERT INTO journal_entries (id, money, kind, note, created_at, updated_at)
             VALUES ('j1', 'real', 'note', 'Kept.', '2026-11-01T00:00:00.000Z', '2026-11-01T00:00:00.000Z')",
        )
        .expect("journal row");
        assert!(
            db.execute_batch_for_test("SELECT 1 FROM coach_usage")
                .is_err(),
            "v5 has no coach tables"
        );

        migrate(&mut db.conn().expect("conn")).expect("migrate");
        assert_eq!(user_version(&db), LATEST);
        assert!(
            get_unknown_order(&db, "ip-old")
                .expect("get")
                .is_some_and(|r| r.state == UnknownState::Checking)
        );
        assert_eq!(audit_rows(&db).len(), 1);
        assert_eq!(kv_get(&db, "mode").expect("kv"), Some("guided".into()));
        assert_eq!(
            get_journal_entry(&db, "j1")
                .expect("get")
                .and_then(|j| j.note),
            Some("Kept.".into())
        );

        let cache = |key: &str, feedback: &str| {
            format!(
                "INSERT INTO coach_cache (cache_key, route, prompt_version, model, input_hash,
                   as_of_date, answer_json, feedback, created_at, expires_at)
                 VALUES ('{key}', 'ask', '1', 'm', 'h', '2026-11-01', '{{}}', {feedback},
                   '2026-11-01T00:00:00.000Z', '2026-11-02T00:00:00.000Z')"
            )
        };
        db.execute_batch_for_test(&cache("a", "'up'"))
            .expect("cached");
        assert!(db.execute_batch_for_test(&cache("a", "NULL")).is_err());
        assert!(db.execute_batch_for_test(&cache("b", "'meh'")).is_err());
        migrate(&mut db.conn().expect("conn")).expect("rerun is a no-op");
        assert_eq!(user_version(&db), LATEST);
    }

    /// N5-06: v6 → v7 keeps every v6 row and adds the empty reason tag.
    #[test]
    fn migration_7_keeps_v6_rows_and_adds_the_reason_tag() {
        let conn = Connection::open_in_memory().expect("open");
        configure(&conn).expect("configure");
        for (_, sql) in &MIGRATIONS[..6] {
            conn.execute_batch(sql).expect("v1..v6");
        }
        conn.pragma_update(None, "user_version", 6).expect("v6");
        let db = Db(Mutex::new(conn));
        insert_unknown_order(&db, &unknown("ip-old", UnknownState::Checking, t(1)))
            .expect("unknown row");
        kv_set(&db, "mode", "guided").expect("kv");
        db.execute_batch_for_test(
            "INSERT INTO journal_entries (id, money, kind, account_id, reason, reason_note,
               client_order_ids, created_at, updated_at)
             VALUES ('j1', 'real', 'trade', 19816, 'other', 'Kept.', '[\"ip-1\"]',
               '2026-11-01T00:00:00.000Z', '2026-11-01T00:00:00.000Z');
             INSERT INTO coach_usage (at, month, route, model, input_tokens, output_tokens,
               cost_usd, stop_reason)
             VALUES ('x', '2026-11', 'ask', 'm', 1, 1, '0.01', 'end_turn')",
        )
        .expect("v6 rows");
        assert!(
            db.execute_batch_for_test("SELECT reason_tag FROM journal_entries")
                .is_err(),
            "v6 has no tag"
        );

        migrate(&mut db.conn().expect("conn")).expect("migrate");
        assert_eq!(user_version(&db), LATEST);
        let row = || get_journal_entry(&db, "j1").expect("get").expect("row");
        assert_eq!(row().reason_note.as_deref(), Some("Kept."));
        assert_eq!(row().client_order_ids, ["ip-1"]);
        assert_eq!(row().reason_tag, None);
        assert!(get_unknown_order(&db, "ip-old").expect("get").is_some());
        assert_eq!(kv_get(&db, "mode").expect("kv"), Some("guided".into()));
        db.execute_batch_for_test("SELECT cost_usd FROM coach_usage")
            .expect("usage kept");
        migrate(&mut db.conn().expect("conn")).expect("rerun is a no-op");
        assert_eq!(user_version(&db), LATEST);
    }

    /// Only the empty tag of a trade with the reason "other", of that money and account.
    #[test]
    fn a_reason_tag_is_set_once_and_never_on_another_entry() {
        let db = Db::open_in_memory().expect("open");
        db.execute_batch_for_test(
            "INSERT INTO journal_entries (id, money, kind, account_id, reason, note,
               client_order_ids, created_at, updated_at)
             VALUES
               ('real', 'real', 'trade', 1, 'other', NULL, '[\"ip-1\"]', '2026-11-01T00:00:00.000Z', '2026-11-01T00:00:00.000Z'),
               ('paper', 'practice', 'trade', NULL, 'other', NULL, '[\"po-1\"]', '2026-11-01T00:00:00.000Z', '2026-11-01T00:00:00.000Z'),
               ('core', 'real', 'trade', 1, 'core_plan', NULL, '[\"ip-2\"]', '2026-11-01T00:00:00.000Z', '2026-11-01T00:00:00.000Z'),
               ('note', 'real', 'note', NULL, NULL, 'x', '[]', '2026-11-01T00:00:00.000Z', '2026-11-01T00:00:00.000Z')",
        )
        .expect("rows");
        let set = |id: &str, money, account| {
            set_journal_reason_tag(&db, id, money, account, "recommended", t(2)).expect("update")
        };
        for (id, money, account) in [
            ("real", JournalMoney::Real, Some(2)),
            ("real", JournalMoney::Real, None),
            ("real", JournalMoney::Practice, Some(1)),
            ("paper", JournalMoney::Practice, Some(1)),
            ("paper", JournalMoney::Real, None),
            ("core", JournalMoney::Real, Some(1)),
            ("note", JournalMoney::Real, None),
            ("gone", JournalMoney::Real, Some(1)),
        ] {
            assert!(!set(id, money, account), "{id} {money:?} {account:?}");
        }
        assert!(set("real", JournalMoney::Real, Some(1)));
        assert!(!set("real", JournalMoney::Real, Some(1)), "only once");
        assert!(set("paper", JournalMoney::Practice, None));
        let ids = ["ip-1", "po-1", "ip-2", "ip-9"].map(String::from);
        let mut rows = journal_trades_of_orders(&db, &ids).expect("rows");
        rows.sort_by(|a, b| a.id.cmp(&b.id));
        let tags: Vec<_> = rows
            .iter()
            .map(|r| (r.id.as_str(), r.reason_tag.as_deref()))
            .collect();
        assert_eq!(
            tags,
            [
                ("core", None),
                ("paper", Some("recommended")),
                ("real", Some("recommended"))
            ]
        );
        assert!(journal_trades_of_orders(&db, &[]).expect("none").is_empty());
    }

    #[test]
    fn prune_drops_expired_coach_answers_and_usage_older_than_24_months() {
        let db = Db::open_in_memory().expect("open");
        let now = t(23); // 2026-11-23
        for (key, expires) in [("old", now - chrono::Duration::days(1)), ("new", now)] {
            db.execute_batch_for_test(&format!(
                "INSERT INTO coach_cache (cache_key, route, prompt_version, model, input_hash,
                   as_of_date, answer_json, created_at, expires_at)
                 VALUES ('{key}', 'ask', '1', 'm', 'h', 'd', '{{}}', 'x', '{}')",
                ts(expires)
            ))
            .expect("cache");
        }
        for month in ["2024-10", "2024-11", "2026-11"] {
            db.execute_batch_for_test(&format!(
                "INSERT INTO coach_usage (at, month, route, model, input_tokens, output_tokens,
                   cost_usd, stop_reason)
                 VALUES ('x', '{month}', 'ask', 'm', 1, 1, '0.01', 'end_turn')"
            ))
            .expect("usage");
        }
        prune(&db, now).expect("prune");
        let list = |sql: &str| -> Vec<String> {
            let conn = db.conn().expect("conn");
            let mut stmt = conn.prepare(sql).expect("prepare");
            stmt.query_map([], |r| r.get(0))
                .expect("query")
                .map(|r| r.expect("row"))
                .collect()
        };
        assert_eq!(list("SELECT cache_key FROM coach_cache"), ["new"]);
        assert_eq!(
            list("SELECT month FROM coach_usage ORDER BY month"),
            ["2024-11", "2026-11"]
        );
    }

    /// N3-04: v4 → v5 keeps every v4 row (paper ledger, unknown orders, kv) and adds the
    /// journal with its checks.
    #[test]
    fn migration_5_keeps_v4_rows_and_adds_the_journal() {
        let conn = Connection::open_in_memory().expect("open");
        configure(&conn).expect("configure");
        for (_, sql) in &MIGRATIONS[..4] {
            conn.execute_batch(sql).expect("v1..v4");
        }
        conn.pragma_update(None, "user_version", 4).expect("v4");
        let db = Db(Mutex::new(conn));
        insert_unknown_order(&db, &unknown("ip-old", UnknownState::Checking, t(1)))
            .expect("unknown row");
        kv_set(&db, "mode", "guided").expect("kv");
        db.execute_batch_for_test(
            "INSERT INTO paper_accounts (id, starting_cash, cash, created_at, updated_at)
             VALUES ('pa', '10000', '9000', '2026-11-01T00:00:00.000Z', '2026-11-01T00:00:00.000Z')",
        )
        .expect("paper account");
        assert!(
            db.execute_batch_for_test("SELECT 1 FROM journal_entries")
                .is_err(),
            "v4 has no journal"
        );

        migrate(&mut db.conn().expect("conn")).expect("migrate");
        assert_eq!(user_version(&db), LATEST);
        assert_eq!(
            get_unknown_order(&db, "ip-old")
                .expect("get")
                .map(|r| r.state),
            Some(UnknownState::Checking)
        );
        assert_eq!(kv_get(&db, "mode").expect("kv"), Some("guided".into()));
        db.execute_batch_for_test("SELECT cash FROM paper_accounts WHERE id = 'pa'")
            .expect("paper kept");

        let row = JournalRow {
            id: "j1".into(),
            money: JournalMoney::Real,
            kind: JournalKind::Trade,
            account_id: Some(19816),
            instrument_id: Some("aapl".into()),
            symbol: Some("AAPL".into()),
            side: Some("BUY".into()),
            reason: Some("core_plan".into()),
            reason_note: None,
            note: None,
            facts_json: "[]".into(),
            coach_summary: None,
            price_at_time: Some("190.01".into()),
            quantity: Some("5".into()),
            estimated_amount: Some("954.85".into()),
            plan_version: Some(1),
            client_order_ids: vec!["ip-1".into()],
            broker_order_ids: vec![],
            outcome: Some(JournalOutcome::Submitted),
            outcome_note: None,
            created_at: t(2),
            updated_at: t(2),
            reason_tag: None,
        };
        insert_journal_entry(&db, &row).expect("insert");
        assert_eq!(get_journal_entry(&db, "j1").expect("get"), Some(row));
        for bad in [
            "INSERT INTO journal_entries (id, money, kind, created_at, updated_at)
             VALUES ('b1', 'paper', 'note', 'x', 'x')",
            "INSERT INTO journal_entries (id, money, kind, created_at, updated_at)
             VALUES ('b2', 'real', 'trade2', 'x', 'x')",
            "INSERT INTO journal_entries (id, money, kind, side, created_at, updated_at)
             VALUES ('b3', 'real', 'trade', 'SHORT', 'x', 'x')",
            "INSERT INTO journal_entries (id, money, kind, outcome, created_at, updated_at)
             VALUES ('b4', 'real', 'trade', 'retried', 'x', 'x')",
        ] {
            assert!(db.execute_batch_for_test(bad).is_err(), "{bad}");
        }
        migrate(&mut db.conn().expect("conn")).expect("rerun is a no-op");
        assert_eq!(user_version(&db), LATEST);
    }

    #[test]
    fn migration_4_keeps_v3_rows_and_adds_the_paper_tables() {
        let conn = Connection::open_in_memory().expect("open");
        configure(&conn).expect("configure");
        for (_, sql) in &MIGRATIONS[..3] {
            conn.execute_batch(sql).expect("v1..v3");
        }
        conn.pragma_update(None, "user_version", 3).expect("v3");
        let db = Db(Mutex::new(conn));

        // Data written under version 3.
        let audit_id = audit(&db, &entry(AuditAction::PaperReset, t(1))).expect("audit");
        save_investor_profile(
            &db,
            &InvestorProfileRow {
                profile_json: r#"{"goal":"grow"}"#.into(),
                risk_score: 40,
                updated_at: t(1),
            },
        )
        .expect("profile");
        let close = DailyClose {
            instrument_id: "aapl".into(),
            date: NaiveDate::from_ymd_opt(2026, 11, 2).expect("date"),
            close: Decimal::new(21_512, 2),
            source: CloseSource::PreviousClose,
            recorded_at: t(3),
        };
        upsert_daily_closes(&db, std::slice::from_ref(&close)).expect("close");
        kv_set(&db, "mode", "guided").expect("kv");
        assert!(
            db.execute_batch_for_test("SELECT 1 FROM paper_accounts")
                .is_err(),
            "v3 has no paper tables"
        );

        migrate(&mut db.conn().expect("conn")).expect("to v4");
        assert_eq!(user_version(&db), LATEST);

        // Everything from v3 is still there.
        assert_eq!(
            audit_rows(&db),
            vec![("paper_reset".to_string(), None)],
            "audit row {audit_id} kept"
        );
        let profile = get_investor_profile(&db).expect("get").expect("kept");
        assert_eq!(profile.risk_score, 40);
        assert_eq!(
            get_daily_closes(&db, "aapl", close.date, close.date).expect("closes"),
            vec![close]
        );
        assert_eq!(kv_get(&db, "mode").expect("kv"), Some("guided".into()));

        // The paper tables exist, with their checks and cascades.
        let conn = db.conn().expect("conn");
        conn.execute_batch(
            "INSERT INTO paper_accounts (id, starting_cash, cash, created_at, updated_at)
               VALUES ('acc', '10000', '10000', 'a', 'a');
             INSERT INTO paper_orders (id, account_id, draft_json, instrument_id, symbol, side,
                 quantity, order_type, time_in_force, status, created_at, updated_at)
               VALUES ('pp-1', 'acc', '{}', 'aapl', 'AAPL', 'BUY', '1', 'MARKET', 'DAY',
                 'filled', 'a', 'a');
             INSERT INTO paper_fills (id, order_id, account_id, instrument_id, symbol, side,
                 quantity, price, at)
               VALUES ('f-1', 'pp-1', 'acc', 'aapl', 'AAPL', 'BUY', '1', '215.12', 'a');
             INSERT INTO paper_positions (account_id, instrument_id, symbol, quantity,
                 avg_price, updated_at)
               VALUES ('acc', 'aapl', 'AAPL', '1', '215.12', 'a');",
        )
        .expect("paper rows");
        let reset_count: i64 = conn
            .query_row("SELECT reset_count FROM paper_accounts", [], |r| r.get(0))
            .expect("reset_count");
        assert_eq!(reset_count, 0, "defaults to 0");
        for bad in [
            "INSERT INTO paper_orders (id, account_id, draft_json, instrument_id, symbol, side,
                 quantity, order_type, time_in_force, status, created_at, updated_at)
               VALUES ('pp-2', 'acc', '{}', 'aapl', 'AAPL', 'SELL_SHORT', '1', 'MARKET', 'DAY',
                 'open', 'a', 'a')",
            "INSERT INTO paper_orders (id, account_id, draft_json, instrument_id, symbol, side,
                 quantity, order_type, time_in_force, status, created_at, updated_at)
               VALUES ('pp-2', 'acc', '{}', 'aapl', 'AAPL', 'BUY', '1', 'STOP', 'DAY',
                 'open', 'a', 'a')",
            "INSERT INTO paper_orders (id, account_id, draft_json, instrument_id, symbol, side,
                 quantity, order_type, time_in_force, status, created_at, updated_at)
               VALUES ('pp-2', 'nobody', '{}', 'aapl', 'AAPL', 'BUY', '1', 'MARKET', 'DAY',
                 'open', 'a', 'a')",
        ] {
            assert!(conn.execute(bad, []).is_err(), "{bad}");
        }
        conn.execute("DELETE FROM paper_accounts WHERE id = 'acc'", [])
            .expect("delete account");
        for table in ["paper_orders", "paper_fills", "paper_positions"] {
            let n: i64 = conn
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
                .expect("count");
            assert_eq!(n, 0, "{table} cascades");
        }
    }

    #[test]
    fn check_constraints_reject_bad_values() {
        let db = Db::open_in_memory().expect("open");
        let res = db.conn().expect("conn").execute(
            "INSERT INTO alert_rules (id, kind, value, repeat, created_at, updated_at)
             VALUES ('x', 'nonsense', '1', 'once', 'a', 'b')",
            [],
        );
        assert!(res.is_err());
    }

    #[test]
    fn timestamps_have_one_sortable_format() {
        assert_eq!(ts(t(3)), "2026-11-03T14:00:00.000Z");
    }

    /// N6-01: v7 → v8 keeps every v7 row and adds empty lesson progress.
    #[test]
    fn migration_8_keeps_v7_rows_and_adds_lesson_progress() {
        let conn = Connection::open_in_memory().expect("open");
        configure(&conn).expect("configure");
        for (_, sql) in &MIGRATIONS[..7] {
            conn.execute_batch(sql).expect("v1..v7");
        }
        conn.pragma_update(None, "user_version", 7).expect("v7");
        let db = Db(Mutex::new(conn));
        kv_set(&db, "mode", "guided").expect("kv");
        db.execute_batch_for_test(
            "INSERT INTO journal_entries (id, money, kind, reason, reason_tag,
               client_order_ids, created_at, updated_at)
             VALUES ('j1', 'practice', 'trade', 'other', 'income', '[\"pp-1\"]',
               '2026-11-01T00:00:00.000Z', '2026-11-01T00:00:00.000Z')",
        )
        .expect("v7 rows");
        assert!(
            db.execute_batch_for_test("SELECT 1 FROM lesson_progress")
                .is_err(),
            "v7 has no lesson progress"
        );

        migrate(&mut db.conn().expect("conn")).expect("migrate");
        assert_eq!(user_version(&db), LATEST);
        assert_eq!(
            get_journal_entry(&db, "j1")
                .expect("get")
                .expect("row")
                .reason_tag
                .as_deref(),
            Some("income")
        );
        assert_eq!(kv_get(&db, "mode").expect("kv"), Some("guided".into()));
        assert!(lessons_done(&db).expect("done").is_empty());
        assert!(
            db.execute_batch_for_test(
                "INSERT INTO lesson_progress (lesson_id, done, updated_at) VALUES ('x', 2, 'a')"
            )
            .is_err(),
            "done is 0 or 1"
        );
        migrate(&mut db.conn().expect("conn")).expect("rerun is a no-op");
        assert_eq!(user_version(&db), LATEST);
    }

    fn lesson_row(db: &Db, id: &str) -> (i64, Option<String>, Option<String>, String) {
        db.conn()
            .expect("conn")
            .query_row(
                "SELECT done, quiz_json, completed_at, updated_at FROM lesson_progress
                  WHERE lesson_id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .expect("row")
    }

    #[test]
    fn a_done_lesson_stays_done_and_keeps_its_first_completion() {
        let db = Db::open_in_memory().expect("open");
        save_lesson_attempt(&db, "index-funds", false, r#"{"q1":"a"}"#, t(1)).expect("save");
        assert!(lessons_done(&db).expect("done").is_empty());
        let (done, quiz, completed, _) = lesson_row(&db, "index-funds");
        assert_eq!(
            (done, quiz.as_deref(), completed),
            (0, Some(r#"{"q1":"a"}"#), None)
        );

        save_lesson_attempt(&db, "index-funds", true, r#"{"q1":"b"}"#, t(2)).expect("save");
        assert_eq!(lessons_done(&db).expect("done"), ["index-funds"]);
        let (_, _, completed, _) = lesson_row(&db, "index-funds");
        assert_eq!(completed, Some(ts(t(2))));

        // A later wrong attempt records its answers but doesn't undo "done".
        save_lesson_attempt(&db, "index-funds", false, r#"{"q1":"c"}"#, t(3)).expect("save");
        save_lesson_attempt(&db, "index-funds", true, r#"{"q1":"b"}"#, t(4)).expect("save");
        save_lesson_attempt(&db, "index-funds", false, r#"{"q1":"c"}"#, t(5)).expect("save");
        let (done, quiz, completed, updated) = lesson_row(&db, "index-funds");
        assert_eq!(done, 1);
        assert_eq!(quiz.as_deref(), Some(r#"{"q1":"c"}"#));
        assert_eq!(completed, Some(ts(t(2))), "the first completion is kept");
        assert_eq!(updated, ts(t(5)));
        assert_eq!(lessons_done(&db).expect("done"), ["index-funds"]);
    }

    fn paper_order(db: &Db, id: &str, status: &str) {
        db.execute_batch_for_test(&format!(
            "INSERT OR IGNORE INTO paper_accounts (id, starting_cash, cash, created_at, updated_at)
               VALUES ('acc', '10000', '10000', 'a', 'a');
             INSERT INTO paper_orders (id, account_id, draft_json, instrument_id, symbol, side,
                 quantity, order_type, time_in_force, status, created_at, updated_at)
               VALUES ('{id}', 'acc', '{{}}', 'vti', 'VTI', 'BUY', '1', 'MARKET', 'DAY',
                 '{status}', 'a', 'a');"
        ))
        .expect("paper order");
    }

    fn journal_trade(db: &Db, id: &str, money: &str, reason: &str, outcome: &str, orders: &str) {
        db.execute_batch_for_test(&format!(
            "INSERT INTO journal_entries (id, money, kind, reason, outcome, client_order_ids,
               created_at, updated_at)
             VALUES ('{id}', '{money}', 'trade', '{reason}', '{outcome}', '{orders}',
               '2026-11-01T00:00:00.000Z', '2026-11-01T00:00:00.000Z')"
        ))
        .expect("journal trade");
    }

    #[test]
    fn graduation_facts_start_empty() {
        let db = Db::open_in_memory().expect("open");
        assert_eq!(
            graduation_facts(&db).expect("facts"),
            GraduationFacts {
                plan_accepted: false,
                practice_fills: 0,
                practice_rebalance: false,
            }
        );
    }

    #[test]
    fn graduation_needs_an_accepted_plan_not_a_draft() {
        let db = Db::open_in_memory().expect("open");
        let draft =
            save_plan_draft(&db, r#"{"title":"A"}"#, PlanSource::Template, t(1)).expect("draft");
        assert!(!graduation_facts(&db).expect("facts").plan_accepted);
        accept_plan_version(&db, draft.version, draft.created_at, t(2)).expect("accept");
        assert!(graduation_facts(&db).expect("facts").plan_accepted);
        // A new draft on top keeps the accepted plan.
        save_plan_draft(&db, r#"{"title":"B"}"#, PlanSource::User, t(3)).expect("draft");
        assert!(graduation_facts(&db).expect("facts").plan_accepted);
    }

    #[test]
    fn graduation_counts_each_filled_practice_order_once() {
        let db = Db::open_in_memory().expect("open");
        paper_order(&db, "pp-1", "filled");
        paper_order(&db, "pp-2", "open");
        paper_order(&db, "pp-3", "cancelled");
        paper_order(&db, "pp-4", "rejected");
        assert_eq!(graduation_facts(&db).expect("facts").practice_fills, 1);
        // The journal knows pp-1 too (counted once) and pp-9, from before a practice reset.
        journal_trade(&db, "j1", "practice", "plan", "filled", r#"["pp-1"]"#);
        journal_trade(&db, "j2", "practice", "plan", "filled", r#"["pp-9"]"#);
        // Not filled, real money, or a note: not counted.
        journal_trade(&db, "j3", "practice", "plan", "submitted", r#"["pp-8"]"#);
        journal_trade(&db, "j4", "real", "plan", "filled", r#"["ip-1"]"#);
        assert_eq!(graduation_facts(&db).expect("facts").practice_fills, 2);
        paper_order(&db, "pp-5", "filled");
        assert_eq!(graduation_facts(&db).expect("facts").practice_fills, 3);
    }

    #[test]
    fn graduation_prefers_the_ledger_and_counts_only_known_fills() {
        let db = Db::open_in_memory().expect("open");
        let fills = |db: &Db| graduation_facts(db).expect("facts").practice_fills;
        // The ledger says pp-1 was cancelled: the journal's "filled" doesn't count it.
        paper_order(&db, "pp-1", "cancelled");
        journal_trade(&db, "j1", "practice", "plan", "filled", r#"["pp-1"]"#);
        assert_eq!(fills(&db), 0);
        // A rebalance of three orders, filled, after a reset: only one of them is known filled.
        journal_trade(
            &db,
            "j2",
            "practice",
            "rebalancing",
            "filled",
            r#"["pp-2","pp-3","pp-4"]"#,
        );
        assert_eq!(fills(&db), 1);
        // One of an entry's orders is in the ledger and filled: that one counts, not another.
        paper_order(&db, "pp-5", "filled");
        journal_trade(
            &db,
            "j3",
            "practice",
            "plan",
            "filled",
            r#"["pp-5","pp-6"]"#,
        );
        assert_eq!(fills(&db), 2);
    }

    #[test]
    fn graduation_skips_a_journal_row_with_bad_order_ids() {
        let db = Db::open_in_memory().expect("open");
        for (id, orders) in [
            ("bad-1", "[not json"),
            ("bad-2", r#"{"a":"pp-7"}"#),
            ("bad-3", r#""pp-8""#),
            ("bad-4", "[1,2]"),
            ("bad-5", ""),
        ] {
            journal_trade(&db, id, "practice", "rebalancing", "filled", orders);
        }
        let facts = graduation_facts(&db).expect("facts");
        assert_eq!((facts.practice_fills, facts.practice_rebalance), (0, false));
        journal_trade(
            &db,
            "j1",
            "practice",
            "rebalancing",
            "filled",
            r#"["pp-1"]"#,
        );
        let facts = graduation_facts(&db).expect("facts");
        assert_eq!((facts.practice_fills, facts.practice_rebalance), (1, true));
    }

    #[test]
    fn graduation_rebalance_needs_a_filled_practice_rebalancing_trade() {
        let db = Db::open_in_memory().expect("open");
        let rebalance = |db: &Db| graduation_facts(db).expect("facts").practice_rebalance;
        paper_order(&db, "pp-1", "filled");
        journal_trade(&db, "j1", "practice", "plan", "filled", r#"["pp-1"]"#);
        journal_trade(&db, "j2", "real", "rebalancing", "filled", r#"["ip-1"]"#);
        paper_order(&db, "pp-2", "open");
        journal_trade(
            &db,
            "j3",
            "practice",
            "rebalancing",
            "submitted",
            r#"["pp-2"]"#,
        );
        assert!(!rebalance(&db), "wrong reason, real money, or not filled");
        // The ledger filled it before the journal caught up.
        db.execute_batch_for_test("UPDATE paper_orders SET status = 'filled' WHERE id = 'pp-2'")
            .expect("fill");
        assert!(rebalance(&db));

        let db = Db::open_in_memory().expect("open");
        // After a practice reset the ledger is empty, but the journal kept the fill.
        journal_trade(
            &db,
            "j1",
            "practice",
            "rebalancing",
            "filled",
            r#"["pp-1","pp-2"]"#,
        );
        assert!(rebalance(&db));
    }
}
