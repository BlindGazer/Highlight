---
name: code-review
description: Technical criteria for the assigned Highlight Code Reviewer to review submitted Rust/GPUI/Win32 changes or inspect a named code scope. Does not assign the reviewer role or grant permission to change code.
---

# Code Review Criteria

When launched by the Developer, independently inspect the exact candidate under the [read-only candidate review](../../guides/delivery.md#candidate-handoff-before-task-closure). Return the verdict and evidence directly to the parent; write nothing, including reports, generated test output or handoffs. Do not fix findings or run a watch. In a separately assigned standalone session, write the review result and evidence in `.agents/.handoff/<key>/code-review.md` for the Analyst under [Role Handoffs](../../guides/handoff.md#role-handoffs). Do not edit product code, requirements or mockups. Standalone findings do not assign work to the Developer or replace a planned candidate review. A request to review does not assign a new role. The [Developer skill](../developer-coding/SKILL.md) links to the shared engineering criteria below. For the independent gate and verdict authority see [Code Review](../../guides/handoff.md#code-review).

## Scope

For a submitted change, identify the candidate and affected scenarios. Distinguish introduced regressions from pre-existing problems outside the change. An inspection of a named module without a candidate can yield findings, not task approval. If neither scope nor candidate is known, establish the subject first. Review instructions are documents: route them to the Requirements Reviewer and resulting document findings to the Analyst.

## Review criteria

Start with the required behavior, a plausible regression and the check that would detect it. Apply relevant criteria, not a report section for every group; never omit a required check. Distinguish a code observation from a result observed on the running candidate.

- **Reuse and abstraction.** Look for an existing library operation, function or type implementing the same contract. Consolidate when two places must implement one rule or when sharing demonstrably improves clarity or safety. Equal literals, similar branches or the number of repeats alone are not a reason: a gesture threshold and a panel margin may both be 8 DIP and change independently. Judge a narrow trait by the real boundary it isolates (such as a system dialog), not by the number of implementations.
- **Efficiency and validation.** Identify the path paying for redundant scans, allocation, cloning, blocking or recomputation. Remove dead code and unreachable branches. Omit a repeated check only when its invariant still holds at the point of use. Validate at trust boundaries and after state can change: a window generation checked before enqueue must be checked against the current window when the command runs.
- **Responsibilities and placement.** Keep one reason to change per unit, dependencies in the documented direction and extensions local. Judge module ownership against the [structure guide](../../guides/project.md) and [architecture map](../../../docs/architecture.md#правило-размещения-файлов), not a filename alone. Private unit tests may live alongside the code under `#[cfg(test)]`; integration tests and reusable fixtures belong in `tests/`. Request a move only for a boundary violation or concrete benefit.
- **Rust and Win32.** Propagate reachable failures rather than panicking or silently defaulting. Check bounds, truncating conversions, visibility and ownership. Prefer a borrow or a single owner where possible; do not hold a lock across a callback or blocking wait. Keep `unsafe` narrow and justify its FFI contracts, including pointer validity and lifetime. Verify cleanup of handles, hooks and hotkeys on success, partial initialization, failure and retry.

## Finding format

Record each finding with a stable ID, reviewer state, location and trigger, actual vs. expected behavior, concrete impact, and a check that would confirm a fix. Distinguish blockers, recommendations and missing checks. State the effect on the transition separately from the finding state and the Developer's [response status](../../guides/handoff.md#review-acknowledgment). A preference or an unverified suspicion is not a confirmed defect.

## Verdict

Apply the [independent verdict rules](../../guides/handoff.md#code-review). Where evidence is missing, name the check and the result needed to resume. For example, a green test on a superseded candidate does not establish either a regression or a pass for changed behavior on the replacement.
