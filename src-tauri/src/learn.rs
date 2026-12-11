//! Static learning content shipped with the app (N1-05): the glossary (`learn_glossary`,
//! UI_SPEC §10.16) and the curated broad-fund list (`guided_broad_funds`, NOVICE_REDESIGN
//! §8, OQ-4; SAFETY.md §9.1 "core funds"). N6: the lessons (UI_SPEC §10.15), their progress
//! and the graduation checklist.
//!
//! The files live in `src-tauri/resources/` and are embedded at build time, so they can't
//! go missing or be edited on disk. They are user-reviewed content: `status` / `reviewedOn`
//! record the review (UI_SPEC §10.14 item 7); lessons are approved by the user (D-N7).
//!
//! The broad-fund list resolves each symbol to a ClearStreet instrument id with read-only
//! `GET /v1/instruments/{symbol}` calls, once per app run. A symbol ClearStreet doesn't
//! know is logged and gets `instrumentId: null`; it is never an error.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};

use crate::clearstreet::ClearStreetApi;
use crate::commands::market::fetch_instrument;
use crate::db::{self, Db};
use crate::error::{AppError, ErrorKind};

const GLOSSARY_JSON: &str = include_str!("../resources/glossary.json");
const BROAD_FUNDS_JSON: &str = include_str!("../resources/broad_funds.json");

/// The shipped lessons, in the order of UI_SPEC §10.15: `(id, file)`.
const LESSON_FILES: [(&str, &str); 8] = [
    (
        "what-is-a-stock",
        include_str!("../resources/lessons/what-is-a-stock.md"),
    ),
    (
        "index-funds",
        include_str!("../resources/lessons/index-funds.md"),
    ),
    (
        "diversification",
        include_str!("../resources/lessons/diversification.md"),
    ),
    (
        "limit-vs-market-orders",
        include_str!("../resources/lessons/limit-vs-market-orders.md"),
    ),
    (
        "earnings-day",
        include_str!("../resources/lessons/earnings-day.md"),
    ),
    (
        "price-drops",
        include_str!("../resources/lessons/price-drops.md"),
    ),
    (
        "short-vs-long-term-gains",
        include_str!("../resources/lessons/short-vs-long-term-gains.md"),
    ),
    (
        "wash-sale",
        include_str!("../resources/lessons/wash-sale.md"),
    ),
];

/// One glossary entry (IPC.md `learn_glossary`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GlossaryTerm {
    /// Stable kebab-case id (`"pe-ratio"`), used by `Term` and later `coach_explain_term`.
    pub id: String,
    /// Display name (`"P/E ratio"`).
    pub term: String,
    /// One or two sentences for the hover/focus tooltip.
    pub short: String,
    /// A short paragraph (coach context, lesson links).
    pub long: String,
    /// Linked lesson (N6), when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lesson_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GlossaryFile {
    #[allow(dead_code)]
    status: String,
    #[allow(dead_code)]
    reviewed_on: Option<String>,
    terms: Vec<GlossaryTerm>,
}

/// One shipped broad fund, before its instrument id is resolved.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BroadFund {
    /// Exact ClearStreet symbol (`"VTI"`).
    pub symbol: String,
    pub name: String,
    /// Plain "what it is" line, shown after "Broad fund: " (UI_SPEC §10.3).
    pub what_it_is: String,
    /// Why it is on the list, for the person reviewing the file. Not sent to the UI.
    #[serde(default)]
    pub review_note: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BroadFundsFile {
    #[allow(dead_code)]
    status: String,
    #[allow(dead_code)]
    reviewed_on: Option<String>,
    funds: Vec<BroadFund>,
}

/// One row of `guided_broad_funds` (IPC.md). `instrument_id` is `null` when the symbol
/// didn't resolve.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BroadFundEntry {
    pub symbol: String,
    pub instrument_id: Option<String>,
    pub name: String,
    pub what_it_is: String,
}

fn parse_glossary(json: &str) -> Result<Vec<GlossaryTerm>, String> {
    let file: GlossaryFile = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let mut ids = std::collections::BTreeSet::new();
    for t in &file.terms {
        if t.id.trim().is_empty()
            || t.term.trim().is_empty()
            || t.short.trim().is_empty()
            || t.long.trim().is_empty()
        {
            return Err(format!("glossary term {:?} has an empty field", t.id));
        }
        if !ids.insert(t.id.as_str()) {
            return Err(format!("duplicate glossary id {:?}", t.id));
        }
    }
    Ok(file.terms)
}

fn parse_broad_funds(json: &str) -> Result<Vec<BroadFund>, String> {
    let file: BroadFundsFile = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let mut symbols = std::collections::BTreeSet::new();
    for f in &file.funds {
        // Symbols are matched exactly (SAFETY.md §9.1): no padding, no lower case.
        if f.symbol.is_empty()
            || f.symbol.trim() != f.symbol
            || f.symbol.to_ascii_uppercase() != f.symbol
            || f.name.trim().is_empty()
            || f.what_it_is.trim().is_empty()
        {
            return Err(format!("broad fund {:?} is malformed", f.symbol));
        }
        if !symbols.insert(f.symbol.as_str()) {
            return Err(format!("duplicate broad fund {:?}", f.symbol));
        }
    }
    Ok(file.funds)
}

/// Parses an embedded file once. A broken file is a build mistake (unit tests parse both),
/// so the error is `internal` and logged.
fn cached<T: Clone>(
    cell: &'static OnceLock<Result<Vec<T>, String>>,
    parse: impl FnOnce() -> Result<Vec<T>, String>,
    what: &str,
) -> Result<Vec<T>, AppError> {
    cell.get_or_init(parse).clone().map_err(|e| {
        tracing::error!(error = %e, file = what, "couldn't read shipped content");
        AppError::internal("Couldn't load the app's built-in content.")
    })
}

/// The shipped glossary (IPC.md `learn_glossary`), in file order.
pub fn glossary() -> Result<Vec<GlossaryTerm>, AppError> {
    static CELL: OnceLock<Result<Vec<GlossaryTerm>, String>> = OnceLock::new();
    cached(&CELL, || parse_glossary(GLOSSARY_JSON), "glossary.json")
}

/// The shipped broad-fund list, without instrument ids.
pub fn broad_funds() -> Result<Vec<BroadFund>, AppError> {
    static CELL: OnceLock<Result<Vec<BroadFund>, String>> = OnceLock::new();
    cached(
        &CELL,
        || parse_broad_funds(BROAD_FUNDS_JSON),
        "broad_funds.json",
    )
}

// ---------------------------------------------------------------------------------------
// Lessons (N6-01)
// ---------------------------------------------------------------------------------------

/// UI_SPEC §10.15 groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LessonTopic {
    Basics,
    Orders,
    Risk,
    Taxes,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QuizOption {
    pub id: String,
    pub text: String,
}

/// One quiz question as the UI sees it: without its right answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QuizQuestion {
    pub id: String,
    pub text: String,
    pub options: Vec<QuizOption>,
}

/// A shipped lesson. Not `Serialize`: the right answers never leave Rust.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LessonContent {
    pub id: String,
    pub title: String,
    pub minutes: u8,
    pub topic: LessonTopic,
    /// Restricted markdown (UI_SPEC §10.12).
    pub body: String,
    pub quiz: Vec<QuizQuestion>,
    /// The right option id of each question, in `quiz` order.
    answers: Vec<String>,
}

