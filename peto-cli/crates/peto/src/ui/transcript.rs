//! Turns session entries into lines.
use ratatui::{
    style::Color,
    text::{Line, Span},
};
use serde_json::Value;

use super::{
    layout::{clean, clip, diff_row, panel_row, panel_width, wrap, wrap_plain},
    markdown, mascot,
    theme::{Theme, bold, plain},
};
use crate::{
    lang::tr,
    session::{Content, Entry, Session, Tool, ToolState},
};

/// Lines of command output or diff shown before a block is cut. Expanded mode shows everything.
const SHORT_BLOCK: usize = 8;

/// Every line of the conversation at this width. `asked` is a tool call shown in the request panel instead.
pub fn lines(session: &Session, asked: Option<&str>, theme: &Theme, width: u16, expanded: bool) -> Vec<Line<'static>> {
    let mut out = vec![];
    let mut previous = None;
    if session.older_hidden {
        let text = tr("Phần đầu hội thoại không hiện ở đây.", "The start of this conversation is not shown.");
        out.push(Line::from(plain(format!("   {text}"), theme.faint)));
        previous = Some(false);
    }
    for entry in &session.entries {
        let shown_below = matches!(&entry.content, Content::Tool(tool) if Some(tool.call.as_str()) == asked);
        if shown_below || hidden(&entry.content, expanded) {
            continue;
        }
        let compact = is_compact(&entry.content);
        // Consecutive one-line tools stay together; everything else gets an empty line before it.
        if previous.is_some_and(|previous| !(compact && previous)) {
            out.push(Line::default());
        }
        previous = Some(compact);
        out.extend(cached(entry, theme, width, expanded));
    }
    if let Some(live) = &session.live {
        let text = live.text.trim_end();
        if !text.is_empty() {
            if previous.is_some() {
                out.push(Line::default());
            }
            out.extend(say(text, theme, width as usize));
        }
    }
    out
}

fn hidden(content: &Content, expanded: bool) -> bool {
    match content {
        // The current task list sits above the prompt.
        Content::Tool(tool) => tool.name == "todo_write" && tool.state != ToolState::Failed,
        Content::Think(_) => !expanded,
        _ => false,
    }
}

fn is_compact(content: &Content) -> bool {
    matches!(content, Content::Tool(tool) if !is_block(tool))
}

fn is_block(tool: &Tool) -> bool {
    matches!(tool.name.as_str(), "pwsh" | "bash" | "edit" | "write" | "apply_patch") || tool.state == ToolState::Failed
}

fn cached(entry: &Entry, theme: &Theme, width: u16, expanded: bool) -> Vec<Line<'static>> {
    let mut cache = entry.cache.borrow_mut();
    if let Some((at, mode, lines)) = cache.as_ref()
        && (*at, *mode) == (width, expanded)
    {
        return lines.clone();
    }
    let lines = render(&entry.content, theme, width as usize, expanded);
    *cache = Some((width, expanded, lines.clone()));
    lines
}

fn render(content: &Content, theme: &Theme, width: usize, expanded: bool) -> Vec<Line<'static>> {
    match content {
        Content::User { text, images } => {
            let row = |spans| panel_row(spans, theme.primary, theme.panel, width);
            let mut rows = vec![row(vec![])];
            rows.extend(wrap_plain(&clean(text), theme.text, panel_width(width)).into_iter().map(row));
            // Pictures attached here already show as a chip in the text.
            if *images > 0 && !text.contains(&format!("[{} ", tr("Ảnh", "Image"))) {
                rows.push(row(vec![plain(format!("{images} {}", tr("ảnh", "image(s)")), theme.info)]));
            }
            rows.push(row(vec![]));
            rows
        }
        Content::Say(text) => say(text, theme, width),
        Content::Think(text) => {
            let mut rows = vec![indented(vec![plain(tr("Suy nghĩ", "Thinking"), theme.faint)])];
            rows.extend(wrap_plain(&clean(text), theme.muted, width.saturating_sub(6)).into_iter().map(indented));
            rows
        }
        Content::Notice { text, error } => {
            let color = if *error { theme.error } else { theme.muted };
            let mark = if *error { "✕ " } else { "· " };
            wrap_plain(&clean(text), color, width.saturating_sub(8))
                .into_iter()
                .enumerate()
                .map(|(index, mut spans)| {
                    spans.insert(0, plain(if index == 0 { mark } else { "  " }, color));
                    indented(spans)
                })
                .collect()
        }
        Content::Tool(tool) => Block::new(tool, theme, width, expanded).lines(),
    }
}

fn say(text: &str, theme: &Theme, width: usize) -> Vec<Line<'static>> {
    markdown::render(text, theme, width.saturating_sub(6)).into_iter().map(indented).collect()
}

