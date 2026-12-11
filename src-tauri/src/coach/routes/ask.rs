//! `coach_ask`: a typed question, with the earlier turns of its conversation.

use serde::{Deserialize, Serialize};

use super::invalid;
use crate::coach::context::{CoachScreenContext, RouteData, Turn};
use crate::coach::route::CoachRoute;
use crate::coach::run::{Output, RunRequest};
use crate::coach::settings::RouteSettings;
use crate::error::AppError;

/// Characters, not bytes. The UI counts UTF-16 units, which are never fewer.
pub const MAX_QUESTION_CHARS: usize = 4_000;
pub const MSG_EMPTY: &str = "Type a question.";
pub const MSG_TOO_LONG: &str = "Use 4,000 characters or fewer.";

/// IPC.md `coach_ask`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AskRequest {
    #[serde(default)]
    pub conversation_id: Option<String>,
    /// Sent exactly as typed.
    pub text: String,
    pub context: CoachScreenContext,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AskStarted {
    pub request_id: String,
    pub conversation_id: String,
}

pub fn check(text: &str) -> Result<(), AppError> {
    if text.trim().is_empty() {
        Err(invalid("text", MSG_EMPTY))
    } else if text.chars().count() > MAX_QUESTION_CHARS {
        Err(invalid("text", MSG_TOO_LONG))
    } else {
        Ok(())
    }
}

pub fn request(
    settings: RouteSettings,
    text: String,
    screen: CoachScreenContext,
    history: Vec<Turn>,
) -> RunRequest {
    RunRequest {
        route: CoachRoute::Ask,
        model: settings.model,
        effort: settings.effort,
        question: Some(text),
        history,
        screen: Some(screen),
        data: RouteData::default(),
        output: Output::Text,
        cache: None,
    }
}
