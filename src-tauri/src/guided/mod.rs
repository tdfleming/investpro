//! Guided mode (novice redesign, SAFETY.md §9). N1-04: the profile and plan
//! ([`plan`]) and rules-based plan health ([`health`]). N3-01: the N-rules ([`rules`]).
//! N3-03: dollars → quantity and the protected limit ([`convert`]) and the pre-trade facts
//! ([`facts`]). N3-04: the journal ([`journal`]).

pub mod convert;
pub mod facts;
pub mod health;
pub mod journal;
pub mod plan;
pub mod rules;
