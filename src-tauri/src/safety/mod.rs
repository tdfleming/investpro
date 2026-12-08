//! Trading safety gate (docs/SAFETY.md). Only this module may send order-changing
//! requests, and inside it only the private [`trading`] module does (SAFETY.md S-1).
//!
//! - [`live`]: the live trading switch (S-2, S-3, §7).
//! - [`dialog`]: native confirmation dialogs raised from Rust (S-4).
//! - [`preview`]: `validate_order`, `preview_batch` and the one-time token store (S-5,
//!   S-6, S-8, S-11, S-14).
//! - [`submit`]: `submit_batch` (§4) and its response mapping.
//! - [`replace`]: `preview_replace` / `submit_replace` (one-time replace tokens).
//! - [`cancel`]: `cancel_order` / `cancel_all_orders` (allowed with live trading off).
//! - `trading` (private): the only caller of [`TradingGuard::new`]; sends the requests.
//! - [`audit`]: `audit_log` rows (S-16).

pub mod audit;
pub mod cancel;
pub mod dialog;
pub mod live;
pub mod preview;
pub mod replace;
pub mod submit;
mod trading;

/// Passed to `ClearStreetApi::send_json` for order-changing requests. Its field is
/// private and its constructor is visible only inside `safety`, so no other module can
/// make one: the client refuses order mutations without it.
#[derive(Debug)]
pub struct TradingGuard {
    _private: (),
}

impl TradingGuard {
    /// Only `safety` can call this; the one production caller is `safety/trading.rs`.
    pub(in crate::safety) fn new() -> Self {
        Self { _private: () }
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    /// Tests elsewhere in the crate need a guard to exercise the "allowed" path.
    pub fn guard() -> super::TradingGuard {
        super::TradingGuard::new()
    }
}
