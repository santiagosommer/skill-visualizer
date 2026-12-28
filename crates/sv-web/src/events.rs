use crate::actions::*;
use crate::library_ui::*;
use crate::render::*;
use crate::state::{self, truthy};
use crate::ui::*;
use crate::util::*;
use serde_json::{json, Map, Value};
use sv_view::text::{is_js_space, js_string, js_string_or_empty};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;
use web_sys::{Element, Event};

fn t(value: &Value) -> bool {
    truthy(Some(value))
}

fn dialog_element() -> Element {
    dialog().unchecked_into()
}

fn trim_js(value: &str) -> &str {
    value.trim_matches(is_js_space)
}

fn show_inline_error(form_error_id: &str, message: &str) -> Option<Element> {
    let error = q_in(&dialog_element(), form_error_id)?;
    error.set_text_content(Some(message));
    set_hidden(&error, false);
    Some(error)
}

pub fn install() {
    let doc: web_sys::EventTarget = document().unchecked_into();
    let dlg: web_sys::EventTarget = dialog().unchecked_into();
    let fdlg: web_sys::EventTarget = file_dialog().unchecked_into();
    let win: web_sys::EventTarget = window().unchecked_into();
    listen::<Event>(&doc, "click", false, on_document_click);
    listen::<Event>(&doc, "input", false, on_input);
    listen::<Event>(&doc, "change", false, on_change);
    listen::<Event>(&dlg, "submit", false, on_submit);
    listen::<Event>(&dlg, "click", false, on_dialog_click);
    listen::<Event>(&dlg, "change", false, on_dialog_change);
    listen::<Event>(&doc, "keydown", false, on_keydown);
    listen::<Event>(&dlg, "close", false, |_| {
        let saved = state::with(|s| s.dialog_invoker.clone());
        request_animation_frame(move || {
            if !dialog().open() {
                restore_focus(&saved);
            }
        });
    });
    listen::<Event>(&fdlg, "cancel", false, |event| {
        event.prevent_default();
        close_detail();
    });
    listen::<Event>(&win, "beforeunload", false, on_beforeunload);
    listen::<Event>(&doc, "focusout", false, on_focusout);
    listen::<Event>(&doc, "toggle", true, on_toggle);
}

fn on_document_click(event: Event) {
    let Some(target) = target_element(&event) else {
        return;
    };
    let Some(button) = closest(&target, "[data-action]") else {
        return;
    };
    if contains(&dialog_element(), &button) || is_disabled(&button) {
        return;
    }
    let saved = remember_focus_of(&button);
    state::update(|s| s.action_invoker = Some(saved.clone()));
    set_disabled(&button, true);
    spawn_local(async move {
        if let Err(error) = handle_action(button.clone()).await {
            notify(&error.message, true);
        }
        set_disabled(&button, false);
        state::update(|s| s.action_invoker = None);
        let body_focused = active_element().is_none_or(|e| e.tag_name() == "BODY");
        if !dialog().open() && body_focused {
            restore_focus(&Some(saved));
        }
    });
}

fn on_input(event: Event) {
    let Some(target) = target_element(&event) else {
        return;
    };
    if target.id() == "search" {
        let value = input_value(&target);
        state::update(|s| s.query = value);
        render_active_filters();
        render_list();
        if state::with(|s| s.section == "personal") {
            state::update(|s| s.list_scroll = 0.0);
            restore_list();
        }
    }
    if target.id() == "editor" {
        let value = input_value(&target);
        state::update(|s| s.draft = value);
        let dirty = state::with(|s| s.dirty());
        if let Some(status) = by_id("edit-status") {
            status.set_text_content(Some(if dirty {
                "Unsaved changes"
            } else {
                "No changes"
            }));
            let _ = status.class_list().toggle_with_force("dirty", dirty);
        }
        if let Some(review) = q("[data-action=\"review\"]") {
            set_disabled(&review, !dirty);
        }
    }
    if closest(&target, "#create-form").is_some() {
        candidates();
    }
}

