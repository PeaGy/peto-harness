//! Turns session entries into lines.
use ratatui::{
    style::Color,
    text::{Line, Span},
};
use serde_json::Value;

use super::{
    layout::{clean, clip, diff_row, line_diff, panel_row, panel_width, wrap, wrap_plain},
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
    if session.older_hidden && session.from == 0 {
        let text = tr("Phần đầu hội thoại không hiện ở đây.", "The start of this conversation is not shown.");
        out.push(Line::from(plain(format!("   {text}"), theme.faint)));
        previous = Some(false);
    }
    for entry in session.entries.iter().skip(session.from) {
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
        out.extend(cached(entry, &session.cwd, theme, width, expanded));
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
        Content::Tool(tool) => {
            // Asking where it is changes nothing that a person follows.
            let only_asks = tool.name == "working_directory" && tool.args["cd"].is_null();
            (tool.name == "todo_write" || only_asks) && tool.state != ToolState::Failed
        }
        Content::Think(_) => !expanded,
        _ => false,
    }
}

fn is_compact(content: &Content) -> bool {
    matches!(content, Content::Tool(tool) if !is_block(tool) && tool.name != "ask_user_question")
}

fn is_block(tool: &Tool) -> bool {
    let shown = matches!(tool.name.as_str(), "pwsh" | "bash" | "edit" | "write" | "apply_patch" | "exit_plan_mode");
    shown || tool.state == ToolState::Failed
}

fn cached(entry: &Entry, cwd: &str, theme: &Theme, width: u16, expanded: bool) -> Vec<Line<'static>> {
    let mut cache = entry.cache.borrow_mut();
    if let Some((at, mode, lines)) = cache.as_ref()
        && (*at, *mode) == (width, expanded)
    {
        return lines.clone();
    }
    let lines = render(&entry.content, cwd, theme, width as usize, expanded);
    *cache = Some((width, expanded, lines.clone()));
    lines
}

fn render(content: &Content, cwd: &str, theme: &Theme, width: usize, expanded: bool) -> Vec<Line<'static>> {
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
        Content::Tool(tool) => {
            Block { tool, cwd, theme, width, inner: panel_width(width), expanded, rows: vec![] }.lines()
        }
    }
}

fn say(text: &str, theme: &Theme, width: usize) -> Vec<Line<'static>> {
    markdown::render(text, theme, width.saturating_sub(6)).into_iter().map(indented).collect()
}

fn indented(mut spans: Vec<Span<'static>>) -> Line<'static> {
    spans.insert(0, Span::raw("   "));
    Line::from(spans)
}

/// One file of a patch, which names its files inside its text.
struct Patched<'a> {
    /// `Add`, `Update` or `Delete`, as the patch writes it.
    change: &'a str,
    path: &'a str,
    /// The new path of a renamed file.
    moved: Option<&'a str>,
    lines: Vec<&'a str>,
}

impl Patched<'_> {
    fn verb(&self) -> &'static str {
        match self.change {
            "Add" => tr("Viết", "Write"),
            "Delete" => tr("Xóa", "Delete"),
            _ => tr("Sửa", "Edit"),
        }
    }

    fn name(&self, folder: &str) -> String {
        let path = below(self.path, folder);
        self.moved.map_or(path.clone(), |new| format!("{path} → {}", below(new, folder)))
    }
}

/// The files of an `apply_patch` call, in order.
fn patched(args: &Value) -> Vec<Patched<'_>> {
    let mut files: Vec<Patched> = vec![];
    for line in args["input"].as_str().unwrap_or_default().lines() {
        let Some(mark) = line.strip_prefix("*** ") else {
            if let Some(file) = files.last_mut() {
                file.lines.push(line);
            }
            continue;
        };
        if let Some((change, path)) = mark.split_once(" File: ") {
            files.push(Patched { change, path: path.trim(), moved: None, lines: vec![] });
        } else if let (Some(file), Some(path)) = (files.last_mut(), mark.strip_prefix("Move to: ")) {
            file.moved = Some(path.trim());
        }
    }
    files
}

