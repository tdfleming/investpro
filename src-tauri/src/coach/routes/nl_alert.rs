//! `coach_nl_alert`: the user's words → one alert rule (C-4). The rule passes the checks of
//! `save_alert`, its number is one the user typed, and nothing is saved.

use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{invalid, typed};
use crate::alerts::{AlertRuleInput, validate_input};
use crate::clearstreet::models::Instrument;
use crate::coach::context::is_uuid;
use crate::coach::proposals::{CoachProposal, instrument_name, new_id, read, unsupported};
use crate::coach::route::CoachRoute;
use crate::coach::run::{Output, RunRequest};
use crate::coach::settings::RouteSettings;
use crate::error::AppError;
use crate::orders::draft::parse_decimal;

pub const MSG_NO_INSTRUMENT: &str =
    "The coach couldn't tell which company or fund you mean. Try its ticker.";
pub const MSG_NO_NUMBER: &str =
    "Include the price or percent the alert should use, like $180 or 5%.";
/// A profit-or-loss amount whose sign the words and the coach don't agree on.
pub const MSG_PNL_SIGN: &str = "Say whether you mean a gain or a loss: write a loss with a minus sign, like -$500, and a gain like +$500.";

pub fn request(settings: RouteSettings, text: String) -> Result<RunRequest, AppError> {
    let output = Output::Json {
        schema: schema(),
        compose: Box::new(|form| {
            let text = form["explanation"].as_str()?.trim();
            (!text.is_empty()).then(|| text.to_owned())
        }),
    };
    typed(CoachRoute::NlAlert, settings, text, output)
}

fn schema() -> Value {
    let one_of = |values: &[&str]| json!({ "type": "string", "enum": values });
    json!({
        "type": "object",
        "properties": {
            "instrument_id": { "type": "string",
                "description": "From search_instruments, or \"\" when it isn't clear." },
            "kind": one_of(&["price_above", "price_below", "pct_move", "position_pnl_above",
                "position_pnl_below"]),
            "value": { "type": "string",
                "description": "The user's number as plain text, e.g. \"180\" or \"5\"." },
            "repeat": one_of(&["once", "every_time"]),
            "explanation": { "type": "string" },
        },
        "required": ["instrument_id", "kind", "value", "repeat", "explanation"],
        "additionalProperties": false,
    })
}

/// Any other field, such as an `id` or `enabled`, is ignored.
#[derive(Debug, Deserialize)]
pub struct Form {
    instrument_id: String,
    kind: String,
    value: String,
    repeat: String,
}

impl Form {
    /// The id to look up; an error when the model didn't find one company or fund.
    pub fn instrument_id(&self) -> Result<String, AppError> {
        let id = self.instrument_id.trim().to_ascii_lowercase();
        if id.is_empty() {
            Err(invalid("text", MSG_NO_INSTRUMENT))
        } else if is_uuid(&id) {
            Ok(id)
        } else {
            Err(unsupported())
        }
    }
}

pub fn form(json: &Value) -> Result<Form, AppError> {
    read(json)
}

/// `text` is what the user typed; `explanation` has been through the answer checks.
pub fn proposal(
    form: Form,
    instrument: &Instrument,
    text: &str,
    explanation: String,
) -> Result<CoachProposal, AppError> {
    let value = parse_decimal(&form.value).ok_or_else(unsupported)?;
    // A loss is typed without its minus sign.
    let is_result = form.kind.starts_with("position_pnl");
    let typed = typed_numbers(text);
    if !typed.contains(&value) && !(is_result && typed.contains(&value.abs())) {
        return Err(invalid("text", MSG_NO_NUMBER));
    }
    // A loss is negative. Never guess which one the user meant.
    if is_result && !value.is_zero() && means_loss(text) != Some(value < Decimal::ZERO) {
        return Err(invalid("text", MSG_PNL_SIGN));
    }
    let rule = AlertRuleInput {
        id: None,
        instrument_id: Some(instrument.id.clone()),
        symbol: Some(instrument.symbol.clone()),
        kind: form.kind,
        value: form.value,
        repeat: form.repeat,
        enabled: None,
    };
    let checked = validate_input(&rule).map_err(|e| {
        // The fields of the alert form; here there is only the text.
        match e.details.as_ref().and_then(|d| d.get("value")) {
            Some(problem) => invalid("text", problem),
            None => unsupported(),
        }
    })?;
    Ok(CoachProposal::Alert {
        proposal_id: new_id(),
        rule: AlertRuleInput {
            value: checked.value,
            ..rule
        },
        name: instrument_name(instrument),
        explanation,
    })
}

