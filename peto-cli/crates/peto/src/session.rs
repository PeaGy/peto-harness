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
    pub tool: Option<String>,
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
}

impl Session {
    pub fn new(id: String, cwd: String) -> Session {
        Session { id, cwd, ..Session::default() }
    }

    /// Applies one item of `session/follow`.
    pub fn follow(&mut self, value: Value) -> Result<Outcome> {
        match serde_json::from_value::<api::SessionFollowResult>(value)? {
            api::SessionFollowResult::Snapshot { records, has_more, projections, assistant_stream, .. } => {
                self.entries.clear();
                self.live = None;
                self.running = false;
                self.older_hidden = has_more;
                for record in records {
                    self.event(&record.event.type_, &record.event.data);
                }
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
            api::SessionFollowResult::Event { event } => self.event(&event.type_, &event.data),
            api::SessionFollowResult::AssistantStream { frame } => return Ok(self.frame(frame)),
        }
        Ok(Outcome::Applied)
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
            "turn/start" => self.running = true,
            "turn/end" => {
                self.running = false;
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
            self.push(Content::User { text, images });
        }
    }

    fn turn_end(&mut self, reason: &Value) {
        match reason["kind"].as_str() {
            Some("aborted") => self.notice(tr("Đã dừng.", "Stopped."), false),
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
                if let Some(name) = chunk["name"].as_str() {
                    self.tool = Some(name.into());
                }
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
            Some("tool-call-chunks") => self.tool = record["name"].as_str().map(str::to_string),
            Some("chunk") => self.chunk(&record["chunk"]),
            _ => {}
        }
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
