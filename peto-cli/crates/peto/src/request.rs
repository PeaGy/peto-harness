//! Requests the engine forwards to the user: approvals and questions.
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde_json::{Value, json};

use crate::{lang::tr, session::Session, ui::transcript::describe};

pub struct Request {
    pub event_id: String,
    pub kind: Kind,
    /// Highlighted button or option.
    pub selected: usize,
}

pub enum Kind {
    Approval(Approval),
    Questions { items: Vec<Question>, index: usize, answers: Vec<Value> },
}

/// A tool call that waits for permission. Its card in the conversation gives way to the request.
pub struct Approval {
    call: String,
    tool: String,
    reason: String,
    /// What allowing for the rest of the session covers; absent when the engine offers no such choice.
    pub grant: Option<String>,
}

/// What one approval button does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Once,
    Session,
    Refuse,
    FullAccess,
}

/// The words of an approval request.
#[derive(Debug, PartialEq)]
pub struct Wording {
    pub title: String,
    pub command: String,
    pub reason: String,
}

pub struct Question {
    id: String,
    pub header: String,
    pub text: String,
    /// Longer Markdown to read first, such as a plan.
    pub detail: String,
    pub options: Vec<Choice>,
    pub multiple: bool,
    pub checked: Vec<bool>,
    /// Free text typed instead of, or beside, the options.
    pub custom: String,
}

/// One option of a question.
pub struct Choice {
    /// What the engine expects back.
    value: String,
    /// What the user reads.
    pub label: String,
    pub description: String,
}

/// What a key decided.
#[derive(Debug, PartialEq)]
pub enum Decision {
    Waiting,
    /// Answer with this value.
    Answer(Value),
    /// Switch the session to full access, then allow.
    FullAccess,
    Dismiss,
}

impl Request {
    /// Reads a forwarded `approval/request` or `user-questions/request`; anything else is not for this client.
    pub fn parse(event: &str, event_id: &str, request: &Value) -> Option<Request> {
        let kind = match event {
            "approval/request" => {
                let field = |key: &str| request[key].as_str().unwrap_or_default().to_string();
                Kind::Approval(Approval {
                    call: field("callId"),
                    tool: field("toolName"),
                    reason: field("reason"),
                    grant: grant(&request["sessionGrant"]["scope"]),
                })
            }
            "user-questions/request" => {
                let items: Vec<Question> =
                    request["questions"].as_array().into_iter().flatten().map(Question::parse).collect();
                if items.is_empty() {
                    return None;
                }
                Kind::Questions { items, index: 0, answers: vec![] }
            }
            _ => return None,
        };
        Some(Request { event_id: event_id.into(), kind, selected: 0 })
    }

    /// The tool call this request is about.
    pub fn call(&self) -> Option<&str> {
        match &self.kind {
            Kind::Approval(approval) => Some(&approval.call),
            Kind::Questions { .. } => None,
        }
    }

    pub fn key(&mut self, key: KeyEvent) -> Decision {
        match &mut self.kind {
            Kind::Approval(approval) => {
                let choices = approval.choices();
                self.approval_key(key, &choices)
            }
            Kind::Questions { items, index, .. } => {
                let question = &mut items[*index];
                let count = question.options.len();
                match key.code {
                    KeyCode::Esc => return Decision::Dismiss,
                    KeyCode::Up if count > 0 => self.selected = (self.selected + count - 1) % count,
                    KeyCode::Down if count > 0 => self.selected = (self.selected + 1) % count,
                    KeyCode::Char(' ') if question.multiple && question.custom.is_empty() => {
                        question.checked[self.selected] ^= true;
                    }
                    KeyCode::Char(digit @ '1'..='9') if question.custom.is_empty() => {
                        let chosen = digit as usize - '1' as usize;
                        if chosen < count {
                            return self.press(chosen);
                        }
                        question.custom.push(digit);
                    }
                    KeyCode::Char(letter) if !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => {
                        question.custom.push(letter);
                    }
                    KeyCode::Backspace => drop(question.custom.pop()),
                    KeyCode::Enter => return self.submit(),
                    _ => {}
                }
                Decision::Waiting
            }
        }
    }

