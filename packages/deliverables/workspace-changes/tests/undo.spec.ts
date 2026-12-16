/** Undo returns file-tool edits of finished turns to their earlier content and leaves every other change alone. */
import { mkdir, readFile, rm, stat, writeFile } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { afterEach, describe, expect, it, onTestFinished, vi } from 'vitest'
import { Context } from '@deepseek-ai/cordis'
import { brandString } from '@deepseek-ai/dsh-brand'
import type { UserMessage } from '@deepseek-ai/dsh-llm'
import type { Session, SessionId } from '@deepseek-ai/dsh-session'
import SessionStore from '@deepseek-ai/dsh-session-store'
import { createLiveSession, MemorySessionDataService } from '@deepseek-ai/dsh-agent-loop-testkit'
import LocalSubprocessRuntime from '@deepseek-ai/dsh-subprocess-local'
import LocalFileSystem from '@deepseek-ai/dsh-fs-local'
import * as WorkspaceChanges from '../src/index.ts'
import { endTurn, git, mutate, scratchDir, settle, startTurn, toolCall } from './support.ts'

afterEach(() => { vi.restoreAllMocks() })

async function fixture(options: { repository?: boolean; config?: Partial<WorkspaceChanges.Config> } = {}) {
  const cleanups: Array<() => Promise<unknown>> = []
  onTestFinished(async () => { for (const cleanup of cleanups.reverse()) await cleanup() })
  const cwd = await scratchDir('dsh-workspace-undo-', cleanups)
  if (options.repository === true) {
    git(cwd, 'init', '-q', '-b', 'main')
    await writeFile(join(cwd, 'tracked.txt'), 'tracked\n')
    git(cwd, 'add', '-A')
    git(cwd, 'commit', '-q', '-m', 'init')
  }
  const ctx = new Context()
  cleanups.push(() => ctx.fiber.dispose())
  await ctx.plugin(SessionStore)
  await ctx.plugin(MemorySessionDataService)
  await ctx.plugin(LocalSubprocessRuntime)
  await ctx.plugin(LocalFileSystem)
  await ctx.plugin(WorkspaceChanges, (options.config ?? {}) as WorkspaceChanges.Config)
  const inject = vi.fn<(message: UserMessage) => void>()
  ctx.provide('agents', { get: () => ({ inject }) } as never)
  const session = await createLiveSession(ctx, { id: brandString<SessionId>('undo'), meta: { cwd } })
  const at = (path: string): string => join(cwd, path)
  return {
    ctx, cwd, session, inject, at,
    read: (path: string) => readFile(at(path), 'utf8'),
    exists: (path: string) => stat(at(path)).then(() => true, () => false),
    /** Run one finished turn whose file-tool edits write the given contents; null deletes the file. */
    turn: async (turn: number, edits: Record<string, string | null>, also: () => Promise<void> = () => Promise.resolve()) => {
      await run(ctx, session, turn, edits, at)
      await also()
      endTurn(session, turn)
      await settle(ctx, session)
    },
  }
}

async function run(
  ctx: Context, session: Session, turn: number, edits: Record<string, string | null>, at: (path: string) => string,
): Promise<void> {
  startTurn(session, turn)
  await settle(ctx, session)
  for (const [path, content] of Object.entries(edits)) {
    await mutate(ctx, session, turn, 'write', { file_path: path }, path, async () => {
      if (content === null) return rm(at(path))
      await mkdir(dirname(at(path)), { recursive: true })
      await writeFile(at(path), content)
    })
  }
}

