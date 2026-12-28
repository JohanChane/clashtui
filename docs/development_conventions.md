# Clashtui Development Conventions

## Branch Management

| Branch  | Purpose               |
| ------- | --------------------- |
| `main`  | Main branch, stable   |
| `dev`   | Development branch    |

## Branch Naming Convention

Recommended format (reusing the same `<type>` prefixes as Commit Conventions):

```
<type>/<short-description>
```

Common prefixes:
- `feat` — New features or user-facing enhancements
- `fix` — Bug fixes
- `refactor` — Code refactoring without behavior changes
- `perf` — Performance optimizations
- `docs` — Documentation updates
- `chore` — Tooling, dependencies, or maintenance (also `ci`, `test`)
- `<short-description>` — Short lowercase description, separated by hyphens

Examples:

```
feat/add-proxy-provider
fix/dns-leak
refactor/config-parser
docs/update-install-guide
```

Reference related issues in the PR description or commit message (e.g., `Closes #42`, `Refs #15`) rather than in the branch name.

## Commit Conventions

### Commit Message Format

Follow the [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/) specification:

```
<type>[optional scope]: <description>

[optional body]

[optional footer(s)]
```

#### Type

| type       | Description                                 |
| ---------- | ------------------------------------------- |
| `feat`     | New feature or user-facing enhancement      |
| `fix`      | Bug fix                                     |
| `refactor` | Code refactoring                            |
| `perf`     | Performance optimization                    |
| `docs`     | Documentation                               |
| `test`     | Testing                                     |
| `ci`       | CI/CD                                       |
| `chore`    | Build, tooling, or dependency maintenance   |

Examples:

```
feat: add proxy provider support

fix(config): correct DNS rule parsing

perf(ui): optimize connection list rendering
```

- For breaking changes, append `!` after the type/scope (e.g., `feat!:`, `refactor(config)!:`) or add `BREAKING CHANGE:` in the footer.
- Reference related issues in the body: `Closes #42` or `Refs #15`.

## CHANGELOG

A `CHANGELOG.md` is maintained at the project root, following the [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) format.

### When to Update

Update the CHANGELOG **when releasing a new version**. Before tagging a release, summarize changes since the last release into `CHANGELOG.md`, grouped as follows:

| Group        | Description              |
| ------------ | ------------------------ |
| `Added`      | New features             |
| `Changed`    | Changes in functionality |
| `Deprecated` | Soon-to-be removed       |
| `Removed`    | Removed features         |
| `Fixed`      | Bug fixes                |
| `Security`   | Security fixes           |

Do not modify CHANGELOG in daily commits — only update it at release time. Since commit messages follow Conventional Commits, tools like [git-cliff](https://github.com/orhun/git-cliff) can auto-generate the changelog.

## Git Hooks

Run once after cloning, from the repository root:

```bash
tools/githook install
```

On Windows (PowerShell):

```powershell
.\tools\githook.ps1 install
```

Check manually (use Git Bash on Windows):

```bash
sh .githooks/pre-commit
sh .githooks/pre-push
```
