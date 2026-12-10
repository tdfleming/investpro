//! Short detection, splitting and position intent (SAFETY.md S-7…S-10, §3).
//!
//! Pure functions over `Decimal` quantities. The caller (P3-05 `preview_batch`) must feed
//! them **fresh** positions and open orders (S-8), not the poller cache.
//!
//! Easy-to-borrow shorts are allowed since Phase 6 ([`SHORTS_ENABLED`] is `true`; callers
//! pass it as the `shorts_enabled` argument, and tests pass `false` to keep the "switched
//! off" path covered). Writing options (a SELL of a contract beyond what is held long) is
//! always blocked ([`BlockReason::OptionWriting`], user decision 2026-12-09).

use rust_decimal::Decimal;
use serde::Serialize;

use crate::checked;
use crate::clearstreet::models::{
    Instrument, MarginType, Order, Position, PositionIntent, PositionType, SecurityType,
    ShortableAttribute, Side,
};
use crate::error::AppError;
use crate::orders::validate::looks_like_osi;

/// Production value of the shorting switch (`true` since Phase 6, TASKS.md P6-03).
pub const SHORTS_ENABLED: bool = true;

/// Shown if [`SHORTS_ENABLED`] is ever `false` again.
pub const SHORTS_DISABLED_REASON: &str = "short selling is turned off in this build";

/// The `{reason}` for [`BlockReason::OptionWriting`].
pub const OPTION_WRITING_REASON: &str = "writing options isn't supported in InvestPro";

/// Why a short is not allowed (IPC.md `ShortAnalysis.blockReason`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockReason {
    HardToBorrow,
    NotShortable,
    ShortProhibited,
    CashAccount,
    UnknownShortability,
    /// [`SHORTS_ENABLED`] is `false` (it was in Phase 3–5).
    ShortsDisabled,
    /// A SELL of an option contract beyond what is held long (writing). Never allowed.
    OptionWriting,
}

impl BlockReason {
    /// The `{reason}` in UI_SPEC §5.4 "Can't short {SYM}: {reason}."
    pub fn text(self) -> &'static str {
        match self {
            Self::HardToBorrow => "it's hard to borrow (locates aren't supported)",
            Self::NotShortable => "it isn't shortable",
            Self::ShortProhibited => "short selling is prohibited for it",
            Self::CashAccount => "this is a cash account",
            Self::UnknownShortability => "its shortability is unknown",
            Self::ShortsDisabled => SHORTS_DISABLED_REASON,
            Self::OptionWriting => OPTION_WRITING_REASON,
        }
    }

    /// The whole sentence for `symbol` (kept exact, OSI padding included), e.g.
    /// "Can't short GME: it's hard to borrow (locates aren't supported)." or
    /// "Can't sell TSLA  270115C00250000 to open: writing options isn't supported in
    /// InvestPro."
    pub fn message(self, symbol: &str) -> String {
        match self {
            Self::OptionWriting => format!("Can't sell {symbol} to open: {}.", self.text()),
            _ => format!("Can't short {symbol}: {}.", self.text()),
        }
    }

    /// The `blocked` error for `symbol` (V-17), with [`Self::message`] as its text.
    pub fn to_error(self, symbol: &str) -> AppError {
        AppError::blocked(self.message(symbol))
    }
}

/// What we hold and have working in one instrument, in the selected account (§3 inputs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Holdings {
    /// Sum of LONG position quantities.
    pub long_held: Decimal,
    /// Absolute sum of SHORT position quantities.
    pub short_held: Decimal,
    /// Sum of `leaves_quantity` of open SELL orders.
    pub open_sell: Decimal,
    /// Sum of `leaves_quantity` of open BUY orders.
    pub open_buy: Decimal,
}

