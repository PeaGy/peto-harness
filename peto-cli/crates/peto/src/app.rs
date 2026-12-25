//! Application state and what every input, engine frame and reply does to it. Drawing lives in `ui`.
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    layout::{Position, Rect},
    text::Line,
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::{
    api, blank, clipboard,
    commands::{self, Named, named},
    composer::{Composer, Draft, Trigger},
    engine::{self, Attachment, Engine},
    git,
    input::Input,
    install::{self, Outcome as Installed, Source},
    lang::{self, tr},
    picker::{Choice, Kind, Pick, Picker, fold},
    remote::{CallError, Item, Remote, Stream},
    request::{Decision, Request},
    session::{Boundary, Content, Outcome, Session},
    ui::{layout::clip, theme::Theme},
};

pub mod more;
pub mod undo;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// A second press within this time confirms leaving or stopping.
const CONFIRM: Duration = Duration::from_secs(2);
/// Turns longer than this ring the bell when they end in an unfocused window.
const LONG_TURN: Duration = Duration::from_secs(10);

/// Time a new request ignores keys, against answering it by accident.
const REQUEST_GUARD: Duration = Duration::from_millis(350);
const RECONNECT_ATTEMPTS: usize = 6;
const RECONNECT_DELAY: Duration = Duration::from_millis(700);

pub enum Msg {
    Input(Input),
    Connected(Box<Connection>),
    ConnectionFailed(String),
    /// The forwarded-event stream ended: the engine or the connection is gone.
    Disconnected,
    Forwarded(Value),
    Control(Value),
    Follow(u64, Item),
    FollowEnded(u64),
    /// A copy of the session was made; open it, with a note and the prompt to put back.
    Forked {
        id: String,
        cwd: String,
        note: String,
        draft: Option<String>,
    },
    /// The side question has its own session now.
    SideOpened(String),
    SideFollow(u64, Item),
    /// Checks of `/doctor` that needed the engine or git.
    Checks(Vec<more::Check>),
    Jobs(Vec<Value>),
    Servers(more::Servers),
    Providers(Vec<more::Provider>),
    KeySaved(String),
    /// Skills of the session; `true` opens their list.
    Skills(Vec<commands::Command>, bool),
    /// What the engine can undo; `rewind` is the turn `/rewind` goes back before.
    Undoable {
        session: String,
        list: Vec<undo::Undoable>,
        rewind: Option<usize>,
    },
    Undone {
        session: String,
        result: Value,
        rewind: Option<usize>,
    },
    Branches(Vec<String>),
    Commits(Vec<(String, String)>),
    Account(Box<api::AccountGetStateResult>),
    AccountName(String),
    Usage(Usage),
    Models(Box<api::ModelsCatalogResult>),
    Commands(Vec<commands::Command>),
    Sessions(Vec<SessionRow>),
    Files(String, Vec<(String, bool)>),
    Changes(Result<Vec<git::Change>>),
    /// A session was created or chosen; `true` asks to load its history.
    Opened {
        id: String,
        cwd: String,
    },
    Sent(Result<(), String>),
    CommandDone(Result<String, String>),
    Error(String),
    Note(String),
    /// A version newer than this one exists.
    Newer(String),
    Installing(install::Progress),
    Installed(Result<Installed, String>),
}

impl From<Input> for Msg {
    fn from(input: Input) -> Msg {
        Msg::Input(input)
    }
}

