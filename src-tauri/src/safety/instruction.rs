//! Option exercise instructions (SAFETY.md S-2, S-4, S-11, S-12, S-16, §5; IPC.md
//! `commands/instructions.rs`; UI_SPEC §5.7, §6.3 "Option instruction").
//!
//! `submit_option_instruction`:
//! - Guided mode (N-4, N3-02): refused before anything else (`blocked` "Option
//!   instructions are off in Guided mode. Switch to Pro mode to use them."). Pro mode is
//!   unchanged. A switch to Guided while the dialog is open turns live trading off, which
//!   the re-checks below refuse.
//! 0. One at a time per account ([`InstructionsInFlight`]): a second call while one is in
//!    progress → `blocked` [`MSG_IN_FLIGHT`].
//! 1. Live trading must be on for the selected account (S-2).
//! 2. The request is validated: instrument id is a UUID, the type is one of the three,
//!    the quantity a positive whole number of contracts.
//! 3. Positions are read **fresh** (not from the poller): the account must hold the
//!    contract long, the OSI symbol must equal the position's symbol byte for byte (never
//!    trimmed), and the quantity may not exceed the long quantity that is available. The
//!    same applies to all three types, CONTRARY_EXERCISE included (the instruction is a
//!    long holder's right; the spec gives no other rule).
//! 4. Native dialog (S-4), with [`already_sent_warning`] when the contract already has a
//!    live or unresolved instruction today (never blocks); the safe button sends nothing
//!    (`cancelled_by_user`, audited).
//!    Live trading and the selected account are checked again after it closes.
//! 5. `audit_log` `instruction` row, then a `PENDING_SEND` row in `option_instructions`
//!    with the client ID `ipi-<uuidv7>` (S-11), **before** the call. If either can't be
//!    written, nothing is sent.
//! 6. One `POST …/positions/instructions` (`trading.rs`, never retried, S-12). Right
//!    before it leaves the app the client checks again: live trading still on for the
//!    account, same account selected, session connected.
//! 7. The answer is mapped ([`map_response`]) and stored at once (a rejection only ever
//!    appears in this response, SAFETY.md §5; a 5xx body carrying our `REJECTED` row
//!    counts). A timeout / dropped connection / other 5xx / 401 / 429 is an unknown outcome: the instruction list is read (GET) and searched for our
//!    client ID. Found → its status; absent → `UNKNOWN` (the user decides; the POST is
//!    **never** repeated).
//!
//! `list_option_instructions` merges ClearStreet's list with the local `REJECTED` /
//! `UNKNOWN` rows (which the API never lists).

use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex};

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use super::cancel::ask;
use super::trading;
use crate::checked;
use crate::clearstreet::models::{
    Position, PositionInstructionSubmissionRequest, PositionInstructionType, PositionType,
    SecurityType,
};
use crate::clearstreet::{ClearStreetApi, Envelope};
use crate::commands::accounts::{fetch_positions, new_york_local};
use crate::db::{
    self, AuditAction, Db, INSTRUCTION_PENDING_SEND, INSTRUCTION_UNKNOWN, OptionInstructionRow,
};
use crate::error::{AppError, ErrorKind};
use crate::guided::rules::refuse_option_instruction;
use crate::safety::audit;
use crate::safety::dialog::ConfirmDialog;
use crate::safety::live::{LiveTrading, SelectedAccount, account_label};

pub const SAFE_LABEL: &str = "Cancel";
pub const CONFIRM_LABEL: &str = "Send instruction";
pub const DIALOG_FOOTER: &str =
    "This instruction is sent to ClearStreet and may not be reversible.";

/// A second `submit_option_instruction` for the same account while one is in progress.
pub const MSG_IN_FLIGHT: &str = "An instruction is already being sent.";

/// The native dialog's warning when this contract already has a live (or unresolved)
/// instruction today (UI_SPEC §6.3). `{STATUS}` is its status.
pub fn already_sent_warning(status: &str) -> String {
    format!(
        "You already sent an instruction for this contract today ({status}). Check Option instructions before sending another."
    )
}

/// One `submit_option_instruction` at a time per account (held from the start of the
/// command until it returns, dialog included).
#[derive(Default)]
pub struct InstructionsInFlight {
    accounts: Mutex<HashSet<i64>>,
}

/// Releases the account's slot when dropped (also on an early return or a cancelled
/// future).
pub struct InFlightSlot<'a> {
    owner: &'a InstructionsInFlight,
    account_id: i64,
}

impl InstructionsInFlight {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashSet<i64>> {
        // A poisoned set still holds the right accounts; nothing unsafe follows from it.
        self.accounts.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The slot for `account_id`, or `blocked` [`MSG_IN_FLIGHT`] while another holds it.
    pub fn begin(&self, account_id: i64) -> Result<InFlightSlot<'_>, AppError> {
        if !self.lock().insert(account_id) {
            return Err(AppError::blocked(MSG_IN_FLIGHT));
        }
        Ok(InFlightSlot {
            owner: self,
            account_id,
        })
    }

    pub fn is_busy(&self, account_id: i64) -> bool {
        self.lock().contains(&account_id)
    }

    /// True while any account has an instruction in progress (dialog included). Read by
    /// the updater's install guard (P7-01).
    pub fn any_busy(&self) -> bool {
        !self.lock().is_empty()
    }
}

impl Drop for InFlightSlot<'_> {
    fn drop(&mut self) {
        self.owner.lock().remove(&self.account_id);
    }
}

pub const MSG_NOT_HELD: &str = "You don't hold this contract in this account. Nothing was sent.";
pub const MSG_SYMBOL_MISMATCH: &str =
    "The contract symbol doesn't match your position. Nothing was sent.";
pub const MSG_NOT_LONG: &str =
    "Instructions apply to long option positions only. Nothing was sent.";
pub const MSG_ACCOUNT_CHANGED: &str =
    "The account changed while you were confirming. Nothing was sent.";
pub const MSG_FORBIDDEN: &str = "This key isn't allowed to send option instructions.";
pub const MSG_REJECTED: &str = "ClearStreet rejected this instruction.";
/// Shown for an instruction whose outcome is unknown (result and list).
pub const MSG_UNKNOWN: &str = "ClearStreet didn't confirm this instruction and it isn't in ClearStreet's list. It may or may not have been received. Check with ClearStreet before sending another. Nothing was retried.";

pub const ERR_CONTRACT: &str = "Choose a held option contract.";
pub const ERR_TYPE: &str = "Choose Exercise, Do not exercise or Contrary exercise.";
pub const ERR_QTY_POSITIVE: &str = "Enter a quantity greater than 0.";
pub const ERR_QTY_WHOLE: &str = "Options trade in whole contracts.";

/// IPC.md `submit_option_instruction` `req`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstructionRequest {
    pub instrument_id: String,
    /// Exact, padded OSI symbol (never trimmed).
    pub osi_symbol: String,
    /// `EXERCISE` | `DO_NOT_EXERCISE` | `CONTRARY_EXERCISE` (a string so a bad value is a
    /// validation error, not a deserialisation failure).
    pub instruction_type: String,
    /// Decimal string.
    pub quantity: String,
}

/// IPC.md `submit_option_instruction` `status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InstructionStatus {
    Accepted,
    Rejected,
    Unknown,
}

/// IPC.md `rejection`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Rejection {
    /// Stable code (`DUPLICATE_INSTRUCTION`, `INSUFFICIENT_POSITION`, …).
    pub reason: String,
    pub description: String,
}

/// IPC.md `submit_option_instruction` result.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstructionResult {
    pub status: InstructionStatus,
    /// Our `ipi-<uuidv7>`.
    pub client_instruction_id: String,
    /// The `PositionInstruction` as ClearStreet returned it (accepted, or found by lookup).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instruction: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rejection: Option<Rejection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
}

/// A validated request.
#[derive(Debug, Clone, PartialEq)]
pub struct ValidInstruction {
    pub instrument_id: String,
    pub osi_symbol: String,
    pub kind: PositionInstructionType,
    /// Normalised (`"2"`, never `"2.00"`).
    pub quantity: Decimal,
}

/// The wire name of a type (`EXERCISE`…).
pub fn type_name(kind: PositionInstructionType) -> &'static str {
    match kind {
        PositionInstructionType::Exercise => "EXERCISE",
        PositionInstructionType::DoNotExercise => "DO_NOT_EXERCISE",
        PositionInstructionType::ContraryExercise => "CONTRARY_EXERCISE",
        PositionInstructionType::Other => "OTHER",
    }
}

