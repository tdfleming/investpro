//! User settings (docs/IPC.md § `commands/app.rs`, docs/DB_SCHEMA.md).
//!
//! Persisted with `tauri-plugin-store` in `settings.json`, one top-level key per field.
//! Loading is lenient: a missing, malformed or out-of-range value falls back to its
//! default (with a warning in the log) instead of failing app start. Unknown keys in the
//! file or in a patch are ignored.
//!
//! `liveTrading` is deliberately **not** a setting: live trading is off at every launch
//! and is never restored from disk (PLAN.md §4, SAFETY.md).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::clearstreet::models::common::{OrderType, TimeInForce};
use crate::error::AppError;

/// File name passed to `tauri-plugin-store` (resolved under the app data dir).
pub const SETTINGS_FILE: &str = "settings.json";

/// Allowed Omni dock width in px (UI_SPEC.md §5.8).
pub const OMNI_DOCK_MIN: u32 = 380;
pub const OMNI_DOCK_MAX: u32 = 640;
pub const OMNI_DOCK_DEFAULT: u32 = 460;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Density {
    Compact,
    Comfortable,
}

/// The `Settings` type from IPC.md. Serialised camelCase; enum values keep the API's
/// spelling (`LIMIT`, `DAY`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub density: Density,
    pub default_order_type: OrderType,
    pub default_tif: TimeInForce,
    pub notifications_alerts: bool,
    pub notifications_expiry: bool,
    pub tray_mode: bool,
    pub omni_dock_width: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected_account_id: Option<i64>,
    /// Watchlist id shown in the dashboard right rail. The UI falls back to the first
    /// watchlist when it's absent or the list was deleted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rail_watchlist_id: Option<String>,
    /// The first-run safety tour (UI_SPEC.md §6.4) was finished or skipped. Only decides
    /// whether the tour opens by itself; it gates nothing.
    pub safety_tour_seen: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            density: Density::Compact,
            default_order_type: OrderType::Limit,
            default_tif: TimeInForce::Day,
            notifications_alerts: true,
            notifications_expiry: true,
            tray_mode: false,
            omni_dock_width: OMNI_DOCK_DEFAULT,
            selected_account_id: None,
            rail_watchlist_id: None,
            safety_tour_seen: false,
        }
    }
}

/// `Partial<Settings>` from the UI. Absent fields are left unchanged; unknown fields
/// (e.g. `liveTrading`) are ignored, not rejected.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsPatch {
    pub density: Option<Density>,
    pub default_order_type: Option<OrderType>,
    pub default_tif: Option<TimeInForce>,
    pub notifications_alerts: Option<bool>,
    pub notifications_expiry: Option<bool>,
    pub tray_mode: Option<bool>,
    pub omni_dock_width: Option<u32>,
    pub selected_account_id: Option<i64>,
    pub rail_watchlist_id: Option<String>,
    pub safety_tour_seen: Option<bool>,
}

// Field keys, shared by load and save so they can't drift.
const K_DENSITY: &str = "density";
const K_ORDER_TYPE: &str = "defaultOrderType";
const K_TIF: &str = "defaultTif";
const K_ALERTS: &str = "notificationsAlerts";
const K_EXPIRY: &str = "notificationsExpiry";
const K_TRAY: &str = "trayMode";
const K_DOCK: &str = "omniDockWidth";
const K_ACCOUNT: &str = "selectedAccountId";
const K_RAIL_WATCHLIST: &str = "railWatchlistId";
const K_SAFETY_TOUR: &str = "safetyTourSeen";

/// Longest watchlist id we store (ClearStreet ids are UUIDs, 36 characters).
const MAX_WATCHLIST_ID_LEN: usize = 128;

fn is_valid_watchlist_id(id: &str) -> bool {
    !id.trim().is_empty() && id.len() <= MAX_WATCHLIST_ID_LEN && !id.chars().any(char::is_control)
}

fn is_valid_order_type(t: OrderType) -> bool {
    !matches!(t, OrderType::Other)
}

