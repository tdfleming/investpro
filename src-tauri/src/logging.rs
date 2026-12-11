//! Logging setup (CLAUDE.md, DB_SCHEMA.md § Where other data lives).
//!
//! - stdout in debug builds, plus a daily-rotated file `investpro.<date>.log` in the app
//!   log directory, keeping 7 files.
//! - Every field whose name looks secret (`authorization`, `key`, `token`, `passphrase`,
//!   `password`, `secret`, `x-api-key`) is written as `[redacted]`, and any
//!   `Bearer <value>`, `x-api-key: <value>` or `sk-ant-…` (Anthropic key) inside other
//!   values is masked too. This is a safety net; code must still never log secrets.

use std::fmt;
use std::path::Path;

use tracing::field::{Field, Visit};
use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::field::{MakeVisitor, VisitFmt, VisitOutput};
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::fmt::format::{DefaultFields, Format, Full, Writer};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};

pub const REDACTED: &str = "[redacted]";

const SENSITIVE_NAMES: [&str; 7] = [
    "authorization",
    "key",
    "token",
    "passphrase",
    "password",
    "secret",
    // Already covered by "key"; listed so it stays covered (SAFETY.md C-1).
    "x-api-key",
];

fn is_sensitive(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    SENSITIVE_NAMES.iter().any(|s| name.contains(s))
}

/// Replaces the value after every `Bearer ` (case-insensitive) with `[redacted]`.
pub fn mask_bearer(input: &str) -> String {
    const NEEDLE: &str = "bearer ";
    let lower = input.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while let Some(pos) = lower[i..].find(NEEDLE) {
        let start = i + pos + NEEDLE.len();
        out.push_str(&input[i..start]);
        out.push_str(REDACTED);
        // Skip the token: everything up to the next whitespace or quote.
        let rest = &input[start..];
        let end = rest
            .find(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == ',')
            .unwrap_or(rest.len());
        i = start + end;
    }
    out.push_str(&input[i..]);
    out
}

/// Replaces every Anthropic key (`sk-ant-…`, case-insensitive) with `[redacted]`.
fn mask_anthropic_key(input: &str) -> String {
    const NEEDLE: &str = "sk-ant-";
    let lower = input.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while let Some(pos) = lower[i..].find(NEEDLE) {
        let start = i + pos;
        out.push_str(&input[i..start]);
        out.push_str(REDACTED);
        let rest = &input[start..];
        i = start
            + rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
                .unwrap_or(rest.len());
    }
    out.push_str(&input[i..]);
    out
}

/// Replaces the value after every `x-api-key` (`x-api-key: v`, `"x-api-key": "v"`, …).
fn mask_api_key_header(input: &str) -> String {
    const NEEDLE: &str = "x-api-key";
    let is_separator = |c: char| matches!(c, ' ' | ':' | '=' | '"' | '\'' | '\\');
    let lower = input.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while let Some(pos) = lower[i..].find(NEEDLE) {
        let name_end = i + pos + NEEDLE.len();
        let rest = &input[name_end..];
        let value = name_end + rest.find(|c| !is_separator(c)).unwrap_or(rest.len());
        out.push_str(&input[i..value]);
        i = value;
        // Only `name: value` and `name=value`, not the words "x-api-key header".
        if input[name_end..value].contains([':', '=']) {
            let rest = &input[value..];
            let len = rest
                .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | '\\' | '}'))
                .unwrap_or(rest.len());
            if len > 0 {
                out.push_str(REDACTED);
            }
            i = value + len;
        }
    }
    out.push_str(&input[i..]);
    out
}

/// Every mask applied to the text of a field or message.
fn mask_secrets(input: &str) -> String {
    mask_api_key_header(&mask_anthropic_key(&mask_bearer(input)))
}

/// Field formatter that wraps tracing-subscriber's default one and redacts secrets.
#[derive(Debug, Default, Clone, Copy)]
pub struct RedactingFields;

impl<'a> MakeVisitor<Writer<'a>> for RedactingFields {
    type Visitor = RedactingVisitor<<DefaultFields as MakeVisitor<Writer<'a>>>::Visitor>;

    fn make_visitor(&self, target: Writer<'a>) -> Self::Visitor {
        RedactingVisitor(DefaultFields::new().make_visitor(target))
    }
}

