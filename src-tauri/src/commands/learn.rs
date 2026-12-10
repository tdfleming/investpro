//! `commands/learn.rs` group (docs/IPC.md): static learning content. N1: the glossary.
//! Lessons (`learn_lessons`, `learn_lesson`, …) arrive in N6.

use crate::error::AppError;
use crate::learn::{self, GlossaryTerm};

/// `learn_glossary()`: the shipped glossary (UI_SPEC §10.16). No API call.
#[tauri::command]
pub fn learn_glossary() -> Result<Vec<GlossaryTerm>, AppError> {
    learn::glossary()
}
