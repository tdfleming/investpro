//! `coach_company_summary`: the "In plain English" card (UI_SPEC §10.5). The model fills in
//! a fixed JSON form (C-4), and [`compose`] makes the restricted markdown from it, so the
//! sections and their titles are always the app's own.

use chrono::{Duration, NaiveDate};
use serde_json::{Value, json};

use super::invalid;
use crate::coach::context::{CoachScreenContext, RouteData, Screen, is_uuid};
use crate::coach::route::CoachRoute;
use crate::coach::run::{CachePolicy, Output, RunRequest};
use crate::coach::settings::RouteSettings;
use crate::error::AppError;

/// Shown instead of a price comparison that isn't in words only (UI_SPEC §10.5).
pub const NO_COMPARISON: &str = "The coach didn't have a comparison in words this time.";

/// `today` is the New York date: the answer is kept for that day.
pub fn request(
    settings: RouteSettings,
    instrument_id: &str,
    refresh: bool,
    today: NaiveDate,
) -> Result<RunRequest, AppError> {
    if !is_uuid(instrument_id) {
        return Err(invalid("instrumentId", "That isn't a valid instrument id."));
    }
    let instrument_id = instrument_id.to_ascii_lowercase();
    Ok(RunRequest {
        route: CoachRoute::CompanySummary,
        model: settings.model,
        effort: settings.effort,
        question: None,
        history: vec![],
        data: RouteData::default(),
        output: Output::Json {
            schema: schema(),
            compose: Box::new(compose),
        },
        cache: Some(CachePolicy {
            input: json!({ "instrument_id": instrument_id }),
            as_of_date: Some(today),
            ttl: Duration::days(1),
            refresh,
        }),
        screen: Some(CoachScreenContext {
            screen: Screen::Instrument,
            instrument_id: Some(instrument_id),
            guided_plan_id: None,
            term_id: None,
            lesson_id: None,
        }),
    })
}

/// The three risks are named fields because a JSON schema for structured output can't ask
/// for a list of exactly three.
fn schema() -> Value {
    let text = json!({ "type": "string" });
    json!({
        "type": "object",
        "properties": {
            "what_it_does": text,
            "how_it_makes_money": text,
            "biggest_risks": {
                "type": "object",
                "properties": { "first": text, "second": text, "third": text },
                "required": ["first", "second", "third"],
                "additionalProperties": false,
            },
            "recent_results": text,
            "price_compared": text,
        },
        "required": ["what_it_does", "how_it_makes_money", "biggest_risks", "recent_results",
            "price_compared"],
        "additionalProperties": false,
    })
}

/// `None` when a part is missing, empty or not text. Anything else in the JSON is ignored.
fn compose(form: &Value) -> Option<String> {
    let risks = &form["biggest_risks"];
    let price = part(&form["price_compared"], "\n\n")?;
    let price = if is_words_only(&price) {
        price
    } else {
        NO_COMPARISON.to_owned()
    };
    Some(format!(
        "### What it does\n\n{}\n\n### How it makes money\n\n{}\n\n\
         ### Biggest risks\n\n- {}\n- {}\n- {}\n\n### Recent results\n\n{}\n\n\
         ### Price compared with similar companies\n\n{price}",
        part(&form["what_it_does"], "\n\n")?,
        part(&form["how_it_makes_money"], "\n\n")?,
        part(&risks["first"], " ")?,
        part(&risks["second"], " ")?,
        part(&risks["third"], " ")?,
        part(&form["recent_results"], "\n\n")?,
    ))
}

/// The text of one part without heading or list marks of its own, which would look like
/// another part. Its lines are joined with `join`.
pub(super) fn part(value: &Value, join: &str) -> Option<String> {
    let lines: Vec<&str> = value
        .as_str()?
        .lines()
        .map(|l| {
            let l = l.trim();
            let heading = l.trim_start_matches('#');
            let l = if heading.len() < l.len() { heading } else { l };
            let l = l.trim_start();
            // "- " is a list mark; "-5%" isn't.
            l.strip_prefix("- ").unwrap_or(l).trim()
        })
        .filter(|l| !l.is_empty())
        .collect();
    (!lines.is_empty()).then(|| lines.join(join))
}

/// No figure and no digit; citation marks don't count.
fn is_words_only(text: &str) -> bool {
    let mut words = String::new();
    let mut rest = text;
    while let Some((before, mark)) = rest.split_once("[[") {
        words.push_str(before);
        rest = mark.split_once("]]").map_or("", |(_, after)| after);
    }
    words.push_str(rest);
    !words.contains("{{") && !words.contains(char::is_numeric)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> Value {
        json!({
            "what_it_does": "It makes phones [[c:c1]].",
            "how_it_makes_money": "It sells them.\n### Services too",
            "biggest_risks": { "first": "- Fewer buyers.\nNew rivals.", "second": "Rules.",
                "third": "Suppliers." },
            "recent_results": "-5% in sales.",
            "price_compared": "Priced higher than most similar companies [[c:c1]].",
            "target_price": "400",
        })
    }

    #[test]
    fn the_sections_are_the_apps_own() {
        assert_eq!(
            compose(&form()).expect("text"),
            "### What it does\n\nIt makes phones [[c:c1]].\n\n\
             ### How it makes money\n\nIt sells them.\n\nServices too\n\n\
             ### Biggest risks\n\n- Fewer buyers. New rivals.\n- Rules.\n- Suppliers.\n\n\
             ### Recent results\n\n-5% in sales.\n\n\
             ### Price compared with similar companies\n\n\
             Priced higher than most similar companies [[c:c1]]."
        );
    }

    #[test]
    fn a_missing_or_malformed_part_makes_the_answer_unusable() {
        for path in [
            "/what_it_does",
            "/how_it_makes_money",
            "/biggest_risks",
            "/biggest_risks/third",
            "/recent_results",
            "/price_compared",
        ] {
            for bad in [json!(null), json!(" \n"), json!(3), json!(["x"])] {
                let mut form = form();
                *form.pointer_mut(path).expect("field") = bad.clone();
                assert_eq!(compose(&form), None, "{path} = {bad}");
            }
        }
        for bad in [json!([]), json!("text"), json!({})] {
            assert_eq!(compose(&bad), None);
        }
    }

    #[test]
    fn the_price_comparison_is_words_only() {
        for (price, kept) in [
            ("Priced about the same as others [[c:c12]].", true),
            ("It trades at {{fig:pe_ratio:a1a2a3a4}}.", false),
            ("It trades at 28 times what it earns.", false),
        ] {
            let mut form = form();
            form["price_compared"] = json!(price);
            let text = compose(&form).expect("text");
            assert_eq!(text.ends_with(price), kept, "{price}");
            assert_eq!(text.ends_with(NO_COMPARISON), !kept, "{price}");
        }
    }
}
