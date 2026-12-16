//! `/undo`: files go back to their content before a turn. The engine keeps the earlier content of every file its file tools
//! change, for as long as the session stays open in it; this is only the choice of the turn and the preview.
use serde_json::Value;

use super::{App, Msg, Overlay};
use crate::{
    lang::tr,
    picker::{Choice, Kind, Note, Picker},
};

/// Files named in a preview before the rest is only counted.
const SHOWN: usize = 12;

/// What going back to just before one turn does to the files, later turns included.
#[derive(Clone, Debug, PartialEq)]
pub struct Undoable {
    pub turn: u64,
    pub files: Vec<File>,
    /// Files those turns changed without a file tool, which stay as they are.
    pub others: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct File {
    pub name: String,
    /// Peto created it, so going back removes it.
    pub delete: bool,
    /// Why it stays as it is, in the engine's word.
    pub blocked: Option<String>,
}

impl File {
    fn parse(value: &Value) -> Option<File> {
        Some(File {
            name: value["display"].as_str()?.into(),
            delete: value["effect"] == "delete",
            blocked: value["blocked"].as_str().map(str::to_string),
        })
    }

    fn note(&self) -> Note {
        let name = &self.name;
        match self.blocked.as_deref() {
            None if self.delete => Note {
                warning: false,
                text: format!("✕ {name} · {}", tr("Peto tạo ra, sẽ xoá", "Peto made it; deleted")),
            },
            None => Note { warning: false, text: format!("↺ {name}") },
            Some(why) => Note { warning: true, text: format!("! {name} · {}", reason(why)) },
        }
    }
}

fn reason(blocked: &str) -> &'static str {
    match blocked {
        "changed" => tr("đã bị sửa sau đó, để nguyên", "changed since, left alone"),
        "oversized" => tr("lớn quá, để nguyên", "too large, left alone"),
        _ => tr("không ghi được, để nguyên", "could not be written, left alone"),
    }
}

impl Undoable {
    /// The engine's list, newest turn first.
    pub fn parse(list: &Value) -> Vec<Undoable> {
        let turn = |value: &Value| {
            let files = value["files"].as_array()?.iter().filter_map(File::parse).collect();
            let others = value["others"].as_array().into_iter().flatten();
            Some(Undoable {
                turn: value["turn"].as_u64()?,
                files,
                others: others.filter_map(|name| name.as_str().map(str::to_string)).collect(),
            })
        };
        list["turns"].as_array().into_iter().flatten().filter_map(turn).collect()
    }

    fn can_restore(&self) -> bool {
        self.files.iter().any(|file| file.blocked.is_none())
    }

    fn notes(&self) -> Vec<Note> {
        let others = self.others.iter().map(|name| Note {
            warning: true,
            text: format!("! {name} · {}", tr("đổi bằng lệnh, không lùi được", "changed by a command, stays as it is")),
        });
        // What stays as it is comes first: it is what the user must not miss when the list is long.
        let mut notes: Vec<Note> = self.files.iter().map(File::note).chain(others).collect();
        notes.sort_by_key(|note| !note.warning);
        if notes.len() > SHOWN {
            let rest = notes.len() - SHOWN + 1;
            notes.truncate(SHOWN - 1);
            notes.push(Note { warning: false, text: format!("… {rest} {}", tr("tệp nữa", "more files")) });
        }
        notes
    }
}

/// The undo that starts at `turn`: the engine lists only turns that changed files, so the next one after it does the same.
fn from_turn(list: &[Undoable], turn: u64) -> Option<&Undoable> {
    list.iter().filter(|item| item.turn >= turn).min_by_key(|item| item.turn)
}

fn choice(id: String, label: &str, detail: &str) -> Choice {
    Choice { id, label: label.into(), detail: detail.into(), group: String::new(), current: false }
}

impl App {
    /// Asks the engine what can be undone: for `/undo`, or for `/rewind` before the turn at `rewind`.
    pub(super) fn load_undo(&mut self, rewind: Option<usize>) {
        if self.session.running {
            return self.note(tr(
                "Đợi Peto làm xong, hoặc Esc Esc để dừng.",
                "Wait for Peto to finish, or stop it with Esc Esc.",
            ));
        }
        let Some(remote) = self.remote.clone().filter(|_| !self.session.id.is_empty()) else {
            return self.note(tr("Engine chưa mở xong.", "The engine is not ready yet."));
        };
        let session = self.session.id.clone();
        self.spawn(async move {
            let found = remote.route(false, &format!("/api/changes.undo?sessionId={session}")).await;
            let list = match (found, rewind) {
                (Ok((200, list)), _) => Undoable::parse(&list),
                // Going back in the conversation does not depend on the files.
                (_, Some(_)) => vec![],
                (Ok((status, _)), None) => anyhow::bail!("/api/changes.undo: HTTP {status}"),
                (Err(error), None) => return Err(error),
            };
            Ok(Msg::Undoable { session, list, rewind })
        });
    }

