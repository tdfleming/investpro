//! Option chain services behind `get_option_expiries` / `get_option_chain`
//! (docs/IPC.md `commands/market.rs`, docs/TASKS.md P2-05). Read-only: nothing here can
//! place, change or exercise anything.
//!
//! OSI symbols and instrument ids are passed through byte-for-byte (CLAUDE.md rule 6).

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use serde::Serialize;

use crate::clearstreet::ClearStreetApi;
use crate::clearstreet::models::{ContractType, MarketDataSnapshot, OptionsContract};
use crate::clearstreet::pagination::fetch_all;
use crate::error::AppError;

pub const CONTRACTS_PATH: &str = "/v1/instruments/options/contracts";
const SNAPSHOT_PATH: &str = "/v1/market-data/snapshot";
/// The spec's maximum (and default) `page_size` for the contracts endpoint.
pub const CONTRACTS_PAGE_SIZE: u32 = 1000;

/// Return value of `get_option_chain`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OptionChain {
    /// Sorted by strike ascending, calls before puts at the same strike.
    pub contracts: Vec<OptionsContract>,
    /// One snapshot per contract the API had data for (any order).
    pub snapshots: Vec<MarketDataSnapshot>,
}

fn require_underlying(underlying_id: &str, details: &mut BTreeMap<String, String>) {
    if underlying_id.trim().is_empty() {
        details.insert(
            "underlyingId".to_string(),
            "Underlying instrument is required.".to_string(),
        );
    }
}

/// Validates `get_option_expiries` input.
pub fn validate_underlying(underlying_id: &str) -> Result<(), AppError> {
    let mut details = BTreeMap::new();
    require_underlying(underlying_id, &mut details);
    if details.is_empty() {
        Ok(())
    } else {
        Err(AppError::validation(details))
    }
}

/// Validates `get_option_chain` input; returns the parsed `YYYY-MM-DD` expiry.
pub fn validate_chain_request(underlying_id: &str, expiry: &str) -> Result<NaiveDate, AppError> {
    let mut details = BTreeMap::new();
    require_underlying(underlying_id, &mut details);
    let date = NaiveDate::parse_from_str(expiry, "%Y-%m-%d").ok();
    if date.is_none() {
        details.insert(
            "expiry".to_string(),
            "Expiry must be a date (YYYY-MM-DD).".to_string(),
        );
    }
    match date {
        Some(d) if details.is_empty() => Ok(d),
        _ => Err(AppError::validation(details)),
    }
}

/// Distinct expiry dates of every contract on `underlying_id`, ascending.
/// `GET /v1/instruments/options/contracts?underlying_instrument_id=…` (all pages).
pub async fn fetch_option_expiries(
    api: &dyn ClearStreetApi,
    underlying_id: &str,
) -> Result<Vec<NaiveDate>, AppError> {
    validate_underlying(underlying_id)?;
    let contracts: Vec<OptionsContract> = fetch_all(
        api,
        CONTRACTS_PATH,
        &[("underlying_instrument_id", underlying_id.to_string())],
        CONTRACTS_PAGE_SIZE,
    )
    .await?;
    let dates: BTreeSet<NaiveDate> = contracts.iter().map(|c| c.expiry).collect();
    Ok(dates.into_iter().collect())
}

fn type_rank(t: ContractType) -> u8 {
    match t {
        ContractType::Call => 0,
        ContractType::Put => 1,
        ContractType::Other => 2,
    }
}

