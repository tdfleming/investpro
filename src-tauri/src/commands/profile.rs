//! `commands/profile.rs` group (docs/IPC.md, N1-04): the "About you" profile. Thin
//! wrappers over [`crate::guided::plan`]; SQLite work runs on a blocking thread. Nothing
//! here touches an order.

use std::sync::Arc;

use tauri::State;

use crate::db::Db;
use crate::error::AppError;
use crate::guided::plan::{self, InvestorProfile, InvestorProfileInput};
use crate::state::AppState;

pub(crate) async fn blocking<T, F>(db: &Arc<Db>, f: F) -> Result<T, AppError>
where
    T: Send + 'static,
    F: FnOnce(&Db) -> Result<T, AppError> + Send + 'static,
{
    let db = db.clone();
    tokio::task::spawn_blocking(move || f(&db))
        .await
        .map_err(AppError::from)?
}

/// `profile_get()`: the saved profile, or `null`.
#[tauri::command]
pub async fn profile_get(state: State<'_, AppState>) -> Result<Option<InvestorProfile>, AppError> {
    blocking(&state.db, plan::get_profile).await
}

/// `profile_save(profile)`: validates against the shipped question set (`validation`,
/// `details` keyed by field); Rust computes `riskScore`.
#[tauri::command]
pub async fn profile_save(
    profile: InvestorProfileInput,
    state: State<'_, AppState>,
) -> Result<InvestorProfile, AppError> {
    blocking(&state.db, move |db| {
        plan::save_profile(db, &profile, chrono::Utc::now())
    })
    .await
}
