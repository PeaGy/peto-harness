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

/// A model request that failed for now, which the engine sends again.
#[derive(Clone, Debug, PartialEq)]
pub struct Retry {
    /// 1 for the first repeat.
    pub number: u64,
    /// How many repeats the engine allows; none when it goes on without end.
    pub most: Option<u64>,
    /// The engine's failure code and the provider's HTTP status.
    pub code: String,
    pub status: Option<u64>,
    /// When the wait ends, in milliseconds since 1970; none once the request was sent again.
    pub until: Option<f64>,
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
    /// Set from a failed request until its repeat brings something.
    pub retry: Option<Retry>,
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
    /// The seq of the event being applied, and when it was written.
    seq: Option<f64>,
    time: f64,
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
                    self.time = record.event.time;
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
                    if !attempt.stream.is_empty() {
                        self.retry = None;
                    }
                    self.live = Some(live);
                }
            }
            api::SessionFollowResult::Event { event } => {
                self.seq = Some(event.seq);
                self.time = event.time;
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
        self.retry = None;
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
                    self.retry = None;
                }
            }
            // The durable message may still be on its way; it retires the live text itself.
            api::SessionFollowResultFrame::End { .. } => {}
        }
        Outcome::Applied
    }

    /// Applies one durable session event.
    pub fn event(&mut self, kind: &str, data: &Value) {
        // Stopping while the engine waits ends the turn without `llm/retry-started`.
        if matches!(kind, "turn/start" | "turn/end" | "step/start" | "step/end" | "assistant/message") {
            self.retry = None;
        }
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
            "llm/retry" => {
                self.retry = Some(Retry {
                    number: data["retry"].as_u64().unwrap_or(1),
                    most: data["maxRetries"].as_u64(),
                    code: string(&data["failure"]["code"]),
                    status: data["failure"]["status"].as_u64(),
                    until: Some(self.time + data["delayMs"].as_f64().unwrap_or(0.0)),
                });
            }
            "llm/retry-started" => {
                if let Some(retry) = &mut self.retry {
                    retry.until = None;
                }
            }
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
            Some("error") => self.notice(&failure(&reason["error"]), true),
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

/// What went wrong with a model request, from the engine's failure code and the provider's HTTP status.
pub fn trouble(code: &str, status: Option<u64>) -> &'static str {
    match (code, status) {
        ("RATE_LIMIT", _) | (_, Some(429 | 503 | 529)) => tr("Máy chủ đang bận", "The server is busy"),
        ("TIMEOUT", _) => tr("Máy chủ trả lời quá chậm", "The server took too long"),
        ("TRANSPORT" | "STREAM_CLOSED", _) => tr("Mất kết nối tới máy chủ", "The connection was lost"),
        ("SERVER", _) | (_, Some(400..)) => tr("Máy chủ gặp lỗi", "The server had an error"),
        _ => tr("Câu trả lời bị lỗi", "The answer was not usable"),
    }
}

/// A failure that ended a turn, in words for people: the server's own when it sent some.
fn failure(error: &Value) -> String {
    const NO_WORDS: [&str; 6] =
        ["TIMEOUT", "TRANSPORT", "STREAM_CLOSED", "EMPTY_RESPONSE", "INVALID_TOOL_ARGUMENTS", "MALFORMED_RESPONSE"];
    let message = error["message"].as_str().unwrap_or("?");
    if let Some(words) = from_body(message) {
        return words;
    }
    // A failure inside a stream starts with a machine code such as `server_error: `.
    if let Some((code, words)) = message.split_once(": ")
        && !words.is_empty()
        && code.contains(|letter: char| letter.is_ascii_lowercase())
        && code.chars().all(|letter| letter.is_ascii_lowercase() || letter.is_ascii_digit() || letter == '_')
    {
        return words.into();
    }
    // A proxy answers with a page, and a lost connection has only the engine's English words. Peto's server writes
    // Vietnamese, which the engine passes on under the same codes.
    let code = error["code"].as_str().unwrap_or_default();
    let page = message.contains("<html") || message.contains("<!DOCTYPE") || message.contains("(no body)");
    if page || (message.is_ascii() && NO_WORDS.contains(&code)) {
        let again = tr("Bạn thử lại sau nhé.", "Try again later.");
        return format!("{}. {again}", trouble(code, error["status"].as_u64()));
    }
    message.into()
}

