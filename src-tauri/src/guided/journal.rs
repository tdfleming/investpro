//! The Guided journal (N3-04; DB_SCHEMA.md `0005_journal.sql`, IPC.md `commands/journal.rs`).
//!
//! - **Trade entries** are written by Rust only, at submit: after the native dialog was
//!   confirmed and before the request (real: `safety/submit.rs`; practice:
//!   `commands/paper.rs` before `PaperEngine::execute`). A declined dialog writes nothing.
//!   The entry carries what the Guided plan (`guided_plan_order`) showed: reason, note,
//!   facts, price, quantity and estimate, plus the plan version. A [`TradeSeed`] is that
//!   plan's journal part, linked to the stored preview batch by `guidedPlanId`.
//! - **Outcomes** follow the submit result ([`real_outcome`], practice from the paper
//!   orders) and then reconciliation (`db::transition_unknown_order` → `submitted`),
//!   executions seen by the orders poller ([`note_real_order_update`] → `filled`) and
//!   paper order changes ([`sync_practice`]). Nothing here ever sends or retries anything.
//! - **Free notes** (`journal_add`) and the user's own text (`journal_update`: `note` and
//!   `outcomeNote` only). Reason, facts, prices and links are immutable.
//!
//! This module never imports the safety module: the paper engine calls it (SAFETY.md N-9).

use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use chrono::{DateTime, Duration, NaiveDate, NaiveTime, Utc};
use serde::{Deserialize, Serialize};

use crate::clearstreet::models::Side;
use crate::db::{self, Db, JournalKind, JournalMoney, JournalOutcome, JournalQuery, JournalRow};
use crate::error::AppError;
use crate::guided::facts::PretradeFact;
use crate::mode::Money;
use crate::orders::OrderDraft;
use crate::paper::ledger::{self, PaperOrderStatus};
use crate::pollers::orders::OrderUpdateEvent;

/// The orders poller's and practice sync's rescan of waiting entries looks only at
/// entries created in the last [`WAITING_RESCAN_DAYS`] days, newest
/// [`WAITING_RESCAN_MAX`] first, so a stuck entry can't make every `order-update` slower.
/// Older entries keep their last outcome (a GTC order filled after 30 days isn't marked
/// `filled`).
pub const WAITING_RESCAN_DAYS: i64 = 30;
pub const WAITING_RESCAN_MAX: u32 = 200;

/// `journal_list`: entries per page.
pub const PAGE_SIZE: u32 = 50;
/// `journal_add` note and `journal_update` texts: at most this many characters.
pub const TEXT_MAX_CHARS: usize = 2000;
pub const MSG_NOTE_EMPTY: &str = "Write a note first.";
pub const MSG_TEXT_TOO_LONG: &str = "Use 2,000 characters or fewer.";
pub const MSG_NO_ENTRY: &str = "That journal entry doesn't exist.";
pub const MSG_BAD_PAGE_TOKEN: &str = "That page token isn't valid.";
pub const MSG_BAD_DATE: &str = "Use a date like 2026-12-10.";
/// `preview_batch` / `paper_preview` with a `guidedPlanId` that is unknown or expired.
pub const MSG_PLAN_EXPIRED: &str = "This trade plan expired. Plan the trade again.";
/// …whose drafts aren't exactly the plan's draft, or whose money differs.
pub const MSG_PLAN_MISMATCH: &str =
    "This order doesn't match its trade plan. Plan the trade again.";
/// …previewed (real money) for another account than the plan was made for.
pub const MSG_PLAN_OTHER_ACCOUNT: &str =
    "This trade plan was for another account. Plan the trade again.";

/// IPC.md `TradeReason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TradeReason {
    CorePlan,
    LongTermBelief,
    Rebalancing,
    Recommended,
    GoingUpFast,
    NeedCash,
    ThesisChanged,
    Other,
    /// Anything else from the UI; refused by validation.
    #[serde(other, skip_serializing)]
    Unrecognized,
}

