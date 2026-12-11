//! What each route asks for: its input check and its [`super::run::RunRequest`].
//! [`super::service::CoachService`] runs them.

pub mod ask;
pub mod company_summary;
pub mod daily_brief;
pub mod explain_term;
pub mod monthly_review;
pub mod nl_alert;
pub mod nl_screener;
pub mod plan_draft;
pub mod pretrade;
pub mod reason_tag;
pub mod rebalance;
pub mod thesis_revisit;

use std::collections::BTreeMap;

use super::context::RouteData;
use super::route::CoachRoute;
use super::run::{Output, RunRequest};
use super::settings::RouteSettings;
use crate::error::AppError;

/// `coach_nl_screener` and `coach_nl_alert`: characters of the user's text.
pub const MAX_TYPED_CHARS: usize = 500;
pub const MSG_TYPED_EMPTY: &str = "Type what you're looking for.";
pub const MSG_TYPED_TOO_LONG: &str = "Use 500 characters or fewer.";

/// `validation` with one field.
pub(super) fn invalid(field: &str, message: &str) -> AppError {
    AppError::validation(BTreeMap::from([(field.to_owned(), message.to_owned())]))
}

/// A request about one short text the user typed.
fn typed(
    route: CoachRoute,
    settings: RouteSettings,
    text: String,
    output: Output,
) -> Result<RunRequest, AppError> {
    if text.trim().is_empty() {
        return Err(invalid("text", MSG_TYPED_EMPTY));
    }
    if text.chars().count() > MAX_TYPED_CHARS {
        return Err(invalid("text", MSG_TYPED_TOO_LONG));
    }
    Ok(RunRequest {
        route,
        model: settings.model,
        effort: settings.effort,
        question: Some(text),
        history: vec![],
        screen: None,
        data: RouteData::default(),
        output,
        cache: None,
    })
}

/// The model writes `""` for "none".
fn optional(text: Option<String>) -> Option<String> {
    text.filter(|t| !t.trim().is_empty())
}