impl Holdings {
    /// Builds holdings for one instrument from fresh positions and orders (S-8). A position
    /// or order matches by `instrument_id`; an order without one matches by exact `symbol`.
    /// Only orders whose status is in the "open" set count.
    pub fn for_instrument(
        positions: &[Position],
        orders: &[Order],
        instrument_id: &str,
        symbol: &str,
    ) -> Result<Self, AppError> {
        // Checked sums (API data): an overflow is `validation`, never a panic.
        let mut h = Holdings::default();
        for p in positions
            .iter()
            .filter(|p| p.instrument_id == instrument_id)
        {
            match p.position_type {
                PositionType::Long => h.long_held = checked::add(h.long_held, p.quantity.abs())?,
                PositionType::Short => h.short_held = checked::add(h.short_held, p.quantity.abs())?,
                PositionType::Other => {}
            }
        }
        let matches = |o: &Order| match &o.instrument_id {
            Some(id) => id == instrument_id,
            None => o.symbol.as_deref() == Some(symbol),
        };
        for o in orders.iter().filter(|o| o.status.is_open() && matches(o)) {
            let leaves = o.leaves_quantity.max(Decimal::ZERO);
            match o.side {
                Side::Buy => h.open_buy = checked::add(h.open_buy, leaves)?,
                Side::Sell => h.open_sell = checked::add(h.open_sell, leaves)?,
                Side::Other => {}
            }
        }
        Ok(h)
    }
}

/// Facts that decide whether a short may open (S-7). `None` means "couldn't find out".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ShortEligibility {
    pub shortable_attribute: Option<ShortableAttribute>,
    /// `None` when the instrument fetch failed.
    pub is_short_prohibited: Option<bool>,
    /// From balances; `None` when balances couldn't be read.
    pub margin_type: Option<MarginType>,
    /// Snapshot `short_sale_restricted` (Rule 201). Display only; never blocks.
    pub rule201: Option<bool>,
    /// Borrow rate in percent, display only.
    pub borrow_rate: Option<Decimal>,
    /// The instrument is an option contract: anything that would open a short is writing
    /// ([`BlockReason::OptionWriting`]).
    pub is_option: bool,
}

impl ShortEligibility {
    /// From a freshly fetched instrument (or `None` if the fetch failed) and balances.
    pub fn new(
        instrument: Option<&Instrument>,
        margin_type: Option<MarginType>,
        rule201: Option<bool>,
        borrow_rate: Option<Decimal>,
    ) -> Self {
        Self {
            shortable_attribute: instrument.and_then(|i| i.shortable_attribute),
            is_short_prohibited: instrument.map(|i| i.is_short_prohibited),
            margin_type,
            rule201,
            borrow_rate,
            is_option: instrument.is_some_and(|i| {
                i.instrument_type == Some(SecurityType::Option) || looks_like_osi(&i.symbol)
            }),
        }
    }

    /// S-7: `None` when a short may open, else why not. Precedence: option writing (never
    /// allowed), a known prohibition, then missing data, then the attribute, then the
    /// account type.
    pub fn block_reason(&self) -> Option<BlockReason> {
        if self.is_option {
            return Some(BlockReason::OptionWriting);
        }
        if self.is_short_prohibited == Some(true) {
            return Some(BlockReason::ShortProhibited);
        }
        if self.is_short_prohibited.is_none() {
            return Some(BlockReason::UnknownShortability);
        }
        match self.shortable_attribute {
            Some(ShortableAttribute::EasyToBorrow) => {}
            Some(ShortableAttribute::HardToBorrow) => return Some(BlockReason::HardToBorrow),
            Some(ShortableAttribute::NotShortable) => return Some(BlockReason::NotShortable),
            Some(ShortableAttribute::Other) | None => {
                return Some(BlockReason::UnknownShortability);
            }
        }
        match self.margin_type {
            None => Some(BlockReason::UnknownShortability),
            Some(MarginType::None | MarginType::Other | MarginType::Unknown) => {
                Some(BlockReason::CashAccount)
            }
            Some(_) => None,
        }
    }
}

/// One API order a draft turns into (after splitting).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Leg {
    pub side: Side,
    #[serde(with = "rust_decimal::serde::str")]
    pub quantity: Decimal,
    pub position_intent: PositionIntent,
}

/// IPC.md `ShortAnalysis`, for a stock SELL draft, or an option SELL that would open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortAnalysis {
    #[serde(with = "rust_decimal::serde::str")]
    pub held_long: Decimal,
    /// Open SELL quantity, including earlier drafts in the same batch.
    #[serde(with = "rust_decimal::serde::str")]
    pub open_sell_qty: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub short_qty: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub close_qty: Decimal,
    pub allowed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_reason: Option<BlockReason>,
    pub shortable_attribute: Option<ShortableAttribute>,
    pub rule201: Option<bool>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        with = "rust_decimal::serde::str_option"
    )]
    pub borrow_rate: Option<Decimal>,
}