pub struct Connection {
    attachment: Attachment,
    remote: Remote,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage {
    pub plan: String,
    pub unlimited: bool,
    pub session: Window,
    pub week: Window,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Window {
    pub percent: f64,
    pub resets: Option<chrono::DateTime<chrono::Local>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SessionRow {
    pub id: String,
    pub title: String,
    pub cwd: String,
    pub updated: chrono::DateTime<chrono::Local>,
    pub running: bool,
}

pub enum Overlay {
    Picker(Picker),
    /// The side question of `/btw`, with its answer.
    Side,
    Context,
    Doctor,
    /// A key being typed for `/connect`.
    Key,
    Usage,
    Help,
    SignIn,
    Changes(Changes),
}

/// The scrollable view of `/diff`.
#[derive(Default)]
pub struct Changes {
    pub files: Vec<git::Change>,
    pub top: usize,
    /// Rows for one width, and the row where each file starts.
    pub drawn: Option<(u16, Vec<Line<'static>>, Vec<usize>)>,
    pub height: usize,
}

impl Changes {
    fn key(&mut self, code: KeyCode) {
        let Some((_, rows, starts)) = &self.drawn else { return };
        let page = self.height.saturating_sub(2) as isize;
        let by = |rows: isize| self.top.saturating_add_signed(rows);
        let wanted = match code {
            KeyCode::Up => by(-1),
            KeyCode::Down => by(1),
            KeyCode::PageUp => by(-page),
            KeyCode::PageDown | KeyCode::Char(' ') => by(page),
            KeyCode::Home => 0,
            KeyCode::End => usize::MAX,
            KeyCode::Right => starts.iter().find(|start| **start > self.top).copied().unwrap_or(self.top),
            KeyCode::Left => starts.iter().rev().find(|start| **start < self.top).copied().unwrap_or(0),
            _ => self.top,
        };
        self.top = wanted.min(rows.len().saturating_sub(self.height));
    }
}

/// The list above the prompt for `/` and `@`.
pub struct Menu {
    pub trigger: Trigger,
    pub items: Vec<MenuItem>,
    /// `None` while the only close match is a command that needs its full name.
    pub selected: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MenuItem {
    pub label: String,
    pub detail: String,
    pub directory: bool,
    /// The whole prompt this line stands for, when that is more than its label.
    pub prompt: Option<String>,
    /// Why this line cannot be chosen now.
    pub blocked: Option<&'static str>,
}

/// What a click on a drawn area does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    Request(usize),
    Picker(usize),
    Menu(usize),
    /// Outside an open panel.
    CloseOverlay,
    ToEnd,
}

/// A mouse selection in the conversation, in document rows and screen columns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Selection {
    pub from: (usize, u16),
    pub to: (usize, u16),
}

/// Filled while drawing, read by the mouse.
#[derive(Default)]
pub struct Screen {
    pub hits: Vec<(Rect, Target)>,
    pub conversation: Rect,
    /// First visible document row and the number of rows.
    pub top: usize,
    pub rows: usize,
    /// Plain text of every conversation row, for copying.
    pub text: Vec<String>,
}

pub struct App {
    pub theme: &'static Theme,
    pub cwd: String,
    pub session: Session,
    pub composer: Composer,
    pub request: Option<Request>,
    /// Forwarded requests of this session behind the open one.
    waiting: Vec<Request>,
    /// Every forwarded request without an answer, of any session. The engine sends each one to a window once, often
    /// before that window opens the session, so it is kept until then.
    unanswered: Vec<Value>,
    pub overlay: Option<Overlay>,
    pub menu: Option<Menu>,
    pub notice: Option<(String, Instant)>,
    /// Said on the first screen.
    pub remark: Option<String>,
    /// The version an update would bring.
    pub newer: Option<String>,
    /// What a running update is doing.
    pub installing: Option<String>,
    /// The version an update installed during this window.
    installed: Option<String>,
    /// Arguments to open the new version with, in this terminal, once this window has closed.
    pub relaunch: Option<Vec<String>>,
    pub connecting: Option<Instant>,
    pub turn_started: Option<Instant>,
    pub account: Option<api::AccountGetStateResult>,
    pub account_name: String,
    pub usage: Option<Usage>,
    pub expanded: bool,
    /// Rows scrolled up from the end.
    pub scroll: usize,
    pub selection: Option<Selection>,
    pub screen: Screen,
    pub quit: bool,
    pub bell: bool,
    pub frame: u64,
    focused: bool,
    engine: Option<Engine>,
    remote: Option<Remote>,
    attachment: Option<Attachment>,
    follow: Option<tokio::task::JoinHandle<()>>,
    generation: u64,
    models: Vec<(String, String, api::ModelsCatalogResultGroupsItemModelsItem)>,
    commands: Vec<commands::Command>,
    uses: commands::Uses,
    sessions: Vec<SessionRow>,
    /// What `/resume` was asked to find.
    session_query: String,
    /// Prompts written before the session was ready.
    outbox: Vec<Draft>,
    resume: Option<String>,
    pick_session: bool,
    /// When the open request appeared.
    asked: Option<Instant>,
    /// Keys go to the prompt although a request is open.
    pub writing: bool,
    /// When `/compact` started.
    pub compacting: Option<Instant>,
    /// An unknown command, kept until Enter sends it as a message.
    unknown: Option<String>,
    /// Whether the copy that `/fork` is opening should be in plan mode, as its source is.
    copy_plans: Option<bool>,
    confirm_quit: Option<Instant>,
    confirm_stop: Option<Instant>,
    blank: blank::Blank,
    /// The open side question.
    pub side: Option<Side>,
    undoable: Vec<undo::Undoable>,
    pub checks: Vec<more::Check>,
    servers: more::Servers,
    providers: Vec<more::Provider>,
    pub key: Option<more::KeyEntry>,
    /// Skills a person can call by name, offered in the `/` menu.
    skills: Vec<commands::Command>,
    /// The sign-in panel has opened by itself once.
    offered_sign_in: bool,
    /// Text for the editor of `/editor`; the main loop takes it.
    pub edit: Option<String>,
    edit_images: Vec<crate::clipboard::Picture>,
    messages: UnboundedSender<Msg>,
}

/// A side question: a copy of the session that answers it, read only and kept out of the session list.
pub struct Side {
    pub question: String,
    pub session: Session,
    follow: Option<tokio::task::JoinHandle<()>>,
    generation: u64,
}

/// What to open first.
#[derive(Default)]
pub struct Start {
    pub resume: Option<String>,
    pub pick_session: bool,
    /// Something to say on the first screen.
    pub remark: Option<String>,
}

impl App {
    pub fn new(
        cwd: String,
        start: Start,
        theme: &'static Theme,
        engine: Option<Engine>,
        messages: UnboundedSender<Msg>,
    ) -> App {
        App {
            theme,
            session: Session::new(String::new(), cwd.clone()),
            cwd,
            composer: Composer::new(theme.info),
            request: None,
            waiting: vec![],
            unanswered: vec![],
            overlay: None,
            menu: None,
            notice: None,
            remark: start.remark,
            newer: None,
            installing: None,
            installed: None,
            relaunch: None,
            connecting: None,
            turn_started: None,
            account: None,
            account_name: String::new(),
            usage: None,
            expanded: false,
            scroll: 0,
            selection: None,
            screen: Screen::default(),
            quit: false,
            bell: false,
            frame: 0,
            focused: true,
            engine,
            remote: None,
            attachment: None,
            follow: None,
            generation: 0,
            models: vec![],
            commands: vec![],
            uses: commands::Uses::load(),
            sessions: vec![],
            session_query: String::new(),
            outbox: vec![],
            resume: start.resume,
            pick_session: start.pick_session,
            asked: None,
            writing: false,
            compacting: None,
            unknown: None,
            copy_plans: None,
            confirm_quit: None,
            confirm_stop: None,
            blank: blank::Blank::default(),
            side: None,
            undoable: vec![],
            checks: vec![],
            servers: more::Servers::default(),
            providers: vec![],
            key: None,
            skills: vec![],
            offered_sign_in: false,
            edit: None,
            edit_images: vec![],
            messages,
        }
    }

    /// Whether something on screen changes by itself.
    pub fn animated(&self) -> bool {
        let asking = self.side.as_ref().is_some_and(|side| side.session.running);
        self.connecting.is_some()
            || self.compacting.is_some()
            || self.session.running
            || asking
            || self.notice.is_some()
    }

    pub fn tick(&mut self) {
        self.frame += 1;
        if self.notice.as_ref().is_some_and(|(_, shown)| shown.elapsed() > Duration::from_secs(8)) {
            self.notice = None;
        }
    }

    pub fn note(&mut self, text: impl Into<String>) {
        self.notice = Some((text.into(), Instant::now()));
    }

    // ---- connection

    /// Attaches to the engine and connects, in the background.
    pub fn connect(&mut self) {
        self.connecting.get_or_insert_with(Instant::now);
        let Some(engine) = self.engine.clone() else { return };
        let messages = self.messages.clone();
        // An engine that just died can still answer for a moment, so a reconnection tries again.
        let attempts = if self.session.id.is_empty() { 1 } else { RECONNECT_ATTEMPTS };
        tokio::spawn(async move {
            let mut connected = attach(&engine).await;
            for _ in 1..attempts {
                if connected.is_ok() {
                    break;
                }
                tokio::time::sleep(RECONNECT_DELAY).await;
                connected = attach(&engine).await;
            }
            match connected {
                Ok((connection, events)) => {
                    let control = connection.remote.open("session/control", json!({}));
                    let _ = messages.send(Msg::Connected(Box::new(connection)));
                    tokio::spawn(forward(control, messages.clone(), Msg::Control, None));
                    forward(events, messages, Msg::Forwarded, Some(Msg::Disconnected)).await;
                }
                Err(error) => drop(messages.send(Msg::ConnectionFailed(format!("{error:#}")))),
            }
        });
    }

    fn connected(&mut self, connection: Connection) {
        self.notice = None;
        if connection.attachment.environment_differs {
            self.note(tr(
                "Engine không chạy trong môi trường Python của cửa sổ này. Tắt bằng `engine stop` rồi mở lại để dùng nó.",
                "The engine runs outside this window's Python environment. Run `engine stop` and reopen to use it.",
            ));
        }
        // An open session covers the first screen.
        if self.resume.is_some()
            && let Some(remark) = self.remark.take()
        {
            self.note(remark);
        }
        self.remote = Some(connection.remote);
        self.attachment = Some(connection.attachment);
        self.ask("account/getState", json!({}), |state| Msg::Account(Box::new(state)));
        if self.session.id.is_empty() {
            self.load_catalog();
        } else {
            let (id, cwd) = (self.session.id.clone(), self.session.cwd.clone());
            self.connecting = None;
            self.open_session(id, cwd);
        }
    }

    fn load_catalog(&mut self) {
        self.ask("models/catalog", json!({}), |catalog| Msg::Models(Box::new(catalog)));
        self.refresh_usage();
        if self.pick_session {
            self.load_sessions();
        }
        match self.resume.take() {
            Some(id) => {
                self.connecting = None;
                self.open_session(id, self.cwd.clone());
            }
            None => self.create_session(),
        }
    }

    fn create_session(&mut self) {
        let Some(remote) = self.remote.clone() else { return };
        let (cwd, reusable) = (self.cwd.clone(), self.blank.claim(&self.cwd));
        self.spawn(async move {
            let mut request = json!({ "cwd": cwd });
            if let Some(id) = reusable {
                request["sessionId"] = id.into();
            }
            let made: api::SessionCreateResult = remote.call("session/create", json!({ "request": request })).await?;
            Ok(Msg::Opened { id: made.session_id, cwd })
        });
    }

    /// Shows a session and follows it from a complete snapshot.
    fn open_session(&mut self, id: String, cwd: String) {
        if id != self.session.id {
            let previous = std::mem::replace(&mut self.session, Session::new(id.clone(), cwd));
            // A session without its own choice runs the default, which is also the last choice made here.
            self.session.provider = previous.provider;
            self.session.model = previous.model;
            self.session.effort = previous.effort;
            self.composer.forget_history();
            self.request = None;
            self.waiting.clear();
            self.writing = false;
            self.compacting = None;
            self.turn_started = None;
            let waiting: Vec<Value> = self.unanswered.iter().filter(|event| event["agentId"] == *id).cloned().collect();
            waiting.iter().for_each(|event| self.show_request(event));
        }
        if let Some(attachment) = &self.attachment {
            attachment.show(&id);
        }
        self.scroll = 0;
        self.selection = None;
        self.follow();
        let args = json!({ "agentId": id });
        self.ask("commands/list", args, |list: api::CommandsListResult| Msg::Commands(commands::from_engine(&list.0)));
        self.load_skills(false);
    }

    fn follow(&mut self) {
        let Some(remote) = self.remote.clone() else { return };
        if let Some(follow) = self.follow.take() {
            follow.abort();
        }
        self.generation += 1;
        let generation = self.generation;
        let request = api::SessionFollowRequest {
            activate: Some(true),
            address: api::SessionFollowRequestAddress::Session { session_id: self.session.id.clone() },
            assistant_stream: Some(true),
            max_messages: Some(500.0),
            turn_window: None,
        };
        let mut stream = remote.open("session/follow", json!({ "request": request }));
        let messages = self.messages.clone();
        self.follow = Some(tokio::spawn(async move {
            while let Some(item) = stream.next().await {
                if messages.send(Msg::Follow(generation, item)).is_err() {
                    return;
                }
            }
            let _ = messages.send(Msg::FollowEnded(generation));
        }));
    }

    fn spawn(&self, work: impl Future<Output = Result<Msg>> + Send + 'static) {
        let messages = self.messages.clone();
        tokio::spawn(async move {
            let _ = messages.send(work.await.unwrap_or_else(|error| Msg::Error(explain(&error))));
        });
    }

    /// Calls the engine and turns the reply into a message.
    fn ask<T: DeserializeOwned + Send>(
        &self,
        method: &'static str,
        args: Value,
        then: impl FnOnce(T) -> Msg + Send + 'static,
    ) {
        let Some(remote) = self.remote.clone() else { return };
        self.spawn(async move { Ok(then(remote.call(method, args).await?)) });
    }

    /// Calls the engine for its effect; only a failure is reported.
    fn tell(&self, method: &'static str, args: Value) {
        let Some(remote) = self.remote.clone() else { return };
        let messages = self.messages.clone();
        tokio::spawn(async move {
            if let Err(error) = remote.call::<Value>(method, args).await {
                let _ = messages.send(Msg::Error(explain(&error)));
            }
        });
    }

    fn refresh_usage(&self) {
        let client = client();
        self.ask("account/getBalance", json!({ "client": client }), |balance: api::AccountGetBalanceResult| {
            Msg::Usage(balance.into())
        });
    }

    fn load_sessions(&self) {
        self.ask("session/list", json!({ "_request": {} }), |list: Value| Msg::Sessions(SessionRow::from_list(&list)));
    }

    // ---- messages

    pub fn handle(&mut self, message: Msg) {
        self.apply(message);
        // However the panel was closed, its question stops with it.
        if self.side.is_some() && !matches!(self.overlay, Some(Overlay::Side)) {
            self.close_side();
        }
    }

    fn apply(&mut self, message: Msg) {
        match message {
            Msg::Input(input) => self.input(input),
            Msg::Connected(connection) => self.connected(*connection),
            Msg::ConnectionFailed(error) => {
                self.connecting = None;
                self.session
                    .notice(&format!("{} {error}", tr("Không mở được engine:", "The engine did not start:")), true);
            }
            Msg::Disconnected => {
                self.remote = None;
                self.attachment = None;
                self.session.running = false;
                self.turn_started = None;
                self.request = None;
                self.waiting.clear();
                self.unanswered.clear();
                self.note(tr("Mất kết nối với engine, đang nối lại…", "Lost the engine, reconnecting…"));
                self.connect();
            }
            Msg::Forwarded(event) => self.forwarded(&event),
            Msg::Control(value) => self.control(value),
            Msg::Follow(generation, item) if generation == self.generation => self.followed(item),
            Msg::FollowEnded(generation) if generation == self.generation && self.remote.is_some() => self.follow(),
            Msg::Follow(..) | Msg::FollowEnded(_) => {}
            Msg::Forked { id, cwd, note, draft } => {
                // The engine cuts the copy before notes that wait for the next turn, so it can miss a `/plan off`.
                self.copy_plans = draft.is_none().then_some(self.session.plan_mode);
                // The copy is a session with messages; the folder's unused session stays for the next window.
                self.blank = blank::Blank::default();
                self.open_session(id, cwd);
                if let Some(draft) = draft {
                    self.composer.set(&draft);
                }
                self.note(note);
            }
            Msg::SideOpened(id) => self.follow_side(id),
            Msg::Checks(more) => {
                if matches!(self.overlay, Some(Overlay::Doctor)) {
                    self.checks.extend(more);
                }
            }
            Msg::Jobs(jobs) => self.open_jobs(jobs),
            Msg::Servers(found) => self.open_servers(found),
            Msg::Providers(providers) => self.open_providers(providers),
            Msg::KeySaved(note) => {
                self.note(note);
                self.ask("models/catalog", json!({}), |catalog| Msg::Models(Box::new(catalog)));
            }
            Msg::Skills(skills, open) => {
                self.skills = skills;
                if open {
                    self.open_skills();
                }
            }
            Msg::Undoable { session, list, rewind } => self.undoable(&session, list, rewind),
            Msg::Undone { session, result, rewind } => self.undone(&session, &result, rewind),
            Msg::Branches(branches) => self.open_branches(branches),
            Msg::Commits(commits) => self.open_commits(commits),
            Msg::SideFollow(generation, item) => self.side_followed(generation, item),
            Msg::Account(state) => self.account_state(*state),
            Msg::AccountName(name) => self.account_name = name,
            Msg::Usage(usage) => self.usage = Some(usage),
            Msg::Models(catalog) => {
                if self.session.model.is_empty() {
                    self.session.provider = catalog.default.provider;
                    self.session.model = catalog.default.model;
                    self.session.effort = catalog.default.reasoning_effort;
                }
                let models = catalog.groups.into_iter().flat_map(|group| {
                    let (id, name) = (group.id, group.name);
                    group.models.into_iter().map(move |model| (id.clone(), name.clone(), model))
                });
                self.models = models.collect();
            }
            Msg::Commands(commands) => {
                self.commands = commands;
                self.refresh_menu();
            }
            Msg::Sessions(rows) => {
                self.sessions = rows;
                self.open_session_picker();
            }
            Msg::Files(query, files) => self.files(&query, files),
            Msg::Changes(Err(error)) => self.note(error.to_string()),
            Msg::Changes(Ok(files)) if files.is_empty() => {
                self.note(tr("Không có thay đổi nào chưa commit.", "Nothing has changed since the last commit."));
            }
            Msg::Changes(Ok(files)) => self.overlay = Some(Overlay::Changes(Changes { files, ..Changes::default() })),
            Msg::Opened { id, cwd } => {
                self.connecting = None;
                self.blank.hold(&id);
                self.open_session(id, cwd);
            }
            Msg::Note(text) => self.note(text),
            Msg::Newer(version) => self.newer = Some(version),
            Msg::Installing(progress) => self.installing = Some(progress.text()),
            Msg::Installed(result) => {
                self.installing = None;
                match result {
                    Ok(Installed::Current(version)) => {
                        self.note(format!("{} {version}.", tr("Đang là bản mới nhất:", "Already the newest:")));
                    }
                    Ok(Installed::Installed(version)) => {
                        self.newer = None;
                        self.installed = Some(version);
                        self.offer_restart();
                    }
                    Err(error) => self.session.notice(&error, true),
                }
            }
            Msg::Sent(Ok(())) => {}
            Msg::Sent(Err(error)) => {
                self.turn_started = None;
                self.session.notice(&error, true);
            }
            Msg::CommandDone(Ok(text)) => {
                self.compacting = None;
                // The summary's own event has already said that it is done.
                if !text.is_empty() && !text.starts_with("Compacted ") {
                    self.session.notice(&lang::reply(&text), false);
                }
            }
            Msg::CommandDone(Err(error)) => {
                self.compacting = None;
                self.session.notice(&lang::reply(&error), true);
            }
            Msg::Error(error) => self.session.notice(&error, true),
        }
    }

    fn account_state(&mut self, state: api::AccountGetStateResult) {
        let signed_in = state.status == api::AccountGetStateResultStatus::CredentialStored;
        let was_signed_in = self.signed_in();
        self.account = Some(state);
        if signed_in && !was_signed_in {
            if matches!(self.overlay, Some(Overlay::SignIn)) {
                self.overlay = None;
            }
            self.ask("account/getProfile", json!({ "client": client() }), |profile: Value| {
                Msg::AccountName(profile["value"]["name"].as_str().unwrap_or_default().into())
            });
            self.ask("models/catalog", json!({}), |catalog| Msg::Models(Box::new(catalog)));
            self.refresh_usage();
        } else if !signed_in && self.overlay.is_none() && !std::mem::replace(&mut self.offered_sign_in, true) {
            // Once per window: a panel that comes back on every account change would take keys meant for the prompt,
            // and the user's own API keys work without an account. /login opens it again.
            self.overlay = Some(Overlay::SignIn);
        }
        // The browser step finishes outside this program, so an open attempt is asked about until it settles.
        let attempt = self.account.as_ref().and_then(|state| state.attempt.as_ref());
        if attempt.is_some_and(|attempt| attempting(attempt.phase)) {
            let Some(remote) = self.remote.clone() else { return };
            self.spawn(async move {
                tokio::time::sleep(Duration::from_millis(800)).await;
                Ok(Msg::Account(Box::new(remote.call("account/getState", json!({})).await?)))
            });
        }
    }

    pub fn signed_in(&self) -> bool {
        self.account.as_ref().is_some_and(|state| state.status == api::AccountGetStateResultStatus::CredentialStored)
    }

    fn followed(&mut self, item: Item) {
        let value = match item {
            Item::Value(value) => value,
            Item::Failed(error) => {
                // Leave the session on screen; another window may be writing to it.
                self.generation += 1;
                self.session.notice(&error, true);
                return;
            }
        };
        let was_running = self.session.running;
        let opened = value["type"] == "snapshot";
        match self.session.follow(value) {
            Ok(Outcome::Applied) => {}
            Ok(Outcome::Reopen) => return self.follow(),
            Err(error) => {
                self.note(format!("{}: {error}", tr("Không đọc được một sự kiện", "Could not read an event")));
                return;
            }
        }
        if opened {
            for entry in &self.session.entries {
                if let Content::User { text, .. } = &entry.content {
                    self.composer.remember(text);
                }
            }
            if self.copy_plans.take().is_some_and(|plans| plans != self.session.plan_mode) {
                self.run_engine_command(if self.session.plan_mode { "/plan off" } else { "/plan" }.into());
            }
            std::mem::take(&mut self.outbox).into_iter().for_each(|draft| self.send(draft));
        }
        match (was_running, self.session.running) {
            (false, true) => drop(self.turn_started.get_or_insert_with(Instant::now)),
            (true, false) => {
                let long = self.turn_started.take().is_some_and(|started| started.elapsed() > LONG_TURN);
                self.bell |= long && !self.focused;
                self.request = None;
                self.waiting.clear();
                self.refresh_usage();
            }
            _ => {}
        }
    }

    fn control(&mut self, value: Value) {
        // Only projections of the open session matter; its snapshot already carried the baseline.
        if value["type"] == "projection" && value["sessionId"] == self.session.id.as_str() {
            for change in value["changes"].as_array().into_iter().flatten() {
                self.session.projection(change["key"].as_str().unwrap_or_default(), &change["val"]);
            }
        }
    }

    fn forwarded(&mut self, event: &Value) {
        let name = event["event"].as_str().unwrap_or_default();
        let event_id = event["eventId"].as_str().unwrap_or_default();
        match event["type"].as_str() {
            Some("waterfall") => {
                self.unanswered.push(event.clone());
                if event["agentId"] == self.session.id.as_str() {
                    self.bell = !self.focused;
                    self.show_request(event);
                }
            }
            // Another window answered, or the turn stopped.
            Some("cancel") => {
                self.unanswered.retain(|event| event["eventId"] != event_id);
                self.waiting.retain(|request| request.event_id != event_id);
                if self.request.as_ref().is_some_and(|request| request.event_id == event_id) {
                    self.next_request();
                }
            }
            Some("emit") if name.starts_with("credentials/") || name == "deepseek-account/session-expired" => {
                self.ask("account/getState", json!({}), |state| Msg::Account(Box::new(state)));
            }
            _ => {}
        }
    }

    /// Asks a request of the open session, after the ones already asked.
    fn show_request(&mut self, event: &Value) {
        let field = |key: &str| event[key].as_str().unwrap_or_default();
        let Some(request) = Request::parse(field("event"), field("eventId"), &event["request"]) else { return };
        self.scroll = 0;
        if self.request.is_some() {
            return self.waiting.push(request);
        }
        self.request = Some(request);
        self.asked = Some(Instant::now());
        self.writing = !self.composer.is_empty();
    }

    fn next_request(&mut self) {
        self.request = if self.waiting.is_empty() { None } else { Some(self.waiting.remove(0)) };
        self.asked = Some(Instant::now());
        self.writing = !self.composer.is_empty();
    }

    // ---- input

    fn input(&mut self, input: Input) {
        match input {
            Input::Key(key) => self.key(key),
            Input::Paste(text) => self.paste(&text),
            Input::Mouse(mouse) => self.mouse(mouse),
            Input::Focus(focused) => self.focused = focused,
            Input::Resize => self.selection = None,
        }
    }

    fn paste(&mut self, text: &str) {
        if let Some(request) = &mut self.request {
            if !self.writing && !request.is_approval() {
                return request.paste(text);
            }
            self.writing = true;
        }
        if matches!(self.overlay, Some(Overlay::Key)) {
            return self.key_paste(text);
        }
        if let Some(Overlay::Picker(picker)) = &mut self.overlay {
            if picker.searchable() {
                picker.query.push_str(text.lines().next().unwrap_or_default());
            }
            return;
        }
        if self.overlay.is_some() {
            return;
        }
        match clipboard::picture_file(text) {
            Some(Ok(picture)) => self.composer.attach(picture),
            Some(Err(error)) => self.note(error.to_string()),
            None => self.composer.paste(text),
        }
        self.refresh_menu();
    }

    fn key(&mut self, key: KeyEvent) {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Char('c') if control => return self.interrupt(),
            KeyCode::Char('o') if control => {
                self.expanded ^= true;
                return;
            }
            KeyCode::PageUp | KeyCode::PageDown if matches!(self.overlay, Some(Overlay::Changes(_))) => {}
            KeyCode::PageUp => return self.scroll_by(self.screen.conversation.height as isize - 2),
            KeyCode::PageDown => return self.scroll_by(2 - self.screen.conversation.height as isize),
            KeyCode::Home if control => return self.scroll_by(isize::MAX / 2),
            KeyCode::End if control => {
                self.scroll = 0;
                return;
            }
            _ => {}
        }
        self.confirm_quit = None;
        if self.request.is_some() && self.write_beside_request(key) {
            return;
        }
        if let Some(request) = &mut self.request {
            // A key meant for the prompt must not answer a request that has just appeared.
            if self.asked.is_some_and(|asked| asked.elapsed() < REQUEST_GUARD) {
                return;
            }
            let decision = request.key(key);
            return self.decide(decision);
        }
        if self.overlay.is_some() {
            return self.overlay_key(key);
        }
        if self.menu_key(key) {
            return;
        }
        match key.code {
            KeyCode::Esc => self.stop(),
            KeyCode::Enter if key.modifiers.is_empty() => self.submit(),
            _ => self.compose(key),
        }
        self.refresh_menu();
    }

    /// Text typed while a permission is asked is a message to Peto and never an answer. The same goes for a message that
    /// was already being written when a question appeared. Any other key returns to the request.
    fn write_beside_request(&mut self, key: KeyEvent) -> bool {
        let approval = self.request.as_ref().is_some_and(Request::is_approval);
        let text = match key.code {
            KeyCode::Enter => !key.modifiers.is_empty() || self.writing,
            KeyCode::Char(_) | KeyCode::Backspace | KeyCode::Delete | KeyCode::Home | KeyCode::End => true,
            _ => false,
        };
        if !text || !(approval || self.writing) {
            self.writing = false;
            return false;
        }
        if key.code == KeyCode::Enter && key.modifiers.is_empty() {
            self.submit();
        } else {
            self.compose(key);
        }
        self.writing = !self.composer.is_empty();
        true
    }

    /// Edits the prompt.
    fn compose(&mut self, key: KeyEvent) {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            // Shift, Alt or Ctrl with Enter writes a line break; terminals differ in which of them they report.
            KeyCode::Enter => self.composer.area.insert_str("\n"),
            KeyCode::Char('j') if control => self.composer.area.insert_str("\n"),
            KeyCode::Char('v') if control || alt => match clipboard::picture() {
                Some(picture) => self.composer.attach(picture),
                None => match clipboard::text() {
                    Some(text) => self.composer.paste(&text.replace("\r\n", "\n")),
                    None => self.note(tr("Clipboard không có chữ hay ảnh.", "The clipboard has no text or image.")),
                },
            },
            KeyCode::Up if self.take_back_queued() || self.composer.step(true) => {}
            KeyCode::Down if self.composer.step(false) => {}
            _ => self.composer.key(key),
        }
    }

    /// Ctrl+C: clears the prompt, then stops the turn, then leaves on a second press.
    fn interrupt(&mut self) {
        if self.selection.is_some() {
            return self.copy_selection();
        }
        if self.overlay.take().is_some() {
            return;
        }
        if !self.composer.is_empty() && (self.request.is_none() || self.writing) {
            self.writing = false;
            self.composer.clear();
            self.menu = None;
            return;
        }
        if self.confirm_quit.is_some_and(|pressed| pressed.elapsed() < CONFIRM) {
            self.quit = true;
            return;
        }
        if self.session.running {
            self.cancel();
        }
        self.confirm_quit = Some(Instant::now());
        self.note(tr("Bấm Ctrl+C lần nữa để thoát.", "Press Ctrl+C again to leave."));
    }

    /// Esc twice stops the running turn, or, when Peto is idle and the prompt empty, goes back before a message.
    fn stop(&mut self) {
        if self.selection.take().is_some() {
            return;
        }
        if !self.session.running {
            if !self.composer.is_empty() || self.session.turns.is_empty() {
                return;
            }
            if self.confirm_stop.take().is_some_and(|pressed| pressed.elapsed() < CONFIRM) {
                self.notice = None;
                return self.open_rewind_picker();
            }
            self.confirm_stop = Some(Instant::now());
            return self
                .note(tr("Bấm Esc lần nữa để quay lại một tin đã gửi.", "Press Esc again to go back to a message."));
        }
        if self.confirm_stop.take().is_some_and(|pressed| pressed.elapsed() < CONFIRM) {
            self.cancel();
        } else {
            self.confirm_stop = Some(Instant::now());
            self.note(tr("Bấm Esc lần nữa để dừng.", "Press Esc again to stop."));
        }
    }

    fn cancel(&mut self) {
        self.notice = None;
        self.tell("session/cancel", json!({ "request": { "sessionId": self.session.id } }));
    }

    fn scroll_by(&mut self, rows: isize) {
        let furthest = self.screen.rows.saturating_sub(self.screen.conversation.height as usize);
        self.scroll = self.scroll.saturating_add_signed(rows).min(furthest);
    }

    fn mouse(&mut self, mouse: MouseEvent) {
        let at = Position::new(mouse.column, mouse.row);
        match mouse.kind {
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let up = mouse.kind == MouseEventKind::ScrollUp;
                if let Some(Overlay::Picker(picker)) = &mut self.overlay {
                    picker.key(KeyEvent::from(if up { KeyCode::Up } else { KeyCode::Down }));
                } else if let Some(Overlay::Changes(changes)) = &mut self.overlay {
                    (0..3).for_each(|_| changes.key(if up { KeyCode::Up } else { KeyCode::Down }));
                } else {
                    self.scroll_by(if up { 3 } else { -3 });
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                self.selection = None;
                let target =
                    self.screen.hits.iter().rev().find(|(area, _)| area.contains(at)).map(|(_, target)| *target);
                if let Some(target) = target {
                    self.click(target);
                } else if self.screen.conversation.contains(at) {
                    let point = self.document_point(at);
                    self.selection = Some(Selection { from: point, to: point });
                }
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                let area = self.screen.conversation;
                if self.selection.is_some() && area.height > 0 {
                    // Dragging past an edge scrolls toward it.
                    if at.y < area.y {
                        self.scroll_by(1);
                    } else if at.y >= area.bottom() {
                        self.scroll_by(-1);
                    }
                    let inside = Position::new(at.x, at.y.clamp(area.y, area.bottom() - 1));
                    let point = self.document_point(inside);
                    if let Some(selection) = &mut self.selection {
                        selection.to = point;
                    }
                }
            }
            MouseEventKind::Up(MouseButton::Left) => {
                if self.selection.is_some_and(|selection| selection.from == selection.to) {
                    self.selection = None;
                } else if self.selection.is_some() {
                    self.copy_selection();
                }
            }
            _ => {}
        }
    }

    fn document_point(&self, at: Position) -> (usize, u16) {
        let row = self.screen.top + at.y.saturating_sub(self.screen.conversation.y) as usize;
        (row.min(self.screen.rows.saturating_sub(1)), at.x)
    }

    fn copy_selection(&mut self) {
        let Some(selection) = self.selection else { return };
        let text = selection.text(&self.screen.text);
        match clipboard::copy(&text) {
            Ok(()) => self.note(tr("Đã chép.", "Copied.")),
            Err(error) => self.note(error.to_string()),
        }
    }

    fn click(&mut self, target: Target) {
        match target {
            Target::Request(index) => {
                if let Some(request) = &mut self.request {
                    let decision = request.press(index);
                    self.decide(decision);
                }
            }
            Target::Picker(index) => {
                if let Some(Overlay::Picker(picker)) = &self.overlay
                    && let Pick::Chosen(choice) = picker.choose(index)
                {
                    self.chosen(picker.kind, choice);
                }
            }
            Target::Menu(index) => {
                if let Some(menu) = &mut self.menu {
                    menu.selected = Some(index);
                }
                self.accept_menu(true);
            }
            Target::CloseOverlay => self.close_overlay(),
            Target::ToEnd => self.scroll = 0,
        }
    }

    // ---- approvals and questions

    fn decide(&mut self, decision: Decision) {
        let value = match decision {
            Decision::Waiting => return,
            Decision::Answer(value) => Some(value),
            Decision::Dismiss => None,
            Decision::FullAccess => {
                self.run_engine_command("/permission danger-full-access".into());
                Some(json!("allowed-once"))
            }
        };
        let (Some(remote), Some(request)) = (self.remote.clone(), self.request.take()) else { return };
        self.unanswered.retain(|event| event["eventId"] != request.event_id.as_str());
        self.next_request();
        let messages = self.messages.clone();
        tokio::spawn(async move {
            let result = match value {
                Some(value) => remote.answer(&request.event_id, value).await,
                None => remote.dismiss(&request.event_id).await,
            };
            if let Err(error) = result {
                let _ = messages.send(Msg::Error(explain(&error)));
            }
        });
    }

    // ---- sending

    fn submit(&mut self) {
        let text = self.composer.area.text().trim().to_string();
        if text.is_empty() {
            return;
        }
        self.notice = None;
        if text.starts_with('/') && !text.contains('\n') {
            let word = text.split_whitespace().next().unwrap_or_default().to_string();
            let rest = text[word.len()..].trim().to_string();
            let known = commands::local(&word).is_some() || self.commands.iter().any(|command| command.name == word);
            if known && self.request.is_some() {
                return self
                    .note(tr("Trả lời Peto trước, rồi hãy dùng lệnh.", "Answer Peto first, then use the command."));
            }
            // A mistyped command would cost a turn. Paths such as /etc/hosts are not commands.
            let skill = self.skills.iter().any(|skill| skill.name == word);
            let named =
                word.len() > 1 && word[1..].chars().all(|letter| letter.is_alphanumeric() || "-_:".contains(letter));
            if !known && !skill && named && self.unknown.as_ref() != Some(&text) {
                self.note(format!(
                    "{} {word}. {}",
                    tr("Không có lệnh", "There is no command"),
                    tr("Bấm Enter lần nữa để gửi như một tin.", "Press Enter again to send it as a message.")
                ));
                self.unknown = Some(text);
                return;
            }
            if known && let Some(reason) = commands::blocked(&word, self.session.running) {
                return self.note(format!("{word}: {reason}."));
            }
            if known {
                self.uses.add(&word);
            }
            if let Some(local) = commands::local(&word) {
                self.composer.remember(&text);
                self.composer.clear();
                self.menu = None;
                return self.run_local(local, &rest);
            }
            if self.commands.iter().any(|command| command.name == word) {
                self.composer.remember(&text);
                self.composer.clear();
                self.menu = None;
                return self.run_engine_command(text);
            }
        }
        // The user's own API keys work without a Peto account. The prompt stays written while they sign in.
        if self.account.is_some() && !self.signed_in() && matches!(self.session.provider.as_str(), "" | "peto") {
            self.overlay = Some(Overlay::SignIn);
            return;
        }
        self.unknown = None;
        let draft = self.composer.take();
        self.menu = None;
        self.scroll = 0;
        self.send(draft);
    }

    /// Sends a prompt, or keeps it until the session is open.
    fn send(&mut self, draft: Draft) {
        if draft.text.is_empty() && draft.images.is_empty() {
            return;
        }
        let ready = !self.session.id.is_empty() && self.connecting.is_none();
        let Some(remote) = self.remote.clone().filter(|_| ready) else {
            self.note(tr("Đã nhận, sẽ gửi khi engine mở xong.", "Received; it will be sent once the engine is ready."));
            self.outbox.push(draft);
            if self.remote.is_none() && self.connecting.is_none() {
                self.connect();
            }
            return;
        };
        self.blank.release();
        let mut content: Vec<_> = draft.images.into_iter().map(image_block).collect();
        if !draft.text.is_empty() {
            content.push(api::SessionPromptRequestContentItem::Text { text: draft.text });
        }
        let request = api::SessionPromptRequest {
            client_time_zone: None,
            content,
            // While a turn runs, the message joins it at the next step instead of waiting for the end.
            mode: if self.session.running {
                api::SessionPromptRequestMode::Steer
            } else {
                api::SessionPromptRequestMode::Queue
            },
            request_id: uuid::Uuid::new_v4().to_string(),
            session_id: self.session.id.clone(),
        };
        if !self.session.running {
            self.turn_started = Some(Instant::now());
        }
        self.spawn(async move {
            let sent = remote.call::<Value>("session/prompt", json!({ "request": request })).await;
            Ok(Msg::Sent(sent.map(drop).map_err(|error| explain(&error))))
        });
    }

    /// Up in an empty prompt returns the last message that Peto has not read yet.
    fn take_back_queued(&mut self) -> bool {
        if !self.composer.is_empty() {
            return false;
        }
        let Some(queued) = self.session.queue.pop() else { return false };
        let request = json!({ "sessionId": self.session.id, "itemId": queued.id, "action": { "kind": "remove" } });
        self.tell("session/updateQueue", json!({ "request": request }));
        self.composer.set(&queued.text);
        true
    }

    /// Runs a command the engine owns, such as `/compact` or `/plan`.
    fn run_engine_command(&mut self, line: String) {
        let Some(remote) = self.remote.clone().filter(|_| !self.session.id.is_empty()) else {
            return self.note(tr("Engine chưa mở xong.", "The engine is not ready yet."));
        };
        // The prompt shows the permission itself.
        let quiet = line.starts_with("/permission ");
        let compacts = line == "/compact" || line.starts_with("/compact ");
        if compacts {
            self.compacting = Some(Instant::now());
        }
        let args = json!({ "agentId": self.session.id, "line": line, "submittedAttachments": [] });
        self.spawn(async move {
            let reply: Value = match remote.call("commands/execute", args).await {
                Ok(reply) => reply,
                Err(error) => return Ok(Msg::CommandDone(Err(explain(&error)))),
            };
            let result = &reply["result"];
            let text = result["text"].as_str().or(result["message"].as_str()).unwrap_or_default().to_string();
            let failed = result["kind"] == "error" || result["isError"] == true;
            Ok(Msg::CommandDone(match (failed, quiet) {
                (true, _) => Err(text),
                (false, true) => Ok(String::new()),
                (false, false) => Ok(text),
            }))
        });
    }

    fn run_local(&mut self, command: commands::Local, rest: &str) {
        use commands::Local;
        match command {
            Local::New => {
                self.cwd = if self.session.cwd.is_empty() { self.cwd.clone() } else { self.session.cwd.clone() };
                self.create_session();
            }
            Local::Resume => {
                self.session_query = rest.into();
                self.load_sessions();
            }
            Local::Model if !rest.is_empty() && !self.models.is_empty() => self.model_by_name(rest),
            Local::Model => self.open_model_picker(),
            Local::Effort => {
                self.open_effort_picker();
                self.choose_by_name(rest);
            }
            Local::Permission => {
                self.open_permission_picker();
                self.choose_by_name(rest);
            }
            Local::Copy => self.copy_answer(rest),
            Local::Diff => {
                let cwd = self.session.cwd.clone();
                self.spawn(async move { Ok(Msg::Changes(git::changes(&cwd).await)) });
            }
            Local::App => self.continue_in_app(),
            Local::Usage => {
                self.refresh_usage();
                self.overlay = Some(Overlay::Usage);
            }
            Local::Rename if rest.is_empty() => self.note(tr("Gõ: /rename tên mới", "Type: /rename new name")),
            Local::Rename => {
                let request = json!({ "sessionId": self.session.id, "title": rest });
                self.tell("session/rename", json!({ "request": request }));
            }
            Local::Rewind => self.open_rewind_picker(),
            Local::Undo => self.load_undo(None),
            Local::Fork => self.fork(),
            Local::Side => self.ask_aside(rest),
            Local::Export => self.export(),
            Local::Context => self.show_context(),
            Local::Doctor => self.doctor(),
            Local::Jobs => self.jobs(),
            Local::Mcp => self.mcp(rest),
            Local::Skills => self.load_skills(true),
            Local::Connect => self.connect_keys(),
            Local::Init => self.init(),
            Local::Remember => self.remember(rest),
            Local::Editor => self.open_editor(),
            Local::Review => self.review(rest),
            Local::Details => self.expanded ^= true,
            Local::Login => self.overlay = Some(Overlay::SignIn),
            Local::Logout => {
                let messages = |_: Value| Msg::CommandDone(Ok(tr("Đã đăng xuất.", "Signed out.").into()));
                self.ask("account/signOut", json!({ "client": client() }), messages);
            }
            Local::Update => self.update(),
            Local::Help => self.overlay = Some(Overlay::Help),
            Local::Exit => self.quit = true,
        }
    }

    // ---- panels

    fn overlay_key(&mut self, key: KeyEvent) {
        if matches!(self.overlay, Some(Overlay::Key)) {
            return self.key_input(key);
        }
        match &mut self.overlay {
            Some(Overlay::Picker(picker)) => {
                let kind = picker.kind;
                match picker.key(key) {
                    Pick::Waiting => {}
                    Pick::Closed => self.overlay = None,
                    Pick::Chosen(choice) => self.chosen(kind, choice),
                }
            }
            Some(Overlay::SignIn) => match key.code {
                KeyCode::Enter => self.sign_in(),
                KeyCode::Char('c') => {
                    if let Some(url) = self.sign_in_url() {
                        let _ = clipboard::copy(&url);
                        self.note(tr("Đã chép địa chỉ.", "Copied the address."));
                    }
                }
                KeyCode::Esc => self.close_overlay(),
                _ => {}
            },
            Some(Overlay::Changes(changes)) if !matches!(key.code, KeyCode::Esc | KeyCode::Char('q')) => {
                changes.key(key.code);
            }
            Some(_) if matches!(key.code, KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q')) => self.overlay = None,
            _ => {}
        }
    }

    fn close_overlay(&mut self) {
        if matches!(self.overlay, Some(Overlay::SignIn))
            && let Some(attempt) = self.account.as_ref().and_then(|state| state.attempt.as_ref())
            && attempting(attempt.phase)
        {
            self.tell("account/cancelSignIn", json!({ "attemptId": attempt.id }));
        }
        self.overlay = None;
    }

    fn sign_in(&mut self) {
        if let Some(url) = self.sign_in_url() {
            return open_browser(&url);
        }
        let Some(remote) = self.remote.clone() else { return };
        self.spawn(async move {
            let args = json!({ "client": client(), "callbackOrigin": "http://127.0.0.1", "loginSource": "desktop" });
            remote.call::<Value>("account/startSignIn", args).await?;
            // The approval page's address arrives with a later state.
            for _ in 0..50 {
                let state: api::AccountGetStateResult = remote.call("account/getState", json!({})).await?;
                let url = state.attempt.as_ref().and_then(|attempt| attempt.authorize_url.as_deref());
                if let Some(url) = url {
                    open_browser(url);
                    return Ok(Msg::Account(Box::new(state)));
                }
                if !state.attempt.as_ref().is_some_and(|attempt| attempting(attempt.phase)) {
                    return Ok(Msg::Account(Box::new(state)));
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            anyhow::bail!("{}", tr("Peto không trả lời.", "Peto did not answer."))
        });
    }

    pub fn sign_in_url(&self) -> Option<String> {
        let attempt = self.account.as_ref()?.attempt.as_ref()?;
        attempt.authorize_url.clone().filter(|_| attempting(attempt.phase))
    }

    fn open_model_picker(&mut self) {
        let choices: Vec<Choice> = self
            .models
            .iter()
            .map(|(provider, group, model)| Choice {
                id: format!("{provider}\n{}", model.id),
                label: model.name.clone(),
                detail: efforts(model).iter().map(|(id, name)| effort_name(id, name)).collect::<Vec<_>>().join(" · "),
                group: group.clone(),
                current: *provider == self.session.provider && model.id == self.session.model,
            })
            .collect();
        if choices.is_empty() {
            return self
                .note(tr("Chưa có model nào. Bạn đăng nhập bằng /login.", "No models yet. Sign in with /login."));
        }
        let title = tr("Chọn model", "Choose a model");
        self.overlay = Some(Overlay::Picker(Picker::new(Kind::Models, title, choices)));
    }

    fn open_effort_picker(&mut self) {
        let Some(model) = self.current_model() else { return };
        let choices: Vec<Choice> = efforts(model)
            .into_iter()
            .map(|(id, name)| Choice {
                label: effort_name(&id, &name),
                detail: String::new(),
                group: String::new(),
                current: self.session.effort.as_deref() == Some(id.as_str()),
                id,
            })
            .collect();
        if choices.is_empty() {
            return self.note(tr("Model này không có mức suy nghĩ.", "This model has no effort levels."));
        }
        let title = format!("{} · {}", tr("Mức suy nghĩ", "Effort"), model.name);
        let mut picker = Picker::new(Kind::Effort, &title, choices);
        if self.session.effort.is_none() {
            picker.selected = picker.choices.iter().position(|choice| choice.id == "medium").unwrap_or(0);
        }
        self.overlay = Some(Overlay::Picker(picker));
    }

    fn open_permission_picker(&mut self) {
        let choice = |(id, label, detail): (&str, &str, &str)| Choice {
            id: id.into(),
            label: label.into(),
            detail: detail.into(),
            group: String::new(),
            current: self.session.permission == id,
        };
        let title = tr("Quyền trong phiên này", "Permissions in this session");
        let picker = Picker::new(Kind::Permissions, title, permissions().into_iter().map(choice).collect());
        self.overlay = Some(Overlay::Picker(picker));
    }

    fn open_session_picker(&mut self) {
        let here = normal(&self.cwd);
        let today = chrono::Local::now().date_naive();
        let mut rows: Vec<&SessionRow> = self.sessions.iter().collect();
        rows.sort_by_key(|row| (normal(&row.cwd) != here, std::cmp::Reverse(row.updated)));
        let choices: Vec<Choice> = rows
            .into_iter()
            .map(|row| {
                let mine = normal(&row.cwd) == here;
                let format = if row.updated.date_naive() == today { "%H:%M" } else { "%d/%m %H:%M" };
                let when = row.updated.format(format).to_string();
                let folder = row.cwd.rsplit(['/', '\\']).next().unwrap_or_default();
                let state = match row.running {
                    _ if self.unanswered.iter().any(|event| event["agentId"] == *row.id) => {
                        tr("chờ bạn trả lời · ", "waiting for you · ")
                    }
                    true => tr("đang chạy · ", "running · "),
                    false => "",
                };
                Choice {
                    id: row.id.clone(),
                    label: if row.title.is_empty() {
                        tr("Chưa có tên", "Untitled").into()
                    } else {
                        row.title.clone()
                    },
                    detail: if mine { format!("{state}{when}") } else { format!("{state}{folder} · {when}") },
                    group: if mine {
                        tr("Thư mục này", "This folder")
                    } else {
                        tr("Thư mục khác", "Other folders")
                    }
                    .into(),
                    current: row.id == self.session.id,
                }
            })
            .collect();
        if choices.is_empty() {
            return self.note(tr("Chưa có phiên nào.", "No sessions yet."));
        }
        let title = tr("Mở lại phiên", "Open a session");
        let mut picker = Picker::new(Kind::Sessions, title, choices);
        picker.query = std::mem::take(&mut self.session_query);
        if !picker.query.is_empty() {
            picker.selected = 0;
        }
        self.overlay = Some(Overlay::Picker(picker));
    }

    fn chosen(&mut self, kind: Kind, choice: Choice) {
        self.overlay = None;
        match kind {
            Kind::Models => {
                let Some((provider, model)) = choice.id.split_once('\n') else { return };
                let offered = self.models.iter().find(|(id, _, item)| id == provider && item.id == model);
                let efforts: Vec<String> = offered
                    .map(|(_, _, model)| efforts(model).into_iter().map(|(id, _)| id).collect())
                    .unwrap_or_default();
                // Keep the current effort when the new model has it.
                let effort = self.session.effort.clone().filter(|effort| efforts.contains(effort));
                self.select_model(provider.into(), model.into(), effort);
                if efforts.len() > 1 {
                    self.open_effort_picker();
                }
            }
            Kind::Effort => {
                let (provider, model) = (self.session.provider.clone(), self.session.model.clone());
                self.select_model(provider, model, Some(choice.id));
            }
            Kind::Permissions => self.run_engine_command(format!("/permission {}", choice.id)),
            Kind::Rewind => {
                if let Ok(index) = choice.id.parse() {
                    self.load_undo(Some(index));
                }
            }
            Kind::Undo => self.undo_chosen(&choice.id),
            Kind::UndoChoice => self.undo_decided(&choice.id),
            Kind::Jobs => self.job_chosen(&choice),
            Kind::Servers => self.server_chosen(&choice.id),
            Kind::ServerAction => self.server_action(&choice.id),
            Kind::Skills => self.composer.set(&format!("{} ", choice.id)),
            Kind::Providers => self.provider_chosen(&choice.id),
            Kind::Review | Kind::ReviewBase | Kind::ReviewCommit => self.review_chosen(kind, &choice),
            Kind::Restart if choice.id == "now" => self.restart(),
            Kind::Restart => {
                self.note(tr("Bản mới chạy từ lần mở peto sau.", "The new version runs from the next start."))
            }
            Kind::Sessions => {
                if let Some(row) = self.sessions.iter().find(|row| row.id == choice.id) {
                    let (id, cwd) = (row.id.clone(), row.cwd.clone());
                    // The unused session stays on record for the next window in this folder.
                    self.blank = blank::Blank::default();
                    self.open_session(id, cwd);
                }
            }
        }
    }

    /// `/model haiku cao`: switches at once when the words name one model, otherwise shows what they could mean.
    fn model_by_name(&mut self, text: &str) {
        let models: Vec<(String, String)> =
            self.models.iter().map(|(_, _, model)| (model.id.clone(), model.name.clone())).collect();
        let mut all_efforts: Vec<(String, String)> = vec![];
        for (id, name) in self.models.iter().flat_map(|(_, _, model)| efforts(model)) {
            if !all_efforts.iter().any(|(known, _)| *known == id) {
                let label = effort_name(&id, &name);
                all_efforts.push((id, label));
            }
        }
        let (mut words, mut effort) = (text, None);
        let mut found = named(text, &models);
        if !matches!(found, Named::One(_)) {
            (words, effort) = commands::split_effort(text, &all_efforts);
            found = named(words, &models);
        }
        let Named::One(index) = found else {
            self.open_model_picker();
            if let (Named::Several, Some(Overlay::Picker(picker))) = (found, &mut self.overlay) {
                picker.query = words.into();
                picker.selected = 0;
            } else {
                self.note(format!("{} “{words}”.", tr("Không có model nào tên", "No model is called")));
            }
            return;
        };
        let (provider, _, model) = &self.models[index];
        let offered: Vec<String> = efforts(model).into_iter().map(|(id, _)| id).collect();
        let wanted = effort.map(|index| all_efforts[index].0.clone());
        if wanted.as_ref().is_some_and(|wanted| !offered.contains(wanted)) {
            let names: Vec<String> = offered.iter().map(|id| effort_name(id, id)).collect();
            return self.note(format!("{}: {}.", model.name, names.join(" · ")));
        }
        // Keep the current effort when the new model has it.
        let effort = wanted.or_else(|| self.session.effort.clone().filter(|effort| offered.contains(effort)));
        self.select_model(provider.clone(), model.id.clone(), effort);
    }

    /// Takes the choice that the typed words name from the list that has just opened.
    fn choose_by_name(&mut self, text: &str) {
        let Some(Overlay::Picker(picker)) = self.overlay.as_mut().filter(|_| !text.is_empty()) else { return };
        let choices: Vec<(String, String)> =
            picker.choices.iter().map(|choice| (choice.id.clone(), choice.label.clone())).collect();
        if let Named::One(index) = named(text, &choices) {
            let (kind, choice) = (picker.kind, picker.choices[index].clone());
            self.chosen(kind, choice);
        }
    }

    fn update(&mut self) {
        if install::ENGINE_ID.is_none() {
            return self
                .note(tr("Bản đang phát triển không tự cập nhật.", "A development build does not update itself."));
        }
        if self.installed.is_some() {
            return self.offer_restart();
        }
        if self.installing.is_some() {
            return;
        }
        self.installing = Some(tr("Hỏi bản mới", "Asking for the newest version").into());
        let messages = self.messages.clone();
        tokio::spawn(async move {
            let report = messages.clone();
            let work = async {
                install::install(&Source::server()?, move |progress| drop(report.send(Msg::Installing(progress)))).await
            };
            let _ = messages.send(Msg::Installed(work.await.map_err(|error| format!("{error:#}"))));
        });
    }

    // ---- going back, copies, side questions, export

    /// Lists the turns of this session, newest first, to go back before one.
    fn open_rewind_picker(&mut self) {
        if self.session.running {
            return self.note(tr(
                "Đợi Peto làm xong, hoặc Esc Esc để dừng.",
                "Wait for Peto to finish, or stop it with Esc Esc.",
            ));
        }
        let count = self.session.turns.len();
        if count == 0 {
            return self.note(tr("Chưa có tin nào để quay lại.", "There is no message to go back to."));
        }
        let choices = self
            .session
            .turns
            .iter()
            .enumerate()
            .rev()
            .map(|(index, turn)| {
                let first = turn.first_line();
                let mut detail = format!("{} {}", tr("tin", "message"), index + 1);
                if turn.images > 0 {
                    detail.push_str(&format!(" · {} {}", turn.images, tr("ảnh", "image(s)")));
                }
                Choice {
                    id: index.to_string(),
                    label: if first.is_empty() {
                        tr("(chỉ có ảnh)", "(images only)").into()
                    } else {
                        first.into()
                    },
                    detail,
                    group: String::new(),
                    current: false,
                }
            })
            .collect();
        let title = tr("Quay lại trước tin nào?", "Go back before which message?");
        self.overlay = Some(Overlay::Picker(Picker::new(Kind::Rewind, title, choices)));
    }

    /// Opens a copy of the session that ends before the chosen turn, with its message back in the prompt.
    /// `lead` is said first, such as what happened to the files.
    fn go_back(&mut self, index: usize, lead: &str) {
        let Some(turn) = self.session.turns.get(index).filter(|_| !self.session.running).cloned() else { return };
        let lead = if lead.is_empty() { String::new() } else { format!("{lead} ") };
        let images = if turn.images > 0 {
            tr(" Ảnh của tin đó không được giữ lại, đính lại nếu cần.", " Its images are not kept; attach them again.")
        } else {
            ""
        };
        let kept = tr("Phiên cũ vẫn còn trong /resume.", "The old session stays in /resume.");
        match turn.before {
            Boundary::Start => {
                self.cwd = if self.session.cwd.is_empty() { self.cwd.clone() } else { self.session.cwd.clone() };
                self.create_session();
                self.composer.set(&turn.text);
                self.note(format!(
                    "{lead}{} {kept}{images}",
                    tr("Đã quay về đầu, trong một phiên mới.", "Back at the start, in a new session.")
                ));
            }
            Boundary::At(seq) => {
                let note = format!(
                    "{lead}{} {kept}{images}",
                    tr("Đã quay về trước tin đó.", "Went back before that message.")
                );
                self.fork_at(Some(seq), note, Some(turn.text));
            }
            Boundary::Unknown => {}
        }
    }

    /// `/fork`: a copy of the whole session, up to its last finished turn.
    fn fork(&mut self) {
        let note = tr(
            "Đã tách thành phiên mới. Phiên cũ vẫn còn trong /resume.",
            "Copied into a new session. The old one stays in /resume.",
        );
        self.fork_at(None, note.into(), None);
    }

    fn fork_at(&mut self, at: Option<f64>, note: String, draft: Option<String>) {
        let Some(remote) = self.remote.clone().filter(|_| !self.session.id.is_empty()) else {
            return self.note(tr("Engine chưa mở xong.", "The engine is not ready yet."));
        };
        let (id, cwd, title) = (self.session.id.clone(), self.session.cwd.clone(), self.session.title.clone());
        self.spawn(async move {
            let mut request = json!({ "sessionId": id });
            if let Some(at) = at {
                request["atSeq"] = json!(at as u64);
            }
            let made: Value = remote.call("session/fork", json!({ "request": request })).await?;
            let id = made["sessionId"].as_str().unwrap_or_default().to_string();
            // Numbered like the app's copies, so the list tells them apart: "Tên (1)", "Tên (2)".
            if !title.is_empty() {
                let list: Value = remote.call("session/list", json!({ "_request": {} })).await.unwrap_or_default();
                let taken: Vec<&str> = list["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|item| item["projections"]["values"]["title"].as_str())
                    .collect();
                let request = json!({ "sessionId": id, "title": numbered_title(&title, &taken) });
                // Only the name is lost if this fails; the copy itself is made.
                let _ = remote.call::<Value>("session/rename", json!({ "request": request })).await;
            }
            Ok(Msg::Forked { id, cwd, note, draft })
        });
    }

    /// `/btw`: asks in a read-only copy of the session, which works while Peto is busy and leaves the conversation as
    /// it is.
    fn ask_aside(&mut self, question: &str) {
        let question = question.trim().to_string();
        if question.is_empty() {
            return self.note(tr("Gõ: /btw câu hỏi", "Type: /btw question"));
        }
        let Some(remote) = self.remote.clone().filter(|_| !self.session.id.is_empty()) else {
            return self.note(tr("Engine chưa mở xong.", "The engine is not ready yet."));
        };
        if self.session.turns.is_empty() && !self.session.older_hidden {
            return self.note(tr(
                "Phiên này chưa có gì để hỏi bên lề; cứ hỏi thẳng nhé.",
                "This session has nothing to ask aside about yet; just ask directly.",
            ));
        }
        self.close_side();
        self.side = Some(Side { question: question.clone(), session: Session::default(), follow: None, generation: 0 });
        self.overlay = Some(Overlay::Side);
        let source = self.session.id.clone();
        self.spawn(async move {
            // The app's side conversations, when the engine has them: they branch even mid-turn and are told to only
            // read. A plain fork from the last finished turn otherwise.
            let request = json!({ "sessionId": source, "titlePrefix": tr("Hỏi bên lề", "Side question") });
            let made: Value = match remote.call("sidechat/fork", json!({ "request": request })).await {
                Ok(made) => made,
                Err(_) => {
                    let request = json!({ "sessionId": source, "origin": "side" });
                    remote.call("session/fork", json!({ "request": request })).await?
                }
            };
            let id = made["sessionId"].as_str().unwrap_or_default().to_string();
            let line = json!({ "agentId": id, "line": "/permission read-only", "submittedAttachments": [] });
            remote.call::<Value>("commands/execute", line).await?;
            let request = api::SessionPromptRequest {
                client_time_zone: None,
                content: vec![api::SessionPromptRequestContentItem::Text { text: question }],
                mode: api::SessionPromptRequestMode::Queue,
                request_id: uuid::Uuid::new_v4().to_string(),
                session_id: id.clone(),
            };
            remote.call::<Value>("session/prompt", json!({ "request": request })).await?;
            Ok(Msg::SideOpened(id))
        });
    }

    fn follow_side(&mut self, id: String) {
        let Some(remote) = self.remote.clone() else { return };
        let Some(side) = self.side.as_mut() else { return };
        if let Some(follow) = side.follow.take() {
            follow.abort();
        }
        side.generation += 1;
        side.session.id = id.clone();
        let generation = side.generation;
        let request = api::SessionFollowRequest {
            activate: Some(true),
            address: api::SessionFollowRequestAddress::Session { session_id: id },
            assistant_stream: Some(true),
            max_messages: Some(50.0),
            turn_window: None,
        };
        let mut stream = remote.open("session/follow", json!({ "request": request }));
        let messages = self.messages.clone();
        side.follow = Some(tokio::spawn(async move {
            while let Some(item) = stream.next().await {
                if messages.send(Msg::SideFollow(generation, item)).is_err() {
                    return;
                }
            }
        }));
    }

    fn side_followed(&mut self, generation: u64, item: Item) {
        let Some(side) = self.side.as_mut().filter(|side| side.generation == generation) else { return };
        let Item::Value(value) = item else { return };
        if side.session.follow(value).ok() == Some(Outcome::Reopen) {
            let id = side.session.id.clone();
            return self.follow_side(id);
        }
        // Only what follows the question is shown.
        if side.session.from == 0
            && let Some(at) =
                side.session.entries.iter().rposition(
                    |entry| matches!(&entry.content, Content::User { text, .. } if text.trim() == side.question),
                )
        {
            side.session.from = at + 1;
        }
    }

    /// Stops following the side question, and stops its answer if it is still being written.
    fn close_side(&mut self) {
        let Some(mut side) = self.side.take() else { return };
        if let Some(follow) = side.follow.take() {
            follow.abort();
        }
        if side.session.running && !side.session.id.is_empty() {
            self.tell("session/cancel", json!({ "request": { "sessionId": side.session.id } }));
        }
        if matches!(self.overlay, Some(Overlay::Side)) {
            self.overlay = None;
        }
    }

    /// `/export`: the engine's Markdown of the whole session, in a new file in the project folder.
    fn export(&mut self) {
        let Some(remote) = self.remote.clone().filter(|_| !self.session.id.is_empty()) else {
            return self.note(tr("Engine chưa mở xong.", "The engine is not ready yet."));
        };
        if self.session.entries.is_empty() {
            return self.note(tr("Hội thoại này chưa có gì để xuất.", "This conversation has nothing to export yet."));
        }
        let (id, cwd, title) = (self.session.id.clone(), self.session.cwd.clone(), self.session.title.clone());
        self.spawn(async move {
            let text = remote.text(&format!("/api/session.markdown?sessionId={id}")).await?;
            let path = save_export(Path::new(&cwd), &text, &title, chrono::Local::now().date_naive())?;
            // The file is in the project folder, whose path is on screen already.
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            Ok(Msg::Note(format!(
                "{} {name} {}",
                tr("Đã xuất ra", "Saved to"),
                tr("trong thư mục dự án.", "in the project folder.")
            )))
        });
    }

    /// Asks whether to open the version just installed now, as the old `peto` did.
    fn offer_restart(&mut self) {
        let Some(version) = self.installed.clone() else { return };
        let installed = format!("{} {version}.", tr("Đã cài bản", "Installed version"));
        if self.session.running {
            let hint = tr(
                "Peto làm xong thì gõ /update để mở lại bằng bản mới.",
                "When Peto is done, type /update to reopen in it.",
            );
            return self.session.notice(&format!("{installed} {hint}"), false);
        }
        if self.overlay.is_some() {
            let hint = tr("Gõ /update để mở lại bằng bản mới.", "Type /update to reopen in it.");
            return self.session.notice(&format!("{installed} {hint}"), false);
        }
        let choice = |id: &str, label: &str, detail: &str| Choice {
            id: id.into(),
            label: label.into(),
            detail: detail.into(),
            group: String::new(),
            current: false,
        };
        let choices = vec![
            choice(
                "now",
                tr("Mở lại ngay", "Reopen now"),
                tr("tiếp tục phiên này ở bản mới", "continue this session in it"),
            ),
            choice(
                "later",
                tr("Để sau", "Later"),
                tr("bản mới chạy từ lần mở peto sau", "it runs from the next start"),
            ),
        ];
        let title = format!("{} {version}", tr("Đã cài bản", "Installed version"));
        self.overlay = Some(Overlay::Picker(Picker::new(Kind::Restart, &title, choices)));
    }

    /// Closes this window so that the new version opens in the same terminal, on the same session.
    fn restart(&mut self) {
        if self.session.running {
            return self.note(tr(
                "Peto đang làm dở. Xong việc thì gõ /update để mở lại.",
                "Peto is still working. Type /update when it is done.",
            ));
        }
        let mut arguments = vec!["-C".to_string(), self.cwd.clone()];
        // An unused session is not resumed: the new window takes it over as this folder's unused one.
        if !self.session.id.is_empty() && !self.blank.holds() {
            arguments.extend(["--resume".to_string(), self.session.id.clone()]);
        }
        self.relaunch = Some(arguments);
        self.quit = true;
    }

    /// Asks in the background whether an update exists.
    pub fn look_for_update(&self) {
        let messages = self.messages.clone();
        tokio::spawn(async move {
            if let Some(version) = install::newer_version().await {
                let _ = messages.send(Msg::Newer(version));
            }
        });
    }

    fn copy_answer(&mut self, text: &str) {
        let Ok(number) = (if text.is_empty() { Ok(1) } else { text.parse::<usize>() }) else {
            return self.note(tr("Gõ: /copy hoặc /copy 2", "Type: /copy or /copy 2"));
        };
        let Some(answer) = self.session.answer(number) else {
            return self.note(tr("Chưa có câu trả lời nào để chép.", "There is no such answer to copy."));
        };
        let lines = answer.lines().count();
        match clipboard::copy(answer) {
            Ok(()) => self.note(format!("{} {lines} {}.", tr("Đã chép", "Copied"), tr("dòng", "lines"))),
            Err(error) => self.note(error.to_string()),
        }
    }

    /// Opens the desktop app and lets go of this session: only one program can write to it.
    fn continue_in_app(&mut self) {
        let Some(mut app) = desktop_app().and_then(|app| open_app(&app).ok()) else {
            return self
                .note(tr("Không tìm thấy app Peto Agent trên máy này.", "The Peto Agent app is not installed."));
        };
        if self.session.entries.is_empty() {
            return self.note(tr("Đã mở app Peto Agent.", "Opened the Peto Agent app."));
        }
        let title = if self.session.title.is_empty() { tr("Phiên này", "This session") } else { &self.session.title };
        let hint = tr(
            "đã nhường cho app, mở nó trong danh sách phiên bên đó.",
            "is free for the app; open it from the session list there.",
        );
        let text = format!("“{}” {hint}", clip(title, 40));
        self.cwd = if self.session.cwd.is_empty() { self.cwd.clone() } else { self.session.cwd.clone() };
        self.create_session();
        self.note(text);
        let messages = self.messages.clone();
        tokio::spawn(async move {
            // A second start of the app hands over to the running one and ends. Builds before December 2026 read their
            // session list once, so they do not know this session.
            for _ in 0..25 {
                tokio::time::sleep(Duration::from_millis(200)).await;
                if matches!(app.try_wait(), Ok(Some(_))) {
                    let text = tr(
                        "App đang mở sẵn. Chưa thấy phiên này thì cập nhật app, hoặc thoát hẳn app rồi mở lại.",
                        "The app was already open. If it does not list this session, update it, or quit it fully and open it again.",
                    );
                    let _ = messages.send(Msg::Note(text.into()));
                    return;
                }
            }
        });
    }

    fn select_model(&mut self, provider: String, model: String, effort: Option<String>) {
        self.session.provider = provider;
        self.session.model = model;
        self.session.effort = effort;
        let mut request = json!({
            "sessionId": self.session.id, "provider": self.session.provider, "model": self.session.model,
        });
        if let Some(effort) = &self.session.effort {
            request["reasoningEffort"] = effort.as_str().into();
        }
        self.tell("session/selectModel", json!({ "request": request }));
    }

    fn current_model(&self) -> Option<&api::ModelsCatalogResultGroupsItemModelsItem> {
        let same = |(provider, _, model): &&(String, String, _)| {
            let model: &api::ModelsCatalogResultGroupsItemModelsItem = model;
            *provider == self.session.provider && model.id == self.session.model
        };
        self.models.iter().find(same).map(|(_, _, model)| model)
    }

    /// Display names of the model and its effort.
    pub fn model_label(&self) -> (String, String) {
        let model = self.current_model();
        let name = model.map_or_else(|| self.session.model.clone(), |model| model.name.clone());
        let effort = self.session.effort.as_ref().map(|id| effort_name(id, id)).unwrap_or_default();
        (name, effort)
    }

    pub fn engine_commands(&self) -> &[commands::Command] {
        &self.commands
    }

    // ---- menus

    fn refresh_menu(&mut self) {
        let Some(trigger) = self.composer.trigger() else {
            self.menu = None;
            return;
        };
        if self.menu.as_ref().is_some_and(|menu| menu.trigger == trigger) {
            return;
        }
        match &trigger {
            Trigger::Command(word) => {
                // Skills are typed like commands; the engine loads one when a prompt starts with its name.
                let offered: Vec<commands::Command> = self.commands.iter().chain(&self.skills).cloned().collect();
                let offers = commands::matching(word, &offered, &self.uses, self.session.running);
                let safe = |offer: &commands::Offer| !commands::needs_full_name(&offer.name);
                let complete = commands::local(&format!("/{word}")).is_some();
                let selected = match offers.first() {
                    Some(first) if complete || safe(first) => Some(0),
                    _ if word.is_empty() => offers.iter().position(safe),
                    _ => None,
                };
                let item = |offer: commands::Offer| MenuItem {
                    label: offer.name,
                    detail: offer.description,
                    blocked: offer.blocked,
                    ..MenuItem::default()
                };
                let items: Vec<MenuItem> = offers.into_iter().map(item).collect();
                self.menu = (!items.is_empty()).then_some(Menu { trigger, items, selected });
            }
            Trigger::Argument(command, text) => {
                let (items, selected) = self.arguments(command, text);
                self.menu = (!items.is_empty()).then_some(Menu { trigger, items, selected: Some(selected) });
            }
            Trigger::File(query, _) => {
                let query = query.clone();
                // The previous list stays until the new one arrives, so the menu does not flicker while typing.
                match &mut self.menu {
                    Some(menu) if matches!(menu.trigger, Trigger::File(..)) => menu.trigger = trigger,
                    menu => *menu = Some(Menu { trigger, items: vec![], selected: Some(0) }),
                }
                if !self.session.id.is_empty() {
                    let args = json!({ "agentId": self.session.id, "query": query.trim_start_matches('"') });
                    self.ask("fileReferences/list", args, move |list: Value| {
                        let file = |item: &Value| {
                            Some((item["path"].as_str()?.to_string(), item["kind"].as_str() == Some("directory")))
                        };
                        Msg::Files(query, list.as_array().into_iter().flatten().filter_map(file).collect())
                    });
                }
            }
        }
    }

    fn files(&mut self, query: &str, files: Vec<(String, bool)>) {
        if let Some(menu) = &mut self.menu
            && matches!(&menu.trigger, Trigger::File(current, _) if current == query)
        {
            let item = |(label, directory)| MenuItem { label, directory, ..MenuItem::default() };
            menu.items = files.into_iter().take(50).map(item).collect();
            menu.selected = Some(0);
        }
    }

    /// Choices after `/model `, `/effort ` and `/permission `, and the one to start on.
    fn arguments(&self, command: &str, text: &str) -> (Vec<MenuItem>, usize) {
        let typed = fold(&text.to_lowercase());
        let has = |label: &str, id: &str| {
            let both = fold(&format!("{label} {id}").to_lowercase());
            typed.split_whitespace().all(|word| both.contains(word))
        };
        // Label, detail, the prompt it stands for, and whether it is the current choice.
        let mut offers: Vec<(String, String, String, bool)> = vec![];
        match commands::local(command) {
            Some(commands::Local::Model) => {
                // After a whole model name come its efforts.
                let full = self.models.iter().find_map(|(_, _, model)| {
                    let rest = typed.strip_prefix(&fold(&model.name.to_lowercase()))?.strip_prefix(' ')?;
                    Some((model, rest.trim()))
                });
                if let Some((model, rest)) = full {
                    for (id, name) in efforts(model) {
                        let label = effort_name(&id, &name);
                        if fold(&label).contains(rest) || id.contains(rest) {
                            let prompt = format!("{command} {} {label}", model.name);
                            offers.push((label, model.name.clone(), prompt, false));
                        }
                    }
                } else {
                    for (provider, group, model) in &self.models {
                        if has(&model.name, &model.id) {
                            let names: Vec<String> =
                                efforts(model).iter().map(|(id, name)| effort_name(id, name)).collect();
                            let chosen = *provider == self.session.provider && model.id == self.session.model;
                            let detail = format!("{group}  {}", names.join(" · "));
                            offers.push((model.name.clone(), detail, format!("{command} {}", model.name), chosen));
                        }
                    }
                }
            }
            Some(commands::Local::Effort) => {
                for (id, name) in self.current_model().map(efforts).unwrap_or_default() {
                    let label = effort_name(&id, &name);
                    if has(&label, &id) {
                        let chosen = self.session.effort.as_deref() == Some(&id);
                        offers.push((label.clone(), String::new(), format!("{command} {label}"), chosen));
                    }
                }
            }
            Some(commands::Local::Permission) => {
                for (id, label, detail) in permissions().into_iter().filter(|(id, label, _)| has(label, id)) {
                    let prompt = format!("{command} {}", label.to_lowercase());
                    offers.push((label.into(), detail.into(), prompt, self.session.permission == id));
                }
            }
            _ => {}
        }
        let current = offers.iter().position(|(.., chosen)| *chosen && typed.trim().is_empty()).unwrap_or(0);
        let item = |(label, detail, prompt, _)| MenuItem { label, detail, prompt: Some(prompt), ..MenuItem::default() };
        (offers.into_iter().map(item).collect(), current)
    }

    /// Handles keys of an open menu; returns whether the key was used.
    fn menu_key(&mut self, key: KeyEvent) -> bool {
        let Some(menu) = &mut self.menu else { return false };
        let count = menu.items.len();
        if count == 0 {
            return false;
        }
        match key.code {
            KeyCode::Up => menu.selected = Some((menu.selected.unwrap_or(0) + count - 1) % count),
            KeyCode::Down => menu.selected = Some(menu.selected.map_or(0, |selected| (selected + 1) % count)),
            KeyCode::Tab => self.accept_menu(false),
            KeyCode::Enter if key.modifiers.is_empty() => self.accept_menu(true),
            KeyCode::Esc => menu.items.clear(),
            _ => return false,
        }
        true
    }

    fn accept_menu(&mut self, run: bool) {
        let Some(menu) = &self.menu else { return };
        let Some(item) = menu.selected.and_then(|selected| menu.items.get(selected)).cloned() else {
            let name = menu.items.first().map(|item| item.label.clone()).unwrap_or_default();
            let hint = tr("Gõ đủ chữ, hoặc bấm ↓ rồi Enter, để chạy", "Type all of it, or press ↓ and Enter, to run");
            return self.note(format!("{hint} {name}."));
        };
        if let Some(reason) = item.blocked.filter(|_| run) {
            return self.note(format!("{}: {reason}.", item.label));
        }
        let Some(menu) = self.menu.take() else { return };
        match menu.trigger {
            Trigger::Command(_) | Trigger::Argument(..) => {
                let prompt = item.prompt.as_deref().unwrap_or(&item.label);
                self.composer.set(prompt);
                let more = commands::offers_arguments(prompt) || item.prompt.is_some();
                if commands::needs_text(prompt) || (!run && more) {
                    self.composer.area.insert_str(" ");
                    self.refresh_menu();
                } else if run {
                    self.submit();
                }
            }
            Trigger::File(_, range) => {
                self.composer.complete_file(range, &item.label, item.directory);
                self.refresh_menu();
            }
        }
    }
}

impl Selection {
    /// Start and end in reading order.
    pub fn ordered(&self) -> ((usize, u16), (usize, u16)) {
        if self.from <= self.to { (self.from, self.to) } else { (self.to, self.from) }
    }

    /// The selected text without the margins and bars drawn around it.
    fn text(&self, rows: &[String]) -> String {
        use unicode_width::UnicodeWidthChar;
        let ((first, left), (last, right)) = self.ordered();
        let mut out = vec![];
        for (index, row) in rows.iter().enumerate().take(last + 1).skip(first) {
            let from = if index == first { left as usize } else { 0 };
            let to = if index == last { right as usize } else { usize::MAX };
            let mut cells = 0;
            let mut text = String::new();
            for letter in row.chars() {
                if cells >= from && cells <= to {
                    text.push(letter);
                }
                cells += letter.width().unwrap_or(0);
            }
            let text = text.trim_end();
            let text = text.strip_prefix("  ┃  ").or(text.strip_prefix("   ")).unwrap_or(text);
            out.push(text.to_string());
        }
        out.join("\n").trim_matches('\n').into()
    }
}

impl From<api::AccountGetBalanceResult> for Usage {
    fn from(balance: api::AccountGetBalanceResult) -> Usage {
        let api::AccountGetBalanceResult::Variant1 { usage: Some(usage), .. } = balance else {
            return Usage::default();
        };
        Usage {
            plan: usage.plan,
            unlimited: usage.unlimited,
            session: Window { percent: usage.session.used_percent, resets: time(usage.session.resets_at) },
            week: Window { percent: usage.week.used_percent, resets: time(usage.week.resets_at) },
        }
    }
}

fn time(text: Option<String>) -> Option<chrono::DateTime<chrono::Local>> {
    Some(chrono::DateTime::parse_from_rfc3339(&text?).ok()?.into())
}

impl SessionRow {
    /// Sessions a person started and wrote in, from `session/list`. Rows this build cannot read are left out.
    fn from_list(list: &Value) -> Vec<SessionRow> {
        let row = |item: &Value| {
            // Subagents and side questions belong to another session, as in the app's list.
            if item["blank"] == true || item["origin"] == "subagent" || item["origin"] == "side" {
                return None;
            }
            let updated = chrono::DateTime::from_timestamp_millis(item["updatedAt"].as_f64()? as i64)?;
            Some(SessionRow {
                id: item["sessionId"].as_str()?.into(),
                title: item["projections"]["values"]["title"].as_str().unwrap_or_default().into(),
                cwd: item["cwd"].as_str().unwrap_or_default().into(),
                updated: updated.into(),
                running: item["running"] == true,
            })
        };
        list["items"].as_array().into_iter().flatten().filter_map(row).collect()
    }
}

async fn attach(engine: &Engine) -> Result<(Connection, Stream)> {
    let attachment = engine::attach(engine).await?;
    let (remote, events) = Remote::connect(&attachment.url).await?;
    Ok((Connection { attachment, remote }, events))
}

/// Delivers a stream's values as messages, then the closing message.
async fn forward(mut stream: Stream, messages: UnboundedSender<Msg>, wrap: fn(Value) -> Msg, end: Option<Msg>) {
    while let Some(item) = stream.next().await {
        if let Item::Value(value) = item
            && messages.send(wrap(value)).is_err()
        {
            return;
        }
    }
    if let Some(end) = end {
        let _ = messages.send(end);
    }
}

/// The engine speaks English; failures people meet often get their own words.
/// The next free number of a copy: "Tên" becomes "Tên (1)", "Tên (1)" becomes "Tên (2)".
fn numbered_title(title: &str, taken: &[&str]) -> String {
    let next = |title: &str| match title.strip_suffix(')').and_then(|rest| rest.rsplit_once('(')) {
        Some((stem, number)) if !number.is_empty() && number.chars().all(|digit| digit.is_ascii_digit()) => {
            format!("{stem}({})", number.parse::<u64>().unwrap_or(0) + 1)
        }
        _ => format!("{title} (1)"),
    };
    let mut candidate = next(title);
    while taken.contains(&candidate.as_str()) {
        candidate = next(&candidate);
    }
    candidate
}

/// Writes `peto-<title>-<date>.md` in the folder and never replaces a file: `-2`, `-3` follow.
fn save_export(folder: &Path, text: &str, title: &str, day: chrono::NaiveDate) -> Result<PathBuf> {
    use std::io::Write;
    let slug: String = fold(&title.to_lowercase())
        .chars()
        .map(|letter| if letter.is_ascii_alphanumeric() { letter } else { '-' })
        .collect();
    let slug: String = slug.split('-').filter(|part| !part.is_empty()).collect::<Vec<_>>().join("-");
    let slug = if slug.is_empty() { "hoi-thoai".to_string() } else { slug.chars().take(40).collect() };
    let base = format!("peto-{}-{}", slug.trim_end_matches('-'), day.format("%Y%m%d"));
    for number in 1..1000 {
        let path = folder.join(if number == 1 { format!("{base}.md") } else { format!("{base}-{number}.md") });
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                file.write_all(text.as_bytes())?;
                return Ok(path);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
    }
    anyhow::bail!("{} {base}*.md", tr("Đã có quá nhiều tệp", "Too many files named"))
}

fn explain(error: &anyhow::Error) -> String {
    match error.downcast_ref::<CallError>().map(|error| error.code.as_str()) {
        Some("session/fork-unavailable") => {
            tr("Phiên này chưa có lượt nào xong để tách.", "This session has no finished turn to copy yet.").into()
        }
        Some("session/writer-held") => tr(
            "Phiên này đang mở để viết ở nơi khác, có thể là app Peto Agent. Đóng bên đó hoặc mở phiên mới bằng /new.",
            "This session is being written elsewhere, perhaps in the Peto Agent app. Close it there or start one with /new.",
        )
        .into(),
        _ => format!("{error:#}"),
    }
}

fn client() -> Value {
    let offset = chrono::Local::now().offset().local_minus_utc();
    json!({ "version": VERSION, "locale": lang::tag(), "timezoneOffsetSeconds": offset })
}

/// Permission presets: id, name, meaning.
fn permissions() -> [(&'static str, &'static str, &'static str); 3] {
    [
        ("read-only", tr("Chỉ đọc", "Read only"), tr("không sửa tệp nào", "changes no files")),
        (
            "workspace-write",
            tr("Trong dự án", "Inside the project"),
            tr("ra ngoài thì hỏi trước", "asks before going outside"),
        ),
        ("danger-full-access", tr("Toàn quyền", "Full access"), tr("không hỏi gì", "never asks")),
    ]
}

/// The installed desktop app. `PETO_APP` names another one.
fn desktop_app() -> Option<PathBuf> {
    let path = match std::env::var_os("PETO_APP") {
        Some(path) => PathBuf::from(path),
        None => PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Programs\Peto Agent\Peto Agent.exe"),
    };
    path.is_file().then_some(path)
}

/// Starts the app, or brings its window forward when it already runs.
fn open_app(app: &Path) -> std::io::Result<std::process::Child> {
    use std::{os::windows::process::CommandExt, process::Stdio};
    const DETACHED_PROCESS: u32 = 0x8;
    let mut command = std::process::Command::new(app);
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(DETACHED_PROCESS);
    command.env_remove("ELECTRON_RUN_AS_NODE").spawn()
}

fn attempting(phase: api::AccountGetStateResultAttemptPhase) -> bool {
    use api::AccountGetStateResultAttemptPhase as Phase;
    matches!(phase, Phase::Initializing | Phase::WaitingBrowser | Phase::Exchanging | Phase::Committing)
}

fn open_browser(url: &str) {
    // `explorer` takes the address as one argument; `start` would interpret `&`.
    if std::env::var_os("PETO_NO_BROWSER").is_some() {
        return;
    }
    if url.starts_with("https://") || url.starts_with("http://127.0.0.1") || url.starts_with("http://localhost") {
        let _ = std::process::Command::new("explorer.exe").arg(url).spawn();
    }
}

fn image_block(picture: clipboard::Picture) -> api::SessionPromptRequestContentItem {
    use api::SessionPromptRequestContentItemMediaType as Media;
    let media_type = if picture.media_type == "image/jpeg" { Media::ImageJpeg } else { Media::ImagePng };
    api::SessionPromptRequestContentItem::Image { data: picture.data, media_type, name: None }
}

fn efforts(model: &api::ModelsCatalogResultGroupsItemModelsItem) -> Vec<(String, String)> {
    let reasoning = model.reasoning.as_ref();
    reasoning.map(|item| item.efforts.iter().map(|e| (e.id.clone(), e.name.clone())).collect()).unwrap_or_default()
}

fn effort_name(id: &str, name: &str) -> String {
    match id {
        "off" => tr("tắt", "off").into(),
        "minimal" => tr("tối thiểu", "minimal").into(),
        "low" => tr("thấp", "low").into(),
        "medium" => tr("vừa", "medium").into(),
        "high" => tr("cao", "high").into(),
        "xhigh" => tr("rất cao", "very high").into(),
        "max" => tr("tối đa", "max").into(),
        _ => name.into(),
    }
}

/// Folders compare without case, separators or a trailing slash, as Windows does.
fn normal(path: &str) -> String {
    path.replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

/// `cwd` with the home folder shortened.
pub fn short_path(cwd: &str) -> String {
    let home = std::env::var("USERPROFILE").unwrap_or_default();
    let path = cwd.replace('/', "\\");
    match normal(&path).strip_prefix(&normal(&home)).filter(|_| !home.is_empty()) {
        Some(rest) if rest.is_empty() || rest.starts_with('\\') => format!("~{}", &path[path.len() - rest.len()..]),
        _ => path,
    }
}

/// The folder to work in, as an absolute path without a verbatim prefix.
pub fn working_directory(folder: Option<&str>) -> Result<String> {
    let folder = match folder {
        Some(folder) => Path::new(folder).canonicalize().with_context(|| folder.to_string())?,
        None => std::env::current_dir()?,
    };
    let text = folder.to_string_lossy();
    Ok(text.strip_prefix(r"\\?\").unwrap_or(&text).to_string())
}

/// Waits for the next message and takes everything else that is already there, so a burst costs one redraw.
pub async fn receive(messages: &mut UnboundedReceiver<Msg>, into: &mut Vec<Msg>) -> bool {
    messages.recv_many(into, 4096).await > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_without_margins() {
        let rows = ["  ┃  $ cargo test".to_string(), "   Đã đạt.   ".into()];
        let selection = Selection { from: (1, 60), to: (0, 0) };
        assert_eq!(selection.text(&rows), "$ cargo test\nĐã đạt.");
        let selection = Selection { from: (1, 3), to: (1, 4) };
        assert_eq!(selection.text(&rows), "Đã");
    }

    #[test]
    fn offers_to_reopen_after_an_update() {
        let (sender, _messages) = tokio::sync::mpsc::unbounded_channel();
        let mut app = App::new("C:/du-an".into(), Start::default(), &crate::ui::theme::DARK, None, sender);
        app.session.id = "phien-1".into();
        app.handle(Msg::Installed(Ok(Installed::Installed("1.0.0-dev.6".into()))));
        let Some(Overlay::Picker(picker)) = &app.overlay else { panic!("chưa hỏi mở lại") };
        assert_eq!((picker.kind, picker.choices[0].id.as_str()), (Kind::Restart, "now"));
        let now = picker.choices[0].clone();
        app.chosen(Kind::Restart, now.clone());
        assert!(app.quit);
        let expected = ["-C", "C:/du-an", "--resume", "phien-1"].map(String::from).to_vec();
        assert_eq!(app.relaunch, Some(expected));

        // While Peto works, closing would leave the turn behind; /update asks again later.
        let (sender, _messages) = tokio::sync::mpsc::unbounded_channel();
        let mut app = App::new("C:/du-an".into(), Start::default(), &crate::ui::theme::DARK, None, sender);
        app.session.running = true;
        app.handle(Msg::Installed(Ok(Installed::Installed("1.0.0-dev.6".into()))));
        assert!(app.overlay.is_none());
        app.chosen(Kind::Restart, now);
        assert!(!app.quit && app.relaunch.is_none());
    }

    /// An app with an open session, and a way to press keys.
    fn opened() -> App {
        let (sender, _messages) = tokio::sync::mpsc::unbounded_channel();
        let mut app = App::new("C:/du-an".into(), Start::default(), &crate::ui::theme::DARK, None, sender);
        app.session.id = "phien-1".into();
        app
    }

    fn types(app: &mut App, text: &str) {
        text.chars().for_each(|letter| app.key(KeyEvent::from(KeyCode::Char(letter))));
    }

    fn asks(app: &mut App, event: &str, request: Value) {
        app.show_request(&json!({ "event": event, "eventId": "a", "request": request }));
        app.asked = Instant::now().checked_sub(REQUEST_GUARD * 2);
    }

    #[test]
    fn typing_never_answers_a_permission_request() {
        let permission = json!({ "callId": "c", "toolName": "pwsh", "reason": "" });
        let mut app = opened();
        asks(&mut app, "approval/request", permission.clone());
        // "f", "y", "s" and "n" used to press the buttons, and Enter allowed the command.
        types(&mut app, "fix cả yêu sách này");
        assert_eq!((app.composer.area.text(), app.writing), ("fix cả yêu sách này", true));
        app.key(KeyEvent::from(KeyCode::Enter));
        assert!(app.request.is_some() && app.composer.is_empty() && !app.writing);
        // It went out as a message.
        assert_eq!(app.outbox.len(), 1);

        // An arrow returns to the buttons with the text kept; pasted text joins the message as well.
        app.paste("dán");
        assert!(app.writing);
        app.key(KeyEvent::from(KeyCode::Right));
        assert!(!app.writing && app.request.as_ref().is_some_and(|request| request.selected == 1));
        assert_eq!(app.composer.area.text(), "dán");

        // A command waits until the request is answered.
        app.composer.clear();
        types(&mut app, "/exit");
        app.key(KeyEvent::from(KeyCode::Enter));
        assert!(!app.quit && app.request.is_some());
    }

    #[test]
    fn a_question_leaves_a_half_written_message_alone() {
        let question = json!({ "questions": [{ "id": "q", "question": "?", "options": [{ "label": "Một" }] }] });
        let mut app = opened();
        types(&mut app, "đang ");
        asks(&mut app, "user-questions/request", question.clone());
        types(&mut app, "viết 1");
        assert_eq!(app.composer.area.text(), "đang viết 1");
        assert!(app.request.is_some());

        // With an empty prompt, typed text is the user's own answer.
        let mut app = opened();
        asks(&mut app, "user-questions/request", question);
        types(&mut app, "khác");
        assert!(app.composer.is_empty() && !app.writing);
    }

    #[test]
    fn an_unknown_command_is_sent_only_on_the_second_enter() {
        let mut app = opened();
        let enter = |app: &mut App| app.key(KeyEvent::from(KeyCode::Enter));
        types(&mut app, "/uasge");
        enter(&mut app);
        assert_eq!((app.composer.area.text(), app.outbox.len()), ("/uasge", 0));
        assert!(app.notice.as_ref().is_some_and(|(text, _)| text.contains("/uasge")));
        enter(&mut app);
        assert_eq!((app.composer.is_empty(), app.outbox.len()), (true, 1));
        // A path is a message.
        types(&mut app, "/etc/hosts là gì");
        enter(&mut app);
        assert_eq!(app.outbox.len(), 2);
    }

    #[test]
    fn a_question_waits_until_its_session_is_opened() {
        let (sender, _messages) = tokio::sync::mpsc::unbounded_channel();
        let mut app = App::new("C:/du-an".into(), Start::default(), &crate::ui::theme::DARK, None, sender);
        let ask = |id: &str| {
            let request = json!({ "callId": "c", "toolName": "write", "reason": "" });
            json!({ "type": "waterfall", "event": "approval/request", "eventId": id, "agentId": "phien-1",
                    "request": request })
        };
        let shown = |app: &App| app.request.as_ref().map(|request| request.event_id.clone());
        app.handle(Msg::Forwarded(ask("a")));
        app.handle(Msg::Forwarded(ask("b")));
        assert_eq!(shown(&app), None);
        app.open_session("phien-1".into(), "C:/du-an".into());
        assert_eq!((shown(&app), app.waiting.len()), (Some("a".into()), 1));
        // Another session does not show them; coming back does, without the one answered in another window.
        app.open_session("phien-2".into(), "C:/du-an".into());
        assert_eq!((shown(&app), app.waiting.len()), (None, 0));
        app.handle(Msg::Forwarded(json!({ "type": "cancel", "eventId": "a" })));
        app.open_session("phien-1".into(), "C:/du-an".into());
        assert_eq!((shown(&app), app.waiting.len()), (Some("b".into()), 0));
    }

    #[test]
    fn copies_are_numbered_like_the_app() {
        assert_eq!(numbered_title("Sửa lỗi", &[]), "Sửa lỗi (1)");
        assert_eq!(numbered_title("Sửa lỗi", &["Sửa lỗi (1)", "Sửa lỗi (2)"]), "Sửa lỗi (3)");
        assert_eq!(numbered_title("Sửa lỗi (4)", &[]), "Sửa lỗi (5)");
        assert_eq!(numbered_title("Ghi chú (bản nháp)", &[]), "Ghi chú (bản nháp) (1)");
    }

    #[test]
    fn exports_never_replace_a_file() {
        let folder = std::env::temp_dir().join(format!("peto-export-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).unwrap();
        let day = chrono::NaiveDate::from_ymd_opt(2026, 12, 15).unwrap();
        let first = save_export(&folder, "a", "Sửa lỗi checksum!", day).unwrap();
        let second = save_export(&folder, "b", "Sửa lỗi checksum!", day).unwrap();
        let name = |path: &Path| path.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(name(&first), "peto-sua-loi-checksum-20261215.md");
        assert_eq!(name(&second), "peto-sua-loi-checksum-20261215-2.md");
        assert_eq!(name(&save_export(&folder, "c", "", day).unwrap()), "peto-hoi-thoai-20261215.md");
        assert_eq!(std::fs::read_to_string(first).unwrap(), "a");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn going_back_lists_turns_newest_first() {
        let (sender, _messages) = tokio::sync::mpsc::unbounded_channel();
        let mut app = App::new("C:/du-an".into(), Start::default(), &crate::ui::theme::DARK, None, sender);
        app.stop();
        assert!(app.overlay.is_none(), "không có tin thì Esc không mở gì");
        app.session.turns = vec![
            crate::session::Turn { number: 1, before: Boundary::Start, text: "Đầu tiên".into(), images: 0 },
            crate::session::Turn {
                number: 2,
                before: Boundary::At(9.0),
                text: "\nThứ hai\nchi tiết".into(),
                images: 1,
            },
        ];
        app.stop();
        assert!(app.overlay.is_none());
        app.stop();
        let Some(Overlay::Picker(picker)) = &app.overlay else { panic!("Esc Esc chưa mở danh sách") };
        let labels: Vec<_> = picker.choices.iter().map(|choice| (choice.label.as_str(), choice.id.as_str())).collect();
        assert_eq!(labels, [("Thứ hai", "1"), ("Đầu tiên", "0")]);
        assert!(picker.choices[0].detail.contains("1 ảnh") || picker.choices[0].detail.contains("1 image"));
    }

    #[test]
    fn folders_compare_like_windows() {
        assert_eq!(normal("C:/Du-An/"), normal(r"c:\du-an"));
    }

    #[test]
    fn lists_only_sessions_with_messages() {
        let item = |id: &str, extra: Value| {
            let mut item =
                json!({ "sessionId": id, "updatedAt": 1.0, "cwd": "C:/a", "blank": false, "running": false });
            extra.as_object().unwrap().iter().for_each(|(key, value)| item[key] = value.clone());
            item
        };
        let list = json!({ "items": [
            item("a", json!({ "projections": { "values": { "title": "Một" } } })),
            item("b", json!({ "blank": true })),
            item("c", json!({ "origin": "subagent" })),
            item("d", json!({ "origin": "side" })),
        ] });
        let rows = SessionRow::from_list(&list);
        assert_eq!(rows.iter().map(|row| (row.id.as_str(), row.title.as_str())).collect::<Vec<_>>(), [("a", "Một")]);
    }
}
