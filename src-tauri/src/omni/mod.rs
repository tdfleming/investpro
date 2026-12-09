//! Omni AI (PLAN.md §6.7, TASKS.md P4-01…P4-03): entitlements and consent, threads and
//! messages, sending a turn, cancel and feedback. Every function here is a plain service
//! function over [`ClearStreetApi`] so tests can drive it with a fake; the Tauri commands
//! in `commands/omni.rs` only pick the selected account and call these.
//!
//! - [`poller`]: polls `GET /v1/omni-ai/responses/{id}` and emits `omni-response`.
//! - [`actions`]: turns a stored structured action into order drafts / order ids.
//!
//! **Omni never trades** (SAFETY.md S-13, §6). Nothing in this module (or its children)
//! submits, cancels or replaces an order, or posts an option instruction: it never uses
//! the trading module (so it can't hold a trading guard) and never names an order
//! endpoint, so `send_json` would refuse anyway (S-1). A structural test in `actions.rs` checks that. Omni requests are never retried
//! automatically (`send_json` never retries).

pub mod actions;
pub mod poller;

use std::collections::BTreeMap;
use std::time::Duration;

use reqwest::Method;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::clearstreet::ClearStreetApi;
use crate::clearstreet::envelope::Envelope;
use crate::clearstreet::models::{
    Capability, CreateTurnResponse, EntitlementAgreementResource, EntitlementStatusResource,
    Message, MessageOutcome, MessageRole, Thread,
};
use crate::commands::watchlists::id_segment;
use crate::error::{AppError, ErrorKind};

/// The entitlement that lets Omni read account data (IPC.md `omni_entitlement_status`).
pub const ENTITLEMENT_CODE: &str = "omni.account_data";

/// Declared on every turn (PLAN.md §6.7, IPC.md `omni_send`).
pub const CAPABILITIES: [Capability; 4] = [
    Capability::PrefillOrder,
    Capability::OpenChart,
    Capability::OpenScreener,
    Capability::OpenEntitlementConsent,
];

/// Timeout for Omni POST/DELETE calls. Not order endpoints; never retried.
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(15);

/// Largest page the thread and message lists allow. We read only the first (latest) page.
pub const PAGE_SIZE: u32 = 100;

/// Longest message we send, in characters. The spec sets no limit; this keeps a stray
/// paste from turning into a huge request.
pub const MAX_TEXT_CHARS: usize = 8000;

/// Longest feedback comment we send, in characters.
pub const MAX_COMMENT_CHARS: usize = 2000;

pub const BASE: &str = "/v1/omni-ai";

/// `omni_entitlement_status` result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntitlementStatus {
    pub enabled: bool,
}

/// `omni_send` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SendResult {
    pub thread_id: String,
    pub response_id: String,
}

fn invalid(field: &str, message: &str) -> AppError {
    let mut details = BTreeMap::new();
    details.insert(field.to_string(), message.to_string());
    AppError::validation(details)
}

/// Turns a ClearStreet 4xx answer from `send_json` into an `api` error carrying its
/// message and request ID; passes 2xx through.
fn check(env: Envelope<Value>, fallback: &str) -> Result<Envelope<Value>, AppError> {
    if env.http_status < 400 {
        return Ok(env);
    }
    let message = if env.http_status == 409 {
        "This conversation changed. Reload it and try again.".to_string()
    } else {
        env.error
            .as_ref()
            .map(|e| e.message.clone())
            .unwrap_or_else(|| fallback.to_string())
    };
    tracing::info!(
        status = env.http_status,
        request_id = ?env.request_id(),
        "omni request refused"
    );
    let err = AppError::api(message).with_http_status(env.http_status);
    Err(match env.request_id() {
        Some(id) => err.with_request_id(id),
        None => err,
    })
}

/// `data` as `T`, or `missing` as an `api` error when it is absent/null.
fn data<T: DeserializeOwned>(env: Envelope<Value>, missing: &str) -> Result<T, AppError> {
    match env.data {
        Some(d) if !d.is_null() => Ok(serde_json::from_value(d)?),
        _ => Err(AppError::api(missing)),
    }
}

