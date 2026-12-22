//! Commands of stage 3 beyond the conversation itself: `/context`, `/doctor`, `/ps`, `/mcp`, `/skills`, `/connect`,
//! `/init`, `/remember`, `/editor` and `/review`.
use std::{fs, path::Path, time::Duration};

use anyhow::Result;
use serde_json::{Value, json};

use super::{App, Msg, Overlay, VERSION};
use crate::{
    commands::Command,
    composer::Draft,
    engine, git,
    lang::tr,
    picker::{Choice, Kind, Picker},
    remote::{Item, Remote},
};

/// One line of `/doctor`.
#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub ok: bool,
    pub name: String,
    pub detail: String,
}

impl Check {
    fn new(ok: bool, name: &str, detail: impl Into<String>) -> Check {
        Check { ok, name: name.into(), detail: detail.into() }
    }
}

/// An MCP server as `/mcp` lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Server {
    pub name: String,
    pub status: String,
    pub enabled: bool,
    /// Written in this profile's own settings, so it can be removed here.
    pub own: bool,
}

/// What `/mcp` read: the settings section that holds the servers, and the servers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Servers {
    pub namespace: Option<String>,
    pub list: Vec<Server>,
}

/// A model provider whose API key `/connect` stores, under the reference the app uses too.
#[derive(Clone, Debug, PartialEq)]
pub struct Provider {
    pub id: String,
    pub name: String,
    /// The credential reference, such as `OPENAI_API_KEY`.
    pub key: String,
    pub namespace: String,
    pub path: Vec<String>,
    /// The profile names its reference already; otherwise saving a key records it.
    pub named: bool,
    pub configured: bool,
    pub masked: Option<String>,
    pub source: Option<String>,
}

/// The key being typed for a provider. Only dots are drawn.
pub struct KeyEntry {
    pub provider: Provider,
    pub typed: String,
}

/// How `/init` asks for an AGENTS.md. Model instructions are English; the answer follows the user's language.
const INIT: &str = "Survey this project and write an AGENTS.md at its root for coding agents that will work here later: what \
the project is, how it is laid out, how to build, run and test it, and the conventions a contributor must follow. Read \
any existing AGENTS.md, CLAUDE.md, README and build files first. If AGENTS.md exists, update it and keep what still \
holds. Keep it short and factual, and do not invent commands you have not seen in the project.";

/// The end of every `/review` request.
const REVIEW: &str = "Look for bugs, regressions, security problems and missing tests. Do not change any files. Report \
the findings ordered by severity, each with a file:line reference and a one-line reason, and say plainly if there is \
nothing worth fixing.";

impl App {
    // ---- /context and /doctor

    pub(super) fn show_context(&mut self) {
        self.overlay = Some(Overlay::Context);
    }

    /// Checks what can go wrong on this computer: terminal, account, engine, git and MCP servers.
    pub(super) fn doctor(&mut self) {
        let mut checks = vec![match &self.newer {
            Some(version) => {
                Check::new(false, "peto", format!("{VERSION}, {} {version}: /update", tr("có bản", "newer is")))
            }
            None => Check::new(true, "peto", VERSION),
        }];
        checks.push(if self.signed_in() {
            Check::new(true, tr("Tài khoản", "Account"), self.account_name.clone())
        } else {
            Check::new(false, tr("Tài khoản", "Account"), tr("chưa đăng nhập Peto: /login", "not signed in: /login"))
        });
        checks.push(terminal_check());
        self.checks = checks;
        self.overlay = Some(Overlay::Doctor);
        let (engine, remote) = (self.engine.clone(), self.remote.clone());
        let messages = self.messages.clone();
        tokio::spawn(async move {
            let mut more = vec![];
            if let Some(engine) = engine {
                more.push(match engine::status(&engine).await {
                    Ok(Some(status)) if status.running => Check::new(
                        true,
                        "Engine",
                        format!("{} · {} {}", status.version, status.uptime_seconds / 60, tr("phút", "minutes")),
                    ),
                    Ok(_) => Check::new(false, "Engine", tr("không chạy; mở lại peto", "not running; reopen peto")),
                    Err(error) => Check::new(false, "Engine", format!("{error:#}")),
                });
            }
            more.push(match git::version().await {
                Ok(version) => Check::new(true, "git", version),
                Err(_) => Check::new(
                    false,
                    "git",
                    tr("chưa cài; /diff và /review cần nó", "missing; /diff and /review need it"),
                ),
            });
            if let Some(remote) = remote {
                match servers(&remote).await {
                    Ok(found) if found.list.is_empty() => {
                        more.push(Check::new(true, "MCP", tr("chưa có máy chủ nào", "no servers")));
                    }
                    Ok(found) => {
                        let broken: Vec<&str> = found
                            .list
                            .iter()
                            .filter(|server| server.enabled && server.status.starts_with(tr("lỗi", "failed")))
                            .map(|server| server.name.as_str())
                            .collect();
                        more.push(if broken.is_empty() {
                            Check::new(true, "MCP", format!("{} {}", found.list.len(), tr("máy chủ", "server(s)")))
                        } else {
                            Check::new(false, "MCP", format!("{}: {}; /mcp", tr("lỗi", "failing"), broken.join(", ")))
                        });
                    }
                    Err(error) => more.push(Check::new(false, "MCP", format!("{error:#}"))),
                }
            }
            let _ = messages.send(Msg::Checks(more));
        });
    }