fn parse_type(s: &str) -> Option<PositionInstructionType> {
    match s {
        "EXERCISE" => Some(PositionInstructionType::Exercise),
        "DO_NOT_EXERCISE" => Some(PositionInstructionType::DoNotExercise),
        "CONTRARY_EXERCISE" => Some(PositionInstructionType::ContraryExercise),
        _ => None,
    }
}

/// Field checks (no API call). Collects every field error.
pub fn validate_request(req: &InstructionRequest) -> Result<ValidInstruction, AppError> {
    let mut details = BTreeMap::new();
    let id_ok = req.instrument_id.len() == 36 && Uuid::try_parse(&req.instrument_id).is_ok();
    if !id_ok {
        details.insert("instrumentId".to_string(), ERR_CONTRACT.to_string());
    }
    if req.osi_symbol.is_empty() || req.osi_symbol.len() > 64 {
        details.insert("osiSymbol".to_string(), ERR_CONTRACT.to_string());
    }
    let kind = parse_type(&req.instruction_type);
    if kind.is_none() {
        details.insert("instructionType".to_string(), ERR_TYPE.to_string());
    }
    let quantity = match req.quantity.trim().parse::<Decimal>() {
        Ok(q) if q > Decimal::ZERO && q.fract().is_zero() => Some(q.normalize()),
        Ok(q) if q > Decimal::ZERO => {
            details.insert("quantity".to_string(), ERR_QTY_WHOLE.to_string());
            None
        }
        _ => {
            details.insert("quantity".to_string(), ERR_QTY_POSITIVE.to_string());
            None
        }
    };
    match (details.is_empty(), kind, quantity) {
        (true, Some(kind), Some(quantity)) => Ok(ValidInstruction {
            instrument_id: req.instrument_id.clone(),
            osi_symbol: req.osi_symbol.clone(),
            kind,
            quantity,
        }),
        _ => Err(AppError::validation(details)),
    }
}

fn contracts(n: Decimal) -> String {
    let n = n.normalize();
    if n == Decimal::ONE {
        "1 contract".to_string()
    } else {
        format!("{n} contracts")
    }
}

/// Checks `v` against **fresh** positions: held long in this account, same OSI symbol
/// (exact bytes), quantity ≤ the long quantity available. Returns that available
/// quantity.
pub fn check_held(positions: &[Position], v: &ValidInstruction) -> Result<Decimal, AppError> {
    let rows: Vec<&Position> = positions
        .iter()
        .filter(|p| p.instrument_id == v.instrument_id && p.instrument_type == SecurityType::Option)
        .collect();
    if rows.is_empty() {
        return Err(AppError::blocked(MSG_NOT_HELD));
    }
    if rows.iter().any(|p| p.symbol != v.osi_symbol) {
        return Err(AppError::blocked(MSG_SYMBOL_MISMATCH));
    }
    let longs: Vec<&&Position> = rows
        .iter()
        .filter(|p| p.position_type == PositionType::Long && p.quantity > Decimal::ZERO)
        .collect();
    if longs.is_empty() {
        return Err(AppError::blocked(MSG_NOT_LONG));
    }
    // Checked (API data): an overflow is `validation`, never a panic.
    let held = checked::sum(
        longs
            .iter()
            .map(|p| p.quantity.min(p.available_quantity).max(Decimal::ZERO)),
    )?;
    if v.quantity > held {
        let message = if held.is_zero() {
            "None of these contracts are available to instruct (for example, they're in open orders).".to_string()
        } else {
            format!(
                "You hold {} available to instruct. Enter {} or fewer.",
                contracts(held),
                held.normalize()
            )
        };
        return Err(AppError::validation(BTreeMap::from([(
            "quantity".to_string(),
            message,
        )])));
    }
    Ok(held)
}

/// Title, message, safe label, confirm label (UI_SPEC §6.3 "Option instruction").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstructionDialogCopy {
    pub title: String,
    pub message: String,
    pub safe_label: String,
    pub confirm_label: String,
}

/// `warning`: [`already_sent_warning`], shown as its own paragraph before the footer.
pub fn dialog_copy(
    account: SelectedAccount,
    v: &ValidInstruction,
    warning: Option<&str>,
) -> InstructionDialogCopy {
    let verb = match v.kind {
        PositionInstructionType::Exercise => "Exercise",
        PositionInstructionType::DoNotExercise => "Do not exercise",
        PositionInstructionType::ContraryExercise => "Contrary exercise",
        PositionInstructionType::Other => "Send",
    };
    InstructionDialogCopy {
        title: format!("{verb} {}?", contracts(v.quantity)),
        message: format!(
            "Account {}\n\n{}\nQuantity {}\n\n{}{DIALOG_FOOTER}",
            account_label(account),
            v.osi_symbol,
            v.quantity.normalize(),
            warning.map(|w| format!("{w}\n\n")).unwrap_or_default(),
        ),
        safe_label: SAFE_LABEL.to_string(),
        confirm_label: CONFIRM_LABEL.to_string(),
    }
}

/// One-line summary for the audit log, e.g. `EXERCISE 2 TSLA  270115C00250000`.
pub fn summary(v: &ValidInstruction) -> String {
    format!(
        "{} {} {}",
        type_name(v.kind),
        v.quantity.normalize(),
        v.osi_symbol
    )
}

/// `ipi-<uuidv7>` (SAFETY.md S-11).
pub fn new_client_instruction_id() -> String {
    format!("ipi-{}", Uuid::now_v7())
}

/// 4xx statuses that mean ClearStreet refused the whole request even without our row in
/// `data`. Any other status without our row is unknown (looked up).
const REFUSAL_STATUSES: [u16; 5] = [400, 403, 404, 409, 422];

/// How the POST's answer was classified.
#[derive(Debug, Clone, PartialEq)]
pub enum Mapped {
    /// ClearStreet holds it; `row` as returned.
    Accepted { row: Value },
    /// ClearStreet refused it (a REJECTED row, a 4xx, a 403). Nothing to retry.
    Rejected {
        rejection: Rejection,
        row: Option<Value>,
    },
    /// The client refused before sending: nothing left the app.
    NotSent(AppError),
    /// We can't know (timeout, dropped connection, 5xx, 401, 429, 2xx without our row).
    Unknown(AppError),
}

fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

/// A rejected row's reason/description: `rejection` first (spec: prefer it), then
/// `rejection_reason`, then `fallback`.
fn rejection_of(row: &Value, fallback: &str) -> Rejection {
    let rej = row.get("rejection").filter(|r| r.is_object());
    let reason = rej
        .and_then(|r| str_of(r, "reason"))
        .unwrap_or("REJECTED")
        .to_string();
    let description = rej
        .and_then(|r| str_of(r, "description"))
        .or_else(|| str_of(row, "rejection_reason"))
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback)
        .to_string();
    Rejection {
        reason,
        description,
    }
}

/// Our row (by `client_instruction_id`) in a list of `PositionInstruction`s.
fn find_row<'a>(data: Option<&'a Value>, cid: &str) -> Option<&'a Value> {
    data.and_then(Value::as_array)?
        .iter()
        .find(|r| str_of(r, "client_instruction_id") == Some(cid))
}

/// Classifies the POST's answer for our single instruction `cid` (spec "Batch
/// semantics": 200 all SENT, 207 partial, 4xx/5xx all rejected with `data` rows). When in
/// doubt the outcome is **unknown**, never "rejected": a wrong "rejected" invites a second
/// instruction.
pub fn map_response(cid: &str, response: Result<Envelope<Value>, AppError>) -> Mapped {
    match response {
        Ok(env) => {
            let status = env.http_status;
            let api_message = env.error.as_ref().map(|e| e.message.clone());
            match find_row(env.data.as_ref(), cid) {
                Some(row) if str_of(row, "status") == Some("REJECTED") => Mapped::Rejected {
                    rejection: rejection_of(row, api_message.as_deref().unwrap_or(MSG_REJECTED)),
                    row: Some(row.clone()),
                },
                // A 5xx with a body (spec: every row REJECTED): only our REJECTED row is
                // trusted; anything else there is unknown (looked up).
                _ if status >= 500 => {
                    tracing::warn!(
                        status,
                        "5xx instruction answer without our rejected row; outcome unknown"
                    );
                    Mapped::Unknown(AppError::server().with_http_status(status))
                }
                Some(row) if str_of(row, "id").is_some() => Mapped::Accepted { row: row.clone() },
                // Listed without a broker id: can't be sure what it is.
                Some(_) => Mapped::Unknown(AppError::outcome_unknown()),
                None if (200..300).contains(&status) => {
                    tracing::warn!(
                        status,
                        "instruction answer without our row; outcome unknown"
                    );
                    Mapped::Unknown(AppError::outcome_unknown())
                }
                // A definite refusal without our row (malformed request, unknown
                // instrument, conflict…): ClearStreet refused the request as a whole, so
                // nothing was accepted.
                None if REFUSAL_STATUSES.contains(&status) => Mapped::Rejected {
                    rejection: Rejection {
                        reason: format!("HTTP_{status}"),
                        description: api_message.unwrap_or_else(|| MSG_REJECTED.to_string()),
                    },
                    row: None,
                },
                // Any other status (408, 3xx…): we can't tell; look it up.
                None => {
                    tracing::warn!(
                        status,
                        "instruction answer without our row; outcome unknown"
                    );
                    Mapped::Unknown(AppError::outcome_unknown())
                }
            }
        }
        Err(e) => match e.kind {
            ErrorKind::Blocked | ErrorKind::NotConnected => Mapped::NotSent(e),
            ErrorKind::Forbidden => Mapped::Rejected {
                rejection: Rejection {
                    reason: "FORBIDDEN".to_string(),
                    description: MSG_FORBIDDEN.to_string(),
                },
                row: None,
            },
            _ => Mapped::Unknown(e),
        },
    }
}

