use crate::library_ui::*;
use crate::render::*;
use crate::state::{self, truthy};
use crate::ui::*;
use crate::util::*;
use serde_json::{json, Map, Value};
use sv_view::text::{js_string, js_string_or_empty};
use wasm_bindgen::JsCast;
use web_sys::Element;

fn t(value: &Value) -> bool {
    truthy(Some(value))
}

fn is_markdown(file: &str) -> bool {
    file.to_ascii_lowercase().ends_with(".md")
}

fn file_body(file: &str, content: &str) -> String {
    if is_markdown(file) {
        sv_view::markdown(content)
    } else {
        format!("<pre><code>{}</code></pre>", esc(content))
    }
}

pub fn review_changes() {
    if !state::with(|s| s.dirty()) {
        return;
    }
    let (path, locations, loaded, draft) = state::with(|s| {
        let loaded = s.loaded.clone().unwrap_or(Value::Null);
        let locations = s
            .detail
            .as_ref()
            .and_then(|d| d["item"]["locations"].as_array().cloned())
            .unwrap_or_default();
        (
            jstr(&loaded, "path"),
            locations,
            jstr(&loaded, "content"),
            s.draft.clone(),
        )
    });
    open_dialog(
        "Review changes",
        &format!(
            "<p class=\"mono\">{}</p>{}{}",
            esc(&short_path(&path)),
            if locations.len() > 1 {
                format!(
                    "<div class=\"notice warning\">This original is shared across {} locations. All of them will reflect this change.</div>",
                    locations.len()
                )
            } else {
                String::new()
            },
            sv_view::diff(&loaded, &draft)
        ),
        &format!(
            "{CANCEL_BUTTON}<button class=\"primary\" data-dialog=\"save\">Save changes</button>"
        ),
        DialogOpts::wide(),
    );
}

pub async fn save_changes() -> Res<()> {
    let (request, id, file, draft, version) = state::with(|s| {
        (
            s.request,
            s.selected.clone().unwrap_or_default(),
            s.file.clone(),
            s.draft.clone(),
            s.loaded
                .as_ref()
                .map(|l| l["version"].clone())
                .unwrap_or(Value::Null),
        )
    });
    let current = || {
        state::with(|s| {
            s.request == request && s.selected.as_deref() == Some(&id) && s.file == file
        })
    };
    let saved = api(
        "save",
        Some(json!({"id": id, "file": file, "content": draft, "version": version})),
    )
    .await;
    if !current() {
        return Ok(());
    }
    match saved {
        Ok(result) => {
            state::update(|s| {
                s.draft = js_string_or_empty(result.get("content"));
                s.loaded = Some(result);
                s.editing = false;
                s.file_view = "content".to_string();
            });
            dialog().close();
            let overview = api("overview", None).await;
            if !current() {
                return Ok(());
            }
            apply_overview(overview?, true);
            if !current() {
                return Ok(());
            }
            let detail = api(&format!("detail?id={}", encode(&id)), None).await;
            if !current() {
                return Ok(());
            }
            let detail = detail?;
            state::update(|s| s.detail = Some(detail));
            render_detail();
            notify(
                "Changes saved. The previous version is available in history.",
                false,
            );
            Ok(())
        }
        Err(error) => {
            if error.status == Some(409) && t(&error.body["current"]) {
                let current = error.body["current"].clone();
                let draft = state::with(|s| s.draft.clone());
                open_dialog(
                    "The file changed outside the app",
                    &format!(
                        "<div class=\"notice warning\">Your draft is intact. Review the current version before continuing.</div><p>Compare the current file with your draft:</p>{}",
                        sv_view::diff(&jstr(&current, "content"), &draft)
                    ),
                    "<button data-dialog=\"close\">Back to draft</button><button class=\"primary\" data-dialog=\"conflict-base\">Use current version as base and review</button>",
                    DialogOpts::wide().context(current),
                );
                Ok(())
            } else {
                Err(error)
            }
        }
    }
}

pub async fn load_history() -> Res<()> {
    let (selected, file) =
        state::with(|s| (s.selected.clone().unwrap_or_default(), s.file.clone()));
    let result = api(
        &format!("history?id={}&file={}", encode(&selected), encode(&file)),
        None,
    )
    .await?;
    let revisions = array(&result, "revisions").to_vec();
    let same = state::with(|s| s.selected.as_deref() == Some(selected.as_str()) && s.file == file);
    if !same {
        return Ok(());
    }
    state::update(|s| {
        s.history = revisions;
        s.file_view = "history".to_string();
    });
    render_detail();
    focus_element(q("#detail-view-title").as_ref());
    Ok(())
}

