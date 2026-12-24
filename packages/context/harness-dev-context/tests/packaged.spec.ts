/** Prompt of a packaged installation, whose own files are inside an archive the model cannot open. */

import { pathToFileURL } from 'node:url'
import { describe, expect, it, onTestFinished, vi } from 'vitest'
import { Context } from '@deepseek-ai/cordis'
import { mountAgentLoopTestDependencies, mountAgentLoopTestHarness } from '@deepseek-ai/dsh-agent-loop-testkit'
import { brandString } from '@deepseek-ai/dsh-brand'
import { createMessage } from '@deepseek-ai/dsh-llm'
import type { SessionId } from '@deepseek-ai/dsh-session'
import { renderContextSnapshot, renderPrompt } from '@deepseek-ai/dsh-system-prompt'
import * as HarnessDevContext from '../src/index.ts'

vi.mock('../src/checkout-root.ts', () => ({ checkoutRoot: () => undefined }))

const { checkoutRoot } = await vi.importActual<typeof import('../src/checkout-root.ts')>('../src/checkout-root.ts')

async function packagedContext(): Promise<Context> {
  const ctx = new Context()
  onTestFinished(() => ctx.fiber.dispose())
  ctx.provide('webApp', { getAdvertisedUrl: () => 'http://127.0.0.1:4567' } satisfies Context['webApp'])
  await mountAgentLoopTestDependencies(ctx)
  await ctx.plugin(HarnessDevContext)
  return ctx
}

describe('packaged installation', () => {
  it('names no checkout and gives no development instructions', async () => {
    const ctx = await packagedContext()
    const assembly = await ctx.systemPrompt.assemble()
    const prompt = renderPrompt(assembly)
    expect(prompt).toContain('either its desktop app or its terminal client')
    expect(prompt).not.toContain('checkout')
    expect(prompt).not.toContain('pnpm')
    expect(renderContextSnapshot(assembly).split('\n\n').slice(1)).toEqual([
      'Current Peto Agent Web GUI URL: "http://127.0.0.1:4567".',
    ])
  })

  it('keeps the paragraph an earlier release logged', async () => {
    const ctx = await packagedContext()
    const harness = await mountAgentLoopTestHarness(ctx)
    const agent = await harness.create(brandString<SessionId>('packaged-earlier'), { provider: 'route', model: 'model' })
    const paragraph = 'The DeepSeek Harness implementation checkout is at C:\\app\\resources\\app.asar\\dsh\\. The checkout location and current working directory are separate values and may differ; never infer the working directory from this path. Use pwd to determine the current working directory. Use this checkout only to inspect or extend DSH itself.'
    agent.session.append('turn/start', { turn: 1 })
    agent.session.append('step/start', { turn: 1, step: 1 })
    agent.session.append('system/message', { turn: 1, step: 1, message: createMessage({
      role: 'system', content: [{ type: 'text', text: paragraph }], source: { kind: 'system-prompt' },
    }) }, { surfaceOp: 'append' })
    expect(renderPrompt(await ctx.systemPrompt.assemble({ agent }))).toContain(paragraph)
    agent.session.append('step/end', { turn: 1, step: 1 })
    agent.session.append('turn/end', { turn: 1, reason: { kind: 'completed' } })
  })
})

describe('checkoutRoot', () => {
  const entry = (root: string) => pathToFileURL(`${root}/packages/context/harness-dev-context/lib/index.js`).href

  it('returns the root of a source checkout', () => {
    expect(checkoutRoot(entry('/work/peto.asar-notes'))).toMatch(/[\\/]work[\\/]peto\.asar-notes[\\/]$/u)
  })

  it('returns undefined inside an application archive', () => {
    expect(checkoutRoot(entry('/opt/peto/resources/app.asar/dsh'))).toBeUndefined()
  })
})