impl TradeReason {
    /// The wire value (`"core_plan"`), stored in `journal_entries.reason`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CorePlan => "core_plan",
            Self::LongTermBelief => "long_term_belief",
            Self::Rebalancing => "rebalancing",
            Self::Recommended => "recommended",
            Self::GoingUpFast => "going_up_fast",
            Self::NeedCash => "need_cash",
            Self::ThesisChanged => "thesis_changed",
            Self::Other | Self::Unrecognized => "other",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        serde_json::from_value(serde_json::Value::String(s.to_string()))
            .ok()
            .filter(|r| *r != Self::Unrecognized)
    }

    /// The choice's label (UI_SPEC §10.6 step 2), as the Guided submit dialog shows it
    /// (UI_SPEC §10.11 "Guided mode · reason: {reason label}").
    pub fn label(self) -> &'static str {
        match self {
            Self::CorePlan => "It's part of my core plan",
            Self::LongTermBelief => "I believe in the company long-term",
            Self::Rebalancing => "Rebalancing to my plan",
            Self::Recommended => "Someone recommended it",
            Self::GoingUpFast => "It's going up fast",
            Self::NeedCash => "I need the cash",
            Self::ThesisChanged => "My reason for owning it changed",
            Self::Other | Self::Unrecognized => "Other",
        }
    }
}

/// What a Guided order plan gives its journal entry. Built from the stored plan
/// (`commands::guided::StoredPlan::journal_seed`) when a preview names its
/// `guidedPlanId`, kept with the preview token, written at submit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TradeSeed {
    pub plan_id: String,
    pub money: Money,
    pub instrument_id: String,
    pub symbol: String,
    pub side: Side,
    pub reason: TradeReason,
    pub reason_note: Option<String>,
    pub facts: Vec<PretradeFact>,
    pub price_at_time: String,
    pub quantity: String,
    pub estimated_amount: String,
    pub plan_version: Option<i64>,
    /// The plan's draft: the preview must send exactly this.
    pub draft: OrderDraft,
    /// The coach's note on the plan (N5-01), filled in whenever it arrives. The entry gets
    /// what is there when it is written.
    pub coach_summary: Arc<OnceLock<String>>,
    /// A coach rebalance's (shared by all its drafts): set once its orders may have left the
    /// app. A Guided trade's is its own and never stops a send.
    pub sent: SentMark,
}

/// IPC.md `coach_proposal_to_drafts`: a rebalance whose orders may have been sent can't be
/// turned into orders or previewed again.
pub const MSG_ALREADY_SENT: &str =
    "These orders may already have been sent. Check your holdings, then ask the coach again.";

/// Whether a suggestion's orders may have left the app. Equal when both say the same.
#[derive(Debug, Clone, Default)]
pub struct SentMark(Arc<AtomicBool>);

