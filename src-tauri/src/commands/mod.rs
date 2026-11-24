//! Tauri command handlers, one file per group (docs/IPC.md). Keep them thin: validate,
//! call a service function, map errors.

pub mod app;
pub mod session;
