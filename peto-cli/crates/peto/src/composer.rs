//! The prompt: text editing, long pastes and images shown as chips, and the `/` and `@` menus' trigger words.
use std::ops::Range;

use crossterm::event::KeyEvent;
use ratatui::{
    style::{Color, Style},
    text::Line,
};
use xai_ratatui_textarea::{ElementId, ElementKind, TextArea};

use crate::{clipboard::Picture, commands, lang::tr};

const PASTE: ElementKind = ElementKind(1);
const IMAGE: ElementKind = ElementKind(2);

/// Pastes beyond either limit become a chip, so they do not push the conversation off the screen.
const CHIP_LINES: usize = 6;
const CHIP_CHARACTERS: usize = 600;

enum Attached {
    Text(String),
    Picture(Picture),
}

/// A message ready to send.
#[derive(Debug, Default)]
pub struct Draft {
    pub text: String,
    pub images: Vec<Picture>,
}

/// The word at the cursor that opens a menu.
#[derive(Clone, Debug, PartialEq)]
pub enum Trigger {
    /// `/` at the start of the prompt.
    Command(String),
    /// The text after a command that has choices, such as `/model `.
    Argument(String, String),
    /// `@` anywhere, with the range it would replace.
    File(String, Range<usize>),
}

pub struct Composer {
    pub area: TextArea,
    attached: Vec<(ElementId, Attached)>,
    /// Sent prompts, oldest first, and the position while stepping through them.
    history: Vec<String>,
    position: Option<usize>,
    chip: Color,
}

impl Composer {
    pub fn new(chip: Color) -> Composer {
        Composer { area: TextArea::new(), attached: vec![], history: vec![], position: None, chip }
    }

    pub fn is_empty(&self) -> bool {
        self.area.is_empty()
    }

    pub fn key(&mut self, key: KeyEvent) {
        self.position = None;
        self.area.input(key);
    }

    pub fn clear(&mut self) {
        self.set("");
    }

    /// Replaces the whole prompt with plain text.
    pub fn set(&mut self, text: &str) {
        self.area.set_text(text);
        self.area.set_cursor(text.len());
        self.attached.clear();
    }

    pub fn paste(&mut self, text: &str) {
        self.position = None;
        let lines = text.lines().count();
        if lines <= CHIP_LINES && text.chars().count() <= CHIP_CHARACTERS {
            self.area.insert_str(text);
            return;
        }
        let label = format!("[{} {lines} {}]", tr("Đã dán", "Pasted"), tr("dòng", "lines"));
        self.chip(label, PASTE, Attached::Text(text.into()));
    }

    pub fn attach(&mut self, picture: Picture) {
        self.position = None;
        let number = self.attached.iter().filter(|(_, item)| matches!(item, Attached::Picture(_))).count() + 1;
        self.chip(format!("[{} {number}]", tr("Ảnh", "Image")), IMAGE, Attached::Picture(picture));
    }

    fn chip(&mut self, label: String, kind: ElementKind, item: Attached) {
        let display = Line::styled(label.clone(), Style::new().fg(self.chip));
        let id = self.area.insert_element(&label, kind, Some(display));
        self.attached.push((id, item));
        self.area.insert_str(" ");
    }

    /// Takes the prompt, putting pasted text back in place of its chip. Deleted chips are left out.
    pub fn take(&mut self) -> Draft {
        let mut draft = Draft::default();
        let source = self.area.text().to_string();
        let mut at = 0;
        for element in self.area.elements() {
            let Some(index) = self.attached.iter().position(|(id, _)| *id == element.id) else { continue };
            draft.text.push_str(&source[at..element.range.start]);
            at = element.range.end;
            match self.attached.swap_remove(index).1 {
                Attached::Text(text) => draft.text.push_str(&text),
                Attached::Picture(picture) => {
                    draft.text.push_str(&source[element.range.clone()]);
                    draft.images.push(picture);
                }
            }
        }
        draft.text.push_str(&source[at..]);
        draft.text = draft.text.trim().into();
        if !draft.text.is_empty() {
            self.remember(&draft.text);
        }
        self.clear();
        draft
    }

    /// Adds a sent prompt to the history that Up steps through.
    pub fn remember(&mut self, text: &str) {
        self.position = None;
        if self.history.last().is_none_or(|last| last != text) {
            self.history.push(text.into());
        }
    }

    pub fn forget_history(&mut self) {
        self.history.clear();
        self.position = None;
    }