pub struct InstructionDeps<'a> {
    pub api: &'a dyn ClearStreetApi,
    pub live: &'a LiveTrading,
    pub dialog: Arc<dyn ConfirmDialog>,
    pub db: Arc<Db>,
    /// The selected account when the command started (and its subtype for the dialog).
    pub account: SelectedAccount,
    /// The selected account now; re-read after the dialog closes and right before sending.
    pub current_account: &'a (dyn Fn() -> Option<i64> + Send + Sync),
    /// One instruction at a time per account (shared app state).
    pub in_flight: &'a InstructionsInFlight,
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, AppError> + Send + 'static,
) -> Result<T, AppError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(AppError::from)?
}

/// Writes the outcome to SQLite. Failures are logged only: the instruction already went
/// (or didn't) and the result must still reach the user.
async fn settle(
    db: &Arc<Db>,
    cid: &str,
    status: String,
    broker_id: Option<String>,
    rejection: Option<Rejection>,
    request_id: Option<String>,
) {
    let (db, cid) = (db.clone(), cid.to_string());
    let res = blocking(move || {
        db::settle_instruction(
            &db,
            &cid,
            &status,
            broker_id.as_deref(),
            rejection
                .as_ref()
                .map(|r| (r.reason.as_str(), r.description.as_str())),
            request_id.as_deref(),
        )
    })
    .await;
    if let Err(e) = res {
        tracing::error!(error = %e.message, "couldn't record the instruction outcome");
    }
}

/// `GET …/positions/instructions?instrument_id=…` and our row in it (read-only). `None`
/// when absent or the read failed.
async fn look_up(
    api: &dyn ClearStreetApi,
    account_id: i64,
    instrument_id: &str,
    cid: &str,
) -> Option<Value> {
    let env = api
        .get_json(
            &format!("/v1/accounts/{account_id}/positions/instructions"),
            &[("instrument_id", instrument_id.to_string())],
        )
        .await;
    match env {
        Ok(env) => find_row(env.data.as_ref(), cid).cloned(),
        Err(e) => {
            tracing::warn!(error = %e.message, request_id = ?e.request_id, "instruction lookup failed");
            None
        }
    }
}

/// Remote statuses after which another instruction for the contract is plainly new.
const SETTLED_REMOTE: [&str; 2] = ["REJECTED", "CANCELLED"];

/// The New York day of an RFC 3339 timestamp (`None` if it doesn't parse).
fn new_york_day(ts: &str) -> Option<NaiveDate> {
    DateTime::parse_from_rfc3339(ts)
        .ok()
        .map(|t| new_york_local(t.with_timezone(&Utc)).date())
}

/// The status of an instruction already sent today for `instrument_id` that is still live
/// or unresolved: ClearStreet's (anything but REJECTED / CANCELLED; a row without a
/// readable `created_at` counts) or a local `UNKNOWN` / `PENDING_SEND` row. `None` when
/// there is none or neither could be read (it only adds a warning; it never blocks).
async fn already_sent_today(
    api: &dyn ClearStreetApi,
    db: &Arc<Db>,
    account_id: i64,
    instrument_id: &str,
    today: NaiveDate,
) -> Option<String> {
    let remote = api
        .get_json(
            &format!("/v1/accounts/{account_id}/positions/instructions"),
            &[("instrument_id", instrument_id.to_string())],
        )
        .await;
    match remote {
        Ok(env) => {
            let found = env
                .data
                .as_ref()
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .find(|r| {
                    str_of(r, "instrument_id") == Some(instrument_id)
                        && str_of(r, "status").is_some_and(|s| !SETTLED_REMOTE.contains(&s))
                        && str_of(r, "created_at")
                            .and_then(new_york_day)
                            .is_none_or(|d| d == today)
                })
                .and_then(|r| str_of(r, "status"))
                .map(str::to_owned);
            if found.is_some() {
                return found;
            }
        }
        Err(e) => {
            tracing::warn!(error = %e.message, "couldn't read instructions for the duplicate warning");
        }
    }
    let db = db.clone();
    let local = blocking(move || db::list_instructions(&db, account_id)).await;
    match local {
        Ok(rows) => rows
            .into_iter()
            .find(|r| {
                r.instrument_id == instrument_id
                    && (r.status == INSTRUCTION_UNKNOWN || r.status == INSTRUCTION_PENDING_SEND)
                    && new_york_local(r.created_at).date() == today
            })
            .map(|r| r.status),
        Err(e) => {
            tracing::warn!(error = %e.message, "couldn't read local instructions for the duplicate warning");
            None
        }
    }
}

