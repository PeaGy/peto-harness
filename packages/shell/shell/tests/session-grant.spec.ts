import { describe, expect, it } from 'vitest'
import { commandSessionGrant } from '../src/index.ts'

const scope = (command: string, dialect: 'bash' | 'pwsh' = 'pwsh') => commandSessionGrant(command, dialect, '/project').scope
const program = (command: string) => ({ kind: 'command', command })
const exact = { kind: 'exact-command' }

describe('commandSessionGrant', () => {
  it.each([
    ['pytest -q tests', 'pytest'],
    ['& "C:\\Project\\.venv\\Scripts\\python.exe" -m pytest -q --tb=line', 'python -m pytest'],
    ['$base = Join-Path (Get-Location) \'.tmp\\base\'; & "C:\\p\\python.exe" -m pytest --basetemp="$base" -q 2>&1 | Select-Object -Last 20', 'python -m pytest'],
    ['dotnet build "C:\\Lab (1)\\Máy tính\\App.csproj" --nologo', 'dotnet build'],
    ['Set-Location -LiteralPath "C:\\app"; npm run test:unit 2>$null', 'npm run test:unit'],
    ['cd frontend && npm test', 'npm test'],
  ])('recognizes the program of %s', (command, expected) => {
    expect(scope(command)).toEqual(program(expected))
  })

  it.each([
    ['cd frontend && vitest run 2>&1 | tail -n 40', 'vitest'],
    ['python3 -m pytest "$TARGET" 2>/dev/null | head -20', 'python3 -m pytest'],
    ['./gradlew build', 'gradlew build'],
  ])('recognizes the bash program of %s', (command, expected) => {
    expect(scope(command, 'bash')).toEqual(program(expected))
  })

  it.each([
    'Copy-Item a.dll b.dll -Force',
    'git push origin main',
    'python -c "import os"',
    'python script.py',
    'npm install left-pad',
    'constructor build',
    'pytest; Remove-Item x',
    'Remove-Item x; pytest',
    'pytest || Remove-Item x',
    'pytest & Remove-Item x',
    'pytest | Set-Content out.txt',
    'pytest > out.txt',
    'pytest (Remove-Item x)',
    'pytest "$(Remove-Item x)"',
    'pytest "`"" ; Remove-Item x #"',
    "pytest #'\nRemove-Item x\n#'",
    'pytest “a"; Remove-Item x; "b”',
    'pytest --% " & Remove-Item x',
    '"pytest" -q',
    '& $tool test',
    '$env:PATH = "C:\\x"; pytest',
    'cd a; cd b; pytest',
    'pytest "unterminated',
    'pytest -q; ',
    '',
  ])('offers only the exact PowerShell command for %j', (command) => {
    expect(scope(command)).toEqual(exact)
  })

  it.each([
    'PATH=/x pytest',
    'pytest \\" ; rm x ; \\"',
    "pytest $'a\\'; rm x #'",
    'pytest `rm x`',
    'pytest "$(rm x)"',
    'pytest <(rm x)',
    'pytest | sh',
    'base="x"; pytest',
  ])('offers only the exact bash command for %j', (command) => {
    expect(scope(command, 'bash')).toEqual(exact)
  })

  it('shares one key between invocations of a program and separates programs, interpreters, and directories', () => {
    const first = (command: string, directory = '/project') => commandSessionGrant(command, 'pwsh', directory).keys[0]
    expect(first('pytest a')).toBe(first('pytest b -q'))
    expect(first('dotnet build a')).not.toBe(first('dotnet test a'))
    expect(first('& "C:\\a\\python.exe" -m pytest')).not.toBe(first('& "C:\\b\\python.exe" -m pytest'))
    expect(first('pytest')).not.toBe(first('pytest', '/other'))
    expect(first('cd a; pytest')).not.toBe(first('cd b; pytest'))
    expect(first('Copy-Item a b')).toBe(first('Copy-Item a b'))
    expect(first('Copy-Item a b')).not.toBe(first('Copy-Item a c'))
    expect(commandSessionGrant('pytest', 'pwsh', undefined).keys).toHaveLength(2)
  })
})
