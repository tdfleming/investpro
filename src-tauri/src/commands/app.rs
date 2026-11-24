//! `commands/app.rs` group (docs/IPC.md). More commands (settings, chart window, logs)
//! arrive in later tasks.

use serde::Serialize;

use crate::config;

/// Payload of `get_build_info`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildInfo {
    pub version: String,
    /// `"mock"` or `"prod"`.
    pub build: String,
    /// ClearStreet host the build talks to, e.g. `localhost:4011`.
    pub host: String,
}

/// Service function, callable from tests without a Tauri runtime.
pub fn build_info() -> BuildInfo {
    BuildInfo {
        version: config::VERSION.to_string(),
        build: config::BUILD.to_string(),
        host: config::host(),
    }
}

#[tauri::command]
pub fn get_build_info() -> BuildInfo {
    build_info()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serialises_camel_case_with_build_and_host() {
        let json = serde_json::to_value(build_info()).expect("serialisable");
        assert_eq!(json["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(json["build"], config::BUILD);
        assert_eq!(json["host"], config::host());
        assert_eq!(json.as_object().map(|o| o.len()), Some(3));
    }
}
