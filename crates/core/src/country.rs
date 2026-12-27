//! Русские названия стран по коду ISO 3166 и флаги в именах серверов.

use std::collections::HashMap;
use std::sync::LazyLock;

use crate::timezone::parse_table;

static NAMES: LazyLock<HashMap<&str, &str>> =
    LazyLock::new(|| parse_table(include_str!("../data/countries.tsv")).collect());

pub fn russian_name(code: &str) -> Option<&'static str> {
    NAMES.get(code.to_ascii_uppercase().as_str()).copied()
}

/// Заменяет флаги-эмодзи кодами стран: в шрифтах Windows флагов нет.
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