fn is_valid_tif(t: TimeInForce) -> bool {
    !matches!(t, TimeInForce::Other)
}

fn is_valid_dock_width(w: u32) -> bool {
    (OMNI_DOCK_MIN..=OMNI_DOCK_MAX).contains(&w)
}

/// Reads one field leniently: `None` if absent, malformed or rejected by `valid`.
fn field<T: DeserializeOwned>(
    map: &Map<String, Value>,
    key: &str,
    valid: impl Fn(&T) -> bool,
) -> Option<T> {
    let raw = map.get(key)?;
    match serde_json::from_value::<T>(raw.clone()) {
        Ok(v) if valid(&v) => Some(v),
        _ => {
            tracing::warn!(key, "ignoring invalid stored setting; using default");
            None
        }
    }
}

/// Builds `Settings` from the stored key/value map, defaulting anything missing or bad.
pub fn from_stored(map: &Map<String, Value>) -> Settings {
    let d = Settings::default();
    Settings {
        density: field(map, K_DENSITY, |_| true).unwrap_or(d.density),
        default_order_type: field(map, K_ORDER_TYPE, |t| is_valid_order_type(*t))
            .unwrap_or(d.default_order_type),
        default_tif: field(map, K_TIF, |t| is_valid_tif(*t)).unwrap_or(d.default_tif),
        notifications_alerts: field(map, K_ALERTS, |_| true).unwrap_or(d.notifications_alerts),
        notifications_expiry: field(map, K_EXPIRY, |_| true).unwrap_or(d.notifications_expiry),
        tray_mode: field(map, K_TRAY, |_| true).unwrap_or(d.tray_mode),
        omni_dock_width: field(map, K_DOCK, |w| is_valid_dock_width(*w))
            .unwrap_or(d.omni_dock_width),
        selected_account_id: field(map, K_ACCOUNT, |id: &i64| *id > 0),
        rail_watchlist_id: field(map, K_RAIL_WATCHLIST, |id: &String| {
            is_valid_watchlist_id(id)
        }),
        safety_tour_seen: field(map, K_SAFETY_TOUR, |_| true).unwrap_or(d.safety_tour_seen),
    }
}

/// The key/value pairs to write for `s`. `selectedAccountId` is `None` → key removed.
fn to_stored(s: &Settings) -> Vec<(&'static str, Option<Value>)> {
    // Serialising these plain enums/integers cannot fail.
    let v = |x: Result<Value, serde_json::Error>| x.ok();
    vec![
        (K_DENSITY, v(serde_json::to_value(s.density))),
        (K_ORDER_TYPE, v(serde_json::to_value(s.default_order_type))),
        (K_TIF, v(serde_json::to_value(s.default_tif))),
        (K_ALERTS, Some(Value::Bool(s.notifications_alerts))),
        (K_EXPIRY, Some(Value::Bool(s.notifications_expiry))),
        (K_TRAY, Some(Value::Bool(s.tray_mode))),
        (K_DOCK, Some(Value::from(s.omni_dock_width))),
        (K_ACCOUNT, s.selected_account_id.map(Value::from)),
        (
            K_RAIL_WATCHLIST,
            s.rail_watchlist_id.clone().map(Value::from),
        ),
        (K_SAFETY_TOUR, Some(Value::Bool(s.safety_tour_seen))),
    ]
}

