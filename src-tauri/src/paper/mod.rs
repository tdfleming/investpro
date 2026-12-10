//! Practice (paper) trading (NOVICE_REDESIGN.md §3.6; SAFETY.md N-9).
//!
//! Practice orders never reach ClearStreet. This module only **reads** from ClearStreet
//! (snapshots, instruments, market hours) through [`ReadOnlyApi`], which has no way to
//! send, cancel, replace or instruct. It never imports the safety module and never holds
//! or builds the trading guard: `n9_paper_never_references_trading_guard` scans every
//! source file under `src/paper/` to keep it that way.
//!
//! - [`ledger`]: the local paper account, orders, fills and positions (one transaction
//!   per change, `Decimal` money).
//! - [`fills`]: fresh quotes and the price an order fills at.
//! - [`engine`] (N2-02): paper previews and tokens, submits, resting limits filled on
//!   quote polls (owner `"paper"`), DAY expiry at 16:00 ET, `paper-update`, and the
//!   practice portfolio plan health reads. The commands are in `commands/paper.rs` (outside
//!   this module, because they raise the native dialogs).
//!
//! [`ReadOnlyApi`]: crate::clearstreet::read_only::ReadOnlyApi

pub mod engine;
pub mod fills;
pub mod ledger;

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use chrono::{TimeZone, Utc};
    use reqwest::Method;
    use rust_decimal_macros::dec;
    use serde_json::json;

    use super::fills::{fetch_quote, fill_price};
    use super::ledger::{
        self, FillOutcome, NewPaperOrder, PaperOrderType, PaperSide, PaperTimeInForce,
    };
    use crate::clearstreet::read_only::ReadOnlyClient;
    use crate::db::Db;
    use crate::testing::fake_api::{AAPL_ID, FakeApi};

    fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("read src/paper") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                rust_files(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }

    /// SAFETY.md N-9: no source under `src/paper/` names the trading guard, the trading
    /// module, the safety module, the full client trait or its sending methods. The
    /// needles are split with `concat!` so this test doesn't match itself.
    #[test]
    fn n9_paper_never_references_trading_guard() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("paper");
        let mut files = Vec::new();
        rust_files(&dir, &mut files);
        assert!(files.len() >= 3, "found the paper sources: {files:?}");
        let needles = [
            concat!("Trading", "Guard"),
            concat!("safety", "::trading"),
            concat!("safety", "::"),
            concat!("send", "_json"),
            concat!("send", "_instruction_json"),
            concat!("ClearStreet", "Api"),
            concat!("Http", "Client"),
        ];
        for file in &files {
            let text = std::fs::read_to_string(file).expect("read source");
            for needle in needles {
                assert!(
                    !text.contains(needle),
                    "{} mentions `{needle}` (SAFETY.md N-9)",
                    file.display()
                );
            }
        }
    }

    fn snapshot(bid: &str, ask: &str) -> serde_json::Value {
        json!({
            "instrument_id": AAPL_ID,
            "symbol": "AAPL",
            "session": { "ohlv_applicable": true },
            "last_quote": { "bid": bid, "ask": ask },
            "short_sale_restricted": false
        })
    }

    fn order(side: PaperSide, qty: rust_decimal::Decimal) -> NewPaperOrder {
        NewPaperOrder {
            draft_json: "{}".into(),
            instrument_id: AAPL_ID.into(),
            symbol: "AAPL".into(),
            side,
            quantity: qty,
            order_type: PaperOrderType::Market,
            limit_price: None,
            time_in_force: PaperTimeInForce::Day,
            guided_plan_id: None,
        }
    }

    /// SAFETY.md N-9: a whole practice cycle (create → buy → fill → sell → reset) makes
    /// only GET requests.
    #[tokio::test]
    async fn n9_paper_cycle_makes_only_get_requests() {
        let fake = Arc::new(FakeApi::new().with_snapshots(vec![snapshot("214.90", "215.10")]));
        let ro = ReadOnlyClient::new(fake.clone());
        let db = Db::open_in_memory().expect("db");
        let now = Utc
            .with_ymd_and_hms(2026, 12, 10, 15, 0, 0)
            .single()
            .expect("t");

        ledger::create_account(&db, dec!(10000), now).expect("create");

        // Buy 10 at market: fills at the ask from a fresh snapshot.
        let buy = ledger::place_order(&db, &order(PaperSide::Buy, dec!(10)), now).expect("buy");
        let q = fetch_quote(&ro, AAPL_ID)
            .await
            .expect("quote")
            .expect("listed");
        let px = fill_price(buy.side, buy.order_type, buy.limit_price, &q).expect("price");
        assert_eq!(px, dec!(215.10));
        let FillOutcome::Filled(f) = ledger::fill_order(&db, &buy.id, px, now).expect("fill buy")
        else {
            panic!("buy should fill");
        };
        assert_eq!(f.account.cash, dec!(7849.00));

        // Sell them at the bid.
        let sell = ledger::place_order(&db, &order(PaperSide::Sell, dec!(10)), now).expect("sell");
        let q = fetch_quote(&ro, AAPL_ID)
            .await
            .expect("quote")
            .expect("listed");
        let px = fill_price(sell.side, sell.order_type, sell.limit_price, &q).expect("price");
        let FillOutcome::Filled(f) = ledger::fill_order(&db, &sell.id, px, now).expect("fill sell")
        else {
            panic!("sell should fill");
        };
        assert_eq!(f.account.cash, dec!(9998.00));
        assert_eq!(f.position, None);

        ledger::reset_account(&db, dec!(10000), now).expect("reset");

        let calls = fake.calls();
        assert_eq!(calls.len(), 2, "two snapshot reads: {calls:?}");
        assert!(
            calls.iter().all(|c| c.method == Method::GET && !c.guarded),
            "only GETs: {calls:?}"
        );
        assert!(fake.submits().is_empty());
        assert!(fake.mutations().is_empty());
    }
}
