//! `coach_plan_draft`: a first plan from the saved "About you" answers, held to the bounds of
//! `plan_save_draft`. The user edits and saves it; nothing is saved here.

use serde::Deserialize;
use serde_json::{Value, json};

use crate::coach::answer::{REMOVED_CLAIM, REMOVED_SENTENCE};
use crate::coach::context::RouteData;
use crate::coach::proposals::{clean_text, read, unsupported};
use crate::coach::route::CoachRoute;
use crate::coach::run::{Output, RunRequest};
use crate::coach::settings::RouteSettings;
use crate::error::AppError;
use crate::guided::plan::{
    GuidedLimits, PlanInput, PlanInputSource, ReviewEvery, TargetMix, WontDo, validate_plan,
};

pub fn request(settings: RouteSettings) -> RunRequest {
    RunRequest {
        route: CoachRoute::PlanDraft,
        model: settings.model,
        effort: settings.effort,
        question: None,
        history: vec![],
        screen: None,
        data: RouteData::default(),
        output: Output::Json {
            schema: schema(),
            compose: Box::new(|form| {
                let text = form["summary"].as_str()?.trim();
                (!text.is_empty()).then(|| text.to_owned())
            }),
        },
        cache: None,
    }
}

fn schema() -> Value {
    let text = json!({ "type": "string" });
    let percent = |what: &str| json!({ "type": "string", "description": format!("{what}, in percent, e.g. \"10\".") });
    json!({
        "type": "object",
        "properties": {
            "title": text,
            "summary": text,
            "core_pct": percent("Broad funds"),
            "companies_pct": percent("Single companies"),
            "cash_pct": percent("Cash; the three add up to 100"),
            "position_limit_pct": percent("The most in one company, from 2 to 20"),
            "hard_ceiling_pct":
                percent("Never above this in one company, from the limit above up to 35"),
            "cool_off_over_pct": percent("Trades above this wait 30 seconds, from 5 to 20"),
            "drift_band_pct": percent("How far the mix may drift, from 2 to 15"),
            "review_every": { "type": "string", "enum": ["month", "quarter"] },
            "wont_do": { "type": "array", "items": { "type": "string",
                "enum": ["margin", "shorts", "options", "day_trading", "otc"] } },
        },
        "required": ["title", "summary", "core_pct", "companies_pct", "cash_pct",
            "position_limit_pct", "hard_ceiling_pct", "cool_off_over_pct", "drift_band_pct",
            "review_every", "wont_do"],
        "additionalProperties": false,
    })
}

#[derive(Deserialize)]
struct Form {
    title: String,
    core_pct: String,
    companies_pct: String,
    cash_pct: String,
    position_limit_pct: String,
    hard_ceiling_pct: String,
    cool_off_over_pct: String,
    drift_band_pct: String,
    review_every: ReviewEvery,
    wont_do: Vec<WontDo>,
}

/// The plan of the model's JSON. `summary` has been through the answer checks; a sentence
/// they removed is left out, since the text becomes the user's own plan.
pub fn plan(json: &Value, summary: &str) -> Result<PlanInput, AppError> {
    let form: Form = read(json)?;
    let summary = [REMOVED_SENTENCE, REMOVED_CLAIM]
        .iter()
        .fold(summary.to_owned(), |s, notice| s.replace(notice, ""));
    if summary.trim().is_empty() {
        return Err(unsupported());
    }
    let mut wont_do = form.wont_do;
    wont_do.sort();
    wont_do.dedup();
    validate_plan(&PlanInput {
        title: clean_text(&form.title, 79),
        summary: summary.trim().to_owned(),
        target_mix: TargetMix {
            core_pct: form.core_pct,
            companies_pct: form.companies_pct,
            cash_pct: form.cash_pct,
        },
        limits: GuidedLimits {
            position_limit_pct: form.position_limit_pct,
            hard_ceiling_pct: form.hard_ceiling_pct,
            cool_off_over_pct: form.cool_off_over_pct,
            drift_band_pct: form.drift_band_pct,
        },
        review_every: form.review_every,
        wont_do,
        source: PlanInputSource::Coach,
    })
}

