//! Coach settings (IPC.md `CoachSettings`): the monthly cap and each route's model and
//! effort. Kept in `kv` `coach_settings`.

use std::collections::BTreeMap;
use std::str::FromStr;

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;

use super::api::{CoachEffort, CoachModel};
use super::route::CoachRoute;
use crate::db::{self, Db};
use crate::error::AppError;

const KV_KEY: &str = "coach_settings";

/// User decision OQ-3: $1.00 to $100.00, default $10.00.
pub const MIN_CAP: Decimal = Decimal::ONE;
pub const MAX_CAP: Decimal = Decimal::ONE_HUNDRED;
pub const DEFAULT_CAP: Decimal = Decimal::TEN;
pub const MSG_CAP_RANGE: &str = "Enter an amount from $1 to $100.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouteSettings {
    pub model: CoachModel,
    pub effort: CoachEffort,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoachSettings {
    /// USD, always between [`MIN_CAP`] and [`MAX_CAP`].
    #[serde(serialize_with = "dollars")]
    pub monthly_cap: Decimal,
    /// Every route, always.
    pub routes: BTreeMap<CoachRoute, RouteSettings>,
}

/// `coach_update_settings`: only what is given changes. `routes` may hold some routes.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct CoachSettingsPatch {
    pub monthly_cap: Option<String>,
    pub routes: Option<BTreeMap<CoachRoute, RouteSettings>>,
}

fn dollars<S: Serializer>(value: &Decimal, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&format!("{value:.2}"))
}

impl Default for CoachSettings {
    fn default() -> Self {
        Self {
            monthly_cap: DEFAULT_CAP,
            routes: CoachRoute::ALL
                .into_iter()
                .map(|r| (r, default_route(r)))
                .collect(),
        }
    }
}

fn default_route(route: CoachRoute) -> RouteSettings {
    RouteSettings {
        model: route.default_model(),
        effort: route.default_effort(),
    }
}

/// Dollars with at most two decimals, from [`MIN_CAP`] to [`MAX_CAP`].
fn parse_cap(text: &str) -> Option<Decimal> {
    let text = text.trim();
    if !text.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    let cap = Decimal::from_str(text).ok()?;
    (cap.normalize().scale() <= 2 && (MIN_CAP..=MAX_CAP).contains(&cap)).then_some(cap)
}

impl CoachSettings {
    pub fn route(&self, route: CoachRoute) -> RouteSettings {
        self.routes
            .get(&route)
            .copied()
            .unwrap_or_else(|| default_route(route))
    }

    /// The settings with `patch` applied, or `validation` (`details.monthlyCap`).
    pub fn patched(&self, patch: CoachSettingsPatch) -> Result<Self, AppError> {
        let mut next = self.clone();
        if let Some(text) = patch.monthly_cap {
            next.monthly_cap = parse_cap(&text).ok_or_else(|| {
                AppError::validation(BTreeMap::from([(
                    "monthlyCap".to_owned(),
                    MSG_CAP_RANGE.to_owned(),
                )]))
            })?;
        }
        next.routes.extend(patch.routes.unwrap_or_default());
        Ok(next)
    }

    /// Nothing saved → the defaults. A part that can't be read falls back on its own: a
    /// route to its default, the cap to the **lowest** one (never more than was chosen).
    pub fn load(db: &Db) -> Self {
        let saved = match db::kv_get(db, KV_KEY) {
            Ok(None) => return Self::default(),
            Ok(Some(text)) => serde_json::from_str(&text).unwrap_or(Value::Null),
            Err(_) => Value::Null,
        };
        let monthly_cap = saved["monthlyCap"]
            .as_str()
            .and_then(parse_cap)
            .unwrap_or_else(|| {
                tracing::error!("couldn't read the coach's monthly limit; using the lowest one");
                MIN_CAP
            });
        let routes = CoachRoute::ALL
            .into_iter()
            .map(|r| {
                let choice = serde_json::from_value(saved["routes"][r.as_str()].clone());
                (r, choice.unwrap_or_else(|_| default_route(r)))
            })
            .collect();
        Self {
            monthly_cap,
            routes,
        }
    }

