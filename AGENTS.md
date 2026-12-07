# Highlight Project Rules

## Session Start

1. Read `README.md` for the stage and its single next action. Read `docs/product.md` and the linked materials for the active change. Old chats are not specifications.
2. The owner sets the goal, approves scope and mockups, and checks builds. Agents define testable scenarios, maintain documents, and offer options for consequential choices.
3. Before presenting questions, requirements, documents, or conclusions, check your draft and ask an independent subagent to look for concrete errors and contradictions. Reviewers do not duplicate work or delegate further reviews. At a stage boundary, have the actual result reviewed. Do not claim a review that did not happen.
4. Do not ask what the project has already decided or an experiment can answer. For an unresolved decision affecting the user outcome, ask one question with options, consequences, and a recommendation. Record unresolved conflicts in the active proposal: competing expectations, decision owner, and blocked work. Pause only dependent work; make reversible technical choices yourself.

## Role Handoffs

The Analyst owns requirements and plans; the Developer writes code. The feature key is the full suffix of the current `feature/<key>` branch (`git branch --show-current`). On a shared branch, detached HEAD, or ambiguity, use the key explicitly named by the owner for this handoff or ask. Do not infer it from a directory or README link. Use only the selected `openspec/changes/<key>/` for the next step. All roles for one feature share a working copy; parallel features use different copies. Do not switch branches under a running session.

- OpenSpec is canonical. `.handoff/<key>/` is temporary local exchange outside Git. Only the Requirements Reviewer writes `requirements-review.md`; only the Code Reviewer writes `code-review.md`. The Analyst and Developer read their respective review. Missing means no review found, not passed.
- Before writing or applying a review, verify the key and snapshot: a commit for a clean tree, file fingerprints for uncommitted changes. Pass the key, working copy, and snapshot to the next role. The recipient fixes the canonical source but does not close the reviewer's findings. Escalate material requirements conflicts to the Analyst. On feature closure, the Analyst removes temporary reviews after transferring decisions; deletion is not acceptance.

### Review Acknowledgment

One author per file. The Analyst writes `requirements-response.md`; the Developer writes `code-response.md`. Each side reads both files in its pair before continuing. Keep one pair per feature and review type, not one per iteration.

- The reviewer assigns stable finding IDs. Acknowledge every new, changed, or reopened item with `ID | status | result or reason | next step`. Tie the row to the ID and text revision (for example, the ID in the specified source snapshot); workflow markers are not part of the revision. No row means no acknowledgment. Initial status is `прочитано` (read), not `выполнено` (done).
- Update each row after handling it: `выполнено` with the change and verification; `не выполнено` with reason, evidence, and next owner; `отложено` with reason and revisit condition; `спор — ждём владельца` with both positions and blocked action. You may enter the final status immediately if already handled. These statuses do not replace independent review or the owner's decision.
- Record the full review fingerprint at handoff and the result snapshot. In re-review, record the source fingerprint and response revision checked. Confirmation alone needs no response; a new finding does not reopen previous ones. Name the feature, finding IDs, and next role at handoff. The reviewer verifies the snapshot and marks each result `подтверждено` or `переоткрыто` with a reason. A reopened or changed item requires a new response. Do not carry statuses across text revisions based on matching IDs alone.

## Structure, Code, and Documentation

- Give each file one clear purpose. Root: entry points and project-wide configuration; `.agents/skills/` and `.agents/rules/`: reusable agent skills and rules; `docs/design/`: mockups; `docs/decisions/`: significant decisions and rationale; `openspec/`: requirements and changes. One Rust package: `src/core/` for the markup model without GPUI or Win32, `src/ui/` for UI, `src/platform/windows/` for OS integration, and `tests/` for integration tests. Create a directory with its first needed file. Explain boundary changes and update this map first. Do not use `utils`, `misc`, or the root for unrelated code.
- Use domain names and clear responsibilities. Separate drawing logic, presentation, and OS effects. Decompose only where it makes code easier to follow or test.
- Apply SOLID in design and code. Give modules one reason to change, keep extensions local, honor shared contracts, and avoid unnecessary dependencies. The core does not know the windowing library. Use narrow Rust traits at actual boundaries, not per type or for their own sake.
- Write skills and agent instructions in English, including this file and session-local rules. Write OpenSpec and all other project documentation in Russian. Keep literal commands, identifiers, proper names, and required status labels unchanged.
- Update concise documentation with the code. Keep contracts, meaningful constraints and rationale, and run or verification steps. Use one canonical source per fact and link to it elsewhere. Remove stale content and avoid repeating the code.
- Before handoff, read the diff as the next developer: check file purpose and placement, the main path, architectural boundaries, and documentation for errors or clutter. Fix confirmed issues and handle remaining disagreements as below.

