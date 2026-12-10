//! Local SQLite database owned by the Rust core (docs/DB_SCHEMA.md). The webview never
//! touches it. Never store the API key, passphrase or raw `Authorization` headers here.
//!
//! All functions are synchronous; call them from async code via
//! `tokio::task::spawn_blocking`.

use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::error::AppError;

/// Embedded migrations, applied in order. Never edit an applied one; add a new file.
const MIGRATIONS: &[(i32, &str)] = &[
    (1, include_str!("../migrations/0001_init.sql")),
    (2, include_str!("../migrations/0002_pending_send.sql")),
];

/// Unknown-order rows in these final states are pruned after this many days.
const UNKNOWN_ORDER_RETENTION_DAYS: i64 = 30;
/// Option instruction rows are kept this long.
const INSTRUCTION_RETENTION_DAYS: i64 = 365;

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

    /// Runs raw SQL (tests only, e.g. to simulate an unreadable table).
    #[cfg(test)]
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

fn parse_ts(s: &str) -> Result<DateTime<Utc>, AppError> {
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
});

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
    let moved = db.conn()?.execute(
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
// Key/value and pruning
// ---------------------------------------------------------------------------------------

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
/// (`pending_send`, `checking`, `not_found`) and the audit log are kept forever. Called
/// once at startup (`lib.rs`, on a blocking thread).
pub fn prune(db: &Db, now: DateTime<Utc>) -> Result<(), AppError> {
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
    if removed_orders + removed_instructions > 0 {
        tracing::info!(
            removed_orders,
            removed_instructions,
            "pruned local database"
        );
    }
    Ok(())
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

    fn user_version(db: &Db) -> i32 {
        db.conn()
            .expect("conn")
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .expect("pragma")
    }

    #[test]
    fn migrations_set_user_version_and_rerun_is_a_no_op() {
        let db = Db::open_in_memory().expect("open");
        assert_eq!(user_version(&db), 2);
        migrate(&mut db.conn().expect("conn")).expect("second migrate");
        assert_eq!(user_version(&db), 2);
        kv_set(&db, "k", "v").expect("tables still usable");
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
        migrate(&mut db.conn().expect("conn")).expect("to v2");
        assert_eq!(user_version(&db), 2);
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
}
