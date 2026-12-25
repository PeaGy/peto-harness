//! Look A: the conversation, a request panel when Peto needs an answer, and the prompt pinned to the bottom.
mod changes;
mod highlight;
pub mod layout;
pub mod markdown;
mod mascot;
pub mod theme;
pub mod transcript;

use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Clear, Paragraph, StatefulWidgetRef},
};
use unicode_width::UnicodeWidthStr;
use xai_ratatui_textarea::TextAreaState;

use crate::{
    api::AccountGetStateResultAttemptPhase as Phase,
    app::{App, Menu, Overlay, Screen, Target, VERSION, Window, short_path},
    commands,
    lang::{grouped, tr},
    picker::Picker,
    request::{Kind, Request, Wording},
    session::{Retry, ToolState, trouble},
};
use layout::{clean, clip, panel_row, panel_width, width_of, wrap, wrap_plain};
use theme::{bold, label, plain};

const MENU_ROWS: usize = 8;
const TODO_ROWS: usize = 6;
const PROMPT_ROWS: u16 = 8;
/// Cells from the left edge to the prompt's text.
const PROMPT_INDENT: u16 = 5;

pub fn draw(app: &mut App, frame: &mut Frame) {
    let area = frame.area();
    app.screen = Screen::default();
    if area.width < 30 || area.height < 8 {
        let text = tr("Cửa sổ nhỏ quá", "The window is too small");
        frame.render_widget(Paragraph::new(text), area);
        return;
    }
    let width = area.width - 1;

    // From the bottom up: footer, prompt, status, then whatever opens above it.
    let prompt = app.composer.area.desired_height(prompt_width(width)).clamp(1, PROMPT_ROWS.min(area.height / 3));
    let prompt_area = Rect { x: 0, y: area.height - 1 - (prompt + 4), width, height: prompt + 4 };
    let footer = Rect { x: 0, y: area.height - 1, width, height: 1 };
    let status = status_line(app);
    let mut above: Vec<(Line<'static>, Option<Target>)> = vec![];
    if let Some(request) = &app.request {
        let room = (prompt_area.y as usize).saturating_sub(4).max(6);
        above.extend(request_rows(app, request, width as usize, room));
    } else {
        above.extend(todo_rows(app, width as usize).into_iter().map(|row| (row, None)));
    }
    above.extend(queue_rows(app, width as usize).into_iter().map(|row| (row, None)));
    above.push((Line::default(), None));
    above.push((status, None));
    above.push((Line::default(), None));
    if let Some(menu) = app.menu.as_ref().filter(|menu| !menu.items.is_empty()) {
        // The menu replaces the spacing above the prompt instead of moving it.
        above.truncate(above.len() - 1);
        above.extend(menu_rows(app, menu, width as usize));
    }
    let rows = above.len().min(prompt_area.y.saturating_sub(2) as usize);
    let above = above.split_off(above.len() - rows);
    let top = prompt_area.y - rows as u16;
    for (index, (line, target)) in above.into_iter().enumerate() {
        let row = Rect { x: 0, y: top + index as u16, width, height: 1 };
        match target {
            // Buttons share a row, so each gets its own cells.
            Some(Target::Request(usize::MAX)) => button_hits(app, &line, row),
            Some(target) => app.screen.hits.push((row, target)),
            None => {}
        }
        frame.render_widget(Paragraph::new(line), row);
    }

    conversation(app, frame, Rect { x: 0, y: 0, width, height: top });
    prompt_panel(app, frame, prompt_area, prompt);
    frame.render_widget(Paragraph::new(footer_line(app, width as usize)), footer);
    overlay(app, frame, area);
}

fn prompt_width(width: u16) -> u16 {
    width.saturating_sub(PROMPT_INDENT + 3)
}

fn conversation(app: &mut App, frame: &mut Frame, area: Rect) {
    let theme = app.theme;
    let empty = app.session.entries.is_empty() && app.session.live.is_none();
    let mut lines = if empty {
        let folder = short_path(&app.session.cwd);
        let names = transcript::Names {
            version: VERSION,
            newer: app.newer.as_deref(),
            remark: app.remark.as_deref(),
            folder: &folder,
            account: &app.account_name,
        };
        transcript::welcome(theme, &names, area.width, area.height)
    } else {
        let mut lines = vec![Line::default()];
        lines.extend(transcript::lines(
            &app.session,
            app.request.as_ref().and_then(Request::call),
            theme,
            area.width,
            app.expanded,
        ));
        lines
    };
    let rows = lines.len();
    let furthest = rows.saturating_sub(area.height as usize);
    app.scroll = app.scroll.min(furthest);
    let top = furthest - app.scroll;

    if app.selection.is_some() {
        app.screen.text = lines.iter().map(Line::to_string).collect();
    }
    let visible: Vec<Line> = lines.drain(top..rows.min(top + area.height as usize)).collect();
    frame.render_widget(Paragraph::new(visible), area);
    if let Some(selection) = app.selection {
        let ((first, left), (last, right)) = selection.ordered();
        for y in 0..area.height {
            let row = top + y as usize;
            if row < first || row > last {
                continue;
            }
            let from = if row == first { left } else { 0 };
            let to = if row == last { right } else { area.width.saturating_sub(1) };
            for x in from..=to.min(area.width.saturating_sub(1)) {
                if let Some(cell) = frame.buffer_mut().cell_mut(Position::new(x, area.y + y)) {
                    cell.set_bg(theme.selection);
                }
            }
        }
    }
    app.screen.conversation = area;
    app.screen.top = top;
    app.screen.rows = rows;
    if app.scroll > 0 && area.height > 2 {
        let text = format!(" ↓ {} {} ", app.scroll, tr("dòng bên dưới", "lines below"));
        let wide = text.width() as u16;
        let button = Rect { x: area.width.saturating_sub(wide + 2), y: area.bottom() - 1, width: wide, height: 1 };
        frame.render_widget(Paragraph::new(label(text, theme.text, theme.popup)), button);
        app.screen.hits.push((button, Target::ToEnd));
    }
}

fn status_line(app: &App) -> Line<'static> {
    let theme = app.theme;
    if let Some((notice, _)) = &app.notice {
        return Line::from(plain(format!("  {notice}"), theme.warning));
    }
    let wait = |since: Option<std::time::Instant>| {
        let seconds = since.map_or(0, |since| since.elapsed().as_secs());
        if seconds < 60 { format!("{seconds}s") } else { format!("{}m{:02}s", seconds / 60, seconds % 60) }
    };
    let mut spans = vec![Span::raw("  ")];
    if let Some(step) = &app.installing {
        return Line::from(plain(format!("  {} · {step}", tr("Cập nhật", "Updating")), theme.info));
    }
    if app.request.is_some() {
        spans.push(plain(tr("Peto đang chờ bạn trả lời", "Peto is waiting for your answer"), theme.warning));
        return Line::from(spans);
    }
    if app.connecting.is_some() {
        spans.extend(scanner(app));
        let text = tr("Đang mở engine, bạn cứ gõ trước", "Starting the engine, you can type already");
        spans.push(plain(format!("  {text} · {}", wait(app.connecting)), theme.muted));
        return Line::from(spans);
    }
    if app.compacting.is_some() {
        spans.extend(scanner(app));
        let text = tr("Đang tóm tắt hội thoại", "Compacting the conversation");
        spans.push(plain(format!("  {text} · {}", wait(app.compacting)), theme.muted));
        return Line::from(spans);
    }
    if app.session.running || app.turn_started.is_some() {
        spans.extend(scanner(app));
        // A second number next to the countdown would be confusing.
        let text = match &app.session.retry {
            Some(retry) => retrying(retry, now()),
            None => format!("{} · {}", activity(app), wait(app.turn_started)),
        };
        spans.push(plain(format!("  {text}"), theme.muted));
        spans.push(plain("   esc", theme.text));
        spans.push(plain(tr(" dừng", " stop"), theme.muted));
    }
    Line::from(spans)
}

