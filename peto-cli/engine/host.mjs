/**
 * Boots the Peto Agent engine for the terminal client: the same `desktop` profile the app uses, over a loopback listener.
 * argv: <path of @deepseek-ai/dsh/package.json>. Prints one `PETO_ENGINE {json}` line when ready. Each stdin line is a JSON
 * array of the session ids that windows have open; end of stdin stops the engine.
 */
import { writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { dirname, join } from 'node:path'
import { createInterface } from 'node:readline'
import { fileURLToPath, pathToFileURL } from 'node:url'

const anchor = process.argv[2]
const require = createRequire(anchor)
const load = specifier => import(pathToFileURL(require.resolve(specifier)).href)
const { initProfile, loadLayeredEnv, loadProfileDirectory, reportSkippedBundles, resolveProfileDir } = await load('@deepseek-ai/dsh-app-boot')
const { PROFILE_TEMPLATES } = await load('@deepseek-ai/dsh-official-bundles')
const { runProfile } = await import(pathToFileURL(join(dirname(anchor), 'lib/profile-boot.js')).href)

// The engine keeps a session's write lock until its agent is disposed, and the session API has no way to ask for that. The
// app could not continue a session for as long as this engine runs, so the disposers are collected here.
const { AgentRegistry } = await load('@deepseek-ai/dsh-agent')
const handles = new Map()
for (const name of ['create', 'resume', 'createFromData']) {
  const original = AgentRegistry.prototype[name]
  AgentRegistry.prototype[name] = async function (...args) {
    const handle = await original.apply(this, args)
    handles.set(handle.agent.id, handle)
    return handle
  }
}

/** What the model must know about this client to answer questions about it without searching. */
const TERMINAL = `The user is talking to you in the terminal client of Peto Agent: the \`peto\` command, in a terminal window. This is not the desktop app and not a web page.

Answer questions about using this client from the list below, at once and without tools. The user types these commands into the prompt; you cannot run them, and you cannot see the user's account or remaining usage.
- /usage shows how much of the 5-hour session and the week is used. The allowance is shared with Peto's web chat and the desktop app.
- /model changes the model and /effort the reasoning effort, for example \`/model haiku cao\`.
- /resume reopens an earlier conversation, including the desktop app's. \`peto --resume\` does the same from the shell. /new starts a new one, /rename names it, /fork copies it. /app continues it in the desktop app.
- /permission chooses read only (Chỉ đọc), inside the project (Trong dự án: asks before going outside), or full access (Toàn quyền). Asking less often means full access, which also removes the protection.
- /rewind, or Esc twice while you are idle, goes back before an earlier message. /undo puts files back as they were before a message.
- Alt+V pastes an image from the clipboard, and dropping an image file on the window attaches it. @ mentions a file. Shift+Enter or Ctrl+J starts a new line. Ctrl+O shows all output. Esc twice stops you while you work.
- /plan plans before changing anything, /review checks changes, /diff shows uncommitted changes, /btw asks something aside, /compact shortens a long conversation, /context shows how full it is.
- /mcp manages MCP servers, /skills lists skills, /connect stores the user's own API keys, /ps lists background commands, /init and /remember write AGENTS.md.
- /copy copies the last answer, /export saves the conversation, /editor writes the message in an editor, /doctor checks the installation, /login and /logout handle the account, /help lists everything, /exit leaves.
- /update, or \`peto update\` in the shell, installs the newest version.
- Colours follow the terminal's background. Setting the environment variable PETO_THEME to light or dark before starting \`peto\` forces one.

For other questions about Peto, read the one page that fits: https://peto.peagy.com/docs/dieu-khoan/ (price and limits), https://peto.peagy.com/docs/quyen-rieng-tu/ (privacy), https://peto.peagy.com/docs/cai-agent/ (installing), https://peto.peagy.com/docs/peto-cu/ (the old Python version, \`peto-cu\`). Do not search the web, the installation or Peto's data folders for them. If the page does not say, tell the user so.`

const directory = resolveProfileDir('desktop')
// Idempotent: a profile the app already made keeps its plugins and settings.
initProfile(directory, PROFILE_TEMPLATES.web.bundles)
const profile = loadProfileDirectory('peto', directory, anchor)
reportSkippedBundles('peto', profile)
// Computer Use is on by default in the app. Its questions expire after 30 seconds and only the app shows the countdown, so
// the terminal leaves it out. `harness-dev-context` tells the model that it talks through the Web GUI of a source checkout;
// TERMINAL replaces it. The overlay covers this process only: the app's own switches keep their values.
const overlay = join(dirname(fileURLToPath(import.meta.url)), 'engine-patch.yml')
writeFileSync(overlay, '- id: ui-cua\n  disabled: true\n- id: cua-runtime\n  disabled: true\n- id: harness-dev-context\n  disabled: true\n')
const running = await runProfile({
  environment: loadLayeredEnv('peto'),
  profile: 'desktop',
  resolvedProfile: { profile, installAnchor: anchor },
  patchFiles: [overlay],
  args: ['--no-open', '--host', '127.0.0.1', '--port', '0'],
})

let stopping = false
const stop = async () => {
  if (stopping) return
  stopping = true
  await running.shutdown.shutdown(0)
  process.exit(0)
}
const { ctx } = running
// The app's section of the same name takes over when the app opens the session, and the other way round.
ctx.systemPrompt.section({
  name: 'app:web-surface',
  order: ctx.systemPrompt.getSectionOrder('WEB_SURFACE'),
  interpolate: false,
  text: TERMINAL,
})

/** A session with a running turn, background command or subagent keeps working after its window closed. */
const busy = id => ctx.agents.list().some(agent =>
  agent.status !== 'idle' && (agent.id === id || agent.session.header.parentSession === id))
  || (ctx.get('jobs')?.list(id) ?? []).some(job => job.status === 'running' || job.status === 'stopping')

let open = []
const left = new Set()
setInterval(() => {
  for (const id of left) {
    const handle = handles.get(id)
    if (handle !== undefined && ctx.agents.get(id) === handle.agent) {
      if (busy(id)) continue
      handle.dispose().catch(error => { console.error(error) })
    }
    left.delete(id)
    handles.delete(id)
  }
}, 300).unref()

createInterface({ input: process.stdin }).on('line', line => {
  const next = JSON.parse(line)
  for (const id of open) if (!next.includes(id)) left.add(id)
  for (const id of next) left.delete(id)
  open = next
}).on('close', stop)

// `session/fork` cannot mark a copy as a side conversation, and the engine carries no plugin for them. Without the mark,
// every /btw question would be listed as a session of its own, here and in the app.
ctx.connection.fetch.register({
  path: '/api/peto.side',
  methods: ['POST'],
  requestBody: 'buffered',
  fetch: async request => {
    const source = new URL(request.url).searchParams.get('sessionId') ?? ''
    try {
      return Response.json(await ctx.sessionController.forkSession(source, ({ header }) => {
        if (header.origin === 'subagent' || header.origin === 'side') throw new Error('a side question needs a main session')
        return { cut: { kind: 'latest-completed-turn' }, meta: { origin: 'side', parentSession: source } }
      }))
    } catch (error) {
      return Response.json({ code: error?.code ?? '', message: error?.message ?? String(error) }, { status: 409 })
    }
  },
})

// The token provider adds its launch token to the entry URLs the web server collects, as for the browser window.
const entries = []
ctx.emit(ctx.webServer, 'webserver/entry-url', `${ctx.webServer.protocol}//127.0.0.1:${String(ctx.webServer.port)}`, entries)
const url = entries.find(entry => new URL(entry.url).searchParams.get('token'))?.url
if (url === undefined) throw new Error('the engine offers no entry URL with a launch token')
process.stdout.write(`\nPETO_ENGINE ${JSON.stringify({ url, version: require(anchor).version })}\n`)