    // ---- /ps

    pub(super) fn jobs(&mut self) {
        if self.session.id.is_empty() {
            return self.note(tr("Engine chưa mở xong.", "The engine is not ready yet."));
        }
        let Some(remote) = self.remote.clone() else { return };
        let args = json!({ "request": { "sessionId": self.session.id } });
        self.spawn(async move {
            // A live list: its first item is the current one.
            let mut stream = remote.open("job/list", args);
            let first = tokio::time::timeout(Duration::from_secs(5), stream.next()).await;
            let list = match first {
                Ok(Some(Item::Value(list))) => list,
                Ok(Some(Item::Failed(error))) => anyhow::bail!("{error}"),
                _ => Value::Null,
            };
            Ok(Msg::Jobs(list["jobs"].as_array().cloned().unwrap_or_default()))
        });
    }

    pub(super) fn open_jobs(&mut self, jobs: Vec<Value>) {
        if jobs.is_empty() {
            return self.note(tr("Không có lệnh nền nào.", "No background commands."));
        }
        let now = chrono::Utc::now().timestamp_millis() as f64;
        let mut jobs = jobs;
        jobs.sort_by_key(|job| (job["status"] != "running", -(job["startedAt"].as_f64().unwrap_or(0.0) as i64)));
        let choices = jobs
            .iter()
            .map(|job| {
                let running = job["status"] == "running";
                let end = job["finishedAt"].as_f64().unwrap_or(now);
                let seconds = ((end - job["startedAt"].as_f64().unwrap_or(end)) / 1000.0).max(0.0) as u64;
                let state = match job["status"].as_str().unwrap_or_default() {
                    "running" => tr("đang chạy", "running").to_string(),
                    "stopping" => tr("đang dừng", "stopping").into(),
                    "completed" => tr("đã xong", "done").into(),
                    "killed" => tr("đã dừng", "stopped").into(),
                    other => format!("{} {}", tr("lỗi", "failed"), job["detail"].as_str().unwrap_or(other)),
                };
                Choice {
                    id: job["id"].as_str().unwrap_or_default().into(),
                    label: job["label"].as_str().unwrap_or("?").into(),
                    detail: format!("{state} · {}", duration(seconds)),
                    group: String::new(),
                    current: running,
                }
            })
            .collect();
        let title = tr("Lệnh nền · Enter để dừng", "Background commands · Enter stops one");
        self.overlay = Some(Overlay::Picker(Picker::new(Kind::Jobs, title, choices)));
    }

    pub(super) fn job_chosen(&mut self, choice: &Choice) {
        if !choice.current {
            return self.note(tr("Lệnh này đã xong.", "That command has finished."));
        }
        let request = json!({ "sessionId": self.session.id, "jobId": choice.id });
        self.tell("job/kill", json!({ "request": request }));
        self.note(format!("{} {}", tr("Đã yêu cầu dừng", "Asked to stop"), choice.label));
    }

    // ---- /mcp

