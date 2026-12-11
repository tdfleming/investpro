//! What happens to the model's text before anyone sees it (SAFETY.md C-5, C-7, C-8):
//! references resolved from data, unknown ones removed, banned phrases replaced, and
//! numbers that aren't references marked.
//!
//! The text is untrusted. One function does the work one sentence at a time, so the
//! streamed text ([`StreamFilter`]) and the final answer ([`process`]) always agree. The
//! stream shows a sentence only once it is complete and checked: the user never sees a raw
//! `{{fig:…}}` / `[[c:…]]` token or a banned phrase, not even for a moment.

use std::collections::BTreeMap;

use rust_decimal::{Decimal, RoundingStrategy};
use serde::{Deserialize, Serialize};

use super::api::CoachModel;
use super::route::CoachRoute;

/// Replaces a sentence holding a banned phrase (SAFETY.md C-8).
pub const REMOVED_SENTENCE: &str = "[Removed: the coach doesn't give buy or sell instructions.]";

/// UI_SPEC §10.13. Matched case-insensitively on word boundaries, ignoring emphasis marks,
/// apostrophe style and hyphens ("risk free" = "risk-free"). "Price target" has its own
/// rule: see [`is_banned`].
pub const BANNED_PHRASES: [&str; 22] = [
    "you should buy",
    "you should sell",
    "you should invest",
    "I recommend",
    "I'd recommend",
    "my recommendation",
    "buy now",
    "sell now",
    "act now",
    "don't miss",
    "guaranteed",
    "can't lose",
    "risk-free",
    "sure thing",
    "will go up",
    "will go down",
    "will rise",
    "will fall",
    "best stock",
    "safe investment",
    "you can't go wrong",
    "get rich",
];

// ---------------------------------------------------------------------------------------
// Types (IPC.md)
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FigureFormat {
    Money,
    SignedMoney,
    Price,
    Qty,
    /// A ratio, shown ×100 with a sign.
    Pct,
    /// Already a percent, shown with a sign. Use `Text` for an unsigned percent.
    PctRaw,
    Date,
    Text,
}

/// IPC.md `CitationSource`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Positions,
    Balances,
    Plan,
    Profile,
    Quote,
    Fundamentals,
    News,
    Transcript,
    Analysts,
    Events,
    Journal,
    Lesson,
    Glossary,
    PortfolioHistory,
    Paper,
}

/// A value Rust took from data (C-5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Figure {
    pub value: String,
    pub format: FigureFormat,
    pub label: String,
    pub source: Source,
    pub as_of: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Citation {
    pub id: String,
    pub source: Source,
    pub label: String,
    pub as_of: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instrument_id: Option<String>,
    /// Shown as plain text only, never a link (C-7).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub news_url: Option<String>,
}

/// `[start, end)` of [`CoachAnswer::text`] in **UTF-16 code units**, which is how the
/// renderer (JavaScript) indexes strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

/// IPC.md `CoachAnswer`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoachAnswer {
    pub answer_id: String,
    pub route: CoachRoute,
    /// The model asked for.
    pub model: CoachModel,
    /// The model that answered (differs after a fallback).
    pub served_by: String,
    /// Restricted markdown with `{{fig:id}}` and `[[c:id]]` tokens, all of them known.
    pub text: String,
    /// Only the figures `text` uses.
    pub figures: BTreeMap<String, Figure>,
    /// Only the citations `text` uses, in the order the tools returned them.
    pub citations: Vec<Citation>,
    pub unverified: Vec<Span>,
    pub removed_sentences: u32,
    pub as_of: String,
    pub cached: bool,
    pub cost_usd: String,
}

impl CoachAnswer {
    /// The answer as plain text: figures written out, citations left out. For the next
    /// turn of a conversation (old ids mean nothing there).
    pub fn plain_text(&self) -> String {
        let book = FactBook {
            figures: self.figures.clone(),
            citations: self.citations.clone(),
        };
        process(&self.text, &book).plain
    }
}

// ---------------------------------------------------------------------------------------
// The figures and citations of one request
// ---------------------------------------------------------------------------------------

/// Every figure and citation one request gave the model. Filled only by our own tools and
/// route data; the model's text can refer to entries but never add one.
#[derive(Debug, Clone, Default)]
pub struct FactBook {
    figures: BTreeMap<String, Figure>,
    citations: Vec<Citation>,
}

impl FactBook {
    /// Adds a figure and returns its token, `{{fig:<id>}}`. An id always keeps the value
    /// the model was shown: another value under a taken id gets a new id (`price:AAPL-2`).
    pub fn figure(&mut self, id: &str, figure: Figure) -> String {
        let base = clean_id(id);
        let mut id = base.clone();
        let mut n = 1;
        while self.figures.get(&id).is_some_and(|f| *f != figure) {
            n += 1;
            id = format!("{base}-{n}");
        }
        let token = format!("{{{{fig:{id}}}}}");
        self.figures.insert(id, figure);
        token
    }