/// The sentence in an HTTP error such as `peto API error (503): {"message": …}`, with or without an outer `error`.
fn from_body(message: &str) -> Option<String> {
    let body = &message[message.find('{')?..];
    let body = serde_json::Deserializer::from_str(body).into_iter::<Value>().next()?.ok()?;
    let words = body["error"]["message"].as_str().or(body["message"].as_str())?.trim();
    (!words.is_empty()).then(|| words.into())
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
    fn a_retry_is_shown_until_its_request_brings_something() {
        let failed = |retry: u64| {
            json!({ "retryId": "r", "retry": retry, "maxRetries": 5, "delayMs": 900,
                "failure": { "message": "busy", "code": "SERVER", "status": 503 } })
        };
        let start = json!({ "type": "assistant-stream", "frame": { "type": "start", "attemptId": "a2", "revision": 1,
            "startedAfterSeq": 3, "step": 0, "turn": 0 } });
        let chunk = json!({ "type": "assistant-stream", "frame": { "type": "chunk", "attemptId": "a2", "revision": 2,
            "index": 0, "time": 0, "chunk": { "type": "text-delta", "text": "Xin" } } });
        let mut session = Session::default();
        event(&mut session, 1.0, "turn/start", json!({ "turn": 0 }));
        event(&mut session, 2.0, "llm/retry", failed(1));
        let retry = session.retry.clone().unwrap();
        assert_eq!((retry.number, retry.most, retry.status, retry.until), (1, Some(5), Some(503), Some(900.0)));
        event(&mut session, 3.0, "llm/retry-started", json!({ "retryId": "r", "retry": 1 }));
        session.follow(start).unwrap();
        assert_eq!(session.retry.as_ref().unwrap().until, None);
        session.follow(chunk).unwrap();
        assert_eq!(session.retry, None);
        // Stopped while waiting: the engine writes no `llm/retry-started`.
        event(&mut session, 4.0, "llm/retry", failed(2));
        assert_eq!(session.retry.as_ref().unwrap().number, 2);
        event(&mut session, 5.0, "turn/end", json!({ "reason": { "kind": "aborted" } }));
        assert_eq!(session.retry, None);
    }

    #[test]
    fn a_failed_turn_is_said_in_words_for_people() {
        let said = |code: &str, status: Value, message: &str| {
            failure(&json!({ "code": code, "status": status, "message": message }))
        };
        let busy = r#"peto API error (503): {"message":"Đợi lâu quá. Thử lại nhé.","type":"server_error","code":null}"#;
        assert_eq!(said("SERVER", json!(503), busy), "Đợi lâu quá. Thử lại nhé.");
        assert_eq!(said("SERVER", json!(500), r#"500: {"error":{"message":"Overloaded"}}"#), "Overloaded");
        assert_eq!(said("PI_AI_ERROR", Value::Null, "server_error: Có lỗi."), "Có lỗi.");
        assert_eq!(said("TIMEOUT", Value::Null, "timeout: Peto nghĩ quá lâu."), "Peto nghĩ quá lâu.");
        // Newer engines pass on the server's sentence alone.
        assert_eq!(said("TIMEOUT", json!(408), "Gửi lên quá chậm."), "Gửi lên quá chậm.");
        assert_eq!(said("PETO_NO_RESEND", json!(502), "Có lỗi: thử lại nhé."), "Có lỗi: thử lại nhé.");
        let page = "peto API error (502): <!DOCTYPE html><html>…";
        assert_eq!(said("SERVER", json!(502), page), "Máy chủ gặp lỗi. Bạn thử lại sau nhé.");
        assert_eq!(said("TRANSPORT", Value::Null, "fetch failed"), "Mất kết nối tới máy chủ. Bạn thử lại sau nhé.");
        // Words the client does not know stay as they are.
        assert_eq!(said("PETO_USAGE_LIMIT", json!(429), "Hết mức dùng {tuần}."), "Hết mức dùng {tuần}.");
        assert_eq!(said("NO_ADAPTER", Value::Null, "No adapter: x"), "No adapter: x");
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
