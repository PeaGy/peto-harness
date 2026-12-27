# PETO.md

Peto-specific instructions for this fork. Read together with [AGENTS.md](AGENTS.md), which stays upstream's file and
still governs how code is written here. When this file and AGENTS.md disagree about Peto product choices, this file wins;
for engineering rules (Cordis, tests, docs, i18n), AGENTS.md wins.

## What this repository is

A fork of DeepSeek Harness (MIT, `LICENSE` keeps DeepSeek's copyright) that becomes the **desktop app for Peto Agent**.
The owner chose to fork instead of writing a desktop app from scratch. It is an agent workspace (files, commands,
sessions on the user's machine), not a desktop version of Peto Web's Chat, Companion or Imagine.

Scope, as decided by the owner (2026-11-04):
- Give it Peto's look: name, logo, icons, colours where they carry the brand. Everything else follows upstream.
- Replace DeepSeek account sign-in with Peto account sign-in; keep "Add API key" for the user's own keys.
- The assistant is named Peto. No other persona, language or tone requirements: UI language and replies follow upstream
  (English UI plus the shipped locales).

## Staying mergeable with upstream

- Remote `upstream` is `https://github.com/deepseek-ai/deepseek-harness.git`. Keep `master` as an upstream mirror and do
  Peto work on its own branch, so `git merge upstream/master` stays routine. Upstream is a developer preview with
  breaking changes; merge often rather than rarely.
- Prefer additions over edits: new plugins, bundle or profile patches, locale entries and assets. When an upstream file
  must change, keep the edit small and add a line to "Peto changes to upstream files" below.
- Do not rename packages (`@deepseek-ai/dsh-*`) and keep the dsh version number equal to upstream's. Plugins check
  `engines.dsh` against `dsh --version`; renaming or renumbering breaks third-party plugins and every merge.
- Branding rules (BRAND_GUIDELINES.md): never call the product "DeepSeek Harness" and do not ship the whale logo as
  Peto's. "Built on DeepSeek Harness" is allowed and belongs in About. Keep `LICENSE` and `THIRD_PARTY_NOTICES.md`.
- Product copy is locale-owned (AGENTS.md "Client UI copy is locale-owned"): change names and taglines in the locale
  dictionaries and the desktop shell's typed messages, not as hardcoded strings.

## DeepSeek services the fork must cut or redirect

A build given to anyone must not keep talking to DeepSeek. Each item below is on by default upstream:
- **Auto-update.** Upstream packaged apps poll a fixed feed on `download.deepseek.com` about every ten minutes and
  accept a mandatory update policy from DeepSeek. Peto builds are unsigned, which upstream treats as local builds
  without a feed; since 2026-11-07 they poll Peto Web instead ("Auto-update" below). The policy origin is Peto Web too.
- **Desktop product analytics.** Off (stage 3, see "DeepSeek services cut").
- **Session telemetry.** Off (stage 3): it released the Session log behind every feedback rating to DeepSeek's
  collector.
- **Feedback questionnaire.** Off (stage 3): the account menu's Feedback opened DeepSeek's Feishu form prefilled with
  the account id and device details.
- **Remote settings.** Off (DSH 0.3.0-rc.1 merge): `remote-config` in `apps/desktop-host/cordis.patch.yml` asks
  `harness.deepseek.com` every 20 minutes, sending the anonymous user id and a hash of the account id, and the answer
  can recommend an update channel or enable experimental plugins.
- **DeepSeek chat import.** Off (DSH 0.3.0-rc.1 merge): the General settings row offers the signed-in account as its
  source, which is a Peto account here.
- **Computer Use.** Built in since the DSH 0.3.0-rc.2 merge and on by default since 0.3.0-rc.3, as upstream (the owner's
  choice, 2026-12-16; `packages/bundle/web-app/cua.patch.yml`, switch in Plugins). It contacts no server. A Windows installer build compiles its helpers and needs
  the .NET 10 SDK, the Visual C++ tools and PowerShell 7 (`pwsh`).
  `packages/computer-use/cua-windows/src/guidance.ts` adds Peto's working rules after live runs on 2026-12-15: a
  covered window may return an old picture, ask which application owns a window instead of requesting every one, keep
  the window objects, stop after two input methods, and ask the user to raise a window that Windows refuses to raise.
- **Session log and plugin list on DeepSeek API requests.** Off since 2026-12-27 (the owner's choice), for the app and the
  `peto` CLI: `packages/bundle/web-app/cordis.patch.yml` sets `session-log-deepseek` to `enabled: false` and disables
  `plugin-package-inventory-deepseek`. Upstream attaches both to every request made with a user's own DeepSeek key.
  Settings → General still has the Session log switch. The base bundle is unchanged, so the `headless` and `sdk`
  profiles of the bundled `dsh` command keep upstream's default and its recorded SDK sessions.
- **DeepSeek account and Platform pages.** `packages/account/deepseek-account`,
  `packages/llm/llm-deepseek-account` and the embedded Platform views use `platform.deepseek.com` and `api.deepseek.com`.
  Replaced by Peto sign-in (next section); with it the Platform pages never open.
- **Kept, because the user chooses them:** the DeepSeek model provider and DeepSeek web search behind the user's own
  DeepSeek API key (Add API key), and links to DeepSeek's API docs in those settings. Without a key they make no request.
- **Windows signing.** `apps/desktop/windows-signing` targets DeepSeek's certificate. Unsigned builds work but trigger
  SmartScreen; that is acceptable for the owner's own use.

On every merge, list the new plugin rows and the new hosts in product code before building: upstream adds both without
a conflict. `packages/bundle/web-app/tests/peto-privacy.spec.ts` pins the rows above.

Checking a merge on Windows (learned with 0.4.0-rc.1):
- Folders of packages upstream removed stay on disk with only `lib` and `node_modules`, and `gen-tool-catalog.spec.ts`
  counts them as packages. Move them away, or run `pnpm run clean`, which also deletes every build output.
- Run tests from PowerShell through `pnpm exec vitest`: from Git Bash the packaging tests fail on `tar` paths and on the
  missing `npm_execpath`. Two `build-exe-for-python-sdk` tests fail while Node is installed in `Program Files`.
- The browser tests need a build and still fail here without a merge fault wherever they call `bash` or WebKit, compare
  a whole recorded Session, use DeepSeek's account (`desktop-onboarding`, `bonus-notice`) or wait for the whale's hover
  animation (`startup-auto-selection`).
- Then run the built `web` profile with its own `DSH_HOME` against a Peto Web backend in mock mode: sign-in, model list,
  title, reply, an error inside a reply and a tool call all go through the real gateway code. The default workspace still
  resolves to the real Documents folder, so do not let a test turn write there.

The DSH 0.4.0-rc.1 merge (2026-12-27) changed two upstream defaults in `packages/bundle/base/cordis.patch.yml`; the same
test pins them. The app disables the base bundle's compaction row and every preset in `packages/bundle/web-app/presets/`
mounts its own, so the second one is repeated there:
- `auxiliary-model`, new upstream, runs session titles and other side tasks on DeepSeek Flash as soon as a DeepSeek key
  exists. `candidates: []` keeps them on the Session's own model; a user can still pick another in the settings.
- `compaction-basic` compacts later upstream (0.9 of the window, output cap no longer deducted). Every step resends the
  whole Session, so Peto keeps its earlier point: 0.8, and 0.61 for `peto/peto`, whose 500,000-token window used to compact
  at 306,464 tokens. Recalculate 0.61 when the default model's window or output cap changes in Peto Web.

Upstream also turned product analytics on for `dsh web`; both rows stay `disabled: true` in every profile.

## Peto sign-in

Peto's server lives in the Peto-Web repository (`C:\Users\binhb\Downloads\Peto-Web`, FastAPI; read it for reference,
change it only from a Peto-Web session). Its Agent API is under `/api/agent` and already serves the Python CLI:
- `POST /device/start` `{name}` → `device_code`, `user_code` (`XXXX-XXXX`), `verification_url` (the Peto site with
  `?agent_code=<user_code>`), `expires_in` (10 minutes), `interval`. The user approves in the browser while signed in to
  Peto Web.
- `POST /device/token` `{device_code}` → 428 while pending, 403 denied, 410 expired; on approval returns `token`
  (`peto_…`, shown once, only its hash is stored), `device_id`, `device_name`, `account`.
- `GET /me` with `Authorization: Bearer <token>` → account, today's step usage and limit, allowed `models` (with
  context limits), `agent_features`, `default_effort`.
- Devices are listed and revoked by the user in Peto Web, Settings → Peto Agent.

This maps onto the desktop Welcome flow's existing "waiting for browser / copy link" page.

`POST /api/agent/step` imposes the server's own instructions and tool schemas (the Python CLI's), so Peto-Web now has
an **OpenAI Responses–compatible gateway** for this app (Peto-Web `features/agent/gateway.py`, commit `e29858f`, deployed
2026-11-05; owner's
decisions: Responses protocol, no Peto prompt injected, steps charged like the CLI, open to every account):
- `GET /api/agent/v1/models`: the account's Agent models (`id` is Peto's key: `peto`, `luna`, `haiku`, … plus
  `display_name`, `context_window`, `max_output_tokens`).
