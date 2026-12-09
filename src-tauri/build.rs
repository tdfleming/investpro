// Registering the app's commands here makes Tauri generate an `allow-<command>`
// permission for each (underscores become dashes, e.g. `allow-get-settings`). A window
// can then invoke only the commands its capability file lists; without this list every
// command would be callable from every window. Keep in sync with `generate_handler!` in
// src/lib.rs and capabilities/main.json (a unit test in lib.rs checks all three).
const COMMANDS: &[&str] = &[
    "list_accounts",
    "get_balances",
    "get_positions",
    "get_portfolio_history",
    "get_executions",
    "list_orders",
    "get_build_info",
    "get_settings",
    "update_settings",
    "open_chart_window",
    "get_live_trading",
    "set_live_trading",
    "get_market_status",
    "get_snapshots",
    "set_quote_subscriptions",
    "search_instruments",
    "get_instrument",
    "get_borrow_rate",
    "get_option_expiries",
    "get_option_chain",
    "validate_order",
    "preview_batch",
    "submit_batch",
    "preview_replace",
    "submit_replace",
    "cancel_order",
    "cancel_all_orders",
    "check_unknown_order",
    "dismiss_unknown_order",
    "resubmit_unknown_order",
    "get_session_state",
    "connect_account",
    "set_key_file_passphrase",
    "unlock_key_file",
    "forget_key",
    "select_account",
    "list_watchlists",
    "get_watchlist",
    "create_watchlist",
    "delete_watchlist",
    "add_watchlist_item",
    "remove_watchlist_item",
    "get_screener_catalog",
    "run_screener",
    "list_saved_screeners",
    "save_screener",
    "update_saved_screener",
    "delete_saved_screener",
    "omni_entitlement_status",
    "omni_agreements",
    "omni_enable",
    "omni_opt_out",
    "omni_list_threads",
    "omni_get_messages",
    "omni_send",
    "omni_cancel",
    "omni_feedback",
    "omni_action_to_drafts",
];

fn main() {
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("failed to run tauri-build");
}
