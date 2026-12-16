import { join, parse, resolve } from 'node:path'
import { describe, expect, it } from 'vitest'
import { directorySessionGrant } from '../src/session-grant.ts'

const root = parse(resolve('/')).root
const home = join(root, 'users', 'an')

describe('directorySessionGrant', () => {
  it('names the file directory and is covered by a grant of any ancestor', () => {
    const file = directorySessionGrant(join(home, 'lab', 'api', 'Dto', 'User.cs'), home)
    const project = directorySessionGrant(join(home, 'lab', 'api', 'Program.cs'), home)
    expect(file?.scope).toEqual({ kind: 'directory', directory: join(home, 'lab', 'api', 'Dto') })
    expect(file?.keys).toContain(project?.keys[0])
    expect(project?.keys).not.toContain(file?.keys[0])
  })

  it('does not treat a sibling with the same prefix as covered', () => {
    const granted = directorySessionGrant(join(home, 'lab', 'a.txt'), home)
    expect(directorySessionGrant(join(home, 'lab-2', 'a.txt'), home)?.keys).not.toContain(granted?.keys[0])
  })

  it.each([join(root, 'a.txt'), join(root, 'users', 'a.txt'), join(home, 'a.txt')])('offers nothing for %s', (path) => {
    expect(directorySessionGrant(path, home)).toBeUndefined()
  })

  it('compares Windows paths without case', () => {
    const lower = directorySessionGrant(join(home, 'lab', 'a.txt'), home)
    const upper = directorySessionGrant(join(home, 'LAB', 'a.txt'), home)
    expect(lower?.keys[0] === upper?.keys[0]).toBe(process.platform === 'win32')
  })
})
