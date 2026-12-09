# InvestPro: local database

One SQLite file, owned by the Rust core (`src-tauri/src/db.rs`, crate `rusqlite` with the
`bundled` feature). The webview never touches it.

- Path: `<app_data_dir>/investpro.sqlite3` (`app.path().app_data_dir()`), created with
  `0600` permissions on Unix.
- Open once at startup; wrap in `Arc<Mutex<Connection>>` (low traffic; no pool needed).
  Run DB work in `tokio::task::spawn_blocking`.
- Pragmas on open: `journal_mode=WAL`, `foreign_keys=ON`, `busy_timeout=5000`.
- **Never store**: the API key, the passphrase, full account numbers beyond the numeric
  `account_id` the API returns, or raw `Authorization` headers.
- Timestamps: TEXT, RFC 3339 UTC (`2026-11-23T14:01:15.123Z`). Money/quantities: TEXT
  decimal strings. Booleans: INTEGER 0/1.

## Migrations

Files in `src-tauri/migrations/NNNN_name.sql`, embedded with `include_str!`, applied in
order inside a transaction at startup. Track with `PRAGMA user_version` (set to the last
applied number). Never edit an applied migration; add a new one.

## `0001_init.sql`

```sql
-- Orders whose submit outcome is unknown (SAFETY.md §5)
CREATE TABLE unknown_orders (
  client_order_id   TEXT PRIMARY KEY,           -- ip-<uuidv7>
  account_id        INTEGER NOT NULL,
  draft_json        TEXT NOT NULL,              -- OrderDraft that produced it
  request_json      TEXT NOT NULL,              -- exact NewOrderRequest sent
  summary           TEXT NOT NULL,              -- "SELL 10 SPY LMT 575.00 GTC · CLOSE"
  state             TEXT NOT NULL CHECK (state IN ('checking','found','not_found','dismissed','resubmitted')),
  attempts          INTEGER NOT NULL DEFAULT 0,
  broker_order_id   TEXT,                       -- set when found
  last_error        TEXT,
  created_at        TEXT NOT NULL,
  updated_at        TEXT NOT NULL
);
CREATE INDEX idx_unknown_orders_state ON unknown_orders(state);

-- Every option instruction we sent, including rejections (only returned by POST)
CREATE TABLE option_instructions (
  client_instruction_id TEXT PRIMARY KEY,       -- ipi-<uuidv7>
  account_id            INTEGER NOT NULL,
  instrument_id         TEXT NOT NULL,
  osi_symbol            TEXT NOT NULL,          -- exact, padded
  instruction_type      TEXT NOT NULL CHECK (instruction_type IN ('EXERCISE','DO_NOT_EXERCISE','CONTRARY_EXERCISE')),
  quantity              TEXT NOT NULL,
  status                TEXT NOT NULL,          -- API PositionInstructionStatus, or 'REJECTED' / 'UNKNOWN' / 'PENDING_SEND' (P6-04)
  broker_instruction_id TEXT,
  rejection_reason      TEXT,
  rejection_description TEXT,
  request_id            TEXT,
  created_at            TEXT NOT NULL,
  updated_at            TEXT NOT NULL
);

-- Client-side alert rules (PLAN.md §6.9)
CREATE TABLE alert_rules (
  id              TEXT PRIMARY KEY,             -- uuid
  instrument_id   TEXT,                          -- null for portfolio-level rules
  symbol          TEXT,
  kind            TEXT NOT NULL CHECK (kind IN ('price_above','price_below','pct_move','position_pnl_above','position_pnl_below')),
  value           TEXT NOT NULL,                 -- decimal string (price, % as "5" for 5%, or money)
  repeat          TEXT NOT NULL CHECK (repeat IN ('once','every_time')),
  enabled         INTEGER NOT NULL DEFAULT 1,
  last_fired_at   TEXT,
  last_value      TEXT,                          -- value that fired it
  created_at      TEXT NOT NULL,
  updated_at      TEXT NOT NULL
);

-- Append-only audit trail of gated actions (SAFETY.md S-16). Never UPDATE except to
-- fill outcome columns of the row this process just inserted; never DELETE.
CREATE TABLE audit_log (
  id              INTEGER PRIMARY KEY AUTOINCREMENT,
  at              TEXT NOT NULL,
  account_id      INTEGER,
  action          TEXT NOT NULL CHECK (action IN (
                    'preview','submit_started','submit_finished','replace','cancel','cancel_all',
                    'instruction','live_on','live_off','dialog_declined','reconcile','key_connected','key_forgotten')),
  token           TEXT,                          -- preview token, if any
  client_ids      TEXT,                          -- JSON array of client order/instruction ids
  summary         TEXT,                          -- human-readable lines
  outcome         TEXT,                          -- 'ok' | 'rejected' | 'unknown' | 'error' | 'declined'
  request_id      TEXT,
  detail_json     TEXT                           -- redacted response/error detail
);
CREATE INDEX idx_audit_at ON audit_log(at);

-- Small key/value store for non-secret Rust-side state (not user settings)
CREATE TABLE kv (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
-- Keys used (expiry reminders, P6-05, per account):
--   'last_expiry_reminder_date:{account_id}'  New York date (YYYY-MM-DD) whose check
--                                             finished with every contract priced
--   'expiry_reminded:{account_id}'            {"date":"YYYY-MM-DD","symbols":["<OSI>",…]}
--                                             contracts already notified that day
-- The old account-less 'last_expiry_reminder_date' row (if any) is ignored.
```

