//! Poller hub managing all background pollers (docs/PLAN.md §11, docs/TASKS.md P1-01).
//!
//! Coordinates global pause/resume (on 401, disconnect, or window hide) and open/closed
//! market pacing across every registered [`Poller`].

pub mod clock;
pub mod intervals;
pub mod omni;
pub mod orders;
pub mod portfolio;
pub mod quotes;
pub mod scheduler;

use std::collections::BTreeMap;
use std::sync::Mutex;

pub use scheduler::{
    CadenceFn, HealthEmitter, HealthState, Intervals, PollFn, Poller, PollerHealth, PollerKind,
};

struct HubInner {
    pollers: BTreeMap<PollerKind, Poller>,
    /// True when disconnected, after a 401, or explicitly paused via `pause_all()`.
    paused_all: bool,
    /// True when the main window is hidden or minimized.
    window_hidden: bool,
    /// Mirrors `settings.tray_mode`. When true, hiding the window keeps pollers running.
    tray_mode: bool,
    /// Updated by the market clock poller (P1-02).
    market_open: bool,
}

impl HubInner {
    fn effective_paused(&self, kind: PollerKind) -> bool {
        if self.paused_all {
            return true;
        }
        // TASKS.md P1-01: when hidden and tray mode off -> pause all except clock.
        if self.window_hidden && !self.tray_mode && kind != PollerKind::Clock {
            return true;
        }
        false
    }

    fn sync_all(&self) {
        for (&kind, poller) in &self.pollers {
            poller.set_paused(self.effective_paused(kind));
            poller.set_market_open(self.market_open);
        }
    }
}

/// Owns every registered [`Poller`] and applies global pause, window visibility, tray
/// mode, and market-open state consistently.
pub struct PollerHub {
    emit: HealthEmitter,
    inner: Mutex<HubInner>,
}

impl PollerHub {
    pub fn new(emit: HealthEmitter) -> Self {
        Self {
            emit,
            inner: Mutex::new(HubInner {
                pollers: BTreeMap::new(),
                paused_all: false,
                window_hidden: false,
                tray_mode: false,
                market_open: false,
            }),
        }
    }

