//! The practice-money gate (SAFETY.md §9.2 N-9, as built in the N1 review fixes).
//!
//! While the mode service's money is Practice, nothing may reach ClearStreet's order
//! endpoints, whatever the UI shows: no real preview (`preview_batch`, `preview_replace`),
//! no submit (`submit_batch`, `submit_replace`), no option instruction, and live trading
//! can't be turned on. The check sits inside the gate itself — [`LiveTrading`]'s
//! `require_on*` / turn-on path and [`PreviewStore`]'s token methods, which every gated
//! command goes through, and the per-send prechecks run right before a request leaves —
//! so no command can skip it.
//!
//! Cancels (`cancel_order`, `cancel_all_orders`) are deliberately **not** gated: they only
//! touch real orders that already exist and only reduce risk (the kill switch must keep
//! working in every mode, SAFETY.md §9.2 "Cancels").
//!
//! One gate is shared by [`LiveTrading`] and [`PreviewStore`] (the mode service checks
//! that at startup). It starts closed (practice), so the app fails closed until the mode
//! service has loaded the persisted state and opened it for real money.
//!
//! The gate also carries the current **mode** (N3-02): Guided mode's N-rules run inside the
//! gate (`preview_batch`, `preview_replace`, `submit_option_instruction`; SAFETY.md §9.2),
//! so they read the mode here, where no command can skip it. Like the money, it fails
//! closed: [`MoneyGate::closed`] starts Guided, and the mode service switches to Guided
//! *before* it drops the tokens and to Pro only after the change is saved.
//!
//! [`LiveTrading`]: super::live::LiveTrading
//! [`PreviewStore`]: super::preview::PreviewStore

use std::sync::atomic::{AtomicBool, Ordering};

use crate::error::AppError;
use crate::mode::{Mode, Money};

/// `blocked` message for every real-money action while money is Practice.
pub const PRACTICE_MONEY_MESSAGE: &str = "You're using practice money. Switch to real money in \
     Settings \u{2192} Mode to trade for real.";

/// Whether real-money order actions are allowed right now (money == Real).
#[derive(Debug)]
pub struct MoneyGate {
    real: AtomicBool,
    /// Guided mode: the N-rules apply (N3-02).
    guided: AtomicBool,
}

impl Default for MoneyGate {
    fn default() -> Self {
        Self::closed()
    }
}

impl MoneyGate {
    /// Closed (practice): the state until the mode service says otherwise.
    pub fn closed() -> Self {
        Self {
            real: AtomicBool::new(false),
            guided: AtomicBool::new(true),
        }
    }

    /// Open (real money). Tests only: production opens it through [`Self::set`] from the
    /// mode service.
    /// Pro mode (the S-tests exercise today's gate, D-N4).
    #[cfg(test)]
    pub fn open() -> Self {
        Self {
            real: AtomicBool::new(true),
            guided: AtomicBool::new(false),
        }
    }

    /// Called by the mode service (load and every committed change).
    pub fn set(&self, money: Money) {
        self.real.store(money == Money::Real, Ordering::SeqCst);
    }

    /// Called by the mode service: Guided before a change drops the tokens, Pro only once
    /// the change is saved (so a preview racing a switch to Guided never runs without the
    /// N-rules).
    pub fn set_mode(&self, mode: Mode) {
        self.guided.store(mode == Mode::Guided, Ordering::SeqCst);
    }

    /// Guided mode: the N-rules apply (SAFETY.md §9.2).
    pub fn is_guided(&self) -> bool {
        self.guided.load(Ordering::SeqCst)
    }

    pub fn is_practice(&self) -> bool {
        !self.real.load(Ordering::SeqCst)
    }

    /// `Ok` for real money, else `blocked` with [`PRACTICE_MONEY_MESSAGE`].
    pub fn require_real(&self) -> Result<(), AppError> {
        if self.is_practice() {
            Err(AppError::blocked(PRACTICE_MONEY_MESSAGE))
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorKind;

    #[test]
    fn n9_gate_starts_closed_and_follows_money() {
        let gate = MoneyGate::default();
        let err = gate.require_real().expect_err("closed");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(
            err.message,
            "You're using practice money. Switch to real money in Settings \u{2192} Mode to \
             trade for real."
        );
        gate.set(Money::Real);
        assert!(gate.require_real().is_ok());
        gate.set(Money::Practice);
        assert!(gate.is_practice());
    }

    #[test]
    fn gate_starts_guided_and_follows_mode() {
        let gate = MoneyGate::closed();
        assert!(
            gate.is_guided(),
            "fails closed: N-rules until the mode is loaded"
        );
        gate.set_mode(Mode::Pro);
        assert!(!gate.is_guided());
        gate.set_mode(Mode::Guided);
        assert!(gate.is_guided());
        assert!(!MoneyGate::open().is_guided());
    }
}