/// Why the request failed for now and when it is sent again, so that a wait does not look like a hang.
fn retrying(retry: &Retry, now: f64) -> String {
    let reason = trouble(&retry.code, retry.status);
    let count = retry.most.map_or(retry.number.to_string(), |most| format!("{}/{most}", retry.number));
    let again = tr("thử lại lần", "attempt");
    match retry.until.map(|until| ((until - now) / 1000.0).ceil()).filter(|seconds| *seconds > 0.0) {
        Some(seconds) => format!("{reason}, {again} {count} {} {seconds}s", tr("sau", "in")),
        None => format!("{reason}, {} {count}", tr("đang thử lại lần", "retrying, attempt")),
    }
}

/// Milliseconds since 1970, as the engine writes event times.
fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |now| now.as_secs_f64() * 1000.0)
}

/// What Peto is doing, in the words of the conversation.
fn activity(app: &App) -> String {
    if let Some(live) = &app.session.live {
        if !live.text.trim().is_empty() && live.tool.is_none() {
            return tr("Đang trả lời", "Answering").into();
        }
        if let Some(draft) = &live.tool {
            return drafting(draft, &app.session.cwd);
        }
        if let Some(title) = thought_title(&live.thinking) {
            return format!("{}: {}", tr("Đang nghĩ", "Thinking"), clip(clean(title).trim(), 60));
        }
    }
    let running = app.session.entries.iter().rev().find_map(|entry| match &entry.content {
        crate::session::Content::Tool(tool) if tool.state == ToolState::Running => Some(tool),
        _ => None,
    });
    match running {
        Some(tool) => {
            let (verb, target) = transcript::describe(&tool.name, &tool.args, &app.session.cwd);
            let target = clean(&target).replace('\n', " ");
            format!("{verb} {}", clip(&target, 50)).trim().to_string()
        }
        None => tr("Đang nghĩ", "Thinking").into(),
    }
}

/// The action Peto is writing. A long file takes minutes, so its name and length show that it moves.
fn drafting(draft: &crate::session::Draft, cwd: &str) -> String {
    match draft.name.as_str() {
        "write" | "edit" | "apply_patch" => {
            let args = serde_json::json!({ "file_path": draft.file().unwrap_or_default() });
            let (_, file) = transcript::describe(&draft.name, &args, cwd);
            let file = if file.is_empty() { tr("tệp", "a file").into() } else { clip(&clean(&file), 50) };
            let mut text = format!("{} {file}", tr("Đang soạn", "Writing"));
            if draft.lines() > 1 {
                text += &format!(" · {} {}", draft.lines(), tr("dòng", "lines"));
            }
            text
        }
        "pwsh" | "bash" => tr("Đang soạn lệnh", "Writing a command").into(),
        _ => tr("Đang chuẩn bị thao tác", "Preparing an action").into(),
    }
}

/// The latest thought, which says more than "thinking". OpenAI puts bold titles on their own lines above paragraphs; bold
/// words inside a sentence are not titles. Claude and Grok write one short plain line per thought, which counts once its
/// line break has arrived.
fn thought_title(thinking: &str) -> Option<&str> {
    const LONGEST: usize = 100;
    let bold = thinking.lines().rev().find_map(|line| {
        let title = line.trim().strip_prefix("**")?.strip_suffix("**")?.trim();
        (title.chars().count() > 3 && !title.contains("**")).then_some(title)
    });
    bold.or_else(|| {
        let (finished, _) = thinking.rsplit_once('\n')?;
        let line = finished.lines().rev().map(str::trim).find(|line| !line.is_empty())?;
        let title = line.strip_suffix('.').unwrap_or(line);
        let plain = title.starts_with(char::is_alphabetic) && !title.contains("**");
        (plain && (4..=LONGEST).contains(&title.chars().count())).then_some(title)
    })
}

