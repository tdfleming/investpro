//! Chart window page (PLAN.md §4.5, IPC.md § Window capabilities, option A).
//!
//! Tauri's `app.security.csp` is app-wide, so the TradingView widget can't be allowed
//! there without loosening the main window. Instead the chart page is served by Rust
//! from its own URI scheme, `chart://localhost/` (Windows/Android:
//! `http://chart.localhost/`), with its own `Content-Security-Policy` header that allows
//! only TradingView's script and frame origins. Tauri's CSP is never applied to this
//! scheme and this CSP is never applied to the main window.
//!
//! The page has **no script of its own**: the widget config is the JSON body of the
//! TradingView `<script src>` tag, which the browser does not execute. The window that
//! shows it has label `chart`, whose capability (`capabilities/chart.json`) grants
//! nothing, so every `invoke` from it is rejected by the ACL (verified in task P2-01, see
//! docs/notes/p2-01-chart-spike.md).

use tauri::http::{Response, StatusCode, header};
use tauri::{AppHandle, Runtime, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

/// URI scheme the chart page is served from.
pub const SCHEME: &str = "chart";

/// Window label; must match `capabilities/chart.json` (which grants no permissions).
pub const WINDOW_LABEL: &str = "chart";

/// TradingView's embed script for the Advanced Chart widget.
const EMBED_SCRIPT: &str =
    "https://s3.tradingview.com/external-embedding/embed-widget-advanced-chart.js";

/// CSP for the chart page only. `style-src 'unsafe-inline'` covers our own `<style>`
/// block and the styles the embed script sets; no inline or remote script other than
/// TradingView's embed script can run.
pub const CSP: &str = "default-src 'none'; \
     script-src https://s3.tradingview.com; \
     frame-src https://www.tradingview-widget.com https://s.tradingview.com; \
     style-src 'unsafe-inline'; \
     img-src data:; \
     base-uri 'none'; \
     form-action 'none'";

/// Top-level and frame navigations the chart window may make. Anything else (links in
/// the widget, redirects) is cancelled.
const ALLOWED_NAV_ORIGINS: &[&str] = &[
    "chart://localhost",
    "http://chart.localhost",
    "https://www.tradingview-widget.com",
    "https://s.tradingview.com",
];

/// Intervals the Advanced Chart widget accepts.
const INTERVALS: &[&str] = &[
    "1", "3", "5", "15", "30", "60", "120", "180", "240", "D", "W", "M",
];

const FOOTER: &str = "Chart data: TradingView. May differ from ClearStreet prices.";

/// `EXCHANGE:TICKER` in TradingView's format, e.g. `NASDAQ:AAPL`, `NYSE:BRK.B`.
fn is_valid_tv_symbol(symbol: &str) -> bool {
    let Some((exchange, ticker)) = symbol.split_once(':') else {
        return false;
    };
    (1..=16).contains(&exchange.len())
        && exchange.bytes().all(|b| b.is_ascii_uppercase())
        && (1..=20).contains(&ticker.len())
        && ticker
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
}

fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// The URL the chart window loads for a TradingView symbol (already mapped from the
/// instrument's exchange by the caller).
pub fn page_url(tv_symbol: &str, interval: Option<&str>) -> url::Url {
    #[cfg(any(windows, target_os = "android"))]
    let base = "http://chart.localhost/";
    #[cfg(not(any(windows, target_os = "android")))]
    let base = "chart://localhost/";
    // Constant, valid URL.
    let mut url = url::Url::parse(base).expect("chart base URL is a valid constant");
    url.query_pairs_mut().append_pair("symbol", tv_symbol);
    if let Some(i) = interval {
        url.query_pairs_mut().append_pair("interval", i);
    }
    url
}

/// Renders the page for a request URL. Invalid or missing symbols get the
/// "No chart available" page instead of a widget.
pub fn render_page(url: &url::Url) -> String {
    let mut symbol = None;
    let mut interval = "D".to_string();
    for (k, v) in url.query_pairs() {
        match k.as_ref() {
            "symbol" => symbol = Some(v.into_owned()),
            "interval" if INTERVALS.contains(&v.as_ref()) => interval = v.into_owned(),
            _ => {}
        }
    }
    let raw = symbol.unwrap_or_default();
    let ticker: String = raw
        .rsplit(':')
        .next()
        .unwrap_or("")
        .chars()
        .take(24)
        .collect();
    let title = escape_html(&format!("Chart: {ticker}"));

    let body = if is_valid_tv_symbol(&raw) {
        let config = serde_json::json!({
            "autosize": true,
            "symbol": raw,
            "interval": interval,
            "timezone": "America/New_York",
            "theme": "dark",
            "style": "1",
            "locale": "en",
            "allow_symbol_change": false,
            "save_image": false,
            "calendar": false,
            "support_host": "https://www.tradingview.com",
        });
        // The symbol is validated to [A-Z0-9.:-] and the interval comes from a fixed
        // list, so the JSON can't contain `</script>`.
        format!(
            r#"<div class="tradingview-widget-container"><div class="tradingview-widget-container__widget"></div><script type="text/javascript" src="{EMBED_SCRIPT}" async>{config}</script></div>"#
        )
    } else {
        format!(
            r#"<p class="empty">No chart available for {}.</p>"#,
            escape_html(&ticker)
        )
    };

    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>{title}</title>
<style>
{tokens}
html, body {{ height: 100%; margin: 0; }}
body {{ display: flex; flex-direction: column; background: var(--bg); color: var(--muted);
  font: 12px/1.4 system-ui, sans-serif; }}
main {{ flex: 1; min-height: 0; }}
.tradingview-widget-container, .tradingview-widget-container__widget {{ height: 100%; width: 100%; }}
.empty {{ margin: 0; padding: 24px; color: var(--text-2); font-size: 14px; }}
footer {{ padding: 6px 12px; border-top: 1px solid var(--line); background: var(--s1); }}
</style>
</head>
<body>
<main>{body}</main>
<footer>{FOOTER}</footer>
</body>
</html>
"#,
        tokens = include_str!("../../src/styles/tokens.css"),
    )
}

