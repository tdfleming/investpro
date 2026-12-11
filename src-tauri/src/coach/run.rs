//! [`run`]: one coach request from question to checked answer. Every route goes through it.
//!
//! ```text
//! cache ─hit→ answer
//!   └miss→ [ pre-flight → request → settle → stop_reason ] → answer → process → cache
//!              ↑ tools (≤ 6 rounds) ←─────────┘ tool_use
//! ```
//!
//! Requests go out only through [`CoachSend`], which is [`CoachGate`] in the app: it checks
//! consent, key and spend cap before every request, those of the tool loop included, and
//! counts every request afterwards, also one that failed or was cancelled.

use std::pin::pin;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Duration, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};

use super::answer::{CoachAnswer, FactBook, MAX_ANSWER_BYTES, StreamFilter, process};
use super::api::{
    CoachEffort, CoachError, CoachModel, Finish, MessagesRequest, MessagesResponse, StreamEvent,
};
use super::cache::{self, CacheKey, CoachCache};
use super::client::REQUEST_TIMEOUT;
use super::context::{
    CoachScreenContext, LocalReads, RouteData, Scope, Turn, history_messages, user_content,
};
use super::gate::CoachGate;
use super::prompts;
use super::route::CoachRoute;
use super::spend::Settlement;
use super::tools::{self, Sources};
use crate::checked;
use crate::commands::accounts::new_york_date;
use crate::db;
use crate::error::AppError;

/// SAFETY.md C-3: times the model may look things up in one request.
pub const MAX_TOOL_ROUNDS: usize = 6;
/// Tool calls run in one round; the rest get an error result.
const MAX_CALLS_PER_ROUND: usize = 20;

const LAST_ROUND: &str =
    "You can't look up anything else for this request. Answer now with what you have.";

/// A response and what it cost.
pub struct Sent {
    pub response: MessagesResponse,
    /// In dollars. Zero when the API didn't report the usage.
    pub cost: Decimal,
}

/// Sends one model request: the check before it and the bookkeeping after it are part of
/// sending, so [`run`] can't skip them. Dropping the future stops the request.
#[async_trait]
pub trait CoachSend: Send + Sync {
    /// Streamed when `progress` is given. An error ends the run.
    async fn send(
        &self,
        route: CoachRoute,
        body: Value,
        progress: Option<mpsc::Sender<StreamEvent>>,
    ) -> Result<Sent, AppError>;
}

#[async_trait]
impl CoachSend for Arc<CoachGate> {
    async fn send(
        &self,
        route: CoachRoute,
        body: Value,
        progress: Option<mpsc::Sender<StreamEvent>>,
    ) -> Result<Sent, AppError> {
        let response = match progress {
            Some(tx) => self.messages_stream(route, body, tx).await?,
            None => self.messages(route, body, REQUEST_TIMEOUT).await?,
        };
        let result = Ok(response);
        let cost = match Settlement::of(&result) {
            Settlement::Known { cost, .. } => cost,
            Settlement::Estimate { .. } | Settlement::Release => Decimal::ZERO,
        };
        Ok(Sent {
            response: result?,
            cost,
        })
    }
}

/// Stops a run: the partial answer is dropped and nothing is cached.
#[derive(Clone, Debug)]
pub struct Cancel(Arc<watch::Sender<bool>>);

impl Default for Cancel {
    fn default() -> Self {
        Self(Arc::new(watch::Sender::new(false)))
    }
}

impl Cancel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.send_replace(true);
    }

    pub fn is_cancelled(&self) -> bool {
        *self.0.borrow()
    }

    pub(super) async fn cancelled(&self) {
        // Can't fail: `self` keeps the sender alive.
        let _ = self.0.subscribe().wait_for(|c| *c).await;
    }
}

/// Progress for the `coach-response` event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunEvent {
    /// Whole, checked sentences with the figures written out. Safe to show.
    TextDelta(String),
    /// "Looking up {label}…".
    Tool { label: &'static str },
}

pub type Compose = Box<dyn Fn(&Value) -> Option<String> + Send + Sync>;

/// What the answer is.
pub enum Output {
    /// Text for the restricted renderer.
    Text,
    /// Structured output (C-4): the API holds the model to `schema`.
    Json {
        schema: Value,
        /// The text to show, taken from the JSON. It is processed like any answer. `None`
        /// when the JSON isn't usable.
        compose: Compose,
    },
}

/// When and how to keep the answer.
pub struct CachePolicy {
    /// What was asked (an instrument id, a month, a term id). The money, account and plan
    /// version are added by [`run`] for a route that is about the user.
    pub input: Value,
    /// The New York date it is for. `None` when it isn't about a day or the user
    /// (`explain_term`).
    pub as_of_date: Option<NaiveDate>,
    pub ttl: Duration,
    /// Skip the stored answer and replace it.
    pub refresh: bool,
}

pub struct RunRequest {
    pub route: CoachRoute,
    pub model: CoachModel,
    pub effort: CoachEffort,
    /// Sent exactly as typed.
    pub question: Option<String>,
    /// Earlier turns, oldest first.
    pub history: Vec<Turn>,
    pub screen: Option<CoachScreenContext>,
    /// Facts the route puts in the prompt itself.
    pub data: RouteData,
    pub output: Output,
    pub cache: Option<CachePolicy>,
}

