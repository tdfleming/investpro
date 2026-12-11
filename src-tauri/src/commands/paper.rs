//! `commands/paper.rs` group (IPC.md, N2-02): the practice account. Thin wrappers over
//! [`crate::paper::engine`]; the native dialogs are raised here (the engine may not touch
//! the safety module, SAFETY.md N-9).
//!
//! **Practice money only.** Every `paper_*` command is refused with `blocked`
//! [`REAL_MONEY_MESSAGE`] unless the mode service's money is `practice` (Guided mode;
//! Pro is always real). IPC.md says "Guided practice only" for `paper_preview`; for the
//! others it is silent, so they follow the same rule (decided in N2-02). The engine itself
//! keeps running in real money: resting practice orders still fill or expire, and
//! `paper-update` is still emitted.
//!
//! `paper_preview` runs the N-rules (N3-02, in the engine) and returns their decision as
//! `PreviewResult.guided` (practice is always Guided). `paper_submit` refuses before an
//! N-6 cool-off (no dialog, token kept), raises the N-5 "Go above your plan's limit?"
//! dialog first when the batch asks for it (declined → nothing placed, token kept), then
//! the native "Practice order" dialog (UI_SPEC §10.11). It never needs live trading: no real money moves (N-9).
//! `paper_reset_account` raises "Reset practice account?" and writes an `audit_log`
//! `paper_reset` row.
//!
//! N3-04: `paper_preview(drafts, guidedPlanId)` keeps the Guided plan's journal part with
//! the paper token; `paper_submit` writes the one journal trade entry (linked to the paper
//! order ids) after both dialogs were confirmed and before any order is placed. A
//! declined dialog writes nothing; an entry that can't be written places nothing.

use std::sync::Arc;

use serde::Deserialize;
use tauri::State;

use crate::commands::coach::tag_reasons_later;
use crate::commands::guided::PlanDeps;
use crate::commands::rebalance::{plan_deps, preview_seeds};
use crate::db::{AuditAction, Db};
use crate::error::AppError;
use crate::guided::journal::{self, TradeSeed};
use crate::guided::rules::{ACK_CONFIRM_LABEL, ACK_SAFE_LABEL, ACK_TITLE};
use crate::mode::Money;
use crate::orders::OrderDraft;
use crate::paper::engine::{
    self, DialogCopy, MSG_ORDER_FILTER, PaperAccountView, PaperEngine, PaperFillsPage,
    PaperOrderView, PaperPositionView, PaperSubmitResult, acknowledge_dialog_copy,
    practice_dialog_copy, reset_dialog_copy, validate_starting_cash,
};
use crate::safety::audit;
use crate::safety::dialog::ConfirmDialog;
use crate::safety::guided::GuidedPreviewInfo;
use crate::safety::preview::{PreviewEntry, PreviewResult, ReadyEntry, RejectedEntry};
use crate::state::AppState;

/// `blocked` for every paper command while money is real.
pub const REAL_MONEY_MESSAGE: &str = "You're using real money. Switch to practice money in \
     Settings \u{2192} Mode to use your practice account.";

/// The current money, from the mode service.
pub type CurrentMoney<'a> = &'a (dyn Fn() -> Money + Send + Sync);

fn require_practice(money: CurrentMoney<'_>) -> Result<(), AppError> {
    if money() == Money::Practice {
        Ok(())
    } else {
        Err(AppError::blocked(REAL_MONEY_MESSAGE))
    }
}

fn money_of(state: &AppState) -> impl Fn() -> Money + Send + Sync + use<> {
    let mode = state.mode.clone();
    move || mode.current().1
}

/// What the dialog-raising services need.
pub struct PaperDeps<'a> {
    pub engine: &'a PaperEngine,
    pub money: CurrentMoney<'a>,
    pub dialog: Arc<dyn ConfirmDialog>,
    pub db: Arc<Db>,
}

