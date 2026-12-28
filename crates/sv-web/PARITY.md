# public/app.js parity map

Every function, event handler and API call of `public/app.js` and the Rust function that implements it.
`util` = `src/util.rs`, `state` = `src/state.rs`, `ui` = `src/ui.rs`, `render` = `src/render.rs`, `actions` = `src/actions.rs`, `events` = `src/events.rs`, `lib_ui` = `src/library_ui.rs`.
Modules `public/render-content.js`, `hierarchy.js`, `skill-search.js` map to `crates/sv-view/src/{render_content,hierarchy,skill_search}.rs`.

## Helpers and state

| app.js | Rust |
| --- | --- |
| `$` | `util::q`, `util::q_in`, `util::qa`, `util::qa_in`, `util::by_id` |
| `icons`, `icon` | `util::icon` |
| `scopeName` | `util::scope_name` |
| `shortPath` | `util::short_path` |
| `date` (Intl.DateTimeFormat en, medium/short) | `util::date` |
| `state` | `state::State` (thread-local, `state::with`, `state::update`) |
| `transitionRegion` (reduced-motion check, Element.animate) | `util::transition_region` |
| `api` (x-session-token, JSON body, error mapping with status and body) | `util::api`, `util::ApiError` |
| `notify` (toast, announcer, 4s/7s timer) | `util::notify`, `util::announce` |
| `dirty` | `State::dirty` |
| `canLeave` (window.confirm) | `ui::can_leave` |
| `skillItem`, `itemSource`, `inProject` | `state::skill_item`, `state::item_source`, `state::in_project` |
| `sections`, `projectPickerVisible`, `hasHierarchy`, `usesFileDialog`, `headingInfo` | `state::SECTIONS`, `State::project_picker_visible`, `has_hierarchy`, `uses_file_dialog`, `heading_title`, `heading_search` |
| `rememberFocus`, `focusElement`, `restoreFocus` | `ui::remember_focus`, `ui::remember_focus_of`, `util::focus_element`, `ui::restore_focus` |
| `rememberList`, `restoreList`, `focusRow` | `ui::remember_list`, `ui::restore_list`, `render::focus_row` |
| `syncEditingLayout` | `render::sync_editing_layout` |
| `projectFiles`, `visibleItems` | `State::project_files`, `State::visible_items` |
| `options` | `state::filter_options` |
| `searchField` | `render::search_field` |
| `connectionTabs`, `clientLabels`, `libraryStatus`, `linkAction`, `libraryRootActions`, `cancelButton` | `lib_ui`/`ui` constants and match tables (`ui::client_label`, `ui::CANCEL_BUTTON`, `lib_ui::library_status`, `link_action`, `root_action`, `CONNECTION_TABS`) |

## Rendering

| app.js | Rust |
| --- | --- |
| `render` | `render::render` (markup in `render::app_html`) |
| `renderScanStatus` | `render::render_scan_status` |
| `renderFilters` | `render::render_filters` (markup in `render::filters_html`) |
| `renderActiveFilters` | `render::render_active_filters` |
| `renderProjectPicker` | `render::project_picker_html` |
| `renderList` | `render::render_list` (markup in `render::list_view`) |
| `renderArchives` | `render::render_archives` (markup in `render::archives_html`) |
| `detailSelector`, `closeFileButton` | `render::detail_selector`, `render::close_file_button` |
| `renderDetail` | `render::render_detail` (markup in `render::detail_html`) |
| `renderFileContent` | `render::render_file_content` (markup in `render::file_content_html`) |
| `showInstructionLocations` | `render::show_instruction_locations` |
| `refresh`, `resetDetail`, `closeDetail`, `selectItem` | `render::refresh`, `reset_detail`, `close_detail`, `select_item` |
| `openDialog` | `ui::open_dialog` |

## Settings, library, client and review workflows

| app.js | Rust |
| --- | --- |
| `selectionFields`, `selectedClients` | `lib_ui::selection_fields`, `lib_ui::selected_clients` |
| `libraryRootSettings`, `showLibraryRootForm` | `lib_ui::library_root_settings`, `lib_ui::show_library_root_form` |
| `showLibraryFolderPicker` (`library-folders`) | `lib_ui::show_library_folder_picker` |
| `connectionProfile`, `clientConnections`, `selectConnectionsTab` | `lib_ui::connection_profile`, `client_connections`, `select_connections_tab` |
| `showLibrarySettings` (`library-settings`) | `lib_ui::show_library_settings` |
| `showClientProfile` | `lib_ui::show_client_profile` |
| `skillLinkRows`, `policyFields`, `showSkillConnections` | `lib_ui::skill_link_rows`, `policy_fields`, `show_skill_connections` |
| `reviewRow`, `adoptionRows`, `selectionLabel`, `showLibraryReview` (`library-review`) | `lib_ui::review_row`, `adoption_rows`, `selection_label`, `show_library_review` |
| `newSkill`, `candidates`, `newInstruction` | `lib_ui::new_skill`, `candidates`, `new_instruction` |
| `updateConnectionSubmit`, `updateImportLinks` | `lib_ui::update_connection_submit`, `update_import_links` |