    /// `/mcp`, `/mcp add <name> <command or URL>`, `/mcp remove <name>`.
    pub(super) fn mcp(&mut self, rest: &str) {
        let Some(remote) = self.remote.clone() else {
            return self.note(tr("Engine chưa mở xong.", "The engine is not ready yet."));
        };
        let words: Vec<&str> = rest.split_whitespace().collect();
        match words.as_slice() {
            [] => self.spawn(async move { Ok(Msg::Servers(servers(&remote).await?)) }),
            ["add" | "them", name, target @ ..] if !target.is_empty() => {
                let name = name.to_string();
                let entry = if target[0].starts_with("http://") || target[0].starts_with("https://") {
                    json!({ "transport": "streamable-http", "url": target[0] })
                } else {
                    json!({ "transport": "stdio", "command": target[0], "args": target[1..] })
                };
                self.spawn(async move {
                    change_servers(&remote, json!({ "op": "set", "path": ["servers", name], "value": entry })).await?;
                    Ok(Msg::Note(format!("{} {name}. {}", tr("Đã thêm", "Added"), tr("Xem bằng /mcp.", "See /mcp."))))
                });
            }
            ["remove" | "xoa", name] => {
                let name = name.to_string();
                self.spawn(async move {
                    change_servers(&remote, json!({ "op": "unset", "path": ["servers", name] })).await?;
                    Ok(Msg::Note(format!("{} {name}.", tr("Đã xoá", "Removed"))))
                });
            }
            _ => self.note(tr(
                "Gõ: /mcp, /mcp add tên lệnh-hoặc-URL, /mcp remove tên",
                "Type: /mcp, /mcp add name command-or-URL, /mcp remove name",
            )),
        }
    }

    pub(super) fn open_servers(&mut self, found: Servers) {
        if found.list.is_empty() {
            return self.note(tr(
                "Chưa có máy chủ MCP. Thêm: /mcp add tên lệnh-hoặc-URL",
                "No MCP servers. Add one: /mcp add name command-or-URL",
            ));
        }
        let choices = found
            .list
            .iter()
            .map(|server| Choice {
                id: server.name.clone(),
                label: server.name.clone(),
                detail: server.status.clone(),
                group: String::new(),
                current: false,
            })
            .collect();
        self.servers = found;
        self.overlay = Some(Overlay::Picker(Picker::new(Kind::Servers, tr("Máy chủ MCP", "MCP servers"), choices)));
    }

    pub(super) fn server_chosen(&mut self, name: &str) {
        let Some(server) = self.servers.list.iter().find(|server| server.name == name).cloned() else { return };
        let choice = |action: &str, label: &str, detail: &str| Choice {
            id: format!("{action}\n{name}"),
            label: label.into(),
            detail: detail.into(),
            group: String::new(),
            current: false,
        };
        let mut choices = vec![];
        if self.servers.namespace.is_some() {
            choices.push(if server.enabled {
                choice("off", tr("Tắt", "Turn off"), tr("Peto không dùng công cụ của nó", "Peto stops using its tools"))
            } else {
                choice("on", tr("Bật", "Turn on"), "")
            });
        }
        if server.enabled {
            choices.push(choice("restart", tr("Khởi động lại", "Restart"), ""));
        }
        choices.push(choice(
            "probe",
            tr("Thử kết nối", "Test the connection"),
            tr("liệt kê công cụ", "lists its tools"),
        ));
        if server.own && self.servers.namespace.is_some() {
            choices.push(choice("remove", tr("Xoá", "Remove"), tr("bỏ khỏi cài đặt", "removes it from the settings")));
        }
        let title = format!("MCP · {name}");
        self.overlay = Some(Overlay::Picker(Picker::new(Kind::ServerAction, &title, choices)));
    }