impl SentMark {
    pub fn is_set(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    fn release(&self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

impl PartialEq for SentMark {
    fn eq(&self, other: &Self) -> bool {
        self.is_set() == other.is_set()
    }
}

impl Eq for SentMark {}

pub fn already_sent() -> AppError {
    AppError::new(crate::error::ErrorKind::Validation, MSG_ALREADY_SENT)
}

/// Marks the batch's suggestion as sent, right before its orders may leave the app. Refused,
/// with nothing marked, when one of them is marked already (two submits of one suggestion).
pub fn claim_sent(seeds: &[TradeSeed]) -> Result<SentClaim, AppError> {
    let mut claimed: Vec<SentMark> = Vec::new();
    for seed in seeds {
        if claimed.iter().any(|m| Arc::ptr_eq(&m.0, &seed.sent.0)) {
            continue;
        }
        if seed.sent.0.swap(true, Ordering::SeqCst) {
            claimed.iter().for_each(SentMark::release);
            return Err(already_sent());
        }
        claimed.push(seed.sent.clone());
    }
    Ok(SentClaim(claimed))
}

/// The marks [`claim_sent`] set. [`SentClaim::release`] takes them back when nothing left the
/// app after all.
#[must_use]
pub struct SentClaim(Vec<SentMark>);

impl SentClaim {
    pub fn release(self) {
        self.0.iter().for_each(SentMark::release);
    }
}

impl TradeSeed {
    /// The preview's drafts must be exactly the plan's one draft, and the money must be
    /// the plan's. Else `blocked` [`MSG_PLAN_MISMATCH`].
    pub fn check_drafts(&self, money: Money, drafts: &[OrderDraft]) -> Result<(), AppError> {
        if self.money == money && drafts.len() == 1 && drafts[0] == self.draft {
            Ok(())
        } else {
            Err(AppError::blocked(MSG_PLAN_MISMATCH))
        }
    }

    /// The `trade` row for this seed, outcome `submitted`.
    pub fn trade_row(
        &self,
        account_id: Option<i64>,
        client_order_ids: Vec<String>,
        now: DateTime<Utc>,
    ) -> Result<JournalRow, AppError> {
        Ok(JournalRow {
            id: uuid::Uuid::now_v7().to_string(),
            money: money_db(self.money),
            kind: JournalKind::Trade,
            account_id: match self.money {
                Money::Real => account_id,
                Money::Practice => None,
            },
            instrument_id: Some(self.instrument_id.clone()),
            symbol: Some(self.symbol.clone()),
            side: Some(side_text(self.side)?.to_string()),
            reason: Some(self.reason.as_str().to_string()),
            reason_note: self.reason_note.clone(),
            note: None,
            facts_json: serde_json::to_string(&self.facts)?,
            coach_summary: self.coach_summary.get().cloned(),
            price_at_time: Some(self.price_at_time.clone()),
            quantity: Some(self.quantity.clone()),
            estimated_amount: Some(self.estimated_amount.clone()),
            plan_version: self.plan_version,
            client_order_ids,
            broker_order_ids: Vec::new(),
            outcome: Some(JournalOutcome::Submitted),
            outcome_note: None,
            created_at: now,
            updated_at: now,
            reason_tag: None,
        })
    }
}

/// [`TradeSeed::check_drafts`] for a whole batch: `drafts` must be exactly the seeds'
/// drafts, in the same order. A Guided trade has one; a coach rebalance one per order.
pub fn check_batch_drafts(
    seeds: &[TradeSeed],
    money: Money,
    drafts: &[OrderDraft],
) -> Result<(), AppError> {
    if seeds.is_empty() || seeds.len() != drafts.len() {
        return Err(AppError::blocked(MSG_PLAN_MISMATCH));
    }
    seeds
        .iter()
        .zip(drafts)
        .try_for_each(|(s, d)| s.check_drafts(money, std::slice::from_ref(d)))
}

/// A trade entry written for a batch, and the client ids of the orders it is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrittenTrade {
    pub id: String,
    pub client_order_ids: Vec<String>,
}

fn side_text(side: Side) -> Result<&'static str, AppError> {
    match side {
        Side::Buy => Ok("BUY"),
        Side::Sell => Ok("SELL"),
        Side::Other => Err(AppError::bug("journal trade without a side")),
    }
}

fn side_of(text: Option<&str>) -> Option<Side> {
    match text? {
        "BUY" => Some(Side::Buy),
        "SELL" => Some(Side::Sell),
        _ => None,
    }
}

fn money_db(m: Money) -> JournalMoney {
    match m {
        Money::Practice => JournalMoney::Practice,
        Money::Real => JournalMoney::Real,
    }
}

/// Writes the trade entries of a confirmed Guided submit, **before** its request: one per
/// seed, with the orders of its draft. `ready` is (draft id, client order id) of every order
/// about to be sent; a seed without one was rejected at preview and gets no entry. All
/// entries are written or none, and the caller treats a failure like a failed audit row:
/// nothing is sent.
pub fn write_trades(
    db: &Db,
    seeds: &[TradeSeed],
    account_id: Option<i64>,
    ready: &[(String, String)],
    now: DateTime<Utc>,
) -> Result<Vec<WrittenTrade>, AppError> {
    let mut rows = Vec::with_capacity(seeds.len());
    for seed in seeds {
        let ids: Vec<String> = ready
            .iter()
            .filter(|(draft, _)| *draft == seed.draft.draft_id)
            .map(|(_, client)| client.clone())
            .collect();
        if !ids.is_empty() {
            rows.push(seed.trade_row(account_id, ids, now)?);
        }
    }
    db::insert_journal_entries(db, &rows)?;
    for row in &rows {
        tracing::info!(entry = %row.id, "journal trade entry written");
    }
    Ok(rows
        .into_iter()
        .map(|r| WrittenTrade {
            id: r.id,
            client_order_ids: r.client_order_ids,
        })
        .collect())
}

/// A sent trade whose reason is "other" and that has a note (N5-06).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TradeToTag {
    pub entry_id: String,
    pub money: Money,
    /// `None` for practice.
    pub account_id: Option<i64>,
    pub side: Side,
    pub note: String,
    pub created_at: DateTime<Utc>,
}

