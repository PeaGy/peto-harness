//! Markdown for the terminal: headings, emphasis, inline code, fenced code, lists, quotes, links and tables.
use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use ratatui::{
    style::{Modifier, Style},
    text::Span,
};
use unicode_width::UnicodeWidthStr;

use super::{
    highlight::highlight,
    layout::{clean, clip, width_of, wrap},
    theme::{Theme, plain},
};

type Row = Vec<Span<'static>>;

struct Writer<'a> {
    theme: &'a Theme,
    width: usize,
    rows: Vec<Row>,
    spans: Row,
    style: Style,
    /// One entry per open list: the next number, or `None` for bullets.
    lists: Vec<Option<u64>>,
    /// Marker waiting for the first line of a list item.
    marker: Option<String>,
    quotes: usize,
    /// Text and language of the open code block.
    code: Option<(String, String)>,
    link: Option<String>,
    table: Option<Table>,
}

#[derive(Default)]
struct Table {
    alignments: Vec<Alignment>,
    rows: Vec<Vec<String>>,
    cell: String,
}

/// Renders Markdown into rows no wider than `width` cells.
pub fn render(text: &str, theme: &Theme, width: usize) -> Vec<Row> {
    let mut writer = Writer {
        theme,
        width: width.max(12),
        rows: vec![],
        spans: vec![],
        style: Style::new().fg(theme.text),
        lists: vec![],
        marker: None,
        quotes: 0,
        code: None,
        link: None,
        table: None,
    };
    let text = clean(text);
    for event in Parser::new_ext(&text, Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH) {
        writer.event(event);
    }
    writer.flush();
    while writer.rows.last().is_some_and(Vec::is_empty) {
        writer.rows.pop();
    }
    writer.rows
}

