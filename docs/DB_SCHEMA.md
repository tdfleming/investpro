# InvestPro: local database

One SQLite file, owned by the Rust core (`src-tauri/src/db.rs`, crate `rusqlite` with the
`bundled` feature). The webview never touches it.

- Path: `<app_data_dir>/investpro.sqlite3` in the `prod` build and
  `<app_data_dir>/investpro-mock.sqlite3` in the mock build (`config::DB_FILE`, decided
  2026-12-10: mock data must never show in the live app) (`app.path().app_data_dir()`), created with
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

## Novice redesign migrations (N-phases)

**Status: `0003` as built (N1-02); `0004` as built (N2-01); `0005` as built (N3-04, `user_version` = 5); `0006` as built (N4-02, `user_version` = 6); `0007` as built (N5-06, `user_version` = 7); `0008` as built (N6-01, `user_version` = 8).** Each file
lands with the phase in brackets (`TASKS.md` § Novice redesign). Numbering continues from
`0002`; `PRAGMA user_version` follows the file number as today. Same rules: TEXT
timestamps (RFC 3339 UTC), TEXT decimal strings for money/quantity/percent, INTEGER 0/1
booleans, nothing secret (the Anthropic key is never stored here either, SAFETY.md C-1).

### `0003_guided_foundations.sql` (N1): as built (N1-02)

```sql
-- One row: the "About you" answers (UI_SPEC §10.2). Not an account; no personal identity.
CREATE TABLE investor_profile (
  id            INTEGER PRIMARY KEY CHECK (id = 1),
  profile_json  TEXT NOT NULL,                 -- InvestorProfileInput (IPC.md)
  risk_score    INTEGER NOT NULL CHECK (risk_score BETWEEN 0 AND 100),
  updated_at    TEXT NOT NULL
);

-- Versioned plans. At most one 'draft' and one 'accepted' at a time (enforced in db.rs).
CREATE TABLE plan_versions (
  version       INTEGER PRIMARY KEY,           -- 1, 2, …
  status        TEXT NOT NULL CHECK (status IN ('draft','accepted','superseded')),
  plan_json     TEXT NOT NULL,                 -- PlanInput (IPC.md); limits as decimal strings
  source        TEXT NOT NULL CHECK (source IN ('template','coach','user')),
  created_at    TEXT NOT NULL,
  accepted_at   TEXT
);
CREATE INDEX idx_plan_versions_status ON plan_versions(status);

-- Local daily closes (NOVICE_REDESIGN §8): the API has no price history.
CREATE TABLE daily_closes (
  instrument_id TEXT NOT NULL,
  date          TEXT NOT NULL,                 -- New York trading date YYYY-MM-DD
  close         TEXT NOT NULL,                 -- decimal string
  source        TEXT NOT NULL CHECK (source IN ('last_trade','previous_close')),
  recorded_at   TEXT NOT NULL,
  PRIMARY KEY (instrument_id, date)
);
```

