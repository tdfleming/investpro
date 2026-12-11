//! `coach_thesis_revisit`: "Revisit why you bought it" on a Guided holding (N6 decisions). The
//! user's own buy reasons for the instrument go in the prompt; the model compares them with
//! today and asks questions back. It never says whether to keep it. Not streamed, not kept.

use chrono::{DateTime, Utc};
use serde_json::json;

use super::invalid;
use crate::coach::answer::Source;
use crate::coach::context::{
    CoachScreenContext, RouteData, Scope, Screen, Untrusted, is_uuid, label,
};
use crate::coach::route::CoachRoute;
use crate::coach::run::{Output, RunRequest};
use crate::coach::settings::RouteSettings;
use crate::commands::accounts::new_york_date;
use crate::db::{self, JournalKind, JournalRow};
use crate::error::AppError;
use crate::guided::journal::{Outcome, TradeReason};

pub const MSG_NO_REASON: &str = "There's no reason saved for this one yet.";
/// Buys sent, newest first.
pub const MAX_BUYS: usize = 10;

/// The instrument id, lower case. `validation` `details.instrumentId` when it isn't one.
pub fn instrument_id(id: &str) -> Result<String, AppError> {
    if !is_uuid(id) {
        return Err(invalid("instrumentId", "That isn't a valid instrument id."));
    }
    Ok(id.to_ascii_lowercase())
}

/// The journal's buys among `rows` (one instrument, one kind of money, newest first).
pub fn buys(rows: Vec<JournalRow>) -> Vec<JournalRow> {
    rows.into_iter()
        .filter(|r| r.kind == JournalKind::Trade && r.side.as_deref() == Some("BUY"))
        .collect()
}

/// `buys` must not be empty: the service answers [`MSG_NO_REASON`] first.
pub fn request(
    settings: RouteSettings,
    instrument_id: String,
    scope: &Scope,
    buys: &[JournalRow],
    now: DateTime<Utc>,
) -> RunRequest {
    let mut data = RouteData::default();
    data.add(
        scope,
        Source::Journal,
        "Why you bought it",
        db::ts(now),
        |e| {
            if let Some(symbol) = buys.iter().find_map(|b| b.symbol.as_deref()) {
                e.set("symbol", json!(label(symbol, 40)));
            }
            e.set("money", json!(scope.money));
            e.set("buys_found", json!(buys.len()));
            let mut sent = Vec::new();
            for (i, row) in buys.iter().take(MAX_BUYS).enumerate() {
                let day = new_york_date(row.created_at).to_string();
                let mut entry = json!({ "buy": i + 1, "date": day });
                if let Some(reason) = &row.reason {
                    let reason: TradeReason =
                        serde_json::from_value(json!(reason)).unwrap_or(TradeReason::Other);
                    entry["reason"] = json!(reason.label());
                }
                if let Some(outcome) = row.outcome {
                    entry["outcome"] = json!(Outcome::from(outcome));
                }
                let words = [&row.reason_note, &row.note, &row.outcome_note];
                let words: Vec<&str> = words.into_iter().flatten().map(String::as_str).collect();
                if words.iter().any(|w| !w.trim().is_empty()) {
                    let intro = format!("What the user wrote with buy {}:", i + 1);
                    e.untrusted(&intro, Untrusted::Journal, &day, &words.join("\n"));
                }
                sent.push(entry);
            }
            e.set("buys", json!(sent));
        },
    );
    RunRequest {
        route: CoachRoute::ThesisRevisit,
        model: settings.model,
        effort: settings.effort,
        question: None,
        history: vec![],
        screen: Some(CoachScreenContext {
            screen: Screen::Holdings,
            instrument_id: Some(instrument_id),
            guided_plan_id: None,
            term_id: None,
            lesson_id: None,
        }),
        data,
        output: Output::Text,
        cache: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::JournalMoney;
    use crate::testing::fake_reads::{APPLE, journal_row};

    #[test]
    fn only_trade_buys_count() {
        let sell = JournalRow {
            side: Some("SELL".into()),
            ..journal_row(JournalMoney::Real, "AAPL", APPLE, "")
        };
        let note = JournalRow {
            kind: JournalKind::Note,
            side: None,
            ..journal_row(JournalMoney::Real, "AAPL", APPLE, "")
        };
        let buy = journal_row(JournalMoney::Real, "AAPL", APPLE, "Why");
        assert!(buys(vec![sell.clone(), note.clone()]).is_empty());
        assert_eq!(buys(vec![sell, buy.clone(), note]), vec![buy]);
    }

    #[test]
    fn the_id_must_be_a_uuid() {
        assert_eq!(instrument_id(&APPLE.to_uppercase()).expect("ok"), APPLE);
        let err = instrument_id("AAPL").expect_err("not an id");
        assert!(err.details.expect("details").contains_key("instrumentId"));
    }
}
