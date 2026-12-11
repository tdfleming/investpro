//! `CoachApp`: the coach's commands over a real session, mode service, gate and local
//! database, wired like `lib.rs`. Only ClearStreet (`FakeReads`) and Anthropic are fake.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use chrono::TimeDelta;
use secrecy::SecretString;
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc};

use super::fake_anthropic::FakeAnthropic;
use super::fake_api::ACCOUNT;
use super::fake_reads::{FakeReads, HOLDER, funds, local_db, now};
use crate::coach::answer::CoachAnswer;
use crate::coach::api::{AnthropicApi, CoachError, MessagesResponse, StreamEvent};
use crate::coach::chat::{Chats, CoachResponseEvent, ResponseStatus, basis_of};
use crate::coach::key::{CoachKey, test_support::MemStore};
use crate::coach::routes::ask::{AskRequest, AskStarted};
use crate::coach::{CoachGate, CoachService};
use crate::db::{self, Db};
use crate::error::AppError;
use crate::keystore::KeyBackend;
use crate::mode::{MODE_STATE_KEY, ModeService, Money};
use crate::safety::dialog::fake::FakeDialog;
use crate::safety::live::{LiveTrading, SelectedAccount};
use crate::safety::money::MoneyGate;
use crate::safety::preview::PreviewStore;
use crate::safety::replace::ReplaceStore;
use crate::session::{KeyHolder, Session};

pub const COACH_KEY: &str = "sk-ant-api03-TESTONLY_app-789";
pub const JWT: &str = "clearstreet-jwt-TESTONLY-321";
/// The key's second account, and one only an old local row knows.
pub const OTHER_ACCOUNT: i64 = 22070;
pub const OLD_ACCOUNT: i64 = 33415;

pub struct CoachApp {
    pub service: Arc<CoachService>,
    pub session: Arc<Session>,
    pub mode: Arc<ModeService>,
    pub db: Arc<Db>,
    pub reads: Arc<FakeReads>,
    /// Every `coach-response` event, in order.
    pub events: Arc<Mutex<Vec<CoachResponseEvent>>>,
    /// Added to the service's clock.
    pub days_later: Arc<AtomicI64>,
    live: Arc<LiveTrading>,
    previews: Arc<PreviewStore>,
}

impl CoachApp {
    /// Connected, with consent and a key, in Guided mode with `money`.
    pub async fn new(anthropic: Arc<impl AnthropicApi + 'static>, money: Money) -> Self {
        Self::with_start_delay(anthropic, money, Duration::ZERO).await
    }

    pub async fn with_start_delay(
        anthropic: Arc<impl AnthropicApi + 'static>,
        money: Money,
        start_delay: Duration,
    ) -> Self {
        let db = local_db();
        let state = json!({
            "mode": "guided", "money": money, "lastGuidedMoney": money, "proUnlockedAt": now()
        });
        db::kv_set(&db, MODE_STATE_KEY, &state.to_string()).expect("mode");
        db.execute_batch_for_test(&format!(
            "INSERT INTO audit_log (at, action, account_id, summary)
             VALUES ('2026-01-02T00:00:00.000Z', 'preview', {OLD_ACCOUNT}, 'old')"
        ))
        .expect("old row");

        let events = Arc::new(Mutex::new(vec![]));
        let seen = events.clone();
        let chats = Chats::new(Arc::new(move |e: &CoachResponseEvent| {
            seen.lock().expect("lock").push(e.clone());
        }));

        let money_gate = Arc::new(MoneyGate::closed());
        let live = Arc::new(LiveTrading::new(
            Arc::new(|_| {}),
            Arc::new(|_, _| {}),
            money_gate.clone(),
        ));
        let previews = Arc::new(PreviewStore::new(Arc::new(|_| {}), money_gate));
        let mode_chats = chats.clone();
        let mode = ModeService::load(
            db.clone(),
            live.clone(),
            previews.clone(),
            Arc::new(ReplaceStore::new()),
            Arc::new(move |_| mode_chats.clear()),
        );
        let mode = Arc::new(mode.expect("mode"));

        let session_chats = chats.clone();
        let session = Arc::new(Session::new(
            KeyBackend::Store(Box::new(Arc::new(MemStore::default()))),
            Arc::new(KeyHolder::default()),
            Arc::new(move |state| session_chats.observe_session(state)),
            "h".into(),
            "mock".into(),
        ));
        let reads = FakeReads::new();
        let account = |id: i64, name: &str| {
            json!({
                "id": id, "account_holder_entity_id": 777_001, "full_name": name,
                "account_holder_entity_kind": "NATURAL_PERSON", "short_name": "CHolder",
                "open_date": "2025-01-02", "options_level": 2, "status": "ACTIVE",
                "subtype": "CASH", "type": "CUSTOMER"
            })
        };
        reads.set(
            "/v1/accounts",
            json!([
                account(ACCOUNT, HOLDER),
                account(OTHER_ACCOUNT, "Casey Holder Trust")
            ]),
        );

        let store = Arc::new(MemStore::default());
        *store.saved.lock().expect("lock") = Some(COACH_KEY.to_owned().into());
        let gate = CoachGate::load(
            db.clone(),
            anthropic,
            Arc::new(CoachKey::new(KeyBackend::Store(Box::new(store)))),
            Arc::new(|| now().fixed_offset()),
        );
        gate.accept_consent(crate::coach::consent::CONSENT_VERSION)
            .await
            .expect("consent");

        chats.set_basis(basis_of(session.clone(), mode.clone(), gate.clone()));
        let accounts = session.clone();
        let days_later = Arc::new(AtomicI64::new(0));
        let days = days_later.clone();
        let service = Arc::new(CoachService {
            gate,
            chats,
            api: Arc::new(reads.read_only()),
            db: db.clone(),
            accounts: Arc::new(move || accounts.known_accounts()),
            core_funds: Arc::new(|| Box::pin(async { Ok(funds()) })),
            clock: Arc::new(move || now() + TimeDelta::days(days.load(Ordering::SeqCst))),
            start_delay,
        });
        let app = Self {
            service,
            session,
            mode,
            db,
            reads,
            events,
            days_later,
            live,
            previews,
        };
        app.connect().await;
        app
    }