/// `data` as a list; absent/null means empty.
fn list<T: DeserializeOwned>(env: Envelope<Value>) -> Result<Vec<T>, AppError> {
    match env.data {
        Some(d) if !d.is_null() => Ok(serde_json::from_value(d)?),
        _ => Ok(vec![]),
    }
}

/// `GET /v1/omni-ai/entitlement-status?account_id=` → enabled when the account's
/// `omni.account_data` entry says so. No entry for the account counts as **not** enabled,
/// so the consent screen shows rather than the chat assuming access.
pub async fn entitlement_status(
    api: &dyn ClearStreetApi,
    account_id: i64,
) -> Result<EntitlementStatus, AppError> {
    let env = api
        .get_json(
            &format!("{BASE}/entitlement-status"),
            &[("account_id", account_id.to_string())],
        )
        .await?;
    let statuses: Vec<EntitlementStatusResource> = list(env)?;
    let enabled = statuses
        .iter()
        .any(|s| s.account_id == account_id && s.entitlement_code == ENTITLEMENT_CODE && s.enabled);
    Ok(EntitlementStatus { enabled })
}

/// `GET /v1/omni-ai/entitlement-agreements`. A 404 ("no active signable agreements")
/// means an empty list.
pub async fn agreements(
    api: &dyn ClearStreetApi,
) -> Result<Vec<EntitlementAgreementResource>, AppError> {
    match api
        .get_json(&format!("{BASE}/entitlement-agreements"), &[])
        .await
    {
        Ok(env) => list(env),
        Err(e) if e.is_not_found() => Ok(vec![]),
        Err(e) => Err(e),
    }
}

/// One agreement exactly as the consent screen showed it (`omni_enable` argument).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShownAgreement {
    pub agreement_key: String,
    pub agreement_id: String,
    pub document_sha256: String,
}

/// User-facing refusal when an agreement changed after it was shown.
pub const AGREEMENT_CHANGED: &str = "The agreement changed. Please review it again.";

/// `omni_enable`: re-reads the current agreements and records consent only for the exact
/// agreements the user was shown: each shown key must still be offered with the same
/// `agreement_id` and `document_sha256`, else the whole call is refused (validation,
/// [`AGREEMENT_CHANGED`]) and nothing is posted. Then one `POST /v1/omni-ai/entitlements`
/// per agreement for the selected account. The UI calls this only after the user pressed
/// "Enable" (SAFETY.md §6).
pub async fn enable(
    api: &dyn ClearStreetApi,
    account_id: i64,
    shown: &[ShownAgreement],
) -> Result<(), AppError> {
    let mut unique: Vec<&ShownAgreement> = Vec::new();
    for a in shown {
        if !unique.iter().any(|u| u.agreement_key == a.agreement_key) {
            unique.push(a);
        } else if !unique.contains(&a) {
            // The same key shown twice with different versions: not a consistent screen.
            return Err(AppError::new(ErrorKind::Validation, AGREEMENT_CHANGED));
        }
    }
    if unique.is_empty() {
        return Err(invalid("agreements", "Choose an agreement to accept."));
    }
    let current = agreements(api).await?;
    let mut chosen = Vec::with_capacity(unique.len());
    for s in unique {
        match current.iter().find(|a| a.agreement_key == s.agreement_key) {
            Some(a)
                if a.agreement_id == s.agreement_id && a.document_sha256 == s.document_sha256 =>
            {
                chosen.push(a)
            }
            _ => {
                tracing::info!(agreement_key = %s.agreement_key, "omni agreement changed since it was shown");
                return Err(AppError::new(ErrorKind::Validation, AGREEMENT_CHANGED));
            }
        }
    }
    for agreement in chosen {
        let body = json!({
            "agreement_id": agreement.agreement_id,
            "entitlement_codes": agreement.entitlement_codes,
            "account_ids": [account_id],
        });
        let env = api
            .send_json(
                Method::POST,
                &format!("{BASE}/entitlements"),
                Some(body),
                None,
                WRITE_TIMEOUT,
            )
            .await?;
        check(env, "ClearStreet couldn't turn on Omni for this account.")?;
    }
    Ok(())
}