pub struct RedactingVisitor<V>(V);

impl<V: Visit> Visit for RedactingVisitor<V> {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        if is_sensitive(field.name()) {
            self.0.record_str(field, REDACTED);
        } else {
            let text = format!("{value:?}");
            let masked = mask_secrets(&text);
            if masked == text {
                self.0.record_debug(field, value);
            } else {
                self.0.record_debug(field, &format_args!("{masked}"));
            }
        }
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        if is_sensitive(field.name()) {
            self.0.record_str(field, REDACTED);
        } else {
            self.0.record_str(field, &mask_secrets(value));
        }
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        if is_sensitive(field.name()) {
            self.0.record_str(field, REDACTED);
        } else {
            self.0.record_i64(field, value);
        }
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        if is_sensitive(field.name()) {
            self.0.record_str(field, REDACTED);
        } else {
            self.0.record_u64(field, value);
        }
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        if is_sensitive(field.name()) {
            self.0.record_str(field, REDACTED);
        } else {
            self.0.record_bool(field, value);
        }
    }

    fn record_error(&mut self, field: &Field, value: &(dyn std::error::Error + 'static)) {
        self.record_debug(field, &format_args!("{value}"));
    }
}

impl<V: VisitOutput<fmt::Result>> VisitOutput<fmt::Result> for RedactingVisitor<V> {
    fn finish(self) -> fmt::Result {
        self.0.finish()
    }
}

impl<V: VisitFmt> VisitFmt for RedactingVisitor<V> {
    fn writer(&mut self) -> &mut dyn fmt::Write {
        self.0.writer()
    }
}

/// The app's log layer: tracing-subscriber's fmt layer with [`RedactingFields`], writing
/// to `writer`. Used for the log file and stdout, and by the S-15 tests.
pub fn fmt_layer<S, W>(
    writer: W,
) -> tracing_subscriber::fmt::Layer<S, RedactingFields, Format<Full>, W>
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
    W: for<'w> MakeWriter<'w> + 'static,
{
    tracing_subscriber::fmt::layer()
        .with_writer(writer)
        .fmt_fields(RedactingFields)
}

fn env_filter() -> EnvFilter {
    EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,investpro_lib=debug"))
}

/// Installs the global subscriber. Keep the returned guard alive for the app's lifetime,
/// or buffered file logs are lost on exit.
pub fn init(log_dir: &Path) -> Result<WorkerGuard, crate::error::AppError> {
    std::fs::create_dir_all(log_dir).map_err(|e| {
        crate::error::AppError::internal(format!("Couldn't create the log folder: {e}"))
    })?;

    let appender = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("investpro")
        .filename_suffix("log")
        .max_log_files(7)
        .build(log_dir)
        .map_err(|e| {
            crate::error::AppError::internal(format!("Couldn't open the log file: {e}"))
        })?;
    let (file_writer, guard) = tracing_appender::non_blocking(appender);

    let file_layer = fmt_layer(file_writer)
        .with_ansi(false)
        .with_filter(env_filter());

    let stdout_layer =
        cfg!(debug_assertions).then(|| fmt_layer(std::io::stdout).with_filter(env_filter()));

    tracing_subscriber::registry()
        .with(file_layer)
        .with(stdout_layer)
        .try_init()
        .map_err(|e| {
            crate::error::AppError::internal(format!("Logging was already set up: {e}"))
        })?;

    Ok(guard)
}

#[cfg(test)]
pub(crate) mod test_support {
    use std::io;
    use std::sync::{Arc, Mutex};

    use super::RedactingFields;

    /// An in-memory log sink (clone it into the layer's writer, read it afterwards).
    #[derive(Clone, Default)]
    pub struct Buf(pub Arc<Mutex<Vec<u8>>>);

    impl Buf {
        pub fn text(&self) -> String {
            String::from_utf8_lossy(&self.0.lock().expect("lock")).into_owned()
        }
    }

