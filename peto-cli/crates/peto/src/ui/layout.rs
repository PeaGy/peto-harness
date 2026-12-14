//! Line building blocks: width measurement, wrapping styled spans, and full-width panels.
use ratatui::{
    style::{Color, Style},
    text::{Line, Span},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::theme::{Theme, plain};

pub fn width_of(spans: &[Span]) -> usize {
    spans.iter().map(|span| span.content.width()).sum()
}

/// Cuts text to `width` cells, ending in an ellipsis when something was cut.
pub fn clip(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.into();
    }
    let mut out = String::new();
    let mut used = 0;
    for character in text.chars() {
        let cells = character.width().unwrap_or(0);
        if used + cells + 1 > width {
            break;
        }
        used += cells;
        out.push(character);
    }
    out.push('…');
    out
}

/// Text safe to draw: no control characters, tabs as spaces, colour codes removed.
pub fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\t' => out.push_str("    "),
            '\u{1b}' => {
                // CSI sequences end at the first byte in @..~, OSC at BEL or ST.
                match characters.next() {
                    Some('[') => while characters.next().is_some_and(|next| !('@'..='~').contains(&next)) {},
                    Some(']') => {
                        while let Some(next) = characters.next() {
                            if next == '\u{7}' || (next == '\u{1b}' && characters.next_if_eq(&'\\').is_some()) {
                                break;
                            }
                        }
                    }
                    _ => {}
                }
            }
            '\n' => out.push('\n'),
            _ if character.is_control() => {}
            _ => out.push(character),
        }
    }
    out
}

/// Wraps styled spans at spaces; words longer than the line break anywhere.
pub fn wrap(spans: Vec<Span<'static>>, width: usize) -> Vec<Vec<Span<'static>>> {
    let width = width.max(4);
    let mut lines = vec![];
    let mut line: Vec<(char, Style)> = vec![];
    let mut cells = 0;
    // Position in `line` after the last space, where the line may break.
    let mut breakable = None;
    for span in spans {
        for character in span.content.chars() {
            let size = character.width().unwrap_or(0);
            if cells + size > width {
                if character == ' ' {
                    lines.push(std::mem::take(&mut line));
                    (cells, breakable) = (0, None);
                    continue;
                }
                let rest = line.split_off(breakable.unwrap_or(line.len()));
                lines.push(std::mem::replace(&mut line, rest));
                cells = line.iter().map(|(character, _)| character.width().unwrap_or(0)).sum();
                breakable = None;
            }
            line.push((character, span.style));
            cells += size;
            if character == ' ' {
                breakable = Some(line.len());
            }
        }
    }
    lines.push(line);
    lines.into_iter().map(merge).collect()
}

fn merge(characters: Vec<(char, Style)>) -> Vec<Span<'static>> {
    let mut spans: Vec<Span<'static>> = vec![];
    for (character, style) in characters {
        match spans.last_mut() {
            Some(last) if last.style == style => last.content.to_mut().push(character),
            _ => spans.push(Span::styled(character.to_string(), style)),
        }
    }
    spans
}

/// Wraps plain text of one colour, keeping its line breaks and indentation.
pub fn wrap_plain(text: &str, color: Color, width: usize) -> Vec<Vec<Span<'static>>> {
    text.split('\n').flat_map(|line| wrap(vec![plain(line, color)], width)).collect()
}

/// One full-width panel row: two cells of margin, a coloured bar, padding, then content on the panel background.
pub fn panel_row(spans: Vec<Span<'static>>, bar: Color, background: Color, width: usize) -> Line<'static> {
    let used = width_of(&spans);
    let mut out = vec![Span::raw("  "), Span::styled("┃  ", Style::new().fg(bar).bg(background))];
    out.extend(spans.into_iter().map(|span| {
        let background = span.style.bg.unwrap_or(background);
        Span::styled(span.content, span.style.bg(background))
    }));
    out.push(Span::styled(" ".repeat(width.saturating_sub(used + PANEL_FRAME)), Style::new().bg(background)));
    Line::from(out)
}

/// Cells of a panel row that are not content: margins, bar and padding.
pub const PANEL_FRAME: usize = 7;

/// Text width available inside a panel.
pub fn panel_width(width: usize) -> usize {
    width.saturating_sub(PANEL_FRAME + 1).max(8)
}

/// A removed or added line on its own background across the panel, or an unchanged one without.
pub fn diff_row(sign: char, text: &str, theme: &Theme, width: usize) -> Vec<Span<'static>> {
    let (color, background) = match sign {
        '-' => (theme.removed, theme.removed_bg),
        '+' => (theme.added, theme.added_bg),
        _ => return vec![plain(clip(&format!("{sign} {}", clean(text)), panel_width(width)), theme.muted)],
    };
    let inner = panel_width(width);
    let text = clip(&clean(text), inner.saturating_sub(2));
    let rest = " ".repeat(inner.saturating_sub(text.width() + 2));
    vec![
        Span::styled(format!("{sign} "), Style::new().fg(color).bg(background)),
        Span::styled(text + &rest, Style::new().fg(theme.text).bg(background)),
    ]
}