## Editing, history, retire

| app.js | Rust |
| --- | --- |
| `reviewChanges` | `actions::review_changes` |
| `saveChanges` (`save`, 409 conflict compare dialog) | `actions::save_changes` |
| `loadHistory` (`history`) | `actions::load_history` |
| `reviewRevision` | `actions::review_revision` |
| `retire` | `actions::retire` |

## Action handler (`handleAction`) branches

All in `actions::handle_action`: `library-settings`, `skill-connections`, `open-project`, `project-picker`, `plugin-origin`, `toggle-filters`, `expand-all`, `collapse-all`, `load-plugin`, `plugin-file` (`plugin-file`), `view`, `nav`, `select`, `select-any`, `back`, `refresh` (`refresh-library`), `clear-filters`, `remove-filter`, `local-filter`, `new-skill`, `copy`, `new-instruction`, `instruction-locations`, `add-project`, `similar`, `back-content`, `edit`, `cancel-edit`, `review`, `preview-draft`, `history`, `revision`, `retire`, `favorite` (`metadata`), `restore-skill`.

## Event listeners

| app.js | Rust (`events::install`) |
| --- | --- |
| `document` click (disable button, action invoker, focus restore) | `events::on_document_click` |
| `document` input (`#search`, `#editor`, `#create-form`) | `events::on_input` |
| `document` change (`#section-select`, filters, `#instruction-scope`) | `events::on_change` |
| `dialog` submit (new folder, instruction folder, library root review, client connection review, skill connection review, library apply, create, copy, project, instruction) | `events::on_submit`, `new_library_folder`, `instruction_folder`, `submit_form`, `run_submit` |
| `dialog` click (every `data-dialog` action: `close`, `open-instruction`, `connections-tab`, `show-disconnected-clients`, `clear-adoptions`, `library-settings`, `library-settings-back`, `browse-library-folders`, `library-folder`, `library-folder-back`, `use-library-folder`, `import-options`, `library-root`, `client-profile`, `disconnect-client`, `reconcile-library`, `reconcile-skill`, `template`, `save`, `conflict-base`, `load-revision`, `retire`, `restore-skill`) | `events::on_dialog_click`, `events::dialog_action_async` |
| `dialog` change (instruction locations project, adoption, review-row, selection mode/clients) | `events::on_dialog_change` |
| `document` keydown (`/`, Ctrl/Cmd-S, tablist arrows, Home, End) | `events::on_keydown` |
| `dialog` close (focus restore on next animation frame) | closure in `events::install` |
| `fileDialog` cancel | closure in `events::install` |
| `window` beforeunload (draft protection, `preventDefault`, `returnValue`) | `events::on_beforeunload` |
| `document` focusout (deferred filter rerender) | `events::on_focusout` |
| `document` toggle, capture (tree expansion, lazy plugin load) | `events::on_toggle` |

## Discovery, plugins, boot

| app.js | Rust |
| --- | --- |
| `applyCatalog` | `actions::apply_catalog` |
| `beginDiscovery` (`refresh-library`, `catalog`, `catalog?revision=`, 400 ms polling, intent counter) | `actions::begin_discovery`, `schedule_poll`, `poll` |
| `loadPluginFiles` (`plugin-files`) | `actions::load_plugin_files` |
| `start` (`session`, error screen with retry) | `actions::start`, entry point `lib::main` (`#[wasm_bindgen(start)]`) |
| `Object.fromEntries(new FormData(form))` | `actions::form_payload` |

## API routes used

`session`, `overview`, `catalog`, `catalog?revision=`, `refresh-library`, `detail`, `file`, `plugin-files`, `plugin-file`, `history`, `save`, `metadata`, `retire`, `restore-skill`, `create-skill`, `copy-skill`, `projects`, `create-instruction`, `library-settings`, `library-folders`, `library-review`, `library-apply`.
