//! Consent for what the coach sends (SAFETY.md C-10, UI_SPEC.md §10.10). Nothing is sent
//! before the user accepts the current text, and nothing after they opt out.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::db::{self, Db};
use crate::error::AppError;

/// Raise this whenever the text below changes what is sent: everyone is asked again.
pub const CONSENT_VERSION: u32 = 1;

/// `kv` key (DB_SCHEMA.md).
const KV_KEY: &str = "coach_consent";

pub const MSG_CONSENT_CHANGED: &str = "The consent text changed. Please review it again.";

/// One thing the coach sends, shown as "{item}: {detail}", or just the item when `detail`
/// is empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SentItem {
    pub item: &'static str,
    pub detail: &'static str,
}

/// IPC.md `CoachConsent`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoachConsent {
    pub version: u32,
    pub sent: Vec<SentItem>,
    pub never_sent: Vec<&'static str>,
    pub provider: &'static str,
    pub retention_note: &'static str,
}

/// The exact rows of UI_SPEC.md §10.10 (a test checks them against it).
pub fn consent_text() -> CoachConsent {
    let row = |item, detail| SentItem { item, detail };
    CoachConsent {
        version: CONSENT_VERSION,
        sent: vec![
            row("Your plan and your About you answers", ""),
            row(
                "Your holdings",
                "names, tickers, number of shares, value, average cost and share of your portfolio (real or practice)",
            ),
            row("Your cash and portfolio value", ""),
            row("Your journal reasons and notes (for reviews)", ""),
            row(
                "Prices, company data, news and events for the companies involved",
                "",
            ),
            row("Your question and which screen you're on", ""),
        ],
        never_sent: vec![
            "Your ClearStreet API key",
            "Your Anthropic API key, except to Anthropic as the sign-in for each request",
            "Your account number or name",
            "Anything while the coach is off",
        ],
        provider: "Anthropic (Claude)",
        retention_note: "Anthropic's own terms and data rules apply to what is sent. The coach is educational, not investment advice, and it can be wrong.",
    }
}

/// What `kv` holds: `{"version":1,"acceptedAt":"…"}` or `{"optedOut":true}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ConsentRecord {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accepted_at: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub opted_out: bool,
}

impl ConsentRecord {
    pub fn accepted(now: DateTime<Utc>) -> Self {
        Self {
            version: Some(CONSENT_VERSION),
            accepted_at: Some(db::ts(now)),
            opted_out: false,
        }
    }

    pub fn declined() -> Self {
        Self {
            opted_out: true,
            ..Self::default()
        }
    }

    /// Accepted the current text and not opted out since.
    pub fn is_current(&self) -> bool {
        !self.opted_out && self.version == Some(CONSENT_VERSION)
    }

    /// Anything unreadable counts as no consent.
    pub fn load(db: &Db) -> Self {
        let read = db::kv_get(db, KV_KEY).and_then(|text| match text {
            Some(text) => Ok(serde_json::from_str(&text)?),
            None => Ok(Self::default()),
        });
        read.unwrap_or_else(|e: AppError| {
            tracing::error!(error = %e.message, "couldn't read the coach consent; asking again");
            Self::default()
        })
    }

    pub fn save(&self, db: &Db) -> Result<(), AppError> {
        db::kv_set(db, KV_KEY, &serde_json::to_string(self)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consent_rows_are_exactly_the_ui_spec_ones() {
        let spec =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../docs/UI_SPEC.md"))
                .expect("UI_SPEC.md");
        let spec = spec.split_whitespace().collect::<Vec<_>>().join(" ");
        let text = consent_text();
        for row in &text.sent {
            let line = if row.detail.is_empty() {
                row.item.to_owned()
            } else {
                format!("{}: {}", row.item, row.detail)
            };
            assert!(spec.contains(&format!("\"{line}\"")), "{line}");
        }
        for line in &text.never_sent {
            assert!(spec.contains(&format!("\"{line}\"")), "{line}");
        }
        assert!(spec.contains(text.retention_note));
        assert_eq!((text.sent.len(), text.never_sent.len()), (6, 4));
    }

    #[test]
    fn stored_shapes_and_unreadable_records() {
        let now = "2026-12-10T12:00:00Z".parse().expect("time");
        let json = |r: &ConsentRecord| serde_json::to_string(r).expect("json");
        assert_eq!(
            json(&ConsentRecord::accepted(now)),
            r#"{"version":1,"acceptedAt":"2026-12-10T12:00:00.000Z"}"#
        );
        assert_eq!(json(&ConsentRecord::declined()), r#"{"optedOut":true}"#);

        let db = Db::open_in_memory().expect("db");
        assert!(!ConsentRecord::load(&db).is_current());
        for bad in [
            "",
            "yes",
            r#"{"version":"1"}"#,
            r#"{"version":1,"optedOut":true}"#,
        ] {
            db::kv_set(&db, KV_KEY, bad).expect("kv");
            assert!(!ConsentRecord::load(&db).is_current(), "{bad}");
        }
        ConsentRecord::accepted(now).save(&db).expect("save");
        assert!(ConsentRecord::load(&db).is_current());
    }
}
