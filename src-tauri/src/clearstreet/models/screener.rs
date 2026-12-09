//! Screener (POST /v1/screener, GET /v1/screener/catalog, /v1/saved-screeners CRUD).
//!
//! Field references, filters and sorts keep the spec's snake_case shapes so a saved
//! screener, an Omni `open_screener` action and a search request can be forwarded
//! unchanged (spec `OpenScreenerAction`).
//!
//! **Numbers.** The spec allows a filter literal (`FilterValue.value`) and a result cell
//! (`ScreenerColumn.value`) to be a JSON number *or* a string. The app never handles them
//! as floats (CLAUDE.md rule 3): both are read into a `String` (a JSON number becomes
//! decimal text via `Decimal`, see [`number_text`] for its precision limit) and literals
//! are always *sent* as strings, the form the spec's own `OpenScreenerAction` example uses. Enum-like
//! fields (`period`, `lookback`, operator names, sort direction, value types) are plain
//! strings so values this app doesn't know round-trip unchanged.

use std::collections::BTreeMap;
use std::str::FromStr;

use rust_decimal::Decimal;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

/// A reference to a screener field: base `name` plus at most one of `period` / `lookback`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldRef {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lookback: Option<String>,
    /// Present only in responses; stripped before a request is sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_type: Option<String>,
}

impl FieldRef {
    /// The same reference without the response-only `value_type`.
    pub fn for_request(&self) -> Self {
        Self {
            value_type: None,
            ..self.clone()
        }
    }
}

/// `op`: operator name plus optional behaviour args (`CASE_INSENSITIVE`, …).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilterOpSpec {
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
}

/// Arithmetic modifier on a variable (`{ "name": "SUBTRACT", "args": [30, "DAY"] }`).
/// Passed through unchanged; the builder never edits it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Modifier {
    pub name: String,
    #[serde(default)]
    pub args: Vec<Value>,
}

/// A variable reference: a built-in (`today`, …) or another field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Variable {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lookback: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modifier: Option<Modifier>,
}

/// One `right` entry: a literal `value` (always a string here) or a `variable`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FilterValue {
    #[serde(
        default,
        deserialize_with = "literal_opt",
        skip_serializing_if = "Option::is_none"
    )]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variable: Option<Variable>,
}

/// One filter. `op` and `right` both absent = an "unenabled" filter (kept, not applied).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchFilter {
    pub left: FieldRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub op: Option<FilterOpSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right: Option<Vec<FilterValue>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SortSpec {
    pub field: FieldRef,
    /// `ASC` | `DESC`; the API defaults to `DESC`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<String>,
}

/// `run_screener` argument and `POST /v1/screener` body (spec `ScreenerSearchRequest`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ScreenerSearchRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filters: Option<Vec<SearchFilter>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sorts: Option<Vec<SortSpec>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub columns: Option<Vec<FieldRef>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_size: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort_case_sensitive: Option<bool>,
}

/// One result cell. `value` is text (a JSON number becomes decimal text, see
/// [`number_text`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenerColumn {
    /// Display name, e.g. `Market Cap` or `Change (Lookback) % (1w)`.
    pub name: String,
    pub field: FieldRef,
    /// Format hint (`CURR_USD`, `PERCENT`, …); absent when not applicable.
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(default, deserialize_with = "cell_opt")]
    pub value: Option<String>,
}

/// A row: one instrument; the API always prepends an `instrument_id` column.
pub type ScreenerRow = Vec<ScreenerColumn>;

/// `run_screener` result: one page of rows plus paging metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenerPage {
    pub rows: Vec<ScreenerRow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_page_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_items: Option<i64>,
}

/// A saved screener (spec `ScreenerEntry`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScreenerEntry {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub filters: Vec<SearchFilter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub columns: Option<Vec<FieldRef>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sorts: Option<Vec<SortSpec>>,
    #[serde(default)]
    pub shared: bool,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

/// `save_screener` argument / `POST /v1/saved-screeners` body.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CreateScreenerRequest {
    pub name: String,
    #[serde(default)]
    pub filters: Vec<SearchFilter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub columns: Option<Vec<FieldRef>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sorts: Option<Vec<SortSpec>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<bool>,
}

/// `update_saved_screener` argument / `PATCH /v1/saved-screeners/{id}` body. Absent =
/// unchanged; `[]` clears (spec `PatchScreenerRequest`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PatchScreenerRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filters: Option<Vec<SearchFilter>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub columns: Option<Vec<FieldRef>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sorts: Option<Vec<SortSpec>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<bool>,
}