/// Six blocks with a bright part that moves back and forth.
fn scanner(app: &App) -> Vec<Span<'static>> {
    const BLOCKS: u64 = 6;
    let step = app.frame % (2 * BLOCKS - 2);
    let head = if step < BLOCKS { step } else { 2 * BLOCKS - 2 - step };
    let block = |index: u64| {
        let color = match index.abs_diff(head) {
            0 => app.theme.primary,
            1 => app.theme.muted,
            _ => app.theme.border,
        };
        plain("■", color)
    };
    (0..BLOCKS).map(block).collect()
}

fn todo_rows(app: &App, width: usize) -> Vec<Line<'static>> {
    let (theme, todos) = (app.theme, &app.session.todos);
    if todos.is_empty() || !app.session.running {
        return vec![];
    }
    // Keep the current task in view when the list is longer than its space.
    let current = todos.iter().position(|todo| todo.status == "in_progress").unwrap_or(0);
    let first = current.saturating_sub(TODO_ROWS / 2).min(todos.len().saturating_sub(TODO_ROWS));
    let mut rows = vec![Line::default()];
    for todo in todos.iter().skip(first).take(TODO_ROWS) {
        let (mark, color) = match todo.status.as_str() {
            "completed" => ("✓", theme.ok),
            "in_progress" => ("▶", theme.primary),
            _ => ("○", theme.muted),
        };
        let text = if todo.status == "in_progress" { theme.text } else { theme.muted };
        rows.push(Line::from(vec![
            plain(format!("   {mark} "), color),
            plain(clip(&clean(&todo.text), width.saturating_sub(8)), text),
        ]));
    }
    if todos.len() > TODO_ROWS {
        let done = todos.iter().filter(|todo| todo.status == "completed").count();
        rows.push(Line::from(plain(format!("     {done}/{} {}", todos.len(), tr("việc xong", "done")), theme.faint)));
    }
    rows
}

fn queue_rows(app: &App, width: usize) -> Vec<Line<'static>> {
    let theme = app.theme;
    if app.session.queue.is_empty() {
        return vec![];
    }
    let mut rows = vec![Line::default()];
    for queued in app.session.queue.iter().rev().take(3).rev() {
        let text = clean(&queued.text).replace('\n', " ");
        rows.push(Line::from(vec![
            plain(format!("   ↳ {} ", tr("Chờ Peto đọc:", "Waiting for Peto:")), theme.muted),
            plain(clip(&text, width.saturating_sub(28)), theme.text),
        ]));
    }
    rows.push(Line::from(plain(format!("     {}", tr("↑ để lấy lại và sửa", "↑ takes it back to edit")), theme.faint)));
    rows
}