/// What a run needs from the rest of the app.
pub struct RunDeps<'a> {
    /// `Arc<CoachGate>` in the app.
    pub sender: &'a dyn CoachSend,
    pub cache: &'a dyn CoachCache,
    pub sources: &'a Sources<'a>,
    pub cancel: &'a Cancel,
    pub progress: &'a (dyn Fn(RunEvent) + Send + Sync),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Completed {
    pub answer: CoachAnswer,
    /// The model's JSON for [`Output::Json`]; `None` when the answer came from the cache.
    /// Untrusted: check it before use (C-4).
    pub json: Option<Value>,
}

/// Runs one request. A cached answer is returned without a check, since nothing is sent:
/// the caller decides whether to show one while the coach is off.
pub async fn run(deps: &RunDeps<'_>, request: RunRequest) -> Result<Completed, AppError> {
    let now = deps.sources.now;
    let (local, scope) = (&deps.sources.local, &deps.sources.scope);
    let key = match &request.cache {
        Some(policy) => Some(cache_key(local, scope, &request, policy).await?),
        None => None,
    };
    if let (Some(key), Some(policy)) = (&key, &request.cache)
        && !policy.refresh
        && let Some(answer) = lookup(deps.cache, key, now).await
    {
        return Ok(Completed { answer, json: None });
    }

    let completed = ask(deps, &request).await?;

    if let (Some(key), Some(policy)) = (&key, &request.cache) {
        let row = cache::row(key, &completed.answer, policy.ttl, new_york_date(now), now);
        if let Err(e) = deps.cache.put(row).await {
            tracing::warn!(kind = ?e.kind, "couldn't store a coach answer");
        }
    }
    Ok(completed)
}

/// The stored answer [`run`] would give without a request.
pub async fn stored(
    cache: &dyn CoachCache,
    local: &LocalReads,
    scope: &Scope,
    now: DateTime<Utc>,
    request: &RunRequest,
) -> Result<Option<CoachAnswer>, AppError> {
    let Some(policy) = request.cache.as_ref().filter(|p| !p.refresh) else {
        return Ok(None);
    };
    let key = cache_key(local, scope, request, policy).await?;
    Ok(lookup(cache, &key, now).await)
}

async fn lookup(cache: &dyn CoachCache, key: &CacheKey, now: DateTime<Utc>) -> Option<CoachAnswer> {
    match cache.get(&key.id(), now).await {
        Ok(row) => row.map(|row| row.answer.as_cached()),
        Err(e) => {
            tracing::warn!(kind = ?e.kind, "couldn't read the coach cache");
            None
        }
    }
}

/// An answer about the user's money must never be served for other money, another account or
/// an older plan, so those are part of the key of every such route.
async fn cache_key(
    local: &LocalReads,
    scope: &Scope,
    request: &RunRequest,
    policy: &CachePolicy,
) -> Result<CacheKey, AppError> {
    let mut input = json!({ "input": policy.input });
    if request.route.about_the_user() {
        let plan = local.plan().await?;
        input["money"] = json!(scope.money);
        input["account"] = json!(scope.account_id);
        input["plan_version"] = json!(plan.map(|p| p.version));
    }
    Ok(CacheKey::new(
        request.route,
        request.model,
        &input,
        policy.as_of_date,
    ))
}

fn cost_text(cost: Decimal) -> String {
    format!("{:.4}", cost.round_dp(4))
}

