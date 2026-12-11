//! N-1…N-7 tests (SAFETY.md §9.3): pure inputs, a fixed ("fake") clock.

use rust_decimal_macros::dec;

use super::*;
use crate::clearstreet::models::{
    DayType, MarketStatus, MarketType, SessionSchedule, ShortableAttribute, TradingSessions,
};
use crate::error::ErrorKind;
use crate::orders::draft::tests::limit_buy;

const AAPL_ID: &str = "11111111-1111-7111-8111-111111111111";
const MSFT_ID: &str = "22222222-2222-7222-8222-222222222222";
const VTI_ID: &str = "33333333-3333-7333-8333-333333333333";
const OTHER_VTI_ID: &str = "44444444-4444-7444-8444-444444444444";

/// The fake clock: Wednesday 2026-12-09 10:00 New York (EST).
fn t(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s)
        .expect("valid time")
        .with_timezone(&Utc)
}

fn now() -> DateTime<Utc> {
    t("2026-12-09T15:00:00Z")
}

fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).expect("valid date")
}

fn stock(id: &str, symbol: &str) -> Instrument {
    Instrument {
        id: id.into(),
        symbol: symbol.into(),
        name: None,
        instrument_type: Some(SecurityType::CommonStock),
        venue: "XNAS".into(),
        country_of_issue: "US".into(),
        currency: "USD".into(),
        is_tradable: true,
        is_fractionable: true,
        is_marginable: true,
        is_liquidation_only: false,
        is_new_issue: false,
        is_ptp: false,
        is_threshold_security: false,
        is_short_prohibited: false,
        easy_to_borrow: true,
        shortable_attribute: Some(ShortableAttribute::EasyToBorrow),
        not_shortable_reasons: None,
        long_margin_rate: None,
        short_margin_rate: None,
        previous_close: None,
        cax_adjusted_previous_close: None,
        adv: None,
        notional_adv: None,
        tick_rules: vec![],
        options_expiry_dates: None,
        options_contract_expiry_dates: None,
    }
}

fn aapl() -> Instrument {
    stock(AAPL_ID, "AAPL")
}

fn draft(id: &str, symbol: &str, side: Side, qty: &str, limit: &str) -> OrderDraft {
    OrderDraft {
        draft_id: id.into(),
        symbol: symbol.into(),
        side,
        quantity: qty.into(),
        limit_price: Some(limit.into()),
        ..limit_buy()
    }
}

fn buy(qty: &str, limit: &str) -> OrderDraft {
    draft("d1", "AAPL", Side::Buy, qty, limit)
}

fn sell(qty: &str, limit: &str) -> OrderDraft {
    draft("d1", "AAPL", Side::Sell, qty, limit)
}

fn market(mut d: OrderDraft) -> OrderDraft {
    d.order_type = OrderType::Market;
    d.limit_price = None;
    d
}

fn session(open: &str, close: &str) -> SessionSchedule {
    SessionSchedule {
        open: t(open),
        close: t(close),
        time_until_open: None,
        time_until_close: None,
    }
}

fn hours(
    is_open: bool,
    session_now: Option<MarketSessionType>,
    day_type: DayType,
    regular: Option<SessionSchedule>,
) -> MarketHoursDetail {
    let empty = TradingSessions {
        overnight: None,
        pre_market: None,
        regular: None,
        after_hours: None,
        maintenance: None,
    };
    MarketHoursDetail {
        market: MarketType::UsEquities,
        market_name: "US Equities".into(),
        date: day(2026, 12, 9),
        timezone: "America/New_York".into(),
        current_time: now(),
        status: MarketStatus {
            is_open,
            day_type,
            current_session: session_now,
        },
        today_sessions: TradingSessions {
            regular,
            ..empty.clone()
        },
        next_sessions: empty,
    }
}

/// Regular session 09:30–16:00 New York, open now.
fn regular_open() -> MarketHoursDetail {
    hours(
        true,
        Some(MarketSessionType::Regular),
        DayType::TradingDay,
        Some(session("2026-12-09T14:30:00Z", "2026-12-09T21:00:00Z")),
    )
}

fn execution(id: &str, inst: &str, side: Side, at: &str) -> Execution {
    Execution {
        id: id.into(),
        order_id: format!("o-{id}"),
        symbol: None,
        instrument_id: Some(inst.into()),
        side,
        quantity: dec!(1),
        price: Some(dec!(100)),
        transaction_time: t(at),
        venue: None,
        underlying_instrument_id: None,
        underlying_instrument_type: None,
    }
}

/// A buy-then-sell round trip of MSFT on `date` (one day trade).
fn round_trip(date: &str) -> Vec<Execution> {
    vec![
        execution(
            &format!("b{date}"),
            MSFT_ID,
            Side::Buy,
            &format!("{date}T15:00:00Z"),
        ),
        execution(
            &format!("s{date}"),
            MSFT_ID,
            Side::Sell,
            &format!("{date}T16:00:00Z"),
        ),
    ]
}

/// Owns everything a [`RuleContext`] borrows.
struct Fx {
    now: DateTime<Utc>,
    money: Money,
    market: Option<MarketHoursDetail>,
    portfolio_value: Option<Decimal>,
    settled_cash: Option<Decimal>,
    account: AccountFacts,
    limits: RuleLimits,
    core_funds: Vec<BroadFundEntry>,
    holdings: Vec<HoldingFacts>,
    open_orders: Vec<OpenOrderFacts>,
    quotes: HashMap<String, RuleQuote>,
    executions: Option<Vec<Execution>>,
    holidays: Vec<NaiveDate>,
    holidays_unknown: bool,
}

impl Fx {
    /// Real money, cash account, $100,000 portfolio and settled cash, default limits,
    /// market open, AAPL quoted 100/100.10, nothing held.
    fn new() -> Self {
        let mut quotes = HashMap::new();
        quotes.insert(
            AAPL_ID.to_string(),
            RuleQuote {
                bid: Some(dec!(100)),
                ask: Some(dec!(100.10)),
                last: Some(dec!(100.05)),
            },
        );
        Self {
            now: now(),
            money: Money::Real,
            market: Some(regular_open()),
            portfolio_value: Some(dec!(100000)),
            settled_cash: Some(dec!(100000)),
            account: AccountFacts {
                margin_type: Some(MarginType::None),
                subtype: Some(AccountSubtype::Cash),
            },
            limits: RuleLimits::default(),
            core_funds: vec![BroadFundEntry {
                symbol: "VTI".into(),
                instrument_id: Some(VTI_ID.into()),
                name: "Vanguard Total Stock Market ETF".into(),
                what_it_is: "A broad US stock fund.".into(),
            }],
            holdings: vec![],
            open_orders: vec![],
            quotes,
            executions: Some(vec![]),
            holidays: vec![],
            holidays_unknown: false,
        }
    }