/// Handler for the `chart` URI scheme: only `/` is served, with the chart CSP.
pub fn respond(uri: &str) -> Response<Vec<u8>> {
    let page = url::Url::parse(uri)
        .ok()
        .filter(|u| matches!(u.path(), "" | "/" | "/index.html"));
    let Some(url) = page else {
        return Response::builder()
            .status(StatusCode::NOT_FOUND)
            .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
            .body(b"not found".to_vec())
            .unwrap_or_default();
    };
    Response::builder()
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header("Content-Security-Policy", CSP)
        .header("X-Content-Type-Options", "nosniff")
        .header("Referrer-Policy", "no-referrer")
        .header(header::CACHE_CONTROL, "no-store")
        .body(render_page(&url).into_bytes())
        .unwrap_or_default()
}

/// Whether the chart window may navigate (top level or frame) to `url`.
pub fn navigation_allowed(url: &url::Url) -> bool {
    let origin = url.origin().ascii_serialization();
    // Custom schemes have an opaque origin; compare scheme://host instead.
    let scheme_host = format!("{}://{}", url.scheme(), url.host_str().unwrap_or(""));
    url.as_str() == "about:blank"
        || ALLOWED_NAV_ORIGINS.contains(&origin.as_str())
        || ALLOWED_NAV_ORIGINS.contains(&scheme_host.as_str())
}

/// TradingView exchange prefix for an instrument's listing venue (`Instrument.venue`, the
/// MIC of the primary listing venue), or `None` when we don't know it. MICs and the
/// common exchange names are both accepted, case-insensitively.
///
/// The Nasdaq market-tier MICs (`XNGS`, `XNMS`, `XNCM`) map to `NASDAQ` like `XNAS`: the
/// API spec's own `Instrument.venue` example is `XNMS`. `XASE` (NYSE American, formerly
/// AMEX) uses TradingView's `AMEX` prefix, as NYSE Arca does.
pub fn tv_prefix(exchange: &str) -> Option<&'static str> {
    match exchange.trim().to_ascii_uppercase().as_str() {
        "XNAS" | "XNGS" | "XNMS" | "XNCM" | "NASDAQ" => Some("NASDAQ"),
        "XNYS" | "NYSE" => Some("NYSE"),
        "ARCX" | "NYSE ARCA" | "NYSEARCA" | "ARCA" => Some("AMEX"),
        "XASE" | "AMEX" | "NYSE AMERICAN" => Some("AMEX"),
        "BATS" | "CBOE BZX" | "BZX" => Some("BATS"),
        _ => None,
    }
}