    /// Pastes the ClearStreet key.
    pub async fn connect(&self) {
        let key = SecretString::from(JWT.to_owned());
        crate::session::connect_with_new_key(
            &self.session,
            &self.live,
            &self.previews,
            self.reads.as_ref(),
            key,
        )
        .await
        .expect("connected");
    }

    pub async fn set_money(&self, money: Money) {
        self.mode
            .set_money(money, Arc::new(yes()), Some(selected()), &|| Some(ACCOUNT))
            .await
            .expect("money");
    }

    pub async fn try_ask(
        &self,
        text: &str,
        conversation_id: Option<&str>,
    ) -> Result<AskStarted, AppError> {
        self.service.ask(request(text, conversation_id)).await
    }

    pub async fn ask(&self, text: &str, conversation_id: Option<&str>) -> AskStarted {
        self.try_ask(text, conversation_id).await.expect("started")
    }

    /// The events of one request so far.
    pub fn events_of(&self, request_id: &str) -> Vec<CoachResponseEvent> {
        let events = self.events.lock().expect("lock");
        let mine = events.iter().filter(|e| e.request_id == request_id);
        mine.cloned().collect()
    }

    /// Waits for the request's final event and a little longer, checks that it is the only
    /// one and the last, and returns it.
    pub async fn outcome(&self, request_id: &str) -> CoachResponseEvent {
        let is_final = |e: &CoachResponseEvent| {
            !matches!(e.status, ResponseStatus::Streaming | ResponseStatus::Tool)
        };
        for _ in 0..1000 {
            if self.events_of(request_id).iter().any(is_final) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        let events = self.events_of(request_id);
        assert_eq!(
            events.iter().filter(|e| is_final(e)).count(),
            1,
            "{events:?}"
        );
        let last = events.last().expect("events").clone();
        assert!(is_final(&last), "{events:?}");
        last
    }

    /// Asks and returns the answer.
    pub async fn answer(
        &self,
        text: &str,
        conversation_id: Option<&str>,
    ) -> (AskStarted, CoachAnswer) {
        let started = self.ask(text, conversation_id).await;
        let event = self.outcome(&started.request_id).await;
        assert_eq!(event.status, ResponseStatus::Done, "{event:?}");
        (started, event.answer.expect("an answer"))
    }

    /// Uses up the month's cap.
    pub fn spend_all(&self) {
        let row = "INSERT INTO coach_usage (at, month, route, model, input_tokens,
            output_tokens, cost_usd, stop_reason)
            VALUES ('x', '2026-12', 'ask', 'm', 1, 1, '100000', 'elsewhere')";
        self.db.execute_batch_for_test(row).expect("row");
    }

    /// Every row of `coach_cache`: key, answer, rating, comment.
    pub fn cache_rows(&self) -> Vec<(String, String, Option<String>, Option<String>)> {
        self.db
            .with_transaction(|tx| {
                let mut rows = tx.prepare(
                    "SELECT cache_key, answer_json, feedback, feedback_note FROM coach_cache
                      ORDER BY created_at, cache_key",
                )?;
                let rows =
                    rows.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
                Ok(rows.collect::<Result<_, _>>()?)
            })
            .expect("rows")
    }
}

/// A dialog the user confirms.
pub fn yes() -> FakeDialog {
    FakeDialog::answers([true])
}

pub fn selected() -> SelectedAccount {
    SelectedAccount {
        id: ACCOUNT,
        subtype: None,
    }
}

pub fn request(text: &str, conversation_id: Option<&str>) -> AskRequest {
    serde_json::from_value(json!({
        "conversationId": conversation_id, "text": text, "context": { "screen": "today" }
    }))
    .expect("request")
}

/// Answers from `inner`, but shows one sentence and then holds every request until
/// `release` is notified.
pub struct Held {
    pub inner: FakeAnthropic,
    pub started: Notify,
    pub release: Notify,
}

impl Held {
    pub fn new(inner: FakeAnthropic) -> Arc<Self> {
        Arc::new(Self {
            inner,
            started: Notify::new(),
            release: Notify::new(),
        })
    }

    async fn hold(&self) {
        self.started.notify_one();
        self.release.notified().await;
    }
}

#[async_trait]
impl AnthropicApi for Held {
    async fn messages(
        &self,
        body: Value,
        timeout: Duration,
    ) -> Result<MessagesResponse, CoachError> {
        self.hold().await;
        self.inner.messages(body, timeout).await
    }

    async fn messages_stream(
        &self,
        body: Value,
        tx: mpsc::Sender<StreamEvent>,
    ) -> Result<MessagesResponse, CoachError> {
        let first = StreamEvent::TextDelta("Let me see. ".to_owned());
        tx.send(first).await.map_err(|_| CoachError::Cancelled)?;
        self.hold().await;
        self.inner.messages_stream(body, tx).await
    }

    async fn count_tokens(&self, body: Value) -> Result<u64, CoachError> {
        self.inner.count_tokens(body).await
    }

    async fn validate_key(&self, key: &SecretString) -> Result<(), CoachError> {
        self.inner.validate_key(key).await
    }
}