/// `learn_lessons` row (IPC.md, TS `LessonSummary`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LessonSummary {
    pub id: String,
    pub title: String,
    pub minutes: u8,
    pub topic: LessonTopic,
    pub done: bool,
}

/// `learn_lesson` (IPC.md, TS `Lesson`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Lesson {
    pub id: String,
    pub title: String,
    pub minutes: u8,
    pub topic: LessonTopic,
    pub body: String,
    pub quiz: Vec<QuizQuestion>,
    pub done: bool,
}

/// `learn_mark_done` (TS `LessonMarkDoneResult`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LessonMarkDoneResult {
    pub done: bool,
    pub wrong: Vec<String>,
}

fn is_kebab(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && !id.starts_with('-')
        && !id.ends_with('-')
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// `q1`, `q2`…
fn is_question_id(id: &str) -> bool {
    id.len() >= 2 && id.starts_with('q') && id[1..].bytes().all(|b| b.is_ascii_digit())
}

/// `a`, `b`…
fn is_option_id(id: &str) -> bool {
    (1..=8).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_lowercase())
}

/// A question while its front matter is read.
#[derive(Default)]
struct Draft {
    id: String,
    text: String,
    options: Vec<QuizOption>,
    answer: Option<String>,
}

/// Parses one lesson file: front matter between `---` lines, then the body.
///
/// Front matter is one `key: value` per line (split at the first `": "`, no quoting):
/// `title`, `minutes` (3–5), `topic`, then per question `q1: text`, its options
/// `q1.a: text`, `q1.b: text`… and `q1.answer: a`. Every key appears once, so each question
/// has exactly one right answer.
fn parse_lesson(id: &str, file: &str) -> Result<LessonContent, String> {
    let err = |what: String| format!("lesson {id:?}: {what}");
    if !is_kebab(id) {
        return Err(err("id isn't kebab-case".into()));
    }
    let file = file.replace("\r\n", "\n");
    let rest = file
        .strip_prefix("---\n")
        .ok_or_else(|| err("doesn't start with front matter".into()))?;
    let (front, body) = rest
        .split_once("\n---\n")
        .ok_or_else(|| err("front matter isn't closed".into()))?;

    let mut seen = BTreeSet::new();
    let (mut title, mut minutes, mut topic) = (None, None, None);
    let mut questions: Vec<Draft> = Vec::new();
    for line in front.lines().filter(|l| !l.trim().is_empty()) {
        let (key, value) = line
            .split_once(": ")
            .ok_or_else(|| err(format!("line {line:?} isn't \"key: value\"")))?;
        let (key, value) = (key.trim(), value.trim());
        if value.is_empty() {
            return Err(err(format!("{key} is empty")));
        }
        if !seen.insert(key.to_owned()) {
            return Err(err(format!("{key} appears twice")));
        }
        match key {
            "title" => title = Some(value.to_owned()),
            "minutes" => {
                minutes = Some(
                    value
                        .parse::<u8>()
                        .ok()
                        .filter(|m| (3..=5).contains(m))
                        .ok_or_else(|| err("minutes must be 3 to 5".into()))?,
                )
            }
            "topic" => {
                topic = Some(match value {
                    "basics" => LessonTopic::Basics,
                    "orders" => LessonTopic::Orders,
                    "risk" => LessonTopic::Risk,
                    "taxes" => LessonTopic::Taxes,
                    other => return Err(err(format!("unknown topic {other:?}"))),
                })
            }
            q if is_question_id(q) => questions.push(Draft {
                id: q.to_owned(),
                text: value.to_owned(),
                ..Draft::default()
            }),
            other => {
                let (q, part) = other
                    .split_once('.')
                    .ok_or_else(|| err(format!("unknown key {other:?}")))?;
                let draft = questions
                    .iter_mut()
                    .find(|d| d.id == q)
                    .ok_or_else(|| err(format!("{other} comes before its question")))?;
                if part == "answer" {
                    draft.answer = Some(value.to_owned());
                } else if is_option_id(part) {
                    draft.options.push(QuizOption {
                        id: part.to_owned(),
                        text: value.to_owned(),
                    });
                } else {
                    return Err(err(format!("unknown key {other:?}")));
                }
            }
        }
    }

    let body = body.trim().to_owned();
    if body.is_empty() {
        return Err(err("the body is empty".into()));
    }
    if !(2..=3).contains(&questions.len()) {
        return Err(err(format!(
            "{} quiz questions, want 2 or 3",
            questions.len()
        )));
    }
    let mut quiz = Vec::with_capacity(questions.len());
    let mut answers = Vec::with_capacity(questions.len());
    for d in questions {
        if !(2..=4).contains(&d.options.len()) {
            return Err(err(format!("{} has {} options", d.id, d.options.len())));
        }
        let answer = d
            .answer
            .filter(|a| d.options.iter().any(|o| &o.id == a))
            .ok_or_else(|| err(format!("{} has no answer among its options", d.id)))?;
        answers.push(answer);
        quiz.push(QuizQuestion {
            id: d.id,
            text: d.text,
            options: d.options,
        });
    }
    Ok(LessonContent {
        id: id.to_owned(),
        title: title.ok_or_else(|| err("no title".into()))?,
        minutes: minutes.ok_or_else(|| err("no minutes".into()))?,
        topic: topic.ok_or_else(|| err("no topic".into()))?,
        body,
        quiz,
        answers,
    })
}

fn parse_lessons(files: &[(&str, &str)]) -> Result<Vec<LessonContent>, String> {
    let mut ids = BTreeSet::new();
    let mut out = Vec::with_capacity(files.len());
    for (id, file) in files {
        if !ids.insert(*id) {
            return Err(format!("duplicate lesson id {id:?}"));
        }
        out.push(parse_lesson(id, file)?);
    }
    Ok(out)
}

/// The shipped lessons, in UI_SPEC §10.15 order. Parsed once.
pub fn lessons() -> Result<Vec<LessonContent>, AppError> {
    static CELL: OnceLock<Result<Vec<LessonContent>, String>> = OnceLock::new();
    cached(&CELL, || parse_lessons(&LESSON_FILES), "lessons")
}

/// One shipped lesson; `None` for an unknown id.
pub fn lesson_content(id: &str) -> Result<Option<LessonContent>, AppError> {
    Ok(lessons()?.into_iter().find(|l| l.id == id))
}

/// An unknown id (IPC.md N6 decisions).
fn unknown_lesson() -> AppError {
    const MSG: &str = "That lesson doesn't exist.";
    AppError::new(ErrorKind::Validation, MSG)
        .with_details(BTreeMap::from([("id".to_owned(), MSG.to_owned())]))
}

/// `learn_lessons`: every lesson with its progress.
pub fn list_lessons(db: &Db) -> Result<Vec<LessonSummary>, AppError> {
    let done: BTreeSet<String> = db::lessons_done(db)?.into_iter().collect();
    Ok(lessons()?
        .into_iter()
        .map(|l| LessonSummary {
            done: done.contains(&l.id),
            id: l.id,
            title: l.title,
            minutes: l.minutes,
            topic: l.topic,
        })
        .collect())
}

