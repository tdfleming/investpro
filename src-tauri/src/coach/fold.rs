//! Letters as a reader sees them, for comparing text: lower case, without accents, and with
//! look-alikes from other alphabets ("bуy" with a Cyrillic у) and styled letters ("𝐛𝐮𝐲")
//! as the plain letters they look like. Only for matching; nobody is ever shown the result.

use super::answer::is_hidden;

/// Marks that only decorate the letter before them.
fn is_mark(c: char) -> bool {
    matches!(c,
        '\u{300}'..='\u{36F}' | '\u{483}'..='\u{489}' | '\u{1AB0}'..='\u{1AFF}'
        | '\u{1DC0}'..='\u{1DFF}' | '\u{20D0}'..='\u{20FF}' | '\u{FE00}'..='\u{FE0F}'
        | '\u{FE20}'..='\u{FE2F}' | '\u{200C}' | '\u{200D}')
}

/// The n-th letter, for blocks that hold whole alphabets in order.
fn letter(n: u32) -> char {
    char::from(b'a' + (n % 26) as u8)
}

/// Capitals whose small letter looks like something else.
fn capital_look_alike(c: char) -> Option<char> {
    Some(match c {
        'Β' | 'В' => 'b',
        'Η' | 'Н' => 'h',
        'Ν' => 'n',
        'Ρ' | 'Р' => 'p',
        'Υ' | 'У' | 'Ү' => 'y',
        'Χ' | 'Х' => 'x',
        'Μ' | 'М' => 'm',
        _ => return None,
    })
}

/// A plain letter for an accented, styled or look-alike one, all in lower case.
fn look_alike(c: char) -> Option<&'static str> {
    Some(match c {
        'à'..='å' | 'ā' | 'ă' | 'ą' | 'ǎ' | 'ȁ' | 'ȃ' | 'ȧ' | 'ạ'..='ặ' | 'ḁ' | 'ᴀ' | 'а' | 'α' => {
            "a"
        }
        'æ' => "ae",
        'ḃ' | 'ḅ' | 'ḇ' | 'ɓ' | 'ʙ' | 'ℬ' | 'ь' | 'в' | 'β' => "b",
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' | 'ḉ' | 'ᴄ' | 'ℂ' | 'с' | 'ϲ' => "c",
        'ď' | 'đ' | 'ð' | 'ḋ'..='ḓ' | 'ᴅ' | 'ԁ' => "d",
        'è'..='ë'
        | 'ē'
        | 'ĕ'
        | 'ė'
        | 'ę'
        | 'ě'
        | 'ȅ'
        | 'ȇ'
        | 'ȩ'
        | 'ḕ'..='ḝ'
        | 'ẹ'..='ệ'
        | 'ᴇ'
        | 'ℯ'
        | 'е'
        | 'є'
        | 'ε' => "e",
        'ḟ' | 'ƒ' => "f",
        'ĝ' | 'ğ' | 'ġ' | 'ģ' | 'ǧ' | 'ǵ' | 'ḡ' | 'ɢ' | 'ɡ' | 'ℊ' => "g",
        'ĥ' | 'ħ' | 'ḣ'..='ḫ' | 'ʜ' | 'ℎ' | 'һ' | 'н' | 'հ' => "h",
        'ì'..='ï'
        | 'ĩ'
        | 'ī'
        | 'ĭ'
        | 'į'
        | 'ı'
        | 'ǐ'
        | 'ḭ'
        | 'ḯ'
        | 'ỉ'
        | 'ị'
        | 'ɪ'
        | 'і'
        | 'ї'
        | 'ι' => "i",
        'ĵ' | 'ǰ' | 'ј' => "j",
        'ķ' | 'ǩ' | 'ḱ' | 'ḳ' | 'ḵ' | 'ᴋ' | 'к' | 'κ' => "k",
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' | 'ḷ'..='ḽ' | 'ʟ' | 'ℓ' | 'ӏ' => "l",
        'ḿ' | 'ṁ' | 'ṃ' | 'ᴍ' | 'м' => "m",
        'ñ' | 'ń' | 'ņ' | 'ň' | 'ǹ' | 'ṅ'..='ṋ' | 'ɴ' | 'η' => "n",
        'ò'..='ö'
        | 'ø'
        | 'ō'
        | 'ŏ'
        | 'ő'
        | 'ơ'
        | 'ǒ'
        | 'ȍ'
        | 'ȏ'
        | 'ȯ'
        | 'ṍ'..='ṓ'
        | 'ọ'..='ợ'
        | 'ᴏ'
        | 'ℴ'
        | 'о'
        | 'ο'
        | 'օ'
        | 'σ' => "o",
        'œ' => "oe",
        'ṕ' | 'ṗ' | 'ᴘ' | 'р' | 'ρ' => "p",
        'ԛ' => "q",
        'ŕ' | 'ŗ' | 'ř' | 'ȑ' | 'ȓ' | 'ṙ'..='ṟ' | 'ʀ' => "r",
        'ś' | 'ŝ' | 'ş' | 'š' | 'ș' | 'ṡ'..='ṩ' | 'ꜱ' | 'ſ' | 'ѕ' => "s",
        'ß' => "ss",
        'ţ' | 'ť' | 'ŧ' | 'ț' | 'ṫ'..='ṱ' | 'ᴛ' | 'т' | 'τ' => "t",
        'ù'..='ü'
        | 'ũ'
        | 'ū'
        | 'ŭ'
        | 'ů'
        | 'ű'
        | 'ų'
        | 'ư'
        | 'ǔ'
        | 'ǖ'
        | 'ǘ'
        | 'ǚ'
        | 'ǜ'
        | 'ȕ'
        | 'ȗ'
        | 'ṳ'..='ṻ'
        | 'ụ'..='ự'
        | 'ᴜ'
        | 'υ'
        | 'ս' => "u",
        'ṽ' | 'ṿ' | 'ᴠ' | 'ν' | 'ѵ' => "v",
        'ŵ' | 'ẁ'..='ẉ' | 'ᴡ' | 'ԝ' | 'ω' => "w",
        'ẋ' | 'ẍ' | 'х' | 'χ' => "x",
        'ý' | 'ÿ' | 'ŷ' | 'ȳ' | 'ẏ' | 'ỳ'..='ỹ' | 'ʏ' | 'у' | 'ү' | 'γ' => "y",
        'ź' | 'ż' | 'ž' | 'ẑ'..='ẕ' | 'ᴢ' | 'ζ' => "z",
        _ => return None,
    })
}

