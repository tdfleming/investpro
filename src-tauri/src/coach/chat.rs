//! The coach's conversations and running requests, in memory only (OQ-10).
//!
//! [`Chats`] is the one place that decides whether an answer may still be used. Every
//! request starts with a [`Ticket`]: whose money it is about, and how often everything had
//! been cleared by then. Its events, its final answer and the turn it adds to a conversation
//! all pass [`Run`], which compares the ticket with the present under the same lock that
//! [`Chats::clear`] takes. So once a clear has returned, no late answer can be shown or
//! written back, and between a switch and its clear the comparison already fails.
//!
//! Every answer that was started for the UI ends in exactly one final event, also when its
//! task panics ([`Run`]'s `Drop`).

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

use super::answer::CoachAnswer;
use super::api::{CoachError, CoachModel, MSG_REFUSED, MSG_UNAVAILABLE};
use super::context::{MAX_TURNS, Turn};
use super::gate::CoachGate;
use super::proposals::{CoachProposal, ProposalStore, ProposedOrder, expired};
use super::route::CoachRoute;
use super::run::{Cancel, RunEvent};
use crate::error::{AppError, ErrorKind};
use crate::guided::journal::TradeSeed;
use crate::mode::{ModeService, Money};
use crate::orders::OrderDraft;
use crate::session::{Session, SessionState};

/// Conversations kept; the one used longest ago goes first.
pub const MAX_CONVERSATIONS: usize = 10;
/// Answers of `ask` that can still be rated.
const MAX_RATEABLE: usize = 100;
pub const MSG_STILL_ANSWERING: &str = "The coach is still answering. Wait, or press Stop.";

/// Whose money a request is about, and under which consent. Any difference between two of
/// these means an answer for one must not be used for the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Basis {
    pub money: Money,
    /// Changes with every mode or money change, also there and back.
    pub mode_epoch: u64,
    /// The selected ClearStreet account.
    pub account_id: i64,
    /// Changes with every opt-out and key removal.
    pub revoked: u64,
}

/// The basis right now; `None` while ClearStreet isn't connected. Called with the [`Chats`]
/// lock held, so it must not call back into it.
pub type BasisFn = Arc<dyn Fn() -> Option<Basis> + Send + Sync>;

/// The app's [`BasisFn`].
pub fn basis_of(session: Arc<Session>, mode: Arc<ModeService>, gate: Arc<CoachGate>) -> BasisFn {
    Arc::new(move || {
        let account_id = session.selected_account_id()?;
        let (money, mode_epoch) = mode.money_and_epoch();
        Some(Basis {
            money,
            mode_epoch,
            account_id,
            revoked: gate.revocations(),
        })
    })
}

/// What a request was started for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ticket {
    pub basis: Basis,
    clears: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResponseStatus {
    Streaming,
    Tool,
    Done,
    Refused,
    Error,
    Cancelled,
}

/// IPC.md `coach-response`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoachResponseEvent {
    pub request_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
    pub route: CoachRoute,
    pub status: ResponseStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_delta: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answer: Option<CoachAnswer>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<AppError>,
}

/// Emits `coach-response`. Called with the [`Chats`] lock held, so events keep their order;
/// it must not call back into it.
pub type ResponseEmitter = Arc<dyn Fn(&CoachResponseEvent) + Send + Sync>;

struct Conversation {
    id: String,
    basis: Basis,
    turns: VecDeque<Turn>,
}

struct Running {
    cancel: Cancel,
    conversation_id: Option<String>,
    /// Started by [`Chats::start_stream`], with what it is about.
    stream: Option<(CoachRoute, Ticket, String)>,
}

/// [`Chats::start_stream`].
pub enum StreamStart {
    New(Run),
    /// The same route already runs for the same money, account and input: its request id.
    Running(String),
}

#[derive(Default)]
struct State {
    /// Least recently used first.
    conversations: VecDeque<Conversation>,
    running: HashMap<String, Running>,
    rateable: VecDeque<(String, CoachModel)>,
    proposals: ProposalStore,
    clears: u64,
    /// The account last seen by [`Chats::observe_session`].
    session_account: Option<i64>,
}

impl State {
    fn clear(&mut self) {
        self.clears = self.clears.wrapping_add(1);
        self.conversations.clear();
        self.rateable.clear();
        self.proposals.clear();
        // Each stays listed until its task has sent the `cancelled` event.
        for running in self.running.values() {
            running.cancel.cancel();
        }
    }
}