/// `learn_lesson(id)`: the text and the quiz without its answers.
pub fn get_lesson(db: &Db, id: &str) -> Result<Lesson, AppError> {
    let l = lesson_content(id)?.ok_or_else(unknown_lesson)?;
    let done = db::lessons_done(db)?.iter().any(|d| d == &l.id);
    Ok(Lesson {
        id: l.id,
        title: l.title,
        minutes: l.minutes,
        topic: l.topic,
        body: l.body,
        quiz: l.quiz,
        done,
    })
}

/// The ids of the questions `answers` gets wrong or leaves out, and the answers worth
/// keeping (known questions, known options only, so nothing else is stored).
fn grade(
    lesson: &LessonContent,
    answers: &BTreeMap<String, String>,
) -> (Vec<String>, BTreeMap<String, String>) {
    let mut wrong = Vec::new();
    let mut kept = BTreeMap::new();
    for (q, right) in lesson.quiz.iter().zip(&lesson.answers) {
        let given = answers
            .get(&q.id)
            .filter(|a| q.options.iter().any(|o| &o.id == *a));
        if let Some(a) = given {
            kept.insert(q.id.clone(), a.clone());
        }
        if given != Some(right) {
            wrong.push(q.id.clone());
        }
    }
    (wrong, kept)
}

/// `learn_mark_done(id, quizAnswers?)`: `done` only when every question has its right
/// answer. Every attempt keeps its answers; a lesson done once stays done.
pub fn mark_done(
    db: &Db,
    id: &str,
    answers: Option<&BTreeMap<String, String>>,
    now: DateTime<Utc>,
) -> Result<LessonMarkDoneResult, AppError> {
    let lesson = lesson_content(id)?.ok_or_else(unknown_lesson)?;
    let (wrong, kept) = grade(&lesson, answers.unwrap_or(&BTreeMap::new()));
    let done = wrong.is_empty();
    db::save_lesson_attempt(db, &lesson.id, done, &serde_json::to_string(&kept)?, now)?;
    Ok(LessonMarkDoneResult { done, wrong })
}

// ---------------------------------------------------------------------------------------
// The graduation checklist (N6-03)
// ---------------------------------------------------------------------------------------

/// Practice trades the checklist asks for.
pub const PRACTICE_TRADES: u32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GraduationItemId {
    PlanAccepted,
    PracticeTrades,
    RebalanceDone,
    BasicsDone,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GraduationItem {
    pub id: GraduationItemId,
    pub done: bool,
    pub detail: String,
}

/// `learn_graduation` (TS `Graduation`). A suggestion, never a gate: nothing reads it but
/// the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Graduation {
    pub items: Vec<GraduationItem>,
}

pub fn graduation(db: &Db) -> Result<Graduation, AppError> {
    let facts = db::graduation_facts(db)?;
    let done: BTreeSet<String> = db::lessons_done(db)?.into_iter().collect();
    let basics: Vec<LessonContent> = lessons()?
        .into_iter()
        .filter(|l| l.topic == LessonTopic::Basics)
        .collect();
    let basics_done = basics.iter().filter(|l| done.contains(&l.id)).count();
    let item = |id, done, detail: String| GraduationItem { id, done, detail };
    let pick = |done: bool, yes: &str, no: &str| if done { yes } else { no }.to_owned();
    Ok(Graduation {
        items: vec![
            item(
                GraduationItemId::PlanAccepted,
                facts.plan_accepted,
                pick(
                    facts.plan_accepted,
                    "You've accepted a plan.",
                    "No accepted plan yet.",
                ),
            ),
            item(
                GraduationItemId::PracticeTrades,
                facts.practice_fills >= PRACTICE_TRADES,
                format!(
                    "{} of {PRACTICE_TRADES} practice trades",
                    facts.practice_fills.min(PRACTICE_TRADES)
                ),
            ),
            item(
                GraduationItemId::RebalanceDone,
                facts.practice_rebalance,
                pick(
                    facts.practice_rebalance,
                    "You've done a practice rebalance.",
                    "No practice rebalance yet.",
                ),
            ),
            item(
                GraduationItemId::BasicsDone,
                basics_done == basics.len(),
                format!("{basics_done} of {} Basics lessons", basics.len()),
            ),
        ],
    })
}

/// Resolves each fund's instrument id (read-only `GET /v1/instruments/{symbol}`).
///
/// - Unknown symbol (ClearStreet answers 4xx), or an instrument whose symbol differs:
///   logged, `instrument_id: None`, and the lookup counts as done.
/// - Anything else (not connected, network, 401/403, 429, 5xx): logged, this and the
///   remaining funds get `None` without further calls (so a rate limit isn't hammered),
///   and the second value is `false` so the caller doesn't cache the result.
pub async fn resolve_broad_funds(
    api: &dyn ClearStreetApi,
    funds: &[BroadFund],
) -> (Vec<BroadFundEntry>, bool) {
    let mut out = Vec::with_capacity(funds.len());
    let mut complete = true;
    let mut unknown: Vec<&str> = Vec::new();
    for fund in funds {
        let instrument_id = if !complete {
            None
        } else {
            match fetch_instrument(api, &fund.symbol).await {
                Ok(inst) if inst.symbol == fund.symbol => Some(inst.id),
                Ok(inst) => {
                    tracing::warn!(symbol = %fund.symbol, instrument_symbol = %inst.symbol, "broad-fund symbol resolved to a different instrument; treated as unknown");
                    unknown.push(&fund.symbol);
                    None
                }
                Err(e) if matches!(e.kind, ErrorKind::Api | ErrorKind::Validation) => {
                    tracing::warn!(symbol = %fund.symbol, error = %e.message, request_id = ?e.request_id, http_status = ?e.http_status, "broad-fund symbol not found at ClearStreet");
                    unknown.push(&fund.symbol);
                    None
                }
                Err(e) => {
                    tracing::warn!(symbol = %fund.symbol, kind = ?e.kind, error = %e.message, request_id = ?e.request_id, "couldn't resolve broad-fund instrument ids; will try again later");
                    complete = false;
                    None
                }
            }
        };
        out.push(BroadFundEntry {
            symbol: fund.symbol.clone(),
            instrument_id,
            name: fund.name.clone(),
            what_it_is: fund.what_it_is.clone(),
        });
    }
    if !unknown.is_empty() {
        tracing::warn!(symbols = ?unknown, "broad-fund symbols ClearStreet doesn't know (check resources/broad_funds.json)");
    }
    (out, complete)
}

/// Shortest wait between an incomplete resolution and the next try (same floor as the
/// daily-close recorder, `history::RETRY_AFTER`).
pub const RETRY_AFTER: TimeDelta = TimeDelta::minutes(5);

pub type Clock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

/// The broad-fund list and whether every id lookup finished (`complete`). When it is
/// `false`, a `null` `instrument_id` means "not known yet", not "unknown at ClearStreet":
/// a position with that symbol may or may not be the listed fund.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BroadFundList {
    pub entries: Vec<BroadFundEntry>,
    pub complete: bool,
}

#[derive(Default)]
struct FundsState {
    /// A complete run (cached for the app run).
    resolved: Option<Vec<BroadFundEntry>>,
    /// The last incomplete run's list (some ids may have resolved before it stopped).
    partial: Option<Vec<BroadFundEntry>>,
    last_failure: Option<DateTime<Utc>>,
}

