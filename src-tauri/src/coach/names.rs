//! Cuts account names and numbers out of free text before it is sent (SAFETY.md C-6).
//!
//! A name is found whatever its case, accents, spacing and the order of its parts ("HARWELL,
//! Cory", "coryharwell", "Cory J. Harwell"), but only as whole words: the name "Cash" doesn't
//! touch "cashier". One part of a longer name on its own ("Cory", "Ford") stays, since it is
//! often a company or somebody else.
//!
//! A one-word name is cut out everywhere, unless it is also an ordinary word ("Cash", "Price")
//! or has fewer than four letters ("Li"). Cutting those out would ruin normal sentences, so
//! they go only where the spelling says it is a name: with one capital, in the middle of a
//! sentence, in text the user wrote.

use super::answer::is_hidden;
use super::fold;

pub(super) const REMOVED: &str = "(removed)";
/// Shorter numbers would cut ordinary ones.
const MIN_ID: usize = 4;
/// One-word names with fewer letters than this are treated like ordinary words.
const MIN_LONE: usize = 4;

/// Parts of an account's name that say nothing about who it is.
#[rustfmt::skip]
const GLUE: &[&str] = &[
    "and", "of", "the", "or", "for", "llc", "inc", "ltd", "lp", "llp", "co", "corp", "trust",
    "ira", "roth", "joint", "account", "jr", "sr", "ii", "iii", "iv", "mr", "mrs", "ms", "dr",
];

/// Names that are ordinary words, above all in a text about investing.
#[rustfmt::skip]
const EVERYDAY: &[&str] = &[
    "bank", "banks", "best", "bill", "bills", "bond", "bonds", "bull", "buy", "call", "case",
    "cash", "chance", "chase", "coin", "cost", "cross", "day", "fair", "fall", "fund", "funds",
    "gold", "good", "grant", "green", "growth", "high", "hill", "hold", "hope", "house", "just",
    "king", "lead", "lent", "long", "love", "major", "mark", "market", "marks", "may", "money",
    "moon", "more", "north", "page", "park", "peak", "penny", "power", "price", "prices", "pro",
    "quick", "read", "rice", "rich", "rise", "rose", "sale", "sales", "save", "self", "sell",
    "share", "short", "silver", "small", "south", "spring", "star", "stock", "stone", "street",
    "strong", "summer", "swift", "trade", "true", "value", "way", "ways", "weeks", "west",
    "will", "winter", "wise", "wood", "woods", "young",
];

struct Word {
    start: usize,
    end: usize,
    folded: String,
}

/// Letters and digits; everything else separates.
fn words(text: &str) -> Vec<Word> {
    let mut out: Vec<Word> = Vec::new();
    for (i, c) in text.char_indices().filter(|(_, c)| fold::is_word(*c)) {
        match out.last_mut() {
            Some(w) if w.end == i => w.end += c.len_utf8(),
            _ => out.push(Word {
                start: i,
                end: i + c.len_utf8(),
                folded: String::new(),
            }),
        }
        if let Some(w) = out.last_mut() {
            fold::push(&mut w.folded, c);
        }
    }
    out
}

/// `text` without the names and numbers in `secrets`. `own` says that the user wrote it.
pub(super) fn scrub<'a>(text: &str, secrets: impl Iterator<Item = &'a str>, own: bool) -> String {
    let text: String = text.chars().filter(|c| !is_hidden(*c)).collect();
    let found = words(&text);
    let mut cuts: Vec<(usize, usize)> = Vec::new();
    for secret in secrets {
        let parts: Vec<String> = words(secret).into_iter().map(|w| w.folded).collect();
        if secret.contains(|c: char| c.is_ascii_digit()) {
            numbers(&text, &found, &parts.concat(), &mut cuts);
            continue;
        }
        let telling: Vec<&str> = (parts.iter().map(String::as_str))
            .filter(|p| !GLUE.contains(p))
            .collect();
        match telling[..] {
            [] => {}
            [name] => lone(&text, &found, name, own, &mut cuts),
            _ => whole_names(&text, &found, &telling, &parts, &mut cuts),
        }
    }
    cuts.sort_unstable();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (start, end) in cuts {
        if start >= at {
            out.push_str(&text[at..start]);
            out.push_str(REMOVED);
        }
        // An overlapping cut only makes this one longer.
        at = at.max(end);
    }
    out.push_str(&text[at..]);
    out
}

