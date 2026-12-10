//! "About you" profile and versioned plans (N1-04; IPC.md `commands/profile.rs`,
//! `commands/plan.rs`; SAFETY.md §9.1 bounds; UI_SPEC §10.2).
//!
//! Owns the `InvestorProfileInput` / `PlanInput` types stored as JSON in
//! `investor_profile.profile_json` and `plan_versions.plan_json` (DB_SCHEMA.md 0003), their
//! validation (field errors as `validation` with `details` keyed by field name), the risk
//! score (from the shipped question set `resources/risk_questions.json`) and the
//! rules-based starter plan (`plan_template`, no AI). Plans never move money: nothing
//! here touches an order.

use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;
use std::sync::OnceLock;

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use serde::{Deserialize, Serialize};

use crate::db::{self, Db, InvestorProfileRow, PlanSource, PlanStatus, PlanVersionRow};
use crate::error::{AppError, ErrorKind};

const RISK_QUESTIONS_JSON: &str = include_str!("../../resources/risk_questions.json");

/// `plan_template` without a saved profile (IPC.md).
pub const NO_PROFILE_MESSAGE: &str = "Answer the About you questions first.";

// ---------------------------------------------------------------------------------------
// Profile types (IPC.md `InvestorProfile`, `InvestorProfileInput`)
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Goal {
    Retirement,
    House,
    Growth,
    Learning,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Experience {
    None,
    Some,
    Experienced,
}

impl Experience {
    fn key(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Some => "some",
            Self::Experienced => "experienced",
        }
    }
}

/// "If your investments fell 20% in a month, what would you do?"
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Drop20Reaction {
    SellAll,
    SellSome,
    Hold,
    BuyMore,
}

impl Drop20Reaction {
    fn key(self) -> &'static str {
        match self {
            Self::SellAll => "sell_all",
            Self::SellSome => "sell_some",
            Self::Hold => "hold",
            Self::BuyMore => "buy_more",
        }
    }
}

/// `profile_save` argument. `riskScore` and `updatedAt` are Rust's, so the UI can't send
/// them (unknown fields are refused).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InvestorProfileInput {
    pub goals: Vec<Goal>,
    pub horizon_years: i64,
    pub experience: Experience,
    pub drop20_reaction: Drop20Reaction,
    /// Question id → answer id, from `risk_questions.json`.
    pub risk_answers: BTreeMap<String, String>,
    pub has_emergency_fund: bool,
    pub has_high_interest_debt: bool,
}

/// `profile_get` / `profile_save` result.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InvestorProfile {
    #[serde(flatten)]
    pub input: InvestorProfileInput,
    pub risk_score: u8,
    pub updated_at: String,
}

// ---------------------------------------------------------------------------------------
// Plan types (IPC.md `PlanInput`, `PlanVersion`, `PlanVersionSummary`)
// ---------------------------------------------------------------------------------------

/// Target mix as decimal strings (percent); the three add up to exactly 100.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TargetMix {
    pub core_pct: String,
    pub companies_pct: String,
    pub cash_pct: String,
}

/// Guided limits as decimal strings (percent), SAFETY.md §9.1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GuidedLimits {
    pub position_limit_pct: String,
    pub hard_ceiling_pct: String,
    pub cool_off_over_pct: String,
    pub drift_band_pct: String,
}

