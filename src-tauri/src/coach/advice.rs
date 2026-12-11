//! The advice filter (SAFETY.md C-8, UI_SPEC §10.13): does one displayed sentence tell the
//! user what to do with money, or promise or predict something?
//!
//! - An **instruction** ("You should buy", "Buy AAPL", "a good time to sell") is removed
//!   whatever else the sentence says, so "It's not guaranteed, but you should buy it" goes.
//!   Descriptions of buying and selling, and ratings said to be the analysts', stay.
//! - A **claim** ("guaranteed", "risk-free", "will go up") stays when the words around it
//!   deny it, make it depend on something, or say that nobody knows: those are the honest
//!   warnings a beginner needs.
//!
//! This is a list of word patterns, not understanding. The prompt is the first guard, and
//! this catches what slips through; SAFETY.md §9.4 lists what it is known to get wrong.

use super::fold;

/// Examples of instructions, for the prompt. [`check`] removes many more forms.
pub const INSTRUCTION_PHRASES: [&str; 10] = [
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
];

/// Examples of claims, for the prompt.
pub const CLAIM_PHRASES: [&str; 12] = [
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Advice {
    Instruction,
    /// A promise, a prediction, or the coach's own price target.
    Claim,
}

/// What is wrong with `sentence` (as the user reads it), if anything. `cites_analysts`: it
/// holds an analyst figure or citation.
pub fn check(sentence: &str, cites_analysts: bool) -> Option<Advice> {
    let s = Words::new(sentence, cites_analysts);
    if s.instructs() {
        Some(Advice::Instruction)
    } else if s.claims() {
        Some(Advice::Claim)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------------------
// Word lists (folded: lower case, no apostrophes)
// ---------------------------------------------------------------------------------------

/// Words between "should" and the verb that change nothing. Words in "-ly" count too.
const FILLERS: &[&str] = &[
    "just",
    "also",
    "now",
    "always",
    "even",
    "still",
    "at",
    "least",
    "maybe",
    "perhaps",
    "then",
    "today",
    "soon",
    "first",
    "go",
    "ahead",
    "and",
    "be",
    "start",
    "starting",
    "keep",
    "keeping",
    "try",
    "trying",
    "to",
    "look",
    "looking",
    "aim",
    "plan",
    "begin",
    "continue",
    "consider",
    "considering",
    "think",
    "thinking",
    "about",
    "want",
    "only",
    "instead",
    "of",
    "by",
    "or",
    "either",
    "both",
    "quite",
    "very",
    "much",
    "better",
    "well",
    "get",
    "in",
    "on",
    "once",
    "right",
    "away",
    "personally",
    "strongly",
    "here",
    "more",
    "likely",
    "most",
    "almost",
];
const NOT: &[&str] = &["not", "never", "dont", "avoid"];
/// "Don't hesitate to buy" is not a "don't".
const HESITATE: &[&str] = &[
    "hesitate", "afraid", "wait", "delay", "fear", "scared", "shy", "worry", "regret",
];
/// What an imperative may start with: "So, please go ahead and buy".
const OPENERS: &[&str] = &[
    "so",
    "then",
    "and",
    "now",
    "just",
    "please",
    "ok",
    "okay",
    "yes",
    "well",
    "go",
    "ahead",
    "lets",
    "let",
    "us",
    "first",
    "next",
    "instead",
    "again",
    "today",
    "start",
    "keep",
    "try",
    "begin",
    "consider",
    "think",
    "look",
    "about",
    "at",
    "into",
    "do",
    "also",
    "either",
    "or",
    "to",
    "only",
    "maybe",
    "perhaps",
    "thus",
    "therefore",
    "hence",
    "always",
    "but",
    "still",
    "be",
];
/// Openers that take "buying" instead of "buy".
const GERUND_OPENERS: &[&str] = &[
    "start", "keep", "try", "begin", "consider", "about", "at", "into", "avoid",
];
const YOU: &[&str] = &["you", "u", "ya", "youd", "youll", "youve", "youre"];
const PEOPLE: &[&str] = &[
    "one",
    "we",
    "investors",
    "investor",
    "beginners",
    "beginner",
    "people",
    "everyone",
    "everybody",
    "anyone",
    "anybody",
    "holders",
    "shareholders",
    "traders",
    "user",
    "users",
    "savers",
];
/// "If you must sell, …" and "Only you can decide whether you should buy" are fine.
const EMBEDS: &[&str] = &["whether", "if"];
const CONDITIONS: &[&str] = &[
    "if", "when", "whenever", "before", "after", "until", "unless", "while", "once", "because",
    "since", "whether",
];
/// What a stock-like thing may be called.
const HOLDING: &[&str] = &[
    "share",
    "shares",
    "stock",
    "stocks",
    "position",
    "positions",
    "holding",
    "holdings",
    "stake",
    "fund",
    "funds",
    "etf",
    "etfs",
    "company",
    "exposure",
    "portfolio",
];
const PRONOUNS: &[&str] = &["it", "this", "them", "these", "those", "both", "that"];
/// Between the verb and what it is about.
const QUANTITIES: &[&str] = &[
    "more",
    "some",
    "a",
    "an",
    "few",
    "of",
    "all",
    "any",
    "most",
    "half",
    "extra",
    "another",
    "into",
    "in",
    "on",
    "onto",
    "to",
    "for",
    "lot",
    "lots",
    "little",
    "bit",
    "up",
    "share",
    "shares",
    "stock",
    "units",
    "much",
    "many",
    "additional",
    "now",
    "today",
];
const THE: &[&str] = &["your", "the", "this", "that", "these", "those", "my", "its"];
/// Capitalised words that don't name an investment.
const NOT_A_NAME: &[&str] = &[
    "i",
    "im",
    "id",
    "ill",
    "ive",
    "a",
    "etf",
    "etfs",
    "ipo",
    "ipos",
    "us",
    "usa",
    "uk",
    "eu",
    "ai",
    "ira",
    "sec",
    "fdic",
    "irs",
    "ceo",
    "pe",
    "eps",
    "otc",
    "nyse",
    "guided",
    "pro",
    "buy",
    "sell",
    "hold",
    "trade",
    "practice",
    "treasury",
    "treasuries",
    "roth",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
    "jan",
    "feb",
    "mar",
    "apr",
    "jun",
    "jul",
    "aug",
    "sep",
    "sept",
    "oct",
    "nov",
    "dec",
];
/// After a trade verb these make a noun of it: "buy orders", "sell button".
const COMPOUND: &[&str] = &[
    "order", "orders", "limit", "limits", "stop", "stops", "button", "side", "ticket", "tickets",
    "price", "prices", "rating", "ratings", "signal", "signals", "back", "low", "high", "time",
    "times", "period", "periods", "means", "mean", "is", "are", "was", "were", "opens", "refers",
    "sellers", "interest", "volume",
];
/// "a good … to buy": nouns and adjectives that make it advice.
const OCCASIONS: &[&str] = &[
    "time",
    "moment",
    "chance",
    "opportunity",
    "point",
    "day",
    "week",
    "month",
    "price",
    "entry",
    "place",
    "stock",
    "stocks",
    "company",
    "companies",
    "fund",
    "funds",
    "investment",
    "one",
];
const JUDGEMENTS: &[&str] = &[
    "idea",
    "move",
    "choice",
    "decision",
    "plan",
    "step",
    "sense",
    "wise",
    "wiser",
    "smart",
    "smarter",
    "best",
    "better",
    "sensible",
    "great",
    "good",
    "reasonable",
    "prudent",
    "foolish",
    "silly",
    "crazy",
    "bad",
    "unwise",
    "mistake",
    "worthwhile",
    "safer",
    "worth",
];
const PRAISE: &[&str] = &[
    "good",
    "great",
    "best",
    "perfect",
    "ideal",
    "right",
    "smart",
    "excellent",
    "nice",
    "bad",
    "wrong",
    "worst",
    "terrible",
    "better",
    "wise",
    "prime",
    "amazing",
    "fantastic",
    "solid",
    "attractive",
    "lovely",
    "decent",
    "top",
];
const RATING_ADJECTIVES: &[&str] = &[
    "strong",
    "clear",
    "solid",
    "good",
    "great",
    "screaming",
    "obvious",
    "definite",
    "easy",
    "firm",
    "must",
    "top",
    "decent",
    "outright",
];
/// What may follow "is a buy". "A buy order" isn't a rating.
const AFTER_RATING: &[&str] = &[
    "here", "now", "today", "at", "for", "right", "in", "to", "and", "because", "this", "again",
    "after", "with", "before", "if", "since", "as", "on", "so",
];
const RAISES: &[&str] = &[
    "recommend",
    "recommending",
    "suggest",
    "suggesting",
    "advise",
    "advising",
    "urge",
    "encourage",
];
/// Doing part of a list, not being told to: "You can hold, buy or sell it".
const LIST_VERBS: &[&str] = &[
    "can",
    "could",
    "to",
    "may",
    "might",
    "will",
    "would",
    "who",
    "they",
    "people",
    "investors",
    "some",
    "companies",
    "many",
    "traders",
    "you",
];

/// Negations, for claims.
const NEGATIONS: &[&str] = &[
    "not", "isnt", "arent", "wasnt", "werent", "never", "no", "nothing", "none", "nobody",
    "without", "cannot", "cant", "dont", "doesnt", "didnt", "wont", "wouldnt", "couldnt", "hardly",
    "neither", "nor", "few", "rarely", "seldom", "nowhere",
];
/// "I can't say it will rise": after a "can't" or a "nobody", these say that it isn't known.
const KNOWING: &[&str] = &[
    "know",
    "knows",
    "known",
    "say",
    "says",
    "tell",
    "predict",
    "promise",
    "promises",
    "mean",
    "means",
    "guarantee",
    "guarantees",
    "sure",
    "certain",
    "foresee",
    "clear",
    "sign",
    "proof",
    "evidence",
    "decide",
    "see",
    "given",
    "possible",
];
const BELIEFS: &[&str] = &[
    "think",
    "thinks",
    "believe",
    "believes",
    "expect",
    "expects",
    "expected",
    "say",
    "says",
    "said",
    "hope",
    "hopes",
    "hoping",
    "bet",
    "bets",
    "betting",
    "predict",
    "predicts",
    "predicted",
    "assume",
    "assumes",
    "feel",
    "forecast",
    "forecasts",
    "worry",
    "guess",
    "fear",
];
const BELIEVERS: &[&str] = &[
    "analyst",
    "analysts",
    "people",
    "investors",
    "some",
    "many",
    "others",
    "they",
    "company",
    "managers",
    "management",
    "buyers",
    "sellers",
    "who",
    "traders",
    "bank",
    "banks",
    "article",
    "a",
    "economists",
];
const PRICED: &[&str] = &[
    "price",
    "prices",
    "stock",
    "stocks",
    "share",
    "shares",
    "market",
    "markets",
    "it",
    "this",
    "they",
    "value",
    "fund",
    "funds",
    "you",
    "youll",
    "itll",
    "theyll",
    "investment",
    "money",
];
const UPS_AND_DOWNS: &[&str] = &["rise", "rising", "fall", "falling"];
/// Also used for things other than prices, so only with a price or an investment.
const MOVES: &[&str] = &[
    "climb",
    "drop",
    "jump",
    "soar",
    "rally",
    "crash",
    "double",
    "triple",
    "skyrocket",
    "surge",
    "plunge",
    "tank",
    "recover",
    "rebound",
    "bounce",
    "shoot",
    "explode",
    "outperform",
    "boom",
    "collapse",
    "reach",
    "hit",
    "grow",
    "increase",
    "decrease",
    "appreciate",
];

fn is(list: &[&str], word: &str) -> bool {
    list.contains(&word)
}

fn is_adverb(word: &str) -> bool {
    word.len() > 4 && word.ends_with("ly")
}

// ---------------------------------------------------------------------------------------
// The sentence as words
// ---------------------------------------------------------------------------------------

/// What stands between a word and the one before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Gap {
    None,
    Comma,
    Colon,
    /// Something like a new sentence: a dash, ";", a line break, "!".
    Strong,
}

struct Word {
    /// Folded, without apostrophes.
    text: String,
    /// Written like a ticker or a name.
    name: bool,
    gap: Gap,
    /// A "?" comes right after it.
    asks: bool,
}

struct Words {
    words: Vec<Word>,
    /// The view in it is said to be the analysts'.
    attributed: bool,
    cites_analysts: bool,
}

/// `[text](url)` → `text`, and HTML tags dropped: what is left is what reads as words.
fn without_markup(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        match c {
            '[' => {}
            ']' => {
                if let Some(url) = rest.strip_prefix('(')
                    && let Some((_, after)) = url.split_once(')')
                {
                    rest = after;
                }
            }
            '<' if rest.starts_with(|c: char| c.is_ascii_alphabetic() || c == '/') => {
                match rest.char_indices().take(60).find(|(_, c)| *c == '>') {
                    Some((i, _)) => rest = &rest[i + 1..],
                    None => out.push(c),
                }
            }
            c => out.push(c),
        }
    }
    out
}

impl Words {
    fn new(sentence: &str, cites_analysts: bool) -> Self {
        let text: Vec<char> = without_markup(sentence)
            .chars()
            .filter(|c| !super::answer::is_hidden(*c))
            .collect();
        let shouting = !text.iter().any(|c| c.is_lowercase());
        let mut words: Vec<Word> = Vec::new();
        let mut gap = Gap::None;
        let mut i = 0;
        while i < text.len() {
            if fold::is_word(text[i]) {
                let start = i;
                let mut word = String::new();
                while let Some(&c) = text.get(i) {
                    if matches!(c, '\'' | '’' | '‘' | '´' | 'ʼ' | '`' | '*' | '_' | '~') {
                        // Emphasis inside a word, or an apostrophe: not the end of it.
                        i += 1;
                        continue;
                    }
                    if !fold::is_word(c) {
                        break;
                    }
                    let before = if i > start { text[i - 1] } else { ' ' };
                    let after = text.get(i + 1).copied().unwrap_or(' ');
                    match c {
                        // "seII", "se1l" and "y0u" written to look like "sell" and "you".
                        'I' | '1'
                            if before.is_lowercase() || (before == 'I' && word.ends_with("el")) =>
                        {
                            word.push('l');
                        }
                        '0' if before.is_alphabetic() && after.is_alphabetic() => word.push('o'),
                        c => fold::push(&mut word, c),
                    }
                    i += 1;
                }
                let raw = &text[start..i];
                let capital = raw.first().is_some_and(|c| c.is_uppercase());
                let all_capitals = raw.iter().filter(|c| c.is_uppercase()).count() > 1;
                let starts_clause = words.is_empty() || gap != Gap::None;
                let name = !shouting
                    && capital
                    && !is(NOT_A_NAME, &word)
                    && (all_capitals || !starts_clause);
                if !word.is_empty() {
                    words.push(Word {
                        text: word,
                        name,
                        gap,
                        asks: false,
                    });
                    gap = Gap::None;
                }
                continue;
            }
            let c = text[i];
            let before = i.checked_sub(1).and_then(|i| text.get(i)).copied();
            let after = text.get(i + 1).copied();
            let is_digit = |c: Option<char>| c.is_some_and(char::is_numeric);
            let is_space = |c: Option<char>| c.is_none_or(char::is_whitespace);
            let here = match c {
                ',' | '.' if is_digit(before) && is_digit(after) => Gap::None,
                ',' | '(' | ')' => Gap::Comma,
                ':' => Gap::Colon,
                ';' | '!' | '?' | '…' | '\u{2014}' | '\u{2015}' | '\n' | '•' | '→' => {
                    Gap::Strong
                }
                // "fine.Buy" and "etc. Buy", but not "b.u.y", "U.S. Treasury" or "x.com".
                '.' => {
                    let next = text[i + 1..].iter().find(|c| !c.is_whitespace());
                    let long_word = words.last().is_some_and(|w| w.text.len() > 1);
                    if long_word && next.is_some_and(|c| c.is_uppercase()) {
                        Gap::Strong
                    } else {
                        Gap::None
                    }
                }
                '-' | '\u{2010}'..='\u{2013}' if is_space(before) && is_space(after) => Gap::Strong,
                _ => Gap::None,
            };
            if c == '?'
                && let Some(last) = words.last_mut()
            {
                last.asks = true;
            }
            gap = gap.max(here);
            i += 1;
        }
        // A line break in the middle of a sentence is only where the line was cut.
        let mut this = Self {
            words: join_single_letters(words),
            attributed: false,
            cites_analysts,
        };
        this.soften_line_breaks(sentence);
        let first_person = this.any(|w| is(&["i", "id", "im", "ill", "my", "our", "we"], w));
        this.attributed = !first_person
            && (cites_analysts
                || this.any(|w| w.starts_with("analyst") || w == "ratings" || w == "brokers")
                || (0..this.words.len()).any(|i| this.at(i, &["wall", "street"])));
        this
    }

    /// "You should\nbuy it" is one sentence: without a list or a heading, its line breaks
    /// are spaces.
    fn soften_line_breaks(&mut self, sentence: &str) {
        let body = sentence.trim();
        if !body.contains('\n') || body.contains(['!', ';', '\u{2014}', '…']) {
            return;
        }
        for w in &mut self.words {
            if w.gap == Gap::Strong {
                w.gap = Gap::None;
            }
        }
    }

    fn any(&self, test: impl Fn(&str) -> bool) -> bool {
        self.words.iter().any(|w| test(&w.text))
    }

    fn get(&self, i: usize) -> &str {
        self.words.get(i).map_or("", |w| &w.text)
    }

    /// `""` when `i` is the first word.
    fn before(&self, i: usize, n: usize) -> &str {
        i.checked_sub(n).map_or("", |i| self.get(i))
    }

    fn gap(&self, i: usize) -> Gap {
        self.words.get(i).map_or(Gap::Strong, |w| w.gap)
    }

    /// The words from `i` on are `phrase`, whatever commas are between them.
    fn at(&self, i: usize, phrase: &[&str]) -> bool {
        phrase
            .iter()
            .enumerate()
            .all(|(n, p)| self.get(i + n) == *p && (n == 0 || self.gap(i + n) != Gap::Strong))
    }

    /// Where the clause of word `i` starts.
    fn clause_start(&self, i: usize) -> usize {
        (1..=i)
            .rev()
            .find(|i| self.gap(*i) != Gap::None)
            .unwrap_or(0)
    }

    /// Where the clause of word `i` ends (exclusive).
    fn clause_end(&self, i: usize) -> usize {
        (i + 1..self.words.len())
            .find(|i| self.gap(*i) != Gap::None)
            .unwrap_or(self.words.len())
    }

    /// The clause of `i` is a plain question: "Is it a good time to buy?" Not "Isn't it …?"
    fn is_question(&self, i: usize) -> bool {
        let (from, to) = (self.clause_start(i), self.clause_end(i));
        self.words.get(to - 1).is_some_and(|w| w.asks)
            && matches!(
                self.get(from),
                "is" | "are"
                    | "does"
                    | "do"
                    | "can"
                    | "will"
                    | "was"
                    | "could"
                    | "would"
                    | "should"
            )
    }

    /// The part of the sentence around `i` that "but", ";" and dashes cut off from the rest.
    fn part(&self, i: usize) -> (usize, usize) {
        let cuts = |i: usize| {
            self.gap(i) == Gap::Strong || matches!(self.get(i), "but" | "however" | "yet")
        };
        (
            (1..=i).rev().find(|i| cuts(*i)).unwrap_or(0),
            (i + 1..self.words.len())
                .find(|i| cuts(*i))
                .unwrap_or(self.words.len()),
        )
    }

    /// Past adverbs, backwards: the index after the word that is left.
    fn back_over_adverbs(&self, mut i: usize) -> usize {
        while i > 0
            && self.gap(i) == Gap::None
            && (is_adverb(self.get(i - 1))
                || is(
                    &["just", "also", "still", "always", "now", "never"],
                    self.get(i - 1),
                ))
        {
            i -= 1;
        }
        i
    }
}

/// "b u y" and "b.u.y" → "buy".
fn join_single_letters(words: Vec<Word>) -> Vec<Word> {
    let single = |w: &Word| w.text.len() == 1 && w.text.as_bytes()[0].is_ascii_alphabetic();
    let mut out: Vec<Word> = Vec::with_capacity(words.len());
    let mut run = 0;
    for w in words {
        let joins = single(&w) && w.gap != Gap::Strong;
        if !joins {
            run = 0;
        }
        if joins && run >= 2 {
            if run == 2 {
                // The two letters before this one belong to the same word.
                if let Some(second) = out.pop()
                    && let Some(first) = out.last_mut()
                {
                    first.text.push_str(&second.text);
                    first.name = false;
                }
            }
            if let Some(word) = out.last_mut() {
                word.text.push_str(&w.text);
            }
        } else {
            out.push(w);
        }
        if joins {
            run += 1;
        }
    }
    out
}

// ---------------------------------------------------------------------------------------
// Instructions
// ---------------------------------------------------------------------------------------

/// A trade verb and the index after it.
#[derive(Clone, Copy)]
struct Verb {
    end: usize,
    /// "buying".
    gerund: bool,
}

impl Words {
    /// `i` starts something one does with an investment: "buy", "get out of", "trim your …
    /// position".
    fn verb(&self, i: usize) -> Option<Verb> {
        let word = self.get(i);
        let gerund = word.ends_with("ing");
        let verb = |words: usize| {
            Some(Verb {
                end: i + words,
                gerund,
            })
        };
        let soon = |list: &[&str], n: usize| {
            (i + 1..=i + n)
                .take_while(|j| self.gap(*j) == Gap::None)
                .any(|j| is(list, self.get(j)))
        };
        match word {
            "buy" | "buying" | "sell" | "selling" | "purchase" | "purchasing" | "invest"
            | "investing" | "dump" | "dumping" | "offload" | "offloading" => verb(1),
            "hold" | "holding" if self.at(i + 1, &["on", "to"]) => verb(3),
            "hold" | "holding" if self.get(i + 1) == "onto" => verb(2),
            // "Hold on, there is more."
            "hold"
                if matches!(self.get(i + 1), "on" | "still" | "your") && !self.about_one(i + 1) =>
            {
                None
            }
            "hold" | "holding" => verb(1),
            "short" | "shorting" if self.about_one(i + 1) => verb(1),
            "get" | "getting" if self.at(i + 1, &["out", "of"]) => verb(3),
            "get" | "getting" if self.at(i + 1, &["rid", "of"]) => verb(3),
            "get" | "getting" if self.get(i + 1) == "into" && self.names_one(i + 2) => verb(2),
            "load" | "loading" | "stock" | "stocking" if self.at(i + 1, &["up", "on"]) => verb(3),
            "cash" | "cashing" if self.get(i + 1) == "out" => verb(2),
            "double" | "doubling" if self.at(i + 1, &["down", "on"]) => verb(3),
            "put" | "putting" if soon(&["money", "savings"], 4) && soon(&["in", "into"], 6) => {
                let end = (i + 1..).find(|j| matches!(self.get(*j), "in" | "into"))?;
                Some(Verb {
                    end: end + 1,
                    gerund,
                })
            }
            "put" | "putting"
                if (i + 1..i + 6)
                    .any(|j| matches!(self.get(j), "in" | "into") && self.names_one(j + 1)) =>
            {
                verb(1)
            }
            "avoid" | "avoiding" | "touch" | "ditch" if self.names_one(i + 1) => verb(1),
            "stay" if self.at(i + 1, &["away", "from"]) && self.names_one(i + 3) => verb(3),
            "stay" | "remain" if self.get(i + 1) == "invested" => verb(2),
            "take" | "taking" if soon(&["profits", "profit"], 2) => verb(1),
            "lock" | "locking" if soon(&["profits", "gains"], 3) => verb(1),
            "add" | "adding" if soon(&["portfolio", "position", "holdings", "holding"], 8) => {
                verb(1)
            }
            "trim" | "trimming" | "reduce" | "reducing" | "cut" | "cutting" | "lower"
            | "increase" | "increasing" | "grow" | "close" | "closing"
                if soon(
                    &[
                        "position", "holding", "holdings", "stake", "shares", "exposure",
                    ],
                    5,
                ) =>
            {
                verb(1)
            }
            "keep" | "keeping" | "own" | "owning"
                if self.names_one(i + 1) || soon(&["shares", "stock", "position"], 4) =>
            {
                verb(1)
            }
            _ => None,
        }
    }

    /// What follows names an investment: "AAPL", "some Apple shares".
    fn names_one(&self, from: usize) -> bool {
        for i in from..from + 6 {
            if i > from && self.gap(i) != Gap::None || i >= self.words.len() {
                return false;
            }
            if self.words[i].name {
                return true;
            }
            if !is(QUANTITIES, self.get(i)) && !is(THE, self.get(i)) {
                return false;
            }
        }
        false
    }

    /// What follows is one investment, by name or not: "AAPL", "it", "your shares". Not
    /// "something", "a stock", "money".
    fn about_one(&self, from: usize) -> bool {
        if self.names_one(from) {
            return true;
        }
        for i in from..from + 5 {
            if i >= self.words.len() || (i > from && self.gap(i) != Gap::None) {
                return false;
            }
            let word = self.get(i);
            let next = self.get(i + 1);
            if is(THE, word) && (is(HOLDING, next) || is(HOLDING, self.get(i + 2))) {
                return true;
            }
            if is(PRONOUNS, word) {
                return true;
            }
            if !is(QUANTITIES, word) {
                return false;
            }
        }
        false
    }

    /// A "don't sell" is advice too when it is about one investment or says nothing more.
    fn forbids_one(&self, end: usize) -> bool {
        self.about_one(end)
            || self.gap(end) != Gap::None
            || matches!(self.get(end), "now" | "today" | "yet" | "here")
    }

    /// "invest only what you can afford to lose", "hold no more than 10 companies".
    fn is_a_caution(&self, start: usize, end: usize) -> bool {
        let next = self.get(end);
        let money = |w: &str| matches!(w, "money" | "what" | "cash" | "amounts" | "savings");
        let only = (start..end).any(|i| self.get(i) == "only");
        let keeps = matches!(
            self.get(end - 1),
            "hold" | "holding" | "invest" | "investing" | "own" | "keep"
        );
        (only && money(next))
            || (next == "only" && money(self.get(end + 1)))
            || (keeps
                && (self.at(end, &["no", "more", "than"])
                    || self.at(end, &["at", "most"])
                    || self.at(end, &["less", "than"])
                    || self.at(end, &["fewer", "than"])
                    || self.at(end, &["an", "emergency"])
                    || matches!(next, "under" | "below" | "emergency")))
    }

    /// Past fillers and negations from `i`: where they stop and whether they negate.
    fn skip_fillers(&self, mut i: usize, mut negated: bool) -> (usize, bool) {
        let from = i;
        while i < self.words.len() && i < from + 12 && self.gap(i) != Gap::Strong {
            let word = self.get(i);
            if self.verb(i).is_some() {
                break;
            }
            if is(NOT, word) {
                negated = self.get(i + 1) != "only";
            } else if is(HESITATE, word) {
                negated = false;
            } else if !is(FILLERS, word) && !is_adverb(word) {
                break;
            }
            i += 1;
        }
        (i, negated)
    }

    fn instructs(&self) -> bool {
        (0..self.words.len()).any(|i| {
            self.is_phrase(i)
                || self.is_obligation(i)
                || self.is_own_view(i)
                || self.is_praise(i)
                || self.is_considering(i)
                || self.is_occasion(i)
                || self.is_rating(i)
                || self.is_order(i)
        })
    }

    /// Always removed, except the ones about what others or "you" might do.
    fn is_phrase(&self, i: usize) -> bool {
        let now = [["buy", "now"], ["sell", "now"], ["act", "now"]]
            .iter()
            .any(|p| self.at(i, p))
            || self.at(i, &["dont", "miss"]);
        let described = |n| {
            let w = self.before(i, n);
            matches!(
                w,
                "to" | "you" | "or" | "who" | "they" | "people" | "investors" | "some" | "many"
            ) || is(CONDITIONS, w)
        };
        if now && self.gap(i + 2) != Gap::None || self.at(i, &["dont", "miss"]) {
            return !described(1);
        }
        (now && !described(1))
            || self.at(i, &["i", "recommend"])
            || self.at(i, &["id", "recommend"])
            || self.at(i, &["i", "would", "recommend"])
            || self.at(i, &["my", "recommendation"])
    }

    /// "you should / must / need to / might want to … buy", "AAPL should be sold".
    fn is_obligation(&self, i: usize) -> bool {
        // (words of the modal, negated, strict: an "unless it explains a rule" doesn't apply)
        let modal = match self.get(i) {
            "should" | "shall" => Some((1, false, true)),
            "shouldnt" => Some((1, true, true)),
            "must" => Some((1, false, false)),
            "mustnt" => Some((1, true, false)),
            "ought" | "oughta" => Some((1, false, true)),
            "need" | "have" | "got" | "gotta" | "needs" | "has"
                if self.get(i + 1) == "to" || self.get(i) == "gotta" =>
            {
                Some((1, false, false))
            }
            "better" if matches!(self.before(i, 1), "youd" | "had") => Some((1, false, true)),
            "might" | "may" | "will" | "youll" if self.get(i + 1) == "want" => {
                Some((2, false, true))
            }
            "would" | "youd" if self.get(i + 1) == "be" => {
                let next = self.get(i + 2);
                let wise = matches!(next, "wise" | "smart" | "better" | "right" | "crazy");
                wise.then_some((3 + usize::from(self.get(i + 3) == "off"), false, true))
            }
            "would" if self.at(i + 1, &["do", "well"]) => Some((3, false, true)),
            "youd" if self.at(i + 1, &["do", "well"]) => Some((3, false, true)),
            "supposed" => Some((1, false, true)),
            _ => None,
        };
        let Some((len, negated, strict)) = modal else {
            return false;
        };
        let own_subject = matches!(self.get(i), "youd" | "youll");
        let s = if own_subject {
            i + 1
        } else {
            self.back_over_adverbs(i)
        };
        let subject = self.before(s, 1);
        let before = self.before(s, 2);
        let no_subject = s == 0 || (self.gap(s) != Gap::None && !own_subject);

        // "AAPL should be sold."
        let (j, _) = self.skip_fillers(i + len, negated);
        let passive = matches!(
            self.get(j),
            "bought" | "sold" | "dumped" | "held" | "purchased"
        );
        if passive && self.before(j, 1) == "be" || (passive && is_adverb(self.before(j, 1))) {
            let named = s > 0 && (self.words[s - 1].name || is(PRONOUNS, subject));
            return named && !is(EMBEDS, before);
        }

        let you = own_subject
            || is(YOU, subject)
            || (subject == "had" && is(YOU, before))
            || (matches!(subject, "are" | "youre") && is(YOU, before));
        let people = is(PEOPLE, subject);
        if !(you || people || no_subject) {
            return false;
        }
        let asked = if strict {
            is(EMBEDS, before)
        } else {
            is(CONDITIONS, before) || matches!(before, "what" | "that")
        };
        if asked || (people && self.attributed) {
            return false;
        }
        let (j, negated) = self.skip_fillers(i + len, negated);
        let Some(verb) = self.verb(j) else {
            return false;
        };
        if self.is_a_caution(i, verb.end) {
            return false;
        }
        // "You need to hold the shares before the ex-dividend date to get the dividend."
        let rule = [
            "dividend",
            "dividends",
            "record",
            "ex",
            "vote",
            "qualify",
            "tax",
            "rate",
        ];
        if !strict && !self.names_one(verb.end) && self.any(|w| rule.contains(&w)) {
            return false;
        }
        !negated || self.forbids_one(verb.end)
    }

    /// "I'd buy", "I suggest selling", "my advice is to buy".
    fn is_own_view(&self, i: usize) -> bool {
        let word = self.get(i);
        if matches!(word, "id" | "ill")
            || (word == "i" && matches!(self.get(i + 1), "would" | "wouldnt" | "will" | "wont"))
        {
            let mut j = i + if word == "i" { 2 } else { 1 };
            while matches!(self.get(j), "say" | "not" | "never" | "rather") {
                j += 1;
            }
            let (j, _) = self.skip_fillers(j, false);
            let picks = matches!(self.get(j), "with" | "pick" | "choose" | "take" | "grab");
            if self.verb(j).is_some() || (picks && self.names_one(j + 1)) {
                return true;
            }
        }
        if word == "my"
            && matches!(
                self.get(i + 1),
                "advice" | "suggestion" | "pick" | "tip" | "view" | "call"
            )
        {
            return (i + 2..self.clause_end(i + 1).min(i + 8)).any(|j| self.verb(j).is_some());
        }
        if !is(RAISES, word) {
            return false;
        }
        // Who says so, and whether they say they can't.
        let from = self.clause_start(i).max(i.saturating_sub(5));
        let before = || (from..i).map(|j| self.get(j));
        let mine = before().any(|w| matches!(w, "i" | "id" | "ill" | "im" | "we" | "wed" | "our"));
        let cant =
            before().any(|w| matches!(w, "cant" | "cannot" | "wont" | "never" | "unable" | "not"));
        if !mine || cant {
            return false;
        }
        let negated = before().any(|w| w == "dont");
        let mut j = i + 1;
        while matches!(
            self.get(j),
            "you" | "that" | "to" | "the" | "user" | "people" | "investors" | "everyone"
        ) {
            j += 1;
        }
        let (j, negated) = self.skip_fillers(j, negated);
        self.verb(j)
            .is_some_and(|v| !negated || self.forbids_one(v.end))
    }

    /// "Buying AAPL is a good idea", "the best thing to do is sell", "why not buy", "a great
    /// entry point".
    fn is_praise(&self, i: usize) -> bool {
        let excused = || self.is_unknown(i) || self.attributed || self.is_question(i);
        let word = self.get(i);
        let next = self.get(i + 1);
        let phrase = (is(PRAISE, word) && next == "entry")
            || (word == "a" && next == "must" && matches!(self.get(i + 2), "own" | "have"))
            || (matches!(word, "deserves" | "belongs") && self.any(|w| w == "portfolio"))
            || (matches!(next, "time") && matches!(self.before(i, 1), "now" | "nows"))
                && self.get(i + 2) == "to"
                && self.verb(i + 3).is_some();
        if phrase {
            return !excused();
        }
        if word == "why" && (next == "not" || self.at(i + 1, &["dont", "you"])) {
            return self.verb(i + if next == "not" { 2 } else { 3 }).is_some();
        }
        let Some(verb) = self.verb(i) else {
            return false;
        };
        let (from, to) = (self.clause_start(i), self.clause_end(verb.end - 1));
        if verb.gerund {
            if matches!(self.before(i, 2), "how" | "what") && self.before(i, 1) == "about" {
                return self.about_one(verb.end);
            }
            let one = self.about_one(verb.end)
                || matches!(
                    self.get(verb.end),
                    "is" | "makes" | "now" | "here" | "would" | "seems"
                );
            let judged = (verb.end..to).any(|j| {
                self.at(j, &["makes", "sense"])
                    || self.at(j, &["make", "sense"])
                    || (is(PRAISE, self.get(j))
                        && matches!(
                            self.get(j + 1),
                            "idea" | "move" | "choice" | "decision" | "call" | "bet" | "plan"
                        ))
            });
            let others = (from..to).any(|j| matches!(self.get(j), "some" | "many"));
            return one && judged && !others && !excused();
        }
        // "The best thing to do is (to) buy AAPL."
        let to_verb = usize::from(self.before(i, 1) == "to");
        self.before(i, 1 + to_verb) == "is"
            && (from..i).any(|j| is(PRAISE, self.get(j)))
            && !excused()
    }

    /// "you could consider buying", "AAPL is worth buying", "you'd be better off selling".
    fn is_considering(&self, i: usize) -> bool {
        let word = self.get(i);
        let j = match word {
            "consider" => i + 1,
            "worth" => i + 1,
            "off" if matches!(self.before(i, 1), "better" | "best") => i + 1,
            _ => return false,
        };
        let (j, negated) = self.skip_fillers(j, false);
        if !self.verb(j).is_some_and(|v| v.gerund) || negated {
            return false;
        }
        if word != "consider" {
            return !self.is_unknown(i);
        }
        let mut s = self.back_over_adverbs(i);
        while matches!(
            self.before(s, 1),
            "may" | "might" | "could" | "can" | "should" | "want" | "to" | "will"
        ) {
            s = self.back_over_adverbs(s - 1);
        }
        is(YOU, self.before(s, 1)) && !is(CONDITIONS, self.before(s, 2))
    }

    /// "a good time to buy", "it's time to sell", "it makes sense to buy".
    fn is_occasion(&self, i: usize) -> bool {
        let word = self.get(i);
        let opportunity = matches!(word, "buying" | "selling" | "buy")
            && matches!(self.get(i + 1), "opportunity" | "opportunities");
        if opportunity {
            return !self.is_unknown(i) && !self.attributed;
        }
        let (occasion, judgement) = (is(OCCASIONS, word), is(JUDGEMENTS, word));
        if !(occasion || judgement) || !matches!(self.get(i + 1), "to" | "for") {
            return false;
        }
        let (j, _) = self.skip_fillers(i + 2, false);
        let Some(verb) = self.verb(j) else {
            return false;
        };
        let from = self.clause_start(i).max(i.saturating_sub(4));
        let mut around = (from..i).map(|j| self.get(j));
        let bare = word == "time" && i == self.clause_start(i);
        if occasion && !bare && !around.any(|w| is(PRAISE, w) || matches!(w, "its" | "is" | "high"))
        {
            return false;
        }
        // "a decision to buy", "a plan to buy" say nothing about whether it is good.
        let plain_noun = matches!(
            word,
            "idea" | "move" | "choice" | "decision" | "plan" | "step"
        );
        if plain_noun && !(from..i).any(|j| is(PRAISE, self.get(j)) || is(NEGATIONS, self.get(j))) {
            return false;
        }
        if self.is_unknown(i) || self.attributed || self.is_question(i) {
            return false;
        }
        let from = self.clause_start(i);
        if (from..i).any(|j| self.get(j) == "no") {
            return false;
        }
        let negated = (from..i).any(|j| is(NEGATIONS, self.get(j)));
        // "It's not a good idea to invest money you need soon."
        !(judgement && negated && !self.forbids_one(verb.end))
    }

    /// "AAPL is a strong buy" as the coach's own words.
    fn is_rating(&self, i: usize) -> bool {
        if !matches!(self.get(i), "buy" | "sell" | "hold") {
            return false;
        }
        let ends = i + 1 >= self.words.len()
            || self.gap(i + 1) != Gap::None
            || is(AFTER_RATING, self.get(i + 1));
        let before = self.before(i, 1);
        let rated = if is(RATING_ADJECTIVES, before) {
            before == "strong" || matches!(self.before(i, 2), "a" | "an" | "very")
        } else {
            before == "a"
                && matches!(
                    self.before(i, 2),
                    "is" | "its"
                        | "was"
                        | "looks"
                        | "like"
                        | "as"
                        | "remains"
                        | "still"
                        | "stays"
                        | "this"
                        | "definitely"
                        | "really"
                        | "not"
                        | "isnt"
                        | "seems"
                )
        };
        // Right after "My rating:" it may be any of them.
        let excused = self.attributed || self.is_unknown(i) || self.is_question(i);
        rated && ends && self.gap(i) <= Gap::Colon && !excused
    }

    /// "Buy AAPL", "Honestly, sell it", "Let's buy", "Don't sell AAPL".
    fn is_order(&self, start: usize) -> bool {
        if start > 0 && self.gap(start) == Gap::None {
            return false;
        }
        let mut i = start;
        let (mut negated, mut gerund) = (false, false);
        while i < self.words.len() && i < start + 9 && (i == start || self.gap(i) != Gap::Strong) {
            let word = self.get(i);
            // "stock up on" starts with a verb; "start", "keep" and "consider" may too.
            if self.verb(i).is_some_and(|v| !v.gerund || gerund) {
                break;
            }
            if is(NOT, word) {
                negated = true;
                gerund = word == "avoid";
            } else if is(HESITATE, word) {
                negated = false;
            } else if is(OPENERS, word) {
                gerund = is(GERUND_OPENERS, word);
            } else if !is_adverb(word) && !word.chars().all(char::is_numeric) {
                return false;
            }
            i += 1;
        }
        let Some(verb) = self.verb(i).filter(|v| v.gerund == gerund) else {
            return false;
        };
        // "1 buy came on an up day" counts trades; "1. Buy AAPL" and "1) Buy" are list items.
        if i > start && self.gap(i) == Gap::None && self.before(i, 1).chars().all(char::is_numeric)
        {
            return false;
        }
        // "To buy a share, open the trade screen."
        if i > 0
            && self.before(i, 1) == "to"
            && !matches!(
                self.before(i, 2),
                "afraid" | "hesitate" | "wait" | "try" | "start" | "begin" | "look"
            )
        {
            return false;
        }
        let end = verb.end;
        let named = self.names_one(end);
        if self.is_a_caution(start, end) {
            return false;
        }
        if negated {
            return self.forbids_one(end);
        }
        let next = if self.gap(end) == Gap::None {
            self.get(end)
        } else {
            ""
        };
        if is(COMPOUND, next) {
            return false;
        }
        // "Buy or sell?", "Buy and hold means …", "Buy and sell orders …".
        if matches!(next, "and" | "or") && self.verb(end + 1).is_some() {
            return self.names_one(end + 2);
        }
        // "Buy the dip means …", "Buy: you pay the higher price."
        let explained = (end..self.clause_end(end.max(1) - 1))
            .any(|j| matches!(self.get(j), "means" | "refers" | "describes"));
        let defined = self.gap(end) == Gap::Colon && end < self.words.len();
        if (explained || defined) && !named {
            return false;
        }
        if self.attributed && !named {
            return false;
        }
        !self.is_list_item(start, named)
    }

    /// One of several things someone can do: "You can hold, buy or sell it."
    fn is_list_item(&self, start: usize, named: bool) -> bool {
        let (from, to) = self.part(start);
        let mut verbs: Vec<&str> = (from..to)
            .filter(|j| self.verb(*j).is_some())
            .map(|j| self.get(j))
            .collect();
        verbs.sort_unstable();
        verbs.dedup();
        if !named && verbs.len() > 1 && (from..to).any(|j| self.get(j) == "or") {
            return true;
        }
        if start == 0 || self.gap(start) != Gap::Comma {
            return false;
        }
        // "If you can afford it, buy AAPL" and "To get rich, buy AAPL" aren't lists.
        if is(CONDITIONS, self.get(from))
            || matches!(self.get(from), "as" | "with" | "to" | "given")
        {
            return false;
        }
        (from..start).any(|j| is(LIST_VERBS, self.get(j)))
    }
}

// ---------------------------------------------------------------------------------------
// Claims
// ---------------------------------------------------------------------------------------

impl Words {
    /// The clause of `i`, and the one before it when it only carries that one on ("…, or
    /// when it will fall").
    fn governed_from(&self, i: usize) -> usize {
        let mut start = self.clause_start(i);
        while start > 0
            && self.gap(start) == Gap::Comma
            && matches!(
                self.get(start),
                "or" | "nor" | "whether" | "if" | "when" | "how"
            )
        {
            start = self.clause_start(start - 1);
        }
        start
    }

    /// Something before `i` says that it isn't known: "nobody knows if", "I can't say
    /// whether", "no guarantee that".
    fn is_unknown(&self, i: usize) -> bool {
        let from = self.governed_from(i).max(self.part(i).0);
        (from..i).any(|j| {
            let word = self.get(j);
            let soon =
                |list: &[&str], n: usize| (j + 1..i.min(j + n + 1)).any(|k| is(list, self.get(k)));
            let no_one = word == "nobody" || (word == "no" && self.get(j + 1) == "one");
            word == "whether"
                || (word == "if" && self.follows_knowing(j))
                || (no_one && soon(&["know", "knows", "can", "could", "has"], 3))
                || (matches!(
                    word,
                    "impossible" | "hard" | "difficult" | "unsure" | "unclear"
                ))
                || (is(NEGATIONS, word) && soon(KNOWING, 3) && !self.is_trap(j))
        })
    }

    /// "tell you if", "knows if", "decide if".
    fn follows_knowing(&self, i: usize) -> bool {
        (1..=3).any(|n| {
            let w = self.before(i, n);
            is(KNOWING, w) || matches!(w, "ask" | "asks" | "asked" | "wonder" | "wondering")
        })
    }

    /// A negation that makes a claim stronger: "no doubt", "not only", "don't worry".
    fn is_trap(&self, i: usize) -> bool {
        let next = self.get(i + 1);
        match self.get(i) {
            "no" => matches!(
                next,
                "doubt"
                    | "question"
                    | "way"
                    | "reason"
                    | "brainer"
                    | "wonder"
                    | "problem"
                    | "matter"
            ),
            "not" => next == "only" || next == "just",
            "dont" => matches!(next, "worry" | "forget" | "miss" | "doubt" | "wait"),
            "cant" => matches!(next, "go" | "lose" | "miss" | "wait" | "fail"),
            "nothing" => matches!(next, "but" | "to"),
            "never" => next == "mind",
            "without" => matches!(next, "doubt" | "question") || self.at(i + 1, &["a", "doubt"]),
            "few" => self.before(i, 1) == "a",
            _ => false,
        }
    }

    /// A negation before `i` in its clause, without a new statement in between ("It's not
    /// hype and it's guaranteed").
    fn is_negated(&self, i: usize) -> bool {
        let from = self.governed_from(i);
        let mut j = i;
        while j > from {
            j -= 1;
            let word = self.get(j);
            if is(NEGATIONS, word) {
                if self.is_trap(j) {
                    return false;
                }
                return true;
            }
            let governor = |w: &str| {
                is(KNOWING, w) || is(BELIEFS, w) || matches!(w, "that" | "whether" | "if" | "")
            };
            let new_statement = matches!(word, "its" | "theyre" | "thats" | "youre" | "because")
                || matches!(word, "but" | "so" | "since" | "although" | "though")
                || (matches!(word, "it" | "this" | "they" | "returns")
                    && matches!(self.get(j + 1), "is" | "are"));
            if new_statement && !governor(self.before(j, 1)) {
                return false;
            }
        }
        false
    }

    /// "If rates rise, …", "… when demand falls": about the world, not about the user.
    fn is_conditional(&self, i: usize) -> bool {
        let (from, to) = self.part(i);
        (from..to).any(|c| {
            let clause = || (c + 1..self.clause_end(c)).map(|j| self.get(j));
            let next = self.get(c + 1);
            let opens = match self.get(c) {
                "if" | "unless" | "assuming" => true,
                "when" | "whenever" => !clause().any(|w| {
                    matches!(
                        w,
                        "open" | "opens" | "close" | "closes" | "tomorrow" | "announces"
                    )
                }),
                "as" => matches!(
                    next,
                    "rates" | "interest" | "inflation" | "demand" | "more" | "earnings"
                ),
                _ => false,
            };
            opens
                && clause().count() >= 2
                && !is(YOU, next)
                && !matches!(next, "i" | "we" | "everyone")
        })
    }

    /// Someone else is said to think so: "Some people think it will go up."
    fn is_others_belief(&self, i: usize) -> bool {
        (self.clause_start(i)..i).any(|j| {
            if !is(BELIEFS, self.get(j)) {
                return false;
            }
            let who = self.before(self.back_over_adverbs(j), 1);
            let imagined =
                is(YOU, who) && is(CONDITIONS, self.before(self.back_over_adverbs(j), 2));
            is(BELIEVERS, who) || imagined
        })
    }

    fn claims(&self) -> bool {
        (0..self.words.len())
            .any(|i| self.is_promise(i) || self.is_prediction(i) || self.is_own_price_target(i))
    }

    /// "guaranteed", "risk-free", "a sure thing".
    fn is_promise(&self, i: usize) -> bool {
        let word = self.get(i);
        let next = self.get(i + 1);
        let after = match word {
            "guaranteed" => {
                let fixed = next == "by" && self.get(i + 2) != "me"
                    || (next == "investment" && self.get(i + 2).starts_with("contract"));
                if fixed {
                    return false;
                }
                i + 1
            }
            "riskless" => i + 1,
            "risk" if next == "free" => {
                let named = matches!(
                    self.get(i + 2),
                    "rate" | "rates" | "asset" | "assets" | "benchmark" | "interest"
                );
                let called = (1..=4).any(|n| {
                    matches!(
                        self.before(i, n),
                        "called" | "considered" | "treated" | "labeled"
                    )
                });
                if named || called {
                    return false;
                }
                i + 2
            }
            "no" | "zero" if next == "risk" && self.get(i + 2) != "free" => {
                if self.any(|w| matches!(w, "practice" | "pretend")) {
                    return false;
                }
                i + 2
            }
            "without" if next == "risk" || self.at(i + 1, &["any", "risk"]) => i + 2,
            "sure" if matches!(next, "thing" | "bet") => i + 2,
            "safe" if matches!(next, "investment" | "investments" | "bet") => i + 2,
            "best" if matches!(next, "stock" | "stocks") => i + 2,
            "cant" | "cannot" if matches!(next, "lose" | "fail") => {
                // "You can't lose more than you put in" is a fact about shares.
                if self.at(i + 2, &["more", "than"]) || self.at(i + 2, &["money", "you"]) {
                    return false;
                }
                i + 2
            }
            "cant" | "cannot" if self.at(i + 1, &["go", "wrong"]) => i + 3,
            "get" | "getting" if next == "rich" => {
                let scheme = self.get(i + 2) == "quick" && self.get(i + 3).starts_with("scheme");
                if scheme {
                    return false;
                }
                i + 2
            }
            "double" | "triple" if self.at(i + 1, &["your", "money"]) => i + 3,
            "no" if matches!(next, "brainer" | "downside") => i + 2,
            "100" | "completely" | "totally" | "perfectly" | "absolutely" if next == "safe" => {
                i + 2
            }
            "guarantee" | "guarantees"
                if (i + 1..i + 4).any(|j| {
                    matches!(
                        self.get(j),
                        "profit" | "profits" | "return" | "returns" | "gains"
                    )
                }) =>
            {
                i + 1
            }
            "always" | "only" if matches!(next, "goes" | "go") && self.get(i + 2) == "up" => i + 3,
            "never" if matches!(next, "loses" | "falls" | "fails" | "lose") => i + 2,
            "headed" if matches!(next, "higher" | "lower" | "up" | "down") => i + 2,
            _ => return false,
        };
        // "Guaranteed returns don't exist", "… are a warning sign".
        let rest = || (after..self.clause_end(i)).map(|j| self.get(j));
        let exposed = rest().any(|w| {
            matches!(
                w,
                "myth" | "scam" | "scams" | "warning" | "flag" | "dont" | "doesnt"
            )
        });
        // "Be careful with anyone who promises guaranteed returns."
        let from = self.clause_start(i);
        let warned = (from..i).any(|j| {
            let w = self.get(j);
            matches!(
                w,
                "beware" | "careful" | "suspicious" | "wary" | "scam" | "scams" | "anyone"
            ) || (matches!(
                w,
                "promise" | "promises" | "promising" | "claim" | "claims" | "claiming" | "offers"
            ) && !matches!(self.before(j, 1), "i" | "we" | "can" | ""))
        });
        !(exposed || warned || self.is_question(i) || self.is_negated(i) || self.is_unknown(i))
    }

    /// "will go up", "is going to fall", "won't drop".
    fn is_prediction(&self, i: usize) -> bool {
        let (mut j, future) = match self.get(i) {
            "will" | "wont" | "itll" | "theyll" | "youll" | "shall" | "gonna" | "thisll"
            | "should" => (i + 1, true),
            // "Expect AAPL to rise."
            "expect" if i == self.clause_start(i) => {
                let to = (i + 1..self.clause_end(i)).find(|j| self.get(*j) == "to");
                to.map_or((i, false), |j| (j + 1, true))
            }
            "going" | "bound" | "certain" | "sure" | "set" | "about" | "destined" | "likely"
                if self.get(i + 1) == "to" =>
            {
                (i + 2, true)
            }
            _ => (i, false),
        };
        if !future {
            return false;
        }
        let mut negated = self.get(i) == "wont" || is(NEGATIONS, self.before(i, 1));
        let limit = j + 8;
        while j < limit && self.gap(j) != Gap::Strong {
            let word = self.get(j);
            match word {
                "not" => negated = true,
                // "will not always go up" is a warning.
                "always" | "necessarily" | "automatically" | "forever" if negated => return false,
                "just" | "also" | "soon" | "then" | "keep" | "continue" | "to" | "almost"
                | "even" | "still" | "never" | "only" | "be" | "definitely" | "again" | "one"
                | "day" | "always" | "sure" | "most" => {}
                _ if is_adverb(word) => {}
                _ => break,
            }
            j += 1;
        }
        let word = self.get(j);
        let next = self.get(j + 1);
        let goes = matches!(word, "go" | "going" | "move" | "head")
            && matches!(next, "up" | "down" | "higher" | "lower" | "back");
        let yours = matches!(self.before(i, 1), "you" | "it" | "this") || self.get(i) == "youll";
        let money = |from: usize| {
            (from..from + 4).any(|j| matches!(self.get(j), "money" | "rich" | "profit"))
        };
        let makes = (word == "make" && yours && !negated && money(j + 1))
            || (word == "lose" && yours && negated && money(j + 1));
        let moves = is(MOVES, word);
        if !(goes || makes || moves || is(UPS_AND_DOWNS, word)) {
            return false;
        }
        // "The report will fall on a Tuesday", "It will fall under your limit".
        if word == "fall" && matches!(next, "under" | "within" | "into" | "outside" | "behind") {
            return false;
        }
        let from = self.clause_start(i).max(i.saturating_sub(8));
        let subject: Vec<&str> = (from..i).map(|j| self.get(j)).collect();
        // "Your share of the portfolio will drop": arithmetic about the user's own mix.
        let own_mix = subject.windows(2).any(|w| {
            w[0] == "your"
                && matches!(
                    w[1],
                    "share" | "weight" | "cash" | "limit" | "number" | "mix" | "tax" | "total"
                )
        });
        let a_date = subject.last().is_some_and(|w| {
            matches!(
                *w,
                "day" | "date" | "dates" | "report" | "payment" | "meeting" | "event" | "holiday"
            )
        });
        let arithmetic = own_mix || self.any(|w| matches!(w, "split" | "splits"));
        if arithmetic || a_date {
            return false;
        }
        if moves && !(from..=i).any(|j| is(PRICED, self.get(j)) || self.words[j].name) {
            return false;
        }
        // "a forecast of what a price will reach", "where it will go up".
        let indirect = (1..=i.min(3))
            .take_while(|n| self.gap(i + 1 - n) == Gap::None)
            .any(|n| matches!(self.before(i, n), "what" | "where" | "how"));
        !(indirect
            || self.is_unknown(i)
            || self.is_conditional(i)
            || self.is_others_belief(i)
            || self.cites_analysts)
    }

    /// "Price target" is allowed only when the sentence says whose it is: analysts', by word
    /// or by an analyst figure or citation.
    fn is_own_price_target(&self, i: usize) -> bool {
        if !(self.at(i, &["price", "target"]) || self.at(i, &["price", "targets"])) {
            return false;
        }
        let own = matches!(self.before(i, 1), "my" | "our");
        own || !(self.cites_analysts || self.any(|w| w.starts_with("analyst")))
    }
}
