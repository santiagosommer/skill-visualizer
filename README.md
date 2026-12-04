# Skill Visualizer

Manage personal skills and agent instructions on your Mac. Edits are saved to the original files.

## Install on Mac

Requires **macOS 13.5 or later**.

1. **Check your Mac.** Open **Apple menu → About This Mac**. Look for **Chip** or **Processor**.
2. **Download the ZIP** that matches your Mac.
   - **Apple M-series chip** → [Download for Apple Silicon](https://github.com/santiagosommer/skill-visualizer/releases/latest/download/Skill-Visualizer-macOS-arm64.zip)
   - **Intel processor** → [Download for Intel](https://github.com/santiagosommer/skill-visualizer/releases/latest/download/Skill-Visualizer-macOS-x64.zip)
3. **Move the app before you open it.** Double-click the ZIP in **Downloads**. Drag **Skill Visualizer.app** from **Downloads** to **Applications** so Spotlight can find it.
4. **Open Skill Visualizer** from **Applications**. If macOS cannot verify the developer and you trust the download, select **System Settings → Privacy & Security → Open Anyway**.
5. **Choose your library.** In the app, open **Settings**. Select **Create library** or **Open existing library**.

## Setup

### Run from source

Install Git and Node.js 22 or later with npm. Check your tools with `git --version`, `node --version`, and `npm --version`. The workflows have been verified on macOS. Windows and Linux symlink behavior is unverified.

Clone with GitHub SSH access.

```sh
git clone git@github.com:santiagosommer/skill-visualizer.git
cd skill-visualizer
```

You can also clone with `git clone https://github.com/santiagosommer/skill-visualizer.git`.

The app has no npm dependencies. You can skip `npm install`. Choose a way to start it from the checkout.

- **Try the app with sample data.** Run `npm run demo` and open [http://127.0.0.1:4318](http://127.0.0.1:4318). The demo uses temporary files and works without an installed client.
- **Use the desktop app on macOS.** Follow the [desktop setup](#use-the-macos-desktop-app).
- **Use your own files in a browser.** Run `npm start` and open [http://127.0.0.1:4317](http://127.0.0.1:4317). The app discovers files in your home directory. Follow the library setup below to create skills and manage client links.

The server listens only on loopback. Press Control-C to stop it. If port 4317 is busy, run `PORT=4318 npm start` and open the matching URL. Use `npm run dev` to restart the server automatically when you change server code. Refresh the browser to see frontend changes.

If Claude Code shows a path that contains `skill-visualizer-demo-`, you opened the demo. On macOS the temporary path can start with `/private/`. Stop the demo, run `npm start`, and open the URL printed in that terminal. The normal Claude Code path is `~/.claude/skills` unless you set `SKILL_VISUALIZER_HOME` to use a different home directory.

### Use the macOS desktop app

Build the app on a Mac. Use the Xcode Command Line Tools and a standalone copy of Node.js 22 or later for your Mac. To install the command line tools, run `xcode-select --install`.

**If you already use the browser app**, you can use the same library, projects, client connections, and history in the desktop app.

1. In the terminal that runs the browser server, press Control-C.
2. Open a terminal in the project folder.
3. Set the desktop app to use the existing data folder. Run this command once. If you use a different data folder, replace `$PWD/.data` with its full path.

```sh
defaults write local.skill-visualizer.desktop DataDirectory -string "$PWD/.data"
```

**To start the desktop app**, run `npm run desktop` from the project folder. This command builds the app and opens its window. Open **Settings** to check the active library path.

For later use, double-click `dist/Skill Visualizer.app` in Finder. You can also move the app to Applications. The app contains Node.js. It starts its own local server when you open the window. It stops the server when you quit. After a source update, run `npm run desktop:build` to build a new copy in `dist/`.

| Folder | Contents |
| --- | --- |
| The library folder you select in **Settings** | Your skills and the library manifest |
| `~/Library/Application Support/Skill Visualizer` | Desktop settings, projects, and history for a new installation |
| `.data/` in the project folder | Browser app data by default. The desktop app also uses this folder if you select it with the command above. |

To use the default desktop data folder again, quit the app. Run `defaults delete local.skill-visualizer.desktop DataDirectory` and open the app again.

### Set up a personal library

1. In **Settings**, choose **Create library** for a new library or **Open existing library** for a folder that already contains `.skill-library.json` and `skills/`. Use **Browse** to pick an existing folder inside your home directory. To create a new folder, browse to its parent and select **New folder**. Enter the name and select **Use new folder**. You can also enter the full path, such as `~/skill-library`. Apply the review to create or open the library. Choose a folder outside this app checkout to keep your skills separate from the app's Git repository. Settings shows the active root.
2. Keep each whole skill folder under `<library-root>/skills/<name>`. The root also contains the versioned `.skill-library.json` manifest with stable skill IDs, relative paths, and client selections. To reuse a library from a private dotfiles checkout on another machine, make both the manifest and the `skills/` folders available there, then choose **Open existing library**. Opening makes the library active on that machine.
3. Review the client connections again on each machine. The manifest carries your client selections. The active path, connection evidence, and ownership of links are local to the machine. Opening a library creates no links. Review the proposed changes when connecting a client.

### Connect clients

In **Settings → Client connections → Not connected**, choose **Connect**. Choose **Only [client]** to make each imported skill available to that client, or **All connected clients** to include clients connected later. Both choices move each selected original folder into the active library and replace it with a directory symlink at the same client path. The review shows both paths. Clear the import selections to connect with no moves. You can separately approve links for skills already in the library.

| Client | Directory symlinks |
| --- | --- |
| Codex | `~/.codex/skills/<name>` |
| Claude Code | `~/.claude/skills/<name>` |
| Kiro | `~/.kiro/skills/<name>` |

This app uses client-specific paths and creates no new links in `~/.agents/skills`. Codex also documents a separate shared discovery path. Kiro CLI and IDE share one physical link location. For Codex and Kiro, answer the compatibility question. Choose **No** to review each link. Choose **Yes** after you verify that the client can load linked skills. This enables automatic links for new skills. Claude Code documents directory-link support. The app verifies link availability on disk. Client loading remains unverified.

Native skills you skip remain in place and read-only in the app. If an original has existing aliases in other clients, use **Review adoption** on that skill to review each affected path. The connection review also leaves foreign links, occupied destinations and unsafe folders in place. Use the **Connected** tab to disconnect a client. The review lists the managed links it will remove.

### Keep local data private

The default `.data/` directory is ignored by Git. It holds device settings, link ownership, categories, favorites, history, and retired skills. Keep this directory and any migration backups private. A new machine can open the portable library and establish its own connections without copying `.data/`. Keep a separate private backup if you need to retain saved revisions and retired skills.

The app makes no Git commits or pushes. It keeps source files and app data local.

### Try and verify safely

Press Control-C to stop `npm run demo` and remove its temporary home and app data. If port 4318 is busy, run `PORT=4319 npm run demo` and open the matching URL.

Run `npm test` from the checkout. The tests use disposable home and app-data directories and temporary loopback ports. They cover the local HTTP boundary, including host and origin checks and session tokens.

For a manual check with your own fixtures, use a dedicated test home and data directory.

```sh
SKILL_VISUALIZER_HOME=/path/to/fixture-home SKILL_VISUALIZER_DATA=/path/to/test-data PORT=4318 npm start
```

## Workflows

- Browse personal skills by category, tag, source, or favorite status.
- Search names, descriptions, and instructions within the current section.
- Compare identical files and suggested similarities. Similarity is a local text comparison, not a judgment about purpose.
- Choose a personal library folder in Settings. Create skills there and review where existing skills should be available.
- Edit the main skill file and instruction files. Review changes before saving.
- Recover earlier versions from local history.
- Copy a plugin or system skill to your personal library before editing it.
- Retire personal skills and restore them later.
- Add project folders to browse and edit their skills.
- Browse and edit global and project instruction files, including `AGENTS.md` and `CLAUDE.md`.

The library groups links to the same original. It keeps independent copies separate. A reviewed adoption moves the whole skill folder.

### Personal library and clients

In **Settings**, use **Relocate library** to review the folders, manifest, and links that will move. Relocation leaves unrelated files and folders at the old root and requires the same filesystem volume. Opening another library leaves the previous library's files and links in place.

New skills use **All connected clients** by default. Open a registered skill and choose **Manage clients** to change its availability. Turning off one client switches the skill to **Specific clients** and keeps all other supported clients selected, including disconnected ones. Clear all clients to keep the skill only in the library. Switch back to **All connected clients** to include future clients automatically. Connecting or reconnecting a client proposes links for skills whose saved selection includes it. Use **Review pending links** to revisit skipped links or reconcile the files on disk. A new folder created outside the app under the library's `skills/` folder appears as pending registration.

Adoption preserves saved organization and history. The review shows any existing directly supported client alias that needs replacement or removal. Links elsewhere block a move if the app discovers them. Plugins, system skills, and synced skills remain read-only and can be copied. A pre-existing link to the same target remains foreign. Disconnect removes links the app still owns for that client in the active library. Retired managed skills restore only into the current root of their owning library.

The app records intent in app data before making multi-file changes. After a restart it can roll back an uncommitted move or finish cleanup for a committed move. If an affected path was replaced or an installed folder changed, recovery can pause to preserve those files. Settings reports the path to review. Use one instance for a given app data folder. The app rejects writes based on stale app data.

Use the personal views for favorites and uncategorized skills. Open Filters for source, category and tag filters. Active filters stay visible when the controls are collapsed.

Plugins & system groups discovered plugin skills by plugin and version. Use Custom & third-party (the default), App-provided, or All to separate known Codex distributions from other sources. The other sources can include your own plugins and third-party plugins; the app does not infer authorship. Opening a plugin loads its file hierarchy, including manifests and supporting files. Select a text file to read it without editing the plugin. Binary files are listed but cannot be previewed as text. External links are excluded.

The selected file has one primary action. The file header shows the path of the open file. More actions contains history, similar skills, copying and retirement where available. Editing expands the workspace. Review changes before saving, or cancel to return to the list.

Press `/` to focus search. Press Command-S or Control-S while editing to review changes. In Settings, use arrow keys, Home and End to move between the client connection tabs.

Linked skill directories are supported. An individually linked `SKILL.md` is skipped with a warning, because its target does not identify which supporting files belong to that skill. Project links outside the registered project are read-only unless their original is already a known personal source.

## Source files and app data

The interface opens before discovery finishes. Files appear in batches while the scan continues in the background. Existing files remain usable during a refresh. No depth or entry-count limit is applied.

My skills lists each discovered personal skill once. Search above the list to filter results as you type. Skill names rank first, and the search can match names with minor typos. Search also respects favorites and organization filters. Select a personal skill to open its content and actions in a dialog. The file header shows the path. Projects opens with a project chooser. Select a project to see its skills and instruction files, with search, filters and Tree/List controls. Open a file from either view to read or edit it in a dialog. Use Projects above the project name to return to the chooser. Instructions shows global and project instructions in their hierarchy. Projects, Instructions and Plugins & system support Tree and List views. Branches start collapsed, except the selected project root, which opens on entry. Expand all and Collapse all control the current tree. Search preserves the ancestor folders of matching files. Linked locations can appear in several branches and open the same original. This hierarchy describes discovered files, not a running agent session.

Navigation reuses the discovered catalog. Opening a file reads its current content from disk. Use Refresh files to discover added or removed skills and update catalog descriptions. Writes still perform a fresh discovery and validate permissions, physical paths and versions.

Source files remain authoritative. Changes made in another editor are detected before a save. If the file changed, review the current file and your draft before trying again.

History keeps up to 100 previous versions per file. The text editor accepts UTF-8 files up to 2 MB. Copies are limited to 40 MB and 1500 entries. Discovery has no fixed folder-depth or entry-count limit. Each project is traversed once using directory entries. It reads only SKILL.md and recognized instruction files, including skills outside client-specific folders such as .kiro/skills. Directory links are followed inside skills folders, with cycle checks. Dependency and generated folders are skipped. Other Markdown files remain supporting documents; they are not automatically treated as skills.

Plugin caches, system skills, and synced skills are treated as read-only. A file in a plugin cache does not prove that the plugin is enabled. Likewise, the instruction map shows discovered files and scopes. It does not prove what an existing agent session loaded. Client versions and settings can affect discovery.

The app does not execute skill scripts, start agents, commit project edits, or upload source contents. Markdown previews render text without executing embedded HTML.

## Architecture

`createLibrary` owns skill maintenance. HTTP and the browser consume its operations. Its ports are injected objects, not base classes or a dependency injection framework.

The diagram shows code dependencies. Adapters implement the ports consumed by the application.

```mermaid
flowchart TD
    Window[macOS window] --> Desktop[desktop/server.js]
    Desktop --> Server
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
| `desktop/main.swift`, `desktop/server.js` | Open the macOS window. Start the local server and stop it when the app quits. | Use the same interface and maintenance operations as the browser app. |
| `server.js`, `lib/store.js` | Read configuration. Create and connect implementations. Start the loopback server. | No maintenance rules or HTTP routing. |
| `lib/application/library.js` | Authorize maintenance operations. Serialize writes. Check versions. Save history. Commit metadata, projects and archives. | No filesystem, HTTP, environment or adapter imports. |
| `lib/application/personal-library.js` | Derive and bind reviews for personal library changes. Decide link targets and preserve stable identities. | No filesystem or client process access. |
| `lib/application/catalog.js` | Coordinate background discovery, revisions and partial results. | In-memory only. Ignore results from superseded generations. |
| `lib/domain/skills.js` | Parse skill fields. Validate content and metadata. Determine source access. Compare skills. Prepare skill text. | Pure functions. No I/O or mutable shared state. |
| `lib/adapters/discovery.js` | Scan configured sources. Resolve and group originals. Report inaccessible paths. | Reads files and the supplied state snapshot. Does not mutate sources. |
| `lib/adapters/workspace.js` | Read and replace source files. Install, copy, retire and restore folders. Resolve project and instruction destinations. | Enforces physical path boundaries, exclusive creation and rollback. Does not own metadata or history rules. |
| `lib/adapters/local-data.js` | Read and atomically persist app state and revisions. | Does not decide which changes are allowed. |
| `lib/adapters/personal-library.js`, `lib/adapters/library-transactions.js` | Inspect physical library and client paths, persist the portable manifest, change reviewed folders and links, and recover interrupted operations. | Never execute clients or skill files. |
| `lib/adapters/http.js` | Route requests. Check host, origin and session token. Serve public assets. Encode errors. | Receives the library. Does not construct it. |
| `public/app.js` | Coordinate navigation, selection, editing, review, dialogs and focus. | Uses the HTTP API. Source permissions remain enforced on the server. |
| `public/render-content.js` | Render escaped Markdown and review differences. | Pure text functions. No DOM or network access. |

`filesystem.js` contains shared filesystem primitives. `source-roots.js` defines the supported source locations. They are adapter details.

The application depends on these ports:

- `discovery.scan(state)` returns skills, instructions, projects, public archive records and warnings.
- `workspace` reads and replaces discovered files, lists supporting files, installs and archives skill folders, and resolves project and instruction destinations.
- `localData` loads and saves state, and reads and writes revision lists.
- `newId()` and `now()` supply revision and archive identifiers and timestamps.

`installSkill`, `retireSkill` and `restoreSkill` in the legacy workspace accept a commit callback with rollback for handled errors. Configured personal library operations additionally record filesystem steps in a local journal and use the durable device state to distinguish rollback from committed cleanup on restart. The application publishes new state in memory after persistence succeeds. A device-state guard serializes updates across app instances and rejects stale state.

Background updates replace the browser list, filters and scan status. They do not reconstruct an open editor or dialog. A failed scan can be retried. Generation checks prevent a scan started before a mutation from publishing stale results. The complete `overview()` contract remains available for callers that need the full scan.

A save checks the current version, persists a revision, and asks the workspace adapter to replace the file. The adapter rechecks the target and version before an atomic rename. A conflict leaves the draft with the browser. A history write failure prevents the source replacement.

Add maintenance rules to the application or domain. Change path handling in the adapters. An alternate source implementation must satisfy the same ports, including path safety and rollback. Keep editor lifecycle and focus coordination in the browser owner. Do not split it into modules that only forward calls.

The existing `error.status` field is retained for compatibility with the API and store consumers. It is a transport-shaped error convention, not a fully independent domain error model. See [API.md](API.md) for the public contract.

## Publish a Mac release

Push a version tag on the commit you want to release. For example, run these commands from an up-to-date `main`:

```sh
git tag v1.0.1
git push origin v1.0.1
```

Use a new `vMAJOR.MINOR.PATCH` tag for each release. GitHub Actions uses the tag as the app version. It tests and builds the app on Apple Silicon and Intel. It publishes both ZIPs after both builds pass. The download links above follow the latest release automatically.

To test both builds before tagging, open **Actions → Release macOS app → Run workflow**. A manual run saves the ZIPs as workflow artifacts. Only a tag push publishes a release.

## Verification scope

The desktop server test uses a temporary home folder. It checks that the server opens a local port and serves the app page. It also checks that the server exits when its input pipe closes.

`npm test` covers application rules with in-memory ports, real filesystem adapters with temporary homes, HTTP security, and the create/edit/conflict/history/retire/restore workflow. Failure injection checks rollback when metadata persistence fails. A dependency test prevents application and domain imports from reaching infrastructure. Rendering tests check that user text is escaped.

The suite verifies process-kill recovery at selected move, manifest, link, and commit checkpoints. It does not establish recovery from arbitrary filesystem or power failure. Automated tests do not verify real-browser layout or keyboard focus. Use `npm run demo` for those checks. The suite does not invoke skills in Codex, Claude Code, or Kiro, inspect their loaded instructions, or measure clinical effectiveness.
