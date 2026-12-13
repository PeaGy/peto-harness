//! Syntax colours for fenced code, in the theme's own palette.
use std::{cell::RefCell, str::FromStr, sync::LazyLock};

use ratatui::{
    style::{Color, Modifier, Style},
    text::Span,
};
use syntect::{
    easy::HighlightLines,
    highlighting::{
        Color as Rgb, FontStyle, HighlightState, ScopeSelectors, StyleModifier, Theme as Scopes, ThemeItem,
        ThemeSettings,
    },
    parsing::{ParseState, SyntaxReference, SyntaxSet},
};

use super::theme::{Theme, plain};

/// Longer code stays plain.
const MAX_BYTES: usize = 48 * 1024;

static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

type Rows = Vec<Vec<Span<'static>>>;

/// A block whose complete lines are coloured. A streamed answer is laid out again for every piece of text, so a block that
/// grew continues from its last complete line.
struct Started {
    language: String,
    /// Tells the themes apart.
    text_color: Color,
    /// The complete lines, each with its line break.
    done: String,
    rows: Rows,
    state: (HighlightState, ParseState),
}

/// Blocks of one answer that stay resumable.
const KEPT: usize = 8;

thread_local! {
    static STARTED: RefCell<Vec<Started>> = const { RefCell::new(vec![]) };
}

/// One row per line of `code`; plain text when the language is unknown.
pub fn highlight(code: &str, language: &str, theme: &Theme) -> Rows {
    let Some(syntax) = find(language).filter(|_| code.len() <= MAX_BYTES) else {
        return code.split('\n').map(|line| vec![plain(line, theme.text)]).collect();
    };
    let scopes = scopes(theme);
    STARTED.with_borrow_mut(|started| {
        let known = started.iter().enumerate().filter(|(_, block)| {
            block.language == language && block.text_color == theme.text && code.starts_with(&block.done)
        });
        let known = known.max_by_key(|(_, block)| block.done.len()).map(|(index, _)| index);
        let mut block = match known {
            Some(index) => started.remove(index),
            None => Started {
                language: language.into(),
                text_color: theme.text,
                done: String::new(),
                rows: vec![],
                state: HighlightLines::new(syntax, &scopes).state(),
            },
        };
        let (complete, last) =
            code.rsplit_once('\n').map_or(("", code), |(_, last)| (&code[..code.len() - last.len()], last));
        let mut lines = HighlightLines::from_state(&scopes, block.state.0, block.state.1);
        block
            .rows
            .extend(complete[block.done.len()..].split_inclusive('\n').map(|line| colored(&mut lines, line, theme)));
        block.done = complete.into();
        block.state = lines.state();
        let mut rows = block.rows.clone();
        let mut lines = HighlightLines::from_state(&scopes, block.state.0.clone(), block.state.1.clone());
        rows.push(colored(&mut lines, &format!("{last}\n"), theme));
        if started.len() == KEPT {
            started.remove(0);
        }
        started.push(block);
        rows
    })
}

/// Colours one line, given with its line break.
fn colored(lines: &mut HighlightLines, line: &str, theme: &Theme) -> Vec<Span<'static>> {
    let Ok(parts) = lines.highlight_line(line, &SYNTAXES) else {
        return vec![plain(line.trim_end_matches('\n'), theme.text)];
    };
    let parts = parts.into_iter().map(|(style, text)| (style, text.trim_end_matches('\n')));
    parts.filter(|(_, text)| !text.is_empty()).map(|(style, text)| span(style, text)).collect()
}

fn find(language: &str) -> Option<&'static SyntaxReference> {
    let name = language.trim().to_lowercase();
    let name = match name.as_str() {
        "" | "text" | "txt" | "plain" | "output" => return None,
        "shell" | "console" | "zsh" => "sh",
        "pwsh" => "ps1",
        "jsx" => "tsx",
        "jsonc" | "json5" => "json",
        "c#" => "cs",
        other => other,
    };
    SYNTAXES.find_syntax_by_token(name)
}

fn span(style: syntect::highlighting::Style, text: &str) -> Span<'static> {
    let Rgb { r, g, b, .. } = style.foreground;
    let mut look = Style::new().fg(Color::Rgb(r, g, b));
    if style.font_style.contains(FontStyle::ITALIC) {
        look = look.add_modifier(Modifier::ITALIC);
    }
    Span::styled(text.to_string(), look)
}

