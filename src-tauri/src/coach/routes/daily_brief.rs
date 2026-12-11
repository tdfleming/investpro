//! `coach_daily_brief`: "Today's brief" on the Today page. Only ever asked for by the user
//! (OQ-9), streamed, and kept for the New York day it is about.

use chrono::{Duration, NaiveDate};
use serde::Serialize;
use serde_json::json;

use crate::coach::answer::CoachAnswer;
use crate::coach::context::{CoachScreenContext, RouteData, Screen};
use crate::coach::route::CoachRoute;
use crate::coach::run::{CachePolicy, Output, RunRequest};
use crate::coach::settings::RouteSettings;

/// IPC.md `DailyBriefResult`: `{ cached }` or `{ requestId }`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DailyBrief {
    Cached(Box<CoachAnswer>),
    /// The answer arrives in `coach-response` events.
    RequestId(String),
}

/// `today` is the New York date. The money, the account and the plan version are part of the
/// key of every answer about the user ([`crate::coach::run`]).
pub fn request(settings: RouteSettings, refresh: bool, today: NaiveDate) -> RunRequest {
    RunRequest {
        route: CoachRoute::DailyBrief,
        model: settings.model,
        effort: settings.effort,
        question: None,
        history: vec![],
        screen: Some(CoachScreenContext {
            screen: Screen::Today,
            instrument_id: None,
            guided_plan_id: None,
            term_id: None,
            lesson_id: None,
        }),
        data: RouteData::default(),
        output: Output::Text,
        cache: Some(CachePolicy {
            input: json!({}),
            as_of_date: Some(today),
            ttl: Duration::days(1),
            refresh,
        }),
    }
}