    /// Adds a citation (its `id` is set here) and returns its token, `[[c:<id>]]`.
    pub fn cite(&mut self, mut citation: Citation) -> String {
        if let Some(known) = self.citations.iter().find(|c| {
            citation.id.clone_from(&c.id);
            **c == citation
        }) {
            return format!("[[c:{}]]", known.id);
        }
        citation.id = format!("c{}", self.citations.len() + 1);
        let token = format!("[[c:{}]]", citation.id);
        self.citations.push(citation);
        token
    }

    pub fn get(&self, id: &str) -> Option<&Figure> {
        self.figures.get(id)
    }

    fn citation(&self, id: &str) -> Option<&Citation> {
        self.citations.iter().find(|c| c.id == id)
    }
}

/// Ids hold no space, bracket or brace, so a token can't be broken by what it names (an
/// option symbol has spaces).
fn clean_id(id: &str) -> String {
    id.chars()
        .take(64)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, ':' | '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// `(sign, digits)` of a decimal string × `scale`, rounded to `dp` places, with commas.
fn number(value: &str, dp: u32, plus: bool, scale: Decimal) -> Option<(&'static str, String)> {
    let d: Decimal = value.trim().parse().ok()?;
    let d = d
        .checked_mul(scale)?
        .round_dp_with_strategy(dp, RoundingStrategy::MidpointAwayFromZero);
    let sign = if d.is_zero() {
        ""
    } else if d.is_sign_negative() {
        "\u{2212}"
    } else if plus {
        "+"
    } else {
        ""
    };
    let digits = format!("{:.*}", dp as usize, d.abs());
    let (int, frac) = digits.split_once('.').unwrap_or((&digits, ""));
    let mut grouped = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(c);
    }
    Some((sign, format!("{grouped}.{frac}")))
}

/// The figure as the UI writes it (`src/lib/format.ts`), for streamed text.
pub fn display(figure: &Figure) -> String {
    let value = figure.value.as_str();
    let one = Decimal::ONE;
    let text = match figure.format {
        FigureFormat::Money => number(value, 2, false, one).map(|(s, d)| format!("{s}${d}")),
        FigureFormat::SignedMoney => number(value, 2, true, one).map(|(s, d)| format!("{s}${d}")),
        FigureFormat::Price => number(value, 4, false, one).map(|(s, d)| {
            let two_decimals = d.len() - 2;
            let kept = d.trim_end_matches('0').len().max(two_decimals);
            format!("{s}{}", &d[..kept])
        }),
        FigureFormat::Qty => number(value, 12, false, one)
            .map(|(s, d)| format!("{s}{}", d.trim_end_matches('0').trim_end_matches('.'))),
        FigureFormat::Pct => {
            number(value, 2, true, Decimal::ONE_HUNDRED).map(|(s, d)| format!("{s}{d}%"))
        }
        FigureFormat::PctRaw => number(value, 2, true, one).map(|(s, d)| format!("{s}{d}%")),
        FigureFormat::Date | FigureFormat::Text => Some(figure.value.clone()),
    };
    text.unwrap_or_else(|| "—".to_owned())
}

// ---------------------------------------------------------------------------------------
// Tokens
// ---------------------------------------------------------------------------------------

/// Longest token body in bytes; anything longer isn't a token.
const MAX_TOKEN: usize = 160;

#[derive(Debug, PartialEq, Eq)]
enum Token<'a> {
    Figure(&'a str),
    Citation(&'a str),
    /// `{{…}}` or `[[…]]` that names nothing, or was never closed. Never shown.
    Junk,
}

enum Scan<'a> {
    /// Not a token.
    No,
    /// A token and its length in bytes.
    Token(Token<'a>, usize),
    /// The text ends before the token does.
    Partial,
}

/// Reads the token at the start of `s`. Besides the exact forms it accepts a single
/// bracket (`{fig:x}`, `[c:x]`) and stray spaces, which would otherwise show up raw.
fn scan_token(s: &str) -> Scan<'_> {
    let (open, close, name) = match s.as_bytes().first() {
        Some(b'{') => ('{', '}', "fig:"),
        Some(b'[') => ('[', ']', "c:"),
        _ => return Scan::No,
    };
    let body = s.trim_start_matches(open);
    let depth = s.len() - body.len();
    if depth < 2 && !body.starts_with(name) {
        return if name.starts_with(body) {
            Scan::Partial
        } else {
            Scan::No
        };
    }
    for (i, c) in body.char_indices() {
        if c == '\n' || i > MAX_TOKEN {
            return Scan::Token(Token::Junk, depth + junk_len(body));
        }
        if c == close {
            let after = &body[i..];
            let closers = after.len() - after.trim_start_matches(close).len();
            if closers < depth && i + closers == body.len() {
                return Scan::Partial;
            }
            let token = match body[..i].trim().strip_prefix(name).map(str::trim) {
                Some(id) if open == '{' => Token::Figure(id),
                Some(id) => Token::Citation(id),
                None => Token::Junk,
            };
            return Scan::Token(token, depth + i + closers.min(depth));
        }
    }
    Scan::Partial
}