/// Service behind `submit_option_instruction` (see the module docs for the steps).
pub async fn submit_option_instruction(
    deps: &InstructionDeps<'_>,
    req: &InstructionRequest,
) -> Result<InstructionResult, AppError> {
    let account_id = deps.account.id;
    // N-4: off in Guided mode (the mode the gate holds; SAFETY.md §9.2).
    if deps.live.money_gate().is_guided() {
        return Err(refuse_option_instruction());
    }
    // One instruction at a time per account: a second call (double click, two windows)
    // is refused until this one returns.
    let _slot = deps.in_flight.begin(account_id)?;
    // 1. S-2.
    deps.live.require_on_for(account_id)?;
    // 2. Fields.
    let v = validate_request(req)?;
    // 3. Fresh positions.
    let positions = fetch_positions(deps.api, account_id).await?;
    check_held(&positions, &v)?;

    // 4. S-4: native dialog, warning if this contract already has a live or unresolved
    // instruction today (never blocks).
    let today = new_york_local(Utc::now()).date();
    let warning = already_sent_today(deps.api, &deps.db, account_id, &v.instrument_id, today)
        .await
        .map(|status| already_sent_warning(&status));
    let copy = dialog_copy(deps.account, &v, warning.as_deref());
    let line = summary(&v);
    let confirmed = ask(
        &deps.dialog,
        &copy.title,
        &copy.message,
        &copy.safe_label,
        &copy.confirm_label,
    )
    .await?;
    if !confirmed {
        audit::record(
            &deps.db,
            audit::entry(
                AuditAction::DialogDeclined,
                Some(account_id),
                None,
                vec![],
                format!("{} {SAFE_LABEL}", copy.title),
            ),
            "declined",
            None,
        )
        .await;
        return Err(AppError::cancelled_by_user());
    }
    // Things may have changed while the dialog was open.
    deps.live.require_on_for(account_id)?;
    if (deps.current_account)() != Some(account_id) {
        return Err(AppError::blocked(MSG_ACCOUNT_CHANGED));
    }

    // 5. S-16 audit row, then the PENDING_SEND row (SAFETY.md §5), before anything is sent.
    let cid = new_client_instruction_id();
    let started = audit::start(
        &deps.db,
        audit::entry(
            AuditAction::Instruction,
            Some(account_id),
            None,
            vec![cid.clone()],
            line.clone(),
        ),
    )
    .await?;
    let now = Utc::now();
    let pending = OptionInstructionRow {
        client_instruction_id: cid.clone(),
        account_id,
        instrument_id: v.instrument_id.clone(),
        osi_symbol: v.osi_symbol.clone(),
        instruction_type: type_name(v.kind).to_string(),
        quantity: v.quantity.to_string(),
        status: INSTRUCTION_PENDING_SEND.to_string(),
        broker_instruction_id: None,
        rejection_reason: None,
        rejection_description: None,
        request_id: None,
        created_at: now,
        updated_at: now,
    };
    let db = deps.db.clone();
    if let Err(e) = blocking(move || db::insert_instruction(&db, &pending)).await {
        tracing::error!(error = %e.message, "couldn't record the instruction before sending; nothing sent");
        audit::finish(
            &deps.db,
            started,
            "error",
            None,
            Some(json!({ "notSent": e.message }).to_string()),
        )
        .await;
        return Err(e);
    }

    // 6. One POST (S-12).
    let body = serde_json::to_value(vec![PositionInstructionSubmissionRequest {
        client_instruction_id: Some(cid.clone()),
        instruction_type: v.kind,
        instrument_id: v.instrument_id.clone(),
        quantity: v.quantity,
    }])?;
    tracing::info!(account_id, client_instruction_id = %cid, "sending option instruction");
    let still_allowed = || -> Result<(), AppError> {
        deps.live.require_on_for(account_id)?;
        if (deps.current_account)() != Some(account_id) {
            return Err(AppError::blocked(MSG_ACCOUNT_CHANGED));
        }
        Ok(())
    };
    let response = trading::submit_instructions(deps.api, account_id, body, &still_allowed).await;
    let (http_status, request_id) = match &response {
        Ok(env) => (Some(env.http_status), env.request_id().map(str::to_owned)),
        Err(e) => (e.http_status, e.request_id.clone()),
    };

    // 7. Map and store at once.
    let mut mapped = map_response(&cid, response);
    let mut looked_up = false;
    if let Mapped::Rejected { rejection, .. } = &mapped {
        // The only place this rejection will ever appear: store it now.
        settle(
            &deps.db,
            &cid,
            "REJECTED".to_string(),
            None,
            Some(rejection.clone()),
            request_id.clone(),
        )
        .await;
    }
    if let Mapped::Unknown(cause) = &mapped {
        tracing::warn!(kind = ?cause.kind, request_id = ?cause.request_id, "instruction outcome unknown; looking it up");
        looked_up = true;
        if let Some(row) = look_up(deps.api, account_id, &v.instrument_id, &cid).await {
            mapped = if str_of(&row, "status") == Some("REJECTED") {
                let rejection = rejection_of(&row, MSG_REJECTED);
                settle(
                    &deps.db,
                    &cid,
                    "REJECTED".to_string(),
                    None,
                    Some(rejection.clone()),
                    request_id.clone(),
                )
                .await;
                Mapped::Rejected {
                    rejection,
                    row: Some(row),
                }
            } else {
                Mapped::Accepted { row }
            };
        }
    }

    let (result, outcome, detail) = match mapped {
        Mapped::Accepted { row } => {
            let status = str_of(&row, "status").unwrap_or("OTHER").to_string();
            let broker_id = str_of(&row, "id").map(str::to_owned);
            settle(
                &deps.db,
                &cid,
                status.clone(),
                broker_id.clone(),
                None,
                request_id.clone(),
            )
            .await;
            let detail = json!({ "httpStatus": http_status, "status": status, "brokerId": broker_id, "lookedUp": looked_up });
            (
                InstructionResult {
                    status: InstructionStatus::Accepted,
                    client_instruction_id: cid.clone(),
                    instruction: Some(row),
                    rejection: None,
                    request_id: request_id.clone(),
                },
                "ok",
                detail,
            )
        }
        Mapped::Rejected { rejection, row } => {
            let detail = json!({ "httpStatus": http_status, "reason": rejection.reason, "lookedUp": looked_up });
            (
                InstructionResult {
                    status: InstructionStatus::Rejected,
                    client_instruction_id: cid.clone(),
                    instruction: row,
                    rejection: Some(rejection),
                    request_id: request_id.clone(),
                },
                "rejected",
                detail,
            )
        }
        Mapped::NotSent(err) => {
            tracing::warn!(reason = %err.message, "instruction not sent");
            let db = deps.db.clone();
            let id = cid.clone();
            if let Err(e) = blocking(move || db::delete_unsent_instruction(&db, &id)).await {
                tracing::error!(error = %e.message, "couldn't remove the unsent instruction row");
            }
            audit::finish(
                &deps.db,
                started,
                "rejected",
                None,
                Some(json!({ "notSent": err.message }).to_string()),
            )
            .await;
            return Err(err);
        }
        Mapped::Unknown(cause) => {
            settle(
                &deps.db,
                &cid,
                INSTRUCTION_UNKNOWN.to_string(),
                None,
                None,
                request_id.clone(),
            )
            .await;
            let detail =
                json!({ "httpStatus": http_status, "kind": cause.kind, "lookedUp": looked_up });
            (
                InstructionResult {
                    status: InstructionStatus::Unknown,
                    client_instruction_id: cid.clone(),
                    instruction: None,
                    rejection: None,
                    request_id: request_id.clone(),
                },
                "unknown",
                detail,
            )
        }
    };
    audit::finish(
        &deps.db,
        started,
        outcome,
        request_id,
        Some(detail.to_string()),
    )
    .await;
    tracing::info!(account_id, client_instruction_id = %cid, outcome, "instruction finished");
    Ok(result)
}

/// IPC.md `LocalInstruction`: a `REJECTED` or `UNKNOWN` row kept only in SQLite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalInstruction {
    pub client_instruction_id: String,
    pub instrument_id: String,
    /// Exact, padded OSI symbol.
    pub osi_symbol: String,
    pub instruction_type: String,
    pub quantity: String,
    /// `REJECTED` | `UNKNOWN`.
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rejection_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rejection_description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl From<OptionInstructionRow> for LocalInstruction {
    fn from(r: OptionInstructionRow) -> Self {
        Self {
            client_instruction_id: r.client_instruction_id,
            instrument_id: r.instrument_id,
            osi_symbol: r.osi_symbol,
            instruction_type: r.instruction_type,
            quantity: r.quantity,
            status: r.status,
            rejection_reason: r.rejection_reason,
            rejection_description: r.rejection_description,
            request_id: r.request_id,
            created_at: r.created_at,
            updated_at: r.updated_at,
        }
    }
}

/// IPC.md `list_option_instructions` result.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstructionList {
    /// `PositionInstruction[]` as ClearStreet returned them.
    pub remote: Vec<Value>,
    /// Local `REJECTED` / `UNKNOWN` rows that ClearStreet doesn't list, newest first.
    pub local_rejected: Vec<LocalInstruction>,
}

