//! `trade_reason_tag`: which of the listed reasons the user's own words for a sent trade come
//! closest to, when they chose "Other". There is no command: `commands/coach.rs` runs it in
//! the background after a submit.

use serde_json::{Value, json};

use crate::clearstreet::models::Side;
use crate::coach::answer::Source;
use crate::coach::context::{RouteData, Scope, Untrusted};
use crate::coach::route::CoachRoute;
use crate::coach::run::{Output, RunRequest};
use crate::coach::settings::RouteSettings;
use crate::db;
use crate::guided::journal::{TradeReason, TradeToTag};

/// The reasons the Guided trade offers for this side (UI_SPEC §10.6 step 2).
fn choices(side: Side) -> &'static [TradeReason] {
    use TradeReason as R;
    match side {
        Side::Buy => &[
            R::CorePlan,
            R::LongTermBelief,
            R::Rebalancing,
            R::Recommended,
            R::GoingUpFast,
            R::Other,
        ],
        _ => &[R::Rebalancing, R::NeedCash, R::ThesisChanged, R::Other],
    }
}

pub fn request(settings: RouteSettings, trade: &TradeToTag, scope: &Scope) -> RunRequest {
    let mut data = RouteData::default();
    let as_of = db::ts(trade.created_at);
    data.add(scope, Source::Journal, "The trade", as_of.clone(), |e| {
        let did = if trade.side == Side::Buy {
            "bought"
        } else {
            "sold"
        };
        e.set("what_they_did", json!(did));
        e.untrusted(
            "Why, in the user's words:",
            Untrusted::Journal,
            &as_of,
            &trade.note,
        );
    });
    let tags: Vec<&str> = choices(trade.side).iter().map(|r| r.as_str()).collect();
    RunRequest {
        route: CoachRoute::TradeReasonTag,
        model: settings.model,
        effort: settings.effort,
        question: None,
        history: vec![],
        screen: None,
        data,
        output: Output::Json {
            schema: json!({
                "type": "object",
                "properties": { "tag": { "type": "string", "enum": tags } },
                "required": ["tag"],
                "additionalProperties": false,
            }),
            compose: Box::new(|form| form["tag"].as_str().map(str::to_owned)),
        },
        cache: None,
    }
}

/// `None` for "other", which says nothing new, and for anything that isn't a choice.
pub fn tag(side: Side, form: &Value) -> Option<TradeReason> {
    let tag = form["tag"].as_str()?;
    let mut choices = choices(side).iter().copied();
    choices.find(|r| *r != TradeReason::Other && r.as_str() == tag)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_reason_offered_for_that_side_is_a_tag() {
        for (side, text, expected) in [
            (
                Side::Buy,
                json!("going_up_fast"),
                Some(TradeReason::GoingUpFast),
            ),
            (Side::Sell, json!("going_up_fast"), None),
            (Side::Sell, json!("need_cash"), Some(TradeReason::NeedCash)),
            (Side::Buy, json!("need_cash"), None),
            (Side::Buy, json!("other"), None),
            (Side::Buy, json!("made_up"), None),
            (Side::Buy, json!(3), None),
            (Side::Buy, json!(null), None),
        ] {
            assert_eq!(tag(side, &json!({ "tag": text })), expected, "{text}");
        }
    }
}
