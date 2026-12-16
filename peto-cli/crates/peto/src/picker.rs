//! A filterable list: models, effort, sessions and permissions all choose from one.
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Models,
    Effort,
    Sessions,
    Permissions,
    /// After an update: open the new version now or later.
    Restart,
    /// A turn to go back before.
    Rewind,
    Jobs,
    Servers,
    ServerAction,
    Skills,
    Providers,
    Review,
    ReviewBase,
    ReviewCommit,
    /// A turn whose files go back.
    Undo,
    UndoChoice,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub id: String,
    pub label: String,
    pub detail: String,
    pub group: String,
    pub current: bool,
}

/// A line to read before choosing.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub warning: bool,
    pub text: String,
}

#[derive(Debug)]
pub struct Picker {
    pub kind: Kind,
    pub title: String,
    pub notes: Vec<Note>,
    pub query: String,
    pub choices: Vec<Choice>,
    /// Position within the filtered choices.
    pub selected: usize,
}

#[derive(Debug, PartialEq)]
pub enum Pick {
    Waiting,
    Closed,
    Chosen(Choice),
}

impl Picker {
    pub fn new(kind: Kind, title: &str, choices: Vec<Choice>) -> Picker {
        let selected = choices.iter().position(|choice| choice.current).unwrap_or(0);
        Picker { kind, title: title.into(), notes: vec![], query: String::new(), choices, selected }
    }

    pub fn noting(self, notes: Vec<Note>) -> Picker {
        Picker { notes, ..self }
    }

    /// Short lists of answers take no search words.
    pub fn searchable(&self) -> bool {
        !matches!(self.kind, Kind::Restart | Kind::ServerAction | Kind::Review | Kind::UndoChoice)
    }

    pub fn visible(&self) -> Vec<&Choice> {
        let query = fold(&self.query.to_lowercase());
        let words: Vec<&str> = query.split_whitespace().collect();
        let matches = |choice: &&Choice| {
            let text = fold(&format!("{} {} {}", choice.label, choice.detail, choice.group).to_lowercase());
            words.iter().all(|word| text.contains(word))
        };
        self.choices.iter().filter(matches).collect()
    }

    pub fn key(&mut self, key: KeyEvent) -> Pick {
        let count = self.visible().len();
        match key.code {
            KeyCode::Esc => return Pick::Closed,
            KeyCode::Enter => return self.choose(self.selected),
            KeyCode::Up if count > 0 => self.selected = (self.selected + count - 1) % count,
            KeyCode::Down if count > 0 => self.selected = (self.selected + 1) % count,
            KeyCode::PageUp => self.selected = self.selected.saturating_sub(10),
            KeyCode::PageDown => self.selected = (self.selected + 10).min(count.saturating_sub(1)),
            KeyCode::Backspace | KeyCode::Char(_) if !self.searchable() => {}
            KeyCode::Backspace => {
                self.query.pop();
                self.selected = 0;
            }
            KeyCode::Char(letter) if !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => {
                self.query.push(letter);
                self.selected = 0;
            }
            _ => {}
        }
        Pick::Waiting
    }

    pub fn choose(&self, index: usize) -> Pick {
        self.visible().get(index).map_or(Pick::Waiting, |choice| Pick::Chosen((*choice).clone()))
    }
}

/// Drops Vietnamese marks from lower-case text, so typing without them still finds a title.
pub fn fold(text: &str) -> String {
    const GROUPS: [(&str, char); 7] = [
        ("àáảãạăằắẳẵặâầấẩẫậ", 'a'),
        ("èéẻẽẹêềếểễệ", 'e'),
        ("ìíỉĩị", 'i'),
        ("òóỏõọôồốổỗộơờớởỡợ", 'o'),
        ("ùúủũụưừứửữự", 'u'),
        ("ỳýỷỹỵ", 'y'),
        ("đ", 'd'),
    ];
    let plain = |letter| GROUPS.iter().find(|(marked, _)| marked.contains(letter)).map_or(letter, |(_, plain)| *plain);
    text.chars().map(plain).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picker() -> Picker {
        let choice = |label: &str, current| Choice {
            id: label.into(),
            label: label.into(),
            detail: String::new(),
            group: String::new(),
            current,
        };
        Picker::new(Kind::Sessions, "", vec![choice("Sửa lỗi đăng nhập", false), choice("Viết README", true)])
    }

    fn press(picker: &mut Picker, code: KeyCode) -> Pick {
        picker.key(KeyEvent::from(code))
    }

    #[test]
    fn starts_on_the_current_choice_and_wraps() {
        let mut picker = picker();
        assert_eq!(picker.selected, 1);
        press(&mut picker, KeyCode::Down);
        assert_eq!(picker.selected, 0);
    }

    #[test]
    fn finds_titles_without_typing_marks() {
        let mut picker = picker();
        for letter in "dang nhap".chars() {
            press(&mut picker, KeyCode::Char(letter));
        }
        assert_eq!(picker.visible().len(), 1);
        assert!(matches!(press(&mut picker, KeyCode::Enter), Pick::Chosen(choice) if choice.id == "Sửa lỗi đăng nhập"));
    }

    #[test]
    fn choosing_from_an_empty_result_keeps_waiting() {
        let mut picker = picker();
        press(&mut picker, KeyCode::Char('z'));
        assert_eq!(press(&mut picker, KeyCode::Enter), Pick::Waiting);
        assert_eq!(press(&mut picker, KeyCode::Esc), Pick::Closed);
    }
}
