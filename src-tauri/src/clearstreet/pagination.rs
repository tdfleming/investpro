//! Follows `metadata.next_page_token` across pages. Per the spec, `page_size` is only
//! honoured on the first request; later requests send just `page_token`.

use serde::de::DeserializeOwned;

use crate::clearstreet::api::ClearStreetApi;
use crate::error::AppError;

/// Hard stop so a server bug can't loop forever.
pub const MAX_PAGES: usize = 50;

/// Fetches every page of a list endpoint whose `data` is an array of `T`.
pub async fn fetch_all<T: DeserializeOwned>(
    api: &dyn ClearStreetApi,
    path: &str,
    query: &[(&str, String)],
    page_size: u32,
) -> Result<Vec<T>, AppError> {
    let mut items = Vec::new();
    let mut token: Option<String> = None;
    for page in 0..MAX_PAGES {
        let mut q: Vec<(&str, String)> = query.to_vec();
        match &token {
            Some(t) => q.push(("page_token", t.clone())),
            None => q.push(("page_size", page_size.to_string())),
        }
        let env = api.get_json(path, &q).await?;
        if let Some(data) = env.data {
            let mut page_items: Vec<T> = serde_json::from_value(data)?;
            items.append(&mut page_items);
        }
        match env.metadata.next_page_token.filter(|t| !t.is_empty()) {
            Some(next) => token = Some(next),
            None => return Ok(items),
        }
        if page + 1 == MAX_PAGES {
            tracing::warn!(
                path,
                pages = MAX_PAGES,
                "pagination stopped at the page limit"
            );
        }
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clearstreet::envelope::{Envelope, ResponseMetadata};
    use crate::safety::TradingGuard;
    use async_trait::async_trait;
    use reqwest::Method;
    use serde_json::{Value, json};
    use std::sync::Mutex;
    use std::time::Duration;

    /// Serves numbered pages; records the query of every call.
    struct Pages {
        pages: Vec<(Value, Option<&'static str>)>,
        calls: Mutex<Vec<Vec<(String, String)>>>,
        endless: bool,
    }

    #[async_trait]
    impl ClearStreetApi for Pages {
        async fn get_json(
            &self,
            _path: &str,
            query: &[(&str, String)],
        ) -> Result<Envelope<Value>, AppError> {
            let mut calls = self.calls.lock().expect("lock");
            let n = calls.len();
            calls.push(
                query
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.clone()))
                    .collect(),
            );
            let (data, next) = if self.endless {
                (json!([n]), Some("more"))
            } else {
                self.pages[n].clone()
            };
            Ok(Envelope {
                data: Some(data),
                error: None,
                metadata: ResponseMetadata {
                    request_id: "r".into(),
                    next_page_token: next.map(str::to_owned),
                    ..Default::default()
                },
                http_status: 200,
            })
        }

        async fn send_json(
            &self,
            _: Method,
            _: &str,
            _: Option<Value>,
            _: Option<&TradingGuard<'_>>,
            _: Duration,
        ) -> Result<Envelope<Value>, AppError> {
            unreachable!("not used")
        }
    }

    #[tokio::test]
    async fn follows_tokens_until_none() {
        let api = Pages {
            pages: vec![
                (json!([1, 2]), Some("t2")),
                (json!([3]), Some("t3")),
                (json!([4]), None),
            ],
            calls: Mutex::new(vec![]),
            endless: false,
        };
        let all: Vec<i32> = fetch_all(
            &api,
            "/v1/accounts/1/positions",
            &[("status", "open".into())],
            100,
        )
        .await
        .expect("ok");
        assert_eq!(all, vec![1, 2, 3, 4]);
        let calls = api.calls.lock().expect("lock");
        assert_eq!(calls.len(), 3);
        assert!(calls[0].contains(&("page_size".into(), "100".into())));
        assert!(calls[1].contains(&("page_token".into(), "t2".into())));
        assert!(!calls[1].iter().any(|(k, _)| k == "page_size"));
        assert!(
            calls
                .iter()
                .all(|c| c.contains(&("status".into(), "open".into())))
        );
    }

    #[tokio::test]
    async fn stops_at_the_page_limit() {
        let api = Pages {
            pages: vec![],
            calls: Mutex::new(vec![]),
            endless: true,
        };
        let all: Vec<usize> = fetch_all(&api, "/x", &[], 10).await.expect("ok");
        assert_eq!(all.len(), MAX_PAGES);
    }
}