impl Writer<'_> {
    fn event(&mut self, event: Event) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) => self.text(&text),
            Event::Code(text) => {
                if let Some(table) = &mut self.table {
                    table.cell.push_str(&text);
                } else {
                    self.spans.push(plain(text.to_string(), self.theme.code));
                }
            }
            Event::SoftBreak | Event::HardBreak => match &mut self.table {
                Some(table) => table.cell.push(' '),
                None => self.flush(),
            },
            Event::Rule => {
                self.gap();
                self.rows.push(vec![plain("─".repeat(self.width.min(40)), self.theme.border)]);
                self.rows.push(vec![]);
            }
            Event::Html(text) | Event::InlineHtml(text) => self.text(&text),
            _ => {}
        }
    }

    fn text(&mut self, text: &str) {
        if let Some((code, _)) = &mut self.code {
            code.push_str(text);
        } else if let Some(table) = &mut self.table {
            table.cell.push_str(text);
        } else {
            self.spans.push(Span::styled(text.to_string(), self.style));
        }
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Paragraph if self.marker.is_none() && self.lists.is_empty() => self.gap(),
            Tag::Heading { level, .. } => {
                self.gap();
                let color = if level == HeadingLevel::H1 { self.theme.primary } else { self.theme.accent };
                self.style = Style::new().fg(color).add_modifier(Modifier::BOLD);
            }
            Tag::BlockQuote(_) => {
                self.gap();
                self.quotes += 1;
            }
            Tag::CodeBlock(kind) => {
                self.flush();
                self.gap();
                let language = match &kind {
                    CodeBlockKind::Fenced(words) => words.split([',', ' ']).next().unwrap_or_default().to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                if !language.is_empty() {
                    self.rows.push(self.framed(vec![plain(language.clone(), self.theme.faint)]));
                }
                self.code = Some((String::new(), language));
            }
            Tag::List(first) => {
                self.flush();
                if self.lists.is_empty() {
                    self.gap();
                }
                self.lists.push(first);
            }
            Tag::Item => {
                self.flush();
                self.marker = Some(match self.lists.last_mut() {
                    Some(Some(number)) => {
                        *number += 1;
                        format!("{}. ", *number - 1)
                    }
                    _ => "• ".into(),
                });
            }
            Tag::Emphasis => self.style = self.style.add_modifier(Modifier::ITALIC),
            Tag::Strong => self.style = self.style.add_modifier(Modifier::BOLD),
            Tag::Strikethrough => self.style = self.style.add_modifier(Modifier::CROSSED_OUT),
            Tag::Link { dest_url, .. } => {
                self.link = Some(dest_url.to_string());
                self.style = self.style.fg(self.theme.primary).add_modifier(Modifier::UNDERLINED);
            }
            Tag::Table(alignments) => {
                self.gap();
                self.table = Some(Table { alignments, ..Table::default() });
            }
            Tag::TableHead | Tag::TableRow => {
                if let Some(table) = &mut self.table {
                    table.rows.push(vec![]);
                }
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => self.flush(),
            TagEnd::Heading(_) => {
                self.flush();
                self.style = Style::new().fg(self.theme.text);
            }
            TagEnd::BlockQuote(_) => {
                self.flush();
                self.quotes -= 1;
            }
            TagEnd::CodeBlock => {
                let (code, language) = self.code.take().unwrap_or_default();
                for line in highlight(code.trim_end_matches('\n'), &language, self.theme) {
                    // Code keeps its own line breaks; a long line continues below instead of losing its end.
                    for row in hard_wrap(line, self.width.saturating_sub(2)) {
                        let row = self.framed(row);
                        self.rows.push(row);
                    }
                }
            }
            TagEnd::List(_) => {
                self.flush();
                self.lists.pop();
            }
            TagEnd::Item => {
                self.flush();
                self.marker = None;
            }
            TagEnd::Emphasis => self.style = self.style.remove_modifier(Modifier::ITALIC),
            TagEnd::Strong => self.style = self.style.remove_modifier(Modifier::BOLD),
            TagEnd::Strikethrough => self.style = self.style.remove_modifier(Modifier::CROSSED_OUT),
            TagEnd::Link => {
                self.style = self.style.fg(self.theme.text).remove_modifier(Modifier::UNDERLINED);
                // The address stays readable and clickable unless the text already is the address.
                let shown = self.spans.last().map(|span| span.content.to_string()).unwrap_or_default();
                if let Some(url) = self.link.take().filter(|url| *url != shown && url.starts_with("http")) {
                    self.spans.push(plain(format!(" ({url})"), self.theme.muted));
                }
            }
            TagEnd::TableCell => {
                if let Some(table) = &mut self.table {
                    let cell = std::mem::take(&mut table.cell);
                    if let Some(row) = table.rows.last_mut() {
                        row.push(cell.trim().to_string());
                    }
                }
            }
            TagEnd::Table => {
                if let Some(table) = self.table.take() {
                    self.rows.extend(table.render(self.theme, self.width));
                }
            }
            _ => {}
        }
    }

    /// An empty row before a block, except at the start or after one.
    fn gap(&mut self) {
        self.flush();
        if self.rows.last().is_some_and(|row| !row.is_empty()) {
            self.rows.push(vec![]);
        }
    }

    fn framed(&self, spans: Row) -> Row {
        let mut row = vec![plain("│ ", self.theme.border)];
        row.extend(spans);
        row
    }

    fn flush(&mut self) {
        if self.spans.is_empty() && self.marker.is_none() {
            return;
        }
        let depth = self.lists.len().saturating_sub(1) * 2;
        let marker = self.marker.take();
        let hang = if self.lists.is_empty() { 0 } else { marker.as_deref().map_or(2, UnicodeWidthStr::width) };
        let quote = self.quotes * 2;
        let spans = std::mem::take(&mut self.spans);
        for (index, line) in wrap(spans, self.width.saturating_sub(depth + hang + quote)).into_iter().enumerate() {
            let mut row = vec![];
            if quote > 0 {
                row.push(plain("┃ ".repeat(self.quotes), self.theme.border));
            }
            row.push(Span::raw(" ".repeat(depth)));
            match &marker {
                Some(marker) if index == 0 => row.push(plain(marker.clone(), self.theme.primary)),
                _ => row.push(Span::raw(" ".repeat(hang))),
            }
            row.extend(line);
            self.rows.push(row);
        }
    }
}

