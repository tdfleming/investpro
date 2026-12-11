//! Guided mode in the real-money gate (SAFETY.md §9.2, TASKS.md N3-02).
//!
//! When the gate's mode is Guided ([`MoneyGate::is_guided`]), `preview_batch` calls
//! [`check_batch`] after the V-rules and the short analysis and before
//! `POST …/orders/preview`. It gathers **fresh** inputs for the one pure N-rules function
//! (`guided::rules::check`): the positions, open orders and balances `preview_batch` just
//! read (S-8), the accepted plan's limits, the broad-fund list, and, only when a rule needs
//! them:
//!
//! - `GET /v1/calendars/market-hours` (not the poller cache) when a draft is a MARKET
//!   order (N-1). A failed read → `None` → the MARKET draft is blocked.
//! - `GET /v1/market-data/snapshot` for MARKET drafts and open BUY orders without a limit
//!   price (N-3, N-5, N-6 estimates). A failed read fails the preview.
//! - For a margin account under the PDT equity (N-7): the trading calendar of the last
//!   days (`TradingCalendar`, cached per date; weekdays if it can't be read) and every page
//!   of `GET …/executions` since the window start. A failed executions read → `None` →
//!   blocked (`guided_day_trades_unknown`).
//!
//! A block fails the whole preview (`blocked`, exact message; nothing stored). An allowed
//! batch stores its [`GuidedStored`] with the token, so `submit_batch` can't skip the
//! acknowledgment dialog (N-5) or the cool-off (N-6).
//!
//! [`MoneyGate::is_guided`]: super::money::MoneyGate::is_guided

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Datelike, NaiveDate, SecondsFormat, Utc, Weekday};
use serde::Serialize;
use tokio::time::Instant;

use crate::clearstreet::ClearStreetApi;
use crate::clearstreet::models::{
    AccountBalances, AccountSubtype, Execution, MarketHoursDetail, OrderType, Side,
};
use crate::clearstreet::pagination::fetch_all_complete;
use crate::commands::accounts::{MAX_PAGE_SIZE, new_york_date};
use crate::db::Db;
use crate::error::AppError;
use crate::guided::plan::accepted_plan;
use crate::guided::rules::{
    self, AccountFacts, Acknowledgment, COOL_OFF_SECONDS, GuidedCheck, GuidedWarning, HoldingFacts,
    OpenOrderFacts, PDT_EQUITY_THRESHOLD, PDT_WINDOW_TRADING_DAYS, RuleContext, RuleDraft,
    RuleLimits, RuleQuote,
};
use crate::history::TradingCalendar;
use crate::learn::BroadFunds;
use crate::mode::Money;
use crate::pollers::clock::fetch_market_hours;
use crate::pollers::quotes::fetch_snapshots;
use crate::safety::preview::AccountContext;

/// How far back the N-7 window looks for its trading days (5 of them; a week of holidays
/// is far more than ever happens).
const CALENDAR_LOOKBACK_DAYS: usize = 14;

/// The subtype (cash/margin) of an account, from the session's account list.
pub type SubtypeOf = Arc<dyn Fn(i64) -> Option<AccountSubtype> + Send + Sync>;

/// What the Guided gate reads besides the API. Installed once at startup
/// (`PreviewStore::set_guided_inputs`); without it, a Guided preview is refused.
pub struct GuidedInputs {
    pub db: Arc<Db>,
    pub broad_funds: Arc<BroadFunds>,
    pub calendar: Arc<TradingCalendar>,
    pub subtype: SubtypeOf,
}

/// IPC.md `GuidedPreviewInfo` (`PreviewResult.guided`, present only in Guided mode).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GuidedPreviewInfo {
    /// N-6: RFC 3339; `submit_batch` / `paper_submit` refuse before this instant.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cool_off_until: Option<String>,
    /// N-5: the extra "Go above your plan's limit?" acknowledgment.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acknowledge: Option<Acknowledgment>,
    pub warnings: Vec<GuidedWarning>,
}

impl GuidedPreviewInfo {
    pub fn of(check: &GuidedCheck) -> Self {
        Self {
            cool_off_until: check
                .cool_off
                .as_ref()
                .map(|c| c.until.to_rfc3339_opts(SecondsFormat::Millis, true)),
            acknowledge: check.acknowledge.clone(),
            warnings: check.warnings.clone(),
        }
    }
}

