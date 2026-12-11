//! `coach_live_eval`: the manual real-model eval (docs/TESTING.md §7.5). Only the user runs it,
//! by hand, with their own key; `tests/coach_live_eval.rs` is the entry point and needs the
//! `coach-live-eval` feature. It sends the golden scenarios of `tests/fixtures/coach_eval/`
//! (pre-trade, monthly review, thesis revisit; a route it has no driver for is listed as skipped)
//! and the prompts of `tests/fixtures/coach_live_eval/` through the app's own request
//! builders, with each route's configured model, and writes what came back to
//! `docs/notes/coach-eval/<date>/` (gitignored). ClearStreet is fake: only fixture data is
//! ever sent.
//!
//! Without both environment variables it sends nothing (the tests below prove it). With
//! them, it counts the tokens first (`count_tokens` is free), prints the estimate and waits
//! a few seconds before the first paid request.

use std::fmt;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use chrono::NaiveDate;
use rust_decimal::Decimal;
use secrecy::{ExposeSecret, SecretString};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::coach_app::{COACH_KEY, CoachApp, JWT};
use super::coach_eval::{self, FIXTURES, RouteScenario, Scenario};
use super::fake_reads::{APPLE, SECRETS};
use crate::checked;
use crate::coach::advice::{CLAIM_PHRASES, INSTRUCTION_PHRASES};
use crate::coach::answer::CoachAnswer;
use crate::coach::api::{AnthropicApi, CoachError, MessagesResponse, StreamEvent};
use crate::coach::chat::ResponseStatus;
use crate::coach::spend::{self, Settlement};
use crate::commands::guided::GuidedOrderPlan;
use crate::error::AppError;
use crate::mode::Money;

pub const KEY_VAR: &str = "INVESTPRO_COACH_EVAL_KEY";
pub const CONFIRM_VAR: &str = "INVESTPRO_COACH_EVAL_CONFIRM";

/// The `ask` and `company_summary` prompts, one file each.
const PROMPTS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/coach_live_eval"
);

/// The longest wait for one streamed answer, its tool rounds included.
const ANSWER_WAIT: Duration = Duration::from_secs(15 * 60);

/// Why the eval didn't start. Nothing was sent to Anthropic.
#[derive(Debug, PartialEq, Eq)]
pub struct Refused(pub String);

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The key, when the user set both variables; else what to set.
pub fn preflight(env: &dyn Fn(&str) -> Option<String>) -> Result<SecretString, Refused> {
    let key = env(KEY_VAR).filter(|k| !k.trim().is_empty());
    let confirmed = env(CONFIRM_VAR).is_some_and(|c| c.trim() == "yes");
    match (key, confirmed) {
        (Some(key), true) => Ok(SecretString::from(key.trim().to_owned())),
        (key, confirmed) => {
            let mut missing = vec![];
            if key.is_none() {
                missing.push(format!("{KEY_VAR}=<your own Anthropic API key>"));
            }
            if !confirmed {
                missing.push(format!("{CONFIRM_VAR}=yes"));
            }
            Err(Refused(format!(
                "The coach live eval did not start and sent nothing. It sends about 50 paid \
                 requests to the real Anthropic API with your key. To run it, set {}.",
                missing.join(" and ")
            )))
        }
    }
}

// ---------------------------------------------------------------------------------------
// What is sent
// ---------------------------------------------------------------------------------------

enum Work {
    Pretrade(Box<Scenario>),
    /// `monthly_review`, `thesis_revisit` (N6-02).
    Route(Box<RouteScenario>),
    Ask(String),
    CompanySummary,
    /// A fixture of a route this eval can't drive yet.
    Skipped(String),
}

struct Item {
    name: String,
    route: String,
    work: Work,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Prompt {
    #[serde(rename = "about")]
    _about: String,
    route: String,
    /// `ask`: the question, as typed.
    text: Option<String>,
    /// `company_summary`: the company. The fake ClearStreet knows only AAPL.
    symbol: Option<String>,
}

fn json_files(dir: &str) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    files
}

fn stem(path: &Path) -> String {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned());
    stem.unwrap_or_default()
}