async fn confirm(dialog: &Arc<dyn ConfirmDialog>, copy: DialogCopy) -> Result<bool, AppError> {
    let dialog = dialog.clone();
    tokio::task::spawn_blocking(move || {
        dialog.confirm(
            &copy.title,
            &copy.message,
            &copy.safe_label,
            &copy.confirm_label,
        )
    })
    .await
    .map_err(AppError::from)
}

/// The IPC `PreviewResult` of a paper batch (entries computed locally; `clientOrderId` is
/// the paper order id the order will be placed under).
pub fn preview_result_of(batch: &engine::PaperBatch) -> PreviewResult {
    let entries: Vec<PreviewEntry> = batch
        .orders
        .iter()
        .map(|o| match &o.outcome {
            engine::PaperEntryOutcome::Ready {
                net_amount,
                gross_amount,
                buying_power_after,
                buying_power_change,
                equity_after,
                ..
            } => PreviewEntry::Ready(ReadyEntry {
                client_order_id: o.id.clone(),
                draft_id: o.draft_id.clone(),
                ok: true,
                summary: o.summary.clone(),
                net_amount: *net_amount,
                gross_amount: *gross_amount,
                buying_power_after: *buying_power_after,
                buying_power_change: *buying_power_change,
                equity_after: *equity_after,
                errors: vec![],
            }),
            engine::PaperEntryOutcome::Rejected {
                error_type,
                message,
            } => PreviewEntry::Rejected(RejectedEntry {
                client_order_id: o.id.clone(),
                draft_id: o.draft_id.clone(),
                ok: false,
                summary: o.summary.clone(),
                error_type: error_type.clone(),
                error_message: message.clone(),
            }),
        })
        .collect();
    let ready_count = batch.orders.iter().filter(|o| o.is_ready()).count();
    PreviewResult {
        token: batch.token.clone(),
        expires_at: batch.expires_at.to_rfc3339(),
        rejected_count: entries.len() - ready_count,
        ready_count,
        entries,
        guided: Some(GuidedPreviewInfo::of(&batch.guided)),
    }
}

/// The mode service's current money and change epoch (`ModeService::money_and_epoch`).
pub type ModeStamp<'a> = &'a (dyn Fn() -> (Money, u64) + Send + Sync);

/// Service behind `paper_preview`. The money and mode epoch are captured before the
/// preview's reads; if either changed by the time the batch would be stored, nothing is
/// stored and the preview is `blocked` "Your practice account or mode changed. Preview
/// again." (L1; the engine also refuses after a reset).
pub async fn preview(
    engine: &PaperEngine,
    mode: ModeStamp<'_>,
    drafts: &[OrderDraft],
    journal: impl IntoIterator<Item = TradeSeed>,
) -> Result<PreviewResult, AppError> {
    let before = mode();
    require_practice(&|| before.0)?;
    let unchanged = move || mode() == before;
    let batch = engine.preview_checked(drafts, journal, &unchanged).await?;
    Ok(preview_result_of(&batch))
}