## `0002_pending_send.sql`

Rebuilds `unknown_orders` (SQLite can't alter a `CHECK`) with one more state:

```sql
state TEXT NOT NULL CHECK (state IN ('pending_send','checking','found','not_found','dismissed','resubmitted'))
```

`pending_send`: written for **every** order of a batch, in one transaction, right before
`POST /orders` (after the `submit_started` audit row; if the write fails nothing is sent).
These rows are never listed (`order-update.unknown`, `list_orders`) and never reconciled.
When the response is mapped: accepted and rejected orders' rows are **deleted** (their
outcome is known), unknown orders' rows become `checking` and reconciliation starts. At app
start every remaining `pending_send` row (the app stopped during the request) becomes
`checking` (`recover_pending_sends`) and is reconciled once the session connects.

### `alert_rules` as built (Phase 5, P5-03)

No migration was needed: the table is in `0001_init.sql`. `value` is stored as the
canonical decimal string (`rust_decimal` `to_string()`, scale kept: `"215.00"`).
`last_fired_at` uses the same RFC 3339 millisecond format as every other timestamp.
`mark_alert_fired` also disables `once` rules in the same statement. The `every_time`
hysteresis flag ("armed") is **not** stored: it lives in memory in `alerts.rs`, and at app
start a rule with a `last_fired_at` starts disarmed (see IPC.md `commands/alerts.rs`).

## Where other data lives

| Data | Where |
|---|---|
| API key | OS keychain via `keyring` (service `com.investpro.app`, user `clearstreet-api-key`); Linux fallback file `<app_data_dir>/key.enc` (Argon2id + XChaCha20-Poly1305, 0600) |
| User settings (`Settings` in `IPC.md`) | `tauri-plugin-store`, file `settings.json` |
| Live trading flag | memory only |
| Preview tokens / stored batches | memory only (`HashMap<String, StoredBatch>` behind a `Mutex`), swept every 10 s |
| Watchlists, saved screeners | ClearStreet (server side) |
| Logs | `<app_log_dir>/investpro.log`, rotated daily, keep 7 files; key and `Authorization` redacted |

