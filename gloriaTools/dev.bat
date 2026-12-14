@echo off
setlocal
set "GLORIA_TOOL_DIR=%~dp0"
set "GLORIA_SELF=%~f0"
set "GLORIA_PS1="
for /f "usebackq delims=" %%T in (`powershell.exe -NoProfile -ExecutionPolicy Bypass -Command "$l=[System.IO.File]::ReadAllLines($env:GLORIA_SELF,[System.Text.Encoding]::UTF8);$i=[Array]::IndexOf($l,'# --- POWERSHELL_START ---');if($i -lt 0 -or ($i+1) -ge $l.Length){exit 1};$t=Join-Path ([System.IO.Path]::GetTempPath()) ('gloria-tool-'+[Guid]::NewGuid().ToString('N')+'.ps1');[System.IO.File]::WriteAllLines($t,$l[($i+1)..($l.Length-1)],[System.Text.UTF8Encoding]::new($false));Write-Output $t"`) do set "GLORIA_PS1=%%T"
if not defined GLORIA_PS1 (
	echo [gloriaTools] Failed to initialize script runner.
	exit /b 1
)
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%GLORIA_PS1%" %*
set "EXIT_CODE=%ERRORLEVEL%"
if exist "%GLORIA_PS1%" del /f /q "%GLORIA_PS1%" >nul 2>&1
if not "%EXIT_CODE%"=="0" (
	echo.
	echo [gloriaTools] Command failed with exit code %EXIT_CODE%.
	if /I not "%CI%"=="true" if not defined GLORIA_NESTED (
		setlocal EnableDelayedExpansion
		set "_gcmd=!CMDCMDLINE!"
		if not "!_gcmd:%~nx0=!"=="!_gcmd!" pause
		endlocal
	)
)
exit /b %EXIT_CODE%
# --- POWERSHELL_START ---
# Description: Smart Tauri + Vite dev runner with automatic free-port selection
# gloria-dna-hash: 7c33496eef26
$ErrorActionPreference = 'Stop'
$RepoRoot = Split-Path -Parent $env:GLORIA_TOOL_DIR.TrimEnd('\', '/')
Set-Location -LiteralPath $RepoRoot

$startPort = 1420
$extraArgs = @()
for ($i = 0; $i -lt $args.Count; $i++) {
	$a = [string]$args[$i]
	if ($a -eq '--port' -and ($i + 1) -lt $args.Count) {
		$parsed = 0
		if (-not [int]::TryParse([string]$args[$i + 1], [ref]$parsed) -or $parsed -lt 1 -or $parsed -gt 65535) { throw "Invalid port: $($args[$i + 1])" }
		$startPort = $parsed
		$i++
	} elseif ($a -like '--port=*') {
		$parsed = 0
		if (-not [int]::TryParse($a.Substring(7), [ref]$parsed) -or $parsed -lt 1 -or $parsed -gt 65535) { throw "Invalid port: $a" }
		$startPort = $parsed
	} else {
		$extraArgs += $a
	}
}

if (-not (Test-Path -LiteralPath (Join-Path $RepoRoot 'node_modules'))) {
	if (Test-Path -LiteralPath (Join-Path $RepoRoot 'package-lock.json')) {
		Write-Host '[dev] node_modules missing; running npm ci...' -ForegroundColor Yellow
		& npm ci
	} else {
		Write-Host '[dev] node_modules missing; running npm install...' -ForegroundColor Yellow
		& npm install
	}
	if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

function Test-PortFree([int]$Port) {
	$active = [System.Net.NetworkInformation.IPGlobalProperties]::GetIPGlobalProperties().GetActiveTcpListeners()
	foreach ($ep in $active) { if ($ep.Port -eq $Port) { return $false } }
	$listener = $null
	try {
		$listener = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, $Port)
		$listener.Start()
		return $true
	} catch { return $false } finally {
		if ($listener) { try { $listener.Stop() } catch {} }
	}
}

$chosenPort = $null
for ($p = $startPort; $p -le ($startPort + 50) -and $p -le 65535; $p++) {
	if (Test-PortFree $p) { $chosenPort = $p; break }
}
if (-not $chosenPort) { throw "No free port found in range $startPort..$($startPort + 50)." }
if ($chosenPort -ne $startPort) {
	Write-Host "[dev] Port $startPort is busy -> selected free port $chosenPort" -ForegroundColor Cyan
} else {
	Write-Host "[dev] Using port $chosenPort" -ForegroundColor Green
}

$sha = [System.Security.Cryptography.SHA256]::Create()
try { $repoHash = ([BitConverter]::ToString($sha.ComputeHash([System.Text.Encoding]::UTF8.GetBytes($RepoRoot.ToLowerInvariant()))) -replace '-','').Substring(0,8).ToLowerInvariant() } finally { $sha.Dispose() }
$tmpConfig = Join-Path $env:TEMP ("gloria-tauri-dev-$repoHash-$chosenPort-$([guid]::NewGuid().ToString('N').Substring(0,8)).json")
$cfgObj = @{ build = @{ devUrl = "http://localhost:$chosenPort"; beforeDevCommand = "npx vite --port $chosenPort --strictPort" } }
[System.IO.File]::WriteAllText($tmpConfig, ($cfgObj | ConvertTo-Json -Depth 5), (New-Object System.Text.UTF8Encoding($false)))
try {
	& npx tauri dev --config $tmpConfig @extraArgs
	exit $LASTEXITCODE
} finally {
	if (Test-Path -LiteralPath $tmpConfig) { Remove-Item -LiteralPath $tmpConfig -Force -ErrorAction SilentlyContinue }
}
