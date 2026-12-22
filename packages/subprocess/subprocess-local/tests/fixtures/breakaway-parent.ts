/** Starts one idle Node child outside the caller's Job, records its pid, and stays alive. */
import { writeFileSync } from 'node:fs'
import koffi from 'koffi'

const CREATE_BREAKAWAY_FROM_JOB = 0x01000000
const CREATE_NO_WINDOW = 0x08000000
const STARTUPINFOW_SIZE = 104
const PROCESS_INFORMATION_SIZE = 24
const PROCESS_ID_OFFSET = 16

const createProcess = koffi.load('kernel32.dll').func('__stdcall', 'CreateProcessW', 'int', [
  'str16', 'str16', 'void *', 'void *', 'int', 'uint32', 'void *', 'str16', 'void *', 'void *',
])
const startupInfo = Buffer.alloc(STARTUPINFOW_SIZE)
startupInfo.writeUInt32LE(STARTUPINFOW_SIZE)
const processInfo = Buffer.alloc(PROCESS_INFORMATION_SIZE)
const commandLine = `"${process.execPath}" -e "setInterval(() => {}, 1000)"`
if (createProcess(
  process.execPath, commandLine, null, null, 0, CREATE_BREAKAWAY_FROM_JOB | CREATE_NO_WINDOW, null, null, startupInfo, processInfo,
) === 0) throw new Error('CreateProcessW with breakaway failed')
writeFileSync(process.argv[2] as string, String(processInfo.readUInt32LE(PROCESS_ID_OFFSET)))
setInterval(() => {}, 1_000)
