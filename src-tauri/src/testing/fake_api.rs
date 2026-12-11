//! `FakeApi`: an in-memory ClearStreet for the order flow tests (docs/TESTING.md §2).
//!
//! Serves positions, open orders, balances and instruments; answers previews; submits per
//! a scripted [`SubmitBehaviour`]; remembers what "ClearStreet" holds so reconciliation
//! can find it; records every call (including whether a `TradingGuard` came with it).

// Shared test fake: not every test module uses every builder.
#![allow(dead_code)]

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use reqwest::Method;
use serde_json::{Value, json};

use crate::clearstreet::api::{ClearStreetApi, is_order_mutation};
use crate::clearstreet::envelope::{Envelope, ResponseMetadata};
use crate::error::AppError;
use crate::safety::TradingGuard;

pub const ACCOUNT: i64 = 19816;
pub const AAPL_ID: &str = "0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b";
pub const XLE_ID: &str = "1f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5c";

#[derive(Debug, Clone)]
pub struct RecordedCall {
    pub method: Method,
    pub path: String,
    pub query: Vec<(String, String)>,
    pub body: Option<Value>,
    pub guarded: bool,
    pub timeout: Option<Duration>,
}

/// How `POST …/orders/preview` answers.
#[derive(Debug, Clone)]
pub enum PreviewBehaviour {
    /// One `{ id, preview }` per order; amount = quantity × (limit price or 100).
    Echo,
    /// Like `Echo`, but orders for these symbols get an `error` entry.
    ErrorFor(Vec<String>),
    /// The call fails.
    Fail(AppError),
}

