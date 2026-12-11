//! `coach_explain_term`: "Ask the coach about this" on a glossary word.

use chrono::Duration;
use serde_json::json;

use super::invalid;
use crate::coach::context::{CoachScreenContext, RouteData, Screen};
use crate::coach::route::CoachRoute;
use crate::coach::run::{CachePolicy, Output, RunRequest};
use crate::coach::settings::RouteSettings;
use crate::error::AppError;
use crate::learn;

const KEEP_DAYS: i64 = 30;

/// `term_id` must be in the shipped glossary. The screen the user is on isn't sent: the
/// answer is kept for every screen, so it must not depend on one.
pub fn request(settings: RouteSettings, term_id: &str) -> Result<RunRequest, AppError> {
    if !learn::glossary()?.iter().any(|t| t.id == term_id) {
        return Err(invalid("termId", "That word isn't in the glossary."));
    }
    Ok(RunRequest {
        route: CoachRoute::ExplainTerm,
        model: settings.model,
        effort: settings.effort,
        question: None,
        history: vec![],
        screen: Some(CoachScreenContext {
            screen: Screen::Other,
            instrument_id: None,
            guided_plan_id: None,
            term_id: Some(term_id.to_owned()),
            lesson_id: None,
        }),
        data: RouteData::default(),
        output: Output::Text,
        cache: Some(CachePolicy {
            input: json!({ "term_id": term_id }),
            as_of_date: None,
            ttl: Duration::days(KEEP_DAYS),
            refresh: false,
        }),
    })
}
