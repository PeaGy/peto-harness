# peto — Peto Agent in the terminal

A Rust terminal client of the engine in this repository. The engine owns the agent loop, tools, permissions, skills, MCP, compaction and sessions; `peto` owns only its window, the background engine process installing and updating. From 1.0.0 it is the command `peto`; the Python CLI in `Peto-Web/agent-cli` stays installable as `peto-cu`. Plan and decisions: `PETO_CLI_PLAN.md` in Peto-Web (not tracked).

This folder is a Cargo workspace outside the pnpm workspace. No upstream file depends on it.

## How it connects

`peto` → named pipe → supervisor (`peto engine serve`) → engine child → loopback HTTP and one WebSocket.

- A released `peto` runs exactly the engine it was built with: the build embeds the engine's id, and `install.rs` keeps that engine in `%LOCALAPPDATA%\PetoAgent\next\engine\<id>`. Development builds name one with `PETO_ENGINE`.
- The supervisor starts with the first window, serves every later window of the same Harness home, and stops the engine 30 minutes after the last one closes (`PETO_ENGINE_IDLE_MINUTES`). A cold start takes seconds; attaching takes milliseconds.
- The engine boots from `engine/host.mjs` on the app's own `desktop` profile, so sign-in, settings, MCP servers, skills and sessions are shared with the app. The app may run at the same time. An overlay that `host.mjs` writes switches Computer Use off for this engine only. It also replaces the app's note about the Web GUI with `TERMINAL`, which tells the model that it runs in a terminal and what the slash commands do; a test checks that every command named there exists.
- Only one process can write to a session. Each window tells the supervisor which session it shows; `host.mjs` disposes the agent of a session that no window shows once it is idle, which releases the write lock for the app. The harness has no API for this, so `host.mjs` collects the disposers by wrapping `AgentRegistry.create` and `resume`; check that after a merge. The app keeps every session it opened until it quits, and `peto` then gets `session/writer-held`.
- `/btw` copies the session through `/api/peto.side`, a route that `host.mjs` adds. Since DSH 0.4.0 `session/fork` drops an `origin` it is given without an error, and without the mark every side question is listed as a session here and in the app. Undeclared parameters disappear the same way in every Remote method: after a merge, compare what the client sends with the schemas of methods outside `schema/methods.json` too.
- The engine's launch token grants full control of the agent. It travels only over the pipe, after the client has written a request. Commands in the Windows sandbox run at low integrity and cannot write to the pipe. Never put the token, or an error that contains the launch URL, on screen, in a log or in a file.
- The client speaks the Remote API that the app's window uses (`GET /connect?…&interactions=answer`, `POST /api/<namespace>/<method>`, `/api/remote.mux`). The SDK protocol streams no text and has no model selection.

## Layout