/// Whether the user means a loss: a sign typed before a number says so ("-$500", "+500"),
/// else words like "lose" or "down". `None` when the signs typed disagree.
fn means_loss(text: &str) -> Option<bool> {
    const LOSS: [&str; 9] = [
        "lose", "loses", "losing", "lost", "loss", "losses", "down", "negative", "minus",
    ];
    let chars: Vec<char> = text.chars().collect();
    let (mut minus, mut plus) = (false, false);
    for (i, c) in chars.iter().enumerate() {
        let mut next = chars[i + 1..].iter().skip_while(|c| **c == '$');
        if next.next().is_some_and(char::is_ascii_digit) {
            minus |= matches!(c, '-' | '\u{2212}');
            plus |= *c == '+';
        }
    }
    match (minus, plus) {
        (true, true) => None,
        (true, false) => Some(true),
        (false, true) => Some(false),
        (false, false) => {
            let lower = text.to_lowercase();
            let mut words = lower.split(|c: char| !c.is_alphabetic());
            Some(words.any(|w| LOSS.contains(&w)))
        }
    }
}

/// Every number in `text`: "$180", "1,200.50" and "5%". A number that is part of a word
/// ("3M", "S&P500") or stands for more than it says ("200k") isn't one.
fn typed_numbers(text: &str) -> Vec<Decimal> {
    const UNITS: [&str; 5] = ["pct", "percent", "usd", "dollars", "dollar"];
    let chars: Vec<char> = text.chars().collect();
    let part = |i: usize| {
        chars
            .get(i)
            .is_some_and(|c| c.is_ascii_digit() || ".,".contains(*c))
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !part(i) {
            i += 1;
            continue;
        }
        let start = i;
        while part(i) {
            i += 1;
        }
        let word: String = chars[i..]
            .iter()
            .take_while(|c| c.is_alphabetic())
            .flat_map(|c| c.to_lowercase())
            .collect();
        let in_word = start > 0 && chars[start - 1].is_alphanumeric();
        if in_word || !(word.is_empty() || UNITS.contains(&word.as_str())) {
            continue;
        }
        let run: String = chars[start..i].iter().collect();
        out.extend(number(
            run.trim_start_matches(',').trim_end_matches(['.', ',']),
        ));
    }
    out
}

/// "1,200.50" → 1200.50. Commas only where thousands are split.
fn number(run: &str) -> Option<Decimal> {
    let (whole, fraction) = run.split_once('.').unwrap_or((run, ""));
    let mut groups = whole.split(',');
    let first = groups.next().unwrap_or_default();
    let grouped = whole.contains(',');
    if fraction.contains([',', '.'])
        || (grouped && !(1..=3).contains(&first.len()))
        || groups.any(|g| g.len() != 3)
    {
        return None;
    }
    let plain = format!("{}.{fraction}", whole.replace(',', ""));
    parse_decimal(plain.trim_end_matches('.'))
}

#[cfg(test)]
mod tests {
    use rust_decimal_macros::dec;

    use super::*;
    use crate::coach::proposals::MSG_UNSUPPORTED;
    use crate::testing::fake_api::instrument;
    use crate::testing::fake_reads::APPLE;

    fn rule_for(json: Value, text: &str) -> Result<AlertRuleInput, AppError> {
        let apple: Instrument =
            serde_json::from_value(instrument("AAPL", APPLE)).expect("instrument");
        match proposal(form(&json)?, &apple, text, "Why.".into())? {
            CoachProposal::Alert { rule, .. } => Ok(rule),
            other => panic!("{other:?}"),
        }
    }

    fn alert(kind: &str, value: &str) -> Value {
        json!({ "instrument_id": APPLE, "kind": kind, "value": value, "repeat": "once",
            "explanation": "x" })
    }

    #[test]
    fn numbers_are_read_the_way_people_type_them() {
        for (text, want) in [
            ("below $180.", vec![dec!(180)]),
            (
                "1,200.50 or 5%, 0.5",
                vec![dec!(1200.50), dec!(5), dec!(0.5)],
            ),
            (
                "5 percent, 5pct, 20 dollars",
                vec![dec!(5), dec!(5), dec!(20)],
            ),
            ("S&P500 3M Q3 200k 1m", vec![]),
            ("1,20 12,00,000 1.2.3 12,000,", vec![dec!(12000)]),
            ("half of .5", vec![dec!(0.5)]),
            ("", vec![]),
        ] {
            assert_eq!(typed_numbers(text), want, "{text}");
        }
    }

    #[test]
    fn the_number_must_be_one_the_user_typed() {
        for (kind, value, text) in [
            ("price_below", "180", "Tell me if Apple drops below $180.00"),
            ("price_above", "1200.5", "AAPL over 1,200.50"),
            ("pct_move", "5", "if it moves 5%"),
            ("position_pnl_below", "-100", "when I lose $100 on Apple"),
        ] {
            let rule = rule_for(alert(kind, value), text).expect("rule");
            assert_eq!((rule.kind.as_str(), rule.value.as_str()), (kind, value));
        }
        for (kind, value, text) in [
            ("price_below", "175", "Tell me if Apple drops below $180"),
            ("price_below", "180", "Tell me if Apple drops a lot"),
            ("price_below", "200", "below 200k"),
            ("price_below", "-180", "below 180"),
        ] {
            let err = rule_for(alert(kind, value), text).expect_err("refused");
            assert_eq!(
                err.details.expect("details")["text"],
                MSG_NO_NUMBER,
                "{text}"
            );
        }
    }