    pub(super) fn server_action(&mut self, id: &str) {
        let Some((action, name)) = id.split_once('\n') else { return };
        let Some(remote) = self.remote.clone() else { return };
        let (action, name) = (action.to_string(), name.to_string());
        self.spawn(async move {
            let done = match action.as_str() {
                "on" | "off" => {
                    let path = json!(["servers", name, "enabled"]);
                    change_servers(&remote, json!({ "op": "set", "path": path, "value": action == "on" })).await?;
                    if action == "on" { tr("Đã bật", "Turned on") } else { tr("Đã tắt", "Turned off") }.to_string()
                }
                "remove" => {
                    change_servers(&remote, json!({ "op": "unset", "path": ["servers", name] })).await?;
                    tr("Đã xoá", "Removed").into()
                }
                "restart" => {
                    remote.call::<Value>("mcpManager/restart", json!({ "name": name })).await?;
                    tr("Đang khởi động lại", "Restarting").into()
                }
                _ => {
                    let probe: Value = remote.call("mcpManager/probe", json!({ "name": name })).await?;
                    return Ok(Msg::Note(if probe["ok"] == true {
                        let tools: Vec<&str> =
                            probe["toolNames"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                        format!(
                            "{name}: {} {} {}",
                            tr("kết nối được,", "connected,"),
                            tools.len(),
                            tr("công cụ", "tools")
                        )
                    } else {
                        format!("{name}: {}", probe["message"].as_str().unwrap_or("?"))
                    }));
                }
            };
            Ok(Msg::Note(format!("{done} {name}.")))
        });
    }

    // ---- skills

    /// Loads the skills a person can call by name, for the `/` menu or for `/skills`.
    pub(super) fn load_skills(&mut self, open: bool) {
        if self.session.id.is_empty() {
            return;
        }
        let args = json!({ "request": { "sessionId": self.session.id } });
        self.ask("skills/list", args, move |list: Value| {
            let skills = list["skills"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|skill| {
                    let name = skill["name"].as_str()?;
                    let description = skill["description"].as_str().unwrap_or_default();
                    Some(Command { name: format!("/{name}"), description: format!("Skill · {description}") })
                })
                .collect();
            Msg::Skills(skills, open)
        });
    }

    pub(super) fn open_skills(&mut self) {
        if self.skills.is_empty() {
            return self.note(tr("Chưa có skill nào.", "No skills yet."));
        }
        let choices = self
            .skills
            .iter()
            .map(|skill| Choice {
                id: skill.name.clone(),
                label: skill.name.clone(),
                detail: skill.description.trim_start_matches("Skill · ").into(),
                group: String::new(),
                current: false,
            })
            .collect();
        let title = tr("Skill · Enter để dùng", "Skills · Enter uses one");
        self.overlay = Some(Overlay::Picker(Picker::new(Kind::Skills, title, choices)));
    }

    // ---- /connect

    pub(super) fn connect_keys(&mut self) {
        let Some(remote) = self.remote.clone() else {
            return self.note(tr("Engine chưa mở xong.", "The engine is not ready yet."));
        };
        self.spawn(async move { Ok(Msg::Providers(providers(&remote).await?)) });
    }

    pub(super) fn open_providers(&mut self, providers: Vec<Provider>) {
        if providers.is_empty() {
            return self.note(tr("Engine không có nhà cung cấp nào nhận khóa.", "The engine offers no provider keys."));
        }
        let choices = providers
            .iter()
            .map(|provider| Choice {
                id: provider.id.clone(),
                label: provider.name.clone(),
                detail: match (&provider.masked, provider.configured, provider.source.as_deref()) {
                    (Some(masked), _, _) => format!("{} {masked}", tr("có khóa", "key")),
                    (None, true, Some("env")) => tr("từ biến môi trường", "from the environment").into(),
                    (None, true, _) => tr("đã có khóa", "has a key").into(),
                    (None, false, _) => tr("chưa có khóa", "no key").into(),
                },
                group: String::new(),
                current: provider.configured,
            })
            .collect();
        self.providers = providers;
        let title = tr("Khóa API riêng", "Your own API keys");
        self.overlay = Some(Overlay::Picker(Picker::new(Kind::Providers, title, choices)));
    }

    pub(super) fn provider_chosen(&mut self, id: &str) {
        let Some(provider) = self.providers.iter().find(|provider| provider.id == id).cloned() else { return };
        self.key = Some(KeyEntry { provider, typed: String::new() });
        self.overlay = Some(Overlay::Key);
    }

    pub(super) fn key_input(&mut self, key: crossterm::event::KeyEvent) {
        use crossterm::event::{KeyCode, KeyModifiers};
        let Some(entry) = self.key.as_mut() else { return };
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => {
                self.key = None;
                self.overlay = None;
            }
            KeyCode::Enter => self.save_key(),
            KeyCode::Char('x') if control => self.remove_key(),
            KeyCode::Backspace => drop(entry.typed.pop()),
            KeyCode::Char(letter) if !control => entry.typed.push(letter),
            _ => {}
        }
    }