/// Applies a patch, validating every supplied field. All-or-nothing: on any error the
/// current settings are untouched and `details` names each bad field.
pub fn apply_patch(current: &Settings, patch: &SettingsPatch) -> Result<Settings, AppError> {
    let mut errors = BTreeMap::new();
    if patch
        .default_order_type
        .is_some_and(|t| !is_valid_order_type(t))
    {
        errors.insert(K_ORDER_TYPE.to_string(), "Unknown order type.".to_string());
    }
    if patch.default_tif.is_some_and(|t| !is_valid_tif(t)) {
        errors.insert(K_TIF.to_string(), "Unknown time in force.".to_string());
    }
    if patch
        .omni_dock_width
        .is_some_and(|w| !is_valid_dock_width(w))
    {
        errors.insert(
            K_DOCK.to_string(),
            format!("Must be between {OMNI_DOCK_MIN} and {OMNI_DOCK_MAX}."),
        );
    }
    if patch.selected_account_id.is_some_and(|id| id <= 0) {
        errors.insert(K_ACCOUNT.to_string(), "Invalid account.".to_string());
    }
    if patch
        .rail_watchlist_id
        .as_deref()
        .is_some_and(|id| !is_valid_watchlist_id(id))
    {
        errors.insert(
            K_RAIL_WATCHLIST.to_string(),
            "Invalid watchlist.".to_string(),
        );
    }
    if !errors.is_empty() {
        return Err(AppError::validation(errors));
    }

    let mut next = current.clone();
    if let Some(v) = patch.density {
        next.density = v;
    }
    if let Some(v) = patch.default_order_type {
        next.default_order_type = v;
    }
    if let Some(v) = patch.default_tif {
        next.default_tif = v;
    }
    if let Some(v) = patch.notifications_alerts {
        next.notifications_alerts = v;
    }
    if let Some(v) = patch.notifications_expiry {
        next.notifications_expiry = v;
    }
    if let Some(v) = patch.tray_mode {
        next.tray_mode = v;
    }
    if let Some(v) = patch.omni_dock_width {
        next.omni_dock_width = v;
    }
    if let Some(v) = patch.selected_account_id {
        next.selected_account_id = Some(v);
    }
    if let Some(v) = &patch.rail_watchlist_id {
        next.rail_watchlist_id = Some(v.clone());
    }
    if let Some(v) = patch.safety_tour_seen {
        next.safety_tour_seen = v;
    }
    Ok(next)
}

/// Persistence behind `SettingsService`; `tauri-plugin-store` in the app, in-memory in
/// tests. Implementations may do blocking file IO in `save`.
pub trait SettingsBackend: Send + Sync {
    fn entries(&self) -> Map<String, Value>;
    fn set(&self, key: &str, value: Value);
    fn delete(&self, key: &str);
    fn save(&self) -> Result<(), String>;
}

impl<R: tauri::Runtime> SettingsBackend for tauri_plugin_store::Store<R> {
    fn entries(&self) -> Map<String, Value> {
        tauri_plugin_store::Store::entries(self)
            .into_iter()
            .collect()
    }
    fn set(&self, key: &str, value: Value) {
        tauri_plugin_store::Store::set(self, key, value);
    }
    fn delete(&self, key: &str) {
        tauri_plugin_store::Store::delete(self, key);
    }
    fn save(&self) -> Result<(), String> {
        tauri_plugin_store::Store::save(self).map_err(|e| e.to_string())
    }
}

/// Owns the current settings and serialises read-modify-write updates.
pub struct SettingsService {
    backend: Arc<dyn SettingsBackend>,
    current: Mutex<Settings>,
}

impl SettingsService {
    /// Loads from the backend. Never fails: bad or missing values become defaults.
    pub fn load(backend: Arc<dyn SettingsBackend>) -> Self {
        let current = from_stored(&backend.entries());
        Self {
            backend,
            current: Mutex::new(current),
        }
    }

    pub fn get(&self) -> Settings {
        self.lock().clone()
    }