    fn approval_key(&mut self, key: KeyEvent, choices: &[(&str, char, Act)]) -> Decision {
        let count = choices.len();
        match key.code {
            KeyCode::Left | KeyCode::Up | KeyCode::BackTab => {
                self.selected = (self.selected + count - 1) % count;
            }
            KeyCode::Right | KeyCode::Down | KeyCode::Tab => self.selected = (self.selected + 1) % count,
            KeyCode::Enter => return self.press(self.selected),
            KeyCode::Esc => {
                let refuse = choices.iter().position(|(.., act)| *act == Act::Refuse);
                return self.press(refuse.unwrap_or_default());
            }
            KeyCode::Char(letter) if key.modifiers.is_empty() => {
                let shortcut = letter.to_ascii_lowercase();
                if let Some(index) = choices.iter().position(|(_, letter, _)| *letter == shortcut) {
                    return self.press(index);
                }
            }
            _ => {}
        }
        Decision::Waiting
    }

    /// Text pasted while a question is open belongs to its free answer.
    pub fn paste(&mut self, text: &str) {
        if let Kind::Questions { items, index, .. } = &mut self.kind {
            items[*index].custom.push_str(&text.replace('\n', " "));
        }
    }

    /// A click or shortcut on one button or option.
    pub fn press(&mut self, index: usize) -> Decision {
        self.selected = index;
        match &mut self.kind {
            Kind::Approval(approval) => match approval.choices().get(index).map(|(.., act)| *act) {
                Some(Act::Once) => Decision::Answer(json!("allowed-once")),
                Some(Act::Session) => Decision::Answer(json!("allowed-session")),
                Some(Act::FullAccess) => Decision::FullAccess,
                Some(Act::Refuse) | None => Decision::Answer(json!("rejected")),
            },
            Kind::Questions { items, index: current, .. } if items[*current].multiple => {
                items[*current].checked[index] ^= true;
                Decision::Waiting
            }
            Kind::Questions { .. } => self.submit(),
        }
    }

    fn submit(&mut self) -> Decision {
        let selected = self.selected;
        let Kind::Questions { items, index, answers } = &mut self.kind else { return Decision::Waiting };
        let question = &items[*index];
        let custom = question.custom.trim();
        let label = |choice: &Choice| choice.value.clone();
        let labels: Vec<String> = if question.multiple {
            let checked = question.options.iter().zip(&question.checked).filter(|(_, checked)| **checked);
            checked.map(|(option, _)| label(option)).collect()
        } else if custom.is_empty() {
            question.options.get(selected).map(label).into_iter().collect()
        } else {
            // Typed text replaces the highlighted option.
            vec![]
        };
        if labels.is_empty() && custom.is_empty() {
            return Decision::Waiting;
        }
        let mut answer = json!({ "id": question.id, "selected": labels });
        if !custom.is_empty() {
            answer["custom"] = custom.into();
        }
        answers.push(answer);
        if *index + 1 < items.len() {
            *index += 1;
            self.selected = 0;
            return Decision::Waiting;
        }
        Decision::Answer(json!({ "answers": answers }))
    }
}

impl Approval {
    /// The buttons, with the letter that presses each.
    pub fn choices(&self) -> Vec<(&'static str, char, Act)> {
        let mut choices = vec![(tr("Cho phép lần này", "Allow once"), 'y', Act::Once)];
        if self.grant.is_some() {
            choices.push((tr("Cho phép cả phiên", "Allow this session"), 's', Act::Session));
        }
        choices.push((tr("Từ chối", "Refuse"), 'n', Act::Refuse));
        choices.push((tr("Toàn quyền trong phiên này", "Full access for this session"), 'f', Act::FullAccess));
        choices
    }