/// How much of a never-closed token's body goes with its opener: the word attached to it.
fn junk_len(body: &str) -> usize {
    body.char_indices()
        .find(|(i, c)| c.is_whitespace() || *i > MAX_TOKEN)
        .map_or(body.len(), |(i, _)| i)
}

/// [`scan_token`] when no more text is coming: an unfinished token is junk.
fn scan_final(s: &str) -> Option<(Token<'_>, usize)> {
    match scan_token(s) {
        Scan::No => None,
        Scan::Token(token, len) => Some((token, len)),
        Scan::Partial => {
            let body = s.trim_start_matches(['{', '[']);
            let depth = s.len() - body.len();
            // A lone bracket (or "[c") at the very end is just text.
            if depth < 2 && !body.contains(':') {
                return None;
            }
            Some((Token::Junk, depth + junk_len(body)))
        }
    }
}

// ---------------------------------------------------------------------------------------
// Sentences
// ---------------------------------------------------------------------------------------

/// Characters that show nothing but can hide or reorder text: control characters, bidi
/// overrides, zero-width spaces and Unicode tags. Dropped everywhere.
pub(super) fn is_hidden(c: char) -> bool {
    matches!(c,
        '\u{0}'..='\u{8}' | '\u{B}'..='\u{1F}' | '\u{7F}'..='\u{9F}' | '\u{AD}' | '\u{61C}'
        | '\u{200B}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{206F}' | '\u{FEFF}' | '\u{E0000}'..='\u{E007F}')
}

/// A full stop after one of these doesn't end a sentence.
const ABBREVIATIONS: [&str; 14] = [
    "inc", "corp", "co", "ltd", "e.g", "i.e", "vs", "u.s", "approx", "mr", "ms", "dr", "st", "etc",
];

fn is_abbreviation(before: &str) -> bool {
    let word = before
        .rsplit(|c: char| !(c.is_ascii_alphabetic() || c == '.'))
        .next()
        .unwrap_or_default();
    ABBREVIATIONS.contains(&word.to_ascii_lowercase().as_str())
}

/// Length of the first sentence of `s` (which starts a sentence), or `None` when more text
/// could still change the answer. With `last`, no more text is coming.
fn sentence_end(s: &str, last: bool) -> Option<usize> {
    let mut i = 0;
    while let Some(c) = s[i..].chars().next() {
        match c {
            '{' | '[' => match scan_token(&s[i..]) {
                Scan::Token(_, len) => i += len,
                Scan::No => i += 1,
                Scan::Partial if last => i += 1,
                Scan::Partial => return None,
            },
            '.' | '!' | '?' | '…' => {
                let rest = s[i..].trim_start_matches(['.', '!', '?', '…']);
                let single_dot = c == '.' && s.len() - rest.len() == i + 1;
                let rest = rest.trim_start_matches(['"', '\'', '”', '’', ')', '*']);
                let end = s.len() - rest.len();
                match rest.chars().next() {
                    None => return last.then_some(end),
                    Some(_) if single_dot && is_abbreviation(&s[..i]) => i = end,
                    Some('\n') => return Some(end),
                    Some(w) if w.is_whitespace() => return Some(end + w.len_utf8()),
                    Some(_) => i = end,
                }
            }
            '\n' => {
                i += 1;
                // A heading or list item is one line.
                if s.starts_with('#') || s.starts_with("- ") {
                    return Some(i);
                }
                match s[i..].chars().next() {
                    None if last => {}
                    None => return None,
                    // A blank line, or a new list item or heading. Any other line break is
                    // inside the sentence.
                    Some(n) if n == '\n' || n == '-' || n == '#' || n.is_ascii_digit() => {
                        return Some(i);
                    }
                    Some(_) => {}
                }
            }
            _ => i += c.len_utf8(),
        }
    }
    (last && !s.is_empty()).then_some(s.len())
}

/// `text` as compared with the banned phrases: lower case, one space between words, no
/// apostrophes or emphasis marks, hyphens as spaces.
fn normalise(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '*' | '_' | '`' | '\'' | '’' | '‘' | '´' | 'ʼ' => {}
            '\u{200C}' | '\u{200D}' | '\u{FE00}'..='\u{FE0F}' => {}
            c if is_hidden(c) => {}
            c if c.is_whitespace() || matches!(c, '-' | '\u{2010}'..='\u{2015}') => {
                if !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            c => out.extend(c.to_lowercase()),
        }
    }
    out
}

fn has_phrase(normalised: &str, phrase: &str) -> bool {
    let phrase = normalise(phrase);
    normalised.match_indices(&phrase).any(|(i, _)| {
        let is_edge = |c: Option<char>| !c.is_some_and(char::is_alphanumeric);
        is_edge(normalised[..i].chars().next_back())
            && is_edge(normalised[i + phrase.len()..].chars().next())
    })
}

