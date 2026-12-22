//! Keyboard, mouse and paste input.
//!
//! The Windows console delivers a paste as single key presses, line breaks included, so a reader that submitted on every
//! Enter would send the first pasted line. Text keys that wait together in the console queue came from a paste; they are
//! joined into one [`Input::Paste`]. (codex's `paste_burst.rs` documents the same problem.)
use std::{
    io::Write,
    time::{Duration, Instant},
};

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEvent};
use tokio::sync::mpsc::UnboundedSender;

#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    Key(KeyEvent),
    Paste(String),
    Mouse(MouseEvent),
    Resize,
    Focus(bool),
}

/// A run this long in one queue drain is faster than typing.
const PASTE_LENGTH: usize = 12;
/// Waiting this long after a key is not noticeable, and keeps the start of a paste with the rest of it.
const KEY_GAP: Duration = Duration::from_millis(5);
/// Once a run looks pasted, the rest may still be on its way from the terminal, with long gaps on a busy computer.
const PASTE_GAP: Duration = Duration::from_millis(120);

/// The terminal answers within a few milliseconds; on a busy computer it can take much longer.
const ANSWER_LIMIT: Duration = Duration::from_millis(1000);
/// An answer that has begun is waited for this long: its rest would otherwise land in the message box.
const ANSWER_REST: Duration = Duration::from_millis(3000);

/// Asks the terminal for its background colour. Returns it with whatever was typed meanwhile.
///
/// The second question, for the terminal's attributes, is one that every terminal answers; its answer ends the wait in a
/// terminal that ignores the first.
pub fn ask_background() -> (Option<[u8; 3]>, Vec<Event>) {
    let mut out = std::io::stdout();
    if out.write_all(b"\x1b]11;?\x1b\\\x1b[c").and_then(|()| out.flush()).is_err() {
        return (None, vec![]);
    }
    let asked = Instant::now();
    let (mut events, mut text) = (vec![], String::new());
    while !answered(&text) {
        let limit = if begun(&text) { ANSWER_REST } else { ANSWER_LIMIT };
        let left = limit.saturating_sub(asked.elapsed());
        if left.is_zero() || !event::poll(left).unwrap_or(false) {
            break;
        }
        let Ok(event) = event::read() else { break };
        // One character per event, so positions in both agree.
        text.push(match &event {
            Event::Key(KeyEvent { code: KeyCode::Char(letter), kind, .. }) if *kind != KeyEventKind::Release => *letter,
            Event::Key(KeyEvent { code: KeyCode::Esc, .. }) => '\u{1b}',
            _ => '\0',
        });
        events.push(event);
    }
    let (color, kept) = split_answers(&text);
    (color, events.into_iter().zip(kept).filter(|(_, kept)| *kept).map(|(event, _)| event).collect())
}

/// Whether part of an answer has arrived. A lone Esc is more likely the user's.
fn begun(text: &str) -> bool {
    text.contains("[?") || text.contains("]11")
}

/// Whether the attributes answer, `ESC [ ? … c`, is complete.
fn answered(text: &str) -> bool {
    text.rfind("[?").is_some_and(|start| text[start..].contains('c'))
}

/// The colour in the answers, and for every character whether it is the user's and not part of an answer.
fn split_answers(text: &str) -> (Option<[u8; 3]>, Vec<bool>) {
    let letters: Vec<char> = text.chars().collect();
    let mut kept = vec![true; letters.len()];
    let find = |words: &str, from: usize| {
        let words: Vec<char> = words.chars().filter(|letter| *letter != '\0').collect();
        let plain: Vec<usize> = (from..letters.len()).filter(|index| letters[*index] != '\0').collect();
        plain
            .windows(words.len())
            .position(|window| window.iter().zip(&words).all(|(at, word)| letters[*at] == *word))
            .map(|at| plain[at])
    };
    let mut color = None;
    let attributes = find("[?", 0);
    if let Some(start) = find("]11;", 0) {
        let end = attributes.filter(|end| *end > start).unwrap_or(letters.len());
        let body: String = letters[start..end].iter().filter(|letter| **letter != '\0').collect();
        color = parse_color(&body);
        kept[start..end].fill(false);
    }
    if let Some(start) = attributes {
        let end = letters[start..].iter().position(|letter| *letter == 'c').map_or(letters.len(), |at| start + at + 1);
        kept[start..end].fill(false);
    }
    for (index, letter) in letters.iter().enumerate() {
        if matches!(letter, '\0' | '\u{1b}') {
            kept[index] = false;
        }
    }
    (color, kept)
}

/// Reads `]11;rgb:1e1e/1e1e/1e1e`; each part has one to four hexadecimal digits.
fn parse_color(text: &str) -> Option<[u8; 3]> {
    let digits = text.split_once("rgb:")?.1;
    let mut parts = digits.split('/').map(|part| {
        let part: String = part.chars().take_while(char::is_ascii_hexdigit).collect();
        let value = u32::from_str_radix(&part, 16).ok()?;
        let largest = 16u32.checked_pow(part.len() as u32)? - 1;
        Some((value * 255 / largest) as u8)
    });
    Some([parts.next()??, parts.next()??, parts.next()??])
}

/// Reads input on its own thread until the receiver is gone, after the events that were already read.
/// Set to stop the reader before another program reads this console.
static STOP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static READER: std::sync::Mutex<Option<std::thread::JoinHandle<()>>> = std::sync::Mutex::new(None);
/// How often an idle reader looks whether it should stop.
const IDLE_CHECK: Duration = Duration::from_millis(50);

/// Stops reading the console and waits until the reader has let go of it, so that no key meant for the next program is
/// taken.
pub fn stop_reading() {
    STOP.store(true, std::sync::atomic::Ordering::Relaxed);
    if let Some(reader) = READER.lock().ok().and_then(|mut reader| reader.take()) {
        let _ = reader.join();
    }
}

