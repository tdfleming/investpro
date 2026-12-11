//! The answer cache (DB_SCHEMA.md `0006_coach.sql`, `coach_cache`): keys, rows and the
//! storage trait. Only a finished, processed answer is ever stored: a refused, cut-off,
//! failed or cancelled one never gets here (SAFETY.md C-9).

use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde_json::Value;

use super::answer::CoachAnswer;
use super::api::CoachModel;
use super::prompts::PROMPT_VERSION;
use super::route::CoachRoute;
use crate::db::{self, Db};
use crate::error::AppError;

/// What makes two requests the same.
#[derive(Debug, Clone, PartialEq)]
pub struct CacheKey {
    pub route: CoachRoute,
    pub model: CoachModel,
    /// sha256 of the canonical request data (not the prompt text).
    pub input_hash: String,
    /// The New York date the answer is for. `None` for an answer that isn't about a day
    /// (`explain_term`, kept 30 days): a date in its key would end it at midnight.
    pub as_of_date: Option<NaiveDate>,
}

impl CacheKey {
    /// `input` is everything the answer depends on that the key doesn't already name.
    pub fn new(
        route: CoachRoute,
        model: CoachModel,
        input: &Value,
        as_of_date: Option<NaiveDate>,
    ) -> Self {
        Self {
            route,
            model,
            input_hash: sha256_hex(canonical(input).as_bytes()),
            as_of_date,
        }
    }

    /// `coach_cache.cache_key`: sha256(route|prompt_version|model|input_hash|as_of_date).
    pub fn id(&self) -> String {
        let date = self.as_of_date.map(|d| d.to_string()).unwrap_or_default();
        let parts = [
            self.route.as_str(),
            PROMPT_VERSION,
            self.model.id(),
            &self.input_hash,
            &date,
        ];
        sha256_hex(parts.join("|").as_bytes())
    }
}

/// One `coach_cache` row (without the feedback columns).
#[derive(Debug, Clone, PartialEq)]
pub struct CacheRow {
    pub cache_key: String,
    pub route: CoachRoute,
    pub prompt_version: String,
    pub model: CoachModel,
    pub input_hash: String,
    pub as_of_date: NaiveDate,
    pub answer: CoachAnswer,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

/// Where cached answers are kept. A failure is logged by the caller and treated as a miss.
#[async_trait]
pub trait CoachCache: Send + Sync {
    /// The row for `cache_key`, unless it has expired at `now`.
    async fn get(&self, cache_key: &str, now: DateTime<Utc>) -> Result<Option<CacheRow>, AppError>;
    /// Adds or replaces the row with this `cache_key`.
    async fn put(&self, row: CacheRow) -> Result<(), AppError>;
}

/// The `coach_cache` table.
pub struct DbCache(pub Arc<Db>);

#[async_trait]
impl CoachCache for DbCache {
    async fn get(&self, cache_key: &str, now: DateTime<Utc>) -> Result<Option<CacheRow>, AppError> {
        let (db, key) = (self.0.clone(), cache_key.to_owned());
        tokio::task::spawn_blocking(move || db::get_coach_answer(&db, &key, now))
            .await
            .map_err(AppError::from)?
    }

    async fn put(&self, row: CacheRow) -> Result<(), AppError> {
        let db = self.0.clone();
        tokio::task::spawn_blocking(move || db::put_coach_answer(&db, &row))
            .await
            .map_err(AppError::from)?
    }
}

/// The row to store for a finished answer. `today` fills `as_of_date` for undated keys.
pub fn row(
    key: &CacheKey,
    answer: &CoachAnswer,
    ttl: Duration,
    today: NaiveDate,
    now: DateTime<Utc>,
) -> CacheRow {
    CacheRow {
        cache_key: key.id(),
        route: key.route,
        prompt_version: PROMPT_VERSION.to_owned(),
        model: key.model,
        input_hash: key.input_hash.clone(),
        as_of_date: key.as_of_date.unwrap_or(today),
        answer: answer.clone(),
        created_at: now,
        expires_at: now + ttl,
    }
}

/// JSON with sorted keys and no spaces, so equal data gives equal bytes.
fn canonical(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let mut fields: Vec<_> = map.iter().collect();
            fields.sort_by_key(|(k, _)| k.as_str());
            let fields: Vec<String> = fields
                .into_iter()
                .map(|(k, v)| format!("{}:{}", Value::from(k.as_str()), canonical(v)))
                .collect();
            format!("{{{}}}", fields.join(","))
        }
        Value::Array(items) => {
            let items: Vec<String> = items.iter().map(canonical).collect();
            format!("[{}]", items.join(","))
        }
        other => other.to_string(),
    }
}

