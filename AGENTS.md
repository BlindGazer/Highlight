# Highlight Project Rules

## Session Start

- Read [README](README.md) for usage and [product scope](docs/product.md) for boundaries. Find the stage and next action in the selected OpenSpec change's task list. Old chats are not specifications.
- Read the [Project Glossary (RU/EN)](docs/glossary.md) at session start. Use it for role assignments, mentions and handoffs in either language. Match the full role name regardless of case or Russian inflection. If “рецензент” or “reviewer” is ambiguous in context, ask which reviewer before routing. A mention, example or request to contact a role is not a role assignment or permission to delegate.
- The owner sets the goal, approves scope and mockups, and checks builds. Agents define testable scenarios, maintain documents and offer options for consequential choices.
- Before presenting questions, requirements, documents or conclusions, check the draft for concrete errors and contradictions. An independent same-role helper may check the draft where delegation is allowed; the helper does not issue a formal verdict. For mandatory review use the channel assigned in [Role Handoffs](.agents/guides/handoff.md#role-handoffs): independent review subagents for Developer task acceptance; a separately assigned Requirements Reviewer for the Analyst's plan. Never claim a review that did not happen.
- **Questions to the owner (all roles):** Ask only one short, specific question at a time, with clear answer options. Wait for the answer before asking the next question. Do not bundle decisions, list upcoming questions or add a second question in a follow-up message. Keep it brief unless the owner asks for more detail. For a decision, recommend one option and state the practical tradeoff briefly; for an observation, offer neutral choices without suggesting the expected answer.
- **Status updates to the owner (all roles):** Be brief and specific. Name the task or revision, the last confirmed step, and who does what next. When waiting, name the exact project role and the result expected from it, or the specific condition blocking progress. Distinguish a sent request, confirmed receipt, work in progress, a verdict and owner approval. Say whether the owner needs to act now. For example, say “The Requirements Reviewer is checking mockups 3.6.1-r2 for missing states” rather than “Waiting for the final verdict.”
- Do not ask what is already decided or testable. Record competing expectations, decision owner and blocked work in the active proposal. Pause only dependent work; make reversible technical choices yourself.
- On role start, explicit handoff and every new direct user command, check this role's watch. Reuse a running one; if stopped, reconcile and restart at one minute using the [monitoring procedure](.agents/guides/monitoring.md). Honor an explicit request to keep it off. An idle notice alone is not a command.

## Scope of approval (all roles)

- Run standard project tasks, including repeat launches, diagnostics and in-memory checks, independently within this repository and the applicable project and role rules. Specific restrictions, including those on temporary files, still apply.
- Obtain explicit owner approval before any action outside this repository, even if initiated from it. **Never create or write anything outside the current repository without the owner's direct prior approval for that specific action and destination.** This includes linked directories, system temp, user profiles, registry keys and guest systems. No role, prior standing permission, test, build, launch or tool default overrides this rule. It applies equally to tools and child processes. If external writes cannot be ruled out, redirect them first or pause that operation and ask.
- Approval applies to the specific action, not the whole task. Before pausing for approval, identify the action, its effect and the rule that requires approval. Continue independent permitted work.

## Research before guessing (all roles)

- **If you are unsure whether a solution is correct or applies here, you must search the internet before recommending it, assigning it to another role, implementing it or retrying it.** This applies even to familiar patterns and owner suggestions. Do not wait for a failed attempt. A plausible explanation is not verification. If a result contradicts your explanation, stop and research it before proceeding.
- State the symptom, environment and known facts. Search for at least two credible approaches and read the primary sources: official documentation, maintained upstream code or samples, or reproducible issue resolutions. Search snippets and two sites repeating one answer are not two solutions. The owner authorizes this read-only public search and source review without a separate prompt. Use only public technical terms; do not send private project data. This exception does not authorize downloads to disk, installations, uploads or other external actions.
- Compare the approaches against the actual API/version, constraints and failure path. In the existing task record or handoff, briefly link the sources, explain why one approach fits better, and name the smallest safe check whose result would distinguish it from the alternative. Perform that check before adopting a fix. If the result contradicts the explanation, revise it rather than repeating the same experiment. If credible alternatives are scarce or access fails, report what you actually found and the remaining uncertainty; never invent a source or a second option. Known, verified solutions do not need a ritual search.

## Session roles and delegation

- By default, helpers inherit the parent's role. One exception: the Developer root must launch independent Designer and/or Code Reviewer subagents as assigned per task by the Analyst in the canonical plan. Give each its own role skill, scope, candidate identity, acceptance criteria, approved reference and evidence; do not use the implementer or self-review as a reviewer. Reviewers return their own verdict to the Developer, without delegating it. No other cross-role delegation is authorized.
- These review subagents are strictly read-only: no file writes (including generated outputs), handoffs, role records, board cards or watches. They report pass, mismatch or unverified with evidence in their direct reply. The Developer gathers evidence, fixes findings, resubmits the revised candidate and records the outcome. An unobserved required property is not a pass. Neither reviewer approves a new mockup for the owner.
- The Developer's only incoming handoff is `analyst-to-developer.md` in the feature exchange. If unable to fix a finding or in disagreement, pause the affected task and report the reason, evidence, attempted correction and specific action needed from the Analyst or owner in **both** `developer-to-analyst.md` and the owner's chat. See [Role Handoffs](.agents/guides/handoff.md#role-handoffs) for the other roles; do not treat a missing reply as acceptance.

## Business-visible task status (all roles)

- Analyst, Developer, Designer, Requirements Reviewer and Code Reviewer: when a DSH Team task board is available, list existing cards and reuse or create one for your actual current assignment. Name the role, change and task/result in the owner's language; claim it when work starts. Show the real next action or outstanding review in the description. Update on meaningful status changes, not on a timer.
- Mark your own card completed only after its stated result exists; retain completed cards for the owner to see. A review card is not an implementation closure, an owner verdict or a receipt from another session. Do not mark another role's work complete. The board is a status display, not a replacement for the canonical OpenSpec queue or review record. Do not assume independent sessions share a board or start another session's task to simulate visibility. If no board is available, report status and the canonical plan link in chat.

## Developer task continuity

- Keep one implementation task active and its changes scoped. Before starting the next item, verify and review the current result, record the evidence and limitations, and update the task status and next action in durable project documentation. Resume from the current project files and canonical plan, not chat, temporary handoffs or build outputs as the only record of work.

## Developer Git authority

- Commit locally only on explicit request from the owner. Never create or switch branches, add worktrees, push (including force-push), create remote tags/PRs/releases or otherwise write to GitHub. Publication is the owner's operation. No blanket resets, cleans or staging of unrelated changes.

## File placement and temporary outputs (all roles)

- Follow the [architecture map](docs/architecture.md#правило-размещения-файлов): permanent files must fit the documented purpose of their directory; do not catalog them one by one.
- For agent scratch files, including tool-generated ones, use only a fresh `.agents/.temp/{folder-name}/` in this repository. No separate approval is needed for that folder in a write-enabled role. [Check containment and ownership](docs/architecture.md#временные-файлы-агентов), report the actual path and purpose immediately after creation, then remove only your folder on completion, error or cancellation. Verify and report deletion by path, or report what remains and why. Read-only roles must not create it.
- Keep `docs/` for durable documentation and real design materials. Do not stage transient reports, screenshots, logs or test data; only permanent artifacts explicitly required as part of the original approved delivery may be versioned as deliverables.

## Required guides by task

Read each applicable guide **before** acting. Paths in inline code are relative to the project root unless stated otherwise.

| When | Required instructions |
| --- | --- |
| On reviewer assignment and before any verdict; for requirements, apply the [mandatory artifact and workflow gate](.agents/guides/handoff.md#requirements-and-workflow-review-gate) | [Reviewer startup and procedure](.agents/guides/handoff.md#reviewer-startup) |
| Selecting a feature, exchanging work, responding to findings or resolving disagreement | [Role handoffs and review decisions](.agents/guides/handoff.md) |
| Designing or changing code, documentation, project layout or agent instructions | [Structure, boundaries and language](.agents/guides/project.md) |
| In an assigned Highlight Developer session, before starting or resuming implementation or editing code | [Developer coding skill](.agents/skills/developer-coding/SKILL.md) |
| In an assigned Highlight Designer session, before producing or revising a mockup, defining the shared visual system, or verifying implementation against a mockup | [Designer skill](.agents/skills/designer/SKILL.md) |
| Designing, approving, implementing or reviewing a user-visible UI | [Design approval and visual verification](.agents/guides/delivery.md#design-approval-and-visual-verification) |
| Planning an OpenSpec stage, starting or finishing a Developer task, delivering a build or accepting a release | [Task lifecycle and delivery](.agents/guides/delivery.md) |
| On `/backlog-add` to capture requests without planning them | [Backlog intake](.agents/skills/backlog-add/SKILL.md) |
| On `/backlog-plan` to discuss and transfer agreed items into the Analyst's plan | [Backlog planning](.agents/skills/backlog-plan/SKILL.md) |
| On an explicit owner request for a local Git commit | [Commit procedure](.agents/skills/commit/SKILL.md) |
| In an assigned Highlight Code Reviewer session, before reviewing a submitted code change or a named code scope | [Code review criteria skill](.agents/skills/code-review/SKILL.md) |
| In an assigned Highlight Requirements Reviewer session, before reviewing requirements, documentation or the OpenSpec change | [Requirements review skill](.agents/skills/requirements-review/SKILL.md) |
| Starting, reconciling, restarting or troubleshooting a role's watch | [Monitoring scope, cadence and startup skill](.agents/guides/monitoring.md) |

## DSH Session-Only Rules

- Each project role has at most one owning root session in the original Highlight working copy. Its private record is `.agents/.memory/<sessionId>.md`, outside Git; the filename identifies the owner. Same-role helpers act under that owner and never claim a record.
- The owner's direct assignment `Ты {roleName}` (for example, `Ты Аналитик`) authorizes the following procedure for any role. Read the applicable role guides, obtain the actual runtime session ID (never guess), and search only for role declarations in the private records. Match the same role across Russian and English names, not incidental mentions or a related role. Recognize older explicit assignments as well as `Role: <canonical English role>`.
- If the matching record already has this session's ID, reuse it. If exactly one other record declares the role, rename it in place to this session's ID without copying, overwriting or losing instructions. If no record declares the role, add the role declaration to this session's record, creating it if absent. If ownership is ambiguous, the required rename would collide, or this session already holds a different role, stop before changing records and ask the owner. Verify the sole matching record is now this session's, then read it and start role work.
- Recheck ownership before acting on a direct command, resume, delegated result or watch notice. A previous owner whose record moved must stop role work and its own watch; it must not recreate the record without a fresh assignment. On ordinary startup or after clearing messages read only this session's exact record. Exclude the directory from general searches and never copy private instructions into shared memory or handoffs. Apart from the assignment procedure, edit only on the owner's explicit request; clearing, archiving or deleting a chat does not remove the file. Only the owner authorizes removal.
