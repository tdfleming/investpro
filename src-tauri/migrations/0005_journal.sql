-- InvestPro local database, version 5 (docs/DB_SCHEMA.md § 0005_journal.sql).
-- The Guided journal (N3-04). Trade entries are written by Rust at submit (after the
-- native dialog was confirmed, before the request); free notes by `journal_add`. Never
-- deleted (a paper reset keeps practice entries). Nothing secret is stored here.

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