/// `id` in one word, or in several with one space, hyphen or the like between them.
fn numbers(text: &str, words: &[Word], id: &str, cuts: &mut Vec<(usize, usize)>) {
    if id.chars().count() < MIN_ID {
        return;
    }
    for (i, first) in words.iter().enumerate() {
        let mut rest = id;
        let mut last = first;
        for w in &words[i..] {
            let gap = &text[last.end.min(w.start)..w.start];
            if w.start != first.start && !matches!(gap, " " | "-" | "_" | "/" | ".") {
                break;
            }
            let Some(after) = rest.strip_prefix(w.folded.as_str()) else {
                break;
            };
            (rest, last) = (after, w);
            if rest.is_empty() {
                cuts.push((first.start, last.end));
                break;
            }
        }
    }
}

fn lone(text: &str, words: &[Word], name: &str, own: bool, cuts: &mut Vec<(usize, usize)>) {
    let careful = name.chars().count() < MIN_LONE || EVERYDAY.contains(&name);
    for w in words.iter().filter(|w| w.folded == name) {
        if !careful || (own && is_written_as_a_name(text, w)) {
            cuts.push((w.start, w.end));
        }
    }
}

/// "Cash" in the middle of a sentence; not "cash", "CASH" or "Cash is …".
fn is_written_as_a_name(text: &str, w: &Word) -> bool {
    let mut letters = text[w.start..w.end].chars();
    let one_capital =
        letters.next().is_some_and(char::is_uppercase) && !letters.any(char::is_uppercase);
    let before = text[..w.start].trim_end_matches([' ', '\t', '"', '\'', '“', '‘', '(', '*']);
    one_capital && !before.is_empty() && !before.ends_with(['.', '!', '?', ':', '\n', '-', '•'])
}

/// A run of words made of the name's parts, with at least two different ones (or all).
fn whole_names(
    text: &str,
    words: &[Word],
    telling: &[&str],
    all: &[String],
    cuts: &mut Vec<(usize, usize)>,
) {
    let mut i = 0;
    while i < words.len() {
        let start = i;
        let mut used = vec![false; telling.len()];
        // The last word that belongs to the name.
        let mut last = None;
        while let Some(w) = words.get(i) {
            if i > start && !is_near(&words[i - 1].folded, &text[words[i - 1].end..w.start]) {
                break;
            }
            if is_made_of(&w.folded, telling, &mut used)
                || (last.is_some() && all.contains(&w.folded))
            {
                last = Some(i);
            } else if last.is_none() || !is_initial(&w.folded, telling) {
                break;
            }
            i += 1;
        }
        let count = used.iter().filter(|u| **u).count();
        let long = (telling.iter().zip(&used)).filter(|(p, u)| **u && p.chars().count() > 1);
        if let Some(last) = last
            && (long.count() > 1 || count == telling.len())
        {
            cuts.push((words[start].start, words[last].end));
        }
        i = i.max(start + 1);
    }
}

/// What may stand between `word` and the next part of one name. A full stop and a space end a
/// sentence, except after an initial.
fn is_near(word: &str, gap: &str) -> bool {
    let sentence = gap.starts_with('.') && gap.len() > 1 && word.chars().count() > 2;
    !sentence
        && gap.chars().count() <= 3
        && gap
            .chars()
            .all(|c| c.is_whitespace() || matches!(c, ',' | '.' | '-' | '\'' | '’' | '_' | '&'))
}

/// "J" for "James", or "James" where the account only has "J".
fn is_initial(word: &str, telling: &[&str]) -> bool {
    let first = word.chars().next();
    let lone = word.chars().count() == 1;
    (telling.iter()).any(|p| p.chars().next() == first && (lone || p.chars().count() == 1))
}

