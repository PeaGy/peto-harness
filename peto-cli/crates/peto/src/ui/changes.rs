//! The `/diff` view: every changed file under one another, over the whole window.
use ratatui::{
    Frame,
    layout::Rect,
    style::Style,
    text::{Line, Span},
    widgets::{Clear, Paragraph},
};
use unicode_width::UnicodeWidthStr;

use super::{
    layout::{clean, clip, width_of},
    markdown::hard_wrap,
    theme::{Theme, bold, plain},
};
use crate::{
    app::{App, Overlay, Screen},
    git::{self, Change},
    lang::tr,
};

pub fn draw(app: &mut App, frame: &mut Frame, area: Rect) {
    let theme = app.theme;
    app.screen = Screen::default();
    let Some(Overlay::Changes(changes)) = &mut app.overlay else { return };
    frame.render_widget(Clear, area);
    let width = area.width.saturating_sub(4);
    if changes.drawn.as_ref().is_none_or(|(at, ..)| *at != width) {
        let (rows, starts) = rows(&changes.files, theme, width as usize);
        changes.drawn = Some((width, rows, starts));
    }
    let Some((_, rows, starts)) = &changes.drawn else { return };
    changes.height = area.height.saturating_sub(5) as usize;
    changes.top = changes.top.min(rows.len().saturating_sub(changes.height));

    let (added, removed) = changes.files.iter().fold((0, 0), |(a, r), file| (a + file.added, r + file.removed));
    let heading = vec![
        bold(tr("Thay đổi chưa commit", "Uncommitted changes"), theme.text),
        plain(format!("  {} {}  ", changes.files.len(), tr("tệp", "files")), theme.muted),
        plain(format!("+{added} "), theme.added),
        plain(format!("−{removed}"), theme.removed),
    ];
    let line = |y: u16| Rect { x: 2, y: area.y + y, width, height: 1 };
    frame.render_widget(Paragraph::new(Line::from(heading)), line(1));
    let body = Rect { x: 2, y: area.y + 3, width, height: changes.height as u16 };
    let shown: Vec<Line> = rows.iter().skip(changes.top).take(changes.height).cloned().collect();
    frame.render_widget(Paragraph::new(shown), body);

    let file = starts.iter().filter(|start| **start <= changes.top).count().max(1);
    let keys = tr("↑↓ cuộn · ←→ sang tệp khác · Esc đóng", "↑↓ scroll · ←→ other file · Esc closes");
    let place = format!("{file}/{}", starts.len());
    let gap = " ".repeat((width as usize).saturating_sub(keys.width() + place.width()));
    let footer = Line::from(vec![plain(keys, theme.faint), Span::raw(gap), plain(place, theme.faint)]);
    frame.render_widget(Paragraph::new(footer), line(area.height - 1));
}

fn rows(files: &[Change], theme: &Theme, width: usize) -> (Vec<Line<'static>>, Vec<usize>) {
    let mut rows = vec![];
    let mut starts = vec![];
    for file in files {
        if !rows.is_empty() {
            rows.push(Line::default());
        }
        starts.push(rows.len());
        let mut size = vec![];
        if file.new {
            size.push(plain(tr("  mới", "  new"), theme.info));
        }
        size.push(plain(format!("  +{}", file.added), theme.added));
        size.push(plain(format!(" −{}", file.removed), theme.removed));
        let path = clip(&clean(&file.path), width.saturating_sub(width_of(&size) + 1));
        let mut heading = vec![bold(format!(" {path}"), theme.text)];
        heading.extend(size);
        let rest = width.saturating_sub(width_of(&heading));
        heading.push(Span::raw(" ".repeat(rest)));
        rows.push(Line::from(heading).style(Style::new().bg(theme.element)));
        for line in &file.lines {
            rows.extend(row(line, theme, width));
        }
    }
    (rows, starts)
}

/// A changed line, continued below when it is longer than the window.
fn row(line: &git::Line, theme: &Theme, width: usize) -> Vec<Line<'static>> {
    let (number, sign, text, color, background) = match line {
        git::Line::Gap => return vec![Line::from(plain("     ⋮", theme.faint))],
        git::Line::Note(text) => return vec![Line::from(plain(format!("       {}", clean(text)), theme.muted))],
        git::Line::Context(number, text) => (number, ' ', text, theme.muted, None),
        git::Line::Added(number, text) => (number, '+', text, theme.added, Some(theme.added_bg)),
        git::Line::Removed(number, text) => (number, '−', text, theme.removed, Some(theme.removed_bg)),
    };
    let room = width.saturating_sub(8);
    let parts = hard_wrap(vec![plain(clean(text), if sign == ' ' { theme.muted } else { theme.text })], room);
    let part = |(index, mut spans): (usize, Vec<Span<'static>>)| {
        let label = if index == 0 { format!("{number:>5} ") } else { " ".repeat(6) };
        let rest = room.saturating_sub(width_of(&spans));
        spans.insert(0, plain(format!("{} ", if index == 0 { sign } else { ' ' }), color));
        spans.push(Span::raw(" ".repeat(rest)));
        if let Some(background) = background {
            spans.iter_mut().for_each(|span| span.style = span.style.bg(background));
        }
        spans.insert(0, plain(label, theme.faint));
        Line::from(spans)
    };
    parts.into_iter().enumerate().map(part).collect()
}
