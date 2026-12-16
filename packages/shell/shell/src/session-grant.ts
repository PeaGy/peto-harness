/**
 * Derives the session grant a shell tool offers when one command asks to run
 * outside the sandbox. A grant for a program with any arguments is offered only
 * for a closed list of build and test programs, and only when the whole command
 * line is recognized; every other command can be remembered by its exact text.
 * The reader rejects what it does not recognize instead of interpreting it, so
 * an unusual command narrows the offer and never widens it.
 * @module @deepseek-ai/dsh-shell/session-grant
 */

import { createHash } from 'node:crypto'
import type { EscalationSessionGrant } from '@deepseek-ai/dsh-sandbox'
import type { ShellDialect } from './types.ts'

/** Build and test programs whose every invocation shares one grant. */
const PROGRAMS: ReadonlySet<string> = new Set([
  'ctest', 'eslint', 'jest', 'mocha', 'msbuild', 'mypy', 'ninja', 'oxlint', 'pytest', 'ruff', 'tsc', 'vitest',
])

/** Programs that need a listed subcommand; the grant names both. */
const SUBCOMMANDS: ReadonlyMap<string, readonly string[]> = new Map(Object.entries({
  bun: ['test'],
  cargo: ['build', 'check', 'clippy', 'run', 'test'],
  dotnet: ['build', 'clean', 'publish', 'restore', 'run', 'test'],
  go: ['build', 'test', 'vet'],
  gradle: ['assemble', 'build', 'check', 'test'],
  gradlew: ['assemble', 'build', 'check', 'test'],
  mvn: ['compile', 'package', 'test', 'verify'],
  mvnw: ['compile', 'package', 'test', 'verify'],
  npm: ['test'],
  pnpm: ['test'],
  yarn: ['test'],
}))

/** Package managers whose `run <script>` names the script in the grant. */
const SCRIPT_RUNNERS: ReadonlySet<string> = new Set(['bun', 'npm', 'pnpm', 'yarn'])

/** Python modules that are build or test programs. */
const PYTHON_MODULES: ReadonlySet<string> = new Set(['mypy', 'pytest', 'ruff', 'unittest'])

/** One word of a command line. */
interface Word {
  readonly text: string
  readonly quoted: boolean
}

/** Characters that nest or redirect a command outside quotes, beyond the separators the splitter handles. */
const UNSUPPORTED = /[(){}<>]/

/**
 * Text that changes how the shell pairs quotes, wherever it stands: a backtick escapes or substitutes, and a line
 * break ends a comment that this reader would take for an open quote.
 */
