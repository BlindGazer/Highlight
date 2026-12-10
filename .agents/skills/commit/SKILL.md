---
name: commit
description: Create a local Git commit only on explicit owner request, using a short, one-line English message.
---

# Git Commit Format

Use this skill only on an explicit request from the owner to create a local Git commit.

## Message Format

Write a short, descriptive, single-line message in English, for example:
```text
{change number} Clarify installer launch instructions
```
- `change number`: the change identifier, such as `h1` for `h1-mvp`.

## Rules

- Run `git status --short` before staging. Review the current changes, stage only the files or hunks within the requested scope, and leave unrelated changes untouched. If unrelated changes are already staged, coordinate with the index owner before proceeding; do not alter another session's staged work.
- Never stage or commit secrets, keys, or tokens. Do not include ignored or session-local files. Inspect the actual staged diff before committing, including additions absent from the working tree. Apply the [architecture map rules](../../../docs/architecture.md#правило-размещения-файлов): do not commit while prohibited temporary outputs remain staged.
- Never bypass Git hooks (`--no-verify` is forbidden). Never push (including force-push), create/switch branches, create a worktree or write to GitHub as Developer. Do not amend commits or rewrite prior history. A release decision is not an exception.
- Follow [no-fancy-symbols](../../rules/no-fancy-symbols.md) in commit messages.
