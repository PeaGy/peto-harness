/**
 * Peto Web model route: the account's device token authenticates pi-ai's OpenAI Responses client against the Peto
 * Agent gateway, and the gateway's `/models` listing supplies the catalog.
 *
 * ```yaml
 * - id: llm-peto-account
 *   name: '@deepseek-ai/dsh-llm-peto-account'
 *   config:
 *     baseURL: https://peto.example/api/agent/v1
 * ```
 *
 * @module @deepseek-ai/dsh-llm-peto-account
 */
import type {} from '@deepseek-ai/cordis-plugin-loader'
import type { Context } from '@deepseek-ai/cordis'
import Schema from '@deepseek-ai/schemastery'
import { ACCOUNT_QUOTA_EXCEEDED_CODE, LlmError, QUOTA_EXCEEDED_CODE, resolveImageAttachmentAccess } from '@deepseek-ai/dsh-llm'
import type { GenerateOptions, LlmFailure, LlmModelInfo, LlmResolvedModelInfo, PreparedAdapterCall, StreamChunk } from '@deepseek-ai/dsh-llm'
import type {} from '@deepseek-ai/dsh-deepseek-account'
import type {} from '@deepseek-ai/dsh-fs'
import { PiAiAdapter, authContextFrom, credentialStoreFrom, resolveProfiles } from '@deepseek-ai/dsh-llm-pi-ai'
import type { PiAiAdapterOptions, PiAiModelProfile, ResolvedPiAiProviderProfile } from '@deepseek-ai/dsh-llm-pi-ai'
import { installAccountTasks } from './account-tasks.ts'
import { gzipRequests } from './compress.ts'
import { gatewayError, gatewayMessage, markRefusedResends, refusesResend } from './gateway-error.ts'
import { listingRequest, parseListing } from './listing.ts'
import { PetoSearchProvider, type WebSeam } from './search.ts'

export { GZIP_MIN_BYTES, gzipRequests } from './compress.ts'
export { gatewayMessage, markRefusedResends, refusesResend } from './gateway-error.ts'
export { parseListing, reasoningEffortsOf } from './listing.ts'
export { mapPetoSearch, PETO_SEARCH_COUNT, PETO_SEARCH_PROVIDER_ID, PETO_SEARCH_RESENDS, PetoSearchProvider } from './search.ts'
export type { PetoSearchOptions } from './search.ts'

export const name = 'llm-peto-account'
export const inject = ['llm']

/** Harness route key of the Peto gateway. */
export const PROVIDER = 'peto'

/** Gateway route configuration; authentication comes exclusively from the account service. */
export interface Config {
  /** Peto Agent gateway base URL; its origin must be the account service's server. */
  baseURL: string
  /** Route name shown by model selectors. */
  displayName?: string
  /** Deadline for one model-listing request. */
  modelsTimeoutMs?: number
  /** Listing age after which the next model lookup reloads it. */
  modelsMaxAgeMs?: number
  /** Wait after a failed listing before the next lookup tries again. */
  modelsRetryMs?: number
  /** Deadline for one web search through Peto Web. */
  searchTimeoutMs?: number
  /** Encoded-byte cap of one request image; a larger image is recompressed, then shrunk, before it is sent. */
  requestImageMaxBytes?: number
}
/** Validated deployment choices. */
export const Config = Schema.object({
  baseURL: Schema.string().required(),
  displayName: Schema.string().default('Peto'),
  modelsTimeoutMs: Schema.number().min(1).max(120_000).default(15_000),
  modelsMaxAgeMs: Schema.number().min(0).max(86_400_000).default(300_000),
  modelsRetryMs: Schema.number().min(0).max(3_600_000).default(10_000),
  searchTimeoutMs: Schema.number().min(1).max(300_000).default(60_000),
  // Every step resends every image, so a session with many screenshots uploads megabytes per step. Window screenshots
  // up to 1920x1080 usually keep their full size under this cap. The maximum is pi-ai's equal share of its 20 MiB request
  // budget, which would win over a larger value.
  requestImageMaxBytes: Schema.number().step(1).min(1).max(768 * 1024).default(256 * 1024),
})

/**
 * Validate the gateway base URL.
 * @param value - configured base URL.
 * @returns the URL without a trailing slash; HTTPS, or HTTP on loopback for development.
 */
