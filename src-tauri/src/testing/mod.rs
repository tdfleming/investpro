//! Test-only seams shared by several modules (docs/TESTING.md §2). Also built with the
//! `coach-live-eval` feature, for `tests/coach_live_eval.rs` (TESTING.md §7.5).

pub mod coach_app;
pub mod fake_anthropic;
pub mod fake_api;
pub mod fake_reads;

// Also read by the live eval.
mod coach_eval;

// The refusals are tested in every `cargo test`; the run itself needs the feature.
pub mod coach_live_eval;

#[cfg(test)]
mod paper_mock_smoke;

#[cfg(test)]
mod guided_mock_smoke;

// The coach's address is the mock's only outside the `prod` build.
#[cfg(all(test, not(feature = "prod")))]
mod rebalance_mock_smoke;