    /// A pasted key arrives as one piece.
    pub(super) fn key_paste(&mut self, text: &str) {
        if let Some(entry) = self.key.as_mut() {
            entry.typed.push_str(text.trim());
        }
    }

    fn save_key(&mut self) {
        let Some(entry) = self.key.take() else { return };
        self.overlay = None;
        let value = entry.typed.trim().to_string();
        if value.is_empty() {
            return self.note(tr("Chưa nhập khóa nào.", "No key was typed."));
        }
        let Some(remote) = self.remote.clone() else { return };
        let provider = entry.provider;
        self.spawn(async move {
            remote.call::<Value>("credentials/set", json!({ "ref": provider.key, "value": value })).await?;
            // As the app does: a profile that names no reference gets the one the key was stored under.
            if !provider.named && provider.namespace == "llm-pi-ai" {
                let mut path = provider.path.clone();
                path.push("apiKeyEnv".into());
                let ops = json!([{ "op": "set", "path": path, "value": provider.key }]);
                remote.call::<Value>("settings/mutate", json!({ "ns": provider.namespace, "ops": ops })).await?;
            }
            Ok(Msg::KeySaved(format!("{} {}.", tr("Đã lưu khóa cho", "Saved the key for"), provider.name)))
        });
    }

    fn remove_key(&mut self) {
        let Some(entry) = self.key.take() else { return };
        self.overlay = None;
        let Some(remote) = self.remote.clone() else { return };
        let provider = entry.provider;
        self.spawn(async move {
            remote.call::<Value>("credentials/unset", json!({ "ref": provider.key })).await?;
            Ok(Msg::KeySaved(format!("{} {}.", tr("Đã xoá khóa của", "Removed the key of"), provider.name)))
        });
    }

    // ---- AGENTS.md and the editor

    pub(super) fn init(&mut self) {
        self.send(Draft { text: format!("{INIT} {}", answer_language()), images: vec![] });
    }

    /// `/remember`: one line in the project's AGENTS.md, without the model.
    pub(super) fn remember(&mut self, text: &str) {
        let folder = if self.session.cwd.is_empty() { self.cwd.clone() } else { self.session.cwd.clone() };
        match remember_in(Path::new(&folder), text) {
            Ok(()) => self.note(tr(
                "Đã ghi vào AGENTS.md. Gõ /new để chắc chắn Peto đọc bản mới.",
                "Written to AGENTS.md. Type /new to be sure Peto reads it.",
            )),
            Err(error) => self.note(format!("{} {error}", tr("Không ghi được AGENTS.md:", "Cannot write AGENTS.md:"))),
        }
    }

    /// `/editor`: the main loop hands the terminal to the editor and gives the text back through [`App::edited`].
    pub(super) fn open_editor(&mut self) {
        let draft = self.composer.take();
        self.edit_images = draft.images;
        self.edit = Some(draft.text);
    }

    pub fn edited(&mut self, result: Result<Option<String>, String>) {
        let images = std::mem::take(&mut self.edit_images);
        match result {
            Ok(Some(text)) => self.composer.set(&text),
            Ok(None) => self.note(tr("Không có gì thay đổi.", "Nothing changed.")),
            Err(error) => self.note(error),
        }
        images.into_iter().for_each(|picture| self.composer.attach(picture));
    }

    // ---- /review

    pub(super) fn review(&mut self, rest: &str) {
        if !rest.is_empty() {
            return self.send_review(format!("Review the code changes in this repository with this focus: {rest}."));
        }
        let choice = |id: &str, label: &str, detail: &str| Choice {
            id: id.into(),
            label: label.into(),
            detail: detail.into(),
            group: String::new(),
            current: false,
        };
        let choices = vec![
            choice("uncommitted", tr("Thay đổi chưa commit", "Uncommitted changes"), tr("cả tệp mới", "new files too")),
            choice(
                "base",
                tr("So với nhánh gốc", "Against a base branch"),
                tr("như một pull request", "like a pull request"),
            ),
            choice("commit", tr("Một commit", "A commit"), ""),
            choice("custom", tr("Tự ghi yêu cầu", "Your own instructions"), "/review …"),
        ];
        let title = tr("Peto xem lại gì?", "What should Peto review?");
        self.overlay = Some(Overlay::Picker(Picker::new(Kind::Review, title, choices)));
    }

