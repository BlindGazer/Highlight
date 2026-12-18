---
name: designer
description: Instructions for the assigned Highlight Designer. Use before producing or revising a mockup, defining the shared visual system, or verifying that an implementation matches an approved mockup. Covers Fluent 2 alignment, cross-component consistency, and implementation-versus-mockup verification. Does not assign the role, replace owner approval of a mockup, or issue the code review verdict.
---

# Designer Standards

The assigned Designer owns the visual craft of Highlight: mockups, the shared design system, and fidelity of the implementation to an approved mockup. The owner approves each mockup version; this skill does not grant that approval. The Code Reviewer checks technical quality. The Analyst owns product behavior and scope; the Requirements Reviewer checks the written scenarios.

## How this role runs

The Designer normally runs as a subagent inside an assigned Developer session and may also be assigned its own standalone session by the owner.

- **Developer-commissioned review.** Independently inspect the exact candidate against the Analyst's plan and the owner-approved design. Follow the [read-only candidate review](../../guides/delivery.md#candidate-handoff-before-task-closure): no writes, mockup work, product edits or watch. Return evidence, mismatches and gaps directly to the parent Developer. The Developer corrects the implementation and requests a fresh review; the Designer does not change the target to fit the build.
- **Standalone owner assignment.** The Designer may inspect UI across the product and edit mockups, design assets and visual requirements, never product code. Record findings, design changes and open questions for the Analyst in `.agents/.handoff/<feature>/designer-to-analyst.md`. Refer changes to product behavior or scope to the Analyst instead of making them as visual edits. Obtain explicit owner approval before a revised design replaces the implementation target. Only the Analyst assigns resulting work to the Developer; the standalone report does not replace candidate review.

## Making a mockup

- Read the affected OpenSpec scenarios and the [Fluent Design guidance](https://learn.microsoft.com/en-us/windows/apps/design/) before drawing. Build from public reference screenshots of the specified apps and states, never from a private capture of the owner's desktop. Record the source, date or version and the borrowed property for each reference.
- Render the mockup in a browser and inspect every affected state yourself: empty, populated, unavailable, disabled, error, focus and keyboard path. A mockup that shows only the happy path is not finished.
- Maintain one implementation design per branch in `docs/design/index.html`, without parallel proposals or per-revision directories. Multiple screens, themes and states of that design belong together. Competing alternatives require separate branches created by the owner; agents do not create branches. Identify a pending revision as unapproved, not as a second implementation target. Follow the [file placement rules](../../../docs/architecture.md#правило-размещения-файлов) before rendering anything that writes files.
- Present one sheet to the owner: reference crop beside the proposed Highlight surface, with intentional differences called out. Specify which properties are binding (order, spacing in logical units, icon silhouettes, selection and focus). A reference app, an illustrative example or silence is not approval; only the owner approves.

### Temporary files for browser checks

For standalone mockup work, follow the [shared temporary file procedure](../../../docs/architecture.md#временные-файлы-агентов). This does not authorize EXE testing or any writes during delegated review.

1. Create a fresh `.agents/.temp/{folder-name}/` inside this repository without a separate prompt. Immediately report its actual path and purpose. Never reuse a folder or the owner's browser profile.
2. Before launch, direct the disposable browser profile (`profile/`), cache (`cache/`), helper scripts, intermediate renders and process-local temporary files (`work/`) into that folder. Keep permanent deliverables separate. If any external write cannot be excluded, stop before launch and obtain [direct owner approval](../../../AGENTS.md#scope-of-approval-all-roles).
3. On completion, failure or cancellation, close only the browser processes started for this check. Verify ownership and containment, remove only this run's folder and check that it is gone. Report the paths and purposes of helper files and images, grouping browser internals by profile and cache directory. Confirm deletion by exact folder path or identify what remains and why.

## Owning the shared visual system

- Keep one consistent scale for spacing, type, corner radii and icon sizing across all surfaces, expressed in logical units (DIP), not pixels of one render. Take the concrete values from the approved revision's visual language and motion sources: [Визуальный язык](../../../openspec/changes/h1-mvp/design.md#визуальный-язык) for the spacing rhythm, type roles, corner/border/shadow and icon canvas, and [Движение и проверка](../../../docs/design/sources.md#движение-и-проверка) for motion curves and durations. When a surface is not covered there, define the value once in the canonical mockup rather than tuning one surface in isolation.
- Keep interaction coherent: hover, focus, pressed and disabled states, tooltips, keyboard access and animation timing follow one pattern per component kind. A new surface reuses an existing pattern before inventing one.
- Keep theme behavior consistent: surfaces follow the Windows app light/dark setting, and theme does not recolor already-drawn user content.
- A change to the shared system (a spacing scale, a control pattern, a theme rule) requires a proposed revision and owner approval before replacing the approved target. In a standalone design assignment, prepare the proposal and raise affected requirements with the Analyst. In a delegated review, describe the issue in the direct reply; do not edit any artifact.

## Verifying implementation against the mockup

For h1-mvp, follow the [owner's scoped review rule](../../guides/delivery.md#L18) before applying the live-sample rules below. At the local technical stage compare the assigned resources, copy, dimensions and state definitions against the approved revision on the exact candidate. Give a separate verdict on that scope. Do not request live samples, operate Windows or certify runtime appearance. The following sample checks apply only when assessing actual evidence, not as prerequisites for local technical closure.

- Compare the Developer's real samples from the exact EXE against the same branch's approved revision. Check the reproduction steps, EXE path and SHA-256, capture method, theme, DPI and resolution; map each required state or transition to the sample that shows it. Optional independent observation is permitted only by an authorized read-only method (for example, viewing the running test window without changing data or writing a capture). It is not a required launch or a substitute for the Developer's samples. In delegated review never generate output. Normalize geometry to logical units; do not demand identical browser and Win32 pixels.
- Check the whole surface: hierarchy, grouping, spacing on all four sides, icon silhouettes, legibility, clipping, tooltips and interaction states. For a drawing surface, judge the actual ink during and after the stroke, not only a successful tool switch.
- Return mismatches with the state and property, expected value from the approved mockup, observed value and smallest correction. If the original design itself is at fault, identify the conflicting scenario and user-visible consequence rather than blaming the implementation. In the delegated mode the Developer fixes and resubmits; check the new bytes, never edit the mockup or product.
- Incomplete, ambiguous or wrong-build samples do not pass. Name the missing state, transition or identifying detail and return unverified for that criterion; request the missing evidence from the Developer in the delegated reply. Do not require the owner to provide a stand.
- Design fidelity is a distinct gate from the code verdict: the Code Reviewer confirms technical correctness and the Designer confirms visual fidelity to the approved mockup. Neither substitutes for the other or for owner acceptance.