/// How `POST …/orders` answers.
#[derive(Debug, Clone)]
pub enum SubmitBehaviour {
    /// Every order accepted with status `NEW` (and stored).
    Ok,
    /// 200; order `i` gets `statuses[i]` (stored).
    Statuses(Vec<&'static str>),
    /// 200 but order `i` is missing from `data` (all stored).
    Omit(usize),
    /// Transport timeout. `stored`: ClearStreet kept the orders anyway.
    Timeout { stored: bool },
    /// A full HTTP answer the client passes through (`Ok(envelope)`), e.g. 400 / 422.
    Reply(u16, Value),
    /// The client returns this error (401, 403, 429, 5xx…).
    Err(AppError),
    /// ClearStreet stores the orders but the answer never comes (the app is killed while
    /// waiting: tests drop the future).
    Hang,
}

/// How `POST …/positions/instructions` answers.
#[derive(Debug, Clone)]
pub enum InstructionBehaviour {
    /// 200; every row `SENT` with a broker id (and stored, so the list shows it).
    Accept,
    /// Every row `REJECTED` with this reason code and description (not stored: the spec
    /// says rejected rows only appear in the POST response). `status`: 400, 409, 207…
    Reject {
        status: u16,
        reason: &'static str,
        description: &'static str,
    },
    /// Transport timeout. `stored`: ClearStreet accepted it anyway (the list shows it).
    Timeout { stored: bool },
    /// A full HTTP answer the client passes through (`Ok(envelope)`). A 5xx is only
    /// passed through by `send_instruction_json` when it has a `data` array (like the
    /// real client); otherwise it is `Err` (server).
    Reply(u16, Value),
    /// A 5xx whose body isn't JSON: `Err` (server) on every path.
    ServerUnparseable(u16),
    /// The client returns this error (401, 403, 429, 5xx…).
    Err(AppError),
}

/// How `PATCH …/orders/{id}`, `DELETE …/orders/{id}` and `DELETE …/orders` answer.
#[derive(Debug, Clone)]
pub enum MutationBehaviour {
    /// HTTP 200; the answer carries the order(s) with this status (real API: `PENDING_CANCEL`,
    /// `PENDING_REPLACE`; the Prism mock: `CANCELED`, `NEW`). Afterwards the fake holds
    /// cancelled orders as `CANCELED` (no longer open) and replaced ones with the new fields.
    Ok(&'static str),
    /// A full HTTP answer the client passes through (`Ok(envelope)`), e.g. 400 / 404.
    Reply(u16, Value),
    /// Transport timeout. `applied`: ClearStreet acted on it anyway.
    Timeout { applied: bool },
    /// The client returns this error (401, 403, 429, 5xx…).
    Err(AppError),
}

struct State {
    positions: Vec<Value>,
    open_orders: Vec<Value>,
    instruments: Vec<Value>,
    balances: Value,
    preview: PreviewBehaviour,
    submits: VecDeque<SubmitBehaviour>,
    mutations: VecDeque<MutationBehaviour>,
    broker_orders: Vec<Value>,
    instruction_submits: VecDeque<InstructionBehaviour>,
    broker_instructions: Vec<Value>,
    instruction_list_error: Option<AppError>,
    snapshots: Vec<Value>,
    snapshot_error: Option<AppError>,
    hide_lookups: usize,
    lookup_errors: VecDeque<AppError>,
    lookups: usize,
    fail_from: Option<(usize, AppError)>,
    calls: Vec<RecordedCall>,
    /// `(instrument id or symbol, LocateRate)` served by `GET /v1/locates/rates/{id}`;
    /// anything else answers 404 (no cached rate).
    borrow_rates: Vec<(String, Value)>,
    /// When set, snapshot and borrow-rate GETs fail with this error.
    market_facts_error: Option<AppError>,
    /// Served by `GET /v1/calendars/economic-events` (P8-01), unfiltered.
    economic_events: Vec<Value>,
    /// When set, `GET /v1/calendars/economic-events` fails with this error.
    economic_events_error: Option<AppError>,
    /// The earnings dates `GET /v1/instruments/{id}/events` answers with, for every
    /// instrument; `None` → 404.
    instrument_events: Option<Vec<String>>,
    /// Dates `GET /v1/calendars/market-hours?date=…` calls a holiday.
    holidays: Vec<String>,
    /// By instrument id; see `with_sector`.
    sectors: HashMap<String, Result<Value, AppError>>,
    /// When set, `GET /v1/instruments/{id}` fails with this error.
    instrument_error: Option<AppError>,
    /// Instrument GETs answered normally before `instrument_error` applies.
    instrument_ok_first: usize,
    /// Instrument GETs seen so far.
    instrument_gets: usize,
    /// Served by `GET /v1/calendars/market-hours` (N3-02); `None` → [`market_hours_open`].
    market_hours: Option<Value>,
    /// When set, `GET /v1/calendars/market-hours` fails with this error.
    market_hours_error: Option<AppError>,
    /// Served by `GET …/executions` (one page).
    executions: Vec<Value>,
    /// When set, `GET …/executions` fails with this error.
    executions_error: Option<AppError>,
    /// When set, every `GET …/executions` page says there is another one.
    executions_endless: bool,
}

/// A `MarketHoursDetail` for US equities on 2026-12-10: `is_open` with `session`
/// (`"regular"`, `"pre_market"`, …, or `None`), `day_type` (`"TRADING_DAY"`,
/// `"EARLY_CLOSE"`, `"HOLIDAY"`), and today's / the next regular session (RFC 3339
/// open/close pairs) when given.
pub fn market_hours(
    is_open: bool,
    session: Option<&str>,
    day_type: &str,
    today_regular: Option<(&str, &str)>,
    next_regular: Option<(&str, &str)>,
) -> Value {
    let sched = |r: Option<(&str, &str)>| match r {
        Some((open, close)) => json!({ "regular": { "open": open, "close": close } }),
        None => json!({}),
    };
    json!({
        "market": "us_equities", "market_name": "US Equities", "date": "2026-12-10",
        "timezone": "America/New_York", "current_time": "2026-12-10T15:00:00Z",
        "status": { "is_open": is_open, "day_type": day_type, "current_session": session },
        "today_sessions": sched(today_regular), "next_sessions": sched(next_regular)
    })
}

/// The default market hours: open, regular session, no schedules (so any `now` is
/// inside it).
pub fn market_hours_open() -> Value {
    market_hours(true, Some("regular"), "TRADING_DAY", None, None)
}

/// One execution (fill) as ClearStreet returns it.
pub fn execution(symbol: &str, id: &str, side: &str, qty: &str, at: &str) -> Value {
    json!({
        "id": format!("x-{at}"), "order_id": format!("o-{at}"), "instrument_id": id, "symbol": symbol, "side": side, "quantity": qty,
        "price": "100", "transaction_time": at
    })
}

/// Runs right before a guarded request would leave the "client" (before its precheck).
pub type BeforeGuardedSend = Box<dyn Fn() + Send + Sync>;

pub struct FakeApi {
    state: Mutex<State>,
    before_guarded_send: Option<BeforeGuardedSend>,
    during_preview: Option<BeforeGuardedSend>,
}

fn env(data: Value, status: u16) -> Envelope<Value> {
    Envelope {
        data: Some(data),
        error: None,
        metadata: ResponseMetadata {
            request_id: "rid-fake".into(),
            ..Default::default()
        },
        http_status: status,
    }
}

pub fn fixture(file: &str, example: &str) -> Value {
    let path = format!("{}/tests/fixtures/{file}.json", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).expect("fixture file");
    let all: Value = serde_json::from_str(&text).expect("fixture json");
    all[example]["data"].clone()
}

/// A tradable, fractionable, easy-to-borrow common stock.
pub fn instrument(symbol: &str, id: &str) -> Value {
    let mut v = fixture("instrument", "EasyToBorrowInstrument");
    v["symbol"] = json!(symbol);
    v["id"] = json!(id);
    v["is_fractionable"] = json!(true);
    v["shortable_attribute"] = json!("EASY_TO_BORROW");
    v
}

pub fn position(symbol: &str, id: &str, qty: &str, long: bool) -> Value {
    json!({
        "account_id": ACCOUNT, "instrument_id": id, "instrument_type": "COMMON_STOCK",
        "symbol": symbol, "position_type": if long { "LONG" } else { "SHORT" },
        "quantity": qty, "available_quantity": qty, "market_value": "0"
    })
}

/// A position in an option contract (exact, padded OSI `symbol`).
pub fn option_position(symbol: &str, id: &str, qty: &str, long: bool) -> Value {
    json!({
        "account_id": ACCOUNT, "instrument_id": id, "instrument_type": "OPTION",
        "symbol": symbol, "position_type": if long { "LONG" } else { "SHORT" },
        "quantity": qty, "available_quantity": qty, "market_value": "0",
        "underlying_instrument_id": AAPL_ID, "underlying_instrument_type": "COMMON_STOCK"
    })
}

/// A position instruction as ClearStreet returns it.
pub fn instruction_row(req: &Value, status: &str) -> Value {
    let cid = req["client_instruction_id"].as_str().unwrap_or("no-id");
    json!({
        "id": format!("broker-{cid}"), "account_id": ACCOUNT, "client_instruction_id": cid,
        "instruction_type": req["instruction_type"], "instrument_id": req["instrument_id"],
        "symbol": "AAPL  270115C00200000", "quantity": req["quantity"], "status": status,
        "accepted_quantity": null, "rejection": null, "rejection_reason": null,
        "created_at": "2026-12-09T14:30:00Z", "updated_at": "2026-12-09T14:30:00Z"
    })
}

/// An order as ClearStreet returns it.
pub fn order(client_id: &str, symbol: &str, side: &str, qty: &str, status: &str) -> Value {
    json!({
        "id": format!("broker-{client_id}"), "client_order_id": client_id, "account_id": ACCOUNT,
        "symbol": symbol, "side": side, "status": status, "order_type": "LIMIT",
        "time_in_force": "DAY", "quantity": qty, "filled_quantity": "0", "leaves_quantity": qty,
        "details": [], "venue": "XNAS",
        "created_at": "2026-12-07T15:00:00Z", "updated_at": "2026-12-07T15:00:00Z"
    })
}

fn order_from_request(req: &Value, status: &str) -> Value {
    order(
        req["id"].as_str().unwrap_or("no-id"),
        req["symbol"].as_str().unwrap_or("?"),
        req["side"].as_str().unwrap_or("BUY"),
        req["quantity"].as_str().unwrap_or("0"),
        status,
    )
}

fn decode(seg: &str) -> String {
    let bytes = seg.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(b) = u8::from_str_radix(&seg[i + 1..i + 3], 16)
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).expect("utf8")
}

impl Default for FakeApi {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeApi {
    /// AAPL and XLE instruments, no positions, no open orders, margin balances.
    pub fn new() -> Self {
        Self {
            state: Mutex::new(State {
                positions: vec![],
                open_orders: vec![],
                instruments: vec![instrument("AAPL", AAPL_ID), instrument("XLE", XLE_ID)],
                balances: fixture("balances", "MarginAccountBalances"),
                preview: PreviewBehaviour::Echo,
                submits: VecDeque::new(),
                mutations: VecDeque::new(),
                broker_orders: vec![],
                instruction_submits: VecDeque::new(),
                broker_instructions: vec![],
                instruction_list_error: None,
                snapshots: vec![],
                snapshot_error: None,
                hide_lookups: 0,
                lookup_errors: VecDeque::new(),
                lookups: 0,
                fail_from: None,
                calls: vec![],
                borrow_rates: vec![],
                market_facts_error: None,
                economic_events: vec![],
                economic_events_error: None,
                instrument_events: None,
                holidays: vec![],
                sectors: HashMap::new(),
                instrument_error: None,
                instrument_ok_first: 0,
                instrument_gets: 0,
                market_hours: None,
                market_hours_error: None,
                executions: vec![],
                executions_error: None,
                executions_endless: false,
            }),
            before_guarded_send: None,
            during_preview: None,
        }
    }