pub struct Chats {
    state: Mutex<State>,
    emit: ResponseEmitter,
    basis: OnceLock<BasisFn>,
}

impl Chats {
    pub fn new(emit: ResponseEmitter) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::default(),
            emit,
            basis: OnceLock::new(),
        })
    }

    /// Set once at startup: the session and the mode are built after this. Without it
    /// nothing can be asked.
    pub fn set_basis(&self, basis: BasisFn) {
        if self.basis.set(basis).is_err() {
            tracing::warn!("the coach's basis is already set; ignored");
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn basis(&self) -> Option<Basis> {
        self.basis.get().and_then(|f| f())
    }

    /// Takes the money, account and consent of a new request. `not_connected` without an
    /// account: the names that must never be sent aren't known then either.
    pub fn ticket(&self) -> Result<Ticket, AppError> {
        let state = self.lock();
        Ok(Ticket {
            basis: self.basis().ok_or_else(AppError::not_connected)?,
            clears: state.clears,
        })
    }

    fn is_current(&self, state: &State, ticket: &Ticket) -> bool {
        state.clears == ticket.clears && self.basis() == Some(ticket.basis)
    }

    /// Whether what `ticket` was taken for is still so. For an answer that needed no request.
    pub fn check(&self, ticket: &Ticket) -> Result<(), AppError> {
        if self.is_current(&self.lock(), ticket) {
            Ok(())
        } else {
            Err(CoachError::Cancelled.into())
        }
    }

    /// Drops every conversation and proposal, and stops every running request.
    pub fn clear(&self) {
        self.lock().clear();
    }

    /// Called on every session state change: another account, or any state other than
    /// connected, clears everything.
    pub fn observe_session(&self, session: &SessionState) {
        let account = match session {
            SessionState::Connected {
                selected_account_id,
                ..
            } => Some(*selected_account_id),
            _ => None,
        };
        let mut state = self.lock();
        if account.is_none() || account != state.session_account {
            state.session_account = account;
            state.clear();
        }
    }

    /// `coach_cancel`: an id that isn't running (any more) is ignored.
    pub fn cancel(&self, request_id: &str) {
        if let Some(running) = self.lock().running.get(request_id) {
            running.cancel.cancel();
        }
    }

    /// Starts a question and returns it with the earlier turns. A `conversation_id` that
    /// isn't one of this ticket's conversations starts a new one, under a new id.
    /// `cancelled_by_user` when the ticket is out of date, `blocked` while the conversation's
    /// last question is still being answered.
    pub fn start_ask(
        self: &Arc<Self>,
        ticket: Ticket,
        conversation_id: Option<&str>,
        question: String,
    ) -> Result<(Run, Vec<Turn>), AppError> {
        let mut state = self.lock();
        if !self.is_current(&state, &ticket) {
            return Err(CoachError::Cancelled.into());
        }
        state.conversations.retain(|c| c.basis == ticket.basis);
        let busy = conversation_id.is_some_and(|id| {
            let mut running = state.running.values();
            running.any(|r| r.conversation_id.as_deref() == Some(id) && !r.cancel.is_cancelled())
        });
        if busy {
            return Err(AppError::blocked(MSG_STILL_ANSWERING));
        }
        let known = conversation_id
            .and_then(|id| state.conversations.iter().position(|c| c.id == id))
            .and_then(|i| state.conversations.remove(i));
        let conversation = known.unwrap_or_else(|| Conversation {
            id: Uuid::now_v7().to_string(),
            basis: ticket.basis,
            turns: VecDeque::new(),
        });
        let id = conversation.id.clone();
        let history = conversation.turns.iter().cloned().collect();
        state.conversations.push_back(conversation);
        while state.conversations.len() > MAX_CONVERSATIONS {
            state.conversations.pop_front();
        }
        let mut run = self.add_run(&mut state, ticket, Some((id, question)), None);
        run.events = Some(CoachRoute::Ask);
        Ok((run, history))
    }

    /// Starts a request without a conversation whose answer goes out as events. While one for
    /// this route and `input` (the month of a review; `""` for the brief) is running, no
    /// second one starts.
    pub fn start_stream(
        self: &Arc<Self>,
        ticket: Ticket,
        route: CoachRoute,
        input: &str,
    ) -> Result<StreamStart, AppError> {
        let mut state = self.lock();
        if !self.is_current(&state, &ticket) {
            return Err(CoachError::Cancelled.into());
        }
        let stream = Some((route, ticket, input.to_owned()));
        let mut running = state.running.iter();
        if let Some((id, _)) = running.find(|(_, r)| r.stream == stream && !r.cancel.is_cancelled())
        {
            return Ok(StreamStart::Running(id.clone()));
        }
        let mut run = self.add_run(&mut state, ticket, None, stream);
        run.events = Some(route);
        Ok(StreamStart::New(run))
    }

    /// Starts a request whose answer the command returns itself: no events.
    pub fn start_once(self: &Arc<Self>, ticket: Ticket) -> Result<Run, AppError> {
        let mut state = self.lock();
        if !self.is_current(&state, &ticket) {
            return Err(CoachError::Cancelled.into());
        }
        Ok(self.add_run(&mut state, ticket, None, None))
    }

    fn add_run(
        self: &Arc<Self>,
        state: &mut State,
        ticket: Ticket,
        ask: Option<(String, String)>,
        stream: Option<(CoachRoute, Ticket, String)>,
    ) -> Run {
        let request_id = Uuid::now_v7().to_string();
        let cancel = Cancel::new();
        let running = Running {
            cancel: cancel.clone(),
            conversation_id: ask.as_ref().map(|(id, _)| id.clone()),
            stream,
        };
        state.running.insert(request_id.clone(), running);
        Run {
            chats: self.clone(),
            request_id,
            ticket,
            cancel,
            events: None,
            ask,
            finished: false,
        }
    }

    /// The model of an `ask` answer of this session that can still be rated.
    pub fn rateable(&self, answer_id: &str) -> Option<CoachModel> {
        let state = self.lock();
        let found = state.rateable.iter().find(|(id, _)| id == answer_id);
        found.map(|(_, model)| *model)
    }

    /// Keeps `proposal` for its 30 minutes, with the orders it makes, if it makes any.
    /// `cancelled_by_user` when the ticket is out of date, like an answer that came too late.
    pub fn store_proposal(
        &self,
        ticket: Ticket,
        proposal: &CoachProposal,
        orders: Option<Vec<ProposedOrder>>,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let mut state = self.lock();
        if !self.is_current(&state, &ticket) {
            return Err(CoachError::Cancelled.into());
        }
        let id = proposal.id().to_owned();
        state.proposals.insert(ticket, id, orders, now);
        Ok(())
    }

    /// Runs `f` on the proposals after checking that `id` is still about the present money,
    /// account and consent.
    fn with_proposal<T>(
        &self,
        id: &str,
        now: DateTime<Utc>,
        f: impl FnOnce(&mut ProposalStore, Basis) -> Result<T, AppError>,
    ) -> Result<T, AppError> {
        let mut state = self.lock();
        let ticket = state.proposals.ticket(id, now)?;
        if !self.is_current(&state, &ticket) {
            return Err(expired());
        }
        f(&mut state.proposals, ticket.basis)
    }

    /// Whose money a rebalance is about, and its orders.
    pub fn proposed_orders(
        &self,
        id: &str,
        now: DateTime<Utc>,
    ) -> Result<(Basis, Vec<ProposedOrder>), AppError> {
        self.with_proposal(id, now, |p, basis| Ok((basis, p.orders(id, now)?)))
    }

    /// Remembers the drafts made from a rebalance, so that a preview can be held to them.
    pub fn set_proposal_drafts(
        &self,
        id: &str,
        seeds: Vec<TradeSeed>,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        self.with_proposal(id, now, |p, _| p.set_seeds(id, seeds, now))
    }

    /// The journal part of a preview that names a proposal (`guidedPlanId`).
    pub fn proposal_seeds(
        &self,
        id: &str,
        money: Money,
        account_id: Option<i64>,
        drafts: &[OrderDraft],
        now: DateTime<Utc>,
    ) -> Result<Vec<TradeSeed>, AppError> {
        self.with_proposal(id, now, |p, _| {
            p.seeds_for(id, money, account_id, drafts, now)
        })
    }

    /// Conversations and running requests.
    #[cfg(test)]
    pub fn counts(&self) -> (usize, usize) {
        let state = self.lock();
        (state.conversations.len(), state.running.len())
    }
}

/// One running request. [`Run::finish`] ends it.
pub struct Run {
    chats: Arc<Chats>,
    request_id: String,
    ticket: Ticket,
    cancel: Cancel,
    /// The route in its events; `None` for a request whose command returns the answer.
    events: Option<CoachRoute>,
    /// Conversation id and question of an `ask`.
    ask: Option<(String, String)>,
    finished: bool,
}

impl Run {
    pub fn request_id(&self) -> &str {
        &self.request_id
    }

    pub fn conversation_id(&self) -> Option<&str> {
        self.ask.as_ref().map(|(id, _)| id.as_str())
    }

    pub fn cancel(&self) -> &Cancel {
        &self.cancel
    }

    fn event(&self, route: CoachRoute, status: ResponseStatus) -> CoachResponseEvent {
        CoachResponseEvent {
            request_id: self.request_id.clone(),
            conversation_id: self.conversation_id().map(str::to_owned),
            route,
            status,
            text_delta: None,
            tool_label: None,
            answer: None,
            error: None,
        }
    }

    fn is_live(&self, state: &State) -> bool {
        !self.cancel.is_cancelled() && self.chats.is_current(state, &self.ticket)
    }

    /// Nothing goes out once the request is stopped or out of date.
    pub fn progress(&self, progress: RunEvent) {
        let Some(route) = self.events else {
            return;
        };
        let event = match progress {
            RunEvent::TextDelta(text) => CoachResponseEvent {
                text_delta: Some(text),
                ..self.event(route, ResponseStatus::Streaming)
            },
            RunEvent::Tool { label } => CoachResponseEvent {
                tool_label: Some(label.to_owned()),
                ..self.event(route, ResponseStatus::Tool)
            },
        };
        let state = self.chats.lock();
        if self.is_live(&state) {
            (self.chats.emit)(&event);
        }
    }

    /// Ends the request. Whatever `result` is, a request that was stopped or is out of date
    /// ends as cancelled and leaves nothing behind. This emits the final event of a request
    /// that has events and, after a good `ask` answer, adds the turn to the conversation.
    pub fn finish(
        mut self,
        result: Result<CoachAnswer, AppError>,
    ) -> Result<CoachAnswer, AppError> {
        self.close(result)
    }

    fn close(&mut self, result: Result<CoachAnswer, AppError>) -> Result<CoachAnswer, AppError> {
        self.finished = true;
        let chats = self.chats.clone();
        let mut state = chats.lock();
        state.running.remove(&self.request_id);
        let result = if self.is_live(&state) {
            result
        } else {
            Err(CoachError::Cancelled.into())
        };
        let Some(route) = self.events else {
            return result;
        };
        if let (Ok(answer), Some((conversation_id, question))) = (&result, &self.ask) {
            let mut conversations = state.conversations.iter_mut();
            // Gone if newer conversations pushed it out.
            if let Some(c) = conversations.find(|c| c.id == *conversation_id) {
                c.turns.push_back(Turn {
                    question: question.clone(),
                    answer: answer.plain_text(),
                });
                while c.turns.len() > MAX_TURNS {
                    c.turns.pop_front();
                }
            }
            let rated = (answer.answer_id.clone(), answer.model);
            state.rateable.push_back(rated);
            while state.rateable.len() > MAX_RATEABLE {
                state.rateable.pop_front();
            }
        }
        let event = match &result {
            Ok(answer) => CoachResponseEvent {
                answer: Some(answer.clone()),
                ..self.event(route, ResponseStatus::Done)
            },
            Err(e) if e.kind == ErrorKind::CancelledByUser => {
                self.event(route, ResponseStatus::Cancelled)
            }
            Err(e) => {
                // `AppError` has no kind of its own for a refusal (IPC.md § Errors); this
                // text is ours and used for nothing else.
                let status = if e.message == MSG_REFUSED {
                    ResponseStatus::Refused
                } else {
                    ResponseStatus::Error
                };
                CoachResponseEvent {
                    error: Some(e.clone()),
                    ..self.event(route, status)
                }
            }
        };
        (chats.emit)(&event);
        result
    }
}

impl Drop for Run {
    /// The task panicked or was dropped: the UI must not wait forever.
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.close(Err(AppError::internal(MSG_UNAVAILABLE)));
        }
    }
}