pub fn review_revision(id: &str) {
    let found = state::with(|s| {
        s.history
            .iter()
            .find(|item| item["id"].as_str() == Some(id))
            .cloned()
    });
    let Some(revision) = found else { return };
    let loaded = state::with(|s| jstr(s.loaded.as_ref().unwrap_or(&Value::Null), "content"));
    open_dialog(
        "Review previous version",
        &format!(
            "<p>Version from {}. Loading it does not save changes yet.</p>{}",
            esc(&date(&js_string(revision.get("createdAt")))),
            sv_view::diff(&loaded, &jstr(&revision, "content"))
        ),
        &format!("{CANCEL_BUTTON}<button class=\"primary\" data-dialog=\"load-revision\">Load into editor</button>"),
        DialogOpts::wide().context(revision),
    );
}

pub fn retire() {
    if !can_leave() {
        return;
    }
    let item = state::with(|s| {
        s.detail
            .as_ref()
            .map(|d| d["item"].clone())
            .unwrap_or(Value::Null)
    });
    let locations: Vec<String> = match item["locations"].as_array().filter(|l| !l.is_empty()) {
        Some(list) => list.iter().map(|p| js_string(Some(p))).collect(),
        None => vec![js_string_or_empty(item.get("path"))],
    };
    open_dialog(
        &format!("Retire {}", jstr(&item, "name")),
        &format!(
            "<p>Its files will be kept outside discovery locations. You can restore it from Retired.</p><h3>Affected locations</h3><ul class=\"locations\">{}</ul><div class=\"notice\">A session that has already loaded this skill may retain it until refreshed or restarted.</div>",
            locations
                .iter()
                .map(|path| format!("<li>{}</li>", esc(&short_path(path))))
                .collect::<String>()
        ),
        &format!("{CANCEL_BUTTON}<button class=\"danger\" data-dialog=\"retire\">Retire skill</button>"),
        DialogOpts::new().context(item["id"].clone()),
    );
}

fn reset_navigation(section: &str, filter: &str) {
    state::update(|s| {
        s.section = section.to_string();
        s.filter = filter.to_string();
        s.source = String::new();
        s.category = String::new();
        s.tag = String::new();
        s.query = String::new();
        s.project_id = String::new();
        s.filters_open = false;
        s.expand_all = false;
        s.collapse_all = false;
        s.list_scroll = 0.0;
    });
}

pub async fn load_plugin_files(key: &str, id: &str, retry: bool) {
    if !retry && state::with(|s| s.plugin_files.contains_key(key)) {
        return;
    }
    let revision = state::with(|s| s.plugin_revision);
    state::update(|s| {
        s.plugin_files
            .insert(key.to_string(), json!({"pending": true}));
    });
    let saved = remember_focus();
    render_list();
    restore_focus(&saved);
    match api(&format!("plugin-files?id={}", encode(id)), None).await {
        Ok(result) => {
            if revision != state::with(|s| s.plugin_revision) {
                return;
            }
            state::update(|s| {
                s.plugin_files.insert(key.to_string(), result);
            });
        }
        Err(error) => {
            if revision != state::with(|s| s.plugin_revision) {
                return;
            }
            state::update(|s| {
                s.plugin_files
                    .insert(key.to_string(), json!({"error": error.message}));
            });
        }
    }
    let focus = remember_focus();
    remember_list();
    render_list();
    restore_list();
    restore_focus(&focus);
}

