//! Interface language. Vietnamese is the default; `PETO_LANG=en` selects English.
use std::sync::OnceLock;

static ENGLISH: OnceLock<bool> = OnceLock::new();

fn english() -> bool {
    *ENGLISH.get_or_init(|| std::env::var("PETO_LANG").is_ok_and(|value| value.to_lowercase().starts_with("en")))
}

/// Both texts sit at the call site, so neither language can lose an entry.
pub fn tr(vietnamese: &'static str, english_text: &'static str) -> &'static str {
    if english() { english_text } else { vietnamese }
}

/// Locale tag sent to the engine with account requests.
pub fn tag() -> &'static str {
    tr("vi", "en")
}

/// `1234567` as `1.234.567` (or `1,234,567` in English).
pub fn grouped(number: u64) -> String {
    let digits = number.to_string();
    let separator = if english() { ',' } else { '.' };
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(separator);
        }
        out.push(digit);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_thousands() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1_234_567), "1.234.567");
    }
}
