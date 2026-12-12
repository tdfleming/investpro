//! In-app updates (task P7-01) from this repo's GitHub Releases (`latest.json`, signed with
//! the Tauri updater key). Rust only: the webview gets no updater or process permission; it
//! calls `check_for_update` / `install_update` (docs/IPC.md § `commands/updates.rs`).
//!
//! - **Prod build only.** The `tauri-plugin-updater` dependency exists only with the `prod`
//!   feature; mock/dev builds refuse both commands with [`MSG_RELEASE_ONLY`] (like the
//!   single-instance guard, they must never touch a prod install).
//! - **Never installs by itself.** The user starts installs from Settings → Updates. The
//!   only automatic step is one quiet check at launch (P8-04, [`startup_check`], prod
//!   build only): errors and offline are only logged; a newer version is remembered for
//!   `get_available_update` and announced with `update-available` so the status bar can
//!   show a notice. It never downloads or installs.
//! - **Install guard** ([`install`]): refuses while an order change or option instruction
//!   is being sent; downloads (and signature-checks) the package first; asks in a native
//!   dialog (UI_SPEC §6.3 "Install update"); turns live trading off; checks again that
//!   nothing is being sent; installs; then the command restarts the app. Nothing
//!   trading-related is retried, and the API key is never involved.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde::Serialize;

use crate::error::AppError;
use crate::safety::dialog::ConfirmDialog;
use crate::safety::live::LiveTrading;

/// `blocked` in mock/dev builds (both commands).
pub const MSG_RELEASE_ONLY: &str = "Updates are only available in release builds.";
/// `blocked` while the updater public key is still the placeholder.
pub const MSG_NOT_CONFIGURED: &str =
    "Updates aren't set up in this build. Download new versions from GitHub Releases.";
/// `blocked`: an order change or instruction is being sent (before or after the dialog).
pub const MSG_TRADING_IN_FLIGHT: &str = "An order change or option instruction is still being sent. Wait for it to finish, then install the update.";
/// `blocked`: `install_update` without a matching checked update.
pub const MSG_CHECK_FIRST: &str = "Check for updates first.";
/// `blocked`: a second install while one is running.
pub const MSG_ALREADY_INSTALLING: &str = "The update is already being installed.";
/// `network`: the check failed.
pub const MSG_CHECK_FAILED: &str =
    "Couldn't check for updates. Check your connection and try again.";
/// `network`: download or signature check failed; nothing was installed.
pub const MSG_DOWNLOAD_FAILED: &str =
    "Couldn't download the update. Nothing was installed. Try again later.";
/// `internal`: installing failed.
pub const MSG_INSTALL_FAILED: &str = "Couldn't install the update. Restart InvestPro; if it persists, download the new version from GitHub Releases.";

/// The placeholder in `tauri.conf.json` → `plugins.updater.pubkey` until the user puts the
/// real key there (docs/RELEASING.md).
pub const PUBKEY_PLACEHOLDER: &str = "REPLACE_WITH_UPDATER_PUBKEY";

/// Native confirm (UI_SPEC §6.3).
pub const DIALOG_SAFE_LABEL: &str = "Not now";
pub const DIALOG_CONFIRM_LABEL: &str = "Install and restart";
pub const DIALOG_MESSAGE: &str = "Live trading will be turned off. InvestPro will close and open again on the new version. Orders already at ClearStreet are not changed.";

pub fn dialog_title(version: &str) -> String {
    format!("Install InvestPro {version} and restart?")
}

/// Event sent to the main window when the launch check finds a newer version (P8-04).
pub const EVENT_UPDATE_AVAILABLE: &str = "update-available";

/// Reason recorded when the install turns live trading off.
pub const LIVE_OFF_REASON: &str = "installing an update";

/// Payload of `check_for_update`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheck {
    pub available: bool,
    /// The running version.
    pub current_version: String,
    /// The offered version (only when `available`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Release notes from `latest.json` (plain text; the UI never renders it as HTML).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    /// Publish date, RFC 3339.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
}

