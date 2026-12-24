//! Slash commands: the terminal's own, and those the engine offers for the open session.
use std::{cmp::Reverse, collections::HashMap, path::PathBuf};

use crate::{api, engine::data_directory, lang::tr, picker::fold};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Local {
    New,
    Resume,
    Model,
    Effort,
    Permission,
    Copy,
    Diff,
    App,
    Usage,
    Rename,
    Rewind,
    Undo,
    Fork,
    Side,
    Export,
    Context,
    Doctor,
    Jobs,
    Mcp,
    Skills,
    Connect,
    Init,
    Remember,
    Editor,
    Review,
    Details,
    Login,
    Logout,
    Update,
    Help,
    Exit,
}

/// A command of the engine, with its leading slash.
#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    pub name: String,
    pub description: String,
}

/// One line of the `/` menu.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub name: String,
    pub description: String,
    /// Why the command cannot run right now.
    pub blocked: Option<&'static str>,
}

/// Names (the first is shown), then what it does.
fn locals() -> [(Local, &'static [&'static str], &'static str); 31] {
    [
        (Local::New, &["/new", "/moi", "/clear"], tr("Bắt đầu hội thoại mới", "Start a new conversation")),
        (Local::Resume, &["/resume"], tr("Mở lại một phiên, cả phiên từ app", "Open a session, the app's too")),
        (Local::Model, &["/model", "/models"], tr("Đổi model, ví dụ /model haiku cao", "Change the model")),
        (Local::Effort, &["/effort"], tr("Đổi mức suy nghĩ", "Change the effort")),
        (Local::Permission, &["/permission", "/permissions"], tr("Đổi quyền trong phiên này", "Change permissions")),
        (Local::Copy, &["/copy"], tr("Chép câu trả lời cuối, /copy 2 là câu trước đó", "Copy the last answer")),
        (Local::Diff, &["/diff"], tr("Xem mọi thay đổi chưa commit của dự án", "Show uncommitted changes")),
        (Local::App, &["/app"], tr("Làm tiếp phiên này trong app Peto Agent", "Continue this session in the app")),
        (Local::Usage, &["/usage"], tr("Xem mức dùng phiên và tuần", "Show session and week usage")),
        (Local::Rename, &["/rename"], tr("Đổi tên phiên", "Rename the session")),
        (
            Local::Rewind,
            &["/rewind", "/timeline", "/quaylai"],
            tr(
                "Quay lại trước một tin đã gửi để sửa, cũng là Esc Esc",
                "Go back before a message you sent, also Esc Esc",
            ),
        ),
        (
            Local::Undo,
            &["/undo", "/hoantac"],
            tr("Lùi các tệp Peto đã sửa về trước một tin", "Put files back as they were before a message"),
        ),
        (Local::Fork, &["/fork"], tr("Tách phiên này thành một phiên mới", "Copy this session into a new one")),
        (
            Local::Side,
            &["/btw", "/side"],
            tr("Hỏi nhanh bên lề, không thêm vào hội thoại", "Ask aside, outside the conversation"),
        ),
        (Local::Export, &["/export"], tr("Xuất hội thoại ra tệp Markdown", "Save the conversation as Markdown")),
        (
            Local::Review,
            &["/review"],
            tr("Nhờ Peto xem lại thay đổi: chưa commit, so với nhánh, một commit", "Have Peto review changes"),
        ),
        (
            Local::Context,
            &["/context", "/status"],
            tr("Xem ngữ cảnh đã dùng bao nhiêu", "Show how much context is used"),
        ),
        (Local::Jobs, &["/ps", "/jobs"], tr("Xem và dừng lệnh chạy nền", "List and stop background commands")),
        (Local::Mcp, &["/mcp"], tr("Máy chủ MCP: xem, bật tắt, thêm, xoá", "MCP servers: list, switch, add, remove")),
        (Local::Skills, &["/skills", "/skill"], tr("Các skill, chọn một để dùng", "Skills; pick one to use")),
        (
            Local::Connect,
            &["/connect", "/keys"],
            tr("Khóa API riêng của các nhà cung cấp model", "Your own API keys for model providers"),
        ),
        (
            Local::Init,
            &["/init"],
            tr("Khảo sát dự án rồi viết AGENTS.md (dùng model)", "Survey the project and write AGENTS.md"),
        ),
        (
            Local::Remember,
            &["/remember", "/nho"],
            tr("Ghi một điều Peto cần nhớ vào AGENTS.md (không dùng model)", "Note something in AGENTS.md"),
        ),
        (Local::Editor, &["/editor"], tr("Soạn tin trong trình soạn thảo của bạn", "Write the message in your editor")),
        (
            Local::Doctor,
            &["/doctor"],
            tr("Kiểm tra terminal, engine, tài khoản, MCP", "Check terminal, engine, account, MCP"),
        ),
        (
            Local::Details,
            &["/details", "/thinking", "/suynghi"],
            tr("Hiện đủ suy nghĩ và kết quả lệnh", "Show all output"),
        ),
        (Local::Login, &["/login"], tr("Đăng nhập tài khoản Peto", "Sign in to Peto")),
        (Local::Logout, &["/logout"], tr("Đăng xuất, cả trong app", "Sign out, in the app too")),
        (Local::Update, &["/update"], tr("Cập nhật peto lên bản mới nhất", "Update peto to the newest version")),
        (Local::Help, &["/help"], tr("Các lệnh và phím", "Commands and keys")),
        (Local::Exit, &["/exit", "/quit", "/thoat"], tr("Thoát", "Leave")),
    ]
}

