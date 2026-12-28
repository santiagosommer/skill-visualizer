# Local API

The API is internal to this local app. It returns JSON. IDs and versions are opaque. The app never executes file content.

GET `/api/session` returns `{token}`. Demo instances also return `demo: true`. POST requests require `Content-Type: application/json` and the token in `x-session-token`. The server rejects unexpected hosts, foreign origins and cross-site requests. Static responses use a same-origin Content Security Policy. Its `script-src` adds only `'wasm-unsafe-eval'`, which the WebAssembly interface needs to start.

## Reads

| Endpoint | Query | Result |
| --- | --- | --- |
| `/api/catalog` | Optional `revision` | Catalog and `scan`, or `{unchanged: true, scan}` |
| `/api/overview` | None | `{skills, instructions, projects, archives, warnings}` |
| `/api/detail` | `id` | `{item, files, similarities}` |
| `/api/file` | `id`, `file` | `{content, version, path}` |
| `/api/plugin-files` | Skill `id` from a known plugin | `{plugin, files}` |
| `/api/plugin-file` | Skill `id`, plugin-relative `file` | `{content, path}` |
| `/api/history` | `id`, `file` | `{revisions}` |
| `/api/library-settings` | None | `{root, libraryId, error, recovery, clients, skills}` |

`/api/catalog` starts discovery when needed and returns immediately. `scan` contains `{status, revision, error}`. Status is `scanning`, `complete` or `error`. Poll with the last revision to avoid retransmitting unchanged data. Stop polling at completion or error. Known files stay usable during refresh. `/api/overview` still waits for a complete scan.

`file` defaults to `SKILL.md`. Instruction callers must use a known basename. Supporting files are relative to the skill folder.

## Mutations

| Endpoint | JSON input | Result |
| --- | --- | --- |
| `/api/refresh-library` | `{}` | Catalog and `scan` |
| `/api/library-review` | Review input described below | `{token, action, rows, inventory}` |
| `/api/library-folders` | `{path?}`, an absolute folder path inside the app's home directory. Omit it to start at home. | `{path, parent, selectable, folders: [{name, path}]}`. Read-only. Requires a session token. |
| `/api/library-apply` | `{token, rows}`, with selected row IDs | `{ok, pending, id?}` |
| `/api/save` | `{id, file, content, version}` | `{content, version, path}` |
| `/api/metadata` | `{id, category?, tags?, favorite?}` | `{ok: true}` |
| `/api/create-skill` | `{name, description, body, selection?, target?}` | `{id}` |
| `/api/copy-skill` | `{id, name, selection?, target?}` | `{id}` |
| `/api/retire` | `{id}` | `{id: archiveId}` |
| `/api/restore-skill` | `{archiveId}` | `{id: skillId}` |
| `/api/restore-file` | `{id, file, revision, version}` | `{content, version, path}` |
| `/api/projects` | `{path}` | Project |
| `/api/create-instruction` | `{scope, client, projectId?, directory?, content}` | `{id}` |

Configured creation writes to the active library. Availability is `{mode: "all"}` by default or `{mode: "explicit", clients: [...]}`. Client IDs are `codex`, `claude` and `kiro`; an empty explicit list keeps the skill in the library. With a configured library, a legacy `target` of `codex` or `claude` maps to that explicit client when `selection` is omitted. `shared` maps to all. Without a configured library, the legacy creation API still accepts `target` only. Its default `shared` uses an original in `~/.agents/skills` and a directory link in `~/.claude/skills`.

### Library reviews

| Action | Additional input |
| --- | --- |
| `create`, `open`, `relocate` | `{path}`, absolute or beginning with `~/` |
| `connect` | `{client, evidence?, importMode?}`. For Codex and Kiro, send `evidence: {status, surface?, version?}`. The latest answer (`trial` or `confirmed`) controls automatic links for the client. Codex surfaces are `cli` and `desktop`. Kiro surfaces are `cli` and `ide`. |
| `disconnect` | `{client}`. Applying the review removes all links that the app still owns for that client in the active library. Include every required row. |
| `adopt`, `register`, `policy` | `{id, selection?, migrateAliases?}`. `migrateAliases` enables required alias rows on adoption. |
| `reconcile` | `{id?}`, where an omitted ID reviews all eligible links |

Submit the inputs alongside `action`. Reviews are read-only. Each row includes `id`, `label`, `enabled`, and optional `required`, `checked`, `operation`, `status`, `message`, `path`, and `target`. Use enabled row IDs in the apply request and include all required rows. Tokens expire after ten minutes and are consumed on apply. Required changes whose facts have changed return HTTP 409 with `STALE_REVIEW`. Changed optional link rows are omitted and returned in `pending`. Status fields distinguish an owned link, a matching foreign link, a missing link and a conflict. Runtime reporting remains unverified.

For `connect`, omit `importMode` to leave native folders in place. Set it to `"client"` to propose adopting each eligible native original with `{mode: "explicit", clients: [client]}`, or `"all"` for `{mode: "all"}`. This input applies only to newly adopted skills. Connections also propose links for registered skills whose saved selection includes the client.

