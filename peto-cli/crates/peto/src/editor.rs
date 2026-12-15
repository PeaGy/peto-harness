//! `/editor`: writing a long message in the user's own editor, as the old `peto` did.
//!
//! The editor comes from `VISUAL`, then `EDITOR`, as for git; `code --wait` inside VS Code's terminal; Notepad last. It
//! runs through `cmd /C` so that a command with arguments in the variable works.
use std::{fs, os::windows::process::CommandExt, path::Path, process::Command};

use crate::lang::tr;

/// `cmd` reports a command it cannot find with this code.
const NOT_FOUND: i32 = 9009;

fn command() -> String {
    for name in ["VISUAL", "EDITOR"] {
        if let Ok(value) = std::env::var(name)
            && !value.trim().is_empty()
        {
            return value.trim().to_string();
        }
    }
    if std::env::var("TERM_PROGRAM").is_ok_and(|program| program == "vscode") {
        return "code --wait".into();
    }
    "notepad.exe".into()
}

/// Opens the editor on `initial` and waits for it to close. Returns the new text, `None` when nothing changed, or why
/// it failed.
pub fn edit(initial: &str) -> Result<Option<String>, String> {
    let command = command();
    let path = std::env::temp_dir().join(format!("peto-{}.md", uuid::Uuid::new_v4()));
    fs::write(&path, initial)
        .map_err(|error| format!("{} ({error})", tr("Không tạo được tệp tạm", "Cannot create a file")))?;
    let result = run(&command, &path);
    // Notepad may save UTF-8 with a byte order mark.
    let text = fs::read_to_string(&path).map(|text| text.trim_start_matches('\u{feff}').to_string());
    let _ = fs::remove_file(&path);
    result?;
    let text =
        text.map_err(|error| format!("{} ({error})", tr("Không đọc lại được tệp", "Cannot read the file back")))?;
    let text = text.replace("\r\n", "\n").trim_end_matches('\n').to_string();
    Ok((text.trim() != initial.trim()).then_some(text))
}

fn run(command: &str, path: &Path) -> Result<(), String> {
    let hint =
        tr("Đặt biến EDITOR, ví dụ: $env:EDITOR = 'notepad'.", "Set EDITOR, for example $env:EDITOR = 'notepad'.");
    let status = Command::new("cmd")
        .raw_arg(format!("/C {command} \"{}\"", path.display()))
        .status()
        .map_err(|error| format!("{} ({error}). {hint}", tr("Không mở được trình soạn", "Cannot open the editor")))?;
    match status.code() {
        Some(0) => Ok(()),
        Some(NOT_FOUND) => Err(format!("{} \"{command}\". {hint}", tr("Không tìm thấy trình soạn", "No editor named"))),
        code => Err(format!(
            "{} \"{command}\" {} {}; {}",
            tr("Trình soạn", "The editor"),
            tr("thoát với mã", "exited with"),
            code.unwrap_or(-1),
            tr("ô nhập để nguyên.", "the prompt is unchanged.")
        )),
    }
}