- `POST /api/agent/v1/responses`: streaming only, Bearer device token, the harness's own instructions and function
  tools. Errors are OpenAI-shaped with `x-should-retry`; quota exhaustion is 429 `insufficient_quota`, context overflow
  400 `context_length_exceeded`.
- Verified with this repo's pi-ai 1.3.0 `openai-responses` client against a mock Peto backend (text, thinking, tool
  call and result, replay).
- Each `/models` entry also carries `reasoning_efforts` (Peto Web's effort names for that model; Peto-Web change after
  `e29858f`, needs deploying). Without it the app offers low/medium/high for every model.

The sign-in and model route in this repo (built 2026-11-05, two new packages):
- `packages/credentials/peto-account` (`@deepseek-ai/dsh-peto-account`) takes the place of DeepSeek's account
  service, mounted under the existing `deepseek-account` entry id. Since DSH 0.2.2-rc.3 that service is one concrete
  class (`DeepSeekAccount extends TypertRemoteService`), so `PetoAccount` extends `TypertRemoteService` itself with the
  same service key `deepseekAccount`, Remote namespace `account` and `@Remote` methods. The Client calls them through
  DeepSeek's generated Remote client, which sends arguments by parameter name, so the parameter names must match;
  `tests/account.spec.ts` compares both services' Remote methods and parameter names. The package exports `./typert`
  and `./remote`, so the typert loader registers its methods when the entry mounts. Notifications are empty (Peto Web
  sends none). The desktop Welcome window, its waiting page and Copy link button, sign-out and the expiry notice all
  work unchanged. Sign-in is the device code above; the token is a `peto-account/default` grant in the
  harness credential store, bound to `server` and handed only to URLs on it. Sign-out revokes it through
  `POST /api/agent/logout`. A refusal on the web ends the attempt as cancelled.
  Since DSH 0.3.0-rc.1 consumers ask `resolveRequestCredential(url)`: `PetoAccount` answers only for its own server, so
  `dsh-deepseek-auth` gets nothing for DeepSeek origins. Running work is reported through
  `registerRunningTaskReport`; `llm-peto-account/src/account-tasks.ts` reports and, on sign-out, ends Agents on the
  `peto` route (before, only DeepSeek's route id was matched). `openChatHistoryExport` answers null.
  The `typert-loader` row must list `@deepseek-ai/dsh-deepseek-account` in **both** the base and the web-app patch: the
  web-app row replaces the base list, and without it the app shows a signed-in account as signed out.
- `packages/llm/llm-peto-account` (`@deepseek-ai/dsh-llm-peto-account`) registers route `peto`: pi-ai's
  `PiAiAdapter` in `openai-responses` form against `baseURL`, API key = the account token, catalog from the gateway's
  `/models` (loaded before every lookup and request, reloaded on sign-in/out). The default Agent model is `peto/peto`.
- Server address: `https://peto.peagy.com` in `packages/bundle/base/cordis.patch.yml` (both entries); a private
  `$DSH_HOME/cordis.patch.yml` can override it. Not a credential. Peto Web moved there from `peto.pearto.shop` on
  2026-11-17 (the old domain still answers `/api/`, so older builds keep working). The account entry lists the old
  origin in `formerServers`: a sign-in stored for it is rewritten to the new origin at mount instead of deleted, so
  updating does not sign anyone out; any other origin is still dropped. The packaging `.env.windows` policy origin
  (and with it the update feed) is the new domain too; the app ID `shop.pearto.peto.agent` stays, since changing it
  would install a separate app that the old one cannot update into.
- Tests: `tests/account.spec.ts` (27) and `tests/provider.spec.ts` (10) against fake Peto servers on 127.0.0.1, including
  one streamed reply through pi-ai. Line coverage 100% / ~90%; branch coverage is below upstream's 100% gate (mostly
  disposal races).

The account card is built ("Account card" below). `web_search` searches through Peto Web ("Web search" below);
`web_fetch` stays the local fetcher, and the gateway itself runs no web search.

Never put Peto's server credentials (xAI, OpenAI, Anthropic keys) in this repository or in a build. Only the user's
device token lives on the user's machine, stored through the harness's credentials service.

## Auto-update

The owner picked "like DSH, unsigned" on 2026-11-07: keep upstream's updater, dialogs and safe restart, and serve the
feed from Peto Web instead of signing builds.
- `apps/desktop/scripts/peto-update-feed.mjs`: an unsigned Windows build gets electron-builder's generic feed
  `<policy origin>/api/agent/desktop/update/win-x64/` on channel `stable` (an explicit `DSH_DESKTOP_UPDATE_CHANNEL`
  wins). The policy origin is the build's `DSH_DESKTOP_MANDATORY_UPDATE_*_ORIGIN`, Peto Web, so no new setting exists.
  The build then carries `resources/app-update.yml` without `publisherName`, which turns the updater on; with no
  publisher electron-updater checks only the installer's SHA-512 from the feed. macOS stays without a feed (Squirrel.Mac
  refuses unsigned updates).
- `apps/desktop/scripts/peto-release-assets.ts <version>`: copies the built installer and blockmap as
  `Peto-Agent-Setup-<version>-x64.exe` (+ `.blockmap`) and rewrites `stable.yml` to that name after checking its SHA-512
  and size, into `.desktop-build/targets/win-x64/peto-release/<version>/`. The owner uploads the three files to the
  GitHub Release `v<version>`.
