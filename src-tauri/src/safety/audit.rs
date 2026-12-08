//! `audit_log` rows for gated actions (SAFETY.md S-16, DB_SCHEMA.md). SQLite is blocking
//! IO, so every write runs on `spawn_blocking`.

use std::sync::Arc;

use chrono::Utc;

use crate::db::{self, AuditAction, AuditEntry, Db};
use crate::error::AppError;

/// A new row for `action`, stamped now.
pub fn entry(
    action: AuditAction,
    account_id: Option<i64>,
    token: Option<String>,
    client_ids: Vec<String>,
    summary: String,
) -> AuditEntry {
    AuditEntry {
        at: Utc::now(),
        account_id,
        action,
        token,
        client_ids,
        summary: Some(summary),
    }
}

/// Inserts the row and returns its id (outcome still empty).
pub async fn start(db: &Arc<Db>, entry: AuditEntry) -> Result<i64, AppError> {
    let db = db.clone();
    tokio::task::spawn_blocking(move || db::audit(&db, &entry))
        .await
        .map_err(|e| AppError::internal(format!("Background task failed: {e}")))?
}

/// Fills the outcome columns of a row written by [`start`]. Failures are logged only:
/// the action already happened and its result must still reach the user.
pub async fn finish(
    db: &Arc<Db>,
    id: i64,
    outcome: &'static str,
    request_id: Option<String>,
    detail_json: Option<String>,
) {
    let db = db.clone();
    let res = tokio::task::spawn_blocking(move || {
        db::audit_outcome(
            &db,
            id,
            outcome,
            request_id.as_deref(),
            detail_json.as_deref(),
        )
    })
    .await;
    match res {
        Ok(Ok(())) => {}
        Ok(Err(e)) => tracing::error!(error = %e.message, id, "couldn't finish audit row"),
        Err(e) => tracing::error!(error = %e, id, "couldn't finish audit row"),
    }
}

/// Writes a complete row (insert + outcome). Failures are logged only.
pub async fn record(
    db: &Arc<Db>,
    entry: AuditEntry,
    outcome: &'static str,
    request_id: Option<String>,
) {
    let action = entry.action.as_str();
    match start(db, entry).await {
        Ok(id) => finish(db, id, outcome, request_id, None).await,
        Err(e) => tracing::error!(error = %e.message, action, "couldn't write audit row"),
    }
}
