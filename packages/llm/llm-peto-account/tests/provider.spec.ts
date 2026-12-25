/** The Peto route lists the account's gateway models and streams through pi-ai with the account's device token. */
import { createServer } from 'node:http'
import { gunzipSync } from 'node:zlib'
import type { IncomingMessage, Server, ServerResponse } from 'node:http'
import { afterEach, expect, it, vi } from 'vitest'
import { Context } from '@deepseek-ai/cordis'
import LlmRuntime, { BlockAssembler, createUserMessage, ReasoningEffortId } from '@deepseek-ai/dsh-llm'
import type { DeepSeekAccount } from '@deepseek-ai/dsh-deepseek-account'
import * as Peto from '../src/index.ts'

const TOKEN = 'peto_fixture-device-token'
const LISTING = {
  object: 'list',
  data: [
    { id: 'peto', object: 'model', display_name: 'Peto', context_window: 500_000, max_output_tokens: 64_000, reasoning_efforts: ['low', 'medium', 'high'] },
    { id: 'luna', object: 'model', display_name: '6 Luna', context_window: 1_050_000, max_output_tokens: 128_000, reasoning_efforts: ['none', 'low', 'high', 'max'] },
  ],
}
const REPLY = [
  { type: 'response.created', response: { id: 'resp_1', status: 'in_progress', output: [] } },
  { type: 'response.in_progress', response: { id: 'resp_1', status: 'in_progress', output: [] } },
  { type: 'response.output_item.added', output_index: 0, item: { type: 'message', id: 'msg_1', role: 'assistant', status: 'in_progress', content: [] } },
  { type: 'response.output_text.delta', output_index: 0, item_id: 'msg_1', content_index: 0, delta: 'hello' },
  { type: 'response.output_item.done', output_index: 0, item: {
    type: 'message', id: 'msg_1', role: 'assistant', status: 'completed', content: [{ type: 'output_text', text: 'hello', annotations: [] }],
  } },
  { type: 'response.completed', response: {
    id: 'resp_1', status: 'completed', output: [],
    usage: {
      input_tokens: 3, output_tokens: 1, total_tokens: 4,
      input_tokens_details: { cached_tokens: 0 }, output_tokens_details: { reasoning_tokens: 0 },
    },
  } },
]

const contexts: Context[] = []
const servers: Server[] = []
afterEach(async () => {
  for (const ctx of contexts.splice(0)) await ctx.fiber.dispose()
  await Promise.all(servers.splice(0).map(server => new Promise<void>((resolve) => {
    server.close(() => { resolve() })
    server.closeAllConnections()
  })))
  vi.restoreAllMocks()
})

interface Gateway {
  origin: string
  baseURL: string
  listing: { status: number; body?: unknown }
  /** Error answer to `/responses`, in the gateway's OpenAI shape; absent streams {@link REPLY}. */
  failure?: { status: number; headers?: Record<string, string>; body: unknown }
  /** Error the gateway reports inside a stream it already opened. */
  streamFailure?: { code: string; message: string }
  requests: Array<{ path: string | undefined; authorization: string | undefined; encoding: string | undefined; body: unknown }>
}

