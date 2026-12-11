//! The one way to the Anthropic API (SAFETY.md C-1, C-10). [`CoachGate`] owns the client,
//! the key, the consent, the settings and the spend rows, and hands the client to nobody:
//! a coach request goes through [`CoachGate::messages`] or [`CoachGate::messages_stream`],
//! which run
//!
//! 1. [`CoachGate::preflight`]: consent to the current text, not opted out, a key, and the
//!    month's total plus this request's worst case within the cap. The worst case is
//!    reserved in the database, so requests running together can't pass the cap;
//! 2. the request, stopped at once by an opt-out or the key's removal;
//! 3. [`Permit::settle`]: the real cost replaces the reservation.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use chrono::{DateTime, FixedOffset, Utc};
use secrecy::{ExposeSecret, SecretString};
use serde::Serialize;
use serde_json::Value;
use tokio::sync::{mpsc, watch};

use super::api::{AnthropicApi, CoachError, MessagesResponse, StreamEvent, check_body};
use super::consent::{CONSENT_VERSION, ConsentRecord, MSG_CONSENT_CHANGED};
use super::key::CoachKey;
use super::route::CoachRoute;
use super::settings::{CoachSettings, CoachSettingsPatch, RouteSettings};
use super::spend::{self, CoachUsage, Settlement};
use crate::db::Db;
use crate::error::{AppError, ErrorKind};

/// No consent, opted out or no key.
pub const MSG_COACH_OFF: &str = "The coach is off. Turn it on in Settings.";
pub const MSG_CONSENT_FIRST: &str = "Review what the coach sends and accept it first.";
/// The coach is off now, but the choice isn't on disk.
pub const MSG_OFF_NOT_SAVED: &str = "The coach is off, but the app couldn't save that. It may be on again after a restart. If it is, turn it off again.";
pub const MSG_KEY_NOT_DELETED: &str = "The coach is off, but the app couldn't delete your key. It may be on again after a restart. If it is, remove the key again.";
pub const MSG_KEY_EMPTY: &str = "Paste your Anthropic API key.";
pub const MSG_CANT_REACH: &str = "Couldn't reach Anthropic. Check your connection and try again.";
pub const MSG_BAD_MONTH: &str = "Use a month like 2026-12.";

/// The local time, for the calendar month; tests use a fixed one.
pub type LocalClock = Arc<dyn Fn() -> DateTime<FixedOffset> + Send + Sync>;

/// IPC.md `CoachStatus`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoachStatus {
    pub enabled: bool,
    pub consented_version: Option<u32>,
    pub current_consent_version: u32,
    pub key_set: bool,
    pub opted_out: bool,
    pub month: String,
    pub spent: String,
    pub cap: String,
    pub cap_reached: bool,
    pub build: &'static str,
}

struct State {
    consent: ConsentRecord,
    settings: CoachSettings,
}

pub struct CoachGate {
    api: Arc<dyn AnthropicApi>,
    key: Arc<CoachKey>,
    db: Arc<Db>,
    clock: LocalClock,
    /// Held while a reservation is made and while consent changes, so no reservation can
    /// slip in after an opt-out. Never held across an `await`.
    state: Mutex<State>,
    /// Changes on every opt-out and key removal; running requests watch it and stop.
    revoked: watch::Sender<u64>,
}