/// The broad-fund list with ids resolved once per app run (IPC.md `guided_broad_funds`).
///
/// - A run whose lookups were cut short (not connected, network…) isn't cached; the next
///   try waits at least [`RETRY_AFTER`] (meanwhile the last partial list is returned,
///   marked incomplete), so a dead connection isn't hammered by every plan-health read.
/// - Single flight: while a resolution runs, other callers get the partial list (or the
///   unresolved static list) at once, marked incomplete, instead of waiting for it.
pub struct BroadFunds {
    state: Mutex<FundsState>,
    running: tokio::sync::Mutex<()>,
    clock: Clock,
}

impl Default for BroadFunds {
    fn default() -> Self {
        Self::new()
    }
}

impl BroadFunds {
    pub fn new() -> Self {
        Self::with_clock(Arc::new(Utc::now))
    }

    pub fn with_clock(clock: Clock) -> Self {
        Self {
            state: Mutex::new(FundsState::default()),
            running: tokio::sync::Mutex::new(()),
            clock,
        }
    }

    /// Plain fields: recover from poisoning.
    fn lock(&self) -> MutexGuard<'_, FundsState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The partial list, or the static list with no ids, marked incomplete.
    fn incomplete(state: &FundsState) -> Result<BroadFundList, AppError> {
        let entries = match &state.partial {
            Some(list) => list.clone(),
            None => broad_funds()?
                .into_iter()
                .map(|f| BroadFundEntry {
                    symbol: f.symbol,
                    instrument_id: None,
                    name: f.name,
                    what_it_is: f.what_it_is,
                })
                .collect(),
        };
        Ok(BroadFundList {
            entries,
            complete: false,
        })
    }

    /// `guided_broad_funds`: the entries only.
    pub async fn list(&self, api: &dyn ClearStreetApi) -> Result<Vec<BroadFundEntry>, AppError> {
        Ok(self.list_with_status(api).await?.entries)
    }

    /// The list and whether it is complete (plan health needs to know).
    pub async fn list_with_status(
        &self,
        api: &dyn ClearStreetApi,
    ) -> Result<BroadFundList, AppError> {
        {
            let st = self.lock();
            if let Some(list) = &st.resolved {
                return Ok(BroadFundList {
                    entries: list.clone(),
                    complete: true,
                });
            }
            if st
                .last_failure
                .is_some_and(|t| (self.clock)() - t < RETRY_AFTER)
            {
                return Self::incomplete(&st);
            }
        }
        let Ok(_running) = self.running.try_lock() else {
            return Self::incomplete(&self.lock());
        };
        // Another caller may have finished between the check and the lock.
        if let Some(list) = &self.lock().resolved {
            return Ok(BroadFundList {
                entries: list.clone(),
                complete: true,
            });
        }
        let funds = broad_funds()?;
        let (list, complete) = resolve_broad_funds(api, &funds).await;
        let mut st = self.lock();
        if complete {
            st.resolved = Some(list.clone());
            st.partial = None;
            st.last_failure = None;
        } else {
            st.partial = Some(list.clone());
            st.last_failure = Some((self.clock)());
        }
        Ok(BroadFundList {
            entries: list,
            complete,
        })
    }