/// Compares two versions of a passage by line: `-` removed, `+` added, a space for unchanged lines close to a change, and
/// `⋮` where unchanged lines are left out.
pub fn line_diff<'a>(old: &'a str, new: &'a str) -> Vec<(char, &'a str)> {
    const CONTEXT: usize = 2;
    let (old, new): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    if old.len() * new.len() > 4_000_000 {
        return old.into_iter().map(|line| ('-', line)).chain(new.into_iter().map(|line| ('+', line))).collect();
    }
    // Length of the longest common subsequence of every pair of endings.
    let mut common = vec![vec![0u32; new.len() + 1]; old.len() + 1];
    for (at, line) in old.iter().enumerate().rev() {
        for (other, candidate) in new.iter().enumerate().rev() {
            common[at][other] = if line == candidate {
                common[at + 1][other + 1] + 1
            } else {
                common[at + 1][other].max(common[at][other + 1])
            };
        }
    }
    let (mut at, mut other, mut all) = (0, 0, vec![]);
    while at < old.len() || other < new.len() {
        if at < old.len() && other < new.len() && old[at] == new[other] {
            all.push((' ', old[at]));
            (at, other) = (at + 1, other + 1);
        } else if at < old.len() && (other == new.len() || common[at + 1][other] >= common[at][other + 1]) {
            all.push(('-', old[at]));
            at += 1;
        } else {
            all.push(('+', new[other]));
            other += 1;
        }
    }
    let near = |index: usize| {
        let around = index.saturating_sub(CONTEXT)..=(index + CONTEXT).min(all.len() - 1);
        all[around].iter().any(|(sign, _)| *sign != ' ')
    };
    let mut shown = vec![];
    for (index, row) in all.iter().enumerate() {
        if near(index) {
            shown.push(*row);
        } else if shown.last().is_some_and(|(sign, _)| *sign != '⋮') {
            shown.push(('⋮', ""));
        }
    }
    if shown.last().is_some_and(|(sign, _)| *sign == '⋮') {
        shown.pop();
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_diff_marks_only_what_changed() {
        let old = "def a():\n    return 1\n\n\ndef b():\n    return 2";
        let new = "def a():\n    return 1\n\n\ndef b():\n    if x:\n        return 0\n    return 2";
        let expected =
            [(' ', ""), (' ', "def b():"), ('+', "    if x:"), ('+', "        return 0"), (' ', "    return 2")];
        assert_eq!(line_diff(old, new), expected);
        assert_eq!(line_diff("a", "b"), [('-', "a"), ('+', "b")]);
        assert_eq!(line_diff("", "b"), [('+', "b")]);
        let far: Vec<String> = (0..20).map(|line| line.to_string()).collect();
        let (old, new) = (far.join("\n"), far.join("\n").replace("0\n1\n", "x\n1\n").replace("\n19", "\ny"));
        let signs: String = line_diff(&old, &new).into_iter().map(|(sign, _)| sign).collect();
        assert_eq!(signs, "-+  ⋮  -+");
    }

    fn text(lines: Vec<Vec<Span>>) -> Vec<String> {
        lines.iter().map(|line| line.iter().map(|span| span.content.as_ref()).collect()).collect()
    }

    #[test]
    fn wraps_at_spaces_and_keeps_vietnamese_whole() {
        let lines = wrap(vec![plain("một hai ba bốn", Color::White)], 8);
        assert_eq!(text(lines), ["một hai ", "ba bốn"]);
    }

    #[test]
    fn breaks_words_longer_than_the_line() {
        assert_eq!(text(wrap(vec![plain("abcdefghij", Color::White)], 4)), ["abcd", "efgh", "ij"]);
    }

    #[test]
    fn clips_by_cells() {
        assert_eq!(clip("đã sửa tệp", 7), "đã sửa…");
        assert_eq!(clip("ngắn", 7), "ngắn");
    }

    #[test]
    fn removes_terminal_codes_from_tool_output() {
        assert_eq!(clean("\u{1b}[31mđỏ\u{1b}[0m\tx\u{1b}]0;t\u{7}!\r\n"), "đỏ    x!\n");
    }
}