    /// Validates and applies `patch`, writes every field and saves the file. The
    /// in-memory copy only changes once the save succeeded.
    pub fn update(&self, patch: &SettingsPatch) -> Result<Settings, AppError> {
        let mut current = self.lock();
        let next = apply_patch(&current, patch)?;
        for (key, value) in to_stored(&next) {
            match value {
                Some(v) => self.backend.set(key, v),
                None => self.backend.delete(key),
            }
        }
        // Drop keys we don't own (e.g. a stray `liveTrading`) so the file stays clean.
        for key in self.backend.entries().keys() {
            if !ALL_KEYS.contains(&key.as_str()) {
                self.backend.delete(key);
            }
        }
        self.backend.save().map_err(|e| {
            tracing::error!(error = %e, "couldn't save settings");
            AppError::internal("Couldn't save settings.")
        })?;
        *current = next.clone();
        Ok(next)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Settings> {
        // A poisoned lock only means another thread panicked mid-update; the Settings
        // value itself is always a complete, valid struct, so keep using it.
        self.current.lock().unwrap_or_else(|p| p.into_inner())
    }
}

const ALL_KEYS: [&str; 10] = [
    K_DENSITY,
    K_ORDER_TYPE,
    K_TIF,
    K_ALERTS,
    K_EXPIRY,
    K_TRAY,
    K_DOCK,
    K_ACCOUNT,
    K_RAIL_WATCHLIST,
    K_SAFETY_TOUR,
];

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::error::ErrorKind;
    use serde_json::json;

    /// In-memory backend that can also simulate a failed save.
    #[derive(Default)]
    pub(crate) struct MemBackend {
        map: Mutex<Map<String, Value>>,
        saved: Mutex<Option<Map<String, Value>>>,
        fail_save: bool,
    }

    impl MemBackend {
        fn with(v: Value) -> Self {
            let map = v.as_object().cloned().unwrap_or_default();
            Self {
                map: Mutex::new(map.clone()),
                saved: Mutex::new(Some(map)),
                fail_save: false,
            }
        }
        pub(crate) fn saved(&self) -> Map<String, Value> {
            self.saved.lock().unwrap().clone().unwrap_or_default()
        }
    }

    impl SettingsBackend for MemBackend {
        fn entries(&self) -> Map<String, Value> {
            self.map.lock().unwrap().clone()
        }
        fn set(&self, key: &str, value: Value) {
            self.map.lock().unwrap().insert(key.to_string(), value);
        }
        fn delete(&self, key: &str) {
            self.map.lock().unwrap().remove(key);
        }
        fn save(&self) -> Result<(), String> {
            if self.fail_save {
                return Err("disk full".into());
            }
            *self.saved.lock().unwrap() = Some(self.map.lock().unwrap().clone());
            Ok(())
        }
    }

    fn patch(v: Value) -> SettingsPatch {
        serde_json::from_value(v).expect("valid patch json")
    }

    #[test]
    fn defaults_match_the_task_spec() {
        let s = Settings::default();
        assert_eq!(s.density, Density::Compact);
        assert_eq!(s.default_order_type, OrderType::Limit);
        assert_eq!(s.default_tif, TimeInForce::Day);
        assert!(s.notifications_alerts);
        assert!(s.notifications_expiry);
        assert!(!s.tray_mode);
        assert_eq!(s.omni_dock_width, 460);
        assert_eq!(s.selected_account_id, None);
        assert!(
            !s.safety_tour_seen,
            "the tour opens once on a fresh install"
        );
    }

    #[test]
    fn serialises_to_the_ipc_shape() {
        let json = serde_json::to_value(Settings::default()).unwrap();
        assert_eq!(
            json,
            json!({
                "density": "compact",
                "defaultOrderType": "LIMIT",
                "defaultTif": "DAY",
                "notificationsAlerts": true,
                "notificationsExpiry": true,
                "trayMode": false,
                "omniDockWidth": 460,
                "safetyTourSeen": false
            })
        );
        let with_account = Settings {
            selected_account_id: Some(19816),
            ..Settings::default()
        };
        assert_eq!(
            serde_json::to_value(with_account).unwrap()["selectedAccountId"],
            19816
        );
    }

    #[test]
    fn empty_store_gives_defaults() {
        let svc = SettingsService::load(Arc::new(MemBackend::default()));
        assert_eq!(svc.get(), Settings::default());
    }

    #[test]
    fn live_trading_in_the_file_is_ignored() {
        let backend = Arc::new(MemBackend::with(json!({ "liveTrading": true })));
        let svc = SettingsService::load(backend.clone());
        let out = serde_json::to_value(svc.get()).unwrap();
        assert!(out.get("liveTrading").is_none());
        assert_eq!(svc.get(), Settings::default());

        // The next save drops the stray key from the file.
        svc.update(&SettingsPatch::default()).unwrap();
        assert!(!backend.saved().contains_key("liveTrading"));
    }