async fn ask(deps: &RunDeps<'_>, request: &RunRequest) -> Result<Completed, AppError> {
    let route = request.route;
    let src = deps.sources;
    let mut book = request.data.book.clone();
    let mut filter = StreamFilter::default();
    let mut cost = Decimal::ZERO;

    let mut messages = history_messages(&request.history);
    let content = user_content(
        route.about_the_user().then_some(&src.scope),
        request.screen.as_ref(),
        &request.data,
        request.question.as_deref(),
        src.now,
    );
    messages.push(json!({ "role": "user", "content": content }));
    let mut api_request = MessagesRequest {
        model: request.model,
        max_tokens: route.max_tokens(),
        effort: request.effort,
        system: prompts::system_blocks(route),
        tools: tools::definitions(route),
        messages,
        format: match &request.output {
            Output::Text => None,
            Output::Json { schema, .. } => Some(json!({ "type": "json_schema", "schema": schema })),
        },
    };

    for round in 0..=MAX_TOOL_ROUNDS {
        if deps.cancel.is_cancelled() {
            return Err(CoachError::Cancelled.into());
        }
        let Sent {
            response,
            cost: paid,
        } = send(deps, route, api_request.body(), &book, &mut filter).await?;
        cost = checked::add(cost, paid)?;

        // C-9: `finish` looks at `stop_reason` before any content.
        match response.finish(route.as_str())? {
            Finish::Answer { text } => {
                if text.len() > MAX_ANSWER_BYTES {
                    return Err(CoachError::TooLarge.into());
                }
                if deps.cancel.is_cancelled() {
                    return Err(CoachError::Cancelled.into());
                }
                let (text, json) = match &request.output {
                    Output::Text => (text, None),
                    Output::Json { compose, .. } => {
                        let json: Value = serde_json::from_str(&text)
                            .map_err(|_| CoachError::BadResponse("not the JSON asked for"))?;
                        let text = compose(&json)
                            .ok_or(CoachError::BadResponse("the JSON isn't usable"))?;
                        (text, Some(json))
                    }
                };
                if matches!(request.output, Output::Text)
                    && let Some(rest) = filter.finish(&book)
                    && route.streams()
                {
                    (deps.progress)(RunEvent::TextDelta(rest));
                }
                let answer = finished_answer(request, &response, &text, &book, cost, src)?;
                return Ok(Completed { answer, json });
            }
            Finish::ToolUse {
                tools: calls,
                assistant_content,
            } => {
                if round == MAX_TOOL_ROUNDS {
                    break;
                }
                if let Some(rest) = filter.finish(&book)
                    && route.streams()
                {
                    (deps.progress)(RunEvent::TextDelta(format!("{rest}\n\n")));
                }
                // Exactly as received, thinking blocks included: the API checks them.
                api_request
                    .messages
                    .push(json!({ "role": "assistant", "content": assistant_content }));
                let mut results = Vec::with_capacity(calls.len() + 1);
                for (i, call) in calls.iter().enumerate() {
                    if i >= MAX_CALLS_PER_ROUND {
                        results.push(json!({
                            "type": "tool_result", "tool_use_id": call.id, "is_error": true,
                            "content": "Too many lookups at once.",
                        }));
                        continue;
                    }
                    let label = tools::tool_label(route, &call.name);
                    (deps.progress)(RunEvent::Tool { label });
                    tokio::select! {
                        biased;
                        () = deps.cancel.cancelled() => return Err(CoachError::Cancelled.into()),
                        result = tools::run_tool(src, route, &mut book, call) => {
                            results.push(result);
                        }
                    }
                }
                if round + 1 == MAX_TOOL_ROUNDS {
                    results.push(json!({ "type": "text", "text": LAST_ROUND }));
                }
                api_request
                    .messages
                    .push(json!({ "role": "user", "content": results }));
            }
        }
    }
    tracing::warn!(route = route.as_str(), "coach used up its tool rounds");
    Err(CoachError::BadResponse("too many tool rounds").into())
}

/// One model request. Text for the UI goes out sentence by sentence through `filter`; the
/// text of a route that only streams to here is in the response. An answer that gets too long
/// is stopped: dropping the call counts it.
async fn send(
    deps: &RunDeps<'_>,
    route: CoachRoute,
    body: Value,
    book: &FactBook,
    filter: &mut StreamFilter,
) -> Result<Sent, AppError> {
    let (tx, mut rx) = mpsc::channel(64);
    let progress = route.uses_stream().then_some(tx);
    let mut open = progress.is_some();
    let mut size = 0;
    let mut call = pin!(deps.sender.send(route, body, progress));
    let mut cancelled = pin!(deps.cancel.cancelled());
    let mut on_event = |event: StreamEvent| {
        // A tool's label is shown when it runs, once its name is known to be allowed.
        let StreamEvent::TextDelta(delta) = event else {
            return Ok(());
        };
        size += delta.len();
        if size > MAX_ANSWER_BYTES {
            return Err(CoachError::TooLarge);
        }
        if route.streams()
            && let Some(text) = filter.push(&delta, book)
        {
            (deps.progress)(RunEvent::TextDelta(text));
        }
        Ok(())
    };
    loop {
        tokio::select! {
            biased;
            () = &mut cancelled => return Err(CoachError::Cancelled.into()),
            event = rx.recv(), if open => match event {
                Some(event) => on_event(event)?,
                None => open = false,
            },
            result = &mut call => {
                while let Ok(event) = rx.try_recv() {
                    on_event(event)?;
                }
                return result;
            }
        }
    }
}

fn finished_answer(
    request: &RunRequest,
    response: &MessagesResponse,
    text: &str,
    book: &FactBook,
    cost: Decimal,
    src: &Sources<'_>,
) -> Result<CoachAnswer, AppError> {
    let done = process(text, book);
    if done.plain.trim().is_empty() {
        return Err(CoachError::BadResponse("an empty answer").into());
    }
    if done.removed_sentences > 0 {
        tracing::warn!(
            route = request.route.as_str(),
            count = done.removed_sentences,
            "removed advice from a coach answer"
        );
    }
    Ok(CoachAnswer {
        answer_id: uuid::Uuid::now_v7().to_string(),
        route: request.route,
        model: request.model,
        // The API may name the same model with a date; only a fallback is another model.
        served_by: if response.served_by_fallback() {
            response.model.clone()
        } else {
            request.model.id().to_owned()
        },
        text: done.text,
        figures: done.figures,
        citations: done.citations,
        unverified: done.unverified,
        removed_sentences: done.removed_sentences,
        as_of: db::ts(src.now),
        cached: false,
        cost_usd: cost_text(cost),
    })
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;
