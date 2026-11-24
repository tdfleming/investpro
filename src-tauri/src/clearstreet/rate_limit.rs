//! Shared client-side rate limiter (PLAN.md §11). Every ClearStreet request awaits it.
//!
//! A token bucket (default 8 requests/s, burst 16) plus a global pause used when the
//! server answers 429: all requests wait until the pause ends.

use std::time::Duration;

use tokio::sync::Mutex;
use tokio::time::Instant;

#[derive(Debug)]
struct State {
    tokens: f64,
    last_refill: Instant,
    paused_until: Option<Instant>,
}

#[derive(Debug)]
pub struct RateLimiter {
    rate_per_sec: f64,
    burst: f64,
    state: Mutex<State>,
}

impl Default for RateLimiter {
    fn default() -> Self {
        Self::new(8.0, 16.0)
    }
}

impl RateLimiter {
    pub fn new(rate_per_sec: f64, burst: f64) -> Self {
        Self {
            rate_per_sec,
            burst,
            state: Mutex::new(State {
                tokens: burst,
                last_refill: Instant::now(),
                paused_until: None,
            }),
        }
    }

    /// Waits until a request may be sent, then takes one token.
    pub async fn acquire(&self) {
        loop {
            let wait = {
                let mut s = self.state.lock().await;
                let now = Instant::now();
                match s.paused_until {
                    Some(until) if until > now => until - now,
                    _ => {
                        s.paused_until = None;
                        let elapsed = now.duration_since(s.last_refill).as_secs_f64();
                        s.tokens = (s.tokens + elapsed * self.rate_per_sec).min(self.burst);
                        s.last_refill = now;
                        if s.tokens >= 1.0 {
                            s.tokens -= 1.0;
                            return;
                        }
                        Duration::from_secs_f64((1.0 - s.tokens) / self.rate_per_sec)
                    }
                }
            };
            tokio::time::sleep(wait).await;
        }
    }

    /// Blocks all requests for `duration` (a 429 with `Retry-After`). Never shortens an
    /// existing pause.
    pub async fn pause_for(&self, duration: Duration) {
        let until = Instant::now() + duration;
        let mut s = self.state.lock().await;
        if s.paused_until.is_none_or(|current| current < until) {
            s.paused_until = Some(until);
        }
    }

    /// When the current pause ends, if one is active.
    pub async fn paused_until(&self) -> Option<Instant> {
        let s = self.state.lock().await;
        s.paused_until.filter(|until| *until > Instant::now())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn burst_is_immediate_then_rate_limited() {
        let limiter = RateLimiter::new(8.0, 16.0);
        let start = Instant::now();
        for _ in 0..16 {
            limiter.acquire().await;
        }
        assert!(start.elapsed() < Duration::from_millis(1));
        limiter.acquire().await; // 17th waits for one token: 1/8 s
        let waited = start.elapsed();
        assert!(
            waited >= Duration::from_millis(124) && waited < Duration::from_millis(200),
            "{waited:?}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn pause_delays_the_next_request() {
        let limiter = RateLimiter::default();
        limiter.pause_for(Duration::from_secs(2)).await;
        let start = Instant::now();
        limiter.acquire().await;
        assert!(start.elapsed() >= Duration::from_secs(2));
        assert!(limiter.paused_until().await.is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn a_shorter_pause_does_not_override_a_longer_one() {
        let limiter = RateLimiter::default();
        limiter.pause_for(Duration::from_secs(5)).await;
        limiter.pause_for(Duration::from_secs(1)).await;
        let until = limiter.paused_until().await.expect("paused");
        assert!(until - Instant::now() > Duration::from_secs(4));
    }
}
