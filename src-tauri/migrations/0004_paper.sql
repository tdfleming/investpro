-- InvestPro local database, version 4 (docs/DB_SCHEMA.md § 0004_paper.sql).
-- The practice (paper) ledger (N2). Fills, cash and positions change in one transaction
-- (src/paper/ledger.rs). Nothing here is ever sent to ClearStreet (SAFETY.md N-9).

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