pub async fn handle_action(button: Element) -> Res<()> {
    let action = dataset(&button, "action").unwrap_or_default();
    let action = action.as_str();
    if action == "library-settings" || action == "skill-connections" {
        if !can_leave() {
            return Ok(());
        }
        if action == "library-settings" {
            state::update(|s| s.connections_tab = None);
            show_library_settings(LibrarySettingsOpts::default()).await?;
        } else {
            show_skill_connections().await?;
        }
        return Ok(());
    }
    if action == "open-project" || action == "project-picker" {
        if !can_leave() {
            return Ok(());
        }
        let previous = state::with(|s| s.project_id.clone());
        reset_detail();
        let id = dataset(&button, "id").unwrap_or_default();
        state::update(|s| {
            s.project_id = if action == "open-project" {
                id.clone()
            } else {
                String::new()
            };
            s.query = String::new();
            s.source = String::new();
            s.category = String::new();
            s.tag = String::new();
            s.filters_open = false;
            s.expand_all = false;
            s.collapse_all = false;
            s.list_scroll = 0.0;
            s.expanded.clear();
            s.collapsed.clear();
            if action == "open-project" {
                s.expanded.insert(format!("project:{}", s.project_id));
            }
        });
        render();
        if action == "project-picker" {
            let target = qa("[data-action=\"open-project\"]")
                .into_iter()
                .find(|item| dataset(item, "id").as_deref() == Some(previous.as_str()));
            focus_element(target.as_ref());
        } else {
            focus_element(q("#section-title").as_ref());
        }
        transition_region("#project-picker, .content-split");
        return Ok(());
    }
    if action == "plugin-origin" {
        state::update(|s| s.plugin_origin = dataset(&button, "origin").unwrap_or_default());
        render_filters();
        render_list();
        transition_region("#library-list");
        return Ok(());
    }
    if action == "toggle-filters" {
        let open = state::update(|s| {
            s.filters_open = !s.filters_open;
            s.filters_open
        });
        if let Some(fields) = by_id("filter-fields") {
            set_hidden(&fields, !open);
        }
        let _ = button.set_attribute("aria-expanded", &open.to_string());
        if open {
            transition_region("#filter-fields");
        }
        return Ok(());
    }
    if action == "expand-all" || action == "collapse-all" {
        state::update(|s| {
            s.expand_all = action == "expand-all";
            s.collapse_all = action == "collapse-all";
            s.expanded.clear();
            s.collapsed.clear();
        });
        render_list();
        return Ok(());
    }
    if action == "load-plugin" {
        load_plugin_files(
            &dataset(&button, "root").unwrap_or_default(),
            &dataset(&button, "id").unwrap_or_default(),
            true,
        )
        .await;
        return Ok(());
    }
    if action == "plugin-file" {
        let id = dataset(&button, "id").unwrap_or_default();
        let file = dataset(&button, "file").unwrap_or_default();
        let result = api(
            &format!("plugin-file?id={}&file={}", encode(&id), encode(&file)),
            None,
        )
        .await?;
        open_dialog(
            &file,
            &format!(
                "<p class=\"field-help\">Plugin file. Read-only.</p><article class=\"markdown\">{}</article>",
                file_body(&file, &jstr(&result, "content"))
            ),
            "<button data-dialog=\"close\">Close</button>",
            DialogOpts::wide(),
        );
        return Ok(());
    }
    if action == "view" {
        state::update(|s| s.view = dataset(&button, "view").unwrap_or_default());
        render_filters();
        render_list();
        transition_region("#library-list");
        return Ok(());
    }
    match action {
        "nav" => {
            if !can_leave() {
                return Ok(());
            }
            reset_detail();
            reset_navigation(
                &dataset(&button, "section").unwrap_or_default(),
                &dataset(&button, "filter")
                    .filter(|f| !f.is_empty())
                    .unwrap_or_else(|| "all".to_string()),
            );
            render();
            focus_element(q("#section-title").as_ref());
            transition_region(".content-split, #archives, #project-picker");
        }
        "select" | "select-any" => {
            let tree_key = dataset(&button, "tree-key").filter(|k| !k.is_empty());
            state::update(|s| s.tree_key = tree_key);
            select_item(
                &dataset(&button, "id").unwrap_or_default(),
                action == "select-any",
            )
            .await;
        }
        "back" => close_detail(),
        "refresh" => {
            begin_discovery(true).await?;
            notify("Refreshing files in the background.", false);
        }
        "clear-filters" | "remove-filter" | "local-filter" => {
            let saved = remember_focus();
            state::update(|s| {
                if action == "clear-filters" {
                    s.query = String::new();
                    s.source = String::new();
                    s.category = String::new();
                    s.tag = String::new();
                } else if action == "remove-filter" {
                    match dataset(&button, "key").as_deref() {
                        Some("query") => s.query = String::new(),
                        Some("source") => s.source = String::new(),
                        Some("category") => s.category = String::new(),
                        Some("tag") => s.tag = String::new(),
                        _ => {}
                    }
                } else {
                    s.filter = dataset(&button, "filter").unwrap_or_default();
                }
            });
            if let Some(search) = q("#search") {
                set_input_value(&search, &state::with(|s| s.query.clone()));
            }
            render_filters();
            render_list();
            if action == "local-filter" {
                restore_focus(&saved);
            } else {
                focus_element(q("#search").as_ref());
            }
        }
        "new-skill" => new_skill(false).await?,
        "copy" => new_skill(true).await?,
        "new-instruction" => new_instruction(),
        "instruction-locations" => show_instruction_locations(None, ""),
        "add-project" => {
            if !can_leave() {
                return Ok(());
            }
            open_dialog(
                "Add project",
                &format!("<form id=\"project-form\"><label>Repository folder<input name=\"path\" required placeholder=\"~/projects/my-project\" autocomplete=\"off\"></label><p class=\"field-help\">The app will find skills and instructions in this project. Edits are saved to the original files.</p><div class=\"dialog-form-footer\">{CANCEL_BUTTON}<button class=\"primary\" type=\"submit\">Add project</button></div></form>"),
                "",
                DialogOpts::new().action("project"),
            );
        }
        "similar" => {
            state::update(|s| s.file_view = "similar".to_string());
            render_detail();
            focus_element(q("#detail-view-title").as_ref());
        }
        "back-content" => {
            state::update(|s| s.file_view = "content".to_string());
            render_detail();
            focus_element(q("#file-content").as_ref());
        }
        "edit" => {
            if state::with(|s| s.loaded.is_none()) {
                return Ok(());
            }
            state::update(|s| {
                s.editing = true;
                s.file_view = "content".to_string();
            });
            render_detail();
            focus_plain(q("#editor"));
        }
        "cancel-edit" => {
            if !can_leave() {
                return Ok(());
            }
            state::update(|s| {
                s.draft = jstr(s.loaded.as_ref().unwrap_or(&Value::Null), "content");
                s.editing = false;
            });
            render_detail();
            focus_element(q("[data-action=\"edit\"]").as_ref());
        }
        "review" => review_changes(),
        "preview-draft" => {
            let (file, draft) = state::with(|s| (s.file.clone(), s.draft.clone()));
            open_dialog(
                "Draft preview",
                &format!("<article class=\"markdown\">{}", file_body(&file, &draft)),
                "<button data-dialog=\"close\">Back to editor</button>",
                DialogOpts::wide(),
            );
        }
        "history" => load_history().await?,
        "revision" => review_revision(&dataset(&button, "id").unwrap_or_default()),
        "retire" => retire(),
        "favorite" => {
            let Some((request, id, favorite)) = state::with(|s| {
                let item = &s.detail.as_ref()?["item"];
                Some((
                    s.request,
                    item["id"].as_str()?.to_owned(),
                    !t(&item["favorite"]),
                ))
            }) else {
                return Ok(());
            };
            api("metadata", Some(json!({"id": id, "favorite": favorite}))).await?;
            let current = state::update(|s| {
                if let Some(item) = s.data["skills"]
                    .as_array_mut()
                    .and_then(|skills| skills.iter_mut().find(|item| item["id"] == id))
                {
                    item["favorite"] = json!(favorite);
                }
                if let Some(detail) = s
                    .detail
                    .as_mut()
                    .filter(|d| s.request == request && d["item"]["id"] == id)
                {
                    detail["item"]["favorite"] = json!(favorite);
                    return true;
                }
                false
            });
            let saved = remember_focus();
            render_list();
            if saved.as_ref().is_some_and(|s| !s.element.is_connected()) {
                restore_focus(&saved);
            }
            if current {
                render_detail();
                notify(
                    if favorite {
                        "Added to favorites."
                    } else {
                        "Removed from favorites."
                    },
                    false,
                );
            }
        }
        "restore-skill" => {
            let id = dataset(&button, "id").unwrap_or_default();
            let archive = state::with(|s| {
                s.archives()
                    .iter()
                    .find(|item| item["id"].as_str() == Some(id.as_str()))
                    .cloned()
            });
            let Some(archive) = archive else {
                return Err(ApiError::new(
                    "Cannot read properties of undefined (reading 'name')",
                ));
            };
            open_dialog(
                "Restore skill",
                &format!(
                    "<p>Restoring <strong>{}</strong> to its original locations.</p><p class=\"mono\">{}</p><p class=\"field-help\">If a location is already occupied, the operation will stop to preserve both files.</p>",
                    jesc(&archive, "name"),
                    esc(&short_path(&jstr(&archive, "originalPath")))
                ),
                &format!("{CANCEL_BUTTON}<button class=\"primary\" data-dialog=\"restore-skill\">Restore skill</button>"),
                DialogOpts::new().context(archive["id"].clone()),
            );
        }
        _ => {}
    }
    Ok(())
}

