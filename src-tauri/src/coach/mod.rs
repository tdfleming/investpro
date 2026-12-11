//! The coach engine (SAFETY.md §9.4): Claude, through the Anthropic Messages API, called
//! only from Rust. It explains and proposes; it never acts. Nothing in this module can
//! send, change or cancel an order.
//!
//! - [`advice`]: which sentences are advice or promises (C-8).
//! - [`api`]: the [`AnthropicApi`] seam, request body rules (C-2) and `stop_reason`
//!   handling (C-9).
//! - [`answer`]: what happens to the model's text (C-5, C-7, C-8).
//! - [`cache`]: cache keys and the storage trait.
//! - [`chat`]: conversations and running requests, in memory, and when they are dropped.
//! - [`client`]: the real client (fixed base URL, headers, timeouts, retries).
//! - [`consent`], [`settings`], [`key`]: what the user agreed to, chose and pasted.
//! - [`context`]: the data a request carries, and how untrusted text is wrapped (C-7).
//! - [`fold`]: letters as they look, for comparing text.
//! - [`gate`]: the only way to send a request: consent, key and spend cap first (C-10).
//! - [`prompts`]: the frozen system prompts and `PROMPT_VERSION`.
//! - [`route`]: the routes, their default model and effort, and output limits.
//! - [`routes`]: what each route asks for.
//! - [`run`]: the one entry point for every route, with its tool loop.
//! - [`service`]: what the answer commands do.
//! - [`spend`]: the price table, reservations and usage rows.
//! - [`sse`]: the streaming parser and message assembler.
//! - [`tools`]: the fixed list of read-only tools (C-3).

pub mod advice;
pub mod answer;
pub mod api;
pub mod cache;
pub mod chat;
pub mod client;
pub mod consent;
pub mod context;
mod fold;
pub mod gate;
pub mod key;
mod names;
pub mod prompts;
pub mod proposals;
pub mod route;
pub mod routes;
pub mod run;
pub mod service;
pub mod settings;
pub mod spend;
pub mod sse;
pub mod tools;

pub use api::{AnthropicApi, CoachError, MessagesResponse, StreamEvent};
pub use client::AnthropicClient;
pub use gate::CoachGate;
pub use route::CoachRoute;
pub use service::CoachService;

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("read dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                rust_files(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }

    /// SAFETY.md C-3: no source under `src/coach/` names the trading guard, the safety
    /// module, the full ClearStreet client or its sending methods. The needles are split
    /// with `concat!` so this test doesn't match itself.
    #[test]
    fn c3_coach_never_references_trading_guard() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("coach");
        let mut files = Vec::new();
        rust_files(&dir, &mut files);
        assert!(files.len() >= 4, "found the coach sources: {files:?}");
        let needles = [
            concat!("Trading", "Guard"),
            concat!("safety", "::"),
            concat!("send", "_json"),
            concat!("send", "_instruction_json"),
            concat!("ClearStreet", "Api"),
            concat!("Http", "Client"),
        ];
        for file in &files {
            let text = std::fs::read_to_string(file).expect("read source");
            for needle in needles {
                assert!(!text.contains(needle), "{} names {needle}", file.display());
            }
        }
    }

    /// SAFETY.md C-2: the real host is written in one file of the whole crate, `config.rs`
    /// (behind the `prod` feature), so no other code path and no mock build can reach it.
    #[test]
    fn c2_real_host_is_only_in_config() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        rust_files(&src, &mut files);
        let needle = concat!("api.", "anthropic.com");
        let found: Vec<_> = files
            .iter()
            .filter(|f| {
                std::fs::read_to_string(f)
                    .expect("read source")
                    .contains(needle)
            })
            .collect();
        assert_eq!(found, [&src.join("config.rs")]);
    }
}
