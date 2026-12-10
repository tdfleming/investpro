//! The poll intervals, as shown read-only in Settings → Polling (UI_SPEC §5.10, task
//! P8-03; IPC.md `get_poll_intervals`). Built from the same constants the pollers are
//! registered with, so the UI never keeps its own copy of them.

use std::time::Duration;

use serde::Serialize;

use crate::omni::poller::{FIRST_DELAY, IDLE_INTERVAL, MAX_DELAY};
use crate::pollers::PollerKind;
use crate::pollers::clock::CLOCK_INTERVAL;
use crate::pollers::orders::{ORDERS_ACTIVE_INTERVAL, ORDERS_INTERVALS};
use crate::pollers::portfolio::PORTFOLIO_INTERVALS;
use crate::pollers::quotes::QUOTE_INTERVALS;

/// One row of `get_poll_intervals`. Milliseconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PollInterval {
    pub poller: PollerKind,
    /// While the market is open.
    pub open_ms: u64,
    /// While the market is closed.
    pub closed_ms: u64,
    /// Faster pace while there is something to follow (orders: open orders; Omni: an
    /// answer coming in), regardless of the market.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub busy_ms: Option<u64>,
    /// Omni only: the busy pace backs off up to this.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub busy_max_ms: Option<u64>,
}

fn ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

/// Every poller's intervals, in status-bar order then the rest.
pub fn poll_intervals() -> Vec<PollInterval> {
    let row = |poller, open: Duration, closed: Duration| PollInterval {
        poller,
        open_ms: ms(open),
        closed_ms: ms(closed),
        busy_ms: None,
        busy_max_ms: None,
    };
    vec![
        row(
            PollerKind::Quotes,
            QUOTE_INTERVALS.open,
            QUOTE_INTERVALS.closed,
        ),
        row(
            PollerKind::Portfolio,
            PORTFOLIO_INTERVALS.open,
            PORTFOLIO_INTERVALS.closed,
        ),
        PollInterval {
            busy_ms: Some(ms(ORDERS_ACTIVE_INTERVAL)),
            ..row(
                PollerKind::Orders,
                ORDERS_INTERVALS.open,
                ORDERS_INTERVALS.closed,
            )
        },
        PollInterval {
            busy_ms: Some(ms(FIRST_DELAY)),
            busy_max_ms: Some(ms(MAX_DELAY)),
            ..row(PollerKind::Omni, IDLE_INTERVAL, IDLE_INTERVAL)
        },
        row(PollerKind::Clock, CLOCK_INTERVAL, CLOCK_INTERVAL),
    ]
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn matches_the_registered_pollers_and_plan_md() {
        let rows = poll_intervals();
        let by = |k: PollerKind| rows.iter().find(|r| r.poller == k).expect("row");
        assert_eq!(rows.len(), 5);
        assert_eq!(
            (
                by(PollerKind::Quotes).open_ms,
                by(PollerKind::Quotes).closed_ms
            ),
            (3_000, 60_000)
        );
        assert_eq!(
            (
                by(PollerKind::Portfolio).open_ms,
                by(PollerKind::Portfolio).closed_ms
            ),
            (10_000, 300_000)
        );
        let orders = by(PollerKind::Orders);
        assert_eq!((orders.open_ms, orders.busy_ms), (30_000, Some(2_000)));
        let omni = by(PollerKind::Omni);
        assert_eq!(
            (omni.open_ms, omni.busy_ms, omni.busy_max_ms),
            (60_000, Some(1_000), Some(5_000))
        );
        assert_eq!(by(PollerKind::Clock).closed_ms, 60_000);
    }

    #[test]
    fn serialises_camel_case_without_empty_fields() {
        let rows = serde_json::to_value(poll_intervals()).expect("json");
        assert_eq!(
            rows[0],
            json!({ "poller": "quotes", "openMs": 3000, "closedMs": 60000 })
        );
        assert_eq!(rows[2]["busyMs"], 2000);
        assert!(rows[2].get("busyMaxMs").is_none());
    }
}
