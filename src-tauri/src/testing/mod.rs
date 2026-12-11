//! Test-only seams shared by several modules (docs/TESTING.md §2).

pub mod coach_app;
pub mod fake_anthropic;
pub mod fake_api;
pub mod fake_reads;

#[cfg(test)]
mod coach_eval;

#[cfg(test)]
mod paper_mock_smoke;

#[cfg(test)]
mod guided_mock_smoke;

// The coach's address is the mock's only outside the `prod` build.
#[cfg(all(test, not(feature = "prod")))]
mod rebalance_mock_smoke;
