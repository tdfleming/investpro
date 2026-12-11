//! What the coach's answer commands do (IPC.md `commands/coach.rs`): check, fix whose money
//! the request is about, run the route, and hand the answer on only if it still belongs to
//! the same money, account and consent ([`super::chat`]).
//!
//! A request needs the coach to be on, also when its answer is already stored. It also needs
//! the account names and numbers that must never be sent: if they can't be read, nothing is
//! sent.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::answer::CoachAnswer;
use super::api::CoachError;
use super::cache::DbCache;
use super::chat::{Chats, Run, StreamStart, Ticket};
use super::context::{LocalReads, Scope};
use super::gate::{CoachGate, CoachStatus, MSG_COACH_OFF};
use super::proposals::{self, CoachProposal, ProposedOrder};
use super::route::CoachRoute;
use super::routes::ask::{AskRequest, AskStarted};
use super::routes::daily_brief::{self, DailyBrief};
use super::routes::monthly_review::{self, MSG_BEFORE_JOURNAL, Month};
use super::routes::pretrade::{self, PretradeReview};
use super::routes::{
    ask, company_summary, explain_term, invalid, nl_alert, nl_screener, plan_draft, reason_tag,
    rebalance, thesis_revisit,
};
use super::run::{self, Cancel, Completed, RunDeps, RunEvent, RunRequest};
use super::tools::Sources;
use crate::clearstreet::models::screener::Catalog;
use crate::clearstreet::models::{Instrument, PortfolioHistoryResponse};
use crate::clearstreet::read_only::ReadOnlyApi;
use crate::commands::accounts::new_york_date;
use crate::commands::guided::StoredPlan;
use crate::db::{self, CoachFeedback, Db};
use crate::error::AppError;
use crate::guided::journal::{TradeReason, TradeToTag};
use crate::guided::plan;
use crate::learn::BroadFundList;
use crate::mode::Money;
use crate::session::KnownAccounts;

/// A streamed request starts this long after its command has the request id, so that no
/// event reaches the UI before the id does.
pub const START_DELAY: Duration = Duration::from_millis(200);
const MAX_COMMENT_CHARS: usize = 1_000;
/// How long the rating of an `ask` answer is kept.
const ASK_FEEDBACK_DAYS: i64 = 30;

/// [`crate::session::Session::known_accounts`] in the app.
pub type AccountsFn = Arc<dyn Fn() -> Result<KnownAccounts, AppError> + Send + Sync>;
type CoreFunds = Pin<Box<dyn Future<Output = Result<BroadFundList, AppError>> + Send>>;
pub type CoreFundsFn = Arc<dyn Fn() -> CoreFunds + Send + Sync>;
pub type Clock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rating {
    Up,
    Down,
}

impl Rating {
    fn as_str(self) -> &'static str {
        match self {
            Self::Up => "up",
            Self::Down => "down",
        }
    }
}

pub struct CoachService {
    pub gate: Arc<CoachGate>,
    pub chats: Arc<Chats>,
    pub api: Arc<dyn ReadOnlyApi>,
    pub db: Arc<Db>,
    pub accounts: AccountsFn,
    pub core_funds: CoreFundsFn,
    pub clock: Clock,
    /// [`START_DELAY`] in the app.
    pub start_delay: Duration,
}

impl CoachService {
    /// Fixes whose money the next request is about and what it must never send.
    async fn scope(&self) -> Result<(Ticket, Scope), AppError> {
        let ticket = self.chats.ticket()?;
        let known = (self.accounts)()?;
        let account_id = ticket.basis.account_id;
        if !known.accounts.iter().any(|a| a.id == account_id) {
            return Err(AppError::not_connected());
        }
        let db = self.db.clone();
        let older = tokio::task::spawn_blocking(move || db::known_account_ids(&db))
            .await
            .map_err(AppError::from)??;
        let scope = Scope {
            money: ticket.basis.money,
            account_id: Some(account_id),
            never_send: never_send(&known, &older),
        };
        Ok((ticket, scope))
    }

