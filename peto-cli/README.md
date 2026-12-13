# peto — Peto Agent in the terminal

A Rust terminal client of the engine in this repository. The engine owns the agent loop, tools, permissions, skills, MCP, compaction and sessions; `peto` owns only its window, the background engine process and, later, install and update. It replaces the Python CLI in `Peto-Web/agent-cli` once it reaches parity. Plan and decisions: `PETO_CLI_PLAN.md` in Peto-Web (not tracked).

This folder is a Cargo workspace outside the pnpm workspace. No upstream file depends on it.

## How it connects

`peto` → named pipe → supervisor (`peto engine serve`) → engine child → loopback HTTP and one WebSocket.

- The supervisor starts with the first window, serves every later window of the same Harness home, and stops the engine 30 minutes after the last one closes (`PETO_ENGINE_IDLE_MINUTES`). A cold start takes seconds; attaching takes milliseconds.
- The engine boots from `engine/host.mjs` on the app's own `desktop` profile, so sign-in, settings, MCP servers, skills and sessions are shared with the app. The app may run at the same time.
- Only one process can write to a session. Each window tells the supervisor which session it shows; `host.mjs` disposes the agent of a session that no window shows once it is idle, which releases the write lock for the app. The harness has no API for this, so `host.mjs` collects the disposers by wrapping `AgentRegistry.create` and `resume`; check that after a merge. The app keeps every session it opened until it quits, and `peto` then gets `session/writer-held`.
- The engine's launch token grants full control of the agent. It travels only over the pipe, after the client has written a request. Commands in the Windows sandbox run at low integrity and cannot write to the pipe. Never put the token, or an error that contains the launch URL, on screen, in a log or in a file.
- The client speaks the Remote API that the app's window uses (`GET /connect?…&interactions=answer`, `POST /api/<namespace>/<method>`, `/api/remote.mux`). The SDK protocol streams no text and has no model selection.

## Layout

| Path | Contents |
|---|---|
| `crates/peto/src/engine/` | Supervisor, pipe client, engine manifest (`engine.json`) |
| `crates/peto/src/remote.rs` | Remote API transport |
| `crates/peto/src/session.rs` | Fold of `session/follow` into what is shown |
| `crates/peto/src/app.rs` | State and input handling; `request.rs`, `picker.rs`, `composer.rs`, `commands.rs` hold its parts |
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
powershell -ExecutionPolicy Bypass -File scripts\install-trial.ps1   # installs `peto-moi` beside the released `peto`
```

| Variable | Effect |
|---|---|
| `PETO_ENGINE` | Path of an `engine.json` to run instead of the one beside the program |
| `PETO_DATA_DIR` | Folder for `peto`'s own files |
| `DSH_HOME` | Harness home; `~/.peto-agent` otherwise |
| `PETO_THEME=light` or `dark` | Colours; otherwise the terminal's background decides |
| `PETO_LANG=en`, `PETO_NO_BELL=1`, `PETO_NO_BROWSER=1` | Interface language, bell, opening the browser |
| `PETO_APP` | Desktop app that `/app` opens |

## Not here yet

`/undo`, `/fork`, `/timeline`, MCP and skill panels, the user's own API keys, `/export`, older history than the latest 500 messages, a packaged engine, updates, macOS and Linux. Two engines of different versions on one home are untested; release `peto` and the app from the same commit.
