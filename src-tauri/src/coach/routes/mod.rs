//! What each route asks for: its input check and its [`super::run::RunRequest`].
//! [`super::service::CoachService`] runs them.

pub mod ask;
pub mod company_summary;
pub mod daily_brief;
pub mod explain_term;
pub mod pretrade;
pub mod reason_tag;

use std::collections::BTreeMap;

use crate::error::AppError;

/// `validation` with one field.
pub(super) fn invalid(field: &str, message: &str) -> AppError {
    AppError::validation(BTreeMap::from([(field.to_owned(), message.to_owned())]))
}