/// Length of an OSI option symbol: 6-char root (space padded) + YYMMDD + C/P + 8-digit
/// strike, e.g. `"TSLA  250117C00190000"`.
const OSI_LEN: usize = 21;
const OSI_ROOT_LEN: usize = 6;

/// Whether `symbol` is an OSI option symbol. The symbol is checked exactly as given,
/// never trimmed (CLAUDE.md rule 6): the padding spaces are part of the format.
pub fn is_osi_symbol(symbol: &str) -> bool {
    let b = symbol.as_bytes();
    if b.len() != OSI_LEN {
        return false;
    }
    let (root, rest) = b.split_at(OSI_ROOT_LEN);
    // Root: 1-6 letters/digits, then only padding spaces.
    let used = root.iter().take_while(|c| **c != b' ').count();
    let root_ok = used >= 1
        && root[..used]
            .iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        && root[used..].iter().all(|c| *c == b' ');
    root_ok
        && rest[..6].iter().all(u8::is_ascii_digit)
        && matches!(rest[6], b'C' | b'P')
        && rest[7..].iter().all(u8::is_ascii_digit)
}

/// The OSI root of an option symbol: the fixed-width 6-char root with only its trailing
/// padding spaces removed (`"TSLA  250117C00190000"` → `"TSLA"`). `None` if `symbol`
/// isn't an OSI symbol. The root is usually, but not always, the underlying's ticker
/// (e.g. `SPXW` for `SPX`), so prefer the contract's `underlying_instrument_id`.
pub fn osi_root(symbol: &str) -> Option<&str> {
    if !is_osi_symbol(symbol) {
        return None;
    }
    Some(symbol[..OSI_ROOT_LEN].trim_end_matches(' '))
}

/// Whether `interval` is one the Advanced Chart widget accepts.
pub fn is_valid_interval(interval: &str) -> bool {
    INTERVALS.contains(&interval)
}

/// What the chart window should show: the page URL and the window title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartTarget {
    pub url: url::Url,
    pub title: String,
}

impl ChartTarget {
    /// Target for an equity/ETF `ticker` listed on `exchange`. An unknown exchange still
    /// opens the window, on a URL whose symbol is the bare ticker: it fails the page's
    /// `EXCHANGE:TICKER` validation, so the page shows "No chart available for {TICKER}."
    pub fn for_listing(ticker: &str, exchange: &str, interval: Option<&str>) -> Self {
        let symbol = match tv_prefix(exchange) {
            Some(prefix) => format!("{prefix}:{ticker}"),
            None => ticker.to_string(),
        };
        Self {
            url: page_url(&symbol, interval),
            title: format!("Chart: {ticker}"),
        }
    }
}

/// What `open_chart_window` does with the window, decided without touching one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowAction {
    /// No chart window yet: build it on the target.
    Create(ChartTarget),
    /// The chart window is open: navigate it to the target, retitle and focus it. It
    /// can't `listen`, so events can't change its symbol (IPC.md § Window capabilities).
    Reuse(ChartTarget),
}

pub fn plan_window(window_exists: bool, target: ChartTarget) -> WindowAction {
    if window_exists {
        WindowAction::Reuse(target)
    } else {
        WindowAction::Create(target)
    }
}

/// Builds the chart window. It gets no capabilities (label `chart`), may only navigate
/// to the chart page and TradingView's widget frames, and can't open new windows.
pub fn build_window<R: Runtime>(
    app: &AppHandle<R>,
    target: &ChartTarget,
) -> tauri::Result<WebviewWindow<R>> {
    WebviewWindowBuilder::new(
        app,
        WINDOW_LABEL,
        WebviewUrl::CustomProtocol(target.url.clone()),
    )
    .title(&target.title)
    .inner_size(1100.0, 700.0)
    .min_inner_size(640.0, 400.0)
    .on_navigation(navigation_allowed)
    .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
    .build()
}