    /// Runs `request` until it is done or `cancel` is called, whatever it is waiting for.
    async fn answer(
        &self,
        scope: Scope,
        request: RunRequest,
        cancel: &Cancel,
        progress: &(dyn Fn(RunEvent) + Send + Sync),
    ) -> Result<Completed, AppError> {
        let work = async {
            let sources = Sources {
                api: self.api.as_ref(),
                local: LocalReads::new(self.db.clone()),
                scope,
                core_funds: (self.core_funds)().await?,
                now: (self.clock)(),
            };
            let deps = RunDeps {
                sender: &self.gate,
                cache: &DbCache(self.db.clone()),
                sources: &sources,
                cancel,
                progress,
            };
            run::run(&deps, request).await
        };
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err(CoachError::Cancelled.into()),
            answer = work => answer,
        }
    }

    async fn once(&self, request: RunRequest) -> Result<CoachAnswer, AppError> {
        let (ticket, scope) = self.scope().await?;
        Ok(self.once_for(ticket, scope, request).await?.answer)
    }

    async fn once_for(
        &self,
        ticket: Ticket,
        scope: Scope,
        request: RunRequest,
    ) -> Result<Completed, AppError> {
        let run = self.chats.start_once(ticket)?;
        let (answer, json) = match self.answer(scope, request, run.cancel(), &|_| {}).await {
            Ok(Completed { answer, json }) => (Ok(answer), json),
            Err(e) => (Err(e), None),
        };
        let answer = run.finish(answer)?;
        Ok(Completed { answer, json })
    }

    /// Runs a request whose answer goes out as events, after [`Self::start_delay`].
    fn spawn(self: &Arc<Self>, run: Run, scope: Scope, request: RunRequest) {
        self.spawn_with(run, scope, async move { request });
    }

    /// [`Self::spawn`] for a request that still has reads to do: `prepare` runs in the task,
    /// so the command doesn't wait for it, and a cancel stops it too.
    fn spawn_with(
        self: &Arc<Self>,
        run: Run,
        scope: Scope,
        prepare: impl Future<Output = RunRequest> + Send + 'static,
    ) {
        let this = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(this.start_delay).await;
            let request = tokio::select! {
                biased;
                () = run.cancel().cancelled() => {
                    let _ = run.finish(Err(CoachError::Cancelled.into()));
                    return;
                }
                request = prepare => request,
            };
            let progress = |event| run.progress(event);
            let done = this.answer(scope, request, run.cancel(), &progress).await;
            let _ = run.finish(done.map(|d| d.answer));
        });
    }

    /// [`Self::once`] for a structured answer that becomes a proposal: what to store the
    /// proposal under, the text to show (figures written out) and the model's JSON, which is
    /// untrusted.
    async fn once_json(&self, request: RunRequest) -> Result<(Ticket, String, Value), AppError> {
        let (ticket, scope) = self.scope().await?;
        let Completed { answer, json } = self.once_for(ticket, scope, request).await?;
        let json = json.ok_or_else(proposals::unsupported)?;
        Ok((ticket, answer.plain_text(), json))
    }

    /// Hands a proposal out only if it still belongs to the same money, account and consent.
    fn propose(
        &self,
        ticket: Ticket,
        proposal: CoachProposal,
        orders: Option<Vec<ProposedOrder>>,
    ) -> Result<CoachProposal, AppError> {
        let now = (self.clock)();
        self.chats.store_proposal(ticket, &proposal, orders, now)?;
        Ok(proposal)
    }

    async fn read<T: DeserializeOwned>(&self, path: &str) -> Result<Option<T>, AppError> {
        match self.api.get_json(path, &[]).await?.data {
            Some(data) if !data.is_null() => Ok(Some(serde_json::from_value(data)?)),
            _ => Ok(None),
        }
    }

    /// The instrument an id stands for. `id` is a UUID. An id ClearStreet doesn't know is the
    /// model's mistake.
    async fn instrument(&self, id: &str) -> Result<Instrument, AppError> {
        match self
            .read::<Instrument>(&format!("/v1/instruments/{id}"))
            .await
        {
            Ok(Some(found)) if found.id == id => Ok(found),
            Ok(_) => Err(proposals::unsupported()),
            Err(e) if matches!(e.http_status, Some(400 | 404)) => Err(proposals::unsupported()),
            Err(e) => Err(e),
        }
    }

    /// `coach_ask`. Everything that can be checked without the API is an error of the
    /// command; after that the request id stands for exactly one final event.
    pub async fn ask(self: &Arc<Self>, req: AskRequest) -> Result<AskStarted, AppError> {
        self.gate.ensure_on().await?;
        ask::check(&req.text)?;
        let (ticket, scope) = self.scope().await?;
        let conversation_id = req.conversation_id.as_deref();
        let (run, history) = self
            .chats
            .start_ask(ticket, conversation_id, req.text.clone())?;
        let started = AskStarted {
            request_id: run.request_id().to_owned(),
            conversation_id: run.conversation_id().unwrap_or_default().to_owned(),
        };
        let settings = self.gate.route_settings(CoachRoute::Ask);
        let request = ask::request(settings, req.text, req.context, history);
        self.spawn(run, scope, request);
        Ok(started)
    }

    /// `coach_cancel`.
    pub fn cancel(&self, request_id: &str) {
        self.chats.cancel(request_id);
    }

    /// `coach_explain_term`.
    pub async fn explain_term(&self, term_id: &str) -> Result<CoachAnswer, AppError> {
        self.gate.ensure_on().await?;
        let settings = self.gate.route_settings(CoachRoute::ExplainTerm);
        self.once(explain_term::request(settings, term_id)?).await
    }

    /// `coach_company_summary`.
    pub async fn company_summary(
        &self,
        instrument_id: &str,
        refresh: bool,
    ) -> Result<CoachAnswer, AppError> {
        self.gate.ensure_on().await?;
        let settings = self.gate.route_settings(CoachRoute::CompanySummary);
        let today = new_york_date((self.clock)());
        let request = company_summary::request(settings, instrument_id, refresh, today)?;
        self.once(request).await
    }

    /// `coach_pretrade_review`, for a plan that belongs to the current mode, money and account.
    /// The facts are the plan's own, whatever the coach does (C-6).
    pub async fn pretrade_review(&self, plan: &StoredPlan) -> PretradeReview {
        let (answer, coach_error) = match self.review(plan).await {
            Ok(answer) => (Some(answer), None),
            Err(e) if e.message == MSG_COACH_OFF => (None, None),
            Err(e) => (None, Some(e)),
        };
        PretradeReview {
            facts: plan.plan.facts.clone(),
            answer,
            coach_error,
        }
    }

    async fn review(&self, plan: &StoredPlan) -> Result<CoachAnswer, AppError> {
        self.gate.ensure_on().await?;
        let (ticket, scope) = self.scope().await?;
        // It may have changed since the caller looked.
        if !plan.is_for(scope.money, scope.account_id) {
            return Err(CoachError::Cancelled.into());
        }
        let answer = plan.review.get_or_ask(async {
            let settings = self.gate.route_settings(CoachRoute::PretradeReview);
            let today = new_york_date((self.clock)());
            let request = pretrade::request(settings, plan, &scope, today);
            Ok(self.once_for(ticket, scope, request).await?.answer)
        });
        let answer = answer.await?;
        // A kept answer, and one another call asked for.
        self.chats.check(&ticket)?;
        Ok(answer)
    }

    /// `coach_daily_brief`: today's stored brief, else the id of the request that makes one.
    /// While one is running its id is returned, and no other is started.
    pub async fn daily_brief(self: &Arc<Self>, refresh: bool) -> Result<DailyBrief, AppError> {
        self.gate.ensure_on().await?;
        let (ticket, scope) = self.scope().await?;
        let now = (self.clock)();
        let settings = self.gate.route_settings(CoachRoute::DailyBrief);
        let request = daily_brief::request(settings, refresh, new_york_date(now));
        let cache = DbCache(self.db.clone());
        let local = LocalReads::new(self.db.clone());
        if let Some(answer) = run::stored(&cache, &local, &scope, now, &request).await? {
            self.chats.check(&ticket)?;
            return Ok(DailyBrief::Cached(Box::new(answer)));
        }
        Ok(DailyBrief::RequestId(
            match self
                .chats
                .start_stream(ticket, CoachRoute::DailyBrief, "")?
            {
                StreamStart::Running(id) => id,
                StreamStart::New(run) => {
                    let id = run.request_id().to_owned();
                    self.spawn(run, scope, request);
                    id
                }
            },
        ))
    }

    /// `coach_monthly_review`: the month's stored review, else the id of the request that
    /// makes one. Like the brief, a second call for the same month while one runs gets its id.
    pub async fn monthly_review(
        self: &Arc<Self>,
        month: &str,
        refresh: bool,
    ) -> Result<DailyBrief, AppError> {
        self.gate.ensure_on().await?;
        let now = (self.clock)();
        let today = new_york_date(now);
        let month = Month::parse(month, today)?;
        let (ticket, scope) = self.scope().await?;
        let local = LocalReads::new(self.db.clone());
        let (from, to) = month.bounds();
        // Newest first: anything at all up to the month's end means the journal had begun.
        let mut rows = local.journal(&scope, None, None, Some(to)).await?;
        if rows.is_empty() {
            return Err(invalid("month", MSG_BEFORE_JOURNAL));
        }
        rows.retain(|r| r.created_at >= from);
        let mut closes = BTreeMap::new();
        for id in monthly_review::traded_instruments(&rows) {
            let days = month.close_days(today);
            match local.closes(id.clone(), days, now).await {
                Ok(found) => {
                    closes.insert(id, found);
                }
                // The day's move of those trades is then unknown.
                Err(e) => tracing::warn!(kind = ?e.kind, "no recorded closes for a review"),
            }
        }
        let settings = self.gate.route_settings(CoachRoute::MonthlyReview);
        let request =
            monthly_review::request(settings, month, refresh, &scope, &rows, &closes, now);
        let cache = DbCache(self.db.clone());
        if let Some(answer) = run::stored(&cache, &local, &scope, now, &request).await? {
            self.chats.check(&ticket)?;
            return Ok(DailyBrief::Cached(Box::new(answer)));
        }
        let run = match self
            .chats
            .start_stream(ticket, CoachRoute::MonthlyReview, &month.key())?
        {
            StreamStart::Running(id) => return Ok(DailyBrief::RequestId(id)),
            StreamStart::New(run) => run,
        };
        let id = run.request_id().to_owned();
        let api = self.api.clone();
        let for_history = scope.clone();
        self.spawn_with(run, scope, async move {
            let mut request = request;
            if let Some(history) = month_history(api.as_ref(), &for_history, month).await {
                monthly_review::add_history(&mut request.data, &for_history, month, history);
            }
            request
        });
        Ok(DailyBrief::RequestId(id))
    }

    /// `coach_thesis_revisit`: needs a buy of the instrument in the journal of this money.
    pub async fn thesis_revisit(&self, instrument_id: &str) -> Result<CoachAnswer, AppError> {
        self.gate.ensure_on().await?;
        let instrument_id = thesis_revisit::instrument_id(instrument_id)?;
        let (ticket, scope) = self.scope().await?;
        let local = LocalReads::new(self.db.clone());
        let rows = local
            .journal(&scope, Some(instrument_id.clone()), None, None)
            .await?;
        let buys = thesis_revisit::buys(rows);
        if buys.is_empty() {
            return Err(AppError::blocked(thesis_revisit::MSG_NO_REASON));
        }
        let settings = self.gate.route_settings(CoachRoute::ThesisRevisit);
        let now = (self.clock)();
        let request = thesis_revisit::request(settings, instrument_id, &scope, &buys, now);
        Ok(self.once_for(ticket, scope, request).await?.answer)
    }

    /// `trade_reason_tag`: `None` when none of the reasons fits. An error when the coach is off,
    /// failed, or the money or account is no longer the trade's.
    pub async fn reason_tag(&self, trade: &TradeToTag) -> Result<Option<TradeReason>, AppError> {
        self.gate.ensure_on().await?;
        let (ticket, scope) = self.scope().await?;
        let same_account = trade.account_id.is_none() || trade.account_id == scope.account_id;
        if trade.money != scope.money || !same_account {
            return Err(CoachError::Cancelled.into());
        }
        let settings = self.gate.route_settings(CoachRoute::TradeReasonTag);
        let request = reason_tag::request(settings, trade, &scope);
        let done = self.once_for(ticket, scope, request).await?;
        Ok(done.json.and_then(|j| reason_tag::tag(trade.side, &j)))
    }

    /// `coach_nl_screener`. Nothing is searched.
    pub async fn nl_screener(&self, text: String) -> Result<CoachProposal, AppError> {
        self.gate.ensure_on().await?;
        let settings = self.gate.route_settings(CoachRoute::NlScreener);
        let (ticket, _, json) = self
            .once_json(nl_screener::request(settings, text)?)
            .await?;
        let mut catalog: Catalog = self
            .read("/v1/screener/catalog")
            .await?
            .ok_or_else(|| AppError::api("ClearStreet didn't return the screener catalog."))?;
        catalog.normalise();
        self.propose(ticket, nl_screener::proposal(&catalog, &json)?, None)
    }

    /// `coach_nl_alert`. Nothing is saved.
    pub async fn nl_alert(&self, text: String) -> Result<CoachProposal, AppError> {
        self.gate.ensure_on().await?;
        let settings = self.gate.route_settings(CoachRoute::NlAlert);
        let request = nl_alert::request(settings, text.clone())?;
        let (ticket, explanation, json) = self.once_json(request).await?;
        let form = nl_alert::form(&json)?;
        let instrument = self.instrument(&form.instrument_id()?).await?;
        let proposal = nl_alert::proposal(form, &instrument, &text, explanation)?;
        self.propose(ticket, proposal, None)
    }

    /// `coach_rebalance`. The orders have no price yet and have met no Guided rule:
    /// `coach_proposal_to_drafts` does that with fresh data.
    pub async fn rebalance(&self) -> Result<CoachProposal, AppError> {
        self.gate.ensure_on().await?;
        if LocalReads::new(self.db.clone()).plan().await?.is_none() {
            return Err(AppError::blocked(rebalance::MSG_NO_PLAN));
        }
        let settings = self.gate.route_settings(CoachRoute::Rebalance);
        let (ticket, explanation, json) = self.once_json(rebalance::request(settings)).await?;
        let mut orders = Vec::new();
        for order in proposals::rebalance_orders(&json)? {
            let instrument = self.instrument(&order.instrument_id).await?;
            orders.push(ProposedOrder::new(order, &instrument));
        }
        let proposal = CoachProposal::Rebalance {
            proposal_id: proposals::new_id(),
            lines: orders.iter().map(ProposedOrder::line).collect(),
            explanation,
        };
        self.propose(ticket, proposal, Some(orders))
    }

    /// `coach_plan_draft`: the coach's plan, or the rules-based one when the coach is off or
    /// gives nothing usable. `blocked` without a saved profile. Nothing is saved.
    pub async fn plan_draft(&self) -> Result<CoachProposal, AppError> {
        let db = self.db.clone();
        let (template, accepted) = tokio::task::spawn_blocking(move || {
            Ok::<_, AppError>((plan::template(&db)?, plan::accepted_plan(&db)?))
        })
        .await
        .map_err(AppError::from)??;
        let of = |plan, coach_error| CoachProposal::PlanChange {
            proposal_id: proposals::new_id(),
            changes: plan_draft::changes(accepted.as_ref(), &plan),
            plan,
            coach_error,
        };
        if let Err(e) = self.gate.ensure_on().await {
            // Off is no failure: the template is the plan without the coach.
            let off = e.message == MSG_COACH_OFF;
            return Ok(of(template, (!off).then_some(e)));
        }
        let drafted = async {
            let settings = self.gate.route_settings(CoachRoute::PlanDraft);
            let (ticket, summary, json) = self.once_json(plan_draft::request(settings)).await?;
            self.propose(ticket, of(plan_draft::plan(&json, &summary)?, None), None)
        };
        match drafted.await {
            Ok(proposal) => Ok(proposal),
            Err(e) => {
                tracing::info!(kind = ?e.kind, "no plan from the coach; using the template");
                Ok(of(template, Some(e)))
            }
        }
    }

    /// `coach_feedback`: only ever written to the local database, so it also works while the
    /// coach is off. A stored answer gets the rating in its own row. An `ask` answer isn't
    /// stored, so its rating gets a row with the answer's id and nothing of what was said.
    pub async fn feedback(
        &self,
        answer_id: String,
        rating: Rating,
        comment: Option<String>,
    ) -> Result<(), AppError> {
        let comment = comment
            .map(|c| c.trim().to_owned())
            .filter(|c| !c.is_empty());
        if comment
            .as_ref()
            .is_some_and(|c| c.chars().count() > MAX_COMMENT_CHARS)
        {
            return Err(invalid("comment", "Use 1,000 characters or fewer."));
        }
        let ask_model = self.chats.rateable(&answer_id);
        let now = (self.clock)();
        let db = self.db.clone();
        let found = tokio::task::spawn_blocking(move || {
            let feedback = CoachFeedback {
                answer_id: &answer_id,
                rating: rating.as_str(),
                comment: comment.as_deref(),
            };
            if db::rate_coach_answer(&db, &feedback)? {
                return Ok(true);
            }
            let Some(model) = ask_model else {
                return Ok(false);
            };
            let keep = chrono::Duration::days(ASK_FEEDBACK_DAYS);
            db::put_ask_feedback(&db, &feedback, model, new_york_date(now), now, keep)?;
            Ok::<_, AppError>(true)
        })
        .await
        .map_err(AppError::from)??;
        if found {
            Ok(())
        } else {
            Err(invalid("answerId", "That answer isn't here any more."))
        }
    }

    /// `coach_opt_out`: also drops the conversations, even if saving the choice fails.
    pub async fn opt_out(&self) -> Result<CoachStatus, AppError> {
        let result = self.gate.opt_out().await;
        self.chats.clear();
        result
    }
}

