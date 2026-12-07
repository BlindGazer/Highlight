---
name: commit
description: Commit changes to git using the standard one-line message format "{change number} {task number} Short description in one line". Use when completing a task item or when asked to commit.
---

# Git Commit Format

Use this skill on an explicit commit request or immediately after completing, verifying, and checking off an OpenSpec task in `tasks.md`.

## Message Format

Write a single-line message in English:

```text
{change number} {task number} Short description in one line
```

- `change number`: the change identifier, such as `h1` for `h1-mvp`.
- `task number`: the item number, such as `1.1` or `2.1`, or the task code supplied by the user. Do not repeat the change number if the supplied code already includes it.
- Example: `h1 1.1 base project created`.

## Rules

- Run `git status --short` before staging. On task completion, stage and commit only files or hunks belonging to that task. On an explicit commit request, use the requested scope.
- On a manual `/commit` with no narrower scope, include all current committable changes. Use the standard format when both identifiers are known; otherwise use just the short English description. Do not invent an identifier.
- Never stage or commit secrets, keys, or tokens. Do not include ignored or session-local files. Inspect the actual staged diff before committing. If unrelated staged changes cannot be safely isolated, stop rather than committing them or altering someone else's index.
- Never bypass Git hooks (`--no-verify` is forbidden). Do not push, amend, or force-push unless explicitly requested.
- Follow [no-fancy-symbols](../../rules/no-fancy-symbols.md) in commit messages.
