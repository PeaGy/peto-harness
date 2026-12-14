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

/// The engine's own replies to commands, in the interface language. Others stay as they are.
pub fn reply(text: &str) -> String {
    const COMPACTED: (&str, &str) = ("Compacted ", " history items (~");
    let known = match text {
        "Plan mode on. Use /plan off to leave." => "Đã vào chế độ lập kế hoạch. Gõ /plan off để ra.",
        "Entering plan mode (applies from the next step). Use /plan off to leave." => {
            "Sẽ lập kế hoạch từ bước tới. Gõ /plan off để ra."
        }
        "Plan mode off." => "Đã ra khỏi chế độ lập kế hoạch.",
        "Leaving plan mode (applies from the next step)." => "Sẽ ra khỏi chế độ lập kế hoạch từ bước tới.",
        "Plan mode entry cancelled." => "Không vào chế độ lập kế hoạch nữa.",
        "Plan mode is already inactive." => "Đang không ở chế độ lập kế hoạch.",
        "No compactable history yet." => "Hội thoại còn ngắn, chưa có gì để tóm tắt.",
        "Compaction cancelled." => "Đã dừng tóm tắt.",
        "Compaction is unavailable because this process has an active compaction, or the agent is not idle." => {
            "Chưa tóm tắt được vì Peto đang làm việc khác."
        }
        "Compaction could not produce a useful summary. The attempt is recorded in the session log." => {
            "Chưa tạo được bản tóm tắt. Bạn thử lại nhé."
        }
        "No goal to clear." => "Chưa có mục tiêu nào để xóa.",
        "Goal cleared." => "Đã xóa mục tiêu.",
        _ => match text.strip_prefix(COMPACTED.0).and_then(|rest| rest.split_once(COMPACTED.1)) {
            Some((count, _)) if !english() => return format!("Đã tóm tắt {count} mục cũ của hội thoại."),
            _ => return text.into(),
        },
    };
    if english() { text.into() } else { known.into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_replies_are_translated_when_known() {
        assert_eq!(reply("Plan mode off."), "Đã ra khỏi chế độ lập kế hoạch.");
        assert_eq!(reply("Compacted 12 history items (~3400 tokens)."), "Đã tóm tắt 12 mục cũ của hội thoại.");
        assert_eq!(reply("Something new"), "Something new");
    }

    #[test]
    fn groups_thousands() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1_234_567), "1.234.567");
    }
}
