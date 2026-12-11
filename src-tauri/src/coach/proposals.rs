//! What the coach suggests (SAFETY.md C-4), and how long a suggestion lives.
//!
//! A proposal is only ever built from a route's structured output, and only after Rust has
//! read it into the typed structs here: amounts are JSON strings (a number, or anything else
//! that doesn't fit, makes the whole suggestion unusable), fields we don't know are ignored,
//! and every instrument is looked up by its id, so symbols and the lines shown are
//! ClearStreet's and ours, never the model's.
//!
//! [`ProposalStore`] sits inside [`super::chat::Chats`], which checks the [`Ticket`] when a
//! proposal is stored and each time it is used, and empties the store whenever it drops the
//! conversations. A proposal carries no preview token and can't send anything.

use std::collections::VecDeque;

use chrono::{DateTime, Duration, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use uuid::Uuid;

use super::answer::{self, FactBook};
use super::chat::Ticket;
use super::context::{is_uuid, label};
use crate::alerts::AlertRuleInput;
use crate::clearstreet::models::{Instrument, ScreenerSearchRequest, Side};
use crate::error::{AppError, ErrorKind};
use crate::guided::journal::{self, SentMark, TradeSeed, already_sent};
use crate::guided::plan::PlanInput;
use crate::mode::Money;
use crate::orders::OrderDraft;
use crate::orders::draft::parse_decimal;
use crate::orders::summary::fmt_qty;

pub const MSG_UNSUPPORTED: &str = "Unsupported suggestion.";
pub const MSG_EXPIRED: &str = "This suggestion has expired. Ask the coach again.";
/// A preview whose drafts aren't the ones this suggestion gave.
pub const MSG_MISMATCH: &str = "These orders don't match the suggestion. Ask the coach again.";
/// S-14: orders per batch.
pub const MAX_ORDERS: usize = 50;
pub const TTL_MINUTES: i64 = 30;
/// Proposals kept; the oldest goes first.
const MAX_PROPOSALS: usize = 20;
/// Tells a proposal's id from a trade plan's, which the previews also accept.
const ID_PREFIX: &str = "cp-";

/// IPC.md `CoachProposal`. There is no `order` proposal: the chat doesn't suggest orders.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum CoachProposal {
    Rebalance {
        proposal_id: String,
        lines: Vec<String>,
        explanation: String,
    },
    Alert {
        proposal_id: String,
        rule: AlertRuleInput,
        /// ClearStreet's name of the instrument, so a wrong company is easy to notice.
        name: String,
        explanation: String,
    },
    Screener {
        proposal_id: String,
        request: ScreenerSearchRequest,
        plain_filters: Vec<String>,
        dropped: Vec<String>,
    },
    PlanChange {
        proposal_id: String,
        plan: PlanInput,
        changes: Vec<String>,
        /// The coach is on but gave no plan (failed, over its cap, nothing usable): `plan` is
        /// the template. Absent when the coach is off.
        #[serde(skip_serializing_if = "Option::is_none")]
        coach_error: Option<AppError>,
    },
}

impl CoachProposal {
    pub fn id(&self) -> &str {
        match self {
            Self::Rebalance { proposal_id, .. }
            | Self::Alert { proposal_id, .. }
            | Self::Screener { proposal_id, .. }
            | Self::PlanChange { proposal_id, .. } => proposal_id,
        }
    }
}

pub fn new_id() -> String {
    format!("{ID_PREFIX}{}", Uuid::now_v7())
}

/// Whether a preview's `guidedPlanId` names a proposal rather than a trade plan.
pub fn is_proposal_id(id: &str) -> bool {
    id.starts_with(ID_PREFIX)
}

pub fn unsupported() -> AppError {
    AppError::new(ErrorKind::Validation, MSG_UNSUPPORTED)
}

pub fn expired() -> AppError {
    AppError::new(ErrorKind::Validation, MSG_EXPIRED)
}

// ---------------------------------------------------------------------------------------
// The model's JSON
// ---------------------------------------------------------------------------------------

/// Reads the model's JSON into `T`. Any misfit, such as an amount written as a JSON number,
/// is "Unsupported suggestion."; the JSON itself is never logged.
pub fn read<T: DeserializeOwned>(json: &Value) -> Result<T, AppError> {
    T::deserialize(json).map_err(|_| {
        tracing::warn!("a coach suggestion didn't have the right shape");
        unsupported()
    })
}

/// One short text of the model on one line, after the same checks as any answer.
pub fn clean_text(raw: &str, max: usize) -> String {
    let plain = answer::process(raw, &FactBook::default()).plain;
    label(plain.trim(), max)
}

#[derive(Debug, Deserialize)]
struct RebalanceJson {
    orders: Vec<OrderJson>,
}

#[derive(Debug, Deserialize)]
struct OrderJson {
    instrument_id: String,
    side: Side,
    quantity: String,
}

/// One order of a rebalance, checked except for its instrument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestedOrder {
    pub instrument_id: String,
    pub side: Side,
    pub quantity: Decimal,
}

/// The orders of a `rebalance` answer, sells first. Refused as a whole when one of them
/// isn't usable, names an instrument twice, or there are more than [`MAX_ORDERS`].
pub fn rebalance_orders(json: &Value) -> Result<Vec<RequestedOrder>, AppError> {
    let form: RebalanceJson = read(json)?;
    if form.orders.len() > MAX_ORDERS {
        return Err(unsupported());
    }
    let mut orders: Vec<RequestedOrder> = Vec::with_capacity(form.orders.len());
    for o in form.orders {
        let instrument_id = o.instrument_id.to_ascii_lowercase();
        let repeated = orders.iter().any(|p| p.instrument_id == instrument_id);
        match parse_decimal(&o.quantity) {
            Some(quantity)
                if quantity > Decimal::ZERO
                    && is_uuid(&instrument_id)
                    && matches!(o.side, Side::Buy | Side::Sell)
                    && !repeated =>
            {
                orders.push(RequestedOrder {
                    instrument_id,
                    side: o.side,
                    quantity,
                });
            }
            _ => return Err(unsupported()),
        }
    }
    orders.sort_by_key(|o| o.side != Side::Sell);
    Ok(orders)
}