async function gateway(): Promise<Gateway> {
  const state: Gateway = { origin: '', baseURL: '', listing: { status: 200, body: LISTING }, requests: [] }
  const handle = async (req: IncomingMessage, res: ServerResponse): Promise<void> => {
    const chunks: Buffer[] = []
    for await (const chunk of req) chunks.push(chunk as Buffer)
    const raw = Buffer.concat(chunks)
    const encoding = req.headers['content-encoding']
    const text = (encoding === 'gzip' ? gunzipSync(raw) : raw).toString('utf8')
    state.requests.push({ path: req.url, authorization: req.headers.authorization, encoding, body: text ? JSON.parse(text) : undefined })
    if (req.method === 'GET' && req.url === '/api/agent/v1/models') {
      res.writeHead(state.listing.status, { 'content-type': 'application/json' })
        .end(state.listing.body === undefined ? 'not json' : JSON.stringify(state.listing.body))
    } else if (req.method === 'POST' && req.url === '/api/agent/v1/responses' && state.failure !== undefined) {
      res.writeHead(state.failure.status, { 'content-type': 'application/json', 'x-should-retry': 'false', ...state.failure.headers })
        .end(JSON.stringify(state.failure.body))
    } else if (req.method === 'POST' && req.url === '/api/agent/v1/responses' && state.streamFailure !== undefined) {
      const failed = { type: 'response.failed', response: { id: 'resp_1', status: 'failed', output: [], error: state.streamFailure } }
      res.writeHead(200, { 'content-type': 'text/event-stream' })
        .end([...REPLY.slice(0, 2), failed].map(event => `data: ${JSON.stringify(event)}\n\n`).join(''))
    } else if (req.method === 'POST' && req.url === '/api/agent/v1/responses') {
      res.writeHead(200, { 'content-type': 'text/event-stream' })
        .end(REPLY.map(event => `data: ${JSON.stringify(event)}\n\n`).join(''))
    } else res.writeHead(404).end()
  }
  const server = createServer((req, res) => { void handle(req, res) })
  servers.push(server)
  await new Promise<void>(resolve => server.listen(0, '127.0.0.1', resolve))
  const address = server.address()
  if (address === null || typeof address === 'string') throw new Error('no port')
  state.origin = `http://127.0.0.1:${address.port}`
  state.baseURL = `${state.origin}/api/agent/v1`
  return state
}

async function host(server: Gateway, token: () => string | undefined = () => TOKEN, config: Partial<Peto.Config> = {}) {
  const ctx = new Context()
  contexts.push(ctx)
  await ctx.plugin(LlmRuntime)
  const rejected: string[] = []
  ctx.provide('deepseekAccount', {
    resolveRequestCredential: (url: string) => {
      const value = new URL(url).origin === server.origin ? token() : undefined
      return Promise.resolve(value === undefined ? undefined : {
        headers: { authorization: `Bearer ${value}` },
        revoked: new AbortController().signal,
        reject: () => { rejected.push(value); return Promise.resolve() },
      })
    },
    registerRunningTaskReport: () => () => {},
  } as Partial<DeepSeekAccount> as DeepSeekAccount)
  const updates: string[] = []
  ctx.on('llm/models-updated', (provider) => { updates.push(provider) })
  await ctx.plugin(Peto, { baseURL: `${server.baseURL}/`, ...config })
  return { ctx, rejected, updates }
}

async function assemble(ctx: Context, model: string, text = 'hi') {
  const assembler = new BlockAssembler()
  for await (const chunk of ctx.llm.stream({
    provider: Peto.PROVIDER, model, reasoningEffort: ReasoningEffortId('high'),
    messages: [createUserMessage({ content: [{ type: 'text', text }], source: { kind: 'model', provider: 'peto', model } })],
  })) assembler.push(chunk)
  return { message: assembler.message({ provider: Peto.PROVIDER, model }), finish: assembler.finish }
}

it('lists the account models from the gateway with their names and efforts', async () => {
  const server = await gateway()
  const { ctx, updates } = await host(server)
  await vi.waitFor(() => { expect(updates).toEqual(['peto']) })
  const models = await ctx.llm.listModels('peto')
  expect(models.map(row => [row.id, row.name, row.inputModalities])).toEqual([
    ['peto', 'Peto', ['text', 'image']], ['luna', '6 Luna', ['text', 'image']],
  ])
  const listings = server.requests.filter(row => row.path === '/api/agent/v1/models')
  expect(listings).toHaveLength(1)
  expect(listings[0]?.authorization).toBe(`Bearer ${TOKEN}`)
  const resolved = await ctx.llm.resolveModelInfo('peto', 'luna')
  expect(resolved.context?.contextWindow).toBe(1_050_000)
  expect(resolved.reasoning?.efforts.map(effort => effort.id)).toEqual(['off', 'low', 'high', 'max'])
})