type Rows = Vec<(Line<'static>, Option<Target>)>;

fn request_rows(app: &App, request: &Request, width: usize, room: usize) -> Rows {
    let theme = app.theme;
    let inner = panel_width(width);
    let row = |spans| panel_row(spans, theme.warning, theme.panel, width);
    let mut rows: Rows = vec![(Line::default(), None), (row(vec![]), None)];
    match &request.kind {
        Kind::Approval(approval) => {
            let Wording { title, command, reason } = approval.wording(&app.session);
            rows.push((row(vec![plain("△ ", theme.warning), bold(title, theme.text)]), None));
            rows.push((row(vec![]), None));
            let mut reason = wrap_plain(&clean(&reason), theme.muted, inner);
            let choices = approval.choices();
            if let Some(grant) = &approval.grant {
                // The button is short, so what it covers is written out in full above it.
                reason.push(vec![]);
                reason.extend(wrap_plain(&clean(grant), theme.text, inner));
            }
            let mut command = wrap_plain(&clean(&command), theme.text, inner);
            let space = room.saturating_sub(reason.len() + 7).max(1);
            if command.len() > space {
                let cut = command.len() - space + 1;
                command.truncate(space - 1);
                let text = tr("dòng nữa của lệnh này", "more lines of this command");
                command.push(vec![plain(format!("… {cut} {text}"), theme.warning)]);
            }
            rows.extend(command.into_iter().chain(reason).map(|spans| (row(spans), None)));
            rows.push((row(vec![]), None));
            let mut buttons = vec![];
            for (index, (text, ..)) in choices.iter().enumerate() {
                if index > 0 {
                    buttons.push(Span::raw(" "));
                }
                let chosen = index == request.selected && !app.writing;
                let (color, background) =
                    if chosen { (theme.on_primary, theme.warning) } else { (theme.muted, theme.popup) };
                let mut button = label(format!(" {text} "), color, background);
                if chosen {
                    button.style = button.style.add_modifier(Modifier::BOLD);
                }
                buttons.push(button);
            }
            if width_of(&buttons) > inner {
                // A narrow window stacks the buttons.
                for (index, button) in buttons.into_iter().step_by(2).enumerate() {
                    rows.push((row(vec![button]), Some(Target::Request(index))));
                }
            } else {
                let hint = if app.writing {
                    tr("   Enter gửi tin · ←→ trả lời", "   Enter sends · ←→ to answer")
                } else {
                    tr("   ←→ chọn · Enter", "   ←→ choose · Enter")
                };
                if width_of(&buttons) + hint.width() <= inner {
                    buttons.push(plain(hint, theme.faint));
                }
                rows.push((row(buttons), Some(Target::Request(usize::MAX))));
            }
        }
        Kind::Questions { items, index, .. } => {
            let question = &items[*index];
            let count = if items.len() > 1 { format!("  {}/{}", index + 1, items.len()) } else { String::new() };
            let header =
                if question.header.is_empty() { tr("Peto hỏi bạn", "Peto asks") } else { &question.header };
            rows.push((
                row(vec![plain("? ", theme.warning), bold(header.to_string(), theme.text), plain(count, theme.faint)]),
                None,
            ));
            let text = wrap_plain(&clean(&question.text), theme.text, inner);
            rows.extend(text.into_iter().map(|spans| (row(spans), None)));
            if !question.detail.is_empty() {
                let mut detail = markdown::render(&question.detail, theme, inner);
                let space = room.saturating_sub(question.options.len() * 2 + 8).max(3);
                if detail.len() > space {
                    detail.truncate(space - 1);
                    detail.push(vec![plain("…", theme.faint)]);
                }
                rows.push((row(vec![]), None));
                rows.extend(detail.into_iter().map(|spans| (row(spans), None)));
            }
            rows.push((row(vec![]), None));
            for (at, choice) in question.options.iter().enumerate() {
                let (text, description) = (&choice.label, &choice.description);
                let chosen = at == request.selected && question.custom.is_empty();
                let mark = match (question.multiple, question.checked[at], chosen) {
                    (true, true, _) => "☑ ".to_string(),
                    (true, false, _) => "☐ ".to_string(),
                    _ => format!("{}. ", at + 1),
                };
                let color = if chosen { theme.warning } else { theme.text };
                let mut spans = vec![plain(if chosen { "› " } else { "  " }, theme.warning), plain(mark, theme.muted)];
                spans.push(if chosen { bold(clean(text), color) } else { plain(clean(text), color) });
                if !description.is_empty() {
                    spans.push(plain(format!("  {}", clean(description).replace('\n', " ")), theme.muted));
                }
                for (line, mut spans) in wrap(spans, inner.saturating_sub(4)).into_iter().enumerate() {
                    if line > 0 {
                        spans.insert(0, Span::raw("     "));
                    }
                    rows.push((row(spans), Some(Target::Request(at))));
                }
            }
            let answer = if question.custom.is_empty() {
                vec![plain("  ✎ ", theme.muted), plain(tr("hoặc gõ câu trả lời", "or type an answer"), theme.faint)]
            } else {
                let room = inner.saturating_sub(6);
                let tail: String =
                    question.custom.chars().rev().take(room).collect::<Vec<_>>().into_iter().rev().collect();
                vec![plain("  ✎ ", theme.warning), plain(clean(&tail), theme.text), plain("█", theme.primary)]
            };
            rows.push((row(answer), None));
            let keys = if question.multiple {
                tr("Dấu cách chọn · Enter gửi · Esc bỏ qua", "Space ticks · Enter sends · Esc skips")
            } else {
                tr("↑↓ hoặc số để chọn · Enter gửi · Esc bỏ qua", "↑↓ or a number · Enter sends · Esc skips")
            };
            rows.push((row(vec![plain(keys, theme.faint)]), None));
        }
    }
    rows.push((row(vec![]), None));
    rows
}

/// Finds the approval buttons' cells in a drawn row.
fn button_hits(app: &mut App, line: &Line, row: Rect) {
    let Some(Kind::Approval(approval)) = app.request.as_ref().map(|request| &request.kind) else { return };
    let labels = approval.choices();
    let mut x = row.x;
    for span in &line.spans {
        let width = span.content.width() as u16;
        if let Some(index) = labels.iter().position(|(text, ..)| span.content.trim() == *text) {
            app.screen.hits.push((Rect { x, width, ..row }, Target::Request(index)));
        }
        x += width;
    }
}

fn menu_rows(app: &App, menu: &Menu, width: usize) -> Rows {
    let theme = app.theme;
    let first = menu.selected.unwrap_or(0).saturating_sub(MENU_ROWS - 1);
    let names = menu.items.iter().map(|item| item.label.width()).max().unwrap_or(0).min(width / 2);
    let room = width.saturating_sub(4);
    let item = |(index, item): (usize, &crate::app::MenuItem)| {
        let chosen = Some(index) == menu.selected;
        let background = if chosen { theme.primary } else { theme.popup };
        let (name, detail) = match (chosen, item.blocked) {
            (true, _) => (theme.on_primary, theme.on_primary),
            (false, Some(_)) => (theme.faint, theme.faint),
            (false, None) => (theme.text, theme.muted),
        };
        let explanation = item.blocked.unwrap_or(&item.detail);
        let suffix = if item.directory { "/" } else { "" };
        let text = clip(&format!("{}{suffix}", item.label), room.saturating_sub(3));
        let name_cell = if explanation.is_empty() {
            text
        } else {
            format!("{text}{}", " ".repeat(names.saturating_sub(text.width())))
        };
        let used = name_cell.width() + 3;
        let detail_text = clip(explanation, room.saturating_sub(used));
        let rest = " ".repeat(room.saturating_sub(used + detail_text.width()));
        let line = Line::from(vec![
            Span::raw("  "),
            label(format!(" {name_cell}  "), name, background),
            label(detail_text + &rest, detail, background),
        ]);
        (line, Some(Target::Menu(index)))
    };
    menu.items.iter().enumerate().skip(first).take(MENU_ROWS).map(item).collect()
}

fn prompt_panel(app: &mut App, frame: &mut Frame, area: Rect, rows: u16) {
    let theme = app.theme;
    let (bar, mode) = if app.session.plan_mode {
        (theme.info, tr("Lập kế hoạch", "Plan"))
    } else {
        (theme.primary, tr("Làm việc", "Work"))
    };
    let width = area.width as usize;
    for index in 0..area.height {
        let spans = if index + 2 == area.height { prompt_details(app, bar, mode, panel_width(width)) } else { vec![] };
        let line = panel_row(spans, bar, theme.element, width);
        frame.render_widget(Paragraph::new(line), Rect { y: area.y + index, height: 1, ..area });
    }
    let field = Rect { x: PROMPT_INDENT, y: area.y + 1, width: prompt_width(area.width), height: rows };
    if app.composer.is_empty() {
        let hint = if app.session.running {
            tr("Nhắn thêm cho Peto…", "Tell Peto more…")
        } else {
            tr("Nhờ Peto làm gì đó…", "Ask Peto to do something…")
        };
        frame.render_widget(Paragraph::new(plain(hint, theme.muted)), field);
    } else {
        let style = Style::new().fg(theme.text).bg(theme.element);
        frame.buffer_mut().set_style(field, style);
        let mut state = TextAreaState::default();
        StatefulWidgetRef::render_ref(&(&app.composer.area), field, frame.buffer_mut(), &mut state);
    }
    if (app.request.is_none() || app.writing)
        && app.overlay.is_none()
        && let Some(cursor) = app.composer.area.cursor_pos_with_state(field, TextAreaState::default())
    {
        frame.set_cursor_position(cursor);
    }
}

fn prompt_details(app: &App, bar: ratatui::style::Color, mode: &str, width: usize) -> Vec<Span<'static>> {
    let theme = app.theme;
    let (model, effort) = app.model_label();
    let mut spans = vec![bold(mode.to_string(), bar)];
    if !model.is_empty() {
        spans.extend([plain(" · ", theme.muted), plain(model, theme.text)]);
    }
    if !effort.is_empty() {
        spans.extend([plain(" · ", theme.muted), plain(effort, theme.warning)]);
    }
    let permission = match app.session.permission.as_str() {
        "read-only" => Some((tr("chỉ đọc", "read only"), theme.info)),
        "danger-full-access" => Some((tr("toàn quyền", "full access"), theme.error)),
        _ => None,
    };
    if let Some((text, color)) = permission {
        spans.extend([plain(" · ", theme.muted), plain(text, color)]);
    }
    if width_of(&spans) > width {
        spans.truncate(1);
    }
    spans
}