// ---- Catalog -----------------------------------------------------------------------------

/// `period` / `lookback` combination; both absent = current or most recent value.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Combination {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lookback: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldKind {
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub format: String,
    pub value_type: String,
    #[serde(default)]
    pub combinations: Vec<Combination>,
    #[serde(default)]
    pub default_combination: Combination,
}

/// Struct-of-arrays: index `i` is one field.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogFields {
    #[serde(default)]
    pub kind: Vec<usize>,
    #[serde(default)]
    pub name: Vec<String>,
    #[serde(default)]
    pub display_name: Vec<String>,
    #[serde(default)]
    pub description: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogEnums {
    #[serde(default)]
    pub builtin_variable: Vec<String>,
    #[serde(default)]
    pub category: Vec<String>,
    #[serde(default)]
    pub date_unit: Vec<String>,
    #[serde(default)]
    pub format: Vec<String>,
    #[serde(default)]
    pub lookback: Vec<String>,
    #[serde(default)]
    pub modifier_op: Vec<String>,
    #[serde(default)]
    pub operator: Vec<String>,
    #[serde(default)]
    pub operator_arg: Vec<String>,
    #[serde(default)]
    pub period: Vec<String>,
    #[serde(default)]
    pub value_type: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VariableDef {
    pub name: String,
    #[serde(default)]
    pub resolves_to: String,
    #[serde(default)]
    pub description: String,
}

/// `GET /v1/screener/catalog` (spec `Catalog`). `rules` and `modifiers` are passed
/// through for display; the builder doesn't interpret them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Catalog {
    #[serde(default)]
    pub default_response_fields: Vec<String>,
    #[serde(default)]
    pub enums: CatalogEnums,
    pub fields: CatalogFields,
    pub kinds: Vec<FieldKind>,
    #[serde(default)]
    pub modifiers: Vec<Value>,
    #[serde(default)]
    pub operators_by_value_type: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub rules: Value,
    #[serde(default)]
    pub suffixes: BTreeMap<String, String>,
    #[serde(default)]
    pub variables: Vec<VariableDef>,
}

/// One catalog field, resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogField<'a> {
    pub name: &'a str,
    pub display_name: &'a str,
    pub kind: &'a FieldKind,
}

impl Catalog {
    /// Makes the struct-of-arrays consistent: every array cut to the shortest length and
    /// fields whose `kind` index is out of range dropped. Returns how many were dropped.
    pub fn normalise(&mut self) -> usize {
        let f = &mut self.fields;
        let n = f
            .kind
            .len()
            .min(f.name.len())
            .min(f.display_name.len())
            .min(f.description.len());
        let before = f.kind.len().max(f.name.len());
        let kinds = self.kinds.len();
        let keep: Vec<bool> = (0..n).map(|i| f.kind[i] < kinds).collect();
        let pick = |v: &mut Vec<String>| {
            let mut i = 0;
            v.truncate(n);
            v.retain(|_| {
                let k = keep[i];
                i += 1;
                k
            });
        };
        pick(&mut f.name);
        pick(&mut f.display_name);
        pick(&mut f.description);
        f.kind.truncate(n);
        let mut i = 0;
        f.kind.retain(|_| {
            let k = keep[i];
            i += 1;
            k
        });
        before - f.kind.len()
    }

    /// The field named `name`, if the catalog has it (call after [`Catalog::normalise`]).
    pub fn field(&self, name: &str) -> Option<CatalogField<'_>> {
        let i = self.fields.name.iter().position(|n| n == name)?;
        let kind = self.kinds.get(*self.fields.kind.get(i)?)?;
        Some(CatalogField {
            name: &self.fields.name[i],
            display_name: self
                .fields
                .display_name
                .get(i)
                .map_or(self.fields.name[i].as_str(), String::as_str),
            kind,
        })
    }

    /// True for a built-in variable name (`today`, `start_of_year`, …).
    pub fn is_builtin_variable(&self, name: &str) -> bool {
        self.enums.builtin_variable.iter().any(|v| v == name)
            || self.variables.iter().any(|v| v.name == name)
    }
}

// ---- Number-or-string helpers ------------------------------------------------------------

