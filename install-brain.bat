@echo off
setlocal
rem Thin launcher: every command is implemented by Brain.exe (src-tauri/src/cli.rs),
rem so the fingerprint, sync and skills logic exists only once.
rem The PowerShell payload below is extracted to a unique temp .ps1 and run with -File.
set "BRAIN_SCRIPT_DIR=%~dp0"
set "BRAIN_SELF=%~f0"
set "BRAIN_PS1="
for /f "usebackq delims=" %%T in (`powershell.exe -NoProfile -ExecutionPolicy Bypass -Command "$l=[IO.File]::ReadAllLines($env:BRAIN_SELF,[Text.Encoding]::UTF8);$i=[Array]::IndexOf($l,'# --- POWERSHELL_START ---');if($i -lt 0){exit 1};$t=Join-Path ([IO.Path]::GetTempPath()) ('brain-launcher-'+[Guid]::NewGuid().ToString('N')+'.ps1');[IO.File]::WriteAllLines($t,$l[($i+1)..($l.Length-1)],[Text.UTF8Encoding]::new($false));Write-Output $t"`) do set "BRAIN_PS1=%%T"
if not defined BRAIN_PS1 (
    echo [Brain] Failed to extract launcher payload.
    exit /b 1
)
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%BRAIN_PS1%" %*
set "BRAIN_RC=%ERRORLEVEL%"
if exist "%BRAIN_PS1%" del /f /q "%BRAIN_PS1%" >nul 2>&1
exit /b %BRAIN_RC%
# --- POWERSHELL_START ---
$ErrorActionPreference = 'Stop'
$ScriptDir = $env:BRAIN_SCRIPT_DIR.TrimEnd('\', '/')

# Old command names map onto the Brain.exe CLI.
$argv = @($args)
if ($argv.Count -eq 0) { $argv = @('install') }
elseif ($argv[0] -eq 'check-all') {
    $rest = if ($argv.Count -gt 1) { $argv[1..($argv.Count - 1)] } else { @() }
    $argv = @('check', '--all') + $rest
}

$candidates = @(
    $env:BRAIN_EXE,
    (Join-Path $ScriptDir 'src-tauri\target\release\Brain.exe'),
    (Join-Path $ScriptDir 'src-tauri\target\debug\Brain.exe'),
    (Join-Path $env:LOCALAPPDATA 'Programs\Brain\Brain.exe')
)
$onPath = Get-Command 'Brain.exe' -ErrorAction SilentlyContinue
if ($onPath) { $candidates += $onPath.Source }
$exe = $candidates | Where-Object { $_ -and (Test-Path -LiteralPath $_ -PathType Leaf) } | Select-Object -First 1

if ($exe) {
    # Pipe through so the GUI-subsystem exe writes to this console.
    & $exe @argv | Out-Host
    exit $LASTEXITCODE
}

$manifest = Join-Path $ScriptDir 'src-tauri\Cargo.toml'
$cargo = Get-Command 'cargo' -ErrorAction SilentlyContinue
if ($cargo -and (Test-Path -LiteralPath $manifest -PathType Leaf)) {
    $distDir = Join-Path $ScriptDir 'dist'
    if (-not (Test-Path -LiteralPath $distDir -PathType Container)) {
        $npm = Get-Command 'npm' -ErrorAction SilentlyContinue
        if (-not $npm) {
            Write-Error 'Frontend dist/ is missing and npm is not on PATH. Install Node.js (or run npm ci && npm run build) before building Brain.exe.'
            exit 1
        }
        Push-Location -LiteralPath $ScriptDir
        try {
            if (-not (Test-Path -LiteralPath (Join-Path $ScriptDir 'node_modules') -PathType Container)) {
                Write-Host 'Installing frontend dependencies (first run only)...'
                & $npm.Source ci
                if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
            }
            Write-Host 'Building frontend dist/ (first run only)...'
            & $npm.Source run build
            if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        } finally {
            Pop-Location
        }
    }
    Write-Host 'Brain.exe not found; building it with cargo (first run only)...'
    & $cargo.Source build --release --manifest-path $manifest
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    & (Join-Path $ScriptDir 'src-tauri\target\release\Brain.exe') @argv | Out-Host
    exit $LASTEXITCODE
}

Write-Error 'Brain.exe not found. Install Brain, set BRAIN_EXE, or run from a cloned Brain repo with Node.js and Rust installed.'
exit 1
