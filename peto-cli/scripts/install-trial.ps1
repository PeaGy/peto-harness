<#
Installs this checkout's `peto` beside the released one, as `peto-moi`, for trying it on real work.
Nothing of the released CLI or the desktop app changes. Run again to update. -Engine names an unpacked desktop build.

The engine is copied, not shared: Windows cannot replace a folder whose programs are running, so a background engine
started from the app's own folder would block the app's updates.
#>
param(
    [string]$Engine = (Join-Path $PSScriptRoot '..\..\..\peto-harness\apps\desktop\.desktop-build\targets\win-x64\unsigned-artifacts\win-unpacked'),
    [switch]$KeepEngine
)
$ErrorActionPreference = 'Stop'
$root = Join-Path $env:LOCALAPPDATA 'PetoAgent'
$target = Join-Path $root 'next'
$program = Join-Path $target 'peto-moi.exe'

Push-Location (Join-Path $PSScriptRoot '..')
try {
    & (Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe') build --release -p peto
    if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
} finally { Pop-Location }

# A running background engine holds both the program and the engine files.
if (Test-Path $program) { & $program engine stop | Out-Null }
New-Item -ItemType Directory -Force -Path $target, (Join-Path $target 'engine'), (Join-Path $root 'bin') | Out-Null
Copy-Item (Join-Path $PSScriptRoot '..\target\release\peto.exe') $program -Force

if (-not $KeepEngine) {
    $Engine = (Resolve-Path $Engine).Path
    # The Python runtime and translations serve the app's window and Office skills only.
    robocopy $Engine (Join-Path $target 'engine\app') /MIR /NFL /NDL /NJH /NJS /NP /XD (Join-Path $Engine 'locales') (Join-Path $Engine 'resources\runtime') | Out-Null
    if ($LASTEXITCODE -ge 8) { throw "robocopy failed ($LASTEXITCODE)" }
    $manifest = @{
        command = 'app/Peto Agent.exe'
        args    = @('--expose-internals')
        env     = @{ ELECTRON_RUN_AS_NODE = '1' }
        anchor  = 'app/resources/app.asar/dsh/node_modules/@deepseek-ai/dsh/package.json'
    } | ConvertTo-Json
    [IO.File]::WriteAllText((Join-Path $target 'engine\engine.json'), $manifest)
}
[IO.File]::WriteAllText((Join-Path $root 'bin\peto-moi.cmd'), "@`"%~dp0..\next\peto-moi.exe`" %*`r`n")
Write-Host "peto-moi $((& $program --version) -replace '^peto ')" -ForegroundColor Green
