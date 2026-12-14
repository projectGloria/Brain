---
apply_when: always
mode: inline
---
- **Git Branching:** Never create new branches or git worktrees. Always work directly on `main` until explicitly told otherwise.
- **Versioning:** Never bump versions during normal work. `/gloria-github-release` sets the version in every version file at once (auto-bumping patch unless the user gives an explicit version); keep version files in sync with each other otherwise.
