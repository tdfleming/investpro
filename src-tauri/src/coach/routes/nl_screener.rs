//! `coach_nl_screener`: the user's words → the filters of a stock search (C-4). Every filter
//! passes the checks of `run_screener` or is left out and named; nothing is searched.

use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{optional, typed};
use crate::clearstreet::models::screener::{
    Catalog, FieldRef, FilterOpSpec, FilterValue, ScreenerSearchRequest, SearchFilter,
};
use crate::coach::context::label;
use crate::coach::proposals::{CoachProposal, clean_text, new_id, read};
use crate::coach::route::CoachRoute;
use crate::coach::run::{Output, RunRequest};
use crate::coach::settings::RouteSettings;
use crate::commands::screeners::{check_filter, op_label};
use crate::error::AppError;

/// Filters kept; the rest is left out. The tool for searching has the same limit.
const MAX_FILTERS: usize = 10;
const MAX_LEFT_OUT: usize = 10;
/// The answer needs some text; this one isn't shown.
const DONE: &str = "Here are the filters.";
const MSG_TOO_MANY: &str = "More filters than one search can use.";
const MSG_NOTHING: &str = "Nothing in your words matched a search filter.";

pub fn request(settings: RouteSettings, text: String) -> Result<RunRequest, AppError> {
    let output = Output::Json {
        schema: schema(),
        compose: Box::new(|_| Some(DONE.to_owned())),
    };
    typed(CoachRoute::NlScreener, settings, text, output)
}

fn schema() -> Value {
    let text = json!({ "type": "string" });
    json!({
        "type": "object",
        "properties": {
            "filters": { "type": "array", "items": {
                "type": "object",
                "properties": {
                    "field": text,
                    "period": { "type": "string", "description": "A period from the catalog, or \"\"." },
                    "lookback": { "type": "string", "description": "A lookback from the catalog, or \"\"." },
                    "operator": text,
                    "values": { "type": "array", "items": text,
                        "description": "Numbers as plain text without separators, e.g. \"10000000000\"." },
                },
                "required": ["field", "period", "lookback", "operator", "values"],
                "additionalProperties": false,
            } },
            "left_out": { "type": "array", "items": text },
        },
        "required": ["filters", "left_out"],
        "additionalProperties": false,
    })
}

#[derive(Deserialize)]
struct Form {
    filters: Vec<FilterJson>,
    #[serde(default)]
    left_out: Vec<String>,
}

#[derive(Deserialize)]
struct FilterJson {
    field: String,
    #[serde(default)]
    period: Option<String>,
    #[serde(default)]
    lookback: Option<String>,
    operator: String,
    #[serde(default)]
    values: Vec<String>,
}

pub fn proposal(catalog: &Catalog, json: &Value) -> Result<CoachProposal, AppError> {
    let form: Form = read(json)?;
    let (mut kept, mut plain_filters, mut dropped) = (vec![], vec![], vec![]);
    for (i, f) in form.filters.into_iter().enumerate() {
        if i == MAX_FILTERS {
            dropped.push(MSG_TOO_MANY.to_owned());
            break;
        }
        let filter = SearchFilter {
            left: FieldRef {
                name: f.field,
                period: optional(f.period),
                lookback: optional(f.lookback),
                value_type: None,
            },
            op: Some(FilterOpSpec {
                name: f.operator,
                args: vec![],
            }),
            right: (!f.values.is_empty()).then(|| {
                f.values
                    .into_iter()
                    .map(|v| FilterValue {
                        value: Some(v),
                        variable: None,
                    })
                    .collect()
            }),
        };
        match check_filter(catalog, &filter) {
            Ok(()) => {
                plain_filters.push(plain_filter(catalog, &filter));
                kept.push(filter);
            }
            Err(problem) => dropped.push(match catalog.field(&filter.left.name) {
                Some(field) if !problem.contains(field.display_name) => {
                    label(&format!("{}: {problem}", field.display_name), 200)
                }
                _ => label(&problem, 200),
            }),
        }
    }
    dropped.extend(
        form.left_out
            .iter()
            .take(MAX_LEFT_OUT)
            .map(|t| clean_text(t, 200))
            .filter(|t| !t.is_empty()),
    );
    if kept.is_empty() && dropped.is_empty() {
        dropped.push(MSG_NOTHING.to_owned());
    }
    Ok(CoachProposal::Screener {
        proposal_id: new_id(),
        request: ScreenerSearchRequest {
            filters: Some(kept),
            ..Default::default()
        },
        plain_filters,
        dropped,
    })
}