impl Default for GuidedLimits {
    /// D-N5 defaults (SAFETY.md §9.1): 10 / 35 / 20 / 5.
    fn default() -> Self {
        Self {
            position_limit_pct: "10".into(),
            hard_ceiling_pct: "35".into(),
            cool_off_over_pct: "20".into(),
            drift_band_pct: "5".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewEvery {
    Month,
    Quarter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WontDo {
    Margin,
    Shorts,
    Options,
    DayTrading,
    Otc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanInputSource {
    Template,
    /// Accepted as a value; coach-drafted plans arrive in N5.
    Coach,
    User,
}

impl From<PlanInputSource> for PlanSource {
    fn from(s: PlanInputSource) -> Self {
        match s {
            PlanInputSource::Template => PlanSource::Template,
            PlanInputSource::Coach => PlanSource::Coach,
            PlanInputSource::User => PlanSource::User,
        }
    }
}

impl From<PlanSource> for PlanInputSource {
    fn from(s: PlanSource) -> Self {
        match s {
            PlanSource::Template => PlanInputSource::Template,
            PlanSource::Coach => PlanInputSource::Coach,
            PlanSource::User => PlanInputSource::User,
        }
    }
}

/// `plan_save_draft` argument and `plan_template` result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlanInput {
    pub title: String,
    pub summary: String,
    pub target_mix: TargetMix,
    pub limits: GuidedLimits,
    pub review_every: ReviewEvery,
    pub wont_do: Vec<WontDo>,
    pub source: PlanInputSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanVersionStatus {
    Draft,
    Accepted,
    Superseded,
}

impl From<PlanStatus> for PlanVersionStatus {
    fn from(s: PlanStatus) -> Self {
        match s {
            PlanStatus::Draft => Self::Draft,
            PlanStatus::Accepted => Self::Accepted,
            PlanStatus::Superseded => Self::Superseded,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanVersion {
    #[serde(flatten)]
    pub plan: PlanInput,
    pub version: i64,
    pub status: PlanVersionStatus,
    pub created_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accepted_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanVersionSummary {
    pub version: i64,
    pub status: PlanVersionStatus,
    pub title: String,
    pub created_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accepted_at: Option<String>,
}

/// `plan_get` result.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CurrentPlansDto {
    pub accepted: Option<PlanVersion>,
    pub draft: Option<PlanVersion>,
}

/// A validated plan's numbers, for rules (plan health now, the N-rules in N3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlanNumbers {
    pub core_pct: Decimal,
    pub companies_pct: Decimal,
    pub cash_pct: Decimal,
    pub position_limit_pct: Decimal,
    pub hard_ceiling_pct: Decimal,
    pub cool_off_over_pct: Decimal,
    pub drift_band_pct: Decimal,
}

impl PlanNumbers {
    /// Reads a stored plan's numbers. A stored plan was validated on save, so a parse
    /// failure means the local database was edited by hand.
    pub fn from_plan(plan: &PlanInput) -> Result<Self, AppError> {
        let p = |s: &str| {
            parse_pct(s)
                .ok_or_else(|| AppError::bug(format_args!("bad percent in stored plan: {s:?}")))
        };
        Ok(Self {
            core_pct: p(&plan.target_mix.core_pct)?,
            companies_pct: p(&plan.target_mix.companies_pct)?,
            cash_pct: p(&plan.target_mix.cash_pct)?,
            position_limit_pct: p(&plan.limits.position_limit_pct)?,
            hard_ceiling_pct: p(&plan.limits.hard_ceiling_pct)?,
            cool_off_over_pct: p(&plan.limits.cool_off_over_pct)?,
            drift_band_pct: p(&plan.limits.drift_band_pct)?,
        })
    }
}

// ---------------------------------------------------------------------------------------
// Risk question set (resources/risk_questions.json)
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RiskOption {
    id: String,
    #[allow(dead_code)]
    text: String,
    points: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RiskQuestion {
    id: String,
    #[allow(dead_code)]
    text: String,
    options: Vec<RiskOption>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HorizonBand {
    max_years: i64,
    points: u32,
}

/// The static question set and its scoring. Score = the rounded mean of one 0–100 value
/// per component: each question's chosen option, the 20 % drop reaction, experience and
/// the horizon band.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RiskQuestions {
    #[allow(dead_code)]
    status: String,
    #[allow(dead_code)]
    reviewed_on: Option<String>,
    questions: Vec<RiskQuestion>,
    drop20_reaction: BTreeMap<String, u32>,
    experience: BTreeMap<String, u32>,
    horizon: Vec<HorizonBand>,
}

fn parse_risk_questions(json: &str) -> Result<RiskQuestions, String> {
    let file: RiskQuestions = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let mut ids = BTreeSet::new();
    for q in &file.questions {
        if q.id.trim().is_empty() || !ids.insert(q.id.as_str()) {
            return Err(format!("risk question id {:?} is empty or repeated", q.id));
        }
        let mut opts = BTreeSet::new();
        if q.options.len() < 2 {
            return Err(format!(
                "risk question {:?} needs at least two options",
                q.id
            ));
        }
        for o in &q.options {
            if o.id.trim().is_empty() || !opts.insert(o.id.as_str()) || o.points > 100 {
                return Err(format!(
                    "risk question {:?} has a bad option {:?}",
                    q.id, o.id
                ));
            }
        }
    }
    for r in [
        Drop20Reaction::SellAll,
        Drop20Reaction::SellSome,
        Drop20Reaction::Hold,
        Drop20Reaction::BuyMore,
    ] {
        match file.drop20_reaction.get(r.key()) {
            Some(p) if *p <= 100 => {}
            _ => return Err(format!("drop20Reaction.{} missing or over 100", r.key())),
        }
    }
    if file.drop20_reaction.len() != 4 {
        return Err("drop20Reaction has unknown keys".into());
    }
    for e in [Experience::None, Experience::Some, Experience::Experienced] {
        match file.experience.get(e.key()) {
            Some(p) if *p <= 100 => {}
            _ => return Err(format!("experience.{} missing or over 100", e.key())),
        }
    }
    if file.experience.len() != 3 {
        return Err("experience has unknown keys".into());
    }
    let mut last = 0;
    for b in &file.horizon {
        if b.max_years <= last || b.points > 100 {
            return Err("horizon bands must rise and score 0–100".into());
        }
        last = b.max_years;
    }
    if last < HORIZON_MAX {
        return Err(format!("horizon bands must cover {HORIZON_MAX} years"));
    }
    Ok(file)
}

fn risk_questions() -> Result<&'static RiskQuestions, AppError> {
    static CELL: OnceLock<Result<RiskQuestions, String>> = OnceLock::new();
    CELL.get_or_init(|| parse_risk_questions(RISK_QUESTIONS_JSON))
        .as_ref()
        .map_err(|e| {
            tracing::error!(error = %e, file = "risk_questions.json", "couldn't read shipped content");
            AppError::internal("Couldn't load the app's built-in content.")
        })
}

const HORIZON_MIN: i64 = 1;
const HORIZON_MAX: i64 = 50;

/// Risk score 0–100 for an already validated profile.
fn risk_score_with(q: &RiskQuestions, p: &InvestorProfileInput) -> Result<u8, AppError> {
    let mut points: Vec<u32> = Vec::new();
    for question in &q.questions {
        let answer = p.risk_answers.get(&question.id);
        let option = question
            .options
            .iter()
            .find(|o| Some(&o.id) == answer)
            .ok_or_else(|| {
                AppError::bug(format_args!("unanswered risk question {}", question.id))
            })?;
        points.push(option.points);
    }
    let lookup = |m: &BTreeMap<String, u32>, k: &str| {
        m.get(k)
            .copied()
            .ok_or_else(|| AppError::bug(format_args!("risk scoring has no {k}")))
    };
    points.push(lookup(&q.drop20_reaction, p.drop20_reaction.key())?);
    points.push(lookup(&q.experience, p.experience.key())?);
    let band = q
        .horizon
        .iter()
        .find(|b| p.horizon_years <= b.max_years)
        .ok_or_else(|| AppError::bug("horizon outside the scoring bands"))?;
    points.push(band.points);
    // Rounded mean, halves up, in integers (every component is 0–100, so is the mean).
    let n = points.len() as u32;
    let sum: u32 = points.iter().sum();
    let score = (2 * sum + n) / (2 * n);
    u8::try_from(score.min(100)).map_err(|_| AppError::bug("risk score out of range"))
}

// ---------------------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------------------

/// Parses a percent string: plain decimal, no sign other than a leading minus (refused
/// later by the range checks), no exponent.
fn parse_pct(s: &str) -> Option<Decimal> {
    let s = s.trim();
    if s.is_empty() || s.contains(['e', 'E', '+', '_']) {
        return None;
    }
    Decimal::from_str(s).ok()
}

/// Display form stored in the plan: "10.50" → "10.5", "20" stays "20".
fn pct_text(d: Decimal) -> String {
    d.normalize().to_string()
}

fn range_message(lo: Decimal, hi: Decimal) -> String {
    format!("Use a number from {} to {}.", pct_text(lo), pct_text(hi))
}

/// Checks `raw` is a percent in `lo..=hi`; records a field error under `key` otherwise.
fn check_pct(
    details: &mut BTreeMap<String, String>,
    key: &str,
    raw: &str,
    lo: Decimal,
    hi: Decimal,
) -> Option<Decimal> {
    match parse_pct(raw) {
        None => {
            details.insert(key.into(), "Enter a number.".into());
            None
        }
        Some(v) if v < lo || v > hi => {
            details.insert(key.into(), range_message(lo, hi));
            None
        }
        Some(v) => Some(v),
    }
}

/// Validates `profile_save` input against the shipped question set.
fn validate_profile_with(
    q: &RiskQuestions,
    p: &InvestorProfileInput,
) -> Result<InvestorProfileInput, AppError> {
    let mut details = BTreeMap::new();
    if p.goals.is_empty() {
        details.insert("goals".into(), "Choose at least one.".into());
    } else if p.goals.iter().collect::<BTreeSet<_>>().len() != p.goals.len() {
        details.insert("goals".into(), "Each goal can appear only once.".into());
    }
    if !(HORIZON_MIN..=HORIZON_MAX).contains(&p.horizon_years) {
        details.insert(
            "horizonYears".into(),
            format!("Use a number from {HORIZON_MIN} to {HORIZON_MAX}."),
        );
    }
    for question in &q.questions {
        match p.risk_answers.get(&question.id) {
            None => {
                details.insert(
                    format!("riskAnswers.{}", question.id),
                    "Choose an answer.".into(),
                );
            }
            Some(a) if !question.options.iter().any(|o| &o.id == a) => {
                details.insert(
                    format!("riskAnswers.{}", question.id),
                    "Choose one of the answers.".into(),
                );
            }
            Some(_) => {}
        }
    }
    for id in p.risk_answers.keys() {
        if !q.questions.iter().any(|question| &question.id == id) {
            details.insert(
                format!("riskAnswers.{id}"),
                "This question isn't in the app.".into(),
            );
        }
    }
    if !details.is_empty() {
        return Err(AppError::validation(details));
    }
    let mut clean = p.clone();
    clean.goals.sort();
    Ok(clean)
}

const TITLE_MAX_CHARS: usize = 80;
const SUMMARY_MAX_CHARS: usize = 4_000;

/// SAFETY.md §9.1 bounds (Rust is authoritative; the UI only mirrors them).
pub const POSITION_LIMIT_MIN: Decimal = dec!(2);
pub const POSITION_LIMIT_MAX: Decimal = dec!(20);
pub const HARD_CEILING_MAX: Decimal = dec!(35);
pub const COOL_OFF_MIN: Decimal = dec!(5);
pub const COOL_OFF_MAX: Decimal = dec!(20);
pub const DRIFT_BAND_MIN: Decimal = dec!(2);
pub const DRIFT_BAND_MAX: Decimal = dec!(15);

/// Validates `plan_save_draft` input. Returns the plan as stored: trimmed title, percent
/// strings normalised ("10.0" → "10"), `wontDo` in a fixed order.
pub fn validate_plan(p: &PlanInput) -> Result<PlanInput, AppError> {
    let mut details = BTreeMap::new();
    let title = p.title.trim();
    if title.is_empty() {
        details.insert("title".into(), "Give your plan a title.".into());
    } else if title.chars().count() > TITLE_MAX_CHARS {
        details.insert(
            "title".into(),
            format!("Use {TITLE_MAX_CHARS} characters or fewer."),
        );
    }
    if p.summary.chars().count() > SUMMARY_MAX_CHARS {
        details.insert("summary".into(), "Use 4,000 characters or fewer.".into());
    }

    let hundred = dec!(100);
    let core = check_pct(
        &mut details,
        "targetMix.corePct",
        &p.target_mix.core_pct,
        Decimal::ZERO,
        hundred,
    );
    let companies = check_pct(
        &mut details,
        "targetMix.companiesPct",
        &p.target_mix.companies_pct,
        Decimal::ZERO,
        hundred,
    );
    let cash = check_pct(
        &mut details,
        "targetMix.cashPct",
        &p.target_mix.cash_pct,
        Decimal::ZERO,
        hundred,
    );
    if let (Some(a), Some(b), Some(c)) = (core, companies, cash)
        && a + b + c != hundred
    {
        details.insert("targetMix".into(), "These must add up to 100%.".into());
    }

    let position = check_pct(
        &mut details,
        "limits.positionLimitPct",
        &p.limits.position_limit_pct,
        POSITION_LIMIT_MIN,
        POSITION_LIMIT_MAX,
    );
    // The ceiling's lower bound is the position limit; if that one is invalid, the
    // smallest legal limit is used so the ceiling still gets a useful message.
    let ceiling = check_pct(
        &mut details,
        "limits.hardCeilingPct",
        &p.limits.hard_ceiling_pct,
        position.unwrap_or(POSITION_LIMIT_MIN),
        HARD_CEILING_MAX,
    );
    let cool_off = check_pct(
        &mut details,
        "limits.coolOffOverPct",
        &p.limits.cool_off_over_pct,
        COOL_OFF_MIN,
        COOL_OFF_MAX,
    );
    let band = check_pct(
        &mut details,
        "limits.driftBandPct",
        &p.limits.drift_band_pct,
        DRIFT_BAND_MIN,
        DRIFT_BAND_MAX,
    );

    if p.wont_do.iter().collect::<BTreeSet<_>>().len() != p.wont_do.len() {
        details.insert("wontDo".into(), "Each item can appear only once.".into());
    }

    match (core, companies, cash, position, ceiling, cool_off, band) {
        (
            Some(core),
            Some(companies),
            Some(cash),
            Some(position),
            Some(ceiling),
            Some(cool_off),
            Some(band),
        ) if details.is_empty() => {
            let mut wont_do = p.wont_do.clone();
            wont_do.sort();
            Ok(PlanInput {
                title: title.to_string(),
                summary: p.summary.clone(),
                target_mix: TargetMix {
                    core_pct: pct_text(core),
                    companies_pct: pct_text(companies),
                    cash_pct: pct_text(cash),
                },
                limits: GuidedLimits {
                    position_limit_pct: pct_text(position),
                    hard_ceiling_pct: pct_text(ceiling),
                    cool_off_over_pct: pct_text(cool_off),
                    drift_band_pct: pct_text(band),
                },
                review_every: p.review_every,
                wont_do,
                source: p.source,
            })
        }
        _ => Err(AppError::validation(details)),
    }
}

// ---------------------------------------------------------------------------------------
// Template (UI_SPEC §10.2 table)
// ---------------------------------------------------------------------------------------

/// Starter mix (core, companies, cash) by risk score and horizon, UI_SPEC §10.2:
/// horizon < 3 years → 30/0/70; score < 35 → 60/10/30; 35–65 → 70/20/10; > 65 → 80/15/5.
pub fn template_mix(risk_score: u8, horizon_years: i64) -> (u8, u8, u8) {
    if horizon_years < 3 {
        (30, 0, 70)
    } else if risk_score < 35 {
        (60, 10, 30)
    } else if risk_score <= 65 {
        (70, 20, 10)
    } else {
        (80, 15, 5)
    }
}

fn goal_text(g: Goal) -> &'static str {
    match g {
        Goal::Retirement => "retirement",
        Goal::House => "a home",
        Goal::Growth => "growing my money",
        Goal::Learning => "learning how investing works",
        Goal::Other => "something else",
    }
}

fn join_words(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => (*one).to_string(),
        [a, b] => format!("{a} and {b}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    }
}

fn horizon_text(years: i64) -> &'static str {
    if years < 3 {
        "in less than 3 years"
    } else if years <= 10 {
        "in 3 to 10 years"
    } else {
        "in more than 10 years"
    }
}

/// The rules-based starter plan (no AI) for a saved profile: mix from the table, D-N5
/// default limits, review every quarter, everything in "I won't" ticked. The summary is
/// written in the user's own voice (UI_SPEC §10.0, §10.13: no advice language).
pub fn template_for(profile: &InvestorProfileInput, risk_score: u8) -> PlanInput {
    let (core, companies, cash) = template_mix(risk_score, profile.horizon_years);
    let limits = GuidedLimits::default();
    let goals: Vec<&str> = profile.goals.iter().map(|g| goal_text(*g)).collect();
    let mut s = String::new();
    s.push_str("### What I'm investing for\n");
    s.push_str(&format!(
        "I'm investing for {}. I may need this money {}.\n\n",
        join_words(&goals),
        horizon_text(profile.horizon_years)
    ));
    s.push_str("### My mix\n");
    s.push_str(&format!(
        "- {core}% in broad funds. Each one holds hundreds of companies.\n"
    ));
    if companies == 0 {
        s.push_str("- No single companies for now.\n");
    } else {
        s.push_str(&format!(
            "- {companies}% in single companies, with no more than {}% in any one company.\n",
            limits.position_limit_pct
        ));
    }
    s.push_str(&format!("- {cash}% in cash.\n\n"));
    s.push_str("### My limits\n");
    s.push_str(&format!(
        "- I never put more than {}% of my portfolio in one company.\n",
        limits.hard_ceiling_pct
    ));
    s.push_str(&format!(
        "- I take a moment before any order bigger than {}% of my portfolio.\n",
        limits.cool_off_over_pct
    ));
    s.push_str("- I review this plan every quarter.\n");
    if !profile.has_emergency_fund || profile.has_high_interest_debt {
        s.push_str(
            "\n### Before I add more\nI'll think about emergency savings and high-interest debt first.\n",
        );
    }
    PlanInput {
        title: "My plan".into(),
        summary: s,
        target_mix: TargetMix {
            core_pct: core.to_string(),
            companies_pct: companies.to_string(),
            cash_pct: cash.to_string(),
        },
        limits,
        review_every: ReviewEvery::Quarter,
        wont_do: vec![
            WontDo::Margin,
            WontDo::Shorts,
            WontDo::Options,
            WontDo::DayTrading,
            WontDo::Otc,
        ],
        source: PlanInputSource::Template,
    }
}

// ---------------------------------------------------------------------------------------
// Services (called by the thin commands; synchronous SQLite, run on a blocking thread)
// ---------------------------------------------------------------------------------------

fn parse_profile_row(row: &InvestorProfileRow) -> Result<InvestorProfile, AppError> {
    let input: InvestorProfileInput = serde_json::from_str(&row.profile_json)
        .map_err(|e| AppError::bug(format_args!("bad profile_json in local database: {e}")))?;
    Ok(InvestorProfile {
        input,
        risk_score: row.risk_score,
        updated_at: row.updated_at.to_rfc3339(),
    })
}

/// `profile_get`.
pub fn get_profile(db: &Db) -> Result<Option<InvestorProfile>, AppError> {
    db::get_investor_profile(db)?
        .as_ref()
        .map(parse_profile_row)
        .transpose()
}

/// `profile_save`: validates, computes the risk score, stores the single row.
pub fn save_profile(
    db: &Db,
    input: &InvestorProfileInput,
    now: DateTime<Utc>,
) -> Result<InvestorProfile, AppError> {
    let q = risk_questions()?;
    let clean = validate_profile_with(q, input)?;
    let risk_score = risk_score_with(q, &clean)?;
    let row = InvestorProfileRow {
        profile_json: serde_json::to_string(&clean)?,
        risk_score,
        updated_at: now,
    };
    db::save_investor_profile(db, &row)?;
    parse_profile_row(&row)
}

fn parse_plan_row(row: &PlanVersionRow) -> Result<PlanVersion, AppError> {
    let mut plan: PlanInput = serde_json::from_str(&row.plan_json)
        .map_err(|e| AppError::bug(format_args!("bad plan_json in local database: {e}")))?;
    // The column is the record of where the version came from.
    plan.source = row.source.into();
    Ok(PlanVersion {
        plan,
        version: row.version,
        status: row.status.into(),
        created_at: row.created_at.to_rfc3339(),
        accepted_at: row.accepted_at.map(|t| t.to_rfc3339()),
    })
}

/// `plan_get`.
pub fn get_plans(db: &Db) -> Result<CurrentPlansDto, AppError> {
    let current = db::get_current_plans(db)?;
    Ok(CurrentPlansDto {
        accepted: current.accepted.as_ref().map(parse_plan_row).transpose()?,
        draft: current.draft.as_ref().map(parse_plan_row).transpose()?,
    })
}

/// The accepted plan, if any (plan health; the N-rules in N3).
pub fn accepted_plan(db: &Db) -> Result<Option<PlanInput>, AppError> {
    Ok(get_plans(db)?.accepted.map(|v| v.plan))
}

/// `plan_list_versions`: newest first.
pub fn list_versions(db: &Db) -> Result<Vec<PlanVersionSummary>, AppError> {
    db::list_plan_versions(db)?
        .iter()
        .map(|row| {
            let v = parse_plan_row(row)?;
            Ok(PlanVersionSummary {
                version: v.version,
                status: v.status,
                title: v.plan.title,
                created_at: v.created_at,
                accepted_at: v.accepted_at,
            })
        })
        .collect()
}

/// `plan_template`: `blocked` without a saved profile.
pub fn template(db: &Db) -> Result<PlanInput, AppError> {
    let row = db::get_investor_profile(db)?.ok_or_else(|| AppError::blocked(NO_PROFILE_MESSAGE))?;
    let profile = parse_profile_row(&row)?;
    Ok(template_for(&profile.input, profile.risk_score))
}

/// `plan_save_draft`: validates the bounds, then replaces the draft (one at a time).
pub fn save_draft(db: &Db, input: &PlanInput, now: DateTime<Utc>) -> Result<PlanVersion, AppError> {
    let clean = validate_plan(input)?;
    let json = serde_json::to_string(&clean)?;
    let row = db::save_plan_draft(db, &json, clean.source.into(), now)?;
    parse_plan_row(&row)
}

/// `plan_accept`: draft → accepted, the previous accepted → superseded. `created_at` is
/// the draft's `createdAt` as the user saw it (RFC 3339); if the draft was saved again
/// since, `blocked` "Your draft changed. Review it and accept again." and nothing changes.
pub fn accept(
    db: &Db,
    version: i64,
    created_at: &str,
    now: DateTime<Utc>,
) -> Result<PlanVersion, AppError> {
    let expected = DateTime::parse_from_rfc3339(created_at)
        .map(|t| t.with_timezone(&Utc))
        .map_err(|_| {
            AppError::new(
                ErrorKind::Validation,
                "The draft's date isn't valid. Reload the plan and try again.",
            )
        })?;
    let row = db::accept_plan_version(db, version, expected, now)?;
    parse_plan_row(&row)
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;
    use crate::error::ErrorKind;

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 10, 15, 0, 0)
            .single()
            .expect("time")
    }

    fn profile() -> InvestorProfileInput {
        InvestorProfileInput {
            goals: vec![Goal::Retirement, Goal::Growth],
            horizon_years: 15,
            experience: Experience::Some,
            drop20_reaction: Drop20Reaction::Hold,
            risk_answers: BTreeMap::from([("priority".into(), "balance".into())]),
            has_emergency_fund: true,
            has_high_interest_debt: false,
        }
    }

    fn plan() -> PlanInput {
        PlanInput {
            title: "My plan".into(),
            summary: "I invest for the long run.".into(),
            target_mix: TargetMix {
                core_pct: "70".into(),
                companies_pct: "20".into(),
                cash_pct: "10".into(),
            },
            limits: GuidedLimits::default(),
            review_every: ReviewEvery::Quarter,
            wont_do: vec![WontDo::Options, WontDo::Margin],
            source: PlanInputSource::User,
        }
    }

    fn details(e: &AppError) -> &BTreeMap<String, String> {
        assert_eq!(e.kind, ErrorKind::Validation, "{e:?}");
        e.details.as_ref().expect("details")
    }

    #[test]
    fn shipped_risk_questions_parse() {
        let q = risk_questions().expect("parses");
        assert!(q.questions.iter().any(|x| x.id == "priority"));
    }

    #[test]
    fn risk_question_file_errors_are_caught() {
        let bad = RISK_QUESTIONS_JSON.replace("\"maxYears\": 50", "\"maxYears\": 40");
        assert!(parse_risk_questions(&bad).is_err(), "horizon must reach 50");
        let bad = RISK_QUESTIONS_JSON.replace("\"buy_more\": 100", "\"buy_more\": 101");
        assert!(parse_risk_questions(&bad).is_err());
        let bad = RISK_QUESTIONS_JSON.replace("\"id\": \"balance\"", "\"id\": \"growth\"");
        assert!(parse_risk_questions(&bad).is_err(), "duplicate option id");
    }

    #[test]
    fn risk_score_is_rounded_mean_of_components() {
        let q = risk_questions().expect("q");
        // balance 50, hold 70, some 50, 15 years 100 → 270 / 4 = 67.5 → 68.
        assert_eq!(risk_score_with(q, &profile()).expect("score"), 68);
        let mut careful = profile();
        careful
            .risk_answers
            .insert("priority".into(), "avoid_losses".into());
        careful.drop20_reaction = Drop20Reaction::SellAll;
        careful.experience = Experience::None;
        careful.horizon_years = 2;
        // 0 + 0 + 20 + 0 = 20 / 4 = 5.
        assert_eq!(risk_score_with(q, &careful).expect("score"), 5);
        let mut bold = profile();
        bold.risk_answers.insert("priority".into(), "growth".into());
        bold.drop20_reaction = Drop20Reaction::BuyMore;
        bold.experience = Experience::Experienced;
        // 100 + 100 + 80 + 100 = 380 / 4 = 95.
        assert_eq!(risk_score_with(q, &bold).expect("score"), 95);
    }

    #[test]
    fn profile_validation_keys_details_by_field() {
        let q = risk_questions().expect("q");
        let mut p = profile();
        p.goals.clear();
        p.horizon_years = 51;
        p.risk_answers.clear();
        p.risk_answers.insert("mystery".into(), "x".into());
        let e = validate_profile_with(q, &p).expect_err("invalid");
        let d = details(&e);
        assert_eq!(d["goals"], "Choose at least one.");
        assert_eq!(d["horizonYears"], "Use a number from 1 to 50.");
        assert_eq!(d["riskAnswers.priority"], "Choose an answer.");
        assert!(d.contains_key("riskAnswers.mystery"));

        let mut p = profile();
        p.goals = vec![Goal::House, Goal::House];
        p.horizon_years = 0;
        p.risk_answers.insert("priority".into(), "yolo".into());
        let d = details(&validate_profile_with(q, &p).expect_err("invalid")).clone();
        assert!(d.contains_key("goals"));
        assert!(d.contains_key("horizonYears"));
        assert_eq!(d["riskAnswers.priority"], "Choose one of the answers.");
    }

    #[test]
    fn profile_input_refuses_a_risk_score_from_the_ui() {
        let mut v = serde_json::to_value(profile()).expect("ser");
        v["riskScore"] = serde_json::json!(100);
        assert!(serde_json::from_value::<InvestorProfileInput>(v).is_err());
    }

    #[test]
    fn profile_save_and_get_round_trip_with_rust_score() {
        let store = Db::open_in_memory().expect("db");
        assert_eq!(get_profile(&store).expect("get"), None);
        let saved = save_profile(&store, &profile(), now()).expect("save");
        assert_eq!(saved.risk_score, 68);
        assert_eq!(get_profile(&store).expect("get"), Some(saved.clone()));
        let v = serde_json::to_value(&saved).expect("ser");
        assert_eq!(v["riskScore"], 68);
        assert_eq!(v["horizonYears"], 15);
        assert_eq!(v["drop20Reaction"], "hold");
        assert_eq!(v["riskAnswers"]["priority"], "balance");
        assert_eq!(v["hasEmergencyFund"], true);
        assert_eq!(v["updatedAt"], "2026-12-10T15:00:00+00:00");
    }

    #[test]
    fn plan_validation_accepts_defaults_and_normalises() {
        let mut p = plan();
        p.title = "  My plan  ".into();
        p.target_mix.core_pct = "69.50".into();
        p.target_mix.cash_pct = "10.5".into();
        let clean = validate_plan(&p).expect("valid");
        assert_eq!(clean.title, "My plan");
        assert_eq!(clean.target_mix.core_pct, "69.5");
        assert_eq!(clean.wont_do, vec![WontDo::Margin, WontDo::Options]);
    }

    /// (case name, edit, expected `details` key)
    type BoundCase = (&'static str, fn(&mut PlanInput), &'static str);

    #[test]
    fn plan_bounds_follow_safety_9_1_with_field_keys() {
        let cases: &[BoundCase] = &[
            (
                "positionLimitPct 1",
                |p| p.limits.position_limit_pct = "1".into(),
                "limits.positionLimitPct",
            ),
            (
                "positionLimitPct 21",
                |p| p.limits.position_limit_pct = "21".into(),
                "limits.positionLimitPct",
            ),
            (
                "ceiling over 35",
                |p| p.limits.hard_ceiling_pct = "36".into(),
                "limits.hardCeilingPct",
            ),
            (
                "ceiling below limit",
                |p| {
                    p.limits.position_limit_pct = "15".into();
                    p.limits.hard_ceiling_pct = "14".into();
                },
                "limits.hardCeilingPct",
            ),
            (
                "cool-off 4",
                |p| p.limits.cool_off_over_pct = "4".into(),
                "limits.coolOffOverPct",
            ),
            (
                "cool-off 21 (looser)",
                |p| p.limits.cool_off_over_pct = "21".into(),
                "limits.coolOffOverPct",
            ),
            (
                "band 1",
                |p| p.limits.drift_band_pct = "1".into(),
                "limits.driftBandPct",
            ),
            (
                "band 16",
                |p| p.limits.drift_band_pct = "16".into(),
                "limits.driftBandPct",
            ),
            (
                "core -1",
                |p| p.target_mix.core_pct = "-1".into(),
                "targetMix.corePct",
            ),
            (
                "companies 101",
                |p| p.target_mix.companies_pct = "101".into(),
                "targetMix.companiesPct",
            ),
            (
                "cash text",
                |p| p.target_mix.cash_pct = "ten".into(),
                "targetMix.cashPct",
            ),
            (
                "cash exponent",
                |p| p.target_mix.cash_pct = "1e1".into(),
                "targetMix.cashPct",
            ),
            (
                "sum 99",
                |p| p.target_mix.cash_pct = "9".into(),
                "targetMix",
            ),
            ("title empty", |p| p.title = "   ".into(), "title"),
            ("title 81", |p| p.title = "x".repeat(81), "title"),
            ("summary 4001", |p| p.summary = "x".repeat(4001), "summary"),
            (
                "wontDo twice",
                |p| p.wont_do = vec![WontDo::Otc, WontDo::Otc],
                "wontDo",
            ),
        ];
        for (name, edit, key) in cases {
            let mut p = plan();
            edit(&mut p);
            let e = validate_plan(&p).expect_err(name);
            assert!(details(&e).contains_key(*key), "{name}: {:?}", e.details);
        }
        // Edges are inside the bounds.
        let mut p = plan();
        p.limits = GuidedLimits {
            position_limit_pct: "20".into(),
            hard_ceiling_pct: "20".into(),
            cool_off_over_pct: "5".into(),
            drift_band_pct: "15".into(),
        };
        p.target_mix = TargetMix {
            core_pct: "100".into(),
            companies_pct: "0".into(),
            cash_pct: "0".into(),
        };
        p.title = "x".repeat(80);
        p.summary = "x".repeat(4000);
        validate_plan(&p).expect("edges are valid");
    }

    #[test]
    fn plan_bound_messages_name_the_range() {
        let mut p = plan();
        p.limits.position_limit_pct = "12".into();
        p.limits.hard_ceiling_pct = "11".into();
        let e = validate_plan(&p).expect_err("invalid");
        assert_eq!(
            details(&e)["limits.hardCeilingPct"],
            "Use a number from 12 to 35."
        );
        let mut p = plan();
        p.target_mix.core_pct = "71".into();
        let e = validate_plan(&p).expect_err("invalid");
        assert_eq!(details(&e)["targetMix"], "These must add up to 100%.");
    }

    #[test]
    fn template_mix_follows_ui_spec_table() {
        assert_eq!(template_mix(90, 2), (30, 0, 70), "short horizon wins");
        assert_eq!(template_mix(0, 3), (60, 10, 30));
        assert_eq!(template_mix(34, 20), (60, 10, 30));
        assert_eq!(template_mix(35, 20), (70, 20, 10));
        assert_eq!(template_mix(65, 20), (70, 20, 10));
        assert_eq!(template_mix(66, 20), (80, 15, 5));
        assert_eq!(template_mix(100, 50), (80, 15, 5));
    }

    #[test]
    fn template_is_a_valid_plan_with_defaults() {
        let t = template_for(&profile(), 68);
        assert_eq!(validate_plan(&t).expect("valid"), t);
        assert_eq!(t.source, PlanInputSource::Template);
        assert_eq!(t.limits, GuidedLimits::default());
        assert_eq!(t.target_mix.core_pct, "80");
        assert!(t.summary.contains("retirement and growing my money"));
        let lower = t.summary.to_lowercase();
        for banned in ["you should", "recommend", "guaranteed", "safe investment"] {
            assert!(!lower.contains(banned), "{banned}");
        }
        let mut short = profile();
        short.horizon_years = 2;
        short.has_high_interest_debt = true;
        let t = template_for(&short, 68);
        assert_eq!(t.target_mix.companies_pct, "0");
        assert!(t.summary.contains("No single companies"));
        assert!(t.summary.contains("high-interest debt"));
        validate_plan(&t).expect("valid");
    }

    #[test]
    fn template_needs_a_profile() {
        let store = Db::open_in_memory().expect("db");
        let e = template(&store).expect_err("blocked");
        assert_eq!(e.kind, ErrorKind::Blocked);
        assert_eq!(e.message, NO_PROFILE_MESSAGE);
        save_profile(&store, &profile(), now()).expect("save");
        assert_eq!(
            template(&store).expect("template").target_mix.core_pct,
            "80"
        );
    }

    #[test]
    fn draft_replace_accept_and_list() {
        let store = Db::open_in_memory().expect("db");
        let v1 = save_draft(&store, &plan(), now()).expect("draft");
        assert_eq!((v1.version, v1.status), (1, PlanVersionStatus::Draft));
        let mut edited = plan();
        edited.title = "Edited".into();
        let v1b = save_draft(&store, &edited, now()).expect("replace");
        assert_eq!(v1b.version, 1, "one draft at a time, replaced in place");
        assert_eq!(v1b.plan.title, "Edited");

        // Saved twice in the same instant: the second save still gets a later timestamp,
        // so accepting what was shown first (v1) is refused.
        assert!(v1b.created_at > v1.created_at);
        let err = accept(&store, 1, &v1.created_at, now()).expect_err("old content");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(
            err.message,
            "Your draft changed. Review it and accept again."
        );
        assert_eq!(
            accept(&store, 1, "yesterday", now())
                .expect_err("bad date")
                .kind,
            ErrorKind::Validation
        );
        assert!(
            accepted_plan(&store).expect("plan").is_none(),
            "nothing accepted"
        );

        let accepted = accept(&store, 1, &v1b.created_at, now()).expect("accept");
        assert_eq!(accepted.status, PlanVersionStatus::Accepted);
        assert!(accepted.accepted_at.is_some());
        assert_eq!(
            accepted_plan(&store).expect("plan").map(|p| p.title),
            Some("Edited".into())
        );

        let mut coach = plan();
        coach.source = PlanInputSource::Coach;
        let v2 = save_draft(&store, &coach, now()).expect("draft 2");
        assert_eq!(v2.version, 2);
        assert_eq!(v2.plan.source, PlanInputSource::Coach);
        accept(&store, 2, &v2.created_at, now()).expect("accept 2");

        let plans = get_plans(&store).expect("plans");
        assert_eq!(plans.accepted.map(|v| v.version), Some(2));
        assert!(plans.draft.is_none());
        let list = list_versions(&store).expect("list");
        let summary: Vec<_> = list.iter().map(|s| (s.version, s.status)).collect();
        assert_eq!(
            summary,
            vec![
                (2, PlanVersionStatus::Accepted),
                (1, PlanVersionStatus::Superseded)
            ]
        );
        let v = serde_json::to_value(&list[1]).expect("ser");
        assert_eq!(v["status"], "superseded");
        assert!(v["acceptedAt"].is_string(), "superseded keeps acceptedAt");
    }

    #[test]
    fn invalid_draft_is_not_saved() {
        let store = Db::open_in_memory().expect("db");
        let mut p = plan();
        p.limits.hard_ceiling_pct = "50".into();
        assert!(save_draft(&store, &p, now()).is_err());
        assert!(list_versions(&store).expect("list").is_empty());
    }

    #[test]
    fn plan_version_serialises_flat_camel_case() {
        let store = Db::open_in_memory().expect("db");
        let v = save_draft(&store, &plan(), now()).expect("draft");
        let json = serde_json::to_value(&v).expect("ser");
        assert_eq!(json["version"], 1);
        assert_eq!(json["status"], "draft");
        assert_eq!(json["targetMix"]["corePct"], "70");
        assert_eq!(json["limits"]["hardCeilingPct"], "35");
        assert_eq!(json["reviewEvery"], "quarter");
        assert_eq!(json["wontDo"], serde_json::json!(["margin", "options"]));
        assert_eq!(json["source"], "user");
        assert!(json.get("acceptedAt").is_none());
    }

    #[test]
    fn plan_numbers_read_back_as_decimals() {
        let n = PlanNumbers::from_plan(&plan()).expect("numbers");
        assert_eq!(n.core_pct, dec!(70));
        assert_eq!(n.hard_ceiling_pct, dec!(35));
        assert_eq!(n.drift_band_pct, dec!(5));
    }
}