    /// The instrument ids that resolved, from the complete cached list only (never a
    /// lookup, so no extra API calls): empty until a complete run. Funds whose id stayed
    /// `null` are skipped. Feeds the daily-close recorder's extra ids (N1-06).
    pub fn resolved_ids(&self) -> Vec<String> {
        self.lock()
            .resolved
            .as_ref()
            .map(|list| {
                list.iter()
                    .filter_map(|e| e.instrument_id.clone())
                    .collect()
            })
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use reqwest::Method;

    use super::*;
    use crate::testing::fake_api::{FakeApi, instrument};

    const VTI_ID: &str = "2f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5d";
    const VOO_ID: &str = "3f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5e";

    /// UI_SPEC §10.16 first set, in order.
    const FIRST_SET: [&str; 25] = [
        "stock",
        "fund",
        "index fund",
        "ETF",
        "diversification",
        "portfolio",
        "limit order",
        "market order",
        "bid",
        "ask",
        "spread",
        "dividend",
        "earnings",
        "P/E ratio",
        "market value",
        "gain/loss",
        "unrealized",
        "settled cash",
        "margin",
        "short selling",
        "option",
        "day trade",
        "wash sale",
        "volatility",
        "rebalancing",
    ];

    /// UI_SPEC §10.13 banned phrases (C-8 builds the real lint; this keeps shipped
    /// content clean meanwhile).
    const BANNED: [&str; 22] = [
        "you should buy",
        "you should sell",
        "you should invest",
        "i recommend",
        "i'd recommend",
        "my recommendation",
        "buy now",
        "sell now",
        "act now",
        "don't miss",
        "guaranteed",
        "can't lose",
        "risk-free",
        "sure thing",
        "will go up",
        "will go down",
        "will rise",
        "will fall",
        "best stock",
        "safe investment",
        "you can't go wrong",
        "get rich",
    ];

    fn assert_no_banned(text: &str) {
        let lower = text.to_lowercase();
        for b in BANNED {
            assert!(!lower.contains(b), "banned phrase {b:?} in {text:?}");
        }
    }

    /// UI_SPEC §10.15 first set, in order: `(id, title, topic)`.
    const FIRST_LESSONS: [(&str, &str, LessonTopic); 8] = [
        ("what-is-a-stock", "What is a stock?", LessonTopic::Basics),
        ("index-funds", "What is an index fund?", LessonTopic::Basics),
        (
            "diversification",
            "Why spread your money out (diversification)",
            LessonTopic::Basics,
        ),
        (
            "limit-vs-market-orders",
            "Limit vs market orders",
            LessonTopic::Orders,
        ),
        (
            "earnings-day",
            "What happens on an earnings day",
            LessonTopic::Risk,
        ),
        (
            "price-drops",
            "What drops feel like (and what people do)",
            LessonTopic::Risk,
        ),
        (
            "short-vs-long-term-gains",
            "Taxes basics: short vs long-term gains",
            LessonTopic::Taxes,
        ),
        ("wash-sale", "What is a wash sale?", LessonTopic::Taxes),
    ];

    /// UI_SPEC §10.0 hype words, matched as whole words.
    const HYPE: [&str; 4] = ["soar", "crash", "skyrocket", "hot"];

    /// Every piece of text a lesson shows: title, body, questions and options.
    fn lesson_texts(l: &LessonContent) -> Vec<&str> {
        let mut out = vec![l.title.as_str(), l.body.as_str()];
        for q in &l.quiz {
            out.push(&q.text);
            out.extend(q.options.iter().map(|o| o.text.as_str()));
        }
        out
    }

    #[test]
    fn shipped_lessons_are_the_first_set_in_order_with_unique_ids() {
        let all = lessons().expect("lessons load");
        let got: Vec<(&str, &str, LessonTopic)> = all
            .iter()
            .map(|l| (l.id.as_str(), l.title.as_str(), l.topic))
            .collect();
        assert_eq!(got, FIRST_LESSONS);
        let ids: BTreeSet<&str> = all.iter().map(|l| l.id.as_str()).collect();
        assert_eq!(ids.len(), all.len(), "ids are unique");
        for l in &all {
            assert!(is_kebab(&l.id), "{:?}", l.id);
            assert!((3..=5).contains(&l.minutes), "{}", l.id);
            // A 3–5 minute read for a beginner, quiz included.
            let words = l.body.split_whitespace().count();
            assert!((300..=800).contains(&words), "{}: {words} words", l.id);
        }
    }

    #[test]
    fn every_lesson_passes_the_banned_phrase_list() {
        for l in lessons().expect("lessons load") {
            for text in lesson_texts(&l) {
                assert_no_banned(text);
                let lower = text.to_lowercase();
                assert!(!lower.contains("price target"), "{}: price target", l.id);
                let words: Vec<&str> = lower.split(|c: char| !c.is_ascii_alphanumeric()).collect();
                for hype in HYPE {
                    assert!(!words.contains(&hype), "{}: hype word {hype:?}", l.id);
                }
            }
        }
    }

    #[test]
    fn every_quiz_has_exactly_one_right_answer_per_question() {
        for l in lessons().expect("lessons load") {
            assert!((2..=3).contains(&l.quiz.len()), "{}", l.id);
            assert_eq!(l.answers.len(), l.quiz.len(), "{}", l.id);
            let qids: BTreeSet<&str> = l.quiz.iter().map(|q| q.id.as_str()).collect();
            assert_eq!(qids.len(), l.quiz.len(), "{}: question ids unique", l.id);
            for (q, answer) in l.quiz.iter().zip(&l.answers) {
                let right: Vec<&QuizOption> =
                    q.options.iter().filter(|o| &o.id == answer).collect();
                assert_eq!(right.len(), 1, "{} {}", l.id, q.id);
                let oids: BTreeSet<&str> = q.options.iter().map(|o| o.id.as_str()).collect();
                assert_eq!(oids.len(), q.options.len(), "{} {}", l.id, q.id);
            }
        }
    }

    /// UI_SPEC §10.12: paragraphs, `**bold**`, `*italic*`, `- ` / `1. ` lists and `### `
    /// headings only; no links, code, HTML, tables, figures or citation tokens.
    #[test]
    fn lesson_bodies_use_only_the_restricted_markdown() {
        for l in lessons().expect("lessons load") {
            for line in l.body.lines() {
                let at = format!("{}: {line:?}", l.id);
                assert!(!line.starts_with('#') || line.starts_with("### "), "{at}");
                assert!(!line.starts_with("####"), "{at}");
                assert!(!line.starts_with("* ") && !line.starts_with(' '), "{at}");
                for bad in ["`", "<", ">", "|", "[", "]", "{{", "http", "__", "~~", "!["] {
                    assert!(!line.contains(bad), "{at} has {bad:?}");
                }
                assert_eq!(line.matches('*').count() % 2, 0, "{at}: unpaired *");
            }
        }
    }

    /// UI_SPEC §10.0: sentences of at most 20 words.
    #[test]
    fn lesson_sentences_are_short() {
        for l in lessons().expect("lessons load") {
            for text in lesson_texts(&l) {
                for line in text.lines() {
                    for sentence in line.split_inclusive(['.', '?', '!', ':']) {
                        let n = sentence.split_whitespace().count();
                        assert!(n <= 20, "{}: {n} words: {sentence:?}", l.id);
                    }
                }
            }
        }
    }

    /// UI_SPEC §10.13: tax notes say "may" and "check with a tax professional".
    #[test]
    fn tax_lessons_hedge_and_point_to_a_professional() {
        let taxes: Vec<LessonContent> = lessons()
            .expect("lessons load")
            .into_iter()
            .filter(|l| l.topic == LessonTopic::Taxes)
            .collect();
        assert_eq!(taxes.len(), 2);
        for l in taxes {
            let lower = l.body.to_lowercase();
            assert!(lower.contains("check with a tax professional"), "{}", l.id);
            assert!(lower.split_whitespace().any(|w| w == "may"), "{}", l.id);
        }
    }

    #[test]
    fn glossary_links_point_at_shipped_lessons() {
        let ids: BTreeSet<String> = lessons()
            .expect("lessons load")
            .into_iter()
            .map(|l| l.id)
            .collect();
        let terms = glossary().expect("glossary loads");
        let linked: Vec<(&str, &str)> = terms
            .iter()
            .filter_map(|t| Some((t.id.as_str(), t.lesson_id.as_deref()?)))
            .collect();
        for (term, lesson) in &linked {
            assert!(ids.contains(*lesson), "{term} links to unknown {lesson}");
        }
        for (term, lesson) in [
            ("stock", "what-is-a-stock"),
            ("index-fund", "index-funds"),
            ("diversification", "diversification"),
            ("limit-order", "limit-vs-market-orders"),
            ("earnings", "earnings-day"),
            ("volatility", "price-drops"),
            ("unrealized", "short-vs-long-term-gains"),
            ("wash-sale", "wash-sale"),
        ] {
            assert!(linked.contains(&(term, lesson)), "{term} → {lesson}");
        }
        // Every lesson is reachable from at least one glossary term.
        for id in &ids {
            assert!(linked.iter().any(|(_, l)| l == id), "{id} has no term");
        }
    }

    const GOOD: &str = "---\ntitle: T\nminutes: 3\ntopic: risk\nq1: One?\nq1.a: A\nq1.b: B\nq1.answer: b\nq2: Two?\nq2.a: A\nq2.b: B\nq2.answer: a\n---\nBody.\n";

    #[test]
    fn the_front_matter_parser_reads_a_lesson() {
        let l = parse_lesson("x-y", GOOD).expect("parses");
        assert_eq!(l.title, "T");
        assert_eq!(l.minutes, 3);
        assert_eq!(l.topic, LessonTopic::Risk);
        assert_eq!(l.body, "Body.");
        assert_eq!(l.answers, ["b", "a"]);
        assert_eq!(l.quiz[0].options[1].text, "B");
        // Windows line endings, and a colon inside a value.
        let crlf = GOOD
            .replace("title: T", "title: Taxes: a start")
            .replace('\n', "\r\n");
        let l = parse_lesson("x-y", &crlf).expect("parses");
        assert_eq!(l.title, "Taxes: a start");
        assert_eq!(l.body, "Body.");
    }

    #[test]
    fn the_front_matter_parser_rejects_mistakes() {
        let cases: [(&str, String); 17] = [
            ("two answers", GOOD.replace("q1.answer: b", "q1.answer: b\nq1.answer: a")),
            ("no answer", GOOD.replace("q1.answer: b\n", "")),
            ("answer not an option", GOOD.replace("q1.answer: b", "q1.answer: c")),
            ("option twice", GOOD.replace("q1.b: B", "q1.a: B")),
            ("one option", GOOD.replace("q1.b: B\n", "").replace("q1.answer: b", "q1.answer: a")),
            ("option first", GOOD.replace("q1: One?\n", "").replace("q2: Two?", "q1: One?\nq2: Two?")),
            ("one question", GOOD.replace("q2: Two?\nq2.a: A\nq2.b: B\nq2.answer: a\n", "")),
            ("four questions", GOOD.replace("---\nBody", "q3: 3?\nq3.a: A\nq3.b: B\nq3.answer: a\nq4: 4?\nq4.a: A\nq4.b: B\nq4.answer: a\n---\nBody")),
            ("minutes 2", GOOD.replace("minutes: 3", "minutes: 2")),
            ("minutes 6", GOOD.replace("minutes: 3", "minutes: 6")),
            ("topic", GOOD.replace("topic: risk", "topic: crypto")),
            ("unknown key", GOOD.replace("title: T", "title: T\nauthor: A")),
            ("no title", GOOD.replace("title: T\n", "")),
            ("empty value", GOOD.replace("title: T", "title: ")),
            ("no front matter", "Body.".to_owned()),
            ("unclosed", GOOD.replace("\n---\nBody.\n", "\nBody.\n")),
            ("empty body", GOOD.replace("Body.", "  ")),
        ];
        for (what, file) in cases {
            assert!(parse_lesson("x", &file).is_err(), "{what}");
        }
        assert!(parse_lesson("Bad Id", GOOD).is_err());
        assert!(
            parse_lessons(&[("x", GOOD), ("x", GOOD)])
                .unwrap_err()
                .contains("duplicate")
        );
    }

    fn all_right(id: &str) -> BTreeMap<String, String> {
        let l = lesson_content(id).expect("load").expect("lesson");
        l.quiz
            .iter()
            .zip(&l.answers)
            .map(|(q, a)| (q.id.clone(), a.clone()))
            .collect()
    }

    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-11T15:00:00Z")
            .expect("time")
            .with_timezone(&Utc)
    }