pub fn local(word: &str) -> Option<Local> {
    locals().into_iter().find(|(_, names, _)| names.contains(&word)).map(|(command, ..)| command)
}

/// The name shown for a command that may have been typed by an older name.
fn shown(word: &str) -> &str {
    locals().into_iter().find(|(_, names, _)| names.contains(&word)).map_or(word, |(_, names, _)| names[0])
}

/// Commands that mean nothing without more text stay in the prompt.
pub fn needs_text(name: &str) -> bool {
    matches!(name, "/rename" | "/btw" | "/remember")
}

/// Commands whose argument has a menu of its own.
pub fn offers_arguments(name: &str) -> bool {
    matches!(local(name), Some(Local::Model | Local::Effort | Local::Permission))
}

/// Why a command cannot run while a turn runs. Commands without a reason work at any time.
pub fn blocked(name: &str, running: bool) -> Option<&'static str> {
    (running && matches!(shown(name), "/compact" | "/app" | "/logout" | "/rewind" | "/undo" | "/init" | "/review"))
        .then(|| tr("đợi Peto làm xong, hoặc Esc Esc để dừng", "wait for Peto to finish, or stop it with Esc Esc"))
}

/// Commands that end something. Typing only their first letters and pressing Enter must not run them.
pub fn needs_full_name(name: &str) -> bool {
    matches!(name, "/exit" | "/logout")
}

/// Engine commands that fit a terminal. Its `/export` is a browser download and `/feedback` has no dialog here.
pub fn from_engine(list: &[api::CommandsListResultItem]) -> Vec<Command> {
    list.iter()
        .filter(|item| !matches!(item.name.as_str(), "export" | "feedback" | "permission"))
        .map(|item| {
            let description = match item.name.as_str() {
                "compact" => tr("Tóm tắt phần đầu hội thoại cho gọn", "Compact the earlier conversation").into(),
                "plan" => tr("Vào chế độ lập kế hoạch, /plan off để ra", "Enter plan mode, /plan off leaves it").into(),
                "goal" => tr("Đặt hoặc xem mục tiêu cho việc dài", "Set or show the goal of a long task").into(),
                _ => item.description.clone(),
            };
            Command { name: format!("/{}", item.name), description }
        })
        .collect()
}