/// Those of the entries of these orders that the coach may tag, for this money and account.
pub fn trades_to_tag(
    db: &Db,
    money: Money,
    account_id: Option<i64>,
    order_ids: &[String],
) -> Result<Vec<TradeToTag>, AppError> {
    let rows = db::journal_trades_of_orders(db, order_ids)?;
    Ok(rows
        .into_iter()
        .filter(|r| r.money == money_db(money) && r.account_id == account_id)
        .filter(|r| r.reason_tag.is_none())
        .filter(|r| r.reason.as_deref() == Some(TradeReason::Other.as_str()))
        .filter_map(|r| {
            Some(TradeToTag {
                entry_id: r.id,
                money,
                account_id,
                side: side_of(r.side.as_deref())?,
                note: r.reason_note.filter(|n| !n.trim().is_empty())?,
                created_at: r.created_at,
            })
        })
        .collect())
}

/// Stores the coach's reading of the note. Only ever fills in an empty tag of that trade.
pub fn set_reason_tag(
    db: &Db,
    trade: &TradeToTag,
    tag: TradeReason,
    now: DateTime<Utc>,
) -> Result<bool, AppError> {
    db::set_journal_reason_tag(
        db,
        &trade.entry_id,
        money_db(trade.money),
        trade.account_id,
        tag.as_str(),
        now,
    )
}

/// The outcome a real submit result gives its entry: any unknown → `unknown` (it stays
/// open until reconciliation decides; nothing is retried), else any accepted →
/// `submitted`, else (all rejected) `not_sent`.
pub fn real_outcome(accepted: usize, unknown: usize) -> JournalOutcome {
    if unknown > 0 {
        JournalOutcome::Unknown
    } else if accepted > 0 {
        JournalOutcome::Submitted
    } else {
        JournalOutcome::NotSent
    }
}

/// Records the real submit result on entry `id` (from `submitted`). `broker_ids` are the
/// accepted orders' ClearStreet ids (fills are matched on them).
pub fn record_real_result(
    db: &Db,
    id: &str,
    outcome: JournalOutcome,
    broker_ids: &[String],
    now: DateTime<Utc>,
) -> Result<bool, AppError> {
    db::set_journal_outcome(
        db,
        id,
        &[JournalOutcome::Submitted],
        outcome,
        broker_ids,
        now,
    )
}

/// The request never left the app after the entry was written (e.g. the audit row
/// couldn't be written): `not_sent`.
pub fn mark_not_sent(db: &Db, id: &str, now: DateTime<Utc>) -> Result<bool, AppError> {
    db::set_journal_outcome(
        db,
        id,
        &[JournalOutcome::Submitted],
        JournalOutcome::NotSent,
        &[],
        now,
    )
}

/// The orders poller's view of an account (`order-update`): open orders as
/// `(client id, ClearStreet id)` and the ClearStreet order ids of today's executions.
/// A waiting real entry learns broker ids from its open orders (an `unknown` one becomes
/// `submitted`), and becomes `filled` once an execution of one of its orders is seen.
/// Returns how many entries changed. Reads and writes SQLite only.
pub fn note_real_order_update(
    db: &Db,
    account_id: i64,
    open: &[(String, String)],
    executed_order_ids: &HashSet<String>,
    now: DateTime<Utc>,
) -> Result<usize, AppError> {
    let waiting = db::journal_trades_waiting(
        db,
        JournalMoney::Real,
        &[JournalOutcome::Submitted, JournalOutcome::Unknown],
        Some(account_id),
        now - Duration::days(WAITING_RESCAN_DAYS),
        WAITING_RESCAN_MAX,
    )?;
    let mut changed = 0;
    for row in waiting {
        let learned: Vec<String> = open
            .iter()
            .filter(|(client, broker)| {
                row.client_order_ids.contains(client) && !row.broker_order_ids.contains(broker)
            })
            .map(|(_, broker)| broker.clone())
            .collect();
        let filled = row
            .broker_order_ids
            .iter()
            .chain(&learned)
            .any(|b| executed_order_ids.contains(b));
        let from = [JournalOutcome::Submitted, JournalOutcome::Unknown];
        let to = if filled {
            JournalOutcome::Filled
        } else if !learned.is_empty() {
            JournalOutcome::Submitted
        } else {
            continue;
        };
        if db::set_journal_outcome(db, &row.id, &from, to, &learned, now)? {
            changed += 1;
        }
    }
    Ok(changed)
}