pub fn apply_catalog(result: &Value) {
    let scanning = result["scan"]["status"].as_str() == Some("scanning");
    let unchanged = t(&result["unchanged"]);
    state::update(|s| s.scan = result["scan"].clone());
    if !unchanged {
        state::update(|s| {
            if scanning {
                let combine = |key: &str| -> Value {
                    let mut merged: Vec<Value> = Vec::new();
                    let current = s
                        .data
                        .get(key)
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    let incoming = result
                        .get(key)
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    for item in current.into_iter().chain(incoming) {
                        let id = js_string_or_empty(item.get("id"));
                        match merged
                            .iter()
                            .position(|existing| js_string_or_empty(existing.get("id")) == id)
                        {
                            Some(index) => merged[index] = item,
                            None => merged.push(item),
                        }
                    }
                    Value::Array(merged)
                };
                let skills = combine("skills");
                let instructions = combine("instructions");
                let mut data = result.clone();
                data["skills"] = skills;
                data["instructions"] = instructions;
                s.data = data;
            } else {
                s.data = result.clone();
            }
        });
        let saved = remember_focus();
        remember_list();
        let in_filters = active_element()
            .and_then(|active| closest(&active, "#filters"))
            .is_some();
        if !in_filters {
            render_filters();
        } else {
            state::update(|s| s.pending_filters = true);
        }
        render_list();
        restore_list();
        restore_focus(&saved);
    }
    render_scan_status();
    if dialog().open() && dialog_action().as_deref() == Some("create") {
        candidates();
    }
}