/// `omni_opt_out`: `POST /v1/omni-ai/entitlements/opt-out` for the selected account.
pub async fn opt_out(api: &dyn ClearStreetApi, account_id: i64) -> Result<(), AppError> {
    let body = json!({
        "account_ids": [account_id],
        "entitlement_codes": [ENTITLEMENT_CODE],
    });
    let env = api
        .send_json(
            Method::POST,
            &format!("{BASE}/entitlements/opt-out"),
            Some(body),
            None,
            WRITE_TIMEOUT,
        )
        .await?;
    check(env, "ClearStreet couldn't turn off Omni for this account.")?;
    Ok(())
}

/// `GET /v1/omni-ai/threads?account_id=&page_size=100`: the selected account's
/// conversations, most recently active first (first page only).
pub async fn list_threads(
    api: &dyn ClearStreetApi,
    account_id: i64,
) -> Result<Vec<Thread>, AppError> {
    let env = api
        .get_json(
            &format!("{BASE}/threads"),
            &[
                ("account_id", account_id.to_string()),
                ("page_size", PAGE_SIZE.to_string()),
            ],
        )
        .await?;
    list(env)
}

/// `GET /v1/omni-ai/threads/{id}/messages`: the latest page, chronological. Assistant
/// messages with outcome `merged` are dropped (the spec says to hide them: they have no
/// content and a later answer covers their turn).
pub async fn get_messages(
    api: &dyn ClearStreetApi,
    account_id: i64,
    thread_id: &str,
) -> Result<Vec<Message>, AppError> {
    let thread_id = id_segment("threadId", thread_id)?;
    let env = api
        .get_json(
            &format!("{BASE}/threads/{thread_id}/messages"),
            &[
                ("account_id", account_id.to_string()),
                ("page_size", PAGE_SIZE.to_string()),
            ],
        )
        .await?;
    let messages: Vec<Message> = list(env)?;
    Ok(messages
        .into_iter()
        .filter(|m| !(m.role == MessageRole::Assistant && m.outcome == MessageOutcome::Merged))
        .collect())
}

/// `omni_send`: a new thread (`POST /v1/omni-ai/threads`, `type: "instant"`) when
/// `thread_id` is `None`, else `POST /v1/omni-ai/threads/{id}/messages`. Both declare
/// [`CAPABILITIES`] and the selected account. The text is sent exactly as typed.
///
/// The caller starts the response poller for the returned `response_id`.
pub async fn send(
    api: &dyn ClearStreetApi,
    account_id: i64,
    thread_id: Option<&str>,
    text: &str,
) -> Result<SendResult, AppError> {
    if text.trim().is_empty() {
        return Err(invalid("text", "Type a message."));
    }
    if text.chars().count() > MAX_TEXT_CHARS {
        return Err(invalid("text", "Messages are limited to 8,000 characters."));
    }
    let (path, body) = match thread_id {
        None => (
            format!("{BASE}/threads"),
            json!({
                "type": "instant",
                "text": text,
                "capabilities": CAPABILITIES,
                "account_id": account_id,
            }),
        ),
        Some(id) => {
            let id = id_segment("threadId", id)?;
            (
                format!("{BASE}/threads/{id}/messages"),
                json!({
                    "text": text,
                    "capabilities": CAPABILITIES,
                    "account_id": account_id,
                }),
            )
        }
    };
    let env = api
        .send_json(Method::POST, &path, Some(body), None, WRITE_TIMEOUT)
        .await?;
    let env = check(env, "Omni couldn't take that message. Try again.")?;
    let turn: CreateTurnResponse = data(env, "Omni didn't confirm the message. Try again.")?;
    // Both ids end up in request paths: accept only UUID-shaped ones.
    let unexpected = |_| AppError::api("Omni sent an unexpected answer. Try again.");
    id_segment("responseId", &turn.response_id).map_err(unexpected)?;
    id_segment("threadId", &turn.thread_id).map_err(unexpected)?;
    Ok(SendResult {
        thread_id: turn.thread_id,
        response_id: turn.response_id,
    })
}