    pub(super) fn review_chosen(&mut self, kind: Kind, choice: &Choice) {
        let cwd = if self.session.cwd.is_empty() { self.cwd.clone() } else { self.session.cwd.clone() };
        match (kind, choice.id.as_str()) {
            (Kind::Review, "uncommitted") => self.send_review(
                "Review the uncommitted changes in this repository: staged, unstaged and untracked files (`git status`, \
                 `git diff HEAD`)."
                    .into(),
            ),
            (Kind::Review, "base") => self.spawn(async move { Ok(Msg::Branches(git::branches(&cwd).await?)) }),
            (Kind::Review, "commit") => self.spawn(async move { Ok(Msg::Commits(git::commits(&cwd).await?)) }),
            (Kind::Review, _) => self.composer.set("/review "),
            (Kind::ReviewBase, base) => self.send_review(format!(
                "Review the changes of the current branch against `{base}`: find the merge base with `git merge-base \
                 HEAD {base}` and review the diff from there to the working tree."
            )),
            (_, commit) => self.send_review(format!("Review commit {commit} (\"{}\"): `git show {commit}`.", choice.label)),
        }
    }

    pub(super) fn open_branches(&mut self, branches: Vec<String>) {
        if branches.is_empty() {
            return self.note(tr("Không thấy nhánh nào.", "No branches found."));
        }
        let choices = branches
            .into_iter()
            .map(|branch| Choice {
                current: matches!(branch.as_str(), "main" | "master"),
                id: branch.clone(),
                label: branch,
                detail: String::new(),
                group: String::new(),
            })
            .collect();
        self.overlay = Some(Overlay::Picker(Picker::new(
            Kind::ReviewBase,
            tr("So với nhánh nào?", "Against which branch?"),
            choices,
        )));
    }

    pub(super) fn open_commits(&mut self, commits: Vec<(String, String)>) {
        if commits.is_empty() {
            return self.note(tr("Chưa có commit nào.", "No commits yet."));
        }
        let choices = commits
            .into_iter()
            .map(|(hash, subject)| Choice {
                id: hash.clone(),
                label: subject,
                detail: hash,
                group: String::new(),
                current: false,
            })
            .collect();
        self.overlay =
            Some(Overlay::Picker(Picker::new(Kind::ReviewCommit, tr("Commit nào?", "Which commit?"), choices)));
    }

    fn send_review(&mut self, request: String) {
        self.send(Draft { text: format!("{request} {REVIEW} {}", answer_language()), images: vec![] });
    }
}

/// These requests are written by peto in English, so the answer would follow them; it follows the interface instead.
fn answer_language() -> &'static str {
    tr("Reply to the user in Vietnamese.", "Reply to the user in English.")
}

/// The terminal this window runs in, and whether it shows everything peto draws.
fn terminal_check() -> Check {
    let name = tr("Terminal", "Terminal");
    if std::env::var_os("WT_SESSION").is_some() {
        Check::new(true, name, "Windows Terminal")
    } else if std::env::var("TERM_PROGRAM").is_ok_and(|program| program == "vscode") {
        Check::new(true, name, "VS Code")
    } else if std::env::var("COLORTERM").is_ok_and(|colors| colors == "truecolor" || colors == "24bit") {
        Check::new(true, name, tr("có màu 24-bit", "24-bit colour"))
    } else {
        Check::new(
            false,
            name,
            tr(
                "cửa sổ console cũ: nên dùng Windows Terminal để đủ màu và phím",
                "the old console: Windows Terminal shows all colours and keys",
            ),
        )
    }
}

/// `90` as "1 phút 30 giây".
fn duration(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{seconds} {}", tr("giây", "s")),
        60..3600 => format!("{} {}", seconds / 60, tr("phút", "min")),
        _ => format!("{} {} {} {}", seconds / 3600, tr("giờ", "h"), seconds % 3600 / 60, tr("phút", "min")),
    }
}

