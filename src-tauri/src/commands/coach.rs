//! `commands/coach.rs` group (docs/IPC.md): status, consent, key, settings and usage over
//! `crate::coach::CoachGate`; questions and answers over `crate::coach::CoachService`. The pasted key is wrapped in
//! `SecretString` at once and never logged or returned (SAFETY.md C-1).

use std::sync::Arc;
use std::time::Instant;

use secrecy::SecretString;
use tauri::State;

use crate::coach::answer::CoachAnswer;
use crate::coach::consent::{CoachConsent, consent_text};
use crate::coach::context::CoachScreenContext;
use crate::coach::gate::CoachStatus;
use crate::coach::proposals::CoachProposal;
use crate::coach::routes::ask::{AskRequest, AskStarted};
use crate::coach::routes::daily_brief::DailyBrief;
use crate::coach::routes::pretrade::PretradeReview;
use crate::coach::service::Rating;
use crate::coach::settings::{CoachSettings, CoachSettingsPatch};
use crate::coach::spend::CoachUsage;
use crate::coach::{CoachGate, CoachService};
use crate::db::{AuditAction, Db};
use crate::error::AppError;
use crate::guided::journal;
use crate::mode::Money;
use crate::safety::audit;
use crate::safety::dialog::ConfirmDialog;
use crate::session::Session;
use crate::state::AppState;

/// No network.
#[tauri::command]
pub async fn coach_status(state: State<'_, AppState>) -> Result<CoachStatus, AppError> {
    state.coach.status().await
}

#[tauri::command]
pub async fn coach_consent_text() -> Result<CoachConsent, AppError> {
    Ok(consent_text())
}

#[tauri::command]
pub async fn coach_consent_accept(
    version: u32,
    state: State<'_, AppState>,
) -> Result<CoachStatus, AppError> {
    state.coach.accept_consent(version).await
}

#[tauri::command]
pub async fn coach_opt_out(state: State<'_, AppState>) -> Result<CoachStatus, AppError> {
    state.coach_answers.opt_out().await
}

#[tauri::command]
pub async fn coach_set_key(
    key: String,
    passphrase: Option<String>,
    state: State<'_, AppState>,
) -> Result<CoachStatus, AppError> {
    set_key(
        &state.coach,
        &state.session,
        &state.db,
        SecretString::from(key),
        passphrase.map(SecretString::from),
    )
    .await
}

/// Raises the native "Remove the coach key?" dialog (safe button → `cancelled_by_user`).
#[tauri::command]
pub async fn coach_forget_key(state: State<'_, AppState>) -> Result<CoachStatus, AppError> {
    forget_with_confirm(&state.coach_answers, state.dialog.clone(), &state.db).await
}

#[tauri::command]
pub async fn coach_get_settings(state: State<'_, AppState>) -> Result<CoachSettings, AppError> {
    Ok(state.coach.settings())
}

#[tauri::command]
pub async fn coach_update_settings(
    patch: CoachSettingsPatch,
    state: State<'_, AppState>,
) -> Result<CoachSettings, AppError> {
    state.coach.update_settings(patch).await
}

#[tauri::command]
pub async fn coach_usage(
    month: Option<String>,
    state: State<'_, AppState>,
) -> Result<CoachUsage, AppError> {
    state.coach.usage(month).await
}

/// Returns at once; the answer arrives as `coach-response` events.
#[tauri::command]
pub async fn coach_ask(
    req: AskRequest,
    state: State<'_, AppState>,
) -> Result<AskStarted, AppError> {
    state.coach_answers.ask(req).await
}

/// An unknown or finished request id is ignored.
#[tauri::command]
pub async fn coach_cancel(request_id: String, state: State<'_, AppState>) -> Result<(), AppError> {
    state.coach_answers.cancel(&request_id);
    Ok(())
}

/// `context` is accepted but not sent: the answer is shared by every screen.
#[tauri::command]
pub async fn coach_explain_term(
    term_id: String,
    context: Option<CoachScreenContext>,
    state: State<'_, AppState>,
) -> Result<CoachAnswer, AppError> {
    let _ = context;
    state.coach_answers.explain_term(&term_id).await
}

#[tauri::command]
pub async fn coach_company_summary(
    instrument_id: String,
    refresh: Option<bool>,
    state: State<'_, AppState>,
) -> Result<CoachAnswer, AppError> {
    state
        .coach_answers
        .company_summary(&instrument_id, refresh.unwrap_or(false))
        .await
}

/// An error only for a plan that is gone or isn't for the current mode, money or account. A
/// coach problem is in `coachError`.
#[tauri::command]
pub async fn coach_pretrade_review(
    guided_plan_id: String,
    state: State<'_, AppState>,
) -> Result<PretradeReview, AppError> {
    let plan = state.guided_plans.plan_to_review(
        &guided_plan_id,
        state.mode.current(),
        state.session.selected_account_id(),
        chrono::Utc::now(),
    )?;
    Ok(state.coach_answers.pretrade_review(&plan).await)
}

/// Today's stored brief, or a request id whose answer arrives as `coach-response` events.
#[tauri::command]
pub async fn coach_daily_brief(
    refresh: Option<bool>,
    state: State<'_, AppState>,
) -> Result<DailyBrief, AppError> {
    state
        .coach_answers
        .daily_brief(refresh.unwrap_or(false))
        .await
}

/// A finished month's stored review, or a request id whose answer arrives as `coach-response`
/// events (`route: 'monthly_review'`). The result has the brief's shape.
#[tauri::command]
pub async fn coach_monthly_review(
    month: String,
    refresh: Option<bool>,
    state: State<'_, AppState>,
) -> Result<DailyBrief, AppError> {
    state
        .coach_answers
        .monthly_review(&month, refresh.unwrap_or(false))
        .await
}

