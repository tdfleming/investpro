use std::time::Duration;

use super::*;
use crate::coach::CoachRoute;
use crate::coach::api::{CoachEffort, CoachModel, MessagesRequest};
use crate::coach::chat::Chats;
use crate::coach::key::CoachKey;
use crate::coach::key::test_support::MemStore;
use crate::db;
use crate::error::ErrorKind;
use crate::keystore::file::KdfParams;
use crate::keystore::{EncryptedFile, KeyBackend};
use crate::logging::test_support::{Buf, subscriber};
use crate::safety::dialog::fake::FakeDialog;
use crate::session::{Emitter, KeyHolder};
use crate::testing::fake_anthropic::{FakeAnthropic, Reply};
use crate::testing::fake_reads::FakeReads;
use tracing::instrument::WithSubscriber;

const KEY: &str = "sk-ant-api03-TESTONLY_commands-456";

fn session(backend: KeyBackend) -> Arc<Session> {
    let emit: Emitter = Arc::new(|_| {});
    Arc::new(Session::new(
        backend,
        Arc::new(KeyHolder::default()),
        emit,
        "h".into(),
        "mock".into(),
    ))
}

struct Harness {
    api: Arc<FakeAnthropic>,
    coach: Arc<CoachGate>,
    service: CoachService,
    session: Arc<Session>,
    db: Arc<Db>,
    coach_store: Arc<MemStore>,
    clearstreet_store: Arc<MemStore>,
}

fn harness(db: Db, replies: impl IntoIterator<Item = Reply>) -> Harness {
    let db = Arc::new(db);
    let coach_store = Arc::new(MemStore::default());
    let clearstreet_store = Arc::new(MemStore::default());
    *clearstreet_store.saved.lock().expect("lock") = Some("clearstreet-key".to_owned().into());
    let api = Arc::new(FakeAnthropic::new().script(replies));
    let coach = CoachGate::load(
        db.clone(),
        api.clone(),
        Arc::new(CoachKey::new(KeyBackend::Store(Box::new(
            coach_store.clone(),
        )))),
        Arc::new(|| chrono::Local::now().fixed_offset()),
    );
    let service = CoachService {
        gate: coach.clone(),
        chats: Chats::new(Arc::new(|_| {})),
        api: Arc::new(FakeReads::new().read_only()),
        db: db.clone(),
        accounts: Arc::new(|| Err(AppError::not_connected())),
        core_funds: Arc::new(|| Box::pin(async { Err(AppError::not_connected()) })),
        clock: Arc::new(chrono::Utc::now),
        start_delay: Duration::ZERO,
    };
    Harness {
        api,
        coach,
        service,
        session: session(KeyBackend::Store(Box::new(clearstreet_store.clone()))),
        db,
        coach_store,
        clearstreet_store,
    }
}

impl Harness {
    async fn set_key(&self, key: &str) -> Result<CoachStatus, AppError> {
        set_key(
            &self.coach,
            &self.session,
            &self.db,
            key.to_owned().into(),
            None,
        )
        .await
    }
}

fn body() -> serde_json::Value {
    MessagesRequest {
        model: CoachModel::Opus,
        max_tokens: 1000,
        effort: CoachEffort::Low,
        system: vec![],
        tools: vec![],
        messages: vec![serde_json::json!({ "role": "user", "content": "Hi" })],
        format: None,
    }
    .body()
}

#[tokio::test]
async fn c1_forget_key_requires_dialog_confirm() {
    let h = harness(Db::open_in_memory().expect("db"), []);
    h.coach
        .accept_consent(crate::coach::consent::CONSENT_VERSION)
        .await
        .expect("consent");
    h.set_key(KEY).await.expect("key");

    let dialog = Arc::new(FakeDialog::answers([false]));
    let err = forget_with_confirm(&h.service, dialog.clone(), &h.db)
        .await
        .expect_err("declined");
    assert_eq!(err.kind, ErrorKind::CancelledByUser);
    assert_eq!(
        dialog.shown.lock().expect("lock")[0],
        (
            "Remove the coach key?".to_owned(),
            "The coach turns off until you add a key again. Your Anthropic account isn't changed."
                .to_owned()
        )
    );
    assert!(h.coach.status().await.expect("status").enabled);
    assert!(h.coach_store.saved.lock().expect("lock").is_some());

    let dialog = Arc::new(FakeDialog::answers([true]));
    let status = forget_with_confirm(&h.service, dialog, &h.db)
        .await
        .expect("confirmed");
    assert!(!status.key_set && !status.enabled);
    assert!(h.coach_store.saved.lock().expect("lock").is_none());
    // The ClearStreet key is another entry.
    assert!(h.clearstreet_store.saved.lock().expect("lock").is_some());
    assert_eq!(
        db::audit_rows(&h.db),
        [
            ("coach_key_set".to_owned(), Some("ok".to_owned())),
            ("coach_key_forgotten".to_owned(), Some("ok".to_owned())),
        ]
    );
}