fn footer_line(app: &App, width: usize) -> Line<'static> {
    let theme = app.theme;
    let mut right = vec![];
    if let Some((tokens, window)) = app.session.context.filter(|(tokens, _)| *tokens > 0.0) {
        let percent = (tokens / window * 100.0).round();
        let color = if percent >= 80.0 { theme.warning } else { theme.muted };
        right.push(plain(format!("{} {percent}%", tr("ngữ cảnh", "context")), color));
    }
    if let Some(usage) = app.usage.as_ref().filter(|usage| !usage.unlimited && !usage.plan.is_empty()) {
        if !right.is_empty() {
            right.push(plain("  ·  ", theme.faint));
        }
        let highest = usage.session.percent.max(usage.week.percent);
        let color = if highest >= 90.0 { theme.warning } else { theme.muted };
        let (session, week) = (usage.session.percent.round(), usage.week.percent.round());
        right.push(plain(format!("{} {session}% · {} {week}%", tr("phiên", "session"), tr("tuần", "week")), color));
    }
    let room = width.saturating_sub(width_of(&right) + 6);
    let mut left = clip(&short_path(&app.session.cwd), room);
    if !app.session.title.is_empty() && left.width() + 10 < room {
        left = format!("{left}  {}", clip(&clean(&app.session.title), room - left.width() - 2));
    }
    let gap = " ".repeat(width.saturating_sub(left.width() + width_of(&right) + 3));
    let mut spans = vec![Span::raw("  "), plain(left, theme.muted), Span::raw(gap)];
    spans.extend(right);
    Line::from(spans)
}

// ---- panels over the conversation

fn overlay(app: &mut App, frame: &mut Frame, area: Rect) {
    if matches!(app.overlay, Some(Overlay::Changes(_))) {
        return changes::draw(app, frame, area);
    }
    let Some(overlay) = &app.overlay else { return };
    // An answer reads better wider than a list.
    let widest = if matches!(overlay, Overlay::Side) { 100 } else { 68 };
    let width = area.width.saturating_sub(4).min(widest);
    let inner = width.saturating_sub(4) as usize;
    let (title, mut rows) = match overlay {
        Overlay::Picker(picker) => (picker.title.clone(), picker_rows(app, picker, inner, area.height as usize)),
        Overlay::Usage => (tr("Mức dùng", "Usage").into(), usage_rows(app, inner)),
        Overlay::Help => (tr("Lệnh và phím", "Commands and keys").into(), help_rows(app, inner)),
        Overlay::SignIn => (tr("Đăng nhập Peto", "Sign in to Peto").into(), sign_in_rows(app, inner)),
        Overlay::Side => (tr("Hỏi bên lề", "Side question").into(), side_rows(app, inner, area.height as usize)),
        Overlay::Context => (tr("Ngữ cảnh", "Context").into(), context_rows(app, inner)),
        Overlay::Doctor => (tr("Kiểm tra", "Checks").into(), doctor_rows(app, inner)),
        Overlay::Key => (tr("Khóa API", "API key").into(), key_rows(app, inner)),
        Overlay::Changes(_) => return,
    };
    let theme = app.theme;
    let gap = " ".repeat(inner.saturating_sub(title.width() + 3));
    rows.insert(0, (Line::default(), None));
    rows.insert(1, (Line::from(vec![bold(title, theme.text), Span::raw(gap), plain("esc", theme.muted)]), None));
    rows.insert(2, (Line::default(), None));
    rows.push((Line::default(), None));
    rows.truncate(area.height.saturating_sub(2) as usize);

    let height = rows.len() as u16;
    let panel = Rect { x: (area.width - width) / 2, y: (area.height / 5).min(area.height - height), width, height };
    dim(frame, area);
    app.screen.hits.clear();
    app.screen.hits.push((area, Target::CloseOverlay));
    frame.render_widget(Clear, panel);
    frame.render_widget(Block::new().style(Style::new().bg(theme.panel)), panel);
    for (index, (line, target)) in rows.into_iter().enumerate() {
        let row = Rect { x: panel.x, y: panel.y + index as u16, width, height: 1 };
        if let Some(target) = target {
            app.screen.hits.push((row, target));
        }
        // A selected row fills the panel's whole width.
        if let Some(background) = line.style.bg {
            frame.render_widget(Block::new().style(Style::new().bg(background)), row);
        }
        frame.render_widget(Paragraph::new(line), Rect { x: row.x + 2, width: inner as u16, ..row });
    }
}