/// The settings section of the MCP manager: its name, its resolved value and the profile's own part.
async fn mcp_settings(remote: &Remote) -> Result<Option<(String, Value, Value)>> {
    let described: Value = remote.call("settings/describe", json!({})).await?;
    let found = described["namespaces"].as_array().into_iter().flatten().find(|namespace| {
        namespace["ns"].as_str().is_some_and(|name| name.contains("mcp")) && namespace["value"]["servers"].is_object()
    });
    Ok(found.map(|namespace| {
        (
            namespace["ns"].as_str().unwrap_or_default().to_string(),
            namespace["value"].clone(),
            namespace["user"].clone(),
        )
    }))
}

async fn change_servers(remote: &Remote, op: Value) -> Result<()> {
    let Some((namespace, ..)) = mcp_settings(remote).await? else {
        anyhow::bail!("{}", tr("engine không mở phần cài đặt MCP", "the engine exposes no MCP settings"));
    };
    remote.call::<Value>("settings/mutate", json!({ "ns": namespace, "ops": [op] })).await?;
    Ok(())
}

/// The servers and their state: the manager's live view, joined with the settings that switch them.
async fn servers(remote: &Remote) -> Result<Servers> {
    let settings = mcp_settings(remote).await?;
    let mut stream = remote.open("mcpManager/watch", json!({}));
    let views = match tokio::time::timeout(Duration::from_secs(5), stream.next()).await {
        Ok(Some(Item::Value(views))) => views,
        _ => Value::Null,
    };
    drop(stream);
    let configured = settings.as_ref().map(|(_, value, _)| value["servers"].clone()).unwrap_or_default();
    let own = settings.as_ref().map(|(_, _, user)| user["servers"].clone()).unwrap_or_default();
    let mut list: Vec<Server> = views
        .as_array()
        .into_iter()
        .flatten()
        .filter(|view| view["configured"] != false)
        .map(|view| {
            let name = view["name"].as_str().unwrap_or_default().to_string();
            Server {
                status: status_text(&view["status"]),
                enabled: configured[&name]["enabled"] != false && view["status"]["state"] != "disabled",
                own: own[&name].is_object(),
                name,
            }
        })
        .collect();
    for (name, entry) in configured.as_object().into_iter().flatten() {
        if !list.iter().any(|server| &server.name == name) {
            let enabled = entry["enabled"] != false;
            let status = if enabled { tr("chưa chạy", "not running") } else { tr("đang tắt", "off") }.into();
            list.push(Server { name: name.clone(), status, enabled, own: own[name].is_object() });
        }
    }
    list.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Servers { namespace: settings.map(|(namespace, ..)| namespace), list })
}

fn status_text(status: &Value) -> String {
    let error = status["lastError"].as_str().unwrap_or_default();
    match status["state"].as_str().unwrap_or_default() {
        "connected" => {
            format!(
                "{} · {} {}",
                tr("đang chạy", "running"),
                status["toolCount"].as_u64().unwrap_or(0),
                tr("công cụ", "tools")
            )
        }
        "connecting" | "reconnecting" => tr("đang kết nối", "connecting").into(),
        "disabled" => tr("đang tắt", "off").into(),
        "waiting-authorization" => tr("cần đăng nhập, làm trong app", "needs sign-in, in the app").into(),
        "waiting-credentials" => format!("{}: {error}", tr("thiếu khóa", "missing a key")),
        "closed" => tr("đã đóng", "closed").into(),
        _ => format!("{}: {}", tr("lỗi", "failed"), if error.is_empty() { "?" } else { error }),
    }
}