    /// A margin account under the PDT equity ($20,000), for N-7.
    fn pdt() -> Self {
        Self {
            portfolio_value: Some(dec!(20000)),
            settled_cash: Some(dec!(20000)),
            account: AccountFacts {
                margin_type: Some(MarginType::RegT),
                subtype: Some(AccountSubtype::Margin),
            },
            ..Self::new()
        }
    }

    fn hold(mut self, id: &str, symbol: &str, long: Decimal, short: Decimal, mv: Decimal) -> Self {
        self.holdings.push(HoldingFacts {
            instrument_id: id.into(),
            symbol: symbol.into(),
            long_qty: long,
            short_qty: short,
            market_value: mv,
        });
        self
    }

    fn ctx(&self) -> RuleContext<'_> {
        RuleContext {
            now: self.now,
            money: self.money,
            market: self.market.as_ref(),
            portfolio_value: self.portfolio_value,
            settled_cash: self.settled_cash,
            account: self.account,
            limits: self.limits,
            core_funds: &self.core_funds,
            holdings: &self.holdings,
            open_orders: &self.open_orders,
            quotes: &self.quotes,
            executions: self.executions.as_deref(),
            holidays: &self.holidays,
            holidays_unknown: self.holidays_unknown,
        }
    }

    fn run(&self, drafts: &[(OrderDraft, Instrument)]) -> Result<GuidedCheck, GuidedRefusal> {
        let rds: Vec<RuleDraft<'_>> = drafts
            .iter()
            .map(|(d, i)| RuleDraft {
                draft: d,
                instrument: i,
            })
            .collect();
        check(&self.ctx(), &rds)
    }

    fn one(&self, d: OrderDraft) -> Result<GuidedCheck, GuidedRefusal> {
        let inst = match d.symbol.as_str() {
            "MSFT" => stock(MSFT_ID, "MSFT"),
            "VTI" => stock(VTI_ID, "VTI"),
            _ => aapl(),
        };
        self.run(&[(d, inst)])
    }
}

/// The block of a refused check (panics on success or a non-rule error).
fn blocked(r: Result<GuidedCheck, GuidedRefusal>) -> GuidedBlock {
    match r {
        Err(GuidedRefusal::Blocked(b)) => b,
        other => panic!("expected a rule block, got {other:?}"),
    }
}

fn assert_block(r: Result<GuidedCheck, GuidedRefusal>, code: GuidedBlockReason, message: &str) {
    let b = blocked(r);
    assert_eq!(b.code, code);
    assert_eq!(b.message, message);
    let e = b.to_error();
    assert_eq!(e.kind, ErrorKind::Blocked);
    assert_eq!(e.message, message);
}

// ---------------------------------------------------------------------------------------
// N-1
// ---------------------------------------------------------------------------------------

#[test]
fn n1_guided_allows_common_stock_limit_day_sor() {
    let fx = Fx::new();
    let r = fx.one(buy("1", "100.50")).expect("allowed");
    assert_eq!(r, GuidedCheck::default());
    // GTC and a MARKET order in the regular session are allowed too.
    let mut gtc = buy("1", "100.50");
    gtc.time_in_force = TimeInForce::GoodTillCancel;
    fx.one(gtc).expect("GTC allowed");
    fx.one(market(buy("1", "0")))
        .expect("MARKET in regular session");
    // A LIMIT order is fine while the market is closed.
    let closed = Fx {
        market: Some(hours(false, None, DayType::Holiday, None)),
        ..Fx::new()
    };
    closed.one(buy("1", "100.50")).expect("LIMIT while closed");
}

#[test]
fn n1_guided_blocks_otc_venue() {
    let fx = Fx::new();
    for venue in ["OTCM", "PINX", "ootc"] {
        let inst = Instrument {
            venue: venue.into(),
            ..aapl()
        };
        assert_block(
            fx.run(&[(buy("1", "1"), inst)]),
            GuidedBlockReason::GuidedOtc,
            "Guided mode doesn't trade over-the-counter stocks.",
        );
    }
}

#[test]
fn n1_guided_blocks_non_stock_and_untradable_instruments() {
    let fx = Fx::new();
    for inst in [
        Instrument {
            instrument_type: Some(SecurityType::Index),
            ..aapl()
        },
        Instrument {
            instrument_type: None,
            ..aapl()
        },
        Instrument {
            is_tradable: false,
            ..aapl()
        },
    ] {
        assert_block(
            fx.run(&[(buy("1", "1"), inst)]),
            GuidedBlockReason::GuidedInstrument,
            "Guided mode trades stocks and funds only.",
        );
    }
}

#[test]
fn n1_guided_blocks_stop_and_trailing_types() {
    let fx = Fx::new();
    for ot in [
        OrderType::Stop,
        OrderType::StopLimit,
        OrderType::TrailingStop,
        OrderType::TrailingStopLimit,
        OrderType::Other,
    ] {
        let mut d = buy("1", "100");
        d.order_type = ot;
        assert_block(
            fx.one(d),
            GuidedBlockReason::GuidedOrderType,
            "Guided mode uses limit or market orders only.",
        );
    }
}

#[test]
fn n1_guided_blocks_market_order_outside_regular_session() {
    let msg = "Market orders are only placed while the market is open. Use a limit order.";
    let cases = [
        // Closed (weekend, holiday).
        Some(hours(false, None, DayType::Holiday, None)),
        // Pre-market and after hours: open, but not the regular session.
        Some(hours(
            true,
            Some(MarketSessionType::PreMarket),
            DayType::TradingDay,
            None,
        )),
        Some(hours(
            true,
            Some(MarketSessionType::AfterHours),
            DayType::TradingDay,
            None,
        )),
        // Early close: today's regular session ended at 13:00 New York.
        Some(hours(
            true,
            Some(MarketSessionType::Regular),
            DayType::EarlyClose,
            Some(session("2026-12-09T14:30:00Z", "2026-12-09T14:59:59Z")),
        )),
        // The fresh read failed.
        None,
    ];
    for market_read in cases {
        let fx = Fx {
            market: market_read,
            ..Fx::new()
        };
        assert_block(
            fx.one(market(buy("1", "0"))),
            GuidedBlockReason::GuidedMarketClosed,
            msg,
        );
        assert_block(
            fx.one(market(sell("1", "0"))),
            GuidedBlockReason::GuidedMarketClosed,
            msg,
        );
    }
}