const REPAIRING = /[`\r\n\u0085\u2028\u2029]/

/** PowerShell reads these typographic quotes and dashes as their ASCII forms, which this reader does not track. */
const TYPOGRAPHIC = /[\u2013-\u2015\u2018-\u201f]/

const LITERAL = String.raw`(?:'[^']*'|"[^"$\`]*")`

/** PowerShell statements that may precede the program: an assignment of a literal or of a path below the current directory. */
const PWSH_ASSIGNMENT = new RegExp(String.raw`^\$[A-Za-z_]\w*\s*=\s*(?:${LITERAL}|Join-Path\s+\(Get-Location\)\s+${LITERAL})$`, 'i')

/** A leading directory change with one literal path. */
const CHANGE_DIRECTORY: Readonly<Record<ShellDialect, RegExp>> = {
  bash: new RegExp(String.raw`^cd\s+(${LITERAL}|[\w./-]+)$`),
  pwsh: new RegExp(String.raw`^(?:cd|Set-Location)\s+(?:-(?:Literal)?Path\s+)?(${LITERAL}|[\w.:/\\-]+)$`, 'i'),
}

/** Output filters that may follow the program. */
const OUTPUT_FILTER: Readonly<Record<ShellDialect, RegExp>> = {
  bash: /^(?:head|tail)(?:\s+-(?:n\s*)?\d+)?$/,
  pwsh: /^(?:Select-Object\s+-(?:First|Last)\s+\d+|Out-String)$/i,
}

/** Redirections that write no file. */
const STREAM_MERGE: Readonly<Record<ShellDialect, RegExp>> = {
  bash: /(?:^|\s)2>(?:&1|\/dev\/null)(?=\s|$)/g,
  pwsh: /(?:^|\s)(?:[2*]>&1|2>\$null)(?=\s|$)/gi,
}

/**
 * Split a command line at separators outside quotes.
 * @returns the pieces with the separator before each, or undefined for an unterminated quote or a separator other
 *   than `;`, `&&`, and `|`.
 */
function split(command: string): Array<{ separator: '' | ';' | '&&' | '|'; text: string }> | undefined {
  const pieces: Array<{ separator: '' | ';' | '&&' | '|'; text: string }> = []
  let separator: '' | ';' | '&&' | '|' = ''
  let start = 0
  let quote = ''
  for (let index = 0; index < command.length; index += 1) {
    const char = command.charAt(index)
    if (quote !== '') {
      if (char === quote) quote = ''
      continue
    }
    if (char === '"' || char === "'") { quote = char; continue }
    if (char !== ';' && char !== '|' && char !== '&') continue
    // The call operator and the `2>&1` merge keep their ampersand inside the piece.
    if (char === '&' && command.charAt(index + 1) !== '&') {
      if (command.slice(start, index).trim() === '' || command.charAt(index - 1) === '>') continue
      return undefined
    }
    if (char === '|' && command.charAt(index + 1) === '|') return undefined
    pieces.push({ separator, text: command.slice(start, index).trim() })
    separator = char === '&' ? '&&' : char
    if (char === '&') index += 1
    start = index + 1
  }
  if (quote !== '') return undefined
  pieces.push({ separator, text: command.slice(start).trim() })
  return pieces
}

/** Split one simple command into words, or undefined when a quote touches an unquoted part ambiguously. */
function words(text: string): Word[] | undefined {
  const result: Word[] = []
  const pattern = /\s*((?:"[^"]*"|'[^']*'|[^\s"'])+)/gy
  let consumed = 0
  for (let match = pattern.exec(text); match !== null; match = pattern.exec(text)) {
    const raw = match[1] as string
    const whole = /^(?:"([^"]*)"|'([^']*)')$/.exec(raw)
    result.push(whole === null ? { text: raw, quoted: false } : { text: whole[1] ?? whole[2] ?? '', quoted: true })
    consumed = pattern.lastIndex
  }
  return text.slice(consumed).trim() === '' ? result : undefined
}

/** File name of a program path without a Windows executable extension, in lower case. */
function programName(path: string): string {
  return (path.split(/[/\\]/).at(-1) as string).toLowerCase().replace(/\.(?:bat|cmd|exe)$/, '')
}

/** The words after the program that belong to the grant, or undefined for a program outside the lists. */
function family(name: string, args: readonly string[]): readonly string[] | undefined {
  if (PROGRAMS.has(name)) return []
  const [first, second] = args
  if (first === undefined) return undefined
  if (SUBCOMMANDS.get(name)?.includes(first) === true) return [first]
  if (second === undefined) return undefined
  if (SCRIPT_RUNNERS.has(name) && first === 'run' && /^\w[\w:.-]*$/.test(second)) return [first, second]
  if (/^(?:py|python[\d.]*)$/.test(name) && first === '-m' && PYTHON_MODULES.has(second)) return [first, second]
  return undefined
}

/** The recognized program of a command line, with the directory change that precedes it. */
function recognize(text: string, dialect: ShellDialect): { program: string; rest: readonly string[]; directory: string } | undefined {
  const command = text.trim()
  if (REPAIRING.test(command)) return undefined
  // `$'…'` and `$"…"` change bash quoting, a bash backslash escapes the next character, and `--%` stops PowerShell parsing.
  if (dialect === 'bash' ? /\\|\$['"]/.test(command) : TYPOGRAPHIC.test(command) || command.includes('--%')) return undefined
  const pieces = split(command)
  if (pieces === undefined) return undefined
  const filters = pieces.findIndex(piece => piece.separator === '|')
  const statements = filters === -1 ? pieces : pieces.slice(0, filters)
  const tail = filters === -1 ? [] : pieces.slice(filters)
  if (!tail.every(piece => piece.separator === '|' && OUTPUT_FILTER[dialect].test(piece.text))) return undefined
  const main = (statements.at(-1) as { text: string }).text
  let directory = ''
  for (const { text: statement } of statements.slice(0, -1)) {
    const change = CHANGE_DIRECTORY[dialect].exec(statement)
    if (change !== null && directory === '') directory = change[1] as string
    else if (dialect !== 'pwsh' || !PWSH_ASSIGNMENT.test(statement)) return undefined
  }
  const merged = main.replace(STREAM_MERGE[dialect], '')
  // Quoted text is data except for substitutions, which both shells run inside double quotes.
  if (UNSUPPORTED.test(merged.replace(/'[^']*'/g, "''").replace(/"[^"]*"/g, part => part.includes('$(') ? '(' : '""'))) return undefined
  const called = dialect === 'pwsh' && merged.startsWith('&')
  const parts = words(called ? merged.slice(1) : merged)
  const program = parts?.[0]
  if (parts === undefined || program === undefined) return undefined
  // PowerShell prints a quoted first word unless the call operator runs it; a variable could name any program.
  if (program.text.includes('$') || dialect === 'pwsh' && program.quoted && !called) return undefined
  const rest = family(programName(program.text), parts.slice(1, 3).map(part => part.text))
  return rest === undefined ? undefined : { program: program.text, rest, directory }
}

/**
 * The session grant to offer for one command that asks to leave the sandbox.
 * @param command - the complete command text the tool would run.
 * @param dialect - the shell language of that text.
 * @param directory - the directory the command starts in; a grant applies only there.
 * @returns a grant for the recognized build or test program, otherwise one for this exact command.
 */
export function commandSessionGrant(command: string, dialect: ShellDialect, directory: string | undefined): EscalationSessionGrant {
  const key = (...parts: readonly string[]): string => JSON.stringify([dialect, directory ?? '', ...parts])
  const exact = key('exact', createHash('sha256').update(command).digest('hex'))
  const found = recognize(command, dialect)
  if (found === undefined) return { scope: { kind: 'exact-command' }, keys: [exact] }
  return {
    scope: { kind: 'command', command: [programName(found.program), ...found.rest].join(' ') },
    keys: [key('program', found.directory, found.program, ...found.rest), exact],
  }
}
