# Skill Visualizer

A local library for personal skills and agent instructions. The interface is in English and uses a dark theme by default. It reads source files from your computer and saves edits to their original locations.

## Start

Use Node.js 22 or later. No dependency installation is required.

```sh
cd ~/skill-visualizer
npm start
```

Open http://127.0.0.1:4317. To use another port:

```sh
PORT=4318 npm start
```

Stop the server with Control-C. The server listens on the local loopback address only.

To try every workflow with disposable sample files, run `npm run demo` and open http://127.0.0.1:4318. Stop the demo with Control-C to remove its temporary files.

## Workflows

- Browse personal skills by category, tag, source, or favorite status.
- Search names, descriptions, and instructions within the current section.
- Compare identical files and suggested similarities. Similarity is a local text comparison, not a judgment about purpose.
- Create a skill from a guided form. Shared skills use one original in `~/.agents/skills` and a Claude link where needed.
- Edit skill instructions and supporting text files. Review changes before saving.
- Recover earlier versions from local history.
- Copy a plugin or system skill to your personal library before editing it.
- Retire personal skills and restore them later.
- Add project folders to browse and edit their skills.
- Browse and edit global and project instruction files, including `AGENTS.md` and `CLAUDE.md`.

The library groups links to the same original. It keeps independent copies separate. Existing skill locations stay in place.

Use the personal views for favorites and uncategorized skills. Open Filters for source, category and tag filters. Active filters stay visible when the controls are collapsed.

The selected file has one primary action. Details contains organization and source locations. More actions contains history, similar skills, copying and retirement where available. Editing expands the workspace. Review changes before saving, or cancel to return to the list.

Press `/` to focus search. Press Command-S or Control-S while editing to review changes. Use arrow keys, Home and End to move between detail tabs.

Linked skill directories are supported. An individually linked `SKILL.md` is skipped with a warning, because its target does not identify which supporting files belong to that skill. Project links outside the registered project are read-only unless their original is already a known personal source.

## Source files and app data

Source files remain authoritative. Changes made in another editor are detected before a save. If the file changed, review the current file and your draft before trying again.

The app stores its metadata, saved revisions, and retired files in `.data/`. Back up this directory to keep your categories, favorites, history, and retired skills. Do not delete it to reset a filter. App data is excluded from Git.

History keeps up to 100 previous versions per file. The text editor accepts UTF-8 files up to 2 MB. Copies are limited to 40 MB and 1500 entries. Discovery has depth and entry limits; the interface reports when a scan reaches a limit.

Plugin caches, system skills, and synced skills are treated as read-only. A file in a plugin cache does not prove that the plugin is enabled. Likewise, the instruction map shows discovered files and scopes. It does not prove what an existing agent session loaded. Client versions and settings can affect discovery.

The app does not execute skill scripts, start agents, commit project edits, or upload source contents. Markdown previews render text without executing embedded HTML.

## Verification

```sh
npm test
```

Tests use temporary home directories. They must not edit real skills or global instructions.

For an isolated manual test, point the app at a fixture home and a separate data directory:

```sh
SKILL_VISUALIZER_HOME=/path/to/fixture-home SKILL_VISUALIZER_DATA=/path/to/test-data PORT=4318 npm start
```

## Structure

```mermaid
flowchart LR
    UI[Browser interface] --> HTTP[Local HTTP server]
    HTTP --> Store[File store]
    Store --> Sources[Skills and instruction files]
    Store --> State[Metadata, revisions and retired files]
```

- `public/` contains the interface.
- `server.js` handles local HTTP requests and session checks.
- `lib/store.js` discovers files and applies filesystem changes.
- `test/` contains isolated verification.

The server rejects foreign origins and unexpected hosts. Writes require a session token. The store limits file access to discovered records and their supported files.
