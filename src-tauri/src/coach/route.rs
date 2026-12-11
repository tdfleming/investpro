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

    /// Whether the request is sent as a stream. Also for long structured answers, which would
    /// not be complete within the time a whole reply gets: [`super::run`] collects those, and
    /// nothing partial reaches the UI (IPC.md).
    pub fn uses_stream(self) -> bool {
        self.streams()
            || matches!(
                self,
                Self::CompanySummary | Self::Rebalance | Self::PlanDraft
            )
    }

    /// Whether the answer can depend on whose money it is. If not, the kind of money isn't
    /// sent, and a stored answer is the same for every account, plan and kind of money. A
    /// route that returns false must not have a tool that reads the user's data.
    pub fn about_the_user(self) -> bool {
        !matches!(self, Self::ExplainTerm | Self::CompanySummary)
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

    /// SAFETY.md §9.4: what may be stored for everyone can't read anything of the user's.
    #[test]
    fn a_route_that_is_not_about_the_user_has_no_tool_that_reads_their_data() {
        let personal = [
            "get_holdings",
            "get_balances_summary",
            "get_plan",
            "get_journal",
            "get_profile_summary",
            "get_portfolio_history",
        ];
        for route in CoachRoute::ALL.into_iter().filter(|r| !r.about_the_user()) {
            for tool in crate::coach::tools::definitions(route) {
                let name = tool["name"].as_str().expect("name");
                assert!(!personal.contains(&name), "{route:?}: {name}");
            }
        }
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
