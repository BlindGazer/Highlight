# Highlight Project Rules

## Session Start

- Read [README](README.md) for usage and [product scope](docs/product.md) for boundaries. Find the stage and next action in the selected OpenSpec change's task list. Old chats are not specifications.
- The owner sets the goal, approves scope and mockups, and checks builds. Agents define testable scenarios, maintain documents and offer options for consequential choices.
- Before presenting questions, requirements, documents or conclusions, check the draft and have an independent subagent look for concrete errors and contradictions. Reviewers do not duplicate work or delegate further reviews. Review the actual result at stage boundaries; never claim a review that did not happen.
- Do not ask what is already decided or testable. For an unresolved decision affecting the user, ask one question with options, consequences and a recommendation. Record competing expectations, decision owner and blocked work in the active proposal. Pause only dependent work; make reversible technical choices yourself.
- On role start, explicit handoff and every new direct user command, check this role's watch. Reuse a running one; if stopped, reconcile and restart at one minute using the [monitoring procedure](.agents/guides/monitoring.md). Honor an explicit request to keep it off. An idle notice alone is not a command.

## Business-visible task status (all roles)

- Analyst, Developer, Requirements Reviewer and Code Reviewer: when a DSH Team task board is available, list existing cards and reuse or create one for your actual current assignment. Name the role, change and task/result in the owner's language; claim it when work starts. Show the real next action or outstanding review in the description. Update on meaningful status changes, not on a timer.
- Mark your own card completed only after its stated result exists; retain completed cards for the owner to see. A review card is not an implementation closure, an owner verdict or a receipt from another session. Do not mark another role's work complete. The board is a status display, not a replacement for the tracked OpenSpec queue, local commits or review record. Do not assume independent sessions share a board or start another session's task to simulate visibility. If no board is available, report status and the canonical plan link in chat.

## Developer Git authority and restart boundary

- Record `git branch --show-current` and HEAD at startup. Work and commit locally only on that launch branch. Never create or switch branches, add worktrees, push (including force-push), create remote tags/PRs/releases or otherwise write to GitHub. Publication is the owner's operation. Detached HEAD or a branch mismatch is not permission to create or switch branches.
- One active task, one isolated change set. Before starting the next item, verify, review and commit the completed item with its durable task status and next action. A fresh session must be able to resume from the branch, Git history and tracked project documentation alone. Do not rely on chat, ignored files, binaries, stashes or another checkout as the only copy of needed work. No blanket resets, cleans or staging of unrelated changes.

## File placement and temporary outputs (all roles)

- Follow the [architecture map](docs/architecture.md#правило-размещения-файлов): permanent files must fit the documented purpose of their directory; do not catalog them one by one. Get explicit owner approval and record the scope in the map before creating temporary files, including tool-generated outputs.
- Keep `docs/` for durable documentation and real design materials. Do not stage transient reports, screenshots, logs or test data; only permanent artifacts explicitly required as part of the original approved delivery may be versioned as deliverables.

## Required guides by task

Read each applicable guide **before** acting. Paths in inline code are relative to the project root unless stated otherwise.

| When | Required instructions |
| --- | --- |
| On reviewer assignment and before any verdict; for requirements, apply the [mandatory artifact and workflow gate](.agents/guides/handoff.md#requirements-and-workflow-review-gate) | [Reviewer startup and procedure](.agents/guides/handoff.md#reviewer-startup) |
| Selecting a feature on any branch, exchanging work, responding to findings or resolving disagreement | [Role handoffs and review decisions](.agents/guides/handoff.md) |
| Designing or changing code, documentation, project layout or agent instructions | [Structure, boundaries and language](.agents/guides/project.md) |
| Designing, approving, implementing or reviewing a user-visible UI | [Design approval and visual verification](.agents/guides/delivery.md#design-approval-and-visual-verification) |
| Planning an OpenSpec stage, starting or finishing a Developer task, committing, delivering a build or accepting a release | [Task lifecycle and delivery](.agents/guides/delivery.md) |
| Starting, reconciling, restarting or troubleshooting a role's watch | [Monitoring scope, cadence and startup skill](.agents/guides/monitoring.md) |

## DSH Session-Only Rules

- Store chat-specific instructions only in `.memory/<sessionId>.md` at the original working-copy root, outside Git. Do not copy them into shared memory, handoffs or shared context.
- On start, resume or after clearing messages, read only the exact file for this session's runtime ID. If absent, continue; if the ID is unknown, do not guess or list the directory. Exclude it from general searches. Git ignore is not access control.
- Create or edit this file only at the owner's explicit request. Never inherit another chat's rules. Only the owner removes the file; clearing, archiving or deleting a session must not remove it. Do not restore it without a new explicit request.