/// The orders poller's hook (`lib.rs`): runs [`note_real_order_update`] for an
/// `order-update` on a blocking thread. Logged only; never blocks the poller.
pub fn on_order_update(db: &std::sync::Arc<Db>, update: &OrderUpdateEvent) {
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let open: Vec<(String, String)> = update
        .open
        .iter()
        .map(|o| (o.client_order_id.clone(), o.id.clone()))
        .collect();
    let executed: HashSet<String> = update
        .recent_executions
        .iter()
        .map(|e| e.order_id.clone())
        .collect();
    if open.is_empty() && executed.is_empty() {
        return;
    }
    let (db, account_id) = (db.clone(), update.account_id);
    handle.spawn_blocking(move || {
        if let Err(e) = note_real_order_update(&db, account_id, &open, &executed, Utc::now()) {
            tracing::warn!(error = %e.message, "couldn't update the journal from order-update");
        }
    });
}

/// Practice entries still `submitted` follow their paper orders: any filled → `filled`;
/// none open and none filled → `not_sent` when every one was rejected, else
/// `cancelled` (cancelled or expired). An entry whose orders aren't all in the ledger yet
/// (written just before they are placed) is left alone. Returns how many changed.
pub fn sync_practice(db: &Db, now: DateTime<Utc>) -> Result<usize, AppError> {
    let waiting = db::journal_trades_waiting(
        db,
        JournalMoney::Practice,
        &[JournalOutcome::Submitted],
        None,
        now - Duration::days(WAITING_RESCAN_DAYS),
        WAITING_RESCAN_MAX,
    )?;
    let mut changed = 0;
    'entries: for row in waiting {
        let mut statuses = Vec::with_capacity(row.client_order_ids.len());
        for id in &row.client_order_ids {
            match ledger::get_order(db, id)? {
                Some(o) => statuses.push(o.status),
                None => continue 'entries,
            }
        }
        let to = if statuses.contains(&PaperOrderStatus::Filled) {
            JournalOutcome::Filled
        } else if statuses.is_empty() || statuses.contains(&PaperOrderStatus::Open) {
            continue;
        } else if statuses.iter().all(|s| *s == PaperOrderStatus::Rejected) {
            JournalOutcome::NotSent
        } else {
            JournalOutcome::Cancelled
        };
        if db::set_journal_outcome(db, &row.id, &[JournalOutcome::Submitted], to, &[], now)? {
            changed += 1;
        }
    }
    Ok(changed)
}

// ---------------------------------------------------------------------------------------
// IPC view and the commands' services
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Trade,
    Note,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Submitted,
    NotSent,
    Cancelled,
    Filled,
    Unknown,
}

impl From<JournalOutcome> for Outcome {
    fn from(o: JournalOutcome) -> Self {
        match o {
            JournalOutcome::Submitted => Self::Submitted,
            JournalOutcome::NotSent => Self::NotSent,
            JournalOutcome::Cancelled => Self::Cancelled,
            JournalOutcome::Filled => Self::Filled,
            JournalOutcome::Unknown => Self::Unknown,
        }
    }
}