it('streams a reply through the gateway with the device token', async () => {
  const server = await gateway()
  const { ctx } = await host(server)
  const result = await assemble(ctx, 'peto')
  expect(result.finish).toEqual({ kind: 'stop' })
  expect(result.message.content).toEqual([{ type: 'text', text: 'hello' }])
  const call = server.requests.find(row => row.path === '/api/agent/v1/responses')
  expect(call?.authorization).toBe(`Bearer ${TOKEN}`)
  expect(call?.body).toMatchObject({ model: 'peto', stream: true, reasoning: { effort: 'high' } })
})

it('sends large steps gzip-compressed and small ones as they are', async () => {
  const server = await gateway()
  const { ctx } = await host(server)
  const long = 'nén '.repeat(Peto.GZIP_MIN_BYTES)
  expect((await assemble(ctx, 'peto')).finish).toEqual({ kind: 'stop' })
  expect((await assemble(ctx, 'peto', long)).finish).toEqual({ kind: 'stop' })
  const [small, large] = server.requests.filter(row => row.path === '/api/agent/v1/responses')
  expect(small?.encoding).toBeUndefined()
  expect(large?.encoding).toBe('gzip')
  expect(JSON.stringify(large?.body)).toContain(long)
})

it('caps the bytes of one request image without lowering its dimensions', async () => {
  const image = {
    attachmentId: `sha256:${'a'.repeat(64)}`, mediaType: 'image/png', bytes: 700_000, width: 1920, height: 1080,
  } as Parameters<LlmRuntime['imageRequestTarget']>[2]
  const server = await gateway()
  const { ctx } = await host(server)
  await ctx.llm.listModels('peto')
  expect(ctx.llm.imageRequestTarget('peto', 'peto', image)).toEqual({
    width: 1920, height: 1080, maxImageBytes: 256 * 1024, imageTargetBytes: 256 * 1024,
  })
  const tuned = await host(server, () => TOKEN, { requestImageMaxBytes: 100_000 })
  await tuned.ctx.llm.listModels('peto')
  expect(tuned.ctx.llm.imageRequestTarget('peto', 'peto', image).maxImageBytes).toBe(100_000)
})

it('reports used-up daily steps as the account quota and leaves other failures alone', async () => {
  const server = await gateway()
  const { ctx } = await host(server)
  server.failure = { status: 429, body: { error: {
    message: 'Hôm nay tài khoản đã dùng hết 200 bước Peto Agent.', type: 'insufficient_quota', code: 'insufficient_quota', param: null,
  } } }
  expect((await assemble(ctx, 'peto')).finish).toMatchObject({ kind: 'error', failure: { code: 'ACCOUNT_QUOTA' } })
  server.failure = { status: 400, body: { error: {
    message: 'Phiên đã quá 10.000 mục.', type: 'invalid_request_error', code: 'context_length_exceeded', param: null,
  } } }
  expect((await assemble(ctx, 'peto')).finish).toMatchObject({ kind: 'error', failure: { code: 'CONTEXT_WINDOW_EXCEEDED' } })
})