    pub(super) fn undoable(&mut self, session: &str, list: Vec<Undoable>, rewind: Option<usize>) {
        if session != self.session.id {
            return;
        }
        self.undoable = list;
        if let Some(index) = rewind {
            let turn = self.session.turns.get(index).map_or(0, |turn| turn.number);
            return match from_turn(&self.undoable, turn).filter(|item| item.can_restore()).cloned() {
                Some(item) => self.open_rewind_choice(&item, index),
                None => self.go_back(index, ""),
            };
        }
        if self.undoable.is_empty() {
            return self.note(tr(
                "Không có bản sửa tệp nào để lùi. Peto chỉ nhớ các lần sửa từ khi phiên này được mở.",
                "No file changes to undo. Peto only remembers those made since this session was opened.",
            ));
        }
        let choices = self
            .undoable
            .iter()
            .map(|item| {
                let message = self.session.turns.iter().find(|turn| turn.number == item.turn);
                let text = message.map(|turn| turn.first_line()).filter(|text| !text.is_empty());
                let label = text.map_or_else(|| format!("{} {}", tr("Lượt", "Turn"), item.turn), str::to_string);
                choice(item.turn.to_string(), &label, &format!("{} {}", item.files.len(), tr("tệp", "file(s)")))
            })
            .collect();
        let title = tr("Lùi tệp về trước tin nào?", "Files back to before which message?");
        self.overlay = Some(Overlay::Picker(Picker::new(Kind::Undo, title, choices)));
    }

    /// The files of one undo, and what to do with them.
    pub(super) fn undo_chosen(&mut self, id: &str) {
        let Some(item) = self.undoable.iter().find(|item| item.turn.to_string() == id).cloned() else { return };
        let turn = item.turn;
        let mut choices = vec![];
        if item.can_restore() {
            let kept = tr("giữ nguyên hội thoại", "keeps the conversation");
            choices.push(choice(format!("files\n{turn}"), tr("Lùi tệp", "Files"), kept));
            if let Some(index) = self.session.turns.iter().position(|message| message.number == turn) {
                let detail = tr("sửa tin rồi gửi lại", "edit and resend the message");
                let label = tr("Lùi cả tệp và hội thoại", "Files and conversation");
                choices.push(choice(format!("both\n{turn}\n{index}"), label, detail));
            }
        }
        choices.push(choice("close".into(), tr("Thôi", "Cancel"), tr("không đổi gì", "changes nothing")));
        let title = if item.can_restore() {
            tr("Lùi các tệp này?", "Undo these files?")
        } else {
            tr("Không tệp nào lùi được", "None of these files can go back")
        };
        self.overlay = Some(Overlay::Picker(Picker::new(Kind::UndoChoice, title, choices).noting(item.notes())));
    }

    /// `/rewind` before a turn that changed files: afterwards they can no longer be undone, so it is asked now.
    fn open_rewind_choice(&mut self, item: &Undoable, index: usize) {
        let turn = item.turn;
        let choices = vec![
            choice(
                format!("talk\n{turn}\n{index}"),
                tr("Chỉ lùi hội thoại", "Conversation only"),
                tr("giữ tệp như hiện tại", "keeps the files"),
            ),
            choice(
                format!("both\n{turn}\n{index}"),
                tr("Lùi cả tệp", "Files too"),
                tr("không làm lại được", "cannot be redone"),
            ),
            choice("close".into(), tr("Thôi", "Cancel"), tr("không đổi gì", "changes nothing")),
        ];
        let title = tr("Từ tin này Peto đã sửa tệp", "Peto changed files from here on");
        self.overlay = Some(Overlay::Picker(Picker::new(Kind::UndoChoice, title, choices).noting(item.notes())));
    }

    pub(super) fn undo_decided(&mut self, id: &str) {
        let mut parts = id.split('\n');
        let action = parts.next().unwrap_or_default();
        let turn = parts.next().and_then(|turn| turn.parse::<u64>().ok());
        let index = parts.next().and_then(|index| index.parse::<usize>().ok());
        match (action, turn, index) {
            ("talk", _, Some(index)) => self.go_back(index, ""),
            ("files" | "both", Some(turn), index) => {
                let Some(remote) = self.remote.clone() else { return };
                let session = self.session.id.clone();
                self.spawn(async move {
                    let path = format!("/api/changes.undo?sessionId={session}&turn={turn}");
                    match remote.route(true, &path).await? {
                        (200, result) => Ok(Msg::Undone { session, result, rewind: index }),
                        (409, _) => {
                            anyhow::bail!("{}", tr("Peto đang làm dở, chưa lùi được.", "Peto is still working."))
                        }
                        (404, _) => anyhow::bail!(
                            "{}",
                            tr("Lượt này không còn lùi được nữa.", "That turn can no longer be undone.")
                        ),
                        (status, _) => anyhow::bail!("/api/changes.undo: HTTP {status}"),
                    }
                });
            }
            _ => {}
        }
    }

