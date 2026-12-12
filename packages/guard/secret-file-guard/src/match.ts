/**
 * Decide whether a tool argument names a file that commonly holds secrets. Matching is lexical: it never touches the
 * filesystem, so it cannot see through links, variables, or a script that opens the file itself.
 */

/** Name rules, matched case-insensitively against single path segments. `*` matches any run of characters. */
export interface SecretRules {
  /** File names that hold secrets. */
  readonly files: readonly string[]
  /** Directory names whose whole content is treated as secret. */
  readonly directories: readonly string[]
  /** File names that stay readable although a `files` rule matches. */
  readonly allow: readonly string[]
}

/** Test one path string; returns the matched segment. */
export interface SecretMatcher {
  /**
   * Match a whole argument that is one path.
   * @param path - path as the tool received it.
   * @returns the file or directory name that matched, or `undefined`.
   */
  readonly path: (path: string) => string | undefined
  /**
   * Match any path mentioned in a shell command or script.
   * @param command - complete command text.
   * @returns the first name that matched, or `undefined`.
   */
  readonly command: (command: string) => string | undefined
  /**
   * Match a search filter that could select a secret file.
   * @param glob - one glob, possibly with `{a,b}` alternatives.
   * @returns the glob's final segment when it matches, or `undefined`.
   */
  readonly glob: (glob: string) => string | undefined
}

/** Hidden names a wildcard filter is tried against: ripgrep searches hidden files only when a filter selects them. */
const HIDDEN_SAMPLES = ['.env', '.env.local']

function wildcard(pattern: string): RegExp {
  const escaped = pattern.replace(/[|\\{}()[\]^$+?.]/g, String.raw`\$&`)
  return new RegExp(`^${escaped.replaceAll('*', '.*')}$`, 'i')
}

/** Windows opens `.env.`, `.env ` and `.env::$DATA` as `.env`. */
function normalizeSegment(segment: string): string {
  return segment.replace(/:.*$/, '').replace(/[. ]+$/, '')
}

/** The part after the last separator, wildcards included. */
function baseOf(path: string): string {
  return path.replace(/^.*[\\/]/, '')
}

function segmentsOf(path: string): string[] {
  return path.split(/[\\/]+/).map(normalizeSegment).filter(segment => segment !== '')
}

/** Expand `{a,b}` alternatives from the innermost group outward. */
function expandBraces(glob: string): string[] {
  const group = /\{([^{}]*)\}/.exec(glob)
  if (group === null) return [glob]
  const before = glob.slice(0, group.index)
  const after = glob.slice(group.index + group[0].length)
  return group[0].slice(1, -1).split(',').flatMap(choice => expandBraces(before + choice + after))
}

/**
 * Compile the configured names once.
 * @param rules - file, directory, and exempt names.
 * @returns the matcher used for every tool call.
 */
export function createSecretMatcher(rules: SecretRules): SecretMatcher {
  const compile = (patterns: readonly string[]): RegExp[] => patterns.map(wildcard)
  const allow = compile(rules.allow)
  const files = compile(rules.files)
  // `*.key` also matches a property access in an inline script, so code-like words are checked against fixed names only.
  const fixedFiles = compile(rules.files.filter(pattern => !pattern.startsWith('*')))
  const directories = compile(rules.directories)
  const any = (patterns: readonly RegExp[], text: string): boolean => patterns.some(pattern => pattern.test(text))

  const match = (path: string, names: readonly RegExp[]): string | undefined => {
    const segments = segmentsOf(path)
    const last = segments.at(-1)
    if (last === undefined || any(allow, last)) return undefined
    return any(names, last) ? last : segments.find(segment => any(directories, segment))
  }
  const matchGlob = (glob: string, names: readonly RegExp[]): string | undefined => {
    for (const choice of expandBraces(glob)) {
      const direct = match(choice, names)
      if (direct !== undefined) return direct
      const last = baseOf(choice)
      if (!/[*?]/.test(last)) continue
      const selects = new RegExp(`^${last.replace(/[|\\{}()[\]^$+.]/g, String.raw`\$&`)
        .replaceAll('*', '.*').replaceAll('?', '.')}$`, 'i')
      if (HIDDEN_SAMPLES.some(name => selects.test(name))) return last
    }
    return undefined
  }

  return {
    path: path => match(path, files),
    glob: glob => matchGlob(glob, files),
    command: (command) => {
      // `:` splits `HEAD:.env`; `=` and `@` split `--env-file=.env` and `@.env`.
      for (const word of command.split(/[\s"'`;|&<>,=:@]+/)) {
        const codeLike = /[(){}[\]]/.test(word)
        for (const token of codeLike ? word.split(/[(){}[\]]+/) : [word]) {
          const names = codeLike ? fixedFiles : files
          // Only a dotted wildcard (`.env*`, `.e*`) is aimed at hidden files; `*` and `*.ts` are everyday arguments.
          const found = /^\..*[*?]/.test(baseOf(token)) ? matchGlob(token, names) : match(token, names)
          if (found !== undefined) return found
        }
      }
      return undefined
    },
  }
}
