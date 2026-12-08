//! Enums shared by several models.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Side {
    Buy,
    Sell,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SecurityType {
    CommonStock,
    Index,
    Option,
    Cash,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OrderType {
    Market,
    Limit,
    Stop,
    StopLimit,
    TrailingStop,
    TrailingStopLimit,
    /// Never sent in a request (validation rejects it).
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TimeInForce {
    Day,
    GoodTillCancel,
    ImmediateOrCancel,
    FillOrKill,
    GoodTillDate,
    AtOpen,
    AtClose,
    /// Never sent in a request (validation rejects it).
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OrderStatus {
    PendingNew,
    Queued,
    PendingTrigger,
    New,
    PartiallyFilled,
    Filled,
    Canceled,
    Rejected,
    Expired,
    PendingCancel,
    PendingReplace,
    Replaced,
    DoneForDay,
    Stopped,
    Suspended,
    Calculated,
    /// **Local only**, never from the API: a submit whose outcome is unknown, shown by
    /// `list_orders` from the `unknown_orders` table (IPC.md). Serialised as `"UNKNOWN"`;
    /// an API value `"UNKNOWN"` would still deserialise as [`Self::Other`].
    #[serde(skip_deserializing)]
    Unknown,
    #[serde(other)]
    Other,
}

impl OrderStatus {
    /// The "open" set used by `list_orders` and short detection (IPC.md, SAFETY.md §3).
    pub fn is_open(self) -> bool {
        matches!(
            self,
            Self::PendingNew
                | Self::Queued
                | Self::PendingTrigger
                | Self::New
                | Self::PartiallyFilled
                | Self::PendingCancel
                | Self::PendingReplace
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TrailingOffsetType {
    Price,
    Bps,
    #[serde(other)]
    Other,
}

/// `RequestPositionEffect`: client-attested open/close intent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PositionIntent {
    Open,
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ShortableAttribute {
    EasyToBorrow,
    HardToBorrow,
    NotShortable,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum NotShortableReason {
    InsufficientLocateInventory,
    UnsupportedSecurity,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MarginType {
    Other,
    None,
    PortfolioMargin,
    RiskBasedHaircutBrokerDealer,
    RegT,
    RiskBasedHaircutMarketMaker,
    Ciro,
    FuturesNlv,
    FuturesTotEq,
    /// Anything new; treated like `Other` (not a margin account for shorting, S-7).
    #[serde(other)]
    Unknown,
}

impl MarginType {
    /// SAFETY.md S-7: shorts need a margin account; `NONE`, `OTHER` and unknown values
    /// don't count.
    pub fn allows_shorting(self) -> bool {
        !matches!(self, Self::None | Self::Other | Self::Unknown)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unknown_enum_values_map_to_other() {
        assert_eq!(
            serde_json::from_value::<OrderStatus>(json!("BRAND_NEW")).ok(),
            Some(OrderStatus::Other)
        );
        assert_eq!(
            serde_json::from_value::<Side>(json!("SELL_SHORT")).ok(),
            Some(Side::Other)
        );
        assert_eq!(
            serde_json::from_value::<MarginType>(json!("NEW_KIND")).ok(),
            Some(MarginType::Unknown)
        );
    }

    #[test]
    fn enums_use_the_api_spelling() {
        assert_eq!(
            serde_json::to_value(TimeInForce::GoodTillCancel).ok(),
            Some(json!("GOOD_TILL_CANCEL"))
        );
        assert_eq!(
            serde_json::to_value(OrderType::TrailingStopLimit).ok(),
            Some(json!("TRAILING_STOP_LIMIT"))
        );
        assert_eq!(
            serde_json::to_value(MarginType::RegT).ok(),
            Some(json!("REG_T"))
        );
        assert_eq!(
            serde_json::to_value(PositionIntent::Close).ok(),
            Some(json!("CLOSE"))
        );
    }

    #[test]
    fn s7_margin_types_that_allow_shorting() {
        assert!(MarginType::RegT.allows_shorting());
        assert!(MarginType::PortfolioMargin.allows_shorting());
        assert!(!MarginType::None.allows_shorting());
        assert!(!MarginType::Other.allows_shorting());
        assert!(!MarginType::Unknown.allows_shorting());
    }

    #[test]
    fn open_statuses() {
        assert!(OrderStatus::PartiallyFilled.is_open());
        assert!(!OrderStatus::Filled.is_open());
        assert!(!OrderStatus::Other.is_open());
    }
}