/// An update `latest.json` offered. The prod build wraps `tauri_plugin_updater::Update`;
/// tests use a fake.
#[async_trait]
pub trait PendingUpdate: Send + Sync {
    fn version(&self) -> String;
    fn notes(&self) -> Option<String>;
    fn date(&self) -> Option<String>;
    /// Downloads the package and verifies its signature against the configured key.
    async fn download(&self) -> Result<Vec<u8>, AppError>;
    /// Installs a downloaded package (verifies it again). Blocking file IO: called from
    /// `spawn_blocking`. On Windows the plugin exits the app once the installer starts.
    fn install(&self, bytes: &[u8]) -> Result<(), AppError>;
}

/// Where updates come from (the plugin's `Updater` in the prod build).
#[async_trait]
pub trait UpdateSource: Send + Sync {
    async fn check(&self) -> Result<Option<Arc<dyn PendingUpdate>>, AppError>;
}

/// Managed state: the last update a check found (the launch check or `check_for_update`),
/// and whether an install is running.
#[derive(Default)]
pub struct Updates {
    pending: Mutex<Option<Arc<dyn PendingUpdate>>>,
    /// What the last successful check reported, if it offered a version.
    offered: Mutex<Option<UpdateCheck>>,
    installing: AtomicBool,
}

impl Updates {
    pub fn new() -> Self {
        Self::default()
    }

    fn pending(&self) -> std::sync::MutexGuard<'_, Option<Arc<dyn PendingUpdate>>> {
        // A poisoned slot still holds a whole `Option`; nothing unsafe follows from it.
        self.pending.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn offered_slot(&self) -> std::sync::MutexGuard<'_, Option<UpdateCheck>> {
        // Same as above: always a whole `Option`.
        self.offered.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `get_available_update`: the newer version the last check offered, if any. Always
    /// `None` in mock/dev builds (nothing ever checks there).
    pub fn available(&self) -> Option<UpdateCheck> {
        self.offered_slot().clone()
    }
}

/// Releases the "installing" flag when the install returns (any way).
struct InstallingGuard<'a>(&'a AtomicBool);

impl Drop for InstallingGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// `Ok` in the prod build; `blocked` [`MSG_RELEASE_ONLY`] in mock/dev builds. Both commands
/// call it first.
pub fn require_release_build() -> Result<(), AppError> {
    if cfg!(feature = "prod") {
        Ok(())
    } else {
        Err(AppError::blocked(MSG_RELEASE_ONLY))
    }
}

/// `Ok` unless `pubkey` is empty or still the placeholder.
pub fn require_pubkey(pubkey: Option<&str>) -> Result<(), AppError> {
    match pubkey.map(str::trim) {
        Some(key) if !key.is_empty() && !key.contains(PUBKEY_PLACEHOLDER) => Ok(()),
        _ => Err(AppError::blocked(MSG_NOT_CONFIGURED)),
    }
}

/// `check_for_update`: asks `source`, remembers what it offered for `install`.
pub async fn check(
    source: &dyn UpdateSource,
    updates: &Updates,
    current_version: &str,
) -> Result<UpdateCheck, AppError> {
    let found = source.check().await?;
    let result = match &found {
        Some(update) => UpdateCheck {
            available: true,
            current_version: current_version.to_string(),
            version: Some(update.version()),
            notes: update.notes(),
            date: update.date(),
        },
        None => UpdateCheck {
            available: false,
            current_version: current_version.to_string(),
            version: None,
            notes: None,
            date: None,
        },
    };
    *updates.pending() = found;
    *updates.offered_slot() = result.available.then(|| result.clone());
    tracing::info!(
        current = current_version,
        offered = result.version.as_deref().unwrap_or("none"),
        "checked for updates"
    );
    Ok(result)
}

/// The quiet check at launch (P8-04, prod build only): like [`check`], but any error
/// (offline, GitHub down, bad `latest.json`) is only logged and reads as "nothing new".
/// Returns the offer when a newer version exists. Never downloads or installs.
pub async fn startup_check(
    source: &dyn UpdateSource,
    updates: &Updates,
    current_version: &str,
) -> Option<UpdateCheck> {
    match check(source, updates, current_version).await {
        Ok(found) if found.available => Some(found),
        Ok(_) => None,
        Err(e) => {
            tracing::info!(error = %e.message, "launch update check failed; ignoring");
            None
        }
    }
}

