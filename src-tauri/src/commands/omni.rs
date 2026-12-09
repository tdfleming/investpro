//! `commands/omni.rs` group (docs/IPC.md, tasks P4-01…P4-03). Thin wrappers: pick the
//! selected account, call the service in `crate::omni`, map errors.
//!
//! Omni only reads and fills in forms (SAFETY.md S-13): none of these commands can send,
//! change or cancel an order.

use tauri::State;

use crate::clearstreet::ClearStreetApi;
use crate::clearstreet::models::{EntitlementAgreementResource, Message, Thread};
use crate::error::{AppError, ErrorKind};
use crate::omni::actions::{ActionResult, OTHER_ACCOUNT_MESSAGE, action_to_drafts};
use crate::omni::poller::OmniPoller;
use crate::omni::{self, EntitlementStatus, SendResult, ShownAgreement};
use crate::pollers::PollerKind;
use crate::state::AppState;

fn selected_account(state: &AppState) -> Result<i64, AppError> {
    state
        .session
        .selected_account_id()
        .ok_or_else(AppError::not_connected)
}

/// The selected account right now (`None` when not connected).
type SelectedFn<'a> = &'a (dyn Fn() -> Option<i64> + Send + Sync);

/// User-facing refusal when the UI's idea of the selected account is out of date.
pub const ACCOUNT_CHANGED_MESSAGE: &str = "The selected account changed. Try again.";

/// The pre-call account check (IPC.md): `expected` is the account the UI believes is
/// selected. Refused with `validation` before any API call when it isn't the selected
/// account; `not_connected` when nothing is selected.
pub fn expect_account(selected: Option<i64>, expected: i64) -> Result<i64, AppError> {
    match selected {
        None => Err(AppError::not_connected()),
        Some(a) if a == expected => Ok(a),
        Some(_) => Err(AppError::new(
            ErrorKind::Validation,
            ACCOUNT_CHANGED_MESSAGE,
        )),
    }
}

/// Service behind `omni_send`: checks the account, sends, and starts polling the answer
/// only if the account is still selected afterwards. Returns whether polling started.
pub async fn send_for_account(
    api: &dyn ClearStreetApi,
    poller: &OmniPoller,
    selected: SelectedFn<'_>,
    expected: i64,
    thread_id: Option<&str>,
    text: &str,
) -> Result<(SendResult, bool), AppError> {
    let account_id = expect_account(selected(), expected)?;
    let sent = omni::send(api, account_id, thread_id, text).await?;
    // The account changed while sending: don't poll the answer under the new account (the
    // UI drops this result too).
    let tracked = selected() == Some(account_id);
    if tracked {
        poller.track(&sent.response_id, &sent.thread_id, account_id);
    }
    Ok((sent, tracked))
}

/// Service behind `omni_enable`: checks the account, then records consent.
pub async fn enable_for_account(
    api: &dyn ClearStreetApi,
    selected: SelectedFn<'_>,
    expected: i64,
    agreements: &[ShownAgreement],
) -> Result<(), AppError> {
    let account_id = expect_account(selected(), expected)?;
    omni::enable(api, account_id, agreements).await
}

/// Service behind `omni_action_to_drafts`: checks the account before and after
/// converting (a result computed across an account switch belongs to the old account).
pub async fn action_for_account(
    api: &dyn ClearStreetApi,
    poller: &OmniPoller,
    selected: SelectedFn<'_>,
    expected: i64,
    response_id: &str,
    action_id: &str,
) -> Result<ActionResult, AppError> {
    let account_id = expect_account(selected(), expected)?;
    let result = action_to_drafts(api, poller, account_id, response_id, action_id).await?;
    if selected() != Some(account_id) {
        return Err(AppError::new(ErrorKind::Validation, OTHER_ACCOUNT_MESSAGE));
    }
    Ok(result)
}

#[tauri::command]
pub async fn omni_entitlement_status(
    state: State<'_, AppState>,
) -> Result<EntitlementStatus, AppError> {
    let account_id = selected_account(&state)?;
    omni::entitlement_status(state.api.as_ref(), account_id).await
}