/// What the N-rules decided for a stored real batch (kept with its token).
#[derive(Debug, Clone, PartialEq)]
pub struct GuidedStored {
    pub check: GuidedCheck,
    /// N-6 on the token's own clock (`tokio::time::Instant`, like the 60 s expiry, S-6).
    pub cool_off_deadline: Option<Instant>,
}

impl GuidedStored {
    /// Starts the cool-off (if any) now: [`COOL_OFF_SECONDS`] from the moment the batch is
    /// stored. The token-clock deadline and the wall-clock `until` the UI is shown
    /// (`coolOffUntil`) come from this one moment: the instant is read first and the wall
    /// clock right after it, and `until` is rounded **up** to the millisecond it is sent
    /// with, so `coolOffUntil` is never earlier than the deadline `submit_batch` enforces
    /// (the rules' `ctx.now`, read before the preview's GETs, is not used for it).
    pub fn new(mut check: GuidedCheck) -> Self {
        let cool_off_deadline = check.cool_off.as_mut().map(|c| {
            let started = Instant::now();
            let wall = Utc::now();
            c.until = ceil_to_millis(wall + chrono::Duration::seconds(COOL_OFF_SECONDS));
            started + Duration::from_secs(COOL_OFF_SECONDS.unsigned_abs())
        });
        Self {
            check,
            cool_off_deadline,
        }
    }

    /// N-6 at submit: `blocked` "Take a moment: …" before the cool-off ends (the caller
    /// keeps the token), `None` from then on.
    pub fn cool_off_refusal(&self) -> Option<AppError> {
        let (c, deadline) = (self.check.cool_off.as_ref()?, self.cool_off_deadline?);
        let left = deadline.checked_duration_since(Instant::now())?;
        if left.is_zero() {
            return None;
        }
        let left = chrono::Duration::from_std(left).ok()?;
        rules::cool_off_refusal(c, c.until - left)
    }

    pub fn acknowledge(&self) -> Option<&Acknowledgment> {
        self.check.acknowledge.as_ref()
    }

    pub fn info(&self) -> GuidedPreviewInfo {
        GuidedPreviewInfo::of(&self.check)
    }
}

/// `t` rounded up to a whole millisecond (`coolOffUntil` is sent with milliseconds).
fn ceil_to_millis(t: DateTime<Utc>) -> DateTime<Utc> {
    let sub_ms = t.timestamp_subsec_nanos() % 1_000_000;
    if sub_ms == 0 {
        t
    } else {
        t + chrono::Duration::nanoseconds(i64::from(1_000_000 - sub_ms))
    }
}

/// Weekdays in the N-7 window the calendar says are closed. Any calendar failure → `None`
/// (logged): the rules then count weekdays over a wider window
/// (`rules::PDT_CALENDAR_FALLBACK_EXTRA_WEEKDAYS` more, the stricter answer).
pub(crate) async fn recent_holidays(
    api: &dyn ClearStreetApi,
    calendar: &TradingCalendar,
    today: NaiveDate,
) -> Option<Vec<NaiveDate>> {
    let mut holidays = Vec::new();
    let mut trading = 0usize;
    let mut d = today;
    for _ in 0..CALENDAR_LOOKBACK_DAYS {
        if !matches!(d.weekday(), Weekday::Sat | Weekday::Sun) {
            match calendar.is_trading_day(api, d).await {
                Ok(true) => trading += 1,
                Ok(false) => holidays.push(d),
                Err(e) => {
                    tracing::warn!(kind = ?e.kind, error = %e.message, request_id = ?e.request_id, "N-7 calendar read failed; counting weekdays over a wider window");
                    return None;
                }
            }
            if trading == PDT_WINDOW_TRADING_DAYS {
                break;
            }
        }
        match d.pred_opt() {
            Some(p) => d = p,
            None => break,
        }
    }
    Some(holidays)
}