fn schedule_poll(intent: u64) {
    let handle = set_timeout(400, move || {
        wasm_bindgen_futures::spawn_local(poll(intent));
    });
    state::update(|s| s.discovery_timer = handle);
}

async fn poll(intent: u64) {
    if intent != state::with(|s| s.discovery_intent) {
        return;
    }
    let revision = state::with(|s| js_string(s.scan.get("revision")));
    match api(&format!("catalog?revision={revision}"), None).await {
        Ok(next) => {
            if intent != state::with(|s| s.discovery_intent) {
                return;
            }
            apply_catalog(&next);
            if next["scan"]["status"].as_str() == Some("scanning") {
                schedule_poll(intent);
            }
        }
        Err(error) => {
            state::update(|s| {
                if let Some(scan) = s.scan.as_object_mut() {
                    scan.insert("status".to_string(), json!("error"));
                    scan.insert("error".to_string(), json!(error.message));
                }
            });
            render_scan_status();
        }
    }
}

pub async fn begin_discovery(restart: bool) -> Res<()> {
    let intent = state::update(|s| {
        s.discovery_intent += 1;
        s.discovery_intent
    });
    clear_timeout(state::with(|s| s.discovery_timer));
    if restart {
        state::update(|s| {
            s.plugin_revision += 1;
            s.plugin_files.clear();
        });
    }
    let result = if restart {
        api("refresh-library", Some(json!({}))).await?
    } else {
        api("catalog", None).await?
    };
    if intent != state::with(|s| s.discovery_intent) {
        return Ok(());
    }
    apply_catalog(&result);
    if result["scan"]["status"].as_str() == Some("scanning") {
        schedule_poll(intent);
    }
    Ok(())
}

pub async fn start() {
    render();
    let outcome: Res<()> = async {
        let session = api("session", None).await?;
        state::update(|s| {
            s.token = js_string_or_empty(session.get("token"));
            s.demo = session["demo"] == json!(true);
        });
        render();
        begin_discovery(false).await
    }
    .await;
    if let Err(error) = outcome {
        if let Some(app) = by_id("app") {
            app.set_inner_html(&format!(
                "<div class=\"connection-error\"><span class=\"brand-icon\" aria-hidden=\"true\">▥</span><h1>Could not open the library</h1><p>{}</p><button class=\"primary\" id=\"retry\">Try again</button></div>",
                esc(&error.message)
            ));
        }
        if let Some(retry) = by_id("retry") {
            listen::<web_sys::Event>(retry.unchecked_ref(), "click", false, |_| {
                wasm_bindgen_futures::spawn_local(start());
            });
        }
    }
}

pub fn form_payload(data: &web_sys::FormData) -> Map<String, Value> {
    let mut payload = Map::new();
    if let Ok(Some(iterator)) = js_sys::try_iter(data) {
        for entry in iterator.flatten() {
            let pair: js_sys::Array = entry.unchecked_into();
            if let (Some(key), Some(value)) = (pair.get(0).as_string(), pair.get(1).as_string()) {
                payload.insert(key, Value::String(value));
            }
        }
    }
    payload
}