it.each([
  ['usage_session', 'Bạn đã dùng hết mức dùng của phiên 5 giờ. Mức dùng đặt lại lúc 18:20 hôm nay.'],
  ['usage_week', 'Bạn đã dùng hết mức dùng tuần này. Mức dùng đặt lại lúc 13:00, Chủ nhật 13/12.'],
  ['usage_global', 'Peto đã dùng hết mức dùng chung của mọi tài khoản. Mức dùng đặt lại lúc 08:00, thứ Hai 14/12.'],
])('shows the server message of the %s usage limit once, without retrying', async (code, message) => {
  const server = await gateway()
  const { ctx } = await host(server)
  server.failure = { status: 429, headers: { 'retry-after': '3600' }, body: { error: {
    message, type: 'insufficient_quota', code, param: null, resets_at: 1797152400,
  } } }
  const { finish } = await assemble(ctx, 'peto')
  expect(finish).toMatchObject({ kind: 'error', failure: { code: Peto.USAGE_LIMIT_CODE } })
  // The machine's own clock time may follow, but the server's words come first and whole.
  expect(finish?.kind === 'error' ? finish.failure.message : '').toMatch(new RegExp(`^${message.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}`))
  expect(server.requests.filter(row => row.path === '/api/agent/v1/responses')).toHaveLength(1)
  // The route's retry policy does not resend it either.
  const policy = ctx.llm.providerRetryPolicy(Peto.PROVIDER)
  expect(policy.mode === 'normal' ? policy.retryableCodes : ['always']).not.toContain(Peto.USAGE_LIMIT_CODE)
  expect(policy.mode).toBe('normal')
})

it.each([
  [500, 'server_error', 'Có lỗi ở phía máy chủ. Thử lại sau nhé.'],
  [502, 'provider_error', 'Dịch vụ AI từ chối yêu cầu này.'],
  [504, 'step_too_long', 'Bước này chạy quá lâu nên Peto dừng lại.'],
])('stops after HTTP %i when the gateway refuses a resend, with its message as written', async (status, code, message) => {
  const server = await gateway()
  const { ctx } = await host(server)
  const body = { error: { message, type: 'server_error', code, param: null } }
  server.failure = { status, body }
  const policy = ctx.llm.providerRetryPolicy(Peto.PROVIDER)
  const resent = policy.mode === 'normal' ? policy.retryableCodes : []
  const { finish } = await assemble(ctx, 'peto')
  expect(finish).toMatchObject({ kind: 'error', failure: { code: Peto.NO_RESEND_CODE, message, status } })
  expect(resent).not.toContain(Peto.NO_RESEND_CODE)
  // The same failure without the refusal stays a transient one, which the policy resends.
  server.failure = { status, headers: { 'x-should-retry': 'true' }, body }
  const again = (await assemble(ctx, 'peto')).finish
  expect(again).toMatchObject({ kind: 'error', failure: { code: 'SERVER', message, status } })
  expect(resent).toContain('SERVER')
})

it('marks a refused resend only in the gateway\'s own error body', async () => {
  const answer = async (text: string, status: number, headers: Record<string, string>): Promise<Response> =>
    Peto.markRefusedResends(() => Promise.resolve(new Response(text, { status, headers })))('https://peto.example/')
  const body = '{"error":{"message":"Hỏng.","code":"provider_error"}}'
  const marked = await answer(body, 502, { 'x-should-retry': 'false', 'content-length': '55', 'x-request-id': 'r1' })
  expect([marked.status, marked.headers.get('content-length'), marked.headers.get('x-request-id')]).toEqual([502, null, 'r1'])
  const failure = `peto API error (502): ${await marked.text()}`
  expect([Peto.refusesResend(failure), Peto.gatewayMessage(failure)]).toEqual([true, 'Hỏng.'])
  for (const [text, status, retry] of [[body, 502, 'true'], [body, 200, 'false'], ['<h1>Bad gateway</h1>', 502, 'false'],
    ['[]', 502, 'false']] as const) {
    expect(await (await answer(text, status, { 'x-should-retry': retry })).text()).toBe(text)
  }
  for (const text of [body, 'no body', '{broken']) expect(Peto.refusesResend(text)).toBe(false)
})

