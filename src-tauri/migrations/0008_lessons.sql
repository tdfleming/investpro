-- InvestPro local database, version 8 (docs/DB_SCHEMA.md § 0008_lessons.sql).
-- Lesson progress (N6-01), per lesson: not per account or kind of money. The lessons
-- themselves are static files shipped with the app (src-tauri/resources/lessons/).

CREATE TABLE lesson_progress (
  lesson_id     TEXT PRIMARY KEY,              -- static lesson id, e.g. "index-funds"
  done          INTEGER NOT NULL DEFAULT 0 CHECK (done IN (0, 1)),
  quiz_json     TEXT,                          -- last answers: {"q1":"b",…}
  completed_at  TEXT,                          -- first time it was done
  updated_at    TEXT NOT NULL
);