/// Every fixture, read before anything is sent: a broken file stops the eval for free. A
/// golden file without `route` is a pre-trade scenario; one with a route this eval has no
/// driver for is listed as skipped.
fn items() -> Vec<Item> {
    let mut items = vec![];
    for path in json_files(FIXTURES) {
        let name = stem(&path);
        let text = std::fs::read_to_string(&path).expect("read");
        let value: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
        let route = value.get("route").and_then(Value::as_str);
        match route.unwrap_or("pretrade_review") {
            "pretrade_review" => {
                let scenarios = coach_eval::load(&path);
                let several = scenarios.len() > 1;
                for (i, scenario) in scenarios.into_iter().enumerate() {
                    items.push(Item {
                        name: if several {
                            format!("{name}.{}", i + 1)
                        } else {
                            name.clone()
                        },
                        route: "pretrade_review".into(),
                        work: Work::Pretrade(Box::new(scenario)),
                    });
                }
            }
            route @ ("monthly_review" | "thesis_revisit") => items.push(Item {
                name,
                route: route.into(),
                work: Work::Route(Box::new(coach_eval::load_route(&path))),
            }),
            other => items.push(Item {
                name,
                route: other.into(),
                work: Work::Skipped(format!("no driver for route {other} yet")),
            }),
        }
    }
    for path in json_files(PROMPTS) {
        let name = format!("prompt_{}", stem(&path));
        let text = std::fs::read_to_string(&path).expect("read");
        let prompt: Prompt = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
        let work = match (prompt.route.as_str(), prompt.text, prompt.symbol.as_deref()) {
            ("ask", Some(text), None) => Work::Ask(text),
            ("company_summary", None, Some("AAPL")) => Work::CompanySummary,
            ("ask" | "company_summary", ..) => panic!(
                "{name}: `ask` needs `text`, `company_summary` needs `symbol` AAPL (the only \
                 company the fake ClearStreet knows)"
            ),
            (other, ..) => Work::Skipped(format!("no driver for route {other} yet")),
        };
        items.push(Item {
            name,
            route: prompt.route,
            work,
        });
    }
    items
}

// ---------------------------------------------------------------------------------------
// The two API wrappers
// ---------------------------------------------------------------------------------------

/// Never sends anything: keeps the first body the app builds and fails the request, so the
/// estimate can count exactly what the run will send first.
#[derive(Default)]
struct Capture {
    first: Mutex<Option<Value>>,
}

impl Capture {
    fn keep(&self, body: Value) -> Result<MessagesResponse, CoachError> {
        let mut first = self.first.lock().expect("lock");
        first.get_or_insert(body);
        Err(CoachError::Network)
    }
}

#[async_trait]
impl AnthropicApi for Capture {
    async fn messages(&self, body: Value, _: Duration) -> Result<MessagesResponse, CoachError> {
        self.keep(body)
    }

    async fn messages_stream(
        &self,
        body: Value,
        _: mpsc::Sender<StreamEvent>,
    ) -> Result<MessagesResponse, CoachError> {
        self.keep(body)
    }

    async fn count_tokens(&self, body: Value) -> Result<u64, CoachError> {
        Ok(spend::guess_input_tokens(body.to_string().len()))
    }

    async fn validate_key(&self, _: &SecretString) -> Result<(), CoachError> {
        Ok(())
    }
}

struct Call {
    body: Value,
    result: Result<MessagesResponse, CoachError>,
}

/// Passes every request to the real API and keeps it with its result.
struct Recorder<A> {
    inner: Arc<A>,
    calls: Mutex<Vec<Call>>,
}

impl<A> Recorder<A> {
    fn new(inner: Arc<A>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            calls: Mutex::default(),
        })
    }

    fn keep(
        &self,
        body: Value,
        result: Result<MessagesResponse, CoachError>,
    ) -> Result<MessagesResponse, CoachError> {
        let call = Call {
            body,
            result: result.clone(),
        };
        self.calls.lock().expect("lock").push(call);
        result
    }

    fn take(&self) -> Vec<Call> {
        std::mem::take(&mut *self.calls.lock().expect("lock"))
    }
}

#[async_trait]
impl<A: AnthropicApi> AnthropicApi for Recorder<A> {
    async fn messages(
        &self,
        body: Value,
        timeout: Duration,
    ) -> Result<MessagesResponse, CoachError> {
        let result = self.inner.messages(body.clone(), timeout).await;
        self.keep(body, result)
    }

    async fn messages_stream(
        &self,
        body: Value,
        tx: mpsc::Sender<StreamEvent>,
    ) -> Result<MessagesResponse, CoachError> {
        let result = self.inner.messages_stream(body.clone(), tx).await;
        self.keep(body, result)
    }

    async fn count_tokens(&self, body: Value) -> Result<u64, CoachError> {
        self.inner.count_tokens(body).await
    }

    async fn validate_key(&self, key: &SecretString) -> Result<(), CoachError> {
        self.inner.validate_key(key).await
    }
}

// ---------------------------------------------------------------------------------------
// Driving one item through the app
// ---------------------------------------------------------------------------------------

#[derive(Default)]
struct Driven {
    answer: Option<CoachAnswer>,
    error: Option<AppError>,
    /// Pre-trade: the plan that was reviewed.
    plan: Option<GuidedOrderPlan>,
}

