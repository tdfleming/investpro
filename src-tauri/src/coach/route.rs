//! The coach's routes and their fixed properties (IPC.md § Coach route table). The model and
//! effort are only defaults (the user can change them in Settings → Coach); the output limit
//! and whether a route streams are not configurable.

use serde::{Deserialize, Serialize};

use super::api::{CoachEffort, CoachModel};

/// IPC.md `CoachRoute`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoachRoute {
    ExplainTerm,
    Ask,
    CompanySummary,
    PretradeReview,
    DailyBrief,
    MonthlyReview,
    NlScreener,
    NlAlert,
    Rebalance,
    PlanDraft,
    TradeReasonTag,
    ThesisRevisit,
}

impl CoachRoute {
    pub const ALL: [CoachRoute; 12] = [
        Self::ExplainTerm,
        Self::Ask,
        Self::CompanySummary,
        Self::PretradeReview,
        Self::DailyBrief,
        Self::MonthlyReview,
        Self::NlScreener,
        Self::NlAlert,
        Self::Rebalance,
        Self::PlanDraft,
        Self::TradeReasonTag,
        Self::ThesisRevisit,
    ];

    /// The wire name, also used in `coach_usage.route` and the prompts' `route:` line.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ExplainTerm => "explain_term",
            Self::Ask => "ask",
            Self::CompanySummary => "company_summary",
            Self::PretradeReview => "pretrade_review",
            Self::DailyBrief => "daily_brief",
            Self::MonthlyReview => "monthly_review",
            Self::NlScreener => "nl_screener",
            Self::NlAlert => "nl_alert",
            Self::Rebalance => "rebalance",
            Self::PlanDraft => "plan_draft",
            Self::TradeReasonTag => "trade_reason_tag",
            Self::ThesisRevisit => "thesis_revisit",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.as_str() == s)
    }

    /// Haiku for the four cheap routes, Opus for the rest (user decision, OQ-1).
    pub fn default_model(self) -> CoachModel {
        match self {
            Self::ExplainTerm | Self::NlScreener | Self::NlAlert | Self::TradeReasonTag => {
                CoachModel::Haiku
            }
            _ => CoachModel::Opus,
        }
    }

    pub fn default_effort(self) -> CoachEffort {
        match self {
            Self::ExplainTerm | Self::NlScreener | Self::NlAlert | Self::TradeReasonTag => {
                CoachEffort::Low
            }
            Self::MonthlyReview | Self::Rebalance => CoachEffort::High,
            _ => CoachEffort::Medium,
        }
    }

    pub fn max_tokens(self) -> u32 {
        match self {
            Self::TradeReasonTag => 500,
            Self::ExplainTerm | Self::NlAlert => 2_000,
            Self::PretradeReview | Self::NlScreener | Self::ThesisRevisit => 4_000,
            Self::CompanySummary | Self::PlanDraft => 8_000,
            Self::Ask | Self::DailyBrief | Self::Rebalance => 16_000,
            Self::MonthlyReview => 32_000,
        }
    }

    /// Whether the answer is streamed to the UI.
    pub fn streams(self) -> bool {
        matches!(self, Self::Ask | Self::DailyBrief | Self::MonthlyReview)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_match_serde_and_round_trip() {
        for route in CoachRoute::ALL {
            assert_eq!(
                serde_json::to_value(route).expect("json"),
                serde_json::json!(route.as_str())
            );
            assert_eq!(CoachRoute::parse(route.as_str()), Some(route));
        }
        assert_eq!(CoachRoute::parse("submit_order"), None);
    }

    #[test]
    fn cheap_routes_default_to_haiku_low_and_the_rest_to_opus() {
        let cheap: Vec<_> = CoachRoute::ALL
            .into_iter()
            .filter(|r| r.default_model() == CoachModel::Haiku)
            .map(CoachRoute::as_str)
            .collect();
        assert_eq!(
            cheap,
            [
                "explain_term",
                "nl_screener",
                "nl_alert",
                "trade_reason_tag"
            ]
        );
        for route in CoachRoute::ALL {
            let haiku = route.default_model() == CoachModel::Haiku;
            assert_eq!(haiku, route.default_effort() == CoachEffort::Low);
        }
    }
}