/// Commands for the typed word: by the start of a name, then inside a name, then inside a description. The most used come
/// first within each group.
pub fn matching(word: &str, engine: &[Command], uses: &Uses, running: bool) -> Vec<Offer> {
    let word = fold(&word.to_lowercase());
    let own = locals().map(|(_, names, text)| (names.to_vec(), text.to_string()));
    let offered = engine.iter().map(|command| (vec![command.name.as_str()], command.description.clone()));
    let rank = |(names, text): &(Vec<&str>, String)| {
        if names.iter().any(|name| name[1..].starts_with(&word)) {
            Some(0)
        } else if names.iter().any(|name| name[1..].contains(&word)) {
            Some(1)
        } else if word.len() > 1 && fold(&text.to_lowercase()).contains(&word) {
            Some(2)
        } else {
            None
        }
    };
    let mut found: Vec<_> =
        own.into_iter().chain(offered).filter_map(|command| Some((rank(&command)?, command))).collect();
    found.sort_by_key(|(rank, (names, _))| (*rank, Reverse(uses.count(names[0]))));
    let offer = |(_, (names, description)): (_, (Vec<&str>, String))| Offer {
        name: names[0].into(),
        description,
        blocked: blocked(names[0], running),
    };
    found.into_iter().map(offer).collect()
}

/// Every command for the help panel, in its fixed order.
pub fn all(engine: &[Command]) -> Vec<Offer> {
    matching("", engine, &Uses::default(), false)
}

/// How often each command ran on this computer.
#[derive(Default)]
pub struct Uses {
    counts: HashMap<String, u32>,
    file: Option<PathBuf>,
}

impl Uses {
    pub fn load() -> Uses {
        let Ok(file) = data_directory().map(|directory| directory.join("commands.json")) else {
            return Uses::default();
        };
        let counts = std::fs::read(&file).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok());
        Uses { counts: counts.unwrap_or_default(), file: Some(file) }
    }

    fn count(&self, name: &str) -> u32 {
        self.counts.get(name).copied().unwrap_or(0)
    }

    pub fn add(&mut self, name: &str) {
        *self.counts.entry(shown(name).into()).or_default() += 1;
        if let Some(file) = &self.file {
            // The order of a menu is not worth an error message.
            let _ = serde_json::to_vec(&self.counts).map(|bytes| std::fs::write(file, bytes));
        }
    }
}

/// What typed text names among choices given as (id, label).
#[derive(Debug, PartialEq)]
pub enum Named {
    One(usize),
    Several,
    None,
}

/// An exact id or label wins; otherwise the only choice that contains every typed word.
pub fn named(text: &str, choices: &[(String, String)]) -> Named {
    let plain = |text: &str| fold(&text.trim().to_lowercase());
    let wanted = plain(text);
    if let Some(index) = choices.iter().position(|(id, label)| plain(id) == wanted || plain(label) == wanted) {
        return Named::One(index);
    }
    let has = |(id, label): &(String, String)| {
        let both = plain(&format!("{id} {label}"));
        wanted.split_whitespace().all(|word| both.contains(word))
    };
    let mut found = choices.iter().enumerate().filter(|(_, choice)| has(choice)).map(|(index, _)| index);
    match (found.next(), found.next()) {
        (Some(index), None) => Named::One(index),
        (Some(_), Some(_)) => Named::Several,
        _ => Named::None,
    }
}