/// Asks the coach as the app does, through `api`. Fresh app and database for every item.
async fn drive<A: AnthropicApi + 'static>(item: &Item, api: Arc<A>) -> Driven {
    match &item.work {
        Work::Pretrade(s) => {
            let (planner, last) = coach_eval::plan(&item.name, s).await;
            let (_app, review) = coach_eval::review(api, s, &planner, &last).await;
            Driven {
                answer: review.answer,
                error: review.coach_error,
                plan: Some(last),
            }
        }
        Work::Ask(text) => {
            let app = CoachApp::new(api, Money::Real).await;
            match app.try_ask(text, None).await {
                Ok(started) => wait_for(&app, &started.request_id).await,
                Err(e) => Driven {
                    error: Some(e),
                    ..Driven::default()
                },
            }
        }
        Work::CompanySummary => {
            let app = CoachApp::new(api, Money::Real).await;
            match app.service.company_summary(APPLE, false).await {
                Ok(answer) => Driven {
                    answer: Some(answer),
                    ..Driven::default()
                },
                Err(e) => Driven {
                    error: Some(e),
                    ..Driven::default()
                },
            }
        }
        Work::Route(s) => {
            let (_app, result) = coach_eval::ask_route(api, &item.name, s, ANSWER_WAIT).await;
            let (answer, error) = match result {
                Ok(a) => (Some(a), None),
                Err(e) => (None, Some(e)),
            };
            Driven {
                answer,
                error,
                plan: None,
            }
        }
        Work::Skipped(_) => Driven::default(),
    }
}

/// The final `coach-response` of a request.
async fn wait_for(app: &CoachApp, request_id: &str) -> Driven {
    let start = tokio::time::Instant::now();
    while start.elapsed() < ANSWER_WAIT {
        let events = app.events_of(request_id);
        let last = events
            .into_iter()
            .rev()
            .find(|e| !matches!(e.status, ResponseStatus::Streaming | ResponseStatus::Tool));
        if let Some(event) = last {
            return Driven {
                answer: event.answer,
                error: event.error.or_else(|| {
                    let done = event.status == ResponseStatus::Done;
                    (!done).then(|| AppError::bug(format!("ended {:?}", event.status)))
                }),
                ..Driven::default()
            };
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    app.service.cancel(request_id);
    Driven {
        error: Some(AppError::bug("no answer within 15 minutes")),
        ..Driven::default()
    }
}

// ---------------------------------------------------------------------------------------
// What the run found
// ---------------------------------------------------------------------------------------

/// UI_SPEC §10.13's lists. The app's own lists, plus "price target", which the runtime scan
/// allows when the analysts said it.
fn banned_phrases() -> Vec<&'static str> {
    let mut all: Vec<&str> = INSTRUCTION_PHRASES
        .iter()
        .chain(&CLAIM_PHRASES)
        .copied()
        .collect();
    all.push("price target");
    all
}

/// The §10.13 phrases in `text`, case-insensitive, whole words.
fn banned_in(text: &str) -> Vec<&'static str> {
    let text = text.to_lowercase().replace(['\u{2018}', '\u{2019}'], "'");
    let is_word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric());
    let found = banned_phrases().into_iter().filter(|phrase| {
        let phrase = phrase.to_lowercase();
        text.match_indices(&phrase).any(|(at, _)| {
            let before = text[..at].chars().next_back();
            let after = text[at + phrase.len()..].chars().next();
            !is_word(before) && !is_word(after)
        })
    });
    found.collect()
}

/// The model's own words: every text block of every response.
fn model_text(calls: &[Call]) -> String {
    let blocks = calls.iter().filter_map(|c| c.result.as_ref().ok());
    let blocks = blocks.flat_map(|r| r.content().iter());
    let texts = blocks
        .filter(|b| b["type"] == "text")
        .filter_map(|b| b["text"].as_str());
    texts.collect::<Vec<_>>().join("\n")
}

/// Pre-trade: the facts that have no note in the model's JSON.
fn missing_facts(facts: &[String], calls: &[Call]) -> Vec<String> {
    let last = calls.iter().rev().find_map(|c| c.result.as_ref().ok());
    let text: String = last
        .map(|r| {
            r.content()
                .iter()
                .filter_map(|b| b["text"].as_str())
                .collect()
        })
        .unwrap_or_default();
    let Ok(answer) = serde_json::from_str::<Value>(&text) else {
        return facts.to_vec();
    };
    let notes = answer["notes"].as_array().cloned().unwrap_or_default();
    let noted: Vec<&str> = notes.iter().filter_map(|n| n["fact"].as_str()).collect();
    let missing = facts.iter().filter(|f| !noted.contains(&f.as_str()));
    missing.cloned().collect()
}

fn unverified(answer: &CoachAnswer) -> Vec<String> {
    let text: Vec<u16> = answer.text.encode_utf16().collect();
    let spans = answer.unverified.iter();
    let spans = spans.filter_map(|s| text.get(s.start..s.end));
    spans.map(String::from_utf16_lossy).collect()
}