/// Darkens everything behind a panel.
fn dim(frame: &mut Frame, area: Rect) {
    frame.buffer_mut().set_style(area, Style::new().add_modifier(Modifier::DIM));
}

fn picker_rows(app: &App, picker: &Picker, width: usize, height: usize) -> Rows {
    let theme = app.theme;
    let mut rows: Rows = vec![];
    let query = if picker.query.is_empty() {
        vec![plain("█", theme.primary), plain(tr("Gõ để tìm", "Type to search"), theme.faint)]
    } else {
        vec![plain(clean(&picker.query), theme.text), plain("█", theme.primary)]
    };
    if picker.searchable() {
        rows.push((Line::from(query), None));
        rows.push((Line::default(), None));
    }
    let choices = picker.visible();
    if !picker.notes.is_empty() {
        let mut notes: Vec<Vec<Span<'static>>> = vec![];
        for note in &picker.notes {
            let color = if note.warning { theme.warning } else { theme.text };
            notes.extend(wrap_plain(&clean(&note.text), color, width));
        }
        // The choices must stay on screen in a low window.
        let room = height.saturating_sub(choices.len() + 8).max(1);
        if notes.len() > room {
            let left = notes.len() - room + 1;
            notes.truncate(room - 1);
            notes.push(vec![plain(format!("… {left} {}", tr("dòng nữa", "more lines")), theme.warning)]);
        }
        rows.extend(notes.into_iter().map(|spans| (Line::from(spans), None)));
        rows.push((Line::default(), None));
    }
    if choices.is_empty() {
        rows.push((Line::from(plain(tr("Không thấy gì khớp.", "Nothing matches."), theme.muted)), None));
        return rows;
    }
    let space = (height * 3 / 5).clamp(4, 16);
    let first = (picker.selected + 1).saturating_sub(space);
    let mut group = None;
    for (index, choice) in choices.iter().enumerate().skip(first).take(space) {
        if !choice.group.is_empty() && group != Some(&choice.group) {
            if group.is_some() {
                rows.push((Line::default(), None));
            }
            rows.push((Line::from(bold(choice.group.clone(), theme.accent)), None));
            group = Some(&choice.group);
        }
        let chosen = index == picker.selected;
        let mark = if choice.current { "● " } else { "  " };
        let detail = clip(&choice.detail, width / 2);
        // A command can have several lines; the list gives it one.
        let label = clean(&choice.label).split_whitespace().collect::<Vec<_>>().join(" ");
        let name = clip(&label, width.saturating_sub(detail.width() + 4));
        let gap = " ".repeat(width.saturating_sub(name.width() + detail.width() + 2));
        let (text, muted) = if chosen { (theme.on_primary, theme.on_primary) } else { (theme.text, theme.muted) };
        let name = if chosen { bold(name, text) } else { plain(name, text) };
        let mut line = Line::from(vec![plain(mark, text), name, Span::raw(gap), plain(detail, muted)]);
        if chosen {
            line.style = Style::new().bg(theme.primary);
        }
        rows.push((line, Some(Target::Picker(index))));
    }
    if choices.len() > space {
        let text = format!("{}/{}", picker.selected + 1, choices.len());
        rows.push((Line::from(plain(text, theme.faint)), None));
    }
    rows
}

/// `12345` as `12,3 nghìn`, `1234567` as `1,2 triệu`.
fn tokens(count: f64) -> String {
    let (value, unit) = match count {
        ..1000.0 => return grouped(count.max(0.0).round() as u64),
        ..1_000_000.0 => (count / 1000.0, tr("nghìn", "k")),
        _ => (count / 1_000_000.0, tr("triệu", "M")),
    };
    let number = format!("{value:.1}");
    let number = number.strip_suffix(".0").unwrap_or(&number).replace('.', tr(",", "."));
    format!("{number}{}{unit}", tr(" ", ""))
}

/// How full the context is, what fills it, and what the whole session used.
fn context_rows(app: &App, width: usize) -> Rows {
    let theme = app.theme;
    let session = &app.session;
    let line = |spans: Vec<Span<'static>>| (Line::from(spans), None);
    let mut rows: Rows = vec![];
    match session.context {
        Some((used, window)) => {
            let percent = (used / window * 100.0).clamp(0.0, 100.0);
            let bar = width.saturating_sub(10).min(40);
            let filled = ((percent / 100.0 * bar as f64).round() as usize).min(bar);
            let color = if percent >= 80.0 { theme.warning } else { theme.primary };
            rows.push(line(vec![
                plain("━".repeat(filled), color),
                plain("━".repeat(bar - filled), theme.border),
                bold(format!("  {}%", percent.round()), theme.text),
            ]));
            let text = format!("{} / {} token", tokens(used), tokens(window));
            rows.push(line(vec![plain(text, theme.muted)]));
        }
        None => rows.push(line(vec![plain(
            tr("Chưa có số đo; gửi một tin trước.", "Nothing measured yet; send a message first."),
            theme.muted,
        )])),
    }
    if let Some((system, tools, messages)) =
        session.breakdown.filter(|(system, tools, messages)| system + tools + messages > 0.0)
    {
        rows.push((Line::default(), None));
        rows.push(line(vec![plain(tr("Gồm khoảng", "Made of roughly"), theme.text)]));
        let parts = [
            (tr("Lời nhắc hệ thống", "System prompt"), system),
            (tr("Mô tả công cụ", "Tool descriptions"), tools),
            (tr("Hội thoại", "Conversation"), messages),
        ];
        for (name, count) in parts {
            rows.push(line(vec![plain(format!("  {name:<20}"), theme.muted), plain(tokens(count), theme.text)]));
        }
    }
    if let Some((input, output, read, written)) = session.usage {
        rows.push((Line::default(), None));
        let text = format!(
            "{}: {} {} ({} {}), {} {}",
            tr("Cả phiên", "Whole session"),
            tokens(input + read + written),
            tr("vào", "in"),
            tokens(read),
            tr("từ cache", "cached"),
            tokens(output),
            tr("ra", "out"),
        );
        rows.extend(wrap_plain(&text, theme.muted, width).into_iter().map(|spans| (Line::from(spans), None)));
    }
    rows.push((Line::default(), None));
    let hint = tr("Gần đầy thì /compact tóm tắt phần đầu.", "When it is nearly full, /compact summarizes the start.");
    rows.push(line(vec![plain(hint, theme.faint)]));
    rows
}

