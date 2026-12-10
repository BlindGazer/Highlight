---
name: developer-coding
description: Implementation instructions for the assigned Highlight Developer. Use before starting or resuming implementation or editing code. Does not assign the role or authorize publication.
---

# Developer Coding Standards

## Start from behavior

Read the active OpenSpec task, its requirement and the affected scenarios. Before editing, identify the observable result, a behavior that could regress, and a check that would distinguish correct from incorrect behavior. Implement the normal path, reachable errors and recovery; a successful compile alone answers none of those questions.

If the implementation path is unknown or a fix fails in the reported scenario, apply [research before guessing](../../../AGENTS.md#research-before-guessing-all-roles) before the next code change.

## Standards

Apply the shared [technical criteria](../code-review/SKILL.md#review-criteria) while designing and implementing, not just after receiving findings. Use them as engineering criteria, not as authority to act as the reviewer. Follow the [structure guide](../../guides/project.md) for module responsibilities, language and documentation, and the [architecture map](../../../docs/architecture.md#правило-размещения-файлов) for placement. When a documented module boundary changes, update the map; moving an implementation within an existing rule does not require rewriting that rule. If the rule itself needs to change, raise it with its owner instead of editing another role's instructions.

## Before handoff: self-check

Inspect the diff, exercise the affected scenarios and fix confirmed problems before submitting. Follow [candidate handoff before task closure](../../guides/delivery.md#candidate-handoff-before-task-closure): submit the candidate with commands, results and limitations while the task is **unchecked**. Green local tests without an independent verdict are a submission, not a closure record. Use the linked procedure for final closure after review, delivery and cleanup.

## Handling review findings

Respond in the Developer's own exchange file under [Review Acknowledgment](../../guides/handoff.md#review-acknowledgment). Verify the finding against the actual change, fix confirmed defects, rerun affected checks and return the result to the assigned Code Reviewer. Follow [Review Decisions](../../guides/handoff.md#review-decisions) for disagreements. Never issue the independent verdict yourself.