    #[test]
    fn a_lesson_goes_to_the_ui_without_its_answers() {
        let db = Db::open_in_memory().expect("db");
        let lesson = get_lesson(&db, "index-funds").expect("lesson");
        let v = serde_json::to_value(&lesson).expect("json");
        let keys: Vec<&str> = v
            .as_object()
            .expect("object")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            ["body", "done", "id", "minutes", "quiz", "title", "topic"]
        );
        assert_eq!(v["topic"], "basics");
        assert_eq!(v["done"], false);
        for q in v["quiz"].as_array().expect("quiz") {
            let mut keys: Vec<&String> = q.as_object().expect("q").keys().collect();
            keys.sort();
            assert_eq!(keys, ["id", "options", "text"]);
            for o in q["options"].as_array().expect("options") {
                assert_eq!(o.as_object().expect("o").len(), 2, "id and text only");
            }
        }
        assert!(!v.to_string().contains("answer"));
    }

    #[test]
    fn an_unknown_lesson_is_a_validation_error() {
        let db = Db::open_in_memory().expect("db");
        for e in [
            get_lesson(&db, "no-such-lesson").unwrap_err(),
            mark_done(&db, "no-such-lesson", None, now()).unwrap_err(),
        ] {
            assert_eq!(e.kind, ErrorKind::Validation);
            assert_eq!(e.message, "That lesson doesn't exist.");
            assert!(e.details.expect("details").contains_key("id"));
        }
        assert!(db::lessons_done(&db).expect("done").is_empty());
    }

    #[test]
    fn marking_done_needs_every_right_answer() {
        let db = Db::open_in_memory().expect("db");
        let id = "what-is-a-stock";
        let qids: Vec<String> = lesson_content(id)
            .expect("load")
            .expect("lesson")
            .quiz
            .iter()
            .map(|q| q.id.clone())
            .collect();

        // No answers: every question is missing.
        let r = mark_done(&db, id, None, now()).expect("mark");
        assert_eq!(
            r,
            LessonMarkDoneResult {
                done: false,
                wrong: qids.clone()
            }
        );

        // One wrong, one unknown option: both listed, in quiz order.
        let mut answers = all_right(id);
        answers.insert(qids[0].clone(), "z".into());
        answers.insert(qids[2].clone(), "c".into());
        answers.insert("q99".into(), "a".into());
        let r = mark_done(&db, id, Some(&answers), now()).expect("mark");
        assert_eq!(r.wrong, [qids[0].clone(), qids[2].clone()]);
        assert!(!r.done);
        assert!(!list_lessons(&db).expect("list").iter().any(|l| l.done));

        // All right: done, and listed as done.
        let r = mark_done(&db, id, Some(&all_right(id)), now()).expect("mark");
        assert_eq!(
            r,
            LessonMarkDoneResult {
                done: true,
                wrong: vec![]
            }
        );
        let list = list_lessons(&db).expect("list");
        assert_eq!(list.len(), 8);
        assert!(list.iter().find(|l| l.id == id).expect("listed").done);
        assert_eq!(list.iter().filter(|l| l.done).count(), 1);
        assert!(get_lesson(&db, id).expect("lesson").done);

        // A later wrong try says so, but the lesson stays done.
        let r = mark_done(&db, id, None, now()).expect("mark");
        assert!(!r.done);
        assert!(get_lesson(&db, id).expect("lesson").done);
    }

    #[test]
    fn only_known_answers_are_stored() {
        let db = Db::open_in_memory().expect("db");
        let mut answers = all_right("wash-sale");
        answers.insert("q1".into(), "x".repeat(10_000));
        answers.insert("q99".into(), "a".into());
        mark_done(&db, "wash-sale", Some(&answers), now()).expect("mark");
        let mut want = all_right("wash-sale");
        want.remove("q1");
        assert_eq!(
            db::lesson_quiz_json(&db, "wash-sale").expect("row"),
            serde_json::to_string(&want).expect("json")
        );
    }

    fn graduation_item(g: &Graduation, id: GraduationItemId) -> (bool, String) {
        let item = g.items.iter().find(|i| i.id == id).expect("item");
        (item.done, item.detail.clone())
    }

    #[test]
    fn graduation_starts_with_nothing_done() {
        let db = Db::open_in_memory().expect("db");
        let g = graduation(&db).expect("graduation");
        let v = serde_json::to_value(&g).expect("json");
        assert_eq!(
            v,
            serde_json::json!({ "items": [
                { "id": "plan_accepted", "done": false, "detail": "No accepted plan yet." },
                { "id": "practice_trades", "done": false, "detail": "0 of 5 practice trades" },
                { "id": "rebalance_done", "done": false, "detail": "No practice rebalance yet." },
                { "id": "basics_done", "done": false, "detail": "0 of 3 Basics lessons" },
            ]})
        );
    }

    #[test]
    fn graduation_plan_item_follows_the_accepted_plan() {
        let db = Db::open_in_memory().expect("db");
        let draft = db::save_plan_draft(&db, "{}", db::PlanSource::Template, now()).expect("d");
        let plan =
            |db: &Db| graduation_item(&graduation(db).expect("g"), GraduationItemId::PlanAccepted);
        assert_eq!(plan(&db), (false, "No accepted plan yet.".into()));
        db::accept_plan_version(&db, draft.version, draft.created_at, now()).expect("accept");
        assert_eq!(plan(&db), (true, "You've accepted a plan.".into()));
    }

    fn filled_paper_order(db: &Db, id: &str) {
        db.execute_batch_for_test(&format!(
            "INSERT OR IGNORE INTO paper_accounts (id, starting_cash, cash, created_at, updated_at)
               VALUES ('acc', '10000', '10000', 'a', 'a');
             INSERT INTO paper_orders (id, account_id, draft_json, instrument_id, symbol, side,
                 quantity, order_type, time_in_force, status, created_at, updated_at)
               VALUES ('{id}', 'acc', '{{}}', 'vti', 'VTI', 'BUY', '1', 'MARKET', 'DAY',
                 'filled', 'a', 'a');"
        ))
        .expect("paper order");
    }

    #[test]
    fn graduation_counts_practice_trades_up_to_three() {
        let db = Db::open_in_memory().expect("db");
        let trades = |db: &Db| {
            graduation_item(
                &graduation(db).expect("g"),
                GraduationItemId::PracticeTrades,
            )
        };
        filled_paper_order(&db, "pp-1");
        filled_paper_order(&db, "pp-2");
        assert_eq!(trades(&db), (false, "2 of 5 practice trades".into()));
        for id in ["pp-3", "pp-4"] {
            filled_paper_order(&db, id);
        }
        assert_eq!(trades(&db), (false, "4 of 5 practice trades".into()));
        filled_paper_order(&db, "pp-5");
        assert_eq!(trades(&db), (true, "5 of 5 practice trades".into()));
        filled_paper_order(&db, "pp-6");
        assert_eq!(trades(&db), (true, "5 of 5 practice trades".into()));
    }

    #[test]
    fn graduation_rebalance_item_needs_a_filled_practice_rebalance() {
        let db = Db::open_in_memory().expect("db");
        let item =
            |db: &Db| graduation_item(&graduation(db).expect("g"), GraduationItemId::RebalanceDone);
        filled_paper_order(&db, "pp-1");
        assert_eq!(item(&db), (false, "No practice rebalance yet.".into()));
        db.execute_batch_for_test(
            "INSERT INTO journal_entries (id, money, kind, reason, outcome, client_order_ids,
               created_at, updated_at)
             VALUES ('j1', 'practice', 'trade', 'rebalancing', 'submitted', '[\"pp-1\"]',
               '2026-12-01T00:00:00.000Z', '2026-12-01T00:00:00.000Z')",
        )
        .expect("journal");
        assert_eq!(
            item(&db),
            (true, "You've done a practice rebalance.".into())
        );
    }

    #[test]
    fn graduation_basics_item_needs_every_basics_lesson() {
        let db = Db::open_in_memory().expect("db");
        let item =
            |db: &Db| graduation_item(&graduation(db).expect("g"), GraduationItemId::BasicsDone);
        // A lesson of another topic doesn't count.
        mark_done(&db, "wash-sale", Some(&all_right("wash-sale")), now()).expect("mark");
        mark_done(
            &db,
            "what-is-a-stock",
            Some(&all_right("what-is-a-stock")),
            now(),
        )
        .expect("mark");
        mark_done(&db, "index-funds", Some(&all_right("index-funds")), now()).expect("mark");
        assert_eq!(item(&db), (false, "2 of 3 Basics lessons".into()));
        mark_done(
            &db,
            "diversification",
            Some(&all_right("diversification")),
            now(),
        )
        .expect("mark");
        assert_eq!(item(&db), (true, "3 of 3 Basics lessons".into()));
    }

    /// Graduation copy follows UI_SPEC §10.13 too.
    #[test]
    fn graduation_details_pass_the_banned_phrase_list() {
        let db = Db::open_in_memory().expect("db");
        for item in graduation(&db).expect("g").items {
            assert_no_banned(&item.detail);
        }
    }

    fn fund(symbol: &str) -> BroadFund {
        BroadFund {
            symbol: symbol.into(),
            name: format!("{symbol} fund"),
            what_it_is: "Many companies.".into(),
            review_note: None,
        }
    }

    #[test]
    fn shipped_glossary_has_the_25_first_set_terms() {
        let terms = glossary().expect("glossary loads");
        assert_eq!(terms.len(), 25);
        let names: Vec<String> = terms.iter().map(|t| t.term.to_lowercase()).collect();
        for want in FIRST_SET {
            assert!(
                names.contains(&want.to_lowercase()),
                "missing glossary term {want:?}"
            );
        }
        for t in &terms {
            assert!(
                t.id.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
                "id {:?} isn't kebab-case",
                t.id
            );
            assert!(t.short.len() <= 160, "short for {:?} is too long", t.id);
            assert_no_banned(&t.short);
            assert_no_banned(&t.long);
        }
    }

    #[test]
    fn glossary_serialises_to_the_ipc_shape() {
        let terms = glossary().expect("glossary loads");
        let unlinked = GlossaryTerm {
            lesson_id: None,
            ..terms[0].clone()
        };
        let v = serde_json::to_value(&unlinked).expect("json");
        let keys: Vec<&str> = v
            .as_object()
            .expect("object")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, ["id", "long", "short", "term"]);
        let with_lesson = GlossaryTerm {
            lesson_id: Some("what-is-a-fund".into()),
            ..terms[0].clone()
        };
        assert_eq!(
            serde_json::to_value(&with_lesson).expect("json")["lessonId"],
            "what-is-a-fund"
        );
    }

    #[test]
    fn glossary_rejects_duplicates_and_empty_fields() {
        let t = r#"{"id":"stock","term":"Stock","short":"s","long":"l"}"#;
        let dup = format!(r#"{{"status":"draft","reviewedOn":null,"terms":[{t},{t}]}}"#);
        assert!(parse_glossary(&dup).unwrap_err().contains("duplicate"));
        let empty = r#"{"status":"draft","reviewedOn":null,"terms":[{"id":"x","term":"X","short":" ","long":"l"}]}"#;
        assert!(parse_glossary(empty).unwrap_err().contains("empty"));
        let unknown_field = r#"{"status":"draft","reviewedOn":null,"terms":[{"id":"x","term":"X","short":"s","long":"l","extra":1}]}"#;
        assert!(parse_glossary(unknown_field).is_err());
    }

    #[test]
    fn shipped_broad_fund_list_loads() {
        let funds = broad_funds().expect("broad funds load");
        assert!(
            (10..=20).contains(&funds.len()),
            "OQ-4: about 15 funds, got {}",
            funds.len()
        );
        for f in &funds {
            assert_no_banned(&f.what_it_is);
            assert!(!f.what_it_is.ends_with(' '));
        }
    }

    #[test]
    fn broad_fund_list_rejects_bad_symbols_and_duplicates() {
        let row = |s: &str| format!(r#"{{"symbol":"{s}","name":"N","whatItIs":"W"}}"#);
        let file =
            |rows: &str| format!(r#"{{"status":"draft","reviewedOn":null,"funds":[{rows}]}}"#);
        assert!(parse_broad_funds(&file(&row("VTI"))).is_ok());
        assert!(parse_broad_funds(&file(&row(" VTI"))).is_err());
        assert!(parse_broad_funds(&file(&row("vti"))).is_err());
        assert!(parse_broad_funds(&file(&row(""))).is_err());
        let dup = format!("{},{}", row("VTI"), row("VTI"));
        assert!(
            parse_broad_funds(&file(&dup))
                .unwrap_err()
                .contains("duplicate")
        );
    }

    #[tokio::test]
    async fn resolves_ids_and_leaves_unknown_symbols_null() {
        let api = FakeApi::new()
            .with_instrument(instrument("VTI", VTI_ID))
            .with_instrument(instrument("VOO", VOO_ID));
        let funds = [fund("VTI"), fund("NOPE"), fund("VOO")];
        let (list, complete) = resolve_broad_funds(&api, &funds).await;
        assert!(complete, "an unknown symbol is not an error");
        let ids: Vec<(&str, Option<&str>)> = list
            .iter()
            .map(|e| (e.symbol.as_str(), e.instrument_id.as_deref()))
            .collect();
        assert_eq!(
            ids,
            [("VTI", Some(VTI_ID)), ("NOPE", None), ("VOO", Some(VOO_ID))]
        );
        assert_eq!(list[0].name, "VTI fund");
        assert_eq!(list[0].what_it_is, "Many companies.");
        // Read-only: only instrument GETs, by exact symbol.
        let calls = api.calls();
        assert_eq!(calls.len(), 3);
        assert!(calls.iter().all(|c| c.method == Method::GET && !c.guarded));
        assert_eq!(calls[0].path, "/v1/instruments/VTI");
    }

    #[tokio::test]
    async fn an_instrument_with_another_symbol_counts_as_unknown() {
        // ClearStreet resolves "VTI" to an instrument whose symbol is something else.
        let api = FakeApi::new().with_instrument(instrument("VTIX", "VTI"));
        let (list, complete) = resolve_broad_funds(&api, &[fund("VTI")]).await;
        assert!(complete);
        assert_eq!(list[0].instrument_id, None);
    }

    #[tokio::test]
    async fn a_transport_error_stops_lookups_and_isnt_cached() {
        let api = FakeApi::new()
            .with_instrument(instrument("VTI", VTI_ID))
            .with_instrument(instrument("VOO", VOO_ID))
            .instrument_error(AppError::network("timed out"));
        let funds = [fund("VTI"), fund("VOO")];
        let (list, complete) = resolve_broad_funds(&api, &funds).await;
        assert!(!complete);
        assert!(list.iter().all(|e| e.instrument_id.is_none()));
        assert_eq!(list.len(), 2);
        assert_eq!(
            api.calls().len(),
            1,
            "no more calls after a transport error"
        );
    }

    #[tokio::test]
    async fn broad_funds_resolve_once_per_run() {
        let shipped = broad_funds().expect("broad funds load");
        let mut api = FakeApi::new();
        for (i, f) in shipped.iter().enumerate() {
            api = api.with_instrument(instrument(&f.symbol, &format!("id-{i}")));
        }
        let cache = BroadFunds::new();
        let first = cache.list(&api).await.expect("list");
        assert_eq!(first.len(), shipped.len());
        assert!(first.iter().all(|e| e.instrument_id.is_some()));
        let calls = api.calls().len();
        assert_eq!(calls, shipped.len());
        let second = cache.list(&api).await.expect("list");
        assert_eq!(first, second);
        assert_eq!(api.calls().len(), calls, "second call uses the cache");
        let v = serde_json::to_value(&first[0]).expect("json");
        assert_eq!(v["symbol"], shipped[0].symbol.as_str());
        assert!(v.get("instrumentId").is_some());
        assert!(v.get("whatItIs").is_some());
        assert!(v.get("reviewNote").is_none());
    }

    #[tokio::test]
    async fn resolved_ids_come_from_the_cache_only_and_skip_nulls() {
        let shipped = broad_funds().expect("broad funds load");
        assert!(shipped.len() >= 2, "test needs two funds");
        // The first fund resolves, the second is unknown at ClearStreet (stays null).
        let mut api = FakeApi::new();
        for (i, f) in shipped.iter().enumerate() {
            if i != 1 {
                api = api.with_instrument(instrument(&f.symbol, &format!("id-{i}")));
            }
        }
        let cache = BroadFunds::new();
        assert!(cache.resolved_ids().is_empty(), "nothing cached yet");
        assert!(
            api.calls().is_empty(),
            "resolved_ids never looks anything up"
        );
        let list = cache.list(&api).await.expect("list");
        assert_eq!(list[1].instrument_id, None);
        let calls = api.calls().len();
        let ids = cache.resolved_ids();
        assert_eq!(ids.len(), shipped.len() - 1);
        assert_eq!(ids[0], "id-0");
        assert!(!ids.contains(&"id-1".to_string()));
        assert_eq!(api.calls().len(), calls, "no extra calls");
    }

    #[tokio::test]
    async fn resolved_ids_are_empty_after_an_incomplete_run() {
        let api = FakeApi::new().instrument_error(AppError::not_connected());
        let cache = BroadFunds::new();
        let _ = cache.list(&api).await.expect("list");
        assert!(cache.resolved_ids().is_empty());
    }

    /// A clock the test moves by hand.
    fn manual_clock() -> (Clock, Arc<Mutex<DateTime<Utc>>>) {
        let now = Arc::new(Mutex::new(
            DateTime::parse_from_rfc3339("2026-12-10T15:00:00Z")
                .expect("time")
                .with_timezone(&Utc),
        ));
        let n = now.clone();
        (Arc::new(move || *n.lock().expect("lock")), now)
    }

    #[tokio::test]
    async fn an_incomplete_run_is_retried_after_the_floor() {
        let api = FakeApi::new().instrument_error(AppError::not_connected());
        let (clock, now) = manual_clock();
        let cache = BroadFunds::with_clock(clock);
        let first = cache
            .list_with_status(&api)
            .await
            .expect("static list still returned");
        assert!(!first.complete);
        assert!(first.entries.iter().all(|e| e.instrument_id.is_none()));
        assert_eq!(api.calls().len(), 1);
        // Within RETRY_AFTER: the partial list, marked incomplete, without a lookup.
        *now.lock().expect("lock") += TimeDelta::minutes(4);
        let again = cache.list_with_status(&api).await.expect("list");
        assert!(!again.complete);
        assert_eq!(again.entries.len(), first.entries.len());
        assert_eq!(api.calls().len(), 1, "no retry within 5 minutes");
        // After it: tries again.
        *now.lock().expect("lock") += TimeDelta::minutes(2);
        let _ = cache.list_with_status(&api).await.expect("list");
        assert_eq!(api.calls().len(), 2, "not cached, so it tries again");
    }

    #[tokio::test]
    async fn a_partial_run_keeps_the_ids_that_resolved() {
        let shipped = broad_funds().expect("broad funds load");
        let first = &shipped[0];
        // The first lookup works, then the connection drops.
        let api = FakeApi::new()
            .with_instrument(instrument(&first.symbol, VTI_ID))
            .instrument_error_after(1, AppError::network("dropped"));
        let cache = BroadFunds::new();
        let list = cache.list_with_status(&api).await.expect("list");
        assert!(!list.complete);
        assert_eq!(list.entries[0].instrument_id.as_deref(), Some(VTI_ID));
        assert!(list.entries[1..].iter().all(|e| e.instrument_id.is_none()));
        let again = cache.list_with_status(&api).await.expect("list");
        assert_eq!(again, list, "the partial list is returned within the floor");
        assert!(
            cache.resolved_ids().is_empty(),
            "only complete runs feed the recorder"
        );
    }

    #[tokio::test]
    async fn resolution_is_single_flight() {
        let shipped = broad_funds().expect("broad funds load");
        let mut api = FakeApi::new();
        for (i, f) in shipped.iter().enumerate() {
            api = api.with_instrument(instrument(&f.symbol, &format!("id-{i}")));
        }
        let cache = BroadFunds::new();
        // A resolution is running (its lock is held): a second caller doesn't wait.
        let running = cache.running.try_lock().expect("free");
        let list = cache.list_with_status(&api).await.expect("list");
        assert!(!list.complete);
        assert_eq!(list.entries.len(), shipped.len());
        assert!(list.entries.iter().all(|e| e.instrument_id.is_none()));
        assert!(api.calls().is_empty(), "no second resolution");
        drop(running);
        let list = cache.list_with_status(&api).await.expect("list");
        assert!(list.complete);
    }
}