#[test]
fn n1_guided_blocks_ioc_fok_gtd_at_open_at_close() {
    let fx = Fx::new();
    for tif in [
        TimeInForce::ImmediateOrCancel,
        TimeInForce::FillOrKill,
        TimeInForce::GoodTillDate,
        TimeInForce::AtOpen,
        TimeInForce::AtClose,
        TimeInForce::Other,
    ] {
        let mut d = buy("1", "100");
        d.time_in_force = tif;
        assert_block(
            fx.one(d),
            GuidedBlockReason::GuidedTif,
            "Guided mode uses Day or Good-till-cancel orders only.",
        );
    }
}

#[test]
fn n1_guided_blocks_vwap_twap_dma() {
    let fx = Fx::new();
    for s in [
        StrategyKind::Vwap,
        StrategyKind::Twap,
        StrategyKind::Dma,
        StrategyKind::Other,
    ] {
        let mut d = buy("1", "100");
        d.strategy = s;
        assert_block(
            fx.one(d),
            GuidedBlockReason::GuidedStrategy,
            "Guided mode uses smart routing (SOR) only.",
        );
    }
}

#[test]
fn n1_guided_blocks_extended_hours() {
    let fx = Fx::new();
    let mut d = buy("1", "100");
    d.extended_hours = true;
    assert_block(
        fx.one(d),
        GuidedBlockReason::GuidedExtendedHours,
        "Guided mode doesn't trade outside regular hours.",
    );
}

/// The `preview_replace` refusal N3-02 returns (`n1_guided_refuses_preview_replace` is
/// the wiring test there).
#[test]
fn n1_replace_refusal_is_exact() {
    let b = refuse_replace();
    assert_eq!(b.code, GuidedBlockReason::GuidedReplace);
    assert_eq!(b.code.code(), "guided_replace");
    assert_eq!(
        b.to_error().message,
        "Changing an order isn't available in Guided mode. Cancel it and place a new one."
    );
}

#[test]
fn n1_one_blocked_draft_fails_the_whole_batch() {
    let fx = Fx::new();
    let mut bad = draft("d2", "AAPL", Side::Buy, "1", "100");
    bad.extended_hours = true;
    let b = blocked(fx.run(&[(buy("1", "100"), aapl()), (bad, aapl())]));
    assert_eq!(b.code, GuidedBlockReason::GuidedExtendedHours);
    assert_eq!(b.draft_id, "d2");
}

// ---------------------------------------------------------------------------------------
// N-2
// ---------------------------------------------------------------------------------------

#[test]
fn n2_guided_blocks_etb_short() {
    // Easy to borrow, margin account: Pro would allow the short; Guided doesn't.
    let fx = Fx {
        account: AccountFacts {
            margin_type: Some(MarginType::RegT),
            subtype: Some(AccountSubtype::Margin),
        },
        ..Fx::new()
    };
    assert_block(
        fx.one(sell("5", "100")),
        GuidedBlockReason::GuidedNoShort,
        "Guided mode can't sell more than you own. You own 0 of AAPL.",
    );
}

#[test]
fn n2_guided_blocks_sell_beyond_long_as_a_whole_no_close_leg() {
    // Own 10, sell 15: §3 would split into CLOSE 10 + OPEN 5. Guided blocks the whole
    // draft; there is no result to send a CLOSE leg from.
    let fx = Fx::new().hold(AAPL_ID, "AAPL", dec!(10), dec!(0), dec!(1000));
    let r = fx.one(sell("15", "100"));
    assert!(r.is_err());
    assert_block(
        r,
        GuidedBlockReason::GuidedNoShort,
        "Guided mode can't sell more than you own. You own 10 of AAPL.",
    );
}

#[test]
fn n2_guided_allows_sell_within_long() {
    let fx = Fx::new().hold(AAPL_ID, "AAPL", dec!(10), dec!(0), dec!(1000));
    fx.one(sell("10", "100")).expect("sell all");
    fx.one(sell("2.5", "100")).expect("fractional sell");
}

#[test]
fn n2_guided_allows_buy_covering_short() {
    // A short left over from Pro mode: buying it back is allowed.
    let fx = Fx::new().hold(AAPL_ID, "AAPL", dec!(0), dec!(10), dec!(-1000));
    fx.one(buy("10", "100")).expect("cover");
}

#[test]
fn n2_batch_drafts_accumulate_against_long() {
    let mut fx = Fx::new().hold(AAPL_ID, "AAPL", dec!(10), dec!(0), dec!(1000));
    let r = fx.run(&[
        (sell("6", "100"), aapl()),
        (draft("d2", "AAPL", Side::Sell, "6", "100"), aapl()),
    ]);
    let b = blocked(r);
    assert_eq!(b.draft_id, "d2");
    assert_eq!(
        b.message,
        "Guided mode can't sell more than you own. You own 4 of AAPL."
    );
    // Open SELL orders count too.
    fx.open_orders.push(OpenOrderFacts {
        instrument_id: Some(AAPL_ID.into()),
        symbol: "AAPL".into(),
        side: Side::Sell,
        order_type: OrderType::Limit,
        leaves_quantity: dec!(7),
        limit_price: Some(dec!(120)),
    });
    assert_block(
        fx.one(sell("4", "100")),
        GuidedBlockReason::GuidedNoShort,
        "Guided mode can't sell more than you own. You own 3 of AAPL.",
    );
    fx.one(sell("3", "100")).expect("within what's left");
}

// ---------------------------------------------------------------------------------------
// N-3
// ---------------------------------------------------------------------------------------

#[test]
fn n3_guided_blocks_buy_over_settled_cash_even_with_buying_power() {
    // A margin account with plenty of buying power (not in the context at all: the
    // rules never see it), settled cash $1,000.
    let fx = Fx {
        settled_cash: Some(dec!(1000)),
        account: AccountFacts {
            margin_type: Some(MarginType::RegT),
            subtype: Some(AccountSubtype::Margin),
        },
        ..Fx::new()
    };
    assert_block(
        fx.one(buy("11", "100")),
        GuidedBlockReason::GuidedMargin,
        "This costs more than your settled cash ($1,000.00). Guided mode never borrows money.",
    );
    fx.one(buy("10", "100")).expect("exactly the cash");
}