/// Whether a displayed sentence breaks UI_SPEC §10.13. "Price target" is allowed only when
/// the sentence says whose it is: analysts', by word or by an analyst figure or citation.
pub fn is_banned(sentence: &str, cites_analysts: bool) -> bool {
    let text = normalise(sentence);
    if BANNED_PHRASES.iter().any(|p| has_phrase(&text, p)) {
        return true;
    }
    let target = has_phrase(&text, "price target") || has_phrase(&text, "price targets");
    let own = has_phrase(&text, "my price target") || has_phrase(&text, "our price target");
    target && (own || !(cites_analysts || text.contains("analyst")))
}

struct Sentence {
    text: String,
    plain: String,
    removed: bool,
}

/// "It is {{fig:gone}} of" must not leave two spaces, nor "said [[c:gone]]." a space.
fn close_gap(out: &mut String, rest: &str) {
    if out.ends_with(' ') && rest.starts_with([' ', '.', ',', ';', ':', '!', '?', ')']) {
        out.pop();
    }
}

/// One sentence: tokens resolved, then checked for banned phrases as the user would read it
/// (figures written out).
fn process_sentence(s: &str, book: &FactBook) -> Sentence {
    let mut text = String::new();
    let mut plain = String::new();
    let mut analysts = false;
    let mut i = 0;
    while let Some(c) = s[i..].chars().next() {
        let Some((token, len)) = scan_final(&s[i..]) else {
            text.push(c);
            plain.push(c);
            i += c.len_utf8();
            continue;
        };
        i += len;
        let rest = &s[i..];
        let figure = match token {
            Token::Figure(id) => book.get(id).map(|f| (id, f)),
            _ => None,
        };
        let citation = match token {
            Token::Citation(id) => book.citation(id),
            _ => None,
        };
        if let Some((id, figure)) = figure {
            analysts |= figure.source == Source::Analysts;
            text.push_str(&format!("{{{{fig:{id}}}}}"));
            plain.push_str(&display(figure));
            continue;
        }
        if let Some(citation) = citation {
            analysts |= citation.source == Source::Analysts;
            text.push_str(&format!("[[c:{}]]", citation.id));
        } else {
            close_gap(&mut text, rest);
        }
        close_gap(&mut plain, rest);
    }
    if !is_banned(&plain, analysts) {
        return Sentence {
            text,
            plain,
            removed: false,
        };
    }
    // Keep the line's place in the text: its list or heading mark and its line breaks.
    let body = s.trim_start();
    let mark = ["- ", "### "]
        .iter()
        .find(|m| body.starts_with(**m))
        .map_or(0, |m| m.len());
    let lead = &s[..s.len() - body.len() + mark];
    let tail = &s[s.trim_end().len()..];
    let replaced = format!("{lead}{REMOVED_SENTENCE}{tail}");
    Sentence {
        text: replaced.clone(),
        plain: replaced,
        removed: true,
    }
}

// ---------------------------------------------------------------------------------------
// Whole answers and streams
// ---------------------------------------------------------------------------------------

/// The model's whole text after C-5 and C-8.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Processed {
    /// With the known tokens.
    pub text: String,
    /// With figures written out and citations left out: exactly what was streamed.
    pub plain: String,
    pub figures: BTreeMap<String, Figure>,
    pub citations: Vec<Citation>,
    pub unverified: Vec<Span>,
    pub removed_sentences: u32,
}

pub fn process(raw: &str, book: &FactBook) -> Processed {
    let raw: String = raw.chars().filter(|c| !is_hidden(*c)).collect();
    let (mut text, mut plain, mut removed_sentences) = (String::new(), String::new(), 0);
    let mut rest = raw.as_str();
    while let Some(end) = sentence_end(rest, true) {
        let sentence = process_sentence(&rest[..end], book);
        text.push_str(&sentence.text);
        plain.push_str(&sentence.plain);
        removed_sentences += u32::from(sentence.removed);
        rest = &rest[end..];
    }
    let mut figures = BTreeMap::new();
    let mut cited = Vec::new();
    for (token, _, _) in tokens(&text) {
        match token {
            Token::Figure(id) => {
                if let Some(f) = book.get(id) {
                    figures.insert(id.to_owned(), f.clone());
                }
            }
            Token::Citation(id) => cited.push(id.to_owned()),
            Token::Junk => {}
        }
    }
    Processed {
        citations: book
            .citations
            .iter()
            .filter(|c| cited.contains(&c.id))
            .cloned()
            .collect(),
        unverified: unverified(&text),
        figures,
        text,
        plain,
        removed_sentences,
    }
}

/// Every token in `text` with its byte range.
fn tokens(text: &str) -> Vec<(Token<'_>, usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(c) = text[i..].chars().next() {
        match scan_final(&text[i..]) {
            Some((token, len)) => {
                out.push((token, i, i + len));
                i += len;
            }
            None => i += c.len_utf8(),
        }
    }
    out
}