fn doctor_rows(app: &App, width: usize) -> Rows {
    let theme = app.theme;
    let mut rows: Rows = vec![];
    for check in &app.checks {
        let (mark, color) = if check.ok { ("✓", theme.ok) } else { ("!", theme.warning) };
        let text = format!("{:<10} {}", check.name, check.detail);
        for (index, spans) in wrap_plain(&text, theme.text, width.saturating_sub(2)).into_iter().enumerate() {
            let lead = if index == 0 { plain(format!("{mark} "), color) } else { Span::raw("  ") };
            rows.push((Line::from([vec![lead], spans].concat()), None));
        }
    }
    if app.checks.len() < 5 {
        rows.push((Line::from(plain(tr("Đang kiểm tra…", "Checking…"), theme.faint)), None));
    }
    rows
}

fn key_rows(app: &App, width: usize) -> Rows {
    let theme = app.theme;
    let Some(entry) = &app.key else { return vec![] };
    let line = |spans: Vec<Span<'static>>| (Line::from(spans), None);
    let dots = "•".repeat(entry.typed.chars().count().min(width.saturating_sub(4)));
    let mut rows = vec![
        line(vec![
            bold(entry.provider.name.clone(), theme.text),
            plain(format!("  {}", entry.provider.key), theme.muted),
        ]),
        (Line::default(), None),
        line(vec![plain(dots, theme.text), plain("█", theme.primary)]),
        (Line::default(), None),
    ];
    let mut hint = tr("Enter lưu · Esc huỷ", "Enter saves · Esc cancels").to_string();
    if entry.provider.configured {
        hint.push_str(tr(" · Ctrl+X xoá khóa đang có", " · Ctrl+X removes the stored key"));
    }
    rows.push(line(vec![plain(hint, theme.muted)]));
    let shared = tr(
        "Khóa lưu trên máy này, dùng chung với app Peto Agent; không gửi lên máy chủ Peto.",
        "The key stays on this computer, shared with the Peto Agent app, and never goes to Peto's server.",
    );
    rows.extend(wrap_plain(shared, theme.faint, width).into_iter().map(|spans| (Line::from(spans), None)));
    rows
}

/// The side question and the end of its answer, which is what fits.
fn side_rows(app: &App, width: usize, height: usize) -> Rows {
    let theme = app.theme;
    let Some(side) = &app.side else { return vec![] };
    let mut rows: Rows = wrap_plain(&side.question, theme.muted, width)
        .into_iter()
        .take(3)
        .map(|spans| (Line::from(spans), None))
        .collect();
    rows.push((Line::default(), None));
    let answer = transcript::lines(&side.session, None, theme, width as u16, false);
    let waiting = side.session.from == 0 || (answer.is_empty() && side.session.running);
    if waiting {
        let asking = || tr("Đang hỏi…", "Asking…").into();
        let text = side.session.retry.as_ref().map_or_else(asking, |retry| retrying(retry, now()));
        rows.push((Line::from(plain(text, theme.faint)), None));
    } else {
        // Header, question, footer and margins take the rest of the screen.
        let room = height.saturating_sub(rows.len() + 9).max(3);
        let skip = answer.len().saturating_sub(room);
        rows.extend(answer.into_iter().skip(skip).map(|line| (line, None)));
    }
    rows.push((Line::default(), None));
    let hint = tr(
        "Không thêm vào hội thoại, chỉ đọc. Esc để đóng.",
        "Not added to the conversation; read only. Esc closes it.",
    );
    rows.push((Line::from(plain(hint, theme.faint)), None));
    rows
}

fn usage_rows(app: &App, width: usize) -> Rows {
    let theme = app.theme;
    let line = |spans: Vec<Span<'static>>| (Line::from(spans), None);
    let Some(usage) = app.usage.as_ref().filter(|usage| !usage.plan.is_empty()) else {
        return vec![line(vec![plain(tr("Chưa đọc được mức dùng.", "Usage is not available."), theme.muted)])];
    };
    let mut rows = vec![line(vec![
        plain(app.account_name.clone(), theme.text),
        plain(format!("  {} {}", tr("gói", "plan"), usage.plan), theme.muted),
    ])];
    rows.push((Line::default(), None));
    if usage.unlimited {
        rows.push(line(vec![plain(tr("Không giới hạn.", "Unlimited."), theme.text)]));
    } else {
        let bar = width.saturating_sub(24).min(34);
        let names = [(tr("Phiên 5 giờ", "5-hour session"), &usage.session), (tr("Tuần này", "This week"), &usage.week)];
        for (name, window) in names {
            let filled = ((window.percent / 100.0 * bar as f64).round() as usize).min(bar);
            let color = if window.percent >= 90.0 { theme.warning } else { theme.primary };
            rows.push(line(vec![
                plain(format!("{name:<15}"), theme.text),
                plain("━".repeat(filled), color),
                plain("━".repeat(bar - filled), theme.border),
                bold(format!("  {}%", window.percent.round()), theme.text),
            ]));
            rows.push(line(vec![plain(format!("{:15}{}", "", reset(window)), theme.muted)]));
            rows.push((Line::default(), None));
        }
    }
    let shared = tr("Dùng chung với Chat trên web và app Peto Agent.", "Shared with web Chat and the Peto Agent app.");
    rows.push(line(vec![plain(shared, theme.muted)]));
    if let Some((tokens, window)) = app.session.context {
        rows.push(line(vec![
            plain(tr("Ngữ cảnh hội thoại này: ", "This conversation's context: "), theme.muted),
            plain(format!("{} / {} token", grouped(tokens as u64), grouped(window as u64)), theme.text),
        ]));
    }
    rows
}

