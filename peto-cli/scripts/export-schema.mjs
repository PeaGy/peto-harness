/**
 * Export the Remote API methods listed in schema/methods.json as one draft-7 JSON Schema document.
 *
 * The harness build writes a descriptor with Zod codecs for every Remote method (`lib/typert.remote-client.js`), so this
 * needs a built checkout. Usage: node scripts/export-schema.mjs [harness-root] [--check]
 */
import { readFileSync, writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'

const here = resolve(import.meta.dirname, '..')
const root = resolve(process.argv.slice(2).find(arg => !arg.startsWith('--')) ?? join(here, '..'))
const { packages, methods } = JSON.parse(readFileSync(join(here, 'schema/methods.json'), 'utf8'))
const require = createRequire(join(root, 'packages', packages[0], 'package.json'))
const { z } = await import(pathToFileURL(require.resolve('zod')).href)

const pascal = text => text.replace(/(^|[^a-zA-Z0-9]+)([a-zA-Z0-9])/g, (_match, _separator, letter) => letter.toUpperCase())
const REF = '#/definitions/'
const DROPPED = new Set(['readOnly', '$schema', 'definitions', '$defs', 'propertyNames'])
const definitions = {}

/** Strip keywords the generator cannot use and point local references at the shared definitions. */
function clean(value, owner) {
  if (Array.isArray(value)) return value.map(item => clean(item, owner))
  if (value === null || typeof value !== 'object') return value
  return Object.fromEntries(Object.entries(value)
    // A closed object would make an added field an error; the client must accept newer engines.
    .filter(([key, item]) => !DROPPED.has(key) && !(key === 'additionalProperties' && item === false))
    .map(([key, item]) => [key, key === '$ref' ? REF + owner + pascal(item.split('/').at(-1)) : clean(item, owner)]))
}

function add(name, codec, io) {
  const schema = z.toJSONSchema(codec.create(), { target: 'draft-7', unrepresentable: 'any', io })
  for (const [key, value] of Object.entries(schema.definitions ?? {})) definitions[name + pascal(key)] = clean(value, name)
  definitions[name] = clean(schema, name)
}

const missing = new Set(methods)
for (const entry of packages) {
  const { default: info } = await import(pathToFileURL(join(root, 'packages', entry, 'lib/typert.remote-client.js')).href)
  for (const descriptor of info.descriptors) {
    const method = `${descriptor.namespace}/${descriptor.method}`
    if (!missing.delete(method)) continue
    const name = pascal(descriptor.namespace) + pascal(descriptor.method)
    for (const parameter of descriptor.parameters) add(`${name}${pascal(parameter.wire)}`, parameter.codec, 'input')
    add(`${name}Result`, descriptor.result, 'output')
  }
}
if (missing.size > 0) {
  console.error(`The harness no longer exports: ${[...missing].join(', ')}`)
  process.exit(1)
}

/** Recursive "any JSON value" definitions become the open schema, which maps to serde_json::Value. */
const anyJson = new Set(Object.entries(definitions)
  .filter(([key, value]) => JSON.stringify(value).startsWith('{"anyOf":[{"type":"string"},{"type":"number"},{"type":"boolean"},'
    + `{"type":"null"},{"type":"array","items":{"$ref":"${REF}${key}"`)).map(([key]) => key))

const SCALARS = new Set(['string', 'number', 'integer', 'boolean'])

/** Rewrite unions so the generator emits untagged enums; overlapping scalars collapse to their base type. */
function union(value) {
  if (Array.isArray(value)) return value.map(union)
  if (value === null || typeof value !== 'object') return value
  if (typeof value.$ref === 'string' && anyJson.has(value.$ref.slice(REF.length))) return {}
  const { anyOf, ...rest } = Object.fromEntries(Object.entries(value).map(([key, item]) => [key, union(item)]))
  if (anyOf === undefined) return rest
  if (anyOf.every(item => SCALARS.has(item.type)) && new Set(anyOf.map(item => item.type)).size === 1) {
    const open = anyOf.find(item => !('const' in item) && item.enum === undefined)
    if (open !== undefined) return { ...rest, ...open }
    return { ...rest, type: anyOf[0].type, enum: [...new Set(anyOf.flatMap(item => item.enum ?? [item.const]))] }
  }
  return { ...rest, oneOf: anyOf }
}

const output = {}
for (const [key, value] of Object.entries(definitions)) {
  if (anyJson.has(key)) continue
  const schema = union(value)
  // `T | null` at the root needs its own name for T, or both would generate the same type.
  const index = schema.oneOf?.length === 2 ? schema.oneOf.findIndex(item => item.type !== 'null') : -1
  if (index >= 0 && schema.oneOf[1 - index].type === 'null' && schema.oneOf[index].$ref === undefined) {
    output[`${key}Value`] = schema.oneOf[index]
    schema.oneOf[index] = { $ref: `${REF}${key}Value` }
  }
  output[key] = schema
}

const file = join(here, 'schema/remote.schema.json')
const text = JSON.stringify({ $schema: 'http://json-schema.org/draft-07/schema#', title: 'RemoteApi', definitions: output }, null, 1) + '\n'
if (process.argv.includes('--check')) {
  if (readFileSync(file, 'utf8') !== text) {
    console.error('schema/remote.schema.json is out of date: run scripts/export-schema.mjs, then `cargo run -p codegen`.')
    process.exit(1)
  }
  console.log(`${methods.length} Remote methods match the harness build`)
} else {
  writeFileSync(file, text)
  console.log(`${methods.length} Remote methods, ${Object.keys(output).length} definitions`)
}