/// IPC.md `JournalEntry`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalEntry {
    pub id: String,
    pub money: Money,
    pub kind: EntryKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instrument_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub side: Option<Side>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<TradeReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason_note: Option<String>,
    /// What the coach made of `reason_note` when `reason` is `other` (N5-06).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason_tag: Option<TradeReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub facts: Vec<PretradeFact>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coach_summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price_at_time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quantity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub estimated_amount: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan_version: Option<i64>,
    pub client_order_ids: Vec<String>,
    /// `null` for a note.
    pub outcome: Option<Outcome>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome_note: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl JournalEntry {
    pub fn of(row: JournalRow) -> Result<Self, AppError> {
        let facts: Vec<PretradeFact> = serde_json::from_str(&row.facts_json).map_err(|e| {
            AppError::bug(format_args!("bad facts in journal entry {}: {e}", row.id))
        })?;
        Ok(Self {
            id: row.id,
            money: match row.money {
                JournalMoney::Practice => Money::Practice,
                JournalMoney::Real => Money::Real,
            },
            kind: match row.kind {
                JournalKind::Trade => EntryKind::Trade,
                JournalKind::Note => EntryKind::Note,
            },
            instrument_id: row.instrument_id,
            symbol: row.symbol,
            side: side_of(row.side.as_deref()),
            reason: row.reason.as_deref().and_then(TradeReason::parse),
            reason_note: row.reason_note,
            reason_tag: row.reason_tag.as_deref().and_then(TradeReason::parse),
            note: row.note,
            facts,
            coach_summary: row.coach_summary,
            price_at_time: row.price_at_time,
            quantity: row.quantity,
            estimated_amount: row.estimated_amount,
            plan_version: row.plan_version,
            client_order_ids: row.client_order_ids,
            outcome: row.outcome.map(Outcome::from),
            outcome_note: row.outcome_note,
            created_at: db::ts(row.created_at),
            updated_at: db::ts(row.updated_at),
        })
    }
}

/// `journal_list` filter (IPC.md).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct JournalFilter {
    #[serde(default)]
    pub money: Option<Money>,
    #[serde(default)]
    pub instrument_id: Option<String>,
    /// RFC 3339, or a `YYYY-MM-DD` New York date (from its start).
    #[serde(default)]
    pub from: Option<String>,
    /// RFC 3339 (exclusive), or a `YYYY-MM-DD` New York date (through its end).
    #[serde(default)]
    pub to: Option<String>,
    #[serde(default)]
    pub page_token: Option<String>,
}

/// `journal_list` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalPage {
    pub items: Vec<JournalEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_page_token: Option<String>,
}

/// `journal_add` argument.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewNote {
    pub money: Money,
    #[serde(default)]
    pub instrument_id: Option<String>,
    pub note: String,
}

/// `journal_update` patch. Only the user's own text: any other field (reason, facts,
/// prices, links, outcome…) is refused when the arguments are read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct JournalPatch {
    #[serde(default)]
    pub outcome_note: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

fn field(name: &str, message: &str) -> AppError {
    let mut details = BTreeMap::new();
    details.insert(name.to_string(), message.to_string());
    AppError::validation(details)
}

fn new_york_midnight(date: NaiveDate) -> DateTime<Utc> {
    crate::paper::engine::new_york_to_utc(date, NaiveTime::MIN)
}

fn parse_bound(name: &str, raw: &str, end: bool) -> Result<DateTime<Utc>, AppError> {
    if let Ok(t) = DateTime::parse_from_rfc3339(raw) {
        return Ok(t.with_timezone(&Utc));
    }
    let date = NaiveDate::parse_from_str(raw, "%Y-%m-%d").map_err(|_| field(name, MSG_BAD_DATE))?;
    let date = if end {
        date.checked_add_signed(Duration::days(1))
            .ok_or_else(|| field(name, MSG_BAD_DATE))?
    } else {
        date
    };
    Ok(new_york_midnight(date))
}

fn text_ok(name: &str, s: &str) -> Result<(), AppError> {
    if s.chars().count() > TEXT_MAX_CHARS {
        Err(field(name, MSG_TEXT_TOO_LONG))
    } else {
        Ok(())
    }
}

/// `journal_list`: 50 per page, newest first.
pub fn list(db: &Db, filter: &JournalFilter) -> Result<JournalPage, AppError> {
    if let Some(id) = &filter.instrument_id {
        crate::research::validate_instrument_uuid("instrumentId", id)?;
    }
    let before_id = match filter.page_token.as_deref().filter(|t| !t.is_empty()) {
        Some(t) if uuid::Uuid::try_parse(t).is_ok() => Some(t.to_string()),
        Some(_) => return Err(field("pageToken", MSG_BAD_PAGE_TOKEN)),
        None => None,
    };
    let q = JournalQuery {
        money: filter.money.map(money_db),
        instrument_id: filter.instrument_id.clone(),
        from: filter
            .from
            .as_deref()
            .map(|s| parse_bound("from", s, false))
            .transpose()?,
        to: filter
            .to
            .as_deref()
            .map(|s| parse_bound("to", s, true))
            .transpose()?,
        before_id,
        account: None,
        limit: PAGE_SIZE + 1,
    };
    let mut rows = db::list_journal_entries(db, &q)?;
    let more = rows.len() > PAGE_SIZE as usize;
    rows.truncate(PAGE_SIZE as usize);
    let next_page_token = if more {
        rows.last().map(|r| r.id.clone())
    } else {
        None
    };
    Ok(JournalPage {
        items: rows
            .into_iter()
            .map(JournalEntry::of)
            .collect::<Result<_, _>>()?,
        next_page_token,
    })
}

