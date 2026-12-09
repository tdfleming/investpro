//! `commands/screeners.rs` group (docs/IPC.md, tasks P5-01, P5-02). Screeners and saved
//! screeners live on ClearStreet; every command is a thin wrapper over a service function
//! below, which tests drive with a fake `ClearStreetApi`.
//!
//! - The catalog is cached in memory for 24 h ([`CatalogCache`]).
//! - Requests are checked against the catalog before anything is sent (Rust is
//!   authoritative; the builder's checks are only for feedback). Field errors come back
//!   as `validation` with `details` keyed `filters.<i>`, `sorts.<i>`, `columns.<i>`,
//!   `name` or `pageSize`.
//! - Filter literals are always sent as strings (see `models/screener.rs`).
//! - `POST /v1/screener` is a search, but like every POST it goes through `send_json` and
//!   is never retried. None of these endpoints change orders.

use std::collections::BTreeMap;
use std::str::FromStr;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use chrono::NaiveDate;
use reqwest::Method;
use rust_decimal::Decimal;
use serde_json::Value;
use tauri::State;
use tokio::sync::Mutex;

use crate::clearstreet::ClearStreetApi;
use crate::clearstreet::envelope::Envelope;
use crate::clearstreet::models::{
    Catalog, CreateScreenerRequest, FieldRef, PatchScreenerRequest, ScreenerEntry, ScreenerPage,
    ScreenerRow, ScreenerSearchRequest, SearchFilter, SortSpec,
};
use crate::commands::watchlists::id_segment;
use crate::error::AppError;
use crate::safety::dialog::ConfirmDialog;
use crate::state::AppState;

/// How long a fetched catalog is reused (IPC.md: "cache 24 h in memory").
pub const CATALOG_TTL: Duration = Duration::from_secs(24 * 60 * 60);
/// Timeout for the search and the saved-screener writes. Not orders.
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(15);
/// Rows per page when the UI doesn't say.
pub const DEFAULT_PAGE_SIZE: u32 = 100;
/// Largest page we ask for (the spec sets only a minimum of 1).
pub const MAX_PAGE_SIZE: u32 = 500;
/// Limits that keep a request readable; the spec sets none.
pub const MAX_FILTERS: usize = 50;
pub const MAX_SORTS: usize = 5;
pub const MAX_COLUMNS: usize = 60;
pub const MAX_NAME_LEN: usize = 64;
const MAX_LITERAL_LEN: usize = 256;
const MAX_FIELD_NAME_LEN: usize = 64;
const MAX_OP_ARGS: usize = 4;
const MAX_TOKEN_LEN: usize = 512;

// ---- Catalog cache ---------------------------------------------------------------------

/// The catalog and when it was fetched. One fetch at a time (the lock is held across the
/// request), so opening the screener twice doesn't fetch twice.
#[derive(Default)]
pub struct CatalogCache {
    inner: Mutex<Option<(Instant, Arc<Catalog>)>>,
}

impl CatalogCache {
    /// The cached catalog if it is younger than [`CATALOG_TTL`] at `now`, else a fresh one.
    /// A failed fetch keeps nothing (the next call tries again).
    pub async fn get(
        &self,
        api: &dyn ClearStreetApi,
        now: Instant,
    ) -> Result<Arc<Catalog>, AppError> {
        let mut slot = self.inner.lock().await;
        if let Some((at, catalog)) = slot.as_ref()
            && now.saturating_duration_since(*at) < CATALOG_TTL
        {
            return Ok(catalog.clone());
        }
        let catalog = Arc::new(fetch_catalog(api).await?);
        *slot = Some((now, catalog.clone()));
        Ok(catalog)
    }
}

/// Process-wide cache used by the commands (the catalog is the same for every account).
static CATALOG: LazyLock<CatalogCache> = LazyLock::new(CatalogCache::default);

/// `GET /v1/screener/catalog`, made consistent (see `Catalog::normalise`).
pub async fn fetch_catalog(api: &dyn ClearStreetApi) -> Result<Catalog, AppError> {
    let env = api.get_json("/v1/screener/catalog", &[]).await?;
    let request_id = env.request_id().map(str::to_string);
    let mut catalog: Catalog = match env.data {
        Some(data) if !data.is_null() => serde_json::from_value(data)?,
        _ => {
            return Err(AppError::api(
                "ClearStreet didn't return the screener catalog.",
            ));
        }
    };
    let dropped = catalog.normalise();
    if dropped > 0 {
        tracing::warn!(dropped, request_id = ?request_id, "screener catalog had inconsistent fields");
    }
    let unfilterable = value_types_without_operators(&catalog);
    if !unfilterable.is_empty() {
        // Strict rule (check_filter): these types can't be filtered at all.
        tracing::warn!(
            value_types = ?unfilterable,
            request_id = ?request_id,
            "screener catalog lists no operators for some value types; their fields can't be filtered"
        );
    }
    Ok(catalog)
}

/// Value types (from `enums.value_type` and the field kinds) with no
/// `operators_by_value_type` entry: fields of these types can't be filtered.
pub fn value_types_without_operators(catalog: &Catalog) -> Vec<String> {
    let mut types: std::collections::BTreeSet<&str> = catalog
        .enums
        .value_type
        .iter()
        .map(String::as_str)
        .collect();
    types.extend(catalog.kinds.iter().map(|k| k.value_type.as_str()));
    types
        .into_iter()
        .filter(|t| !catalog.operators_by_value_type.contains_key(*t))
        .map(String::from)
        .collect()
}

// ---- Validation --------------------------------------------------------------------------

fn invalid(field: &str, message: &str) -> AppError {
    let mut details = BTreeMap::new();
    details.insert(field.to_string(), message.to_string());
    AppError::validation(details)
}

/// How many `right` values an operator takes (catalog `rules.operators`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arity {
    None,
    One,
    Two,
    OneOrMore,
}

/// Arity of the operators this app knows; `None` for an unknown one (refused: we can't
/// tell how many values it needs).
pub fn operator_arity(op: &str) -> Option<Arity> {
    Some(match op {
        "IS_NULL" | "IS_NOT_NULL" => Arity::None,
        "BETWEEN" | "NOT_BETWEEN" => Arity::Two,
        "ONE_OF" => Arity::OneOrMore,
        "LESS_THAN" | "LESS_OR_EQUAL" | "GREATER_THAN" | "GREATER_OR_EQUAL" | "EQUAL" | "REGEX"
        | "BEGINS_WITH" | "ENDS_WITH" | "CONTAINS" => Arity::One,
        _ => return None,
    })
}

/// Text operators compare strings even on other fields; their literal isn't a number.
fn is_text_operator(op: &str) -> bool {
    matches!(op, "REGEX" | "BEGINS_WITH" | "ENDS_WITH" | "CONTAINS")
}