    /// What the user is asked to allow. Read again for every frame: the request can arrive before the conversation's own
    /// stream brings the call it is about.
    pub fn wording(&self, session: &Session) -> Wording {
        let args = session.arguments(&self.call).cloned().unwrap_or_default();
        // The whole path: what is allowed must not depend on the folder it is read in.
        let (verb, target) = describe(&self.tool, &args, "");
        let justification = args["justification"].as_str().unwrap_or_default();
        let (title, reason) = if justification.is_empty() {
            (tr("Peto cần bạn cho phép", "Peto needs your permission"), explain(&self.reason))
        } else {
            (tr("Peto xin làm ngoài phạm vi dự án", "Peto asks to act outside the project"), justification.to_string())
        };
        let command = match self.tool.as_str() {
            // Never ask about an empty line: the user must at least know that the content is missing.
            _ if target.is_empty() => {
                let missing =
                    tr("không đọc được nội dung, nên từ chối", "its content could not be read, better refuse");
                format!("{verb} ({missing})")
            }
            "pwsh" | "bash" => format!("$ {target}"),
            _ => format!("{verb} {target}"),
        };
        Wording { title: title.into(), command, reason }
    }
}

/// What the session choice allows, in words. A scope this build does not know is not offered.
fn grant(scope: &Value) -> Option<String> {
    let named = |key: &str| scope[key].as_str().filter(|text| !text.is_empty());
    let lead = tr("“Cho phép cả phiên” áp dụng cho", "“Allow this session” covers");
    let text = match scope["kind"].as_str()? {
        "command" => format!(
            "{} {}, {}",
            tr("mọi lệnh", "every"),
            named("command")?,
            tr("tham số nào cũng được", "with any arguments")
        ),
        "exact-command" => tr("đúng lệnh này, không đổi chữ nào", "exactly this command, word for word").into(),
        "directory" => {
            format!(
                "{} {} {}",
                tr("sửa tệp trong", "file changes in"),
                named("directory")?,
                tr("và thư mục con", "and below")
            )
        }
        _ => return None,
    };
    Some(format!("{lead} {text}."))
}

/// The secret-file guard explains itself in English: `tool "read" would access ".env", which may contain secrets`.
fn explain(reason: &str) -> String {
    let file = reason.split_once(" would access \"").and_then(|(_, rest)| rest.split_once('"'));
    match file {
        Some((file, _)) => {
            let text = tr(
                "có thể chứa khóa hoặc mật khẩu. Cho phép thì nội dung được gửi tới model.",
                "may hold keys or passwords. If allowed, its content goes to the model.",
            );
            // A search filter such as `*` also selects hidden files.
            if file.contains('*') || file.contains('?') {
                let hidden = tr("lấy cả tệp ẩn như .env, nên", "also selects hidden files such as .env, so it");
                return format!("{file} {hidden} {text}");
            }
            format!("{file} {text}")
        }
        None => reason.into(),
    }
}

impl Question {
    fn parse(value: &Value) -> Question {
        let string = |key: &str| value[key].as_str().unwrap_or_default().to_string();
        let review = value["intent"]["kind"] == "plan-review";
        let option = |item: &Value| {
            let field = |key: &str| item[key].as_str().unwrap_or_default().to_string();
            let value = field("label");
            let (label, description) = match value.strip_suffix(" (Recommended)") {
                Some(label) => (format!("{label} {}", tr("(nên chọn)", "(recommended)")), field("description")),
                None => (value.clone(), field("description")),
            };
            Choice { value, label, description }
        };
        let options: Vec<Choice> = value["options"].as_array().into_iter().flatten().map(option).collect();
        if review {
            return Question::plan_review(string("id"), options, value["intent"]["approve"].as_str());
        }
        Question {
            id: string("id"),
            header: string("header"),
            text: string("question"),
            detail: string("detail"),
            multiple: value["multiSelect"] == true,
            checked: vec![false; options.len()],
            options,
            custom: String::new(),
        }
    }