/// Opens the chart window on `target`, or points the open one at it.
pub fn show<R: Runtime>(app: &AppHandle<R>, target: ChartTarget) -> tauri::Result<()> {
    use tauri::Manager as _;
    let existing = app.get_webview_window(WINDOW_LABEL);
    match plan_window(existing.is_some(), target) {
        WindowAction::Create(target) => {
            build_window(app, &target)?;
        }
        WindowAction::Reuse(target) => {
            // plan_window returns Reuse only when the window exists.
            let Some(window) = existing else {
                return Ok(());
            };
            window.navigate(target.url)?;
            window.set_title(&target.title)?;
            window.unminimize()?;
            window.set_focus()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_label_is_the_one_with_no_capabilities() {
        let cap: serde_json::Value =
            serde_json::from_str(include_str!("../capabilities/chart.json")).expect("json");
        assert_eq!(cap["windows"], serde_json::json!([WINDOW_LABEL]));
        assert_eq!(cap["permissions"], serde_json::json!([]));
    }

    #[test]
    fn page_url_carries_symbol() {
        let url = page_url("NASDAQ:AAPL", Some("D"));
        assert_eq!(
            url.query(),
            Some("symbol=NASDAQ%3AAAPL&interval=D"),
            "{url}"
        );
    }

    #[test]
    fn valid_symbol_renders_widget_without_inline_script() {
        let html = render_page(&page_url("NASDAQ:AAPL", None));
        assert!(html.contains(r#""symbol":"NASDAQ:AAPL""#));
        assert!(html.contains(r#""interval":"D""#));
        assert!(html.contains(EMBED_SCRIPT));
        assert!(html.contains("<title>Chart: AAPL</title>"));
        assert!(html.contains(FOOTER));
        // Every <script> tag has a src (the JSON body is config, not executed).
        assert_eq!(html.matches("<script").count(), 1);
        assert!(html.contains(r#"<script type="text/javascript" src=""#));
    }

    #[test]
    fn invalid_symbol_shows_no_chart_and_is_escaped() {
        let html = render_page(&page_url("X:<img src=x onerror=alert(1)>", None));
        assert!(!html.contains("<script"));
        assert!(!html.contains("<img"));
        assert!(html.contains("No chart available for &lt;img"));

        let html = render_page(&url::Url::parse("chart://localhost/").expect("url"));
        assert!(html.contains("No chart available for ."));
    }

    #[test]
    fn unknown_interval_falls_back_to_daily() {
        let html = render_page(&page_url("NYSE:BRK.B", Some("\"};alert(1)//")));
        assert!(html.contains(r#""interval":"D""#));
        assert!(html.contains(r#""symbol":"NYSE:BRK.B""#));
    }

    #[test]
    fn symbol_validation() {
        assert!(is_valid_tv_symbol("NASDAQ:AAPL"));
        assert!(is_valid_tv_symbol("NYSE:BRK.B"));
        assert!(is_valid_tv_symbol("AMEX:SPY"));
        assert!(!is_valid_tv_symbol("AAPL"));
        assert!(!is_valid_tv_symbol("nasdaq:aapl"));
        assert!(!is_valid_tv_symbol("NASDAQ:AA PL"));
        assert!(!is_valid_tv_symbol("NASDAQ:</script>"));
        assert!(!is_valid_tv_symbol(":AAPL"));
    }

    #[test]
    fn respond_sets_chart_csp_and_404s_other_paths() {
        let ok = respond("chart://localhost/?symbol=NASDAQ%3AAAPL");
        assert_eq!(ok.status(), StatusCode::OK);
        assert_eq!(
            ok.headers()
                .get("Content-Security-Policy")
                .and_then(|v| v.to_str().ok()),
            Some(CSP)
        );
        let missing = respond("chart://localhost/other.js");
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
        assert!(missing.headers().get("Content-Security-Policy").is_none());
    }

    #[test]
    fn csp_allows_only_tradingview_and_no_inline_script() {
        let script_src = CSP
            .split(';')
            .map(str::trim)
            .find(|d| d.starts_with("script-src"))
            .expect("script-src");
        assert_eq!(script_src, "script-src https://s3.tradingview.com");
        assert!(CSP.starts_with("default-src 'none'"));
        assert!(!CSP.contains("'unsafe-eval'"));
        assert!(!CSP.contains("ipc:"));
        assert!(!CSP.contains("connect-src"));
    }

    #[test]
    fn navigation_allowlist() {
        let ok = |s: &str| navigation_allowed(&url::Url::parse(s).expect("url"));
        assert!(ok("chart://localhost/?symbol=NASDAQ%3AAAPL"));
        assert!(ok("http://chart.localhost/?symbol=NASDAQ%3AAAPL"));
        assert!(ok(
            "https://www.tradingview-widget.com/embed-widget/advanced-chart/?locale=en"
        ));
        assert!(ok("https://s.tradingview.com/widgetembed/"));
        assert!(ok("about:blank"));
        assert!(!ok("https://www.tradingview.com/chart/"));
        assert!(!ok("https://evil.example/"));
        assert!(!ok("tauri://localhost/"));
        assert!(!ok("http://localhost:1420/"));
    }

    #[test]
    fn exchange_mapping() {
        for (venue, prefix) in [
            ("XNAS", "NASDAQ"),
            ("NASDAQ", "NASDAQ"),
            ("XNMS", "NASDAQ"),
            ("XNGS", "NASDAQ"),
            ("XNCM", "NASDAQ"),
            ("xnas", "NASDAQ"),
            ("XNYS", "NYSE"),
            ("NYSE", "NYSE"),
            ("ARCX", "AMEX"),
            ("NYSE Arca", "AMEX"),
            ("XASE", "AMEX"),
            ("AMEX", "AMEX"),
            ("NYSE American", "AMEX"),
            ("BATS", "BATS"),
            ("Cboe BZX", "BATS"),
        ] {
            assert_eq!(tv_prefix(venue), Some(prefix), "{venue}");
        }
        // BATO (Cboe options) isn't a stock listing venue; options chart their underlying.
        for unknown in ["", "XLON", "BATO", "OTC", "NASDAQ:"] {
            assert_eq!(tv_prefix(unknown), None, "{unknown:?}");
        }
    }

    #[test]
    fn listing_target_known_exchange_renders_chart() {
        let t = ChartTarget::for_listing("AAPL", "XNAS", None);
        assert_eq!(t.title, "Chart: AAPL");
        assert_eq!(t.url, page_url("NASDAQ:AAPL", None));
        let html = render_page(&t.url);
        assert!(html.contains(r#""symbol":"NASDAQ:AAPL""#));
        assert!(html.contains(FOOTER));

        let t = ChartTarget::for_listing("SPY", "ARCX", Some("60"));
        assert_eq!(t.url, page_url("AMEX:SPY", Some("60")));
    }

    #[test]
    fn listing_target_unknown_exchange_shows_no_chart() {
        let t = ChartTarget::for_listing("VOD", "XLON", None);
        assert_eq!(t.title, "Chart: VOD");
        let html = render_page(&t.url);
        assert!(html.contains("No chart available for VOD."));
        assert!(!html.contains("<script"));
        assert!(html.contains(FOOTER));
    }

    #[test]
    fn osi_detection_and_root() {
        assert_eq!(osi_root("TSLA  250117C00190000"), Some("TSLA"));
        assert_eq!(osi_root("SPXW  261218P05000000"), Some("SPXW"));
        assert_eq!(osi_root("BRKB1 260320C00500000"), Some("BRKB1"));
        assert_eq!(osi_root("ABCDEF260320C00500000"), Some("ABCDEF"));
        assert_eq!(osi_root("A     260320C00500000"), Some("A"));

        // Checked exactly as given, never trimmed: a missing or extra space is not OSI.
        for not_osi in [
            "TSLA 250117C00190000",
            " TSLA 250117C00190000",
            "TSLA  250117C00190000 ",
            "TS LA 250117C00190000",
            "      250117C00190000",
            "TSLA  250117X00190000",
            "tsla  250117C00190000",
            "TSLA  2501A7C00190000",
            "AAPL",
            "BRK.B",
        ] {
            assert!(!is_osi_symbol(not_osi), "{not_osi:?}");
            assert_eq!(osi_root(not_osi), None);
        }
    }

    #[test]
    fn window_plan_reuses_an_open_window() {
        let t = ChartTarget::for_listing("MSFT", "XNAS", None);
        assert_eq!(
            plan_window(false, t.clone()),
            WindowAction::Create(t.clone())
        );
        assert_eq!(plan_window(true, t.clone()), WindowAction::Reuse(t));
    }

    #[test]
    fn interval_validation() {
        assert!(is_valid_interval("D"));
        assert!(is_valid_interval("60"));
        assert!(!is_valid_interval("d"));
        assert!(!is_valid_interval(""));
        assert!(!is_valid_interval("2"));
    }
}