### Review Decisions

Verify each finding against current requirements, code, or reproduction. Evaluate separately whether the problem exists and whether the proposed fix improves the product. Findings are not orders; prioritize product quality, not closure count.

Before accepting or rejecting a finding, give an independent subagent the facts, both arguments, and the options, including no change. The subagent checks reasoning, not votes. Tell the reviewer briefly whether you will accept, fix differently, or leave unchanged, and why.

If disagreement remains, the owner makes the final decision, including for technical disputes. Do not apply the disputed change or close the item while waiting; pause only dependent work. Present one question with both positions, verified facts, consequences, and a recommendation. Record the decision in the active change.

## Release Process

- Interview -> draft MVP with observable criteria and limits -> narrow experiment (allowed before mockup approval) -> proven feasibility and owner-approved scenarios and mockup -> implementation and first end-to-end build -> iterations -> acceptance. A mockup shows intent, not feasibility. Support stack choices with experimental evidence.
- Use [OpenSpec](https://github.com/Fission-AI/OpenSpec/blob/main/docs/concepts.md): proposals, scenarios, and tasks in `openspec/changes/<key>/`; accepted baseline in `openspec/specs/<capability>/spec.md`. No baseline is required before the first release. The CLI is not required to read Markdown.
- Distinguish draft, approved for implementation, implemented in build N, and accepted by the owner. Update baseline specs and archive proposals only after acceptance. Do not duplicate approved scenarios in the product overview.
- A defect diverges from the spec: fix the code. To change expectations, propose before/after and update the criterion before implementation. Do not add new ideas to the MVP by default.
- Every delivered build gets a new version (for example `v0.1.0-alpha.1`), a tag for its exact commit, a runnable artifact, and a short checklist. Never overwrite a previous artifact. Record visible changes in `CHANGELOG.md` starting with the first build. Breaking changes are allowed; disclose any data or settings loss.
- Keep the [Russian installation guide](README.md#установка-и-запуск-на-windows-11) and [English installation guide](README_EN.md#install-and-run-on-windows-11) in sync with the build workflow. Document how to download, extract and run the Windows x64 EXE or build it from source. A temporary Actions artifact is not an installer or a tagged release.
- Distinguish automated checks, manual Windows 11 checks, and unverified criteria. Record owner acceptance separately. Compilation and mockups do not prove OS behavior.
- At stage end, update `README.md` with one next action, its success criterion, and its stop condition. Do not clone specs per version or reports per chat. Git keeps history.

## Code Review

- The Code Reviewer writes only the review. Check changed and affected scenarios for correctness, regressions, edge cases, errors, tests, architecture, and duplicated rules. For changed Rust/Win32 code, check `unsafe` justification, resource release, hotkey removal, and failure recovery. The Developer fixes code and tests; requirements gaps go to the Analyst.
- For each finding, give location, trigger, expected and actual behavior, impact, and verification. Separate blockers, recommendations, and missing checks. Preferences are not blockers. On a new snapshot, recheck fixes and affected scenarios, including uncommitted additions and deletions.
- A positive verdict applies only to the reviewed snapshot and stage: no blockers and all required checks passed. State who checked what, automatically and manually, results, gaps, and residual risk. Check that tests cover affected scenarios and detect meaningful regressions. A confirmed blocker means `заблокировано` even if other checks did not run. If none is known but required evidence is missing, use `недостаточно данных`. Separate a failed check, a broken test environment, and a check not run. A verdict does not replace owner acceptance.

## Developer: Before Each Task

1. Check the task against the approved requirements: goal, limits, expected result, inputs, verification method, and prerequisites. An experiment needs a verification method, not a known result.
2. Do not seek approval again for documented decisions or delegated technical details. If only the owner can decide, do not guess: ask one question with options, consequences, and a recommendation, then wait for explicit approval. Silence is not consent. Send requirement changes to the Analyst for recording and recheck the task before starting.
3. If the task is ready and there are no open owner questions, post **«Вопросов нет, приступаю»** with the task number or name before starting. Then proceed without asking again.
4. Load the [`commit` skill](.agents/skills/commit/SKILL.md) on a commit request or after completing, verifying, and checking off an OpenSpec task.

## Developer: After Each Task

Completing a task counts as an explicit handoff for monitoring. Before leaving the task, load the [handoff-watch skill](.agents/skills/handoff-watch/SKILL.md) in the Developer's own session. Reconcile the selected feature's code review and response, then start its Developer watch or reuse the running one. Do not wait for a separate request from the owner or for the first review to appear.

For each new, materially changed, or reopened finding from the Code Reviewer, follow [Review Decisions](#review-decisions): verify the finding, fix confirmed defects, test the affected scenarios, and record the result and snapshot in `code-response.md`. Send unresolved disagreements to the owner; the Code Reviewer confirms closure. Continue watching under the same cadence and idle-stop rules below.

## Adaptive Handoff Monitoring

- Each participating role starts its own native background job in its own DSH session for the working copy. Do not duplicate a running watch for the same role and scope. Reviewers monitor their review/response pairs, including shared exchanges relevant to their role. The Analyst monitors all handoff files in the working copy. The Developer monitors only the selected feature's `code-review.md` and `code-response.md`: group new, materially changed, or explicitly reopened items in one notification per handoff revision. A Developer response notifies the Code Reviewer, not the Developer. Confirmation alone is not a task. Role ownership does not change.
- On start, compare current content with the last handled version and existing responses. Check every **1 minute**; after **5 minutes without changes** in the role scope, check every **5 minutes**. After **30 continuous quiet minutes**, do one final check: on change, reset the clock and return to one minute; otherwise stop the role timer. Any change before stopping resets the clock. Restart only at the next explicit handoff or role start; a late write does not restart a stopped timer.
- Compare paths and content fingerprints locally without an LLM. Empty checks do not call agents or write to chat. Ignore own writes, timestamp-only changes, and handled revisions. Group incoming items for one revision into one notification and use the normal review rules. Store observer state outside monitored files.
- On role start or explicit handoff, the Analyst, Developer, Requirements Reviewer and Code Reviewer each load the [handoff-watch skill](.agents/skills/handoff-watch/SKILL.md) in their own session for the startup procedure. Use only standard DSH tools. Do not create or install a monitoring package, change the DSH profile, or schedule recurring prompts. Target only the requesting role's session; never guess the recipient or change other roles' monitoring. Notify only on actionable changes, with paths, finding IDs and revision.
- Unchanged intermediate scans must not wake the agent or post to chat. At idle expiry one native job completion notice in the owning session is allowed; do not rearm on expiry. Verify delivery with an isolated labeled test change, not a real handoff. Distinguish a running timer from verified delivery. If startup fails, check once manually and report the failure.

## DSH Session-Only Rules

- Store chat-specific instructions in `.memory/<sessionId>.md` at the original working-copy root, outside Git. Keep shared rules here. Do not copy session rules to shared memory, handoff, or shared context.
- On start, resume, and after clearing messages, read only the exact file for the ID from your own DSH runtime. If absent, continue without it. If the ID is unknown, do not guess, list the directory, or read neighboring files. Create or edit your file only at the owner's explicit request. Do not inherit it in another chat or fork; exclude the directory from general context searches. Git ignore does not restrict access.
- The owner removes session files manually. Clearing messages, archiving, or deleting a session must not remove the file automatically. If removed, do not restore it from history or memory without a new explicit request. This is a file convention, not an installed DSH extension.