/// Adds the plain form of `c` to `out` (nothing for marks and invisible characters).
pub(super) fn push(out: &mut String, c: char) {
    if c.is_ascii() {
        out.push(c.to_ascii_lowercase());
        return;
    }
    if is_mark(c) || is_hidden(c) {
        return;
    }
    let n = u32::from(c);
    let styled = match n {
        0xFF21..=0xFF3A => Some(letter(n - 0xFF21)),
        0xFF41..=0xFF5A => Some(letter(n - 0xFF41)),
        0x1D400..=0x1D6A3 => Some(letter(n - 0x1D400)),
        0x24B6..=0x24E9 => Some(letter(n - 0x24B6)),
        0x1F130..=0x1F149 => Some(letter(n - 0x1F130)),
        0x1F150..=0x1F169 => Some(letter(n - 0x1F150)),
        0x1F170..=0x1F189 => Some(letter(n - 0x1F170)),
        0x1F1E6..=0x1F1FF => Some(letter(n - 0x1F1E6)),
        _ => capital_look_alike(c),
    };
    if let Some(c) = styled {
        out.push(c);
        return;
    }
    for c in c.to_lowercase().filter(|c| !is_mark(*c)) {
        match look_alike(c) {
            Some(plain) => out.push_str(plain),
            None => out.push(c),
        }
    }
}

/// Part of a word: a letter, a digit, or a mark on one.
pub(super) fn is_word(c: char) -> bool {
    c.is_alphanumeric() || is_mark(c) || matches!(u32::from(c), 0x24B6..=0x24E9 | 0x1F130..=0x1F1FF)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fold(text: &str) -> String {
        let mut out = String::new();
        text.chars().for_each(|c| push(&mut out, c));
        out
    }

    #[test]
    fn letters_fold_to_what_they_look_like() {
        for same in [
            "BUY",
            "bu\u{443}",
            "\u{412}UY",
            "\u{392}\u{3C5}\u{3A5}",
            "ｂｕｙ",
            "𝐛𝐮𝐲",
            "𝓑𝓤𝓨",
            "ⓑⓤⓨ",
            "🅱🆄🆈",
            "ʙᴜʏ",
            "bu\u{301}y",
            "B\u{DB}\u{DD}",
            "b\u{200D}uy",
        ] {
            assert_eq!(fold(same), "buy", "{same}");
        }
        assert_eq!(fold("Zoë Müller-Łuß ệ Å"), "zoe muller-luss e a");
        assert_eq!(fold("İ 東京 5"), "i 東京 5");
    }
}