/// Whether `word` is one part, or several written together ("coryharwell", "OBrien"). Marks
/// the parts it uses.
fn is_made_of(word: &str, telling: &[&str], used: &mut [bool]) -> bool {
    fn split(rest: &str, telling: &[&str], mine: &mut Vec<usize>) -> bool {
        if rest.is_empty() {
            return true;
        }
        for (i, part) in telling.iter().enumerate() {
            if !mine.contains(&i)
                && let Some(after) = rest.strip_prefix(part)
            {
                mine.push(i);
                if split(after, telling, mine) {
                    return true;
                }
                mine.pop();
            }
        }
        false
    }
    let mut mine = Vec::new();
    if !split(word, telling, &mut mine) {
        return false;
    }
    // Letters alone ("to" from "T. O. Brien") don't make a name.
    if mine.len() > 1 && mine.iter().all(|i| telling[*i].chars().count() == 1) {
        return false;
    }
    for i in mine {
        used[i] = true;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cut(secrets: &[&str], text: &str) -> String {
        scrub(text, secrets.iter().copied(), true)
    }

    #[test]
    fn c6_a_name_is_found_however_it_is_written() {
        for name in ["Cory Harwell", "HARWELL, CORY", "cory  harwell"] {
            for same in [
                "Cory Harwell",
                "cory harwell",
                "CORY HARWELL",
                "Harwell Cory",
                "Harwell, Cory",
                "Cory  Harwell",
                "Cory\u{A0}Harwell",
                "Cory\nHarwell",
                "CoryHarwell",
                "coryharwell",
                "cory.harwell",
                "cory_harwell",
                "Córy Hàrwell",
                "Co\u{301}ry Harwell",
                "C\u{43E}ry Harwell",
                "Co\u{200B}ry Harwell",
                "Cory C. Harwell",
            ] {
                let text = format!("Note by {same}'s friend.");
                assert_eq!(cut(&[name], &text), "Note by (removed)'s friend.", "{name}");
            }
        }
        for (name, text, left) in [
            ("José Núñez", "from Jose Nunez.", "from (removed)."),
            ("Jose Nunez", "from JOSÉ NÚÑEZ.", "from (removed)."),
            (
                "Mary O'Brien",
                "OBrien, Mary and Mary OBrien",
                "(removed) and (removed)",
            ),
            (
                "Cory James Harwell",
                "Cory Harwell, Cory J. Harwell",
                "(removed)",
            ),
            ("Cory J Harwell", "Cory James Harwell!", "(removed)!"),
            ("Anne-Marie Smith", "anne marie smith", "(removed)"),
            (
                "Harwell Family Trust",
                "the Harwell Family Trust",
                "the (removed)",
            ),
            ("J Smith", "by J. Smith", "by (removed)"),
        ] {
            assert_eq!(cut(&[name], text), left, "{name}");
        }
    }

    #[test]
    fn c6_only_whole_words_and_whole_names() {
        for (name, text) in [
            ("Cory Harwell", "Mccory Harwellton and Coryn Harwell-ish"),
            // One part alone may be anybody, or a company.
            ("Cory Ford", "I sold Ford. Cory agreed."),
            ("Casey A Holder", "as a holder of shares"),
            ("Morgan Wells", "Morgan Stanley and Wells Fargo"),
            ("Cash", "The cashier cashed it: Cashmere."),
            ("Harwell", "Harwells and harwellton"),
        ] {
            assert_eq!(cut(&[name], text), text, "{name}");
        }
        assert_eq!(
            cut(&["Harwell"], "harwell, HARWELL"),
            "(removed), (removed)"
        );
    }

    /// A one-word name that is an ordinary word goes only where it is written as a name.
    #[test]
    fn c6_an_everyday_name_does_not_wreck_the_text() {
        for (name, text, left) in [
            (
                "Cash",
                "My cash is low. Cash matters. CASH! Ask Cash about it.",
                "My cash is low. Cash matters. CASH! Ask (removed) about it.",
            ),
            (
                "Price",
                "The price fell. Told Price today.\nPrice: 12",
                "The price fell. Told (removed) today.\nPrice: 12",
            ),
            ("Li", "Met Li at 5, li 6.", "Met (removed) at 5, li 6."),
            ("Cash LLC", "Ask Cash now", "Ask (removed) now"),
        ] {
            assert_eq!(cut(&[name], text), left, "{name}");
        }
        // Headlines capitalise every word, and nobody there knows the user.
        let headline = "Apple Raises Cash Pile";
        assert_eq!(scrub(headline, ["Cash"].into_iter(), false), headline);
        assert_eq!(
            scrub("By Cory Harwell", ["Cory Harwell"].into_iter(), false),
            "By (removed)"
        );
    }

    #[test]
    fn c6_numbers_are_whole_and_may_be_spaced() {
        let ids = ["CS-100200", "19816", "777001", "12"];
        for (text, left) in [
            (
                "19816, 119816, 198160, 19816a",
                "(removed), 119816, 198160, 19816a",
            ),
            (
                "cs-100200 CS100200 cs 100200",
                "(removed) (removed) (removed)",
            ),
            ("777-001 and 777 001", "(removed) and (removed)"),
            ("12 shares", "12 shares"),
            ("$19,816", "$19,816"),
        ] {
            assert_eq!(cut(&ids, text), left);
        }
    }

    #[test]
    fn c6_several_names_give_one_mark_and_no_panic() {
        let names = [
            "Casey Holder Trust",
            "Casey Holder",
            "CHolder",
            "",
            " - ",
            "é",
        ];
        assert_eq!(
            cut(&names, "Casey Holder Trust; CHolder 🎉 é ﬁ"),
            "(removed); (removed) 🎉 é ﬁ"
        );
        assert_eq!(cut(&names, ""), "");
        assert_eq!(cut(&[], "Casey Holder"), "Casey Holder");
    }
}