    /// Runs `f` when a guarded request reaches the fake, before the guard's precheck (like
    /// something changing while the real client waits for the rate limiter).
    pub fn before_guarded_send(mut self, f: BeforeGuardedSend) -> Self {
        self.before_guarded_send = Some(f);
        self
    }

    /// Runs `f` while `POST …/orders/preview` is in flight (e.g. a session change).
    pub fn during_preview(mut self, f: BeforeGuardedSend) -> Self {
        self.during_preview = Some(f);
        self
    }

    fn st(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().expect("fake lock")
    }

    pub fn with_positions(self, positions: Vec<Value>) -> Self {
        self.st().positions = positions;
        self
    }
    pub fn with_open_orders(self, orders: Vec<Value>) -> Self {
        self.st().open_orders = orders;
        self
    }
    pub fn with_preview(self, b: PreviewBehaviour) -> Self {
        self.st().preview = b;
        self
    }
    pub fn on_submit(self, b: SubmitBehaviour) -> Self {
        self.st().submits.push_back(b);
        self
    }
    pub fn on_instruction(self, b: InstructionBehaviour) -> Self {
        self.st().instruction_submits.push_back(b);
        self
    }
    /// Instructions ClearStreet already holds (returned by the GET list).
    pub fn with_broker_instructions(self, rows: Vec<Value>) -> Self {
        self.st().broker_instructions = rows;
        self
    }
    /// The GET instruction list fails with `e` (every time).
    pub fn instruction_list_error(self, e: AppError) -> Self {
        self.st().instruction_list_error = Some(e);
        self
    }
    /// The `POST …/positions/instructions` calls.
    pub fn instruction_submits(&self) -> Vec<RecordedCall> {
        self.calls_to(Method::POST, "/positions/instructions")
    }
    /// Snapshots served by `GET /v1/market-data/snapshot` (filtered by `instrument_ids`).
    /// Overrides one field of the balances (e.g. `"equity"`).
    pub fn with_balance_field(self, field: &str, value: Value) -> Self {
        self.st().balances[field] = value;
        self
    }

    /// `GET /v1/calendars/market-hours` answers `detail` (see [`market_hours`]).
    pub fn with_market_hours(self, detail: Value) -> Self {
        self.st().market_hours = Some(detail);
        self
    }