/// How one draft is sent: its legs (1 or 2, `CLOSE` first) and, for a stock SELL (or an
/// option SELL that would write), the analysis.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftPlan {
    pub legs: Vec<Leg>,
    pub short: Option<ShortAnalysis>,
}

impl DraftPlan {
    /// `Some(reason)` when this draft opens a short that isn't allowed (V-17 / S-7).
    pub fn blocked(&self) -> Option<BlockReason> {
        self.short.as_ref().and_then(|s| s.block_reason)
    }
}

/// The side and quantity of one draft, as short detection needs them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DraftQty {
    pub side: Side,
    pub quantity: Decimal,
}

/// Splits `qty` into the part that closes `against` (what's held on the other side, less
/// what's already working to close it) and the part that opens. §3 formulas.
fn split(qty: Decimal, held: Decimal, working: Decimal) -> (Decimal, Decimal) {
    let available = (held - working).max(Decimal::ZERO);
    let close = qty.min(available).max(Decimal::ZERO);
    (close, qty - close)
}

fn legs(side: Side, close: Decimal, open: Decimal) -> Vec<Leg> {
    let mut out = Vec::with_capacity(2);
    if close > Decimal::ZERO {
        out.push(Leg {
            side,
            quantity: close,
            position_intent: PositionIntent::Close,
        });
    }
    if open > Decimal::ZERO {
        out.push(Leg {
            side,
            quantity: open,
            position_intent: PositionIntent::Open,
        });
    }
    out
}

/// Plans one draft against `holdings` (S-9, S-10, S-7). `shorts_enabled` is
/// [`SHORTS_ENABLED`] in production. Option writing is blocked whatever `shorts_enabled`
/// says; an option SELL that only closes has no analysis (`short: None`, IPC.md).
pub fn plan_draft(
    draft: DraftQty,
    holdings: &Holdings,
    eligibility: &ShortEligibility,
    shorts_enabled: bool,
) -> DraftPlan {
    match draft.side {
        Side::Sell => {
            let (close_qty, short_qty) =
                split(draft.quantity, holdings.long_held, holdings.open_sell);
            let opens = short_qty > Decimal::ZERO;
            let block_reason = if !opens {
                None
            } else if shorts_enabled || eligibility.is_option {
                eligibility.block_reason()
            } else {
                Some(BlockReason::ShortsDisabled)
            };
            if eligibility.is_option && !opens {
                return DraftPlan {
                    legs: legs(Side::Sell, close_qty, short_qty),
                    short: None,
                };
            }
            DraftPlan {
                legs: legs(Side::Sell, close_qty, short_qty),
                short: Some(ShortAnalysis {
                    held_long: holdings.long_held,
                    open_sell_qty: holdings.open_sell,
                    short_qty,
                    close_qty,
                    allowed: block_reason.is_none(),
                    block_reason,
                    shortable_attribute: eligibility.shortable_attribute,
                    rule201: eligibility.rule201,
                    borrow_rate: eligibility.borrow_rate,
                }),
            }
        }
        Side::Buy => {
            let (cover, open_long) = split(draft.quantity, holdings.short_held, holdings.open_buy);
            DraftPlan {
                legs: legs(Side::Buy, cover, open_long),
                short: None,
            }
        }
        // Validation rejects unknown sides; plan nothing rather than guess.
        Side::Other => DraftPlan {
            legs: vec![],
            short: None,
        },
    }
}