/// Splits `haiku cao` into the model's words and an effort, which is the last one or two words.
pub fn split_effort<'a>(text: &'a str, efforts: &[(String, String)]) -> (&'a str, Option<usize>) {
    let spaces: Vec<usize> = text.char_indices().filter(|(_, letter)| *letter == ' ').map(|(at, _)| at).collect();
    for at in spaces.iter().rev().take(2).rev() {
        let last = fold(&text[at + 1..].trim().to_lowercase());
        let same = |(id, label): &(String, String)| id.to_lowercase() == last || fold(&label.to_lowercase()) == last;
        if let Some(index) = efforts.iter().position(same) {
            return (text[..*at].trim(), Some(index));
        }
    }
    (text, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engine_tells_the_model_about_commands_that_exist() {
        let host = include_str!("../../../engine/host.mjs");
        let (_, rest) = host.split_once("const TERMINAL = `").unwrap();
        let (prompt, _) = rest.split_once("`\n").or_else(|| rest.split_once("`\r\n")).unwrap();
        let list = prompt.split_once("\n- ").unwrap().1.split_once("For other questions").unwrap().0;
        let words = list.split(|letter: char| !(letter.is_alphanumeric() || letter == '/'));
        let named: Vec<&str> = words.filter(|word| word.len() > 1 && word.starts_with('/')).collect();
        assert!(named.len() > 25, "{named:?}");
        for word in named {
            // The engine owns these two.
            assert!(local(word).is_some() || ["/plan", "/compact"].contains(&word), "{word}");
        }
    }

    fn names(word: &str, engine: &[Command], uses: &Uses) -> Vec<String> {
        matching(word, engine, uses, false).into_iter().map(|offer| offer.name).collect()
    }

    fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
        items.iter().map(|(id, label)| (id.to_string(), label.to_string())).collect()
    }

    #[test]
    fn old_names_still_work_but_show_the_new_one() {
        assert_eq!(local("/moi"), Some(Local::New));
        assert_eq!(names("moi", &[], &Uses::default())[0], "/new");
    }

    #[test]
    fn prefix_matches_come_first_then_the_most_used() {
        let engine = [Command { name: "/compact".into(), description: String::new() }];
        let mut uses = Uses::default();
        assert_eq!(names("mo", &engine, &uses)[..2], ["/new", "/model"]);
        assert_eq!(names("co", &engine, &uses)[..2], ["/copy", "/context"]);
        uses.add("/compact");
        uses.add("/models");
        assert_eq!(names("co", &engine, &uses)[..2], ["/compact", "/copy"]);
        assert_eq!(names("", &engine, &uses)[0], "/model");
        assert!(names("zzz", &engine, &uses).is_empty());
    }

    #[test]
    fn finds_a_command_by_what_it_does() {
        assert_eq!(names("quyen", &[], &Uses::default()), ["/permission"]);
    }

    #[test]
    fn says_why_a_command_must_wait() {
        assert!(blocked("/compact", true).is_some());
        assert!(blocked("/compact", false).is_none());
        assert!(blocked("/model", true).is_none());
    }

    #[test]
    fn typed_words_name_one_choice() {
        let models = pairs(&[("peto", "Peto"), ("luna", "6 Luna"), ("claude-haiku-5-5", "Haiku 5.5")]);
        assert_eq!(named("haiku", &models), Named::One(2));
        assert_eq!(named("PETO", &models), Named::One(0));
        assert_eq!(named("5", &models), Named::One(2));
        assert_eq!(named("a", &models), Named::Several);
        assert_eq!(named("gemini", &models), Named::None);
    }

    #[test]
    fn the_effort_follows_the_model() {
        let efforts = pairs(&[("low", "thấp"), ("high", "cao"), ("xhigh", "rất cao"), ("max", "tối đa")]);
        assert_eq!(split_effort("haiku cao", &efforts), ("haiku", Some(1)));
        assert_eq!(split_effort("haiku 5.5 rat cao", &efforts), ("haiku 5.5", Some(2)));
        assert_eq!(split_effort("haiku max", &efforts), ("haiku", Some(3)));
        assert_eq!(split_effort("haiku 5.5", &efforts), ("haiku 5.5", None));
        assert_eq!(split_effort("cao", &efforts), ("cao", None));
    }
}