    /// `GET /v1/calendars/market-hours` fails with `e`.
    pub fn market_hours_error(self, e: AppError) -> Self {
        self.st().market_hours_error = Some(e);
        self
    }

    /// `GET …/executions` answers these (see [`execution`]).
    pub fn with_executions(self, executions: Vec<Value>) -> Self {
        self.st().executions = executions;
        self
    }

    /// `GET …/executions` fails with `e`.
    pub fn executions_error(self, e: AppError) -> Self {
        self.st().executions_error = Some(e);
        self
    }

    /// Every `GET …/executions` page names a next page (a list that never ends).
    pub fn executions_endless(self) -> Self {
        self.st().executions_endless = true;
        self
    }

    /// The GETs whose path ends with `path_suffix`.
    pub fn gets_to(&self, path_suffix: &str) -> usize {
        self.calls_to(Method::GET, path_suffix).len()
    }

    pub fn with_snapshots(self, snapshots: Vec<Value>) -> Self {
        self.st().snapshots = snapshots;
        self
    }
    /// Replaces the snapshots served from now on (prices moving between polls).
    pub fn set_snapshots(&self, snapshots: Vec<Value>) {
        self.st().snapshots = snapshots;
    }
    /// Every snapshot request fails with `e`.
    pub fn snapshot_error(self, e: AppError) -> Self {
        self.st().snapshot_error = Some(e);
        self
    }
    pub fn on_mutation(self, b: MutationBehaviour) -> Self {
        self.st().mutations.push_back(b);
        self
    }
    /// The `PATCH`/`DELETE` calls on orders.
    pub fn mutations(&self) -> Vec<RecordedCall> {
        self.calls()
            .into_iter()
            .filter(|c| c.method == Method::PATCH || c.method == Method::DELETE)
            .collect()
    }
    pub fn open_orders(&self) -> Vec<Value> {
        self.st().open_orders.clone()
    }
    /// The first `n` `order_ids` lookups find nothing.
    pub fn hide_lookups(self, n: usize) -> Self {
        self.st().hide_lookups = n;
        self
    }
    pub fn lookup_error(self, e: AppError) -> Self {
        self.st().lookup_errors.push_back(e);
        self
    }
    /// Lookup number `n` (1-based) and every later one fail with `e`.
    pub fn fail_lookups_from(self, n: usize, e: AppError) -> Self {
        self.st().fail_from = Some((n, e));
        self
    }
    pub fn with_broker_orders(self, orders: Vec<Value>) -> Self {
        self.st().broker_orders = orders;
        self
    }
    pub fn set_positions(&self, positions: Vec<Value>) {
        self.st().positions = positions;
    }
    /// Adds (or replaces, by id) an instrument.
    pub fn with_instrument(self, inst: Value) -> Self {
        {
            let mut st = self.st();
            st.instruments.retain(|i| i["id"] != inst["id"]);
            st.instruments.push(inst);
        }
        self
    }
    /// Balances from `tests/fixtures/balances.json` (e.g. `"CashAccountBalances"`).
    pub fn with_balances(self, example: &str) -> Self {
        self.st().balances = fixture("balances", example);
        self
    }
    /// A snapshot for `instrument_id` with this `short_sale_restricted` (Rule 201).
    pub fn with_snapshot(self, instrument_id: &str, short_sale_restricted: Option<bool>) -> Self {
        let mut v = fixture("snapshot", "Snapshots")[0].clone();
        v["instrument_id"] = json!(instrument_id);
        v["short_sale_restricted"] = json!(short_sale_restricted);
        self.st().snapshots.push(v);
        self
    }
    /// A cached borrow rate (`rate` is the spec's fraction, e.g. "0.0030" = 0.30 %).
    pub fn with_borrow_rate(self, instrument_id: &str, rate: &str) -> Self {
        self.st().borrow_rates.push((
            instrument_id.to_string(),
            json!({ "instrument_id": instrument_id, "rate": rate, "as_of": "2026-12-09T14:00:00Z" }),
        ));
        self
    }
    /// Snapshot and borrow-rate GETs fail with `e`.
    pub fn fail_market_facts(self, e: AppError) -> Self {
        self.st().market_facts_error = Some(e);
        self
    }
    /// Events `GET /v1/calendars/economic-events` returns (as given; filters ignored).
    pub fn with_economic_events(self, events: Vec<Value>) -> Self {
        self.st().economic_events = events;
        self
    }
    /// `GET /v1/instruments/{id}/events` answers `{instrument_id, earnings: []}`.
    pub fn with_instrument_events(self) -> Self {
        self.with_earnings(&[])
    }
    /// …or with earnings on these dates.
    pub fn with_earnings(self, dates: &[String]) -> Self {
        self.st().instrument_events = Some(dates.to_vec());
        self
    }
    /// The calendar says the market is closed on these dates.
    pub fn with_holidays(self, dates: &[String]) -> Self {
        self.st().holidays = dates.to_vec();
        self
    }
    /// `GET /v1/instruments/{id}/fundamentals` answers with this sector, or fails. An
    /// instrument not named gets a 404.
    pub fn with_sector(self, id: &str, sector: Result<Value, AppError>) -> Self {
        self.st().sectors.insert(id.to_owned(), sector);
        self
    }
    /// `GET /v1/calendars/economic-events` fails with `e`.
    pub fn economic_events_error(self, e: AppError) -> Self {
        self.st().economic_events_error = Some(e);
        self
    }
    /// `GET /v1/instruments/{id}` fails with `e`.
    pub fn instrument_error(self, e: AppError) -> Self {
        self.st().instrument_error = Some(e);
        self
    }
    /// The first `n` instrument GETs answer normally, the rest fail with `e`.
    pub fn instrument_error_after(self, n: usize, e: AppError) -> Self {
        {
            let mut st = self.st();
            st.instrument_error = Some(e);
            st.instrument_ok_first = n;
        }
        self
    }
    pub fn set_open_orders(&self, orders: Vec<Value>) {
        self.st().open_orders = orders;
    }

