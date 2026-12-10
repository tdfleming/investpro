//! `commands/plan.rs` group (docs/IPC.md, N1-04): versioned plans and plan health. Thin
//! wrappers over [`crate::guided::plan`] and [`crate::guided::health`]. Plans never move
//! money (no dialog); nothing here touches an order.

use tauri::{AppHandle, Emitter as _, State};

use crate::commands::profile::blocking;
use crate::error::AppError;
use crate::guided::health::PlanHealth;
use crate::guided::plan::{self, CurrentPlansDto, PlanInput, PlanVersion, PlanVersionSummary};
use crate::state::AppState;

#[tauri::command]
pub async fn plan_get(state: State<'_, AppState>) -> Result<CurrentPlansDto, AppError> {
    blocking(&state.db, plan::get_plans).await
}

/// Newest first.
#[tauri::command]
pub async fn plan_list_versions(
    state: State<'_, AppState>,
) -> Result<Vec<PlanVersionSummary>, AppError> {
    blocking(&state.db, plan::list_versions).await
}

/// Rules-based starter plan from the saved profile (UI_SPEC §10.2 table). `blocked`
/// without a profile.
#[tauri::command]
pub async fn plan_template(state: State<'_, AppState>) -> Result<PlanInput, AppError> {
    blocking(&state.db, plan::template).await
}

/// Validates the SAFETY.md §9.1 bounds (`validation`, `details` keyed by field) and
/// replaces the current draft.
#[tauri::command]
pub async fn plan_save_draft(
    plan: PlanInput,
    state: State<'_, AppState>,
) -> Result<PlanVersion, AppError> {
    blocking(&state.db, move |db| {
        plan::save_draft(db, &plan, chrono::Utc::now())
    })
    .await
}

/// Draft → accepted (previous accepted → superseded), then recomputes and emits
/// `plan-health`. A failed recompute is logged; the plan is still accepted. `created_at`
/// (`createdAt`) is the draft's timestamp as shown to the user: a draft saved again since
/// is `blocked` "Your draft changed. Review it and accept again."
#[tauri::command]
pub async fn plan_accept(
    version: i64,
    created_at: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<PlanVersion, AppError> {
    let accepted = blocking(&state.db, move |db| {
        plan::accept(db, version, &created_at, chrono::Utc::now())
    })
    .await?;
    match state.plan_health.recompute(chrono::Utc::now()).await {
        Ok(health) => {
            if let Err(e) = app.emit("plan-health", &health) {
                tracing::warn!(error = %e, "couldn't emit plan-health");
            }
        }
        Err(e) => {
            tracing::warn!(kind = ?e.kind, error = %e.message, "plan health after accept failed")
        }
    }
    Ok(accepted)
}

/// Rules-based (no AI) for the current money.
#[tauri::command]
pub async fn plan_health(state: State<'_, AppState>) -> Result<PlanHealth, AppError> {
    state.plan_health.current(chrono::Utc::now()).await
}
