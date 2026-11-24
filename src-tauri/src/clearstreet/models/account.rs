//! `Account` (GET /v1/accounts, /v1/accounts/{id}).

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AccountType {
    Customer,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AccountStatus {
    Active,
    Inactive,
    Closed,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AccountSubtype {
    Cash,
    Margin,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AccountHolderEntityKind {
    NaturalPerson,
    LegalEntity,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Account {
    pub id: i64,
    pub account_holder_entity_id: i64,
    pub account_holder_entity_kind: AccountHolderEntityKind,
    pub full_name: String,
    pub short_name: String,
    pub open_date: NaiveDate,
    #[serde(default)]
    pub close_date: Option<NaiveDate>,
    pub options_level: i64,
    pub status: AccountStatus,
    pub subtype: AccountSubtype,
    #[serde(rename = "type")]
    pub account_type: AccountType,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clearstreet::models::fixtures::data_of_all;

    #[test]
    fn parses_spec_examples() {
        let lists: Vec<Vec<Account>> = data_of_all("accounts");
        let accounts = &lists[0];
        assert!(!accounts.is_empty());
        assert!(accounts.iter().any(|a| a.status == AccountStatus::Active));
    }
}