    #[test]
    fn live_trading_in_a_patch_is_ignored_not_rejected() {
        let svc = SettingsService::load(Arc::new(MemBackend::default()));
        let p = patch(json!({ "liveTrading": true, "trayMode": true }));
        let out = svc
            .update(&p)
            .expect("unknown key must not fail the update");
        assert!(out.tray_mode);
        assert!(
            serde_json::to_value(&out)
                .unwrap()
                .get("liveTrading")
                .is_none()
        );
    }

    #[test]
    fn update_persists_and_survives_reload() {
        let backend = Arc::new(MemBackend::default());
        let svc = SettingsService::load(backend.clone());
        let out = svc
            .update(&patch(json!({
                "density": "comfortable",
                "defaultOrderType": "MARKET",
                "defaultTif": "GOOD_TILL_CANCEL",
                "notificationsAlerts": false,
                "omniDockWidth": 600,
                "selectedAccountId": 22070
            })))
            .unwrap();
        assert_eq!(out.density, Density::Comfortable);
        assert_eq!(out.default_order_type, OrderType::Market);
        assert_eq!(out.default_tif, TimeInForce::GoodTillCancel);
        assert!(!out.notifications_alerts);
        assert!(out.notifications_expiry, "untouched field keeps its value");
        assert_eq!(out.omni_dock_width, 600);
        assert_eq!(out.selected_account_id, Some(22070));

        let saved = backend.saved();
        assert_eq!(saved["density"], "comfortable");
        assert_eq!(saved["defaultOrderType"], "MARKET");
        assert_eq!(saved["selectedAccountId"], 22070);

        // "Restart": a fresh service over what was saved.
        let reloaded = SettingsService::load(Arc::new(MemBackend::with(Value::Object(saved))));
        assert_eq!(reloaded.get(), out);
    }

    #[test]
    fn invalid_patch_is_rejected_whole() {
        let backend = Arc::new(MemBackend::default());
        let svc = SettingsService::load(backend.clone());
        let err = svc
            .update(&patch(json!({
                "trayMode": true,
                "omniDockWidth": 9999,
                "defaultTif": "SOMETHING_NEW",
                "defaultOrderType": "SOMETHING_NEW",
                "selectedAccountId": 0
            })))
            .unwrap_err();
        assert_eq!(err.kind, ErrorKind::Validation);
        let details = err.details.expect("field errors");
        for k in [K_DOCK, K_TIF, K_ORDER_TYPE, K_ACCOUNT] {
            assert!(details.contains_key(k), "missing error for {k}");
        }
        assert_eq!(svc.get(), Settings::default(), "nothing applied");
        assert!(backend.saved().is_empty(), "nothing saved");
    }

    #[test]
    fn rail_watchlist_id_round_trips_and_validates() {
        let backend = Arc::new(MemBackend::default());
        let svc = SettingsService::load(backend.clone());
        assert!(
            serde_json::to_value(svc.get())
                .unwrap()
                .get("railWatchlistId")
                .is_none(),
            "absent by default"
        );

        let out = svc
            .update(&patch(json!({ "railWatchlistId": "w-2" })))
            .unwrap();
        assert_eq!(out.rail_watchlist_id.as_deref(), Some("w-2"));
        assert_eq!(
            serde_json::to_value(&out).unwrap()["railWatchlistId"],
            "w-2"
        );
        assert_eq!(backend.saved()["railWatchlistId"], "w-2");
        let reloaded =
            SettingsService::load(Arc::new(MemBackend::with(Value::Object(backend.saved()))));
        assert_eq!(reloaded.get().rail_watchlist_id.as_deref(), Some("w-2"));

        // Another update leaves it alone.
        let out = svc.update(&patch(json!({ "trayMode": true }))).unwrap();
        assert_eq!(out.rail_watchlist_id.as_deref(), Some("w-2"));

        for bad in [
            json!(""),
            json!("   "),
            json!("a\nb"),
            json!("x".repeat(129)),
        ] {
            let err = svc
                .update(&patch(json!({ "railWatchlistId": bad })))
                .unwrap_err();
            assert!(err.details.unwrap().contains_key(K_RAIL_WATCHLIST));
        }

        // A bad stored value falls back to none.
        let s = SettingsService::load(Arc::new(MemBackend::with(json!({ "railWatchlistId": 7 }))))
            .get();
        assert_eq!(s.rail_watchlist_id, None);
    }