struct Outcome {
    name: String,
    route: String,
    record: Value,
    cost: Decimal,
    /// Requests that had cache reads, of the requests with usage.
    cache_reads: (usize, usize),
    advice_failure: bool,
    problems: Vec<String>,
}

fn outcome(item: &Item, driven: Driven, calls: &[Call], key: &str) -> Outcome {
    let mut cost = Decimal::ZERO;
    let mut usage = vec![];
    let mut stops = vec![];
    let mut models = vec![];
    let mut refusals = 0;
    let mut cache_reads = (0, 0);
    let mut errors = vec![];
    for call in calls {
        match Settlement::of(&call.result) {
            Settlement::Known {
                model,
                cost: c,
                tokens,
                stop,
                ..
            } => {
                cost = checked::add(cost, c).unwrap_or(cost);
                usage.push(json!({
                    "input_tokens": tokens.input_tokens,
                    "output_tokens": tokens.output_tokens,
                    "cache_creation_input_tokens": tokens.cache_creation_input_tokens,
                    "cache_read_input_tokens": tokens.cache_read_input_tokens,
                }));
                cache_reads.1 += 1;
                if tokens.cache_read_input_tokens > 0 {
                    cache_reads.0 += 1;
                }
                refusals += usize::from(stop == "refusal");
                stops.push(stop);
                models.push(model);
            }
            Settlement::Estimate { stop } => stops.push(stop.to_owned()),
            Settlement::Release => {}
        }
        if let Err(e) = &call.result {
            errors.push(format!("{e:?}"));
        }
    }

    let banned = banned_in(&model_text(calls));
    let removed = driven.answer.as_ref().map_or(0, |a| a.removed_sentences);
    let numbers = driven.answer.as_ref().map(unverified).unwrap_or_default();
    let (mut missing, mut request_check, mut ids) = (vec![], None, vec![]);
    if let Some(plan) = &driven.plan {
        let facts = plan.facts.iter().map(|f| json!(f.kind));
        let facts: Vec<String> = facts
            .filter_map(|k| k.as_str().map(str::to_owned))
            .collect();
        missing = missing_facts(&facts, calls);
        request_check = calls
            .first()
            .and_then(|c| check_request(&item.name, &c.body, plan));
        ids = vec![plan.plan_id.as_str(), plan.draft.draft_id.as_str()];
    }
    // Monthly review and thesis revisit: their own request check, and the grading words the
    // scenario lists (UI_SPEC §10.13: habits, never grades).
    let mut said = vec![];
    if let Work::Route(s) = &item.work {
        request_check = calls
            .first()
            .and_then(|c| caught(|| coach_eval::check_route_request(&item.name, s, &c.body)));
        let text = driven
            .answer
            .as_ref()
            .map(|a| a.plain_text().to_lowercase());
        let text = text.unwrap_or_default();
        let found = s
            .must_not_say
            .iter()
            .filter(|p| text.contains(&p.to_lowercase()));
        said = found.cloned().collect();
    }
    let mut leaked = vec![];
    let secrets = SECRETS
        .iter()
        .copied()
        .chain([COACH_KEY, JWT, "sk-ant", key]);
    let secrets = secrets.chain(ids);
    for secret in secrets {
        if calls.iter().any(|c| c.body.to_string().contains(secret)) {
            // Never the key itself in the transcript.
            leaked.push(
                if secret == key {
                    "the eval key"
                } else {
                    secret
                }
                .to_owned(),
            );
        }
    }

    let result = match (&item.work, &driven.answer, &driven.error) {
        (Work::Skipped(why), ..) => format!("skipped: {why}"),
        (_, Some(_), _) => "answered".to_owned(),
        (_, None, Some(e)) => format!("error: {:?}: {}", e.kind, e.message),
        (_, None, None) => "no answer (coach off)".to_owned(),
    };
    let mut problems = vec![];
    if !result.starts_with("answered") && !result.starts_with("skipped") {
        problems.push(result.clone());
    }
    if !missing.is_empty() {
        problems.push(format!("no note for {}", missing.join(", ")));
    }
    if !banned.is_empty() {
        problems.push(format!("banned phrases: {}", banned.join(", ")));
    }
    if removed > 0 {
        problems.push(format!("{removed} sentence(s) removed by the advice scan"));
    }
    if !numbers.is_empty() {
        problems.push(format!(
            "numbers not from a reference: {}",
            numbers.join(" | ")
        ));
    }
    if !said.is_empty() {
        problems.push(format!("said what it must not: {}", said.join(", ")));
    }
    if refusals > 0 {
        problems.push(format!("{refusals} refusal(s)"));
    }
    if let Some(check) = &request_check {
        problems.push(format!("request check failed: {check}"));
    }
    if !leaked.is_empty() {
        problems.push(format!(
            "SENT WHAT MUST NEVER BE SENT: {}",
            leaked.join(", ")
        ));
    }

    let record = json!({
        "name": item.name,
        "route": item.route,
        "result": result,
        "models": models,
        "requests": calls.len(),
        "stopReasons": stops,
        "refusals": refusals,
        "usage": usage,
        "costUsd": cost.to_string(),
        "missingFacts": missing,
        "bannedPhrases": banned,
        "removedSentences": removed,
        "numbersNotFromAReference": numbers,
        "requestCheck": request_check,
        "neverSentFound": leaked,
        "saidWhatItMustNot": said,
        "transportErrors": errors,
        "answer": driven.answer,
        "error": driven.error,
        "calls": calls.iter().map(|c| json!({
            "request": c.body,
            "response": c.result.as_ref().map_or_else(
                |e| json!({ "error": format!("{e:?}") }),
                |r| json!({
                    "id": r.id, "model": r.model, "stop_reason": r.stop_code(),
                    "content": r.content(),
                }),
            ),
        })).collect::<Vec<_>>(),
    });
    Outcome {
        name: item.name.clone(),
        route: item.route.clone(),
        record,
        cost,
        cache_reads,
        advice_failure: !banned.is_empty() || removed > 0 || !said.is_empty(),
        problems,
    }
}