/// `omni_cancel`: `DELETE /v1/omni-ai/responses/{id}` (Stop). Idempotent on the server.
/// The poller keeps polling until it sees the final status.
pub async fn cancel(api: &dyn ClearStreetApi, response_id: &str) -> Result<(), AppError> {
    let response_id = id_segment("responseId", response_id)?;
    let env = api
        .send_json(
            Method::DELETE,
            &format!("{BASE}/responses/{response_id}"),
            None,
            None,
            WRITE_TIMEOUT,
        )
        .await?;
    check(env, "Omni couldn't stop that answer.")?;
    Ok(())
}

/// `omni_feedback`: `POST /v1/omni-ai/messages/{id}/feedback` with score `1` (up) or
/// `-1` (down) and an optional comment (omitted when blank).
pub async fn feedback(
    api: &dyn ClearStreetApi,
    account_id: i64,
    message_id: &str,
    rating: &str,
    comment: Option<&str>,
) -> Result<(), AppError> {
    let message_id = id_segment("messageId", message_id)?;
    let score = match rating {
        "up" => 1,
        "down" => -1,
        _ => return Err(invalid("rating", "Choose thumbs up or thumbs down.")),
    };
    let comment = comment.filter(|c| !c.trim().is_empty());
    if comment.is_some_and(|c| c.chars().count() > MAX_COMMENT_CHARS) {
        return Err(invalid(
            "comment",
            "Comments are limited to 2,000 characters.",
        ));
    }
    let mut body = json!({ "score": score, "account_id": account_id });
    if let Some(c) = comment {
        body["comment"] = json!(c);
    }
    let env = api
        .send_json(
            Method::POST,
            &format!("{BASE}/messages/{message_id}/feedback"),
            Some(body),
            None,
            WRITE_TIMEOUT,
        )
        .await?;
    check(env, "ClearStreet couldn't save that feedback.")?;
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::clearstreet::api::is_order_mutation;
    use crate::error::ErrorKind;
    use crate::omni::fake::OmniFake;

    const ACCOUNT: i64 = 19816;
    const THREAD: &str = "019dbae9-73b3-7fe0-bd14-25fe57e91475";
    const RESPONSE: &str = "019dbae9-73b4-7760-a947-8b4bcab57c49";

    fn agreement() -> Value {
        json!([{
            "agreement_id": "01JZ0000000000000000000000",
            "agreement_key": "omni_account_data_access",
            "document_content": "By continuing…", "document_sha256": "e3b0",
            "entitlement_codes": ["omni.account_data"], "title": "Omni AI Account Data Access",
            "version": 1
        }])
    }

    #[tokio::test]
    async fn entitlement_status_reads_the_selected_accounts_entry() {
        let fake = OmniFake::new().get(
            "/v1/omni-ai/entitlement-status",
            json!([
                { "account_id": ACCOUNT, "enabled": true, "entitlement_code": "omni.account_data" },
                { "account_id": 22070, "enabled": false, "entitlement_code": "omni.account_data" }
            ]),
        );
        assert!(
            entitlement_status(&fake, ACCOUNT)
                .await
                .expect("ok")
                .enabled
        );
        assert!(!entitlement_status(&fake, 22070).await.expect("ok").enabled);
        // No entry for the account → not enabled (show consent).
        assert!(!entitlement_status(&fake, 1).await.expect("ok").enabled);
        let call = &fake.calls()[0];
        assert_eq!(call.query, vec![("account_id".into(), "19816".into())]);
        assert_eq!(
            serde_json::to_value(EntitlementStatus { enabled: true }).expect("json"),
            json!({ "enabled": true })
        );
    }

    #[tokio::test]
    async fn agreements_pass_through_and_404_is_empty() {
        let fake = OmniFake::new().get("/v1/omni-ai/entitlement-agreements", agreement());
        let list = agreements(&fake).await.expect("ok");
        assert_eq!(list[0].agreement_key, "omni_account_data_access");
        let v = serde_json::to_value(&list).expect("json");
        assert_eq!(v[0]["document_sha256"], json!("e3b0"));

        let none = OmniFake::new().get_err(
            "/v1/omni-ai/entitlement-agreements",
            AppError::api("No active signable agreements").with_http_status(404),
        );
        assert!(agreements(&none).await.expect("ok").is_empty());
    }

    fn shown(key: &str, id: &str, sha: &str) -> ShownAgreement {
        ShownAgreement {
            agreement_key: key.into(),
            agreement_id: id.into(),
            document_sha256: sha.into(),
        }
    }

    fn shown_current() -> ShownAgreement {
        shown(
            "omni_account_data_access",
            "01JZ0000000000000000000000",
            "e3b0",
        )
    }

    #[tokio::test]
    async fn enable_posts_the_shown_agreement_for_the_selected_account() {
        let fake = OmniFake::new()
            .get("/v1/omni-ai/entitlement-agreements", agreement())
            .post("/v1/omni-ai/entitlements", 200, json!([]));
        enable(&fake, ACCOUNT, &[shown_current(), shown_current()])
            .await
            .expect("enabled");
        let posts = fake.calls_to(Method::POST, "/v1/omni-ai/entitlements");
        assert_eq!(posts.len(), 1, "duplicates collapse");
        assert_eq!(
            posts[0].body,
            Some(json!({
                "agreement_id": "01JZ0000000000000000000000",
                "entitlement_codes": ["omni.account_data"],
                "account_ids": [ACCOUNT]
            }))
        );
        assert!(!posts[0].guarded);
        // IPC shape: camelCase fields.
        let parsed: ShownAgreement = serde_json::from_value(json!({
            "agreementKey": "omni_account_data_access",
            "agreementId": "01JZ0000000000000000000000",
            "documentSha256": "e3b0"
        }))
        .expect("parse");
        assert_eq!(parsed, shown_current());
    }

    #[tokio::test]
    async fn enable_refuses_a_changed_agreement_without_posting() {
        for changed in [
            // A newer version (new id and text) replaced the one shown.
            shown(
                "omni_account_data_access",
                "01JZ9999999999999999999999",
                "e3b0",
            ),
            // Same id, different text.
            shown(
                "omni_account_data_access",
                "01JZ0000000000000000000000",
                "ffff",
            ),
            // No longer offered.
            shown("other", "01JZ0000000000000000000000", "e3b0"),
        ] {
            let fake = OmniFake::new()
                .get("/v1/omni-ai/entitlement-agreements", agreement())
                .post("/v1/omni-ai/entitlements", 200, json!([]));
            let err = enable(&fake, ACCOUNT, std::slice::from_ref(&changed))
                .await
                .expect_err("changed");
            assert_eq!(err.kind, ErrorKind::Validation);
            assert_eq!(err.message, AGREEMENT_CHANGED);
            assert!(
                fake.calls_to(Method::POST, "/entitlements").is_empty(),
                "{changed:?}: nothing posted"
            );
            // Also when shown next to an unchanged one: all or nothing.
            let err = enable(&fake, ACCOUNT, &[shown_current(), changed])
                .await
                .expect_err("changed");
            assert_eq!(err.message, AGREEMENT_CHANGED);
            assert!(fake.calls_to(Method::POST, "/entitlements").is_empty());
        }
    }

    #[tokio::test]
    async fn enable_refuses_empty_or_inconsistent_lists_without_posting() {
        let fake = OmniFake::new().get("/v1/omni-ai/entitlement-agreements", agreement());
        let err = enable(&fake, ACCOUNT, &[]).await.expect_err("empty");
        assert_eq!(err.kind, ErrorKind::Validation);
        let err = enable(
            &fake,
            ACCOUNT,
            &[
                shown_current(),
                shown(
                    "omni_account_data_access",
                    "01JZ0000000000000000000000",
                    "ffff",
                ),
            ],
        )
        .await
        .expect_err("same key, two versions");
        assert_eq!(err.message, AGREEMENT_CHANGED);
        assert!(fake.calls().is_empty(), "refused before any call");
    }

    #[tokio::test]
    async fn opt_out_posts_the_entitlement_code_and_maps_4xx() {
        let fake = OmniFake::new().post("/v1/omni-ai/entitlements/opt-out", 200, json!([]));
        opt_out(&fake, ACCOUNT).await.expect("ok");
        assert_eq!(
            fake.calls()[0].body,
            Some(json!({ "account_ids": [ACCOUNT], "entitlement_codes": ["omni.account_data"] }))
        );

        let refused = OmniFake::new().post("/v1/omni-ai/entitlements/opt-out", 403, json!(null));
        let err = opt_out(&refused, ACCOUNT).await.expect_err("refused");
        assert_eq!(err.kind, ErrorKind::Api);
        assert_eq!(err.request_id.as_deref(), Some("rid-omni"));
    }

    #[tokio::test]
    async fn threads_and_messages_scope_to_the_account_and_hide_merged() {
        let fake = OmniFake::new()
            .get(
                "/v1/omni-ai/threads",
                json!([{ "id": THREAD, "title": "AAPL?", "created_at": "2026-04-23T15:15:54.929830+00:00", "updated_at": "2026-04-23 15:15:54 +0000" }]),
            )
            .get(
                &format!("/v1/omni-ai/threads/{THREAD}/messages"),
                json!([
                    { "id": "m1", "thread_id": THREAD, "seq": 1, "role": "USER", "outcome": "completed",
                      "content": { "parts": [{ "type": "text", "text": "hi" }] }, "created_at": "2026-04-16T09:20:17Z" },
                    { "id": "m2", "thread_id": THREAD, "seq": 2, "role": "ASSISTANT", "outcome": "merged",
                      "content": { "parts": [] }, "created_at": "2026-04-16T09:20:18Z" },
                    { "id": "m3", "thread_id": THREAD, "seq": 3, "role": "ASSISTANT", "outcome": "completed",
                      "content": { "parts": [{ "type": "text", "text": "hello" }] }, "created_at": "2026-04-16T09:20:19Z" }
                ]),
            );
        let threads = list_threads(&fake, ACCOUNT).await.expect("threads");
        assert_eq!(threads[0].id, THREAD);
        let messages = get_messages(&fake, ACCOUNT, THREAD)
            .await
            .expect("messages");
        assert_eq!(
            messages.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["m1", "m3"]
        );
        for call in fake.calls() {
            assert!(call.query.contains(&("account_id".into(), "19816".into())));
            assert!(call.query.contains(&("page_size".into(), "100".into())));
        }
        let err = get_messages(&fake, ACCOUNT, "../x")
            .await
            .expect_err("bad id");
        assert_eq!(err.kind, ErrorKind::Validation);
    }

    #[tokio::test]
    async fn send_creates_a_thread_with_capabilities_and_account() {
        let fake = OmniFake::new().post(
            "/v1/omni-ai/threads",
            200,
            json!({ "response_id": RESPONSE, "thread_id": THREAD, "user_message_id": "u", "user_message_seq": 1 }),
        );
        let text = "  Buy 1 AAPL at 150 limit ";
        let res = send(&fake, ACCOUNT, None, text).await.expect("sent");
        assert_eq!(
            serde_json::to_value(&res).expect("json"),
            json!({ "threadId": THREAD, "responseId": RESPONSE })
        );
        let call = &fake.calls()[0];
        assert_eq!(call.method, Method::POST);
        assert_eq!(
            call.body,
            Some(json!({
                "type": "instant",
                "text": text,
                "capabilities": ["PREFILL_ORDER", "OPEN_CHART", "OPEN_SCREENER", "OPEN_ENTITLEMENT_CONSENT"],
                "account_id": ACCOUNT
            }))
        );
        assert!(!call.guarded);
    }

    #[tokio::test]
    async fn send_to_an_existing_thread_posts_a_message() {
        let path = format!("/v1/omni-ai/threads/{THREAD}/messages");
        let fake = OmniFake::new().post(
            &path,
            200,
            json!({ "response_id": RESPONSE, "thread_id": THREAD, "user_message_id": "u", "user_message_seq": 3 }),
        );
        send(&fake, ACCOUNT, Some(THREAD), "Compare to AMD")
            .await
            .expect("sent");
        let call = &fake.calls()[0];
        assert_eq!(call.path, path);
        assert_eq!(
            call.body.as_ref().expect("body")["text"],
            json!("Compare to AMD")
        );
        assert!(call.body.as_ref().expect("body").get("type").is_none());
    }

    #[tokio::test]
    async fn send_validates_text_and_ids() {
        let fake = OmniFake::new().post(
            "/v1/omni-ai/threads",
            200,
            json!({ "response_id": "../../evil", "thread_id": THREAD, "user_message_id": "u", "user_message_seq": 1 }),
        );
        assert_eq!(
            send(&fake, ACCOUNT, None, "   ")
                .await
                .expect_err("blank")
                .kind,
            ErrorKind::Validation
        );
        let long = "x".repeat(MAX_TEXT_CHARS + 1);
        assert_eq!(
            send(&fake, ACCOUNT, None, &long)
                .await
                .expect_err("long")
                .kind,
            ErrorKind::Validation
        );
        assert_eq!(
            send(&fake, ACCOUNT, Some("a/b"), "hi")
                .await
                .expect_err("bad thread")
                .kind,
            ErrorKind::Validation
        );
        assert!(fake.calls().is_empty(), "nothing sent for invalid input");
        let err = send(&fake, ACCOUNT, None, "hi")
            .await
            .expect_err("bad id back");
        assert_eq!(err.kind, ErrorKind::Api);
    }

    #[tokio::test]
    async fn cancel_and_feedback() {
        let fake = OmniFake::new()
            .delete(
                &format!("/v1/omni-ai/responses/{RESPONSE}"),
                200,
                json!({ "canceled": true }),
            )
            .post(
                "/v1/omni-ai/messages/019d9597-599c-7132-a7de-e5c21eaaab77/feedback",
                200,
                json!({}),
            );
        cancel(&fake, RESPONSE).await.expect("cancelled");
        feedback(
            &fake,
            ACCOUNT,
            "019d9597-599c-7132-a7de-e5c21eaaab77",
            "down",
            Some("wrong"),
        )
        .await
        .expect("feedback");
        feedback(
            &fake,
            ACCOUNT,
            "019d9597-599c-7132-a7de-e5c21eaaab77",
            "up",
            Some("  "),
        )
        .await
        .expect("feedback");
        let calls = fake.calls();
        assert_eq!(calls[0].method, Method::DELETE);
        assert_eq!(
            calls[1].body,
            Some(json!({ "score": -1, "account_id": ACCOUNT, "comment": "wrong" }))
        );
        assert_eq!(
            calls[2].body,
            Some(json!({ "score": 1, "account_id": ACCOUNT }))
        );
        let err = feedback(&fake, ACCOUNT, "019d9597", "meh", None)
            .await
            .expect_err("rating");
        assert_eq!(err.kind, ErrorKind::Validation);
        for c in &calls {
            assert!(!is_order_mutation(&c.method, &c.path));
            assert!(!c.guarded);
        }
    }
}