    #[test]
    fn dock_width_bounds_are_inclusive() {
        let svc = SettingsService::load(Arc::new(MemBackend::default()));
        assert!(svc.update(&patch(json!({ "omniDockWidth": 380 }))).is_ok());
        assert!(svc.update(&patch(json!({ "omniDockWidth": 640 }))).is_ok());
        assert!(svc.update(&patch(json!({ "omniDockWidth": 379 }))).is_err());
        assert!(svc.update(&patch(json!({ "omniDockWidth": 641 }))).is_err());
    }

    #[test]
    fn wrong_typed_patch_fails_to_deserialise() {
        // Tauri turns this into an invoke error before the command body runs.
        assert!(serde_json::from_value::<SettingsPatch>(json!({ "trayMode": "yes" })).is_err());
        assert!(serde_json::from_value::<SettingsPatch>(json!({ "density": "huge" })).is_err());
    }

    #[test]
    fn corrupt_stored_values_fall_back_per_field() {
        let backend = MemBackend::with(json!({
            "density": "comfortable",
            "defaultOrderType": "NOT_A_TYPE",
            "defaultTif": 42,
            "notificationsAlerts": "yes",
            "trayMode": true,
            "omniDockWidth": 10,
            "selectedAccountId": -5
        }));
        let s = SettingsService::load(Arc::new(backend)).get();
        assert_eq!(s.density, Density::Comfortable, "good value kept");
        assert!(s.tray_mode, "good value kept");
        assert_eq!(s.default_order_type, OrderType::Limit);
        assert_eq!(s.default_tif, TimeInForce::Day);
        assert!(s.notifications_alerts);
        assert_eq!(s.omni_dock_width, OMNI_DOCK_DEFAULT);
        assert_eq!(s.selected_account_id, None);
    }

    #[test]
    fn failed_save_leaves_memory_unchanged() {
        let backend = Arc::new(MemBackend {
            fail_save: true,
            ..MemBackend::default()
        });
        let svc = SettingsService::load(backend);
        let err = svc.update(&patch(json!({ "trayMode": true }))).unwrap_err();
        assert_eq!(err.kind, ErrorKind::Internal);
        assert!(!svc.get().tray_mode);
    }
    #[test]
    fn safety_tour_seen_round_trips_and_bad_values_default_to_unseen() {
        let backend = Arc::new(MemBackend::default());
        let svc = SettingsService::load(backend.clone());
        assert!(!svc.get().safety_tour_seen);

        let out = svc
            .update(&patch(json!({ "safetyTourSeen": true })))
            .unwrap();
        assert!(out.safety_tour_seen);
        assert_eq!(backend.saved()[K_SAFETY_TOUR], true);
        assert!(!out.tray_mode, "other fields untouched");

        // Survives a restart.
        let reloaded =
            SettingsService::load(Arc::new(MemBackend::with(Value::Object(backend.saved()))));
        assert!(reloaded.get().safety_tour_seen);

        // A malformed stored value falls back to "not seen" (the tour shows again).
        let bad = SettingsService::load(Arc::new(MemBackend::with(
            json!({ "safetyTourSeen": "yes" }),
        )));
        assert!(!bad.get().safety_tour_seen);

        // Clearing it is allowed too.
        let cleared = svc
            .update(&patch(json!({ "safetyTourSeen": false })))
            .unwrap();
        assert!(!cleared.safety_tour_seen);
    }
}
