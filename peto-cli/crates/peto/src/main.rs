//! `peto`: Peto Agent in the terminal. The engine is the desktop app's; this program is only its window.
#[rustfmt::skip]
#[allow(clippy::all, dead_code, irrefutable_let_patterns)]
mod api;
mod app;
mod blank;
mod clipboard;
mod commands;
mod composer;
mod engine;
mod git;
mod input;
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
use lang::tr;
use ui::theme::Theme;

enum Action {
    Open { folder: Option<String>, start: Start },
    EngineServe,
    EngineStatus,
    EngineStop,
    Version,
    Help,
}

#[tokio::main]
async fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let outcome = match parse(&arguments) {
        Ok(action) => run(action).await,
        Err(error) => Err(error),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("peto: {error:#}");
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
        ["--version" | "-V"] => return Ok(Action::Version),
        ["--help" | "-h" | "help"] => return Ok(Action::Help),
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

async fn run(action: Action) -> Result<()> {
    match action {
        Action::Open { folder, start } => open(working_directory(folder.as_deref())?, start).await,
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
                 peto --version            xem phiên bản",
                "peto [folder]               open Peto Agent in this folder\n\
                 peto --resume [session id]  open a past session\n\
                 peto engine status          show the background engine\n\
                 peto engine stop            stop the background engine\n\
                 peto --version              show the version",
            );
            println!("{help}");
            Ok(())
        }
    }
}

async fn open(cwd: String, start: Start) -> Result<()> {
    let engine = Engine::locate()?;
    let _screen = ScreenGuard::enter()?;
    let mut terminal = Terminal::new(CrosstermBackend::new(stdout()))?;
    let (sender, mut messages) = mpsc::unbounded_channel();
    let (background, early) = input::ask_background();
    let mut app = App::new(cwd, start, Theme::choose(background), Some(engine), sender.clone());
    app.connect();
    input::read_into(sender, early);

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
                        return Ok(());
                    }
                    batch.drain(..).for_each(|message| app.handle(message));
                    break;
                }
                _ = ticks.tick() => if app.animated() {
                    app.tick();
                    break;
                }
            }
        }
    }
    Ok(())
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
}
