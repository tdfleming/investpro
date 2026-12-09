//! `commands/watchlists.rs` group (docs/IPC.md, task P2-04). Watchlists live on
//! ClearStreet (DB_SCHEMA.md: server side), so every command is a thin wrapper over a
//! service function below that calls the API; tests drive those with a fake
//! `ClearStreetApi`.
//!
//! Watchlist endpoints are not order endpoints, but mutating calls are still never
//! retried automatically (`send_json` never retries).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use reqwest::Method;
use serde_json::{Value, json};
use tauri::State;

use crate::clearstreet::ClearStreetApi;
use crate::clearstreet::envelope::Envelope;
use crate::clearstreet::models::{WatchlistDetail, WatchlistEntry};
use crate::clearstreet::pagination::fetch_all;
use crate::error::AppError;
use crate::safety::dialog::ConfirmDialog;
use crate::state::AppState;

/// Largest page `GET /v1/watchlists` allows.
pub const LIST_PAGE_SIZE: u32 = 1000;

/// Timeout for create/delete/add/remove. Same budget as a GET; these are not orders.
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// Longest watchlist name we send. The spec sets no limit; this keeps names readable.
pub const MAX_NAME_LEN: usize = 64;

/// Longest instrument id/symbol we send (UUIDs are 36, OSI symbols 21).
const MAX_SYMBOL_LEN: usize = 64;

fn invalid(field: &str, message: &str) -> AppError {
    let mut details = BTreeMap::new();
    details.insert(field.to_string(), message.to_string());
    AppError::validation(details)
}

/// Checks a watchlist or item id (a UUID) and returns it for use as a path segment.
/// Only hex digits and `-` pass, so it can never escape the path.
pub fn id_segment<'a>(field: &str, id: &'a str) -> Result<&'a str, AppError> {
    let ok =
        !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
    if ok {
        Ok(id)
    } else {
        Err(invalid(field, "That isn't a valid id."))
    }
}

/// Turns a ClearStreet 4xx answer from `send_json` into an `api` error carrying its
/// message and request ID; passes 2xx through.
fn check(env: Envelope<Value>, conflict_message: &str) -> Result<Envelope<Value>, AppError> {
    if env.http_status < 400 {
        return Ok(env);
    }
    let message = if env.http_status == 409 {
        conflict_message.to_string()
    } else {
        env.error
            .as_ref()
            .map(|e| e.message.clone())
            .unwrap_or_else(|| "ClearStreet refused that request.".to_string())
    };
    tracing::info!(
        status = env.http_status,
        request_id = ?env.request_id(),
        "watchlist request refused"
    );
    let err = AppError::api(message).with_http_status(env.http_status);
    Err(match env.request_id() {
        Some(id) => err.with_request_id(id),
        None => err,
    })
}

/// `GET /v1/watchlists`, all pages.
pub async fn fetch_watchlists(api: &dyn ClearStreetApi) -> Result<Vec<WatchlistEntry>, AppError> {
    fetch_all(api, "/v1/watchlists", &[], LIST_PAGE_SIZE).await
}

/// `GET /v1/watchlists/{id}` with its items.
pub async fn fetch_watchlist(
    api: &dyn ClearStreetApi,
    id: &str,
) -> Result<WatchlistDetail, AppError> {
    let id = id_segment("id", id)?;
    let env = api.get_json(&format!("/v1/watchlists/{id}"), &[]).await?;
    match env.data {
        Some(data) if !data.is_null() => Ok(serde_json::from_value(data)?),
        _ => Err(AppError::api("ClearStreet didn't return that watchlist.")),
    }
}

/// `POST /v1/watchlists`. Leading/trailing spaces are dropped from the name (it's a label,
/// not a symbol).
pub async fn create_watchlist_service(
    api: &dyn ClearStreetApi,
    name: &str,
) -> Result<WatchlistEntry, AppError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(invalid("name", "Enter a name."));
    }
    if name.chars().count() > MAX_NAME_LEN {
        return Err(invalid("name", "Use at most 64 characters."));
    }
    let env = api
        .send_json(
            Method::POST,
            "/v1/watchlists",
            Some(json!({ "name": name })),
            None,
            WRITE_TIMEOUT,
        )
        .await?;
    let env = check(env, "A watchlist with that name already exists.")?;
    match env.data {
        Some(data) if !data.is_null() => Ok(serde_json::from_value(data)?),
        _ => Err(AppError::api(
            "ClearStreet didn't return the new watchlist.",
        )),
    }
}