    /// Steps through sent prompts. Only an empty prompt or one that came from the history gives way to another.
    pub fn step(&mut self, back: bool) -> bool {
        let next = match (self.position, back) {
            (None, true) if self.is_empty() => self.history.len().checked_sub(1),
            (Some(position), true) => Some(position.saturating_sub(1)),
            (Some(position), false) => Some(position + 1),
            _ => return false,
        };
        let Some(next) = next else { return false };
        let text = self.history.get(next).cloned();
        self.set(text.as_deref().unwrap_or_default());
        self.position = text.is_some().then_some(next);
        true
    }

    pub fn trigger(&self) -> Option<Trigger> {
        let text = self.area.text();
        let before = text.get(..self.area.cursor())?;
        if let Some(command) = before.strip_prefix('/')
            && !command.contains(char::is_whitespace)
        {
            return Some(Trigger::Command(command.into()));
        }
        if let Some((command, rest)) = before.split_once(' ')
            && before.len() == text.len()
            && !rest.contains('\n')
            && commands::offers_arguments(command)
        {
            return Some(Trigger::Argument(command.into(), rest.into()));
        }
        let start = before
            .rfind(char::is_whitespace)
            .map_or(0, |at| at + before[at..].chars().next().map_or(1, char::len_utf8));
        let word = before[start..].strip_prefix('@')?;
        Some(Trigger::File(word.into(), start..before.len()))
    }

    /// Replaces the `@` word with the chosen path.
    pub fn complete_file(&mut self, range: Range<usize>, path: &str, directory: bool) {
        let path = if directory { format!("{}/", path.trim_end_matches(['/', '\\'])) } else { path.into() };
        let quoted = if path.contains(' ') { format!("@\"{path}\"") } else { format!("@{path}") };
        // A directory stays open for the next path segment.
        let text = if directory { quoted } else { quoted + " " };
        let end = range.start + text.len();
        self.area.replace_range(range, &text);
        self.area.set_cursor(end);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn composer() -> Composer {
        Composer::new(Color::Cyan)
    }

    fn picture() -> Picture {
        Picture { data: "AA==".into(), media_type: "image/png" }
    }

    #[test]
    fn long_pastes_become_chips_and_come_back_whole() {
        let mut composer = composer();
        let long = (0..50).map(|line| format!("dòng {line}")).collect::<Vec<_>>().join("\n");
        composer.area.insert_str("xem: ");
        composer.paste(&long);
        composer.area.insert_str("nhé");
        assert!(composer.area.text().contains("50"));
        assert_eq!(composer.take().text, format!("xem: {long} nhé"));
        assert!(composer.is_empty());
    }

    #[test]
    fn images_keep_their_place_and_deleted_ones_are_not_sent() {
        let mut composer = composer();
        composer.attach(picture());
        composer.attach(picture());
        composer.area.insert_str("so hai ảnh");
        assert_eq!(composer.take().images.len(), 2);

        composer.attach(picture());
        composer.area.delete_backward(2);
        composer.area.insert_str("không ảnh");
        assert!(composer.take().images.is_empty());
    }

    #[test]
    fn history_replaces_only_an_empty_prompt() {
        let mut composer = composer();
        composer.remember("một");
        composer.remember("hai");
        assert!(composer.step(true));
        assert!(composer.step(true));
        assert_eq!(composer.area.text(), "một");
        assert!(composer.step(false));
        assert!(composer.step(false));
        assert!(composer.is_empty());
        composer.area.insert_str("đang viết");
        assert!(!composer.step(true));
    }

    #[test]
    fn finds_the_word_that_opens_a_menu() {
        let mut composer = composer();
        composer.area.insert_str("/mo");
        assert_eq!(composer.trigger(), Some(Trigger::Command("mo".into())));
        composer.set("/model hai");
        assert_eq!(composer.trigger(), Some(Trigger::Argument("/model".into(), "hai".into())));
        composer.set("/rename hai");
        assert_eq!(composer.trigger(), None);
        composer.set("sửa @src/a");
        assert_eq!(composer.trigger(), Some(Trigger::File("src/a".into(), 6..12)));
        composer.complete_file(6..12, "src/a b.rs", false);
        assert_eq!(composer.area.text(), "sửa @\"src/a b.rs\" ");
        composer.set("a@b.com");
        assert_eq!(composer.trigger(), None);
    }
}