fn indented(mut spans: Vec<Span<'static>>) -> Line<'static> {
    spans.insert(0, Span::raw("   "));
    Line::from(spans)
}

/// Verb and object of a tool call, as shown in the conversation and in approval requests.
pub fn describe(name: &str, args: &Value) -> (String, String) {
    let field = |key: &str| args[key].as_str().unwrap_or_default().to_string();
    let verb = |vietnamese, english| tr(vietnamese, english).to_string();
    match name {
        "read" => {
            let mut target = field("file_path");
            if let Some(first) = args["offset"].as_u64() {
                target += &format!(":{first}");
                if let Some(count) = args["limit"].as_u64() {
                    target += &format!("-{}", first + count.saturating_sub(1));
                }
            }
            (verb("Đọc", "Read"), target)
        }
        "read_image" => (verb("Xem ảnh", "View image"), field("file_path")),
        "edit" | "apply_patch" => (verb("Sửa", "Edit"), field("file_path")),
        "write" => (verb("Viết", "Write"), field("file_path")),
        "grep" => {
            let place = field("path");
            let place = if place.is_empty() { place } else { format!("  {} {place}", tr("trong", "in")) };
            (verb("Tìm", "Search"), format!("“{}”{place}", field("pattern")))
        }
        "glob" => (verb("Liệt kê", "List"), field("pattern")),
        "pwsh" | "bash" => (verb("Chạy", "Run"), field("command")),
        "web_search" => (verb("Tìm trên web", "Search the web"), field("query")),
        "web_fetch" => (verb("Mở trang", "Open page"), field("url")),
        "skill" => (verb("Dùng skill", "Use skill"), field("name")),
        "subagent" | "subagent_fork" => {
            let task = field("description");
            (verb("Giao việc", "Delegate"), if task.is_empty() { field("prompt") } else { task })
        }
        "ask_user_question" => (verb("Hỏi bạn", "Ask you"), String::new()),
        "working_directory" => (verb("Chuyển thư mục", "Change directory"), field("path")),
        "job_output" | "job_kill" | "job_list" => (verb("Lệnh nền", "Background command"), field("job_id")),
        _ => {
            let first = args.as_object().and_then(|args| args.values().find_map(Value::as_str)).unwrap_or_default();
            (name.replace('_', " "), first.to_string())
        }
    }
}

/// Lays out one tool call.
struct Block<'a> {
    tool: &'a Tool,
    theme: &'a Theme,
    width: usize,
    inner: usize,
    expanded: bool,
    rows: Vec<Line<'static>>,
}

impl<'a> Block<'a> {
    fn new(tool: &'a Tool, theme: &'a Theme, width: usize, expanded: bool) -> Self {
        Block { tool, theme, width, inner: panel_width(width), expanded, rows: vec![] }
    }

