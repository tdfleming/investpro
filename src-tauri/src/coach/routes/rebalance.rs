//! `coach_rebalance`: orders that would bring the holdings back to the accepted plan (C-4).
//! They are read by [`crate::coach::proposals::rebalance_orders`]; turning them into drafts,
//! with fresh prices and the Guided rules, is `commands/rebalance.rs`.

use serde_json::{Value, json};

use crate::coach::context::RouteData;
use crate::coach::route::CoachRoute;
use crate::coach::run::{Output, RunRequest};
use crate::coach::settings::RouteSettings;

pub const MSG_NO_PLAN: &str = "Accept a plan first. The coach rebalances toward your own plan.";

pub fn request(settings: RouteSettings) -> RunRequest {
    RunRequest {
        route: CoachRoute::Rebalance,
        model: settings.model,
        effort: settings.effort,
        question: None,
        history: vec![],
        screen: None,
        data: RouteData::default(),
        output: Output::Json {
            schema: schema(),
            compose: Box::new(|form| {
                let text = form["explanation"].as_str()?.trim();
                (!text.is_empty()).then(|| text.to_owned())
            }),
        },
        // Prices and holdings change, so an older suggestion is never shown again.
        cache: None,
    }
}

fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "orders": { "type": "array", "items": {
                "type": "object",
                "properties": {
                    "instrument_id": { "type": "string" },
                    "side": { "type": "string", "enum": ["BUY", "SELL"] },
                    "quantity": { "type": "string",
                        "description": "Shares as plain text without separators, e.g. \"12\"." },
                },
                "required": ["instrument_id", "side", "quantity"],
                "additionalProperties": false,
            } },
            "explanation": { "type": "string" },
        },
        "required": ["orders", "explanation"],
        "additionalProperties": false,
    })
}
