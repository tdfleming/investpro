//! Order drafts, validation and short detection (SAFETY.md §2, §3).
//!
//! Pure logic only: nothing here talks to the network. `safety::preview` (P3-05) feeds it
//! fresh data and turns the results into `ValidationResult` / `PreviewResult`.
//!
//! - [`draft`]: `OrderDraft` (IPC shape), strict decimal parsing, V-9 stripping and
//!   conversion to `NewOrderRequest`.
//! - [`validate`]: V-1…V-16, V-18 → field errors.
//! - [`short`]: S-7…S-10: holdings, eligibility, split into CLOSE/OPEN legs, block reasons.

pub mod draft;
pub mod short;
pub mod summary;
pub mod validate;

pub use draft::{DraftSource, OrderDraft, StrategyKind};
pub use short::{
    BlockReason, DraftPlan, DraftQty, Holdings, Leg, SHORTS_ENABLED, ShortAnalysis,
    ShortEligibility, plan_batch, plan_draft,
};
pub use validate::{FieldErrors, ValidationContext, validate_fields};
