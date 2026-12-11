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
//! - [`instruction`]: `submit_option_instruction` / `list_option_instructions` (option
//!   exercise instructions, SAFETY.md §5).
//! - `trading` (private): the only creator of a [`TradingGuard`] (always with a
//!   per-action [`Precheck`], [`TradingGuard::with_precheck`]); sends the requests.
//! - [`guided`]: Guided mode's N-rules in the gate (SAFETY.md §9.2; N3-02): fresh inputs
//!   for `preview_batch`, the decision stored with the token for `submit_batch`.
//! - [`audit`]: `audit_log` rows (S-16).
//! - [`money`]: the practice-money gate (N-9): while money is Practice no real preview,
//!   submit, replace, instruction or live-trading turn-on gets through.

pub mod audit;
pub mod cancel;
pub mod dialog;
pub mod guided;
pub mod instruction;
pub mod live;
pub mod money;
pub mod preview;
pub mod replace;
pub mod submit;
mod trading;

use crate::error::AppError;

/// True while any order submit, replace, cancel, cancel-all or option instruction request
/// is being sent (read-only; `trading` counts its own sends). The updater (P7-01) refuses
/// to install and restart while this is true. It changes nothing about the gate.
pub fn order_changes_in_flight() -> bool {
    trading::in_flight() > 0
}

/// A last check run by the HTTP client **immediately before** an order-changing request
/// leaves the app (after any rate-limit wait, with no `.await` in between). `Err` means
/// nothing is sent and the request fails with that error (use `blocked`, so the outcome
/// is "not sent", never "unknown").
pub type Precheck<'a> = dyn Fn() -> Result<(), AppError> + Send + Sync + 'a;

/// Passed to `ClearStreetApi::send_json` for order-changing requests. Its fields are
/// private and its constructors are visible only inside `safety`, so no other module can
/// make one: the client refuses order mutations without it.
///
/// A guard may carry a [`Precheck`] ([`TradingGuard::with_precheck`]), e.g. "live trading
/// is still on for this account". The client also runs its own app-wide precheck for every
/// guarded request (`HttpClient::set_guarded_precheck`: session connected, no key being
/// validated) and never lets a guarded request wait out a rate-limit pause.
pub struct TradingGuard<'a> {
    precheck: Option<&'a Precheck<'a>>,
}

impl TradingGuard<'static> {
    /// A guard without a precheck of its own (the client's app-wide precheck and the
    /// rate-limit rule still apply). Tests only: every production order change carries a
    /// per-action precheck ([`Self::with_precheck`]).
    #[cfg(test)]
    pub(in crate::safety) fn new() -> Self {
        Self { precheck: None }
    }
}

impl<'a> TradingGuard<'a> {
    /// A guard whose client-side precheck is `precheck` (see [`Precheck`]).
    pub(in crate::safety) fn with_precheck(precheck: &'a Precheck<'a>) -> Self {
        Self {
            precheck: Some(precheck),
        }
    }

    /// Called by the HTTP client right before the request is sent.
    pub fn precheck(&self) -> Result<(), AppError> {
        match self.precheck {
            Some(check) => check(),
            None => Ok(()),
        }
    }
}

impl std::fmt::Debug for TradingGuard<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TradingGuard")
            .field("precheck", &self.precheck.is_some())
            .finish()
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    /// Tests elsewhere in the crate need a guard to exercise the "allowed" path.
    pub fn guard() -> super::TradingGuard<'static> {
        super::TradingGuard::new()
    }

    /// A guard whose client-side precheck is `check`.
    pub fn guard_with<'a>(check: &'a super::Precheck<'a>) -> super::TradingGuard<'a> {
        super::TradingGuard::with_precheck(check)
    }
}
