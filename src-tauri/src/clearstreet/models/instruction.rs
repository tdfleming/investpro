//! Option exercise instructions (GET/POST …/positions/instructions).

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::{dec, dec_opt};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PositionInstructionType {
    Exercise,
    DoNotExercise,
    ContraryExercise,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PositionInstructionStatus {
    Sent,
    Accepted,
    Rejected,
    CancelRequested,
    Cancelled,
    CancelFailed,
    Unknown,
    #[serde(other)]
    Other,
}

/// Request body item for `POST …/positions/instructions`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PositionInstructionSubmissionRequest {
    /// `ipi-<uuidv7>` (SAFETY.md S-11).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_instruction_id: Option<String>,
    pub instruction_type: PositionInstructionType,
    pub instrument_id: String,
    #[serde(with = "dec")]
    pub quantity: Decimal,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PositionInstruction {
    pub id: String,
    pub account_id: i64,
    pub client_instruction_id: String,
    pub instruction_type: PositionInstructionType,
    pub instrument_id: String,
    pub symbol: String,
    #[serde(with = "dec")]
    pub quantity: Decimal,
    #[serde(default, with = "dec_opt")]
    pub accepted_quantity: Option<Decimal>,
    pub status: PositionInstructionStatus,
    /// Only present in the POST response (SAFETY.md §5).
    #[serde(default)]
    pub rejection: Option<PositionInstructionRejection>,
    #[serde(default)]
    pub rejection_reason: Option<String>,
    #[serde(default)]
    pub created_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub updated_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub underlying_instrument_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PositionInstructionRejection {
    pub reason: String,
    pub description: String,
    pub domain: String,
    #[serde(default)]
    pub metadata: serde_json::Value,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clearstreet::models::fixtures::data_of_all;
    use rust_decimal_macros::dec;
    use serde_json::json;

    #[test]
    fn parses_list_and_submit_examples() {
        let lists: Vec<Vec<PositionInstruction>> = data_of_all("instructions");
        assert!(!lists[0].is_empty());
        let submitted: Vec<Vec<PositionInstruction>> = data_of_all("instructions_submit");
        assert!(
            submitted
                .iter()
                .flatten()
                .all(|i| i.status == PositionInstructionStatus::Accepted
                    || i.status == PositionInstructionStatus::Sent)
        );
    }

    #[test]
    fn submission_request_serialises_quantity_as_string() {
        let req = PositionInstructionSubmissionRequest {
            client_instruction_id: Some("ipi-1".into()),
            instruction_type: PositionInstructionType::DoNotExercise,
            instrument_id: "d4d5".into(),
            quantity: dec!(2),
        };
        assert_eq!(
            serde_json::to_value(req).ok(),
            Some(
                json!({ "client_instruction_id": "ipi-1", "instruction_type": "DO_NOT_EXERCISE",
                         "instrument_id": "d4d5", "quantity": "2" })
            )
        );
    }
}