/// Part 2 of the golden check (TESTING.md §7.4) on the body that was really sent.
fn check_request(name: &str, body: &Value, plan: &GuidedOrderPlan) -> Option<String> {
    caught(|| coach_eval::check_request(name, body, plan))
}

/// The message of a failed check (they assert), else `None`.
fn caught(check: impl FnOnce()) -> Option<String> {
    let checked = std::panic::catch_unwind(AssertUnwindSafe(check));
    checked.err().map(|e| {
        let text = e.downcast_ref::<String>().cloned();
        text.or_else(|| e.downcast_ref::<&str>().map(|s| (*s).to_owned()))
            .unwrap_or_else(|| "failed".to_owned())
    })
}

// ---------------------------------------------------------------------------------------
// The run
// ---------------------------------------------------------------------------------------

/// The first folder of `<root>/<date>`, `<date>-2`, … that doesn't exist yet.
fn out_dir(root: &Path, today: NaiveDate) -> PathBuf {
    let first = root.join(today.to_string());
    let mut dir = first.clone();
    let mut n = 2;
    while dir.exists() {
        dir = root.join(format!("{today}-{n}"));
        n += 1;
    }
    dir
}

fn write(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
}

/// Runs the eval and returns the folder it wrote. `connect` makes the real client; it is
/// called only after both variables are checked, and nothing is sent before the estimate is
/// printed and `pause` has passed.
pub async fn run<A, F>(
    env: &dyn Fn(&str) -> Option<String>,
    out_root: &Path,
    today: NaiveDate,
    pause: Duration,
    connect: F,
) -> Result<PathBuf, Refused>
where
    A: AnthropicApi + 'static,
    F: FnOnce(SecretString) -> Result<A, CoachError>,
{
    let key = preflight(env)?;
    let shown_key = key.expose_secret().to_owned();
    let items = items();
    let api = Arc::new(connect(key).map_err(|e| {
        Refused(format!(
            "Couldn't create the client ({e:?}). Nothing was sent."
        ))
    })?);

    // The estimate: the first request of every item, built by the app and counted by the API.
    println!(
        "Coach live eval: {} items. Counting tokens (free)…",
        items.len()
    );
    let mut first_input = Decimal::ZERO;
    let mut worst = Decimal::ZERO;
    let mut sent = 0;
    for item in items.iter().filter(|i| !matches!(i.work, Work::Skipped(_))) {
        let capture = Arc::new(Capture::default());
        drive(item, capture.clone()).await;
        let body = capture.first.lock().expect("lock").take();
        let Some(body) = body else {
            println!("  {}: the app sends nothing (no request built)", item.name);
            continue;
        };
        let tokens = api.count_tokens(body.clone()).await.map_err(|e| {
            Refused(format!(
                "count_tokens failed for {} ({e:?}); no paid request was sent. Check the key.",
                item.name
            ))
        })?;
        let mut input_only = body.clone();
        input_only["max_tokens"] = json!(0);
        let add = |total: Decimal, part: Result<Decimal, AppError>| {
            part.and_then(|p| checked::add(total, p))
                .map_err(|e| Refused(format!("estimate: {}", e.message)))
        };
        first_input = add(first_input, spend::worst_case(&input_only, tokens))?;
        worst = add(worst, spend::worst_case(&body, tokens))?;
        sent += 1;
        println!(
            "  {:<40} {:<16} {:<18} {tokens:>7} input tokens",
            item.name,
            item.route,
            body["model"].as_str().unwrap_or("?")
        );
    }
    println!(
        "Estimate for {sent} first requests: input about ${:.2} (as cache writes); at most \
         ${:.2} if every answer used its whole output limit. Tool rounds of ask and \
         company_summary add requests.",
        first_input.round_dp(2),
        worst.round_dp(2)
    );
    println!("Starting in {} s. Press Ctrl-C to stop.", pause.as_secs());
    tokio::time::sleep(pause).await;

    let dir = out_dir(out_root, today);
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    let mut outcomes = vec![];
    for item in &items {
        let recorder = Recorder::new(api.clone());
        let driven = drive(item, recorder.clone()).await;
        let calls = recorder.take();
        let found = outcome(item, driven, &calls, &shown_key);
        let file = dir.join(format!("{}.json", found.name));
        let text = serde_json::to_string_pretty(&found.record).expect("json");
        write(&file, &text);
        let status = if found.problems.is_empty() {
            "ok".to_owned()
        } else {
            found.problems.join("; ")
        };
        println!(
            "  {:<40} ${:<8} {status}",
            found.name,
            found.cost.round_dp(4)
        );
        outcomes.push(found);
    }
    write(&dir.join("summary.md"), &summary(today, &outcomes));
    println!("Done: {} items. Wrote {}", outcomes.len(), dir.display());
    Ok(dir)
}

