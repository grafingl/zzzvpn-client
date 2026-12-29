//! Русские названия стран по коду ISO 3166 и флаги в именах серверов.

use std::collections::HashMap;
use std::sync::LazyLock;

use crate::timezone::parse_table;

static NAMES: LazyLock<HashMap<&str, &str>> =
    LazyLock::new(|| parse_table(include_str!("../data/countries.tsv")).collect());

// Longest prefixes first. "Гвинея-Бисау" must not randomly become
// "Гвинея" depending on a HashMap's iteration order.
static PREFIXES: LazyLock<Vec<(&str, String)>> = LazyLock::new(|| {
    let mut list = NAMES.iter().map(|(&code, name)| (code, name.to_lowercase())).collect::<Vec<_>>();
    list.sort_unstable_by_key(|(code, name)| (std::cmp::Reverse(name.len()), *code));
    list
});
pub fn russian_name(code: &str) -> Option<&'static str> {
    NAMES.get(code.to_ascii_uppercase().as_str()).copied()
}

/// A single regional-indicator pair. Only accept codes in the local table.
pub fn flag_code(cluster: &str) -> Option<&'static str> {
    let mut chars = cluster.chars();
    let a = flag_letter(chars.next()?)?;
    let b = flag_letter(chars.next()?)?;
    if chars.next().is_some() {
        return None;
    }
    NAMES.get_key_value(format!("{a}{b}").as_str()).map(|(&code, _)| code)
}
/// A provider flag can be preceded by an emoji, a country code or a city.
/// Never look for codes inside unrelated words.
pub fn code(name: &str) -> Option<&'static str> {
    use unicode_segmentation::UnicodeSegmentation;
    if let Some(cc) = name.graphemes(true).find_map(flag_code) {
        return Some(cc);
    }
    let mut words = name.split(|ch: char| !ch.is_alphanumeric()).filter(|w| !w.is_empty());
    let first = words.next()?;
    let iso = |word: &str| {
        if word.len() != 2 || !word.bytes().all(|b| b.is_ascii_alphabetic()) {
            return None;
        }
        NAMES.get_key_value(word.to_ascii_uppercase().as_str()).map(|(&code, _)| code)
    };
    if let Some(cc) = iso(first) {
        return Some(cc);
    }
    if let Some(cc) = words.filter(|w| w.bytes().all(|ch| ch.is_ascii_uppercase())).find_map(iso) {
        return Some(cc);
    }
    let lower = name.to_lowercase();
    PREFIXES.iter().find_map(|(k, prefix)| {
        lower
            .strip_prefix(prefix)
            .is_some_and(|tail| tail.chars().next().is_none_or(|ch| !ch.is_alphabetic()))
            .then_some(*k)
    })
}
/// Used for search only. Labels are always shown in the original Unicode form.
pub fn flags_to_codes(name: &str) -> String {
    let mut text = String::with_capacity(name.len());
    let mut letters = 0;
    for symbol in name.chars() {
        match flag_letter(symbol) {
            Some(letter) => {
                text.push(letter);
                letters += 1;
                if letters % 2 == 0 {
                    text.push(' ');
                }
            }
            None => {
                letters = 0;
                text.push(symbol);
            }
        }
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn flag_letter(symbol: char) -> Option<char> {
    let index = u32::from(symbol).checked_sub(u32::from('\u{1F1E6}'))?;
    (index < 26).then(|| char::from(b'A' + index as u8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags() {
        assert_eq!(flags_to_codes("🇳🇱 Нидерланды"), "NL Нидерланды");
        assert_eq!(flags_to_codes("🇩🇪🇺🇸x"), "DE US x");
        assert_eq!(flags_to_codes("Без флага ⚡"), "Без флага ⚡");
    }

    #[test]
    fn names() {
        assert_eq!(russian_name("nl"), Some("Нидерланды"));
        assert_eq!(russian_name("US"), Some("США"));
        assert_eq!(russian_name("??"), None);
    }
}

#[test]
fn identify_without_rewriting_provider_labels() {
    for name in [
        "🇩🇪 Frankfurt",
        "DE Frankfurt",
        "[DE] Frankfurt",
        "⚡️ 🇩🇪Frankfurt",
        "Frankfurt · 🇩🇪",
        "Germany | DE",
        "Германия 7",
    ] {
        assert_eq!(code(name), Some("DE"));
    }
    assert_eq!(code("👩🏽‍💻 Тест"), None);
    assert_eq!(code("Гвинея-Бисау · Узел 4"), Some("GW"));
    assert_eq!(code("🇸🇪 Стокгольм 🚀"), Some("SE"));
    assert_eq!(flag_code("🇸"), None);
}