#[tauri::command]
pub async fn omni_agreements(
    state: State<'_, AppState>,
) -> Result<Vec<EntitlementAgreementResource>, AppError> {
    selected_account(&state)?;
    omni::agreements(state.api.as_ref()).await
}

#[tauri::command]
pub async fn omni_enable(
    account_id: i64,
    agreements: Vec<ShownAgreement>,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    let session = state.session.clone();
    let selected = move || session.selected_account_id();
    enable_for_account(state.api.as_ref(), &selected, account_id, &agreements).await
}

#[tauri::command]
pub async fn omni_opt_out(state: State<'_, AppState>) -> Result<(), AppError> {
    let account_id = selected_account(&state)?;
    omni::opt_out(state.api.as_ref(), account_id).await
}

#[tauri::command]
pub async fn omni_list_threads(state: State<'_, AppState>) -> Result<Vec<Thread>, AppError> {
    let account_id = selected_account(&state)?;
    omni::list_threads(state.api.as_ref(), account_id).await
}

#[tauri::command]
pub async fn omni_get_messages(
    thread_id: String,
    state: State<'_, AppState>,
) -> Result<Vec<Message>, AppError> {
    let account_id = selected_account(&state)?;
    omni::get_messages(state.api.as_ref(), account_id, &thread_id).await
}

/// Sends the turn, then starts polling its response (`omni-response` events follow).
#[tauri::command]
pub async fn omni_send(
    account_id: i64,
    thread_id: Option<String>,
    text: String,
    state: State<'_, AppState>,
) -> Result<SendResult, AppError> {
    let session = state.session.clone();
    let selected = move || session.selected_account_id();
    let (sent, tracked) = send_for_account(
        state.api.as_ref(),
        &state.omni,
        &selected,
        account_id,
        thread_id.as_deref(),
        &text,
    )
    .await?;
    if tracked {
        state.pollers.trigger(PollerKind::Omni);
    }
    Ok(sent)
}

#[tauri::command]
pub async fn omni_cancel(response_id: String, state: State<'_, AppState>) -> Result<(), AppError> {
    let account_id = selected_account(&state)?;
    cancel_for_account(state.api.as_ref(), &state.omni, account_id, &response_id).await?;
    // Pick up the `canceled` status promptly.
    state.pollers.trigger(PollerKind::Omni);
    Ok(())
}

/// Service behind `omni_cancel`: a response this poller knows under another account
/// (polled, in flight, or stored) can't be stopped from the selected one.
pub async fn cancel_for_account(
    api: &dyn ClearStreetApi,
    poller: &OmniPoller,
    account_id: i64,
    response_id: &str,
) -> Result<(), AppError> {
    if poller
        .tracked_account(response_id)
        .is_some_and(|a| a != account_id)
    {
        return Err(AppError::new(
            ErrorKind::Validation,
            "That answer is for another account. Switch back to stop it.",
        ));
    }
    omni::cancel(api, response_id).await
}

#[tauri::command]
pub async fn omni_feedback(
    message_id: String,
    rating: String,
    comment: Option<String>,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    let account_id = selected_account(&state)?;
    omni::feedback(
        state.api.as_ref(),
        account_id,
        &message_id,
        &rating,
        comment.as_deref(),
    )
    .await
}