/// Not streamed and not kept.
#[tauri::command]
pub async fn coach_thesis_revisit(
    instrument_id: String,
    state: State<'_, AppState>,
) -> Result<CoachAnswer, AppError> {
    state.coach_answers.thesis_revisit(&instrument_id).await
}

/// Never searches: the user runs the filters.
#[tauri::command]
pub async fn coach_nl_screener(
    text: String,
    state: State<'_, AppState>,
) -> Result<CoachProposal, AppError> {
    state.coach_answers.nl_screener(text).await
}

/// Never saves: the user saves the alert.
#[tauri::command]
pub async fn coach_nl_alert(
    text: String,
    state: State<'_, AppState>,
) -> Result<CoachProposal, AppError> {
    state.coach_answers.nl_alert(text).await
}

#[tauri::command]
pub async fn coach_rebalance(state: State<'_, AppState>) -> Result<CoachProposal, AppError> {
    state.coach_answers.rebalance().await
}

/// Works without the coach: then it is the rules-based template.
#[tauri::command]
pub async fn coach_plan_draft(state: State<'_, AppState>) -> Result<CoachProposal, AppError> {
    state.coach_answers.plan_draft().await
}

/// Local only: nothing is sent anywhere.
#[tauri::command]
pub async fn coach_feedback(
    answer_id: String,
    rating: Rating,
    comment: Option<String>,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state
        .coach_answers
        .feedback(answer_id, rating, comment)
        .await
}

/// N5-06: after a submit, lets the coach read the note of a trade whose reason is "other". The
/// submit commands start this as a task of its own and don't look at it again. With the coach
/// off it does nothing.
pub async fn tag_reasons(
    coach: &CoachService,
    db: &Arc<Db>,
    money: Money,
    account_id: Option<i64>,
    order_ids: Vec<String>,
) {
    if order_ids.is_empty() || coach.gate.ensure_on().await.is_err() {
        return;
    }
    let reads = db.clone();
    let trades = tokio::task::spawn_blocking(move || {
        journal::trades_to_tag(&reads, money, account_id, &order_ids)
    });
    let trades = match trades.await.map_err(AppError::from).flatten() {
        Ok(trades) => trades,
        Err(e) => {
            tracing::warn!(kind = ?e.kind, "couldn't look for trade reasons to tag");
            return;
        }
    };
    for trade in trades {
        let tag = match coach.reason_tag(&trade).await {
            Ok(Some(tag)) => tag,
            Ok(None) => continue,
            Err(e) => {
                tracing::info!(kind = ?e.kind, "no tag for a trade's reason");
                continue;
            }
        };
        let db = db.clone();
        let saved = tokio::task::spawn_blocking(move || {
            journal::set_reason_tag(&db, &trade, tag, chrono::Utc::now())
        });
        if let Err(e) = saved.await.map_err(AppError::from).flatten() {
            tracing::warn!(kind = ?e.kind, "couldn't save a trade's reason tag");
        }
    }
}

/// [`tag_reasons`] in the background.
pub fn tag_reasons_later(
    state: &AppState,
    money: Money,
    account_id: Option<i64>,
    order_ids: Vec<String>,
) {
    let (coach, db) = (state.coach_answers.clone(), state.db.clone());
    tokio::spawn(async move { tag_reasons(&coach, &db, money, account_id, order_ids).await });
}

/// Service function behind `coach_set_key`.
pub async fn set_key(
    coach: &Arc<CoachGate>,
    session: &Arc<Session>,
    db: &Arc<Db>,
    key: SecretString,
    passphrase: Option<SecretString>,
) -> Result<CoachStatus, AppError> {
    // Linux fallback (OQ-7): one passphrase opens both key files, so it must be the
    // ClearStreet file's. Argon2 is CPU-heavy: off the async runtime.
    if let Some(passphrase) = passphrase.clone() {
        let session = session.clone();
        tokio::task::spawn_blocking(move || {
            session.check_key_file_passphrase(&passphrase, Instant::now())
        })
        .await
        .map_err(AppError::from)??;
    }
    let status = coach.set_key(key, passphrase).await?;
    let entry = audit::entry(
        AuditAction::CoachKeySet,
        None,
        None,
        vec![],
        "coach key set".to_owned(),
    );
    audit::record(db, entry, "ok", None).await;
    Ok(status)
}

/// Service function behind `coach_forget_key`, testable with a fake dialog. A cancelled
/// dialog changes nothing; after the confirm button the conversations go too.
pub async fn forget_with_confirm(
    coach: &CoachService,
    dialog: Arc<dyn ConfirmDialog>,
    db: &Arc<Db>,
) -> Result<CoachStatus, AppError> {
    let confirmed = tokio::task::spawn_blocking(move || {
        dialog.confirm(
            "Remove the coach key?",
            "The coach turns off until you add a key again. Your Anthropic account isn't changed.",
            "Keep key",
            "Remove key",
        )
    })
    .await
    .map_err(AppError::from)?;
    if !confirmed {
        return Err(AppError::cancelled_by_user());
    }
    let result = coach.gate.forget_key().await;
    coach.chats.clear();
    let entry = audit::entry(
        AuditAction::CoachKeyForgotten,
        None,
        None,
        vec![],
        "coach key removed".to_owned(),
    );
    let outcome = if result.is_ok() { "ok" } else { "error" };
    audit::record(db, entry, outcome, None).await;
    result
}

#[cfg(test)]
mod tests;