/// Dialog copy for deleting a watchlist (not in UI_SPEC §6.3; IPC.md asks for a native
/// confirm). Returns (title, message, safe label, confirm label).
pub fn delete_dialog_copy(detail: &WatchlistDetail) -> (String, String, String, String) {
    let n = detail.items.len();
    let symbols = if n == 1 {
        "1 symbol".to_string()
    } else {
        format!("{n} symbols")
    };
    (
        format!("Delete watchlist \u{201c}{}\u{201d}?", detail.name),
        format!("It has {symbols}. Deleting it can't be undone."),
        "Keep watchlist".to_string(),
        "Delete watchlist".to_string(),
    )
}

/// `delete_watchlist`: reads the watchlist (for the dialog text), asks for native
/// confirmation, then `DELETE /v1/watchlists/{id}`. The safe button → `cancelled_by_user`
/// and nothing is sent.
pub async fn delete_watchlist_service(
    api: &dyn ClearStreetApi,
    dialog: Arc<dyn ConfirmDialog>,
    id: &str,
) -> Result<(), AppError> {
    let id = id_segment("id", id)?;
    let detail = fetch_watchlist(api, id).await?;
    let (title, message, safe, confirm) = delete_dialog_copy(&detail);
    let confirmed =
        tokio::task::spawn_blocking(move || dialog.confirm(&title, &message, &safe, &confirm))
            .await
            .map_err(|e| AppError::internal(format!("Background task failed: {e}")))?;
    if !confirmed {
        return Err(AppError::cancelled_by_user());
    }
    let env = api
        .send_json(
            Method::DELETE,
            &format!("/v1/watchlists/{id}"),
            None,
            None,
            WRITE_TIMEOUT,
        )
        .await?;
    check(env, "ClearStreet couldn't delete that watchlist.")?;
    Ok(())
}

/// `POST /v1/watchlists/{id}/items` with `instrument_id` = a UUID, ticker or OSI symbol,
/// sent exactly as given (never trimmed: OSI symbols have significant spaces).
pub async fn add_watchlist_item_service(
    api: &dyn ClearStreetApi,
    watchlist_id: &str,
    instrument_id_or_symbol: &str,
) -> Result<(), AppError> {
    let watchlist_id = id_segment("watchlistId", watchlist_id)?;
    if instrument_id_or_symbol.trim().is_empty() {
        return Err(invalid("instrumentIdOrSymbol", "Choose a symbol."));
    }
    if instrument_id_or_symbol.len() > MAX_SYMBOL_LEN {
        return Err(invalid(
            "instrumentIdOrSymbol",
            "That isn't a valid symbol.",
        ));
    }
    let env = api
        .send_json(
            Method::POST,
            &format!("/v1/watchlists/{watchlist_id}/items"),
            Some(json!({ "instrument_id": instrument_id_or_symbol })),
            None,
            WRITE_TIMEOUT,
        )
        .await?;
    check(env, "That symbol is already in this watchlist.")?;
    Ok(())
}

/// `DELETE /v1/watchlists/{id}/items/{item_id}`. No confirmation: removing a symbol is
/// easy to undo by adding it again.
pub async fn remove_watchlist_item_service(
    api: &dyn ClearStreetApi,
    watchlist_id: &str,
    item_id: &str,
) -> Result<(), AppError> {
    let watchlist_id = id_segment("watchlistId", watchlist_id)?;
    let item_id = id_segment("itemId", item_id)?;
    let env = api
        .send_json(
            Method::DELETE,
            &format!("/v1/watchlists/{watchlist_id}/items/{item_id}"),
            None,
            None,
            WRITE_TIMEOUT,
        )
        .await?;
    check(env, "ClearStreet couldn't remove that symbol.")?;
    Ok(())
}

#[tauri::command]
pub async fn list_watchlists(state: State<'_, AppState>) -> Result<Vec<WatchlistEntry>, AppError> {
    fetch_watchlists(state.api.as_ref()).await
}

#[tauri::command]
pub async fn get_watchlist(
    id: String,
    state: State<'_, AppState>,
) -> Result<WatchlistDetail, AppError> {
    fetch_watchlist(state.api.as_ref(), &id).await
}

#[tauri::command]
pub async fn create_watchlist(
    name: String,
    state: State<'_, AppState>,
) -> Result<WatchlistEntry, AppError> {
    create_watchlist_service(state.api.as_ref(), &name).await
}

#[tauri::command]
pub async fn delete_watchlist(id: String, state: State<'_, AppState>) -> Result<(), AppError> {
    delete_watchlist_service(state.api.as_ref(), state.dialog.clone(), &id).await
}

