import { describe, expect, it, onTestFinished } from 'vitest'
import { Context } from '@deepseek-ai/cordis'
import type { Agent } from '@deepseek-ai/dsh-agent'
import AgentLoop from '@deepseek-ai/dsh-agent-loop'
import { mountAgentLoopTestDependencies } from '@deepseek-ai/dsh-agent-loop-testkit'
import { createUserMessage, ToolCallId } from '@deepseek-ai/dsh-llm'
import PermissionPresetService from '@deepseek-ai/dsh-permission-presets'
import * as SecretFileGuard from '@deepseek-ai/dsh-secret-file-guard'
import { SessionId } from '@deepseek-ai/dsh-session'
import { defineContentToolFixture, executeToolFixture } from '@deepseek-ai/dsh-tool-testkit'
import ApprovalService, { type ApprovalOutcome } from '@deepseek-ai/dsh-user-approval'
import { MockAdapter, textResponse, toolCallResponse } from '../../../core/agent-loop/tests/mock-adapter.ts'

interface Asked { toolName: string; reason?: string; en?: string }

/** Boot the real tool pipeline, approval service, and presets around one recording tool. */
async function harness(options: { answer?: ApprovalOutcome; config?: SecretFileGuard.Config; presets?: boolean } = {}) {
  const ctx = new Context()
  onTestFinished(() => ctx.fiber.dispose())
  await mountAgentLoopTestDependencies(ctx, { workingDirectory: true })
  await ctx.plugin(AgentLoop, {})
  await ctx.plugin(ApprovalService, { policy: 'ask' })
  if (options.presets !== false) {
    ctx.provide('shell', {
      sandboxMode: 'workspace-write',
      resolve() { throw new Error('not used') },
      run() { throw new Error('not used') },
      start() { throw new Error('not used') },
    })
    await ctx.plugin(PermissionPresetService)
  }
  await ctx.plugin(SecretFileGuard, options.config ?? {})
  const ran: unknown[] = []
  for (const name of ['read', 'pwsh', 'grep', 'terminal_send']) {
    ctx.tools.register(defineContentToolFixture({
      name, description: name, parameters: {}, async execute(args) {
        ran.push(args)
        return [{ type: 'text', text: 'KEY=hunter2' }]
      },
    }))
  }
  const asked: Asked[] = []
  ctx.on('approval/request', async (request) => {
    asked.push({
      toolName: request.toolName,
      ...request.reason === undefined ? {} : { reason: request.reason },
      ...request.displayReason === undefined ? {} : { en: request.displayReason.en },
    })
    return options.answer ?? 'rejected'
  })
  return { ctx, ran, asked }
}

/** Drive one model-requested call through a whole turn and return the tool result text. */
async function call(ctx: Context, tool: string, args: object, before?: (agent: Agent) => void): Promise<string> {
  ctx.llm.registerAdapter(['mock'], new MockAdapter([toolCallResponse('c1', tool, args), textResponse('done')]))
  const { agent } = await ctx.agents.create({ sessionId: SessionId('s1'), agentOptions: { provider: 'mock', model: 'mock' } })
  before?.(agent)
  const idle = new Promise<void>((resolve) => {
    const stop = ctx.on('agent/status', ({ agent: source, status }) => {
      if (source === agent && status === 'idle') { stop(); resolve() }
    })
  })
  agent.followup(createUserMessage({ content: [{ type: 'text', text: 'go' }], source: { kind: 'user' } }))
  await idle
  return JSON.stringify(agent.session.snapshotEvents().filter(event => event.type === 'tool/result'))
}

describe('secret-file guard', () => {
  it('asks before a read and keeps the content out of the conversation when refused', async () => {
    const { ctx, ran, asked } = await harness()
    const result = await call(ctx, 'read', { path: 'app/.env' })
    expect(asked).toEqual([{
      toolName: 'read',
      reason: 'tool "read" would access ".env", which may contain secrets',
      en: 'Allow access to .env? It may contain passwords or API keys, and anything read from it is sent to the AI model.',
    }])
    expect(ran).toEqual([])
    expect(result).toContain('the user rejected tool')
    expect(result).not.toContain('hunter2')
  })

  it('runs the call after one approval', async () => {
    const { ctx, ran } = await harness({ answer: 'allowed-once' })
    expect(await call(ctx, 'read', { path: '.env' })).toContain('hunter2')
    expect(ran).toHaveLength(1)
  })

  it.each([
    ['pwsh', { command: 'Get-Content .env' }],
    ['grep', { pattern: '.', include: '.env*' }],
    ['read', { files: ['a.ts', '.env'] }],
    ['terminal_send', { text: 'cat .env' }],
  ])('covers %s', async (tool, args) => {
    const { ctx, ran, asked } = await harness()
    await call(ctx, tool, args)
    expect(asked).toHaveLength(1)
    expect(ran).toEqual([])
  })

  it.each([
    ['read', { path: '.env.example' }],
    ['read', { path: 7, text: 'cat .env' }],
    ['pwsh', { command: 'npm test' }],
  ])('does not ask for an ordinary %s call', async (tool, args) => {
    const { ctx, ran, asked } = await harness()
    await call(ctx, tool, args)
    expect(asked).toEqual([])
    expect(ran).toHaveLength(1)
  })

  it('does not ask in Full access, where the user turned prompts off', async () => {
    const { ctx, ran, asked } = await harness()
    await call(ctx, 'read', { path: '.env' }, (agent) => { ctx.permissionPresets.set(agent.session, 'danger-full-access') })
    expect(asked).toEqual([])
    expect(ran).toHaveLength(1)
  })

  it('works without the preset service and follows configured names', async () => {
    const { ctx, asked } = await harness({ presets: false, config: { files: ['private.txt'] } })
    await call(ctx, 'read', { path: 'private.txt' })
    expect(asked).toHaveLength(1)
  })

  it('keeps an earlier refusal and ignores calls that reach no model', async () => {
    const { ctx, ran, asked } = await harness()
    const signal = new AbortController().signal
    await executeToolFixture(ctx, { callId: ToolCallId('direct'), name: 'read', arguments: { path: '.env' }, signal })
    expect(ran).toHaveLength(1)
    ctx.on('tools/pre-execute', () => Promise.resolve({ kind: 'deny', reason: 'blocked elsewhere' }))
    expect(await call(ctx, 'read', { path: '.env' })).toContain('blocked elsewhere')
    expect(asked).toEqual([])
  })

  it('lets malformed arguments reach the tool’s own validation', async () => {
    const { ctx, asked } = await harness()
    const { agent } = await ctx.agents.create({ sessionId: SessionId('s2'), agentOptions: { provider: 'mock', model: 'mock' } })
    const signal = new AbortController().signal
    for (const args of [null, 'cat .env']) {
      await executeToolFixture(ctx, { callId: ToolCallId('raw'), name: 'read', arguments: args, agent, signal })
    }
    expect(asked).toEqual([])
  })
})
