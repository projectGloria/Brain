<div align="center">

<img src="Gloria.png" width="110" alt="Brain icon" />

# Brain

Personal AI coding-agent rule compiler, multi-tool skill sync, and release/dev-tool CLI + desktop app for Windows.

<img src="https://img.shields.io/badge/Rust-Tauri%20v2-FF6B00?style=flat-square" alt="Rust Tauri v2" />
<img src="https://img.shields.io/badge/agents-Claude%20Code%20%7C%20Codex%20%7C%20Antigravity-2b2d34?style=flat-square" alt="Supported Agents" />
<img src="https://img.shields.io/badge/platform-Windows-2b2d34?style=flat-square" alt="Windows" />
<img src="https://img.shields.io/github/last-commit/projectGloria/Brain?style=flat-square&color=FF6B00" alt="Last commit" />

<br /><br />

<img src="docs/assets/banner.svg" alt="Brain banner" width="100%" />

<br /><br />

[Features](#features) • [Desktop App](#desktop-app) • [Screenshots](#screenshots) • [How it works](#how-it-works) • [Installation](#installation) • [Usage](#usage) • [Configuration](#configuration) • [Troubleshooting](#troubleshooting)

</div>

## About

`Brain` ships as a single dual-mode Windows binary (`Brain.exe`): launched with no arguments it opens a Tauri v2 desktop window; launched with a subcommand it runs as a headless CLI (wrapped by `install-brain.bat` and `%USERPROFILE%\.brain\brain.cmd`). It keeps personal coding-agent rules in `brain/*.md`, mirrors them to `%USERPROFILE%\.brain\`, renders `gloria-init-brain` from `brain/init.md` alongside the shared `skills/<name>/` folders for Claude Code, Codex, and Antigravity, compiles `AGENTS.md` + `CLAUDE.md` with deterministic 12-character SHA-256 `<!-- brain-sync: ... -->` fingerprints, generates `gloriaTools/` dev scripts, and orchestrates GitHub releases via `GloriaSetup`.

## Features

- **Dual-mode binary (`Brain.exe`)** — One Rust executable serves both the Tauri v2 desktop UI and the headless CLI (`install`, `check`, `sync`, `release`, `tools`, `hash`), attaching to the parent console when stdout is interactive.
- **Single-source skill rendering & pruning** — `brain install` renders `gloria-init-brain/SKILL.md` from `brain/init.md` (with tool-specific frontmatter for Claude Code, Codex, and Antigravity), copies `gloria-create-tools`, `gloria-github-release`, `gloria-github-repo-about`, and `gloria-github-repo-readme` into `C:\Users\you\.claude\skills\`, `C:\Users\you\.agents\skills\`, and `C:\Users\you\.gemini\config\skills\`, and prunes removed `gloria-*` skills.
- **Deterministic SHA-256 drift checking** — Normalizes rule files to LF, strips trailing newlines, and tracks both brain-rule drift (`brain-sync:`) and repo manifest/workflow drift (`repo:`) alongside a 120-line budget check.
- **Managed mirror with `local-*.md` preservation** — `brain sync` copies `%USERPROFILE%\.brain\*.md` into `<project>/.brain/`, removes deleted master files, preserves untracked `local-*.md` project playbooks, and hides `.brain/` via `.git/info/exclude`.
- **Trait-filtered rule compilation** — Compiles `inline` rules into `## Personal Rules (Brain)` and `reference` playbooks into `## Playbooks (Read Before Task)`, filtering by `apply_when` traits and per-bullet `[trait]` tags while honoring `**<Topic>:**` overrides in `## Repo Guardrails & Gotchas`.
- **Release & dev-tool automation** — `brain release` bumps version manifests, runs pre-flight checks, installs/migrates `.github/workflows/release.yml` from `GloriaSetup`, dispatches and watches GitHub Actions runs, and diagnoses failures; `brain tools` analyzes repo DNA and generates `gloriaTools/*.bat`.

## Desktop App

`npm run tauri:dev` (or the `GloriaSetup` installer from GitHub Releases) opens the Brain desktop UI over the same Rust core:

- **Dashboard** — Scans repositories for `UP TO DATE`, `BRAIN DRIFT`, `REPO DRIFT`, `NO MARKER`, `NO AGENTS.MD`, `OVER BUDGET`, and `ERROR` states, with one-click `brain sync`.
- **Rules** — Edit `brain/*.md` with frontmatter trait controls, live SHA-256 fingerprint previews, and **Compile & Deploy**.
- **Skills** — Edit `skills/*/SKILL.md` across Claude Code, Codex, and Antigravity targets with sync-status inspection.
- **DNA** — Inspects repository stacks and previews/generates tailored `gloriaTools/*.bat` scripts while preserving user-modified tools.
- **Evolve** — Native GitHub release runner with pre-flight checks, live workflow logs, and zero-AI CI failure diagnosis/auto-fixers.
- **Agent Runs & CLIs** — Launch and monitor Claude Code, Codex, and Antigravity CLI sessions, check auth/versions/updates, and edit `settings.json`, `config.json`, `config.toml`, `mcp_config.json`, `CLAUDE.md`, and `AGENTS.md` safely.
- **.gitignore** — Manage the shared `templates/gitignore` draft across tracked repositories.
- **Settings** — Configure the Brain repo path, scan roots, and custom repository paths.

## Screenshots

<p align="center">
  <img src="docs/assets/screenshot-cli.svg" alt="Brain CLI help and check output" width="720" />
  <br />
  <em>CLI output showing subcommands, line budget, and SHA-256 sync marker verification.</em>
</p>

## How it works

```mermaid
flowchart LR
    A["brain/*.md + brain/init.md"] --> B["Brain.exe (install)"]
    B --> C["%USERPROFILE%\\.brain\\ (Master Rules + brain.cmd)"]
    B --> D["skills/ -> Claude Code, Codex, Antigravity"]
    C --> E["brain sync / /gloria-init-brain"]
    D --> E
    E --> F["project/.brain/ (Untracked Mirror)"]
    E --> G["project/AGENTS.md (Max 120 Lines) + CLAUDE.md"]
    G --> H{"brain check"}
    H -- "SHA-256 Match & <= 120 Lines" --> I["UP TO DATE"]
    H -- "Hash Mismatch / Stale Repo" --> J["BRAIN DRIFT / REPO DRIFT"]
```

## Installation

Clone the repository and run `.\install-brain.bat` (or install `Brain_<version>_x64-setup.exe` from GitHub Releases). On a fresh clone without a prebuilt `Brain.exe`, `.\install-brain.bat` requires Node.js (for `npm ci && npm run build`) and Rust (`cargo`) to compile `Brain.exe` on first run:

```powershell
.\install-brain.bat
```

In a single run, `brain install`:
1. Mirrors `brain/*.md` and `brain.cmd` into `C:\Users\you\.brain\`, pruning deleted non-`local-*.md` files.
2. Renders `gloria-init-brain/SKILL.md` from `brain/init.md` and installs all `skills/<name>/` folders into:
   - Claude Code: `C:\Users\you\.claude\skills\<skill>\SKILL.md`
   - Codex: `C:\Users\you\.agents\skills\<skill>\SKILL.md`
   - Antigravity: `C:\Users\you\.gemini\config\skills\<skill>\SKILL.md`
3. Prints the master `<!-- brain-sync: <12-char-sha256> -->` fingerprint and flags unfilled `<...>` stub placeholders.

## Usage

### Headless CLI (`brain` / `.\install-brain.bat`)

All subcommands accept `--json` for machine-readable output.

| Command | Behavior |
|---|---|
| `brain install` | Mirrors `~/.brain/`, renders `gloria-init-brain`, and installs all skills for all 3 tools |
| `brain check [dir]` | Verifies `AGENTS.md` sync marker against the master SHA-256 fingerprint, 120-line cap, and changes to manifests, workflows or detected project traits |
| `brain check --all [root]` | Scans all repositories under `root` and prints a status table |
| `brain sync [dir\|--all [root]] [--accept-repo]` | Mirrors `~/.brain/*.md`, compiles `AGENTS.md` + `CLAUDE.md`, and updates `.git/info/exclude` |
| `brain release [dir] [<x.y.z\|patch\|minor\|major>] [--note TEXT] [--watch]` | Previews or runs the full GitHub release pipeline (`--retry`, `--all --patch --plan`) |
| `brain tools [dir] [--plan] [--only ...]` | Inspects repo DNA and generates `gloriaTools/*.bat` scripts |
| `brain hash [dir]` | Prints the `<!-- brain-sync: <hash> repo: <hash> -->` marker for the target directory |
| `brain remove-legacy` | Removes legacy `agent-context-generator` skill folders |
| `brain help` / `brain --version` | Prints CLI help or installed Brain version |

### Release checks

Run `brain release .` to preview the next version and blockers. Evolve requires a verified `main` branch, an `origin` remote and GitHub write access through `gh`. Commit or stash edits to release manifests, lockfiles and the release workflow before starting. Unrelated local files stay out of the release commit.

A CLI release without `--watch` returns after dispatch. Evolve, `--watch` and batch releases verify the published tag, release URL and assets after CI succeeds. If verification fails, check GitHub before retrying.

After building the debug binary, run `pwsh -NoProfile -File .\scripts\test-evolve.ps1` to exercise release scenarios with simulated Git and GitHub commands. The script uses a temporary directory and the Windows .NET Framework C# compiler.

### Agent Skill (`/gloria-init-brain`)

| Prompt | Behavior |
|---|---|
| `/gloria-init-brain` | Checks `AGENTS.md` status, inspects repo manifests/history, drafts updates, previews the diff, and waits for `apply` before writing |
| `/gloria-init-brain check` | Read-only check reporting whether `AGENTS.md` matches the master brain fingerprint and repo state |
| `/gloria-init-brain learn <rule>` | Stages a new repo guardrail in `AGENTS.md` or global rule in `~/.brain/*.md` + `brain/*.md`, previews the diff, and waits for `apply` |

## Configuration

### Rule File Frontmatter (`brain/*.md`)

Every rule file in `brain/` (except `brain/init.md`) begins with YAML frontmatter:

```yaml
---
apply_when: desktop-gui, windows-app   # traits that activate this file
mode: inline                           # inline | reference
trigger: Before building an installer  # required for mode: reference
---
```

Recognized `apply_when` traits: `always`, `desktop-gui`, `windows-app`, `web-ui`, `browser-extension`, `android-app`, `cli-backend`, `has-github-remote`.

### Per-Bullet Trait Filters

Inside `mode: inline` files, individual bullets can restrict themselves to specific traits with a `[trait]` prefix:

```markdown
- [desktop-gui] **Window Chrome:** Disable native OS titlebars; build an integrated frameless titlebar...
- **Scrollbars:** Ban raw OS scrollbars; use thin (4–6px) themed scrollbars...
```

### Project-Only Playbooks (`local-*.md`)

Syncing `<project>/.brain/` mirrors `~/.brain/` and removes files no longer present in `~/.brain/`. To keep an untracked, project-only playbook in `<project>/.brain/`, prefix its filename with `local-` (for example, `.brain/local-release-notes.md`).

### Repository Layout

- `src-tauri/src/` — Rust core and Tauri v2 backend (`main.rs`, `cli.rs`, `brain_core.rs`, `compile.rs`, `release.rs`, `skills.rs`, `dna.rs`, `gitignore.rs`, `rules.rs`, `clis.rs`, `agent_runs.rs`, `config.rs`).
- `src/` — React + TypeScript UI (`views/`, `components/`, `hooks/`, `styles/theme.css`, `api.ts`, `types.ts`).
- `brain/` — Canonical master rules (`workflow.md`, `commit-and-push.md`, `ui-preferences.md`, `building-the-project.md`, `github-actions.md`) and `init.md`.
- `skills/` — Flat skill folders (`gloria-create-tools`, `gloria-github-release`, `gloria-github-repo-about`, `gloria-github-repo-readme`).
- `gloriaTools/` — Windows-first dev scripts (`check.bat`, `dev.bat`, `pack.bat`, `run.bat`, `stop.bat`, `status.bat`, `menu.bat`, etc.).
- `scripts/` — Local packaging (`package.ps1`) and custom font build scripts (`build-gloria-*.py`).
- `gloria.toml` — GloriaSetup installer manifest (`id`, `name`, `version`, `main_exe`, `icon`, `needs_webview2`, `data_folders`).
- `templates/gitignore` — Shared `.gitignore` draft managed from the desktop app.
- `install-brain.bat` — Thin launcher that locates or builds `Brain.exe` and forwards CLI arguments.

## Troubleshooting

- **Edits to an installed `gloria-init-brain/SKILL.md` disappear after install:** `gloria-init-brain/SKILL.md` is rendered from `brain/init.md` by `skills::render_init_skill`. Edit `brain/init.md` and run `brain install`.
- **Skill rendering throws `Could not find '## Non-Negotiable Rules'`:** `skills.rs` slices `brain/init.md` at the exact `## Non-Negotiable Rules` heading. Keep that heading intact.
- **`brain check .` reports `BRAIN DRIFT`, `NO MARKER`, or `OVER BUDGET`:** Run `brain sync` (for `BRAIN DRIFT`) or `/gloria-init-brain` in the affected repository to refresh `AGENTS.md` within the 120-line cap, then confirm with `brain check .`.