#[test]
fn n3_open_buy_orders_reduce_cash_left() {
    let mut fx = Fx {
        settled_cash: Some(dec!(1000)),
        ..Fx::new()
    };
    fx.open_orders.push(OpenOrderFacts {
        instrument_id: Some(MSFT_ID.into()),
        symbol: "MSFT".into(),
        side: Side::Buy,
        order_type: OrderType::Limit,
        leaves_quantity: dec!(2),
        limit_price: Some(dec!(200)),
    });
    // An open MARKET BUY counts at last × 1.01: 1 × 100.05 × 1.01 = 101.0505.
    fx.open_orders.push(OpenOrderFacts {
        instrument_id: Some(AAPL_ID.into()),
        symbol: "AAPL".into(),
        side: Side::Buy,
        order_type: OrderType::Market,
        leaves_quantity: dec!(1),
        limit_price: None,
    });
    // Open SELLs never reduce cash.
    fx.open_orders.push(OpenOrderFacts {
        instrument_id: Some(AAPL_ID.into()),
        symbol: "AAPL".into(),
        side: Side::Sell,
        order_type: OrderType::Limit,
        leaves_quantity: dec!(100),
        limit_price: Some(dec!(1)),
    });
    // Left: 1000 − 400 − 101.0505 = 498.9495.
    assert_block(
        fx.one(buy("5", "100")),
        GuidedBlockReason::GuidedMargin,
        "This costs more than your settled cash ($498.95). Guided mode never borrows money.",
    );
    fx.one(buy("4", "100")).expect("fits");
    // An open BUY that can't be priced makes the cash unknown.
    fx.quotes.clear();
    assert_block(
        fx.one(buy("1", "1")),
        GuidedBlockReason::GuidedCashUnknown,
        MSG_CASH_UNKNOWN,
    );
}

#[test]
fn n3_batch_buys_accumulate() {
    let fx = Fx {
        settled_cash: Some(dec!(1000)),
        ..Fx::new()
    };
    let b = blocked(fx.run(&[
        (buy("6", "100"), aapl()),
        (
            draft("d2", "MSFT", Side::Buy, "2", "250"),
            stock(MSFT_ID, "MSFT"),
        ),
    ]));
    assert_eq!(b.code, GuidedBlockReason::GuidedMargin);
    assert_eq!(b.draft_id, "d2");
    assert_eq!(
        b.message,
        "This costs more than your settled cash ($400.00). Guided mode never borrows money."
    );
}

#[test]
fn n3_market_buy_uses_ask_plus_one_percent() {
    // 10 × ask 100.10 × 1.01 = 1011.01.
    let fits = Fx {
        settled_cash: Some(dec!(1011.01)),
        ..Fx::new()
    };
    fits.one(market(buy("10", "0"))).expect("exactly fits");
    let short_by_a_cent = Fx {
        settled_cash: Some(dec!(1011.00)),
        ..Fx::new()
    };
    assert_eq!(
        blocked(short_by_a_cent.one(market(buy("10", "0")))).code,
        GuidedBlockReason::GuidedMargin
    );
    // No ask: nothing to estimate from.
    let mut no_ask = Fx::new();
    no_ask.quotes.clear();
    let e = no_ask
        .one(market(buy("1", "0")))
        .expect_err("no price")
        .into_error();
    assert_eq!(e.kind, ErrorKind::Blocked);
    assert_eq!(e.message, "No live price for AAPL right now.");
}

#[test]
fn n3_missing_settled_cash_blocks() {
    let fx = Fx {
        settled_cash: None,
        ..Fx::new()
    };
    assert_block(
        fx.one(buy("1", "1")),
        GuidedBlockReason::GuidedCashUnknown,
        "Couldn't read your settled cash, so nothing was previewed. Try again.",
    );
}

#[test]
fn n3_sells_never_need_cash() {
    let fx = Fx {
        settled_cash: None,
        ..Fx::new()
    }
    .hold(AAPL_ID, "AAPL", dec!(10), dec!(0), dec!(1000));
    fx.one(sell("10", "100")).expect("no cash needed");
    let broke = Fx {
        settled_cash: Some(dec!(-50)),
        ..Fx::new()
    }
    .hold(AAPL_ID, "AAPL", dec!(10), dec!(0), dec!(1000));
    broke.one(sell("1", "100")).expect("no cash needed");
}

// ---------------------------------------------------------------------------------------
// N-4
// ---------------------------------------------------------------------------------------

#[test]
fn n4_guided_blocks_option_instrument_and_osi_symbol() {
    let fx = Fx::new();
    let osi = "TSLA  250117C00190000";
    let option = Instrument {
        instrument_type: Some(SecurityType::Option),
        venue: "OPRA".into(),
        ..stock(AAPL_ID, osi)
    };
    // The OSI symbol keeps both spaces.
    let d = draft("d1", osi, Side::Buy, "1", "1.00");
    assert_block(
        fx.run(&[(d.clone(), option)]),
        GuidedBlockReason::GuidedOption,
        "Options are view-only in Guided mode.",
    );
    // An OSI-shaped symbol is blocked even if the instrument says common stock.
    assert_block(
        fx.run(&[(d.clone(), stock(AAPL_ID, osi))]),
        GuidedBlockReason::GuidedOption,
        "Options are view-only in Guided mode.",
    );
    // Selling (closing) an option is view-only too.
    let s = draft("d1", osi, Side::Sell, "1", "1.00");
    assert_eq!(
        blocked(fx.run(&[(s, stock(AAPL_ID, osi))])).code,
        GuidedBlockReason::GuidedOption
    );
}

/// The `submit_option_instruction` refusal N3-02 returns
/// (`n4_guided_refuses_option_instruction` is the wiring test there).
#[test]
fn n4_option_instruction_refusal_is_exact() {
    let e = refuse_option_instruction();
    assert_eq!(e.kind, ErrorKind::Blocked);
    assert_eq!(
        e.message,
        "Option instructions are off in Guided mode. Switch to Pro mode to use them."
    );
}

// ---------------------------------------------------------------------------------------
// N-5
// ---------------------------------------------------------------------------------------

#[test]
fn n5_buy_under_limit_needs_no_ack() {
    // Hold $5,000 of AAPL, buy $5,000: exactly 10 % → no ack (only *above* the limit).
    let fx = Fx::new().hold(AAPL_ID, "AAPL", dec!(50), dec!(0), dec!(5000));
    let r = fx.one(buy("50", "100")).expect("allowed");
    assert_eq!(r.acknowledge, None);
}

