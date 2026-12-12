/**
 * Ask the user before an agent's tool call touches a file that commonly holds secrets. The sandbox confines writes only,
 * so without this guard a `.env` read runs silently and its content enters the conversation.
 * @module @deepseek-ai/dsh-secret-file-guard
 */

import type { Context } from '@deepseek-ai/cordis'
import z from '@deepseek-ai/schemastery'
import type {} from '@deepseek-ai/dsh-permission-presets'
import type { PreToolDecision } from '@deepseek-ai/dsh-tools'
import { secretFilePrompt } from './locales.ts'
import { createSecretMatcher, type SecretMatcher } from './match.ts'

/**
 * Plugin configuration. File and directory names match case-insensitively; `*` matches any run of characters. An
 * argument name applies to every tool, MCP tools included; `tool.argument` limits it to one tool.
 */
export interface Config {
  /** File names that need approval. */
  files?: string[]
  /** Directory names whose whole content needs approval. */
  directories?: string[]
  /** File names exempt from `files`, such as committed examples. */
  allow?: string[]
  /** Tool argument names that carry one path, or a list of paths. */
  pathArguments?: string[]
  /** Tool argument names that carry shell text. */
  commandArguments?: string[]
  /** Tool argument names that carry a file filter for a content search. */
  globArguments?: string[]
}

export const Config: z<Config> = z.object({
  files: z.array(z.string()).default([
    '.env', '.env.*', '*.pem', '*.key', '*.p12', '*.pfx', '*.jks', '*.keystore', '*.ppk', '*.kdbx',
    'id_rsa', 'id_dsa', 'id_ecdsa', 'id_ed25519', '.npmrc', '.pypirc', '.netrc', '_netrc', '.pgpass',
    '.git-credentials', 'credentials.json', '.credentials.json', '.credentials.yaml', 'client_secret*.json', '.xai_tokens.json',
  ]),
  directories: z.array(z.string()).default(['.ssh', '.aws', '.gnupg']),
  allow: z.array(z.string()).default([
    '.env.example', '.env.sample', '.env.template', '.env.dist', '.env.defaults', '.env.schema', '*.pub',
  ]),
  pathArguments: z.array(z.string()).default(['path', 'paths', 'file', 'files', 'filename', 'file_path', 'filePath', 'uri']),
  commandArguments: z.array(z.string()).default(['command', 'cmd', 'script', 'terminal_send.text']),
  globArguments: z.array(z.string()).default(['include']),
})

/** Cordis plugin name used by loader diagnostics. */
export const name = 'secret-file-guard'

/** Preset in which the user has turned every prompt off and accepted unrestricted access. */
const UNRESTRICTED_PRESET = 'danger-full-access'

/** The string values of one argument, which may be a string or a list of strings. */
function textsOf(value: unknown): string[] {
  return (Array.isArray(value) ? value : [value]).filter((item): item is string => typeof item === 'string')
}

/** Find the first secret name in the configured arguments of one call. */
function findSecret(toolName: string, args: unknown, matcher: SecretMatcher, config: Required<Config>): string | undefined {
  if (args === null || typeof args !== 'object') return undefined
  const record = args as Record<string, unknown>
  const groups = [
    [config.pathArguments, matcher.path],
    [config.commandArguments, matcher.command],
    [config.globArguments, matcher.glob],
  ] as const
  for (const [keys, find] of groups) {
    for (const key of keys) {
      const argument = key.startsWith(`${toolName}.`) ? key.slice(toolName.length + 1) : key
      for (const text of textsOf(record[argument])) {
        const found = find(text)
        if (found !== undefined) return found
      }
    }
  }
  return undefined
}

/**
 * Register the pre-execute gate. A call without an agent returns nothing to a model, and Full access means the user
 * already turned prompts off; both pass through.
 * @param ctx - plugin context.
 * @param config - validated configuration.
 */
export function apply(ctx: Context, config: Config): void {
  const resolved = config as Required<Config>
  const matcher = createSecretMatcher({ files: resolved.files, directories: resolved.directories, allow: resolved.allow })
  ctx.on('tools/pre-execute', async (exec, next): Promise<PreToolDecision> => {
    const downstream = await next()
    if (downstream.kind !== 'allow' || exec.agent === undefined) return downstream
    const secret = findSecret(exec.name, exec.arguments, matcher, resolved)
    if (secret === undefined) return downstream
    if (ctx.get('permissionPresets')?.current(exec.agent.session) === UNRESTRICTED_PRESET) return downstream
    return {
      kind: 'ask',
      reason: `tool "${exec.name}" would access "${secret}", which may contain secrets`,
      displayReason: secretFilePrompt(secret),
    }
  })
}