/// Contracts for one expiry plus their snapshots. The two requests run concurrently:
/// `GET /v1/instruments/options/contracts?underlying_instrument_id&expiry` (all pages) and
/// `GET /v1/market-data/snapshot?underlying_instrument_id&expiry` (the chain mode).
pub async fn fetch_option_chain(
    api: &dyn ClearStreetApi,
    underlying_id: &str,
    expiry: &str,
) -> Result<OptionChain, AppError> {
    let date = validate_chain_request(underlying_id, expiry)?;
    let query = [
        ("underlying_instrument_id", underlying_id.to_string()),
        ("expiry", date.format("%Y-%m-%d").to_string()),
    ];

    let contracts_fut =
        fetch_all::<OptionsContract>(api, CONTRACTS_PATH, &query, CONTRACTS_PAGE_SIZE);
    let snapshots_fut = async {
        let env = api.get_json(SNAPSHOT_PATH, &query).await?;
        let list: Vec<MarketDataSnapshot> = match env.data {
            Some(data) => serde_json::from_value(data)?,
            None => Vec::new(),
        };
        Ok::<_, AppError>(list)
    };
    let (mut contracts, snapshots) = tokio::try_join!(contracts_fut, snapshots_fut)?;

    // The server filters by expiry; drop anything else defensively so a stray contract
    // can't appear under the wrong tab.
    contracts.retain(|c| c.expiry == date);
    contracts.sort_by(|a, b| {
        a.strike_price
            .cmp(&b.strike_price)
            .then(type_rank(a.contract_type).cmp(&type_rank(b.contract_type)))
            .then_with(|| a.symbol.cmp(&b.symbol))
    });
    Ok(OptionChain {
        contracts,
        snapshots,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::time::Duration;

    use async_trait::async_trait;
    use reqwest::Method;
    use serde_json::{Value, json};

    use super::*;
    use crate::clearstreet::envelope::{Envelope, ResponseMetadata};
    use crate::error::ErrorKind;
    use crate::safety::TradingGuard;

    const UNDERLYING: &str = "d4d5d6d7-e4e5-f4f5-a4a5-a6a7a8a9aaab";

    fn contract(id: &str, osi: &str, kind: &str, strike: &str, expiry: &str) -> Value {
        json!({
            "id": id, "symbol": osi, "currency": "USD", "exchange": "BATO",
            "expiry": expiry, "contract_type": kind, "strike_price": strike,
            "multiplier": "100", "exercise_style": "AMERICAN", "listing_type": "STANDARD",
            "is_liquidation_only": false, "is_marginable": false, "is_tradable": true,
            "open_interest": 1850, "underlying_instrument_id": UNDERLYING,
            "underlying_instrument_type": "COMMON_STOCK"
        })
    }

    fn snapshot(id: &str, osi: &str) -> Value {
        json!({
            "instrument_id": id, "symbol": osi,
            "session": { "ohlv_applicable": true },
            "last_quote": { "bid": "3.95", "ask": "4.05" },
            "last_trade": { "price": "4.00", "size": 5 },
            "open_interest": 1850,
            "greeks": {
                "theo_price": "4.01", "iv": "0", "delta": "0.4812", "gamma": "0.01",
                "theta": "-0.05", "vega": "0.2", "rho": "0.1",
                "timestamp": "2026-12-04T20:00:00Z"
            },
            "short_sale_restricted": null
        })
    }

    /// One recorded GET: path and query pairs.
    type Call = (String, Vec<(String, String)>);

    /// Serves contract pages (by page token) and one snapshot list; records every call.
    struct FakeChainApi {
        /// Each page: (contracts, next_page_token).
        pages: Vec<(Vec<Value>, Option<&'static str>)>,
        snapshots: Vec<Value>,
        calls: Mutex<Vec<Call>>,
        fail_snapshots: bool,
    }

    impl FakeChainApi {
        fn new(pages: Vec<(Vec<Value>, Option<&'static str>)>, snapshots: Vec<Value>) -> Self {
            Self {
                pages,
                snapshots,
                calls: Mutex::new(vec![]),
                fail_snapshots: false,
            }
        }

        fn calls(&self) -> Vec<Call> {
            self.calls.lock().expect("lock").clone()
        }
    }

    fn ok(data: Value, next: Option<&str>) -> Envelope<Value> {
        Envelope {
            data: Some(data),
            error: None,
            metadata: ResponseMetadata {
                next_page_token: next.map(String::from),
                ..ResponseMetadata::default()
            },
            http_status: 200,
        }
    }

    #[async_trait]
    impl ClearStreetApi for FakeChainApi {
        async fn get_json(
            &self,
            path: &str,
            query: &[(&str, String)],
        ) -> Result<Envelope<Value>, AppError> {
            let q: Vec<(String, String)> = query
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect();
            self.calls
                .lock()
                .expect("lock")
                .push((path.to_string(), q.clone()));
            match path {
                CONTRACTS_PATH => {
                    let token = q.iter().find(|(k, _)| k == "page_token").map(|(_, v)| v);
                    let idx = match token {
                        None => 0,
                        Some(t) => t.parse::<usize>().expect("numeric token"),
                    };
                    let (items, next) = &self.pages[idx];
                    Ok(ok(Value::from(items.clone()), *next))
                }
                SNAPSHOT_PATH => {
                    if self.fail_snapshots {
                        return Err(AppError::network("offline"));
                    }
                    Ok(ok(Value::from(self.snapshots.clone()), None))
                }
                other => panic!("unexpected path {other}"),
            }
        }

        async fn send_json(
            &self,
            _: Method,
            _: &str,
            _: Option<Value>,
            _: Option<&TradingGuard<'_>>,
            _: Duration,
        ) -> Result<Envelope<Value>, AppError> {
            unreachable!("option chain services never send")
        }
    }

    fn param<'a>(q: &'a [(String, String)], key: &str) -> Option<&'a str> {
        q.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    #[tokio::test]
    async fn expiries_are_distinct_sorted_and_span_every_page() {
        let api = FakeChainApi::new(
            vec![
                (
                    vec![
                        contract("c1", "TSLA  270219C00250000", "CALL", "250", "2027-02-19"),
                        contract("c2", "TSLA  270115C00250000", "CALL", "250", "2027-01-15"),
                    ],
                    Some("1"),
                ),
                (
                    vec![
                        contract("c3", "TSLA  270115P00250000", "PUT", "250", "2027-01-15"),
                        contract("c4", "TSLA  261218C00250000", "CALL", "250", "2026-12-18"),
                    ],
                    None,
                ),
            ],
            vec![],
        );
        let got = fetch_option_expiries(&api, UNDERLYING).await.expect("ok");
        let as_text: Vec<String> = got.iter().map(|d| d.to_string()).collect();
        assert_eq!(as_text, vec!["2026-12-18", "2027-01-15", "2027-02-19"]);

        let calls = api.calls();
        assert_eq!(calls.len(), 2, "followed the page token");
        assert!(calls.iter().all(|(p, _)| p == CONTRACTS_PATH));
        assert_eq!(
            param(&calls[0].1, "underlying_instrument_id"),
            Some(UNDERLYING)
        );
        assert_eq!(param(&calls[0].1, "page_size"), Some("1000"));
        assert_eq!(param(&calls[1].1, "page_token"), Some("1"));
    }

    #[tokio::test]
    async fn expiries_serialise_as_plain_dates() {
        let api = FakeChainApi::new(
            vec![(
                vec![contract(
                    "c1",
                    "TSLA  270115C00250000",
                    "CALL",
                    "250",
                    "2027-01-15",
                )],
                None,
            )],
            vec![],
        );
        let got = fetch_option_expiries(&api, UNDERLYING).await.expect("ok");
        assert_eq!(
            serde_json::to_value(got).expect("ser"),
            json!(["2027-01-15"])
        );
    }

    #[tokio::test]
    async fn no_contracts_means_no_expiries() {
        let api = FakeChainApi::new(vec![(vec![], None)], vec![]);
        assert!(
            fetch_option_expiries(&api, UNDERLYING)
                .await
                .expect("ok")
                .is_empty()
        );
    }

    #[tokio::test]
    async fn chain_sends_underlying_and_expiry_to_both_endpoints() {
        let api = FakeChainApi::new(
            vec![(
                vec![contract(
                    "c1",
                    "TSLA  270115C00250000",
                    "CALL",
                    "250",
                    "2027-01-15",
                )],
                None,
            )],
            vec![snapshot("c1", "TSLA  270115C00250000")],
        );
        let chain = fetch_option_chain(&api, UNDERLYING, "2027-01-15")
            .await
            .expect("ok");
        assert_eq!(chain.contracts.len(), 1);
        assert_eq!(chain.snapshots.len(), 1);

        let calls = api.calls();
        assert_eq!(calls.len(), 2);
        for path in [CONTRACTS_PATH, SNAPSHOT_PATH] {
            let (_, q) = calls.iter().find(|(p, _)| p == path).expect("called");
            assert_eq!(param(q, "underlying_instrument_id"), Some(UNDERLYING));
            assert_eq!(param(q, "expiry"), Some("2027-01-15"));
        }
        let (_, snap_q) = calls
            .iter()
            .find(|(p, _)| p == SNAPSHOT_PATH)
            .expect("snap");
        assert_eq!(
            param(snap_q, "instrument_ids"),
            None,
            "chain mode, not id list"
        );
    }

    #[tokio::test]
    async fn chain_is_sorted_by_strike_then_call_before_put_using_exact_decimals() {
        let api = FakeChainApi::new(
            vec![(
                vec![
                    contract("p250", "TSLA  270115P00250000", "PUT", "250", "2027-01-15"),
                    contract("c97", "TSLA  270115C00097500", "CALL", "97.5", "2027-01-15"),
                    contract(
                        "c250",
                        "TSLA  270115C00250000",
                        "CALL",
                        "250.00",
                        "2027-01-15",
                    ),
                    contract(
                        "c1000",
                        "TSLA  270115C01000000",
                        "CALL",
                        "1000",
                        "2027-01-15",
                    ),
                ],
                None,
            )],
            vec![],
        );
        let chain = fetch_option_chain(&api, UNDERLYING, "2027-01-15")
            .await
            .expect("ok");
        let ids: Vec<&str> = chain.contracts.iter().map(|c| c.id.as_str()).collect();
        // "1000" < "250" as text; the sort must compare decimals, not strings.
        assert_eq!(ids, vec!["c97", "c250", "p250", "c1000"]);
    }

    #[tokio::test]
    async fn chain_drops_contracts_from_another_expiry() {
        let api = FakeChainApi::new(
            vec![(
                vec![
                    contract("c1", "TSLA  270115C00250000", "CALL", "250", "2027-01-15"),
                    contract("c2", "TSLA  270219C00250000", "CALL", "250", "2027-02-19"),
                ],
                None,
            )],
            vec![],
        );
        let chain = fetch_option_chain(&api, UNDERLYING, "2027-01-15")
            .await
            .expect("ok");
        assert_eq!(chain.contracts.len(), 1);
        assert_eq!(chain.contracts[0].id, "c1");
    }

    #[tokio::test]
    async fn osi_symbols_survive_the_round_trip_to_the_ui() {
        let osi = "TSLA  270115C00250000";
        let api = FakeChainApi::new(
            vec![(vec![contract("c1", osi, "CALL", "250", "2027-01-15")], None)],
            vec![snapshot("c1", osi)],
        );
        let chain = fetch_option_chain(&api, UNDERLYING, "2027-01-15")
            .await
            .expect("ok");
        let v = serde_json::to_value(&chain).expect("ser");
        assert_eq!(v["contracts"][0]["symbol"], json!(osi));
        assert_eq!(v["snapshots"][0]["symbol"], json!(osi));
        assert_eq!(
            v["contracts"][0]["strike_price"],
            json!("250"),
            "decimal as string"
        );
        assert_eq!(v["snapshots"][0]["greeks"]["delta"], json!("0.4812"));
    }

    #[tokio::test]
    async fn a_failed_snapshot_call_fails_the_chain() {
        let mut api = FakeChainApi::new(
            vec![(
                vec![contract(
                    "c1",
                    "TSLA  270115C00250000",
                    "CALL",
                    "250",
                    "2027-01-15",
                )],
                None,
            )],
            vec![],
        );
        api.fail_snapshots = true;
        let err = fetch_option_chain(&api, UNDERLYING, "2027-01-15")
            .await
            .expect_err("fails");
        assert_eq!(err.kind, ErrorKind::Network);
    }

    #[tokio::test]
    async fn invalid_input_is_rejected_before_any_api_call() {
        let api = FakeChainApi::new(vec![(vec![], None)], vec![]);

        let err = fetch_option_expiries(&api, "  ").await.expect_err("blank");
        assert_eq!(err.kind, ErrorKind::Validation);

        for (id, expiry) in [
            ("", "2027-01-15"),
            (UNDERLYING, ""),
            (UNDERLYING, "2027-13-01"),
            (UNDERLYING, "15/01/2027"),
            (UNDERLYING, "2027-01-15T00:00:00Z"),
        ] {
            let err = fetch_option_chain(&api, id, expiry)
                .await
                .expect_err("invalid");
            assert_eq!(err.kind, ErrorKind::Validation, "{id:?} {expiry:?}");
        }
        assert!(api.calls().is_empty());
    }

    #[test]
    fn validation_names_each_bad_field() {
        let err = validate_chain_request(" ", "nope").expect_err("both bad");
        let details = err.details.expect("details");
        assert!(details.contains_key("underlyingId"));
        assert!(details.contains_key("expiry"));
        assert_eq!(
            validate_chain_request(UNDERLYING, "2027-01-15")
                .expect("ok")
                .to_string(),
            "2027-01-15"
        );
    }
}
