---
name: handoff-watch
description: Start a native DSH background handoff watch in the requesting Highlight role's session; reconcile changed revisions and stop after idle expiry.
---

# Start the role's watch

Run in the role's own session from the Highlight working-copy root. The bundled read-only PowerShell command needs no installation, profile settings, code generation or edits at launch. Use the existing `pwsh` and job tools. Do not schedule recurring prompts.

1. Confirm the role and working copy. Use `analyst`, `developer`, `requirements-reviewer` or `code-reviewer`. Unless Analyst, determine the exact feature key under [Role Handoffs](../../../AGENTS.md#role-handoffs); never guess on a shared branch. Check `job_list` for an existing running watch in your session. Reuse it; do not cancel another role's job. Before shell access declare `.handoff` and `.agents/skills/handoff-watch` with `agents_router_paths`.
2. Capture the scope's baseline with a **foreground** `pwsh` call (example for Analyst):

   ```powershell
   & ./.agents/skills/handoff-watch/watch.ps1 -Role analyst -Snapshot
   ```

   For other roles add `-Feature 'verified-key'` and replace `analyst` in **both** calls. Read the reviews and responses in scope, compare to handled revisions and process outstanding items. Verify the reviewed hashes against the snapshot; if a file changed while being read, reconcile again. Use only the verified baseline, never a fresh unreviewed snapshot inside the background job.
3. Call `pwsh` with `run_in_background: true`, description `Watch Highlight handoff: ROLE`, working directory the same root, and this command. Replace the example `{}` with the exact JSON from step 2 (empty object only for an empty scope):

   ```powershell
   $baseline = @'
   {}
   '@
   & ./.agents/skills/handoff-watch/watch.ps1 -Role analyst -Baseline $baseline
   ```

   Keep the returned job ID. Do not poll the model on a timer. A local loop compares content hashes, including additions and removals; unchanged scans print nothing. Each role starts its own job, so DSH's normal completion notice goes to the right session. Do not send notices to other chats. DSH can defer delivery if the profile limits automatic wakes; report a running job separately from verified delivery. On resuming after a DSH restart, reconcile before starting again.

   To verify delivery in a new role session, run this isolated smoke test once with `run_in_background: true`. Wait for the native `TEST` completion in that same session, then collect it. Do not process the test as a handoff. It uses an empty temporary working copy and never edits live reviews:

   ```powershell
   $ErrorActionPreference = 'Stop'
   $r = Join-Path $env:TEMP ('highlight-watch-test-' + [guid]::NewGuid())
   $d = Join-Path $r '.handoff/test'
   New-Item -ItemType Directory -Path $d -Force | Out-Null
   New-Item -ItemType File -Path (Join-Path $r '.handoff-test-fixture') | Out-Null
   $s = './.agents/skills/handoff-watch/watch.ps1'
   $b = & $s -Role analyst -Root $r -Snapshot
   Set-Content -LiteralPath (Join-Path $d 'requirements-review.md') -Value 'TEST only'
   & $s -Role analyst -Root $r -Baseline $b -TestFixture
   ```
4. On completion collect `job_output`. `HANDOFF` means read the changed paths and their paired files, reconcile finding IDs and fingerprints, and act only on new, materially changed or reopened items addressed to this role. A file revision is a **candidate**, not a new finding; confirmation alone needs no reply. Group actionable IDs in one handoff, then rearm using steps 2-3, including after a confirmation. `HANDOFF_IDLE` means the final scan found no changes after 30 quiet minutes: accept the single service completion, do not send a separate chat report or restart until the next explicit handoff or role start. On error report the reason and do a one-time manual check; never claim a failed job is active.
