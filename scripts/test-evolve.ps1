# Run after building Brain. Git and GitHub CLI are local test doubles with no network access.
param([string]$Binary = "$PSScriptRoot\..\src-tauri\target\debug\Brain.exe")
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$exe = (Resolve-Path -LiteralPath $Binary).Path
$root = Join-Path ([IO.Path]::GetTempPath()) ("brain-evolve-" + [guid]::NewGuid())
$oldPath = $env:PATH
$oldCase = $env:BRAIN_TEST_CASE
New-Item -ItemType Directory -Path $root | Out-Null
Push-Location $root
try {
    New-Item -ItemType Directory -Path '.git', '.github/workflows' | Out-Null
    Copy-Item "$PSScriptRoot/../.github/workflows/release.yml" '.github/workflows/release.yml'
    @'
using System;
using System.IO;
class Fixture {
    static int Main(string[] args) {
        string mode = Environment.GetEnvironmentVariable("BRAIN_TEST_CASE");
        string cmd = String.Join(" ", args);
        File.AppendAllText("calls.txt", cmd + "\n");
        if (cmd.StartsWith("remote get-url")) Console.WriteLine("https://github.com/example/demo.git");
        if (cmd.StartsWith("branch")) {
            if (mode == "git-error") return 1;
            Console.WriteLine(mode == "wrong-branch" ? "other" : "main");
        }
        if (cmd.StartsWith("status")) {
            if (mode == "status-error") return 1;
            Console.Write(mode == "dirty" ? " M package.json\0" : "M  unrelated.txt\0");
        }
        if (cmd.StartsWith("rev-parse")) Console.WriteLine("abcdef0123");
        if (cmd.StartsWith("diff --cached --quiet")) return 1;
        if (cmd.StartsWith("repo view")) {
            if (mode == "auth-error") return 1;
            Console.WriteLine(mode == "read-only" ? "READ" : "WRITE");
        }
        if (cmd.StartsWith("release list")) Console.WriteLine("[]");
        if (cmd.StartsWith("release view")) {
            if (!cmd.Contains("assets")) {
                if (mode == "duplicate") return 0;
                Console.Error.WriteLine(mode == "lookup-error" ? "connection failed" : "release not found");
                return 1;
            }
            if (mode == "missing") return 1;
            Console.WriteLine("{\"tagName\":\"v1.0.1\",\"isDraft\":false,\"url\":\"https://example.invalid/release\",\"assets\":[{\"name\":\"demo.zip\"}]}");
        }
        if (cmd.StartsWith("run list")) Console.WriteLine(cmd.EndsWith("url")
            ? "[{\"databaseId\":42,\"headSha\":\"abcdef0123\",\"url\":\"https://example.invalid/run\"}]" : "[]");
        if (cmd.StartsWith("run watch") && mode == "ci-failure") return 1;
        return 0;
    }
}
'@ | Set-Content -LiteralPath Fixture.cs
    & "$env:windir\Microsoft.NET\Framework64\v4.0.30319\csc.exe" /nologo /out:git.exe Fixture.cs
    if ($LASTEXITCODE) { throw 'Cannot compile test doubles.' }
    Copy-Item git.exe gh.exe
    $env:PATH = $root
    foreach ($case in 'git-error','status-error','wrong-branch','dirty','auth-error','read-only','lookup-error','duplicate','ci-failure','missing','success') {
        $env:BRAIN_TEST_CASE = $case
        '{"name":"demo","version":"1.0.0"}' | Set-Content package.json -Encoding ascii
        '' | Set-Content calls.txt
        $output = & $exe release . patch --watch --json
        $code = $LASTEXITCODE
        $result = $output | ConvertFrom-Json
        $calls = Get-Content calls.txt -Raw
        $started = $case -in 'success','missing','ci-failure'
        if (!$result -or ($code -eq 0) -ne ($case -eq 'success')) { throw "$case unexpected result $output" }
        if ($started) {
            if ($calls -notmatch '(?m)^commit --only .* -- package.json$' -or $calls -notmatch '(?m)^run watch 42 ') {
                throw "$case unexpected release commands $calls"
            }
            if ($case -eq 'success' -and (!$result.ok -or !$result.release_url -or $result.assets[0] -ne 'demo.zip')) {
                throw "Missing release metadata $output"
            }
            if ($case -ne 'success' -and ($result.ok -or !$result.error)) { throw "$case false success" }
        } elseif ($calls -match '(?m)^(add|commit|push|workflow run) ' -or (Get-Content package.json -Raw | ConvertFrom-Json).version -ne '1.0.0') {
            throw "$case mutated the fixture before passing preflight"
        }
        Write-Output "PASS $case"
    }
} finally {
    $env:PATH = $oldPath
    $env:BRAIN_TEST_CASE = $oldCase
    Pop-Location
    if ((Resolve-Path -LiteralPath $root).Path -eq $root -and (Split-Path $root -Leaf) -match '^brain-evolve-[a-f0-9-]{36}$') {
        Remove-Item -LiteralPath $root -Recurse -Force
    }
}