fn field_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_FIELD_NAME_LEN
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Checks a field reference against the catalog. Returns a user-facing message.
fn check_field_ref(catalog: &Catalog, r: &FieldRef) -> Result<(), String> {
    if !field_name_ok(&r.name) {
        return Err("That isn't a valid field.".to_string());
    }
    let Some(field) = catalog.field(&r.name) else {
        return Err(format!("{} isn't a screener field.", r.name));
    };
    if r.period.is_some() && r.lookback.is_some() {
        return Err(format!(
            "{} takes a period or a lookback, not both.",
            field.display_name
        ));
    }
    if r.period.is_none() && r.lookback.is_none() {
        // A bare name is always valid (catalog `rules.defaults`).
        return Ok(());
    }
    let offered = field
        .kind
        .combinations
        .iter()
        .any(|c| c.period == r.period && c.lookback == r.lookback);
    if offered {
        Ok(())
    } else {
        Err(format!(
            "That period isn't available for {}.",
            field.display_name
        ))
    }
}

/// A plain decimal (`-12`, `0.5`, `1000000000`): optional `-`, digits, at most one `.`.
/// No exponents, spaces or grouping, so the text sent is exactly what was typed.
fn plain_decimal(text: &str) -> Option<Decimal> {
    let body = text.strip_prefix('-').unwrap_or(text);
    let mut parts = body.splitn(2, '.');
    let int = parts.next().unwrap_or("");
    let frac = parts.next();
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    let ok = digits(int) && frac.is_none_or(|f| !f.is_empty() && digits(f)) && !int.is_empty();
    if ok {
        Decimal::from_str(text).ok()
    } else {
        None
    }
}

/// Checks one literal for a field of `value_type` under operator `op`.
fn check_literal(value_type: &str, op: &str, text: &str) -> Result<(), String> {
    if text.is_empty() {
        return Err("Enter a value.".to_string());
    }
    if text.chars().count() > MAX_LITERAL_LEN {
        return Err("That value is too long.".to_string());
    }
    if is_text_operator(op) {
        return Ok(());
    }
    match value_type {
        "DECIMAL" => match plain_decimal(text) {
            Some(_) => Ok(()),
            None => Err("Enter a number.".to_string()),
        },
        "INTEGER" => match plain_decimal(text) {
            Some(d) if d.fract().is_zero() => Ok(()),
            _ => Err("Enter a whole number.".to_string()),
        },
        "DATE" => match NaiveDate::parse_from_str(text, "%Y-%m-%d") {
            Ok(_) => Ok(()),
            Err(_) => Err("Enter a date (YYYY-MM-DD).".to_string()),
        },
        _ => Ok(()),
    }
}

/// Checks one filter against the catalog (operators per value type, value counts, literal
/// shapes, variable names). Returns a user-facing message for the first problem.
pub fn check_filter(catalog: &Catalog, f: &SearchFilter) -> Result<(), String> {
    check_field_ref(catalog, &f.left)?;
    let Some(field) = catalog.field(&f.left.name) else {
        return Err(format!("{} isn't a screener field.", f.left.name));
    };
    let value_type = field.kind.value_type.as_str();
    let (op, right) = match (&f.op, &f.right) {
        // Unenabled filter: kept for save/load, skipped by the search.
        (None, None) => return Ok(()),
        (None, Some(_)) => return Err("Choose an operator.".to_string()),
        (Some(op), right) => (op, right.as_deref().unwrap_or(&[])),
    };
    let Some(arity) = operator_arity(&op.name) else {
        return Err(format!("The operator {} isn't supported.", op.name));
    };
    // The catalog is the list of valid operators per value type: a type it lists none
    // for can't be filtered (never "anything goes").
    let Some(allowed) = catalog.operators_by_value_type.get(value_type) else {
        return Err(format!("{} can't be filtered.", field.display_name));
    };
    if !allowed.iter().any(|a| a == &op.name) {
        return Err(format!(
            "{} can't be used with {}.",
            op_label(&op.name),
            field.display_name
        ));
    }
    if op.args.len() > MAX_OP_ARGS
        || op
            .args
            .iter()
            .any(|a| a.is_empty() || !a.bytes().all(|b| b.is_ascii_uppercase() || b == b'_'))
    {
        return Err("Those operator options aren't valid.".to_string());
    }
    let count_ok = match arity {
        Arity::None => right.is_empty(),
        Arity::One => right.len() == 1,
        Arity::Two => right.len() == 2,
        Arity::OneOrMore => !right.is_empty() && right.len() <= MAX_FILTERS,
    };
    if !count_ok {
        return Err(match arity {
            Arity::None => "This operator takes no value.",
            Arity::One => "Enter one value.",
            Arity::Two => "Enter two values.",
            Arity::OneOrMore => "Enter at least one value.",
        }
        .to_string());
    }
    // IS_NULL / IS_NOT_NULL with `right: []` passes; `sanitise_filters` drops the `[]`
    // (the spec says omit `right`).
    for v in right {
        match (&v.value, &v.variable) {
            (Some(text), None) => check_literal(value_type, &op.name, text)?,
            (None, Some(var)) => {
                if var.period.is_some() && var.lookback.is_some() {
                    return Err("A variable takes a period or a lookback, not both.".to_string());
                }
                if let Some(m) = &var.modifier
                    && !catalog.enums.modifier_op.iter().any(|op| op == &m.name)
                {
                    return Err("That date or value shift isn't supported.".to_string());
                }
                if !catalog.is_builtin_variable(&var.name) {
                    check_field_ref(
                        catalog,
                        &FieldRef {
                            name: var.name.clone(),
                            period: var.period.clone(),
                            lookback: var.lookback.clone(),
                            value_type: None,
                        },
                    )?;
                }
            }
            _ => return Err("Enter a value.".to_string()),
        }
    }
    Ok(())
}

/// Label for messages (`GREATER_OR_EQUAL` → `At least`), the same words as the builder's
/// operator select (src/features/screener/model.ts `OPERATORS`).
fn op_label(op: &str) -> &str {
    match op {
        "LESS_THAN" => "Less than",
        "LESS_OR_EQUAL" => "At most",
        "GREATER_THAN" => "Greater than",
        "GREATER_OR_EQUAL" => "At least",
        "EQUAL" => "Equals",
        "BETWEEN" => "Between",
        "NOT_BETWEEN" => "Not between",
        "ONE_OF" => "One of",
        "REGEX" => "Matches pattern",
        "BEGINS_WITH" => "Begins with",
        "ENDS_WITH" => "Ends with",
        "CONTAINS" => "Contains",
        "IS_NULL" => "Is empty",
        "IS_NOT_NULL" => "Is not empty",
        other => other,
    }
}