#[test]
fn n5_buy_over_limit_asks_twice() {
    // $5,000 held + $6,000 bought = 11 % of $100,000.
    let fx = Fx::new().hold(AAPL_ID, "AAPL", dec!(50), dec!(0), dec!(5000));
    let r = fx.one(buy("60", "100")).expect("allowed with ack");
    let ack = r.acknowledge.expect("acknowledgment");
    assert_eq!(ack.kind, AcknowledgeKind::Company);
    assert_eq!(ack.symbol, "AAPL");
    assert_eq!(ack.weight_after_pct, "11");
    assert_eq!(ack.limit_pct, "10");
    assert_eq!(
        ack.message,
        "This makes AAPL 11% of your portfolio. Your plan's limit is 10%."
    );
    // IPC.md `GuidedPreviewInfo.acknowledge` shape.
    assert_eq!(
        serde_json::to_value(&ack).expect("json"),
        serde_json::json!({
            "symbol": "AAPL", "weightAfterPct": "11", "limitPct": "10", "kind": "company"
        })
    );
    // Earlier BUY drafts of the same company count.
    let fx = Fx::new();
    let r = fx
        .run(&[
            (buy("60", "100"), aapl()),
            (draft("d2", "AAPL", Side::Buy, "60", "100"), aapl()),
        ])
        .expect("allowed with ack");
    assert_eq!(r.acknowledge.expect("ack").weight_after_pct, "12");
}

#[test]
fn n5_buy_over_ceiling_blocked() {
    // $30,000 held + $5,100 = 35.1 % > 35.
    let fx = Fx::new().hold(AAPL_ID, "AAPL", dec!(300), dec!(0), dec!(30000));
    assert_block(
        fx.one(buy("51", "100")),
        GuidedBlockReason::GuidedConcentrationCeiling,
        "This would make AAPL 35.1% of your portfolio. Guided mode stops at 35%.",
    );
    // Exactly the ceiling is allowed (with the ack).
    let r = fx.one(buy("50", "100")).expect("at the ceiling");
    assert!(r.acknowledge.is_some());
    // A plan with a lower ceiling.
    let strict = Fx {
        limits: RuleLimits {
            hard_ceiling_pct: dec!(20),
            ..RuleLimits::default()
        },
        ..Fx::new()
    };
    assert_block(
        strict.one(buy("201", "100")),
        GuidedBlockReason::GuidedConcentrationCeiling,
        "This would make AAPL 20.1% of your portfolio. Guided mode stops at 20%.",
    );
}

#[test]
fn n5_core_fund_exempt_from_company_limits() {
    // A broad fund at 50 % of the portfolio: no ceiling, no company ack.
    let fx = Fx {
        limits: RuleLimits {
            core_pct: Some(dec!(60)),
            ..RuleLimits::default()
        },
        ..Fx::new()
    };
    let r = fx
        .one(draft("d1", "VTI", Side::Buy, "200", "250"))
        .expect("allowed");
    assert_eq!(r.acknowledge, None);
}

#[test]
fn n5_core_sum_over_target_plus_10_needs_ack() {
    // corePct 60: the ack starts above 70 %. VTI held at $65,000; buy $6,000 → 71 %.
    let fx = Fx {
        limits: RuleLimits {
            core_pct: Some(dec!(60)),
            ..RuleLimits::default()
        },
        ..Fx::new()
    }
    .hold(VTI_ID, "VTI", dec!(260), dec!(0), dec!(65000));
    let r = fx
        .one(draft("d1", "VTI", Side::Buy, "24", "250"))
        .expect("allowed with ack, never blocked");
    let ack = r.acknowledge.expect("ack");
    assert_eq!(ack.kind, AcknowledgeKind::Core);
    assert_eq!(ack.weight_after_pct, "71");
    assert_eq!(ack.limit_pct, "70");
    assert_eq!(
        ack.message,
        "Broad funds would be 71% of your portfolio. Your plan's target is 60%."
    );
    // At exactly 70 %: no ack.
    let r = fx
        .one(draft("d1", "VTI", Side::Buy, "20", "250"))
        .expect("ok");
    assert_eq!(r.acknowledge, None);
    // Far above: still only an ack (a core fund is never blocked by N-5).
    let r = fx
        .one(draft("d1", "VTI", Side::Buy, "100", "250"))
        .expect("ok");
    assert_eq!(r.acknowledge.expect("ack").kind, AcknowledgeKind::Core);
}

#[test]
fn n5_symbol_on_list_but_other_instrument_id_is_a_company() {
    let mut fx = Fx::new();
    let fake_vti = stock(OTHER_VTI_ID, "VTI");
    assert_block(
        fx.run(&[(
            draft("d1", "VTI", Side::Buy, "200", "250"),
            fake_vti.clone(),
        )]),
        GuidedBlockReason::GuidedConcentrationCeiling,
        "This would make VTI 50% of your portfolio. Guided mode stops at 35%.",
    );
    // A list entry whose id never resolved doesn't make it core either.
    fx.core_funds[0].instrument_id = None;
    assert_eq!(
        blocked(fx.run(&[(
            draft("d1", "VTI", Side::Buy, "200", "250"),
            stock(VTI_ID, "VTI")
        )]))
        .code,
        GuidedBlockReason::GuidedConcentrationCeiling
    );
}

#[test]
fn n5_portfolio_value_zero_blocks() {
    for pv in [Some(dec!(0)), Some(dec!(-10)), None] {
        let fx = Fx {
            portfolio_value: pv,
            ..Fx::new()
        };
        assert_block(
            fx.one(buy("1", "1")),
            GuidedBlockReason::GuidedPortfolioUnknown,
            "Couldn't read your portfolio value, so nothing was previewed. Try again.",
        );
    }
}

#[test]
fn n5_largest_acknowledgment_wins_in_a_batch() {
    let fx = Fx::new();
    let r = fx
        .run(&[
            (buy("110", "100"), aapl()),
            (
                draft("d2", "MSFT", Side::Buy, "130", "100"),
                stock(MSFT_ID, "MSFT"),
            ),
        ])
        .expect("allowed with ack");
    let ack = r.acknowledge.expect("ack");
    assert_eq!(
        (ack.symbol.as_str(), ack.weight_after_pct.as_str()),
        ("MSFT", "13")
    );
}

// ---------------------------------------------------------------------------------------
// N-6
// ---------------------------------------------------------------------------------------

#[test]
fn n6_order_over_threshold_gets_30s_cool_off() {
    // $20,100 of a $100,000 portfolio = 20.1 % > 20 (both a BUY and a SELL).
    let fx = Fx::new().hold(AAPL_ID, "AAPL", dec!(300), dec!(0), dec!(30000));
    for d in [
        sell("201", "100"),
        draft("d1", "MSFT", Side::Buy, "201", "100"),
    ] {
        let r = fx.one(d).expect("allowed");
        let c = r.cool_off.expect("cool-off");
        assert_eq!(c.until, now() + Duration::seconds(30));
        assert_eq!(c.pct, dec!(20.1));
        assert_eq!(
            cool_off_message(&c.pct_text, c.until, now()),
            "Take a moment: this order is 20.1% of your portfolio. You can submit in 30 s."
        );
    }
    // Exactly 20 %: no cool-off.
    assert_eq!(fx.one(sell("200", "100")).expect("ok").cool_off, None);
}