/// The providers the engine takes keys for, with where each key would be stored and whether one is.
async fn providers(remote: &Remote) -> Result<Vec<Provider>> {
    let list: Value = remote.call("llm/listConfigurableProviders", json!({})).await?;
    let settings: Value = remote.call("settings/describe", json!({})).await?;
    let mut providers: Vec<Provider> = list
        .as_array()
        .into_iter()
        .flatten()
        // Routes that only sign in, such as an account, take no key.
        .filter(|item| {
            let auth = &item["nativeAuth"];
            let sign_in_only = auth["oauth"] == true && auth["env"].as_array().is_some_and(Vec::is_empty);
            item["provider"] != "peto" && !sign_in_only
        })
        .map(|item| {
            let id = item["provider"].as_str().unwrap_or_default().to_string();
            let namespace = item["settingsNs"].as_str().unwrap_or_default().to_string();
            let path: Vec<String> = item["settingsPath"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|part| part.as_str().map(str::to_string))
                .collect();
            let section = settings["namespaces"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|section| section["ns"] == namespace.as_str())
                .map(|section| section["value"].clone())
                .unwrap_or_default();
            let profile = path.iter().fold(&section, |value, part| &value[part.as_str()]);
            let named = profile["apiKeyEnv"].as_str().filter(|name| !name.is_empty()).map(str::to_string);
            Provider {
                name: item["displayName"].as_str().unwrap_or(&id).to_string(),
                key: named.clone().unwrap_or_else(|| key_name(&id)),
                named: named.is_some(),
                id,
                namespace,
                path,
                configured: false,
                masked: None,
                source: None,
            }
        })
        .collect();
    let keys: Vec<&str> = providers.iter().map(|provider| provider.key.as_str()).collect();
    let described: Value = remote.call("credentials/describe", json!({ "refs": keys })).await?;
    for provider in &mut providers {
        let info = &described[provider.key.as_str()];
        provider.configured = info["configured"] == true;
        provider.masked = info["masked"].as_str().map(str::to_string);
        provider.source = info["source"].as_str().map(str::to_string);
    }
    providers.sort_by_key(|provider| (!provider.configured, provider.name.to_lowercase()));
    Ok(providers)
}

/// The reference the app derives for a provider: `openai` becomes `OPENAI_API_KEY`.
fn key_name(provider: &str) -> String {
    // `provider.toUpperCase().replace(/[^A-Z0-9]+/g, '_')`, then the suffix.
    let mut name = String::new();
    for letter in provider.to_uppercase().chars() {
        if letter.is_ascii_uppercase() || letter.is_ascii_digit() {
            name.push(letter);
        } else if !name.ends_with('_') || name.is_empty() {
            name.push('_');
        }
    }
    format!("{name}_API_KEY")
}

/// Adds `- text` to the folder's AGENTS.md, after a list if the file ends with one.
fn remember_in(folder: &Path, text: &str) -> std::io::Result<()> {
    let path = folder.join("AGENTS.md");
    let mut body = fs::read_to_string(&path).unwrap_or_default();
    let line = text.trim().replace('\n', " ");
    if body.trim().is_empty() {
        body = format!("# AGENTS.md\n\n- {line}\n");
    } else {
        if !body.ends_with('\n') {
            body.push('\n');
        }
        let last = body.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or_default();
        if !last.trim_start().starts_with("- ") {
            body.push('\n');
        }
        body.push_str(&format!("- {line}\n"));
    }
    fs::write(path, body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derives_key_names_like_the_app() {
        assert_eq!(key_name("openai"), "OPENAI_API_KEY");
        assert_eq!(key_name("google-vertex"), "GOOGLE_VERTEX_API_KEY");
        assert_eq!(key_name("x.ai"), "X_AI_API_KEY");
    }

    #[test]
    fn remembers_in_a_list() {
        let folder = std::env::temp_dir().join(format!("peto-remember-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&folder).unwrap();
        remember_in(&folder, "Dùng tab").unwrap();
        remember_in(&folder, "Chạy pytest\ntrước khi commit").unwrap();
        let text = fs::read_to_string(folder.join("AGENTS.md")).unwrap();
        assert_eq!(text, "# AGENTS.md\n\n- Dùng tab\n- Chạy pytest trước khi commit\n");
        fs::write(folder.join("AGENTS.md"), "# Dự án\n\nĐoạn văn.").unwrap();
        remember_in(&folder, "Một điều").unwrap();
        assert_eq!(fs::read_to_string(folder.join("AGENTS.md")).unwrap(), "# Dự án\n\nĐoạn văn.\n\n- Một điều\n");
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn describes_server_states() {
        assert!(status_text(&json!({ "state": "connected", "toolCount": 3 })).contains('3'));
        assert!(status_text(&json!({ "state": "failed", "lastError": "ENOENT" })).contains("ENOENT"));
        assert_eq!(duration(90), format!("1 {}", tr("phút", "min")));
    }
}