/// What [`install`] needs from the app.
pub struct InstallDeps<'a> {
    pub live: &'a LiveTrading,
    pub dialog: Arc<dyn ConfirmDialog>,
    /// True while an order change or option instruction is in progress
    /// (`safety::order_changes_in_flight`, `InstructionsInFlight::any_busy`).
    pub trading_busy: &'a (dyn Fn() -> bool + Send + Sync),
}

/// `install_update(version)`. `Ok(())` means the package is installed and the caller must
/// restart the app now. Steps, in order:
///
/// 1. Only one install at a time; `version` must be what the last check offered.
/// 2. Refuse (`blocked`) while anything trading-related is being sent.
/// 3. Download and verify the package (no side effects; on failure nothing changes).
/// 4. Native confirm; anything but "Install and restart" → `cancelled_by_user`.
/// 5. Turn live trading off (the usual live-off path: event + audit).
/// 6. Refuse again if something started sending meanwhile (live trading stays off).
/// 7. Install.
pub async fn install(
    deps: InstallDeps<'_>,
    updates: &Updates,
    version: &str,
) -> Result<(), AppError> {
    if updates
        .installing
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err(AppError::blocked(MSG_ALREADY_INSTALLING));
    }
    let _installing = InstallingGuard(&updates.installing);

    let update = updates
        .pending()
        .clone()
        .filter(|u| u.version() == version)
        .ok_or_else(|| AppError::blocked(MSG_CHECK_FIRST))?;

    if (deps.trading_busy)() {
        return Err(AppError::blocked(MSG_TRADING_IN_FLIGHT));
    }

    let bytes = update.download().await?;

    let title = dialog_title(version);
    let dialog = deps.dialog.clone();
    let confirmed = tokio::task::spawn_blocking(move || {
        dialog.confirm(
            &title,
            DIALOG_MESSAGE,
            DIALOG_SAFE_LABEL,
            DIALOG_CONFIRM_LABEL,
        )
    })
    .await
    .map_err(AppError::from)?;
    if !confirmed {
        tracing::info!(version, "update install declined");
        return Err(AppError::cancelled_by_user());
    }

    deps.live.force_off(LIVE_OFF_REASON);

    // Live trading is off, so no new submit, replace or instruction can pass its
    // precheck; anything counted now was already past it.
    if (deps.trading_busy)() {
        return Err(AppError::blocked(MSG_TRADING_IN_FLIGHT));
    }

    tracing::info!(version, "installing update");
    let installer = update.clone();
    tokio::task::spawn_blocking(move || installer.install(&bytes))
        .await
        .map_err(AppError::from)??;
    *updates.pending() = None;
    *updates.offered_slot() = None;
    Ok(())
}

/// Seconds since the epoch → RFC 3339 (`latest.json` `pub_date`).
pub fn rfc3339_from_unix(secs: i64) -> Option<String> {
    chrono::DateTime::<chrono::Utc>::from_timestamp(secs, 0).map(|d| d.to_rfc3339())
}

/// The real updater (`tauri-plugin-updater`), prod build only.
#[cfg(feature = "prod")]
pub mod plugin {
    use std::sync::Arc;

    use async_trait::async_trait;
    use tauri::{AppHandle, Emitter as _, Manager as _};
    use tauri_plugin_updater::UpdaterExt as _;

    use super::{
        MSG_CHECK_FAILED, MSG_DOWNLOAD_FAILED, MSG_INSTALL_FAILED, PendingUpdate, UpdateSource,
    };
    use crate::error::AppError;

    /// The configured `plugins.updater.pubkey`, if any.
    pub fn configured_pubkey(app: &AppHandle) -> Option<String> {
        app.config()
            .plugins
            .0
            .get("updater")
            .and_then(|u| u.get("pubkey"))
            .and_then(|k| k.as_str())
            .map(String::from)
    }