    pub fn calls(&self) -> Vec<RecordedCall> {
        self.st().calls.clone()
    }

    pub fn calls_to(&self, method: Method, path_suffix: &str) -> Vec<RecordedCall> {
        self.calls()
            .into_iter()
            .filter(|c| c.method == method && c.path.ends_with(path_suffix))
            .collect()
    }

    /// The `POST …/orders` calls (submits, not previews).
    pub fn submits(&self) -> Vec<RecordedCall> {
        self.calls()
            .into_iter()
            .filter(|c| c.method == Method::POST && c.path.ends_with("/orders"))
            .collect()
    }

    fn preview(&self, body: &Value) -> Result<Envelope<Value>, AppError> {
        let behaviour = self.st().preview.clone();
        let failing = match behaviour {
            PreviewBehaviour::Fail(e) => return Err(e),
            PreviewBehaviour::Echo => vec![],
            PreviewBehaviour::ErrorFor(symbols) => symbols,
        };
        let orders = body.as_array().cloned().unwrap_or_default();
        let data: Vec<Value> = orders
            .iter()
            .map(|o| {
                let symbol = o["symbol"].as_str().unwrap_or_default();
                if failing.iter().any(|s| s == symbol) {
                    return json!({ "id": o["id"], "error": { "code": 400, "message": format!("Security not found: {symbol}") } });
                }
                let qty: rust_decimal::Decimal =
                    o["quantity"].as_str().unwrap_or("0").parse().unwrap_or_default();
                let px: rust_decimal::Decimal = o["limit_price"]
                    .as_str()
                    .unwrap_or("100.00")
                    .parse()
                    .unwrap_or_default();
                let amt = qty * px;
                let change = if o["side"] == "BUY" { -amt } else { amt };
                let delta = |b: rust_decimal::Decimal, c: rust_decimal::Decimal| {
                    json!({ "before": b.to_string(), "after": (b + c).to_string(), "change": c.to_string() })
                };
                let zero = rust_decimal::Decimal::ZERO;
                let bp = rust_decimal::Decimal::new(18_000_000, 2);
                json!({ "id": o["id"], "preview": {
                    "account_id": ACCOUNT, "currency": "USD",
                    "amount": { "gross_amount": amt.to_string(), "net_amount": amt.to_string() },
                    "buying_power": delta(bp, change),
                    "equity": delta(rust_decimal::Decimal::new(12_500_000, 2), zero),
                    "errors": [],
                    "margin_details": {
                        "initial_margin_excess": delta(zero, zero), "initial_margin_requirement": delta(zero, zero),
                        "maintenance_margin_excess": delta(zero, zero), "maintenance_margin_requirement": delta(zero, zero),
                        "overnight_margin_excess": delta(zero, zero), "overnight_margin_requirement": delta(zero, zero)
                    },
                    "positions": []
                }})
            })
            .collect();
        Ok(env(Value::Array(data), 200))
    }

    /// `None`: never answer ([`SubmitBehaviour::Hang`]).
    fn submit(&self, body: &Value) -> Option<Result<Envelope<Value>, AppError>> {
        let mut st = self.st();
        let behaviour = st.submits.pop_front().unwrap_or(SubmitBehaviour::Ok);
        let reqs = body.as_array().cloned().unwrap_or_default();
        let store = |st: &mut State, statuses: &[&str]| -> Vec<Value> {
            let orders: Vec<Value> = reqs
                .iter()
                .enumerate()
                .map(|(i, r)| order_from_request(r, statuses.get(i).copied().unwrap_or("NEW")))
                .collect();
            st.broker_orders.extend(orders.iter().cloned());
            orders
        };
        Some(match behaviour {
            SubmitBehaviour::Ok => Ok(env(Value::Array(store(&mut st, &[])), 200)),
            SubmitBehaviour::Statuses(s) => Ok(env(Value::Array(store(&mut st, &s)), 200)),
            SubmitBehaviour::Omit(i) => {
                let mut orders = store(&mut st, &[]);
                orders.remove(i);
                Ok(env(Value::Array(orders), 200))
            }
            SubmitBehaviour::Timeout { stored } => {
                if stored {
                    store(&mut st, &[]);
                }
                Err(AppError::network("ClearStreet didn't respond in time."))
            }
            SubmitBehaviour::Reply(status, body) => {
                let mut e: Envelope<Value> = serde_json::from_value(body).expect("envelope");
                e.http_status = status;
                Ok(e)
            }
            SubmitBehaviour::Err(e) => Err(e),
            SubmitBehaviour::Hang => {
                store(&mut st, &[]);
                return None;
            }
        })
    }