    pub fn save(&self, db: &Db) -> Result<(), AppError> {
        db::kv_set(db, KV_KEY, &serde_json::to_string(self)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;
    use serde_json::json;

    fn patch(value: Value) -> CoachSettingsPatch {
        serde_json::from_value(value).expect("patch")
    }

    #[test]
    fn defaults_are_the_user_decisions_and_serialise_like_ipc_md() {
        let json = serde_json::to_value(CoachSettings::default()).expect("json");
        assert_eq!(json["monthlyCap"], "10.00");
        assert_eq!(json["routes"].as_object().expect("routes").len(), 12);
        assert_eq!(
            json["routes"]["explain_term"],
            json!({ "model": "claude-haiku-5-5", "effort": "low" })
        );
        assert_eq!(
            json["routes"]["monthly_review"],
            json!({ "model": "claude-opus-5-5", "effort": "high" })
        );
    }

    #[test]
    fn cap_must_be_one_to_one_hundred_dollars() {
        let base = CoachSettings::default();
        for (text, cap) in [
            ("1", dec!(1)),
            ("1.00", dec!(1)),
            (" 25.50 ", dec!(25.50)),
            ("100.00", dec!(100)),
        ] {
            let next = base.patched(patch(json!({ "monthlyCap": text })));
            assert_eq!(next.expect(text).monthly_cap, cap);
        }
        for bad in [
            "", ".", "0.99", "100.01", "0", "-5", "+5", "1e1", "1_0", "$5", "5,00", "10.001", "ten",
        ] {
            let err = base
                .patched(patch(json!({ "monthlyCap": bad })))
                .expect_err(bad);
            assert_eq!(err.details.expect("details")["monthlyCap"], MSG_CAP_RANGE);
        }
        // A JSON number is never accepted as money.
        assert!(serde_json::from_value::<CoachSettingsPatch>(json!({ "monthlyCap": 5 })).is_err());
    }

    #[test]
    fn a_patch_changes_only_the_routes_it_names_and_only_to_known_models() {
        let next = CoachSettings::default()
            .patched(patch(json!({
                "routes": { "ask": { "model": "claude-sonnet-5-5", "effort": "low" } }
            })))
            .expect("patched");
        assert_eq!(next.route(CoachRoute::Ask).model, CoachModel::Sonnet);
        assert_eq!(next.monthly_cap, DEFAULT_CAP);
        let mut others = next.routes.clone();
        others.remove(&CoachRoute::Ask);
        assert!(others.iter().all(|(r, s)| *s == default_route(*r)));
        for bad in [
            json!({ "routes": { "ask": { "model": "claude-opus-4-8", "effort": "low" } } }),
            json!({ "routes": { "trade": { "model": "claude-opus-5-5", "effort": "low" } } }),
            json!({ "routes": { "ask": { "model": "claude-opus-5-5" } } }),
            json!({ "cap": "5" }),
        ] {
            assert!(serde_json::from_value::<CoachSettingsPatch>(bad).is_err());
        }
    }

    #[test]
    fn saved_settings_round_trip_and_damage_never_raises_the_cap() {
        let db = Db::open_in_memory().expect("db");
        assert_eq!(CoachSettings::load(&db), CoachSettings::default());
        let chosen = CoachSettings::default()
            .patched(patch(json!({
                "monthlyCap": "2.5",
                "routes": { "nl_alert": { "model": "claude-opus-5-5", "effort": "max" } }
            })))
            .expect("patched");
        chosen.save(&db).expect("save");
        assert_eq!(CoachSettings::load(&db), chosen);

        for bad in ["", "{}", r#"{"monthlyCap":"1000"}"#, r#"{"monthlyCap":50}"#] {
            db::kv_set(&db, KV_KEY, bad).expect("kv");
            let loaded = CoachSettings::load(&db);
            assert_eq!(loaded.monthly_cap, MIN_CAP, "{bad}");
            assert_eq!(loaded.routes, CoachSettings::default().routes);
        }
        // A retired model: that route goes back to its default, the rest is kept.
        db::kv_set(
            &db,
            KV_KEY,
            r#"{"monthlyCap":"20.00","routes":{"ask":{"model":"claude-old","effort":"low"},
               "rebalance":{"model":"claude-sonnet-5-5","effort":"low"}}}"#,
        )
        .expect("kv");
        let loaded = CoachSettings::load(&db);
        assert_eq!(loaded.monthly_cap, dec!(20));
        assert_eq!(
            loaded.route(CoachRoute::Ask),
            default_route(CoachRoute::Ask)
        );
        assert_eq!(
            loaded.route(CoachRoute::Rebalance).model,
            CoachModel::Sonnet
        );
    }
}