    /// L5: a gain or a loss is never guessed; the sign must match the user's words.
    #[test]
    fn l5_a_pnl_alert_with_the_wrong_sign_is_refused() {
        for (kind, value, text) in [
            ("position_pnl_below", "-500", "when I lose $500 on Apple"),
            ("position_pnl_below", "-500", "if Apple is down 500"),
            ("position_pnl_below", "-500", "Apple P&L below -$500"),
            ("position_pnl_above", "500", "when I make $500 on Apple"),
            ("position_pnl_above", "500", "Apple P&L above +500"),
            (
                "position_pnl_above",
                "500",
                "when my Apple gain is over $500",
            ),
        ] {
            let rule = rule_for(alert(kind, value), text).expect(text);
            assert_eq!(rule.value, value, "{text}");
        }
        for (kind, value, text) in [
            ("position_pnl_below", "500", "when I lose $500 on Apple"),
            ("position_pnl_below", "500", "Apple P&L below -$500"),
            ("position_pnl_above", "-500", "when I make $500 on Apple"),
            ("position_pnl_above", "-500", "Apple P&L above +500"),
            ("position_pnl_below", "-500", "Apple from +500 to -500"),
        ] {
            let err = rule_for(alert(kind, value), text).expect_err(text);
            assert_eq!(
                err.details.expect("details")["text"],
                MSG_PNL_SIGN,
                "{text}"
            );
        }
        assert_eq!(
            MSG_PNL_SIGN,
            "Say whether you mean a gain or a loss: write a loss with a minus sign, like -$500, \
             and a gain like +$500."
        );
        // A price alert has no sign to check.
        rule_for(alert("price_below", "180"), "when I lose money below 180").expect("price");
    }

    #[test]
    fn c4_alert_proposal_uses_save_alert_validation() {
        // Each is refused by `validate_input`, in its own words where the number is wrong.
        let cases = [
            (alert("price_below", "0"), "below 0"),
            (alert("price_below", "1.12345"), "below 1.12345"),
            (alert("pct_move", "1.234"), "moves 1.234%"),
        ];
        for (json, text) in cases {
            let value = json["value"].as_str().expect("value").to_owned();
            let mut input: AlertRuleInput = serde_json::from_value(json!({
                "instrumentId": APPLE, "symbol": "AAPL", "kind": json["kind"],
                "value": value, "repeat": "once"
            }))
            .expect("input");
            let saved = validate_input(&input).expect_err("save_alert refuses it");
            input.value = "1".into();
            validate_input(&input).expect("only the value is wrong");
            let err = rule_for(json, text).expect_err("refused");
            assert_eq!(
                err.details.expect("details")["text"],
                saved.details.expect("details")["value"]
            );
        }
        for (key, bad) in [("kind", "volume_above"), ("repeat", "always")] {
            let mut json = alert("price_below", "180");
            json[key] = json!(bad);
            let err = rule_for(json, "below 180").expect_err("refused");
            assert_eq!(err.message, MSG_UNSUPPORTED, "{key}");
        }
    }

    #[test]
    fn c4_proposal_unknown_fields_dropped() {
        let mut json = alert("price_below", "180");
        json["id"] = json!("someone-elses-rule");
        json["enabled"] = json!(false);
        json["symbol"] = json!("MSFT");
        let rule = rule_for(json, "below 180").expect("rule");
        assert_eq!((rule.id, rule.enabled), (None, None));
        assert_eq!(rule.symbol.as_deref(), Some("AAPL"));
    }

    #[test]
    fn c4_proposal_number_money_field_is_unsupported() {
        let mut json = alert("price_below", "180");
        json["value"] = json!(180);
        let err = rule_for(json, "below 180").expect_err("refused");
        assert_eq!(err.message, MSG_UNSUPPORTED);
    }

    #[test]
    fn no_clear_company_asks_for_the_ticker() {
        let mut json = alert("price_below", "180");
        json["instrument_id"] = json!(" ");
        let err = form(&json)
            .expect("form")
            .instrument_id()
            .expect_err("none");
        assert_eq!(err.details.expect("details")["text"], MSG_NO_INSTRUMENT);
        json["instrument_id"] = json!("../../orders");
        let err = form(&json).expect("form").instrument_id().expect_err("bad");
        assert_eq!(err.message, MSG_UNSUPPORTED);
    }
}
