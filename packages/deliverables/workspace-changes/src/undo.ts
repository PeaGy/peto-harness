/** Undo of file-tool edits: what each finished turn changed, what returning to an earlier turn would do, and the restore itself. */
import { readFile } from 'node:fs/promises'
import type { FileSystem } from '@deepseek-ai/dsh-fs'
import { sameCapture, type Capture } from './capture.ts'
import type { WorkspaceUndoBlock, WorkspaceUndoFile, WorkspaceUndoResult, WorkspaceUndoTurn } from './types.ts'

/** One path a turn changed through a file tool. */
export interface UndoEntry {
  readonly path: string
  readonly display: string
  /** Content before the turn's first file-tool edit. */
  readonly before: Capture
  /** Content when the turn ended. */
  readonly after: Capture
}

/** One planned path: the content to return to and the content that must still be there. */
interface PlannedFile {
  readonly absolute: string
  readonly file: WorkspaceUndoFile
  readonly before: Capture
  readonly current: Capture
}

/** Everything the restore needs from the recorder. */
export interface UndoHost {
  readonly fs: Pick<FileSystem, 'resolve' | 'stat' | 'writeBytes' | 'deleteFile'>
  /** Reads the present content of an absolute path; a non-regular file reads as `oversized`, which matches nothing. */
  readonly capture: (absolute: string) => Promise<Capture>
  readonly policy: NonNullable<Parameters<FileSystem['writeBytes']>[4]>
  readonly warn: (message: string) => void
}

/** The finished turns of one Session whose file-tool edits can still be undone. */
export class UndoLedger {
  private readonly turns = new Map<number, { files: Map<string, UndoEntry>; others: readonly string[] }>()

  /**
   * Add one finished turn. A turn that changed nothing through a file tool is not kept.
   * @param turn - the turn number.
   * @param files - changed files by canonical absolute path.
   * @param others - labels of files the turn changed without a file tool, which undo leaves alone.
   */
  add(turn: number, files: Map<string, UndoEntry>, others: readonly string[]): void {
    if (files.size > 0) this.turns.set(turn, { files, others })
  }

  /**
   * Preview a return to the start of each kept turn.
   * @param capture - reads the present content of a path.
   * @returns the turns that still have something to undo, newest first.
   */
  async list(capture: UndoHost['capture']): Promise<WorkspaceUndoTurn[]> {
    const present = new Map<string, Promise<Capture>>()
    const once = (absolute: string): Promise<Capture> => {
      const known = present.get(absolute) ?? capture(absolute)
      present.set(absolute, known)
      return known
    }
    const result: WorkspaceUndoTurn[] = []
    for (const turn of [...this.turns.keys()].sort((a, b) => b - a)) {
      const planned = await this.plan(turn, once)
      if (planned.length === 0) continue
      const others = new Set([...this.turns].filter(([number]) => number >= turn).flatMap(([, entry]) => entry.others))
      result.push({ turn, files: planned.map(entry => entry.file), others: [...others].sort() })
    }
    return result
  }

  /**
   * Return every file-tool edit from one turn onward to its content before that turn. A file whose present content
   * is not what the last undone turn left stays as it is, and so does one whose content changed between those turns.
   * @param turn - the first turn to undo.
   * @param host - filesystem, content reader, and failure reporter.
   * @param signal - stops before the next file.
   * @returns the restored and the skipped files, or undefined when that turn is not kept.
   */
  async restore(turn: number, host: UndoHost, signal: AbortSignal): Promise<WorkspaceUndoResult | undefined> {
    if (!this.turns.has(turn)) return undefined
    const restored: WorkspaceUndoFile[] = []
    const skipped: WorkspaceUndoFile[] = []
    for (const planned of await this.plan(turn, host.capture)) {
      signal.throwIfAborted()
      const blocked = planned.file.blocked ?? await restoreFile(planned, host, signal)
      if (blocked !== undefined) {
        skipped.push({ ...planned.file, blocked })
        continue
      }
      restored.push(planned.file)
      this.forget(turn, planned.absolute)
    }
    return { turn, restored, skipped }
  }

  /** Drop one restored path from every turn it was undone in. */
  private forget(from: number, absolute: string): void {
    for (const [turn, { files }] of this.turns) {
      if (turn < from) continue
      files.delete(absolute)
      if (files.size === 0) this.turns.delete(turn)
    }
  }

  /** The net change per path from `from` onward, without paths already at their earlier content. */
  private async plan(from: number, capture: UndoHost['capture']): Promise<PlannedFile[]> {
    const merged = new Map<string, UndoEntry & { continuous: boolean }>()
    for (const turn of [...this.turns.keys()].filter(number => number >= from).sort((a, b) => a - b)) {
      for (const [absolute, entry] of (this.turns.get(turn) as { files: Map<string, UndoEntry> }).files) {
        const earlier = merged.get(absolute)
        merged.set(absolute, earlier === undefined
          ? { ...entry, continuous: true }
          : { ...earlier, after: entry.after, continuous: earlier.continuous && sameCapture(earlier.after, entry.before) })
      }
    }
    const planned: PlannedFile[] = []
    for (const [absolute, { path, display, before, after, continuous }] of merged) {
      const current = await capture(absolute)
      if (sameCapture(before, current)) continue
      let blocked: WorkspaceUndoBlock | undefined
      if (before.kind === 'oversized' || after.kind === 'oversized') blocked = 'oversized'
      else if (!continuous || !sameCapture(after, current)) blocked = 'changed'
      planned.push({
        absolute, before, current,
        file: { path, display, effect: before.kind === 'absent' ? 'delete' : 'restore', ...blocked === undefined ? {} : { blocked } },
      })
    }
    return planned.sort((a, b) => a.file.display < b.file.display ? -1 : a.file.display > b.file.display ? 1 : 0)
  }
}

/** Write one file back under a version guard; returns why it was left alone, or undefined once it is restored. */
async function restoreFile(planned: PlannedFile, host: UndoHost, signal: AbortSignal): Promise<WorkspaceUndoBlock | undefined> {
  const { absolute, before, current } = planned
  const { fs, policy } = host
  try {
    const target = await fs.resolve(absolute, { signal })
    const info = await fs.stat(target, signal)
    // The version is read before this comparison, so a change after it fails the guarded write below.
    if (!sameCapture(current, await host.capture(absolute))) return 'changed'
    if (before.kind === 'file') {
      const expected = info === undefined ? { kind: 'createIfAbsent' as const } : { kind: 'replaceIfVersion' as const, version: info.version }
      await fs.writeBytes(target, await readFile(before.file), expected, signal, policy)
    } else if (info !== undefined) {
      await fs.deleteFile(target, { version: info.version }, signal, policy)
    }
    return undefined
  } catch (error: unknown) {
    host.warn(`workspace-changes: undo of ${absolute} failed: ${String(error)}`)
    return 'failed'
  }
}