    pub(super) fn undone(&mut self, session: &str, result: &Value, rewind: Option<usize>) {
        let count = result["restored"].as_array().map_or(0, Vec::len);
        let skipped: Vec<File> = result["skipped"].as_array().into_iter().flatten().filter_map(File::parse).collect();
        let mut text = if count > 0 {
            format!("{} {count} {}.", tr("Đã lùi", "Undid"), tr("tệp", "file(s)"))
        } else {
            tr("Không lùi được tệp nào.", "No file could go back.").into()
        };
        if !skipped.is_empty() {
            let named =
                |file: &File| format!("{} ({})", file.name, reason(file.blocked.as_deref().unwrap_or_default()));
            let names: Vec<String> = skipped.iter().map(named).collect();
            text.push_str(&format!(" {}: {}.", tr("Còn lại", "The rest"), names.join(", ")));
        }
        match rewind.filter(|_| count > 0 && session == self.session.id) {
            Some(index) => self.go_back(index, &text),
            None => self.session.notice(&text, count == 0),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{
        app::Start,
        session::{Boundary, Turn},
    };

    fn app() -> App {
        let (sender, _messages) = tokio::sync::mpsc::unbounded_channel();
        let mut app = App::new("C:/du-an".into(), Start::default(), &crate::ui::theme::DARK, None, sender);
        app.session.id = "phien".into();
        app.session.turns = vec![
            Turn { number: 1, before: Boundary::Start, text: "Đọc mã".into(), images: 0 },
            Turn { number: 2, before: Boundary::At(9.0), text: "Sửa lỗi".into(), images: 0 },
            Turn { number: 4, before: Boundary::At(30.0), text: "Thêm test".into(), images: 0 },
        ];
        app
    }

    fn list() -> Vec<Undoable> {
        Undoable::parse(&json!({ "turns": [
            { "turn": 4, "files": [{ "path": "t.py", "display": "t.py", "effect": "delete" }], "others": ["log.txt"] },
            { "turn": 2, "files": [
                { "path": "a.py", "display": "a.py", "effect": "restore" },
                { "path": "b.py", "display": "b.py", "effect": "restore", "blocked": "changed" },
                { "path": "t.py", "display": "t.py", "effect": "delete" },
            ], "others": ["log.txt"] },
        ] }))
    }

    fn picker(app: &App) -> &Picker {
        let Some(Overlay::Picker(picker)) = &app.overlay else { panic!("không có bảng chọn") };
        picker
    }

    #[test]
    fn undo_names_the_message_and_shows_what_stays() {
        let mut app = app();
        app.undoable("phien", list(), None);
        let labels: Vec<_> = picker(&app).choices.iter().map(|choice| choice.label.as_str()).collect();
        assert_eq!(labels, ["Thêm test", "Sửa lỗi"]);
        app.undo_chosen("2");
        let picker = picker(&app);
        let ids: Vec<_> = picker.choices.iter().map(|choice| choice.id.as_str()).collect();
        assert_eq!(ids, ["files\n2", "both\n2\n1", "close"]);
        let notes: Vec<_> = picker.notes.iter().map(|note| (note.warning, note.text.as_str())).collect();
        assert_eq!(notes.len(), 4);
        assert!(notes[0].0 && notes[0].1.starts_with("! b.py"));
        assert!(notes[1].0 && notes[1].1.starts_with("! log.txt"));
        assert_eq!(notes[2], (false, "↺ a.py"));
    }

    #[test]
    fn nothing_is_offered_when_every_file_changed_since() {
        let mut app = app();
        let only = json!({ "turns": [{ "turn": 2, "others": [],
            "files": [{ "path": "b.py", "display": "b.py", "effect": "restore", "blocked": "changed" }] }] });
        app.undoable("phien", Undoable::parse(&only), None);
        app.undo_chosen("2");
        assert_eq!(picker(&app).choices.len(), 1);
    }

    #[test]
    fn going_back_asks_about_files_changed_from_there_on() {
        let mut app = app();
        // Turn 1 changed nothing itself, but going back before it also passes turn 2.
        app.undoable("phien", list(), Some(0));
        assert_eq!(picker(&app).choices[0].id, "talk\n2\n0");
        assert_eq!(picker(&app).choices[1].id, "both\n2\n0");
        // Another session was opened meanwhile.
        app.overlay = None;
        app.undoable("phien-khac", list(), Some(0));
        assert!(app.overlay.is_none());
    }

    #[test]
    fn says_what_was_left_alone() {
        let mut app = app();
        let file = |name: &str| json!({ "path": name, "display": name, "effect": "restore", "blocked": "changed" });
        app.undone("phien", &json!({ "turn": 2, "restored": [file("a.py")], "skipped": [file("b.py")] }), None);
        let crate::session::Content::Notice { text, error } = &app.session.entries.last().unwrap().content else {
            panic!()
        };
        assert!(text.contains("1 tệp") && text.contains("b.py") && !error);
    }
}
