//! `commands/learn.rs` group (docs/IPC.md): static learning content. N1: the glossary.
//! N6: lessons, their progress and the graduation checklist. Local only: no API call.

use std::collections::BTreeMap;

use chrono::Utc;
use tauri::State;

use crate::error::AppError;
use crate::learn::{self, GlossaryTerm, Graduation, Lesson, LessonMarkDoneResult, LessonSummary};
use crate::state::AppState;

/// `learn_glossary()`: the shipped glossary (UI_SPEC §10.16). No API call.
#[tauri::command]
pub fn learn_glossary() -> Result<Vec<GlossaryTerm>, AppError> {
    learn::glossary()
}

/// `learn_lessons()`: every shipped lesson with its progress.
#[tauri::command]
pub async fn learn_lessons(state: State<'_, AppState>) -> Result<Vec<LessonSummary>, AppError> {
    let db = state.db.clone();
    tokio::task::spawn_blocking(move || learn::list_lessons(&db))
        .await
        .map_err(AppError::from)?
}

/// `learn_lesson(id)`: the lesson and its quiz, without the right answers.
#[tauri::command]
pub async fn learn_lesson(id: String, state: State<'_, AppState>) -> Result<Lesson, AppError> {
    let db = state.db.clone();
    tokio::task::spawn_blocking(move || learn::get_lesson(&db, &id))
        .await
        .map_err(AppError::from)?
}

/// `learn_mark_done(id, quizAnswers?)`: done only when every answer is right.
#[tauri::command]
pub async fn learn_mark_done(
    id: String,
    quiz_answers: Option<BTreeMap<String, String>>,
    state: State<'_, AppState>,
) -> Result<LessonMarkDoneResult, AppError> {
    let db = state.db.clone();
    tokio::task::spawn_blocking(move || {
        learn::mark_done(&db, &id, quiz_answers.as_ref(), Utc::now())
    })
    .await
    .map_err(AppError::from)?
}

/// `learn_graduation()`: the "graduate to real money" checklist (a suggestion, never a gate).
#[tauri::command]
pub async fn learn_graduation(state: State<'_, AppState>) -> Result<Graduation, AppError> {
    let db = state.db.clone();
    tokio::task::spawn_blocking(move || learn::graduation(&db))
        .await
        .map_err(AppError::from)?
}