describe('workspace undo', () => {
  it('returns edited, created, and deleted files to their content before the turn and tells the agent', async () => {
    const { ctx, session, inject, at, read, exists, turn } = await fixture()
    const bytes = Buffer.from([0xff, 0xfe, 0x0d, 0x0a, 0x00, 0x41])
    await writeFile(at('kept.txt'), 'one\r\ntwo\r\n')
    await writeFile(at('binary.dat'), bytes)
    await turn(1, { 'kept.txt': 'model\n', 'binary.dat': null, 'sub/new.txt': 'new\n' })

    expect(await ctx.workspaceChanges.undoable(session.id)).toEqual([{
      turn: 1, others: [],
      files: [
        { path: 'binary.dat', display: 'binary.dat', effect: 'restore' },
        { path: 'kept.txt', display: 'kept.txt', effect: 'restore' },
        { path: 'sub/new.txt', display: 'sub/new.txt', effect: 'delete' },
      ],
    }])
    const result = await ctx.workspaceChanges.undo(session.id, 1)
    expect(result).toMatchObject({ turn: 1, skipped: [], restored: [{ path: 'binary.dat' }, { path: 'kept.txt' }, { path: 'sub/new.txt' }] })
    expect(await read('kept.txt')).toBe('one\r\ntwo\r\n')
    expect(await readFile(at('binary.dat'))).toEqual(bytes)
    expect(await exists('sub/new.txt')).toBe(false)
    expect(inject).toHaveBeenCalledOnce()
    expect(inject.mock.lastCall?.[0]).toMatchObject({
      source: { kind: 'workspace-undo', form: 'notice', summary: 'The user undid 3 file edit(s).' },
      content: [{ type: 'text', text: 'The user undid your recent file edits. The conversation still shows them, but these files changed on disk. '
        + 'Returned to earlier content: binary.dat, kept.txt. Deleted because you had created them: sub/new.txt. '
        + 'Read a file again before you change it, and do not repeat the undone edits unless the user asks.' }],
    })

    expect(await ctx.workspaceChanges.undoable(session.id)).toEqual([])
    expect(await ctx.workspaceChanges.undo(session.id, 1)).toBeUndefined()
  })

  it('undoes one turn or several, newest first', async () => {
    const { ctx, session, at, read, exists, turn } = await fixture()
    await writeFile(at('a.txt'), 'zero')
    await turn(1, { 'a.txt': 'one' })
    await turn(2, { 'a.txt': 'two', 'b.txt': 'b' })
    await turn(3, { 'a.txt': 'three' })
    expect((await ctx.workspaceChanges.undoable(session.id)).map(entry => entry.turn)).toEqual([3, 2, 1])

    await ctx.workspaceChanges.undo(session.id, 3)
    expect(await read('a.txt')).toBe('two')
    expect((await ctx.workspaceChanges.undoable(session.id)).map(entry => entry.turn)).toEqual([2, 1])
    await ctx.workspaceChanges.undo(session.id, 1)
    expect(await read('a.txt')).toBe('zero')
    expect(await exists('b.txt')).toBe(false)
  })

  it('leaves a file alone when the user changed it after or between the undone turns', async () => {
    const { ctx, session, inject, at, read, turn } = await fixture()
    await turn(1, { 'after.txt': 'model', 'between.txt': 'model', 'clean.txt': 'model' })
    await writeFile(at('between.txt'), 'user')
    await turn(2, { 'between.txt': 'model again' })
    await writeFile(at('after.txt'), 'user')

    const result = await ctx.workspaceChanges.undo(session.id, 1)
    expect(result).toMatchObject({
      restored: [{ path: 'clean.txt' }],
      skipped: [{ path: 'after.txt', blocked: 'changed' }, { path: 'between.txt', blocked: 'changed' }],
    })
    expect(await read('after.txt')).toBe('user')
    expect(await read('between.txt')).toBe('model again')
    expect(JSON.stringify(inject.mock.lastCall?.[0].content)).toContain('Left as they are: after.txt, between.txt.')
    // The later turn alone can still be undone.
    await ctx.workspaceChanges.undo(session.id, 2)
    expect(await read('between.txt')).toBe('user')
  })

  it('names files changed without a file tool and leaves them alone', async () => {
    const { ctx, session, at, read, turn } = await fixture({ repository: true })
    await turn(1, { 'tool.txt': 'tool\n' }, async () => {
      await writeFile(at('tracked.txt'), 'shell\n')
      toolCall(session, 1, 'bash', { command: 'echo shell > tracked.txt' })
    })
    expect(await ctx.workspaceChanges.undoable(session.id)).toEqual([
      { turn: 1, files: [{ path: 'tool.txt', display: 'tool.txt', effect: 'delete' }], others: ['tracked.txt'] },
    ])
    await ctx.workspaceChanges.undo(session.id, 1)
    expect(await read('tracked.txt')).toBe('shell\n')
  })

  it('refuses while a turn is open and works again once it ended', async () => {
    const { ctx, session, at, exists } = await fixture()
    await run(ctx, session, 1, { 'a.txt': 'model' }, at)
    expect(await ctx.workspaceChanges.undo(session.id, 1)).toBe('busy')
    expect(await exists('a.txt')).toBe(true)
    endTurn(session, 1)
    expect(await ctx.workspaceChanges.undo(session.id, 1)).toMatchObject({ restored: [{ path: 'a.txt' }] })
  })

  it('does not restore a side that was too large to keep', async () => {
    const { ctx, session, inject, at, read, turn } = await fixture({ config: { maxFileBytes: 8 } })
    await writeFile(at('large.txt'), 'more than eight bytes')
    await turn(1, { 'large.txt': 'small' })
    expect(await ctx.workspaceChanges.undo(session.id, 1)).toMatchObject({ restored: [], skipped: [{ path: 'large.txt', blocked: 'oversized' }] })
    expect(await read('large.txt')).toBe('small')
    expect(inject).not.toHaveBeenCalled()
  })

  it('reports a failed write, keeps the file undoable, and continues with the others', async () => {
    const { ctx, session, at, read, turn } = await fixture()
    await writeFile(at('a.txt'), 'a')
    await writeFile(at('b.txt'), 'b')
    await turn(1, { 'a.txt': 'model', 'b.txt': 'model' })
    vi.spyOn(ctx.fs, 'writeBytes').mockRejectedValueOnce(new Error('disk full'))
    expect(await ctx.workspaceChanges.undo(session.id, 1)).toMatchObject({ restored: [{ path: 'b.txt' }], skipped: [{ path: 'a.txt', blocked: 'failed' }] })
    expect(await ctx.workspaceChanges.undo(session.id, 1)).toMatchObject({ restored: [{ path: 'a.txt' }], skipped: [] })
    expect(await read('a.txt')).toBe('a')
  })

  it('counts the files a long notice does not name, and knows nothing of other or disposed Sessions', async () => {
    const { ctx, session, inject, turn } = await fixture()
    await turn(1, Object.fromEntries(Array.from({ length: 22 }, (_, index) => [`f${String(index).padStart(2, '0')}.txt`, 'x'])))
    await ctx.workspaceChanges.undo(session.id, 1)
    expect(JSON.stringify(inject.mock.lastCall?.[0].content)).toContain('f19.txt and 2 more.')
    const elsewhere = brandString<SessionId>('elsewhere')
    expect(await ctx.workspaceChanges.undoable(elsewhere)).toEqual([])
    expect(await ctx.workspaceChanges.undo(elsewhere, 1)).toBeUndefined()
    ctx.emit('session/disposed', session)
    expect(await ctx.workspaceChanges.undoable(session.id)).toEqual([])
  })
})
