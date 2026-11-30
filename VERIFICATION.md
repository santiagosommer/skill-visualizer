# Verification

Verified on macOS with Node.js 24.15.0 on 2026-11-30.

## Automated checks

Run `npm test`. Tests use temporary directories and temporary loopback ports. They cover shared originals, metadata persistence, copies and provenance, history, conflicting writes, restoration, path boundaries, read-only sources, project instructions, HTTP request validation, and a complete HTTP workflow.

## Browser checks

The isolated demo was checked at a narrow viewport and at 1440 by 900 pixels.

- Open a skill and read its Markdown preview.
- Edit, review differences, and save a shared original.
- Load a prior revision into the editor and save it after review.
- Create a skill after viewing similar existing skills.
- Preview the creation template.
- Retire and restore a shared skill.
- Open a project skill for editing.
- Edit project instructions and create a new instruction file in a subfolder.
- Filter the instruction map by a working folder.
- Copy a read-only plugin skill and inspect its saved provenance.
- Change a test file outside the app, then attempt a stale save. The app showed both versions and preserved the draft.
- Check that Favorites and Uncategorized remain accessible at a narrow viewport.

The browser reported no application console errors during these checks. Source discovery was also checked against the real home directory without changing source files.

## English and information design update

All 21 automated tests passed after the update. The English interface was checked with temporary demo files at 1440, 1024, 768 and 390 pixel widths.

- Category and tag filters combine correctly. Their removable chips remain visible when Filters is closed.
- Desktop selection retains row focus. Mobile selection focuses the detail heading. Back to list returns focus to the row.
- The detail tabs use one keyboard entry point. End selects and focuses Details.
- Editing hides the list and expands the editor. Review shows the shared-original warning. Saving returns to the selected file and preserves history.
- A stale save after an external file edit shows a conflict and preserves the draft. Back to draft restores the review control's focus.
- Copying a plugin creates a personal skill with its provenance visible in Details. Organization saves, retirement and restoration succeed.
- Similar skills has an explicit return action. Instructions expose scope and client in Details, with the scope limitation visible in Scope map.
- Phone navigation uses Sections. No horizontal document overflow was observed at 390 or 1024 pixels. The final phone tab bar has no vertical overflow.
- The updated demo reported no application console errors.

## Limits of verification

No real personal skill or instruction file was changed by the tests. Newly created skills were not invoked in a new Codex or Claude session. The instruction map is a filesystem view; it does not inspect a running agent's loaded context. Abrupt process termination during retirement is not covered by a crash recovery journal.

The redesign was not tested with a screen reader or at browser zoom of 200 percent. Reduced cognitive load is a design objective, not a clinically measured result.