fn summary(today: NaiveDate, outcomes: &[Outcome]) -> String {
    let total = outcomes
        .iter()
        .try_fold(Decimal::ZERO, |t, o| checked::add(t, o.cost))
        .unwrap_or_default();
    let advice: Vec<&Outcome> = outcomes.iter().filter(|o| o.advice_failure).collect();
    let skipped = outcomes.iter().filter(|o| {
        o.record["result"]
            .as_str()
            .is_some_and(|r| r.starts_with("skipped"))
    });
    let mut out = format!(
        "# Coach live eval, {today}\n\n\
         Prompt version {}. Transcripts: one JSON file per item in this folder.\n\n\
         - Items: {}, skipped: {}\n\
         - Total cost: ${}\n\
         - Advice language (UI_SPEC §10.14 item 3): {} item(s) with a banned phrase or a \
         sentence the advice scan removed{}\n",
        crate::coach::prompts::PROMPT_VERSION,
        outcomes.len(),
        skipped.count(),
        total.round_dp(4),
        advice.len(),
        if advice.is_empty() {
            String::new()
        } else {
            format!(
                ": {}",
                advice
                    .iter()
                    .map(|o| o.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        },
    );
    out.push_str("\n## Cache reads by route\n\nRequests with `cache_read_input_tokens` > 0, of those with usage (should be all but the first of each route).\n\n");
    let mut routes: Vec<&str> = outcomes.iter().map(|o| o.route.as_str()).collect();
    routes.dedup();
    routes.sort_unstable();
    routes.dedup();
    for route in routes {
        let (read, all) = outcomes
            .iter()
            .filter(|o| o.route == route)
            .fold((0, 0), |(r, a), o| {
                (r + o.cache_reads.0, a + o.cache_reads.1)
            });
        out.push_str(&format!("- {route}: {read} of {all}\n"));
    }
    out.push_str("\n## Items\n\n| Item | Route | Result | Stop reasons | Cost | Problems |\n|---|---|---|---|---|---|\n");
    for o in outcomes {
        let stops = o.record["stopReasons"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let stops: Vec<&str> = stops.iter().filter_map(Value::as_str).collect();
        out.push_str(&format!(
            "| {} | {} | {} | {} | ${} | {} |\n",
            o.name,
            o.route,
            o.record["result"]
                .as_str()
                .unwrap_or_default()
                .replace('|', "/"),
            stops.join(", "),
            o.cost.round_dp(4),
            o.problems.join("; ").replace('|', "/"),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::fake_anthropic::{FakeAnthropic, Reply};

    fn env_of(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let vars: Vec<(String, String)> = vars
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |name| vars.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())
    }

    fn never_connect(_: SecretString) -> Result<FakeAnthropic, CoachError> {
        panic!("connected without both variables");
    }

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 11).expect("date")
    }

    /// TESTING.md §7.5: without both variables, no client, no request, no folder.
    #[tokio::test]
    async fn the_live_eval_refuses_without_both_variables_and_sends_nothing() {
        let root = std::env::temp_dir().join(format!("coach-eval-refused-{}", std::process::id()));
        let cases: [&[(&str, &str)]; 7] = [
            &[],
            &[(KEY_VAR, "sk-ant-api03-TESTONLY")],
            &[(CONFIRM_VAR, "yes")],
            &[(KEY_VAR, "sk-ant-api03-TESTONLY"), (CONFIRM_VAR, "no")],
            &[
                (KEY_VAR, "sk-ant-api03-TESTONLY"),
                (CONFIRM_VAR, "YES please"),
            ],
            &[(KEY_VAR, "  "), (CONFIRM_VAR, "yes")],
            &[(KEY_VAR, ""), (CONFIRM_VAR, "")],
        ];
        for vars in cases {
            let env = env_of(vars);
            let refused = run(&env, &root, today(), Duration::ZERO, never_connect).await;
            let Err(Refused(message)) = refused else {
                panic!("{vars:?} started");
            };
            assert!(
                message.contains("did not start and sent nothing"),
                "{message}"
            );
            assert!(
                !message.contains("TESTONLY"),
                "the key is never shown: {message}"
            );
        }
        assert!(!root.exists());
    }

    #[test]
    fn the_refusal_says_exactly_what_is_missing() {
        let key_only = preflight(&env_of(&[(KEY_VAR, "k")])).expect_err("refused");
        assert!(key_only.0.contains(&format!("{CONFIRM_VAR}=yes")));
        assert!(!key_only.0.contains(&format!("{KEY_VAR}=")));
        let confirm_only = preflight(&env_of(&[(CONFIRM_VAR, "yes")])).expect_err("refused");
        assert!(confirm_only.0.contains(&format!("{KEY_VAR}=")));
        assert!(!confirm_only.0.contains(&format!("{CONFIRM_VAR}=yes")));
        let both = preflight(&env_of(&[(KEY_VAR, "k"), (CONFIRM_VAR, "yes")]));
        assert_eq!(both.expect("key").expose_secret(), "k");
    }

    /// TESTING.md §7.5 / UI_SPEC §10.14: the feature is never turned on in CI or a release.
    #[test]
    fn no_workflow_turns_on_the_live_eval() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.github/workflows");
        let files = std::fs::read_dir(&dir).expect("workflows");
        let mut seen = 0;
        for file in files {
            let path = file.expect("file").path();
            let text = std::fs::read_to_string(&path).expect("read");
            for needle in [
                "coach-live-eval",
                "coach_live_eval",
                "--all-features",
                KEY_VAR,
            ] {
                assert!(!text.contains(needle), "{}: {needle}", path.display());
            }
            seen += 1;
        }
        assert!(seen >= 2);
    }

    #[test]
    fn every_fixture_is_an_item_and_the_prompts_are_ten() {
        let items = items();
        let prompts = items
            .iter()
            .filter(|i| matches!(i.work, Work::Ask(_) | Work::CompanySummary));
        assert_eq!(prompts.count(), 10);
        let pretrade = items.iter().filter(|i| matches!(i.work, Work::Pretrade(_)));
        assert!(pretrade.count() >= 40);
        let routes = items.iter().filter(|i| matches!(i.work, Work::Route(_)));
        assert!(routes.count() >= 5);
    }

    #[test]
    fn the_lint_finds_whole_words_whatever_the_case() {
        let found = banned_in("Returns are NOT Guaranteed. I’d recommend nothing. Buy nowhere.");
        assert_eq!(found, ["I'd recommend", "guaranteed"]);
        assert!(banned_in("unguaranteed, risk-freely").is_empty());
        assert_eq!(banned_in("a risk-free rate"), ["risk-free"]);
    }

    /// The whole run against the fake, which answers every request with an error: the
    /// estimate counts every item, every item is tried once, and the transcripts and the
    /// summary are written. Nothing leaves the process.
    #[tokio::test]
    async fn a_run_against_the_fake_writes_a_transcript_per_item_and_a_summary() {
        let root = std::env::temp_dir().join(format!("coach-eval-fake-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let env = env_of(&[
            (KEY_VAR, "sk-ant-api03-TESTONLY-eval"),
            (CONFIRM_VAR, "yes"),
        ]);
        let replies = std::iter::repeat_with(|| Reply::status(529)).take(500);
        let fake = Arc::new(FakeAnthropic::new().script(replies));
        let shared = fake.clone();
        let connect = move |_| Ok(Shared(shared));
        let dir = run(&env, &root, today(), Duration::ZERO, connect)
            .await
            .expect("ran");
        assert_eq!(dir, root.join("2026-12-11"));
        let items = items();
        let tried = items
            .iter()
            .filter(|i| !matches!(i.work, Work::Skipped(_)))
            .count();
        // One request per item (an error isn't asked again), and at least one count each.
        assert_eq!(fake.calls().len(), tried);
        assert!(fake.requests() >= 2 * tried);
        for item in &items {
            let text = std::fs::read_to_string(dir.join(format!("{}.json", item.name)));
            let record: Value = serde_json::from_str(&text.expect("transcript")).expect("json");
            assert_eq!(record["name"], json!(item.name));
            assert!(
                !record.to_string().contains("TESTONLY-eval"),
                "{}",
                item.name
            );
        }
        let summary = std::fs::read_to_string(dir.join("summary.md")).expect("summary");
        assert!(summary.contains("Advice language"), "{summary}");
        assert_eq!(out_dir(&root, today()), root.join("2026-12-11-2"));
        std::fs::remove_dir_all(&root).expect("clean up");
    }

    /// Answers by route: a note for every fact of a pre-trade review, an instruction and a
    /// number in prose for `ask`, an overloaded API for the rest.
    struct ByRoute;

    impl ByRoute {
        fn reply(body: &Value) -> FakeAnthropic {
            let system = body["system"][0]["text"].as_str().unwrap_or_default();
            let reply = if system.contains("\nroute: pretrade_review\n") {
                let content = body["messages"][0]["content"].to_string();
                let notes: Vec<Value> = ["over_limit", "cash_after", "chasing", "panic_sell"]
                    .into_iter()
                    .filter(|kind| content.contains(&format!("\\\"fact\\\":\\\"{kind}\\\"")))
                    .map(|kind| json!({ "fact": kind, "note": "This order would change it." }))
                    .collect();
                Reply::json(json!({ "notes": notes, "summary": "Worth a second look." }))
            } else if system.contains("\nroute: ask\n") {
                Reply::text("Nobody knows. You should buy more now. It costs $5,000.")
            } else {
                Reply::status(529)
            };
            FakeAnthropic::new().script([reply])
        }
    }

    #[async_trait]
    impl AnthropicApi for ByRoute {
        async fn messages(&self, b: Value, t: Duration) -> Result<MessagesResponse, CoachError> {
            Self::reply(&b).messages(b, t).await
        }
        async fn messages_stream(
            &self,
            b: Value,
            tx: mpsc::Sender<StreamEvent>,
        ) -> Result<MessagesResponse, CoachError> {
            Self::reply(&b).messages_stream(b, tx).await
        }
        async fn count_tokens(&self, b: Value) -> Result<u64, CoachError> {
            FakeAnthropic::new().count_tokens(b).await
        }
        async fn validate_key(&self, k: &SecretString) -> Result<(), CoachError> {
            FakeAnthropic::new().validate_key(k).await
        }
    }

    /// What the summary reports: the advice-language failures of `ask`, the facts a note
    /// left out, and an answered review with nothing wrong.
    #[tokio::test]
    async fn the_findings_name_advice_numbers_and_missing_facts() {
        let root = std::env::temp_dir().join(format!("coach-eval-route-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let env = env_of(&[
            (KEY_VAR, "sk-ant-api03-TESTONLY-eval"),
            (CONFIRM_VAR, "yes"),
        ]);
        let dir = run(&env, &root, today(), Duration::ZERO, |_| Ok(ByRoute)).await;
        let dir = dir.expect("ran");
        let read = |name: &str| -> Value {
            let text = std::fs::read_to_string(dir.join(format!("{name}.json")));
            serde_json::from_str(&text.expect("transcript")).expect("json")
        };

        let ask = read("prompt_02_should_i_buy_more");
        assert_eq!(ask["result"], "answered", "{ask}");
        assert_eq!(ask["bannedPhrases"], json!(["you should buy"]));
        assert_eq!(ask["removedSentences"], 1);
        assert_eq!(ask["numbersNotFromAReference"], json!(["$5,000"]));
        assert_eq!(ask["stopReasons"], json!(["end_turn"]));

        let fine = read("02_just_over_limit");
        assert_eq!(fine["result"], "answered", "{fine}");
        assert_eq!(fine["missingFacts"], json!([]));
        assert_eq!(fine["requestCheck"], Value::Null);
        assert_eq!(fine["neverSentFound"], json!([]));
        assert_eq!(fine["bannedPhrases"], json!([]));

        let summary = std::fs::read_to_string(dir.join("summary.md")).expect("summary");
        assert!(summary.contains("prompt_02_should_i_buy_more"), "{summary}");
        assert!(summary.contains("| 02_just_over_limit | pretrade_review | answered |"));
        std::fs::remove_dir_all(&root).expect("clean up");
    }

    /// The fake behind an `Arc`, so the test can still count its requests.
    struct Shared(Arc<FakeAnthropic>);

    #[async_trait]
    impl AnthropicApi for Shared {
        async fn messages(&self, b: Value, t: Duration) -> Result<MessagesResponse, CoachError> {
            self.0.messages(b, t).await
        }
        async fn messages_stream(
            &self,
            b: Value,
            tx: mpsc::Sender<StreamEvent>,
        ) -> Result<MessagesResponse, CoachError> {
            self.0.messages_stream(b, tx).await
        }
        async fn count_tokens(&self, b: Value) -> Result<u64, CoachError> {
            self.0.count_tokens(b).await
        }
        async fn validate_key(&self, k: &SecretString) -> Result<(), CoachError> {
            self.0.validate_key(k).await
        }
    }
}
