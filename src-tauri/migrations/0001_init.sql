-- InvestPro local database, version 1 (docs/DB_SCHEMA.md).
-- Timestamps: TEXT RFC 3339 UTC with milliseconds (2026-11-23T14:01:15.123Z).
-- Money/quantities: TEXT decimal strings. Booleans: INTEGER 0/1.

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
  status                TEXT NOT NULL,          -- API PositionInstructionStatus, or 'REJECTED' / 'UNKNOWN'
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
-- Keys used: 'last_expiry_reminder_date' (YYYY-MM-DD)