/// Every execution since `from` (all pages); `None` (logged) when it can't be read or
/// the list is cut short at the page limit (a partial list could under-count day trades,
/// so N-7 blocks).
async fn executions_since(
    api: &dyn ClearStreetApi,
    account_id: i64,
    from: DateTime<Utc>,
) -> Option<Vec<Execution>> {
    let read: Result<Vec<Execution>, AppError> = fetch_all_complete(
        api,
        &format!("/v1/accounts/{account_id}/executions"),
        &[("from", from.to_rfc3339_opts(SecondsFormat::Secs, true))],
        MAX_PAGE_SIZE,
    )
    .await;
    match read {
        Ok(mut list) => {
            list.retain(|e| e.transaction_time >= from);
            Some(list)
        }
        Err(e) => {
            tracing::warn!(kind = ?e.kind, error = %e.message, request_id = ?e.request_id, "N-7 executions read failed");
            None
        }
    }
}

/// A fresh market-hours read for N-1; `None` (logged) when it fails.
pub(crate) async fn market_hours_now(api: &dyn ClearStreetApi) -> Option<MarketHoursDetail> {
    match fetch_market_hours(api).await {
        Ok(m) => Some(m),
        Err(e) => {
            tracing::warn!(kind = ?e.kind, error = %e.message, request_id = ?e.request_id, "N-1 market hours read failed");
            None
        }
    }
}

