//! The practice ledger: one paper account, its orders, fills and positions
//! (DB_SCHEMA.md § `0004_paper.sql`).
//!
//! Every change that touches money happens in **one transaction**: a fill writes the fill,
//! the order's status, the cash and the position together; a reset deletes the account's
//! orders, fills and positions and sets the cash back together. Money and quantities are
//! `Decimal` everywhere and stored as TEXT decimal strings.
//!
//! Rounding: a buy's cost is rounded **up** to the cent and a sell's proceeds **down** to
//! the cent, so rounding never gives practice money away. No fees (IPC.md `paper_submit`).
//! Cash can never go below zero: a buy that costs more than the cash is rejected, as is a
//! sell of more than the position holds (practice never goes short, N-2).
//!
//! All functions are synchronous (like `db.rs`); call them from async code through
//! `tokio::task::spawn_blocking`. Nothing here talks to ClearStreet.
//!
//! Overflow: the sums and products here run inside a transaction, i.e. while the `Db`
//! mutex is held, so they use [`crate::checked`] (a `Decimal` operator would panic and
//! poison the lock for the whole app). An overflow is `validation` "That amount is too
//! large." and the transaction rolls back. Quantities are capped at [`MAX_QUANTITY`].

use std::str::FromStr;

use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, Row, Transaction, params};
use rust_decimal::{Decimal, RoundingStrategy};

use crate::checked;
use crate::db::{Db, parse_ts, ts};
use crate::error::AppError;

/// `blocked` when an order isn't `open` any more (filled, cancelled, expired, rejected).
pub const ORDER_NOT_OPEN_MESSAGE: &str = "This practice order is no longer open.";
/// `blocked` when there's no practice account yet.
pub const NO_ACCOUNT_MESSAGE: &str = "Create a practice account first.";
/// `blocked` from [`create_account`] when one already exists.
pub const ACCOUNT_EXISTS_MESSAGE: &str = "You already have a practice account.";
/// Most shares one practice order can be for: far more than any practice cash buys, and
/// keeps every product and sum far from `Decimal`'s limit.
pub const MAX_QUANTITY: Decimal = Decimal::from_parts(1_000_000_000, 0, 0, false, 0);
/// The quantity message above [`MAX_QUANTITY`].
pub const MSG_QUANTITY_TOO_LARGE: &str = "Enter 1,000,000,000 shares or fewer.";

macro_rules! paper_enum {
    ($(#[$m:meta])* $name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name { $($variant),+ }

        impl $name {
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $text),+ }
            }

            pub fn parse(s: &str) -> Result<Self, AppError> {
                match s {
                    $($text => Ok(Self::$variant),)+
                    other => Err(AppError::bug(format_args!(
                        concat!("unknown ", stringify!($name), " in local database: {}"), other
                    ))),
                }
            }
        }
    };
}

paper_enum!(PaperSide {
    Buy => "BUY",
    Sell => "SELL",
});

paper_enum!(PaperOrderType {
    Limit => "LIMIT",
    Market => "MARKET",
});

paper_enum!(PaperTimeInForce {
    Day => "DAY",
    GoodTillCancel => "GOOD_TILL_CANCEL",
});

paper_enum!(
    /// `paper_orders.status`. Only `Open` orders can change.
    PaperOrderStatus {
        Open => "open",
        Filled => "filled",
        Cancelled => "cancelled",
        Expired => "expired",
        Rejected => "rejected",
    }
);

