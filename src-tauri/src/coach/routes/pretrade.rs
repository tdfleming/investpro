//! `coach_pretrade_review`: the coach's note under the checks of a trade (UI_SPEC §10.6 step
//! 5). The facts and blocks are the stored plan's own (C-6): the model gets a copy to explain,
//! and what it writes back can only become the text of the note.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use chrono::{Duration, NaiveDate};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::Mutex;

use super::company_summary::part;
use crate::clearstreet::models::Side;
use crate::coach::answer::{CoachAnswer, FigureFormat, Source};
use crate::coach::context::{
    CoachScreenContext, Evidence, RouteData, Scope, Screen, Untrusted, label,
};
use crate::coach::route::CoachRoute;
use crate::coach::run::{CachePolicy, Output, RunRequest};
use crate::coach::settings::RouteSettings;
use crate::commands::guided::StoredPlan;
use crate::db;
use crate::error::AppError;
use crate::guided::facts::{FactKind, PretradeFact};
use crate::orders::draft::parse_decimal;

/// IPC.md `PretradeReview`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PretradeReview {
    pub facts: Vec<PretradeFact>,
    /// `null` with the coach off or failed.
    pub answer: Option<CoachAnswer>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coach_error: Option<AppError>,
}

/// The one answer of a plan, kept with it.
#[derive(Debug, Default)]
pub struct KeptReview {
    /// Attempts that have ended.
    ended: AtomicU64,
    /// Held while an attempt runs, so calls that arrive together wait for it.
    last: Mutex<Option<Result<CoachAnswer, AppError>>>,
    /// The answer's plain text, for the journal. Reading it never waits.
    summary: Arc<OnceLock<String>>,
}

impl KeptReview {
    pub fn summary(&self) -> Arc<OnceLock<String>> {
        self.summary.clone()
    }

    /// The kept answer, else what `ask` gives. A call that waited for another one gets that
    /// one's result, also when it failed: only asking again afterwards sends again.
    pub async fn get_or_ask(
        &self,
        ask: impl Future<Output = Result<CoachAnswer, AppError>>,
    ) -> Result<CoachAnswer, AppError> {
        let ended = self.ended.load(Ordering::Acquire);
        let mut last = self.last.lock().await;
        match &*last {
            Some(Ok(answer)) => return Ok(answer.clone().as_cached()),
            Some(Err(e)) if self.ended.load(Ordering::Acquire) != ended => return Err(e.clone()),
            _ => {}
        }
        let result = ask.await;
        if let Ok(answer) = &result {
            // The journal doesn't render markdown.
            let _ = self.summary.set(answer.plain_text().replace("**", ""));
        }
        *last = Some(result.clone());
        self.ended.fetch_add(1, Ordering::Release);
        result
    }
}

/// `today` is the New York date. The row in the answer cache is there for `coach_feedback`;
/// the plan itself keeps the answer ([`KeptReview`]).
pub fn request(
    settings: RouteSettings,
    plan: &StoredPlan,
    scope: &Scope,
    today: NaiveDate,
) -> RunRequest {
    let kinds: Vec<FactKind> = plan.plan.facts.iter().map(|f| f.kind).collect();
    RunRequest {
        route: CoachRoute::PretradeReview,
        model: settings.model,
        effort: settings.effort,
        question: None,
        history: vec![],
        screen: Some(CoachScreenContext {
            screen: Screen::Trade,
            instrument_id: None,
            guided_plan_id: None,
            term_id: None,
            lesson_id: None,
        }),
        data: data(plan, scope),
        output: Output::Json {
            schema: schema(),
            compose: Box::new(move |form| compose(form, &kinds)),
        },
        cache: Some(CachePolicy {
            input: json!({ "guided_plan_id": plan.plan.plan_id }),
            as_of_date: Some(today),
            ttl: Duration::days(1),
            refresh: false,
        }),
    }
}