/// Breaks a line of code anywhere, keeping its spaces and colours.
pub fn hard_wrap(line: Row, width: usize) -> Vec<Row> {
    let width = width.max(4);
    let (mut rows, mut row, mut cells) = (vec![], Row::new(), 0);
    for span in line {
        let mut text = String::new();
        for character in span.content.chars() {
            let size = unicode_width::UnicodeWidthChar::width(character).unwrap_or(0);
            if cells + size > width {
                row.push(Span::styled(std::mem::take(&mut text), span.style));
                rows.push(std::mem::take(&mut row));
                cells = 0;
            }
            text.push(character);
            cells += size;
        }
        if !text.is_empty() {
            row.push(Span::styled(text, span.style));
        }
    }
    rows.push(row);
    rows
}

impl Table {
    fn render(&self, theme: &Theme, width: usize) -> Vec<Row> {
        let columns = self.rows.iter().map(Vec::len).max().unwrap_or(0);
        if columns == 0 {
            return vec![];
        }
        let mut widths: Vec<usize> = (0..columns)
            .map(|column| {
                self.rows.iter().filter_map(|row| row.get(column)).map(|cell| cell.width()).max().unwrap_or(0)
            })
            .collect();
        // Shrink the widest column until the table fits.
        let gaps = 3 * (columns - 1);
        while widths.iter().sum::<usize>() + gaps > width {
            let Some(widest) = widths.iter_mut().max() else { break };
            if *widest <= 6 {
                break;
            }
            *widest -= 1;
        }
        let mut out = vec![];
        for (index, row) in self.rows.iter().enumerate() {
            let cells: Vec<Vec<Row>> = (0..columns)
                .map(|column| {
                    let color = if index == 0 { theme.accent } else { theme.text };
                    wrap(vec![plain(row.get(column).cloned().unwrap_or_default(), color)], widths[column])
                })
                .collect();
            for line in 0..cells.iter().map(Vec::len).max().unwrap_or(1) {
                let mut spans: Row = vec![];
                for (column, cell) in cells.iter().enumerate() {
                    if column > 0 {
                        spans.push(plain(" │ ", theme.border));
                    }
                    let content = cell.get(line).cloned().unwrap_or_default();
                    let pad = widths[column].saturating_sub(width_of(&content));
                    let left = match self.alignments.get(column) {
                        Some(Alignment::Right) => pad,
                        Some(Alignment::Center) => pad / 2,
                        _ => 0,
                    };
                    spans.push(Span::raw(" ".repeat(left)));
                    spans.extend(content);
                    spans.push(Span::raw(" ".repeat(pad - left)));
                }
                out.push(spans);
            }
            if index == 0 {
                let rule = widths.iter().map(|width| "─".repeat(*width)).collect::<Vec<_>>().join("─┼─");
                out.push(vec![plain(clip(&rule, width), theme.border)]);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::{super::theme::DARK, *};

    fn lines(text: &str, width: usize) -> Vec<String> {
        render(text, &DARK, width)
            .iter()
            .map(|row| row.iter().map(|span| span.content.as_ref()).collect::<String>().trim_end().to_string())
            .collect()
    }

    #[test]
    fn separates_blocks_and_hangs_list_items() {
        let text = "Đã sửa `a.rs`.\n\n- mục thứ nhất khá dài\n- mục hai\n  1. con\n\nXong.";
        assert_eq!(
            lines(text, 18),
            ["Đã sửa a.rs.", "", "• mục thứ nhất khá", "  dài", "• mục hai", "  1. con", "", "Xong."]
        );
    }

    #[test]
    fn keeps_code_lines_and_continues_long_ones() {
        assert_eq!(
            lines("```rust\nlet x = 1;\n  abcdefghijkl\n```", 12),
            ["│ rust", "│ let x = 1;", "│   abcdefgh", "│ ijkl"]
        );
    }

    #[test]
    fn draws_tables_within_the_width() {
        let rows = lines("| Tệp | Dòng |\n|---|---:|\n| checksum.py | 6 |", 24);
        assert_eq!(rows, ["Tệp         │ Dòng", "────────────┼─────", "checksum.py │    6"]);
    }

    #[test]
    fn shows_link_addresses_once() {
        assert_eq!(lines("[trang](https://a.vn) <https://b.vn>", 60), ["trang (https://a.vn) https://b.vn"]);
    }

    #[test]
    fn unfinished_markdown_still_renders() {
        assert_eq!(lines("**đang", 20), ["**đang"]);
        assert_eq!(lines("```py\nx = 1", 20), ["│ py", "│ x = 1"]);
    }
}