/// Decimal text for a JSON number, with no float arithmetic of our own: integers that fit
/// `i64`/`u64` print exactly; other numbers print through their shortest round-trip text
/// and `Decimal` (which also expands exponents) and lose trailing zeros (`1000000000.0` →
/// `1000000000`). Beyond `Decimal`'s range the JSON text is kept.
///
/// **Precision limit:** this crate's `serde_json` is built without `arbitrary_precision`,
/// so a non-integer JSON number (or an integer beyond `u64`) has *already* been parsed
/// into an `f64` before this runs. The text is then the shortest text that round-trips
/// that `f64`: exact for values with up to ~15 significant digits (all ordinary prices,
/// ratios and market caps), but a number sent with more digits than an `f64` holds comes
/// back rounded to ~17 significant digits. ClearStreet values sent as JSON *strings* are
/// kept exactly.
pub fn number_text(n: &serde_json::Number) -> String {
    if n.is_i64() || n.is_u64() {
        return n.to_string();
    }
    let raw = n.to_string();
    Decimal::from_str(&raw)
        .or_else(|_| Decimal::from_scientific(&raw))
        .map(|d| d.normalize().to_string())
        .unwrap_or(raw)
}

/// A filter literal: string as is, number as exact text, bool as `true`/`false`.
fn literal_opt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Option::<Value>::deserialize(d)? {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(Value::Number(n)) => Ok(Some(number_text(&n))),
        Some(Value::Bool(b)) => Ok(Some(b.to_string())),
        Some(other) => Err(serde::de::Error::custom(format!(
            "filter value must be a string or number, got {other}"
        ))),
    }
}

/// A result cell: like a literal, but arrays/objects become their JSON text (never fail
/// a whole result page over one odd cell).
fn cell_opt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match Option::<Value>::deserialize(d)? {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s),
        Some(Value::Number(n)) => Some(number_text(&n)),
        Some(Value::Bool(b)) => Some(b.to_string()),
        Some(other) => Some(other.to_string()),
    })
}