- Peto Web `GET /api/agent/desktop/update/win-x64/{stable,nightly}.yml` (`features/agent/desktop_update.py`) reads
  `stable.yml` of the newest non-draft release that has one, checks version against tag and the installer's presence and
  size, and returns it with absolute GitHub download URLs (cached 10 minutes). Installers never pass through Peto Web.
  Drafting a release stops offering it; `PETO_DESKTOP_UPDATES=false` makes the feed 404. Development and Stable in
  Settings get the same file.
- Without a signature, whoever controls the GitHub account can ship an update to every install; the owner keeps 2FA on.
- Builds before the first one with a feed (2026-11-07) have no `app-update.yml` and must be reinstalled once by hand.
- Tests: `apps/desktop/tests/peto-update-feed.spec.ts`; `desktop-channel-version.spec.ts` and `macos-signature.spec.ts`
  now expect the Peto feed for unsigned Windows builds. Peto Web `tests/test_desktop_update.py`.
- Checked 2026-11-07 on 0.2.2-rc.1.20261107.1: the build's `app-update.yml` is the Peto Web feed on `stable` without
  `publisherName`; Peto Web's rewrite reads the generated `stable.yml`. A copy of `win-unpacked` with isolated
  `DSH_HOME`/`--user-data-dir`, its feed pointed at a loopback stand-in (Peto Web's YAML, GitHub-style 302 downloads)
  advertising `.99`, checked at startup, showed Update, followed the redirects (old blockmap tried, then the full
  installer), passed the SHA-512 check and opened "Version …99 is ready to install". Install and Restart was not
  pressed (it would replace the owner's installed app), so the unsigned NSIS handoff and relaunch are unverified until
  the first real update.
- First real update, 2026-11-17, 20261107.1 → 20261117.1 through the button: the first try was lost because the owner
  reopened the app while the silent install ran (the old folder could not be swapped); the second one installed in
  about 42 s, relaunched by itself and kept the sign-in.
- Update status window (2026-11-17): the app starts updates silently (`--updated /S --force-run`), so the minute an
  install takes showed nothing and invited reopening the app. Peto first showed the full installer window during
  updates (checked on the unreleased 0.2.2-rc.1.20261117.2: the window showed for the whole install and the app reopened
  by itself). DSH 0.2.2-rc.2 solved the same problem upstream: a silent update with `--force-run` keeps installing
  silently and shows a small themed status window with the installer icon and "Installing the update. The app will
  restart automatically when the update is complete." (`installer/restart-*.h`, `scripts/restart-banner.nsh`), and
  rc.3 fixed an in-app update that could fail to reopen the app. The owner chose DSH's window on 2026-11-17, so the rc.3
  merge reverts Peto's change and the three installer files equal upstream's again. The installer, this window
  included, has eight languages and no Vietnamese.

## The Python agent-cli

`Peto-Web/agent-cli` (the `peto` command) stays as Peto's benchmark and reference implementation; it is not removed.
- Sessions are not shared: agent-cli keeps them in `%LOCALAPPDATA%\PetoAgent\sessions\` (JSON plus a SQLite journal),
  this harness in its own Session V4 store. Tool names differ, so an imported session could at most be read, not
  continued. No importer is planned.
- Benchmark plan: a second runner in `agent-cli/evals` drives this harness through its Python SDK
  (`dsh --profile sdk`) on the same tasks and graders. Fair comparisons need the same model, source, effort and step
  budget. `run.py selftest` is free; real runs spend steps and need the owner's go-ahead.

## Working with the owner

- UI or visual changes: show two or three mockups and let the owner pick before coding. Screenshot desktop in light and
  dark themes.
- The owner commits, pushes and releases; do not commit unless asked.
- No paid model calls (DeepSeek, xAI, OpenAI, Anthropic) without the owner's go-ahead.
- The owner is on Windows 11. Verify Windows behaviour natively; say what was not checked.
- Talk to the owner in Vietnamese. Code, comments and docs follow upstream's English conventions.

## Stages

1. Build and run upstream unchanged on Windows (`pnpm install`, `pnpm run build`, `pnpm run dev:desktop`).
2. Branding: Welcome screen, app name, icons, tray and installer names, About credit. Mockups first. Done: Welcome
   screen, the agent's own introduction, the name in text ("App name" below), the in-app mark ("Brand mark") and the
   app, tray, installer and Web icons ("App icons"). Left: the experimental liveshare viewer still draws the whale.
3. Cut DeepSeek services: analytics, Session telemetry and the Feedback questionnaire are off ("DeepSeek services
   cut"). Auto-update goes to Peto Web since 2026-11-07 ("Auto-update").
4. Peto sign-in: Peto-Web gateway (deployed), sign-in and model route here (built; the owner signed in with Peto and
   chatted with model `peto` in `dev:desktop` on 2026-11-05). Tool calls through the gateway confirmed on 2026-11-06
   with the installed 0.2.2-rc.1.20261106.2 (`dsh --profile web`): model `peto` read two files, edited one and ran
   the tests in one turn of four steps. Account card built 2026-11-06 (owner's pick "B · Thanh hạn mức"), first in
   0.2.2-rc.1.20261106.4; Peto Web's half (`steps_reset_at`, `?settings=agent`) is deployed (Peto-Web `8c5fb97`).
5. Benchmark runner in agent-cli/evals.

## Peto changes to upstream files

- `CLAUDE.md`: upstream symlink to `AGENTS.md`, replaced by a file importing `AGENTS.md` and this file.
- Welcome screen, direction A "as upstream" (owner's pick of three mockups, 2026-11-04): layout unchanged.
  - `apps/desktop/renderer/assets/welcome-brand.svg`: Peto logo (`Peto-Web/frontend/public/docs-assets/logo.webp`,
    embedded PNG), "Peto" in Montserrat Medium from `packages/client/ui-theme` as paths, and an outlined AGENT chip.
    Same 472 × 40 size and colour variables as upstream's file.
  - `apps/desktop/src/locale.ts`, all eight languages: `welcomeTitle`, `welcomeBrand`, `welcomeTaglineBrand` are
    "Peto Agent"; `welcomeDescription` is "Your projects. Peto does the work." and its translations.
  - `apps/desktop/tests/expected/welcome/*`: updated to that copy.
  - "Sign in" now signs in to Peto (stage 4) and keeps its upstream label; the API key page still describes DeepSeek
    keys, which is what it saves. The product name elsewhere (menus, tray, installer, About) is under "App name".
- Peto sign-in (stage 4):
  - `packages/bundle/base/cordis.patch.yml`: the `deepseek-account` entry mounts `@deepseek-ai/dsh-peto-account`
    instead of `@deepseek-ai/dsh-deepseek-account-platform`; new `llm-peto-account` entry; `agent-default-model` is
    `peto/peto` instead of `deepseek-official/deepseek-flash`. `packages/bundle/base/package.json` lists both packages.
  - `packages/llm/llm-pi-ai/src/index.ts` also exports `resolveProfiles`, `authContextFrom` and `credentialStoreFrom`;
    its `adapter.spec.ts` "keeps adapter helpers off the package root" now expects `resolveProfiles` on the root.
  - `packages/llm/llm-pi-ai/src/adapter.ts` (2026-11-22): `PiAiAdapterOptions.fetch`, passed to pi-ai's `fetch` option.
    `llm-peto-account` sets it to `gzipRequests()` (`src/compress.ts`): a model request body of 16 KiB or more is sent
    with `Content-Encoding: gzip`. On 2026-11-22 three uploads of a long session (about 120,000 tokens each) were cut
    off between the app and Cloudflare while small requests went through; compressed, an upload takes a fraction of the
    time. Peto Web's agent endpoints read gzip bodies from the same day, so Peto Web must be deployed before a ph build
    that compresses: an older Peto Web answers a compressed body with 400.
  - `llm-peto-account` caps each request image at 256 KiB (`requestImageMaxBytes`, 2026-12-14; pi-ai's own cap is
    768 KiB). Computer Use keeps adding window screenshots and every step resends them all; a Spotify window went from
    705 KB to 199 KB at full size. Busy full-screen images, such as games, are also shrunk by up to 14%, and large
    photos by up to 37%. Computer Use maps click coordinates from the image it sends, so they stay correct. Peto Web
    turns the resulting WebP into JPEG for Grok.
  - `tsconfig.base.json` (regenerated aliases), `tsconfig.host.json` (two references) and `pnpm-lock.yaml` (two
    workspace importers, no new external packages).
- Allow for the rest of the session (2026-12-15, for the app and the `peto` CLI). Upstream only had one-shot approvals; the
  owner's sessions held 202 sandbox prompts, about 70 of them for files in two project folders outside the workspace and
  22 for one repeated copy command.
  - `packages/interaction/user-approval`: a request may carry `sessionGrant` (`scope` for the prompt, opaque `keys`), and
    an answerer may return `allowed-session`. Callers still get `allowed-once`. Grants stay in memory, per session, and a
    policy change clears them; `approval/decided` records `sessionGrant: created | used`.
  - `packages/sandbox/sandbox/src/escalation.ts` binds the keys to the mode step. `packages/shell/shell/src/session-grant.ts`
    decides what a command may offer: any arguments for a fixed list of build and test programs (`pytest`, `dotnet build`,
    `npm run <script>`…), otherwise the exact command. It rejects whatever it does not recognise, so keep new programs to
    ones that are safe with any arguments. `packages/fs/tool-fs/src/session-grant.ts` offers the folder of the edited file,
    never the home folder or a drive root. `plugin_manager`, PTC programs, `apply_patch` and exec-host calls ask every time.
  - `packages/client/ui-approval`: the existing remember checkbox, with copy naming the scope in eight languages.
- Undo file edits (2026-12-15): `packages/deliverables/workspace-changes` already copied files around every file-tool edit;
  `src/undo.ts` and two service methods return finished turns to those copies, and `ui-deliverables` serves them at
  `/api/changes.undo` (GET lists, POST undoes). The `peto` CLI calls it for `/undo`; the app has no button yet. A file the
  user changed since is left alone, shell changes are never touched, and nothing can be undone after the engine restarts.
  Both features share the persistence record `2026-12-15-approval-session-grant-and-undo-notice`. When upstream adds a
  record for the same roots, two records claim one predecessor and the check fails: remove Peto's four files and create
  the record again with the same id and prose (`scripts/persistence-changes.ts --record`), so it follows upstream's newest
  (done for 0.4.0-rc.1).
- Stopping commands under the Microsoft Store `pwsh` (2026-12-22; found with the `peto` CLI, upstream has the same bug).
  Windows starts a packaged program outside its creator's Job and its children leave every Job, so a stopped server kept
  its port. New `packages/subprocess/subprocess-local/src/windows-escaped.ts`, used by `spawn-runner.ts`, ends those
  processes with the Job. It must keep sparing an unpackaged process that broke away explicitly: the shared Computer Use
  service does that. The process-creation policy that would keep the children in the Job was measured and rejected,
  because every program the agent starts would then carry PowerShell's package identity. Remaining gap: an engine that is
  killed or crashes leaves those programs running, because Node ends the runner with it; a normal quit does not. `vitest.config.ts` gains one
  Windows-only coverage line.
- Lost sandbox temp directory (2026-12-22, same source): `packages/sandbox/sandbox-local/src/index.ts` gives a session a new
  private temp directory when something deleted the old one; before, every later command failed until a restart.
- Agent identity (2026-11-05; before it the agent answered "I'm lead … running in DeepSeek Harness"):
  - `packages/bundle/web-app/cordis.patch.yml`: the `system-prompt` row sets `includeHarnessIdentity: false` (drops
    the fixed "You are an AI agent powered by DeepSeek Harness." opener) and the Peto `personaPrefix`; the
    `standard`, `ptc` and `cordis` presets in `packages/bundle/web-app/presets/` carry the same persona: "You are
    Peto, a coding agent powered by the {{model}} model. Introduce yourself to users as Peto; an agent name given in
    the runtime context only identifies you to other agents." (`lead` stays the root agent's internal name, which
    sessions and subagent tools rely on.) `minimal` keeps its complete prompt, which names no product. Since the DSH
    0.2.2-rc.3 merge the Creator (`cordis`) preset adds "You help the user customize Peto Agent itself, which is built
    on DeepSeek Harness." where upstream says "… customize DeepSeek Harness itself."; `apps/web/tests/creator-persona.e2e.ts`,
    `apps/cli/tests/web-agent-presets.e2e.ts` and the `creator-persona` and `deepseek-chat-import` goldens follow.
  - `snapshots/web/*/system-prompt.expected.md` (eight goldens) and `apps/web/tests/replay-round-trip.e2e.ts` follow
    that text. New Peto test: `packages/bundle/web-app/tests/peto-identity.spec.ts`, which fails if a merge restores
    the upstream rows.
  - `packages/context/harness-dev-context/src/index.ts`: the current section and runtime-context text says "the Peto
    Agent Web GUI" and "the Peto Agent implementation checkout" (before it the agent called the app "your DeepSeek
    Harness workspace"). `LEGACY_SOURCE` and `LEGACY_WEB_SURFACE` stay upstream's frozen text: they only recognise
    paragraphs that Sessions from earlier releases already admitted. Its tests and README quotes follow, as do
    `packages/bundle/web-app/src/index.ts` (the `DSH_WEB_URL` description), the web test scaffold's normaliser,
    `replay-round-trip`, `smoke-real`, `web-runtime-context/web-surface-prompt.expected.md`,
    `snapshots/web/fresh-round-trip/web-context.expected.md`, the SDK absence checks (`snapshots/sdk/sdk.snapshot.ts`,
    `apps/cli/tests/profiles/sdk/keyless-smoke.e2e.ts`) and the recorded runtime-context sections in
    `snapshots/web/*/session*.v4.jsonl`. Those sessions differ from upstream's only in four phrases ("The runtime
    context names the … implementation checkout.", "through the … Web GUI whose URL", "Current … implementation
    checkout:", "Current … Web GUI URL:", with "Peto Agent" for "DeepSeek Harness"). On a merge that conflicts there,
    take upstream's file and replace those phrases again (done for rc.3; the replacement reproduced every earlier Peto
    session exactly).
  - A packaged app no longer tells the model that its source is at `…\app.asar\dsh\` (2026-12-24; found in `peto` 1.0.0,
    where the model searched that path and the user saw the error). `src/checkout-root.ts` in the same package detects
    the archive; the packaged text also drops the `dev:web` instructions and names both the app and the terminal client.
    A source checkout keeps the text above.
  - Not changed: the headless, SDK (without a preset) and ACP bundles keep upstream's persona and opener (they serve the `dsh` CLI and
    SDK, not the app).
  - Chat mode (DSH 0.3.0-rc.1 merge). Upstream's new `chat` preset says the assistant is DeepSeek, made by DeepSeek;
    `presets/chat.patch.yml` gives it a Peto prompt, and its description names Peto instead of DeepSeek's website
    (`ui-agent-preset` `locales.ts`). `packages/bundle/sdk-preset/presets` is generated from these presets
    (`gen-sdk-preset-patches`), so the SDK presets introduce Peto too.
  - Product questions (2026-12-12). Asked "bạn có bản CLI không?", Peto loaded `dsh-doc` first, spent 26 steps in the
    harness docs and sources, and offered `dsh` and DeepSeek's npm package without naming the `peto` CLI: nothing in the
    app told it about Peto's products. Two changes:
    - The persona (web-app `system-prompt` row and the standard, ptc and cordis presets) adds that the app is Peto
      Agent built on DeepSeek Harness, names the `peto` command with its install line, says `dsh` belongs to the
      harness, and sends other product, account and usage questions to https://peto.peagy.com/docs/ (its pages are
      readable without JavaScript).
    - `packages/preset/agent-preset/skills/dsh-doc/SKILL.md`: the description ends "Not for the peto CLI, Peto
      accounts, usage, or downloads." Every upstream trigger stays; three phrases are shorter because the skill
      catalog cuts descriptions at 500 characters (`tool-skill`, `catalogDescriptionMaxLength`) and upstream's
      already has 486. A longer text loses its last sentence, the one that withholds permission to change files;
      `tests/skills.spec.ts` checks the length and both sentences. The skill's body is unchanged.
    - Goldens follow by text replacement: the description in `snapshots/{web,session}/*/session*.v4.jsonl` and two
      `trajectory.expected.md`, the persona in ten `system-prompt.expected.md`. On a merge take upstream's files and
      replace both texts again.
- Secret files (2026-12-12). Upstream's sandbox confines writes only, so the agent read `.env` without asking and its
  content went to the model (reported by the CLI-plan session; upstream documents unrestricted reads as intended).
  - New package `packages/guard/secret-file-guard`, mounted by one row in `packages/bundle/base/cordis.patch.yml`: it
    turns a tool call that names a `.env`, key or credential file into an approval request on `tools/pre-execute`. No
    upstream source changed. It sits in the base bundle so the planned `peto` CLI gets it too.
  - The owner's Full access preset still runs without prompts; `headless`, with nobody to answer, refuses the call.
  - Other touched files: `packages/bundle/base/package.json`, `tsconfig.base.json`, `tsconfig.host.json`,
    `pnpm-lock.yaml`, the guard group READMEs and the `dsh-doc` package table.
  - Checked in `dsh web` against a fake Peto server: refusing a `pwsh`, `read` and `grep` call on a fake `.env` kept the
    key out of every model request, allowing one sent it, and an ordinary file did not ask. It is not a security
    boundary: a script that opens the file itself passes. Limits are in the package README.
- Sessions from the terminal (2026-12-13). The planned `peto` command runs its own engine on this home, and no Host event
  reaches the app, which read its Session list only on connect. `packages/api/session-controller/src/client/index.ts`
  now calls the existing `sessions.refresh()` when the window gains focus or becomes visible
  (`src/client/refresh-on-return.ts`, test in `client-apply.client.spec.ts`).
  - Checked with two built engines on one throwaway home: the second engine's Session was missing until a focus event,
    then listed without a loading flicker.
  - Such a Session appears under "Ungrouped": folder membership lives in `workspace.json`, which the CLI does not write.
  - Not changed: the app holds the write lock of every Session it opened until it quits (upstream's design).
- App name (stage 2, 2026-11-05). The app is "Peto Agent", as on the Welcome screen; "Built on DeepSeek Harness" is the
  About credit. Engine-level names stay upstream's: the `dsh` command and its help, the SDKs, package descriptions shown
  on the Plugins page, "DSH plugin" in Creator mode, docs and notes. The data locations do not stay upstream's (see
  "Separate data" below).
  - `packages/computer-use/cua-animations/src/locales.ts` (new in DSH 0.4.0-rc.1): the text beside a window that Computer Use
    operates says Peto Agent in all eight languages.
  - `apps/desktop/src/locale.ts`, eight languages: menus, tray, quit dialog, startup failure, update title. New
    `aboutCredit` ("Built on DeepSeek Harness" and translations) under the version in the Windows About dialog
    (`apps/desktop/src/main.ts`), and as the macOS About panel's copyright line; its `applicationName` is the localized
    product name.
  - `apps/desktop/scripts/electron-builder-config.mjs`: `productName` "Peto Agent" (executable `Peto Agent.exe`, macOS
    `Peto Agent.app` and install folder), the `dsh:` protocol name,
    the microphone usage text, and `extraMetadata.author`/`description` ("Peto", "Peto Agent, built on DeepSeek
    Harness"), which become the Windows company name, installer publisher and file description in place of DeepSeek's
    company (`tests/installer-packaging.spec.ts`). Hardcoded executable paths follow: `apps/desktop/cli/dsh`, `dsh.cmd`,
    `scripts/package-macos.ts`, `package-target.ts`, `smoke-packaged-runtime.ts`, `verify-retained-desktop.ts`,
    `development-app.ts`, `electron-builder.config.d.mts`. Artifact names (`deepseek-harness-<version>-…`) are
    unchanged: the upload, update-feed and version-discovery scripts match them, so they change with stage 3.
  - Leftover DeepSeek and "Harness" copy (2026-11-27), all eight languages: `ui-settings-account` `loginDescription`
    (sign-in dialog), `signedIn` and `signInDescription` name Peto instead of DeepSeek, and the package description
    (`package.json`, `locale/*.json`, regenerated `dsh-doc` `references/packages.md`) reads "Sign in to your Peto account
    and see today's Peto Agent steps"; `apps/desktop/src/locale.ts` `welcomeKeyDescription` ends in Peto Agent instead
    of Harness (the page still configures DeepSeek keys); `ui-shortcuts` names Peto Agent in its upgrade and restart
    advice (the es/fr/pt copy had translated "Harness" as a harness). Goldens follow: the account `tests/expected`
    files, `apps/desktop/tests/expected/welcome/en-api-key.expected.txt` and
    `apps/web/tests/expected/onboarding-deepseek-config/sign-in.expected.md`. Package READMEs keep the engine name.
  - Running indicator (2026-11-27, owner's pick): the running Chat status showed DeepSeek's animated whale tail
    (`RunningWhaleTail.tsx`, `running-whale@2x.png`). It now shows Peto Web's Tetris indicator in its self-playing
    form (`packages/client/ui-chat/src/client/chat/RunningPetoTetris.tsx`, `peto-tetris.ts`, ported from Peto Web
    `frontend/src/features/chat/indicator/tetrisMark.ts`): a 6×6 board in a 20px footprint (the whale had 14px), the
    light palette while the row's text color is dark, a still frame under reduced motion and the text color only
    under forced colors. `RunningStatus.tsx` changes one import; upstream's whale files stay, unused, to keep merges
    simple. `tests/chat-view.client.spec.tsx` and `apps/web/tests/reasoning-preview.e2e.ts` check the board instead of
    the whale; new `tests/running-peto-tetris.client.spec.tsx`.
    Follows Peto Web's 2026-12-11 Tetris fix: each frame clears the whole rounded canvas in device pixels and draws at
    the rounded scale (clearing only the CSS box left a dashed white line at the right and bottom edges at 125% or
    137.5%), and a lost game fades its pieces out over 0.6 s instead of flashing the whole board like a row clear. The
    spec steps the bot with a seeded random and checks the clears at 137.5%.
    Since 2026-12-12 a hidden board (no size, for example behind another Session) draws nothing: before, its negative
    corner radius threw and the board stayed frozen after it showed again.
  - Home headline and running text (2026-12-12, owner's pick). DeepSeek's slogan "Into the Unknown" / "探索未至之境" and
    "Deep diving" / "深度求索中" (the company's Chinese name) are gone in all eight languages.
    - The blank home greets by the computer's clock with the Peto account name: "Good evening, Peargy", "Still up,
      Peargy?" from midnight to 5, no name when signed out or while the profile loads
      (`packages/client/ui-settings-account/src/client/PetoGreeting.tsx`, copy in `locales/peto.ts`). Since the DSH
      0.4.0-rc.1 merge upstream has its own `conversation.hero.headline` slot (Peto's identical one is gone) and its own
      `account-greeting` layer, `HeroGreeting.tsx`, which greets three times in ten. `ui-settings-account` registers
      `PetoGreeting` under that id instead, also without a signed-in account; upstream's file and its test stay, unmounted.
      `hero.headline`, shown without a layer, is "What are we working on today?".
    - The running line reads "Thinking for 12s ···" (`ui-chat` `locale.ts`; keys unchanged) in the neutral secondary
      label color instead of DeepSeek's blue (`ChatView.module.css`).
    - Web e2e tests wait for `HOME_GREETING` from `apps/web/tests/scaffold.ts`, and its ARIA normaliser writes
      `{{greeting}}`, because the text follows the clock. `hmr-live.e2e.ts` edits `hero.preview` instead. On a merge
      take upstream's goldens and replace the two texts again.
  - First-run onboarding art (2026-11-27, owner approved): the eight `packages/client/ui-settings-account/src/client/
    assets/onboarding-{welcome,recharge}[-zh][-dark].webp` showed DeepSeek's whale, "deepseek HARNESS", a DeepSeek
    model and a DeepSeek wallet with Top up. They are redrawn as Peto scenes (Peto mark and "Peto Agent", model "Peto
    Low", account "Peto", the steps card with "196 of 200 steps left today" and Peto, 6 Luna and Haiku 5.5 chips,
    neutral sample sessions), from HTML rendered by Chromium at the originals' sizes with transparent backgrounds.
    The file names stay upstream's, so `OnboardingWelcomeStep.tsx` and `OnboardingCreditStep.tsx` are unchanged. On a
    merge that changes these images, keep Peto's.
  - Installer: `apps/desktop/installer/locales/*.json` (eight) and `extract-report.h`; since the DSH 0.2.2-rc.3 merge
    also the update status window's title and caption, hardcoded as "DeepSeek Harness" in `restart-banner.h` and
    `restart-status.h`.
- Release branding (2026-11-06). Upstream builds unsigned packages with the local client profile ("DSH Local Build"
  label, version and commit badge, window title) so a test artifact never passes for a release. Every Peto release is
  unsigned, so `apps/desktop/scripts/package-target.ts` builds the official profile in every mode, and
  `pack-local-packages.ts` (which stages the unsigned build's packages) requires it: the sidebar shows
  the mark with "Peto Agent" and the window is titled "Peto Agent" (`tests/package-target-stages.spec.ts`,
  `tests/pack-local-packages.spec.ts`). The
  official profile changes only that branding (`ui-brand-peto`, `ui-layout`, `ui-sidebar`); local Web and
  `dev:desktop` builds keep the local label. `apps/desktop/packaging/README.md` still describes upstream.
- Separate data (2026-11-06). The first release shared everything with an installed DeepSeek Harness: Electron
  derives userData from the manifest `name`, not `productName`, so both apps used `%APPDATA%\@deepseek-ai\dsh-desktop`,
  whose Chromium single-instance lock made launching one app focus the other, and whose removal by Peto's uninstaller
  would delete DeepSeek Harness's data. Both also used the Harness home `~/.dsh`.
  - `electron-builder-config.mjs`: `extraMetadata.name` `peto-agent`, so userData, the single-instance lock, the updater
    cache and the uninstaller's cleanup target are `%APPDATA%\peto-agent` and Peto's own.
  - `apps/desktop/src/peto-home.ts`, applied by `peto-home-apply.ts` as the first import of `main.ts`: `DSH_HOME`
    defaults to `~/.peto-agent` (an explicit `DSH_HOME` still wins), inherited by the Host. `apps/desktop/cli/dsh` and
    `dsh.cmd` set the same default for the command-line launcher. Tests: `tests/peto-home.spec.ts`,
    `tests/cli-launcher.spec.ts`. Development runs keep their own `DSH_HOME` and `--user-data-dir`.
  - Default workspace folder (2026-12-01): `packages/api/workspace-controller/src/default-directory.ts` puts the
    first-use workspace in `<Documents>/peto-agent/default-workspace` instead of `<Documents>/deepseek-harness/…`
    (the owner saw Peto's terminal open in a `deepseek-harness` folder). Tests in that package and
    `apps/web/tests/default-workspace.e2e.ts` follow; the package README pair names the new folder. An existing default
    workspace is never moved, so installs that already made one keep `deepseek-harness`.
  - Nothing is migrated: data Peto Agent wrote to `~/.dsh` before this change stays there, so a first launch asks to
    sign in again. The `dsh://` scheme stays shared; it only focuses the window (`dsh://open`), and the app installed
    or launched last answers it.
  - Client copy: `packages/client/ui-settings-account` (account page and first-run onboarding), `ui-plugin-manager`
    (install warning), `ui-sidebar-documentpreview` (Office preview notice), `packages/computer-use/cua` (approval
    notice). The onboarding credit step and the account page are Peto's now ("Account card" below).
  - `packages/client/ui-settings-models`: the first-run "Preview Notice" was DeepSeek's own letter; it is rewritten as
    Peto's notice ("Peto Agent is still in preview … built on DeepSeek Harness …") in all eight languages.
  - Local builds: `brand.localBuild` in `packages/client/locale` is "Peto Local Build" (sidebar and window title of
    `dev:desktop`); `apps/web/index.html`, `apps/web/vite.config.ts` and `apps/web/public/manifest.webmanifest` follow.
    The official build profile's title (`scripts/client-build-environment.ts`) is "Peto Agent"; its sidebar shows the
    Peto mark and name ("Brand mark").
  - The page shown while plugins load (`packages/client/web/src/boot-page.ts`) and Remote's sign-in page
    (`packages/client/remote-connection/src/login-locales.ts`) say "Peto Agent" instead of "HARNESS" (2026-12-27).
  - Tests and goldens updated with the copy: `apps/desktop/tests/**`, `apps/web/tests/expected/**`,
    `WELCOME_NOTICE_COPY` in `apps/web/tests/scaffold.ts`, the onboarding/plugin/manifest web tests and the client
    package tests that pin it.
  - Verification on Windows (2026-11-05): web snapshots were not re-recorded, since upstream records them on
    Linux/macOS and many already replay differently here (no `bash` tool, local skills). Sixteen representative web
    test files were run before and after the change: no new failure, and the onboarding, plugin-install, manifest and
    Preview Notice goldens pass with the new copy. The SDK snapshot lane (`snapshots/sdk`) fails on this machine before
    its runtime-context checks (its replay does not intercept the DeepSeek request), so its absence checks were not run.
- Account card (stage 4, 2026-11-06; the owner picked "B · Thanh hạn mức" of three mockups,
  https://claude.ai/artifact/4XMy3XBePSop8KJUthSj1g). Peto accounts are metered in daily Peto Agent steps, so the
  account surfaces show steps instead of DeepSeek wallets and top-up:
  - `packages/account/deepseek-account/src/types.ts` (shared types, additive): `AccountLinks.manageUrl` (present
    only on Peto accounts; the UI keys its Peto layout on it), `AccountSteps`/`AccountStepCost`, and optional
    `steps` on the ready balance. No new Remote method: steps travel as the balance.
  - `packages/credentials/peto-account`: `getBalance` reads `/api/agent/me` (`steps_used`, `steps_limit`,
    `steps_reset_at`, `tokens_used`, `models[].label/step_cost`); profile and balance of one refresh share one request.
    A failed or unusable answer is a failed balance; a 401 expires the credential as before. `manageUrl` is
    `<server>/?settings=agent`, which Peto Web opens at Settings → Peto Agent (Peto-Web change of 2026-11-06, as is
    `steps_reset_at`; older servers omit it and the card shows no reset time).
  - `packages/client/ui-settings-account`: `PetoSteps.tsx` (+ `.module.css`, `peto-steps.ts`) replaces the balance card:
    steps left with a meter, reset time in the viewer's zone, today's tokens, steps per request for each model, a note
    that high effort and above counts double (Peto Web's `STEP_COST`), and "Manage on Peto Web". Low (≤10% left) and
    out states use the theme's warn and error colours; the fill is the label colour (the mockup's rose is not a theme
    token). The identity line reads "Peto account · signed in on this computer" and its link "Peto Web"; the signed-out
    page invites a Peto Web sign-in instead of an API key. `AccountQuotaNotice.tsx` shows "No steps left today" with
    the reset time and no top-up; `OnboardingCreditStep.tsx`/`DesktopOnboarding.tsx` explain daily steps without the
    recharge art, and Skip there asks the ordinary skip question. Copy: `locales/peto.ts`, eight languages, spread into
    `locales.ts`.
  - `packages/llm/llm-peto-account`: the gateway's `insufficient_quota` arrives from pi-ai as `QUOTA`; the adapter
    recodes it as `ACCOUNT_QUOTA` (on both `stream` and `prepareCall().stream`), like DeepSeek's account route, so the
    account notice owns it. Before this, running out showed only the generic "Request quota exhausted." toast.
  - Usage limits (2026-12-10, for Peto Web's `usage-limits` branch): the gateway also answers a used-up 5-hour
    session, week or shared cap with 429 `insufficient_quota`, `x-should-retry: false`, `Retry-After`, and `code`
    `usage_session`, `usage_week` or `usage_global` plus `resets_at` (Unix seconds); `message` is Vietnamese with the
    reset in Vietnam time. `parseUsageLimit` reads that body out of pi-ai's failure text and the adapter gives it
    `USAGE_LIMIT_CODE` (`PETO_USAGE_LIMIT`), not `ACCOUNT_QUOTA`, whose notice would name the daily steps. The code is
    in no retry or continuation set, and the chat's turn error row shows the message as written, plus the reset on the
    machine's clock when its zone is not UTC+7. `search.ts` tells the model not to retry a search on 429
    `insufficient_quota` and to relay the message; a busy gateway's 429 keeps the old wording. The usage bars read
    `/api/agent/me`'s `usage` block (next bullet).
  - Resends (2026-12-25). The gateway marks every error with `x-should-retry`, which pi-ai drops, so the default policy
    sent a refused 500, 502 or 504 five more times. `src/gateway-error.ts` copies a `false` into the error body, and the
    adapter recodes the failure as `PETO_NO_RESEND`. Every failure the gateway worded now shows its message instead of
    `peto API error (503): {…}` or, inside a stream, `server_error: …`; code and status stay. The new code is outside
    the default retry set; `session-controller/src/continuation.ts` lists it (marked `Peto:`), so the Continue action
    stays. A route set to mode `always` still resends everything. `search.ts` now sends a search again when the
    gateway answers `x-should-retry: true` (busy or a passing provider error, neither charged): three times at most,
    after `Retry-After` or 1, 2 and 4 seconds, stretched at random, inside the one 60-second deadline and only while a
    quarter of it would remain. A dropped connection is not resent, because the search may have run.
  - Usage card (2026-12-11, owner's pick "A mới" in https://claude.ai/artifact/JjfEJPW1765DUtJULJJTUb). Peto Web
    dropped the daily step cap the same day: Agent counts against the account's usage (a 5-hour session and a week,
    shared with Chat), and `/api/agent/me` answers `usage` instead of `steps_*`. The steps bullets above describe the
    card before this change:
    - `deepseek-account/src/types.ts`: `AccountSteps`/`AccountStepCost` became `AccountUsage`/`AccountUsageWindow`
      (plan, unlimited, session and week used percent with reset instants, week start, blocked scope and reset, today's
      tokens); the ready balance carries `usage` instead of `steps`.
    - `peto-account`: `protocol.usage` parses `/me`'s `usage` block (Unix seconds, `null` while a window has not
      started) and `usageOf` projects it; a server still answering `steps_*` is a failed balance. Links: `usageUrl`
      `?settings=muc-dung`, `manageUrl` `?settings=tai-khoan` (Peto Web moved its device list there).
    - `ui-settings-account`: `PetoUsage.tsx` (+ `.module.css`, `peto-usage.ts`) replaces `PetoSteps`: a Usage card
      with the plan chip, "Current session" and "This week" bars (reset in the viewer's zone, "Starts with your next
      request" before a window starts, a "now" mark on the week bar, warn colour from 80%, error at 100%), the block
      reason, an owner line without bars, today's Agent tokens and "Usage on Peto Web"; then a Devices card with "Manage
      devices". `AccountQuotaNotice` says "Usage limit reached" with the block's reset and links the usage page;
      onboarding explains the shared usage. Copy in `locales/peto.ts`, eight languages.
    - The onboarding art (`onboarding-*.webp`) still draws the old steps card; redraw it with the next art change.
  - Tests: `peto-account/tests/account.spec.ts` (shared read, unstarted windows, blocks, owners, older servers,
    failures), `llm-peto-account` provider spec (quota recoding), `ui-settings-account/tests/peto.client.spec.tsx`
    (usage card states, quota notice, onboarding, helpers). Lint fix in passing: `peto-account` `startSignIn` re-checks `closed` after an await (disable comment).
- Web search (2026-11-06; the owner asked for it "as close to DeepSeek as possible"). DeepSeek Harness only shipped
  DeepSeek's providers (Search API, or a Messages call with native search), which need a DeepSeek sign-in or
  `DEEPSEEK_API_KEY`, so with a Peto account `web_search` was hidden and Peto could only open a URL it was given.
  - `packages/llm/llm-peto-account/src/search.ts`: provider `peto` ("Peto", eight-language picker description),
    registered from the route's `apply` through `ctx.inject(['web'])` with the seam's types restated structurally, so
    the package gains no dependency and the lockfile is unchanged. `ready()` is "a Peto token is stored"; `search()`
    posts `{query, count ≤ 10, need_content: false, ori_question}` (the triggering prompt, whitespace collapsed, 128 code
    points, as DeepSeek's provider sends it) with the device token to `<gateway>/search`, maps the reply exactly as
    `mapSearchResponse` maps the DeepSeek Search API (`results[]` url/title/snippet/summary/date), and on 401 rejects
    the token. Config `searchTimeoutMs` (60 s, as tool-web).
  - `packages/bundle/base/cordis.patch.yml`: the `web` row selects `searchProvider: peto`. The DeepSeek providers stay
    registered and selectable on Plugins → Web search and fetch, where Peto is listed after them and shows no settings
    or DeepSeek guide link. `base.spec.ts` and `apps/web/tests/plugin-config.e2e.ts` ("selects search and fetch
    providers…": Peto default, DeepSeek now saved as an override, choosing Peto clears it) follow.
  - Peto Web side (Peto-Web `ai/web_lookup.py`, `POST /api/agent/v1/search`, deployed in `9f7fd98`): one Grok call at low effort with
    `web_search` forced, returning only pages the search itself returned (`action.sources`, `url_citation`); Grok
    writes the summary and date, the snippet is the summary cut to 200 characters. One step per search, refunded on
    failure; `PETO_AGENT_WEB_SEARCH=false` turns it off (503).
  - Checked: provider tests (`tests/search.spec.ts`), the settings e2e (passes; four other tests in that file fail on
    this machine over the command-timeout default and a community-bundle golden, unrelated and not compared with the
    previous build), and a real run of the source Web build against a mock Peto Web whose scripted model called
    `web_search`: the search card listed the results with title, snippet and date. First in 0.2.2-rc.1.20261106.5;
    real Grok searches are untested until the owner tries that build.
- Brand mark (stage 2, 2026-11-05; the owner picked "A. Đặc" of three monochrome mockups): new package
  `packages/client/ui-brand-peto` (`@deepseek-ai/dsh-client-ui-brand-peto`) fills `sidebar.brand.mark` (expanded
  sidebar and collapsed rail) and `conversation.hero.brand.mark` with the Welcome logo traced into one solid
  `currentColor` silhouette, so it follows the theme like the whale; `official` builds also get "Peto Agent" in
  `sidebar.brand.name`. `packages/bundle/web-app/cordis.patch.yml` and `package.json` mount it instead of
  `ui-brand-official`, which also drops the click-triggered home whale. Registered in `tsconfig.base.json`,
  `tsconfig.client.json`, `scripts/verify-package-readme-model-experience.ts`, `pnpm-lock.yaml` and the generated
  `packages/extensions/cordis-client-runner/src/client/slot-catalog.ts`.
- App icons (stage 2, 2026-11-05; the owner picked "A. Nền trắng · logo đặc" of three mockups): upstream's tile,
  gradients, shadows and dark glyph gradient stay; only the whale path is replaced by the Peto mark (centred at
  (556, 566), 760 units wide, in the shared 1024 tile space).
  - `apps/desktop/resources/icon-windows.svg`, `icon-macos.svg`, `icon.svg` carry the traced mark with its hair
    highlights; their PNGs (`icon-windows.png` 1024, `icon-macos.png` 1024, `icon.png` 1104) are rendered from them
    with sharp at 1:1.
  - New `apps/desktop/resources/tray-windows.svg`: the Windows tile with the simplified in-app mark, which stays crisp
    at 16–64 px. `apps/desktop/scripts/render-tray-icon.ts` reads it instead of `icon-windows.svg` (one line);
    `tray-windows.ico` is its output (`pnpm run render:tray-icon` in `apps/desktop`).
  - Web: `apps/web/public/favicon.svg` and `favicon-dark.svg` are the simplified mark (black and white, as upstream);
    `icon-192.png`, `icon-512.png`, `icon-maskable-512.png` and `apple-touch-icon.png` come from upstream's own
    `apps/web/scripts/render-app-icons.ts` over the new `icon.svg`.
  - Installer: `apps/desktop/installer/assets/brand*.png` (light and dark, 1x and 2x) show the mark on the light disc
    above the Welcome lockup ("Peto" and the AGENT chip from `welcome-brand.svg`, scaled 1.25) instead of "deepseek
    HARNESS"; `uninstaller-sidebar.png` shows the tile. These and the desktop PNGs were rendered with sharp from
    SVG built on the same tile defs; no script for them is committed, so redo them the same way if the mark changes.
  - Checked: tray-icon, installer-packaging, main-startup and tray specs, the Web `app-icons` spec and
    `pwa-manifest.e2e.ts` (maskable safe circle) pass. The NSIS installer itself was not built.
- Auto-update (2026-11-07): `apps/desktop/scripts/electron-builder-config.mjs` takes the unsigned build's feed from
  `peto-update-feed.mjs` instead of none ("Auto-update" above).
- DeepSeek services cut (stage 3, 2026-11-05):
  - `packages/bundle/base/cordis.patch.yml`: `session-telemetry-otel` is `disabled: true`. In `FEEDBACK_ONLY` mode it
    sent the Session log prefix behind each Like/Dislike or `/feedback` to `dsh-otel-collector.deepseeksvc.com`.
    Ratings still record in the local Session log. `packages/client/ui-message-feedback` (eight languages): the
    dialog hint no longer promises to send the conversation log ("Your rating and notes are saved with this
    conversation and are not sent anywhere."); its client spec and `message-feedback.e2e.ts` follow. Revisit that line
    if telemetry is ever pointed at a Peto collector.
  - `packages/bundle/web-app/cordis.patch.yml`: `desktop-product-telemetry` and `product-analytics` are `disabled: true`
    in every profile (upstream enabled them for `desktop`; their exporter's only destination is the same collector).
    Electron treats the missing analytics policy as disabled. `ui-settings-account` gets `contactFormUrl: ''`.
  - `packages/client/ui-settings-account`: `contactFormUrl` also accepts `''`, which leaves `contactUs` undefined and
    the account menu without Feedback (`contact-config.ts`, `client/index.ts`, `AccountSection.tsx`,
    `AccountMenu.tsx`, both READMEs). The upstream default is still the Feishu form.
  - Tests: `packages/bundle/base/tests/base.spec.ts` expects the telemetry row disabled;
    `packages/bundle/web-app/tests/product-analytics.spec.ts` now checks both rows stay off in `desktop` and `web`;
    new `packages/bundle/web-app/tests/peto-privacy.spec.ts` pins all three switches; `apps/web/tests/scaffold.ts`
    enables the telemetry row when a scenario brings its own loopback collector, so `feedback-release.e2e.ts` still
    exercises the pipeline; new empty-URL cases in the account `apply`, `account` and `contact-url` specs.
  - Checked at runtime: `dsh web` with a throwaway home and an outbound-connection logger, browsing the UI, the
    account menu and Settings, contacted only `127.0.0.1`. The Desktop profile itself was not launched.