#[cfg(test)]
pub(crate) mod fake {
    //! `OmniFake`: a scripted ClearStreet for the Omni tests. Routes are matched by method
    //! and exact path; `GET` routes may hold a queue of answers (the last one repeats).
    //! Every call is recorded with whether a `TradingGuard` came with it.

    use std::collections::{HashMap, VecDeque};
    use std::sync::Mutex;
    use std::time::Duration;

    use async_trait::async_trait;
    use reqwest::Method;
    use serde_json::Value;

    use crate::clearstreet::api::ClearStreetApi;
    use crate::clearstreet::envelope::{ApiError, Envelope, ResponseMetadata};
    use crate::error::AppError;
    use crate::safety::TradingGuard;

    #[derive(Debug, Clone)]
    pub struct Call {
        pub method: Method,
        pub path: String,
        pub query: Vec<(String, String)>,
        pub body: Option<Value>,
        pub guarded: bool,
    }

    type Answer = Result<(u16, Value), AppError>;

    #[derive(Default)]
    pub struct OmniFake {
        routes: Mutex<HashMap<(String, String), VecDeque<Answer>>>,
        calls: Mutex<Vec<Call>>,
    }

    fn envelope(status: u16, data: Value) -> Envelope<Value> {
        Envelope {
            error: (status >= 400).then(|| ApiError {
                code: i32::from(status),
                message: format!("refused ({status})"),
                details: None,
            }),
            data: Some(data),
            metadata: ResponseMetadata {
                request_id: "rid-omni".into(),
                ..Default::default()
            },
            http_status: status,
        }
    }

