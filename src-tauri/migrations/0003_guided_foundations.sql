-- InvestPro local database, version 3 (docs/DB_SCHEMA.md § 0003_guided_foundations.sql).
-- Novice redesign foundations (N1): the "About you" profile, versioned plans and local
-- daily closes. audit_log is rebuilt (SQLite can't change a CHECK in place) to allow the
-- actions every N-phase needs; ids are copied unchanged.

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

-- audit_log with the N-phase actions: mode_change, guided_ack, coach_key_set,
-- coach_key_forgotten, paper_reset.
CREATE TABLE audit_log_v3 (
  id              INTEGER PRIMARY KEY AUTOINCREMENT,
  at              TEXT NOT NULL,
  account_id      INTEGER,
  action          TEXT NOT NULL CHECK (action IN (
                    'preview','submit_started','submit_finished','replace','cancel','cancel_all',
                    'instruction','live_on','live_off','dialog_declined','reconcile','key_connected','key_forgotten',
                    'mode_change','guided_ack','coach_key_set','coach_key_forgotten','paper_reset')),
  token           TEXT,                          -- preview token, if any
  client_ids      TEXT,                          -- JSON array of client order/instruction ids
  summary         TEXT,                          -- human-readable lines
  outcome         TEXT,                          -- 'ok' | 'rejected' | 'unknown' | 'error' | 'declined'
  request_id      TEXT,
  detail_json     TEXT                           -- redacted response/error detail
);
INSERT INTO audit_log_v3 (id, at, account_id, action, token, client_ids, summary, outcome,
    request_id, detail_json)
  SELECT id, at, account_id, action, token, client_ids, summary, outcome,
    request_id, detail_json
  FROM audit_log;
-- Keep the AUTOINCREMENT high-water mark so no id is ever reused.
-- (sqlite_sequence has no unique key on name, hence the NOT EXISTS.)
INSERT INTO sqlite_sequence (name, seq)
  SELECT 'audit_log_v3', seq FROM sqlite_sequence
   WHERE name = 'audit_log'
     AND NOT EXISTS (SELECT 1 FROM sqlite_sequence WHERE name = 'audit_log_v3');
UPDATE sqlite_sequence
   SET seq = (SELECT MAX(seq) FROM sqlite_sequence WHERE name IN ('audit_log', 'audit_log_v3'))
 WHERE name = 'audit_log_v3';
DROP TABLE audit_log;
ALTER TABLE audit_log_v3 RENAME TO audit_log;
CREATE INDEX idx_audit_at ON audit_log(at);