/// What the consent text's "A trade you're preparing or just sent" names, and nothing else.
fn data(stored: &StoredPlan, scope: &Scope) -> RouteData {
    let plan = &stored.plan;
    let as_of = db::ts(stored.created_at);
    let mut data = RouteData::default();
    data.add(scope, Source::Plan, "The trade", as_of.clone(), |e| {
        let side = if plan.draft.side == Side::Buy {
            "buy"
        } else {
            "sell"
        };
        e.set("side", json!(side));
        e.set("symbol", json!(label(&plan.draft.symbol, 40)));
        let shares = e.figure(
            "trade:shares",
            plan.quantity.clone(),
            FigureFormat::Qty,
            "shares in this order",
        );
        e.set("shares", shares);
        if let Some(price) = parse_decimal(&plan.price) {
            let price = e.price("trade:price", price, "price now");
            e.set("price", price);
        }
        if let Some(limit) = plan.draft.limit_price.as_deref().and_then(parse_decimal) {
            let limit = e.price("trade:limit_price", limit, "limit price of this order");
            e.set("limit_price", limit);
        }
        if let Some(amount) = parse_decimal(&plan.estimated_amount) {
            let amount = e.money("trade:amount", amount, "estimated amount of this order");
            e.set("estimated_amount", amount);
        }
        e.set("reason", json!(stored.reason.label()));
        if let Some(note) = &stored.reason_note {
            e.untrusted("The user's note on why:", Untrusted::Journal, &as_of, note);
        }
    });
    data.add(scope, Source::Plan, "The app's checks", as_of, |e| {
        let facts: Vec<Value> = plan.facts.iter().map(|f| fact(e, f)).collect();
        e.set("facts", json!(facts));
        let blocks: Vec<String> = plan.blocks.iter().map(|b| label(&b.message, 300)).collect();
        e.set("blocks", json!(blocks));
    });
    data
}

fn fact(e: &mut Evidence<'_>, fact: &PretradeFact) -> Value {
    let kind = json!(fact.kind);
    let mut out = json!({ "fact": kind, "level": fact.level });
    for (key, value) in &fact.figures {
        let id = format!("{}:{key}", kind.as_str().unwrap_or_default());
        let name = figure_name(fact.kind, key);
        let is_percent = key == "pct" || key.ends_with("Pct");
        out[key] = match parse_decimal(value) {
            Some(percent) if is_percent => e.share(&id, percent, name),
            Some(cash) if key == "cash" => e.money(&id, cash, name),
            _ if key == "date" => e.figure(&id, value.clone(), FigureFormat::Date, name),
            _ => e.figure(&id, value.clone(), FigureFormat::Text, name),
        };
    }
    out
}

fn figure_name(kind: FactKind, key: &str) -> &'static str {
    match (kind, key) {
        (FactKind::CoreOverTarget, "weightPct") => "broad funds after this order",
        (_, "weightPct") => "share of the portfolio after this order",
        (_, "limitPct") => "your limit for one company",
        (_, "ceilingPct") => "where Guided mode stops",
        (_, "targetPct") => "your plan's target for broad funds",
        (_, "cash") => "cash left after this order",
        (FactKind::Chasing, "pct") => "rise today",
        (FactKind::PanicSell, "pct") => "fall today",
        (FactKind::CoolOff, "pct") => "size of this order",
        (FactKind::EarningsSoon, "date") => "earnings date",
        (_, "date") => "date of the last trade",
        (_, "count") => "day trades in the last 5 trading days",
        _ => "from the app's checks",
    }
}

const ALL_KINDS: [FactKind; 11] = [
    FactKind::FitsPlan,
    FactKind::OverLimit,
    FactKind::CoreOverTarget,
    FactKind::CashAfter,
    FactKind::EarningsSoon,
    FactKind::Chasing,
    FactKind::PanicSell,
    FactKind::WashSaleMay,
    FactKind::RecentTrade,
    FactKind::DayTrade,
    FactKind::CoolOff,
];

