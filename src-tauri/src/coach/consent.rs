//! Consent for what the coach sends (SAFETY.md C-10, UI_SPEC.md §10.10). Nothing is sent
//! before the user accepts the current text, and nothing after they opt out.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::db::{self, Db};
use crate::error::AppError;

/// Raise this whenever the text below changes what is sent: everyone is asked again.
pub const CONSENT_VERSION: u32 = 2;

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
            row(
                "Your plan and your About you answers",
                "goals, time frame, experience, comfort with risk, emergency fund, debt, your limits, and how your holdings compare with your plan",
            ),
            row(
                "Your holdings",
                "names, tickers, number of shares, value, average cost, today's change and share of your portfolio (real or practice)",
            ),
            row(
                "Your cash and portfolio value",
                "now and, with real money, on past days",
            ),
            row(
                "Your journal",
                "dates, what you bought or sold, your reasons, outcomes and your notes, for any question that needs them",
            ),
            row(
                "A trade you're preparing or just sent",
                "what you would buy or sell, how much, the price, your reason and note, and the app's checks of it",
            ),
            row(
                "Prices, company data, news, events, analyst ratings and earnings calls",
                "for the companies and funds involved or found in a search",
            ),
            row(
                "Your question",
                "or what you type for a search or an alert, with your earlier questions and the coach's answers in the same conversation",
            ),
            row(
                "Where you are in the app",
                "the screen, the company, word or lesson on it, today's date, and whether you use practice or real money",
            ),
            row(
                "The app's own word list, lessons and list of broad funds",
                "",
            ),
        ],
        never_sent: vec![
            "Your ClearStreet API key",
            "Your Anthropic API key, except to Anthropic as the sign-in for each request",
            "Your account number or name, unless you type it yourself in a question, note or plan",
            "Anything while the coach is off",
        ],
        provider: "Anthropic (Claude)",
        retention_note: "Anthropic's own terms and data rules apply to what is sent. The coach is educational, not investment advice, and it can be wrong.",
    }
}

/// What `kv` holds: `{"version":2,"acceptedAt":"…"}` or `{"optedOut":true}`.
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
        assert_eq!((text.sent.len(), text.never_sent.len()), (9, 4));
    }

    /// SAFETY.md C-10: each tool of `ask`, which has them all, is named by a row, and a new tool
    /// needs a look at the text.
    #[test]
    fn every_tool_is_covered_by_a_row() {
        let text = consent_text();
        let rows: Vec<String> = text
            .sent
            .iter()
            .map(|r| format!("{}: {}", r.item, r.detail))
            .collect();
        for tool in crate::coach::tools::TOOL_ALLOWLIST {
            let words: &[&str] = match tool {
                "get_plan" => &["Your plan", "your limits", "compare with your plan"],
                "get_profile_summary" => &[
                    "goals",
                    "time frame",
                    "experience",
                    "emergency fund",
                    "debt",
                ],
                "get_holdings" => &["average cost", "today's change", "share of your portfolio"],
                "get_balances_summary" => &["Your cash"],
                "get_portfolio_history" => &["on past days"],
                "get_journal" => &[
                    "Your journal",
                    "dates",
                    "bought or sold",
                    "outcomes",
                    "notes",
                ],
                "get_quote" | "get_daily_closes" => &["Prices"],
                "get_instrument" | "get_fundamentals" | "get_screener_catalog" => &["company data"],
                "search_instruments" | "run_screener" => &["found in a search"],
                "get_news" => &["news"],
                "get_events" => &["events"],
                "get_analyst_consensus" => &["analyst ratings"],
                "get_transcript_excerpt" => &["earnings calls"],
                "get_lesson" => &["lessons"],
                "get_glossary_term" => &["word list"],
                "get_broad_funds" => &["list of broad funds"],
                other => panic!("{other} isn't in the consent text"),
            };
            assert!(
                rows.iter().any(|r| words.iter().all(|w| r.contains(w))),
                "{tool}: {words:?}"
            );
        }
    }

    #[test]
    fn stored_shapes_and_unreadable_records() {
        let now = "2026-12-10T12:00:00Z".parse().expect("time");
        let json = |r: &ConsentRecord| serde_json::to_string(r).expect("json");
        assert_eq!(
            json(&ConsentRecord::accepted(now)),
            r#"{"version":2,"acceptedAt":"2026-12-10T12:00:00.000Z"}"#
        );
        assert_eq!(json(&ConsentRecord::declined()), r#"{"optedOut":true}"#);

        let db = Db::open_in_memory().expect("db");
        assert!(!ConsentRecord::load(&db).is_current());
        for bad in [
            "",
            "yes",
            r#"{"version":"1"}"#,
            r#"{"version":2,"optedOut":true}"#,
        ] {
            db::kv_set(&db, KV_KEY, bad).expect("kv");
            assert!(!ConsentRecord::load(&db).is_current(), "{bad}");
        }
        ConsentRecord::accepted(now).save(&db).expect("save");
        assert!(ConsentRecord::load(&db).is_current());
    }
}
