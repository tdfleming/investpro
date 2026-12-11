//! Build-profile configuration (PLAN.md §4.7).
//!
//! The ClearStreet and coach base URLs are fixed at compile time by the `prod` cargo
//! feature. There is deliberately no environment variable, setting or command that can
//! change them, and the development API host is never used.

/// Base URL for every ClearStreet request.
#[cfg(feature = "prod")]
pub const BASE_URL: &str = "https://api.clearstreet.com";
/// Base URL for every ClearStreet request: the local stateful mock (docs/TESTING.md §4).
#[cfg(not(feature = "prod"))]
pub const BASE_URL: &str = "http://localhost:4011";

/// Base URL for every coach (Anthropic) request (SAFETY.md C-2).
#[cfg(feature = "prod")]
pub const COACH_BASE_URL: &str = "https://api.anthropic.com";
/// Base URL for every coach request: the fake endpoint of the local mock
/// (docs/TESTING.md §7.2). A mock build doesn't contain the real host at all.
#[cfg(not(feature = "prod"))]
pub const COACH_BASE_URL: &str = "http://localhost:4011/coach";

/// Build profile name shown in the UI and logs.
#[cfg(feature = "prod")]
pub const BUILD: &str = "prod";
/// Build profile name shown in the UI and logs.
#[cfg(not(feature = "prod"))]
pub const BUILD: &str = "mock";

/// Local database file in the app data folder (DB_SCHEMA.md). The mock build has its own, so
/// mock trades, journal entries and practice data never show up in the live app.
#[cfg(feature = "prod")]
pub const DB_FILE: &str = "investpro.sqlite3";
/// Local database file in the app data folder: the mock build's own (DB_SCHEMA.md).
#[cfg(not(feature = "prod"))]
pub const DB_FILE: &str = "investpro-mock.sqlite3";

/// App version from Cargo.toml.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Host (and port, if any) of [`BASE_URL`], for display, e.g. `localhost:4011`.
pub fn host() -> String {
    let url = url::Url::parse(BASE_URL).expect("BASE_URL is a valid URL constant");
    match (url.host_str(), url.port()) {
        (Some(h), Some(p)) => format!("{h}:{p}"),
        (Some(h), None) => h.to_string(),
        // Unreachable for the constants above; keep a readable fallback.
        (None, _) => BASE_URL.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(feature = "prod"))]
    #[test]
    fn mock_build_points_at_localhost() {
        assert_eq!(BASE_URL, "http://localhost:4011");
        assert_eq!(COACH_BASE_URL, "http://localhost:4011/coach");
        assert_eq!(BUILD, "mock");
        assert_eq!(DB_FILE, "investpro-mock.sqlite3");
        assert_eq!(host(), "localhost:4011");
    }

    #[cfg(feature = "prod")]
    #[test]
    fn prod_build_points_at_production_over_https() {
        assert_eq!(BASE_URL, "https://api.clearstreet.com");
        assert_eq!(COACH_BASE_URL, "https://api.anthropic.com");
        assert_eq!(BUILD, "prod");
        // Renaming this would orphan every installed user's data.
        assert_eq!(DB_FILE, "investpro.sqlite3");
        assert_eq!(host(), "api.clearstreet.com");
    }

    #[test]
    fn version_matches_cargo() {
        assert_eq!(VERSION, env!("CARGO_PKG_VERSION"));
    }
}