fn scopes(theme: &Theme) -> Scopes {
    let rgb = |color| match color {
        Color::Rgb(r, g, b) => Some(Rgb { r, g, b, a: 255 }),
        _ => None,
    };
    let item = |scope: &str, color, font_style| {
        let style = StyleModifier { foreground: rgb(color), background: None, font_style };
        // A selector that does not parse would only lose its colour; the test keeps them valid.
        ThemeItem { scope: ScopeSelectors::from_str(scope).unwrap_or_default(), style }
    };
    let scopes = [
        ("comment, punctuation.definition.comment", theme.muted, Some(FontStyle::ITALIC)),
        ("string, punctuation.definition.string, markup.inline.raw", theme.ok, None),
        ("constant, constant.character.escape, support.constant", theme.warning, None),
        ("keyword, storage, storage.type, keyword.operator.word", theme.accent, None),
        ("keyword.operator, punctuation", theme.text, None),
        ("entity.name.function, support.function, variable.function", theme.info, None),
        ("entity.name.type, entity.name.class, support.type, support.class, entity.name.tag", theme.primary, None),
        ("entity.other.attribute-name, meta.attribute, variable.parameter", theme.warning, None),
        ("markup.inserted", theme.added, None),
        ("markup.deleted", theme.removed, None),
        ("markup.heading", theme.accent, None),
    ];
    Scopes {
        settings: ThemeSettings { foreground: rgb(theme.text), ..ThemeSettings::default() },
        scopes: scopes.into_iter().map(|(scope, color, font)| item(scope, color, font)).collect(),
        ..Scopes::default()
    }
}

#[cfg(test)]
mod tests {
    use super::{super::theme::DARK, *};

    fn color_of(code: &str, language: &str, word: &str) -> Color {
        let rows = highlight(code, language, &DARK);
        let found = rows.iter().flatten().find(|span| span.content.contains(word));
        found.and_then(|span| span.style.fg).unwrap_or_else(|| panic!("{word} in {rows:?}"))
    }

    #[test]
    fn colours_common_languages_and_keeps_the_text() {
        let python = "def tổng(x):\n    # cộng\n    return \"a\" + 1\n";
        assert_eq!(color_of(python, "python", "def"), DARK.accent);
        assert_eq!(color_of(python, "py", "cộng"), DARK.muted);
        assert_eq!(color_of(python, "py", "tổng"), DARK.info);
        assert_eq!(color_of(python, "py", "1"), DARK.warning);
        let rows = highlight(python, "python", &DARK);
        let text: Vec<String> = rows.iter().map(|row| row.iter().map(|span| span.content.as_ref()).collect()).collect();
        assert_eq!(text.join("\n"), python);
    }

    #[test]
    fn knows_the_languages_people_ask_about() {
        let names = "rust ts tsx typescript js jsx json toml yaml powershell pwsh bash sh sql html css go java c cpp c# lua \
                     php ruby kotlin swift diff dockerfile md ini vue svelte dart python";
        let missing: Vec<&str> = names.split_whitespace().filter(|name| find(name).is_none()).collect();
        assert!(missing.is_empty(), "{missing:?}");
    }

    #[test]
    fn a_growing_block_gets_the_same_colours_as_a_finished_one() {
        let code = "/* mở\nvẫn chú thích */\nlet đếm = `a\nb`\nreturn 1\n";
        let grown: Vec<Rows> =
            code.char_indices().map(|(at, letter)| highlight(&code[..at + letter.len_utf8()], "ts", &DARK)).collect();
        STARTED.take();
        assert_eq!(grown.last(), Some(&highlight(code, "ts", &DARK)));
        assert_eq!(color_of(code, "ts", "vẫn"), DARK.muted);
        assert_eq!(color_of(code, "ts", "return"), DARK.accent);
    }

    #[test]
    fn unknown_languages_stay_plain() {
        assert_eq!(highlight("a\nb", "không-có", &DARK), [[plain("a", DARK.text)], [plain("b", DARK.text)]]);
        assert_eq!(highlight("x", "", &DARK).len(), 1);
    }
}
