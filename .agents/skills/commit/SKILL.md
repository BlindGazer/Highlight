---
name: commit
description: Commit changes to git using the standard one-line message format "{change number} {task number} Short description in one line". Use when completing a task item or when asked to commit.
---

# Git Commit Format

Use this skill on an explicit local commit request or to commit a verified task together with its closure and restart record. Review the uncommitted task snapshot first; do not create candidate branches or commit merely to request review.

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
- Verify the launch branch before staging. A manual `/commit` still covers only the active task, never unrelated pending changes. Commit its tested result, status and next action locally before advancing. Use the standard format when both identifiers are known; otherwise use just the short English description. Do not invent an identifier.
- Never stage or commit secrets, keys, or tokens. Do not include ignored or session-local files. Inspect the actual staged diff before committing, including additions absent from the working tree. Apply the [architecture map rules](../../../docs/architecture.md#правило-размещения-файлов): do not commit while prohibited temporary outputs remain staged. If the staged changes are not yours, coordinate their removal instead of altering another session's index.
- Never bypass Git hooks (`--no-verify` is forbidden). Never push (including force-push), create/switch branches, create a worktree or write to GitHub as Developer. Do not amend a closed task or rewrite prior history. A release decision is not an exception.
- Follow [no-fancy-symbols](../../rules/no-fancy-symbols.md) in commit messages.