## Retention
- `audit_log`: keep forever (it's small). Settings has no "clear" for it in v1.
- `unknown_orders`: rows in `found`/`dismissed`/`resubmitted` older than 30 days are
  deleted at startup (`db::prune`, on a blocking thread; a failure is only logged). Rows in
  `pending_send`/`checking`/`not_found` are never pruned.
- `option_instructions`: keep 1 year.

## Rust API (`db.rs`)

Implement these functions (one file, plain SQL, each with a unit test using an in-memory
DB `Connection::open_in_memory()` + migrations):

```rust
pub fn open(path: &Path) -> Result<Db, AppError>;
pub fn migrate(conn: &mut Connection) -> Result<(), AppError>;

pub fn insert_unknown_order(db: &Db, row: &UnknownOrder) -> Result<(), AppError>;
pub fn insert_unknown_orders(db: &Db, rows: &[UnknownOrder]) -> Result<(), AppError>; // all or none
pub fn delete_pending_sends(db: &Db, client_order_ids: &[String]) -> Result<usize, AppError>;
pub fn recover_pending_sends(db: &Db, now: DateTime<Utc>) -> Result<usize, AppError>; // app start
pub fn update_unknown_order_state(db: &Db, client_order_id: &str, state: UnknownState,
                                  broker_order_id: Option<&str>, attempts: u32) -> Result<(), AppError>;
pub fn list_unknown_orders(db: &Db, states: &[UnknownState]) -> Result<Vec<UnknownOrder>, AppError>;
pub fn get_unknown_order(db: &Db, client_order_id: &str) -> Result<Option<UnknownOrder>, AppError>;
// Moves a row only if its current state is in `from`; returns whether it changed (P3-07).
pub fn transition_unknown_order(db: &Db, client_order_id: &str, from: &[UnknownState],
                                to: UnknownState, broker_order_id: Option<&str>, attempts: u32,
                                last_error: Option<&str>) -> Result<bool, AppError>;

pub fn insert_instruction(db: &Db, row: &OptionInstructionRow) -> Result<(), AppError>;
pub fn update_instruction(db: &Db, client_instruction_id: &str, status: &str,
                          broker_id: Option<&str>, rejection: Option<(&str, &str)>) -> Result<(), AppError>;
pub fn list_instructions(db: &Db, account_id: i64) -> Result<Vec<OptionInstructionRow>, AppError>;
// P6-04 (no schema change; `status` is free text):
pub const INSTRUCTION_PENDING_SEND: &str = "PENDING_SEND"; // written before the POST
pub const INSTRUCTION_UNKNOWN: &str = "UNKNOWN";           // outcome not determined
pub fn settle_instruction(db: &Db, client_instruction_id: &str, status: &str,
                          broker_id: Option<&str>, rejection: Option<(&str, &str)>,
                          request_id: Option<&str>) -> Result<(), AppError>;
pub fn delete_unsent_instruction(db: &Db, client_instruction_id: &str) -> Result<bool, AppError>; // only PENDING_SEND
pub fn recover_pending_instructions(db: &Db, now: DateTime<Utc>) -> Result<usize, AppError>; // app start: PENDING_SEND → UNKNOWN

pub fn list_alerts(db: &Db) -> Result<Vec<AlertRule>, AppError>;
pub fn upsert_alert(db: &Db, rule: &AlertRule) -> Result<(), AppError>;
pub fn delete_alert(db: &Db, id: &str) -> Result<(), AppError>;
pub fn mark_alert_fired(db: &Db, id: &str, at: &str, value: &str) -> Result<(), AppError>;

pub fn audit(db: &Db, entry: &AuditEntry) -> Result<i64, AppError>;           // returns row id
pub fn audit_outcome(db: &Db, id: i64, outcome: &str, request_id: Option<&str>,
                     detail_json: Option<&str>) -> Result<(), AppError>;

pub fn kv_get(db: &Db, key: &str) -> Result<Option<String>, AppError>;
pub fn kv_set(db: &Db, key: &str, value: &str) -> Result<(), AppError>;
pub fn prune(db: &Db, now: DateTime<Utc>) -> Result<(), AppError>;
```
