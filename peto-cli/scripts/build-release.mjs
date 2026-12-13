/**
 * Builds the files of one release from an unpacked desktop build.
 *
 * node scripts/build-release.mjs <win-unpacked> [output folder]
 *
 * Writes `dist/<version>/` with the program, the engine archive and `peto-cli.json`, which Peto Web reads. The version is
 * the one in `crates/peto/Cargo.toml`. Nothing is uploaded.
 */
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { copyFileSync, createReadStream, existsSync, mkdirSync, readFileSync, readdirSync, renameSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { basename, dirname, join, resolve } from 'node:path'
import { pipeline } from 'node:stream/promises'
import { fileURLToPath } from 'node:url'

const workspace = fileURLToPath(new URL('../', import.meta.url))
const source = process.argv[2]
if (source === undefined) throw new Error('usage: build-release.mjs <win-unpacked> [output folder]')
const version = /^version = "(.+)"$/m.exec(readFileSync(join(workspace, 'crates/peto/Cargo.toml'), 'utf8'))[1]
const dist = resolve(process.argv[3] ?? join(workspace, 'dist'))
const output = join(dist, version)
const run = (command, args, env = {}) => execFileSync(command, args, { cwd: workspace, stdio: 'inherit', env: { ...process.env, ...env } })
const cargo = join(process.env.USERPROFILE, '.cargo/bin/cargo.exe')

/** Licence texts of every crate in the program, one copy of each text. */
function notices() {
  const metadata = JSON.parse(execFileSync(cargo, ['metadata', '--format-version', '1', '--locked', '--filter-platform', 'x86_64-pc-windows-msvc'], { cwd: workspace, maxBuffer: 1 << 28 }))
  const packages = new Map(metadata.packages.map(item => [item.id, item]))
  const nodes = new Map(metadata.resolve.nodes.map(node => [node.id, node]))
  const used = new Set()
  const visit = id => {
    if (used.has(id)) return
    used.add(id)
    for (const dependency of nodes.get(id).deps) {
      if (dependency.dep_kinds.some(({ kind }) => kind === null)) visit(dependency.pkg)
    }
  }
  visit(metadata.packages.find(item => item.name === 'peto').id)
  const texts = new Map()
  const listed = []
  for (const item of [...used].map(id => packages.get(id)).sort((a, b) => (a.name < b.name ? -1 : 1))) {
    if (item.name === 'peto') continue
    const folder = dirname(item.manifest_path)
    const files = readdirSync(folder).filter(name => /^(licen[cs]e|notice|copying|unlicense)/i.test(name) && statSync(join(folder, name)).isFile())
    if (files.length === 0 && item.license === null) throw new Error(`${item.name} names no licence`)
    listed.push(`${item.name} ${item.version} (${item.license ?? 'see its text'})${item.repository ? ` ${item.repository}` : ''}`)
    for (const name of files) {
      const text = readFileSync(join(folder, name), 'utf8').replaceAll('\r\n', '\n').trim()
      texts.set(text, [...texts.get(text) ?? [], `${item.name}/${name}`])
    }
  }
  const acknowledged = execFileSync(cargo, ['run', '--release', '--quiet', '-p', 'pack', '--', '--syntaxes'], { cwd: workspace, encoding: 'utf8', maxBuffer: 1 << 26 })
  return [
    'peto uses the crates below. The engine it installs carries its own notices.', '', ...listed,
    ...[...texts].flatMap(([text, from]) => ['', '='.repeat(80), from.join(', '), '', text]),
    '', '='.repeat(80), 'Syntax definitions for code colours (from bat)', '', acknowledged.trim(), '',
  ].join('\n')
}

async function describe(path) {
  const hash = createHash('sha256')
  await pipeline(createReadStream(path), hash)
  return { url: basename(path), size: statSync(path).size, sha256: hash.digest('hex') }
}

const work = join(dist, 'work')
mkdirSync(work, { recursive: true })
const folder = join(work, 'engine')
run(process.execPath, [join(workspace, 'scripts/pack-engine.mjs'), source, folder])
const { id, commit } = JSON.parse(readFileSync(join(folder, 'engine.json'), 'utf8'))

// The same engine gives the same bytes, so an archive made before is the one to ship again.
const archive = join(work, `peto-engine-${id}-win-x64.tar.zst`)
if (!existsSync(archive)) {
  run(cargo, ['run', '--release', '--quiet', '-p', 'pack', '--', folder, `${archive}.partial`])
  renameSync(`${archive}.partial`, archive)
}

const notice = join(work, 'notices.txt')
writeFileSync(notice, notices())
run(cargo, ['build', '--release', '--locked', '-p', 'peto'], { PETO_ENGINE_ID: id, PETO_NOTICES: notice })

rmSync(output, { recursive: true, force: true })
mkdirSync(output, { recursive: true })
const program = join(output, `peto-${version}-win-x64.exe`)
copyFileSync(join(workspace, 'target/release/peto.exe'), program)
copyFileSync(archive, join(output, basename(archive)))
const manifest = { version, commit, peto: await describe(program), engine: { id, ...await describe(join(output, basename(archive))) } }
writeFileSync(join(output, 'peto-cli.json'), `${JSON.stringify(manifest, null, 2)}\n`)
for (const name of readdirSync(output)) console.log(`${(statSync(join(output, name)).size / 1e6).toFixed(1).padStart(8)} MB  ${name}`)