it('words failures as the gateway does, before and inside a stream', async () => {
  const server = await gateway()
  const { ctx } = await host(server)
  const busy = 'Peto Agent đang chạy nhiều việc cùng lúc, thử lại sau chút nhé.'
  for (const [status, code, message, expected] of [
    [429, 'rate_limit_exceeded', busy, 'RATE_LIMIT'],
    [400, null, 'Mỗi lần gọi gửi kèm tối đa 50 ảnh.', 'INVALID_REQUEST'],
    [400, 'context_length_exceeded', 'Phiên đã quá 10.000 mục.', 'CONTEXT_WINDOW_EXCEEDED'],
  ] as const) {
    server.failure = { status, headers: { 'x-should-retry': status === 429 ? 'true' : 'false' },
      body: { error: { message, type: status === 429 ? 'rate_limit_error' : 'invalid_request_error', code, param: null } } }
    expect((await assemble(ctx, 'peto')).finish).toMatchObject({ kind: 'error', failure: { code: expected, message, status } })
  }
  delete server.failure
  const ended = 'Mô hình kết thúc mà không trả kết quả. Thử lại nhé.'
  server.streamFailure = { code: 'server_error', message: ended }
  expect((await assemble(ctx, 'peto')).finish).toMatchObject({ kind: 'error', failure: { message: ended } })
  // Text the gateway did not write stays as pi-ai rendered it.
  for (const text of ['fetch failed: other side closed', 'peto API error (502): <h1>Bad gateway</h1>', '{"error":{"message":""}}']) {
    expect(Peto.gatewayMessage(text)).toBeUndefined()
  }
})

it('reads usage limits from the failure text and names the reset on clocks outside Peto Web\'s zone', () => {
  const body = { message: 'Bạn đã dùng hết mức dùng tuần này. Mức dùng đặt lại lúc 13:00, Chủ nhật 13/12.', type: 'insufficient_quota',
    code: 'usage_week', param: null, resets_at: 1797152400 }
  const limit = Peto.parseUsageLimit(`peto API error (429): ${JSON.stringify(body)}`)
  expect(limit).toEqual({ message: body.message, resetsAt: 1797152400 })
  expect(Peto.parseUsageLimit(`429 ${JSON.stringify({ error: body })}`)).toEqual(limit)
  expect(Peto.parseUsageLimit(`peto API error (429): ${JSON.stringify({ ...body, code: 'insufficient_quota' })}`)).toBeUndefined()
  expect(Peto.parseUsageLimit('peto API error (429): not json {')).toBeUndefined()
  expect(Peto.usageLimitMessage(limit!, 'Asia/Ho_Chi_Minh')).toBe(body.message)
  expect(Peto.usageLimitMessage(limit!, 'Asia/Tokyo')).toBe(`${body.message} Theo giờ máy bạn: ${new Intl.DateTimeFormat('vi-VN', {
    timeZone: 'Asia/Tokyo', hour: '2-digit', minute: '2-digit', weekday: 'long', day: 'numeric', month: 'numeric', timeZoneName: 'short',
  }).format(new Date(1797152400 * 1000))}.`)
  expect(Peto.usageLimitMessage({ message: body.message }, 'Asia/Tokyo')).toBe(body.message)
})

it('prepares a call against a listing loaded on demand', async () => {
  const server = await gateway()
  const { ctx } = await host(server)
  const prepared = await ctx.llm.prepareCall({ provider: Peto.PROVIDER, model: 'luna' })
  expect(prepared.config).toMatchObject({ provider: 'peto', model: 'luna', maxTokens: 128_000 })
  expect(prepared.inputModalities).toEqual(['text', 'image'])
})

it('offers no models and refuses requests while signed out', async () => {
  const server = await gateway()
  let token: string | undefined
  const { ctx, updates } = await host(server, () => token)
  expect(await ctx.llm.listModels('peto')).toEqual([])
  const failed = await assemble(ctx, 'peto')
  expect(failed.finish).toMatchObject({ kind: 'error' })
  expect(server.requests).toEqual([])

  token = TOKEN
  ctx.emit('credentials/record-updated', 'peto-account/default' as never)
  await vi.waitFor(() => { expect(updates).toEqual(['peto']) })
  expect(await ctx.llm.listModels('peto')).toHaveLength(2)
  token = undefined
  ctx.emit('deepseek-account/signed-out')
  await vi.waitFor(() => { expect(updates).toEqual(['peto', 'peto']) })
  expect(await ctx.llm.listModels('peto')).toEqual([])
})