/// Plans drafts for the **same instrument** in batch order. Each draft's quantity is
/// added to `open_sell` / `open_buy` before the next one is planned (§3), whether or not
/// it was blocked, so later drafts never assume shares an earlier draft also sells.
pub fn plan_batch(
    drafts: &[DraftQty],
    holdings: Holdings,
    eligibility: &ShortEligibility,
    shorts_enabled: bool,
) -> Result<Vec<DraftPlan>, AppError> {
    let mut h = holdings;
    drafts
        .iter()
        .map(|d| {
            let plan = plan_draft(*d, &h, eligibility, shorts_enabled);
            // Checked: up to 50 drafts of up to 28 digits each can overflow a `Decimal`.
            match d.side {
                Side::Sell => h.open_sell = checked::add(h.open_sell, d.quantity)?,
                Side::Buy => h.open_buy = checked::add(h.open_buy, d.quantity)?,
                Side::Other => {}
            }
            Ok(plan)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    /// The §3 table runs with the production switch, so it proves shorts work as shipped.
    const ON: bool = SHORTS_ENABLED;
    /// The switched-off path stays covered by passing `false` explicitly.
    const OFF: bool = false;

    fn holdings(long: Decimal, short: Decimal, open_sell: Decimal) -> Holdings {
        Holdings {
            long_held: long,
            short_held: short,
            open_sell,
            open_buy: dec!(0),
        }
    }

    fn elig(
        attr: Option<ShortableAttribute>,
        prohibited: bool,
        margin: MarginType,
    ) -> ShortEligibility {
        ShortEligibility {
            shortable_attribute: attr,
            is_short_prohibited: Some(prohibited),
            margin_type: Some(margin),
            rule201: Some(false),
            borrow_rate: None,
            is_option: false,
        }
    }

    /// An option contract (the eligibility facts themselves would allow a stock short).
    fn option() -> ShortEligibility {
        ShortEligibility {
            is_option: true,
            ..etb()
        }
    }

    fn etb() -> ShortEligibility {
        elig(
            Some(ShortableAttribute::EasyToBorrow),
            false,
            MarginType::RegT,
        )
    }

    fn sell(q: Decimal) -> DraftQty {
        DraftQty {
            side: Side::Sell,
            quantity: q,
        }
    }

    fn buy(q: Decimal) -> DraftQty {
        DraftQty {
            side: Side::Buy,
            quantity: q,
        }
    }

    fn leg(side: Side, q: Decimal, intent: PositionIntent) -> Leg {
        Leg {
            side,
            quantity: q,
            position_intent: intent,
        }
    }

    use PositionIntent::{Close, Open};
    use Side::{Buy, Sell};

    // ---- SAFETY.md §3 table, one test per row (shorts enabled) ----

    #[test]
    fn s7_no_position_sell_etb_margin() {
        let p = plan_draft(
            sell(dec!(10)),
            &holdings(dec!(0), dec!(0), dec!(0)),
            &etb(),
            ON,
        );
        assert_eq!(p.legs, vec![leg(Sell, dec!(10), Open)]);
        assert_eq!(p.blocked(), None);
        assert!(p.short.as_ref().is_some_and(|s| s.allowed));
    }

    #[test]
    fn s7_sell_within_long() {
        // No short checks: even an unknown / not-shortable instrument is fine.
        let unknown = ShortEligibility::default();
        let p = plan_draft(
            sell(dec!(40)),
            &holdings(dec!(100), dec!(0), dec!(0)),
            &unknown,
            ON,
        );
        assert_eq!(p.legs, vec![leg(Sell, dec!(40), Close)]);
        assert_eq!(p.blocked(), None);
        let s = p.short.expect("sell has analysis");
        assert_eq!(s.short_qty, dec!(0));
        assert_eq!(s.close_qty, dec!(40));
    }

    #[test]
    fn s9_sell_more_than_long_splits() {
        let p = plan_draft(
            sell(dec!(100)),
            &holdings(dec!(40), dec!(0), dec!(0)),
            &etb(),
            ON,
        );
        assert_eq!(
            p.legs,
            vec![leg(Sell, dec!(40), Close), leg(Sell, dec!(60), Open)]
        );
        assert_eq!(p.blocked(), None);
    }

    #[test]
    fn s8_open_sell_orders_count() {
        let p = plan_draft(
            sell(dec!(40)),
            &holdings(dec!(100), dec!(0), dec!(80)),
            &etb(),
            ON,
        );
        assert_eq!(
            p.legs,
            vec![leg(Sell, dec!(20), Close), leg(Sell, dec!(20), Open)]
        );
        assert_eq!(p.blocked(), None);
    }

    fn blocked_with(e: ShortEligibility) -> Option<BlockReason> {
        plan_draft(sell(dec!(10)), &holdings(dec!(0), dec!(0), dec!(0)), &e, ON).blocked()
    }

    #[test]
    fn s7_blocked_hard_to_borrow() {
        let e = elig(
            Some(ShortableAttribute::HardToBorrow),
            false,
            MarginType::RegT,
        );
        assert_eq!(blocked_with(e), Some(BlockReason::HardToBorrow));
    }

    #[test]
    fn s7_blocked_not_shortable() {
        let e = elig(
            Some(ShortableAttribute::NotShortable),
            false,
            MarginType::RegT,
        );
        assert_eq!(blocked_with(e), Some(BlockReason::NotShortable));
    }

    #[test]
    fn s7_blocked_prohibited() {
        let e = elig(
            Some(ShortableAttribute::EasyToBorrow),
            true,
            MarginType::RegT,
        );
        assert_eq!(blocked_with(e), Some(BlockReason::ShortProhibited));
    }

    #[test]
    fn s7_blocked_cash_account() {
        let e = elig(
            Some(ShortableAttribute::EasyToBorrow),
            false,
            MarginType::None,
        );
        assert_eq!(blocked_with(e), Some(BlockReason::CashAccount));
    }

    #[test]
    fn s7_blocked_unknown_attr() {
        let e = elig(None, false, MarginType::RegT);
        let p = plan_draft(sell(dec!(10)), &holdings(dec!(0), dec!(0), dec!(0)), &e, ON);
        assert_eq!(p.blocked(), Some(BlockReason::UnknownShortability));
        assert!(p.short.is_some_and(|s| !s.allowed));
    }

    #[test]
    fn s7_add_to_existing_short() {
        let p = plan_draft(
            sell(dec!(10)),
            &holdings(dec!(0), dec!(50), dec!(0)),
            &etb(),
            ON,
        );
        assert_eq!(p.legs, vec![leg(Sell, dec!(10), Open)]);
        assert_eq!(p.blocked(), None);
    }

    #[test]
    fn s10_buy_covers_short() {
        let p = plan_draft(
            buy(dec!(20)),
            &holdings(dec!(0), dec!(50), dec!(0)),
            &etb(),
            ON,
        );
        assert_eq!(p.legs, vec![leg(Buy, dec!(20), Close)]);
        assert_eq!(p.short, None);
    }

    #[test]
    fn s10_buy_flips_to_long() {
        let p = plan_draft(
            buy(dec!(80)),
            &holdings(dec!(0), dec!(50), dec!(0)),
            &etb(),
            ON,
        );
        assert_eq!(
            p.legs,
            vec![leg(Buy, dec!(50), Close), leg(Buy, dec!(30), Open)]
        );
    }

    #[test]
    fn s9_batch_drafts_accumulate() {
        let plans = plan_batch(
            &[sell(dec!(60)), sell(dec!(60))],
            holdings(dec!(100), dec!(0), dec!(0)),
            &etb(),
            ON,
        )
        .expect("plan");
        assert_eq!(plans[0].legs, vec![leg(Sell, dec!(60), Close)]);
        assert_eq!(
            plans[1].legs,
            vec![leg(Sell, dec!(40), Close), leg(Sell, dec!(20), Open)]
        );
        assert!(plans.iter().all(|p| p.blocked().is_none()));
    }

    #[test]
    fn s7_fractional_quantities() {
        let p = plan_draft(
            sell(dec!(12)),
            &holdings(dec!(10.5), dec!(0), dec!(0)),
            &etb(),
            ON,
        );
        assert_eq!(
            p.legs,
            vec![leg(Sell, dec!(10.5), Close), leg(Sell, dec!(1.5), Open)]
        );
        assert_eq!(p.blocked(), None);
    }

    // ---- The production switch ----

    #[test]
    fn shorts_are_enabled_in_production() {
        const { assert!(SHORTS_ENABLED) };
    }

    #[test]
    fn s7_any_short_blocked_when_shorts_disabled() {
        let cases = [
            (sell(dec!(10)), holdings(dec!(0), dec!(0), dec!(0))),
            (sell(dec!(100)), holdings(dec!(40), dec!(0), dec!(0))),
            (sell(dec!(40)), holdings(dec!(100), dec!(0), dec!(80))),
            (sell(dec!(10)), holdings(dec!(0), dec!(50), dec!(0))),
            (sell(dec!(12)), holdings(dec!(10.5), dec!(0), dec!(0))),
        ];
        for (d, h) in cases {
            let p = plan_draft(d, &h, &etb(), OFF);
            assert_eq!(
                p.blocked(),
                Some(BlockReason::ShortsDisabled),
                "{d:?} {h:?}"
            );
            assert!(p.short.as_ref().is_some_and(|s| !s.allowed));
        }
        let e = BlockReason::ShortsDisabled.to_error("XLE");
        assert_eq!(e.kind, crate::error::ErrorKind::Blocked);
        assert_eq!(
            e.message,
            "Can't short XLE: short selling is turned off in this build."
        );
    }

    #[test]
    fn closing_sells_and_buys_allowed_when_shorts_disabled() {
        let p = plan_draft(
            sell(dec!(40)),
            &holdings(dec!(100), dec!(0), dec!(0)),
            &etb(),
            OFF,
        );
        assert_eq!(p.blocked(), None);
        let p = plan_draft(
            buy(dec!(80)),
            &holdings(dec!(0), dec!(50), dec!(0)),
            &etb(),
            OFF,
        );
        assert_eq!(p.blocked(), None);
        assert_eq!(p.legs.len(), 2);
    }

    #[test]
    fn s9_batch_second_draft_blocked_when_shorts_disabled() {
        let plans = plan_batch(
            &[sell(dec!(60)), sell(dec!(60))],
            holdings(dec!(100), dec!(0), dec!(0)),
            &etb(),
            OFF,
        )
        .expect("plan");
        assert_eq!(plans[0].blocked(), None);
        assert_eq!(plans[1].blocked(), Some(BlockReason::ShortsDisabled));
    }

    // ---- Options: writing is blocked (user decision 2026-12-09) ----

    #[test]
    fn s7_option_sell_within_long_closes() {
        let p = plan_draft(
            sell(dec!(1)),
            &holdings(dec!(3), dec!(0), dec!(0)),
            &option(),
            ON,
        );
        assert_eq!(p.legs, vec![leg(Sell, dec!(1), Close)]);
        assert_eq!(p.blocked(), None);
        assert_eq!(p.short, None, "IPC.md: no analysis for an option close");
        // Selling exactly what is held is still a close.
        let p = plan_draft(
            sell(dec!(3)),
            &holdings(dec!(3), dec!(0), dec!(0)),
            &option(),
            ON,
        );
        assert_eq!(p.legs, vec![leg(Sell, dec!(3), Close)]);
        assert_eq!(p.short, None);
    }

    #[test]
    fn s7_option_sell_beyond_long_blocked_option_writing() {
        for h in [
            holdings(dec!(0), dec!(0), dec!(0)),
            // Adding to a short option position is writing too.
            holdings(dec!(0), dec!(2), dec!(0)),
            // Long contracts already being sold by an open order don't count.
            holdings(dec!(2), dec!(0), dec!(2)),
        ] {
            let p = plan_draft(sell(dec!(1)), &h, &option(), ON);
            assert_eq!(p.blocked(), Some(BlockReason::OptionWriting), "{h:?}");
            let s = p.short.expect("analysis for a blocked write");
            assert!(!s.allowed);
            assert_eq!(s.short_qty, dec!(1));
        }
        // Even with shorts switched off, the reason is the permanent one.
        let p = plan_draft(sell(dec!(1)), &Holdings::default(), &option(), OFF);
        assert_eq!(p.blocked(), Some(BlockReason::OptionWriting));
    }

    #[test]
    fn s7_option_split_blocked_as_a_whole() {
        // Hold 1, sell 3: no partial order; the whole draft is refused.
        let p = plan_draft(
            sell(dec!(3)),
            &holdings(dec!(1), dec!(0), dec!(0)),
            &option(),
            ON,
        );
        assert_eq!(p.blocked(), Some(BlockReason::OptionWriting));
        let s = p.short.expect("analysis");
        assert_eq!((s.close_qty, s.short_qty), (dec!(1), dec!(2)));
        assert!(!s.allowed);
        // In a batch, the second draft that runs past the long is refused too.
        let plans = plan_batch(
            &[sell(dec!(1)), sell(dec!(1))],
            holdings(dec!(1), dec!(0), dec!(0)),
            &option(),
            ON,
        )
        .expect("plan");
        assert_eq!(plans[0].blocked(), None);
        assert_eq!(plans[1].blocked(), Some(BlockReason::OptionWriting));
    }

    /// M1: a batch of 28-digit quantities overflows the running open quantity: a
    /// validation error ("That amount is too large."), never a panic.
    #[test]
    fn m1_batch_quantities_that_overflow_are_an_error_not_a_panic() {
        let huge = Decimal::MAX;
        let err = plan_batch(
            &[sell(huge), sell(huge), sell(huge)],
            holdings(dec!(0), dec!(0), dec!(0)),
            &etb(),
            ON,
        )
        .expect_err("overflow");
        assert_eq!(err.message, checked::MSG_TOO_LARGE);
        let err = plan_batch(
            &[buy(huge), buy(huge)],
            holdings(dec!(0), dec!(0), dec!(0)),
            &etb(),
            ON,
        )
        .expect_err("overflow");
        assert_eq!(err.kind, crate::error::ErrorKind::Validation);
    }

    #[test]
    fn s10_option_buy_covering_short_option_is_fine() {
        let p = plan_draft(
            buy(dec!(2)),
            &holdings(dec!(0), dec!(2), dec!(0)),
            &option(),
            ON,
        );
        assert_eq!(p.legs, vec![leg(Buy, dec!(2), Close)]);
        assert_eq!(p.blocked(), None);
        assert_eq!(p.short, None);
        let p = plan_draft(buy(dec!(5)), &Holdings::default(), &option(), ON);
        assert_eq!(p.legs, vec![leg(Buy, dec!(5), Open)]);
        assert_eq!(p.blocked(), None);
    }

    #[test]
    fn option_writing_message_keeps_the_osi_symbol_exact() {
        let osi = "TSLA  270115C00250000";
        let e = BlockReason::OptionWriting.to_error(osi);
        assert_eq!(e.kind, crate::error::ErrorKind::Blocked);
        assert_eq!(
            e.message,
            "Can't sell TSLA  270115C00250000 to open: writing options isn't supported in InvestPro."
        );
        let v = serde_json::to_value(BlockReason::OptionWriting).expect("ser");
        assert_eq!(v, serde_json::json!("option_writing"));
    }

    #[test]
    fn eligibility_detects_options_by_type_or_osi_symbol() {
        let mut inst: Instrument = serde_json::from_value(crate::testing::fake_api::instrument(
            "AAPL",
            "0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b",
        ))
        .expect("instrument");
        inst.instrument_type = Some(SecurityType::CommonStock);
        let stock = ShortEligibility::new(Some(&inst), Some(MarginType::RegT), None, None);
        assert!(!stock.is_option);
        assert_eq!(stock.block_reason(), None);

        inst.instrument_type = Some(SecurityType::Option);
        let by_type = ShortEligibility::new(Some(&inst), Some(MarginType::RegT), None, None);
        assert!(by_type.is_option);
        assert_eq!(by_type.block_reason(), Some(BlockReason::OptionWriting));

        inst.instrument_type = None;
        inst.symbol = "TSLA  270115C00250000".into();
        let by_symbol = ShortEligibility::new(Some(&inst), Some(MarginType::RegT), None, None);
        assert!(by_symbol.is_option);
    }

    // ---- Supporting logic ----

    #[test]
    fn s7_missing_instrument_or_balances_is_unknown() {
        let no_instrument = ShortEligibility::new(None, Some(MarginType::RegT), None, None);
        assert_eq!(
            no_instrument.block_reason(),
            Some(BlockReason::UnknownShortability)
        );
        let no_balances = ShortEligibility {
            margin_type: None,
            ..etb()
        };
        assert_eq!(
            no_balances.block_reason(),
            Some(BlockReason::UnknownShortability)
        );
        let other_attr = elig(Some(ShortableAttribute::Other), false, MarginType::RegT);
        assert_eq!(
            other_attr.block_reason(),
            Some(BlockReason::UnknownShortability)
        );
    }

    #[test]
    fn s7_other_margin_types_count_as_cash() {
        for m in [MarginType::Other, MarginType::Unknown] {
            let e = elig(Some(ShortableAttribute::EasyToBorrow), false, m);
            assert_eq!(e.block_reason(), Some(BlockReason::CashAccount));
        }
        let pm = elig(
            Some(ShortableAttribute::EasyToBorrow),
            false,
            MarginType::PortfolioMargin,
        );
        assert_eq!(pm.block_reason(), None);
    }

    #[test]
    fn rule201_is_reported_but_never_blocks() {
        for r in [Some(true), None] {
            let e = ShortEligibility {
                rule201: r,
                ..etb()
            };
            let p = plan_draft(sell(dec!(10)), &Holdings::default(), &e, ON);
            assert_eq!(p.blocked(), None);
            assert_eq!(p.short.map(|s| s.rule201), Some(r));
        }
    }

    #[test]
    fn s8_holdings_from_positions_and_open_orders() {
        let positions: Vec<Position> = serde_json::from_value(serde_json::json!([
            pos("A", "LONG", "30"),
            pos("A", "LONG", "10.5"),
            pos("A", "SHORT", "-5"),
            pos("B", "LONG", "999")
        ]))
        .expect("positions");
        let orders: Vec<Order> = serde_json::from_value(serde_json::json!([
            ord(Some("A"), "XYZ", "SELL", "NEW", "7"),
            ord(Some("A"), "XYZ", "SELL", "PARTIALLY_FILLED", "3"),
            ord(Some("A"), "XYZ", "SELL", "FILLED", "0"),
            ord(Some("A"), "XYZ", "SELL", "CANCELED", "50"),
            ord(Some("A"), "XYZ", "BUY", "PENDING_NEW", "2"),
            ord(None, "XYZ", "BUY", "NEW", "1"),
            ord(Some("B"), "XYZ", "SELL", "NEW", "100"),
            ord(None, "OTHER", "SELL", "NEW", "100"),
        ]))
        .expect("orders");
        let h = Holdings::for_instrument(&positions, &orders, "A", "XYZ").expect("holdings");
        assert_eq!(
            h,
            Holdings {
                long_held: dec!(40.5),
                short_held: dec!(5),
                open_sell: dec!(10),
                open_buy: dec!(3),
            }
        );
    }

    fn pos(id: &str, kind: &str, qty: &str) -> serde_json::Value {
        serde_json::json!({
            "account_id": 1, "instrument_id": id, "instrument_type": "COMMON_STOCK",
            "symbol": "XYZ", "position_type": kind, "quantity": qty,
            "available_quantity": qty, "market_value": "0"
        })
    }

    fn ord(
        id: Option<&str>,
        sym: &str,
        side: &str,
        status: &str,
        leaves: &str,
    ) -> serde_json::Value {
        serde_json::json!({
            "id": "o", "client_order_id": "c", "account_id": 1, "instrument_id": id,
            "symbol": sym, "side": side, "status": status, "order_type": "LIMIT",
            "time_in_force": "DAY", "quantity": "100", "filled_quantity": "0",
            "leaves_quantity": leaves, "venue": "XNAS",
            "created_at": "2026-12-07T15:00:00Z", "updated_at": "2026-12-07T15:00:00Z"
        })
    }

    #[test]
    fn analysis_serialises_to_ipc_shape() {
        let rated = ShortEligibility {
            borrow_rate: Some(dec!(3.7012)),
            rule201: None,
            ..etb()
        };
        let p = plan_draft(
            sell(dec!(100)),
            &holdings(dec!(40), dec!(0), dec!(0)),
            &rated,
            SHORTS_ENABLED,
        );
        let v = serde_json::to_value(p.short.expect("analysis")).expect("ser");
        assert_eq!(
            v,
            serde_json::json!({
                "heldLong": "40", "openSellQty": "0", "shortQty": "60", "closeQty": "40",
                "allowed": true, "shortableAttribute": "EASY_TO_BORROW", "rule201": null,
                "borrowRate": "3.7012"
            })
        );
        let p = plan_draft(
            sell(dec!(100)),
            &holdings(dec!(40), dec!(0), dec!(0)),
            &etb(),
            OFF,
        );
        let v = serde_json::to_value(p.short.expect("analysis")).expect("ser");
        assert_eq!(
            v,
            serde_json::json!({
                "heldLong": "40", "openSellQty": "0", "shortQty": "60", "closeQty": "40",
                "allowed": false, "blockReason": "shorts_disabled",
                "shortableAttribute": "EASY_TO_BORROW", "rule201": false
            })
        );
        let l = serde_json::to_value(leg(Sell, dec!(1.5), Open)).expect("ser");
        assert_eq!(
            l,
            serde_json::json!({ "side": "SELL", "quantity": "1.5", "positionIntent": "OPEN" })
        );
    }
}
