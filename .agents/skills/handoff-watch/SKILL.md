---
name: handoff-watch
description: Start or reconcile a session-owned DSH background handoff watch without a PowerShell script; stop on changes or idle expiry.
---

# Start the role's watch

Use the built-in DSH background job runner. On Windows its tool name is `pwsh`; the command it launches here is Python, not a PowerShell script. DSH manages the job ID, cancellation and completion notice. The [read-only detector](watch.py) compares handoff contents locally. A scheduled prompt would wake the model even on unchanged scans: do not use one. No installation, profile changes, execution policy changes or temporary files are needed.

1. Verify root role ownership and the original working copy under the [monitoring rules](../../guides/monitoring.md). Review subagents never start watches. List this session's jobs (`job_list`); reuse a running job only if role, root, feature and routing match. Stop only your own obsolete job using `job_kill`. Never start another role's watch.
2. Declare `.agents/.handoff` and `.agents/skills/handoff-watch` with `agents_router_paths`. From the project root take a **foreground** snapshot:

   ```text
   python -I -B .agents/skills/handoff-watch/watch.py analyst
   ```

   For other roles replace `analyst` with `developer`, `requirements-reviewer` or `code-reviewer` and append `--feature VERIFIED_KEY` to both commands. Python 3.9+ is required. If no suitable `python` command is available, `load_workspace_dependencies` can supply the DSH Python executable; invoke its quoted absolute path instead. Do not install an interpreter or run a `.ps1` fallback.
3. The first output line is a path-to-SHA256 map; the second is the same map encoded for safe command-line transport. Read the scoped files and reconcile incoming revisions with existing responses, including additions/removals. Repeat the foreground snapshot and check it matches what was read. Do not obtain a new unread baseline inside the background command.
4. Call `pwsh` with `run_in_background: true`, description `Watch Highlight handoff: ROLE`, the same working directory, and the same command plus `--baseline TOKEN` (paste the reconciled second line). Check the returned ID once with nonblocking `job_output`. Report startup separately from tested end-to-end delivery. Do not poll the job or wait for it before replying. If startup fails, check once manually and report the actual error; never describe a failed job as running.
5. On completion collect `job_output` and recheck ownership. `HANDOFF` lists changed paths and revisions (null means removed). Reconcile only new or materially changed items addressed to this role and rearm from step 2. An acknowledgment alone is not a new assignment. `HANDOFF_IDLE` means the final check found no changes after 30 quiet minutes: do not restart or send an idle chat report. A new direct command, role start or handoff triggers the normal check; respect an explicit stop. After a DSH restart reconcile outstanding changes before rearming. Never edit a live handoff just to test delivery. For an isolated fixture follow the [monitoring guide](../../guides/monitoring.md) and [temporary file procedure](../../../docs/architecture.md#временные-файлы-агентов).
