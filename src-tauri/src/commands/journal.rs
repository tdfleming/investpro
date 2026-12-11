//! `commands/journal.rs` group (IPC.md, N3-04). Thin wrappers over `guided::journal`.
//! Trade entries are written by Rust at submit, never by these commands; `journal_update`
//! changes only the user's own text. Local SQLite only: nothing here reaches ClearStreet.
//! The journal is readable in every mode.

use chrono::Utc;
use tauri::State;

use crate::error::AppError;
use crate::guided::journal::{
    self, JournalEntry, JournalFilter, JournalPage, JournalPatch, NewNote,
};
use crate::state::AppState;

/// `journal_list(filter)`: 50 per page, newest first.
#[tauri::command]
pub async fn journal_list(
    filter: Option<JournalFilter>,
    state: State<'_, AppState>,
) -> Result<JournalPage, AppError> {
    let db = state.db.clone();
    let filter = filter.unwrap_or_default();
    tokio::task::spawn_blocking(move || journal::list(&db, &filter))
        .await
        .map_err(AppError::from)?
}

/// `journal_add(entry)`: a free note (kind `note`).
#[tauri::command]
pub async fn journal_add(
    entry: NewNote,
    state: State<'_, AppState>,
) -> Result<JournalEntry, AppError> {
    let db = state.db.clone();
    tokio::task::spawn_blocking(move || journal::add_note(&db, &entry, Utc::now()))
        .await
        .map_err(AppError::from)?
}

/// `journal_update(id, patch)`: `note` / `outcomeNote` only.
#[tauri::command]
pub async fn journal_update(
    id: String,
    patch: JournalPatch,
    state: State<'_, AppState>,
) -> Result<JournalEntry, AppError> {
    let db = state.db.clone();
    tokio::task::spawn_blocking(move || journal::update(&db, &id, &patch, Utc::now()))
        .await
        .map_err(AppError::from)?
}