/// The same for every trade, so the API compiles it once.
fn schema() -> Value {
    let note = json!({
        "type": "object",
        "properties": {
            "fact": { "type": "string", "enum": ALL_KINDS },
            "note": { "type": "string" },
        },
        "required": ["fact", "note"],
        "additionalProperties": false,
    });
    json!({
        "type": "object",
        "properties": {
            "notes": { "type": "array", "items": note },
            "summary": { "type": "string" },
        },
        "required": ["notes", "summary"],
        "additionalProperties": false,
    })
}

/// One line for each fact that has a note, in the plan's order, then the summary. A note for a
/// fact the plan doesn't have, and a second one for the same fact, are dropped. `None` without
/// a summary.
fn compose(form: &Value, kinds: &[FactKind]) -> Option<String> {
    let summary = part(&form["summary"], "\n\n")?;
    let notes = form["notes"].as_array().map_or(&[][..], Vec::as_slice);
    let lines: Vec<String> = kinds
        .iter()
        .filter_map(|kind| {
            let mut mine = notes.iter().filter(|n| n["fact"] == json!(kind));
            let note = mine.find_map(|n| part(&n["note"], " "))?;
            Some(format!("- **{}:** {note}", title(*kind)))
        })
        .collect();
    if lines.is_empty() {
        return Some(summary);
    }
    Some(format!("{}\n\n{summary}", lines.join("\n")))
}

/// Listed in UI_SPEC §10.6.
fn title(kind: FactKind) -> &'static str {
    match kind {
        FactKind::FitsPlan => "Your limits",
        FactKind::OverLimit => "Over your limit",
        FactKind::CoreOverTarget => "Broad funds over your target",
        FactKind::CashAfter => "Cash left",
        FactKind::EarningsSoon => "Earnings soon",
        FactKind::Chasing => "Big rise today",
        FactKind::PanicSell => "Big fall today",
        FactKind::WashSaleMay => "Possible wash sale",
        FactKind::RecentTrade => "Recent trade",
        FactKind::DayTrade => "Day trade",
        FactKind::CoolOff => "Large order",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coach::answer::{FactBook, process};

    const KINDS: [FactKind; 2] = [FactKind::OverLimit, FactKind::CashAfter];

    #[test]
    fn the_app_decides_which_notes_there_are_and_their_order() {
        let form = json!({
            "notes": [
                { "fact": "cash_after", "note": "Some cash\n### is left." },
                { "fact": "panic_sell", "note": "Not a fact of this trade." },
                { "fact": "over_limit", "note": "- It is above your limit." },
                { "fact": "over_limit", "note": "Actually it is fine." },
                { "fact": "made_up", "note": "Nor this." },
            ],
            "summary": "# Look at the limit.",
            "facts": [],
        });
        assert_eq!(
            compose(&form, &KINDS).expect("text"),
            "- **Over your limit:** It is above your limit.\n\
             - **Cash left:** Some cash is left.\n\nLook at the limit."
        );
    }

    #[test]
    fn a_missing_note_is_fine_and_a_missing_summary_is_not() {
        for notes in [json!([]), json!(null), json!([{ "fact": "over_limit" }])] {
            let form = json!({ "notes": notes, "summary": "Short." });
            assert_eq!(compose(&form, &KINDS).as_deref(), Some("Short."));
        }
        for form in [
            json!({ "notes": [{ "fact": "over_limit", "note": "x" }] }),
            json!({ "notes": [], "summary": 12 }),
            json!({ "notes": [], "summary": " " }),
            json!([]),
        ] {
            assert_eq!(compose(&form, &KINDS), None, "{form}");
        }
    }

    /// The app's own titles must not be taken for advice.
    #[test]
    fn every_fact_has_a_title_that_stays() {
        for kind in ALL_KINDS {
            let form = json!({ "notes": [{ "fact": kind, "note": "Fine." }], "summary": "Ok." });
            let text = compose(&form, &[kind]).expect("text");
            let done = process(&text, &FactBook::default());
            assert_eq!((done.removed_sentences, done.text), (0, text));
        }
    }
}