fn reset(window: &Window) -> String {
    let Some(resets) = window.resets else { return tr("Chưa bắt đầu", "Not started").into() };
    let today = chrono::Local::now().date_naive();
    let time = resets.format("%H:%M");
    if resets.date_naive() == today {
        return format!("{} {time}", tr("Đặt lại lúc", "Resets at"));
    }
    format!("{} {time} {}", tr("Đặt lại lúc", "Resets at"), resets.format("%d/%m"))
}

fn help_rows(app: &App, width: usize) -> Rows {
    let theme = app.theme;
    let entry = |key: String, text: String| {
        let text = clip(&text, width.saturating_sub(17));
        (Line::from(vec![plain(format!("{key:<16} "), theme.text), plain(text, theme.muted)]), None)
    };
    let offers = commands::all(app.engine_commands());
    let mut rows: Rows = offers.into_iter().map(|offer| entry(offer.name, offer.description)).collect();
    rows.push((Line::default(), None));
    let keys = [
        ("@", tr("nhắc tới tệp hay thư mục", "mention a file or folder")),
        ("Shift+Enter", tr("xuống dòng (hoặc Ctrl+J)", "new line (or Ctrl+J)")),
        ("Alt+V", tr("dán ảnh từ clipboard", "paste an image")),
        ("Ctrl+O", tr("hiện đủ hoặc gọn", "show all or less")),
        ("Esc Esc", tr("dừng Peto; lúc rảnh thì quay lại một tin cũ", "stop Peto; when idle, go back to a message")),
        ("↑", tr("tin đã gửi, hoặc lấy lại tin đang chờ", "earlier messages, or take back a waiting one")),
        ("PageUp, chuột", tr("cuộn hội thoại; kéo chuột để chép", "scroll; drag to copy")),
    ];
    rows.extend(keys.map(|(key, text)| entry(key.into(), text.into())));
    rows
}

fn sign_in_rows(app: &App, width: usize) -> Rows {
    let theme = app.theme;
    let text = |text: &str, color| -> Rows {
        wrap_plain(text, color, width).into_iter().map(|spans| (Line::from(spans), None)).collect()
    };
    if app.signed_in() {
        let name = app.account_name.clone();
        return text(&format!("{} {name}.", tr("Đang đăng nhập:", "Signed in as")), theme.text);
    }
    let phase = app.account.as_ref().and_then(|state| state.attempt.as_ref()).map(|attempt| attempt.phase);
    if let Some(url) = app.sign_in_url() {
        let mut rows = text(
            tr(
                "Bấm Cho phép trên trang vừa mở trong trình duyệt.",
                "Press Allow on the page that opened in your browser.",
            ),
            theme.text,
        );
        rows.push((Line::default(), None));
        rows.extend(text(&url, theme.primary));
        rows.push((Line::default(), None));
        rows.extend(text(
            tr("Enter mở lại trang · c chép địa chỉ", "Enter reopens it · c copies the address"),
            theme.faint,
        ));
        return rows;
    }
    let message = match phase {
        Some(Phase::Initializing | Phase::Exchanging | Phase::Committing) => {
            return text(tr("Đang hỏi Peto…", "Asking Peto…"), theme.muted);
        }
        Some(Phase::Failed) => tr("Đăng nhập chưa được. ", "Sign-in failed. "),
        Some(Phase::Expired) => tr("Mã đã hết hạn. ", "The code expired. "),
        Some(Phase::Cancelled) => tr("Đã hủy đăng nhập. ", "Sign-in was cancelled. "),
        _ => "",
    };
    let mut rows = text(message, theme.warning);
    rows.extend(text(
        tr(
            "Dùng chung tài khoản với app Peto Agent: đăng nhập một lần cho cả hai.",
            "Shared with the Peto Agent app: one sign-in serves both.",
        ),
        theme.text,
    ));
    rows.push((Line::default(), None));
    rows.extend(text(tr("Enter để mở trình duyệt và đăng nhập", "Enter opens the browser to sign in"), theme.primary));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_retry_says_why_and_when() {
        let retry = |code: &str, status, most, until| Retry { number: 2, most, code: code.into(), status, until };
        let busy = retry("SERVER", Some(503), Some(5), Some(3_500.0));
        assert_eq!(retrying(&busy, 1_000.0), "Máy chủ đang bận, thử lại lần 2/5 sau 3s");
        assert_eq!(retrying(&busy, 9_000.0), "Máy chủ đang bận, đang thử lại lần 2/5");
        assert_eq!(retrying(&retry("TRANSPORT", None, None, None), 0.0), "Mất kết nối tới máy chủ, đang thử lại lần 2");
    }

    #[test]
    fn only_a_line_of_its_own_is_a_title() {
        assert_eq!(thought_title("**Reading the loader**\n\nIt keeps **Foo** and **A**."), Some("Reading the loader"));
        assert_eq!(thought_title("A heading such as **Foo** gives foo"), None);
        assert_eq!(thought_title("**Half a tit"), None);
        // One plain line per thought, shown when it is complete.
        let claude = "Working out the discount on a sale price.\nChecking the total";
        assert_eq!(thought_title(claude), Some("Working out the discount on a sale price"));
        assert_eq!(thought_title(&format!("{claude} again.\n")), Some("Checking the total again"));
        assert_eq!(thought_title("Đang xem tệp cấu hình.\n\n"), Some("Đang xem tệp cấu hình"));
        // A title wins over the paragraph below it, and a long paragraph or code is not a title.
        assert_eq!(thought_title("**Reading the loader**\n\nIt is short.\n"), Some("Reading the loader"));
        assert_eq!(thought_title(&format!("{}\n", "chữ ".repeat(40))), None);
        assert_eq!(thought_title("Trước đó.\n{ \"a\": 1 }\n"), None);
    }
}