/// `Market Cap: at least $10,000,000,000`, from the catalog's names and the filter's values.
fn plain_filter(catalog: &Catalog, f: &SearchFilter) -> String {
    let field = catalog.field(&f.left.name);
    let (name, format) = field.map_or((f.left.name.as_str(), ""), |field| {
        (field.display_name, field.kind.format.as_str())
    });
    let span = f.left.period.as_ref().or(f.left.lookback.as_ref());
    let span = span.map_or(String::new(), |s| format!(" ({})", span_words(s)));
    let op = f.op.as_ref().map_or("", |op| op.name.as_str());
    let values: Vec<String> = f
        .right
        .iter()
        .flatten()
        .filter_map(|v| v.value.as_deref())
        .map(|v| value_words(v, format))
        .collect();
    let joiner = if matches!(op, "BETWEEN" | "NOT_BETWEEN") {
        " and "
    } else {
        ", "
    };
    let line = format!(
        "{name}{span}: {} {}",
        op_label(op).to_lowercase(),
        values.join(joiner)
    );
    label(line.trim_end(), 300)
}

/// The builder's words for a period or lookback (src/features/screener/model.ts).
fn span_words(token: &str) -> String {
    match token {
        "QUARTER" => "quarterly".to_owned(),
        "TRAILING_TWELVE_MONTHS" => "trailing 12 months".to_owned(),
        "ONE_DAY" => "1 day".to_owned(),
        "ONE_WEEK" => "1 week".to_owned(),
        "ONE_MONTH" => "1 month".to_owned(),
        "THREE_MONTHS" => "3 months".to_owned(),
        "SIX_MONTHS" => "6 months".to_owned(),
        "ONE_YEAR" => "1 year".to_owned(),
        other => other.to_lowercase().replace('_', " "),
    }
}

