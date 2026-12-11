//! The manual real-model eval of the coach (docs/TESTING.md §7.5). Only the user runs it, by
//! hand, with their own key. It is never part of CI or any build:
//!
//! ```text
//! cd src-tauri
//! read -s INVESTPRO_COACH_EVAL_KEY && export INVESTPRO_COACH_EVAL_KEY
//! INVESTPRO_COACH_EVAL_CONFIRM=yes \
//!   cargo test --features coach-live-eval --test coach_live_eval -- --ignored --nocapture
//! unset INVESTPRO_COACH_EVAL_KEY
//! ```
//!
//! `read -s` keeps the key out of the shell history; never type it on the command line.
//!
//! Without both variables it stops before it builds a client, and sends nothing. The work
//! happens in `src/testing/coach_live_eval.rs`, next to the fakes.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use investpro_lib::coach::AnthropicClient;
use investpro_lib::testing::coach_live_eval;

/// Time to read the estimate and press Ctrl-C before the first paid request.
const PAUSE: Duration = Duration::from_secs(15);

#[tokio::test(flavor = "multi_thread")]
#[ignore = "sends paid requests to the real Anthropic API; the user runs it by hand (TESTING.md §7.5)"]
async fn coach_live_eval() {
    let env = |name: &str| std::env::var(name).ok();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/notes/coach-eval");
    let today = chrono::Local::now().date_naive();
    let ran = coach_live_eval::run(&env, &root, today, PAUSE, |key| {
        AnthropicClient::new(Arc::new(move || Some(key.clone())))
    })
    .await;
    if let Err(refused) = ran {
        panic!("{refused}");
    }
}