#[test]
fn n6_cool_off_uses_rust_clock() {
    // `until` is the context's clock + 30 s, whatever time the clock says.
    for at in ["2026-12-09T15:00:00Z", "2026-12-09T20:59:59.250Z"] {
        let fx = Fx {
            now: t(at),
            ..Fx::new()
        };
        let c = fx
            .one(draft("d1", "MSFT", Side::Buy, "250", "100"))
            .expect("ok")
            .cool_off
            .expect("cool-off");
        assert_eq!(c.until, t(at) + Duration::seconds(COOL_OFF_SECONDS));
    }
}

#[test]
fn n6_small_order_has_no_cool_off() {
    let fx = Fx::new();
    assert_eq!(fx.one(buy("10", "100")).expect("ok").cool_off, None);
    // A stricter plan threshold.
    let strict = Fx {
        limits: RuleLimits {
            cool_off_over_pct: dec!(5),
            ..RuleLimits::default()
        },
        ..Fx::new()
    };
    assert!(strict.one(buy("60", "100")).expect("ok").cool_off.is_some());
}

/// The submit-time check N3-02 uses (`n6_submit_before_cool_off_blocked_token_kept` and
/// `n6_submit_after_cool_off_proceeds_to_dialog` are the wiring tests there).
#[test]
fn n6_cool_off_refusal_counts_down_then_allows() {
    let c = CoolOffNeed {
        until: now() + Duration::seconds(30),
        pct: dec!(24.5),
        pct_text: "24.5".into(),
    };
    let e = cool_off_refusal(&c, now() + Duration::milliseconds(10_500)).expect("refused");
    assert_eq!(e.kind, ErrorKind::Blocked);
    assert_eq!(
        e.message,
        "Take a moment: this order is 24.5% of your portfolio. You can submit in 20 s."
    );
    assert!(cool_off_refusal(&c, c.until).is_none());
    assert!(cool_off_refusal(&c, c.until + Duration::seconds(1)).is_none());
}

// ---------------------------------------------------------------------------------------
// N-7
// ---------------------------------------------------------------------------------------

/// Two earlier day trades (Mon, Tue) and an AAPL buy this morning.
fn two_day_trades() -> Vec<Execution> {
    let mut ex = round_trip("2026-12-07");
    ex.extend(round_trip("2026-12-08"));
    ex.push(execution(
        "today",
        AAPL_ID,
        Side::Buy,
        "2026-12-09T14:40:00Z",
    ));
    ex
}

#[test]
fn n7_third_day_trade_warns() {
    let fx = Fx {
        executions: Some(two_day_trades()),
        ..Fx::pdt()
    }
    .hold(AAPL_ID, "AAPL", dec!(1), dec!(0), dec!(100));
    let r = fx.one(sell("1", "100")).expect("allowed with warning");
    assert_eq!(r.warnings, vec![GuidedWarning::DayTradeThird]);
    assert_eq!(
        serde_json::to_value(&r.warnings).expect("json"),
        serde_json::json!(["day_trade_third"])
    );
    // A sell of something not bought today isn't a day trade: no warning.
    let fx = fx.hold(MSFT_ID, "MSFT", dec!(1), dec!(0), dec!(100));
    let r = fx
        .one(draft("d1", "MSFT", Side::Sell, "1", "100"))
        .expect("ok");
    assert!(r.warnings.is_empty());
}

#[test]
fn n7_fourth_day_trade_blocked() {
    let mut ex = two_day_trades();
    ex.extend(round_trip("2026-12-04"));
    let fx = Fx {
        executions: Some(ex),
        ..Fx::pdt()
    }
    .hold(AAPL_ID, "AAPL", dec!(1), dec!(0), dec!(100));
    assert_block(
        fx.one(sell("1", "100")),
        GuidedBlockReason::GuidedDayTradeLimit,
        "This would be your 4th day trade in 5 trading days. Guided mode stops here to avoid \
         pattern-day-trader limits.",
    );
    // A batch that makes the 3rd and then the 4th: the second draft is blocked.
    let fx = Fx {
        executions: Some(two_day_trades()),
        ..Fx::pdt()
    }
    .hold(AAPL_ID, "AAPL", dec!(1), dec!(0), dec!(100));
    let b = blocked(fx.run(&[
        (sell("1", "100"), aapl()),
        (draft("d2", "AAPL", Side::Buy, "1", "100"), aapl()),
    ]));
    assert_eq!(
        (b.code, b.draft_id.as_str()),
        (GuidedBlockReason::GuidedDayTradeLimit, "d2")
    );
}

#[test]
fn n7_cash_account_not_counted() {
    let mut ex = two_day_trades();
    ex.extend(round_trip("2026-12-04"));
    let fx = Fx {
        executions: Some(ex),
        account: AccountFacts {
            margin_type: Some(MarginType::None),
            subtype: Some(AccountSubtype::Cash),
        },
        ..Fx::pdt()
    }
    .hold(AAPL_ID, "AAPL", dec!(1), dec!(0), dec!(100));
    let r = fx.one(sell("1", "100")).expect("cash account: not counted");
    assert!(r.warnings.is_empty());
    // Executions unreadable doesn't matter either.
    let fx = Fx {
        executions: None,
        ..fx
    };
    fx.one(sell("1", "100")).expect("not counted");
    // Practice is never counted.
    let practice = Fx {
        money: Money::Practice,
        executions: None,
        ..Fx::pdt()
    }
    .hold(AAPL_ID, "AAPL", dec!(1), dec!(0), dec!(100));
    practice
        .one(sell("1", "100"))
        .expect("practice: never counted");
}

#[test]
fn n7_equity_at_or_over_25000_not_counted() {
    let mut ex = two_day_trades();
    ex.extend(round_trip("2026-12-04"));
    for equity in [dec!(25000), dec!(25000.01), dec!(1000000)] {
        let fx = Fx {
            executions: Some(ex.clone()),
            portfolio_value: Some(equity),
            ..Fx::pdt()
        }
        .hold(AAPL_ID, "AAPL", dec!(1), dec!(0), dec!(100));
        let r = fx.one(sell("1", "100")).expect("not counted");
        assert!(r.warnings.is_empty());
    }
    // Just under: counted (blocked).
    let fx = Fx {
        executions: Some(ex),
        portfolio_value: Some(dec!(24999.99)),
        ..Fx::pdt()
    }
    .hold(AAPL_ID, "AAPL", dec!(1), dec!(0), dec!(100));
    assert_eq!(
        blocked(fx.one(sell("1", "100"))).code,
        GuidedBlockReason::GuidedDayTradeLimit
    );
}

