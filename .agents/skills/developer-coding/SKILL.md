---
name: developer-coding
description: Implementation instructions for the assigned Highlight Developer. Use before starting or resuming implementation or editing code. Does not assign the role or authorize publication.
---

# Developer Coding Standards

## Check that the work is useful

Before starting any task, implementation change, or verification step, identify what it adds, which concrete failure it addresses or would distinguish, and whether existing evidence already covers it on the relevant candidate. Before asking the owner to run a check, apply the same test yourself. If a step is redundant or cannot establish the claimed result, explain why and propose a better check or a revision to the requirement. Do not carry it out mechanically or let it block independent work. Do not report an unverified result as a pass or silently waive a required criterion; raise the proposed change with the Analyst.

## Start from behavior

Read the active OpenSpec task, its requirement and the affected scenarios. Before editing, identify the observable result, a behavior that could regress, and a check that would distinguish correct from incorrect behavior. Implement the normal path, reachable errors and recovery; a successful compile alone answers none of those questions.

When unsure whether a solution is correct or applies here, [search online and check primary sources](../../../AGENTS.md#research-before-guessing-all-roles) before recommending, implementing or retrying it. Do not wait for the first failure.

## Standards

Apply the shared [technical criteria](../code-review/SKILL.md#review-criteria) while designing and implementing, not just after receiving findings. Use them as engineering criteria, not as authority to act as the reviewer. Follow the [structure guide](../../guides/project.md) for module responsibilities, language and documentation, and the [architecture map](../../../docs/architecture.md#правило-размещения-файлов) for placement. When a documented module boundary changes, update the map; moving an implementation within an existing rule does not require rewriting that rule. If the rule itself needs to change, raise it with its owner instead of editing another role's instructions.

Before a build, test or launch, check where the command and its children write, including caches, temporary fixtures and registry entries. Keep normal project build outputs in `target/`; use the [reported per-run folder](../../../docs/architecture.md#временные-файлы-агентов) for agent scratch files. Redirect external writes or obtain [direct owner approval](../../../AGENTS.md#scope-of-approval-all-roles) before proceeding.

## Before handoff: self-check

Inspect the diff, exercise the affected scenarios and fix confirmed problems before submitting. Follow [candidate handoff before task closure](../../guides/delivery.md#candidate-handoff-before-task-closure): submit the candidate with commands, results and limitations while the task is **unchecked**. Green local tests without an independent verdict are a submission, not a closure record. Use the linked procedure for final closure after review, delivery and cleanup.

## Handling review findings

The only incoming assignment or correction is the Analyst's `analyst-to-developer.md`. Follow its plan: launch independent read-only Designer and Code Reviewer subagents for their assigned checks on the same identified candidate. Their direct replies are evidence, not new assignments. Apply the [candidate review procedure](../../guides/delivery.md#candidate-handoff-before-task-closure): verify findings, fix confirmed defects, retest and commission independent re-review on the replacement before closure. If a finding remains disputed or a required check or correction is impossible, keep the task open and report in both `developer-to-analyst.md` and the owner's chat why it stopped, the evidence and whose specific action will unblock it.