/// Collects field errors for filters, sorts and columns into `details`.
pub fn check_parts(
    catalog: &Catalog,
    filters: Option<&[SearchFilter]>,
    sorts: Option<&[SortSpec]>,
    columns: Option<&[FieldRef]>,
    details: &mut BTreeMap<String, String>,
) {
    if let Some(filters) = filters {
        if filters.len() > MAX_FILTERS {
            details.insert(
                "filters".into(),
                format!("Use at most {MAX_FILTERS} filters."),
            );
        }
        for (i, f) in filters.iter().enumerate().take(MAX_FILTERS) {
            if let Err(m) = check_filter(catalog, f) {
                details.insert(format!("filters.{i}"), m);
            }
        }
    }
    if let Some(sorts) = sorts {
        if sorts.len() > MAX_SORTS {
            details.insert("sorts".into(), format!("Use at most {MAX_SORTS} sorts."));
        }
        for (i, s) in sorts.iter().enumerate().take(MAX_SORTS) {
            let dir_ok = matches!(s.direction.as_deref(), None | Some("ASC") | Some("DESC"));
            let r = if dir_ok {
                check_field_ref(catalog, &s.field)
            } else {
                Err("Sort direction must be ascending or descending.".to_string())
            };
            if let Err(m) = r {
                details.insert(format!("sorts.{i}"), m);
            }
        }
    }
    if let Some(columns) = columns {
        if columns.len() > MAX_COLUMNS {
            details.insert(
                "columns".into(),
                format!("Use at most {MAX_COLUMNS} columns."),
            );
        }
        for (i, c) in columns.iter().enumerate().take(MAX_COLUMNS) {
            if let Err(m) = check_field_ref(catalog, c) {
                details.insert(format!("columns.{i}"), m);
            }
        }
    }
}

/// Drops response-only `value_type` from every reference and an empty `right` on
/// no-value operators, so what is sent matches the spec exactly.
fn sanitise_filters(filters: &[SearchFilter]) -> Vec<SearchFilter> {
    filters
        .iter()
        .map(|f| SearchFilter {
            left: f.left.for_request(),
            op: f.op.clone(),
            right: match (&f.op, &f.right) {
                (Some(op), _) if operator_arity(&op.name) == Some(Arity::None) => None,
                (_, right) => right.clone(),
            },
        })
        .collect()
}

fn sanitise_sorts(sorts: &[SortSpec]) -> Vec<SortSpec> {
    sorts
        .iter()
        .map(|s| SortSpec {
            field: s.field.for_request(),
            direction: s.direction.clone(),
        })
        .collect()
}

fn sanitise_columns(columns: &[FieldRef]) -> Vec<FieldRef> {
    columns.iter().map(FieldRef::for_request).collect()
}

fn check_name(name: &str) -> Result<String, AppError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(invalid("name", "Enter a name."));
    }
    if name.chars().count() > MAX_NAME_LEN {
        return Err(invalid("name", "Use at most 64 characters."));
    }
    Ok(name.to_string())
}

/// Turns a ClearStreet 4xx answer from `send_json` into an `api` error carrying its
/// message and request ID; passes 2xx through.
fn check(env: Envelope<Value>, fallback: &str) -> Result<Envelope<Value>, AppError> {
    if env.http_status < 400 {
        return Ok(env);
    }
    let message = env
        .error
        .as_ref()
        .map(|e| e.message.clone())
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| fallback.to_string());
    tracing::info!(
        status = env.http_status,
        request_id = ?env.request_id(),
        "screener request refused"
    );
    let err = AppError::api(message).with_http_status(env.http_status);
    Err(match env.request_id() {
        Some(id) => err.with_request_id(id),
        None => err,
    })
}

fn entry_from(env: Envelope<Value>, missing: &str) -> Result<ScreenerEntry, AppError> {
    match env.data {
        Some(data) if !data.is_null() => Ok(serde_json::from_value(data)?),
        _ => Err(AppError::api(missing.to_string())),
    }
}

// ---- Services ----------------------------------------------------------------------------

/// `run_screener`: validates against the catalog, then `POST /v1/screener` (one page).
pub async fn run_screener_service(
    api: &dyn ClearStreetApi,
    catalog: &Catalog,
    req: &ScreenerSearchRequest,
) -> Result<ScreenerPage, AppError> {
    let mut details = BTreeMap::new();
    check_parts(
        catalog,
        req.filters.as_deref(),
        req.sorts.as_deref(),
        req.columns.as_deref(),
        &mut details,
    );
    if let Some(size) = req.page_size
        && !(1..=MAX_PAGE_SIZE).contains(&size)
    {
        details.insert(
            "pageSize".into(),
            format!("Use a page size from 1 to {MAX_PAGE_SIZE}."),
        );
    }
    // The token goes in the JSON body (never a URL), so any printable non-space ASCII is
    // fine; only the length and character range are checked.
    if let Some(token) = &req.page_token
        && (token.is_empty()
            || token.len() > MAX_TOKEN_LEN
            || !token.bytes().all(|b| b.is_ascii_graphic()))
    {
        details.insert("pageToken".into(), "That page token isn't valid.".into());
    }
    if !details.is_empty() {
        return Err(AppError::validation(details));
    }
    let body = ScreenerSearchRequest {
        filters: req.filters.as_deref().map(sanitise_filters),
        sorts: req.sorts.as_deref().map(sanitise_sorts),
        columns: req.columns.as_deref().map(sanitise_columns),
        // `page_size` is ignored with a token (spec PaginationParams); send one or the other.
        page_size: if req.page_token.is_some() {
            None
        } else {
            Some(req.page_size.unwrap_or(DEFAULT_PAGE_SIZE))
        },
        page_token: req.page_token.clone(),
        sort_case_sensitive: req.sort_case_sensitive,
    };
    let env = api
        .send_json(
            Method::POST,
            "/v1/screener",
            Some(serde_json::to_value(&body)?),
            None,
            WRITE_TIMEOUT,
        )
        .await?;
    let env = check(env, "ClearStreet couldn't run that screener.")?;
    let rows: Vec<ScreenerRow> = match &env.data {
        Some(data) if !data.is_null() => serde_json::from_value(data.clone())?,
        _ => Vec::new(),
    };
    Ok(ScreenerPage {
        rows,
        next_page_token: env
            .metadata
            .next_page_token
            .clone()
            .filter(|t| !t.is_empty()),
        total_items: env.metadata.total_items,
    })
}

/// `GET /v1/saved-screeners` (not paginated in the spec).
pub async fn list_saved_screeners_service(
    api: &dyn ClearStreetApi,
) -> Result<Vec<ScreenerEntry>, AppError> {
    let env = api.get_json("/v1/saved-screeners", &[]).await?;
    match env.data {
        Some(data) if !data.is_null() => Ok(serde_json::from_value(data)?),
        _ => Ok(Vec::new()),
    }
}

/// `GET /v1/saved-screeners/{id}`.
pub async fn fetch_saved_screener(
    api: &dyn ClearStreetApi,
    id: &str,
) -> Result<ScreenerEntry, AppError> {
    let id = id_segment("id", id)?;
    let env = api
        .get_json(&format!("/v1/saved-screeners/{id}"), &[])
        .await?;
    entry_from(env, "ClearStreet didn't return that screener.")
}