#[test]
fn n7_holiday_skipped_in_5_trading_days() {
    // Day trades on Wed 2 Dec, Thu 3 Dec and Fri 4 Dec. Without a holiday the window is
    // 9, 8, 7, 4, 3 Dec (2 Dec is out): count 2 → warning. With Tue 8 Dec a holiday the
    // window reaches back to 2 Dec: count 3 → blocked.
    let mut ex = round_trip("2026-12-02");
    ex.extend(round_trip("2026-12-03"));
    ex.extend(round_trip("2026-12-04"));
    ex.push(execution(
        "today",
        AAPL_ID,
        Side::Buy,
        "2026-12-09T14:40:00Z",
    ));
    let no_holiday = Fx {
        executions: Some(ex.clone()),
        ..Fx::pdt()
    }
    .hold(AAPL_ID, "AAPL", dec!(1), dec!(0), dec!(100));
    assert_eq!(
        no_holiday.one(sell("1", "100")).expect("warn").warnings,
        vec![GuidedWarning::DayTradeThird]
    );
    let holiday = Fx {
        holidays: vec![day(2026, 12, 8)],
        executions: Some(ex),
        ..Fx::pdt()
    }
    .hold(AAPL_ID, "AAPL", dec!(1), dec!(0), dec!(100));
    assert_eq!(
        blocked(holiday.one(sell("1", "100"))).code,
        GuidedBlockReason::GuidedDayTradeLimit
    );
    assert_eq!(
        trading_days_back(day(2026, 12, 9), &[day(2026, 12, 8)]),
        vec![
            day(2026, 12, 9),
            day(2026, 12, 7),
            day(2026, 12, 4),
            day(2026, 12, 3),
            day(2026, 12, 2)
        ]
    );
    // The executions `from`: midnight New York on the 5th trading day back.
    assert_eq!(
        day_trade_window_start(now(), &[day(2026, 12, 8)], false),
        t("2026-12-02T05:00:00Z")
    );
    // Weekend today: only trading days count.
    assert_eq!(
        trading_days_back(day(2026, 12, 13), &[])[0],
        day(2026, 12, 11)
    );
}

/// Review fix 2b: when the calendar couldn't be read, the window is 5 + 3 weekdays (the
/// stricter answer): a day trade 7 weekdays back still counts, and the executions `from`
/// moves back to match.
#[test]
fn n7_calendar_unknown_widens_the_window() {
    // Day trades on Tue 1 Dec, Thu 3 Dec and Fri 4 Dec; today is Wed 9 Dec. Weekdays
    // only: 9, 8, 7, 4, 3 → count 2 (warning). Calendar unknown: back to Mon 30 Nov →
    // count 3 → blocked.
    let mut ex = round_trip("2026-12-01");
    ex.extend(round_trip("2026-12-03"));
    ex.extend(round_trip("2026-12-04"));
    ex.push(execution(
        "today",
        AAPL_ID,
        Side::Buy,
        "2026-12-09T14:40:00Z",
    ));
    let known = Fx {
        executions: Some(ex.clone()),
        ..Fx::pdt()
    }
    .hold(AAPL_ID, "AAPL", dec!(1), dec!(0), dec!(100));
    assert_eq!(
        known.one(sell("1", "100")).expect("warn").warnings,
        vec![GuidedWarning::DayTradeThird]
    );
    let unknown = Fx {
        executions: Some(ex),
        holidays_unknown: true,
        ..Fx::pdt()
    }
    .hold(AAPL_ID, "AAPL", dec!(1), dec!(0), dec!(100));
    assert_eq!(
        blocked(unknown.one(sell("1", "100"))).code,
        GuidedBlockReason::GuidedDayTradeLimit
    );
    assert_eq!(
        pdt_window(day(2026, 12, 9), &[], true),
        vec![
            day(2026, 12, 9),
            day(2026, 12, 8),
            day(2026, 12, 7),
            day(2026, 12, 4),
            day(2026, 12, 3),
            day(2026, 12, 2),
            day(2026, 12, 1),
            day(2026, 11, 30)
        ]
    );
    assert_eq!(
        day_trade_window_start(now(), &[], true),
        t("2026-11-30T05:00:00Z")
    );
    assert_eq!(
        day_trade_window_start(now(), &[], false),
        t("2026-12-03T05:00:00Z")
    );
}

#[test]
fn n7_executions_unreadable_blocks() {
    let fx = Fx {
        executions: None,
        ..Fx::pdt()
    }
    .hold(AAPL_ID, "AAPL", dec!(1), dec!(0), dec!(100));
    for d in [sell("1", "100"), buy("1", "100")] {
        assert_block(
            fx.one(d),
            GuidedBlockReason::GuidedDayTradesUnknown,
            "Couldn't check your recent trades, so nothing was previewed. Try again.",
        );
    }
}

#[test]
fn n7_day_trade_counting_follows_runs() {
    let window = trading_days_back(day(2026, 12, 9), &[]);
    let at = |h: u32| format!("2026-12-08T{h:02}:00:00Z");
    let ex = |sides: &[Side]| -> Vec<Execution> {
        sides
            .iter()
            .enumerate()
            .map(|(i, s)| execution(&i.to_string(), MSFT_ID, *s, &at(15 + i as u32)))
            .collect()
    };
    use Side::{Buy as B, Sell as S};
    assert_eq!(count_day_trades(&ex(&[B, S]), &window), 1);
    assert_eq!(count_day_trades(&ex(&[B, B, S]), &window), 1);
    assert_eq!(count_day_trades(&ex(&[B, S, B, S]), &window), 2);
    assert_eq!(count_day_trades(&ex(&[B, B]), &window), 0);
    // Outside the window: not counted.
    let old = vec![
        execution("a", MSFT_ID, B, "2026-11-30T15:00:00Z"),
        execution("b", MSFT_ID, S, "2026-11-30T16:00:00Z"),
    ];
    assert_eq!(count_day_trades(&old, &window), 0);
    // Buy at 23:30 New York on 8 Dec, sell at 00:30 on 9 Dec (both 9 Dec in UTC): two
    // New York days, not a day trade.
    let split = vec![
        execution("a", MSFT_ID, B, "2026-12-09T04:30:00Z"),
        execution("b", MSFT_ID, S, "2026-12-09T05:30:00Z"),
    ];
    assert_eq!(count_day_trades(&split, &window), 0);
}