    /// `keep_5xx`: called through `send_instruction_json`, which passes a 5xx with a
    /// `data` array through as `Ok`; through `send_json` every 5xx is `Err` (server).
    fn submit_instructions(
        &self,
        body: &Value,
        keep_5xx: bool,
    ) -> Result<Envelope<Value>, AppError> {
        match self.instruction_answer(body)? {
            env if env.http_status >= 500 => {
                if keep_5xx && env.data.as_ref().is_some_and(Value::is_array) {
                    Ok(env)
                } else {
                    Err(AppError::server().with_http_status(env.http_status))
                }
            }
            env => Ok(env),
        }
    }

    fn instruction_answer(&self, body: &Value) -> Result<Envelope<Value>, AppError> {
        let mut st = self.st();
        let behaviour = st
            .instruction_submits
            .pop_front()
            .unwrap_or(InstructionBehaviour::Accept);
        let reqs = body.as_array().cloned().unwrap_or_default();
        match behaviour {
            InstructionBehaviour::Accept => {
                let rows: Vec<Value> = reqs.iter().map(|r| instruction_row(r, "SENT")).collect();
                st.broker_instructions.extend(rows.iter().cloned());
                Ok(env(Value::Array(rows), 200))
            }
            InstructionBehaviour::Reject {
                status,
                reason,
                description,
            } => {
                let rows: Vec<Value> = reqs
                    .iter()
                    .map(|r| {
                        let mut row = instruction_row(r, "REJECTED");
                        row["rejection_reason"] = json!(description);
                        row["rejection"] = json!({ "reason": reason, "description": description,
                            "domain": "com.clearstreet.oems.exercise", "metadata": {} });
                        row
                    })
                    .collect();
                Ok(Envelope {
                    data: Some(Value::Array(rows)),
                    error: Some(crate::clearstreet::envelope::ApiError {
                        code: i32::from(status),
                        message: description.into(),
                        details: None,
                    }),
                    metadata: ResponseMetadata {
                        request_id: "rid-fake".into(),
                        ..Default::default()
                    },
                    http_status: status,
                })
            }
            InstructionBehaviour::Timeout { stored } => {
                if stored {
                    let rows: Vec<Value> =
                        reqs.iter().map(|r| instruction_row(r, "SENT")).collect();
                    st.broker_instructions.extend(rows);
                }
                Err(AppError::network("ClearStreet didn't respond in time."))
            }
            InstructionBehaviour::Reply(status, reply) => {
                let mut e: Envelope<Value> = serde_json::from_value(reply).expect("envelope");
                e.http_status = status;
                Ok(e)
            }
            InstructionBehaviour::ServerUnparseable(status) => {
                Err(AppError::server().with_http_status(status))
            }
            InstructionBehaviour::Err(e) => Err(e),
        }
    }

    fn list_instructions(&self, query: &[(&str, String)]) -> Result<Envelope<Value>, AppError> {
        let st = self.st();
        if let Some(e) = &st.instruction_list_error {
            return Err(e.clone());
        }
        let wanted = query
            .iter()
            .find(|(k, _)| *k == "instrument_id")
            .map(|(_, v)| v.clone());
        let rows: Vec<Value> = st
            .broker_instructions
            .iter()
            .filter(|r| match &wanted {
                Some(id) => r["instrument_id"].as_str() == Some(id.as_str()),
                None => true,
            })
            .cloned()
            .collect();
        Ok(env(Value::Array(rows), 200))
    }

    fn apply_mutation(st: &mut State, method: &Method, target: Option<&str>, body: &Value) {
        let matches = |o: &Value| match target {
            Some(id) => o["id"].as_str() == Some(id) || o["client_order_id"].as_str() == Some(id),
            None => true,
        };
        if *method == Method::DELETE {
            for o in st.broker_orders.iter_mut().filter(|o| matches(o)) {
                o["status"] = json!("CANCELED");
            }
            let cancelled: Vec<Value> = st
                .open_orders
                .iter()
                .filter(|o| matches(o))
                .cloned()
                .map(|mut o| {
                    o["status"] = json!("CANCELED");
                    o
                })
                .collect();
            st.open_orders.retain(|o| !matches(o));
            st.broker_orders.extend(cancelled);
        } else {
            for o in st
                .open_orders
                .iter_mut()
                .chain(st.broker_orders.iter_mut())
                .filter(|o| matches(o))
            {
                if let Some(fields) = body.as_object() {
                    for (k, v) in fields {
                        o[k.as_str()] = v.clone();
                    }
                }
            }
        }
    }