impl CoachGate {
    /// `key` must be the one behind `api`'s key supplier. Never fails: what can't be read
    /// counts as "no consent" and the lowest cap.
    pub fn load(
        db: Arc<Db>,
        api: Arc<dyn AnthropicApi>,
        key: Arc<CoachKey>,
        clock: LocalClock,
    ) -> Arc<Self> {
        match spend::recover(&db) {
            Ok(0) => {}
            Ok(rows) => tracing::info!(rows, "coach requests cut short by the last exit"),
            Err(e) => tracing::error!(error = %e.message, "couldn't check the coach's usage rows"),
        }
        Arc::new(Self {
            api,
            key,
            clock,
            state: Mutex::new(State {
                consent: ConsentRecord::load(&db),
                settings: CoachSettings::load(&db),
            }),
            db,
            revoked: watch::Sender::new(0),
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// SQLite and the keychain block: keep them off the async runtime.
    async fn blocking<T: Send + 'static>(
        self: &Arc<Self>,
        f: impl FnOnce(&Arc<Self>) -> Result<T, AppError> + Send + 'static,
    ) -> Result<T, AppError> {
        let this = self.clone();
        tokio::task::spawn_blocking(move || f(&this))
            .await
            .map_err(AppError::from)?
    }

    fn revoke(&self) {
        self.revoked.send_modify(|n| *n += 1);
    }

    // -----------------------------------------------------------------------------------
    // Requests
    // -----------------------------------------------------------------------------------

    fn check_enabled(&self, state: &State) -> Result<(), AppError> {
        if state.consent.is_current() && self.key.is_set() {
            Ok(())
        } else {
            Err(AppError::blocked(MSG_COACH_OFF))
        }
    }

    /// `blocked` while the coach is off. For commands that may answer from the cache,
    /// without a request: they are refused too.
    pub async fn ensure_on(self: &Arc<Self>) -> Result<(), AppError> {
        self.blocking(|gate| {
            let state = gate.state();
            gate.check_enabled(&state)
        })
        .await
    }

    /// What every coach request must pass before anything is sent, `count_tokens`
    /// included. `body` is the exact request body: its model, `max_tokens` and size give
    /// the worst case. Errors: `blocked` (coach off, cap reached), or the error of
    /// `count_tokens` (large bodies only). Nothing is reserved on an error.
    pub async fn preflight(
        self: &Arc<Self>,
        route: CoachRoute,
        body: &Value,
    ) -> Result<Permit, AppError> {
        check_body(body)?;
        let mut revoked = self
            .blocking(|gate| {
                let state = gate.state();
                gate.check_enabled(&state)?;
                Ok(gate.revoked.subscribe())
            })
            .await?;

        let size = body.to_string().len();
        let input_tokens = if size > spend::COUNT_TOKENS_ABOVE {
            // The output alone may not fit any more. Then the prompt isn't sent to be
            // counted, since nothing could follow.
            let least = spend::worst_case(body, 0)?;
            self.blocking(move |gate| {
                let cap = gate.state().settings.monthly_cap;
                spend::check_room(&gate.db, (gate.clock)(), least, cap)
            })
            .await?;
            let counted = tokio::select! {
                biased;
                _ = revoked.changed() => Err(CoachError::Cancelled),
                counted = self.api.count_tokens(body.clone()) => counted,
            }?;
            spend::pad_counted_tokens(counted)
        } else {
            spend::guess_input_tokens(size)
        };
        let estimate = spend::worst_case(body, input_tokens)?;
        let model = body["model"].as_str().unwrap_or_default().to_owned();

        self.blocking(move |gate| {
            let state = gate.state();
            // Again, under the same lock as the reservation: consent and key as of now.
            gate.check_enabled(&state)?;
            if revoked.has_changed().unwrap_or(true) {
                return Err(AppError::blocked(MSG_COACH_OFF));
            }
            let cap = state.settings.monthly_cap;
            let id = spend::reserve(&gate.db, (gate.clock)(), route, &model, estimate, cap)?;
            Ok(Permit {
                gate: gate.clone(),
                id,
                revoked,
                settled: false,
            })
        })
        .await
    }

    /// A non-streamed request with everything above. Check the answer with
    /// [`MessagesResponse::finish`]; its cost is already counted either way. Dropping the
    /// future stops the request and counts its reserved amount.
    pub async fn messages(
        self: &Arc<Self>,
        route: CoachRoute,
        body: Value,
        timeout: Duration,
    ) -> Result<MessagesResponse, AppError> {
        let mut permit = self.preflight(route, &body).await?;
        let result = tokio::select! {
            biased;
            () = permit.revoked() => Err(CoachError::Cancelled),
            result = self.api.messages(body, timeout) => result,
        };
        permit.settle(&result).await;
        Ok(result?)
    }

    /// Like [`CoachGate::messages`], streamed to `tx`. Dropping the receiver stops it.
    pub async fn messages_stream(
        self: &Arc<Self>,
        route: CoachRoute,
        body: Value,
        tx: mpsc::Sender<StreamEvent>,
    ) -> Result<MessagesResponse, AppError> {
        let mut permit = self.preflight(route, &body).await?;
        let result = tokio::select! {
            biased;
            () = permit.revoked() => Err(CoachError::Cancelled),
            result = self.api.messages_stream(body, tx) => result,
        };
        permit.settle(&result).await;
        Ok(result?)
    }

    /// How many opt-outs and key removals there have been. Code that keeps coach state in
    /// memory (a conversation, a late answer) must drop it when this changes.
    pub fn revocations(&self) -> u64 {
        *self.revoked.borrow()
    }

    /// The model and effort chosen for `route`.
    pub fn route_settings(&self, route: CoachRoute) -> RouteSettings {
        self.state().settings.route(route)
    }

    // -----------------------------------------------------------------------------------
    // Commands
    // -----------------------------------------------------------------------------------

    pub async fn status(self: &Arc<Self>) -> Result<CoachStatus, AppError> {
        self.blocking(|gate| {
            let (consent, cap) = {
                let state = gate.state();
                (state.consent.clone(), state.settings.monthly_cap)
            };
            let month = spend::month_of((gate.clock)());
            let (total, usage) = spend::usage(&gate.db, &month, cap)?;
            let key_set = gate.key.is_set();
            Ok(CoachStatus {
                enabled: consent.is_current() && key_set,
                consented_version: consent.version,
                current_consent_version: CONSENT_VERSION,
                key_set,
                opted_out: consent.opted_out,
                month,
                spent: usage.spent,
                cap: usage.cap,
                cap_reached: total >= cap,
                build: crate::config::BUILD,
            })
        })
        .await
    }

    pub async fn accept_consent(self: &Arc<Self>, version: u32) -> Result<CoachStatus, AppError> {
        if version != CONSENT_VERSION {
            return Err(AppError::new(ErrorKind::Validation, MSG_CONSENT_CHANGED));
        }
        self.blocking(|gate| {
            let mut state = gate.state();
            let record = ConsentRecord::accepted(Utc::now());
            record.save(&gate.db)?;
            state.consent = record;
            Ok(())
        })
        .await?;
        self.status().await
    }

    /// Stops every running request and refuses new ones, even if saving the choice fails
    /// (then the error says so). The key, usage and cache stay.
    pub async fn opt_out(self: &Arc<Self>) -> Result<CoachStatus, AppError> {
        self.blocking(|gate| {
            let mut state = gate.state();
            state.consent = ConsentRecord::declined();
            gate.revoke();
            state.consent.save(&gate.db).map_err(|e| {
                tracing::error!(error = %e.message, "couldn't save the coach opt-out");
                AppError::new(e.kind, MSG_OFF_NOT_SAVED)
            })
        })
        .await?;
        self.status().await
    }

    /// C-1: checks the key with the free models list, then saves it. Needs consent first:
    /// the check is already a request to Anthropic. A rejected key is never saved and the
    /// previous one stays.
    pub async fn set_key(
        self: &Arc<Self>,
        key: SecretString,
        passphrase: Option<SecretString>,
    ) -> Result<CoachStatus, AppError> {
        let key = SecretString::from(key.expose_secret().trim().to_owned());
        if key.expose_secret().is_empty() {
            return Err(AppError::validation(BTreeMap::from([(
                "key".to_owned(),
                MSG_KEY_EMPTY.to_owned(),
            )])));
        }
        self.key.check_passphrase_given(passphrase.as_ref())?;
        let mut revoked = self
            .blocking(|gate| {
                if !gate.state().consent.is_current() {
                    return Err(AppError::blocked(MSG_CONSENT_FIRST));
                }
                Ok(gate.revoked.subscribe())
            })
            .await?;
        let checked = tokio::select! {
            biased;
            _ = revoked.changed() => Err(CoachError::Cancelled),
            checked = self.api.validate_key(&key) => checked,
        };
        checked.map_err(|e| match e {
            CoachError::Network
            | CoachError::Dropped
            | CoachError::Timeout
            | CoachError::Interrupted => AppError::network(MSG_CANT_REACH),
            e => e.into(),
        })?;
        self.blocking(move |gate| {
            gate.key.save(key, passphrase.as_ref(), || {
                !revoked.has_changed().unwrap_or(true)
            })
        })
        .await?;
        self.status().await
    }

    /// Stops using the key at once, then deletes it. If deleting fails the key still isn't
    /// used again in this run, and the error says a restart may bring it back. The caller has already asked the user
    /// with the native dialog.
    pub async fn forget_key(self: &Arc<Self>) -> Result<CoachStatus, AppError> {
        self.key.clear_memory();
        self.revoke();
        self.blocking(|gate| {
            gate.key.delete().map_err(|e| {
                tracing::error!(error = %e.message, "couldn't delete the coach's key");
                AppError::new(e.kind, MSG_KEY_NOT_DELETED)
            })
        })
        .await?;
        self.status().await
    }

    /// Linux fallback: see [`CoachKey::use_passphrase`].
    pub async fn use_passphrase(self: &Arc<Self>, passphrase: SecretString) {
        let done = self
            .blocking(move |gate| {
                gate.key
                    .use_passphrase(&passphrase, std::time::Instant::now());
                Ok(())
            })
            .await;
        if let Err(e) = done {
            tracing::warn!(error = %e.message, "couldn't open the coach's sign-in file");
        }
    }

    pub fn settings(&self) -> CoachSettings {
        self.state().settings.clone()
    }

    pub async fn update_settings(
        self: &Arc<Self>,
        patch: CoachSettingsPatch,
    ) -> Result<CoachSettings, AppError> {
        self.blocking(move |gate| {
            let mut state = gate.state();
            let next = state.settings.patched(patch)?;
            next.save(&gate.db)?;
            state.settings = next.clone();
            Ok(next)
        })
        .await
    }

    /// `month` defaults to the current one.
    pub async fn usage(self: &Arc<Self>, month: Option<String>) -> Result<CoachUsage, AppError> {
        if month.as_deref().is_some_and(|m| !spend::is_month(m)) {
            return Err(AppError::validation(BTreeMap::from([(
                "month".to_owned(),
                MSG_BAD_MONTH.to_owned(),
            )])));
        }
        self.blocking(move |gate| {
            let cap = gate.state().settings.monthly_cap;
            let month = month.unwrap_or_else(|| spend::month_of((gate.clock)()));
            Ok(spend::usage(&gate.db, &month, cap)?.1)
        })
        .await
    }
}

/// Leave to send one request, with its worst-case cost reserved. Give the result to
/// [`Permit::settle`]; a permit that is dropped instead keeps the reserved amount counted.
pub struct Permit {
    gate: Arc<CoachGate>,
    /// The `coach_usage` row.
    id: i64,
    revoked: watch::Receiver<u64>,
    settled: bool,
}

impl Permit {
    /// Resolves when the user opts out or removes the key: stop the request.
    pub async fn revoked(&mut self) {
        // The sender lives in `self.gate`, so this only returns on a change.
        let _ = self.revoked.changed().await;
    }

    /// Records what the request cost: from its usage when the API reported it (refused and
    /// cut-off answers too), the reserved amount when it may have been billed but we don't
    /// know (cancelled, timed out, connection lost), nothing when it wasn't billed. A
    /// database error is only logged: the reservation stays, so it still counts.
    pub async fn settle(mut self, result: &Result<MessagesResponse, CoachError>) {
        let settlement = Settlement::of(result);
        self.settled = true;
        let id = self.id;
        let saved = self
            .gate
            .blocking(move |gate| spend::settle(&gate.db, id, &settlement))
            .await;
        if let Err(e) = saved {
            tracing::error!(error = %e.message, "couldn't record a coach request's cost");
        }
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        if self.settled {
            return;
        }
        let (gate, id) = (self.gate.clone(), self.id);
        let settle = move || {
            if let Err(e) = spend::settle_dropped(&gate.db, id) {
                tracing::error!(error = %e.message, "couldn't record a dropped coach request");
            }
        };
        // If this can't run any more (the app is closing), `spend::recover` does it.
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => drop(runtime.spawn_blocking(settle)),
            Err(_) => settle(),
        }
    }
}

#[cfg(test)]
mod tests;