/// The real account's days in `month`; `None` for practice money or when ClearStreet has none
/// (the review then says it couldn't tell).
async fn month_history(
    api: &dyn ReadOnlyApi,
    scope: &Scope,
    month: Month,
) -> Option<PortfolioHistoryResponse> {
    let account = match (scope.money, scope.account_id) {
        (Money::Real, Some(id)) => id,
        _ => return None,
    };
    let path = format!("/v1/accounts/{account}/portfolio-history");
    let query = [
        ("start_date", month.first.to_string()),
        ("end_date", month.last().to_string()),
    ];
    match api.get_json(&path, &query).await {
        Ok(env) => env.data.and_then(|d| serde_json::from_value(d).ok()),
        Err(e) => {
            tracing::warn!(kind = ?e.kind, request_id = ?e.request_id, "no portfolio history");
            None
        }
    }
}

/// Every account number and holder name the app knows: those of the connected key, and the
/// accounts older local rows belong to. Longest first, so that a full name goes before a
/// short name inside it.
fn never_send(known: &KnownAccounts, older: &[i64]) -> Vec<String> {
    let mut out: Vec<String> = known
        .accounts
        .iter()
        .flat_map(|a| {
            [
                a.full_name.trim().to_owned(),
                a.short_name.trim().to_owned(),
                a.id.to_string(),
                a.account_holder_entity_id.to_string(),
            ]
        })
        .chain(older.iter().chain(&known.saved).map(i64::to_string))
        .filter(|s| !s.is_empty())
        .collect();
    out.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    out.dedup();
    out
}

#[cfg(test)]
#[path = "service_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "review_tests.rs"]
mod review_tests;

#[cfg(test)]
#[path = "learn_review_tests.rs"]
mod learn_review_tests;
