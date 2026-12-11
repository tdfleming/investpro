//! [`run`]: one coach request from question to checked answer. Every route goes through it.
//!
//! ```text
//! cache ─hit→ answer
//!   └miss→ [ pre-flight → request → settle → stop_reason ] → answer → process → cache
//!              ↑ tools (≤ 6 rounds) ←─────────┘ tool_use
//! ```
//!
//! The consent, cap and usage code plugs in through [`RunHooks`]: nothing is sent without a
//! pre-flight check, and whatever was sent is settled, also when it failed or was cancelled.

use std::pin::pin;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{Duration, NaiveDate};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};

use super::answer::{CoachAnswer, FactBook, StreamFilter, process};
use super::api::{
    AnthropicApi, CoachEffort, CoachError, CoachModel, Finish, MessagesRequest, MessagesResponse,
    StreamEvent,
};
use super::cache::{self, CacheKey, CoachCache};
use super::client::REQUEST_TIMEOUT;
use super::context::{CoachScreenContext, RouteData, Turn, history_messages, user_content};
use super::prompts;
use super::route::CoachRoute;
use super::tools::{self, Sources};
use crate::commands::accounts::new_york_date;
use crate::db;
use crate::error::AppError;

/// SAFETY.md C-3: times the model may look things up in one request.
pub const MAX_TOOL_ROUNDS: usize = 6;
/// Tool calls run in one round; the rest get an error result.
const MAX_CALLS_PER_ROUND: usize = 20;

const LAST_ROUND: &str =
    "You can't look up anything else for this request. Answer now with what you have.";

/// One model request that is about to be sent, or was.
pub struct Planned<'a> {
    pub route: CoachRoute,
    pub model: CoachModel,
    /// The full body, for `count_tokens` and the output limit.
    pub body: &'a Value,
    /// 0 for the first request, then one more for each round of tools.
    pub round: usize,
}

impl Planned<'_> {
    /// Characters of prompt (system, tools and messages), for a rough estimate.
    pub fn prompt_chars(&self) -> usize {
        ["system", "tools", "messages"]
            .iter()
            .map(|k| self.body[*k].to_string().chars().count())
            .sum()
    }
}

/// How a request that was sent ended.
pub enum Outcome<'a> {
    /// A response came back, usable or not: a refused or cut-off one costs money too. The
    /// `usage` in it is what is billed.
    Response(&'a MessagesResponse),
    /// No usage is known: it failed, or the user cancelled it.
    NoResponse {
        error: &'a CoachError,
        /// Characters of answer that had arrived.
        streamed_chars: usize,
    },
}

/// Called around **every** model request, those of the tool loop included.
#[async_trait]
pub trait RunHooks: Send + Sync {
    /// Consent, key and spend cap (C-10). An error ends the run and nothing is sent.
    async fn before_request(&self, request: &Planned<'_>) -> Result<(), AppError>;

    /// Records what a request cost, and returns it in dollars. Called exactly once for each
    /// request that passed [`RunHooks::before_request`]. An error ends the run.
    async fn settle(
        &self,
        request: &Planned<'_>,
        outcome: Outcome<'_>,
    ) -> Result<Decimal, AppError>;
}

/// Stops a run. The partial answer is dropped, and the request is still settled, which is
/// why a run should be stopped with this and not by dropping its future.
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

    async fn cancelled(&self) {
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

/// What the answer is.
pub enum Output {
    /// Text for the restricted renderer.
    Text,
    /// Structured output (C-4): the API holds the model to `schema`.
    Json {
        schema: Value,
        /// The text to show, taken from the JSON. It is processed like any answer. `None`
        /// when the JSON isn't usable.
        compose: fn(&Value) -> Option<String>,
    },
}

/// When and how to keep the answer.
pub struct CachePolicy {
    /// What was asked (an instrument id, a month, a term id). The money, account and plan
    /// version are added by [`run`].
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
    pub anthropic: &'a dyn AnthropicApi,
    pub hooks: &'a dyn RunHooks,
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

/// Runs one request. The caller has checked that the coach is on; a cached answer is
/// returned without calling the hooks, since nothing is sent.
pub async fn run(deps: &RunDeps<'_>, request: RunRequest) -> Result<Completed, AppError> {
    let now = deps.sources.now;
    let key = match &request.cache {
        Some(policy) => Some(cache_key(deps, &request, policy).await?),
        None => None,
    };
    if let (Some(key), Some(policy)) = (&key, &request.cache)
        && !policy.refresh
    {
        match deps.cache.get(&key.id(), now).await {
            Ok(Some(row)) => {
                let answer = CoachAnswer {
                    cached: true,
                    cost_usd: cost_text(Decimal::ZERO),
                    ..row.answer
                };
                return Ok(Completed { answer, json: None });
            }
            Ok(None) => {}
            Err(e) => tracing::warn!(kind = ?e.kind, "couldn't read the coach cache"),
        }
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

/// An answer about the user's money must never be served for other money, another account or
/// an older plan, so those are part of every dated key.
async fn cache_key(
    deps: &RunDeps<'_>,
    request: &RunRequest,
    policy: &CachePolicy,
) -> Result<CacheKey, AppError> {
    let mut input = json!({ "input": policy.input });
    if policy.as_of_date.is_some() {
        let scope = &deps.sources.scope;
        let plan = deps.sources.local.plan().await?;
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
        &src.scope,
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
        let body = api_request.body();
        let planned = Planned {
            route,
            model: request.model,
            body: &body,
            round,
        };
        deps.hooks.before_request(&planned).await?;
        let mut streamed_chars = 0;
        let result = send(
            deps,
            route.streams(),
            body.clone(),
            &book,
            &mut filter,
            &mut streamed_chars,
        )
        .await;
        let outcome = match &result {
            Ok(response) => Outcome::Response(response),
            Err(error) => Outcome::NoResponse {
                error,
                streamed_chars,
            },
        };
        cost += deps.hooks.settle(&planned, outcome).await?;
        let response = result?;

        // C-9: `finish` looks at `stop_reason` before any content.
        match response.finish(route.as_str())? {
            Finish::Answer { text } => {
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
                if let Some(rest) = filter.finish(&book) {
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

/// One model request. Streamed text goes out sentence by sentence through `filter`.
async fn send(
    deps: &RunDeps<'_>,
    streamed: bool,
    body: Value,
    book: &FactBook,
    filter: &mut StreamFilter,
    streamed_chars: &mut usize,
) -> Result<MessagesResponse, CoachError> {
    if !streamed {
        return tokio::select! {
            biased;
            () = deps.cancel.cancelled() => Err(CoachError::Cancelled),
            result = deps.anthropic.messages(body, REQUEST_TIMEOUT) => result,
        };
    }
    let (tx, mut rx) = mpsc::channel(64);
    let mut call = pin!(deps.anthropic.messages_stream(body, tx));
    let mut cancelled = pin!(deps.cancel.cancelled());
    let mut on_event = |event: StreamEvent| {
        // A tool's label is shown when it runs, once its name is known to be allowed.
        if let StreamEvent::TextDelta(delta) = event {
            *streamed_chars += delta.chars().count();
            if let Some(text) = filter.push(&delta, book) {
                (deps.progress)(RunEvent::TextDelta(text));
            }
        }
    };
    let mut open = true;
    loop {
        tokio::select! {
            biased;
            () = &mut cancelled => return Err(CoachError::Cancelled),
            event = rx.recv(), if open => match event {
                Some(event) => on_event(event),
                None => open = false,
            },
            result = &mut call => {
                while let Ok(event) = rx.try_recv() {
                    on_event(event);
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
        served_by: response.model.clone(),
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
