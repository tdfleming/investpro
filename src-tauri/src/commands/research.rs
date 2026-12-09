//! `commands/research.rs` group (docs/IPC.md): research views (P6-01), news and opening
//! news links in the system browser (P6-02). All read-only; nothing here touches orders.

use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt as _;

use crate::error::AppError;
use crate::research::{self, NewsItem, NewsParams, Page, Research};
use crate::state::AppState;

/// `get_research(instrumentId, kind, pageToken?)`.
#[tauri::command]
pub async fn get_research(
    instrument_id: String,
    kind: String,
    page_token: Option<String>,
    state: State<'_, AppState>,
) -> Result<Research, AppError> {
    research::fetch_research(
        state.api.as_ref(),
        &instrument_id,
        &kind,
        page_token.as_deref(),
    )
    .await
}

/// `get_news(params)`.
#[tauri::command]
pub async fn get_news(
    params: Option<NewsParams>,
    state: State<'_, AppState>,
) -> Result<Page<NewsItem>, AppError> {
    research::fetch_news(
        state.api.as_ref(),
        &state.news_links,
        &params.unwrap_or_default(),
    )
    .await
}

/// `open_news_link(url)`: opens a link `get_news` returned recently in the system browser
/// (http/https only). The webview has no opener permission; only Rust opens URLs.
#[tauri::command]
pub fn open_news_link(
    url: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    let url = research::check_news_link(&state.news_links, &url)?;
    app.opener().open_url(url, None::<&str>).map_err(|e| {
        tracing::warn!(error = %e, "couldn't open the system browser");
        AppError::internal("Couldn't open your browser. Try again.")
    })
}