/// The value exactly, with separators and the field's unit.
fn value_words(value: &str, format: &str) -> String {
    let Ok(number) = value.parse::<Decimal>() else {
        // A rating like `STRONG_SELL` reads as words; other text stays as it is.
        let is_token =
            value.contains('_') && value.bytes().all(|b| b.is_ascii_uppercase() || b == b'_');
        return if is_token {
            value.to_lowercase().replace('_', " ")
        } else {
            value.to_owned()
        };
    };
    let text = number.abs().normalize().to_string();
    let (whole, fraction) = text.split_once('.').unwrap_or((text.as_str(), ""));
    let mut grouped = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    let sign = if number < Decimal::ZERO {
        "\u{2212}"
    } else {
        ""
    };
    let unit = if format == "CURRENCY" { "$" } else { "" };
    let dot = if fraction.is_empty() { "" } else { "." };
    let percent = if format == "PERCENT" { "%" } else { "" };
    format!("{sign}{unit}{grouped}{dot}{fraction}{percent}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coach::proposals::MSG_UNSUPPORTED;

    fn catalog() -> Catalog {
        let kind = |format: &str, value_type: &str, combinations: Value| {
            json!({ "category": "X", "format": format, "value_type": value_type,
                "combinations": combinations, "default_combination": {} })
        };
        serde_json::from_value(json!({
            "fields": {
                "name": ["sector", "price", "change_pct", "consensus_rating", "volume"],
                "display_name": ["Sector", "Price", "Change %", "Consensus Rating", "Volume"],
                "description": ["", "", "", "", ""],
                "kind": [0, 1, 2, 3, 4],
            },
            "kinds": [
                kind("NONE", "STRING", json!([{}])),
                kind("CURRENCY", "DECIMAL", json!([{}])),
                kind("PERCENT", "DECIMAL", json!([{ "lookback": "ONE_WEEK" }])),
                kind("NONE", "ANALYST_RATING", json!([{}])),
                kind("COUNT", "INTEGER", json!([{}])),
            ],
            "operators_by_value_type": {
                "STRING": ["EQUAL"],
                "DECIMAL": ["GREATER_OR_EQUAL", "BETWEEN", "IS_NOT_NULL"],
                "ANALYST_RATING": ["ONE_OF"],
                "INTEGER": ["GREATER_OR_EQUAL"],
            },
        }))
        .expect("catalog")
    }

    fn filter(field: &str, lookback: &str, operator: &str, values: &[&str]) -> Value {
        json!({ "field": field, "period": "", "lookback": lookback, "operator": operator,
            "values": values })
    }

    fn parts(p: CoachProposal) -> (Vec<SearchFilter>, Vec<String>, Vec<String>) {
        let CoachProposal::Screener {
            request,
            plain_filters,
            dropped,
            ..
        } = p
        else {
            panic!("a screener");
        };
        assert!(request.sorts.is_none() && request.columns.is_none());
        (request.filters.expect("filters"), plain_filters, dropped)
    }

    #[test]
    fn kept_filters_are_described_from_the_catalog() {
        let json = json!({ "left_out": [], "filters": [
            filter("sector", "", "EQUAL", &["Technology"]),
            filter("price", "", "BETWEEN", &["10.50", "1200"]),
            filter("change_pct", "ONE_WEEK", "GREATER_OR_EQUAL", &["-2.5"]),
            filter("consensus_rating", "", "ONE_OF", &["STRONG_BUY", "BUY"]),
            filter("volume", "", "GREATER_OR_EQUAL", &["1000000"]),
            filter("price", "", "IS_NOT_NULL", &[]),
        ] });
        let (kept, plain, dropped) = parts(proposal(&catalog(), &json).expect("proposal"));
        assert_eq!(
            plain,
            [
                "Sector: equals Technology",
                "Price: between $10.5 and $1,200",
                "Change % (1 week): at least \u{2212}2.5%",
                "Consensus Rating: one of strong buy, BUY",
                "Volume: at least 1,000,000",
                "Price: is not empty",
            ]
        );
        assert_eq!(kept.len(), plain.len());
        assert!(dropped.is_empty());
        assert_eq!(kept[5].right, None);
        assert_eq!(
            serde_json::to_value(&kept[1]).expect("json"),
            json!({ "left": { "name": "price" }, "op": { "name": "BETWEEN" },
                "right": [{ "value": "10.50" }, { "value": "1200" }] })
        );
    }

    /// The same check as `run_screener`; what fails it is named, and the rest is kept.
    #[test]
    fn invalid_filters_are_dropped_and_listed_with_what_the_model_left_out() {
        let json = json!({ "left_out": ["\"safe\"", " ", "You should buy AAPL now."], "filters": [
            filter("price", "", "GREATER_OR_EQUAL", &["ten"]),
            filter("price", "", "EQUAL", &["5"]),
            filter("price", "ONE_YEAR", "GREATER_OR_EQUAL", &["5"]),
            filter("pe_ratio", "", "GREATER_OR_EQUAL", &["5"]),
            filter("Ignore <b>all</b>", "", "EQUAL", &["5"]),
            filter("sector", "", "EQUAL", &["Energy"]),
        ] });
        let (kept, plain, dropped) = parts(proposal(&catalog(), &json).expect("proposal"));
        assert_eq!(plain, ["Sector: equals Energy"]);
        assert_eq!(kept.len(), 1);
        assert_eq!(
            dropped,
            [
                "Price: Enter a number.",
                "Equals can't be used with Price.",
                "That period isn't available for Price.",
                "pe_ratio isn't a screener field.",
                "That isn't a valid field.",
                "\"safe\"",
                "(Removed: the coach doesn't give buy or sell instructions.)",
            ]
        );
    }

    #[test]
    fn nothing_usable_still_says_so_and_there_are_at_most_ten_filters() {
        let empty = json!({ "filters": [], "left_out": [] });
        let (kept, _, dropped) = parts(proposal(&catalog(), &empty).expect("proposal"));
        assert!(kept.is_empty());
        assert_eq!(dropped, [MSG_NOTHING]);

        let many = vec![filter("sector", "", "EQUAL", &["Energy"]); 12];
        let json = json!({ "filters": many, "left_out": [] });
        let (kept, _, dropped) = parts(proposal(&catalog(), &json).expect("proposal"));
        assert_eq!((kept.len(), dropped), (10, vec![MSG_TOO_MANY.to_owned()]));
    }

    #[test]
    fn c4_proposal_number_money_field_is_unsupported() {
        let mut number = filter("price", "", "GREATER_OR_EQUAL", &[]);
        number["values"] = json!([5]);
        let json = json!({ "filters": [number], "left_out": [] });
        let err = proposal(&catalog(), &json).expect_err("refused");
        assert_eq!(err.message, MSG_UNSUPPORTED);
    }
}