Then `audit_log` is rebuilt (SQLite can't alter a `CHECK`; same pattern as `0002`, ids
copied unchanged, the index recreated) with these extra `action` values, added once for
all N-phases: `'mode_change'` (any mode/money change; `summary` "guided/practice →
guided/real"), `'guided_ack'` (the N-5 acknowledgment dialog: outcome `ok`/`declined`; as built, one row
per answer in `submit_batch` and `paper_submit`, practice with no account id; the
acknowledgment's safe button no longer writes `dialog_declined`),
`'coach_key_set'`, `'coach_key_forgotten'`, `'paper_reset'`. Paper orders are not audited
here (no real money; they are in `paper_orders`).

As built: the rebuild also carries the `AUTOINCREMENT` high-water mark (`sqlite_sequence`)
over to the new table, so an id is never reused even if the highest one was missing from
the table. `db::AuditAction` gained `ModeChange`, `GuidedAck`, `CoachKeySet`,
`CoachKeyForgotten`, `PaperReset`. `db.rs` behaviour (functions listed under § Rust API):
- `save_investor_profile` upserts the single `id = 1` row; `risk_score` outside 0–100 is
  refused before the write.
- `save_plan_draft` replaces the current draft **in place** (same `version`, `created_at`
  = now) or, without one, inserts `MAX(version) + 1`. `accept_plan_version` runs in one
  transaction (accepted → `superseded`, draft → `accepted` + `accepted_at`); a version
  that isn't the draft is `blocked` and nothing changes. A superseded row keeps its
  `accepted_at`.
- `upsert_daily_closes` writes a batch in one transaction. The official close is
  authoritative: a `previous_close` row replaces an existing row for the same instrument
  and date, **including a `last_trade` row** (so an after-hours last trade recorded after
  16:15 is corrected by the next day's official close); a `last_trade` row never replaces
  an existing row. (Changed N1 integration: previous_close replaces last_trade (user
  default 2026-12-10); before, a `last_trade` row was never replaced.) `close` is `Decimal::to_string()` (scale
  kept). `prune_daily_closes(today)` deletes `date < today − 400 days`; `db::prune` at
  startup calls it with the UTC date.
- As built (N1-04): the JSON columns are written only by `guided/plan.rs`, after
  validation. `investor_profile.profile_json` = `InvestorProfileInput` (camelCase, `goals`
  sorted; `riskScore` / `updatedAt` are the row's columns, not in the JSON).
  `plan_versions.plan_json` = the validated `PlanInput` (camelCase, trimmed title,
  normalised percent strings, `wontDo` sorted); `plan_versions.source` mirrors
  `PlanInput.source` and wins when they differ on read. Plan health takes the current
  money from the mode service (`ModeService::current`, which owns `kv` `mode_state`; as
  changed in the N1 integration, plan health no longer reads that key itself), and reads `unknown_orders`
  (`checking` / `not_found` for the selected account) and counts `daily_closes` per held
  instrument over the 400-day window.

New `kv` keys: `mode_state` (`{"mode":"guided","money":"practice","lastGuidedMoney":"practice","proUnlockedAt":null}`),
`pro_check_passed_at` (RFC 3339), `daily_closes_last_run` (YYYY-MM-DD). `mode_state` and `pro_check_passed_at` as built N1-03 (`mode.rs`; `proUnlockedAt` is RFC 3339 when set). Review fixes (N1): `ModeState.epoch` is memory only (starts at 0 each run), never in `kv`. With no `mode_state` row, the first-run choice is saved at once: an install with any `audit_log` row gets `{"mode":"pro","money":"real","lastGuidedMoney":"practice","proUnlockedAt":"<now>"}`, a new one the Guided default above. Each `plan_save_draft` gives the draft a strictly later `created_at` (previous + 1 ms if needed), which `plan_accept` compares.

`daily_closes` recorder (`history.rs`): instruments = holdings (real and paper),
watchlist items, the accepted plan's core funds; once per New York trading day after
16:15 ET (or at the next start), one chunked snapshot read; writes `last_trade.price` for
`session.ohlv_date` (`source = 'last_trade'`) and back-fills the previous trading day from
`session.previous_close` (`source = 'previous_close'`); the official `previous_close`
replaces that day's `last_trade` row, never the reverse (previous_close replaces
last_trade (user default 2026-12-10)). Pruned to 400 days.

As built (N1-06, `src-tauri/src/history.rs`, `DailyCloseRecorder`):
- Fed by the portfolio poller (so it runs only while connected). A run's *target day* is
  today once it is a trading day and 16:15 New York time has passed, else the previous
  trading day; a run is due while `kv` `daily_closes_last_run` is older than the target
  day (missed days are caught up at the next start). After a run the key holds the
  target day; a poll with nothing due makes no request.
- Trading days: Saturday/Sunday locally; other dates via `GET
  /v1/calendars/market-hours?market=us_equities&date=YYYY-MM-DD` (`status.day_type`
  `TRADING_DAY`/`EARLY_CLOSE` = trading, `HOLIDAY`/`WEEKEND` = not), cached per date.
- Instruments: the selected account's held stocks/funds (non-zero quantity; options and
  cash left out), every watchlist item (`GET /v1/watchlists` + each list), plus an
  injected extra-ids input. As built (N1 integration): the extra ids are the broad-fund
  ("core fund") instrument ids that resolved, taken from the `learn::BroadFunds` cache
  only (`history::broad_fund_extra_ids` → `BroadFunds::resolved_ids`; funds with a `null`
  id skipped). It never starts a lookup of its own (no extra API calls), so it is empty
  until plan health or `guided_broad_funds` has resolved the list in this run. Practice
  holdings join in N2. UUIDs only, de-duplicated.
- One snapshot read in chunks of 100 ids. `last_trade.price` is written for `ohlv_date`
  **only** when the run is on that New York date at or after 16:15 (a catch-up run the
  next morning would otherwise store a pre-market print). `previous_close` is written for
  the trading day before `ohlv_date` and replaces that day's `last_trade` row if there is
  one (official close wins). Snapshots without `ohlv_date` (indexes) or with a
  price ≤ 0 add nothing.
- Any failure (calendar, watchlists, snapshot, database) marks nothing done; the next
  poll retries, at most every 5 minutes. Read-only: only `get_json`.

### `0004_paper.sql` (N2): as built (N2-01)

```sql
CREATE TABLE paper_accounts (
  id            TEXT PRIMARY KEY,              -- uuid v7; one row per install
  starting_cash TEXT NOT NULL,
  cash          TEXT NOT NULL,
  reset_count   INTEGER NOT NULL DEFAULT 0,
  created_at    TEXT NOT NULL,
  updated_at    TEXT NOT NULL
);

CREATE TABLE paper_orders (
  id            TEXT PRIMARY KEY,              -- pp-<uuidv7> (never sent anywhere)
  account_id    TEXT NOT NULL REFERENCES paper_accounts(id) ON DELETE CASCADE,
  draft_json    TEXT NOT NULL,                 -- OrderDraft
  instrument_id TEXT NOT NULL,
  symbol        TEXT NOT NULL,
  side          TEXT NOT NULL CHECK (side IN ('BUY','SELL')),
  quantity      TEXT NOT NULL,
  order_type    TEXT NOT NULL CHECK (order_type IN ('LIMIT','MARKET')),
  limit_price   TEXT,
  time_in_force TEXT NOT NULL CHECK (time_in_force IN ('DAY','GOOD_TILL_CANCEL')),
  status        TEXT NOT NULL CHECK (status IN ('open','filled','cancelled','expired','rejected')),
  reject_reason TEXT,
  guided_plan_id TEXT,
  created_at    TEXT NOT NULL,
  updated_at    TEXT NOT NULL
);
CREATE INDEX idx_paper_orders_status ON paper_orders(status);

CREATE TABLE paper_fills (
  id            TEXT PRIMARY KEY,              -- uuid v7
  order_id      TEXT NOT NULL REFERENCES paper_orders(id) ON DELETE CASCADE,
  account_id    TEXT NOT NULL REFERENCES paper_accounts(id) ON DELETE CASCADE,
  instrument_id TEXT NOT NULL,
  symbol        TEXT NOT NULL,
  side          TEXT NOT NULL CHECK (side IN ('BUY','SELL')),
  quantity      TEXT NOT NULL,
  price         TEXT NOT NULL,                 -- the snapshot ask (buy) / bid (sell) used
  at            TEXT NOT NULL
);
CREATE INDEX idx_paper_fills_at ON paper_fills(at);

-- Derived from fills, kept for speed; rebuilt from paper_fills if they disagree.
CREATE TABLE paper_positions (
  account_id    TEXT NOT NULL REFERENCES paper_accounts(id) ON DELETE CASCADE,
  instrument_id TEXT NOT NULL,
  symbol        TEXT NOT NULL,
  quantity      TEXT NOT NULL,                 -- > 0 (practice never goes short, N-2)
  avg_price     TEXT NOT NULL,                 -- average cost, like Position.avg_price
  updated_at    TEXT NOT NULL,
  PRIMARY KEY (account_id, instrument_id)
);
```

Fills, cash and positions change in **one transaction**. Reset deletes the account's
orders, fills and positions and sets `cash = starting_cash` in one transaction.

As built (N2-01, `src-tauri/src/paper/ledger.rs`; SQL owned by the ledger through
`Db::with_transaction`):
- `fill_order` fills an `open` order in full at the given price and, in one transaction,
  writes the fill, sets the order `filled`, changes the cash and upserts the position
  (deleted when a sell takes it to zero). A buy costing more than the cash, or a sell of
  more than the position holds, sets the order `rejected` with a `reject_reason` instead
  and changes nothing else, so cash never goes below zero and practice never goes short.
- Buy cost is rounded **up** to the cent and sell proceeds **down** to the cent; no fees.
  `avg_price` is the quantity-weighted average cost, rounded to 8 places; a sell leaves it
  unchanged.
- `place_order` writes an `open` order (id `pp-<uuidv7>`) after the ledger's own checks:
  quantity > 0, limit price > 0 for LIMIT and none for MARKET, and a SELL no larger than
  the position minus other open SELLs.
- `reset_account(starting_cash)` also sets `starting_cash` (IPC `paper_reset_account`
  takes one) and adds 1 to `reset_count`. The `paper_reset` audit row is the command's job
  (N2-02).

### `0005_journal.sql` (N3): as built (N3-04)

```sql
CREATE TABLE journal_entries (
  id               TEXT PRIMARY KEY,           -- uuid v7
  money            TEXT NOT NULL CHECK (money IN ('practice','real')),
  kind             TEXT NOT NULL CHECK (kind IN ('trade','note')),
  account_id       INTEGER,                    -- real: ClearStreet account id; practice: NULL
  instrument_id    TEXT,
  symbol           TEXT,
  side             TEXT CHECK (side IN ('BUY','SELL')),
  reason           TEXT,                       -- TradeReason (IPC.md)
  reason_note      TEXT,
  note             TEXT,
  facts_json       TEXT NOT NULL DEFAULT '[]', -- PretradeFact[] at the time (immutable)
  coach_summary    TEXT,                       -- plain text of the coach check, if any
  price_at_time    TEXT,
  quantity         TEXT,
  estimated_amount TEXT,
  plan_version     INTEGER,
  client_order_ids TEXT NOT NULL DEFAULT '[]', -- JSON array: ip-… or pp-…
  broker_order_ids TEXT NOT NULL DEFAULT '[]', -- JSON array: ClearStreet order ids (real; to see fills)
  outcome          TEXT CHECK (outcome IN ('submitted','not_sent','cancelled','filled','unknown')),
  outcome_note     TEXT,
  created_at       TEXT NOT NULL,
  updated_at       TEXT NOT NULL
);
CREATE INDEX idx_journal_created ON journal_entries(created_at);
CREATE INDEX idx_journal_instrument ON journal_entries(instrument_id);
```

A trade entry is inserted at submit (after the native dialog was confirmed, before the
request) with outcome `submitted`, then updated from the submit result / reconciliation
(`filled` once an execution for the client id is seen). `journal_update` may change only
`note` and `outcome_note`. Never deleted (a paper reset keeps practice entries).

A free note (kind `note`) has `account_id` NULL with real money too, so free notes are shared
between the user's real accounts, on the Journal screen and in what the coach can read
(SAFETY.md §9.4). Trade entries belong to their account.

As built (N3-04; SQL in `db.rs`, typed view and services in `src-tauri/src/guided/journal.rs`):
- **Added column `broker_order_ids`** (not in the plan above): executions carry
  ClearStreet's order id, not our client id, so fills are matched on the ids learned from
  the submit answer (accepted orders), from reconciliation (`found`) or from the open-orders
  list. Internal only (not in IPC `JournalEntry`).
- Functions: `insert_journal_entry`, `get_journal_entry`, `list_journal_entries`
  (`JournalQuery`: money, instrument, `from` ≤ `created_at` < `to`, keyset cursor
  `id < before_id`, newest first by id, uuid v7), `update_journal_text` (only `note` /
  `outcome_note`), `set_journal_outcome` (conditional: only from the listed outcomes, so a
  late result never overrides a final one; merges broker ids), `journal_trades_waiting`.
  Enums `JournalMoney`, `JournalKind`, `JournalOutcome`.
- Outcomes: written `submitted`. Real: after the response (before reconciliation starts)
  all accepted → `submitted`, all rejected → `not_sent`, any unknown → `unknown`; an
  entry written but never sent (audit row or `pending_send` rows couldn't be written) →
  `not_sent`. `db::transition_unknown_order` to `found` moves a linked `unknown` (or
  `submitted`) entry to `submitted` with the broker id; `not_found` / dismissed leave it
  `unknown` (nothing is retried). `db::recover_pending_sends` (app start) turns a
  `submitted` entry whose order is still `pending_send` into `unknown`, and then (review
  fix 4) a real `submitted` entry that has no broker id, no `unknown_orders` row (any
  state) and no **finished** `submit_started` / `submit_finished` audit row naming one of
  its client ids (from a day before the entry on) into `not_sent`: the app stopped after
  the entry was written and before the audit row was finished or `pending_send` was
  written, so nothing was sent. The orders
  poller's `order-update` (`guided::journal::on_order_update`, a blocking task) learns
  broker ids from open orders and sets `filled` once an execution of one of the entry's
  orders is seen. That rescan (and the practice sync's) is bounded:
  `journal_trades_waiting(…, since, max)` reads only entries created in the last
  `WAITING_RESCAN_DAYS` (30) days, newest first, at most `WAITING_RESCAN_MAX` (200); an
  older entry keeps its last outcome. Real `cancelled` isn't detected yet (a cancelled or expired real order
  stays `submitted`; detecting it needs a closed-orders read). Practice: the paper engine
  calls `journal::sync_practice` after a submit, a cancel and a sweep that changed
  anything: any order filled → `filled`; none open: all rejected → `not_sent`, else
  `cancelled` (cancelled/expired); an entry whose orders aren't in the ledger yet is left
  alone.
- Migration test `migration_5_keeps_v4_rows_and_adds_the_journal` (from `user_version` 4).

### `0006_coach.sql` (N4)

```sql
-- Cached coach answers (SAFETY.md C-9: nothing partial or refused is cached).
CREATE TABLE coach_cache (
  cache_key      TEXT PRIMARY KEY,             -- sha256(route|prompt_version|model|input_hash|as_of_date)
  route          TEXT NOT NULL,
  prompt_version TEXT NOT NULL,
  model          TEXT NOT NULL,
  input_hash     TEXT NOT NULL,                -- sha256 of the canonical request data (not the prompt text)
  as_of_date     TEXT NOT NULL,                -- New York date the answer is for
  answer_json    TEXT NOT NULL,                -- CoachAnswer
  feedback       TEXT CHECK (feedback IN ('up','down')),
  feedback_note  TEXT,
  created_at     TEXT NOT NULL,
  expires_at     TEXT NOT NULL
);
CREATE INDEX idx_coach_cache_expires ON coach_cache(expires_at);

-- One row per API request (including each tool-loop round), for the spend meter.
CREATE TABLE coach_usage (
  id                    INTEGER PRIMARY KEY AUTOINCREMENT,
  at                    TEXT NOT NULL,
  month                 TEXT NOT NULL,         -- local calendar month "YYYY-MM"
  route                 TEXT NOT NULL,
  model                 TEXT NOT NULL,         -- response.model (the model billed)
  request_id            TEXT,                  -- Anthropic request-id header, for support
  input_tokens          INTEGER NOT NULL,
  output_tokens         INTEGER NOT NULL,
  cache_creation_tokens INTEGER NOT NULL DEFAULT 0,
  cache_read_tokens     INTEGER NOT NULL DEFAULT 0,
  cost_usd              TEXT NOT NULL,         -- Decimal, computed in Rust (PLAN.md §3 price table)
  stop_reason           TEXT NOT NULL,
  fallback              INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX idx_coach_usage_month ON coach_usage(month);
```

New `kv` keys: `coach_consent` (`{"version":2,"acceptedAt":"…"}` or `{"optedOut":true}`),
`coach_settings` (`CoachSettings` JSON). The key itself: keychain only (C-1). No prompt
or answer text is logged; `coach_usage` holds counts and cost only.

As built (N4-02):
- A `coach_usage` row is written before its request, with the worst-case cost, 0 tokens, the
  requested model and `stop_reason` `reserved`, then settled (SAFETY.md §9.4). A request that
  wasn't billed leaves no row.
- `stop_reason` is the API's (`end_turn`, `refusal`, …), or ours when the usage isn't known
  and `cost_usd` stays the worst case: `cancelled`, `timeout`, `connection_lost`,
  `interrupted`, `stream_error`, `bad_response`, `no_usage`, or `unsettled` (dropped, or the
  app stopped: `reserved` rows become this at startup). `none`: usage but no stop reason.
- Token counts are totals over `usage.iterations`. `request_id` stays NULL for now (the
  client doesn't return the header).
- `coach_cache` (as built, N4-03; `coach/cache.rs`): `as_of_date` is left out of the key of
  an answer that isn't about a day (`explain_term`, kept 30 days); the column then holds the
  New York day it was written. For all other answers except `company_summary`, `input_hash`
  also covers the kind of money, the account and the accepted plan version, so an answer is
  never served for another one. `explain_term` and `company_summary` hold nothing about the
  user, so one row serves every account and kind of money. `feedback` is not part of the answer: replacing a row clears it. A row that
  can't be parsed counts as missing.
- `coach_cache` feedback (as built, N4-04): a stored answer is rated in its own row, found by
  the `answerId` in `answer_json`. An `ask` answer isn't stored, so its rating gets a row of
  its own: `cache_key` `feedback:<answerId>`, empty `input_hash`, `answer_json`
  `{"answerId": …}` without any text, kept 30 days. No request has such a key.
- Migration test `migration_6_keeps_v5_rows_and_adds_the_coach_tables`.

### `0007_reason_tag.sql` (N5-06)

```sql
-- The coach's reading of reason_note when reason is 'other' (a TradeReason). NULL = no tag.
ALTER TABLE journal_entries ADD COLUMN reason_tag TEXT;
```

As built (N5-06): `set_journal_reason_tag` fills in an empty tag only, and only for a trade entry
with the reason `other` of the given money and account (`updated_at` moves too). Migration test
`migration_7_keeps_v6_rows_and_adds_the_reason_tag`.

### `0008_lessons.sql` (N6): as built (N6-01)

```sql
CREATE TABLE lesson_progress (
  lesson_id     TEXT PRIMARY KEY,              -- static lesson id, e.g. "index-funds"
  done          INTEGER NOT NULL DEFAULT 0 CHECK (done IN (0, 1)),
  quiz_json     TEXT,                          -- last answers: {"q1":"b",…}
  completed_at  TEXT,                          -- first time it was done
  updated_at    TEXT NOT NULL
);
```

As built (N6-01): one row per lesson, written by `learn_mark_done` (`db::save_lesson_attempt`,
an upsert). Every attempt replaces `quiz_json` with that attempt's answers, keeping only known
question ids with a known option id (anything else isn't stored). `done` never goes back to 0
(a later wrong attempt doesn't undo it) and `completed_at` keeps the first completion. Rows for
ids no shipped lesson has are ignored. `learn_graduation` reads `plan_versions` (a row with
status `accepted`), `paper_orders` and `journal_entries` (`db::graduation_facts`): filled
practice orders are the ledger's `filled` orders plus one per practice trade entry with outcome
`filled` whose orders the ledger doesn't have (so a practice reset doesn't lose them; an entry
is `filled` when any of its orders filled, so only one is known), each id counted once; the
ledger decides for any order it has; a practice rebalance is a practice trade entry with reason
`rebalancing` one of whose orders is `filled` in the ledger, or whose outcome is `filled` with
an order the ledger doesn't have. A row whose `client_order_ids` isn't a JSON array of strings
is skipped (N6 review). Migration test
`migration_8_keeps_v7_rows_and_adds_lesson_progress`.

### Retention (planned)
- `plan_versions`, `journal_entries`, `investor_profile`, `lesson_progress`: kept.
- `coach_cache`: rows past `expires_at` deleted at startup (`db::prune`).
- `coach_usage`: kept 24 months.
- `daily_closes`: 400 days (as built, N1-02: `db::prune` at startup, `prune_daily_closes`).
- Paper tables: until reset.

### Where the new non-SQLite data lives (planned)
| Data | Where |
|---|---|
| Anthropic API key | OS keychain (service `com.investpro.app`, user `anthropic-api-key`); Linux fallback `<app_data_dir>/anthropic-key.enc` (OQ-7) |
| Mode state | memory + `kv` `mode_state` |
| Paper preview tokens, Guided order plans, coach proposals, coach conversations | memory only |
| Glossary, lessons, broad-fund list, Pro knowledge check, risk questions | static files shipped with the app (`src-tauri/resources/`) |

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

// 0003 (N1-02). Rows: InvestorProfileRow { profile_json, risk_score: u8, updated_at },
// PlanVersionRow { version: i64, status: PlanStatus, plan_json, source: PlanSource,
// created_at, accepted_at }, CurrentPlans { accepted, draft },
// DailyClose { instrument_id, date: NaiveDate, close: Decimal, source: CloseSource, recorded_at }.
pub fn get_investor_profile(db: &Db) -> Result<Option<InvestorProfileRow>, AppError>;
pub fn save_investor_profile(db: &Db, row: &InvestorProfileRow) -> Result<(), AppError>;
pub fn save_plan_draft(db: &Db, plan_json: &str, source: PlanSource,
                       now: DateTime<Utc>) -> Result<PlanVersionRow, AppError>;
pub fn accept_plan_version(db: &Db, version: i64, now: DateTime<Utc>) -> Result<PlanVersionRow, AppError>;
pub fn get_plan_version(db: &Db, version: i64) -> Result<Option<PlanVersionRow>, AppError>;
pub fn get_current_plans(db: &Db) -> Result<CurrentPlans, AppError>;
pub fn list_plan_versions(db: &Db) -> Result<Vec<PlanVersionRow>, AppError>; // newest first
pub const DAILY_CLOSE_RETENTION_DAYS: i64 = 400;
pub fn upsert_daily_closes(db: &Db, rows: &[DailyClose]) -> Result<usize, AppError>; // all or none
pub fn get_daily_closes(db: &Db, instrument_id: &str, from: NaiveDate,
                        to: NaiveDate) -> Result<Vec<DailyClose>, AppError>; // inclusive, oldest first
pub fn prune_daily_closes(db: &Db, today: NaiveDate) -> Result<usize, AppError>;

// 0006 (N4-03). CacheRow is in coach/cache.rs.
pub fn get_coach_answer(db: &Db, cache_key: &str, now: DateTime<Utc>) -> Result<Option<CacheRow>, AppError>; // None once expired
pub fn put_coach_answer(db: &Db, row: &CacheRow) -> Result<(), AppError>; // replaces, clears feedback

// 0007 (N5-06)
pub fn journal_trades_of_orders(db: &Db, client_order_ids: &[String]) -> Result<Vec<JournalRow>, AppError>;
pub fn set_journal_reason_tag(db: &Db, id: &str, money: JournalMoney, account_id: Option<i64>,
                              tag: &str, now: DateTime<Utc>) -> Result<bool, AppError>; // true: changed
```
