//! Trading safety gate (docs/SAFETY.md). Only this module may send order-changing
//! requests. Most of it arrives in Phase 3; for now it defines [`TradingGuard`], the
//! proof-of-gate token the HTTP client demands for those requests (SAFETY.md S-1).

pub mod audit;
pub mod dialog;
pub mod live;
pub mod preview;

/// Passed to `ClearStreetApi::send_json` for order-changing requests. Its field is
/// private and its constructor is visible only inside `safety`, so no other module can
/// make one: the client refuses order mutations without it.
#[derive(Debug)]
pub struct TradingGuard {
    _private: (),
}

impl TradingGuard {
    /// Only `safety` (and its child modules, e.g. `safety/trading.rs` in P3-06) can call
    /// this.
    #[allow(dead_code)] // first real caller arrives in task P3-06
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
