import { describe, expect, it } from 'vitest'
import type { NativePtr } from '@deepseek-ai/dsh-win32-process'
import { terminateJobAndEscapes } from '../src/windows-escaped.ts'
import type { EscapedProcessOperations } from '../src/windows-escaped.ts'

interface FakeProcess {
  parentPid: number
  created: bigint
  inJob?: boolean
  packaged?: boolean
  inaccessible?: boolean
}

/** One fake process table; a handle is the pid as a bigint. */
class FakeHost {
  readonly processes = new Map<number, FakeProcess>()
  readonly open = new Set<number>()
  readonly waits: number[] = []
  jobTerminations = 0
  onTerminate: ((pid: number) => void) | undefined
  tableFailure: Error | undefined

  add(pid: number, process: FakeProcess): this {
    this.processes.set(pid, process)
    return this
  }

  alive(): number[] { return [...this.processes.keys()].sort((a, b) => a - b) }

  operations(): EscapedProcessOperations {
    return {
      jobMembers: () => [...this.processes].filter(([, process]) => process.inJob === true).map(([pid]) => pid),
      processTable: () => {
        if (this.tableFailure !== undefined) throw this.tableFailure
        return [...this.processes].map(([pid, { parentPid }]) => ({ pid, parentPid }))
      },
      open: (pid) => {
        const process = this.processes.get(pid)
        if (process === undefined || process.inaccessible === true) return undefined
        expect(this.open.has(pid)).toBe(false)
        this.open.add(pid)
        return { handle: BigInt(pid) as NativePtr, created: process.created, packaged: process.packaged === true }
      },
      terminateJob: () => {
        this.jobTerminations++
        for (const [pid, process] of this.processes) if (process.inJob === true) this.processes.delete(pid)
      },
      terminate: (handle) => {
        const pid = Number(handle)
        expect(this.open.has(pid)).toBe(true)
        this.onTerminate?.(pid)
        this.processes.delete(pid)
      },
      wait: (handle, milliseconds) => {
        expect(milliseconds).toBeGreaterThanOrEqual(0)
        this.waits.push(Number(handle))
      },
      close: (handle) => { expect(this.open.delete(Number(handle))).toBe(true) },
    }
  }
}

describe('terminateJobAndEscapes', () => {
  it('terminates the whole tree under a packaged Job member', () => {
    const host = new FakeHost()
      .add(10, { parentPid: 1, created: 1n, inJob: true, packaged: true })
      .add(11, { parentPid: 10, created: 2n })
      .add(12, { parentPid: 11, created: 3n })
      .add(99, { parentPid: 1, created: 1n })
    terminateJobAndEscapes(host.operations())
    expect(host.alive()).toEqual([99])
    expect(host.jobTerminations).toBe(1)
    expect(host.waits).toEqual([11, 12])
    expect(host.open.size).toBe(0)
  })

  it('terminates a packaged process that activation started outside the Job', () => {
    const host = new FakeHost()
      .add(10, { parentPid: 1, created: 1n, inJob: true })
      .add(11, { parentPid: 10, created: 2n, packaged: true })
      .add(12, { parentPid: 11, created: 3n })
    terminateJobAndEscapes(host.operations())
    expect(host.alive()).toEqual([])
    expect(host.open.size).toBe(0)
  })

  it('leaves an explicit breakaway and its descendants running', () => {
    const host = new FakeHost()
      .add(10, { parentPid: 1, created: 1n, inJob: true })
      .add(11, { parentPid: 10, created: 2n })
      .add(12, { parentPid: 11, created: 3n, packaged: true })
    terminateJobAndEscapes(host.operations())
    expect(host.alive()).toEqual([11, 12])
    expect(host.waits).toEqual([])
    expect(host.open.size).toBe(0)
  })

  it('ignores an older process whose recorded parent pid was reused', () => {
    const host = new FakeHost()
      .add(10, { parentPid: 1, created: 5n, inJob: true, packaged: true })
      .add(11, { parentPid: 10, created: 4n })
    terminateJobAndEscapes(host.operations())
    expect(host.alive()).toEqual([11])
    expect(host.open.size).toBe(0)
  })

  it('searches again for processes started while the tree was being terminated', () => {
    const host = new FakeHost()
      .add(10, { parentPid: 1, created: 1n, inJob: true, packaged: true })
      .add(11, { parentPid: 10, created: 2n })
    host.onTerminate = (pid) => { if (pid === 11) host.add(12, { parentPid: 11, created: 3n }) }
    terminateJobAndEscapes(host.operations())
    expect(host.alive()).toEqual([])
    expect(host.waits).toEqual([11, 12])
    expect(host.open.size).toBe(0)
  })

  it('skips processes it cannot open and still terminates the rest', () => {
    const host = new FakeHost()
      .add(10, { parentPid: 1, created: 1n, inJob: true, packaged: true })
      .add(11, { parentPid: 10, created: 2n, inaccessible: true })
      .add(12, { parentPid: 10, created: 2n })
      .add(13, { parentPid: 1, created: 1n, inJob: true, inaccessible: true })
    terminateJobAndEscapes(host.operations())
    expect(host.alive()).toEqual([11])
    expect(host.open.size).toBe(0)
  })

  it('terminates the Job before reporting a failed search', () => {
    const host = new FakeHost().add(10, { parentPid: 1, created: 1n, inJob: true })
    host.tableFailure = new Error('no process table')
    expect(() => { terminateJobAndEscapes(host.operations()) }).toThrow('no process table')
    expect(host.jobTerminations).toBe(1)
    expect(host.alive()).toEqual([])
    expect(host.open.size).toBe(0)
  })
})
