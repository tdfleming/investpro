-- InvestPro local database, version 2 (docs/DB_SCHEMA.md).
-- unknown_orders gains the state 'pending_send': a row written for every order of a batch
-- just before POST /orders (SAFETY.md §5), so a crash during the request still leaves a
-- record. SQLite can't change a CHECK constraint in place, so the table is rebuilt.

CREATE TABLE unknown_orders_v2 (
  client_order_id   TEXT PRIMARY KEY,           -- ip-<uuidv7>
  account_id        INTEGER NOT NULL,
  draft_json        TEXT NOT NULL,              -- OrderDraft that produced it
  request_json      TEXT NOT NULL,              -- exact NewOrderRequest sent
  summary           TEXT NOT NULL,              -- "SELL 10 SPY LMT 575.00 GTC · CLOSE"
  state             TEXT NOT NULL CHECK (state IN ('pending_send','checking','found','not_found','dismissed','resubmitted')),
  attempts          INTEGER NOT NULL DEFAULT 0,
  broker_order_id   TEXT,                       -- set when found
  last_error        TEXT,
  created_at        TEXT NOT NULL,
  updated_at        TEXT NOT NULL
);
INSERT INTO unknown_orders_v2 (client_order_id, account_id, draft_json, request_json, summary,
    state, attempts, broker_order_id, last_error, created_at, updated_at)
  SELECT client_order_id, account_id, draft_json, request_json, summary,
    state, attempts, broker_order_id, last_error, created_at, updated_at
  FROM unknown_orders;
DROP TABLE unknown_orders;
ALTER TABLE unknown_orders_v2 RENAME TO unknown_orders;
CREATE INDEX idx_unknown_orders_state ON unknown_orders(state);