/// `save_screener`: name trimmed (a label), parts checked, `POST /v1/saved-screeners`.
pub async fn save_screener_service(
    api: &dyn ClearStreetApi,
    catalog: &Catalog,
    req: &CreateScreenerRequest,
) -> Result<ScreenerEntry, AppError> {
    let mut details = BTreeMap::new();
    let name = match check_name(&req.name) {
        Ok(n) => Some(n),
        Err(e) => {
            details.extend(e.details.unwrap_or_default());
            None
        }
    };
    check_parts(
        catalog,
        Some(&req.filters),
        req.sorts.as_deref(),
        req.columns.as_deref(),
        &mut details,
    );
    let Some(name) = name.filter(|_| details.is_empty()) else {
        return Err(AppError::validation(details));
    };
    let body = CreateScreenerRequest {
        name,
        filters: sanitise_filters(&req.filters),
        columns: req.columns.as_deref().map(sanitise_columns),
        sorts: req.sorts.as_deref().map(sanitise_sorts),
        shared: req.shared,
    };
    let env = api
        .send_json(
            Method::POST,
            "/v1/saved-screeners",
            Some(serde_json::to_value(&body)?),
            None,
            WRITE_TIMEOUT,
        )
        .await?;
    let env = check(env, "ClearStreet couldn't save that screener.")?;
    entry_from(env, "ClearStreet didn't return the saved screener.")
}

/// `update_saved_screener`: only the fields given are sent (`PATCH`); `[]` clears.
pub async fn update_saved_screener_service(
    api: &dyn ClearStreetApi,
    catalog: &Catalog,
    id: &str,
    req: &PatchScreenerRequest,
) -> Result<ScreenerEntry, AppError> {
    let id = id_segment("id", id)?;
    let mut details = BTreeMap::new();
    let name = match req.name.as_deref().map(check_name) {
        None => None,
        Some(Ok(n)) => Some(n),
        Some(Err(e)) => {
            details.extend(e.details.unwrap_or_default());
            None
        }
    };
    check_parts(
        catalog,
        req.filters.as_deref(),
        req.sorts.as_deref(),
        req.columns.as_deref(),
        &mut details,
    );
    if !details.is_empty() {
        return Err(AppError::validation(details));
    }
    let body = PatchScreenerRequest {
        name,
        filters: req.filters.as_deref().map(sanitise_filters),
        columns: req.columns.as_deref().map(sanitise_columns),
        sorts: req.sorts.as_deref().map(sanitise_sorts),
        shared: req.shared,
    };
    if body == PatchScreenerRequest::default() {
        return Err(invalid("changes", "Nothing changed."));
    }
    let env = api
        .send_json(
            Method::PATCH,
            &format!("/v1/saved-screeners/{id}"),
            Some(serde_json::to_value(&body)?),
            None,
            WRITE_TIMEOUT,
        )
        .await?;
    let env = check(env, "ClearStreet couldn't update that screener.")?;
    entry_from(env, "ClearStreet didn't return the updated screener.")
}

/// Dialog copy for deleting a saved screener: (title, message, safe, confirm).
pub fn delete_dialog_copy(entry: &ScreenerEntry) -> (String, String, String, String) {
    (
        format!("Delete screener \u{201c}{}\u{201d}?", entry.name),
        "Its filters will be gone. Deleting it can't be undone.".to_string(),
        "Keep screener".to_string(),
        "Delete screener".to_string(),
    )
}

/// `delete_saved_screener`: reads the screener (for the dialog), asks for native
/// confirmation, then `DELETE /v1/saved-screeners/{id}`. Safe button → `cancelled_by_user`.
pub async fn delete_saved_screener_service(
    api: &dyn ClearStreetApi,
    dialog: Arc<dyn ConfirmDialog>,
    id: &str,
) -> Result<(), AppError> {
    let id = id_segment("id", id)?;
    let entry = fetch_saved_screener(api, id).await?;
    let (title, message, safe, confirm) = delete_dialog_copy(&entry);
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
            &format!("/v1/saved-screeners/{id}"),
            None,
            None,
            WRITE_TIMEOUT,
        )
        .await?;
    check(env, "ClearStreet couldn't delete that screener.")?;
    Ok(())
}

// ---- Commands ----------------------------------------------------------------------------

#[tauri::command]
pub async fn get_screener_catalog(state: State<'_, AppState>) -> Result<Catalog, AppError> {
    let catalog = CATALOG.get(state.api.as_ref(), Instant::now()).await?;
    Ok(catalog.as_ref().clone())
}

#[tauri::command]
pub async fn run_screener(
    req: ScreenerSearchRequest,
    state: State<'_, AppState>,
) -> Result<ScreenerPage, AppError> {
    let catalog = CATALOG.get(state.api.as_ref(), Instant::now()).await?;
    run_screener_service(state.api.as_ref(), &catalog, &req).await
}

#[tauri::command]
pub async fn list_saved_screeners(
    state: State<'_, AppState>,
) -> Result<Vec<ScreenerEntry>, AppError> {
    list_saved_screeners_service(state.api.as_ref()).await
}

#[tauri::command]
pub async fn save_screener(
    req: CreateScreenerRequest,
    state: State<'_, AppState>,
) -> Result<ScreenerEntry, AppError> {
    let catalog = CATALOG.get(state.api.as_ref(), Instant::now()).await?;
    save_screener_service(state.api.as_ref(), &catalog, &req).await
}

#[tauri::command]
pub async fn update_saved_screener(
    id: String,
    req: PatchScreenerRequest,
    state: State<'_, AppState>,
) -> Result<ScreenerEntry, AppError> {
    let catalog = CATALOG.get(state.api.as_ref(), Instant::now()).await?;
    update_saved_screener_service(state.api.as_ref(), &catalog, &id, &req).await
}