export function resolveBaseURL(value: string): string {
  const url = new URL(value)
  const loopback = ['localhost', '127.0.0.1', '[::1]'].includes(url.hostname)
  if (url.username || url.password || url.search || url.hash || !(url.protocol === 'https:' || (loopback && url.protocol === 'http:'))) {
    throw new Error('llm-peto-account: baseURL must be an HTTPS URL, or loopback HTTP, without credentials, query or fragment')
  }
  return url.href.replace(/\/+$/, '')
}

/** pi-ai's adapter whose catalog is loaded before every model lookup. */
class PetoAdapter extends PiAiAdapter {
  constructor(options: PiAiAdapterOptions, private readonly prepare: () => Promise<unknown>) { super(options) }

  override async listModels(provider: string): Promise<readonly LlmModelInfo[]> {
    await this.prepare()
    return super.listModels(provider)
  }

  override async resolveModel(provider: string, model: string, signal?: AbortSignal): Promise<LlmResolvedModelInfo> {
    await this.prepare()
    return super.resolveModel(provider, model, signal)
  }

  override async prepareCall(provider: string, model: string, signal?: AbortSignal): Promise<PreparedAdapterCall> {
    await this.prepare()
    const call = await super.prepareCall(provider, model, signal)
    return { ...call, stream: options => gatewayFailures(call.stream(options)) }
  }

  // A request sent before the first listing arrives would otherwise meet an empty catalog.
  override async * stream(options: GenerateOptions): AsyncIterable<StreamChunk> {
    await this.prepare()
    yield * gatewayFailures(super.stream(options))
  }
}

/**
 * Failure code of a Peto Web usage limit (5-hour session, week, or the shared cap of all accounts). It is outside the
 * retry and continuation sets, and the chat shows its message as written, because the server's message already names
 * the limit and its reset time; the daily-steps notice of {@link ACCOUNT_QUOTA_EXCEEDED_CODE} would name the wrong one.
 */
export const USAGE_LIMIT_CODE = 'PETO_USAGE_LIMIT'

/**
 * Failure code of a model request whose automatic resend Peto Web refused (`x-should-retry: false`). It is outside the
 * retry set and inside the continuation set of `dsh-api-session-controller`, so the turn stops at once with the
 * server's message and the user can still continue it.
 */
export const NO_RESEND_CODE = 'PETO_NO_RESEND'

/** Failure codes the default policy resends and the gateway can refuse; every other code has its own recovery. */
const RESENT_CODES: ReadonlySet<string> = new Set(['RATE_LIMIT', 'SERVER', 'TIMEOUT', 'TRANSPORT'])

/** Gateway error codes of the usage limits, next to the daily steps' `insufficient_quota`. */
const USAGE_LIMITS: ReadonlySet<string> = new Set(['usage_session', 'usage_week', 'usage_global'])

/** The zone Peto Web writes reset times in; a machine elsewhere also gets its own clock time. */
const SERVER_OFFSET = 'GMT+07:00'

/**
 * Read a usage-limit body out of a failure message.
 * @param failure - the provider failure text.
 * @returns the server's message and reset instant, or undefined for any other failure.
 */
export function parseUsageLimit(failure: string): { readonly message: string; readonly resetsAt?: number } | undefined {
  const { code, message, resets_at: resetsAt } = gatewayError(failure) ?? {}
  if (typeof code !== 'string' || !USAGE_LIMITS.has(code) || typeof message !== 'string' || message === '') return undefined
  return typeof resetsAt === 'number' && Number.isFinite(resetsAt) ? { message, resetsAt } : { message }
}

/**
 * @param limit - the server's message and reset instant.
 * @param timeZone - the zone to show; undefined follows the machine.
 * @returns the server's message, plus the reset time on this machine's clock when its zone differs from Peto Web's.
 */
export function usageLimitMessage(limit: { readonly message: string; readonly resetsAt?: number }, timeZone?: string): string {
  if (limit.resetsAt === undefined) return limit.message
  const at = new Date(limit.resetsAt * 1000)
  const offset = new Intl.DateTimeFormat('en-US', { timeZone, timeZoneName: 'longOffset' })
    .formatToParts(at).find(part => part.type === 'timeZoneName')?.value
  if (offset === undefined || offset === SERVER_OFFSET) return limit.message
  const local = new Intl.DateTimeFormat('vi-VN', {
    timeZone, hour: '2-digit', minute: '2-digit', weekday: 'long', day: 'numeric', month: 'numeric', timeZoneName: 'short',
  }).format(at)
  return `${limit.message} Theo giờ máy bạn: ${local}.`
}