/// `journal_add`: a free note (kind `note`), 1–2,000 characters (trimmed).
pub fn add_note(db: &Db, entry: &NewNote, now: DateTime<Utc>) -> Result<JournalEntry, AppError> {
    let note = entry.note.trim();
    if note.is_empty() {
        return Err(field("note", MSG_NOTE_EMPTY));
    }
    text_ok("note", note)?;
    let instrument_id = entry
        .instrument_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(id) = instrument_id {
        crate::research::validate_instrument_uuid("instrumentId", id)?;
    }
    let row = JournalRow {
        id: uuid::Uuid::now_v7().to_string(),
        money: money_db(entry.money),
        kind: JournalKind::Note,
        account_id: None,
        instrument_id: instrument_id.map(str::to_owned),
        symbol: None,
        side: None,
        reason: None,
        reason_note: None,
        note: Some(note.to_string()),
        facts_json: "[]".to_string(),
        coach_summary: None,
        price_at_time: None,
        quantity: None,
        estimated_amount: None,
        plan_version: None,
        client_order_ids: Vec::new(),
        broker_order_ids: Vec::new(),
        outcome: None,
        outcome_note: None,
        created_at: now,
        updated_at: now,
        reason_tag: None,
    };
    db::insert_journal_entry(db, &row)?;
    JournalEntry::of(row)
}

/// `journal_update`: only `note` and `outcomeNote` (each ≤ 2,000 characters, trimmed;
/// empty clears it, except a note entry's own note, which can't be empty).
pub fn update(
    db: &Db,
    id: &str,
    patch: &JournalPatch,
    now: DateTime<Utc>,
) -> Result<JournalEntry, AppError> {
    let Some(row) = db::get_journal_entry(db, id)? else {
        return Err(AppError::blocked(MSG_NO_ENTRY));
    };
    let note = patch.note.as_deref().map(str::trim);
    let outcome_note = patch.outcome_note.as_deref().map(str::trim);
    if let Some(n) = note {
        text_ok("note", n)?;
        if n.is_empty() && row.kind == JournalKind::Note {
            return Err(field("note", MSG_NOTE_EMPTY));
        }
    }
    if let Some(n) = outcome_note {
        text_ok("outcomeNote", n)?;
    }
    fn blank(s: &str) -> Option<&str> {
        (!s.is_empty()).then_some(s)
    }
    db::update_journal_text(db, id, note.map(blank), outcome_note.map(blank), now)?;
    let row = db::get_journal_entry(db, id)?.ok_or_else(|| AppError::blocked(MSG_NO_ENTRY))?;
    JournalEntry::of(row)
}

/// A seed for `draft` (tests): reason "core plan", one `fits_plan` fact, price 190.01.
#[cfg(test)]
pub fn test_seed(plan_id: &str, money: Money, draft: &OrderDraft) -> TradeSeed {
    use crate::guided::facts::{FactKind, FactLevel};
    TradeSeed {
        plan_id: plan_id.to_string(),
        money,
        instrument_id: draft.instrument_id.clone().unwrap_or_default(),
        symbol: draft.symbol.clone(),
        side: draft.side,
        reason: TradeReason::CorePlan,
        reason_note: Some("monthly buy".to_string()),
        facts: vec![PretradeFact {
            kind: FactKind::FitsPlan,
            level: FactLevel::Ok,
            figures: BTreeMap::from([("weightAfterPct".to_string(), "9.5".to_string())]),
        }],
        price_at_time: "190.01".to_string(),
        quantity: draft.quantity.clone(),
        estimated_amount: "954.85".to_string(),
        plan_version: Some(2),
        draft: draft.clone(),
        coach_summary: Arc::default(),
        sent: SentMark::default(),
    }
}

#[cfg(test)]
mod tests;