| Path | Contents |
|---|---|
| `crates/peto/src/engine/` | Supervisor, pipe client, engine manifest (`engine.json`) |
| `crates/peto/src/remote.rs` | Remote API transport |
| `crates/peto/src/session.rs` | Fold of `session/follow` into what is shown |
| `crates/peto/src/app.rs` | State and input handling; `request.rs`, `picker.rs`, `composer.rs`, `commands.rs` hold its parts |
| `crates/peto/src/install.rs` | Installing and updating: download, check, unpack, swap, remove what nobody uses |
| `crates/pack/` | Writes the engine archive |
| `crates/peto/src/git.rs` | Uncommitted changes for `/diff` |
| `crates/peto/src/ui/` | Drawing (ratatui), look A; `highlight.rs` colours code with syntect and bat's syntaxes |
| `crates/peto/src/api.rs` | Generated Remote API types |
| `crates/xai-ratatui-textarea/` | Text editing widget copied from [grok-build](https://github.com/xai-org/grok-build), Apache-2.0; see its `NOTICE` |

## After merging upstream

The Remote API is internal to the harness and changes without notice. After a merge and `pnpm run build:artifacts`:

```sh
node scripts/export-schema.mjs        # methods listed in schema/methods.json -> schema/remote.schema.json
cargo run -p codegen                  # -> crates/peto/src/api.rs
cargo test --workspace
```

`--check` on either command only compares. `testdata/engine.ndjson` holds data from a real engine with a scripted model; `wire_tests.rs` decodes and folds it, because generated types can compile and still reject real values. Record it again when event or frame formats change. A harness built elsewhere is named as the first argument of the export script.

## Develop

Rust comes from `rust-toolchain.toml`; linking needs the Visual Studio C++ tools.

```powershell
cargo test --workspace
cargo clippy --workspace
```

A development build needs an engine: `node scripts/pack-engine.mjs <win-unpacked> <folder>` makes one from an unpacked desktop build (`apps/desktop/.desktop-build/targets/win-x64/unsigned-artifacts/win-unpacked`), and `PETO_ENGINE=<folder>\engine.json` names it.

## Release

1. Set the version in `crates/peto/Cargo.toml`. Versions compare as semantic versions and `peto` never goes back to an older one.
2. `node scripts/build-release.mjs <win-unpacked>` writes `dist/<version>/`: the program, the engine archive (about 125 MB) and `peto-cli.json`. Use a desktop build of the same commit as this folder; `peto-cli.json` records the desktop build's commit.
3. Try it: `dist\<version>\peto-<version>-win-x64.exe setup --from dist\<version>` installs `peto` from that folder. Set `LOCALAPPDATA` to a scratch folder first to keep your own `peto`.
4. Upload the three files to a GitHub Release tagged `cli-v<version>` in this repository, marked as a pre-release so that the app's release stays the latest one. Everybody gets it, `-dev` versions included. Peto Web reads `peto-cli.json` (`backend/features/agent/cli_release.py`), serves `/install.ps1`, and answers `peto update` and `/update` within ten minutes. Turn the release back into a draft to withdraw it.

### The names of the command

`install.rs` handles both changes of name, whichever way 1.0.0 arrives:

- **The Python CLI is `peto.exe`:** it becomes `peto-cu.exe` beside it and keeps its environment and conversations. Its own `/update` runs `/install.ps1` and then opens `peto --resume <its conversation>`, so `peto` recognises such an id and says how to open it. `peto login`, `status`, `connect` and the like answer with their new place.
- **The trial is `peto-moi.exe`:** its `/update` writes the new program over itself. Run under that name, the program installs itself as `peto.exe` if needed and opens that, because two program paths start two engines.

The engine archive leaves out the app's window, bundled Python, LibreOffice and speech recognition, so document conversion and dictation are unavailable in the terminal. An update downloads the engine only when its id changed. Files are checked against SHA-256 values from Peto Web; nothing is signed, as with the desktop app.

| Variable | Effect |
|---|---|
| `PETO_ENGINE` | Path of an `engine.json` to run instead of the one beside the program |
| `PETO_DATA_DIR` | Folder for `peto`'s own files |
| `DSH_HOME` | Harness home; `~/.peto-agent` otherwise |
| `PETO_THEME=light` or `dark` | Colours; otherwise the terminal's background decides |
| `PETO_LANG=en`, `PETO_NO_BELL=1`, `PETO_NO_BROWSER=1` | Interface language, bell, opening the browser |
| `PETO_APP` | Desktop app that `/app` opens |
| `PETO_SERVER` | Server asked for releases; HTTPS, or HTTP on this computer |
| `PETO_NO_UPDATE_CHECK=1` | Never ask by itself whether a newer version exists |

## Not here yet

`/undo`, `/fork`, `/timeline`, MCP and skill panels, the user's own API keys, `/export`, older history than the latest 500 messages, Windows on ARM, macOS and Linux. The app and `peto` may run different engine versions on one home; that is untested across upstream merges, so release both from the same commit.