/// Rewrites every number in `filters[].right[].value` of an `open_screener` action (or
/// a saved-screener-shaped object) to its exact decimal text, so the UI only ever sees
/// strings there. Anything else is left untouched; never fails.
pub fn stringify_filter_numbers(action: &mut Value) {
    let Some(filters) = action.get_mut("filters").and_then(Value::as_array_mut) else {
        return;
    };
    for filter in filters {
        let Some(right) = filter.get_mut("right").and_then(Value::as_array_mut) else {
            continue;
        };
        for entry in right {
            if let Some(slot) = entry.get_mut("value")
                && let Value::Number(n) = slot
            {
                *slot = Value::String(number_text(n));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::clearstreet::models::fixtures::data_of_all;

    #[test]
    fn parses_spec_examples() {
        let pages: Vec<Vec<ScreenerRow>> = data_of_all("screener");
        let rows = &pages[0];
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0][0].field.name, "instrument_id");
        assert_eq!(rows[0][1].value.as_deref(), Some("AAPL"));
        assert_eq!(rows[0][2].format.as_deref(), Some("CURR_USD"));
        assert_eq!(rows[0][5].field.lookback.as_deref(), Some("ONE_WEEK"));

        let catalogs: Vec<Catalog> = data_of_all("screener_catalog");
        let mut c = catalogs[0].clone();
        assert_eq!(c.normalise(), 0);
        let sym = c.field("symbol").expect("symbol");
        assert_eq!(sym.display_name, "Symbol");
        assert_eq!(sym.kind.value_type, "STRING");
        assert!(c.is_builtin_variable("today"));

        let lists: Vec<Vec<ScreenerEntry>> = data_of_all("saved_screeners");
        assert_eq!(lists[0].len(), 2);
        // `1000000000.0` in the spec example becomes exact text, never a float.
        assert_eq!(
            lists[0][0].filters[0].right.as_ref().expect("right")[0]
                .value
                .as_deref(),
            Some("1000000000")
        );
        let one: Vec<ScreenerEntry> = data_of_all("saved_screener");
        assert_eq!(one[0].columns.as_ref().map(Vec::len), Some(3));
    }

    #[test]
    fn number_text_is_exact() {
        let n = |v: Value| match v {
            Value::Number(n) => number_text(&n),
            _ => unreachable!(),
        };
        assert_eq!(n(json!(1000000000.0)), "1000000000");
        assert_eq!(n(json!(42)), "42");
        assert_eq!(n(json!(-7)), "-7");
        assert_eq!(n(json!(0.1)), "0.1");
        assert_eq!(n(json!(2.35)), "2.35");
        assert_eq!(n(json!(1e21)), "1000000000000000000000");
        assert_eq!(n(json!(1.5e-7)), "0.00000015");
    }

    #[test]
    fn literals_are_read_as_strings_and_sent_as_strings() {
        let f: SearchFilter = serde_json::from_value(json!({
            "left": { "name": "market_cap" },
            "op": { "name": "BETWEEN" },
            "right": [{ "value": 1.5e9 }, { "value": "2000000000" }]
        }))
        .expect("parses");
        let right = f.right.clone().expect("right");
        assert_eq!(right[0].value.as_deref(), Some("1500000000"));
        assert_eq!(right[1].value.as_deref(), Some("2000000000"));
        let back = serde_json::to_value(&f).expect("serialises");
        assert_eq!(
            back,
            json!({
                "left": { "name": "market_cap" },
                "op": { "name": "BETWEEN" },
                "right": [{ "value": "1500000000" }, { "value": "2000000000" }]
            })
        );
    }

    #[test]
    fn unenabled_filters_and_variables_round_trip() {
        let raw = json!({ "left": { "name": "sector", "period": "QUARTER" } });
        let f: SearchFilter = serde_json::from_value(raw.clone()).expect("parses");
        assert_eq!(serde_json::to_value(&f).expect("ser"), raw);

        let raw = json!({
            "left": { "name": "next_earnings_date" },
            "op": { "name": "GREATER_OR_EQUAL" },
            "right": [{ "variable": { "name": "today", "modifier": { "name": "SUBTRACT", "args": [30, "DAY"] } } }]
        });
        let f: SearchFilter = serde_json::from_value(raw.clone()).expect("parses");
        assert_eq!(serde_json::to_value(&f).expect("ser"), raw);
    }

    #[test]
    fn odd_cells_never_fail_a_page() {
        let c: ScreenerColumn = serde_json::from_value(json!({
            "name": "X", "field": { "name": "x" }, "value": [1, 2]
        }))
        .expect("parses");
        assert_eq!(c.value.as_deref(), Some("[1,2]"));
        let c: ScreenerColumn =
            serde_json::from_value(json!({ "name": "X", "field": { "name": "x" }, "value": null }))
                .expect("parses");
        assert_eq!(c.value, None);
        let c: ScreenerColumn =
            serde_json::from_value(json!({ "name": "X", "field": { "name": "x" } }))
                .expect("parses");
        assert_eq!(c.value, None);
    }

    #[test]
    fn filter_value_rejects_objects() {
        let r: Result<FilterValue, _> = serde_json::from_value(json!({ "value": { "a": 1 } }));
        assert!(r.is_err());
    }

    #[test]
    fn normalise_drops_inconsistent_fields() {
        let mut c: Catalog = serde_json::from_value(json!({
            "fields": {
                "kind": [0, 5, 0],
                "name": ["a", "b", "c", "d"],
                "display_name": ["A", "B", "C"],
                "description": ["", "", ""]
            },
            "kinds": [{ "value_type": "DECIMAL" }]
        }))
        .expect("parses");
        assert_eq!(c.normalise(), 2);
        assert_eq!(c.fields.name, vec!["a", "c"]);
        assert_eq!(c.fields.display_name, vec!["A", "C"]);
        assert!(c.field("b").is_none());
        assert_eq!(c.field("c").map(|f| f.display_name), Some("C"));
    }

    #[test]
    fn stringify_filter_numbers_rewrites_only_values() {
        let mut action = json!({
            "filters": [
                { "left": { "name": "market_cap" }, "op": { "name": "GREATER_OR_EQUAL" },
                  "right": [{ "value": 10000000000.0 }] },
                { "left": { "name": "sector" }, "op": { "name": "EQUAL" },
                  "right": [{ "value": "Technology" }] },
                { "left": { "name": "x" }, "right": [{ "variable": { "name": "today",
                  "modifier": { "name": "ADD", "args": [3] } } }] }
            ],
            "page_size": 25
        });
        stringify_filter_numbers(&mut action);
        assert_eq!(
            action["filters"][0]["right"][0]["value"],
            json!("10000000000")
        );
        assert_eq!(
            action["filters"][1]["right"][0]["value"],
            json!("Technology")
        );
        assert_eq!(
            action["filters"][2]["right"][0]["variable"]["modifier"]["args"][0],
            json!(3)
        );
        assert_eq!(action["page_size"], json!(25));

        let mut odd = json!({ "filters": "nope" });
        stringify_filter_numbers(&mut odd);
        assert_eq!(odd, json!({ "filters": "nope" }));
    }
}