    /// P8-04: checks once, in the background, right after launch. Skipped when the
    /// updater key isn't configured. A newer version is stored (for
    /// `get_available_update` and a later `install_update`) and sent to the main window as
    /// `update-available`. Errors are only logged; nothing is downloaded or installed.
    pub fn spawn_startup_check(app: &AppHandle) {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            if super::require_pubkey(configured_pubkey(&app).as_deref()).is_err() {
                tracing::info!("updater not configured; skipping the launch update check");
                return;
            }
            let updates = app.state::<super::Updates>();
            let source = PluginSource(app.clone());
            let Some(found) = super::startup_check(&source, &updates, crate::config::VERSION).await
            else {
                return;
            };
            if let Err(e) = app.emit_to("main", super::EVENT_UPDATE_AVAILABLE, &found) {
                tracing::warn!(error = %e, "couldn't emit update-available");
            }
        });
    }

    pub struct PluginSource(pub AppHandle);

    #[async_trait]
    impl UpdateSource for PluginSource {
        async fn check(&self) -> Result<Option<Arc<dyn PendingUpdate>>, AppError> {
            let app = self.0.clone();
            let updater = self
                .0
                .updater_builder()
                // Windows: the plugin exits the process itself once the installer starts
                // (skipping Tauri's cleanup), so release the single-instance lock first or
                // the relaunched app could take the old one for still running.
                .on_before_exit(move || {
                    tracing::info!("exiting for the update installer");
                    tauri_plugin_single_instance::destroy(&app);
                })
                .build()
                .map_err(|e| AppError::internal_with_cause(MSG_CHECK_FAILED, e))?;
            match updater.check().await {
                Ok(Some(update)) => Ok(Some(Arc::new(PluginUpdate(update)))),
                Ok(None) => Ok(None),
                Err(e) => {
                    tracing::warn!(error = %e, "update check failed");
                    Err(AppError::network(MSG_CHECK_FAILED))
                }
            }
        }
    }

    struct PluginUpdate(tauri_plugin_updater::Update);

    #[async_trait]
    impl PendingUpdate for PluginUpdate {
        fn version(&self) -> String {
            self.0.version.clone()
        }

        fn notes(&self) -> Option<String> {
            self.0.body.clone().filter(|b| !b.trim().is_empty())
        }

        fn date(&self) -> Option<String> {
            self.0
                .date
                .and_then(|d| super::rfc3339_from_unix(d.unix_timestamp()))
        }

        async fn download(&self) -> Result<Vec<u8>, AppError> {
            self.0.download(|_, _| {}, || {}).await.map_err(|e| {
                tracing::warn!(error = %e, "update download or signature check failed");
                AppError::network(MSG_DOWNLOAD_FAILED)
            })
        }

        fn install(&self, bytes: &[u8]) -> Result<(), AppError> {
            self.0
                .install(bytes)
                .map_err(|e| AppError::internal_with_cause(MSG_INSTALL_FAILED, e))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use super::*;
    use crate::error::ErrorKind;
    use crate::safety::dialog::fake::FakeDialog;
    use crate::safety::live::test_support::{live, turn_on};

    /// A scripted update. `install` records whether live trading was on at that moment.
    struct FakeUpdate {
        version: String,
        live: Arc<LiveTrading>,
        downloads: AtomicUsize,
        installed_with_live_on: Mutex<Vec<bool>>,
        download_fails: bool,
    }

    impl FakeUpdate {
        fn new(version: &str, live: Arc<LiveTrading>) -> Arc<Self> {
            Arc::new(Self {
                version: version.into(),
                live,
                downloads: AtomicUsize::new(0),
                installed_with_live_on: Mutex::new(vec![]),
                download_fails: false,
            })
        }
        fn installs(&self) -> Vec<bool> {
            self.installed_with_live_on.lock().expect("lock").clone()
        }
    }

    #[async_trait]
    impl PendingUpdate for FakeUpdate {
        fn version(&self) -> String {
            self.version.clone()
        }
        fn notes(&self) -> Option<String> {
            Some("Fixes.".into())
        }
        fn date(&self) -> Option<String> {
            rfc3339_from_unix(1_765_238_400)
        }
        async fn download(&self) -> Result<Vec<u8>, AppError> {
            self.downloads.fetch_add(1, Ordering::SeqCst);
            if self.download_fails {
                Err(AppError::network(MSG_DOWNLOAD_FAILED))
            } else {
                Ok(vec![1, 2, 3])
            }
        }
        fn install(&self, bytes: &[u8]) -> Result<(), AppError> {
            assert_eq!(bytes, [1, 2, 3]);
            self.installed_with_live_on
                .lock()
                .expect("lock")
                .push(self.live.is_on());
            Ok(())
        }
    }

    struct Source(Option<Arc<dyn PendingUpdate>>);

    #[async_trait]
    impl UpdateSource for Source {
        async fn check(&self) -> Result<Option<Arc<dyn PendingUpdate>>, AppError> {
            Ok(self.0.clone())
        }
    }

    async fn checked(update: Arc<FakeUpdate>) -> Updates {
        let updates = Updates::new();
        let found = check(&Source(Some(update)), &updates, "0.1.0")
            .await
            .expect("check");
        assert!(found.available);
        updates
    }

    fn never_busy() -> impl Fn() -> bool + Send + Sync {
        || false
    }

    #[cfg(not(feature = "prod"))]
    #[test]
    fn mock_build_refuses_updates() {
        let err = require_release_build().expect_err("mock build");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, MSG_RELEASE_ONLY);
    }

    #[cfg(feature = "prod")]
    #[test]
    fn prod_build_allows_updates() {
        assert!(require_release_build().is_ok());
    }

    #[test]
    fn placeholder_or_missing_pubkey_is_not_configured() {
        for key in [None, Some(""), Some("  "), Some(PUBKEY_PLACEHOLDER)] {
            let err = require_pubkey(key).expect_err("not configured");
            assert_eq!(err.kind, ErrorKind::Blocked);
            assert_eq!(err.message, MSG_NOT_CONFIGURED);
        }
        assert!(require_pubkey(Some("dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWdu")).is_ok());
    }

    #[test]
    fn config_has_the_github_endpoint_and_a_pubkey_entry() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).expect("valid config");
        let updater = &conf["plugins"]["updater"];
        assert_eq!(
            updater["endpoints"],
            serde_json::json!([
                "https://github.com/Maetek-Technologies/investpro/releases/latest/download/latest.json"
            ])
        );
        assert!(updater["pubkey"].is_string());
        // Updater artifacts (which need the signing key) are made by release builds only
        // (`tauri.release.conf.json`), so `pnpm tauri build` works without the key.
        assert!(conf["bundle"].get("createUpdaterArtifacts").is_none());
        let release: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.release.conf.json")).expect("valid");
        assert_eq!(release["bundle"]["createUpdaterArtifacts"], true);
    }

    #[tokio::test]
    async fn check_reports_none_and_some() {
        let (live, _) = live();
        let updates = Updates::new();
        let none = check(&Source(None), &updates, "0.1.0")
            .await
            .expect("check");
        assert_eq!(
            none,
            UpdateCheck {
                available: false,
                current_version: "0.1.0".into(),
                version: None,
                notes: None,
                date: None,
            }
        );
        let some = check(
            &Source(Some(FakeUpdate::new("0.2.0", live))),
            &updates,
            "0.1.0",
        )
        .await
        .expect("check");
        assert_eq!(some.version.as_deref(), Some("0.2.0"));
        assert_eq!(some.notes.as_deref(), Some("Fixes."));
        assert_eq!(some.date.as_deref(), Some("2025-12-09T00:00:00+00:00"));
        let json = serde_json::to_value(&some).expect("json");
        assert_eq!(json["currentVersion"], "0.1.0");
        assert_eq!(json["available"], true);
    }

    struct FailingSource;

    #[async_trait]
    impl UpdateSource for FailingSource {
        async fn check(&self) -> Result<Option<Arc<dyn PendingUpdate>>, AppError> {
            Err(AppError::network(MSG_CHECK_FAILED))
        }
    }

    #[tokio::test]
    async fn startup_check_ignores_errors_and_reports_only_a_newer_version() {
        let (live, _) = live();
        let updates = Updates::new();
        assert_eq!(startup_check(&FailingSource, &updates, "0.1.0").await, None);
        assert_eq!(updates.available(), None);
        assert_eq!(startup_check(&Source(None), &updates, "0.1.0").await, None);
        assert_eq!(updates.available(), None);

        let update = FakeUpdate::new("0.2.0", live.clone());
        let found = startup_check(&Source(Some(update.clone())), &updates, "0.1.0")
            .await
            .expect("offered");
        assert_eq!(found.version.as_deref(), Some("0.2.0"));
        assert_eq!(updates.available(), Some(found));
        // It only looks: nothing downloaded or installed, live trading untouched.
        assert_eq!(update.downloads.load(Ordering::SeqCst), 0);
        assert!(update.installs().is_empty());
        assert!(!live.is_on());
    }

    #[tokio::test]
    async fn the_launch_offer_installs_only_through_the_guard() {
        let (live, _) = live();
        turn_on(&live).await;
        let update = FakeUpdate::new("0.2.0", live.clone());
        let updates = Updates::new();
        startup_check(&Source(Some(update.clone())), &updates, "0.1.0")
            .await
            .expect("offered");
        let busy = never_busy();
        // Declining the native dialog installs nothing and keeps the offer.
        let err = install(
            InstallDeps {
                live: &live,
                dialog: Arc::new(FakeDialog::answers([false])),
                trading_busy: &busy,
            },
            &updates,
            "0.2.0",
        )
        .await
        .expect_err("declined");
        assert_eq!(err.kind, ErrorKind::CancelledByUser);
        assert!(update.installs().is_empty());
        assert!(updates.available().is_some(), "still offered");
        // Confirming turns live trading off first, then clears the offer.
        install(
            InstallDeps {
                live: &live,
                dialog: Arc::new(FakeDialog::answers([true])),
                trading_busy: &busy,
            },
            &updates,
            "0.2.0",
        )
        .await
        .expect("installed");
        assert_eq!(update.installs(), vec![false]);
        assert_eq!(updates.available(), None);
    }

    #[tokio::test]
    async fn a_later_check_without_an_update_clears_the_offer() {
        let (live, _) = live();
        let updates = checked(FakeUpdate::new("0.2.0", live)).await;
        assert!(updates.available().is_some());
        check(&Source(None), &updates, "0.1.0")
            .await
            .expect("check");
        assert_eq!(updates.available(), None);
    }

    #[tokio::test]
    async fn install_turns_live_trading_off_before_installing() {
        let (live, rec) = live();
        turn_on(&live).await;
        assert!(live.is_on());
        let update = FakeUpdate::new("0.2.0", live.clone());
        let updates = checked(update.clone()).await;
        let dialog = Arc::new(FakeDialog::answers([true]));
        let busy = never_busy();
        install(
            InstallDeps {
                live: &live,
                dialog: dialog.clone(),
                trading_busy: &busy,
            },
            &updates,
            "0.2.0",
        )
        .await
        .expect("installed");
        assert_eq!(update.installs(), vec![false], "live was off at install");
        assert!(!live.is_on());
        assert_eq!(rec.emitted().last(), Some(&false));
        let shown = dialog.shown.lock().expect("lock").clone();
        assert_eq!(
            shown,
            vec![(
                "Install InvestPro 0.2.0 and restart?".to_string(),
                DIALOG_MESSAGE.to_string()
            )]
        );
    }

    #[tokio::test]
    async fn install_refuses_while_an_order_change_is_in_flight() {
        let (live, _) = live();
        turn_on(&live).await;
        let update = FakeUpdate::new("0.2.0", live.clone());
        let updates = checked(update.clone()).await;
        let dialog = Arc::new(FakeDialog::answers([true]));
        let busy = || true;
        let err = install(
            InstallDeps {
                live: &live,
                dialog: dialog.clone(),
                trading_busy: &busy,
            },
            &updates,
            "0.2.0",
        )
        .await
        .expect_err("busy");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, MSG_TRADING_IN_FLIGHT);
        // Refused before anything happened: no download, no dialog, live untouched.
        assert_eq!(update.downloads.load(Ordering::SeqCst), 0);
        assert!(dialog.shown.lock().expect("lock").is_empty());
        assert!(update.installs().is_empty());
        assert!(live.is_on());
    }

    #[tokio::test]
    async fn install_refuses_if_a_send_started_during_the_dialog() {
        let (live, _) = live();
        turn_on(&live).await;
        let update = FakeUpdate::new("0.2.0", live.clone());
        let updates = checked(update.clone()).await;
        let dialog = Arc::new(FakeDialog::answers([true]));
        // Idle before the dialog, busy after it.
        let calls = AtomicUsize::new(0);
        let busy = move || calls.fetch_add(1, Ordering::SeqCst) > 0;
        let err = install(
            InstallDeps {
                live: &live,
                dialog,
                trading_busy: &busy,
            },
            &updates,
            "0.2.0",
        )
        .await
        .expect_err("busy after the dialog");
        assert_eq!(err.message, MSG_TRADING_IN_FLIGHT);
        assert!(update.installs().is_empty());
        assert!(!live.is_on(), "live trading stays off");
    }

    #[tokio::test]
    async fn declining_the_dialog_installs_nothing_and_leaves_live_on() {
        let (live, _) = live();
        turn_on(&live).await;
        let update = FakeUpdate::new("0.2.0", live.clone());
        let updates = checked(update.clone()).await;
        let busy = never_busy();
        let err = install(
            InstallDeps {
                live: &live,
                dialog: Arc::new(FakeDialog::answers([false])),
                trading_busy: &busy,
            },
            &updates,
            "0.2.0",
        )
        .await
        .expect_err("declined");
        assert_eq!(err.kind, ErrorKind::CancelledByUser);
        assert!(update.installs().is_empty());
        assert!(live.is_on());
    }

    #[tokio::test]
    async fn a_failed_download_shows_no_dialog_and_leaves_live_on() {
        let (live, _) = live();
        turn_on(&live).await;
        let update = Arc::new(FakeUpdate {
            download_fails: true,
            ..Arc::into_inner(FakeUpdate::new("0.2.0", live.clone())).expect("sole owner")
        });
        let updates = checked(update.clone()).await;
        let dialog = Arc::new(FakeDialog::answers([true]));
        let busy = never_busy();
        let err = install(
            InstallDeps {
                live: &live,
                dialog: dialog.clone(),
                trading_busy: &busy,
            },
            &updates,
            "0.2.0",
        )
        .await
        .expect_err("download failed");
        assert_eq!(err.message, MSG_DOWNLOAD_FAILED);
        assert!(dialog.shown.lock().expect("lock").is_empty());
        assert!(live.is_on());
    }

    #[tokio::test]
    async fn install_needs_a_matching_checked_update() {
        let (live, _) = live();
        let busy = never_busy();
        let deps = |dialog: Arc<FakeDialog>| InstallDeps {
            live: &live,
            dialog,
            trading_busy: &busy,
        };
        // Never checked.
        let err = install(
            deps(Arc::new(FakeDialog::default())),
            &Updates::new(),
            "0.2.0",
        )
        .await
        .expect_err("no check");
        assert_eq!(err.message, MSG_CHECK_FIRST);
        // Checked, but a different version is asked for.
        let updates = checked(FakeUpdate::new("0.2.0", live.clone())).await;
        let err = install(deps(Arc::new(FakeDialog::default())), &updates, "0.3.0")
            .await
            .expect_err("other version");
        assert_eq!(err.message, MSG_CHECK_FIRST);
    }

    #[tokio::test]
    async fn only_one_install_at_a_time() {
        let (live, _) = live();
        let updates = checked(FakeUpdate::new("0.2.0", live.clone())).await;
        updates.installing.store(true, Ordering::SeqCst);
        let busy = never_busy();
        let err = install(
            InstallDeps {
                live: &live,
                dialog: Arc::new(FakeDialog::answers([true])),
                trading_busy: &busy,
            },
            &updates,
            "0.2.0",
        )
        .await
        .expect_err("already installing");
        assert_eq!(err.message, MSG_ALREADY_INSTALLING);
        // The flag belongs to the running install: a refused call doesn't clear it.
        assert!(updates.installing.load(Ordering::SeqCst));
    }
}