/// Converts a stored structured action into drafts / order ids. Reads only.
#[tauri::command]
pub async fn omni_action_to_drafts(
    account_id: i64,
    response_id: String,
    action_id: String,
    state: State<'_, AppState>,
) -> Result<ActionResult, AppError> {
    let session = state.session.clone();
    let selected = move || session.selected_account_id();
    action_for_account(
        state.api.as_ref(),
        &state.omni,
        &selected,
        account_id,
        &response_id,
        &action_id,
    )
    .await
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicI64, Ordering};

    use reqwest::Method;
    use serde_json::json;

    use super::*;
    use crate::omni::fake::OmniFake;

    const A: i64 = 19816;
    const B: i64 = 22070;

    fn poller() -> OmniPoller {
        OmniPoller::new(Arc::new(|_| {}))
    }

    fn shown() -> ShownAgreement {
        ShownAgreement {
            agreement_key: "omni_account_data_access".into(),
            agreement_id: "01JZ0000000000000000000000".into(),
            document_sha256: "e3b0".into(),
        }
    }

    #[test]
    fn expect_account_refuses_a_stale_or_missing_account() {
        assert_eq!(expect_account(Some(A), A).expect("same"), A);
        let err = expect_account(Some(B), A).expect_err("stale");
        assert_eq!(err.kind, ErrorKind::Validation);
        assert_eq!(err.message, ACCOUNT_CHANGED_MESSAGE);
        assert_eq!(
            expect_account(None, A).expect_err("none").kind,
            ErrorKind::NotConnected
        );
    }

    #[tokio::test]
    async fn mismatched_account_is_refused_before_any_call() {
        let fake = OmniFake::new();
        let p = poller();
        let selected = || Some(B);
        let err = send_for_account(&fake, &p, &selected, A, None, "hi")
            .await
            .expect_err("send");
        assert_eq!(err.message, ACCOUNT_CHANGED_MESSAGE);
        let err = enable_for_account(&fake, &selected, A, &[shown()])
            .await
            .expect_err("enable");
        assert_eq!(err.message, ACCOUNT_CHANGED_MESSAGE);
        let err = action_for_account(
            &fake,
            &p,
            &selected,
            A,
            "019dbae9-73b4-7760-a947-8b4bcab57c49",
            "a1",
        )
        .await
        .expect_err("action");
        assert_eq!(err.message, ACCOUNT_CHANGED_MESSAGE);
        assert!(fake.calls().is_empty(), "nothing read or posted");
        assert!(p.active_ids().is_empty(), "nothing tracked");
    }

    #[tokio::test]
    async fn send_tracks_only_when_the_account_is_still_selected() {
        let answer = json!({ "thread_id": "019dbae9-73b3-7fe0-bd14-25fe57e91475",
                             "response_id": "019dbae9-73b4-7760-a947-8b4bcab57c49" });
        let fake = OmniFake::new().post("/v1/omni-ai/threads", 200, answer.clone());
        let p = poller();
        let selected = || Some(A);
        let (_, tracked) = send_for_account(&fake, &p, &selected, A, None, "hi")
            .await
            .expect("sent");
        assert!(tracked);
        assert_eq!(
            p.tracked_account("019dbae9-73b4-7760-a947-8b4bcab57c49"),
            Some(A)
        );
        assert_eq!(fake.calls_to(Method::POST, "/threads").len(), 1);

        // The account switches while the send is in flight.
        let fake = OmniFake::new().post("/v1/omni-ai/threads", 200, answer);
        let p = poller();
        let current = AtomicI64::new(A);
        let selected = || {
            // First read (pre-call check) sees A, later reads see B.
            Some(current.swap(B, Ordering::SeqCst))
        };
        let (_, tracked) = send_for_account(&fake, &p, &selected, A, None, "hi")
            .await
            .expect("sent");
        assert!(!tracked);
        assert!(p.active_ids().is_empty());
    }

    #[tokio::test]
    async fn cancel_refuses_a_response_known_under_another_account() {
        use crate::omni::poller::StoredResponse;
        const R: &str = "019dbae9-73b4-7760-a947-8b4bcab57c49";
        let fake = OmniFake::new().delete(&format!("/v1/omni-ai/responses/{R}"), 204, json!(null));
        let p = poller();
        // Finished (only in the store), for account A.
        p.store().insert(
            R,
            StoredResponse {
                account_id: A,
                thread_id: "t".into(),
                parts: vec![],
            },
        );
        let err = cancel_for_account(&fake, &p, B, R)
            .await
            .expect_err("other account");
        assert_eq!(err.kind, ErrorKind::Validation);
        assert!(fake.calls().is_empty(), "nothing sent");
        cancel_for_account(&fake, &p, A, R)
            .await
            .expect("same account");
        assert_eq!(fake.calls_to(Method::DELETE, R).len(), 1);
    }
}