    /// A subscriber that writes to `buf` through [`RedactingFields`], like the app's log.
    pub fn subscriber(buf: &Buf) -> impl tracing::Subscriber + Send + Sync + use<> {
        // With only one subscriber alive, tracing asks the *calling* thread's default
        // whether a new log line is wanted, so a parallel test without a subscriber could
        // switch that line off for this one. A second, silent subscriber prevents that.
        static KEEP_ALIVE: std::sync::OnceLock<tracing::Dispatch> = std::sync::OnceLock::new();
        KEEP_ALIVE.get_or_init(|| tracing::Dispatch::new(tracing_subscriber::registry()));
        let writer = buf.clone();
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_writer(move || writer.clone())
            .with_ansi(false)
            .fmt_fields(RedactingFields)
            .finish()
    }

    /// Everything `f` logs on this thread, as the app would write it.
    pub fn capture(f: impl FnOnce()) -> String {
        let buf = Buf::default();
        tracing::subscriber::with_default(subscriber(&buf), f);
        buf.text()
    }

    impl io::Write for Buf {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.0.lock().expect("lock").extend_from_slice(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::capture;
    use super::*;

    #[test]
    fn s15_authorization_field_is_redacted() {
        let out = capture(|| tracing::info!(authorization = "Bearer abc", "request sent"));
        assert!(out.contains("authorization=\"[redacted]\""), "{out}");
        assert!(!out.contains("abc"), "{out}");
    }

    #[test]
    fn s15_other_sensitive_names_are_redacted() {
        let out = capture(|| {
            tracing::info!(
                api_key = "k-123",
                passphrase = "hunter2",
                token = 42_u64,
                "x"
            );
        });
        assert!(
            !out.contains("k-123") && !out.contains("hunter2") && !out.contains("token=42"),
            "{out}"
        );
        assert_eq!(out.matches(REDACTED).count(), 3, "{out}");
    }

    #[test]
    fn s15_bearer_inside_other_values_is_masked() {
        let out = capture(|| {
            let header = "Authorization: Bearer eyJabc.def.ghi";
            tracing::warn!(raw = header, "dump");
            tracing::warn!(dbg = ?header, "dump");
            tracing::warn!("message with Bearer eyJxyz inside");
        });
        assert!(!out.contains("eyJ"), "{out}");
        assert!(out.contains("Bearer [redacted]"), "{out}");
    }

    #[test]
    fn c1_anthropic_keys_are_redacted_everywhere() {
        let key = "sk-ant-api03-abc_DEF-123";
        let out = capture(|| {
            let span = tracing::info_span!("call", "x-api-key" = key, note = key);
            let _entered = span.enter();
            tracing::info!("x-api-key" = "plainvalue", "field");
            tracing::info!(dump = ?[("x-api-key", "plainvalue")], body = key, "text {key}");
            tracing::info!("x-api-key: plainvalue, next");
        });
        assert!(!out.contains("sk-ant-") && !out.contains("DEF"), "{out}");
        assert!(out.contains("x-api-key: [redacted], next"), "{out}");
        assert!(out.contains("text [redacted]"), "{out}");
    }

    #[test]
    fn mask_secrets_cases() {
        for (input, expected) in [
            ("key sk-ant-a_b-C9.", "key [redacted]."),
            ("SK-ANT-x sk-ant-", "[redacted] [redacted]"),
            (
                "{\"x-api-key\": \"abc\", \"b\": 1}",
                "{\"x-api-key\": \"[redacted]\", \"b\": 1}",
            ),
            ("X-Api-Key=abc é", "X-Api-Key=[redacted] é"),
            ("the x-api-key header", "the x-api-key header"),
            ("x-api-key:", "x-api-key:"),
            ("nothing here", "nothing here"),
        ] {
            assert_eq!(mask_secrets(input), expected);
        }
    }

    #[test]
    fn ordinary_fields_are_untouched() {
        let out = capture(|| tracing::info!(request_id = "ea0b1c2d", status = 200, "ok"));
        assert!(
            out.contains("request_id=\"ea0b1c2d\"") || out.contains("request_id=ea0b1c2d"),
            "{out}"
        );
        assert!(out.contains("status=200"), "{out}");
    }

    #[test]
    fn mask_bearer_cases() {
        assert_eq!(mask_bearer("Bearer abc"), "Bearer [redacted]");
        assert_eq!(mask_bearer("x bearer abc y"), "x bearer [redacted] y");
        assert_eq!(mask_bearer("\"Bearer abc\""), "\"Bearer [redacted]\"");
        assert_eq!(mask_bearer("no secrets here"), "no secrets here");
    }
}