/// Service behind `paper_submit` (see the module docs). The safe button of either dialog
/// is `cancelled_by_user` and keeps the token until it expires.
pub async fn submit(deps: &PaperDeps<'_>, token: &str) -> Result<PaperSubmitResult, AppError> {
    require_practice(deps.money)?;
    let batch = deps.engine.begin_submit(token)?;
    if let Some(ack) = &batch.guided.acknowledge {
        let ok = confirm(&deps.dialog, acknowledge_dialog_copy(&ack.message)).await;
        // DB_SCHEMA.md 0003: one `guided_ack` row per answer (`ok` / `declined`); no
        // account (practice). A dialog error writes nothing.
        let answered = match ok {
            Ok(true) => Some(("ok", ACK_CONFIRM_LABEL)),
            Ok(false) => Some(("declined", ACK_SAFE_LABEL)),
            Err(_) => None,
        };
        if let Some((outcome, label)) = answered {
            let ids: Vec<String> = batch.ready_orders().iter().map(|o| o.id.clone()).collect();
            let entry = audit::entry(
                AuditAction::GuidedAck,
                None,
                Some(token.to_string()),
                ids,
                format!("Practice · {ACK_TITLE} {label}"),
            );
            audit::record(&deps.db, entry, outcome, None).await;
        }
        if !matches!(ok, Ok(true)) {
            deps.engine.cancel_submit(token);
            return Err(ok.err().unwrap_or_else(AppError::cancelled_by_user));
        }
    }
    let copy = match practice_dialog_copy(&batch.ready_orders()) {
        Ok(copy) => copy,
        Err(e) => {
            deps.engine.cancel_submit(token);
            return Err(e);
        }
    };
    let ok = confirm(&deps.dialog, copy).await;
    if !matches!(ok, Ok(true)) {
        deps.engine.cancel_submit(token);
        return Err(ok.err().unwrap_or_else(AppError::cancelled_by_user));
    }
    // The money may have changed while the dialog was open (that also drops the token).
    if let Err(e) = require_practice(deps.money) {
        deps.engine.cancel_submit(token);
        return Err(e);
    }
    let batch = deps.engine.consume(token)?;
    // N5-05 (L3): a coach rebalance is placed once.
    let claim = journal::claim_sent(&batch.journal)?;
    // N3-04: the Guided trade's journal entry (a coach rebalance: one per order), after the
    // dialogs and before anything is placed. If it can't be written, nothing is placed (like
    // the real gate's audit row).
    if !batch.journal.is_empty() {
        let (db, seeds) = (deps.db.clone(), batch.journal.clone());
        let ready: Vec<(String, String)> = batch
            .ready_orders()
            .iter()
            .map(|o| (o.draft_id.clone(), o.id.clone()))
            .collect();
        let now = chrono::Utc::now();
        let written = tokio::task::spawn_blocking(move || {
            journal::write_trades(&db, &seeds, None, &ready, now)
        })
        .await
        .map_err(AppError::from)
        .and_then(|w| w);
        if let Err(e) = written {
            claim.release();
            return Err(e);
        }
    }
    deps.engine.execute(&batch).await
}

/// Service behind `paper_reset_account`: validate, account exists, native dialog, then one
/// ledger transaction; the `paper_reset` audit row records the outcome.
pub async fn reset(
    deps: &PaperDeps<'_>,
    starting_cash: &str,
) -> Result<PaperAccountView, AppError> {
    require_practice(deps.money)?;
    let amount = validate_starting_cash(starting_cash)?;
    let before = deps.engine.require_account().await?;
    if !confirm(&deps.dialog, reset_dialog_copy()).await? {
        let entry = audit::entry(
            AuditAction::DialogDeclined,
            None,
            None,
            vec![],
            "practice account reset".to_string(),
        );
        audit::record(&deps.db, entry, "declined", None).await;
        return Err(AppError::cancelled_by_user());
    }
    require_practice(deps.money)?;
    let summary = format!(
        "practice account reset: {} \u{2192} {} (reset {})",
        crate::orders::summary::fmt_money(before.cash),
        crate::orders::summary::fmt_money(amount),
        before.reset_count + 1
    );
    let entry = audit::entry(AuditAction::PaperReset, None, None, vec![], summary);
    let audit_id = match audit::start(&deps.db, entry).await {
        Ok(id) => Some(id),
        Err(e) => {
            tracing::error!(error = %e.message, "couldn't write the paper_reset audit row");
            None
        }
    };
    let result = deps.engine.reset_account(amount).await;
    if let Some(id) = audit_id {
        let outcome = if result.is_ok() { "ok" } else { "error" };
        audit::finish(&deps.db, id, outcome, None, None).await;
    }
    result
}

/// `filter` argument of `paper_list_orders`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaperOrderFilter {
    #[serde(default)]
    pub status: Option<String>,
}