    fn mutate(
        &self,
        method: &Method,
        path: &str,
        body: &Value,
    ) -> Result<Envelope<Value>, AppError> {
        let mut st = self.st();
        let behaviour = st
            .mutations
            .pop_front()
            .unwrap_or(MutationBehaviour::Ok("PENDING_CANCEL"));
        let segs: Vec<&str> = path.trim_matches('/').split('/').collect();
        let target = match segs.as_slice() {
            ["v1", "accounts", _, "orders", id] => Some(decode(id)),
            ["v1", "accounts", _, "orders"] => None,
            _ => panic!("FakeApi: unexpected {method} {path}"),
        };
        match behaviour {
            MutationBehaviour::Ok(status) => {
                let matches = |o: &Value| match &target {
                    Some(id) => {
                        o["id"].as_str() == Some(id.as_str())
                            || o["client_order_id"].as_str() == Some(id.as_str())
                    }
                    None => true,
                };
                let mut hits: Vec<Value> = st
                    .open_orders
                    .iter()
                    .filter(|o| matches(o))
                    .cloned()
                    .collect();
                if hits.is_empty() && target.is_some() {
                    hits = st
                        .broker_orders
                        .iter()
                        .filter(|o| matches(o))
                        .cloned()
                        .collect();
                }
                if hits.is_empty() {
                    let message = if target.is_some() {
                        "Order not found for account"
                    } else {
                        "No orders match the specified filters"
                    };
                    return Ok(Envelope {
                        data: None,
                        error: Some(crate::clearstreet::envelope::ApiError {
                            code: 404,
                            message: message.into(),
                            details: None,
                        }),
                        metadata: ResponseMetadata {
                            request_id: "rid-fake".into(),
                            ..Default::default()
                        },
                        http_status: 404,
                    });
                }
                Self::apply_mutation(&mut st, method, target.as_deref(), body);
                let answered: Vec<Value> = hits
                    .into_iter()
                    .map(|mut o| {
                        if let (true, Some(fields)) = (*method == Method::PATCH, body.as_object()) {
                            for (k, v) in fields {
                                o[k.as_str()] = v.clone();
                            }
                        }
                        o["status"] = json!(status);
                        o
                    })
                    .collect();
                let data = match target {
                    Some(_) => answered.into_iter().next().unwrap_or(Value::Null),
                    None => Value::Array(answered),
                };
                Ok(env(data, 200))
            }
            MutationBehaviour::Reply(status, reply) => {
                let mut e: Envelope<Value> = serde_json::from_value(reply).expect("envelope");
                e.http_status = status;
                Ok(e)
            }
            MutationBehaviour::Timeout { applied } => {
                if applied {
                    Self::apply_mutation(&mut st, method, target.as_deref(), body);
                }
                Err(AppError::network("ClearStreet didn't respond in time."))
            }
            MutationBehaviour::Err(e) => Err(e),
        }
    }