/// Everything the settings commands return, errors included. The answer commands and the
/// `coach-response` events are in `c1_no_key_in_any_answer_event_or_row` (coach/service).
#[tokio::test]
async fn c1_anthropic_key_not_in_any_command_result_or_event() {
    let h = harness(
        Db::open_in_memory().expect("db"),
        [Reply::text("Hi"), Reply::status(401)],
    );
    let logs = Buf::default();
    let mut seen = Vec::new();
    let run = async {
        let mut add = |value: serde_json::Result<String>| seen.push(value.expect("json"));
        // Before consent: refused with the key in hand.
        add(serde_json::to_string(
            &h.set_key(KEY).await.expect_err("refused"),
        ));
        add(serde_json::to_string(&consent_text()));
        add(serde_json::to_string(
            &h.coach
                .accept_consent(crate::coach::consent::CONSENT_VERSION)
                .await
                .expect("consent"),
        ));
        add(serde_json::to_string(&h.set_key(KEY).await.expect("key")));
        // Saving fails after the check.
        h.coach_store
            .fail
            .store(true, std::sync::atomic::Ordering::SeqCst);
        add(serde_json::to_string(
            &h.set_key(KEY).await.expect_err("save failed"),
        ));
        h.coach_store
            .fail
            .store(false, std::sync::atomic::Ordering::SeqCst);
        for ok in [true, false] {
            let r = h
                .coach
                .messages(CoachRoute::Ask, body(), Duration::from_secs(1))
                .await;
            assert_eq!(r.is_ok(), ok);
            if let Err(e) = r {
                add(serde_json::to_string(&e));
            }
        }
        add(serde_json::to_string(&h.coach.settings()));
        add(serde_json::to_string(
            &h.coach
                .update_settings(CoachSettingsPatch::default())
                .await
                .expect("settings"),
        ));
        add(serde_json::to_string(
            &h.coach.usage(None).await.expect("usage"),
        ));
        add(serde_json::to_string(
            &h.coach.status().await.expect("status"),
        ));
        add(serde_json::to_string(
            &h.coach.opt_out().await.expect("opt out"),
        ));
        add(serde_json::to_string(
            &forget_with_confirm(&h.service, Arc::new(FakeDialog::answers([true])), &h.db)
                .await
                .expect("removed"),
        ));
    };
    run.with_subscriber(subscriber(&logs)).await;
    seen.push(logs.text());
    for text in &seen {
        assert!(!text.contains(KEY) && !text.contains("sk-ant"), "{text}");
        assert!(!text.contains("commands-456"), "{text}");
    }
    assert!(h.api.requests() >= 4);
    let status: serde_json::Value = serde_json::from_str(&seen[10]).expect("status");
    let mut names: Vec<_> = status.as_object().expect("object").keys().collect();
    names.sort();
    assert_eq!(
        names,
        [
            "build",
            "cap",
            "capReached",
            "consentedVersion",
            "currentConsentVersion",
            "enabled",
            "keySet",
            "month",
            "optedOut",
            "spent"
        ]
    );
}

/// The real database files, write-ahead log included.
#[tokio::test]
async fn c1_anthropic_key_not_in_sqlite() {
    let dir = std::env::temp_dir().join(format!("investpro-c1-{}", uuid::Uuid::now_v7()));
    let h = harness(
        db::open(&dir.join("test.sqlite3")).expect("db"),
        [Reply::text("Hi")],
    );
    h.coach
        .accept_consent(crate::coach::consent::CONSENT_VERSION)
        .await
        .expect("consent");
    h.set_key(KEY).await.expect("key");
    h.coach
        .messages(CoachRoute::Ask, body(), Duration::from_secs(1))
        .await
        .expect("answer");
    h.coach
        .update_settings(CoachSettingsPatch {
            monthly_cap: Some("5".into()),
            routes: None,
        })
        .await
        .expect("settings");
    let mut bytes = Vec::new();
    for file in std::fs::read_dir(&dir).expect("dir") {
        bytes.extend(std::fs::read(file.expect("file").path()).expect("read"));
    }
    let has = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
    assert!(has(b"coach_consent"), "sanity: the files were read");
    assert!(!has(KEY.as_bytes()));
    assert!(!has(b"sk-ant"));
    let _ = std::fs::remove_dir_all(dir);
}

/// OQ-7: on Linux the coach's passphrase must be the ClearStreet file's, and a wrong one
/// sends nothing.
#[tokio::test]
async fn linux_coach_key_needs_the_clearstreet_passphrase() {
    let dir = std::env::temp_dir().join(format!("investpro-oq7-{}", uuid::Uuid::now_v7()));
    let file = |name: &str| {
        EncryptedFile::with_params(
            dir.join(name),
            KdfParams {
                m_cost_kib: 64,
                t_cost: 1,
                p_cost: 1,
            },
        )
    };
    let right = || SecretString::from("correct horse battery".to_owned());
    file("key.enc")
        .save(&"clearstreet-key".to_owned().into(), &right())
        .expect("clearstreet file");
    let before = std::fs::read(dir.join("key.enc")).expect("read");

    let db = Arc::new(Db::open_in_memory().expect("db"));
    let api = Arc::new(FakeAnthropic::new());
    let coach = CoachGate::load(
        db.clone(),
        api.clone(),
        Arc::new(CoachKey::new(KeyBackend::File(file("anthropic-key.enc")))),
        Arc::new(|| chrono::Local::now().fixed_offset()),
    );
    coach
        .accept_consent(crate::coach::consent::CONSENT_VERSION)
        .await
        .expect("consent");
    let session = session(KeyBackend::File(file("key.enc")));
    for passphrase in [None, Some("another passphrase".to_owned().into())] {
        let err = set_key(&coach, &session, &db, KEY.to_owned().into(), passphrase)
            .await
            .expect_err("refused");
        assert_eq!(err.kind, ErrorKind::Validation);
        assert!(err.details.expect("details").contains_key("passphrase"));
    }
    assert_eq!(api.requests(), 0);
    let status = set_key(&coach, &session, &db, KEY.to_owned().into(), Some(right()))
        .await
        .expect("saved");
    assert!(status.enabled);
    assert!(dir.join("anthropic-key.enc").exists());
    assert_eq!(std::fs::read(dir.join("key.enc")).expect("read"), before);
    let _ = std::fs::remove_dir_all(dir);
}
