//! `peto`: Peto Agent in the terminal. The engine is the desktop app's; this program is only its window.
#[rustfmt::skip]
#[allow(clippy::all, dead_code, irrefutable_let_patterns)]
mod api;
mod app;
mod blank;
mod clipboard;
mod commands;
mod composer;
mod editor;
mod engine;
mod git;
mod input;
mod install;
mod lang;
mod picker;
mod remote;
mod request;
mod session;
mod ui;
#[cfg(test)]
mod wire_tests;

use std::{
    io::{Write, stdout},
    path::PathBuf,
    process::ExitCode,
    time::Duration,
};

use anyhow::{Result, bail};
use crossterm::{
    event::{
        DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste, EnableFocusChange,
        EnableMouseCapture,
    },
    execute, queue,
    terminal::{
        BeginSynchronizedUpdate, EndSynchronizedUpdate, EnterAlternateScreen, LeaveAlternateScreen, SetTitle,
        disable_raw_mode, enable_raw_mode,
    },
};
use ratatui::{Terminal, backend::CrosstermBackend};
use tokio::{sync::mpsc, time::interval};

use app::{App, Start, VERSION, receive, working_directory};
use engine::Engine;
use install::{Outcome, Source};
use lang::tr;
use ui::theme::Theme;

/// Tells the window that it was opened with the trial's name.
const RENAMED: &str = "PETO_RENAMED";

enum Action {
    Open { folder: Option<String>, start: Start },
    EngineServe,
    EngineStatus,
    EngineStop,
    Install(Option<PathBuf>),
    Licenses,
    Version,
    Help,
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("peto: {error}");
            return ExitCode::FAILURE;
        }
    };
    match install::runs_as_trial() {
        Ok(false) => {}
        Ok(true) => return relaunch(&arguments, true),
        Err(error) => {
            eprintln!("peto: {error:#}");
            return ExitCode::FAILURE;
        }
    }
    let outcome = match parse(&arguments) {
        Ok(Action::Open { folder, start }) => {
            runtime.block_on(async { open(working_directory(folder.as_deref())?, start).await })
        }
        Ok(action) => runtime.block_on(run(action)).map(|()| None),
        Err(error) => Err(error),
    };
    // The connections to the engine close here, so that it lets go of the session before the new version opens it.
    runtime.shutdown_timeout(Duration::from_secs(2));
    match outcome {
        Ok(None) => ExitCode::SUCCESS,
        Ok(Some(arguments)) => relaunch(&arguments, false),
        Err(error) => {
            eprintln!("peto: {error:#}");
            ExitCode::FAILURE
        }
    }
}

/// Opens the installed program in this terminal and leaves with its exit code, as the old `peto` did.
fn relaunch(arguments: &[String], renamed: bool) -> ExitCode {
    let started = install::program_path().and_then(|program| {
        let mut command = std::process::Command::new(program);
        if renamed {
            command.env(RENAMED, "1");
        }
        Ok(command.args(arguments).status()?)
    });
    match started {
        Ok(status) => ExitCode::from(status.code().and_then(|code| u8::try_from(code).ok()).unwrap_or(1)),
        Err(error) => {
            let hint = tr("Gõ peto --resume để mở lại phiên.", "Type peto --resume to open the session again.");
            eprintln!("peto: {} ({error:#}). {hint}", tr("Không mở được bản mới", "Cannot open the new version"));
            ExitCode::FAILURE
        }
    }
}

fn parse(arguments: &[String]) -> Result<Action> {
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["engine", "serve"] => return Ok(Action::EngineServe),
        ["engine", "status"] => return Ok(Action::EngineStatus),
        ["engine", "stop"] => return Ok(Action::EngineStop),
        ["setup" | "update"] => return Ok(Action::Install(None)),
        ["setup" | "update", "--from", folder] => return Ok(Action::Install(Some(folder.into()))),
        ["licenses"] => return Ok(Action::Licenses),
        ["--version" | "-V"] => return Ok(Action::Version),
        ["--help" | "-h" | "help"] => return Ok(Action::Help),
        // Commands of the Python CLI. The window asks for the account itself; the rest is a command inside it.
        ["login", ..] => return Ok(Action::Open { folder: None, start: Start::default() }),
        ["logout"] => bail!("{}", moved("/logout")),
        ["status"] => bail!("{}", moved("/usage")),
        ["connect" | "connections" | "disconnect", ..] => bail!("{}", moved("/connect")),
        ["models", ..] => bail!("{}", moved("/model")),
        _ => {}
    }
    let (mut folder, mut start) = (None, Start::default());
    let mut rest = words.into_iter().peekable();
    while let Some(word) = rest.next() {
        match word {
            "--resume" | "-r" => match rest.next_if(|next| !next.starts_with('-')) {
                Some(id) => start.resume = Some(id.into()),
                None => start.pick_session = true,
            },
            "-C" => match rest.next() {
                Some(path) => folder = Some(path.into()),
                None => bail!("{}", tr("-C cần một thư mục", "-C needs a folder")),
            },
            _ if word.starts_with('-') || folder.is_some() => {
                bail!("{} {word}. {}", tr("không hiểu", "unknown argument"), tr("Xem: peto --help", "See peto --help"))
            }
            _ => folder = Some(word.into()),
        }
    }
    Ok(Action::Open { folder, start })
}