/// `open` → open orders only; `all` or absent → every order.
pub fn parse_order_filter(filter: &PaperOrderFilter) -> Result<bool, AppError> {
    match filter.status.as_deref() {
        None | Some("all") => Ok(false),
        Some("open") => Ok(true),
        Some(_) => {
            let mut details = std::collections::BTreeMap::new();
            details.insert("status".to_string(), MSG_ORDER_FILTER.to_string());
            Err(AppError::validation(details))
        }
    }
}

// ---------------------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------------------

#[tauri::command]
pub async fn paper_get_account(
    state: State<'_, AppState>,
) -> Result<Option<PaperAccountView>, AppError> {
    require_practice(&money_of(&state))?;
    state.paper.get_account().await
}

#[tauri::command]
pub async fn paper_create_account(
    starting_cash: String,
    state: State<'_, AppState>,
) -> Result<PaperAccountView, AppError> {
    require_practice(&money_of(&state))?;
    let amount = validate_starting_cash(&starting_cash)?;
    state.paper.create_account(amount).await
}

#[tauri::command]
pub async fn paper_reset_account(
    starting_cash: String,
    state: State<'_, AppState>,
) -> Result<PaperAccountView, AppError> {
    let money = money_of(&state);
    let deps = PaperDeps {
        engine: &state.paper,
        money: &money,
        dialog: state.dialog.clone(),
        db: state.db.clone(),
    };
    reset(&deps, &starting_cash).await
}

#[tauri::command]
pub async fn paper_get_positions(
    state: State<'_, AppState>,
) -> Result<Vec<PaperPositionView>, AppError> {
    require_practice(&money_of(&state))?;
    state.paper.positions().await
}

#[tauri::command]
pub async fn paper_list_orders(
    filter: Option<PaperOrderFilter>,
    state: State<'_, AppState>,
) -> Result<Vec<PaperOrderView>, AppError> {
    require_practice(&money_of(&state))?;
    let open_only = parse_order_filter(&filter.unwrap_or_default())?;
    state.paper.list_orders(open_only).await
}

#[tauri::command]
pub async fn paper_list_fills(
    page_token: Option<String>,
    state: State<'_, AppState>,
) -> Result<PaperFillsPage, AppError> {
    require_practice(&money_of(&state))?;
    state.paper.list_fills(page_token.as_deref()).await
}

#[tauri::command]
pub async fn paper_preview(
    drafts: Vec<OrderDraft>,
    guided_plan_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<PreviewResult, AppError> {
    let mode_service = state.mode.clone();
    let mode = move || mode_service.money_and_epoch();
    require_practice(&money_of(&state))?;
    let journal = match guided_plan_id {
        Some(id) => {
            let deps = PlanDeps {
                mode: (state.mode.current().0, Money::Practice),
                ..plan_deps(&state)
            };
            preview_seeds(&deps, &state.coach_answers.chats, &id, &drafts).await?
        }
        None => Vec::new(),
    };
    preview(&state.paper, &mode, &drafts, journal).await
}

#[tauri::command]
pub async fn paper_submit(
    token: String,
    state: State<'_, AppState>,
) -> Result<PaperSubmitResult, AppError> {
    let money = money_of(&state);
    let deps = PaperDeps {
        engine: &state.paper,
        money: &money,
        dialog: state.dialog.clone(),
        db: state.db.clone(),
    };
    let result = submit(&deps, &token).await?;
    let placed = result.filled.iter().chain(&result.open);
    let placed = placed.map(|o| o.id.clone()).collect();
    tag_reasons_later(&state, Money::Practice, None, placed);
    Ok(result)
}

#[tauri::command]
pub async fn paper_cancel_order(
    order_id: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    require_practice(&money_of(&state))?;
    state.paper.cancel_order(&order_id).await
}

#[cfg(test)]
mod tests;