Selecting a row with `operation: "adopt"` moves the whole folder from `path` to `target` and creates an owned directory link at `path`. These two changes are inseparable. A link row for another client can carry `group`, the ID of its adoption row. Include the group when selecting such a link. Trial links and trial source adoptions start unchecked. Sending only the required connection row saves the connection with no imports or link changes. Unavailable entries remain in `inventory` and can include a `message`. A stale selected original invalidates the entire apply.

Refresh requires the session token. It starts a background scan when one is not already active. Results from superseded scan generations are ignored.

Instruction `scope` is `global` or `project`. `client` is `codex` or `claude`. `directory` is relative to the registered project root and must already exist. Global files use `~/.codex/AGENTS.md` or `~/.claude/CLAUDE.md`. Project files use `AGENTS.md` or `CLAUDE.md`. Creation never overwrites an existing file.

## Records

A skill includes `id`, `kind`, `name`, `description`, `path`, `source`, `scope`, `writable`, `locations`, `projectIds`, `category`, `tags`, `favorite`, `appProvided`, `content` and `hash`. `projectId` identifies its initial project when present. Scope is `personal`, `project`, `plugin` or `system`. A personal copy can include `copiedFrom: {name, path, source, copiedAt}`.

Configured personal records can include `library: {status, selection?, adoptable?}`. Status is `registered`, `pending` or `native`. A registered skill uses its manifest ID. Pending and native skills are read-only until reviewed. Library archive records also identify their owning library ID.

An instruction includes `id`, `kind`, `name`, `path`, `source`, `scope`, `writable`, `locations`, `projectIds`, `client` and `imports`. Scope is `global`, `project` or `system`. `projectId` can also be present.

A project contains `{id, name, path}`. A public archive contains `{id, skillId, name, originalPath, originalParent, retiredAt, locations}`. Internal archive directory and alias records are not returned.

Skills and instructions include `discoveredAt: [{path, scope, projectId?}]`. Each occurrence identifies the source through which a canonical file was found. Use this field for hierarchy placement. The `locations` and `projectIds` arrays are independent lists.

Plugin records can include `plugin: {id, name, version, client, provider, appProvided, path}`. For Codex, the known `openai-bundled`, `openai-curated`, `openai-curated-remote` and `openai-primary-runtime` cache providers set `appProvided: true`. Canonical files under `~/.codex/skills/.system` also set it. Other sources set it to false; this does not imply personal authorship or plugin activation. Classification uses the physical source, including for linked skills. The plugin read endpoints accept a discovered skill ID and restrict access to its known plugin cache folder. They never enable writes. File listing skips dependency and generated folders and external links. Text reads use the existing UTF-8 and 2 MB checks.

A supporting file contains `{path, size}`. A similarity contains `{id, name, reason, score}`. A revision contains `{id, createdAt, content}`.

## Errors and invariants

Errors return `{error, code?}` with an HTTP error status. An external edit causes status 409 and code `CONFLICT`. When available, `current: {content, version, path}` lets the browser compare the latest content with the draft. A conflict detected during replacement can omit `current`; reload the file before retrying.

The library groups locations by realpath. Managed sources remain read-only through aliases. Copies are separate skills. Project edits affect original repository files without commits. Instruction discovery is a file map, not proof of what an agent session loaded.

The browser must review a draft before saving. The server enforces source permissions, file boundaries and version checks independently of the browser.

## Rust entry points

`sv_adapters::store::create_store(StoreOptions { home_dir, data_dir, transaction_checkpoint })` composes the local adapters and returns `Arc<sv_app::library::Library>`. `transaction_checkpoint` is an optional callback that tests use to stop a personal library transaction at a named step. `sv_app::library::Library::new(LibraryPorts { discovery, workspace, local_data, personal_library, new_id, now })` accepts injected ports for isolated application tests. `personal_library` is the optional configured-library filesystem port.

The Node entry points `createStore` from `lib/store.js`, `createLibrary` from `lib/application/library.js` and `createApp` from `server.js` were removed in the Rust cutover. Use the Rust entry points above in their place.

`Library` implements the `sv_app::api::LibraryApi` trait. Its operations are `overview()`, `catalog(revision)`, `refresh_catalog(payload)`, `detail(id)`, `read_file(id, file)`, `history(id, file)`, `plugin_files(id)`, `read_plugin_file(id, file)`, `save_file(payload)`, `restore_file(payload)`, `metadata(payload)`, `create_skill(payload)`, `copy_skill(payload)`, `retire_skill(payload)`, `restore_skill(payload)`, `add_project(payload)` and `create_instruction(payload)`. Each returns `Result<serde_json::Value, sv_domain::Fail>` with the JSON shapes in this document.

The configured-library operations are `library_settings()`, `browse_library_folders(payload)`, `review_library(payload)` and `apply_library(payload)`.

`skill_visualizer::create_app(AppOptions { home_dir, data_dir, store, demo })` returns an unbound `App`. Tests can inject a library through `store`. `App::serve(listener)` takes a caller-supplied `std::net::TcpListener`, which must be bound to a loopback address, and returns a `ServerHandle`. `ServerHandle::local_addr()` reports the bound address and `ServerHandle::shutdown()` stops the server. The `skill-visualizer` binary binds only to `127.0.0.1`.