it('reports a rejected token and offers nothing for it', async () => {
  vi.spyOn(console, 'warn').mockImplementation(() => undefined)
  const server = await gateway()
  server.listing = { status: 401, body: { error: { code: 'invalid_api_key' } } }
  const { ctx, rejected } = await host(server)
  expect(await ctx.llm.listModels('peto')).toEqual([])
  expect(rejected).toEqual([TOKEN])
})

it('keeps the listing of the same token through a failed reload and retries later', async () => {
  vi.spyOn(console, 'warn').mockImplementation(() => undefined)
  const server = await gateway()
  const { ctx } = await host(server, () => TOKEN, { modelsMaxAgeMs: 0, modelsRetryMs: 60_000 })
  expect(await ctx.llm.listModels('peto')).toHaveLength(2)
  server.listing = { status: 503 }
  expect(await ctx.llm.listModels('peto')).toHaveLength(2)
  const before = server.requests.length
  expect(await ctx.llm.listModels('peto')).toHaveLength(2)
  // The failure is remembered, so the next lookup inside the retry window does not call the gateway.
  expect(server.requests.length).toBe(before)
})

it('drops another token\'s listing when the new token cannot list', async () => {
  vi.spyOn(console, 'warn').mockImplementation(() => undefined)
  const server = await gateway()
  let token = TOKEN
  const { ctx } = await host(server, () => token)
  expect(await ctx.llm.listModels('peto')).toHaveLength(2)
  token = 'peto_second-device-token'
  server.listing = { status: 200, body: { data: 'not a list' } }
  expect(await ctx.llm.listModels('peto')).toHaveLength(2)
  server.listing = { status: 500 }
  expect(await ctx.llm.listModels('peto')).toHaveLength(2)
})

it('clears the catalog when a new token cannot be listed', async () => {
  vi.spyOn(console, 'warn').mockImplementation(() => undefined)
  const server = await gateway()
  let token = TOKEN
  const { ctx } = await host(server, () => token, { modelsRetryMs: 0 })
  expect(await ctx.llm.listModels('peto')).toHaveLength(2)
  token = 'peto_second-device-token'
  server.listing = { status: 500 }
  expect(await ctx.llm.listModels('peto')).toEqual([])
  vi.spyOn(globalThis, 'fetch').mockRejectedValue(new TypeError('fetch failed'))
  expect(await ctx.llm.listModels('peto')).toEqual([])
})

it('translates Peto efforts into pi-ai levels', () => {
  expect(Peto.reasoningEffortsOf(['none', 'low', 'max', 'turbo'])).toEqual({ off: 'none', low: 'low', max: 'max' })
  expect(Peto.reasoningEffortsOf(undefined)).toEqual({ low: 'low', medium: 'medium', high: 'high' })
  expect(Peto.reasoningEffortsOf(['none'])).toBe(false)
  expect(Peto.parseListing({ data: [{ id: '' }] })).toBeUndefined()
  expect(Peto.parseListing({ data: [{ id: 'bare' }] })).toEqual([{ id: 'bare', name: 'bare', input: ['text', 'image'], reasoningEfforts: { low: 'low', medium: 'medium', high: 'high' } }])
})

it('validates its base URL', () => {
  expect(Peto.resolveBaseURL('https://peto.example/api/agent/v1/')).toBe('https://peto.example/api/agent/v1')
  expect(Peto.resolveBaseURL('http://localhost:8000/api/agent/v1')).toBe('http://localhost:8000/api/agent/v1')
  for (const value of ['http://peto.example/api/agent/v1', 'https://u:p@peto.example/v1', 'https://peto.example/v1?x=1']) {
    expect(() => Peto.resolveBaseURL(value)).toThrow('llm-peto-account: baseURL')
  }
})
