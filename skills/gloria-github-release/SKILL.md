---
name: gloria-github-release
description: Releases the current projectGloria repo end to end with Brain's `brain release` command - commits and pushes pending changes to main, automatically bumps the patch version unless an explicit version is given, runs `brain release --watch`, fixes code failures and retries, and writes user-facing Patch Notes onto the published GitHub Release. Trigger when the user invokes gloria-github-release or asks to cut/publish a new release.
disable-model-invocation: true
---

# Release a projectGloria repo

Running this skill is the user's request to commit, push, release, and publish patch notes. `brain` = `"%USERPROFILE%\.brain\brain.cmd"`.

0. **Brain check:** check if `.brain/` (with rule files) and `AGENTS.md` exist in the repo root. If either is missing, pause before touching git or releasing and ask: `There's no .brain/ folder or AGENTS.md in this project — want me to initialize Brain here first ("yes"), or continue the release without it ("skip")?`
   - On `yes`: run the `/gloria-init-brain` flow (create `AGENTS.md` + `brain sync --accept-repo`), then continue to step 1.
   - On `skip`: continue to step 1 using `%USERPROFILE%\.brain\` as read-only fallback for playbooks.
1. **Commit and push to `main` first:** check `git status`. If there are uncommitted changes that belong in this release, verify the build and tests pass, commit them on `main` (one plain sentence, no conventional-commit prefixes), and push to `origin main`.
2. **Pick the version without asking:** run `brain release` in the repo root to see the current version and previous release tag.
   - Do **not** ask the user for a version number.
   - If the user explicitly gave a version (e.g. `1.5.0`, `version 1.5.0`, `minor`, `major`), use that.
   - Otherwise, automatically bump the patch number by 1 (`patch`, e.g. `0.5.1` -> `0.5.2`).
3. **Run the release:** run `brain release <version|patch> --watch` in the repo root. Brain bumps every version file, bootstraps/migrates `release.yml` from GloriaSetup, commits only the release files, pushes `main`, dispatches, watches, and auto-fixes formatting, lockfiles and version drift.
4. **Retry on failure:** on `FAILED`, read the printed diagnosis and log lines, fix the code (never the shared `check`/`release` jobs, never pin `gloria-setup`; a broken shared job is GloriaSetup's to fix, so stop and tell the user), commit and push the fix on `main` (`git add <files>`, `git commit -m "<one plain sentence>"`, `git push origin main`), then run `brain release --retry --watch`. Stop after 3 failed attempts and report why.
5. **Write Patch Notes to the GitHub Release:** once Brain prints `Released v<version>`, inspect the changes since the previous release tag (`git log <prev_tag>..HEAD --oneline`, excluding the `Release <version>.` version-bump commit) and draft clear, concise, user-facing markdown **Patch Notes** (grouped bullet points of what is new, improved, or fixed). Read the existing release body (`gh release view v<version> --json body -q .body`), prepend the Patch Notes above any GloriaSetup footer line, and update the release with `gh release edit v<version> --notes "<body with patch notes>"`.
6. **Report:** output the release URL, assets, and the published Patch Notes.

Never create tags or releases by hand, never create branches. Playbooks: `.brain/github-actions.md` and `.brain/building-the-project.md` (fallback if `.brain/` is absent: `%USERPROFILE%\.brain\github-actions.md` and `%USERPROFILE%\.brain\building-the-project.md`).
