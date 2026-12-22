/**
 * Terminate a Windows Job together with the processes Windows itself moved out of it.
 *
 * A packaged (MSIX) executable such as the Microsoft Store `pwsh` is activated
 * outside its creator's Job, and by default its children leave every Job it
 * joins later. `TerminateJobObject` misses them, so a stopped command would
 * leave its servers running.
 * @module dsh-subprocess-local/windows-escaped
 */

import {
  ERROR_INSUFFICIENT_BUFFER,
  extendWin32ProcessBindings,
  isNullPtr,
  terminateJob,
  throwLastError,
} from '@deepseek-ai/dsh-win32-process'
import type { CurrentTokenProcessBindings, NativePtr } from '@deepseek-ai/dsh-win32-process'
import { windowsProcessTable } from './windows-inspector.ts'
import type { ProcessEntry } from './windows-inspector.ts'

/** One opened process. The open handle keeps Windows from reusing its pid. */
export interface OpenedProcess {
  handle: NativePtr
  /** GetProcessTimes creation time, comparable between processes. */
  created: bigint
  /** Whether the process runs with a package identity. */
  packaged: boolean
}

/** Native operations used to find and terminate escaped processes. */
export interface EscapedProcessOperations {
  /** List the pids currently assigned to the Job. */
  jobMembers(): number[]
  /** Enumerate the current process table. */
  processTable(): ProcessEntry[]
  /** Open one process, or return undefined when it is gone or not accessible. */
  open(pid: number): OpenedProcess | undefined
  /** Terminate every current Job member. */
  terminateJob(): void
  /** Request termination of one opened process; an already exited process is not an error. */
  terminate(handle: NativePtr): void
  /** Wait for one opened process to exit, up to the given bound. */
  wait(handle: NativePtr, milliseconds: number): void
  /** Release one opened process. */
  close(handle: NativePtr): void
}

/** Each round needs a new escape created while the previous round ran, so real trees settle in two. */
const MAX_ROUNDS = 16
/** Total wait for terminated processes to release their ports and files. */
const EXIT_WAIT_MS = 1_000

/**
 * Terminate a Job and the processes that package activation moved out of it.
 *
 * A process outside the Job is owned when it or its parent has a package
 * identity, or when its parent is itself an owned escape. An unpackaged child
 * of an unpackaged Job member can only be outside through an explicit
 * `CREATE_BREAKAWAY_FROM_JOB`, which is how the shared Computer Use service
 * outlives its connector, so that child and its descendants are left alone.
 * The Job is terminated even when the search fails; the failure then propagates.
 * @param operations - native operations bound to one Job.
 */
export function terminateJobAndEscapes(operations: EscapedProcessOperations): void {
  const held = new Map<number, OpenedProcess & { escaped: boolean }>()
  const pending: NativePtr[] = []
  const collect = (): void => {
    const members = new Set(operations.jobMembers())
    for (const pid of members) {
      if (held.has(pid)) continue
      const opened = operations.open(pid)
      if (opened !== undefined) held.set(pid, { ...opened, escaped: false })
    }
    const children = new Map<number, number[]>()
    for (const { pid, parentPid } of operations.processTable()) {
      const siblings = children.get(parentPid)
      if (siblings === undefined) children.set(parentPid, [pid])
      else siblings.push(pid)
    }
    // Set and Map iteration also visits entries added during the loop.
    for (const [parentPid, parent] of held) {
      for (const pid of children.get(parentPid) ?? []) {
        if (held.has(pid) || members.has(pid)) continue
        const opened = operations.open(pid)
        if (opened === undefined) continue
        // An older child names an earlier process that had the parent's pid.
        const owned = opened.created >= parent.created && (parent.escaped || parent.packaged || opened.packaged)
        if (!owned) {
          operations.close(opened.handle)
          continue
        }
        held.set(pid, { ...opened, escaped: true })
        pending.push(opened.handle)
      }
    }
  }

  try {
    try {
      collect()
    } finally {
      operations.terminateJob()
    }
    const terminated: NativePtr[] = []
    for (let round = 0; pending.length > 0 && round < MAX_ROUNDS; round++) {
      for (const handle of pending.splice(0)) {
        operations.terminate(handle)
        terminated.push(handle)
      }
      collect()
    }
    const deadline = Date.now() + EXIT_WAIT_MS
    for (const handle of terminated) operations.wait(handle, Math.max(0, deadline - Date.now()))
  } finally {
    for (const { handle } of held.values()) operations.close(handle)
  }
}