/// One order of a stored rebalance. Not a draft: it has no price and no id of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposedOrder {
    pub instrument_id: String,
    /// ClearStreet's, exactly.
    pub symbol: String,
    /// ClearStreet's name, or the symbol when it has none.
    pub name: String,
    pub side: Side,
    pub quantity: Decimal,
}

/// ClearStreet's name of `instrument` on one line, or its symbol.
pub fn instrument_name(instrument: &Instrument) -> String {
    let name = instrument.name.as_deref().map(|n| label(n.trim(), 80));
    name.filter(|n| !n.is_empty())
        .unwrap_or_else(|| instrument.symbol.clone())
}

impl ProposedOrder {
    pub fn new(order: RequestedOrder, instrument: &Instrument) -> Self {
        Self {
            instrument_id: instrument.id.clone(),
            symbol: instrument.symbol.clone(),
            name: instrument_name(instrument),
            side: order.side,
            quantity: order.quantity,
        }
    }

    /// `SELL 5 AAPL · Apple Inc.` (the symbol exactly, OSI spaces kept).
    pub fn line(&self) -> String {
        let side = match self.side {
            Side::Sell => "SELL",
            _ => "BUY",
        };
        let line = format!("{side} {} {}", fmt_qty(self.quantity), self.symbol);
        if self.name == self.symbol {
            line
        } else {
            format!("{line} \u{b7} {}", self.name)
        }
    }
}

// ---------------------------------------------------------------------------------------
// The store
// ---------------------------------------------------------------------------------------

struct Stored {
    id: String,
    ticket: Ticket,
    expires_at: DateTime<Utc>,
    /// `None` for a proposal that makes no orders.
    orders: Option<Vec<ProposedOrder>>,
    /// The drafts last made from `orders`, as the journal will record them.
    seeds: Vec<TradeSeed>,
    /// Shared with every seed: set once a submit of them may have left the app.
    sent: SentMark,
}

/// The proposals of this session, oldest first. In memory only.
#[derive(Default)]
pub struct ProposalStore(VecDeque<Stored>);

impl ProposalStore {
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    pub(super) fn insert(
        &mut self,
        ticket: Ticket,
        id: String,
        orders: Option<Vec<ProposedOrder>>,
        now: DateTime<Utc>,
    ) {
        while self.0.len() >= MAX_PROPOSALS {
            self.0.pop_front();
        }
        self.0.push_back(Stored {
            id,
            ticket,
            expires_at: now + Duration::minutes(TTL_MINUTES),
            orders,
            seeds: vec![],
            sent: SentMark::default(),
        });
    }

    fn get(&mut self, id: &str, now: DateTime<Utc>) -> Result<&mut Stored, AppError> {
        self.0.retain(|p| p.expires_at > now);
        self.0.iter_mut().find(|p| p.id == id).ok_or_else(expired)
    }

    pub(super) fn ticket(&mut self, id: &str, now: DateTime<Utc>) -> Result<Ticket, AppError> {
        Ok(self.get(id, now)?.ticket)
    }

    /// The orders of a rebalance; any other proposal makes none.
    pub(super) fn orders(
        &mut self,
        id: &str,
        now: DateTime<Utc>,
    ) -> Result<Vec<ProposedOrder>, AppError> {
        let stored = self.get(id, now)?;
        if stored.sent.is_set() {
            return Err(already_sent());
        }
        stored.orders.clone().ok_or_else(unsupported)
    }

    pub(super) fn set_seeds(
        &mut self,
        id: &str,
        mut seeds: Vec<TradeSeed>,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let stored = self.get(id, now)?;
        if stored.sent.is_set() {
            return Err(already_sent());
        }
        for seed in &mut seeds {
            seed.sent = stored.sent.clone();
        }
        stored.seeds = seeds;
        Ok(())
    }

    /// The journal part of a preview of `drafts`: one seed per draft, in their order. They
    /// must be drafts this proposal gave, unchanged and each once.
    pub(super) fn seeds_for(
        &mut self,
        id: &str,
        money: Money,
        account_id: Option<i64>,
        drafts: &[OrderDraft],
        now: DateTime<Utc>,
    ) -> Result<Vec<TradeSeed>, AppError> {
        let stored = self.get(id, now)?;
        if money == Money::Real && account_id != Some(stored.ticket.basis.account_id) {
            return Err(expired());
        }
        if stored.sent.is_set() {
            return Err(already_sent());
        }
        let seeds: Option<Vec<TradeSeed>> = drafts
            .iter()
            .map(|d| stored.seeds.iter().find(|s| s.draft == *d).cloned())
            .collect();
        let repeated = (1..drafts.len()).any(|i| drafts[..i].contains(&drafts[i]));
        match seeds {
            Some(seeds)
                if !repeated && journal::check_batch_drafts(&seeds, money, drafts).is_ok() =>
            {
                Ok(seeds)
            }
            _ => Err(AppError::blocked(MSG_MISMATCH)),
        }
    }
}

#[cfg(test)]
#[path = "proposals_tests.rs"]
mod tests;