pub fn read_into<T: From<Input> + Send + 'static>(sender: UnboundedSender<T>, early: Vec<Event>) {
    // A reader stopped for an editor reads again.
    STOP.store(false, std::sync::atomic::Ordering::Relaxed);
    let reader = std::thread::spawn(move || {
        let mut run = Run::default();
        for input in early.into_iter().flat_map(|event| run.add(event)).collect::<Vec<_>>() {
            let _ = sender.send(input.into());
        }
        loop {
            if STOP.load(std::sync::atomic::Ordering::Relaxed) {
                return;
            }
            let gap = match run.keys.len() {
                0 => IDLE_CHECK,
                _ if run.looks_pasted() => PASTE_GAP,
                _ => KEY_GAP,
            };
            let Ok(waiting) = event::poll(gap) else { return };
            let mut inputs = if waiting { vec![] } else { run.finish() };
            if inputs.is_empty() {
                if !waiting {
                    continue;
                }
                let Ok(event) = event::read() else { return };
                inputs = run.add(event);
            }
            for input in inputs {
                if sender.send(input.into()).is_err() {
                    return;
                }
            }
        }
    });
    if let Ok(mut slot) = READER.lock() {
        *slot = Some(reader);
    }
}

/// Text keys read since the console queue was last empty.
#[derive(Default)]
struct Run {
    keys: Vec<KeyEvent>,
    text: String,
}

impl Run {
    fn looks_pasted(&self) -> bool {
        let breaks = self.text.trim_end_matches('\n').contains('\n');
        self.keys.len() >= PASTE_LENGTH || (breaks && self.keys.len() >= 3)
    }

    /// Takes one event and returns the input it completes.
    fn add(&mut self, event: Event) -> Vec<Input> {
        let next = match event {
            Event::Key(key) if key.kind == KeyEventKind::Release => return vec![],
            Event::Key(key) => {
                let plain = !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
                let letter = match key.code {
                    KeyCode::Char(letter) if plain => Some(letter),
                    KeyCode::Tab => Some('\t'),
                    KeyCode::Enter if plain => Some('\n'),
                    // The line feed of a pasted CR LF arrives as Ctrl+Enter.
                    KeyCode::Enter if self.text.ends_with('\n') => return vec![],
                    _ => None,
                };
                if let Some(letter) = letter {
                    self.keys.push(key);
                    self.text.push(letter);
                    return vec![];
                }
                Input::Key(key)
            }
            Event::Paste(text) => Input::Paste(text.replace("\r\n", "\n").replace('\r', "\n")),
            Event::Mouse(mouse) => Input::Mouse(mouse),
            Event::Resize(..) => Input::Resize,
            Event::FocusGained => Input::Focus(true),
            Event::FocusLost => Input::Focus(false),
        };
        let mut out = self.finish();
        out.push(next);
        out
    }

    /// Ends the run: a paste as one text, typing as its keys.
    fn finish(&mut self) -> Vec<Input> {
        let pasted = self.looks_pasted();
        let Run { keys, text } = std::mem::take(self);
        if pasted { vec![Input::Paste(text)] } else { keys.into_iter().map(Input::Key).collect() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str) -> Vec<Input> {
        let mut run = Run::default();
        for letter in text.chars() {
            let key = match letter {
                '\r' => KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
                '\n' => KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL),
                _ => KeyEvent::new(KeyCode::Char(letter), KeyModifiers::NONE),
            };
            run.add(Event::Key(key));
        }
        run.finish()
    }

    #[test]
    fn joins_pasted_lines() {
        assert_eq!(run("dòng một\r\ndòng hai"), [Input::Paste("dòng một\ndòng hai".into())]);
        assert_eq!(run("a\rb"), [Input::Paste("a\nb".into())]);
    }

    #[test]
    fn keeps_typing_and_submitting_as_keys() {
        assert_eq!(run("ừ"), [Input::Key(KeyEvent::from(KeyCode::Char('ừ')))]);
        assert_eq!(run("ok\r").len(), 3);
        assert_eq!(run("ok\r").last(), Some(&Input::Key(KeyEvent::from(KeyCode::Enter))));
    }

    #[test]
    fn separates_the_terminals_answers_from_typing() {
        let typed = |text: &str| {
            let (color, kept) = split_answers(text);
            (color, text.chars().zip(kept).filter(|(_, kept)| *kept).map(|(letter, _)| letter).collect::<String>())
        };
        let full = "a\u{1b}]11;rgb:ffff/fafa/0000\u{1b}\\\u{1b}[?61;4;6c";
        assert_eq!(typed(full), (Some([255, 250, 0]), "a".into()));
        // The console leaves out the escape characters, and reports key releases as empty events.
        assert_eq!(typed("]11;rgb:1e/1e/1e\\[?1;0cb"), (Some([30, 30, 30]), "b".into()));
        assert_eq!(typed("]\u{0}1\u{0}1\u{0};\u{0}rgb:0c/0c/0c[?1;0c"), (Some([12, 12, 12]), String::new()));
        assert_eq!(typed("xin c[?61c"), (None, "xin c".into()));
        assert!(!answered("xin chào"));
        assert!(answered("[?61;4c"));
        // Only an answer that has begun is worth a longer wait; Esc alone is the user's.
        assert!(begun("]11;rgb:1e") && begun("[?6") && !begun("\u{1b}"));
    }

    #[test]
    fn another_key_ends_the_run() {
        let mut run = Run::default();
        run.add(Event::Key(KeyEvent::from(KeyCode::Char('a'))));
        assert_eq!(run.add(Event::Key(KeyEvent::from(KeyCode::Backspace))).len(), 2);
    }
}
