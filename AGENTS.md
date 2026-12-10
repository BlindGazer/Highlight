# Highlight Project Rules

## Session Start

- Read [README](README.md) for usage and [product scope](docs/product.md) for boundaries. Find the stage and next action in the selected OpenSpec change's task list. Old chats are not specifications.
- The owner sets the goal, approves scope and mockups, and checks builds. Agents define testable scenarios, maintain documents and offer options for consequential choices.
- Before presenting questions, requirements, documents or conclusions, check the draft for concrete errors and contradictions. An independent same-role helper may check the draft where delegation is allowed; the helper does not issue a formal verdict. For mandatory review at a stage boundary, send the actual result to the designated reviewer in a separate session via [Role Handoffs](.agents/guides/handoff.md#role-handoffs). Never claim a review that did not happen.
- Do not ask what is already decided or testable. For an unresolved decision affecting the user, ask one question with options, consequences and a recommendation. Record competing expectations, decision owner and blocked work in the active proposal. Pause only dependent work; make reversible technical choices yourself.
- On role start, explicit handoff and every new direct user command, check this role's watch. Reuse a running one; if stopped, reconcile and restart at one minute using the [monitoring procedure](.agents/guides/monitoring.md). Honor an explicit request to keep it off. An idle notice alone is not a command.

## Research before guessing (all roles)

- When you cannot explain how to solve the task, or a proposed fix fails to explain the observed result, stop speculative edits. Before the first such edit or the next retry, state the exact symptom, environment and what is already known. Search online for at least two credible candidate approaches. Open the original sources: prefer official documentation, maintained upstream code or samples, and issue resolutions with a reproducible result. Search snippets and two sites repeating the same answer are not two solutions. Use public technical terms, not private project data.
- Compare the approaches against the actual API/version, constraints and failure path. In the existing task record or handoff, briefly link the sources, explain why one approach fits better, and name the smallest safe check whose result would distinguish it from the alternative. Perform that check before adopting a fix. If the result contradicts the explanation, revise it rather than repeating the same experiment. If credible alternatives are scarce or access fails, report what you actually found and the remaining uncertainty; never invent a source or a second option. Known, verified solutions do not need a ritual search.

## Session roles and delegation

- Every subagent inherits the session's assigned project role and its limits. A Developer session may launch only Developer subagents, and an Analyst session only Analyst subagents. This applies to all roles, all delegation mechanisms (including forks and workflows), and every level of delegation. State the inherited role and scope in the assignment. If the session role is unclear, resolve it before delegating.
- Never create, reassign or use a subagent to perform another project role, even under a different title. Reviewers must not delegate their formal review or verdict. A same-role check is not a substitute for the independent review required for a handoff.
- Work that belongs to another role goes to an existing, separately assigned session through [Role Handoffs](.agents/guides/handoff.md#role-handoffs). Do not start that session or assign its role yourself. If no authorized recipient is available, leave the handoff pending, continue permitted work, and do not treat the handoff as accepted.

## Business-visible task status (all roles)

- Analyst, Developer, Requirements Reviewer and Code Reviewer: when a DSH Team task board is available, list existing cards and reuse or create one for your actual current assignment. Name the role, change and task/result in the owner's language; claim it when work starts. Show the real next action or outstanding review in the description. Update on meaningful status changes, not on a timer.
- Mark your own card completed only after its stated result exists; retain completed cards for the owner to see. A review card is not an implementation closure, an owner verdict or a receipt from another session. Do not mark another role's work complete. The board is a status display, not a replacement for the canonical OpenSpec queue or review record. Do not assume independent sessions share a board or start another session's task to simulate visibility. If no board is available, report status and the canonical plan link in chat.

## Developer task continuity

- Keep one implementation task active and its changes scoped. Before starting the next item, verify and review the current result, record the evidence and limitations, and update the task status and next action in durable project documentation. Resume from the current project files and canonical plan, not chat, temporary handoffs or build outputs as the only record of work.

## Developer Git authority

- Commit locally only on explicit request from the owner. Never create or switch branches, add worktrees, push (including force-push), create remote tags/PRs/releases or otherwise write to GitHub. Publication is the owner's operation. No blanket resets, cleans or staging of unrelated changes.

## File placement and temporary outputs (all roles)

- Follow the [architecture map](docs/architecture.md#правило-размещения-файлов): permanent files must fit the documented purpose of their directory; do not catalog them one by one. Get explicit owner approval and record the scope in the map before creating temporary files, including tool-generated outputs.
- Keep `docs/` for durable documentation and real design materials. Do not stage transient reports, screenshots, logs or test data; only permanent artifacts explicitly required as part of the original approved delivery may be versioned as deliverables.

## Required guides by task

Read each applicable guide **before** acting. Paths in inline code are relative to the project root unless stated otherwise.

| When | Required instructions |
| --- | --- |
| On reviewer assignment and before any verdict; for requirements, apply the [mandatory artifact and workflow gate](.agents/guides/handoff.md#requirements-and-workflow-review-gate) | [Reviewer startup and procedure](.agents/guides/handoff.md#reviewer-startup) |
| Selecting a feature, exchanging work, responding to findings or resolving disagreement | [Role handoffs and review decisions](.agents/guides/handoff.md) |
| Designing or changing code, documentation, project layout or agent instructions | [Structure, boundaries and language](.agents/guides/project.md) |
| In an assigned Highlight Developer session, before starting or resuming implementation or editing code | [Developer coding skill](.agents/skills/developer-coding/SKILL.md) |
| Designing, approving, implementing or reviewing a user-visible UI | [Design approval and visual verification](.agents/guides/delivery.md#design-approval-and-visual-verification) |
| Planning an OpenSpec stage, starting or finishing a Developer task, delivering a build or accepting a release | [Task lifecycle and delivery](.agents/guides/delivery.md) |
| On an explicit owner request for a local Git commit | [Commit procedure](.agents/skills/commit/SKILL.md) |
| In an assigned Highlight Code Reviewer session, before reviewing a submitted code change or a named code scope | [Code review criteria skill](.agents/skills/code-review/SKILL.md) |
| In an assigned Highlight Requirements Reviewer session, before reviewing requirements, documentation or the OpenSpec change | [Requirements review skill](.agents/skills/requirements-review/SKILL.md) |
| Starting, reconciling, restarting or troubleshooting a role's watch | [Monitoring scope, cadence and startup skill](.agents/guides/monitoring.md) |

## DSH Session-Only Rules

- Each project role has at most one owning root session in the original Highlight working copy. Its private record is `.agents/.memory/<sessionId>.md`, outside Git; the filename identifies the owner. Same-role helpers act under that owner and never claim a record.
- The owner's direct assignment `Ты {roleName}` (for example, `Ты Аналитик`) authorizes the following procedure for any role. Read the applicable role guides, obtain the actual runtime session ID (never guess), and search only for role declarations in the private records. Match the same role across Russian and English names, not incidental mentions or a related role. Recognize older explicit assignments as well as `Role: <canonical English role>`.
- If the matching record already has this session's ID, reuse it. If exactly one other record declares the role, rename it in place to this session's ID without copying, overwriting or losing instructions. If no record declares the role, add the role declaration to this session's record, creating it if absent. If ownership is ambiguous, the required rename would collide, or this session already holds a different role, stop before changing records and ask the owner. Verify the sole matching record is now this session's, then read it and start role work.
- Recheck ownership before acting on a direct command, resume, delegated result or watch notice. A previous owner whose record moved must stop role work and its own watch; it must not recreate the record without a fresh assignment. On ordinary startup or after clearing messages read only this session's exact record. Exclude the directory from general searches and never copy private instructions into shared memory or handoffs. Apart from the assignment procedure, edit only on the owner's explicit request; clearing, archiving or deleting a chat does not remove the file. Only the owner authorizes removal.
