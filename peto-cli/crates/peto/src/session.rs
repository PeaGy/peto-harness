//! The open session as the terminal shows it: a fold over the engine's `session/follow` stream.
use std::cell::RefCell;

use anyhow::Result;
use ratatui::text::Line;
use serde_json::Value;

use crate::{api, lang::tr};

#[derive(Debug, PartialEq)]
pub enum Content {
    User { text: String, images: usize },
    Say(String),
    Think(String),
    Tool(Tool),
    Notice { text: String, error: bool },
}

#[derive(Debug, PartialEq)]
pub struct Tool {
    pub call: String,
    pub name: String,
    pub args: Value,
    pub state: ToolState,
    pub output: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ToolState {
    Running,
    Done,
    Failed,
}

/// Rendered lines of one entry for one width and display mode.
type Cached = Option<(u16, bool, Vec<Line<'static>>)>;

pub struct Entry {
    pub content: Content,
    pub cache: RefCell<Cached>,
}

impl Entry {
    fn new(content: Content) -> Entry {
        Entry { content, cache: RefCell::default() }
    }
}

/// The answer being streamed. Its durable message replaces it.
#[derive(Default)]
pub struct Live {
    attempt: String,
    next_index: f64,
    pub text: String,
    pub thinking: String,
    /// A tool call is being written, so text has ended.
    pub tool: Option<Draft>,
}

/// A tool call as far as it is written.
#[derive(Default)]
pub struct Draft {
    id: String,
    pub name: String,
    /// The start of a JSON object, cut off anywhere.
    args: String,
}

impl Draft {
    /// The file the call names, once its whole path is written.
    pub fn file(&self) -> Option<String> {
        let (_, rest) = self.args.split_once("\"file_path\"")?;
        let mut values = serde_json::Deserializer::from_str(rest.trim_start().strip_prefix(':')?).into_iter::<String>();
        values.next()?.ok()
    }

    /// Lines of file content written so far.
    pub fn lines(&self) -> usize {
        let content = ["\"content\"", "\"new_string\"", "\"input\""];
        let start = content.iter().find_map(|key| self.args.find(key).map(|at| at + key.len()));
        let Some(rest) = start.map(|start| &self.args[start..]) else { return 0 };
        // `\\n` in a string is a backslash and an n, not a line break.
        let mut escaped = false;
        let mut breaks = 0;
        for letter in rest.chars() {
            breaks += usize::from(escaped && letter == 'n');
            escaped = !escaped && letter == '\\';
        }
        breaks + 1
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Todo {
    pub text: String,
    pub status: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Queued {
    pub id: String,
    pub text: String,
}

/// A turn the user started, and where the conversation stood before it.
#[derive(Clone, Debug, PartialEq)]
pub struct Turn {
    /// The engine's number, which file undo uses too.
    pub number: u64,
    pub before: Boundary,
    pub text: String,
    pub images: usize,
}

impl Turn {
    /// The first written line of the message, for lists.
    pub fn first_line(&self) -> &str {
        self.text.lines().find(|line| !line.trim().is_empty()).unwrap_or_default().trim()
    }
}

/// The last event before a turn, which a fork that goes back to just before it keeps.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Boundary {
    /// Nothing came before: going back means a new session.
    #[default]
    Start,
    /// The event that ended the previous turn.
    At(f64),
    /// The previous turn is older than the history shown.
    Unknown,
}

/// What the caller must do after a frame.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Applied,
    /// The live answer lost frames; a new follow stream starts from a complete snapshot.
    Reopen,
}

#[derive(Default)]
pub struct Session {
    pub id: String,
    pub title: String,
    pub cwd: String,
    pub entries: Vec<Entry>,
    pub live: Option<Live>,
    /// Tool calls of the latest answer, by id: an approval can arrive before its `tool/call` event.
    proposed: Vec<(String, Value)>,
    pub running: bool,
    pub older_hidden: bool,
    pub provider: String,
    pub model: String,
    pub effort: Option<String>,
    pub permission: String,
    pub plan_mode: bool,
    pub todos: Vec<Todo>,
    pub queue: Vec<Queued>,
    /// Tokens the next request sends and the model's window.
    pub context: Option<(f64, f64)>,
    /// Estimated tokens of the system prompt, tool descriptions and conversation.
    pub breakdown: Option<(f64, f64, f64)>,
    /// What the session used so far: uncached input, output, cache reads, cache writes.
    pub usage: Option<(f64, f64, f64, f64)>,
    /// Turns the user started, oldest first, as far as the history shown reaches.
    pub turns: Vec<Turn>,
    /// Entries before this one are not drawn; a side question shows only what follows it.
    pub from: usize,
    /// The seq of the event being applied.
    seq: Option<f64>,
    last_end: Boundary,
    /// A turn has started and its first message from the user has not arrived yet.
    awaiting_user: bool,
    turn_number: u64,
}

impl Session {
    pub fn new(id: String, cwd: String) -> Session {
        Session { id, cwd, ..Session::default() }
    }

    /// Applies one item of `session/follow`.
    pub fn follow(&mut self, value: Value) -> Result<Outcome> {
        match serde_json::from_value::<api::SessionFollowResult>(value)? {
            api::SessionFollowResult::Snapshot { records, has_more, projections, assistant_stream, .. } => {
                self.reset(has_more);
                for record in records {
                    self.seq = Some(record.event.seq);
                    self.event(&record.event.type_, &record.event.data);
                }
                self.seq = None;
                if let Ok(Value::Object(values)) = serde_json::to_value(projections.values) {
                    for (key, value) in values {
                        self.projection(&key, &value);
                    }
                }
                if let Some(attempt) = assistant_stream.and_then(|stream| stream.active_attempt) {
                    let mut live =
                        Live { attempt: attempt.attempt_id, next_index: attempt.next_index, ..Live::default() };
                    attempt.stream.iter().for_each(|record| live.record(record));
                    self.live = Some(live);
                }
            }
            api::SessionFollowResult::Event { event } => {
                self.seq = Some(event.seq);
                self.event(&event.type_, &event.data);
                self.seq = None;
            }
            api::SessionFollowResult::AssistantStream { frame } => return Ok(self.frame(frame)),
        }
        Ok(Outcome::Applied)
    }

    /// Forgets what was shown before a snapshot. `older_hidden`: the snapshot does not start at the beginning.
    fn reset(&mut self, older_hidden: bool) {
        self.entries.clear();
        self.live = None;
        self.running = false;
        self.older_hidden = older_hidden;
        self.turns.clear();
        self.last_end = if older_hidden { Boundary::Unknown } else { Boundary::Start };
        self.awaiting_user = false;
    }

    fn frame(&mut self, frame: api::SessionFollowResultFrame) -> Outcome {
        match frame {
            api::SessionFollowResultFrame::Start { attempt_id, .. } => {
                self.live = Some(Live { attempt: attempt_id, ..Live::default() });
            }
            api::SessionFollowResultFrame::Chunk { attempt_id, index, chunk, .. } => {
                // Frames of an attempt that started before this stream opened have no beginning to append to.
                if let Some(live) = self.live.as_mut().filter(|live| live.attempt == attempt_id) {
                    if index != live.next_index {
                        return Outcome::Reopen;
                    }
                    live.next_index += 1.0;
                    live.chunk(&chunk);
                }
            }
            // The durable message may still be on its way; it retires the live text itself.
            api::SessionFollowResultFrame::End { .. } => {}
        }
        Outcome::Applied
    }

    /// Applies one durable session event.
    pub fn event(&mut self, kind: &str, data: &Value) {
        match kind {
            "turn/start" => {
                self.running = true;
                self.awaiting_user = true;
                self.turn_number = data["turn"].as_u64().unwrap_or_default();
            }
            "turn/end" => {
                self.running = false;
                self.awaiting_user = false;
                if let Some(seq) = self.seq {
                    self.last_end = Boundary::At(seq);
                }
                self.live = None;
                for entry in &mut self.entries {
                    if let Content::Tool(tool) = &mut entry.content
                        && tool.state == ToolState::Running
                    {
                        tool.state = ToolState::Failed;
                        entry.cache.take();
                    }
                }
                self.turn_end(&data["reason"]);
            }
            "user/message" => self.user(if data["message"].is_object() { &data["message"] } else { data }),
            "assistant/message" => {
                self.live = None;
                self.proposed.clear();
                for block in data["message"]["content"].as_array().into_iter().flatten() {
                    let text = block["text"].as_str().unwrap_or_default().trim_end();
                    match block["type"].as_str() {
                        Some("reasoning") if !text.is_empty() => self.push(Content::Think(text.into())),
                        Some("text") if !text.is_empty() => self.push(Content::Say(text.into())),
                        Some("tool-call") => {
                            let args = block["arguments"].as_str().unwrap_or_default();
                            let args = serde_json::from_str(args).unwrap_or_default();
                            self.proposed.push((string(&block["id"]), args));
                        }
                        _ => {}
                    }
                }
            }
            "assistant/attempt" => self.live = None,
            "tool/call" => self.push(Content::Tool(Tool {
                call: string(&data["callId"]),
                name: string(&data["name"]),
                args: serde_json::from_str(data["arguments"].as_str().unwrap_or_default()).unwrap_or_default(),
                state: ToolState::Running,
                output: String::new(),
            })),
            "tool/result" => {
                let message = &data["message"];
                let call = message["toolCallId"].as_str().unwrap_or_default();
                let found = self.entries.iter_mut().rev().find_map(|entry| match &mut entry.content {
                    Content::Tool(tool) if tool.call == call => Some((tool, &entry.cache)),
                    _ => None,
                });
                if let Some((tool, cache)) = found {
                    tool.state = if message["isError"] == true { ToolState::Failed } else { ToolState::Done };
                    tool.output = text_of(&message["content"]);
                    cache.take();
                }
            }
            "session/title" => self.title = string(&data["title"]),
            "compaction/summary" => {
                self.notice(tr("Đã tóm tắt phần đầu hội thoại.", "Compacted the earlier conversation."), false);
            }
            _ => {}
        }
    }

    fn user(&mut self, message: &Value) {
        let source = message["source"]["kind"].as_str().unwrap_or_default();
        if !matches!(source, "user" | "user-rpc") {
            return;
        }
        let images =
            message["content"].as_array().into_iter().flatten().filter(|block| block["type"] == "image").count();
        let text = text_of(&message["content"]);
        if images > 0 || !text.trim().is_empty() {
            // Messages sent while a turn runs join it; going back goes to the start of that turn.
            if std::mem::take(&mut self.awaiting_user) && self.last_end != Boundary::Unknown {
                self.turns.push(Turn { number: self.turn_number, before: self.last_end, text: text.clone(), images });
            }
            self.push(Content::User { text, images });
        }
    }

    fn turn_end(&mut self, reason: &Value) {
        match reason["kind"].as_str() {
            Some("aborted") => self.notice(tr("Đã dừng.", "Stopped."), false),
            Some("interrupted") => self.notice(
                tr(
                    "Engine bị tắt giữa chừng nên lượt này dừng lại. Nhắn “làm tiếp” nếu bạn muốn Peto làm tiếp.",
                    "The engine stopped, so this turn ended. Say “continue” if you want Peto to go on.",
                ),
                true,
            ),
            Some("blocked") => self.notice(tr("Lượt này bị chặn.", "This turn was blocked."), true),
            Some("max-tokens") => {
                self.notice(tr("Câu trả lời chạm giới hạn độ dài.", "The answer reached its length limit."), true);
            }
            Some("error") => {
                let message = reason["error"]["message"].as_str().unwrap_or("?");
                self.notice(without_code(message), true);
            }
            _ => {}
        }
    }

    /// Applies one changed projection, from a snapshot or the control stream.
    pub fn projection(&mut self, key: &str, value: &Value) {
        match key {
            "title" => {
                if let Some(title) = value.as_str() {
                    self.title = title.into();
                }
            }
            "permissions" => self.permission = string(&value["currentValue"]),
            "plan" => self.plan_mode = value["active"] == true,
            "modelSelection" => {
                let chosen = if value["next"].is_object() { &value["next"] } else { &value["lastUsed"] };
                if chosen.is_object() {
                    self.provider = string(&chosen["provider"]);
                    self.model = string(&chosen["model"]);
                    self.effort = chosen["reasoningEffort"].as_str().map(str::to_string);
                }
            }
            "workingDirectory" => {
                if let Some(cwd) = value.as_str() {
                    self.cwd = cwd.into();
                }
            }
            "contextPressure" => {
                let tokens = value["projectedTokens"].as_f64().or(value["pressureTokens"].as_f64());
                self.context = tokens.zip(value["contextWindow"].as_f64()).filter(|(_, window)| *window > 0.0);
            }
            "contextBreakdown" => {
                let part = |name: &str| value[name].as_f64().unwrap_or(0.0);
                self.breakdown =
                    value.is_object().then(|| (part("systemTokens"), part("toolsTokens"), part("messageTokens")));
            }
            "tokenUsage" => {
                let part = |name: &str| value[name].as_f64().unwrap_or(0.0);
                self.usage = value.is_object().then(|| {
                    (
                        part("uncachedInputTokens"),
                        part("outputTokens"),
                        part("cacheReadTokens"),
                        part("cacheWriteTokens"),
                    )
                });
            }
            "todos" => {
                let todo = |item: &Value| Todo { text: string(&item["content"]), status: string(&item["status"]) };
                self.todos = value.as_array().map(|items| items.iter().map(todo).collect()).unwrap_or_default();
            }
            "inbox" => {
                let lists = [&value["next-step"], &value["next-turn"]];
                let queued = |item: &Value| {
                    let source = item["source"]["kind"].as_str().unwrap_or_default();
                    matches!(source, "user" | "user-rpc")
                        .then(|| Queued { id: string(&item["id"]), text: text_of(&item["content"]) })
                };
                self.queue = lists.into_iter().filter_map(Value::as_array).flatten().filter_map(queued).collect();
            }
            _ => {}
        }
    }

    pub fn notice(&mut self, text: &str, error: bool) {
        self.push(Content::Notice { text: text.into(), error });
    }

    fn push(&mut self, content: Content) {
        self.entries.push(Entry::new(content));
    }

    /// The answer that ended the nth turn from the end, 1 for the latest. Remarks between tool calls do not count.
    pub fn answer(&self, from_end: usize) -> Option<&str> {
        let mut answers = vec![];
        let mut last = None;
        for entry in &self.entries {
            match &entry.content {
                Content::User { .. } => answers.extend(last.take()),
                Content::Say(text) => last = Some(text.as_str()),
                _ => {}
            }
        }
        answers.extend(last);
        answers.len().checked_sub(from_end).and_then(|index| answers.get(index).copied())
    }

    /// Arguments of a tool call, whether or not it has started.
    pub fn arguments(&self, call: &str) -> Option<&Value> {
        let started = self.entries.iter().rev().find_map(|entry| match &entry.content {
            Content::Tool(tool) if tool.call == call => Some(&tool.args),
            _ => None,
        });
        started.or_else(|| self.proposed.iter().find(|(id, _)| id == call).map(|(_, args)| args))
    }
}

impl Live {
    fn chunk(&mut self, chunk: &Value) {
        let text = chunk["text"].as_str().unwrap_or_default();
        match chunk["type"].as_str() {
            Some("text-delta") => {
                self.tool = None;
                self.text.push_str(text);
            }
            Some("reasoning-delta") => self.thinking.push_str(text),
            Some("tool-call-delta") => {
                self.draft(chunk, chunk["argumentsDelta"].as_str().unwrap_or_default());
            }
            _ => {}
        }
    }

    /// Applies one compact record of a snapshot's running attempt.
    fn record(&mut self, record: &Value) {
        let joined = || record["texts"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<String>();
        match record["type"].as_str() {
            Some("text-chunks") => self.text.push_str(&joined()),
            Some("reasoning-chunks") => self.thinking.push_str(&joined()),
            Some("tool-call-chunks") => {
                let args: String = record["args"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                self.draft(record, &args);
            }
            Some("chunk") => self.chunk(&record["chunk"]),
            _ => {}
        }
    }

    fn draft(&mut self, part: &Value, args: &str) {
        let id = part["id"].as_str().unwrap_or_default();
        // Some providers leave the id out of later parts.
        if !id.is_empty() && self.tool.as_ref().is_none_or(|draft| draft.id != id) {
            self.tool = Some(Draft { id: id.into(), ..Draft::default() });
        }
        let draft = self.tool.get_or_insert_default();
        if let Some(name) = part["name"].as_str() {
            draft.name = name.into();
        }
        draft.args.push_str(args);
    }
}

/// Provider failures start with a machine code such as `server_error: `; the words after it are for people.
fn without_code(message: &str) -> &str {
    match message.split_once(": ") {
        Some((code, rest)) if !rest.is_empty() && code.contains('_') && !code.contains(' ') => rest,
        _ => message,
    }
}

fn string(value: &Value) -> String {
    value.as_str().unwrap_or_default().into()
}

/// The text blocks of a message, in order.
pub fn text_of(content: &Value) -> String {
    content.as_array().into_iter().flatten().filter_map(|block| block["text"].as_str()).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn event(session: &mut Session, seq: f64, kind: &str, data: Value) {
        let frame = json!({ "type": "event", "event": { "seq": seq, "time": 0, "type": kind, "data": data } });
        session.follow(frame).unwrap();
    }

    fn user(text: &str) -> Value {
        json!({ "message": { "source": { "kind": "user" }, "content": [{ "type": "text", "text": text }] } })
    }

    #[test]
    fn follows_a_file_while_it_is_written() {
        let mut live = Live::default();
        let mut part = |text: &str| {
            live.chunk(&json!({ "type": "tool-call-delta", "id": "c1", "name": "write", "argumentsDelta": text }));
            let draft = live.tool.as_ref().unwrap();
            (draft.file(), draft.lines())
        };
        assert_eq!(part(""), (None, 0));
        assert_eq!(part(r#"{"file_path": "src/a"#), (None, 0));
        assert_eq!(part(r#"b.js", "content": "one\ntwo\"#), (Some("src/ab.js".into()), 2));
        assert_eq!(part(r#"nthree \\n same line"#), (Some("src/ab.js".into()), 3));
        // Another call starts over, and a part without an id belongs to the last one.
        live.chunk(&json!({ "type": "tool-call-delta", "id": "c2", "name": "pwsh", "argumentsDelta": "{" }));
        live.chunk(&json!({ "type": "tool-call-delta", "id": "", "argumentsDelta": "}" }));
        let draft = live.tool.unwrap();
        assert_eq!((draft.name.as_str(), draft.args.as_str()), ("pwsh", "{}"));
    }

    #[test]
    fn remembers_where_each_turn_began() {
        let mut session = Session::default();
        event(&mut session, 3.0, "turn/start", json!({}));
        event(&mut session, 5.0, "user/message", user("Sửa lỗi"));
        event(&mut session, 6.0, "user/message", user("thêm nữa"));
        event(&mut session, 9.0, "turn/end", json!({ "reason": { "kind": "completed" } }));
        event(&mut session, 10.0, "turn/start", json!({}));
        event(&mut session, 12.0, "user/message", user("Chạy test"));
        let starts: Vec<_> = session.turns.iter().map(|turn| (turn.before, turn.text.as_str())).collect();
        assert_eq!(starts, [(Boundary::Start, "Sửa lỗi"), (Boundary::At(9.0), "Chạy test")]);
    }

    #[test]
    fn turns_older_than_the_history_shown_are_not_offered() {
        let mut session = Session::default();
        session.reset(true);
        event(&mut session, 20.0, "turn/start", json!({}));
        event(&mut session, 21.0, "user/message", user("Giữa chừng"));
        event(&mut session, 24.0, "turn/end", json!({ "reason": { "kind": "completed" } }));
        event(&mut session, 25.0, "turn/start", json!({}));
        event(&mut session, 26.0, "user/message", user("Sau đó"));
        let starts: Vec<_> = session.turns.iter().map(|turn| (turn.before, turn.text.as_str())).collect();
        assert_eq!(starts, [(Boundary::At(24.0), "Sau đó")]);
    }
}
