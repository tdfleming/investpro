-- N4-02: coach answer cache and spend meter (docs/DB_SCHEMA.md). The Anthropic key is
-- never stored here (SAFETY.md C-1), and no prompt text is either.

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

-- One row per API request (including each tool-loop round), for the spend meter. A row is
-- written with its worst-case cost before the request ('reserved') and settled after it.
CREATE TABLE coach_usage (
  id                    INTEGER PRIMARY KEY AUTOINCREMENT,
  at                    TEXT NOT NULL,
  month                 TEXT NOT NULL,         -- local calendar month "YYYY-MM"
  route                 TEXT NOT NULL,
  model                 TEXT NOT NULL,         -- response.model (the requested model until settled)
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
