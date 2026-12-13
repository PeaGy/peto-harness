/**
 * Makes the engine folder that `peto` ships from an unpacked desktop build: the same runtime and package tree without the
 * app's window, its bundled Python, LibreOffice and speech recognition.
 *
 * node scripts/pack-engine.mjs <win-unpacked> <output folder>
 *
 * The archive is rewritten file by file rather than extracted: unpacking twenty thousand files takes half a minute under
 * Windows Defender, and loose files double the engine's start time.
 */
import { createHash } from 'node:crypto'
import { closeSync, copyFileSync, cpSync, existsSync, mkdirSync, openSync, readFileSync, readSync, readdirSync, rmSync, statSync, writeFileSync, writeSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

/** What Electron needs to run as Node, and the licences of what it contains. */
const RUNTIME = ['Peto Agent.exe', 'ffmpeg.dll', 'icudtl.dat', 'snapshot_blob.bin', 'v8_context_snapshot.bin', 'LICENSE.electron.txt', 'LICENSES.chromium.html']
/** Only the package tree is kept of the app; `package.json` carries the commit it was built from. */
const ROOTS = new Set(['dsh', 'package.json'])
/** Paths inside `dsh` that no terminal session uses. Office conversion and dictation report themselves as unavailable. */
const DROPPED = [
  /^dsh\/desktop-runtime\.json$/,
  /^dsh\/node_modules\/@deepseek-ai\/libreoffice-kit-[^/]+\//,
  /^dsh\/node_modules\/sherpa-onnx-[^/]+-[^/]+\//,
  /\.d\.[cm]?ts(\.map)?$/,
  /\.(js|cjs|mjs|css)\.map$/,
]

const [source, output] = process.argv.slice(2).map(path => resolve(path))
if (output === undefined) throw new Error('usage: pack-engine.mjs <win-unpacked> <output folder>')
const archive = join(source, 'resources', 'app.asar')
const input = openSync(archive, 'r')

/** An asar file starts with two Chromium pickles: the header's size, then the header as a JSON string. */
function readHeader() {
  const size = Buffer.alloc(16)
  readSync(input, size, 0, 16, 0)
  const header = Buffer.alloc(size.readUInt32LE(12))
  readSync(input, header, 0, header.length, 16)
  return { header: JSON.parse(header.toString('utf8')), start: 8 + size.readUInt32LE(4) }
}

function headerBytes(header) {
  const json = Buffer.from(JSON.stringify(header), 'utf8')
  const padded = Math.ceil(json.length / 4) * 4
  const bytes = Buffer.alloc(16 + padded)
  bytes.writeUInt32LE(4, 0)
  bytes.writeUInt32LE(padded + 8, 4)
  bytes.writeUInt32LE(padded + 4, 8)
  bytes.writeUInt32LE(json.length, 12)
  json.copy(bytes, 16)
  return bytes
}

const { header, start } = readHeader()
const packed = []
const unpacked = []
const digest = createHash('sha256')
let offset = 0

/** Copies the kept part of one directory and records where its files go. */
function keep(directory, path) {
  const files = {}
  for (const [name, entry] of Object.entries(directory.files).sort(([a], [b]) => (a < b ? -1 : 1))) {
    const at = path === '' ? name : `${path}/${name}`
    if (path === '' && !ROOTS.has(name)) continue
    if (DROPPED.some(pattern => pattern.test(entry.files === undefined ? at : `${at}/`))) continue
    if (entry.files !== undefined) {
      const kept = keep(entry, at)
      if (Object.keys(kept.files).length > 0) files[name] = kept
    } else if (entry.link !== undefined) {
      throw new Error(`unexpected link in the archive: ${at}`)
    } else {
      digest.update(`${at}\0${entry.integrity?.hash ?? entry.size}\0`)
      if (entry.unpacked) {
        unpacked.push(at)
        files[name] = entry
      } else {
        packed.push({ from: start + Number(entry.offset), size: entry.size })
        files[name] = { ...entry, offset: String(offset) }
        offset += entry.size
      }
    }
  }
  return { files }
}
const kept = keep(header, '')

rmSync(output, { recursive: true, force: true })
mkdirSync(join(output, 'resources'), { recursive: true })
const target = openSync(join(output, 'resources', 'app.asar'), 'w')
writeSync(target, headerBytes(kept))
const block = Buffer.alloc(4 * 1024 * 1024)
let filled = 0
for (const { from, size } of packed) {
  for (let done = 0; done < size;) {
    if (filled === block.length) {
      writeSync(target, block)
      filled = 0
    }
    const read = readSync(input, block, filled, Math.min(size - done, block.length - filled), from + done)
    if (read === 0) throw new Error('the archive ended early')
    done += read
    filled += read
  }
}
writeSync(target, block, 0, filled)
closeSync(target)
closeSync(input)

for (const path of unpacked) {
  const to = join(output, 'resources', 'app.asar.unpacked', path)
  mkdirSync(dirname(to), { recursive: true })
  copyFileSync(join(source, 'resources', 'app.asar.unpacked', path), to)
}
for (const name of RUNTIME) {
  copyFileSync(join(source, name), join(output, name))
  digest.update(`${name}\0`).update(readFileSync(join(output, name)))
}
const repository = fileURLToPath(new URL('../../', import.meta.url))
for (const name of ['LICENSE', 'THIRD_PARTY_NOTICES.md']) {
  if (existsSync(join(repository, name))) cpSync(join(repository, name), join(output, name))
}

const anchor = 'resources/app.asar/dsh/node_modules/@deepseek-ai/dsh/package.json'
const read = path => {
  const entry = path.split('/').reduce((at, name) => at.files[name], header)
  const bytes = Buffer.alloc(entry.size)
  const file = openSync(archive, 'r')
  readSync(file, bytes, 0, bytes.length, start + Number(entry.offset))
  closeSync(file)
  return JSON.parse(bytes.toString('utf8'))
}
const id = `${read('dsh/node_modules/@deepseek-ai/dsh/package.json').version}-${digest.digest('hex').slice(0, 10)}`
writeFileSync(join(output, 'engine.json'), `${JSON.stringify({
  id,
  commit: read('package.json').dshBuildCommit,
  command: 'Peto Agent.exe',
  args: ['--expose-internals'],
  env: { ELECTRON_RUN_AS_NODE: '1' },
  anchor,
}, null, 2)}\n`)

const size = path => (statSync(path).isDirectory() ? readdirSync(path).reduce((sum, name) => sum + size(join(path, name)), 0) : statSync(path).size)
console.log(`${id}: ${packed.length} files packed, ${unpacked.length} beside, ${Math.round(size(output) / 1e6)} MB`)