fn on_change(event: Event) {
    let Some(target) = target_element(&event) else {
        return;
    };
    let id = target.id();
    if id == "section-select" {
        let section = input_value(&target);
        if !can_leave() {
            set_input_value(&target, &state::with(|s| s.section.clone()));
            return;
        }
        reset_detail();
        state::update(|s| {
            s.section = section;
            s.filter = "all".to_string();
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
        render();
        focus_element(q("#section-select").as_ref());
        transition_region(".content-split, #archives, #project-picker");
        return;
    }
    if matches!(
        id.as_str(),
        "source-filter" | "category-filter" | "tag-filter" | "project-filter"
    ) {
        let saved = remember_focus();
        let value = input_value(&target);
        state::update(|s| match id.as_str() {
            "source-filter" => s.source = value,
            "category-filter" => s.category = value,
            "tag-filter" => s.tag = value,
            _ => s.project_id = value,
        });
        render_filters();
        render_list();
        restore_focus(&saved);
    }
    if id == "instruction-scope" {
        if let Some(fields) = by_id("instruction-project-fields") {
            set_hidden(&fields, input_value(&target) != "project");
        }
    }
}

fn on_submit(event: Event) {
    event.prevent_default();
    let Some(form) = target_element(&event) else {
        return;
    };
    let id = form.id();
    if id == "new-library-folder-form" {
        new_library_folder(&form);
        return;
    }
    if id == "instruction-folder-form" {
        let submitter = event
            .dyn_ref::<web_sys::SubmitEvent>()
            .and_then(|e| e.submitter())
            .map(|s| s.unchecked_into::<Element>());
        instruction_folder(&form, submitter);
        return;
    }
    let Some(button) = q_in(&form, "[type=\"submit\"]") else {
        return;
    };
    if is_disabled(&button) {
        return;
    }
    set_disabled(&button, true);
    let Ok(html_form) = form.clone().dyn_into::<web_sys::HtmlFormElement>() else {
        set_disabled(&button, false);
        return;
    };
    let Ok(data) = web_sys::FormData::new_with_form(&html_form) else {
        set_disabled(&button, false);
        return;
    };
    spawn_local(submit_form(form, button, data));
}

fn new_library_folder(form: &Element) {
    let field = q_in(form, "[name=\"name\"]");
    let name = field
        .as_ref()
        .map(|f| trim_js(&input_value(f)).to_string())
        .unwrap_or_default();
    let context = dialog_context();
    let folders = array(&context, "folders");
    let invalid = name.is_empty()
        || name == "."
        || name == ".."
        || name
            .chars()
            .any(|c| c == '\\' || c == '/' || (c as u32) < 0x20);
    let message = if invalid {
        "Enter a folder name without slashes."
    } else if folders
        .iter()
        .any(|entry| entry["name"].as_str() == Some(name.as_str()))
    {
        "A folder with this name already exists. Choose it from the list or enter a different name."
    } else {
        ""
    };
    if !message.is_empty() {
        if let Some(error) = by_id("new-library-folder-error") {
            error.set_text_content(Some(message));
            set_hidden(&error, false);
        }
        focus_element(field.as_ref());
        return;
    }
    show_library_root_form(
        context["action"].as_str().unwrap_or(""),
        &context["root"],
        &format!("{}/{}", js_string_or_empty(context.get("folder")), name),
    );
}

fn is_windows_drive(input: &str) -> bool {
    let mut chars = input.chars();
    matches!((chars.next(), chars.next()), (Some(c), Some(':')) if c.is_ascii_alphabetic())
}

fn instruction_folder(form: &Element, submitter: Option<Element>) {
    let Some(field) = q_in(form, "[name=\"folder\"]") else {
        return;
    };
    let reset = submitter
        .as_ref()
        .and_then(|s| s.get_attribute("name"))
        .as_deref()
        == Some("reset");
    let input = if reset {
        String::new()
    } else {
        trim_js(&input_value(&field)).replace('\\', "/")
    };
    let parts: Vec<&str> = input.split('/').collect();
    if input.starts_with('/') || is_windows_drive(&input) || parts.contains(&"..") {
        show_inline_error(
            "#dialog-error",
            "Enter a relative folder path within the project.",
        );
        focus_element(Some(&field));
        return;
    }
    let directory = if input.is_empty() {
        String::new()
    } else {
        let joined = parts
            .iter()
            .filter(|part| !part.is_empty() && **part != ".")
            .copied()
            .collect::<Vec<_>>()
            .join("/");
        if joined.is_empty() {
            ".".to_string()
        } else {
            joined
        }
    };
    let project = q_in(form, "[name=\"projectId\"]")
        .map(|p| input_value(&p))
        .unwrap_or_default();
    show_instruction_locations(Some(project), &directory);
    focus_element(q_in(&dialog_element(), "#map-directory").as_ref());
}

fn get_all(data: &web_sys::FormData, name: &str) -> Vec<String> {
    data.get_all(name)
        .iter()
        .filter_map(|v| v.as_string())
        .collect()
}

async fn run_submit(
    form: &Element,
    data: &web_sys::FormData,
    action: Option<String>,
    context: Value,
) -> Res<()> {
    let mut payload = form_payload(data);
    let reviewing = action.as_deref() == Some("library-root-location");
    if reviewing {
        let input = json!({"action": context["action"], "path": payload.get("path").cloned().unwrap_or(Value::Null)});
        return show_library_review(input, Some(form)).await;
    }
    if action.as_deref() == Some("client-connection") {
        let mut input = Map::new();
        input.insert("action".into(), json!("connect"));
        input.insert("client".into(), context["client"].clone());
        if let Some(mode) = payload.get("importMode").filter(|v| t(v)) {
            input.insert("importMode".into(), mode.clone());
        }
        if let Some(status) = payload.get("status").filter(|v| t(v)) {
            input.insert("evidence".into(), json!({"status": status}));
        }
        return show_library_review(Value::Object(input), Some(form)).await;
    }
    if action.as_deref() == Some("skill-connection") {
        let mut input = context.as_object().cloned().unwrap_or_default();
        input.insert("selection".into(), selected_clients(data));
        input.insert("migrateAliases".into(), json!(data.has("migrate-aliases")));
        return show_library_review(Value::Object(input), Some(form)).await;
    }
    if action.as_deref() == Some("library-apply") {
        let review = context["review"].clone();
        let input = context["input"].clone();
        let rows = get_all(data, "review-row");
        let result = api(
            "library-apply",
            Some(json!({"token": review["token"], "rows": rows})),
        )
        .await?;
        dialog().close();
        let root_change = matches!(
            input["action"].as_str(),
            Some("open") | Some("create") | Some("relocate")
        );
        if root_change {
            reset_detail();
        }
        refresh(!root_change).await?;
        let selected = state::with(|s| s.selected.clone());
        if t(&input["id"]) && selected.is_some() {
            select_item(&js_string(input.get("id")), false).await;
        } else if t(&input["importMode"])
            && selected
                .as_ref()
                .is_some_and(|id| rows.contains(&format!("adopt:{id}")))
        {
            select_item(&selected.unwrap_or_default(), false).await;
        }
        let pending = result["pending"].as_array().is_some_and(|p| !p.is_empty());
        notify(
            if pending {
                "Changes applied. Some link paths changed and remain pending."
            } else {
                "Reviewed changes applied."
            },
            false,
        );
        if !t(&input["id"]) {
            show_library_settings(LibrarySettingsOpts {
                client: input["client"].as_str().map(str::to_string),
                ..Default::default()
            })
            .await?;
        }
        return Ok(());
    }
    payload.remove("selection-mode");
    payload.remove("selection-client");
    let selection = selected_clients(data);
    let result = match action.as_deref() {
        Some("create") => {
            payload.insert("selection".into(), selection);
            api("create-skill", Some(Value::Object(payload))).await?
        }
        Some("copy") => {
            payload.insert("id".into(), context.clone());
            payload.insert("selection".into(), selection);
            api("copy-skill", Some(Value::Object(payload))).await?
        }
        Some("project") => api("projects", Some(Value::Object(payload))).await?,
        Some("instruction") => api("create-instruction", Some(Value::Object(payload))).await?,
        _ => return Ok(()),
    };
    let action = action.unwrap_or_default();
    dialog().close();
    if action == "project" {
        reset_detail();
        let id = js_string_or_empty(result.get("id"));
        state::update(|s| {
            s.section = "projects".to_string();
            s.project_id = id.clone();
            s.expanded.insert(format!("project:{id}"));
            s.collapsed.remove(&format!("project:{id}"));
            s.collapse_all = false;
        });
        render();
        begin_discovery(true).await?;
        notify(
            "Project added. Discovering its files in the background.",
            false,
        );
    } else {
        reset_detail();
        state::update(|s| {
            s.section = if action == "instruction" {
                "instructions"
            } else {
                "personal"
            }
            .to_string();
            s.filter = "all".to_string();
            s.query = String::new();
            s.source = String::new();
            s.category = String::new();
            s.tag = String::new();
            s.project_id = String::new();
        });
        refresh(true).await?;
        select_item(&js_string(result.get("id")), false).await;
        notify(
            match action.as_str() {
                "instruction" => "Instruction file created.",
                "copy" => "Personal copy created.",
                _ => "Skill created.",
            },
            false,
        );
    }
    Ok(())
}

async fn submit_form(form: Element, button: Element, data: web_sys::FormData) {
    let action = dialog_action();
    let context = dialog_context();
    let reviewing = action.as_deref() == Some("library-root-location");
    if let Err(error) = run_submit(&form, &data, action, context).await {
        let dlg = dialog_element();
        if !dialog().open() || !contains(&dlg, &form) {
            let current = dialog_action();
            if !dialog().open()
                && !reviewing
                && !matches!(
                    current.as_deref(),
                    Some("client-connection") | Some("skill-connection")
                )
            {
                notify(&error.message, true);
            }
        } else {
            set_dialog_error(&error.message);
        }
    }
    set_disabled(&button, false);
}

fn on_dialog_click(event: Event) {
    let Some(target) = target_element(&event) else {
        return;
    };
    let Some(button) = closest(&target, "[data-dialog]") else {
        return;
    };
    if is_disabled(&button) {
        return;
    }
    let action = dataset(&button, "dialog").unwrap_or_default();
    match action.as_str() {
        "close" => {
            dialog().close();
            return;
        }
        "open-instruction" => {
            if !can_leave() {
                return;
            }
            dialog().close();
            reset_detail();
            let id = dataset(&button, "id").unwrap_or_default();
            spawn_local(async move {
                select_item(&id, true).await;
            });
            return;
        }
        "connections-tab" => {
            select_connections_tab(&dataset(&button, "group").unwrap_or_default());
            return;
        }
        "show-disconnected-clients" => {
            select_connections_tab("not-connected");
            return;
        }
        "clear-adoptions" => {
            for input in qa_in(&dialog_element(), "[data-adoption]") {
                if let Some(checkbox) = input.dyn_ref::<web_sys::HtmlInputElement>() {
                    checkbox.set_checked(false);
                }
                update_import_links(&input);
            }
            update_connection_submit();
            return;
        }
        _ => {}
    }
    set_disabled(&button, true);
    spawn_local(async move {
        let outcome = dialog_action_async(&button, &action).await;
        if let Err(error) = outcome {
            let dlg = dialog_element();
            if !dialog().open() || !contains(&dlg, &button) {
                if !dialog().open()
                    && matches!(action.as_str(), "restore-skill" | "retire" | "save")
                {
                    notify(&error.message, true);
                }
            } else {
                set_dialog_error(&error.message);
            }
        }
        set_disabled(&button, false);
    });
}

async fn dialog_action_async(button: &Element, action: &str) -> Res<()> {
    let context = dialog_context();
    match action {
        "library-settings" => {
            show_library_settings(LibrarySettingsOpts {
                client: context["client"].as_str().map(str::to_string),
                source: Some(button.clone()),
                ..Default::default()
            })
            .await?
        }
        "library-settings-back" => {
            show_library_settings(LibrarySettingsOpts {
                root_action: context["action"].as_str().map(str::to_string),
                source: Some(button.clone()),
                ..Default::default()
            })
            .await?
        }
        "browse-library-folders" => {
            let draft = button
                .dyn_ref::<web_sys::HtmlButtonElement>()
                .and_then(|b| b.form())
                .and_then(|form| q_in(form.unchecked_ref(), "[name=\"path\"]"))
                .map(|field| input_value(&field))
                .unwrap_or_default();
            let mut merged = context.as_object().cloned().unwrap_or_default();
            merged.insert("draft".into(), json!(draft));
            show_library_folder_picker(None, Value::Object(merged), button).await?
        }
        "library-folder" => {
            show_library_folder_picker(dataset(button, "path").as_deref(), context, button).await?
        }
        "library-folder-back" | "use-library-folder" => {
            let key = if action == "use-library-folder" {
                "folder"
            } else {
                "draft"
            };
            show_library_root_form(
                context["action"].as_str().unwrap_or(""),
                &context["root"],
                &js_string_or_empty(context.get(key)),
            );
        }
        "import-options" => {
            let input = &context["input"];
            show_client_profile(
                input["client"].as_str().unwrap_or(""),
                input["evidence"]["status"].as_str() == Some("confirmed"),
                input["importMode"].as_str().unwrap_or("client"),
            );
        }
        "library-root" => show_library_root_form(
            &dataset(button, "library-action").unwrap_or_default(),
            &context["root"],
            "",
        ),
        "client-profile" => show_client_profile(
            &dataset(button, "client").unwrap_or_default(),
            false,
            "client",
        ),
        "disconnect-client" => {
            show_library_review(
                json!({"action": "disconnect", "client": dataset(button, "client")}),
                Some(button),
            )
            .await?
        }
        "reconcile-library" | "reconcile-skill" => {
            let mut input = json!({"action": "reconcile"});
            if action == "reconcile-skill" {
                input["id"] = json!(state::with(|s| s.selected.clone()));
            }
            show_library_review(input, Some(button)).await?
        }
        "template" => {
            if let Some(field) = q("#create-form").and_then(|f| q_in(&f, "[name=\"body\"]")) {
                if trim_js(&input_value(&field)).is_empty()
                    || confirm("Replace these instructions with the template?")
                {
                    set_input_value(
                        &field,
                        "# Goal\n\nDescribe the result this skill should produce.\n\n## Input\n\nList the information it needs.\n\n## Steps\n\n1. Review the input.\n2. Complete the task.\n3. Verify the result.\n\n## Expected output\n\nDescribe the delivery format and quality criteria.",
                    );
                    candidates();
                }
            }
        }
        "save" => save_changes().await?,
        "conflict-base" => {
            state::update(|s| s.loaded = Some(context.clone()));
            dialog().close();
            render_detail();
            review_changes();
        }
        "load-revision" => {
            if !can_leave() {
                return Ok(());
            }
            state::update(|s| {
                s.draft = js_string_or_empty(context.get("content"));
                s.editing = true;
                s.file_view = "content".to_string();
            });
            dialog().close();
            render_detail();
            notify("Version loaded. Review the changes before saving.", false);
        }
        "retire" => {
            api("retire", Some(json!({"id": context}))).await?;
            dialog().close();
            reset_detail();
            refresh(true).await?;
            notify("Skill retired. You can restore it from Retired.", false);
        }
        "restore-skill" => {
            let result = api("restore-skill", Some(json!({"archiveId": context}))).await?;
            dialog().close();
            reset_detail();
            state::update(|s| {
                s.section = "personal".to_string();
                s.filter = "all".to_string();
            });
            refresh(true).await?;
            select_item(&js_string(result.get("id")), false).await;
            notify("Skill restored.", false);
        }
        _ => {}
    }
    Ok(())
}

fn on_dialog_change(event: Event) {
    let Some(input) = target_element(&event) else {
        return;
    };
    if input.id() == "instruction-locations-project" {
        show_instruction_locations(Some(input_value(&input)), "");
        focus_element(q_in(&dialog_element(), "#instruction-locations-project").as_ref());
        return;
    }
    if input.has_attribute("data-adoption") {
        update_import_links(&input);
    }
    let name = input.get_attribute("name").unwrap_or_default();
    if name == "review-row" {
        update_connection_submit();
    }
    if name != "selection-mode" && name != "selection-client" {
        return;
    }
    let form: Option<Element> = input
        .dyn_ref::<web_sys::HtmlInputElement>()
        .and_then(|i| i.form())
        .map(|f| f.unchecked_into())
        .or_else(|| {
            input
                .dyn_ref::<web_sys::HtmlSelectElement>()
                .and_then(|s| s.form())
                .map(|f| f.unchecked_into())
        });
    let Some(form) = form else { return };
    let context = dialog_context();
    if dialog_action().as_deref() == Some("skill-connection")
        && context["action"].as_str() == Some("policy")
    {
        let mode = q_in(&form, "[name=\"selection-mode\"]");
        if name == "selection-mode" && input_value(&input) == "all" {
            for client in qa_in(&form, "[name=\"selection-client\"]") {
                if let Some(checkbox) = client.dyn_ref::<web_sys::HtmlInputElement>() {
                    checkbox.set_checked(true);
                }
            }
        } else if name == "selection-client" {
            if let Some(mode) = &mode {
                set_input_value(mode, "explicit");
            }
        }
        if let Some(reconcile) = q_in(&form, "[data-dialog=\"reconcile-skill\"]") {
            set_disabled(&reconcile, true);
        }
    } else if name == "selection-mode" {
        if let Some(options) = q_in(&form, "[data-client-options]") {
            set_hidden(&options, input_value(&input) != "explicit");
        }
    }
}

fn on_keydown(event: Event) {
    let Some(key_event) = event.dyn_ref::<web_sys::KeyboardEvent>() else {
        return;
    };
    let key = key_event.key();
    let tag = active_element().map(|e| e.tag_name());
    if key == "/"
        && !dialog().open()
        && !file_dialog().open()
        && !matches!(
            tag.as_deref(),
            Some("INPUT") | Some("TEXTAREA") | Some("SELECT")
        )
    {
        event.prevent_default();
        focus_plain(q("#search"));
    }
    if (key_event.meta_key() || key_event.ctrl_key()) && key == "s" && state::with(|s| s.editing) {
        event.prevent_default();
        if !dialog().open() {
            review_changes();
        }
    }
    let Some(target) = target_element(&event) else {
        return;
    };
    if let Some(list) = closest(&target, "[role=\"tablist\"]") {
        if matches!(key.as_str(), "ArrowLeft" | "ArrowRight" | "Home" | "End") {
            let tabs = qa_in(&list, "[role=\"tab\"]");
            if tabs.is_empty() {
                return;
            }
            let index = tabs.iter().position(|tab| tab == &target);
            let next = match key.as_str() {
                "Home" => tabs.first(),
                "End" => tabs.last(),
                _ => {
                    let len = tabs.len() as i64;
                    let step = if key == "ArrowRight" { 1 } else { -1 };
                    let start = index.map(|i| i as i64).unwrap_or(-1);
                    let next = start + step + len;
                    let next = if next < 0 {
                        None
                    } else {
                        Some((next % len) as usize)
                    };
                    next.and_then(|i| tabs.get(i))
                }
            };
            event.prevent_default();
            if let Some(next) = next.and_then(|n| n.dyn_ref::<web_sys::HtmlElement>()) {
                next.click();
            }
        }
    }
}

pub(crate) fn unsaved() -> bool {
    let draft_fields = if dialog().open() {
        qa_in(
            &dialog_element(),
            "#create-form input[name=\"name\"], #create-form textarea, #instruction-form textarea, #instruction-form input[name=\"directory\"]",
        )
    } else {
        Vec::new()
    };
    let changed = draft_fields.iter().any(|field| {
        if let Some(input) = field.dyn_ref::<web_sys::HtmlInputElement>() {
            input.value() != input.default_value()
        } else if let Some(area) = field.dyn_ref::<web_sys::HtmlTextAreaElement>() {
            Ok(area.value()) != area.default_value()
        } else {
            false
        }
    });
    state::with(|s| s.dirty()) || changed
}

fn on_beforeunload(event: Event) {
    if unsaved() {
        event.prevent_default();
        let _ = js_sys::Reflect::set(&event, &"returnValue".into(), &"".into());
    }
}

fn on_focusout(event: Event) {
    if !state::with(|s| s.pending_filters) {
        return;
    }
    let Some(target) = target_element(&event) else {
        return;
    };
    if closest(&target, "#filters").is_none() {
        return;
    }
    set_timeout(0, || {
        let inside = active_element()
            .and_then(|active| closest(&active, "#filters"))
            .is_some();
        if !inside {
            state::update(|s| s.pending_filters = false);
            render_filters();
        }
    });
}

fn on_toggle(event: Event) {
    let Some(folder) = target_element(&event) else {
        return;
    };
    if !folder.is_connected() || !folder.matches(".hierarchy-folder").unwrap_or(false) {
        return;
    }
    let key = dataset(&folder, "folder").unwrap_or_default();
    let open = folder
        .dyn_ref::<web_sys::HtmlDetailsElement>()
        .is_some_and(|d| d.open());
    let plugin_id = dataset(&folder, "plugin-id").filter(|id| !id.is_empty());
    if open {
        if let Some(plugin_id) = plugin_id {
            if !state::with(|s| s.plugin_files.contains_key(&key)) {
                state::update(|s| {
                    s.expanded.insert(key.clone());
                });
                spawn_local(async move {
                    load_plugin_files(&key, &plugin_id, false).await;
                });
                return;
            }
        }
    }
    if state::with(|s| s.filtered()) {
        return;
    }
    state::update(|s| {
        if open {
            s.expanded.insert(key.clone());
            s.collapsed.remove(&key);
        } else {
            s.collapsed.insert(key.clone());
            s.expanded.remove(&key);
        }
    });
}