/// A path below `folder` without that folder. Models name files by their whole path.
fn below(path: &str, folder: &str) -> String {
    let plain = |text: &str| text.replace('/', "\\").to_lowercase();
    let start = folder.trim_end_matches(['/', '\\']);
    let inside = !start.is_empty()
        && path.is_char_boundary(start.len().min(path.len()))
        && path.len() > start.len() + 1
        && plain(&path[..start.len()]) == plain(start)
        && path[start.len()..].starts_with(['/', '\\']);
    if inside { path[start.len() + 1..].replace('\\', "/") } else { path.into() }
}

/// Verb and object of a tool call, as shown in the conversation and in approval requests. Paths in `cwd` are shortened.
pub fn describe(name: &str, args: &Value, cwd: &str) -> (String, String) {
    let field = |key: &str| args[key].as_str().unwrap_or_default().to_string();
    let file = |key: &str| below(&field(key), cwd);
    let verb = |vietnamese, english| tr(vietnamese, english).to_string();
    match name {
        "read" => {
            let mut target = file("file_path");
            if let Some(first) = args["offset"].as_u64() {
                target += &format!(":{first}");
                if let Some(count) = args["limit"].as_u64() {
                    target += &format!("-{}", first + count.saturating_sub(1));
                }
            }
            (verb("Đọc", "Read"), target)
        }
        "read_image" => (verb("Xem ảnh", "View image"), file("file_path")),
        "edit" => (verb("Sửa", "Edit"), file("file_path")),
        "apply_patch" => {
            let files = patched(args);
            let same = files.iter().all(|file| file.change == files[0].change);
            // A permission question must not hide a deletion among edits.
            let name = |file: &Patched| match same {
                true => file.name(cwd),
                false => format!("{} ({})", file.name(cwd), file.verb().to_lowercase()),
            };
            let lead = files.first().filter(|_| same).map_or(tr("Sửa", "Edit"), Patched::verb);
            (lead.into(), files.iter().map(name).collect::<Vec<_>>().join(", "))
        }
        "write" => (verb("Viết", "Write"), file("file_path")),
        "grep" => {
            let place = file("path");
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
        "exit_plan_mode" => (verb("Trình kế hoạch", "Present the plan"), String::new()),
        "working_directory" => (verb("Chuyển thư mục", "Change directory"), file("cd")),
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
    cwd: &'a str,
    theme: &'a Theme,
    width: usize,
    inner: usize,
    expanded: bool,
    rows: Vec<Line<'static>>,
}

impl Block<'_> {
    fn lines(mut self) -> Vec<Line<'static>> {
        let (verb, target) = describe(&self.tool.name, &self.tool.args, self.cwd);
        let target = clean(&target).replace('\n', " ");
        let theme = self.theme;
        if self.tool.name == "ask_user_question" && self.tool.state == ToolState::Done {
            return self.answers();
        }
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
            "exit_plan_mode" => {
                // Always whole: this is what the user is asked to approve.
                for spans in markdown::render(argument("plan"), theme, self.inner) {
                    self.row(spans);
                }
            }
            "edit" => {
                self.heading(&verb, &target, String::new());
                let mut diff: Vec<_> = line_diff(argument("old_string"), argument("new_string"))
                    .into_iter()
                    .map(|(sign, line)| diff_row(sign, line, theme, self.width))
                    .collect();
                let cut = self.cut(diff.len(), SHORT_BLOCK * 2);
                diff.truncate(diff.len() - cut);
                diff.into_iter().for_each(|spans| self.row(spans));
                self.more(cut);
            }
            "apply_patch" => {
                for file in patched(&self.tool.args) {
                    let size = match file.change {
                        "Add" => format!("  {} {}", file.lines.len(), tr("dòng", "lines")),
                        _ => String::new(),
                    };
                    self.heading(file.verb(), &file.name(self.cwd), size);
                    if file.change == "Add" && !self.expanded {
                        continue;
                    }
                    let changed = file.lines.iter().filter(|line| !line.starts_with("@@"));
                    let mut diff: Vec<_> = changed
                        .map(|line| {
                            let sign = line.chars().next().filter(|sign| matches!(sign, '+' | '-')).unwrap_or(' ');
                            diff_row(sign, line.strip_prefix(['+', '-', ' ']).unwrap_or(line), theme, self.width)
                        })
                        .collect();
                    let cut = self.cut(diff.len(), SHORT_BLOCK * 2);
                    diff.truncate(diff.len() - cut);
                    diff.into_iter().for_each(|spans| self.row(spans));
                    self.more(cut);
                }
            }
            "write" => {
                let body = argument("content").to_string();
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

    /// The questions Peto asked and what the user answered.
    fn answers(self) -> Vec<Line<'static>> {
        let theme = self.theme;
        let result: Value = serde_json::from_str(&self.tool.output).unwrap_or_default();
        let given = |id: &Value| {
            let answer = result["answers"].as_array().into_iter().flatten().find(|answer| answer["id"] == *id)?;
            let mut parts: Vec<&str> =
                answer["selected"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            parts.extend(answer["custom"].as_str());
            Some(parts.join(", ").replace(" (Recommended)", ""))
        };
        let mut rows = vec![];
        for question in self.tool.args["questions"].as_array().into_iter().flatten() {
            let text = clean(question["question"].as_str().unwrap_or_default());
            let mut asked = wrap_plain(&text, theme.muted, self.width.saturating_sub(8)).into_iter();
            if let Some(mut first) = asked.next() {
                first.insert(0, plain("? ", theme.muted));
                rows.push(indented(first));
            }
            rows.extend(asked.map(|mut spans| {
                spans.insert(0, Span::raw("  "));
                indented(spans)
            }));
            let answer = given(&question["id"]).unwrap_or_default();
            for mut spans in wrap_plain(&clean(&answer), theme.text, self.width.saturating_sub(8)) {
                spans.insert(0, Span::raw("  "));
                rows.push(indented(spans));
            }
        }
        rows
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
        if self.tool.state == ToolState::Failed
            && let Some(plainly) = plain_failure(&text)
        {
            return self.row(vec![plain(plainly, color)]);
        }
        let blocked = tr("Bị chặn: ngoài phạm vi dự án.", "Blocked: outside the project.");
        // The bracketed lines are notes to the model.
        let readable = |line: &'_ str| match line {
            "[stderr]" => None,
            _ if line.starts_with("[sandbox: file access denied") => Some(blocked.to_string()),
            _ if line.starts_with("[sandbox: escalation available") => None,
            _ => match line.strip_prefix("[exit code: ").and_then(|rest| rest.strip_suffix(']')) {
                Some(code) => Some(format!("{} {code}", tr("Mã thoát", "Exit code"))),
                None => Some(line.to_string()),
            },
        };
        let lines = text.lines().map(str::trim_end).filter(|line| !line.is_empty());
        let lines: Vec<String> = lines.filter_map(readable).collect();
        if lines.iter().all(|line| line == "(no output)") {
            return;
        }
        // The end of a command's output is the part that says how it went.
        let cut = self.cut(lines.len(), SHORT_BLOCK);
        self.more(cut);
        for line in &lines[cut..] {
            if self.expanded {
                wrap(vec![plain(line.as_str(), color)], self.inner).into_iter().for_each(|spans| self.row(spans));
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
    pub remark: Option<&'a str>,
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
    if let Some(remark) = names.remark {
        words.extend(wrap(vec![plain(remark, theme.warning)], room));
    }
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

/// The engine's own messages about a call that gave no result, in the interface language.
fn plain_failure(output: &str) -> Option<&'static str> {
    let output = output.strip_prefix("Error: ").unwrap_or(output);
    if output == "tool call aborted" {
        Some(tr("Đã dừng trước khi có kết quả.", "Stopped before it gave a result."))
    } else if output.starts_with("The tool call was interrupted") {
        Some(tr("Bị ngắt giữa chừng, không rõ kết quả.", "Interrupted; its result is unknown."))
    } else if output.contains(" search failed (") && output.contains("cannot find the path") {
        Some(tr("Không có đường dẫn này để tìm.", "There is no such path to search."))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{super::theme::DARK, *};

    #[test]
    fn failures_of_the_engine_are_said_plainly() {
        assert_eq!(plain_failure("Error: tool call aborted"), Some("Đã dừng trước khi có kết quả."));
        assert!(plain_failure("The tool call was interrupted after it was recorded, but").is_some());
        let search = "Error: glob search failed (exit 2): rg: C:\\x: The system cannot find the path specified.";
        assert_eq!(plain_failure(search), Some("Không có đường dẫn này để tìm."));
        assert_eq!(plain_failure("Error: something else"), None);
    }

    fn shown(name: &str, args: Value, output: &str) -> Vec<String> {
        let state = ToolState::Done;
        let tool = Tool { call: "c".into(), name: name.into(), args, state, output: output.into() };
        let lines = render(&Content::Tool(tool), "C:\\Dự Án", &DARK, 80, false);
        lines.iter().map(|line| line.to_string().replace('┃', "").trim().to_string()).collect()
    }

    #[test]
    fn paths_in_the_project_are_short() {
        assert_eq!(shown("read", json!({ "file_path": "c:/dự án/src/a.rs" }), ""), ["→ Đọc src/a.rs"]);
        assert_eq!(shown("read", json!({ "file_path": "C:\\Dự Án khác\\a.rs" }), ""), ["→ Đọc C:\\Dự Án khác\\a.rs"]);
        assert_eq!(below("C:\\ê", "C:\\Dự Án"), "C:\\ê");
        assert_eq!(describe("write", &json!({ "file_path": "C:\\Dự Án\\a" }), "").1, "C:\\Dự Án\\a");
    }

    #[test]
    fn a_plan_is_shown_whole() {
        let plan = format!("# Kế hoạch\n\n{}", (0..60).map(|n| format!("- bước {n}\n")).collect::<String>());
        let rows = shown("exit_plan_mode", json!({ "plan": plan }), "{}");
        assert!(rows.first().unwrap().contains("Kế hoạch") && rows.last().unwrap().contains("bước 59"));
    }

    #[test]
    fn questions_keep_their_answers() {
        let args = json!({ "questions": [{ "id": "a", "question": "Màu gì?" }, { "id": "b", "question": "Tên?" }] });
        let output =
            r#"{"answers":[{"id":"a","selected":["Xanh (Recommended)"]},{"id":"b","selected":[],"custom":"Gửi"}]}"#;
        assert_eq!(shown("ask_user_question", args, output), ["? Màu gì?", "Xanh", "? Tên?", "Gửi"]);
    }

    #[test]
    fn notes_to_the_model_become_words_for_people() {
        let output = "[stderr]\nlỗi\n[sandbox: file access denied under workspace-write mode]\n\
                      [sandbox: escalation available — retry]\n[exit code: 1]";
        let rows = shown("pwsh", json!({ "command": "x" }), output);
        assert_eq!(rows, ["$ x", "lỗi", "Bị chặn: ngoài phạm vi dự án.", "Mã thoát 1"]);
    }

    #[test]
    fn a_patch_names_every_file_it_changes() {
        let patch = "*** Begin Patch\n*** Add File: C:\\Dự Án\\mới.txt\n+một\n+hai\n*** Update File: a.py\n*** Move to: b.py\n@@\n x = 1\n-y = 2\n\
                     +y = 3\n*** Delete File: D:\\cũ.txt\n*** End Patch";
        let args = json!({ "input": patch });
        let rows = shown("apply_patch", args.clone(), "Success.");
        assert_eq!(rows[0], "← Viết mới.txt  2 dòng");
        assert_eq!(rows[1], "← Sửa a.py → b.py");
        assert!(rows[3].starts_with("- y = 2") && rows[4].starts_with("+ y = 3"), "{rows:?}");
        assert_eq!(rows[5], "← Xóa D:\\cũ.txt");
        // The permission question uses the same words.
        assert_eq!(
            describe("apply_patch", &args, "").1,
            "C:\\Dự Án\\mới.txt (viết), a.py → b.py (sửa), D:\\cũ.txt (xóa)"
        );
        let gone = json!({ "input": "*** Begin Patch\n*** Delete File: b\n*** End Patch" });
        assert_eq!(describe("apply_patch", &gone, ""), ("Xóa".into(), "b".into()));
    }
}