    /// Creates a hub whose pollers start paused until `resume_all()` is called (used at
    /// app startup while waiting for a connected session).
    pub fn new_paused(emit: HealthEmitter) -> Self {
        let hub = Self::new(emit);
        hub.pause_all();
        hub
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HubInner> {
        // HubInner holds only flags and handles; recovering from a poisoned mutex keeps
        // shutdown/pause operations working.
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Registers (or replaces) the poller for `kind`, starting it in the hub's current
    /// effective pause and market-open state.
    pub fn register(&self, kind: PollerKind, intervals: Intervals, run_once: PollFn) {
        self.register_with_cadence(kind, intervals, None, run_once);
    }

    /// Like [`PollerHub::register`], with a [`CadenceFn`] that may override `intervals`
    /// after each run (the orders poller: 2 s while orders are open, else 30 s).
    pub fn register_with_cadence(
        &self,
        kind: PollerKind,
        intervals: Intervals,
        cadence: Option<CadenceFn>,
        run_once: PollFn,
    ) {
        let mut inner = self.lock();
        let paused = inner.effective_paused(kind);
        let market_open = inner.market_open;
        let poller = Poller::spawn_with_cadence(
            kind,
            intervals,
            cadence,
            paused,
            market_open,
            run_once,
            self.emit.clone(),
        );
        inner.pollers.insert(kind, poller);
    }

    /// Pauses every poller, including the market clock (used on 401 or disconnect).
    pub fn pause_all(&self) {
        let mut inner = self.lock();
        inner.paused_all = true;
        inner.sync_all();
    }

    /// Resumes eligible pollers (still respects window-hidden when tray mode is off).
    pub fn resume_all(&self) {
        let mut inner = self.lock();
        inner.paused_all = false;
        inner.sync_all();
    }

    /// Updates open/closed market pacing across all pollers.
    pub fn set_market_open(&self, open: bool) {
        let mut inner = self.lock();
        inner.market_open = open;
        inner.sync_all();
    }

    /// Called on main window hide/minimize or show/restore. When hidden and tray mode is
    /// off, pauses all pollers except `PollerKind::Clock`.
    pub fn set_window_hidden(&self, hidden: bool) {
        let mut inner = self.lock();
        if inner.window_hidden == hidden {
            return;
        }
        inner.window_hidden = hidden;
        inner.sync_all();
    }

    /// Updates tray mode from settings and re-evaluates whether hidden pollers should run.
    pub fn set_tray_mode(&self, enabled: bool) {
        let mut inner = self.lock();
        if inner.tray_mode == enabled {
            return;
        }
        inner.tray_mode = enabled;
        inner.sync_all();
    }

    /// Triggers an immediate poll on every unpaused poller (e.g. after switching accounts).
    pub fn trigger_all(&self) {
        let inner = self.lock();
        for poller in inner.pollers.values() {
            if !poller.is_paused() {
                poller.trigger_now();
            }
        }
    }

    /// Triggers an immediate poll on one poller if it is registered and unpaused (e.g.
    /// the quote poller when a view subscribes to a new instrument).
    pub fn trigger(&self, kind: PollerKind) {
        let inner = self.lock();
        if let Some(poller) = inner.pollers.get(&kind)
            && !poller.is_paused()
        {
            poller.trigger_now();
        }
    }

    /// True while the main window is hidden (or minimized) and tray mode keeps the
    /// pollers running: the app is working in the background.
    pub fn runs_hidden(&self) -> bool {
        let inner = self.lock();
        inner.window_hidden && inner.tray_mode
    }

    pub fn is_paused(&self, kind: PollerKind) -> Option<bool> {
        self.lock().pollers.get(&kind).map(Poller::is_paused)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use super::*;

    fn counter_fn(n: Arc<AtomicUsize>) -> PollFn {
        Arc::new(move || {
            let n = n.clone();
            Box::pin(async move {
                n.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
        })
    }

    fn noop_emit() -> HealthEmitter {
        Arc::new(|_| {})
    }

    async fn advance(dur: Duration) {
        tokio::time::advance(dur).await;
        tokio::task::yield_now().await;
    }

    #[tokio::test(start_paused = true)]
    async fn pause_all_and_resume_all_control_every_poller() {
        let hub = PollerHub::new(noop_emit());
        let quotes = Arc::new(AtomicUsize::new(0));
        let clock = Arc::new(AtomicUsize::new(0));

        hub.register(
            PollerKind::Quotes,
            Intervals::fixed(Duration::from_secs(5)),
            counter_fn(quotes.clone()),
        );
        hub.register(
            PollerKind::Clock,
            Intervals::fixed(Duration::from_secs(60)),
            counter_fn(clock.clone()),
        );

        tokio::task::yield_now().await;
        assert_eq!(quotes.load(Ordering::SeqCst), 1);
        assert_eq!(clock.load(Ordering::SeqCst), 1);

        hub.pause_all();
        assert_eq!(hub.is_paused(PollerKind::Quotes), Some(true));
        assert_eq!(hub.is_paused(PollerKind::Clock), Some(true));

        advance(Duration::from_secs(300)).await;
        assert_eq!(quotes.load(Ordering::SeqCst), 1);
        assert_eq!(clock.load(Ordering::SeqCst), 1);

        hub.resume_all();
        tokio::task::yield_now().await;
        assert_eq!(quotes.load(Ordering::SeqCst), 2);
        assert_eq!(clock.load(Ordering::SeqCst), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn window_hidden_pauses_non_clock_unless_tray_mode_is_on() {
        let hub = PollerHub::new(noop_emit());
        let quotes = Arc::new(AtomicUsize::new(0));
        let clock = Arc::new(AtomicUsize::new(0));

        hub.register(
            PollerKind::Quotes,
            Intervals::fixed(Duration::from_secs(5)),
            counter_fn(quotes.clone()),
        );
        hub.register(
            PollerKind::Clock,
            Intervals::fixed(Duration::from_secs(60)),
            counter_fn(clock.clone()),
        );

        tokio::task::yield_now().await;
        assert_eq!(quotes.load(Ordering::SeqCst), 1);
        assert_eq!(clock.load(Ordering::SeqCst), 1);

        // Hide window with tray mode off: quotes pauses, clock keeps ticking.
        hub.set_window_hidden(true);
        assert_eq!(hub.is_paused(PollerKind::Quotes), Some(true));
        assert_eq!(hub.is_paused(PollerKind::Clock), Some(false));

        advance(Duration::from_secs(60)).await;
        assert_eq!(quotes.load(Ordering::SeqCst), 1, "quotes stayed paused");
        assert_eq!(clock.load(Ordering::SeqCst), 2, "clock kept polling");

        // Enabling tray mode resumes quotes even while hidden.
        hub.set_tray_mode(true);
        tokio::task::yield_now().await;
        assert_eq!(hub.is_paused(PollerKind::Quotes), Some(false));
        assert_eq!(quotes.load(Ordering::SeqCst), 2);

        // Turning tray mode back off pauses quotes again while still hidden.
        hub.set_tray_mode(false);
        tokio::task::yield_now().await;
        assert_eq!(hub.is_paused(PollerKind::Quotes), Some(true));
        advance(Duration::from_secs(30)).await;
        assert_eq!(quotes.load(Ordering::SeqCst), 2, "quotes paused again");

        assert!(!hub.runs_hidden(), "hidden but tray mode off");
        hub.set_tray_mode(true);
        assert!(hub.runs_hidden());
        hub.set_tray_mode(false);

        // Showing the window resumes quotes.
        hub.set_window_hidden(false);
        tokio::task::yield_now().await;
        assert_eq!(hub.is_paused(PollerKind::Quotes), Some(false));
        assert_eq!(quotes.load(Ordering::SeqCst), 3);
    }

    #[tokio::test(start_paused = true)]
    async fn set_market_open_switches_all_pollers_between_open_and_closed_intervals() {
        let hub = PollerHub::new(noop_emit());
        let portfolio = Arc::new(AtomicUsize::new(0));

        hub.register(
            PollerKind::Portfolio,
            Intervals::new(Duration::from_secs(10), Duration::from_secs(300)),
            counter_fn(portfolio.clone()),
        );

        // Starts closed (300 s).
        tokio::task::yield_now().await;
        assert_eq!(portfolio.load(Ordering::SeqCst), 1);
        advance(Duration::from_secs(30)).await;
        assert_eq!(portfolio.load(Ordering::SeqCst), 1);

        // Market opens -> 10 s cadence.
        hub.set_market_open(true);
        tokio::task::yield_now().await;
        advance(Duration::from_secs(10)).await;
        assert_eq!(portfolio.load(Ordering::SeqCst), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn paused_hub_does_not_run_newly_registered_pollers_until_resumed() {
        let hub = PollerHub::new_paused(noop_emit());
        let quotes = Arc::new(AtomicUsize::new(0));

        hub.register(
            PollerKind::Quotes,
            Intervals::fixed(Duration::from_secs(5)),
            counter_fn(quotes.clone()),
        );
        advance(Duration::from_secs(60)).await;
        assert_eq!(quotes.load(Ordering::SeqCst), 0);

        hub.resume_all();
        tokio::task::yield_now().await;
        assert_eq!(quotes.load(Ordering::SeqCst), 1);
    }
}