/// Gathers the fresh inputs and runs the N-rules for a real-money batch (Guided mode).
/// `account` and `balances` are the fresh reads `preview_batch` already made (S-8).
/// `Err` is the error the preview fails with (a rule block is `blocked` with its exact
/// message).
pub async fn check_batch(
    api: &dyn ClearStreetApi,
    inputs: &GuidedInputs,
    account_id: i64,
    now: DateTime<Utc>,
    account: &AccountContext,
    balances: &AccountBalances,
    drafts: &[RuleDraft<'_>],
) -> Result<GuidedCheck, AppError> {
    let db = inputs.db.clone();
    let plan = tokio::task::spawn_blocking(move || accepted_plan(&db))
        .await
        .map_err(AppError::from)??;
    let limits = RuleLimits::from_plan(plan.as_ref())?;
    let core_funds = inputs.broad_funds.list(api).await?;
    let holdings = HoldingFacts::from_positions(&account.positions)?;
    let open_orders = OpenOrderFacts::from_orders(&account.open_orders);

    // N-1: MARKET needs the regular session, from a fresh read.
    let any_market = drafts
        .iter()
        .any(|rd| rd.draft.order_type == OrderType::Market);
    let market = if any_market {
        market_hours_now(api).await
    } else {
        None
    };

    // Prices for MARKET estimates and for open BUY orders without a limit price.
    let mut ids: Vec<String> = drafts
        .iter()
        .filter(|rd| rd.draft.order_type == OrderType::Market)
        .map(|rd| rd.instrument.id.clone())
        .collect();
    ids.extend(
        open_orders
            .iter()
            .filter(|o| {
                o.side == Side::Buy
                    && (o.order_type == OrderType::Market || o.limit_price.is_none())
            })
            .filter_map(|o| o.instrument_id.clone()),
    );
    let quotes: HashMap<String, RuleQuote> = if ids.is_empty() {
        HashMap::new()
    } else {
        fetch_snapshots(api, &ids)
            .await?
            .iter()
            .map(|s| (s.instrument_id.clone(), RuleQuote::from_snapshot(s)))
            .collect()
    };

    // N-7: only a margin account under the PDT equity reads the calendar and executions.
    let facts = AccountFacts {
        margin_type: Some(balances.margin_type),
        subtype: (inputs.subtype)(account_id),
    };
    let pdt_applies = facts.is_margin() && balances.equity < PDT_EQUITY_THRESHOLD;
    let (holidays, holidays_unknown, executions) = if pdt_applies {
        let read = recent_holidays(api, &inputs.calendar, new_york_date(now)).await;
        let holidays_unknown = read.is_none();
        let holidays = read.unwrap_or_default();
        let from = rules::day_trade_window_start(now, &holidays, holidays_unknown);
        (
            holidays,
            holidays_unknown,
            executions_since(api, account_id, from).await,
        )
    } else {
        (Vec::new(), false, None)
    };

    let ctx = RuleContext {
        now,
        money: Money::Real,
        market: market.as_ref(),
        portfolio_value: Some(balances.equity),
        settled_cash: Some(balances.settled_cash),
        account: facts,
        limits,
        core_funds: &core_funds,
        holdings: &holdings,
        open_orders: &open_orders,
        quotes: &quotes,
        executions: executions.as_deref(),
        holidays: &holidays,
        holidays_unknown,
    };
    rules::check(&ctx, drafts).map_err(rules::GuidedRefusal::into_error)
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use crate::mode::Mode;
    use crate::safety::preview::PreviewStore;

    /// A real-money store in Guided mode with its inputs (empty database: no plan, so the
    /// D-N5 limits; the broad-fund list resolves against the fake).
    pub fn guided_store() -> Arc<PreviewStore> {
        let (store, _) = crate::safety::preview::test_support::store();
        store.money_gate().set_mode(Mode::Guided);
        store.set_guided_inputs(GuidedInputs {
            db: Arc::new(Db::open_in_memory().expect("db")),
            broad_funds: Arc::new(BroadFunds::new()),
            calendar: Arc::new(TradingCalendar::default()),
            subtype: Arc::new(|_| None),
        });
        store
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;
    use reqwest::Method;
    use serde_json::json;

    use super::test_support::guided_store;
    use super::*;
    use crate::error::ErrorKind;
    use crate::orders::OrderDraft;
    use crate::orders::draft::tests::limit_buy;
    use crate::safety::preview::{PreviewDeps, PreviewResult, PreviewStore, preview_batch};
    use crate::testing::fake_api::{
        AAPL_ID, ACCOUNT, FakeApi, XLE_ID, execution, market_hours, position,
    };

    fn buy(qty: &str, price: &str) -> OrderDraft {
        OrderDraft {
            quantity: qty.into(),
            limit_price: Some(price.into()),
            ..limit_buy()
        }
    }

    fn market_buy(qty: &str) -> OrderDraft {
        OrderDraft {
            quantity: qty.into(),
            order_type: OrderType::Market,
            limit_price: None,
            ..limit_buy()
        }
    }

    /// Thursday 2026-12-10 10:00 New York.
    fn thursday() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 10, 15, 0, 0)
            .single()
            .expect("t")
    }

    async fn preview_at(
        api: &FakeApi,
        store: &PreviewStore,
        drafts: &[OrderDraft],
        now: DateTime<Utc>,
    ) -> Result<PreviewResult, AppError> {
        preview_batch(
            &PreviewDeps {
                api,
                store,
                db: None,
            },
            ACCOUNT,
            drafts,
            now,
        )
        .await
    }

    async fn preview(
        api: &FakeApi,
        store: &PreviewStore,
        drafts: &[OrderDraft],
    ) -> Result<PreviewResult, AppError> {
        preview_at(api, store, drafts, Utc::now()).await
    }

    fn previews_sent(api: &FakeApi) -> usize {
        api.calls_to(Method::POST, "/orders/preview").len()
    }

    /// SAFETY.md §9.2: a block fails the whole preview with the rule's exact message,
    /// before `POST …/orders/preview`; nothing is stored.
    #[tokio::test]
    async fn guided_preview_block_fails_with_the_exact_message_and_stores_nothing() {
        let api = FakeApi::new();
        let store = guided_store();
        // 300 × 150 = 45,000 of 100,000 equity: over the 35 % ceiling.
        let err = preview(&api, &store, &[buy("300", "150")])
            .await
            .expect_err("ceiling");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(
            err.message,
            "This would make AAPL 45% of your portfolio. Guided mode stops at 35%."
        );
        assert_eq!(previews_sent(&api), 0, "ClearStreet's preview never called");
        assert!(store.is_empty(), "no token");
    }

    /// N-5 / N-6: `PreviewResult.guided` carries the cool-off and the acknowledgment
    /// (IPC.md `GuidedPreviewInfo`), and the same decision is stored with the token.
    #[tokio::test]
    async fn guided_preview_result_carries_cool_off_and_acknowledgment() {
        let api = FakeApi::new();
        let store = guided_store();
        let now = Utc::now();
        // 150 × 150 = 22,500: 22.5 % of the portfolio (over the 10 % limit and the 20 %
        // cool-off threshold).
        let res = preview_at(&api, &store, &[buy("150", "150")], now)
            .await
            .expect("preview");
        let json = serde_json::to_value(&res).expect("json");
        let g = &json["guided"];
        assert_eq!(
            g["acknowledge"],
            json!({ "symbol": "AAPL", "weightAfterPct": "22.5", "limitPct": "10", "kind": "company" })
        );
        assert_eq!(g["warnings"], json!([]));
        let until = g["coolOffUntil"].as_str().expect("coolOffUntil");
        let until = DateTime::parse_from_rfc3339(until).expect("rfc3339");
        // 30 s from when the batch was stored (not before the rules' `now`).
        let until = until.with_timezone(&Utc);
        assert!(until >= now + chrono::Duration::seconds(30));
        assert!(until <= Utc::now() + chrono::Duration::milliseconds(30_001));
        let batch = store.begin_submit(&res.token, ACCOUNT).expect("stored");
        store.cancel_submit(&res.token);
        let stored = batch.guided.as_ref().expect("guided stored with the token");
        assert!(stored.cool_off_deadline.is_some());
        assert_eq!(
            stored.info().cool_off_until.as_deref(),
            g["coolOffUntil"].as_str(),
            "what the UI got is what is stored"
        );
        assert_eq!(
            stored.acknowledge().map(|a| a.message.as_str()),
            Some("This makes AAPL 22.5% of your portfolio. Your plan's limit is 10%.")
        );
    }

    /// A small LIMIT order in a large account: no cool-off, no acknowledgment, and no
    /// read beyond today's (the broad-fund list resolves once per run).
    #[tokio::test]
    async fn guided_small_limit_order_needs_no_extra_reads() {
        let api = FakeApi::new();
        let store = guided_store();
        let res = preview(&api, &store, &[buy("1", "150")])
            .await
            .expect("preview");
        let json = serde_json::to_value(&res).expect("json");
        assert_eq!(json["guided"], json!({ "warnings": [] }));
        assert_eq!(api.gets_to("/calendars/market-hours"), 0, "no MARKET draft");
        assert_eq!(
            api.gets_to("/market-data/snapshot"),
            0,
            "priced by its limit"
        );
        assert_eq!(
            api.gets_to("/executions"),
            0,
            "equity over the PDT threshold"
        );
        assert_eq!(previews_sent(&api), 1);
    }

    /// N-1 from a fresh read: a MARKET order needs the regular session now; a failed
    /// read blocks it (never allows).
    #[tokio::test]
    async fn guided_market_order_needs_a_fresh_open_session_and_a_failed_read_blocks() {
        let snapshot = json!({
            "instrument_id": AAPL_ID, "symbol": "AAPL", "session": { "ohlv_applicable": true },
            "last_quote": { "bid": "149.90", "ask": "150.10" }, "short_sale_restricted": false
        });
        let closed = "Market orders are only placed while the market is open. Use a limit order.";

        let api = FakeApi::new()
            .with_snapshots(vec![snapshot.clone()])
            .market_hours_error(AppError::network("offline"));
        let store = guided_store();
        let err = preview(&api, &store, &[market_buy("1")])
            .await
            .expect_err("unreadable");
        assert_eq!(
            (err.kind, err.message.as_str()),
            (ErrorKind::Blocked, closed)
        );
        assert_eq!(api.gets_to("/calendars/market-hours"), 1, "read fresh");
        assert_eq!(previews_sent(&api), 0);

        let api = FakeApi::new()
            .with_snapshots(vec![snapshot.clone()])
            .with_market_hours(market_hours(false, None, "HOLIDAY", None, None));
        let err = preview(&api, &store, &[market_buy("1")])
            .await
            .expect_err("holiday");
        assert_eq!(err.message, closed);

        let api = FakeApi::new().with_snapshots(vec![snapshot]);
        let res = preview(&api, &store, &[market_buy("1")])
            .await
            .expect("open");
        assert_eq!(api.gets_to("/calendars/market-hours"), 1);
        assert_eq!(api.gets_to("/market-data/snapshot"), 1);
        assert_eq!(res.ready_count, 1);
    }

    /// N-7 from fresh executions: a margin account under 25,000 whose executions can't be
    /// read is blocked; with three day trades in the window a fourth is blocked.
    #[tokio::test]
    async fn guided_day_trades_come_from_fresh_executions_and_unreadable_blocks() {
        let small = || FakeApi::new().with_balance_field("equity", json!("20000.00"));
        let store = guided_store();
        let api = small().executions_error(AppError::server());
        let err = preview_at(&api, &store, &[buy("1", "150")], thursday())
            .await
            .expect_err("unreadable");
        assert_eq!(
            err.message,
            "Couldn't check your recent trades, so nothing was previewed. Try again."
        );
        assert_eq!(previews_sent(&api), 0);
        // Thu, Wed, Tue, Mon, Fri: one calendar read per trading day (cached per date).
        assert_eq!(api.gets_to("/calendars/market-hours"), 5);

        let api = small().with_executions(vec![
            execution("AAPL", AAPL_ID, "BUY", "1", "2026-12-08T15:00:00Z"),
            execution("AAPL", AAPL_ID, "SELL", "1", "2026-12-08T16:00:00Z"),
            execution("XLE", XLE_ID, "BUY", "1", "2026-12-09T15:00:00Z"),
            execution("XLE", XLE_ID, "SELL", "1", "2026-12-09T16:00:00Z"),
            execution("AAPL", AAPL_ID, "BUY", "1", "2026-12-10T14:40:00Z"),
            execution("AAPL", AAPL_ID, "SELL", "1", "2026-12-10T14:50:00Z"),
        ]);
        let err = preview_at(&api, &store, &[buy("1", "150")], thursday())
            .await
            .expect_err("4th day trade");
        assert_eq!(
            err.message,
            "This would be your 4th day trade in 5 trading days. Guided mode stops here to \
             avoid pattern-day-trader limits."
        );
        let from = api.calls_to(Method::GET, "/executions")[0]
            .query
            .iter()
            .find(|(k, _)| k == "from")
            .map(|(_, v)| v.clone());
        assert_eq!(
            from.as_deref(),
            Some("2026-12-04T05:00:00Z"),
            "5 trading days back"
        );
    }

    /// Review fix 2a: an executions list cut short at the page limit is treated like an
    /// unreadable one (N-7 blocks), never counted as if complete.
    #[tokio::test]
    async fn n7_executions_cut_at_the_page_limit_block() {
        let api = FakeApi::new()
            .with_balance_field("equity", json!("20000.00"))
            .executions_endless();
        let store = guided_store();
        let err = preview_at(&api, &store, &[buy("1", "150")], thursday())
            .await
            .expect_err("truncated");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(
            err.message,
            "Couldn't check your recent trades, so nothing was previewed. Try again."
        );
        assert_eq!(
            api.gets_to("/executions"),
            crate::clearstreet::pagination::MAX_PAGES
        );
        assert_eq!(previews_sent(&api), 0);
        assert!(store.is_empty());
    }

    /// Review fix 2b: a calendar read failure widens the N-7 window (5 + 3 weekdays, the
    /// stricter answer) instead of counting just 5 weekdays.
    #[tokio::test]
    async fn n7_calendar_failure_reads_executions_from_further_back() {
        let api = FakeApi::new()
            .with_balance_field("equity", json!("20000.00"))
            .market_hours_error(AppError::network("offline"));
        let store = guided_store();
        preview_at(&api, &store, &[buy("1", "150")], thursday())
            .await
            .expect("no day trades");
        let from = api.calls_to(Method::GET, "/executions")[0]
            .query
            .iter()
            .find(|(k, _)| k == "from")
            .map(|(_, v)| v.clone());
        // Thu 10 Dec back 8 weekdays: 10, 9, 8, 7, 4, 3, 2, 1 Dec.
        assert_eq!(from.as_deref(), Some("2026-12-01T05:00:00Z"));
    }

    /// N-2 in Guided mode wins over the short analysis: selling more than you own is
    /// blocked as a whole with the Guided message.
    #[tokio::test]
    async fn guided_sell_beyond_long_is_blocked_with_the_guided_message() {
        let api = FakeApi::new().with_positions(vec![position("AAPL", AAPL_ID, "5", true)]);
        let store = guided_store();
        let sell = OrderDraft {
            side: Side::Sell,
            quantity: "8".into(),
            ..limit_buy()
        };
        let err = preview(&api, &store, &[sell]).await.expect_err("short");
        assert_eq!(
            err.message,
            "Guided mode can't sell more than you own. You own 5 of AAPL."
        );
        assert_eq!(previews_sent(&api), 0);
    }

    /// Guided mode without its inputs (a wiring bug) refuses rather than skip the rules.
    #[tokio::test]
    async fn guided_mode_without_inputs_refuses() {
        use crate::mode::Mode;
        let api = FakeApi::new();
        let (store, _) = crate::safety::preview::test_support::store();
        store.money_gate().set_mode(Mode::Guided);
        let err = preview(&api, &store, &[buy("1", "150")])
            .await
            .expect_err("no inputs");
        assert_eq!(err.kind, ErrorKind::Internal);
        assert_eq!(previews_sent(&api), 0);
        assert!(store.is_empty());
    }

    /// Pro mode: no N-rule, no extra read, no `guided` in the result.
    #[tokio::test]
    async fn pro_mode_preview_has_no_guided_info_and_no_extra_reads() {
        let api = FakeApi::new();
        let (store, _) = crate::safety::preview::test_support::store();
        let res = preview(&api, &store, &[market_buy("400")])
            .await
            .expect("Pro preview");
        assert!(res.guided.is_none());
        let json = serde_json::to_value(&res).expect("json");
        assert!(json.get("guided").is_none(), "absent, not null");
        assert_eq!(api.gets_to("/calendars/market-hours"), 0);
        assert_eq!(api.gets_to("/market-data/snapshot"), 0);
        assert_eq!(api.gets_to("/executions"), 0);
    }

    #[test]
    fn cool_off_refusal_counts_down_on_the_token_clock() {
        let check = GuidedCheck {
            cool_off: Some(rules::CoolOffNeed {
                until: Utc::now() + chrono::Duration::seconds(30),
                pct: rust_decimal_macros::dec!(24.5),
                pct_text: "24.5".into(),
            }),
            ..GuidedCheck::default()
        };
        let stored = GuidedStored::new(check);
        let err = stored.cool_off_refusal().expect("before");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(
            err.message,
            "Take a moment: this order is 24.5% of your portfolio. You can submit in 30 s."
        );
        let none = GuidedStored::new(GuidedCheck::default());
        assert!(none.cool_off_refusal().is_none());
        assert!(none.cool_off_deadline.is_none());
    }

    /// Review fix 1: `coolOffUntil` (what the UI counts down to) is never earlier than the
    /// token-clock deadline `submit_batch` enforces, even when the rules' `now` was read
    /// long before the batch was stored (slow GETs in between).
    #[test]
    fn n6_cool_off_until_is_never_before_the_token_deadline() {
        let stale_now = Utc::now() - chrono::Duration::seconds(5);
        let check = GuidedCheck {
            cool_off: Some(rules::CoolOffNeed {
                until: stale_now + chrono::Duration::seconds(30),
                pct: rust_decimal_macros::dec!(24.5),
                pct_text: "24.5".into(),
            }),
            ..GuidedCheck::default()
        };
        let stored = GuidedStored::new(check);
        let sent = stored.info().cool_off_until.expect("coolOffUntil");
        let until = DateTime::parse_from_rfc3339(&sent)
            .expect("rfc3339")
            .with_timezone(&Utc);
        // Wall clock first, then what is left on the token clock: `wall + left` is at or
        // after the deadline's wall time, so `until` must not be before it.
        let wall = Utc::now();
        let left = stored
            .cool_off_deadline
            .expect("deadline")
            .saturating_duration_since(Instant::now());
        let deadline_wall = wall + chrono::Duration::from_std(left).expect("duration");
        assert!(
            until >= deadline_wall - chrono::Duration::milliseconds(1),
            "coolOffUntil {until} before the deadline {deadline_wall}"
        );
        assert!(until > stale_now + chrono::Duration::seconds(30));
        assert_eq!(until.timestamp_subsec_nanos() % 1_000_000, 0, "whole ms");
        // At the instant the UI shows, the gate no longer refuses (same moment).
        let shown_secs = rules::cool_off_message("24.5", until, wall);
        assert!(
            shown_secs.ends_with("You can submit in 30 s."),
            "{shown_secs}"
        );
        assert_eq!(
            ceil_to_millis(
                DateTime::parse_from_rfc3339("2026-12-10T15:00:00.000000001Z")
                    .expect("t")
                    .with_timezone(&Utc)
            )
            .to_rfc3339_opts(SecondsFormat::Millis, true),
            "2026-12-10T15:00:00.001Z"
        );
    }
}