#[tauri::command]
pub async fn delete_saved_screener(id: String, state: State<'_, AppState>) -> Result<(), AppError> {
    delete_saved_screener_service(state.api.as_ref(), state.dialog.clone(), &id).await
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex as StdMutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use async_trait::async_trait;
    use serde_json::json;

    use super::*;
    use crate::clearstreet::envelope::{ApiError, ResponseMetadata};
    use crate::clearstreet::models::FilterValue;
    use crate::commands::accounts::tests::fixture;
    use crate::error::ErrorKind;
    use crate::safety::TradingGuard;
    use crate::safety::dialog::fake::FakeDialog;

    const ID: &str = "a1b2c3d4-e5f6-7890-abcd-ef1234567890";

    #[derive(Debug, Clone)]
    struct Sent {
        method: Method,
        path: String,
        body: Option<Value>,
        guarded: bool,
        timeout: Duration,
    }

    type SendReply = (u16, Option<Value>, Option<ApiError>, ResponseMetadata);

    /// GETs answer by path; sends answer from `send_reply`. Records everything.
    struct FakeApi {
        gets: Vec<(String, Result<Value, AppError>)>,
        send_reply: Result<SendReply, AppError>,
        get_calls: StdMutex<Vec<String>>,
        sent: StdMutex<Vec<Sent>>,
    }

    fn meta() -> ResponseMetadata {
        ResponseMetadata {
            request_id: "req-1".to_string(),
            ..ResponseMetadata::default()
        }
    }

    impl FakeApi {
        fn new() -> Self {
            Self {
                gets: vec![],
                send_reply: Ok((200, Some(Value::Null), None, meta())),
                get_calls: StdMutex::new(vec![]),
                sent: StdMutex::new(vec![]),
            }
        }
        fn get(mut self, path: &str, data: Value) -> Self {
            self.gets.push((path.to_string(), Ok(data)));
            self
        }
        fn get_err(mut self, path: &str, e: AppError) -> Self {
            self.gets.push((path.to_string(), Err(e)));
            self
        }
        fn send(mut self, status: u16, data: Value) -> Self {
            self.send_reply = Ok((status, Some(data), None, meta()));
            self
        }
        fn send_page(mut self, data: Value, next: Option<&str>, total: Option<i64>) -> Self {
            let mut m = meta();
            m.next_page_token = next.map(str::to_string);
            m.total_items = total;
            self.send_reply = Ok((200, Some(data), None, m));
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
                meta(),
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
        fn get_calls(&self) -> Vec<String> {
            self.get_calls.lock().expect("lock").clone()
        }
    }

    #[async_trait]
    impl ClearStreetApi for FakeApi {
        async fn get_json(
            &self,
            path: &str,
            _query: &[(&str, String)],
        ) -> Result<Envelope<Value>, AppError> {
            self.get_calls.lock().expect("lock").push(path.to_string());
            let data = self
                .gets
                .iter()
                .find(|(p, _)| p == path)
                .map(|(_, r)| r.clone())
                .unwrap_or_else(|| Err(AppError::api(format!("no route {path}"))))?;
            Ok(Envelope {
                data: Some(data),
                error: None,
                metadata: meta(),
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
            let (http_status, data, error, metadata) = self.send_reply.clone()?;
            Ok(Envelope {
                data,
                error,
                metadata,
                http_status,
            })
        }
    }

    /// A catalog with one field per value type, built like the spec's.
    fn catalog() -> Catalog {
        let mut c: Catalog = serde_json::from_value(json!({
            "default_response_fields": ["market_cap"],
            "enums": { "builtin_variable": ["today", "start_of_year"], "modifier_op": ["ADD", "SUBTRACT"] },
            "fields": {
                "name": ["symbol", "market_cap", "volume", "change_pct", "eps", "consensus_rating", "next_earnings_date"],
                "display_name": ["Symbol", "Market Cap", "Volume", "Change %", "EPS", "Consensus Rating", "Next Earnings"],
                "description": ["", "", "", "", "", "", ""],
                "kind": [0, 1, 2, 3, 4, 5, 6]
            },
            "kinds": [
                { "category": "PROFILE", "format": "NONE", "value_type": "STRING", "combinations": [{}], "default_combination": {} },
                { "category": "VALUATION", "format": "CURRENCY", "value_type": "DECIMAL", "combinations": [{}], "default_combination": {} },
                { "category": "MARKET_DATA", "format": "COUNT", "value_type": "INTEGER", "combinations": [{}], "default_combination": {} },
                { "category": "MARKET_DATA", "format": "PERCENT", "value_type": "DECIMAL",
                  "combinations": [{ "lookback": "ONE_DAY" }, { "lookback": "ONE_WEEK" }], "default_combination": { "lookback": "ONE_DAY" } },
                { "category": "FINANCIALS", "format": "CURRENCY", "value_type": "DECIMAL",
                  "combinations": [{ "period": "QUARTER" }, { "period": "TRAILING_TWELVE_MONTHS" }], "default_combination": { "period": "TRAILING_TWELVE_MONTHS" } },
                { "category": "ANALYST", "format": "NONE", "value_type": "ANALYST_RATING", "combinations": [{}], "default_combination": {} },
                { "category": "EVENTS", "format": "NONE", "value_type": "DATE", "combinations": [{}], "default_combination": {} }
            ],
            "operators_by_value_type": {
                "DECIMAL": ["LESS_THAN", "LESS_OR_EQUAL", "GREATER_THAN", "GREATER_OR_EQUAL", "EQUAL", "BETWEEN", "NOT_BETWEEN", "IS_NULL", "IS_NOT_NULL"],
                "INTEGER": ["LESS_THAN", "GREATER_OR_EQUAL", "EQUAL", "BETWEEN"],
                "STRING": ["EQUAL", "ONE_OF", "BEGINS_WITH", "CONTAINS", "IS_NULL"],
                "ANALYST_RATING": ["EQUAL", "ONE_OF", "IS_NULL", "IS_NOT_NULL"],
                "DATE": ["LESS_THAN", "GREATER_OR_EQUAL", "BETWEEN"]
            }
        }))
        .expect("catalog");
        c.normalise();
        c
    }

    fn filter(v: Value) -> SearchFilter {
        serde_json::from_value(v).expect("filter")
    }

    fn err_of(f: Value) -> String {
        check_filter(&catalog(), &filter(f)).expect_err("invalid")
    }

    // ---- validation ----

    #[test]
    fn valid_filters_pass() {
        let c = catalog();
        for f in [
            json!({ "left": { "name": "market_cap" }, "op": { "name": "GREATER_OR_EQUAL" }, "right": [{ "value": "1000000000" }] }),
            json!({ "left": { "name": "market_cap" }, "op": { "name": "BETWEEN" }, "right": [{ "value": "1" }, { "value": "2.5" }] }),
            json!({ "left": { "name": "symbol" }, "op": { "name": "ONE_OF" }, "right": [{ "value": "AAPL" }, { "value": "F" }] }),
            json!({ "left": { "name": "symbol" }, "op": { "name": "CONTAINS", "args": ["CASE_INSENSITIVE"] }, "right": [{ "value": "a" }] }),
            json!({ "left": { "name": "market_cap" }, "op": { "name": "IS_NULL" } }),
            json!({ "left": { "name": "change_pct", "lookback": "ONE_WEEK" }, "op": { "name": "GREATER_THAN" }, "right": [{ "value": "-2" }] }),
            json!({ "left": { "name": "eps" }, "op": { "name": "LESS_THAN" }, "right": [{ "value": "1" }] }),
            json!({ "left": { "name": "consensus_rating" }, "op": { "name": "EQUAL" }, "right": [{ "value": "STRONG_BUY" }] }),
            json!({ "left": { "name": "next_earnings_date" }, "op": { "name": "GREATER_OR_EQUAL" }, "right": [{ "variable": { "name": "today", "modifier": { "name": "SUBTRACT", "args": [30, "DAY"] } } }] }),
            json!({ "left": { "name": "next_earnings_date" }, "op": { "name": "LESS_THAN" }, "right": [{ "value": "2026-12-31" }] }),
            json!({ "left": { "name": "market_cap" }, "op": { "name": "GREATER_THAN" }, "right": [{ "variable": { "name": "volume" } }] }),
            json!({ "left": { "name": "volume" }, "op": { "name": "GREATER_OR_EQUAL" }, "right": [{ "value": "1000000" }] }),
            // Unenabled filter: kept, not applied.
            json!({ "left": { "name": "symbol" } }),
            // Value-type hint from a response column is tolerated (stripped before sending).
            json!({ "left": { "name": "market_cap", "value_type": "DECIMAL" }, "op": { "name": "EQUAL" }, "right": [{ "value": "1" }] }),
        ] {
            assert_eq!(check_filter(&c, &filter(f.clone())), Ok(()), "{f}");
        }
    }

    #[test]
    fn unknown_fields_and_combinations_are_refused() {
        assert_eq!(
            err_of(
                json!({ "left": { "name": "nope" }, "op": { "name": "EQUAL" }, "right": [{ "value": "1" }] })
            ),
            "nope isn't a screener field."
        );
        assert_eq!(
            err_of(
                json!({ "left": { "name": "../x" }, "op": { "name": "EQUAL" }, "right": [{ "value": "1" }] })
            ),
            "That isn't a valid field."
        );
        assert_eq!(
            err_of(
                json!({ "left": { "name": "eps", "period": "ANNUAL" }, "op": { "name": "EQUAL" }, "right": [{ "value": "1" }] })
            ),
            "That period isn't available for EPS."
        );
        assert_eq!(
            err_of(
                json!({ "left": { "name": "change_pct", "period": "QUARTER", "lookback": "ONE_DAY" }, "op": { "name": "EQUAL" }, "right": [{ "value": "1" }] })
            ),
            "Change % takes a period or a lookback, not both."
        );
    }

    #[test]
    fn operators_must_fit_the_value_type_and_arity() {
        assert_eq!(
            err_of(
                json!({ "left": { "name": "symbol" }, "op": { "name": "GREATER_THAN" }, "right": [{ "value": "A" }] })
            ),
            "Greater than can't be used with Symbol."
        );
        assert_eq!(
            err_of(
                json!({ "left": { "name": "market_cap" }, "op": { "name": "FROBNICATE" }, "right": [{ "value": "1" }] })
            ),
            "The operator FROBNICATE isn't supported."
        );
        assert_eq!(
            err_of(
                json!({ "left": { "name": "market_cap" }, "op": { "name": "BETWEEN" }, "right": [{ "value": "1" }] })
            ),
            "Enter two values."
        );
        assert_eq!(
            err_of(
                json!({ "left": { "name": "market_cap" }, "op": { "name": "EQUAL" }, "right": [] })
            ),
            "Enter one value."
        );
        assert_eq!(
            err_of(
                json!({ "left": { "name": "market_cap" }, "op": { "name": "IS_NULL" }, "right": [{ "value": "1" }] })
            ),
            "This operator takes no value."
        );
        assert_eq!(
            err_of(
                json!({ "left": { "name": "symbol" }, "op": { "name": "ONE_OF" }, "right": [] })
            ),
            "Enter at least one value."
        );
        assert_eq!(
            err_of(json!({ "left": { "name": "symbol" }, "right": [{ "value": "A" }] })),
            "Choose an operator."
        );
        assert_eq!(
            err_of(
                json!({ "left": { "name": "symbol" }, "op": { "name": "CONTAINS", "args": ["drop table"] }, "right": [{ "value": "a" }] })
            ),
            "Those operator options aren't valid."
        );
    }

    #[test]
    fn literals_must_match_the_value_type() {
        let cases = [
            ("market_cap", "abc", "Enter a number."),
            ("market_cap", "1e9", "Enter a number."),
            ("market_cap", "1,000", "Enter a number."),
            ("market_cap", " 1", "Enter a number."),
            ("market_cap", "1.", "Enter a number."),
            ("market_cap", "", "Enter a value."),
            ("volume", "1.5", "Enter a whole number."),
            (
                "next_earnings_date",
                "12/31/2026",
                "Enter a date (YYYY-MM-DD).",
            ),
        ];
        for (field, value, message) in cases {
            let op = if field == "next_earnings_date" {
                "LESS_THAN"
            } else {
                "EQUAL"
            };
            assert_eq!(
                err_of(
                    json!({ "left": { "name": field }, "op": { "name": op }, "right": [{ "value": value }] })
                ),
                message,
                "{field} {value}"
            );
        }
        assert_eq!(
            err_of(
                json!({ "left": { "name": "symbol" }, "op": { "name": "EQUAL" }, "right": [{ "value": "x".repeat(257) }] })
            ),
            "That value is too long."
        );
        assert_eq!(
            err_of(
                json!({ "left": { "name": "symbol" }, "op": { "name": "EQUAL" }, "right": [{}] })
            ),
            "Enter a value."
        );
        assert_eq!(
            err_of(
                json!({ "left": { "name": "symbol" }, "op": { "name": "EQUAL" }, "right": [{ "value": "A", "variable": { "name": "today" } }] })
            ),
            "Enter a value."
        );
        assert_eq!(
            err_of(
                json!({ "left": { "name": "market_cap" }, "op": { "name": "GREATER_THAN" }, "right": [{ "variable": { "name": "nope" } }] })
            ),
            "nope isn't a screener field."
        );
    }

    #[test]
    fn check_parts_keys_errors_by_index() {
        let c = catalog();
        let filters = vec![
            filter(
                json!({ "left": { "name": "market_cap" }, "op": { "name": "EQUAL" }, "right": [{ "value": "1" }] }),
            ),
            filter(
                json!({ "left": { "name": "market_cap" }, "op": { "name": "EQUAL" }, "right": [{ "value": "x" }] }),
            ),
        ];
        let sorts = vec![
            SortSpec {
                field: FieldRef {
                    name: "market_cap".into(),
                    period: None,
                    lookback: None,
                    value_type: None,
                },
                direction: Some("UP".into()),
            },
            SortSpec {
                field: FieldRef {
                    name: "nope".into(),
                    period: None,
                    lookback: None,
                    value_type: None,
                },
                direction: None,
            },
        ];
        let columns = vec![FieldRef {
            name: "eps".into(),
            period: Some("ANNUAL".into()),
            lookback: None,
            value_type: None,
        }];
        let mut d = BTreeMap::new();
        check_parts(&c, Some(&filters), Some(&sorts), Some(&columns), &mut d);
        assert_eq!(
            d.keys().cloned().collect::<Vec<_>>(),
            vec!["columns.0", "filters.1", "sorts.0", "sorts.1"]
        );

        let too_many = vec![filters[0].clone(); MAX_FILTERS + 1];
        let mut d = BTreeMap::new();
        check_parts(&c, Some(&too_many), None, None, &mut d);
        assert!(d.contains_key("filters"));
    }

    // ---- catalog cache ----

    struct CountingApi {
        inner: FakeApi,
        n: AtomicUsize,
    }

    #[async_trait]
    impl ClearStreetApi for CountingApi {
        async fn get_json(
            &self,
            path: &str,
            query: &[(&str, String)],
        ) -> Result<Envelope<Value>, AppError> {
            self.n.fetch_add(1, Ordering::SeqCst);
            self.inner.get_json(path, query).await
        }
        async fn send_json(
            &self,
            method: Method,
            path: &str,
            body: Option<Value>,
            guard: Option<&TradingGuard<'_>>,
            timeout: Duration,
        ) -> Result<Envelope<Value>, AppError> {
            self.inner
                .send_json(method, path, body, guard, timeout)
                .await
        }
    }

    #[tokio::test]
    async fn catalog_is_cached_for_24_hours() {
        let api = CountingApi {
            inner: FakeApi::new().get(
                "/v1/screener/catalog",
                fixture("screener_catalog", "ScreenerCatalog"),
            ),
            n: AtomicUsize::new(0),
        };
        let cache = CatalogCache::default();
        let t0 = Instant::now();
        let a = cache.get(&api, t0).await.expect("catalog");
        assert!(a.field("symbol").is_some());
        cache
            .get(&api, t0 + Duration::from_secs(23 * 3600))
            .await
            .expect("cached");
        assert_eq!(api.n.load(Ordering::SeqCst), 1);
        cache
            .get(&api, t0 + CATALOG_TTL + Duration::from_secs(1))
            .await
            .expect("refetched");
        assert_eq!(api.n.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn failed_catalog_fetch_is_not_cached() {
        let failing = FakeApi::new().get_err("/v1/screener/catalog", AppError::server());
        let cache = CatalogCache::default();
        let err = cache
            .get(&failing, Instant::now())
            .await
            .expect_err("fails");
        assert_eq!(err.kind, ErrorKind::Server);
        let ok = FakeApi::new().get(
            "/v1/screener/catalog",
            fixture("screener_catalog", "ScreenerCatalog"),
        );
        cache.get(&ok, Instant::now()).await.expect("retried");
        assert_eq!(ok.get_calls(), vec!["/v1/screener/catalog"]);
    }

    #[tokio::test]
    async fn catalog_without_data_is_an_api_error() {
        let api = FakeApi::new().get("/v1/screener/catalog", Value::Null);
        let err = fetch_catalog(&api).await.expect_err("no data");
        assert_eq!(err.kind, ErrorKind::Api);
    }

    // ---- run ----

    fn req(v: Value) -> ScreenerSearchRequest {
        serde_json::from_value(v).expect("request")
    }

    #[tokio::test]
    async fn run_posts_strings_once_and_returns_rows_and_paging() {
        let api = FakeApi::new().send_page(
            fixture("screener", "TwoResults"),
            Some("AAAAAAAAAAoAAAAAAAAAAg"),
            Some(142),
        );
        let page = run_screener_service(
            &api,
            &catalog(),
            &req(json!({
                "filters": [
                    { "left": { "name": "market_cap", "value_type": "DECIMAL" }, "op": { "name": "GREATER_OR_EQUAL" }, "right": [{ "value": 1000000000.0 }] },
                    { "left": { "name": "market_cap" }, "op": { "name": "IS_NOT_NULL" }, "right": [] }
                ],
                "sorts": [{ "field": { "name": "market_cap", "value_type": "DECIMAL" }, "direction": "DESC" }]
            })),
        )
        .await
        .expect("page");
        assert_eq!(page.rows.len(), 2);
        assert_eq!(page.rows[1][1].value.as_deref(), Some("F"));
        assert_eq!(
            page.next_page_token.as_deref(),
            Some("AAAAAAAAAAoAAAAAAAAAAg")
        );
        assert_eq!(page.total_items, Some(142));

        let sent = api.sent();
        assert_eq!(sent.len(), 1, "never retried");
        assert_eq!(sent[0].method, Method::POST);
        assert_eq!(sent[0].path, "/v1/screener");
        assert!(!sent[0].guarded);
        assert_eq!(sent[0].timeout, WRITE_TIMEOUT);
        assert_eq!(
            sent[0].body,
            Some(json!({
                "filters": [
                    { "left": { "name": "market_cap" }, "op": { "name": "GREATER_OR_EQUAL" }, "right": [{ "value": "1000000000" }] },
                    { "left": { "name": "market_cap" }, "op": { "name": "IS_NOT_NULL" } }
                ],
                "sorts": [{ "field": { "name": "market_cap" }, "direction": "DESC" }],
                "page_size": DEFAULT_PAGE_SIZE
            }))
        );
    }

    #[tokio::test]
    async fn run_with_a_page_token_sends_no_page_size() {
        let api = FakeApi::new().send_page(json!([]), None, Some(0));
        let page = run_screener_service(
            &api,
            &catalog(),
            &req(json!({ "page_size": 50, "page_token": "AAAAAAAAAAoAAAAAAAAAAg" })),
        )
        .await
        .expect("page");
        assert!(page.rows.is_empty());
        assert_eq!(page.next_page_token, None);
        assert_eq!(
            api.sent()[0].body,
            Some(json!({ "page_token": "AAAAAAAAAAoAAAAAAAAAAg" }))
        );
    }

    #[test]
    fn lists_value_types_the_catalog_gives_no_operators() {
        assert!(value_types_without_operators(&catalog()).is_empty());
        let mut c = catalog();
        c.operators_by_value_type.remove("DATE");
        c.enums.value_type = vec!["DECIMAL".into(), "BOOLEAN".into()];
        assert_eq!(value_types_without_operators(&c), ["BOOLEAN", "DATE"]);
    }

    #[test]
    fn value_types_without_catalog_operators_and_unknown_modifiers_are_refused() {
        let mut c = catalog();
        c.operators_by_value_type.remove("DECIMAL");
        let f = filter(
            json!({ "left": { "name": "market_cap" }, "op": { "name": "EQUAL" }, "right": [{ "value": "1" }] }),
        );
        assert_eq!(
            check_filter(&c, &f).expect_err("refused"),
            "Market Cap can't be filtered."
        );

        let shifted = |name: &str| {
            filter(
                json!({ "left": { "name": "next_earnings_date" }, "op": { "name": "GREATER_OR_EQUAL" },
                "right": [{ "variable": { "name": "today", "modifier": { "name": name, "args": [30, "DAY"] } } }] }),
            )
        };
        assert!(check_filter(&catalog(), &shifted("SUBTRACT")).is_ok());
        assert_eq!(
            check_filter(&catalog(), &shifted("MULTIPLY")).expect_err("refused"),
            "That date or value shift isn't supported."
        );
    }

    #[tokio::test]
    async fn page_tokens_accept_printable_ascii_only() {
        for token in ["abc.~!*:%", "eyJvIjoxMDB9", "a/b+c=="] {
            let api = FakeApi::new().send_page(json!([]), None, None);
            run_screener_service(&api, &catalog(), &req(json!({ "page_token": token })))
                .await
                .expect(token);
            assert_eq!(api.sent()[0].body, Some(json!({ "page_token": token })));
        }
        for token in ["", "a b", "tab\there", "é", &"x".repeat(MAX_TOKEN_LEN + 1)] {
            let api = FakeApi::new();
            let err = run_screener_service(&api, &catalog(), &req(json!({ "page_token": token })))
                .await
                .expect_err("refused");
            assert!(err.details.expect("details").contains_key("pageToken"));
            assert!(api.sent().is_empty());
        }
    }

    #[tokio::test]
    async fn run_refuses_invalid_requests_without_sending() {
        let api = FakeApi::new();
        let err = run_screener_service(
            &api,
            &catalog(),
            &req(json!({
                "filters": [{ "left": { "name": "market_cap" }, "op": { "name": "EQUAL" }, "right": [{ "value": "lots" }] }],
                "page_size": 0,
                "page_token": "a b"
            })),
        )
        .await
        .expect_err("invalid");
        assert_eq!(err.kind, ErrorKind::Validation);
        let d = err.details.expect("details");
        assert_eq!(
            d.get("filters.0").map(String::as_str),
            Some("Enter a number.")
        );
        assert!(d.contains_key("pageSize"));
        assert!(d.contains_key("pageToken"));
        assert!(api.sent().is_empty());
    }

    #[tokio::test]
    async fn run_maps_api_refusals_and_transport_errors() {
        let api = FakeApi::new().send_api_error(422, "Failed to deserialize the JSON body");
        let err = run_screener_service(&api, &catalog(), &req(json!({})))
            .await
            .expect_err("422");
        assert_eq!(err.kind, ErrorKind::Api);
        assert_eq!(err.message, "Failed to deserialize the JSON body");
        assert_eq!(err.request_id.as_deref(), Some("req-1"));

        let api = FakeApi::new().send_err(AppError::network("timed out"));
        let err = run_screener_service(&api, &catalog(), &req(json!({})))
            .await
            .expect_err("network");
        assert_eq!(err.kind, ErrorKind::Network);
        assert_eq!(api.sent().len(), 1, "never retried");
    }

    // ---- saved screeners ----

    #[tokio::test]
    async fn list_reads_saved_screeners() {
        let api = FakeApi::new().get(
            "/v1/saved-screeners",
            fixture("saved_screeners", "SavedScreenerList"),
        );
        let list = list_saved_screeners_service(&api).await.expect("list");
        assert_eq!(list.len(), 2);
        assert_eq!(list[1].name, "High Volume");
        assert_eq!(
            list[1].filters[0].right.as_ref().expect("right")[0]
                .value
                .as_deref(),
            Some("10000000")
        );
    }

    fn create(name: &str) -> CreateScreenerRequest {
        CreateScreenerRequest {
            name: name.to_string(),
            filters: vec![filter(
                json!({ "left": { "name": "market_cap" }, "op": { "name": "GREATER_OR_EQUAL" }, "right": [{ "value": "1000000000" }] }),
            )],
            columns: Some(vec![FieldRef {
                name: "symbol".into(),
                period: None,
                lookback: None,
                value_type: Some("STRING".into()),
            }]),
            sorts: None,
            shared: None,
        }
    }

    #[tokio::test]
    async fn save_posts_trimmed_name_and_returns_entry() {
        let api = FakeApi::new().send(200, fixture("saved_screener", "SavedScreener"));
        let entry = save_screener_service(&api, &catalog(), &create("  Tech Large Caps "))
            .await
            .expect("saved");
        assert_eq!(entry.id, ID);
        let sent = api.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].method, Method::POST);
        assert_eq!(sent[0].path, "/v1/saved-screeners");
        assert_eq!(
            sent[0].body,
            Some(json!({
                "name": "Tech Large Caps",
                "filters": [{ "left": { "name": "market_cap" }, "op": { "name": "GREATER_OR_EQUAL" }, "right": [{ "value": "1000000000" }] }],
                "columns": [{ "name": "symbol" }]
            }))
        );
    }

    #[tokio::test]
    async fn save_validates_name_and_filters_together() {
        let api = FakeApi::new();
        let mut bad = create("   ");
        bad.filters[0].right = Some(vec![FilterValue {
            value: Some("x".into()),
            variable: None,
        }]);
        let err = save_screener_service(&api, &catalog(), &bad)
            .await
            .expect_err("invalid");
        let d = err.details.expect("details");
        assert!(d.contains_key("name"));
        assert!(d.contains_key("filters.0"));
        let err = save_screener_service(&api, &catalog(), &create(&"n".repeat(65)))
            .await
            .expect_err("long");
        assert!(err.details.expect("details").contains_key("name"));
        assert!(api.sent().is_empty());
    }

    #[tokio::test]
    async fn update_sends_only_given_fields() {
        let api = FakeApi::new().send(200, fixture("saved_screener", "SavedScreener"));
        update_saved_screener_service(
            &api,
            &catalog(),
            ID,
            &PatchScreenerRequest {
                name: Some(" Renamed ".into()),
                sorts: Some(vec![]),
                ..Default::default()
            },
        )
        .await
        .expect("updated");
        let sent = api.sent();
        assert_eq!(sent[0].method, Method::PATCH);
        assert_eq!(sent[0].path, format!("/v1/saved-screeners/{ID}"));
        assert_eq!(
            sent[0].body,
            Some(json!({ "name": "Renamed", "sorts": [] }))
        );
    }

    #[tokio::test]
    async fn update_refuses_bad_ids_empty_names_and_no_changes() {
        let api = FakeApi::new();
        let c = catalog();
        let err = update_saved_screener_service(&api, &c, "../x", &PatchScreenerRequest::default())
            .await
            .expect_err("bad id");
        assert!(err.details.expect("d").contains_key("id"));
        let err = update_saved_screener_service(
            &api,
            &c,
            ID,
            &PatchScreenerRequest {
                name: Some("  ".into()),
                ..Default::default()
            },
        )
        .await
        .expect_err("empty name");
        assert!(err.details.expect("d").contains_key("name"));
        let err = update_saved_screener_service(&api, &c, ID, &PatchScreenerRequest::default())
            .await
            .expect_err("nothing");
        assert!(err.details.expect("d").contains_key("changes"));
        assert!(api.sent().is_empty());

        let api = FakeApi::new().send_api_error(404, "Some requested entity was not found");
        let err = update_saved_screener_service(
            &api,
            &c,
            ID,
            &PatchScreenerRequest {
                shared: Some(false),
                ..Default::default()
            },
        )
        .await
        .expect_err("404");
        assert!(err.is_not_found());
        assert_eq!(err.message, "Some requested entity was not found");
    }

    #[tokio::test]
    async fn delete_needs_the_confirm_button() {
        let path = format!("/v1/saved-screeners/{ID}");
        let api = FakeApi::new().get(&path, fixture("saved_screener", "SavedScreener"));
        let dialog = Arc::new(FakeDialog::answers([false]));
        let err = delete_saved_screener_service(&api, dialog.clone(), ID)
            .await
            .expect_err("cancelled");
        assert_eq!(err.kind, ErrorKind::CancelledByUser);
        assert!(api.sent().is_empty());
        let shown = dialog.shown.lock().expect("lock").clone();
        assert_eq!(
            shown[0].0,
            "Delete screener \u{201c}Tech Large Caps\u{201d}?"
        );

        let api = FakeApi::new().get(&path, fixture("saved_screener", "SavedScreener"));
        let dialog = Arc::new(FakeDialog::answers([true]));
        delete_saved_screener_service(&api, dialog, ID)
            .await
            .expect("deleted");
        let sent = api.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].method, Method::DELETE);
        assert_eq!(sent[0].path, path);
    }

    #[tokio::test]
    async fn delete_rejects_bad_ids_before_any_call() {
        let api = FakeApi::new();
        let dialog = Arc::new(FakeDialog::answers([true]));
        let err = delete_saved_screener_service(&api, dialog.clone(), "x/y")
            .await
            .expect_err("invalid");
        assert_eq!(err.kind, ErrorKind::Validation);
        assert!(api.get_calls().is_empty());
        assert!(dialog.shown.lock().expect("lock").is_empty());
    }
}