/// SHA-256 (FIPS 180-4), in lower-case hex. Written here because no hash crate is among the
/// app's dependencies (CLAUDE.md rule 9). Only for cache keys: nothing secret depends on it.
pub(super) fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut message = data.to_vec();
    message.push(0x80);
    message.resize(message.len().next_multiple_of(64), 0);
    if message.len() - data.len() < 9 {
        message.resize(message.len() + 64, 0);
    }
    let length_at = message.len() - 8;
    message[length_at..].copy_from_slice(&(data.len() as u64 * 8).to_be_bytes());

    for block in message.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (word, bytes) in w.iter_mut().zip(block.as_chunks::<4>().0) {
            *word = u32::from_be_bytes(*bytes);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let [a, b, c, d, e, f, g, hh] = v;
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add((e & f) ^ (!e & g))
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let t2 = s0.wrapping_add((a & b) ^ (a & c) ^ (b & c));
            v = [t1.wrapping_add(t2), a, b, c, d.wrapping_add(t1), e, f, g];
        }
        for (total, part) in h.iter_mut().zip(v) {
            *total = total.wrapping_add(part);
        }
    }
    h.iter().map(|word| format!("{word:08x}")).collect()
}

/// An in-memory [`CoachCache`] for tests.
#[cfg(test)]
#[derive(Default)]
pub struct MemoryCache(std::sync::Mutex<std::collections::HashMap<String, CacheRow>>);

#[cfg(test)]
impl MemoryCache {
    pub fn rows(&self) -> Vec<CacheRow> {
        self.0.lock().expect("lock").values().cloned().collect()
    }
}

#[cfg(test)]
#[async_trait]
impl CoachCache for MemoryCache {
    async fn get(&self, cache_key: &str, now: DateTime<Utc>) -> Result<Option<CacheRow>, AppError> {
        let rows = self.0.lock().expect("lock");
        Ok(rows.get(cache_key).filter(|r| r.expires_at > now).cloned())
    }

    async fn put(&self, row: CacheRow) -> Result<(), AppError> {
        let mut rows = self.0.lock().expect("lock");
        rows.insert(row.cache_key.clone(), row);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// NIST examples, plus every padding length around a block edge checked for panics.
    #[test]
    fn sha256_matches_the_published_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        assert_eq!(
            sha256_hex(&[b'a'; 1_000_000]),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
        let all: std::collections::HashSet<_> = (0..200).map(|n| sha256_hex(&vec![0; n])).collect();
        assert_eq!(all.len(), 200);
    }

    #[test]
    fn the_key_changes_with_every_part_and_only_with_them() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 10);
        let key = |route, model, input: Value, date| CacheKey::new(route, model, &input, date).id();
        let base = key(
            CoachRoute::DailyBrief,
            CoachModel::Opus,
            json!({ "a": 1, "b": [2] }),
            day,
        );
        assert_eq!(base.len(), 64);
        let reordered = key(
            CoachRoute::DailyBrief,
            CoachModel::Opus,
            json!({ "b": [2], "a": 1 }),
            day,
        );
        assert_eq!(base, reordered, "field order doesn't matter");
        let input = || json!({ "a": 1, "b": [2] });
        for other in [
            key(CoachRoute::MonthlyReview, CoachModel::Opus, input(), day),
            key(CoachRoute::DailyBrief, CoachModel::Haiku, input(), day),
            key(CoachRoute::DailyBrief, CoachModel::Opus, json!({}), day),
            key(
                CoachRoute::DailyBrief,
                CoachModel::Opus,
                input(),
                day.and_then(|d| d.succ_opt()),
            ),
            key(CoachRoute::DailyBrief, CoachModel::Opus, input(), None),
        ] {
            assert_ne!(base, other);
        }
    }

    /// The table behaves like the in-memory cache.
    #[tokio::test]
    async fn the_database_cache_keeps_replaces_and_expires_rows() {
        let now = DateTime::parse_from_rfc3339("2026-12-10T15:00:00Z")
            .expect("time")
            .with_timezone(&Utc);
        let today = now.date_naive();
        let answer: CoachAnswer = serde_json::from_value(serde_json::json!({
            "answerId": "a1", "route": "ask", "model": "claude-opus-5-5",
            "servedBy": "claude-opus-5-5", "text": "Né {{fig:x}} 🎉",
            "figures": { "x": { "value": "1.50", "format": "money", "label": "x",
                "source": "quote", "asOf": "d" } },
            "citations": [], "unverified": [{ "start": 1, "end": 2 }], "removedSentences": 0,
            "asOf": "d", "cached": false, "costUsd": "0.0100"
        }))
        .expect("answer");
        let key = CacheKey::new(CoachRoute::Ask, CoachModel::Opus, &Value::Null, Some(today));
        let db = Arc::new(Db::open_in_memory().expect("db"));
        for cache in [&MemoryCache::default() as &dyn CoachCache, &DbCache(db)] {
            assert_eq!(cache.get(&key.id(), now).await.expect("get"), None);
            let mut row = row(&key, &answer, Duration::days(1), today, now);
            cache.put(row.clone()).await.expect("put");
            assert_eq!(
                cache.get(&key.id(), now).await.expect("get"),
                Some(row.clone())
            );
            let later = now + Duration::days(1);
            assert_eq!(cache.get(&key.id(), later).await.expect("get"), None);
            row.answer.text = "Newer.".into();
            cache.put(row.clone()).await.expect("replace");
            assert_eq!(cache.get(&key.id(), now).await.expect("get"), Some(row));
        }
    }
}
