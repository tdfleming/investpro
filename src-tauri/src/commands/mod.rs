//! Tauri command handlers, one file per group (docs/IPC.md). Keep them thin: validate,
//! call a service function, map errors.

pub mod accounts;
pub mod alerts;
pub mod app;
pub mod coach;
pub mod guided;
pub mod history;
pub mod instructions;
pub mod journal;
pub mod learn;
pub mod live;
pub mod market;
pub mod mode;
pub mod omni;
pub mod orders;
pub mod paper;
pub mod plan;
pub mod profile;
pub mod rebalance;
pub mod research;
pub mod screeners;
pub mod session;
pub mod updates;
pub mod watchlists;
