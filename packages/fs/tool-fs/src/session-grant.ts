/** Derives the session grant a file tool offers when one mutation asks to leave the sandbox. */
import { homedir } from 'node:os'
import { dirname } from 'node:path'
import type { EscalationSessionGrant } from '@deepseek-ai/dsh-sandbox'

/** Comparison form of a canonical path; Windows paths compare without case. */
function identity(path: string): string {
  return process.platform === 'win32' ? path.toLowerCase() : path
}

/** `path` and its ancestors, nearest first. */
function lineage(path: string): [string, ...string[]] {
  const result: [string, ...string[]] = [path]
  for (let current = path; dirname(current) !== current; current = dirname(current)) result.push(dirname(current))
  return result
}

/**
 * The grant covering later file-tool changes in the directory of one file and below it.
 * @param path - canonical process path of the file the call changes; symbolic links are already resolved.
 * @param home - the user's home directory.
 * @returns the grant, or undefined when the directory is a filesystem root, the home directory, or a parent of the
 *   home directory, which are too wide to offer.
 */
export function directorySessionGrant(path: string, home: string = homedir()): EscalationSessionGrant | undefined {
  const directory = dirname(path)
  const tooWide = new Set(lineage(home).map(identity))
  if (dirname(directory) === directory || tooWide.has(identity(directory))) return undefined
  const key = (ancestor: string): string => JSON.stringify(['directory', identity(ancestor)])
  const [own, ...ancestors] = lineage(directory)
  return { scope: { kind: 'directory', directory }, keys: [key(own), ...ancestors.map(key)] }
}