/// The practice account (one per install).
#[derive(Debug, Clone, PartialEq)]
pub struct PaperAccount {
    pub id: String,
    pub starting_cash: Decimal,
    pub cash: Decimal,
    pub reset_count: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// One `paper_orders` row.
#[derive(Debug, Clone, PartialEq)]
pub struct PaperOrder {
    /// `pp-<uuidv7>`; never sent anywhere.
    pub id: String,
    pub account_id: String,
    /// The `OrderDraft` JSON (IPC.md).
    pub draft_json: String,
    pub instrument_id: String,
    pub symbol: String,
    pub side: PaperSide,
    pub quantity: Decimal,
    pub order_type: PaperOrderType,
    /// Set for `Limit` only.
    pub limit_price: Option<Decimal>,
    pub time_in_force: PaperTimeInForce,
    pub status: PaperOrderStatus,
    pub reject_reason: Option<String>,
    pub guided_plan_id: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// What [`place_order`] needs; the rest (id, status, times) the ledger fills in.
#[derive(Debug, Clone, PartialEq)]
pub struct NewPaperOrder {
    pub draft_json: String,
    pub instrument_id: String,
    pub symbol: String,
    pub side: PaperSide,
    pub quantity: Decimal,
    pub order_type: PaperOrderType,
    pub limit_price: Option<Decimal>,
    pub time_in_force: PaperTimeInForce,
    pub guided_plan_id: Option<String>,
}

/// One `paper_fills` row (always the whole order: no partial fills).
#[derive(Debug, Clone, PartialEq)]
pub struct PaperFill {
    pub id: String,
    pub order_id: String,
    pub account_id: String,
    pub instrument_id: String,
    pub symbol: String,
    pub side: PaperSide,
    pub quantity: Decimal,
    /// The snapshot ask (buy) or bid (sell) used.
    pub price: Decimal,
    pub at: DateTime<Utc>,
}

/// One `paper_positions` row. `quantity` > 0 always (a position sold to zero is deleted).
#[derive(Debug, Clone, PartialEq)]
pub struct PaperPosition {
    pub account_id: String,
    pub instrument_id: String,
    pub symbol: String,
    pub quantity: Decimal,
    /// Average cost per share, rounded to [`AVG_PRICE_DP`] places.
    pub avg_price: Decimal,
    pub updated_at: DateTime<Utc>,
}

/// Decimal places kept in [`PaperPosition::avg_price`].
pub const AVG_PRICE_DP: u32 = 8;

/// What a fill changed: the fill, the order (now `filled`), the account with its new cash
/// and the instrument's position afterwards (`None` when a sell closed it).
#[derive(Debug, Clone, PartialEq)]
pub struct Filled {
    pub order: PaperOrder,
    pub fill: PaperFill,
    pub account: PaperAccount,
    pub position: Option<PaperPosition>,
}

/// Result of [`fill_order`].
#[derive(Debug, Clone, PartialEq)]
pub enum FillOutcome {
    Filled(Box<Filled>),
    /// Not filled and now `rejected` (not enough cash, or not enough shares to sell).
    /// Nothing else changed.
    Rejected(Box<PaperOrder>),
}

// ---------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------

fn dec(s: &str) -> Result<Decimal, AppError> {
    Decimal::from_str(s)
        .map_err(|e| AppError::bug(format_args!("bad decimal in local database: {s} ({e})")))
}

fn dec_opt(s: Option<String>) -> Result<Option<Decimal>, AppError> {
    s.as_deref().map(dec).transpose()
}

/// A buy's cost: up to the cent. `validation` "That amount is too large." on overflow.
pub fn buy_cost(quantity: Decimal, price: Decimal) -> Result<Decimal, AppError> {
    Ok(checked::mul(quantity, price)?.round_dp_with_strategy(2, RoundingStrategy::AwayFromZero))
}

/// A sell's proceeds: down to the cent. `validation` "That amount is too large." on
/// overflow.
pub fn sell_proceeds(quantity: Decimal, price: Decimal) -> Result<Decimal, AppError> {
    Ok(checked::mul(quantity, price)?.round_dp_with_strategy(2, RoundingStrategy::ToZero))
}

/// `$1234.50`: money in a message (cents always shown).
fn money_text(d: Decimal) -> String {
    format!("${:.2}", d)
}

const ACCOUNT_COLS: &str = "id, starting_cash, cash, reset_count, created_at, updated_at";

fn query_account(tx: &Transaction<'_>) -> Result<Option<PaperAccount>, AppError> {
    let row = tx
        .query_row(
            &format!("SELECT {ACCOUNT_COLS} FROM paper_accounts ORDER BY created_at LIMIT 1"),
            [],
            |r| {
                let text: [String; 5] = [r.get(0)?, r.get(1)?, r.get(2)?, r.get(4)?, r.get(5)?];
                Ok((text, r.get::<_, i64>(3)?))
            },
        )
        .optional()?;
    row.map(|([id, starting, cash, created, updated], reset_count)| {
        Ok(PaperAccount {
            id,
            starting_cash: dec(&starting)?,
            cash: dec(&cash)?,
            reset_count,
            created_at: parse_ts(&created)?,
            updated_at: parse_ts(&updated)?,
        })
    })
    .transpose()
}

fn require_account(tx: &Transaction<'_>) -> Result<PaperAccount, AppError> {
    query_account(tx)?.ok_or_else(|| AppError::blocked(NO_ACCOUNT_MESSAGE))
}

const ORDER_COLS: &str = "id, account_id, draft_json, instrument_id, symbol, side, quantity, \
     order_type, limit_price, time_in_force, status, reject_reason, guided_plan_id, \
     created_at, updated_at";

type OrderRow = ([String; 10], Option<String>, Option<String>, Option<String>);

fn order_from_row(r: &Row<'_>) -> rusqlite::Result<OrderRow> {
    Ok((
        [
            r.get(0)?,
            r.get(1)?,
            r.get(2)?,
            r.get(3)?,
            r.get(4)?,
            r.get(5)?,
            r.get(6)?,
            r.get(7)?,
            r.get(9)?,
            r.get(10)?,
        ],
        r.get(8)?,
        r.get(11)?,
        r.get(12)?,
    ))
}

fn order_from_parts(
    (row, limit_price, reject_reason, guided_plan_id): OrderRow,
    created: String,
    updated: String,
) -> Result<PaperOrder, AppError> {
    let [
        id,
        account_id,
        draft_json,
        instrument_id,
        symbol,
        side,
        quantity,
        order_type,
        tif,
        status,
    ] = row;
    Ok(PaperOrder {
        id,
        account_id,
        draft_json,
        instrument_id,
        symbol,
        side: PaperSide::parse(&side)?,
        quantity: dec(&quantity)?,
        order_type: PaperOrderType::parse(&order_type)?,
        limit_price: dec_opt(limit_price)?,
        time_in_force: PaperTimeInForce::parse(&tif)?,
        status: PaperOrderStatus::parse(&status)?,
        reject_reason,
        guided_plan_id,
        created_at: parse_ts(&created)?,
        updated_at: parse_ts(&updated)?,
    })
}

fn query_orders(
    tx: &Transaction<'_>,
    where_sql: &str,
    params: impl rusqlite::Params,
) -> Result<Vec<PaperOrder>, AppError> {
    let mut stmt = tx.prepare(&format!(
        "SELECT {ORDER_COLS} FROM paper_orders {where_sql}"
    ))?;
    let rows = stmt
        .query_map(params, |r| {
            Ok((
                order_from_row(r)?,
                r.get::<_, String>(13)?,
                r.get::<_, String>(14)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|(row, c, u)| order_from_parts(row, c, u))
        .collect()
}

fn query_order(tx: &Transaction<'_>, id: &str) -> Result<Option<PaperOrder>, AppError> {
    Ok(query_orders(tx, "WHERE id = ?1", [id])?.pop())
}

const POSITION_COLS: &str = "account_id, instrument_id, symbol, quantity, avg_price, updated_at";

fn query_positions(
    tx: &Transaction<'_>,
    where_sql: &str,
    params: impl rusqlite::Params,
) -> Result<Vec<PaperPosition>, AppError> {
    let mut stmt = tx.prepare(&format!(
        "SELECT {POSITION_COLS} FROM paper_positions {where_sql}"
    ))?;
    let rows = stmt
        .query_map(params, |r| {
            Ok([
                r.get::<_, String>(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ])
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|[account_id, instrument_id, symbol, qty, avg, updated]| {
            Ok(PaperPosition {
                account_id,
                instrument_id,
                symbol,
                quantity: dec(&qty)?,
                avg_price: dec(&avg)?,
                updated_at: parse_ts(&updated)?,
            })
        })
        .collect()
}

fn query_position(
    tx: &Transaction<'_>,
    account_id: &str,
    instrument_id: &str,
) -> Result<Option<PaperPosition>, AppError> {
    Ok(query_positions(
        tx,
        "WHERE account_id = ?1 AND instrument_id = ?2",
        params![account_id, instrument_id],
    )?
    .pop())
}

fn set_order_status(
    tx: &Transaction<'_>,
    id: &str,
    status: PaperOrderStatus,
    reason: Option<&str>,
    now: DateTime<Utc>,
) -> Result<(), AppError> {
    tx.execute(
        "UPDATE paper_orders SET status = ?2, reject_reason = ?3, updated_at = ?4
          WHERE id = ?1 AND status = 'open'",
        params![id, status.as_str(), reason, ts(now)],
    )?;
    Ok(())
}

fn set_cash(
    tx: &Transaction<'_>,
    account_id: &str,
    cash: Decimal,
    now: DateTime<Utc>,
) -> Result<(), AppError> {
    if cash.is_sign_negative() && !cash.is_zero() {
        return Err(AppError::bug(format_args!(
            "practice cash would go negative: {cash}"
        )));
    }
    tx.execute(
        "UPDATE paper_accounts SET cash = ?2, updated_at = ?3 WHERE id = ?1",
        params![account_id, cash.to_string(), ts(now)],
    )?;
    Ok(())
}

/// Open SELL quantity already waiting for `instrument_id` (excluding `except_id`).
fn open_sell_quantity(
    tx: &Transaction<'_>,
    account_id: &str,
    instrument_id: &str,
    except_id: Option<&str>,
) -> Result<Decimal, AppError> {
    let open = query_orders(
        tx,
        "WHERE account_id = ?1 AND instrument_id = ?2 AND side = 'SELL' AND status = 'open'",
        params![account_id, instrument_id],
    )?;
    checked::sum(
        open.iter()
            .filter(|o| Some(o.id.as_str()) != except_id)
            .map(|o| o.quantity),
    )
}

fn oversell_message(held: Decimal, symbol: &str) -> String {
    format!(
        "You can't sell more than you own. You own {} of {symbol}.",
        held.normalize()
    )
}

// ---------------------------------------------------------------------------------------
// Account
// ---------------------------------------------------------------------------------------

/// The practice account, if one was created.
pub fn get_account(db: &Db) -> Result<Option<PaperAccount>, AppError> {
    db.with_transaction(query_account)
}

/// Creates the one practice account with `starting_cash` (validated by the command:
/// IPC.md `paper_create_account`). `blocked` if one exists.
pub fn create_account(
    db: &Db,
    starting_cash: Decimal,
    now: DateTime<Utc>,
) -> Result<PaperAccount, AppError> {
    if starting_cash <= Decimal::ZERO {
        return Err(AppError::bug(format_args!(
            "starting cash must be positive: {starting_cash}"
        )));
    }
    db.with_transaction(|tx| {
        if query_account(tx)?.is_some() {
            return Err(AppError::blocked(ACCOUNT_EXISTS_MESSAGE));
        }
        let id = uuid::Uuid::now_v7().to_string();
        tx.execute(
            "INSERT INTO paper_accounts (id, starting_cash, cash, reset_count, created_at,
                 updated_at)
             VALUES (?1, ?2, ?2, 0, ?3, ?3)",
            params![id, starting_cash.to_string(), ts(now)],
        )?;
        require_account(tx)
    })
}

/// Reset (IPC.md `paper_reset_account`), in one transaction: deletes the account's orders,
/// fills and positions, sets `starting_cash` and `cash` to `starting_cash` and adds one to
/// `reset_count`. The journal is not touched.
pub fn reset_account(
    db: &Db,
    starting_cash: Decimal,
    now: DateTime<Utc>,
) -> Result<PaperAccount, AppError> {
    if starting_cash <= Decimal::ZERO {
        return Err(AppError::bug(format_args!(
            "starting cash must be positive: {starting_cash}"
        )));
    }
    db.with_transaction(|tx| {
        let account = require_account(tx)?;
        // Fills first: they reference orders.
        for table in ["paper_fills", "paper_orders", "paper_positions"] {
            tx.execute(
                &format!("DELETE FROM {table} WHERE account_id = ?1"),
                [&account.id],
            )?;
        }
        tx.execute(
            "UPDATE paper_accounts
                SET starting_cash = ?2, cash = ?2, reset_count = reset_count + 1,
                    updated_at = ?3
              WHERE id = ?1",
            params![account.id, starting_cash.to_string(), ts(now)],
        )?;
        require_account(tx)
    })
}

// ---------------------------------------------------------------------------------------
// Orders and fills
// ---------------------------------------------------------------------------------------

/// Records a new `open` order. Checks the ledger's own invariants only (the V-rules and
/// N-rules run before this, in the engine): quantity > 0; a limit price > 0 for `Limit`
/// and none for `Market`; a SELL no larger than the position less other open SELLs
/// (practice never goes short).
pub fn place_order(
    db: &Db,
    new: &NewPaperOrder,
    now: DateTime<Utc>,
) -> Result<PaperOrder, AppError> {
    place_order_with_id(db, &new_order_id(), new, now)
}

/// A new paper order id: `pp-<uuidv7>` (never sent anywhere).
pub fn new_order_id() -> String {
    format!("pp-{}", uuid::Uuid::now_v7())
}

/// [`place_order`] with an id chosen earlier: the engine assigns ids at preview, so the
/// preview entries (and, later, the journal) can name an order before it exists.
pub fn place_order_with_id(
    db: &Db,
    id: &str,
    new: &NewPaperOrder,
    now: DateTime<Utc>,
) -> Result<PaperOrder, AppError> {
    let mut details = std::collections::BTreeMap::new();
    if new.quantity <= Decimal::ZERO {
        details.insert("quantity".into(), "Must be more than 0.".into());
    } else if new.quantity > MAX_QUANTITY {
        details.insert("quantity".into(), MSG_QUANTITY_TOO_LARGE.into());
    }
    match (new.order_type, new.limit_price) {
        (PaperOrderType::Limit, Some(p)) if p > Decimal::ZERO => {}
        (PaperOrderType::Limit, _) => {
            details.insert(
                "limitPrice".into(),
                "Required for limit orders, and more than 0.".into(),
            );
        }
        (PaperOrderType::Market, None) => {}
        (PaperOrderType::Market, Some(_)) => {
            details.insert(
                "limitPrice".into(),
                "Market orders don't take a limit price.".into(),
            );
        }
    }
    if !details.is_empty() {
        return Err(AppError::validation(details));
    }
    db.with_transaction(|tx| {
        let account = require_account(tx)?;
        if new.side == PaperSide::Sell {
            let held = query_position(tx, &account.id, &new.instrument_id)?
                .map_or(Decimal::ZERO, |p| p.quantity);
            let waiting = open_sell_quantity(tx, &account.id, &new.instrument_id, None)?;
            let left = checked::sub(held, waiting)?;
            if new.quantity > left {
                return Err(AppError::blocked(oversell_message(left, &new.symbol)));
            }
        }
        tx.execute(
            "INSERT INTO paper_orders (id, account_id, draft_json, instrument_id, symbol, side,
                 quantity, order_type, limit_price, time_in_force, status, reject_reason,
                 guided_plan_id, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'open', NULL, ?11, ?12, ?12)",
            params![
                id,
                account.id,
                new.draft_json,
                new.instrument_id,
                new.symbol,
                new.side.as_str(),
                new.quantity.to_string(),
                new.order_type.as_str(),
                new.limit_price.map(|p| p.to_string()),
                new.time_in_force.as_str(),
                new.guided_plan_id,
                ts(now),
            ],
        )?;
        query_order(tx, id)?
            .ok_or_else(|| AppError::bug(format_args!("paper order {id} vanished on insert")))
    })
}

/// Records an order that couldn't be placed (e.g. a sell larger than the position by the
/// time it was submitted) as `rejected` with `reason`, so the submit result and the order
/// history can show it. No cash or position changes.
pub fn insert_rejected_order(
    db: &Db,
    id: &str,
    new: &NewPaperOrder,
    reason: &str,
    now: DateTime<Utc>,
) -> Result<PaperOrder, AppError> {
    db.with_transaction(|tx| {
        let account = require_account(tx)?;
        tx.execute(
            "INSERT INTO paper_orders (id, account_id, draft_json, instrument_id, symbol, side,
                 quantity, order_type, limit_price, time_in_force, status, reject_reason,
                 guided_plan_id, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'rejected', ?11, ?12, ?13, ?13)",
            params![
                id,
                account.id,
                new.draft_json,
                new.instrument_id,
                new.symbol,
                new.side.as_str(),
                new.quantity.to_string(),
                new.order_type.as_str(),
                new.limit_price.map(|p| p.to_string()),
                new.time_in_force.as_str(),
                reason,
                new.guided_plan_id,
                ts(now),
            ],
        )?;
        query_order(tx, id)?
            .ok_or_else(|| AppError::bug(format_args!("paper order {id} vanished on insert")))
    })
}

/// Fills an `open` order in full at `price` (the snapshot ask for a buy, bid for a sell;
/// chosen by `paper::fills`). One transaction writes the fill, the order status, the cash
/// and the position. If the account can't afford a buy, or holds fewer shares than a sell,
/// the order becomes `rejected` instead and nothing else changes.
pub fn fill_order(
    db: &Db,
    order_id: &str,
    price: Decimal,
    now: DateTime<Utc>,
) -> Result<FillOutcome, AppError> {
    if price <= Decimal::ZERO {
        return Err(AppError::bug(format_args!(
            "paper fill price must be positive: {price}"
        )));
    }
    db.with_transaction(|tx| {
        let account = require_account(tx)?;
        let order = query_order(tx, order_id)?
            .filter(|o| o.account_id == account.id && o.status == PaperOrderStatus::Open)
            .ok_or_else(|| AppError::blocked(ORDER_NOT_OPEN_MESSAGE))?;
        let held = query_position(tx, &account.id, &order.instrument_id)?;

        // An amount too large for a `Decimal` rejects the order (with "That amount is too
        // large.") rather than failing every later poll with the order still open.
        // `fill_math` only fails on overflow.
        let math = fill_math(&order, held.as_ref(), &account, price)
            .unwrap_or_else(|e| FillMath::Reject(e.message));
        let (cash, position) = match math {
            FillMath::Apply { cash, position } => (cash, position),
            FillMath::Reject(reason) => {
                set_order_status(
                    tx,
                    &order.id,
                    PaperOrderStatus::Rejected,
                    Some(&reason),
                    now,
                )?;
                return reject(tx, &order.id);
            }
        };

        set_cash(tx, &account.id, cash, now)?;
        match position {
            Some((qty, avg)) => {
                tx.execute(
                    "INSERT INTO paper_positions (account_id, instrument_id, symbol, quantity,
                         avg_price, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT(account_id, instrument_id) DO UPDATE SET
                         symbol = excluded.symbol, quantity = excluded.quantity,
                         avg_price = excluded.avg_price, updated_at = excluded.updated_at",
                    params![
                        account.id,
                        order.instrument_id,
                        order.symbol,
                        qty.to_string(),
                        avg.to_string(),
                        ts(now)
                    ],
                )?;
            }
            None => {
                tx.execute(
                    "DELETE FROM paper_positions WHERE account_id = ?1 AND instrument_id = ?2",
                    params![account.id, order.instrument_id],
                )?;
            }
        }
        let fill = PaperFill {
            id: uuid::Uuid::now_v7().to_string(),
            order_id: order.id.clone(),
            account_id: account.id.clone(),
            instrument_id: order.instrument_id.clone(),
            symbol: order.symbol.clone(),
            side: order.side,
            quantity: order.quantity,
            price,
            at: now,
        };
        tx.execute(
            "INSERT INTO paper_fills (id, order_id, account_id, instrument_id, symbol, side,
                 quantity, price, at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                fill.id,
                fill.order_id,
                fill.account_id,
                fill.instrument_id,
                fill.symbol,
                fill.side.as_str(),
                fill.quantity.to_string(),
                fill.price.to_string(),
                ts(fill.at)
            ],
        )?;
        set_order_status(tx, &order.id, PaperOrderStatus::Filled, None, now)?;
        Ok(FillOutcome::Filled(Box::new(Filled {
            position: query_position(tx, &account.id, &order.instrument_id)?,
            order: query_order(tx, &order.id)?
                .ok_or_else(|| AppError::bug("paper order vanished on fill"))?,
            fill,
            account: require_account(tx)?,
        })))
    })
}

/// What a fill would do, computed before anything is written.
enum FillMath {
    /// The new cash and the position afterwards (`None`: a sell closed it).
    Apply {
        cash: Decimal,
        position: Option<(Decimal, Decimal)>,
    },
    /// The order is rejected with this reason; nothing else changes.
    Reject(String),
}

/// The cash and position after filling `order` at `price` (checked arithmetic: `Err` only
/// on overflow). Not enough cash, or a sell larger than the position, is a reject.
fn fill_math(
    order: &PaperOrder,
    held: Option<&PaperPosition>,
    account: &PaperAccount,
    price: Decimal,
) -> Result<FillMath, AppError> {
    Ok(match order.side {
        PaperSide::Buy => {
            let cost = buy_cost(order.quantity, price)?;
            if cost > account.cash {
                return Ok(FillMath::Reject(format!(
                    "Not enough practice cash ({}) for this order ({}).",
                    money_text(account.cash),
                    money_text(cost)
                )));
            }
            let (old_qty, old_avg) = held.map_or((Decimal::ZERO, Decimal::ZERO), |p| {
                (p.quantity, p.avg_price)
            });
            let qty = checked::add(old_qty, order.quantity)?;
            let total = checked::add(
                checked::mul(old_qty, old_avg)?,
                checked::mul(order.quantity, price)?,
            )?;
            let avg = checked::div(total, qty)?.round_dp(AVG_PRICE_DP);
            FillMath::Apply {
                cash: checked::sub(account.cash, cost)?,
                position: Some((qty, avg)),
            }
        }
        PaperSide::Sell => {
            let held_qty = held.map_or(Decimal::ZERO, |p| p.quantity);
            if order.quantity > held_qty {
                return Ok(FillMath::Reject(oversell_message(held_qty, &order.symbol)));
            }
            let qty = checked::sub(held_qty, order.quantity)?;
            let avg = held.map_or(Decimal::ZERO, |p| p.avg_price);
            FillMath::Apply {
                cash: checked::add(account.cash, sell_proceeds(order.quantity, price)?)?,
                position: (!qty.is_zero()).then_some((qty, avg)),
            }
        }
    })
}

fn reject(tx: &Transaction<'_>, order_id: &str) -> Result<FillOutcome, AppError> {
    let order = query_order(tx, order_id)?
        .ok_or_else(|| AppError::bug("paper order vanished on reject"))?;
    Ok(FillOutcome::Rejected(Box::new(order)))
}

/// Ends an `open` order without a fill: `Cancelled` (the user), `Expired` (DAY at 16:00
/// ET) or `Rejected` with `reason` (e.g. "No live price right now."). `blocked` if the
/// order isn't open. `Open`/`Filled` are not allowed here.
pub fn close_order(
    db: &Db,
    order_id: &str,
    status: PaperOrderStatus,
    reason: Option<&str>,
    now: DateTime<Utc>,
) -> Result<PaperOrder, AppError> {
    if matches!(status, PaperOrderStatus::Open | PaperOrderStatus::Filled) {
        return Err(AppError::bug(format_args!(
            "close_order can't set {}",
            status.as_str()
        )));
    }
    db.with_transaction(|tx| {
        let order = query_order(tx, order_id)?
            .filter(|o| o.status == PaperOrderStatus::Open)
            .ok_or_else(|| AppError::blocked(ORDER_NOT_OPEN_MESSAGE))?;
        set_order_status(tx, &order.id, status, reason, now)?;
        query_order(tx, &order.id)?.ok_or_else(|| AppError::bug("paper order vanished on close"))
    })
}

// ---------------------------------------------------------------------------------------
// Reads
// ---------------------------------------------------------------------------------------

/// One order by id.
pub fn get_order(db: &Db, order_id: &str) -> Result<Option<PaperOrder>, AppError> {
    db.with_transaction(|tx| query_order(tx, order_id))
}

/// Orders, newest first, at most `limit`; `open_only` keeps `open` ones.
pub fn list_orders(db: &Db, open_only: bool, limit: u32) -> Result<Vec<PaperOrder>, AppError> {
    let filter = if open_only {
        "WHERE status = 'open'"
    } else {
        ""
    };
    db.with_transaction(|tx| {
        query_orders(
            tx,
            &format!("{filter} ORDER BY created_at DESC, id DESC LIMIT ?1"),
            [limit],
        )
    })
}

/// Positions, by symbol.
pub fn list_positions(db: &Db) -> Result<Vec<PaperPosition>, AppError> {
    db.with_transaction(|tx| query_positions(tx, "ORDER BY symbol, instrument_id", []))
}

/// Fills, newest first: `limit` rows after skipping `offset`.
pub fn list_fills(db: &Db, offset: u32, limit: u32) -> Result<Vec<PaperFill>, AppError> {
    db.with_transaction(|tx| {
        query_fills(
            tx,
            "ORDER BY at DESC, id DESC LIMIT ?1 OFFSET ?2",
            params![limit, offset],
        )
    })
}

/// The fill of one order, if it filled (at most one: no partial fills).
pub fn fill_for_order(db: &Db, order_id: &str) -> Result<Option<PaperFill>, AppError> {
    db.with_transaction(|tx| Ok(query_fills(tx, "WHERE order_id = ?1", [order_id])?.pop()))
}

fn query_fills(
    tx: &Transaction<'_>,
    tail_sql: &str,
    params: impl rusqlite::Params,
) -> Result<Vec<PaperFill>, AppError> {
    {
        let mut stmt = tx.prepare(&format!(
            "SELECT id, order_id, account_id, instrument_id, symbol, side, quantity, price, at
               FROM paper_fills {tail_sql}"
        ))?;
        let rows = stmt
            .query_map(params, |r| {
                Ok([
                    r.get::<_, String>(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                ])
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(
                |[
                    id,
                    order_id,
                    account_id,
                    instrument_id,
                    symbol,
                    side,
                    qty,
                    price,
                    at,
                ]| {
                    Ok(PaperFill {
                        id,
                        order_id,
                        account_id,
                        instrument_id,
                        symbol,
                        side: PaperSide::parse(&side)?,
                        quantity: dec(&qty)?,
                        price: dec(&price)?,
                        at: parse_ts(&at)?,
                    })
                },
            )
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;
    use rust_decimal_macros::dec;

    use super::*;
    use crate::error::ErrorKind;

    fn t(min: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 10, 15, min, 0)
            .single()
            .expect("valid time")
    }

    fn db_with_cash(cash: Decimal) -> Db {
        let db = Db::open_in_memory().expect("db");
        create_account(&db, cash, t(0)).expect("create");
        db
    }

    fn new_order(side: PaperSide, qty: Decimal) -> NewPaperOrder {
        NewPaperOrder {
            draft_json: r#"{"symbol":"AAPL"}"#.into(),
            instrument_id: "aapl".into(),
            symbol: "AAPL".into(),
            side,
            quantity: qty,
            order_type: PaperOrderType::Market,
            limit_price: None,
            time_in_force: PaperTimeInForce::Day,
            guided_plan_id: None,
        }
    }

    type FilledParts = (PaperOrder, PaperFill, PaperAccount, Option<PaperPosition>);

    fn filled(outcome: FillOutcome) -> FilledParts {
        match outcome {
            FillOutcome::Filled(f) => {
                let Filled {
                    order,
                    fill,
                    account,
                    position,
                } = *f;
                (order, fill, account, position)
            }
            FillOutcome::Rejected(order) => panic!("rejected: {:?}", order.reject_reason),
        }
    }

    fn buy(db: &Db, qty: Decimal, price: Decimal, at: DateTime<Utc>) -> FillOutcome {
        let o = place_order(db, &new_order(PaperSide::Buy, qty), at).expect("place buy");
        fill_order(db, &o.id, price, at).expect("fill buy")
    }

    fn sell(db: &Db, qty: Decimal, price: Decimal, at: DateTime<Utc>) -> FillOutcome {
        let o = place_order(db, &new_order(PaperSide::Sell, qty), at).expect("place sell");
        fill_order(db, &o.id, price, at).expect("fill sell")
    }

    #[test]
    fn create_account_once() {
        let db = Db::open_in_memory().expect("db");
        assert_eq!(get_account(&db).expect("get"), None);
        let a = create_account(&db, dec!(10000), t(0)).expect("create");
        assert_eq!(
            (a.starting_cash, a.cash, a.reset_count),
            (dec!(10000), dec!(10000), 0)
        );
        assert_eq!(get_account(&db).expect("get"), Some(a));
        let err = create_account(&db, dec!(5000), t(1)).expect_err("second");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, ACCOUNT_EXISTS_MESSAGE);
    }

    #[test]
    fn orders_need_an_account() {
        let db = Db::open_in_memory().expect("db");
        let err =
            place_order(&db, &new_order(PaperSide::Buy, dec!(1)), t(0)).expect_err("no account");
        assert_eq!(err.message, NO_ACCOUNT_MESSAGE);
    }

    #[test]
    fn buy_debits_cash_and_sell_credits_it() {
        let db = db_with_cash(dec!(10000));
        let (order, fill, account, position) = filled(buy(&db, dec!(10), dec!(215.10), t(1)));
        assert_eq!(order.status, PaperOrderStatus::Filled);
        assert_eq!(
            (fill.side, fill.quantity, fill.price),
            (PaperSide::Buy, dec!(10), dec!(215.10))
        );
        assert_eq!(account.cash, dec!(7849.00));
        let position = position.expect("position");
        assert_eq!(
            (position.quantity, position.avg_price),
            (dec!(10), dec!(215.10))
        );

        let (_, _, account, position) = filled(sell(&db, dec!(4), dec!(220.00), t(2)));
        assert_eq!(account.cash, dec!(8729.00));
        let position = position.expect("still held");
        assert_eq!(position.quantity, dec!(6));
        assert_eq!(
            position.avg_price,
            dec!(215.10),
            "a sell doesn't change average cost"
        );

        let (_, _, account, position) = filled(sell(&db, dec!(6), dec!(210.00), t(3)));
        assert_eq!(account.cash, dec!(9989.00));
        assert_eq!(position, None, "sold to zero: the row is gone");
        assert!(list_positions(&db).expect("list").is_empty());
        assert_eq!(list_fills(&db, 0, 50).expect("fills").len(), 3);
    }

    #[test]
    fn fractional_amounts_round_against_the_account() {
        assert_eq!(
            buy_cost(dec!(0.333), dec!(100.01)).expect("cost"),
            dec!(33.31),
            "33.30333 rounds up"
        );
        assert_eq!(
            sell_proceeds(dec!(0.333), dec!(100.01)).expect("proceeds"),
            dec!(33.30),
            "rounds down"
        );
        assert_eq!(buy_cost(dec!(2), dec!(10.005)).expect("cost"), dec!(20.01));
    }

    /// M1: an amount too large for a `Decimal` is an error, never a panic (a panic here
    /// would happen with the `Db` mutex held and poison it for the whole app).
    #[test]
    fn m1_overflowing_amounts_are_errors_not_panics() {
        let err = buy_cost(Decimal::MAX, dec!(2)).expect_err("overflow");
        assert_eq!(err.kind, ErrorKind::Validation);
        assert_eq!(err.message, checked::MSG_TOO_LARGE);
        assert_eq!(
            sell_proceeds(Decimal::MAX, dec!(2))
                .expect_err("overflow")
                .message,
            checked::MSG_TOO_LARGE
        );
    }

    #[test]
    fn m1_quantity_above_the_cap_is_a_validation_error() {
        let db = db_with_cash(dec!(10000));
        let err = place_order(
            &db,
            &new_order(PaperSide::Buy, MAX_QUANTITY + dec!(1)),
            t(1),
        )
        .expect_err("too many");
        assert_eq!(err.kind, ErrorKind::Validation);
        assert_eq!(
            err.details
                .as_ref()
                .and_then(|d| d.get("quantity"))
                .cloned(),
            Some(MSG_QUANTITY_TOO_LARGE.to_string())
        );
        place_order(&db, &new_order(PaperSide::Buy, MAX_QUANTITY), t(1)).expect("at the cap");
    }

    /// M1: a fill whose cost or proceeds overflow rejects the order ("That amount is too
    /// large."), leaves cash and positions alone, and the database stays usable (no
    /// poisoned lock).
    #[test]
    fn m1_overflowing_fill_rejects_and_keeps_the_db_usable() {
        let db = db_with_cash(dec!(10000));
        let o = place_order(&db, &new_order(PaperSide::Buy, MAX_QUANTITY), t(1)).expect("place");
        let FillOutcome::Rejected(order) = fill_order(&db, &o.id, Decimal::MAX, t(1)).expect("ok")
        else {
            panic!("should be rejected");
        };
        assert_eq!(order.reject_reason.as_deref(), Some(checked::MSG_TOO_LARGE));
        // Sell side: proceeds that overflow.
        filled(buy(&db, dec!(2), dec!(1), t(2)));
        let s = place_order(&db, &new_order(PaperSide::Sell, dec!(2)), t(3)).expect("sell");
        let FillOutcome::Rejected(order) = fill_order(&db, &s.id, Decimal::MAX, t(3)).expect("ok")
        else {
            panic!("should be rejected");
        };
        assert_eq!(order.reject_reason.as_deref(), Some(checked::MSG_TOO_LARGE));
        // Nothing moved, and the lock still works.
        let account = get_account(&db).expect("db usable").expect("account");
        assert_eq!(account.cash, dec!(9998.00));
        assert_eq!(list_positions(&db).expect("pos")[0].quantity, dec!(2));
    }

    #[test]
    fn average_cost_is_weighted_by_quantity() {
        let db = db_with_cash(dec!(100000));
        filled(buy(&db, dec!(10), dec!(100), t(1)));
        let (_, _, _, position) = filled(buy(&db, dec!(30), dec!(120), t(2)));
        // (10 × 100 + 30 × 120) ÷ 40 = 115
        assert_eq!(position.expect("pos").avg_price, dec!(115));
        let (_, _, _, position) = filled(buy(&db, dec!(1), dec!(100), t(3)));
        // (40 × 115 + 100) ÷ 41 = 114.6341463414…
        assert_eq!(position.expect("pos").avg_price, dec!(114.63414634));
    }

    #[test]
    fn buy_beyond_cash_is_rejected_and_cash_never_goes_negative() {
        let db = db_with_cash(dec!(1000));
        let o = place_order(&db, &new_order(PaperSide::Buy, dec!(5)), t(1)).expect("place");
        let FillOutcome::Rejected(order) = fill_order(&db, &o.id, dec!(200.01), t(1)).expect("ok")
        else {
            panic!("should be rejected");
        };
        assert_eq!(order.status, PaperOrderStatus::Rejected);
        assert_eq!(
            order.reject_reason.as_deref(),
            Some("Not enough practice cash ($1000.00) for this order ($1000.05).")
        );
        let account = get_account(&db).expect("get").expect("acc");
        assert_eq!(account.cash, dec!(1000));
        assert!(list_positions(&db).expect("pos").is_empty());
        assert!(list_fills(&db, 0, 50).expect("fills").is_empty());

        // Exactly all the cash is fine.
        let (_, _, account, _) = filled(buy(&db, dec!(5), dec!(200), t(2)));
        assert_eq!(account.cash, dec!(0.00));
    }

    #[test]
    fn oversell_rejected_at_placement_and_at_fill() {
        let db = db_with_cash(dec!(10000));
        let err =
            place_order(&db, &new_order(PaperSide::Sell, dec!(1)), t(1)).expect_err("none held");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(
            err.message,
            "You can't sell more than you own. You own 0 of AAPL."
        );

        filled(buy(&db, dec!(3), dec!(100), t(2)));
        let first = place_order(&db, &new_order(PaperSide::Sell, dec!(2)), t(3)).expect("2 of 3");
        let err = place_order(&db, &new_order(PaperSide::Sell, dec!(2)), t(3))
            .expect_err("only 1 left after the open sell");
        assert_eq!(
            err.message,
            "You can't sell more than you own. You own 1 of AAPL."
        );
        filled(fill_order(&db, &first.id, dec!(100), t(4)).expect("first sell fills"));

        // A position that shrank after placement: the ledger re-checks at fill.
        let s = place_order(&db, &new_order(PaperSide::Sell, dec!(1)), t(5)).expect("sell 1");
        db.with_transaction(|tx| {
            tx.execute("UPDATE paper_positions SET quantity = '0.5'", [])?;
            Ok(())
        })
        .expect("shrink");
        let FillOutcome::Rejected(order) = fill_order(&db, &s.id, dec!(100), t(6)).expect("ok")
        else {
            panic!("oversell at fill must be rejected");
        };
        assert_eq!(
            order.reject_reason.as_deref(),
            Some("You can't sell more than you own. You own 0.5 of AAPL.")
        );
        assert_eq!(
            list_positions(&db).expect("pos")[0].quantity,
            dec!(0.5),
            "unchanged"
        );
        assert_eq!(get_account(&db).expect("g").expect("a").cash, dec!(9900.00));
    }

    #[test]
    fn only_open_orders_fill_or_close() {
        let db = db_with_cash(dec!(10000));
        let (order, ..) = filled(buy(&db, dec!(1), dec!(100), t(1)));
        let err = fill_order(&db, &order.id, dec!(100), t(2)).expect_err("already filled");
        assert_eq!(err.message, ORDER_NOT_OPEN_MESSAGE);
        assert!(close_order(&db, &order.id, PaperOrderStatus::Cancelled, None, t(2)).is_err());

        let o = place_order(&db, &new_order(PaperSide::Buy, dec!(1)), t(3)).expect("place");
        let closed =
            close_order(&db, &o.id, PaperOrderStatus::Expired, None, t(4)).expect("expire");
        assert_eq!(closed.status, PaperOrderStatus::Expired);
        assert!(fill_order(&db, &o.id, dec!(100), t(5)).is_err());
        assert_eq!(get_account(&db).expect("g").expect("a").cash, dec!(9900.00));
    }

    #[test]
    fn place_order_validates_quantity_and_limit_price() {
        let db = db_with_cash(dec!(10000));
        let err = place_order(&db, &new_order(PaperSide::Buy, dec!(0)), t(1)).expect_err("qty");
        assert_eq!(err.kind, ErrorKind::Validation);
        assert!(err.details.expect("details").contains_key("quantity"));

        let mut limit = new_order(PaperSide::Buy, dec!(1));
        limit.order_type = PaperOrderType::Limit;
        let err = place_order(&db, &limit, t(1)).expect_err("limit without price");
        assert!(err.details.expect("details").contains_key("limitPrice"));
        limit.limit_price = Some(dec!(150.25));
        let o = place_order(&db, &limit, t(1)).expect("limit ok");
        assert_eq!(o.limit_price, Some(dec!(150.25)));
        assert_eq!(o.status, PaperOrderStatus::Open);
        assert!(o.id.starts_with("pp-"));

        let mut market = new_order(PaperSide::Buy, dec!(1));
        market.limit_price = Some(dec!(1));
        assert!(place_order(&db, &market, t(1)).is_err());
    }

    #[test]
    fn reset_clears_everything_in_one_go() {
        let db = db_with_cash(dec!(10000));
        filled(buy(&db, dec!(10), dec!(100), t(1)));
        place_order(&db, &new_order(PaperSide::Sell, dec!(5)), t(2)).expect("open sell");
        let a = reset_account(&db, dec!(25000), t(3)).expect("reset");
        assert_eq!(
            (a.starting_cash, a.cash, a.reset_count),
            (dec!(25000), dec!(25000), 1)
        );
        assert_eq!(a.updated_at, t(3));
        assert!(list_orders(&db, false, 200).expect("orders").is_empty());
        assert!(list_fills(&db, 0, 50).expect("fills").is_empty());
        assert!(list_positions(&db).expect("pos").is_empty());
        assert_eq!(
            reset_account(&db, dec!(25000), t(4))
                .expect("again")
                .reset_count,
            2
        );
    }

    #[test]
    fn a_failed_reset_changes_nothing() {
        let db = db_with_cash(dec!(10000));
        filled(buy(&db, dec!(10), dec!(100), t(1)));
        // The account update fails after the deletes ran inside the transaction.
        db.execute_batch_for_test(
            "CREATE TRIGGER no_reset BEFORE UPDATE OF reset_count ON paper_accounts
             BEGIN SELECT RAISE(ABORT, 'nope'); END;",
        )
        .expect("trigger");
        assert!(reset_account(&db, dec!(10000), t(2)).is_err());
        assert_eq!(
            list_fills(&db, 0, 50).expect("fills").len(),
            1,
            "rolled back"
        );
        assert_eq!(list_positions(&db).expect("pos").len(), 1);
        assert_eq!(get_account(&db).expect("g").expect("a").cash, dec!(9000.00));
    }

    #[test]
    fn list_orders_newest_first_with_filter() {
        let db = db_with_cash(dec!(10000));
        filled(buy(&db, dec!(1), dec!(100), t(1)));
        let open = place_order(&db, &new_order(PaperSide::Buy, dec!(1)), t(2)).expect("open");
        let all = list_orders(&db, false, 200).expect("all");
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].id, open.id);
        assert_eq!(
            list_orders(&db, true, 200).expect("open"),
            vec![open.clone()]
        );
        assert_eq!(get_order(&db, &open.id).expect("get"), Some(open));
    }
}