/// What is different from the accepted plan, one line each: `Broad funds: 70% → 80%`.
/// Nothing without an accepted plan.
pub fn changes(accepted: Option<&PlanInput>, plan: &PlanInput) -> Vec<String> {
    let Some(old) = accepted else {
        return vec![];
    };
    let every = |p: &PlanInput| match p.review_every {
        ReviewEvery::Month => "every month".to_owned(),
        ReviewEvery::Quarter => "every quarter".to_owned(),
    };
    let percent = |label: &'static str, get: fn(&PlanInput) -> &String| {
        (label, format!("{}%", get(old)), format!("{}%", get(plan)))
    };
    [
        percent("Broad funds", |p| &p.target_mix.core_pct),
        percent("Companies", |p| &p.target_mix.companies_pct),
        percent("Cash", |p| &p.target_mix.cash_pct),
        percent("Most in one company", |p| &p.limits.position_limit_pct),
        percent("Hard ceiling for one company", |p| {
            &p.limits.hard_ceiling_pct
        }),
        percent("Waiting step above", |p| &p.limits.cool_off_over_pct),
        percent("Drift allowed", |p| &p.limits.drift_band_pct),
        ("Review", every(old), every(plan)),
    ]
    .into_iter()
    .filter(|(_, before, after)| before != after)
    .map(|(label, before, after)| format!("{label}: {before} \u{2192} {after}"))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coach::proposals::MSG_UNSUPPORTED;
    use crate::error::ErrorKind;

    fn form() -> Value {
        json!({
            "title": "A steady start", "core_pct": "80", "companies_pct": "15",
            "cash_pct": "5.0", "position_limit_pct": "5", "hard_ceiling_pct": "20",
            "cool_off_over_pct": "10", "drift_band_pct": "5", "review_every": "quarter",
            "wont_do": ["shorts", "margin", "shorts"], "source": "user",
        })
    }

    #[test]
    fn a_valid_draft_is_marked_as_the_coachs_and_lists_what_changed() {
        let summary = format!("Your plan is to keep it simple. {REMOVED_SENTENCE}");
        let plan = plan(&form(), &summary).expect("plan");
        assert_eq!(plan.source, PlanInputSource::Coach);
        assert_eq!(plan.summary, "Your plan is to keep it simple.");
        assert_eq!(plan.target_mix.cash_pct, "5");
        assert_eq!(plan.wont_do, [WontDo::Margin, WontDo::Shorts]);

        assert!(changes(None, &plan).is_empty());
        assert!(changes(Some(&plan), &plan).is_empty());
        let mut old = plan.clone();
        old.target_mix.core_pct = "70".into();
        old.review_every = ReviewEvery::Month;
        assert_eq!(
            changes(Some(&old), &plan),
            [
                "Broad funds: 70% \u{2192} 80%",
                "Review: every month \u{2192} every quarter"
            ]
        );
    }

    /// The bounds of `plan_save_draft`, and amounts as strings only.
    #[test]
    fn a_draft_outside_the_bounds_is_refused() {
        for (key, bad) in [
            ("core_pct", "90"),
            ("hard_ceiling_pct", "60"),
            ("position_limit_pct", "1"),
            ("drift_band_pct", "x"),
        ] {
            let mut form = form();
            form[key] = json!(bad);
            let err = plan(&form, "Text.").expect_err("refused");
            assert_eq!(err.kind, ErrorKind::Validation, "{key}");
            assert!(err.details.is_some(), "{key}");
        }
        let mut number = form();
        number["core_pct"] = json!(80);
        assert_eq!(
            plan(&number, "Text.").expect_err("no").message,
            MSG_UNSUPPORTED
        );
        assert_eq!(
            plan(&form(), REMOVED_CLAIM).expect_err("no").message,
            MSG_UNSUPPORTED
        );
    }
}