/**
 * Peto Web's `insufficient_quota` means the account's daily Peto Agent steps are used up: an account quota, which the
 * account feature explains with the reset time, as DeepSeek's account route does for its balance. Its usage limits
 * arrive with the same type and become {@link USAGE_LIMIT_CODE}. A transient failure whose resend the gateway refused
 * becomes {@link NO_RESEND_CODE}. Every failure the gateway worded carries that message, which the user reads, instead of
 * pi-ai's rendering of the raw error body.
 * @param failure - the failure pi-ai reported.
 * @returns the failure to report instead, or the same one.
 */
function gatewayFailure(failure: LlmFailure): LlmFailure {
  const worded = { ...failure, message: gatewayMessage(failure.message) ?? failure.message }
  if (failure.code === QUOTA_EXCEEDED_CODE) {
    const limit = parseUsageLimit(failure.message)
    return limit === undefined
      ? { ...worded, code: ACCOUNT_QUOTA_EXCEEDED_CODE }
      : { ...worded, code: USAGE_LIMIT_CODE, message: usageLimitMessage(limit) }
  }
  return RESENT_CODES.has(failure.code) && refusesResend(failure.message) ? { ...worded, code: NO_RESEND_CODE } : worded
}

/**
 * @param chunks - one streamed reply.
 * @returns the same chunks, with a failure reported as {@link gatewayFailure} words it.
 */
async function * gatewayFailures(chunks: AsyncIterable<StreamChunk>): AsyncIterable<StreamChunk> {
  for await (const chunk of chunks) {
    yield chunk.type === 'finish' && chunk.reason.kind === 'error'
      ? { ...chunk, reason: { ...chunk.reason, failure: gatewayFailure(chunk.reason.failure) } }
      : chunk
  }
}

