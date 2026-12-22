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

const directory = resolveProfileDir('desktop')
// Idempotent: a profile the app already made keeps its plugins and settings.
initProfile(directory, PROFILE_TEMPLATES.web.bundles)
const profile = loadProfileDirectory('peto', directory, anchor)
reportSkippedBundles('peto', profile)
// Computer Use is on by default in the app. Its questions expire after 30 seconds and only the app shows the countdown, so
// the terminal leaves it out. The overlay covers this process only: the app's own switch keeps its value.
const overlay = join(dirname(fileURLToPath(import.meta.url)), 'engine-patch.yml')
writeFileSync(overlay, '- id: ui-cua\n  disabled: true\n- id: cua-runtime\n  disabled: true\n')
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

// The token provider adds its launch token to the entry URLs the web server collects, as for the browser window.
const entries = []
ctx.emit(ctx.webServer, 'webserver/entry-url', `${ctx.webServer.protocol}//127.0.0.1:${String(ctx.webServer.port)}`, entries)
const url = entries.find(entry => new URL(entry.url).searchParams.get('token'))?.url
if (url === undefined) throw new Error('the engine offers no entry URL with a launch token')
process.stdout.write(`\nPETO_ENGINE ${JSON.stringify({ url, version: require(anchor).version })}\n`)