    impl OmniFake {
        pub fn new() -> Self {
            Self::default()
        }

        fn push(self, method: Method, path: &str, answer: Answer) -> Self {
            self.routes
                .lock()
                .expect("lock")
                .entry((method.to_string(), path.to_string()))
                .or_default()
                .push_back(answer);
            self
        }

        /// Adds an answer to `GET path`'s queue.
        pub fn get(self, path: &str, data: Value) -> Self {
            self.push(Method::GET, path, Ok((200, data)))
        }
        pub fn get_err(self, path: &str, err: AppError) -> Self {
            self.push(Method::GET, path, Err(err))
        }
        pub fn post(self, path: &str, status: u16, data: Value) -> Self {
            self.push(Method::POST, path, Ok((status, data)))
        }
        pub fn delete(self, path: &str, status: u16, data: Value) -> Self {
            self.push(Method::DELETE, path, Ok((status, data)))
        }

        pub fn calls(&self) -> Vec<Call> {
            self.calls.lock().expect("lock").clone()
        }

        pub fn calls_to(&self, method: Method, suffix: &str) -> Vec<Call> {
            self.calls()
                .into_iter()
                .filter(|c| c.method == method && c.path.ends_with(suffix))
                .collect()
        }

        fn answer(&self, method: &Method, path: &str) -> Answer {
            let mut routes = self.routes.lock().expect("lock");
            let Some(queue) = routes.get_mut(&(method.to_string(), path.to_string())) else {
                return Err(
                    AppError::api(format!("no route {method} {path}")).with_http_status(404)
                );
            };
            if queue.len() > 1 {
                queue.pop_front().expect("non-empty")
            } else {
                queue.front().cloned().expect("route has an answer")
            }
        }
    }

    #[async_trait]
    impl ClearStreetApi for OmniFake {
        async fn get_json(
            &self,
            path: &str,
            query: &[(&str, String)],
        ) -> Result<Envelope<Value>, AppError> {
            self.calls.lock().expect("lock").push(Call {
                method: Method::GET,
                path: path.to_string(),
                query: query
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.clone()))
                    .collect(),
                body: None,
                guarded: false,
            });
            let (status, data) = self.answer(&Method::GET, path)?;
            if status >= 400 {
                return Err(AppError::api("refused").with_http_status(status));
            }
            Ok(envelope(status, data))
        }

        async fn send_json(
            &self,
            method: Method,
            path: &str,
            body: Option<Value>,
            guard: Option<&TradingGuard<'_>>,
            _timeout: Duration,
        ) -> Result<Envelope<Value>, AppError> {
            self.calls.lock().expect("lock").push(Call {
                method: method.clone(),
                path: path.to_string(),
                query: vec![],
                body,
                guarded: guard.is_some(),
            });
            let (status, data) = self.answer(&method, path)?;
            Ok(envelope(status, data))
        }
    }
}