fn moved(command: &str) -> String {
    format!(
        "{} {command}.",
        tr("lệnh này giờ nằm trong cửa sổ. Gõ peto, rồi gõ", "this is now in the window. Type peto, then")
    )
}

async fn run(action: Action) -> Result<()> {
    match action {
        Action::Open { .. } => unreachable!("main opens a window itself"),
        Action::EngineServe => engine::serve().await,
        Action::EngineStatus => {
            match engine::status(&Engine::locate()?).await? {
                Some(status) => println!(
                    "Engine {} · {} {} · {} {} · PID {}",
                    if status.running { status.version } else { tr("đang mở", "starting").into() },
                    status.windows,
                    tr("cửa sổ", "window(s)"),
                    status.uptime_seconds / 60,
                    tr("phút", "minutes"),
                    status.pid
                ),
                None => println!("{}", tr("Engine không chạy.", "No engine is running.")),
            }
            Ok(())
        }
        Action::EngineStop => {
            let text = if engine::stop(&Engine::locate()?).await? {
                tr("Đã tắt engine.", "Stopped the engine.")
            } else {
                tr("Engine không chạy.", "No engine is running.")
            };
            println!("{text}");
            Ok(())
        }
        Action::Install(folder) => {
            let source = folder.map_or_else(Source::server, |folder| Ok(Source::Folder(folder)))?;
            match install_here(&source).await? {
                Outcome::Current(version) => {
                    println!("{} {version}", tr("Đang là bản mới nhất:", "Already the newest:"))
                }
                Outcome::Installed(version) => println!("{} {version}", tr("Đã cài bản", "Installed version")),
            }
            Ok(())
        }
        Action::Licenses => {
            // `println!` would panic when a pager closes early.
            let _ = stdout().write_all(include_bytes!(concat!(env!("OUT_DIR"), "/notices.txt")));
            Ok(())
        }
        Action::Version => {
            println!("peto {VERSION}");
            Ok(())
        }
        Action::Help => {
            let help = tr(
                "peto [thư mục]            mở Peto Agent ở thư mục này\n\
                 peto --resume [mã phiên]  mở lại một phiên\n\
                 peto engine status        xem engine chạy nền\n\
                 peto engine stop          tắt engine chạy nền\n\
                 peto update               cập nhật lên bản mới nhất\n\
                 peto licenses             giấy phép của các thư viện\n\
                 peto --version            xem phiên bản",
                "peto [folder]               open Peto Agent in this folder\n\
                 peto --resume [session id]  open a past session\n\
                 peto engine status          show the background engine\n\
                 peto engine stop            stop the background engine\n\
                 peto update                 update to the newest version\n\
                 peto licenses               licences of the libraries\n\
                 peto --version              show the version",
            );
            println!("{help}");
            Ok(())
        }
    }
}

/// Installs with one progress line.
async fn install_here(source: &Source) -> Result<Outcome> {
    let outcome = install::install(source, |progress| {
        let _ = write!(stdout(), "\r{:<60}", progress.text()).and_then(|()| stdout().flush());
    });
    let outcome = outcome.await;
    print!("\r{:<60}\r", "");
    outcome
}

