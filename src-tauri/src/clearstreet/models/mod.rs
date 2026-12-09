//! Serde models for the ClearStreet API (spec `components.schemas`).
//!
//! Conventions (CLAUDE.md):
//! - Every price, quantity and money amount is a `Decimal`, read from and written as a
//!   JSON string (`rust_decimal::serde::str` / `str_option`).
//! - Enums have an `Other` variant marked `#[serde(other)]`, so a new value from the API
//!   never breaks deserialisation.
//! - Nullable / optional fields are `Option` with `#[serde(default)]`.
//! - Safety-relevant flags (e.g. `is_short_prohibited`) are **required**: a response
//!   without them fails to parse rather than defaulting to a permissive value.

pub mod account;
pub mod balances;
pub mod calendar;
pub mod common;
pub mod execution;
pub mod instruction;
pub mod instrument;
pub mod market_data;
pub mod omni;
pub mod option_contract;
pub mod order;
pub mod position;
pub mod research;
pub mod screener;
pub mod watchlist;

pub use account::*;
pub use balances::*;
pub use calendar::*;
pub use common::*;
pub use execution::*;
pub use instruction::*;
pub use instrument::*;
pub use market_data::*;
pub use omni::*;
pub use option_contract::*;
pub use order::*;
pub use position::*;
pub use research::*;
pub use screener::*;
pub use watchlist::*;

/// Shorthands for the decimal-as-string serde adapters.
pub(crate) mod dec {
    pub use rust_decimal::serde::str::{deserialize, serialize};
}
pub(crate) mod dec_opt {
    pub use rust_decimal::serde::str_option::{deserialize, serialize};
}

/// Accepts RFC 3339 (`2025-10-31T13:30:00.000000000Z`) and the space-separated form some
/// Omni endpoints return (`2026-04-16 09:20:17 +0000`).
pub(crate) mod lenient_datetime {
    use chrono::{DateTime, Utc};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn parse(s: &str) -> Option<DateTime<Utc>> {
        DateTime::parse_from_rfc3339(s)
            .or_else(|_| DateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S %z"))
            .or_else(|_| DateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f %z"))
            .ok()
            .map(|d| d.with_timezone(&Utc))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<DateTime<Utc>, D::Error> {
        let s = String::deserialize(d)?;
        parse(&s).ok_or_else(|| serde::de::Error::custom(format!("invalid timestamp: {s}")))
    }

    pub fn serialize<S: Serializer>(v: &DateTime<Utc>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&v.to_rfc3339())
    }
}

#[cfg(test)]
pub(crate) mod fixtures {
    //! Example responses copied from the spec into `src-tauri/tests/fixtures/`. Each file
    //! maps example name → full envelope.
    use serde::de::DeserializeOwned;
    use serde_json::Value;

    fn load(file: &str) -> serde_json::Map<String, Value> {
        let path = format!("{}/tests/fixtures/{file}.json", env!("CARGO_MANIFEST_DIR"));
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path}: {e}"))
    }

    /// Deserialises `data` of every example in `file` as `T`, returning them all.
    pub fn data_of_all<T: DeserializeOwned>(file: &str) -> Vec<T> {
        load(file)
            .into_iter()
            .map(|(name, example)| {
                serde_json::from_value(example["data"].clone())
                    .unwrap_or_else(|e| panic!("{file}/{name}: {e}"))
            })
            .collect()
    }
}