    fn lines(mut self) -> Vec<Line<'static>> {
        let (verb, target) = describe(&self.tool.name, &self.tool.args);
        let target = clean(&target).replace('\n', " ");
        let theme = self.theme;
        if !is_block(self.tool) {
            let mark = if self.tool.state == ToolState::Running { "~ " } else { "→ " };
            let room = self.width.saturating_sub(8 + verb.chars().count());
            return vec![indented(vec![
                plain(mark, theme.muted),
                plain(format!("{verb} "), theme.muted),
                plain(clip(&target, room), theme.text),
            ])];
        }
        let argument = |key: &str| self.tool.args[key].as_str().unwrap_or_default();
        match self.tool.name.as_str() {
            "pwsh" | "bash" => {
                let description = argument("description");
                if !description.is_empty() {
                    self.row(vec![plain(clip(&format!("# {description}"), self.inner), theme.muted)]);
                }
                let mut command = wrap_plain(&clean(argument("command")), theme.text, self.inner.saturating_sub(2));
                let cut = self.cut(command.len(), SHORT_BLOCK);
                command.truncate(command.len() - cut);
                for (index, mut spans) in command.into_iter().enumerate() {
                    spans.insert(0, plain(if index == 0 { "$ " } else { "  " }, theme.muted));
                    self.row(spans);
                }
                self.more(cut);
                self.output(theme.muted);
                return self.rows;
            }
            "edit" => {
                self.heading(&verb, &target, String::new());
                let side = |text: &str, sign| {
                    text.lines().map(|line| diff_row(sign, line, theme, self.width)).collect::<Vec<_>>()
                };
                let mut diff = side(argument("old_string"), '-');
                diff.extend(side(argument("new_string"), '+'));
                let cut = self.cut(diff.len(), SHORT_BLOCK * 2);
                diff.truncate(diff.len() - cut);
                diff.into_iter().for_each(|spans| self.row(spans));
                self.more(cut);
            }
            "write" | "apply_patch" => {
                let body = self.tool.args["content"].as_str().unwrap_or(argument("patch")).to_string();
                self.heading(&verb, &target, format!("  {} {}", body.lines().count(), tr("dòng", "lines")));
                if self.expanded {
                    body.lines().for_each(|line| self.row(diff_row('+', line, theme, self.width)));
                }
            }
            _ => self.heading(&verb, &target, String::new()),
        }
        if self.tool.state == ToolState::Failed {
            self.output(theme.error);
        }
        self.rows
    }

    fn row(&mut self, spans: Vec<Span<'static>>) {
        let bar = match self.tool.state {
            ToolState::Running => self.theme.muted,
            ToolState::Done => self.theme.border,
            ToolState::Failed => self.theme.error,
        };
        self.rows.push(panel_row(spans, bar, self.theme.panel, self.width));
    }

    fn heading(&mut self, verb: &str, target: &str, size: String) {
        let room = self.inner.saturating_sub(verb.chars().count() + 4 + size.chars().count());
        self.row(vec![
            plain(format!("← {verb} "), self.theme.muted),
            plain(clip(target, room), self.theme.text),
            plain(size, self.theme.faint),
        ]);
    }

    fn cut(&self, count: usize, limit: usize) -> usize {
        if self.expanded { 0 } else { count.saturating_sub(limit) }
    }

    fn more(&mut self, cut: usize) {
        if cut > 0 {
            let text = tr("dòng nữa (Ctrl+O để xem hết)", "more lines (Ctrl+O shows all)");
            self.row(vec![plain(format!("… {cut} {text}"), self.theme.faint)]);
        }
    }

    fn output(&mut self, color: Color) {
        if self.tool.output.contains("the user rejected") {
            self.row(vec![plain(tr("Bạn đã từ chối.", "You refused this."), self.theme.warning)]);
            return;
        }
        let text = clean(&self.tool.output);
        let lines: Vec<&str> = text.lines().map(str::trim_end).filter(|line| !line.is_empty()).collect();
        if lines == ["(no output)"] {
            return;
        }
        // The end of a command's output is the part that says how it went.
        let cut = self.cut(lines.len(), SHORT_BLOCK);
        self.more(cut);
        for line in &lines[cut..] {
            if self.expanded {
                wrap(vec![plain(*line, color)], self.inner).into_iter().for_each(|spans| self.row(spans));
            } else {
                self.row(vec![plain(clip(line, self.inner), color)]);
            }
        }
    }
}

/// What the first screen says about this window.
pub struct Names<'a> {
    pub version: &'a str,
    pub newer: Option<&'a str>,
    pub folder: &'a str,
    pub account: &'a str,
}

/// The first screen of an empty conversation, with Peto's picture where it fits.
pub fn welcome(theme: &Theme, names: &Names, width: u16, height: u16) -> Vec<Line<'static>> {
    const LOGO: [&str; 2] = ["█▀█ █▀▀ ▀█▀ █▀█", "█▀▀ ██▄  █  █▄█"];
    let art = mascot::fitting(width as usize, height as usize);
    let room = (width as usize).saturating_sub(art.first().map_or(0, |row| row.len() + 3) + 4);
    let mut words: Vec<Vec<Span<'static>>> = LOGO.map(|line| vec![bold(line, theme.primary)]).into();
    words.push(vec![]);
    let mut name = vec![bold("Peto Agent", theme.text), plain(format!(" {}", names.version), theme.muted)];
    if let Some(newer) = names.newer {
        name.push(plain(format!("  ·  {} {newer}, /update", tr("có bản", "new version")), theme.warning));
    }
    words.push(name);
    let Names { folder, account, .. } = names;
    let place = if account.is_empty() { folder.to_string() } else { format!("{folder}  ·  {account}") };
    words.push(vec![plain(clip(&place, room), theme.muted)]);
    words.push(vec![]);
    let hints = [
        ("/resume", tr("mở phiên cũ, cả phiên từ app", "open a past session, the app's too")),
        ("/model", tr("đổi model và mức suy nghĩ", "change model and effort")),
        ("@", tr("nhắc tới một tệp", "mention a file")),
        ("/help", tr("mọi lệnh và phím", "every command and key")),
    ];
    for (key, text) in hints {
        words.push(vec![plain(format!("{key:<10}"), theme.text), plain(text, theme.muted)]);
    }
    let mut out = vec![Line::default()];
    if art.is_empty() {
        out.push(Line::default());
        out.extend(words.into_iter().map(indented));
        return out;
    }
    let above = (art.len().saturating_sub(words.len())) / 2;
    let mut words = words.into_iter();
    for (index, row) in art.iter().enumerate() {
        let mut spans = mascot::spans(row);
        spans.push(Span::raw("   "));
        if index >= above {
            spans.extend(words.next().unwrap_or_default());
        }
        out.push(Line::from([vec![Span::raw(" ")], spans].concat()));
    }
    out
}