/// Service behind `list_option_instructions`. An `UNKNOWN` row that now shows up in
/// ClearStreet's list takes its status there (and leaves the local list).
pub async fn list_option_instructions(
    api: &dyn ClearStreetApi,
    db: &Arc<Db>,
    account_id: i64,
) -> Result<InstructionList, AppError> {
    let env = api
        .get_json(
            &format!("/v1/accounts/{account_id}/positions/instructions"),
            &[],
        )
        .await?;
    let remote: Vec<Value> = match env.data {
        Some(Value::Array(rows)) => rows,
        _ => vec![],
    };
    let local = {
        let db = db.clone();
        blocking(move || db::list_instructions(&db, account_id)).await?
    };
    let listed: HashSet<&str> = remote
        .iter()
        .filter_map(|r| str_of(r, "client_instruction_id"))
        .collect();
    let mut local_rejected = Vec::new();
    for row in local {
        let shown = row.status == "REJECTED" || row.status == INSTRUCTION_UNKNOWN;
        if !shown {
            continue;
        }
        if listed.contains(row.client_instruction_id.as_str()) {
            if row.status == INSTRUCTION_UNKNOWN
                && let Some(r) = remote.iter().find(|r| {
                    str_of(r, "client_instruction_id") == Some(row.client_instruction_id.as_str())
                })
            {
                let status = str_of(r, "status").unwrap_or("OTHER").to_string();
                let broker_id = str_of(r, "id").map(str::to_owned);
                settle(
                    db,
                    &row.client_instruction_id,
                    status,
                    broker_id,
                    None,
                    None,
                )
                .await;
            }
            continue;
        }
        local_rejected.push(LocalInstruction::from(row));
    }
    Ok(InstructionList {
        remote,
        local_rejected,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clearstreet::models::AccountSubtype;
    use crate::safety::dialog::fake::FakeDialog;
    use crate::safety::live::test_support::{MARGIN, connected, live, turn_on};
    use crate::testing::fake_api::{
        ACCOUNT, FakeApi, InstructionBehaviour, instruction_row, option_position,
    };
    use reqwest::Method;
    use std::sync::Mutex;

    const OSI: &str = "AAPL  270115C00200000";
    const OPT_ID: &str = "3f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5d";

    fn req(kind: &str, qty: &str) -> InstructionRequest {
        InstructionRequest {
            instrument_id: OPT_ID.into(),
            osi_symbol: OSI.into(),
            instruction_type: kind.into(),
            quantity: qty.into(),
        }
    }

    fn held(qty: &str) -> FakeApi {
        FakeApi::new().with_positions(vec![option_position(OSI, OPT_ID, qty, true)])
    }

    /// M1: long rows whose quantities overflow when summed (API data) are a validation
    /// error, never a panic. Nothing is sent either way (check_held runs before).
    #[test]
    fn m1_held_sum_that_overflows_is_an_error_not_a_panic() {
        let huge = Decimal::MAX.to_string();
        let positions: Vec<Position> = [
            option_position(OSI, OPT_ID, &huge, true),
            option_position(OSI, OPT_ID, &huge, true),
        ]
        .into_iter()
        .map(|v| serde_json::from_value(v).expect("position"))
        .collect();
        let v = ValidInstruction {
            instrument_id: OPT_ID.into(),
            osi_symbol: OSI.into(),
            kind: PositionInstructionType::Exercise,
            quantity: Decimal::ONE,
        };
        let err = check_held(&positions, &v).expect_err("overflow");
        assert_eq!(err.kind, ErrorKind::Validation);
        assert_eq!(err.message, checked::MSG_TOO_LARGE);
    }

    struct Harness {
        api: FakeApi,
        live: Arc<LiveTrading>,
        db: Arc<Db>,
        account_now: Mutex<Option<i64>>,
        in_flight: InstructionsInFlight,
    }

    impl Harness {
        async fn new(api: FakeApi, live_on: bool) -> Self {
            let (live, _) = live();
            if live_on {
                turn_on(&live).await;
            } else {
                live.observe_session(&connected(MARGIN.id));
            }
            Self {
                api,
                live,
                db: Arc::new(Db::open_in_memory().expect("db")),
                account_now: Mutex::new(Some(ACCOUNT)),
                in_flight: InstructionsInFlight::new(),
            }
        }

        async fn submit(
            &self,
            dialog: Arc<dyn ConfirmDialog>,
            r: &InstructionRequest,
        ) -> Result<InstructionResult, AppError> {
            let current = || *self.account_now.lock().expect("lock");
            submit_option_instruction(
                &InstructionDeps {
                    api: &self.api,
                    live: &self.live,
                    dialog,
                    db: self.db.clone(),
                    account: MARGIN,
                    current_account: &current,
                    in_flight: &self.in_flight,
                },
                r,
            )
            .await
        }

        fn rows(&self) -> Vec<OptionInstructionRow> {
            db::list_instructions(&self.db, ACCOUNT).expect("rows")
        }

        fn audit(&self) -> Vec<(String, Option<String>)> {
            db::audit_rows(&self.db)
        }

        /// The outcome lookups: instruction-list GETs made after the POST (the one before
        /// the dialog is the duplicate-warning read).
        fn lookups(&self) -> Vec<crate::testing::fake_api::RecordedCall> {
            let calls = self.api.calls();
            let post = calls
                .iter()
                .position(|c| c.method == Method::POST)
                .unwrap_or(calls.len());
            calls
                .into_iter()
                .skip(post)
                .filter(|c| c.method == Method::GET && c.path.ends_with("/positions/instructions"))
                .collect()
        }
    }

    fn yes() -> Arc<FakeDialog> {
        Arc::new(FakeDialog::answers([true]))
    }

    #[tokio::test]
    async fn s1_instruction_goes_through_trading_with_a_guard_and_client_id() {
        let h = Harness::new(held("2"), true).await;
        let out = h.submit(yes(), &req("EXERCISE", "2")).await.expect("sent");
        assert_eq!(out.status, InstructionStatus::Accepted);
        let calls = h.api.instruction_submits();
        assert_eq!(calls.len(), 1);
        assert!(calls[0].guarded, "TradingGuard attached");
        assert_eq!(calls[0].path, "/v1/accounts/19816/positions/instructions");
        assert_eq!(calls[0].timeout, Some(trading::INSTRUCTION_TIMEOUT));
        // S-11: ipi-<uuidv7>, sent as client_instruction_id; OSI never trimmed.
        let body = calls[0].body.clone().expect("body");
        let cid = body[0]["client_instruction_id"].as_str().expect("cid");
        assert!(cid.starts_with("ipi-") && cid.len() == 40, "{cid}");
        assert!(Uuid::try_parse(&cid[4..]).is_ok_and(|u| u.get_version_num() == 7));
        assert_eq!(out.client_instruction_id, cid);
        assert_eq!(
            body,
            json!([{ "client_instruction_id": cid, "instruction_type": "EXERCISE",
                     "instrument_id": OPT_ID, "quantity": "2" }])
        );
    }

    #[tokio::test]
    async fn accepted_is_stored_with_broker_id_and_audited() {
        let h = Harness::new(held("2"), true).await;
        let out = h
            .submit(yes(), &req("DO_NOT_EXERCISE", "1"))
            .await
            .expect("sent");
        assert_eq!(out.status, InstructionStatus::Accepted);
        let row = out.instruction.expect("row");
        assert_eq!(row["status"], "SENT");
        assert_eq!(out.request_id.as_deref(), Some("rid-fake"));
        let rows = h.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].status, "SENT");
        assert_eq!(rows[0].osi_symbol, OSI);
        assert_eq!(rows[0].instruction_type, "DO_NOT_EXERCISE");
        assert_eq!(
            rows[0].broker_instruction_id.as_deref(),
            Some(format!("broker-{}", out.client_instruction_id).as_str())
        );
        assert_eq!(rows[0].request_id.as_deref(), Some("rid-fake"));
        assert_eq!(
            h.audit(),
            vec![("instruction".to_string(), Some("ok".to_string()))]
        );
    }

    #[tokio::test]
    async fn rejected_is_returned_and_stored_immediately() {
        let api = held("2").on_instruction(InstructionBehaviour::Reject {
            status: 409,
            reason: "DUPLICATE_INSTRUCTION",
            description: "Duplicate exercise instruction; existing_id=abc",
        });
        let h = Harness::new(api, true).await;
        let out = h
            .submit(yes(), &req("EXERCISE", "2"))
            .await
            .expect("answered");
        assert_eq!(out.status, InstructionStatus::Rejected);
        assert_eq!(
            out.rejection,
            Some(Rejection {
                reason: "DUPLICATE_INSTRUCTION".into(),
                description: "Duplicate exercise instruction; existing_id=abc".into(),
            })
        );
        let rows = h.rows();
        assert_eq!(rows[0].status, "REJECTED");
        assert_eq!(
            rows[0].rejection_reason.as_deref(),
            Some("DUPLICATE_INSTRUCTION")
        );
        assert_eq!(
            rows[0].rejection_description.as_deref(),
            Some("Duplicate exercise instruction; existing_id=abc")
        );
        // Never retried, never looked up (the answer was clear).
        assert_eq!(h.api.instruction_submits().len(), 1);
        assert!(h.lookups().is_empty());
        assert_eq!(
            h.audit(),
            vec![("instruction".to_string(), Some("rejected".to_string()))]
        );
        // The list shows it although ClearStreet doesn't.
        let list = list_option_instructions(&h.api, &h.db, ACCOUNT)
            .await
            .expect("list");
        assert!(list.remote.is_empty());
        assert_eq!(list.local_rejected.len(), 1);
        assert_eq!(list.local_rejected[0].status, "REJECTED");
        assert_eq!(list.local_rejected[0].osi_symbol, OSI);
    }

    #[tokio::test]
    async fn s12_instruction_timeout_not_found_is_unknown_no_retry() {
        let api = held("2").on_instruction(InstructionBehaviour::Timeout { stored: false });
        let h = Harness::new(api, true).await;
        let out = h
            .submit(yes(), &req("EXERCISE", "2"))
            .await
            .expect("answered");
        assert_eq!(out.status, InstructionStatus::Unknown);
        assert_eq!(h.api.instruction_submits().len(), 1, "POST exactly once");
        let lookups = h.lookups();
        assert_eq!(lookups.len(), 1);
        assert_eq!(
            lookups[0].query,
            vec![("instrument_id".to_string(), OPT_ID.to_string())]
        );
        assert_eq!(h.rows()[0].status, INSTRUCTION_UNKNOWN);
        assert_eq!(
            h.audit(),
            vec![("instruction".to_string(), Some("unknown".to_string()))]
        );
        let list = list_option_instructions(&h.api, &h.db, ACCOUNT)
            .await
            .expect("list");
        assert_eq!(list.local_rejected[0].status, INSTRUCTION_UNKNOWN);
    }

    #[tokio::test]
    async fn s12_instruction_timeout_found_by_lookup_is_accepted() {
        let api = held("2").on_instruction(InstructionBehaviour::Timeout { stored: true });
        let h = Harness::new(api, true).await;
        let out = h
            .submit(yes(), &req("EXERCISE", "2"))
            .await
            .expect("answered");
        assert_eq!(out.status, InstructionStatus::Accepted);
        assert_eq!(h.api.instruction_submits().len(), 1, "POST exactly once");
        assert_eq!(h.rows()[0].status, "SENT");
    }

    #[tokio::test]
    async fn s12_timeout_with_failed_lookup_is_unknown() {
        let api = held("2")
            .on_instruction(InstructionBehaviour::Err(AppError::server()))
            .instruction_list_error(AppError::network("down"));
        let h = Harness::new(api, true).await;
        let out = h
            .submit(yes(), &req("EXERCISE", "1"))
            .await
            .expect("answered");
        assert_eq!(out.status, InstructionStatus::Unknown);
        assert_eq!(h.api.instruction_submits().len(), 1);
    }

    #[tokio::test]
    async fn unknown_row_later_listed_takes_its_remote_status() {
        let api = held("2").on_instruction(InstructionBehaviour::Timeout { stored: false });
        let h = Harness::new(api, true).await;
        let out = h
            .submit(yes(), &req("EXERCISE", "2"))
            .await
            .expect("answered");
        assert_eq!(out.status, InstructionStatus::Unknown);
        // ClearStreet's list now shows it.
        let api = FakeApi::new().with_broker_instructions(vec![instruction_row(
            &json!({ "client_instruction_id": out.client_instruction_id,
                     "instruction_type": "EXERCISE", "instrument_id": OPT_ID, "quantity": "2" }),
            "ACCEPTED",
        )]);
        let list = list_option_instructions(&api, &h.db, ACCOUNT)
            .await
            .expect("list");
        assert_eq!(list.remote.len(), 1);
        assert!(list.local_rejected.is_empty());
        assert_eq!(h.rows()[0].status, "ACCEPTED");
    }

    #[tokio::test]
    async fn s2_instruction_blocked_when_live_off() {
        let h = Harness::new(held("2"), false).await;
        let dialog = yes();
        let err = h
            .submit(dialog.clone(), &req("EXERCISE", "1"))
            .await
            .expect_err("live off");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, "Turn on live trading to submit.");
        assert!(dialog.shown.lock().expect("lock").is_empty(), "no dialog");
        assert!(h.api.calls().is_empty(), "nothing read or sent");
        assert!(h.rows().is_empty());
    }

    #[tokio::test]
    async fn n9_practice_blocks_option_instruction() {
        use crate::mode::Money;
        use crate::safety::money::PRACTICE_MONEY_MESSAGE;
        let h = Harness::new(held("2"), true).await;
        h.live.money_gate().set(Money::Practice);
        let dialog = yes();
        let err = h
            .submit(dialog.clone(), &req("EXERCISE", "1"))
            .await
            .expect_err("practice");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, PRACTICE_MONEY_MESSAGE);
        assert!(dialog.shown.lock().expect("lock").is_empty(), "no dialog");
        assert!(h.api.calls().is_empty(), "nothing read or sent");
        assert!(h.rows().is_empty());
    }

    /// N-4 (N3-02): Guided mode refuses an option instruction before anything else: no
    /// read, no dialog, no row, nothing sent; even with live trading on.
    #[tokio::test]
    async fn n4_guided_refuses_option_instruction() {
        use crate::mode::Mode;
        let h = Harness::new(held("2"), true).await;
        h.live.money_gate().set_mode(Mode::Guided);
        let dialog = yes();
        let err = h
            .submit(dialog.clone(), &req("EXERCISE", "1"))
            .await
            .expect_err("guided");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(
            err.message,
            "Option instructions are off in Guided mode. Switch to Pro mode to use them."
        );
        assert!(dialog.shown.lock().expect("lock").is_empty(), "no dialog");
        assert!(h.api.calls().is_empty(), "nothing read or sent");
        assert!(h.api.instruction_submits().is_empty());
        assert!(h.rows().is_empty());
        assert!(h.audit().is_empty());
    }

    /// N-4: Pro mode is today's gate: the same request is read, confirmed and sent once.
    #[tokio::test]
    async fn n4_pro_mode_instruction_unchanged() {
        use crate::mode::Mode;
        let h = Harness::new(held("2"), true).await;
        h.live.money_gate().set_mode(Mode::Pro);
        let dialog = yes();
        h.submit(dialog.clone(), &req("EXERCISE", "1"))
            .await
            .expect("sent in Pro mode");
        assert_eq!(dialog.shown.lock().expect("lock").len(), 1);
        let sent = h.api.instruction_submits();
        assert_eq!(sent.len(), 1);
        assert!(sent[0].guarded, "TradingGuard attached");
    }

    #[tokio::test]
    async fn s4_instruction_dialog_copy_and_confirm() {
        let h = Harness::new(held("3"), true).await;
        let dialog = yes();
        h.submit(dialog.clone(), &req("CONTRARY_EXERCISE", "2"))
            .await
            .expect("sent");
        let shown = dialog.shown.lock().expect("lock").clone();
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].0, "Contrary exercise 2 contracts?");
        assert_eq!(
            shown[0].1,
            format!(
                "Account Margin \u{2022}\u{2022}\u{2022}\u{2022}9816\n\n{OSI}\nQuantity 2\n\n{DIALOG_FOOTER}"
            )
        );
    }

    #[tokio::test]
    async fn s4_instruction_safe_button_sends_nothing() {
        let h = Harness::new(held("2"), true).await;
        let err = h
            .submit(
                Arc::new(FakeDialog::answers([false])),
                &req("EXERCISE", "1"),
            )
            .await
            .expect_err("declined");
        assert_eq!(err.kind, ErrorKind::CancelledByUser);
        assert!(h.api.instruction_submits().is_empty());
        assert!(h.rows().is_empty(), "no pending row");
        assert_eq!(
            h.audit(),
            vec![("dialog_declined".to_string(), Some("declined".to_string()))]
        );
    }

    #[tokio::test]
    async fn s4_live_off_or_account_switch_during_dialog_sends_nothing() {
        struct Then<F: Fn() + Send + Sync>(F);
        impl<F: Fn() + Send + Sync> ConfirmDialog for Then<F> {
            fn confirm(&self, _: &str, _: &str, _: &str, _: &str) -> bool {
                (self.0)();
                true
            }
        }
        let h = Harness::new(held("2"), true).await;
        let live = h.live.clone();
        let err = h
            .submit(
                Arc::new(Then(move || {
                    live.turn_off();
                })),
                &req("EXERCISE", "1"),
            )
            .await
            .expect_err("live went off");
        assert_eq!(err.kind, ErrorKind::Blocked);

        let h = Arc::new(Harness::new(held("2"), true).await);
        let h2 = h.clone();
        let err = h
            .submit(
                Arc::new(Then(move || {
                    *h2.account_now.lock().expect("lock") = Some(22070);
                })),
                &req("EXERCISE", "1"),
            )
            .await
            .expect_err("account switched");
        assert_eq!(err.message, MSG_ACCOUNT_CHANGED);
        assert!(h.api.instruction_submits().is_empty());
        assert!(h.rows().is_empty());
    }

    #[tokio::test]
    async fn s12_change_just_before_send_is_not_sent_and_row_removed() {
        let live_cell: Arc<std::sync::OnceLock<Arc<LiveTrading>>> =
            Arc::new(std::sync::OnceLock::new());
        let cell = live_cell.clone();
        let api = held("2").before_guarded_send(Box::new(move || {
            if let Some(l) = cell.get() {
                l.turn_off();
            }
        }));
        let h = Harness::new(api, true).await;
        let _ = live_cell.set(h.live.clone());
        let err = h
            .submit(yes(), &req("EXERCISE", "1"))
            .await
            .expect_err("refused before sending");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert!(h.api.instruction_submits().is_empty(), "never left the app");
        assert!(h.rows().is_empty(), "pending row removed");
        assert_eq!(
            h.audit(),
            vec![("instruction".to_string(), Some("rejected".to_string()))]
        );
    }

    #[tokio::test]
    async fn quantity_above_held_is_a_validation_error() {
        let h = Harness::new(held("2"), true).await;
        let dialog = yes();
        let err = h
            .submit(dialog.clone(), &req("EXERCISE", "3"))
            .await
            .expect_err("too many");
        assert_eq!(err.kind, ErrorKind::Validation);
        assert_eq!(
            err.details
                .and_then(|d| d.get("quantity").cloned())
                .as_deref(),
            Some("You hold 2 contracts available to instruct. Enter 2 or fewer.")
        );
        assert!(dialog.shown.lock().expect("lock").is_empty());
        assert!(h.api.instruction_submits().is_empty());
    }

    #[tokio::test]
    async fn contrary_exercise_is_limited_to_held_too() {
        let h = Harness::new(held("1"), true).await;
        let err = h
            .submit(yes(), &req("CONTRARY_EXERCISE", "2"))
            .await
            .expect_err("too many");
        assert_eq!(err.kind, ErrorKind::Validation);
        assert!(h.api.instruction_submits().is_empty());
    }

    #[tokio::test]
    async fn not_held_wrong_symbol_or_short_is_blocked() {
        // Not held at all.
        let h = Harness::new(FakeApi::new(), true).await;
        let err = h
            .submit(yes(), &req("EXERCISE", "1"))
            .await
            .expect_err("not held");
        assert_eq!(err.message, MSG_NOT_HELD);
        assert!(h.api.instruction_submits().is_empty());

        // The symbol must match byte for byte (a trimmed OSI is refused).
        let h = Harness::new(held("2"), true).await;
        let mut r = req("EXERCISE", "1");
        r.osi_symbol = "AAPL 270115C00200000".into();
        let err = h.submit(yes(), &r).await.expect_err("mismatch");
        assert_eq!(err.message, MSG_SYMBOL_MISMATCH);

        // Short positions can't be instructed.
        let api = FakeApi::new().with_positions(vec![option_position(OSI, OPT_ID, "-2", false)]);
        let h = Harness::new(api, true).await;
        let err = h
            .submit(yes(), &req("EXERCISE", "1"))
            .await
            .expect_err("short");
        assert_eq!(err.message, MSG_NOT_LONG);
        assert!(h.api.instruction_submits().is_empty());
    }

    #[test]
    fn validation_collects_every_field_error() {
        let bad = InstructionRequest {
            instrument_id: "not-a-uuid".into(),
            osi_symbol: String::new(),
            instruction_type: "EXPLODE".into(),
            quantity: "0".into(),
        };
        let err = validate_request(&bad).expect_err("bad");
        let d = err.details.expect("details");
        assert_eq!(
            d.get("instrumentId").map(String::as_str),
            Some(ERR_CONTRACT)
        );
        assert_eq!(d.get("osiSymbol").map(String::as_str), Some(ERR_CONTRACT));
        assert_eq!(d.get("instructionType").map(String::as_str), Some(ERR_TYPE));
        assert_eq!(
            d.get("quantity").map(String::as_str),
            Some(ERR_QTY_POSITIVE)
        );
        let frac = validate_request(&req("EXERCISE", "1.5")).expect_err("fractional");
        assert_eq!(
            frac.details
                .and_then(|d| d.get("quantity").cloned())
                .as_deref(),
            Some(ERR_QTY_WHOLE)
        );
        let ok = validate_request(&req("EXERCISE", "2.00")).expect("ok");
        assert_eq!(ok.quantity.to_string(), "2");
        assert_eq!(ok.osi_symbol, OSI, "kept exactly");
    }

    fn envelope(status: u16, body: Value) -> Envelope<Value> {
        let mut e: Envelope<Value> = serde_json::from_value(body).expect("envelope");
        e.http_status = status;
        e
    }

    #[test]
    fn mapping_follows_the_spec_batch_semantics() {
        let row = |status: &str| json!({ "id": "b1", "client_instruction_id": "ipi-1", "status": status, "rejection_reason": "Nope" });
        // 200 SENT.
        assert!(matches!(
            map_response(
                "ipi-1",
                Ok(envelope(
                    200,
                    json!({ "data": [row("SENT")], "metadata": { "request_id": "r" } })
                ))
            ),
            Mapped::Accepted { .. }
        ));
        // 400 with a REJECTED row (DNE outside expiry), rejection_reason only.
        match map_response(
            "ipi-1",
            Ok(envelope(
                400,
                json!({ "data": [row("REJECTED")], "error": { "code": 400, "message": "DNE" }, "metadata": { "request_id": "r" } }),
            )),
        ) {
            Mapped::Rejected { rejection, .. } => {
                assert_eq!(rejection.reason, "REJECTED");
                assert_eq!(rejection.description, "Nope");
            }
            other => panic!("{other:?}"),
        }
        // 2xx without our row → unknown.
        assert!(matches!(
            map_response(
                "ipi-1",
                Ok(envelope(
                    200,
                    json!({ "data": [], "metadata": { "request_id": "r" } })
                ))
            ),
            Mapped::Unknown(_)
        ));
        // 404 without data → rejected with the API message.
        match map_response(
            "ipi-1",
            Ok(envelope(
                404,
                json!({ "error": { "code": 404, "message": "Instrument not found" }, "metadata": { "request_id": "r" } }),
            )),
        ) {
            Mapped::Rejected { rejection, .. } => {
                assert_eq!(rejection.reason, "HTTP_404");
                assert_eq!(rejection.description, "Instrument not found");
            }
            other => panic!("{other:?}"),
        }
        // Errors.
        assert!(matches!(
            map_response("ipi-1", Err(AppError::forbidden("x"))),
            Mapped::Rejected { .. }
        ));
        assert!(matches!(
            map_response("ipi-1", Err(AppError::blocked("paused"))),
            Mapped::NotSent(_)
        ));
        for e in [
            AppError::network("timeout"),
            AppError::server(),
            AppError::unauthorized(),
            AppError::rate_limited(),
        ] {
            assert!(matches!(map_response("ipi-1", Err(e)), Mapped::Unknown(_)));
        }
    }

    #[test]
    fn mapping_only_definite_refusals_without_our_row_are_rejected() {
        let no_row = |status: u16| {
            map_response(
                "ipi-1",
                Ok(envelope(
                    status,
                    json!({ "error": { "code": status, "message": "x" }, "metadata": { "request_id": "r" } }),
                )),
            )
        };
        for status in [400, 403, 404, 409, 422] {
            assert!(
                matches!(no_row(status), Mapped::Rejected { .. }),
                "{status}"
            );
        }
        for status in [408, 410, 418, 425, 451, 302] {
            assert!(matches!(no_row(status), Mapped::Unknown(_)), "{status}");
        }
        // A 5xx body: our REJECTED row → rejected; a SENT row or no row → unknown.
        let row = |status: &str| json!({ "id": "b1", "client_instruction_id": "ipi-1", "status": status, "rejection_reason": "Busy" });
        let five = |data: Value| {
            map_response(
                "ipi-1",
                Ok(envelope(
                    500,
                    json!({ "data": data, "error": { "code": 500, "message": "Internal" }, "metadata": { "request_id": "r" } }),
                )),
            )
        };
        match five(json!([row("REJECTED")])) {
            Mapped::Rejected { rejection, .. } => assert_eq!(rejection.description, "Busy"),
            other => panic!("{other:?}"),
        }
        assert!(matches!(five(json!([row("SENT")])), Mapped::Unknown(_)));
        assert!(matches!(five(json!([])), Mapped::Unknown(_)));
    }

    #[tokio::test]
    async fn s12_instruction_500_with_our_rejected_row_is_rejected_and_stored() {
        let api = held("2").on_instruction(InstructionBehaviour::Reject {
            status: 500,
            reason: "INTERNAL_ERROR",
            description: "Exercise service unavailable",
        });
        let h = Harness::new(api, true).await;
        let out = h
            .submit(yes(), &req("EXERCISE", "2"))
            .await
            .expect("answered");
        assert_eq!(out.status, InstructionStatus::Rejected);
        assert_eq!(
            out.rejection.as_ref().map(|r| r.reason.as_str()),
            Some("INTERNAL_ERROR")
        );
        let rows = h.rows();
        assert_eq!(rows[0].status, "REJECTED");
        assert_eq!(
            rows[0].rejection_description.as_deref(),
            Some("Exercise service unavailable")
        );
        // One POST, no lookup: the answer was clear.
        assert_eq!(h.api.instruction_submits().len(), 1);
        assert!(h.lookups().is_empty());
        assert_eq!(
            h.audit(),
            vec![("instruction".to_string(), Some("rejected".to_string()))]
        );
    }

    #[tokio::test]
    async fn s12_instruction_503_unparseable_is_unknown_no_retry() {
        let api = held("2").on_instruction(InstructionBehaviour::ServerUnparseable(503));
        let h = Harness::new(api, true).await;
        let out = h
            .submit(yes(), &req("EXERCISE", "2"))
            .await
            .expect("answered");
        assert_eq!(out.status, InstructionStatus::Unknown);
        assert_eq!(h.rows()[0].status, INSTRUCTION_UNKNOWN);
        assert_eq!(h.api.instruction_submits().len(), 1, "never retried");
        assert_eq!(h.lookups().len(), 1, "looked up once");
    }

    #[tokio::test]
    async fn s12_instruction_408_without_row_is_looked_up_not_rejected() {
        let api = held("2").on_instruction(InstructionBehaviour::Reply(
            408,
            json!({ "error": { "code": 408, "message": "Request timeout" }, "metadata": { "request_id": "r" } }),
        ));
        let h = Harness::new(api, true).await;
        let out = h
            .submit(yes(), &req("EXERCISE", "2"))
            .await
            .expect("answered");
        assert_eq!(out.status, InstructionStatus::Unknown);
        assert_eq!(h.api.instruction_submits().len(), 1);
        assert_eq!(h.lookups().len(), 1);
    }

    #[test]
    fn result_json_matches_ipc_md() {
        let r = InstructionResult {
            status: InstructionStatus::Rejected,
            client_instruction_id: "ipi-1".into(),
            instruction: None,
            rejection: Some(Rejection {
                reason: "INSUFFICIENT_POSITION".into(),
                description: "Too many".into(),
            }),
            request_id: None,
        };
        assert_eq!(
            serde_json::to_value(r).expect("json"),
            json!({ "status": "rejected", "clientInstructionId": "ipi-1",
                    "rejection": { "reason": "INSUFFICIENT_POSITION", "description": "Too many" } })
        );
        let req: InstructionRequest = serde_json::from_value(json!({
            "instrumentId": OPT_ID, "osiSymbol": OSI, "instructionType": "EXERCISE", "quantity": "1"
        }))
        .expect("req");
        assert_eq!(req.osi_symbol, OSI);
    }

    #[test]
    fn dialog_copy_singular_and_cash_account() {
        let v = validate_request(&req("EXERCISE", "1")).expect("ok");
        let copy = dialog_copy(
            SelectedAccount {
                id: 22070,
                subtype: Some(AccountSubtype::Cash),
            },
            &v,
            None,
        );
        assert_eq!(copy.title, "Exercise 1 contract?");
        assert!(
            copy.message
                .starts_with("Account Cash \u{2022}\u{2022}\u{2022}\u{2022}2070\n\n")
        );
        assert_eq!(copy.safe_label, "Cancel");
        assert_eq!(copy.confirm_label, "Send instruction");
        assert_eq!(summary(&v), format!("EXERCISE 1 {OSI}"));
    }

    // --- One at a time, and the duplicate warning -----------------------------------------

    /// A native dialog that stays open until `release` gets a message (or 5 s pass).
    struct HeldOpen {
        release: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
        shown: std::sync::atomic::AtomicUsize,
    }

    impl ConfirmDialog for HeldOpen {
        fn confirm(&self, _: &str, _: &str, _: &str, _: &str) -> bool {
            self.shown.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let rx = self.release.lock().expect("lock");
            rx.recv_timeout(std::time::Duration::from_secs(5)).is_ok()
        }
    }

    #[tokio::test]
    async fn second_instruction_while_one_is_in_progress_is_blocked() {
        let h = Harness::new(held("2"), true).await;
        let (tx, rx) = std::sync::mpsc::channel();
        let dialog = Arc::new(HeldOpen {
            release: std::sync::Mutex::new(rx),
            shown: std::sync::atomic::AtomicUsize::new(0),
        });
        let r = req("EXERCISE", "1");
        let first = h.submit(dialog.clone(), &r);
        let second = async {
            let r = h.submit(dialog.clone(), &req("EXERCISE", "1")).await;
            tx.send(()).expect("release the first dialog");
            r
        };
        let (first, second) = tokio::join!(first, second);
        let err = second.expect_err("second refused");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, MSG_IN_FLIGHT);
        assert_eq!(
            first.expect("first sent").status,
            InstructionStatus::Accepted
        );
        assert_eq!(
            dialog.shown.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "only one dialog"
        );
        assert_eq!(h.api.instruction_submits().len(), 1, "only one POST");
        // Released when the first returned: the next one goes through.
        assert!(!h.in_flight.is_busy(ACCOUNT));
        h.submit(yes(), &req("EXERCISE", "1"))
            .await
            .expect("after the first");
        assert_eq!(h.api.instruction_submits().len(), 2);
    }

    #[tokio::test]
    async fn in_flight_slot_is_per_account_and_released_on_error() {
        let flight = InstructionsInFlight::new();
        let a = flight.begin(1).expect("account 1");
        let _b = flight.begin(2).expect("another account is independent");
        assert_eq!(
            flight.begin(1).err().map(|e| e.message),
            Some(MSG_IN_FLIGHT.into())
        );
        drop(a);
        flight.begin(1).expect("free again");

        // An early refusal (live trading off) releases the slot too.
        let h = Harness::new(held("2"), false).await;
        h.submit(yes(), &req("EXERCISE", "1"))
            .await
            .expect_err("live off");
        assert!(!h.in_flight.is_busy(ACCOUNT));
    }

    fn broker_row(status: &str, created_at: &str) -> Value {
        let mut row = instruction_row(
            &json!({ "client_instruction_id": "ipi-old", "instruction_type": "EXERCISE",
                     "instrument_id": OPT_ID, "quantity": "1" }),
            status,
        );
        row["created_at"] = json!(created_at);
        row
    }

    #[tokio::test]
    async fn dialog_warns_about_an_instruction_already_sent_today() {
        let now = Utc::now().to_rfc3339();
        let yesterday = (Utc::now() - chrono::Duration::days(2)).to_rfc3339();
        let cases: [(Vec<Value>, Option<&str>); 6] = [
            (vec![broker_row("SENT", &now)], Some("SENT")),
            (vec![broker_row("ACCEPTED", &now)], Some("ACCEPTED")),
            (
                vec![broker_row("CANCEL_REQUESTED", &now)],
                Some("CANCEL_REQUESTED"),
            ),
            (vec![broker_row("REJECTED", &now)], None),
            (vec![broker_row("CANCELLED", &now)], None),
            (vec![broker_row("SENT", &yesterday)], None),
        ];
        for (rows, warned) in cases {
            let h = Harness::new(held("2").with_broker_instructions(rows), true).await;
            let dialog = yes();
            h.submit(dialog.clone(), &req("EXERCISE", "1"))
                .await
                .expect("sent (the warning never blocks)");
            let shown = dialog.shown.lock().expect("lock").clone();
            let message = &shown[0].1;
            match warned {
                Some(status) => {
                    let w = already_sent_warning(status);
                    assert!(
                        message.ends_with(&format!("{w}\n\n{DIALOG_FOOTER}")),
                        "{message}"
                    );
                }
                None => assert!(!message.contains("You already sent"), "{message}"),
            }
            assert_eq!(h.api.instruction_submits().len(), 1);
        }
    }

    #[tokio::test]
    async fn dialog_warns_about_a_local_unknown_instruction_today() {
        let api = held("2").on_instruction(InstructionBehaviour::ServerUnparseable(503));
        let h = Harness::new(api, true).await;
        let first = h.submit(yes(), &req("EXERCISE", "1")).await.expect("sent");
        assert_eq!(first.status, InstructionStatus::Unknown);
        let dialog = yes();
        h.submit(dialog.clone(), &req("EXERCISE", "1"))
            .await
            .expect("not blocked");
        let message = dialog.shown.lock().expect("lock")[0].1.clone();
        assert!(
            message.contains(&already_sent_warning("UNKNOWN")),
            "{message}"
        );
        // Another contract gets no warning.
        let other = InstructionRequest {
            instrument_id: "4f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5e".into(),
            ..req("EXERCISE", "1")
        };
        let today = new_york_local(Utc::now()).date();
        let found = already_sent_today(&h.api, &h.db, ACCOUNT, &other.instrument_id, today).await;
        assert_eq!(found, None);
    }
}