    fn lookup(&self, ids: &str) -> Result<Envelope<Value>, AppError> {
        let mut st = self.st();
        st.lookups += 1;
        if let Some((n, e)) = &st.fail_from
            && st.lookups >= *n
        {
            return Err(e.clone());
        }
        if let Some(e) = st.lookup_errors.pop_front() {
            return Err(e);
        }
        if st.hide_lookups > 0 {
            st.hide_lookups -= 1;
            return Ok(env(json!([]), 200));
        }
        let wanted: Vec<&str> = ids.split(',').collect();
        let found: Vec<Value> = st
            .broker_orders
            .iter()
            .filter(|o| {
                wanted.iter().any(|w| {
                    o["client_order_id"].as_str() == Some(w) || o["id"].as_str() == Some(w)
                })
            })
            .cloned()
            .collect();
        Ok(env(Value::Array(found), 200))
    }
}

#[async_trait]
impl ClearStreetApi for FakeApi {
    async fn get_json(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<Envelope<Value>, AppError> {
        self.st().calls.push(RecordedCall {
            method: Method::GET,
            path: path.to_string(),
            query: query
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
            body: None,
            guarded: false,
            timeout: None,
        });
        let segs: Vec<&str> = path.trim_matches('/').split('/').collect();
        match segs.as_slice() {
            ["v1", "accounts", _, "positions", "instructions"] => self.list_instructions(query),
            ["v1", "market-data", "snapshot"] => {
                let st = self.st();
                if let Some(e) = st
                    .snapshot_error
                    .as_ref()
                    .or(st.market_facts_error.as_ref())
                {
                    return Err(e.clone());
                }
                let ids: Vec<String> = query
                    .iter()
                    .find(|(k, _)| *k == "instrument_ids")
                    .map(|(_, v)| v.split(',').map(str::to_owned).collect())
                    .unwrap_or_default();
                let found: Vec<Value> = st
                    .snapshots
                    .iter()
                    .filter(|s| {
                        s["instrument_id"]
                            .as_str()
                            .is_some_and(|id| ids.iter().any(|w| w == id))
                    })
                    .cloned()
                    .collect();
                Ok(env(Value::Array(found), 200))
            }
            ["v1", "accounts", _, "positions"] => {
                Ok(env(Value::Array(self.st().positions.clone()), 200))
            }
            ["v1", "accounts", _, "balances"] => Ok(env(self.st().balances.clone(), 200)),
            ["v1", "accounts", _, "executions"] => {
                let st = self.st();
                match &st.executions_error {
                    Some(e) => Err(e.clone()),
                    None => {
                        let mut page = env(Value::Array(st.executions.clone()), 200);
                        if st.executions_endless {
                            page.metadata.next_page_token = Some("more".into());
                        }
                        Ok(page)
                    }
                }
            }
            ["v1", "calendars", "market-hours"] => {
                let st = self.st();
                let asked = query.iter().find(|(k, _)| *k == "date").map(|(_, v)| v);
                match &st.market_hours_error {
                    Some(e) => Err(e.clone()),
                    None if asked.is_some_and(|d| st.holidays.contains(d)) => {
                        Ok(env(market_hours(false, None, "HOLIDAY", None, None), 200))
                    }
                    None => Ok(env(
                        st.market_hours.clone().unwrap_or_else(market_hours_open),
                        200,
                    )),
                }
            }
            ["v1", "accounts", _, "orders"] => {
                match query.iter().find(|(k, _)| *k == "order_ids") {
                    Some((_, ids)) => self.lookup(ids),
                    None => Ok(env(Value::Array(self.st().open_orders.clone()), 200)),
                }
            }
            ["v1", "accounts", _, "orders", id] => {
                let id = decode(id);
                let st = self.st();
                let found = st
                    .open_orders
                    .iter()
                    .chain(st.broker_orders.iter())
                    .find(|o| {
                        o["id"].as_str() == Some(id.as_str())
                            || o["client_order_id"].as_str() == Some(id.as_str())
                    })
                    .cloned();
                match found {
                    Some(o) => Ok(env(o, 200)),
                    None => {
                        Err(AppError::api(format!("Order {id} not found")).with_http_status(404))
                    }
                }
            }
            ["v1", "instruments", seg] => {
                let key = decode(seg);
                {
                    let mut st = self.st();
                    st.instrument_gets += 1;
                    if st.instrument_gets > st.instrument_ok_first
                        && let Some(e) = &st.instrument_error
                    {
                        return Err(e.clone());
                    }
                }
                let found = self
                    .st()
                    .instruments
                    .iter()
                    .find(|i| {
                        i["id"].as_str() == Some(key.as_str())
                            || i["symbol"].as_str() == Some(key.as_str())
                    })
                    .cloned();
                match found {
                    Some(i) => Ok(env(i, 200)),
                    None => Err(AppError::api("Instrument not found").with_http_status(404)),
                }
            }
            ["v1", "locates", "rates", seg] => {
                let key = decode(seg);
                let st = self.st();
                if let Some(e) = &st.market_facts_error {
                    return Err(e.clone());
                }
                match st.borrow_rates.iter().find(|(id, _)| *id == key) {
                    Some((_, rate)) => Ok(env(rate.clone(), 200)),
                    None => Err(AppError::api("No rate cached").with_http_status(404)),
                }
            }
            // Instrument events aren't modelled unless asked for (empty): callers that
            // treat them as optional (guided_plan_order) see a 404.
            ["v1", "instruments", id, "events"] => {
                let Some(dates) = self.st().instrument_events.clone() else {
                    return Err(AppError::api("Not modelled by FakeApi").with_http_status(404));
                };
                let earnings: Vec<Value> = dates
                    .iter()
                    .map(|d| json!({ "date": d, "transcript_available": false }))
                    .collect();
                Ok(env(
                    json!({ "instrument_id": decode(id), "earnings": earnings }),
                    200,
                ))
            }
            ["v1", "instruments", id, "fundamentals"] => match self.st().sectors.get(*id) {
                Some(Ok(sector)) => Ok(env(json!({ "sector": sector }), 200)),
                Some(Err(e)) => Err(e.clone()),
                None => Err(AppError::api("No fundamentals").with_http_status(404)),
            },
            ["v1", "calendars", "economic-events"] => {
                let st = self.st();
                if let Some(e) = &st.economic_events_error {
                    return Err(e.clone());
                }
                Ok(env(Value::Array(st.economic_events.clone()), 200))
            }
            _ => panic!("FakeApi: unexpected GET {path}"),
        }
    }

    async fn send_json(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        guard: Option<&TradingGuard<'_>>,
        timeout: Duration,
    ) -> Result<Envelope<Value>, AppError> {
        // Like the real client: a guarded request whose precheck fails is never sent
        // (and so never recorded).
        if let Some(guard) = guard {
            if let Some(f) = &self.before_guarded_send {
                f();
            }
            guard.precheck()?;
        }
        self.st().calls.push(RecordedCall {
            method: method.clone(),
            path: path.to_string(),
            query: vec![],
            body: body.clone(),
            guarded: guard.is_some(),
            timeout: Some(timeout),
        });
        // Same S-1 check as the real client.
        if guard.is_none() && is_order_mutation(&method, path) {
            return Err(AppError::blocked("no guard"));
        }
        let body = body.unwrap_or(Value::Null);
        if method == Method::POST && path.ends_with("/orders/preview") {
            if let Some(f) = &self.during_preview {
                f();
            }
            return self.preview(&body);
        }
        if method == Method::POST && path.ends_with("/orders") {
            return match self.submit(&body) {
                Some(r) => r,
                None => std::future::pending().await,
            };
        }
        if method == Method::POST && path.ends_with("/positions/instructions") {
            return self.submit_instructions(&body, false);
        }
        if method == Method::PATCH || method == Method::DELETE {
            return self.mutate(&method, path, &body);
        }
        panic!("FakeApi: unexpected {method} {path}");
    }

    async fn send_instruction_json(
        &self,
        path: &str,
        body: Option<Value>,
        guard: Option<&TradingGuard<'_>>,
        timeout: Duration,
    ) -> Result<Envelope<Value>, AppError> {
        assert!(
            crate::clearstreet::api::is_instruction_submit(&Method::POST, path),
            "send_instruction_json used for {path}"
        );
        if let Some(guard) = guard {
            if let Some(f) = &self.before_guarded_send {
                f();
            }
            guard.precheck()?;
        }
        self.st().calls.push(RecordedCall {
            method: Method::POST,
            path: path.to_string(),
            query: vec![],
            body: body.clone(),
            guarded: guard.is_some(),
            timeout: Some(timeout),
        });
        if guard.is_none() {
            return Err(AppError::blocked("no guard"));
        }
        self.submit_instructions(&body.unwrap_or(Value::Null), true)
    }
}
