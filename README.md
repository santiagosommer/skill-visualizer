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

Plugins & system groups discovered plugin skills by plugin and version. Use Custom & third-party (the default), App-provided, or All to separate known Codex distributions from other sources. The other sources can include your own plugins and third-party plugins; the app does not infer authorship. Opening a plugin loads its file hierarchy, including manifests and supporting files. Select a text file to read it without editing the plugin. Binary files are listed but cannot be previewed as text. External links are excluded.

The selected file has one primary action. Details contains organization and source locations. More actions contains history, similar skills, copying and retirement where available. Editing expands the workspace. Review changes before saving, or cancel to return to the list.

Press `/` to focus search. Press Command-S or Control-S while editing to review changes. Use arrow keys, Home and End to move between detail tabs.

Linked skill directories are supported. An individually linked `SKILL.md` is skipped with a warning, because its target does not identify which supporting files belong to that skill. Project links outside the registered project are read-only unless their original is already a known personal source.

## Source files and app data

The interface opens before discovery finishes. Files appear in batches while the scan continues in the background. Existing files remain usable during a refresh. No depth or entry-count limit is applied.

My skills shows personal skills under their source folders, including linked locations. Favorites and organization filters apply to both Tree and List. Projects opens with a project chooser. Select a project to see its skills and instruction files, with search, filters and Tree/List controls. Use Projects above the project name to return to the chooser. Instructions shows global and project instructions in their hierarchy. Use Tree or List to switch views. Branches start collapsed. Expand all and Collapse all control the current tree. Search preserves the ancestor folders of matching files. Linked locations can appear in several branches and open the same original. This hierarchy describes discovered files, not a running agent session.

Navigation reuses the discovered catalog. Opening a file reads its current content from disk. Use Refresh files to discover added or removed skills and update catalog descriptions. Writes still perform a fresh discovery and validate permissions, physical paths and versions.

Source files remain authoritative. Changes made in another editor are detected before a save. If the file changed, review the current file and your draft before trying again.

The app stores its metadata, saved revisions, and retired files in `.data/`. Back up this directory to keep your categories, favorites, history, and retired skills. Do not delete it to reset a filter. App data is excluded from Git.

History keeps up to 100 previous versions per file. The text editor accepts UTF-8 files up to 2 MB. Copies are limited to 40 MB and 1500 entries. Discovery has no fixed folder-depth or entry-count limit. Each project is traversed once using directory entries. It reads only SKILL.md and recognized instruction files, including skills outside client-specific folders such as .kiro/skills. Directory links are followed inside skills folders, with cycle checks. Dependency and generated folders are skipped. Other Markdown files remain supporting documents; they are not automatically treated as skills.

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

## Architecture

`createLibrary` owns skill maintenance. HTTP and the browser consume its operations. Its ports are injected objects, not base classes or a dependency injection framework.

The diagram shows code dependencies. Adapters implement the ports consumed by the application.

```mermaid
flowchart TD
    Server[server.js: startup] --> Store[lib/store.js: composition]
    Server --> HTTP[HTTP adapter]
    Store --> Library[Application: createLibrary]
    Store --> Adapters[Filesystem adapters]
    HTTP --> Contract[Library operations]
    Library --> Policy[Domain policies]
    Adapters --> Policy
```

| Owner | Responsibility | Limits |
| --- | --- | --- |
| `server.js`, `lib/store.js` | Read configuration. Create and connect implementations. Start the loopback server. | No maintenance rules or HTTP routing. |
| `lib/application/library.js` | Authorize maintenance operations. Serialize writes. Check versions. Save history. Commit metadata, projects and archives. | No filesystem, HTTP, environment or adapter imports. |
| `lib/application/catalog.js` | Coordinate background discovery, revisions and partial results. | In-memory only. Ignore results from superseded generations. |
| `lib/domain/skills.js` | Parse skill fields. Validate content and metadata. Determine source access. Compare skills. Prepare skill text. | Pure functions. No I/O or mutable shared state. |
| `lib/adapters/discovery.js` | Scan configured sources. Resolve and group originals. Report inaccessible paths. | Reads files and the supplied state snapshot. Does not mutate sources. |
| `lib/adapters/workspace.js` | Read and replace source files. Install, copy, retire and restore folders. Resolve project and instruction destinations. | Enforces physical path boundaries, exclusive creation and rollback. Does not own metadata or history rules. |
| `lib/adapters/local-data.js` | Read and atomically persist app state and revisions. | Does not decide which changes are allowed. |
| `lib/adapters/http.js` | Route requests. Check host, origin and session token. Serve public assets. Encode errors. | Receives the library. Does not construct it. |
| `public/app.js` | Coordinate navigation, selection, editing, review, dialogs and focus. | Uses the HTTP API. Source permissions remain enforced on the server. |
| `public/render-content.js` | Render escaped Markdown and review differences. | Pure text functions. No DOM or network access. |

`filesystem.js` contains shared filesystem primitives. `source-roots.js` defines the supported source locations. They are adapter details.

The application depends on these ports:

- `discovery.scan(state)` returns skills, instructions, projects, public archive records and warnings.
- `workspace` reads and replaces discovered files, lists supporting files, installs and archives skill folders, and resolves project and instruction destinations.
- `localData` loads and saves state, and reads and writes revision lists.
- `newId()` and `now()` supply revision and archive identifiers and timestamps.

`installSkill`, `retireSkill` and `restoreSkill` accept a commit callback. The filesystem adapter calls it after the source changes are ready. If persistence fails, the adapter reverses those source changes. The application publishes new state in memory only after persistence succeeds. This provides rollback for handled errors. It is not a crash recovery journal.

Background updates replace the browser list, filters and scan status. They do not reconstruct an open editor or dialog. A failed scan can be retried. Generation checks prevent a scan started before a mutation from publishing stale results. The complete `overview()` contract remains available for callers that need the full scan.

A save checks the current version, persists a revision, and asks the workspace adapter to replace the file. The adapter rechecks the target and version before an atomic rename. A conflict leaves the draft with the browser. A history write failure prevents the source replacement.

Add maintenance rules to the application or domain. Change path handling in the adapters. An alternate source implementation must satisfy the same ports, including path safety and rollback. Keep editor lifecycle and focus coordination in the browser owner. Do not split it into modules that only forward calls.

The existing `error.status` field is retained for compatibility with the API and store consumers. It is a transport-shaped error convention, not a fully independent domain error model. See [API.md](API.md) for the public contract.

## Verification scope

`npm test` covers application rules with in-memory ports, real filesystem adapters with temporary homes, HTTP security, and the create/edit/conflict/history/retire/restore workflow. Failure injection checks rollback when metadata persistence fails. A dependency test prevents application and domain imports from reaching infrastructure. Rendering tests check that user text is escaped.

Automated tests do not verify visual layout or keyboard focus in a real browser. Use `npm run demo` for those checks. Do not claim a new browser check based on previous test reports. The suite does not invoke skills in Codex or Claude, inspect their loaded instructions, simulate abrupt process termination, or measure clinical effectiveness.