#[tauri::command]
pub async fn add_watchlist_item(
    watchlist_id: String,
    instrument_id_or_symbol: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    add_watchlist_item_service(state.api.as_ref(), &watchlist_id, &instrument_id_or_symbol).await
}

#[tauri::command]
pub async fn remove_watchlist_item(
    watchlist_id: String,
    item_id: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    remove_watchlist_item_service(state.api.as_ref(), &watchlist_id, &item_id).await
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use async_trait::async_trait;

    use super::*;
    use crate::clearstreet::envelope::{ApiError, ResponseMetadata};
    use crate::commands::accounts::tests::fixture;
    use crate::error::ErrorKind;
    use crate::safety::TradingGuard;
    use crate::safety::dialog::fake::FakeDialog;

    const WL: &str = "550e8400-e29b-41d4-a716-446655440000";
    const ITEM: &str = "660e8400-e29b-41d4-a716-446655440001";

    type Get = (String, Vec<(String, String)>);

    #[derive(Debug, Clone, PartialEq)]
    struct Sent {
        method: Method,
        path: String,
        body: Option<Value>,
        guarded: bool,
        timeout: Duration,
    }

    /// GETs answer from `get_reply`; sends answer from `send_reply`. Records everything.
    struct FakeApi {
        get_reply: Result<(Option<Value>, Option<String>), AppError>,
        send_reply: Result<(u16, Option<Value>, Option<ApiError>), AppError>,
        gets: Mutex<Vec<Get>>,
        sent: Mutex<Vec<Sent>>,
    }

    impl FakeApi {
        fn new() -> Self {
            Self {
                get_reply: Ok((None, None)),
                send_reply: Ok((200, Some(Value::Null), None)),
                gets: Mutex::new(vec![]),
                sent: Mutex::new(vec![]),
            }
        }
        fn get(mut self, data: Value) -> Self {
            self.get_reply = Ok((Some(data), None));
            self
        }
        fn get_err(mut self, e: AppError) -> Self {
            self.get_reply = Err(e);
            self
        }
        fn send(mut self, status: u16, data: Option<Value>) -> Self {
            self.send_reply = Ok((status, data, None));
            self
        }
        fn send_api_error(mut self, status: u16, message: &str) -> Self {
            self.send_reply = Ok((
                status,
                None,
                Some(ApiError {
                    code: i32::from(status),
                    message: message.to_string(),
                    details: None,
                }),
            ));
            self
        }
        fn send_err(mut self, e: AppError) -> Self {
            self.send_reply = Err(e);
            self
        }
        fn sent(&self) -> Vec<Sent> {
            self.sent.lock().expect("lock").clone()
        }
        fn gets(&self) -> Vec<Get> {
            self.gets.lock().expect("lock").clone()
        }
    }

    fn meta() -> ResponseMetadata {
        ResponseMetadata {
            request_id: "req-1".to_string(),
            ..ResponseMetadata::default()
        }
    }

    #[async_trait]
    impl ClearStreetApi for FakeApi {
        async fn get_json(
            &self,
            path: &str,
            query: &[(&str, String)],
        ) -> Result<Envelope<Value>, AppError> {
            self.gets.lock().expect("lock").push((
                path.to_string(),
                query
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.clone()))
                    .collect(),
            ));
            let (data, next) = self.get_reply.clone()?;
            let mut metadata = meta();
            metadata.next_page_token = next;
            Ok(Envelope {
                data,
                error: None,
                metadata,
                http_status: 200,
            })
        }

        async fn send_json(
            &self,
            method: Method,
            path: &str,
            body: Option<Value>,
            guard: Option<&TradingGuard<'_>>,
            timeout: Duration,
        ) -> Result<Envelope<Value>, AppError> {
            self.sent.lock().expect("lock").push(Sent {
                method,
                path: path.to_string(),
                body,
                guarded: guard.is_some(),
                timeout,
            });
            let (http_status, data, error) = self.send_reply.clone()?;
            Ok(Envelope {
                data,
                error,
                metadata: meta(),
                http_status,
            })
        }
    }

    #[tokio::test]
    async fn list_reads_all_watchlists() {
        let api = FakeApi::new().get(fixture("watchlists", "WatchlistList"));
        let lists = fetch_watchlists(&api).await.expect("lists");
        assert_eq!(lists.len(), 2);
        assert_eq!(lists[0].name, "Tech Stocks");
        let gets = api.gets();
        assert_eq!(gets[0].0, "/v1/watchlists");
        assert_eq!(
            gets[0].1,
            vec![("page_size".to_string(), "1000".to_string())]
        );
    }

    #[tokio::test]
    async fn list_propagates_errors() {
        let api = FakeApi::new().get_err(AppError::server());
        let err = fetch_watchlists(&api).await.expect_err("fails");
        assert_eq!(err.kind, ErrorKind::Server);
    }

    #[tokio::test]
    async fn get_returns_detail_with_items() {
        let api = FakeApi::new().get(fixture("watchlist", "WatchlistWithItems"));
        let detail = fetch_watchlist(&api, WL).await.expect("detail");
        assert_eq!(detail.name, "Tech Stocks");
        assert_eq!(detail.items.len(), 1);
        assert_eq!(
            detail.items[0]
                .instrument
                .as_ref()
                .map(|i| i.symbol.as_str()),
            Some("AAPL")
        );
        assert_eq!(api.gets()[0].0, format!("/v1/watchlists/{WL}"));
    }

    #[tokio::test]
    async fn get_rejects_bad_ids_without_calling_the_api() {
        let api = FakeApi::new().get(json!({}));
        for bad in ["", "../accounts", "abc def", "x/y", &"a".repeat(65)] {
            let err = fetch_watchlist(&api, bad).await.expect_err("invalid");
            assert_eq!(err.kind, ErrorKind::Validation, "{bad:?}");
        }
        assert!(api.gets().is_empty());
    }

    #[tokio::test]
    async fn get_errors_when_data_is_missing() {
        let api = FakeApi::new().get(Value::Null);
        let err = fetch_watchlist(&api, WL).await.expect_err("no data");
        assert_eq!(err.kind, ErrorKind::Api);
    }

    #[tokio::test]
    async fn create_posts_trimmed_name_unguarded_and_returns_entry() {
        let api = FakeApi::new().send(
            200,
            Some(json!({
                "created_at": "2025-01-23T12:00:00Z",
                "id": "770e8400-e29b-41d4-a716-446655440002",
                "name": "Growth Stocks"
            })),
        );
        let entry = create_watchlist_service(&api, "  Growth Stocks ")
            .await
            .expect("created");
        assert_eq!(entry.name, "Growth Stocks");
        let sent = api.sent();
        assert_eq!(sent.len(), 1, "never retried");
        assert_eq!(sent[0].method, Method::POST);
        assert_eq!(sent[0].path, "/v1/watchlists");
        assert_eq!(sent[0].body, Some(json!({ "name": "Growth Stocks" })));
        assert!(!sent[0].guarded);
        assert_eq!(sent[0].timeout, WRITE_TIMEOUT);
    }

    #[tokio::test]
    async fn create_validates_name() {
        let api = FakeApi::new();
        for bad in ["", "   ", &"n".repeat(65)] {
            let err = create_watchlist_service(&api, bad)
                .await
                .expect_err("invalid");
            assert_eq!(err.kind, ErrorKind::Validation);
            assert!(err.details.expect("details").contains_key("name"));
        }
        assert!(api.sent().is_empty());
    }

    #[tokio::test]
    async fn create_maps_409_and_other_4xx() {
        let api = FakeApi::new().send_api_error(409, "Resource already exists");
        let err = create_watchlist_service(&api, "Tech")
            .await
            .expect_err("409");
        assert_eq!(err.kind, ErrorKind::Api);
        assert_eq!(err.message, "A watchlist with that name already exists.");
        assert_eq!(err.request_id.as_deref(), Some("req-1"));

        let api = FakeApi::new().send_api_error(400, "Bad name");
        let err = create_watchlist_service(&api, "Tech")
            .await
            .expect_err("400");
        assert_eq!(err.message, "Bad name");
    }

    #[tokio::test]
    async fn create_propagates_transport_errors_once() {
        let api = FakeApi::new().send_err(AppError::network("timed out"));
        let err = create_watchlist_service(&api, "Tech")
            .await
            .expect_err("network");
        assert_eq!(err.kind, ErrorKind::Network);
        assert_eq!(api.sent().len(), 1, "never retried");
    }

    #[tokio::test]
    async fn delete_needs_the_confirm_button() {
        let api = FakeApi::new().get(fixture("watchlist", "WatchlistWithItems"));
        let dialog = Arc::new(FakeDialog::answers([false]));
        let err = delete_watchlist_service(&api, dialog.clone(), WL)
            .await
            .expect_err("cancelled");
        assert_eq!(err.kind, ErrorKind::CancelledByUser);
        assert!(api.sent().is_empty(), "nothing sent when cancelled");
        let shown = dialog.shown.lock().expect("lock").clone();
        assert_eq!(shown[0].0, "Delete watchlist \u{201c}Tech Stocks\u{201d}?");
        assert_eq!(shown[0].1, "It has 1 symbol. Deleting it can't be undone.");
    }

    #[tokio::test]
    async fn delete_sends_delete_after_confirm() {
        let api = FakeApi::new().get(fixture("watchlist", "WatchlistWithItems"));
        let dialog = Arc::new(FakeDialog::answers([true]));
        delete_watchlist_service(&api, dialog, WL)
            .await
            .expect("deleted");
        let sent = api.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].method, Method::DELETE);
        assert_eq!(sent[0].path, format!("/v1/watchlists/{WL}"));
        assert_eq!(sent[0].body, None);
    }

    #[tokio::test]
    async fn delete_surfaces_404_and_skips_dialog_for_bad_id() {
        let api = FakeApi::new()
            .get(fixture("watchlist", "WatchlistWithItems"))
            .send_api_error(404, "Watchlist not found");
        let dialog = Arc::new(FakeDialog::answers([true]));
        let err = delete_watchlist_service(&api, dialog, WL)
            .await
            .expect_err("404");
        assert_eq!(err.message, "Watchlist not found");
        assert!(err.is_not_found());

        let api = FakeApi::new();
        let dialog = Arc::new(FakeDialog::answers([true]));
        let err = delete_watchlist_service(&api, dialog.clone(), "../x")
            .await
            .expect_err("invalid");
        assert_eq!(err.kind, ErrorKind::Validation);
        assert!(dialog.shown.lock().expect("lock").is_empty());
    }

    #[test]
    fn delete_copy_pluralises() {
        let mut detail: WatchlistDetail =
            serde_json::from_value(fixture("watchlist", "WatchlistWithItems")).expect("detail");
        detail.items.clear();
        assert_eq!(
            delete_dialog_copy(&detail).1,
            "It has 0 symbols. Deleting it can't be undone."
        );
    }

    #[tokio::test]
    async fn add_sends_osi_symbol_exactly() {
        let api = FakeApi::new().send(200, Some(json!({ "item_id": ITEM })));
        add_watchlist_item_service(&api, WL, "TSLA  270115C00250000")
            .await
            .expect("added");
        let sent = api.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].method, Method::POST);
        assert_eq!(sent[0].path, format!("/v1/watchlists/{WL}/items"));
        assert_eq!(
            sent[0].body,
            Some(json!({ "instrument_id": "TSLA  270115C00250000" }))
        );
        assert!(!sent[0].guarded);
    }

    #[tokio::test]
    async fn add_validates_and_maps_conflict() {
        let api = FakeApi::new();
        for (wl, sym, field) in [
            ("bad id", "AAPL", "watchlistId"),
            (WL, "  ", "instrumentIdOrSymbol"),
            (WL, &"A".repeat(65), "instrumentIdOrSymbol"),
        ] {
            let err = add_watchlist_item_service(&api, wl, sym)
                .await
                .expect_err("invalid");
            assert!(err.details.expect("details").contains_key(field), "{field}");
        }
        assert!(api.sent().is_empty());

        let api = FakeApi::new().send_api_error(409, "Instrument already exists in watchlist");
        let err = add_watchlist_item_service(&api, WL, "AAPL")
            .await
            .expect_err("409");
        assert_eq!(err.message, "That symbol is already in this watchlist.");

        let api = FakeApi::new().send_api_error(404, "Instrument not found: NOPE");
        let err = add_watchlist_item_service(&api, WL, "NOPE")
            .await
            .expect_err("404");
        assert_eq!(err.message, "Instrument not found: NOPE");
    }

    #[tokio::test]
    async fn remove_sends_delete_for_the_item() {
        let api = FakeApi::new();
        remove_watchlist_item_service(&api, WL, ITEM)
            .await
            .expect("removed");
        let sent = api.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].method, Method::DELETE);
        assert_eq!(sent[0].path, format!("/v1/watchlists/{WL}/items/{ITEM}"));
    }

    #[tokio::test]
    async fn remove_validates_ids_and_surfaces_errors() {
        let api = FakeApi::new();
        let err = remove_watchlist_item_service(&api, WL, "../../orders")
            .await
            .expect_err("invalid");
        assert!(err.details.expect("details").contains_key("itemId"));
        assert!(api.sent().is_empty());

        let api = FakeApi::new().send_api_error(404, "Watchlist item not found");
        let err = remove_watchlist_item_service(&api, WL, ITEM)
            .await
            .expect_err("404");
        assert_eq!(err.kind, ErrorKind::Api);
        assert_eq!(err.request_id.as_deref(), Some("req-1"));
    }
}