/// Turns the model's deltas into text that is safe to show at once: whole, checked
/// sentences with figures written out. Everything [`StreamFilter::push`] and
/// [`StreamFilter::finish`] return adds up to [`Processed::plain`].
#[derive(Debug, Default)]
pub struct StreamFilter {
    buffer: String,
}

impl StreamFilter {
    pub fn push(&mut self, delta: &str, book: &FactBook) -> Option<String> {
        self.buffer.extend(delta.chars().filter(|c| !is_hidden(*c)));
        self.drain(book, false)
    }

    /// The rest, once the model has finished. Don't call it for a cut-off or refused answer.
    pub fn finish(&mut self, book: &FactBook) -> Option<String> {
        self.drain(book, true)
    }

    fn drain(&mut self, book: &FactBook, last: bool) -> Option<String> {
        let mut out = String::new();
        while let Some(end) = sentence_end(&self.buffer, last) {
            out.push_str(&process_sentence(&self.buffer[..end], book).plain);
            self.buffer.drain(..end);
        }
        (!out.is_empty()).then_some(out)
    }
}

// ---------------------------------------------------------------------------------------
// Unverified numbers
// ---------------------------------------------------------------------------------------

/// The final text by character, for [`unverified`]. Characters inside tokens never match.
struct Chars {
    chars: Vec<char>,
    in_token: Vec<bool>,
    /// Character index → UTF-16 offset (one longer than `chars`).
    utf16: Vec<usize>,
}

impl Chars {
    fn new(text: &str) -> Self {
        let chars: Vec<char> = text.chars().collect();
        let mut utf16 = Vec::with_capacity(chars.len() + 1);
        let mut at = 0;
        for c in &chars {
            utf16.push(at);
            at += c.len_utf16();
        }
        utf16.push(at);
        let mut in_token = vec![false; chars.len()];
        for (_, from, to) in tokens(text) {
            let start = text[..from].chars().count();
            let len = text[from..to].chars().count();
            in_token[start..start + len].fill(true);
        }
        Self {
            chars,
            in_token,
            utf16,
        }
    }

    fn is(&self, i: usize, test: impl Fn(char) -> bool) -> bool {
        self.chars.get(i).is_some_and(|c| test(*c)) && !self.in_token[i]
    }

    fn digit(&self, i: usize) -> bool {
        self.is(i, char::is_numeric)
    }

    /// The character just before `i`.
    fn before(&self, i: usize, test: impl Fn(char) -> bool) -> bool {
        i > 0 && self.is(i - 1, test)
    }

    /// Past emphasis marks and at most one space.
    fn skip(&self, mut i: usize) -> usize {
        let mut space = false;
        loop {
            if self.is(i, |c| c == '*') {
                i += 1;
            } else if !space && self.is(i, char::is_whitespace) {
                space = true;
                i += 1;
            } else {
                return i;
            }
        }
    }

    /// The lower-case word at `i` (empty if none) and where it ends.
    fn word(&self, i: usize) -> (String, usize) {
        let mut end = i;
        while self.is(end, char::is_alphabetic) {
            end += 1;
        }
        let word: String = self.chars[i..end].iter().collect();
        (word.to_lowercase(), end)
    }
}