/** Win32 calls this module adds to the shared process bindings. */
interface EscapedProcessBindings {
  openProcess(desiredAccess: number, inheritHandle: number, pid: number): NativePtr | null
  getProcessTimes(process: NativePtr, creation: Buffer, exit: Buffer, kernel: Buffer, user: Buffer): number
  getPackageFullName(process: NativePtr, length: Buffer, fullName: null): number
}

const PROCESS_TERMINATE = 0x1
const PROCESS_QUERY_LIMITED_INFORMATION = 0x1000
const SYNCHRONIZE = 0x00100000
const FILETIME_SIZE = 8
const JobObjectBasicProcessIdList = 3
const ERROR_MORE_DATA = 234
const JOB_PID_LIST_OFFSET = 8
const JOB_PID_SIZE = 8

let cachedBindings: EscapedProcessBindings | undefined

function escapedProcessBindings(): EscapedProcessBindings {
  return cachedBindings ??= extendWin32ProcessBindings<EscapedProcessBindings>(({ kernel32, bind }) => ({
    openProcess: bind(kernel32, 'OpenProcess', 'void *', ['uint32', 'int', 'uint32']) as EscapedProcessBindings['openProcess'],
    getProcessTimes: bind(kernel32, 'GetProcessTimes', 'int', [
      'void *', 'void *', 'void *', 'void *', 'void *',
    ]) as EscapedProcessBindings['getProcessTimes'],
    getPackageFullName: bind(kernel32, 'GetPackageFullName', 'int32', [
      'void *', 'void *', 'void *',
    ]) as EscapedProcessBindings['getPackageFullName'],
  }))
}

function jobMembers(api: CurrentTokenProcessBindings, job: NativePtr): number[] {
  for (let capacity = 64; ; capacity *= 2) {
    const list = Buffer.alloc(JOB_PID_LIST_OFFSET + capacity * JOB_PID_SIZE)
    if (api.queryInformationJobObject(job, JobObjectBasicProcessIdList, list, list.length, null) !== 0) {
      const count = list.readUInt32LE(4)
      return Array.from({ length: count }, (_, index) => Number(list.readBigUInt64LE(JOB_PID_LIST_OFFSET + index * JOB_PID_SIZE)))
    }
    if (api.getLastError() !== ERROR_MORE_DATA) throwLastError(api, 'QueryInformationJobObject', 'process id list')
  }
}

function openProcess(api: CurrentTokenProcessBindings, pid: number): OpenedProcess | undefined {
  const bindings = escapedProcessBindings()
  // An exited or elevated process cannot be opened, and could not be terminated either.
  const handle = bindings.openProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, 0, pid)
  if (isNullPtr(handle)) return undefined
  const creation = Buffer.alloc(FILETIME_SIZE)
  const unused = Buffer.alloc(FILETIME_SIZE)
  if (bindings.getProcessTimes(handle, creation, unused, unused, unused) === 0) {
    api.closeHandle(handle)
    return undefined
  }
  // Asking with no buffer reports the needed length for a packaged process and another code otherwise.
  const packaged = bindings.getPackageFullName(handle, Buffer.alloc(4), null) === ERROR_INSUFFICIENT_BUFFER
  return { handle, created: creation.readBigUInt64LE(), packaged }
}

/**
 * {@link terminateJobAndEscapes} over the real Win32 process table.
 * @param api - active binding table.
 * @param job - caller-owned Job handle.
 * @param exitCode - Windows exit code assigned to terminated processes.
 */
export function terminateWindowsJobAndEscapes(api: CurrentTokenProcessBindings, job: NativePtr, exitCode: number): void {
  terminateJobAndEscapes({
    jobMembers: () => jobMembers(api, job),
    processTable: windowsProcessTable,
    open: pid => openProcess(api, pid),
    terminateJob: () => { terminateJob(api, job, exitCode) },
    // The result is unchecked: the process can exit between the search and this call.
    terminate: (handle) => { api.terminateProcess(handle, exitCode) },
    wait: (handle, milliseconds) => { api.waitForSingleObject(handle, milliseconds) },
    close: (handle) => { api.closeHandle(handle) },
  })
}
