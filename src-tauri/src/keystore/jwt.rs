//! Reads the `exp` claim from the API key (a JWT) to warn before it expires (PLAN.md
//! §4.6). No signature check: this is only for display; ClearStreet is the authority.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Utc};

/// `exp` as a timestamp, or `None` if the key isn't a JWT or has no usable `exp`.
pub fn expires_at(token: &str) -> Option<DateTime<Utc>> {
    let payload = token.trim().split('.').nth(1)?;
    // Some encoders keep the padding; strip it so the no-pad decoder accepts both.
    let bytes = URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
    let claims: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let exp = claims.get("exp")?;
    let secs = exp.as_i64().or_else(|| exp.as_f64().map(|f| f as i64))?;
    DateTime::from_timestamp(secs, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jwt(payload: &str) -> String {
        format!(
            "{}.{}.sig",
            URL_SAFE_NO_PAD.encode(r#"{"alg":"RS256"}"#),
            URL_SAFE_NO_PAD.encode(payload)
        )
    }

    #[test]
    fn reads_exp() {
        let exp = expires_at(&jwt(r#"{"sub":"x","exp":1798934400}"#)).expect("exp");
        assert_eq!(exp.to_rfc3339(), "2027-01-03T00:00:00+00:00");
    }

    #[test]
    fn accepts_fractional_exp() {
        assert!(expires_at(&jwt(r#"{"exp":1798934400.5}"#)).is_some());
    }

    #[test]
    fn none_without_exp_or_for_non_jwts() {
        assert_eq!(expires_at(&jwt(r#"{"sub":"x"}"#)), None);
        assert_eq!(expires_at("not-a-jwt"), None);
        assert_eq!(expires_at("a.!!!.c"), None);
    }
}