// ---------------------------------------------------------------------------------------
// Plan limits, overflow
// ---------------------------------------------------------------------------------------

#[test]
fn rule_limits_come_from_the_plan_or_the_d_n5_defaults() {
    let d = RuleLimits::default();
    assert_eq!(
        (
            d.position_limit_pct,
            d.hard_ceiling_pct,
            d.cool_off_over_pct,
            d.core_pct
        ),
        (dec!(10), dec!(35), dec!(20), None)
    );
    assert_eq!(RuleLimits::from_plan(None).expect("defaults"), d);
    use crate::guided::plan::{PlanInputSource, ReviewEvery, TargetMix};
    let mut plan = PlanInput {
        title: "Plan".into(),
        summary: String::new(),
        target_mix: TargetMix {
            core_pct: "60".into(),
            companies_pct: "30".into(),
            cash_pct: "10".into(),
        },
        limits: GuidedLimits::default(),
        review_every: ReviewEvery::Quarter,
        wont_do: vec![],
        source: PlanInputSource::User,
    };
    plan.limits.position_limit_pct = "8".into();
    plan.target_mix.core_pct = "70".into();
    let l = RuleLimits::from_plan(Some(&plan)).expect("parsed");
    assert_eq!(l.position_limit_pct, dec!(8));
    assert_eq!(l.core_pct, Some(dec!(70)));

    // Review fix 3: a corrupted row can't loosen the limits past SAFETY.md §9.1's bounds.
    plan.limits.position_limit_pct = "90".into();
    plan.limits.hard_ceiling_pct = "100".into();
    plan.limits.cool_off_over_pct = "80".into();
    let l = RuleLimits::from_plan(Some(&plan)).expect("clamped");
    assert_eq!(
        (
            l.position_limit_pct,
            l.hard_ceiling_pct,
            l.cool_off_over_pct
        ),
        (dec!(20), dec!(35), dec!(20))
    );
    plan.limits.position_limit_pct = "0".into();
    plan.limits.hard_ceiling_pct = "12".into();
    plan.limits.cool_off_over_pct = "5".into();
    let l = RuleLimits::from_plan(Some(&plan)).expect("in bounds");
    assert_eq!(
        (
            l.position_limit_pct,
            l.hard_ceiling_pct,
            l.cool_off_over_pct
        ),
        (dec!(2), dec!(12), dec!(5)),
        "position limit raised to its minimum; stricter ceilings and thresholds kept"
    );
}

/// Review fix 3 at the rule: with a corrupted ceiling of 100 %, a BUY to 45 % is still
/// blocked at 35 %.
#[test]
fn n5_corrupted_plan_ceiling_still_stops_at_35() {
    use crate::guided::plan::{PlanInputSource, ReviewEvery, TargetMix};
    let mut plan = PlanInput {
        title: "Plan".into(),
        summary: String::new(),
        target_mix: TargetMix {
            core_pct: "60".into(),
            companies_pct: "30".into(),
            cash_pct: "10".into(),
        },
        limits: GuidedLimits::default(),
        review_every: ReviewEvery::Quarter,
        wont_do: vec![],
        source: PlanInputSource::User,
    };
    plan.limits.hard_ceiling_pct = "100".into();
    let fx = Fx {
        limits: RuleLimits::from_plan(Some(&plan)).expect("limits"),
        ..Fx::new()
    };
    let b = blocked(fx.one(buy("450", "100")));
    assert_eq!(b.code, GuidedBlockReason::GuidedConcentrationCeiling);
    assert!(
        b.message.ends_with("Guided mode stops at 35%."),
        "{}",
        b.message
    );
}

#[test]
fn m1_rules_overflow_is_an_error_not_a_panic() {
    let fx = Fx {
        settled_cash: Some(Decimal::MAX),
        portfolio_value: Some(Decimal::MAX),
        ..Fx::new()
    };
    let e = fx
        .one(buy("9999999999999999999999999999", "10"))
        .expect_err("overflow")
        .into_error();
    assert_eq!(e.kind, ErrorKind::Validation);
    assert_eq!(e.message, crate::checked::MSG_TOO_LARGE);
    // Holdings that overflow when merged.
    let p = |mv: Decimal| Position {
        market_value: mv,
        ..serde_json::from_value(serde_json::json!({
            "account_id": 1, "instrument_id": AAPL_ID, "instrument_type": "COMMON_STOCK",
            "symbol": "AAPL", "position_type": "LONG", "quantity": "1",
            "available_quantity": "1", "market_value": "1"
        }))
        .expect("position")
    };
    let err =
        HoldingFacts::from_positions(&[p(Decimal::MAX), p(Decimal::MAX)]).expect_err("overflow");
    assert_eq!(err.kind, ErrorKind::Validation);
}

#[test]
fn guided_block_reason_codes_match_ipc() {
    use GuidedBlockReason as R;
    for r in [
        R::GuidedInstrument,
        R::GuidedOtc,
        R::GuidedOrderType,
        R::GuidedMarketClosed,
        R::GuidedTif,
        R::GuidedStrategy,
        R::GuidedExtendedHours,
        R::GuidedReplace,
        R::GuidedNoShort,
        R::GuidedMargin,
        R::GuidedCashUnknown,
        R::GuidedOption,
        R::GuidedConcentrationCeiling,
        R::GuidedPortfolioUnknown,
        R::GuidedDayTradeLimit,
        R::GuidedDayTradesUnknown,
    ] {
        assert_eq!(
            serde_json::to_value(r).expect("json"),
            serde_json::Value::String(r.code().to_string())
        );
    }
}

#[test]
fn account_margin_test_follows_n7() {
    let f = |m: Option<MarginType>, s: Option<AccountSubtype>| {
        AccountFacts {
            margin_type: m,
            subtype: s,
        }
        .is_margin()
    };
    assert!(!f(Some(MarginType::None), Some(AccountSubtype::Cash)));
    assert!(!f(Some(MarginType::Other), Some(AccountSubtype::Cash)));
    assert!(f(Some(MarginType::None), Some(AccountSubtype::Margin)));
    assert!(f(Some(MarginType::RegT), Some(AccountSubtype::Cash)));
    assert!(f(Some(MarginType::PortfolioMargin), None));
    assert!(f(None, None), "unknown counts as margin");
}