export function apply(ctx: Context, config: Config): void {
  const resolved = Config(config)
  const baseURL = resolveBaseURL(resolved.baseURL)
  const build = (models: readonly PiAiModelProfile[]): ReadonlyMap<string, ResolvedPiAiProviderProfile> => resolveProfiles({
    [PROVIDER]: {
      displayName: resolved.displayName,
      api: 'openai-responses',
      baseURL,
      requestImageMaxBytes: resolved.requestImageMaxBytes,
      models: [...models],
    },
  }, 'deferred')
  /** The token the current catalog was listed with; undefined while signed out. */
  let listedFor: string | undefined
  let listedAt = 0
  let failed: { readonly token: string; readonly at: number } | undefined
  let profiles = build([])
  let loading: Promise<boolean> | undefined

  /** The account's credential for the gateway: the bare token pi-ai and the listing send, and its invalidation. */
  const credential = async (): Promise<{ readonly token: string; readonly reject: () => Promise<void> } | undefined> => {
    const released = await ctx.get('deepseekAccount')?.resolveRequestCredential(baseURL)
    const value = /^Bearer (.+)$/u.exec(released?.headers.authorization ?? '')?.[1]
    return released === undefined || value === undefined ? undefined : { token: value, reject: () => released.reject() }
  }
  const token = async (): Promise<string | undefined> => (await credential())?.token
  /** Drop a token the gateway refused, unless a newer sign-in replaced it. */
  const rejectToken = async (refused: string): Promise<void> => {
    const current = await credential()
    if (current?.token === refused) await current.reject()
  }
  const resolveApiKey = async (): Promise<string> => {
    const current = await token()
    if (current === undefined) throw new LlmError('Sign in to Peto to use its models.', 'MISSING_CREDENTIAL')
    return current
  }

  /**
   * Bring the catalog in line with the current token: cleared when signed out, reloaded for a new token or a stale
   * listing. A failed reload keeps the previous listing of the same token.
   * @returns whether the offered catalog changed.
   */
  const prepare = (): Promise<boolean> => {
    loading ??= (async () => {
      const current = await token()
      if (current === undefined) {
        if (listedFor === undefined) return false
        listedFor = undefined
        profiles = build([])
        return true
      }
      const now = Date.now()
      if (current === listedFor && now - listedAt < resolved.modelsMaxAgeMs) return false
      if (failed?.token === current && now - failed.at < resolved.modelsRetryMs) return false
      const response = await fetch(`${baseURL}/models`, listingRequest(current, AbortSignal.timeout(resolved.modelsTimeoutMs)))
        .catch((error: unknown) => error instanceof Error ? error : new Error(String(error)))
      if (response instanceof Error || !response.ok) {
        failed = { token: current, at: now }
        if (!(response instanceof Error) && response.status === 401) {
          await rejectToken(current)
        }
        ctx.logger.warn('llm-peto-account: model listing failed (%s)', response instanceof Error ? response.name : `HTTP ${response.status}`)
        if (current === listedFor) return false
        // Another account's catalog must not stay offered under this token.
        const changed = listedFor !== undefined
        listedFor = undefined
        profiles = build([])
        return changed
      }
      const models = parseListing(await response.json().catch(() => undefined))
      if (models === undefined) {
        failed = { token: current, at: now }
        ctx.logger.warn('llm-peto-account: model listing response is not a valid listing')
        return false
      }
      failed = undefined
      listedFor = current
      listedAt = now
      profiles = build(models)
      return true
    })().finally(() => { loading = undefined })
    return loading
  }

  const adapter = new PetoAdapter({
    profiles: () => profiles,
    resolveApiKey,
    // Large steps upload gzip-compressed (compress.ts); Peto Web reads `Content-Encoding: gzip`.
    // A refusal to resend is copied into the error body, which is all pi-ai keeps (gateway-error.ts).
    fetch: markRefusedResends(gzipRequests()),
    auth: { credentials: credentialStoreFrom(ctx), authContext: authContextFrom(ctx) },
    resolveAttachments: () => ctx.get('attachments'),
    resolveImageAccess: (attachments, ref) => resolveImageAttachmentAccess(
      attachments,
      hostPath => ctx.get('fs')?.processPathFromHostPath(hostPath),
      ref,
    ),
    onReplayDegrade: ({ model, reason }) => {
      ctx.logger.warn(`llm-peto-account: unusable replay state for "${model}"; sending provider-neutral content (${reason})`)
    },
  }, prepare)
  ctx.llm.registerAdapter([PROVIDER], adapter)
  /** Reload after a sign-in, sign-out or token change, then tell selectors to re-read the catalog. */
  const refresh = (): void => {
    void prepare().then((changed) => { if (changed) ctx.emit('llm/models-updated', PROVIDER) }, (error: unknown) => {
      ctx.logger.warn('llm-peto-account: model listing refresh failed')
      ctx.logger.warn(error)
    })
  }
  // Peto: the `web_search` provider of Peto accounts (search.ts), mounted only where the web seam runs.
  ctx.inject(['web'], (scope) => {
    const web = scope.get('web') as unknown as WebSeam
    web.registerSearchProvider(new PetoSearchProvider(() => ({
      baseURL,
      token,
      rejectToken,
      timeoutMs: resolved.searchTimeoutMs,
      originalQuestion: () => latestUserQuestion(scope),
    })))
  })
  ctx.on('credentials/record-updated', refresh)
  ctx.on('deepseek-account/signed-out', refresh)
  installAccountTasks(ctx, PROVIDER)
  refresh()
}

/** The parts of a Session the triggering question is read from. */
interface QuestionSession {
  deriveMessages(): readonly {
    readonly role: string
    readonly source: { readonly kind: string }
    readonly content: readonly { readonly type: string; readonly text?: string }[]
  }[]
}

/**
 * The latest prompt the user typed in the Session whose agent is searching, as DeepSeek's search provider sends it.
 * @param ctx - context that may host the agents service.
 * @returns that prompt's text, or undefined outside an agent turn.
 */
function latestUserQuestion(ctx: Context): string | undefined {
  const agents = ctx.get('agents') as unknown as { currentInitiator(): { session: QuestionSession } | undefined } | undefined
  const prompt = agents?.currentInitiator()?.session.deriveMessages()
    .findLast(message => message.role === 'user' && message.source.kind === 'user')
  return prompt?.content.flatMap(block => block.type === 'text' && block.text !== undefined ? [block.text] : [])
    .join('\n')
}