/// Runs the window. Returns the arguments to open the new version with, when an update asked for that.
async fn open(cwd: String, mut start: Start) -> Result<Option<Vec<String>>> {
    start.remark = remark(&mut start.resume);
    if !install::has_engine() {
        install_here(&Source::server()?).await?;
        if !install::has_engine() {
            bail!("{}", tr("Đã cài bản mới, bạn mở lại nhé.", "A new version was installed; open it again."));
        }
    }
    std::thread::spawn(install::clean_up);
    let engine = Engine::locate()?;
    let _screen = ScreenGuard::enter()?;
    let mut terminal = Terminal::new(CrosstermBackend::new(stdout()))?;
    let (sender, mut messages) = mpsc::unbounded_channel();
    let (background, early) = input::ask_background();
    let mut app = App::new(cwd, start, Theme::choose(background), Some(engine), sender.clone());
    app.connect();
    app.look_for_update();
    input::read_into(sender.clone(), early);

    let mut ticks = interval(Duration::from_millis(110));
    let mut batch = vec![];
    let mut title = String::new();
    while !app.quit {
        let wanted =
            if app.session.title.is_empty() { "Peto".into() } else { format!("{} · Peto", app.session.title) };
        if wanted != title {
            queue!(stdout(), SetTitle(&wanted))?;
            title = wanted;
        }
        if std::mem::take(&mut app.bell) && std::env::var_os("PETO_NO_BELL").is_none() {
            stdout().write_all(b"\x07")?;
        }
        queue!(stdout(), BeginSynchronizedUpdate)?;
        terminal.draw(|frame| ui::draw(&mut app, frame))?;
        execute!(stdout(), EndSynchronizedUpdate)?;

        loop {
            tokio::select! {
                alive = receive(&mut messages, &mut batch) => {
                    if !alive {
                        return Ok(None);
                    }
                    batch.drain(..).for_each(|message| app.handle(message));
                    if let Some(text) = app.edit.take() {
                        let edited = edit_outside(&text, &sender);
                        terminal.clear()?;
                        app.edited(edited);
                    }
                    break;
                }
                _ = ticks.tick() => if app.animated() {
                    app.tick();
                    break;
                }
            }
        }
    }
    if app.relaunch.is_some() {
        input::stop_reading();
    }
    Ok(app.relaunch.take())
}

/// What the change of name means for this window.
fn remark(resume: &mut Option<String>) -> Option<String> {
    if let Some(id) = resume.take_if(|id| install::is_python_conversation(id)) {
        let text = tr(
            "Hội thoại vừa rồi nằm ở bản cũ. Mở lại bằng:",
            "That conversation is in the old version. Open it with:",
        );
        return Some(format!("{text} peto-cu --resume {id}"));
    }
    std::env::var_os(RENAMED)?;
    let text = tr("peto-moi giờ là lệnh peto.", "peto-moi is now the command peto.");
    let old = tr(" Bản cũ mở bằng peto-cu.", " The old version is peto-cu.");
    Some(format!("{text}{}", if install::keeps_python() { old } else { "" }))
}

/// `/editor`: lends the terminal to the editor, so that a console editor gets every key, then takes it back.
fn edit_outside(text: &str, sender: &mpsc::UnboundedSender<app::Msg>) -> Result<Option<String>, String> {
    input::stop_reading();
    ScreenGuard::restore();
    let edited = editor::edit(text);
    if let Err(error) = ScreenGuard::resume() {
        return Err(error.to_string());
    }
    input::read_into(sender.clone(), vec![]);
    edited
}

/// Puts the terminal back however the program ends.
struct ScreenGuard;

impl ScreenGuard {
    fn enter() -> Result<ScreenGuard> {
        enable_raw_mode()?;
        execute!(stdout(), EnterAlternateScreen, EnableBracketedPaste, EnableMouseCapture, EnableFocusChange)?;
        let report = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |panic| {
            ScreenGuard::restore();
            report(panic);
        }));
        Ok(ScreenGuard)
    }

    /// Takes the terminal again after another program used it.
    fn resume() -> Result<()> {
        enable_raw_mode()?;
        execute!(stdout(), EnterAlternateScreen, EnableBracketedPaste, EnableMouseCapture, EnableFocusChange)?;
        Ok(())
    }

    fn restore() {
        let _ = execute!(
            stdout(),
            EndSynchronizedUpdate,
            DisableFocusChange,
            DisableMouseCapture,
            DisableBracketedPaste,
            LeaveAlternateScreen,
            crossterm::cursor::Show
        );
        let _ = disable_raw_mode();
    }
}

impl Drop for ScreenGuard {
    fn drop(&mut self) {
        ScreenGuard::restore();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(words: &[&str]) -> Result<Action> {
        parse(&words.iter().map(|word| word.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn reads_folder_and_resume() {
        let Ok(Action::Open { folder, start }) = parsed(&["-C", "D:\\a", "--resume", "session-1"]) else { panic!() };
        assert_eq!((folder.as_deref(), start.resume.as_deref()), (Some("D:\\a"), Some("session-1")));
        let Ok(Action::Open { start, .. }) = parsed(&["--resume"]) else { panic!() };
        assert!(start.pick_session);
    }

    #[test]
    fn refuses_unknown_arguments() {
        assert!(parsed(&["--nope"]).is_err());
        assert!(parsed(&["a", "b"]).is_err());
    }

    #[test]
    fn answers_the_commands_of_the_python_cli() {
        assert!(matches!(parsed(&["login"]), Ok(Action::Open { folder: None, .. })));
        for (words, command) in
            [(&["status"][..], "/usage"), (&["connect", "openai"], "/connect"), (&["models"], "/model")]
        {
            let Err(error) = parsed(words) else { panic!("{words:?}") };
            assert!(error.to_string().contains(command));
        }
    }
}