    /// The plan itself is in the conversation, where it can be read to its end.
    fn plan_review(id: String, mut options: Vec<Choice>, approve: Option<&str>) -> Question {
        for choice in &mut options {
            let (label, description) = if Some(choice.value.as_str()) == approve {
                (tr("Duyệt", "Approve"), tr("bắt đầu làm theo kế hoạch", "start on the plan"))
            } else {
                (tr("Chưa, bàn tiếp", "Not yet"), tr("hoặc gõ góp ý bên dưới", "or type what to change below"))
            };
            (choice.label, choice.description) = (label.into(), description.into());
        }
        Question {
            id,
            header: tr("Duyệt kế hoạch", "Plan review").into(),
            text: tr(
                "Làm theo kế hoạch ở trên nhé? PageUp để đọc lại từ đầu.",
                "Follow the plan above? PageUp goes back to its start.",
            )
            .into(),
            detail: String::new(),
            multiple: false,
            checked: vec![false; options.len()],
            options,
            custom: String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(request: &mut Request, code: KeyCode) -> Decision {
        request.key(KeyEvent::from(code))
    }

    fn questions(value: Value) -> Request {
        Request::parse("user-questions/request", "e1", &json!({ "questions": value })).unwrap()
    }

    #[test]
    fn approval_shows_a_call_that_has_not_started_yet() {
        let mut session = Session::default();
        let block =
            json!({ "type": "tool-call", "id": "c1", "name": "pwsh", "arguments": "{\"command\":\"type .env\"}" });
        let message = json!({ "message": { "content": [block] } });
        session.event("assistant/message", &message);
        let reason = "tool \"pwsh\" would access \".env\", which may contain secrets";
        let shown = |call: &str| {
            let request = json!({ "toolName": "pwsh", "callId": call, "reason": reason });
            let Kind::Approval(approval) = Request::parse("approval/request", "e", &request).unwrap().kind else {
                panic!()
            };
            approval.wording(&session)
        };
        assert_eq!(shown("c1").command, "$ type .env");
        assert!(shown("c1").reason.starts_with(".env có thể chứa khóa"));
        assert!(shown("unknown").command.contains("không đọc được nội dung"));
    }

    #[test]
    fn a_wildcard_says_that_it_selects_hidden_files() {
        assert!(explain("tool \"grep\" would access \"*\", which may contain secrets").starts_with("* lấy cả tệp ẩn"));
        assert!(explain("tool \"read\" would access \".env\", which may contain secrets").starts_with(".env có thể"));
    }

    #[test]
    fn a_plan_review_answers_in_the_engines_words() {
        let mut request = questions(json!([{
            "id": "r", "question": "Approve this plan and leave plan mode?", "detail": "# Kế hoạch",
            "options": [{ "label": "Approve" }, { "label": "Keep planning" }],
            "intent": { "kind": "plan-review", "approve": "Approve" },
        }]));
        let Kind::Questions { items, .. } = &request.kind else { panic!() };
        assert_eq!((items[0].options[0].label.as_str(), items[0].detail.as_str()), ("Duyệt", ""));
        let answer = json!({ "answers": [{ "id": "r", "selected": ["Keep planning"] }] });
        assert_eq!(press(&mut request, KeyCode::Char('2')), Decision::Answer(answer));
    }

    #[test]
    fn a_recommended_option_keeps_its_value() {
        let options = json!([{ "label": "Một (Recommended)" }, { "label": "Hai" }]);
        let mut request = questions(json!([{ "id": "a", "question": "?", "options": options }]));
        let Kind::Questions { items, .. } = &request.kind else { panic!() };
        assert_eq!(items[0].options[0].label, "Một (nên chọn)");
        let answer = json!({ "answers": [{ "id": "a", "selected": ["Một (Recommended)"] }] });
        assert_eq!(press(&mut request, KeyCode::Enter), Decision::Answer(answer));
    }

    #[test]
    fn approval_answers_by_button_and_shortcut() {
        let request = json!({ "toolName": "pwsh", "callId": "c", "reason": "secret file" });
        let answer = |code| {
            let mut request = Request::parse("approval/request", "e1", &request).unwrap();
            press(&mut request, code)
        };
        assert_eq!(answer(KeyCode::Enter), Decision::Answer(json!("allowed-once")));
        assert_eq!(answer(KeyCode::Char('n')), Decision::Answer(json!("rejected")));
        assert_eq!(answer(KeyCode::Esc), Decision::Answer(json!("rejected")));
        assert_eq!(answer(KeyCode::Char('f')), Decision::FullAccess);
    }

    #[test]
    fn a_session_grant_adds_a_choice_that_names_its_scope() {
        let parse = |scope: Value| {
            let grant = json!({ "scope": scope, "keys": ["k"] });
            let request = json!({ "toolName": "pwsh", "callId": "c", "reason": "", "sessionGrant": grant });
            Request::parse("approval/request", "e1", &request).unwrap()
        };
        let text = |request: &Request| {
            let Kind::Approval(approval) = &request.kind else { panic!() };
            approval.grant.clone()
        };
        let mut request = parse(json!({ "kind": "command", "command": "python -m pytest" }));
        assert!(text(&request).unwrap().contains("mọi lệnh python -m pytest"));
        assert_eq!(press(&mut request, KeyCode::Char('s')), Decision::Answer(json!("allowed-session")));
        assert_eq!(press(&mut request, KeyCode::Char('n')), Decision::Answer(json!("rejected")));
        assert_eq!(press(&mut request, KeyCode::Esc), Decision::Answer(json!("rejected")));
        assert_eq!(press(&mut request, KeyCode::Char('f')), Decision::FullAccess);
        let directory = parse(json!({ "kind": "directory", "directory": "C:\\Windows\\Temp" }));
        assert!(text(&directory).unwrap().contains("C:\\Windows\\Temp"));
        // Nothing to say about it, so nothing to allow.
        let mut unknown = parse(json!({ "kind": "moon" }));
        assert_eq!(text(&unknown), None);
        assert_eq!(press(&mut unknown, KeyCode::Char('s')), Decision::Waiting);
    }

    #[test]
    fn walks_through_questions_and_collects_answers() {
        let mut request = questions(json!([
            { "id": "a", "question": "Màu?", "options": [{ "label": "Đỏ" }, { "label": "Xanh" }] },
            { "id": "b", "question": "Tên?" },
        ]));
        assert_eq!(press(&mut request, KeyCode::Char('2')), Decision::Waiting);
        for letter in "Peto".chars() {
            press(&mut request, KeyCode::Char(letter));
        }
        let answers = json!([
            { "id": "a", "selected": ["Xanh"] },
            { "id": "b", "selected": [], "custom": "Peto" },
        ]);
        assert_eq!(press(&mut request, KeyCode::Enter), Decision::Answer(json!({ "answers": answers })));
    }

    #[test]
    fn several_options_need_at_least_one_tick() {
        let options = json!([{ "label": "A" }, { "label": "B" }]);
        let mut request = questions(json!([{ "id": "a", "question": "?", "multiSelect": true, "options": options }]));
        assert_eq!(press(&mut request, KeyCode::Enter), Decision::Waiting);
        press(&mut request, KeyCode::Char(' '));
        press(&mut request, KeyCode::Down);
        press(&mut request, KeyCode::Char(' '));
        let answers = json!([{ "id": "a", "selected": ["A", "B"] }]);
        assert_eq!(press(&mut request, KeyCode::Enter), Decision::Answer(json!({ "answers": answers })));
    }
}