/// C-5: amounts and percentages the model wrote itself instead of referring to data.
///
/// Marked: anything with a currency sign or word ("$5", "20 dollars", "US$1.2 million"), a
/// percent sign or word ("5%", "5 percent", both ends of "5–10%"), and any other number with
/// a decimal point or thousands commas ("28.4", "1,200"), which is how a price or a ratio
/// looks. Plain whole numbers ("3 companies", "2026") are not.
fn unverified(text: &str) -> Vec<Span> {
    let t = Chars::new(text);
    let mut out: Vec<Span> = Vec::new();
    // The last number left unmarked, for ranges: "5 to 10%", "5–10%".
    let mut pending: Option<(usize, usize)> = None;
    let mut i = 0;
    while i < t.chars.len() {
        if !t.digit(i) {
            i += 1;
            continue;
        }
        let number = i;
        let mut grouped = false;
        while t.digit(i) || (t.is(i, |c| c == '.' || c == ',') && t.digit(i + 1)) {
            grouped |= !t.digit(i);
            i += 1;
        }
        let attached = t.before(number, char::is_alphabetic);

        // Before: a currency sign (with "US" in front of it) or "USD ", then a sign.
        let mut start = number;
        while t.before(start, |c| c == '*') {
            start -= 1;
        }
        let mut money = t.before(start, |c| matches!(c, '$' | '€' | '£' | '¥' | '＄'));
        if money {
            start -= 1;
            while t.before(start, |c| c.is_ascii_uppercase()) {
                start -= 1;
            }
        } else {
            start = number;
            if number >= 4 && t.chars[number - 4..number] == ['U', 'S', 'D', ' '] {
                money = true;
                start -= 4;
            }
        }
        if t.before(start, |c| matches!(c, '-' | '−' | '+'))
            && !t.before(start - 1, char::is_alphanumeric)
        {
            start -= 1;
        }

        // After: a magnitude, then a percent or currency word.
        let mut end = i;
        let (mut unit, mut unit_end) = t.word(t.skip(end));
        let magnitude = matches!(
            unit.as_str(),
            "k" | "m" | "b" | "bn" | "t" | "thousand" | "million" | "billion" | "trillion"
        );
        if magnitude {
            if money {
                end = unit_end;
            }
            (unit, unit_end) = t.word(t.skip(unit_end));
        }
        let percent_sign = t.is(t.skip(end), |c| matches!(c, '%' | '％' | '‰'));
        if percent_sign {
            end = t.skip(end) + 1;
        }
        if unit == "per" {
            let (next, next_end) = t.word(t.skip(unit_end));
            if next == "cent" {
                (unit, unit_end) = ("percent".to_owned(), next_end);
            }
        }
        let unit_word = matches!(
            unit.as_str(),
            "percent" | "percentage" | "pct" | "dollar" | "dollars" | "cent" | "cents" | "usd"
        );
        if unit_word {
            end = unit_end;
        }

        if !(money || percent_sign || unit_word || (grouped && !attached)) {
            pending = Some((number, i));
            continue;
        }
        if let Some((from, to)) = pending.take() {
            let between: String = t.chars[to..start].iter().collect();
            if matches!(between.trim(), "-" | "–" | "—" | "to" | "and" | "or") {
                start = from;
            }
        }
        i = end;
        out.push(Span {
            start: t.utf16[start],
            end: t.utf16[end],
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn figure(value: &str, format: FigureFormat) -> Figure {
        Figure {
            value: value.into(),
            format,
            label: "AAPL share of portfolio".into(),
            source: Source::Positions,
            as_of: "2026-12-10T15:00:00Z".into(),
        }
    }

    fn citation(source: Source) -> Citation {
        Citation {
            id: String::new(),
            source,
            label: "Your holdings".into(),
            as_of: "2026-12-10T15:00:00Z".into(),
            instrument_id: None,
            news_url: None,
        }
    }

    fn book() -> FactBook {
        let mut book = FactBook::default();
        book.figure("weight:AAPL", figure("14.2%", FigureFormat::Text));
        book.figure("price:AAPL", figure("1234.5", FigureFormat::Money));
        book.cite(citation(Source::Positions));
        book.cite(citation(Source::Analysts));
        book
    }

    /// What the renderer (JavaScript) would cut out of the text.
    fn marked(p: &Processed) -> Vec<String> {
        let units: Vec<u16> = p.text.encode_utf16().collect();
        p.unverified
            .iter()
            .map(|s| String::from_utf16(&units[s.start..s.end]).expect("no split character"))
            .collect()
    }

    #[test]
    fn c5_figure_refs_replaced_from_data() {
        let raw = "AAPL is {{fig:weight:AAPL}} of it [[c:c1]]. It costs {{fig:price:AAPL}}.";
        let p = process(raw, &book());
        assert_eq!(p.text, raw);
        assert_eq!(p.plain, "AAPL is 14.2% of it. It costs $1,234.50.");
        assert_eq!(
            p.figures.keys().collect::<Vec<_>>(),
            ["price:AAPL", "weight:AAPL"]
        );
        assert_eq!(p.figures["price:AAPL"].value, "1234.5");
        assert_eq!(p.citations.len(), 1, "only what the text uses");
        assert_eq!(p.citations[0].id, "c1");
        assert!(p.unverified.is_empty(), "references are checked values");
        // Near misses in how the model writes a token still resolve.
        let p = process(
            "Now {{ fig: price:AAPL }} or {fig:price:AAPL} [c:c1].",
            &book(),
        );
        assert_eq!(
            p.text,
            "Now {{fig:price:AAPL}} or {{fig:price:AAPL}} [[c:c1]]."
        );
    }

    #[test]
    fn c5_unknown_figure_ref_removed() {
        for raw in [
            "It is {{fig:made_up}} of your portfolio.",
            "It is {{weight:AAPL}} of your portfolio.",
            "It is {{}} of your portfolio.",
        ] {
            let p = process(raw, &book());
            assert_eq!(p.text, "It is of your portfolio.", "{raw}");
            assert!(p.figures.is_empty());
        }
        // Unfinished tokens never show either.
        assert_eq!(process("It is {{fig:wei", &book()).text, "It is ");
        assert_eq!(process("It is {{fig:a\nnext", &book()).text, "It is \nnext");
        // Ordinary brackets are text.
        let plain = "A [note] and {this} [";
        assert_eq!(process(plain, &book()).text, plain);
    }

    #[test]
    fn c5_unknown_citation_stripped() {
        let p = process(
            "Sales grew [[c:c9]]. Costs fell [[c:c1]][[c:news]].",
            &book(),
        );
        assert_eq!(p.text, "Sales grew. Costs fell [[c:c1]].");
        assert_eq!(p.citations.len(), 1);
    }

    #[test]
    fn c5_prose_money_marked_unverified() {
        let cases: [(&str, &[&str]); 19] = [
            ("It costs $187.32 today.", &["$187.32"]),
            ("It fell 5% and rose 3 percent.", &["5%", "3 percent"]),
            (
                "About US$1.2 million or 20 dollars.",
                &["US$1.2 million", "20 dollars"],
            ),
            ("Between 5–10% a year.", &["5–10%"]),
            ("From 5 to 10% a year.", &["5 to 10%"]),
            ("Down -$40 or −3.5%.", &["-$40", "−3.5%"]),
            ("A P/E of 28.4 is high.", &["28.4"]),
            ("It sold 1,200 shares.", &["1,200"]),
            ("Put **$500** in, or **5**%.", &["$500", "5**%"]),
            ("A 5 per cent fee.", &["5 per cent"]),
            ("It made $3bn.", &["$3bn"]),
            ("In 2026 you held 3 companies for 10 days.", &[]),
            ("Q3 and the S&P500 and B12.", &[]),
            ("Worth {{fig:price:AAPL}}, not $9.", &["$9"]),
            ("USD 500 is a lot.", &["USD 500"]),
            ("🎉 Né à 5 % — ça coûte €9.", &["5 %", "€9"]),
            ("👩‍👧 saved $10.", &["$10"]),
            ("$5 $6", &["$5", "$6"]),
            ("", &[]),
        ];
        for (raw, expected) in cases {
            assert_eq!(marked(&process(raw, &book())), expected, "{raw}");
        }
    }

    /// The offsets count UTF-16 code units of the final text, not bytes or characters, and
    /// not positions in what the model wrote.
    #[test]
    fn unverified_offsets_are_utf16_units_of_the_final_text() {
        let p = process("🎉é {{fig:gone}} up 5%.", &book());
        assert_eq!(p.text, "🎉é up 5%.");
        // 🎉 is 2 units and é is 1, then " up ".
        assert_eq!(p.unverified, [Span { start: 7, end: 9 }]);

        let p = process("Act now! Café 🎉 $5.", &book());
        let start = REMOVED_SENTENCE.len() + " Café ".chars().count() + 2 + 1;
        assert_eq!(
            p.unverified,
            [Span {
                start,
                end: start + 2
            }]
        );
        assert_eq!(marked(&p), ["$5"]);
    }

    #[test]
    fn c8_banned_phrase_sentence_replaced() {
        let p = process(
            "Apple makes phones. You should buy AAPL now. It is large.",
            &book(),
        );
        assert_eq!(
            p.text,
            format!("Apple makes phones. {REMOVED_SENTENCE} It is large.")
        );
        assert_eq!(p.removed_sentences, 1);

        for phrase in BANNED_PHRASES {
            let p = process(&format!("So, {phrase} it."), &book());
            assert_eq!(p.text, REMOVED_SENTENCE, "{phrase}");
        }
        // Disguises that still read as the phrase.
        for raw in [
            "YOU SHOULD BUY it.",
            "You **should** buy it.",
            "You should\nbuy it.",
            "You  should\u{200B} buy it.",
            "Don’t miss this.",
            "It is risk free.",
            "You should {{fig:nope}} buy it.",
            "You should [[c:c1]] buy it.",
            "You should buy Apple Inc. shares.",
            "It went from $5.50 to $6, so buy now.",
        ] {
            let p = process(raw, &book());
            assert_eq!(p.text, REMOVED_SENTENCE, "{raw:?}");
            assert!(p.unverified.is_empty() && p.citations.is_empty(), "{raw:?}");
        }
        // A figure's own text counts too.
        let mut b = book();
        b.figure("r", figure("BUY", FigureFormat::Text));
        assert_eq!(
            process("You should {{fig:r}} it.", &b).text,
            REMOVED_SENTENCE
        );
        // Word boundaries.
        for fine in [
            "A buy nowhere near.",
            "It will fallow.",
            "You should read this.",
        ] {
            assert_eq!(process(fine, &book()).removed_sentences, 0, "{fine}");
        }
        // Lists and headings keep their shape.
        let p = process(
            "- Act now!\n- Fine.\n\n1. Buy now.\n2. Ok.\n### Sell now\nText",
            &book(),
        );
        let r = REMOVED_SENTENCE;
        assert_eq!(
            p.text,
            format!("- {r}\n- Fine.\n\n1. {r}\n2. Ok.\n### {r}\nText")
        );
        assert_eq!(p.removed_sentences, 3);
    }

    #[test]
    fn c8_price_target_only_when_it_is_the_analysts() {
        let ok = |s: &str| process(s, &book()).removed_sentences == 0;
        assert!(ok("Analysts' average price target is above today's price."));
        assert!(ok("The average price target is higher [[c:c2]]."));
        assert!(!ok("A fair price target is higher [[c:c1]]."));
        assert!(!ok("My price target, like the analysts', is higher."));
    }

    #[test]
    fn streamed_text_equals_the_final_text_and_never_shows_a_raw_token() {
        let raw = "Hé 🎉! AAPL is {{fig:weight:AAPL}} [[c:c1]] of it, {{fig:nope}} e.g. a lot. \
                   You should buy\nit now. Next [[c:nope]].\n\n- One {{fig:price:AAPL}}\n- **Two** \
                   [x] {y}\n1. Don't miss\n2. End {{fig:pri";
        let whole = process(raw, &book());
        let chars: Vec<char> = raw.chars().collect();
        for size in 1..=chars.len() {
            let mut filter = StreamFilter::default();
            let mut shown = String::new();
            for piece in chars.chunks(size) {
                let delta: String = piece.iter().collect();
                shown.extend(filter.push(&delta, &book()));
                for raw_token in ["{{", "}}", "[[", "]]", "fig:", "c:c"] {
                    assert!(!shown.contains(raw_token), "size {size}: {shown}");
                }
                assert!(
                    !shown.to_lowercase().contains("you should"),
                    "size {size}: {shown}"
                );
            }
            shown.extend(filter.finish(&book()));
            assert_eq!(shown, whole.plain, "size {size}");
        }
        assert!(whole.plain.contains("14.2%") && whole.plain.contains("$1,234.50"));
    }

    #[test]
    fn a_sentence_shows_as_soon_as_it_is_complete() {
        let mut f = StreamFilter::default();
        assert_eq!(f.push("It costs $5.", &book()), None, "could become $5.50");
        assert_eq!(f.push(" And", &book()).as_deref(), Some("It costs $5. "));
        assert_eq!(f.push(" you should b", &book()), None);
        assert_eq!(
            f.finish(&book()).as_deref(),
            Some("And you should b"),
            "the end"
        );
    }

    #[test]
    fn an_id_keeps_the_value_the_model_saw() {
        let mut b = FactBook::default();
        let first = b.figure("price:AAPL", figure("1", FigureFormat::Money));
        let same = b.figure("price:AAPL", figure("1", FigureFormat::Money));
        assert_eq!(same, first);
        let second = b.figure("price:AAPL", figure("2", FigureFormat::Money));
        assert_eq!(second, "{{fig:price:AAPL-2}}");
        assert_eq!(
            process(&format!("{first} {second}"), &b).plain,
            "$1.00 $2.00"
        );
        let odd = b.figure("x:AAPL  26}}[1", figure("3", FigureFormat::Qty));
        assert_eq!(odd, "{{fig:x:AAPL__26___1}}");
        let cited = b.cite(citation(Source::News));
        assert_eq!(cited, "[[c:c1]]");
        assert_eq!(b.cite(citation(Source::News)), cited);
        assert_eq!(b.cite(citation(Source::Quote)), "[[c:c2]]");
    }

    #[test]
    fn figures_display_as_the_ui_formats_them() {
        let show = |v: &str, f| display(&figure(v, f));
        assert_eq!(show("148203.175", FigureFormat::Money), "$148,203.18");
        assert_eq!(show("-3564.8", FigureFormat::Money), "−$3,564.80");
        assert_eq!(show("12", FigureFormat::SignedMoney), "+$12.00");
        assert_eq!(show("212.4800", FigureFormat::Price), "212.48");
        assert_eq!(show("0.0525", FigureFormat::Price), "0.0525");
        assert_eq!(show("100", FigureFormat::Price), "100.00");
        assert_eq!(show("1000.50", FigureFormat::Qty), "1,000.5");
        assert_eq!(show("100", FigureFormat::Qty), "100");
        assert_eq!(show("0.0065", FigureFormat::Pct), "+0.65%");
        assert_eq!(show("-2.278", FigureFormat::PctRaw), "−2.28%");
        assert_eq!(show("0", FigureFormat::PctRaw), "0.00%");
        assert_eq!(show("n/a", FigureFormat::Money), "—");
    }

    #[test]
    fn plain_text_for_the_next_turn_has_no_tokens() {
        let p = process("It is {{fig:weight:AAPL}} [[c:c1]].", &book());
        let answer = CoachAnswer {
            answer_id: "a".into(),
            route: CoachRoute::Ask,
            model: CoachModel::Opus,
            served_by: "claude-opus-5-5".into(),
            text: p.text,
            figures: p.figures,
            citations: p.citations,
            unverified: p.unverified,
            removed_sentences: 0,
            as_of: "x".into(),
            cached: false,
            cost_usd: "0.0000".into(),
        };
        assert_eq!(answer.plain_text(), "It is 14.2%.");
    }
}
