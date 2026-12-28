use crate::state::{self, truthy};
use crate::ui::*;
use crate::util::*;
use serde_json::{json, Map, Value};
use sv_view::text::{js_string_or_empty, utf16_len};
use wasm_bindgen::JsCast;
use web_sys::Element;

fn e(value: &Value) -> String {
    esc(&js_string_or_empty(Some(value)))
}

fn t(value: &Value) -> bool {
    truthy(Some(value))
}

fn library_status(key: &str) -> Option<&'static str> {
    Some(match key {
        "registered" => "Registered",
        "pending" => "Pending review",
        "missing" => "Missing",
        "owned" => "Managed link",
        "owned-stale" => "Link needs updating",
        "foreign-matching" => "Existing link",
        "legacy-alias" => "Existing alias",
        "native-move" => "Native original",
        "conflict" => "Conflict",
        "unsafe" => "Path unavailable",
        _ => return None,
    })
}

fn link_action(key: &str) -> Option<&'static str> {
    Some(match key {
        "create" => "Create link",
        "remove" => "Remove link",
        "retarget" => "Replace link",
        _ => return None,
    })
}

struct RootAction {
    title: &'static str,
    active_title: Option<&'static str>,
    help: &'static str,
    review: &'static str,
}

fn root_action(key: &str) -> Option<RootAction> {
    Some(match key {
        "create" => RootAction {
            title: "Create library",
            active_title: Some("Create another library"),
            help: "Choose the folder where the app will store skill folders and the library manifest.",
            review: "Review new library",
        },
        "open" => RootAction {
            title: "Open existing library",
            active_title: Some("Open another library"),
            help: "Choose the folder that contains the existing .skill-library.json manifest and skills folder.",
            review: "Review existing library",
        },
        "relocate" => RootAction {
            title: "Relocate library",
            active_title: None,
            help: "Choose a destination on the same volume. The review will show which skills and links will move.",
            review: "Review relocation",
        },
        _ => return None,
    })
}

fn clients_includes(value: &Value, id: &str) -> bool {
    value["clients"]
        .as_array()
        .is_some_and(|clients| clients.iter().any(|c| c.as_str() == Some(id)))
}

fn selection_fields(value: &Value) -> String {
    let mode = value["mode"].as_str();
    let all = mode == Some("all");
    let checkboxes: String = CLIENT_IDS
        .iter()
        .map(|id| {
            format!(
                "<label class=\"checkbox-label\"><input type=\"checkbox\" name=\"selection-client\" value=\"{id}\" {}>{}</label>",
                if clients_includes(value, id) { "checked" } else { "" },
                client_label(id)
            )
        })
        .collect();
    format!(
        "<label>Availability<select name=\"selection-mode\"><option value=\"all\" {}>All connected clients</option><option value=\"explicit\" {}>Specific clients</option></select></label><fieldset class=\"client-options\" data-client-options {}><legend>Clients</legend>{checkboxes}<small>Leave all unchecked to keep this skill in the library only.</small></fieldset>",
        if all { "selected" } else { "" },
        if mode == Some("explicit") { "selected" } else { "" },
        if all { "hidden" } else { "" }
    )
}

pub fn selected_clients(data: &web_sys::FormData) -> Value {
    let mode = data.get("selection-mode").as_string();
    if mode.as_deref() == Some("explicit") {
        let clients: Vec<Value> = data
            .get_all("selection-client")
            .iter()
            .filter_map(|v| v.as_string())
            .map(Value::String)
            .collect();
        json!({"mode": "explicit", "clients": clients})
    } else {
        json!({"mode": "all"})
    }
}

fn library_root_button(action: &str, primary: bool, root: bool) -> String {
    let info = root_action(action).expect("known action");
    let title = match (root, info.active_title) {
        (true, Some(active)) => active,
        _ => info.title,
    };
    format!(
        "<button type=\"button\"{} data-dialog=\"library-root\" data-library-action=\"{action}\">{title}</button>",
        if primary { " class=\"primary\" autofocus" } else { "" }
    )
}

fn library_root_settings(root: &Value, error: &Value) -> String {
    if !t(root) {
        return format!(
            "<section class=\"library-settings-section library-root-settings\"><h3>Personal library</h3><p class=\"field-help\">Keep your skill folders and client preferences together.</p><div class=\"library-root-actions\">{}{}</div></section>",
            library_root_button("create", true, false),
            library_root_button("open", false, false)
        );
    }
    format!(
        "<section class=\"library-settings-section library-root-settings\"><h3>Active library</h3><p class=\"source-path mono\" id=\"library-active-path\">{}</p>{}<div class=\"library-root-actions\">{}</div><div class=\"library-root-actions library-secondary-actions\" role=\"group\" aria-label=\"Secondary library actions\">{}{}</div></section>",
        e(root),
        if t(error) {
            format!("<p class=\"notice error\">{}</p>", e(error))
        } else {
            String::new()
        },
        library_root_button("open", false, true),
        library_root_button("relocate", false, true),
        library_root_button("create", false, true)
    )
}

pub fn show_library_root_form(action: &str, root: &Value, folder: &str) {
    let Some(info) = root_action(action) else {
        return;
    };
    let label = if action == "relocate" {
        "Destination folder"
    } else {
        "Library folder path"
    };
    let title = match (t(root), info.active_title) {
        (true, Some(active)) => active,
        _ => info.title,
    };
    let browse = if action != "relocate" {
        "<button type=\"button\" data-dialog=\"browse-library-folders\">Browse</button>"
    } else {
        ""
    };
    open_dialog(
        title,
        &format!(
            "<form class=\"library-form library-root-form\" id=\"library-root-form\"><p class=\"field-help\">{}</p><div class=\"library-path-row\"><label>{label}<input name=\"path\" value=\"{}\" placeholder=\"Enter a folder path\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\" aria-describedby=\"library-path-help\" required></label>{browse}</div><p class=\"field-help\" id=\"library-path-help\">Use an absolute path or start with <code>~/</code>.<br>Example path: <code>~/dotfiles/work/agents</code></p><div class=\"dialog-form-footer\"><button type=\"button\" data-dialog=\"library-settings-back\">Back to Settings</button><button class=\"primary\" type=\"submit\">{}</button></div></form>",
            info.help,
            esc(folder),
            info.review
        ),
        "",
        DialogOpts::new()
            .action("library-root-location")
            .context(json!({"action": action, "root": root})),
    );
    let dlg: Element = dialog().unchecked_into();
    let target = if folder.is_empty() {
        q_in(&dlg, "#library-root-form input")
    } else {
        q_in(&dlg, "[type=\"submit\"]")
    };
    focus_element(target.as_ref());
}

pub async fn show_library_folder_picker(
    folder: Option<&str>,
    context: Value,
    source: &Element,
) -> Res<()> {
    let payload = match folder.filter(|f| !f.is_empty()) {
        Some(folder) => json!({"path": folder}),
        None => json!({}),
    };
    let result = api("library-folders", Some(payload)).await?;
    let dlg: Element = dialog().unchecked_into();
    if !dialog().open() || !contains(&dlg, source) {
        return Ok(());
    }
    let entries: String = array(&result, "folders")
        .iter()
        .map(|entry| {
            format!(
                "<li><button type=\"button\" class=\"skill-row library-folder-row\" data-dialog=\"library-folder\" data-path=\"{}\">{}<span>{}</span>{}</button></li>",
                e(&entry["path"]),
                icon("folder"),
                e(&entry["name"]),
                icon("chevron")
            )
        })
        .collect();
    let creating = context["action"].as_str() == Some("create");
    let new_folder = if creating {
        "<details class=\"library-new-folder\"><summary>New folder</summary>\n    <form id=\"new-library-folder-form\">\n      <label>Folder name<input name=\"name\" required autocomplete=\"off\" spellcheck=\"false\" aria-describedby=\"new-library-folder-help\"></label>\n      <p class=\"field-help\" id=\"new-library-folder-help\">The app creates this folder here when you apply the library review.</p>\n      <p class=\"notice error\" id=\"new-library-folder-error\" hidden role=\"alert\"></p>\n      <button type=\"submit\">Use new folder</button>\n    </form>\n  </details>"
    } else {
        ""
    };
    let path = js_string_or_empty(Some(&result["path"]));
    let up = if t(&result["parent"]) {
        format!(
            "<button type=\"button\" data-dialog=\"library-folder\" data-path=\"{}\">Up one level</button>",
            e(&result["parent"])
        )
    } else {
        String::new()
    };
    let list = if entries.is_empty() {
        "<p class=\"field-help\">No folders here.</p>".to_string()
    } else {
        format!("<ul class=\"library-folder-list\">{entries}</ul>")
    };
    let selectable = t(&result["selectable"]);
    let hint = if !selectable && !creating {
        "<p class=\"field-help\">Open a subfolder to choose it.</p>"
    } else {
        ""
    };
    let mut merged: Map<String, Value> = context.as_object().cloned().unwrap_or_default();
    merged.insert("folder".to_string(), result["path"].clone());
    merged.insert("folders".to_string(), result["folders"].clone());
    open_dialog(
        "Choose a library folder",
        &format!(
            "<div class=\"library-folder-heading\"><p class=\"source-path mono\" title=\"{}\">{}</p>{up}</div>{new_folder}{list}{hint}",
            esc(&path),
            esc(&short_path(&path))
        ),
        &format!(
            "<button type=\"button\" data-dialog=\"library-folder-back\">Back</button><button type=\"button\" class=\"primary\" data-dialog=\"use-library-folder\" {}>Use this folder</button>",
            if selectable { "" } else { "disabled" }
        ),
        DialogOpts::new().context(Value::Object(merged)),
    );
    Ok(())
}

const CONNECTION_TABS: [(&str, &str); 2] = [
    ("connected", "Connected"),
    ("not-connected", "Not connected"),
];

fn connection_profile(client: &Value) -> String {
    let status = if t(&client["connected"]) {
        format!(
            "<p>{}</p>",
            if t(&client["automatic"]) {
                "Automatic links for new skills"
            } else {
                "Review each new link"
            }
        )
    } else {
        String::new()
    };
    let folder_notice = if t(&client["safe"]) && !t(&client["detected"]) {
        "<p>The client folder is missing.</p>"
    } else {
        ""
    };
    let profile_action = if t(&client["safe"]) && !t(&client["connected"]) {
        format!(
            "<button type=\"button\" class=\"primary\" data-dialog=\"client-profile\" data-client=\"{}\">Connect {}</button>",
            js_string_or_empty(Some(&client["id"])),
            e(&client["name"])
        )
    } else {
        String::new()
    };
    let disconnect = if t(&client["connected"]) {
        format!(
            "<button data-dialog=\"disconnect-client\" data-client=\"{}\">Disconnect</button>",
            js_string_or_empty(Some(&client["id"]))
        )
    } else {
        String::new()
    };
    format!(
        "<div class=\"connection-row\"><div><strong>{}</strong>{status}{folder_notice}<p class=\"mono\">{}</p>{}</div><div class=\"connection-actions\">{profile_action}{disconnect}</div></div>",
        e(&client["name"]),
        e(&client["path"]),
        if t(&client["error"]) {
            format!("<p class=\"connection-error-text\">{}</p>", e(&client["error"]))
        } else {
            String::new()
        }
    )
}

fn client_connections(clients: &[Value]) -> String {
    let current = state::with(|s| s.connections_tab.clone()).unwrap_or_default();
    let connected_count = clients.iter().filter(|c| t(&c["connected"])).count();
    let can_connect = clients.iter().any(|c| !t(&c["connected"]) && t(&c["safe"]));
    let shortcut = if can_connect {
        format!(
            "<button type=\"button\" class=\"primary\" data-dialog=\"show-disconnected-clients\" {}>Connect a client</button>",
            if current == "connected" { "" } else { "hidden" }
        )
    } else if connected_count > 0 && connected_count == clients.len() {
        "<span class=\"connection-summary\">All clients connected</span>".to_string()
    } else {
        String::new()
    };
    let tabs: String = CONNECTION_TABS
        .iter()
        .map(|(id, label)| {
            let count = if *id == "connected" {
                connected_count
            } else {
                clients.len() - connected_count
            };
            format!(
                "<button type=\"button\" class=\"tab {}\" id=\"clients-tab-{id}\" role=\"tab\" aria-selected=\"{}\" tabindex=\"{}\" aria-controls=\"clients-panel-{id}\" data-dialog=\"connections-tab\" data-group=\"{id}\">{label} ({count})</button>",
                if *id == current { "active" } else { "" },
                *id == current,
                if *id == current { 0 } else { -1 }
            )
        })
        .collect();
    let panels: String = CONNECTION_TABS
        .iter()
        .map(|(id, _)| {
            let connected = *id == "connected";
            let profiles: String = clients
                .iter()
                .filter(|client| t(&client["connected"]) == connected)
                .map(connection_profile)
                .collect();
            let empty = if connected {
                "No clients are connected."
            } else {
                "All supported clients are connected."
            };
            let review_links = if connected && !profiles.is_empty() {
                "<div class=\"connection-panel-actions\"><p class=\"field-help\">To change access for a skill, open the skill and select <strong>Manage clients</strong>.</p><button type=\"button\" class=\"ghost\" data-dialog=\"reconcile-library\">Review pending links</button></div>"
            } else {
                ""
            };
            let body = if profiles.is_empty() {
                format!("<p class=\"field-help\">{empty}</p>")
            } else {
                profiles
            };
            format!(
                "<div role=\"tabpanel\" id=\"clients-panel-{id}\" aria-labelledby=\"clients-tab-{id}\" tabindex=\"0\" {}>{body}{review_links}</div>",
                if *id == current { "" } else { "hidden" }
            )
        })
        .collect();
    format!(
        "<section class=\"library-settings-section\"><div class=\"connection-heading\"><h3>Client connections</h3>{shortcut}</div><div class=\"tabs connection-tabs\" role=\"tablist\" aria-label=\"Client connections\">{tabs}</div>{panels}</section>"
    )
}

pub fn select_connections_tab(id: &str) {
    state::update(|s| s.connections_tab = Some(id.to_string()));
    let dlg: Element = dialog().unchecked_into();
    if let Some(shortcut) = q_in(&dlg, "[data-dialog=\"show-disconnected-clients\"]") {
        set_hidden(&shortcut, id != "connected");
    }
    for tab in qa_in(&dlg, "[data-dialog=\"connections-tab\"]") {
        let active = dataset(&tab, "group").as_deref() == Some(id);
        let _ = tab.class_list().toggle_with_force("active", active);
        let _ = tab.set_attribute("aria-selected", &active.to_string());
        let _ = tab.set_attribute("tabindex", if active { "0" } else { "-1" });
        if let Some(panel) = tab
            .get_attribute("aria-controls")
            .and_then(|panel| by_id(&panel))
        {
            set_hidden(&panel, !active);
        }
        if active {
            focus_element(Some(&tab));
        }
    }
}

#[derive(Default)]
pub struct LibrarySettingsOpts {
    pub root_action: Option<String>,
    pub client: Option<String>,
    pub source: Option<Element>,
}

pub async fn show_library_settings(opts: LibrarySettingsOpts) -> Res<()> {
    let settings = api("library-settings", None).await?;
    let dlg: Element = dialog().unchecked_into();
    if let Some(source) = &opts.source {
        if !dialog().open() || !contains(&dlg, source) {
            return Ok(());
        }
    }
    let clients = array(&settings, "clients");
    let profile = opts.client.as_deref().and_then(|id| {
        clients
            .iter()
            .find(|entry| entry["id"].as_str() == Some(id))
    });
    state::update(|s| {
        if let Some(profile) = profile {
            s.connections_tab = Some(
                if t(&profile["connected"]) {
                    "connected"
                } else {
                    "not-connected"
                }
                .to_string(),
            );
        }
        if s.connections_tab.is_none() {
            s.connections_tab = Some(
                if clients.iter().any(|entry| t(&entry["connected"])) {
                    "connected"
                } else {
                    "not-connected"
                }
                .to_string(),
            );
        }
    });
    let recovery = if t(&settings["recovery"]) {
        format!("<p class=\"notice error\">{}</p>", e(&settings["recovery"]))
    } else {
        String::new()
    };
    let connections = if t(&settings["libraryId"]) {
        client_connections(clients)
    } else {
        String::new()
    };
    open_dialog(
        "Settings",
        &format!(
            "{recovery}{}{connections}",
            library_root_settings(&settings["root"], &settings["error"])
        ),
        "<button data-dialog=\"close\">Close</button>",
        DialogOpts::wide().context(json!({"root": settings["root"]})),
    );
    if let Some(action) = &opts.root_action {
        let target = q_in(&dlg, &format!("[data-library-action=\"{action}\"]"));
        focus_element(target.as_ref());
    } else if let Some(profile) = profile {
        let id = js_string_or_empty(Some(&profile["id"]));
        let action = q_in(
            &dlg,
            &format!("[data-dialog=\"client-profile\"][data-client=\"{id}\"]"),
        );
        let tab = state::with(|s| s.connections_tab.clone()).unwrap_or_default();
        let fallback = q_in(&dlg, &format!("#clients-tab-{tab}"));
        focus_element(action.as_ref().or(fallback.as_ref()));
    }
    Ok(())
}

pub fn show_client_profile(client: &str, confirmed: bool, import_mode: &str) {
    let name = client_label(client);
    let imports = format!(
        "<fieldset class=\"import-options\">\n    <legend>Where should {name} skills be available?</legend>\n    <label class=\"checkbox-label\"><input type=\"radio\" name=\"importMode\" value=\"client\" {}><span><strong>Only {name}</strong><small>You can enable other clients for each skill later.</small></span></label>\n    <label class=\"checkbox-label\"><input type=\"radio\" name=\"importMode\" value=\"all\" {}><span><strong>All connected clients</strong><small>Includes clients you connect later. You can turn off individual clients for each skill.</small></span></label>\n    <p class=\"field-help\">In the review, choose which skill folders to move to the library. Each gets a link at its original path. You can also connect without moving any skills.</p>\n  </fieldset>",
        if import_mode == "client" { "checked" } else { "" },
        if import_mode == "all" { "checked" } else { "" }
    );
    let evidence = if client == "claude" {
        String::new()
    } else {
        format!(
            "<div>\n    <label for=\"client-compatibility\">Have you confirmed that {name} can load linked skills?</label>\n    <select id=\"client-compatibility\" name=\"status\" aria-describedby=\"client-compatibility-help\"><option value=\"trial\">No, review each link</option><option value=\"confirmed\"{}>Yes, enable automatic links</option></select>\n    <p class=\"field-help\" id=\"client-compatibility-help\">Automatic linking applies to new skills enabled for this client. You can approve pending links in Settings.</p>\n  </div>",
            if confirmed { " selected" } else { "" }
        )
    };
    open_dialog(
        &format!("Connect {name}"),
        &format!(
            "<form class=\"library-form\" id=\"client-connection-form\">{imports}{evidence}<div class=\"dialog-form-footer\"><button type=\"button\" data-dialog=\"library-settings\">Back to Settings</button><button class=\"primary\" type=\"submit\">Review connection</button></div></form>"
        ),
        "",
        DialogOpts::new()
            .action("client-connection")
            .context(json!({"client": client})),
    );
}

fn skill_link_rows(skill: &Value, editable: bool) -> String {
    array(skill, "links")
        .iter()
        .map(|link| {
            let client = js_string_or_empty(Some(&link["client"]));
            let preferred = skill["selection"]["mode"].as_str() == Some("all")
                || clients_includes(&skill["selection"], &client);
            let status = match link["status"].as_str() {
                Some("missing") => {
                    if t(&link["desired"]) {
                        "Link pending".to_string()
                    } else {
                        "No link".to_string()
                    }
                }
                Some("foreign-matching") => "Existing link managed outside this app".to_string(),
                Some(other) => library_status(other)
                    .map(str::to_string)
                    .unwrap_or_else(|| "undefined".to_string()),
                None => "undefined".to_string(),
            };
            let name = client_label(&client);
            let label = if editable {
                format!(
                    "<label class=\"checkbox-label\"><input type=\"checkbox\" name=\"selection-client\" value=\"{client}\" {}>{name}</label>",
                    if preferred { "checked" } else { "" }
                )
            } else {
                format!("<strong>{name}</strong>")
            };
            format!(
                "<div class=\"connection-row\"><div>{label}\n      <p>{} · {}</p><p class=\"mono\">{}</p>{}</div></div>",
                if t(&link["connected"]) { "Connected" } else { "Not connected" },
                esc(&status),
                e(&link["path"]),
                if t(&link["target"]) {
                    format!("<p class=\"mono\">→ {}</p>", e(&link["target"]))
                } else {
                    String::new()
                }
            )
        })
        .collect()
}

fn policy_fields(skill: &Value) -> String {
    let all = skill["selection"]["mode"].as_str() == Some("all");
    format!(
        "<label>Availability<select name=\"selection-mode\"><option value=\"all\" {}>All connected clients</option><option value=\"explicit\" {}>Specific clients</option></select></label>\n    <fieldset class=\"policy-clients\"><legend>Enable for these clients</legend>{}</fieldset>\n    <p class=\"field-help\">Checked clients are selected for this skill, including when they connect later. Clear all clients to keep it only in the library. Link status shows the current files on disk. Runtime loading is unverified.</p>",
        if all { "selected" } else { "" },
        if all { "" } else { "selected" },
        skill_link_rows(skill, true)
    )
}

pub async fn show_skill_connections() -> Res<()> {
    let Some(item) = state::with(|s| s.detail.as_ref().map(|d| d["item"].clone())) else {
        return Ok(());
    };
    let settings = api("library-settings", None).await?;
    if item["id"].as_str() != state::with(|s| s.selected.clone()).as_deref() {
        return Ok(());
    }
    let skill = array(&settings, "skills")
        .iter()
        .find(|skill| skill["id"] == item["id"])
        .cloned();
    let action = match item["library"]["status"].as_str() {
        Some("native") => "adopt",
        Some("pending") => "register",
        Some("registered") => "policy",
        _ => return Ok(()),
    };
    if action == "policy" && !skill.as_ref().is_some_and(|s| t(&s["selection"])) {
        return Err(ApiError::new(
            "This skill is no longer registered. Refresh files.",
        ));
    }
    let skill_value = skill.clone().unwrap_or(Value::Null);
    let migration = if action == "adopt" {
        format!(
            "<p>Review moving this whole skill folder to the active library.</p><p class=\"source-path mono\">{}</p><label class=\"checkbox-label\"><input type=\"checkbox\" name=\"migrate-aliases\">Review existing client aliases</label>",
            e(&item["path"])
        )
    } else {
        String::new()
    };
    let fields = if action == "policy" {
        policy_fields(&skill_value)
    } else if t(&skill_value["selection"]) {
        selection_fields(&skill_value["selection"])
    } else {
        selection_fields(&json!({"mode": "all"}))
    };
    let locations = if action == "register" && skill.is_some() {
        format!(
            "<div><h3>Link locations</h3><p class=\"field-help\">Runtime loading is unverified.</p>{}</div>",
            skill_link_rows(&skill_value, false)
        )
    } else {
        String::new()
    };
    let name = js_string_or_empty(Some(&item["name"]));
    let title = if action == "policy" {
        format!("Manage clients for {name}")
    } else {
        format!("{name} connections")
    };
    let review_label = match action {
        "adopt" => "Review adoption",
        "register" => "Review registration",
        _ => "Review changes",
    };
    open_dialog(
        &title,
        &format!(
            "<form class=\"library-form\" id=\"skill-connection-form\">{migration}{fields}{locations}<div class=\"dialog-form-footer\">{CANCEL_BUTTON}{}<button class=\"primary\" type=\"submit\">{review_label}</button></div></form>",
            if action == "policy" {
                "<button type=\"button\" data-dialog=\"reconcile-skill\">Review pending links</button>"
            } else {
                ""
            }
        ),
        "",
        DialogOpts::wide()
            .action("skill-connection")
            .context(json!({"action": action, "id": item["id"]})),
    );
    Ok(())
}

fn review_row(row: &Value) -> String {
    let adopt = row["operation"].as_str() == Some("adopt");
    let operation: Option<String> = if adopt {
        Some("Move to library".to_string())
    } else {
        row["operation"]
            .as_str()
            .and_then(link_action)
            .map(str::to_string)
    };
    let label = if t(&row["enabled"]) {
        format!(
            "<label class=\"checkbox-label\"><input type=\"checkbox\" name=\"review-row\" value=\"{}\" {} {} {}>{}{}</label>",
            e(&row["id"]),
            if row["checked"] != json!(false) { "checked" } else { "" },
            if t(&row["required"]) { "required" } else { "" },
            if adopt { "data-adoption" } else { "" },
            e(&row["label"]),
            match &operation {
                Some(op) => format!(" · {op}"),
                None => String::new(),
            }
        )
    } else {
        format!(
            "<strong>{}{}</strong>",
            e(&row["label"]),
            if t(&row["status"]) {
                let status = js_string_or_empty(Some(&row["status"]));
                format!(
                    " · {}",
                    esc(library_status(&status).unwrap_or(status.as_str()))
                )
            } else {
                String::new()
            }
        )
    };
    format!(
        "<div class=\"connection-row review-row\"><div>{label}<p class=\"mono\">{}</p>{}{}</div></div>",
        e(&row["path"]),
        if t(&row["target"]) && row["operation"].as_str() != Some("remove") {
            format!("<p class=\"mono\">→ {}</p>", e(&row["target"]))
        } else {
            String::new()
        },
        if t(&row["message"]) {
            format!("<p>{}</p>", e(&row["message"]))
        } else {
            String::new()
        }
    )
}

fn adoption_rows(groups: &[&Value], children: &[&Value], trial: bool) -> String {
    if groups.is_empty() {
        return String::new();
    }
    let rows: String = groups
        .iter()
        .map(|row| {
            let links: Vec<&&Value> = children.iter().filter(|c| c["group"] == row["id"]).collect();
            let fieldset = if links.is_empty() {
                String::new()
            } else {
                format!(
                    "<fieldset class=\"import-links\" {}><legend>Links in other clients</legend>{}</fieldset>",
                    if row["checked"] == json!(false) { "disabled" } else { "" },
                    links.iter().map(|link| review_row(link)).collect::<String>()
                )
            };
            format!("<div class=\"import-group\">{}{fieldset}</div>", review_row(row))
        })
        .collect();
    format!(
        "<section class=\"import-review\"><div class=\"review-heading\"><h3>Skills to move to the library</h3><button type=\"button\" data-dialog=\"clear-adoptions\">Select none</button></div><p class=\"field-help\">Each selected folder moves to the path shown. The app creates a link at the original path as part of the move.{}</p>{rows}</section>",
        if trial {
            " For this trial connection, select each skill whose replacement link you approve."
        } else {
            ""
        }
    )
}

fn selection_label(value: &Value) -> String {
    if value["mode"].as_str() == Some("all") {
        return "All connected clients, including clients connected later".to_string();
    }
    let labels: Vec<String> = array(value, "clients")
        .iter()
        .map(|id| client_label(id.as_str().unwrap_or("")))
        .collect();
    if labels.is_empty() {
        "Library only".to_string()
    } else {
        labels.join(", ")
    }
}

fn is_form_target(source: Option<&Element>) -> bool {
    let dlg: Element = dialog().unchecked_into();
    match source {
        Some(source) => dialog().open() && contains(&dlg, source),
        None => true,
    }
}

pub async fn show_library_review(input: Value, source: Option<&Element>) -> Res<()> {
    let review = api("library-review", Some(input.clone())).await?;
    if source.is_some() && !is_form_target(source) {
        return Ok(());
    }
    let action = js_string_or_empty(Some(&input["action"]));
    let rows = array(&review, "rows");
    if action == "disconnect" {
        let name = client_label(input["client"].as_str().unwrap_or(""));
        let removals: Vec<&Value> = rows
            .iter()
            .filter(|row| row["operation"].as_str() == Some("remove") && t(&row["enabled"]))
            .collect();
        let fields: String = rows
            .iter()
            .filter(|row| t(&row["required"]) && t(&row["enabled"]))
            .map(|row| {
                format!(
                    "<input type=\"hidden\" name=\"review-row\" value=\"{}\">",
                    e(&row["id"])
                )
            })
            .collect();
        let links = if removals.is_empty() {
            "<p>There are no managed links to remove.</p>".to_string()
        } else {
            format!(
                "<details class=\"section-label\"><summary>Links to remove ({})</summary><ul class=\"locations\">{}</ul></details>",
                removals.len(),
                removals
                    .iter()
                    .map(|row| format!("<li class=\"mono\">{}</li>", e(&row["path"])))
                    .collect::<String>()
            )
        };
        open_dialog(
            &format!("Disconnect {name}"),
            &format!(
                "<form id=\"library-apply-form\" class=\"library-form\">{fields}<div><p>The app removes the links it manages for {name} in the active library.</p><p>Your skills stay in the library. The app keeps links it does not manage.</p></div>{links}<div class=\"dialog-form-footer\">{CANCEL_BUTTON}<button class=\"primary\" type=\"submit\">Disconnect</button></div></form>"
            ),
            "",
            DialogOpts::new()
                .action("library-apply")
                .context(json!({"review": review, "input": input})),
        );
        return Ok(());
    }
    let title = match action.as_str() {
        "create" => "Create library",
        "open" => "Open library",
        "relocate" => "Relocate library",
        "connect" => "Connect client",
        "policy" => "Change client selection",
        "adopt" => "Adopt personal skill",
        "register" => "Register library skill",
        "reconcile" => "Review pending links",
        _ => "",
    };
    let connection_index = if action == "connect" {
        rows.iter().position(|row| {
            row["id"].as_str() == Some("client") && t(&row["required"]) && t(&row["enabled"])
        })
    } else {
        None
    };
    let hidden: &[&str] = match action.as_str() {
        "connect" | "policy" => &["owned"],
        "reconcile" => &["owned", "foreign-matching"],
        _ => &[],
    };
    let changes: Vec<&Value> = rows
        .iter()
        .enumerate()
        .filter(|(index, row)| {
            Some(*index) != connection_index
                && (t(&row["enabled"])
                    || !row["status"]
                        .as_str()
                        .is_some_and(|status| hidden.contains(&status)))
        })
        .map(|(_, row)| row)
        .collect();
    let has_choices = changes.iter().any(|row| t(&row["enabled"]));
    let connection = connection_index.map(|index| &rows[index]);
    let client_name = client_label(input["client"].as_str().unwrap_or(""));
    let folder = match connection {
        Some(connection) => format!(
            "<div><input type=\"hidden\" name=\"review-row\" value=\"{}\"><strong>{client_name} skill folder</strong><p class=\"mono\">{}</p></div>",
            e(&connection["id"]),
            e(&connection["path"])
        ),
        None => String::new(),
    };
    let groups: Vec<&Value> = changes
        .iter()
        .copied()
        .filter(|row| row["operation"].as_str() == Some("adopt"))
        .collect();
    let children: Vec<&Value> = changes
        .iter()
        .copied()
        .filter(|row| t(&row["group"]))
        .collect();
    let trial = input["evidence"]["status"].as_str() == Some("trial");
    let imports = adoption_rows(&groups, &children, trial);
    let regular: Vec<&Value> = changes
        .iter()
        .copied()
        .filter(|row| !t(&row["group"]) && row["operation"].as_str() != Some("adopt"))
        .collect();
    let rows_html: String = regular.iter().map(|row| review_row(row)).collect();
    let link_help = if connection.is_some() && !regular.is_empty() {
        "<h3>Links for existing library skills</h3>"
    } else {
        ""
    };
    let inventory = array(&review, "inventory");
    let findings = if inventory.is_empty() {
        String::new()
    } else {
        format!(
            "<details class=\"section-label\"><summary>{} ({})</summary><ul class=\"locations\">{}</ul></details>",
            if connection.is_some() { "Other skills and links" } else { "Existing skills and links" },
            inventory.len(),
            inventory
                .iter()
                .map(|item| format!(
                    "<li>{} · {}<br>{}{}</li>",
                    e(&item["name"]),
                    if item["kind"].as_str() == Some("native") { "Native skill" } else { "Existing link" },
                    e(&item["path"]),
                    if t(&item["message"]) {
                        format!("<br>{}", e(&item["message"]))
                    } else {
                        String::new()
                    }
                ))
                .collect::<String>()
        )
    };
    let availability: Option<String> = if !groups.is_empty() {
        Some(if input["importMode"].as_str() == Some("all") {
            selection_label(&json!({"mode": "all"}))
        } else {
            format!("Only {client_name}")
        })
    } else if t(&input["selection"]) {
        Some(selection_label(&input["selection"]))
    } else {
        None
    };
    let scope = match availability {
        Some(availability) if !availability.is_empty() => format!(
            "<p><strong>{}</strong><br>{}</p>",
            if groups.is_empty() {
                "New availability"
            } else {
                "Availability for imported skills"
            },
            esc(&availability)
        ),
        _ => String::new(),
    };
    let apply_label = if connection.is_some() {
        "Save connection"
    } else {
        "Apply reviewed changes"
    };
    let empty = if rows_html.is_empty() && imports.is_empty() {
        format!(
            "<p class=\"field-help\">{}</p>",
            if connection.is_some() {
                "There are no skill moves or link changes to select."
            } else {
                "There are no link changes to review."
            }
        )
    } else {
        String::new()
    };
    let back = if t(&input["importMode"]) {
        "<button type=\"button\" data-dialog=\"import-options\">Back</button>"
    } else {
        CANCEL_BUTTON
    };
    let submit = if connection.is_some() || has_choices {
        format!(
            "<button class=\"primary\" type=\"submit\" {}>{apply_label}</button>",
            if connection.is_some() {
                "data-save-connection"
            } else {
                ""
            }
        )
    } else {
        String::new()
    };
    open_dialog(
        title,
        &format!(
            "<form id=\"library-apply-form\" class=\"library-form\">{folder}{scope}{imports}{link_help}{rows_html}{empty}{findings}<div class=\"dialog-form-footer\">{back}{submit}</div></form>"
        ),
        "",
        DialogOpts::wide()
            .action("library-apply")
            .context(json!({"review": review, "input": input})),
    );
    if connection.is_some() {
        update_connection_submit();
    }
    Ok(())
}

fn utf16_slice(value: &str, limit: usize) -> String {
    let mut used = 0;
    let mut out = String::new();
    for c in value.chars() {
        used += c.len_utf16();
        if used > limit {
            break;
        }
        out.push(c);
    }
    out
}

fn personal_copy_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || c == '-' {
            out.push(c);
        } else {
            for _ in 0..c.len_utf16() {
                out.push('-');
            }
        }
    }
    format!("{}-personal", out.to_lowercase())
}

pub async fn new_skill(copy: bool) -> Res<()> {
    if !can_leave() {
        return Ok(());
    }
    let item = if copy {
        state::with(|s| s.detail.as_ref().map(|d| d["item"].clone()))
    } else {
        None
    };
    let settings = api("library-settings", None).await?;
    if !t(&settings["libraryId"]) {
        return show_library_settings(LibrarySettingsOpts::default()).await;
    }
    let available: Vec<String> = array(&settings, "clients")
        .iter()
        .filter(|c| t(&c["automatic"]) && t(&c["safe"]))
        .map(|c| js_string_or_empty(Some(&c["name"])))
        .collect();
    let target_select = format!(
        "{}<p class=\"field-help\">{}</p>",
        selection_fields(&json!({"mode": "all"})),
        if available.is_empty() {
            "Connect a compatible client in Settings to create links automatically.".to_string()
        } else {
            format!("Automatic links for {}", esc(&available.join(", ")))
        }
    );
    let scanning = state::with(|s| s.scan["status"].as_str() == Some("scanning"));
    let item_value = item.clone().unwrap_or(Value::Null);
    let name_value = if copy {
        esc(&personal_copy_name(&js_string_or_empty(Some(
            &item_value["name"],
        ))))
    } else {
        String::new()
    };
    let example = if copy {
        ""
    } else {
        "<p class=\"field-help create-example-help\"><strong>Examples only.</strong> Enter your own name, description, and instructions.</p>"
    };
    let tail = if copy {
        format!(
            "<div class=\"notice\">Files will be copied from <strong>{}</strong>. The copy will have its own content and retain a reference to its source.</div>",
            e(&item_value["name"])
        )
    } else {
        format!(
            "<label>When to use it<textarea name=\"description\" rows=\"3\" required placeholder=\"Use when reviewing changes to REST API documentation. Check that endpoints, request examples, and response codes match the implementation.\"></textarea></label><label>Instructions<textarea name=\"body\" rows=\"7\" required placeholder=\"1. Find the endpoints covered by the change.&#10;2. Compare the documented requests and responses with the implementation.&#10;3. List each difference with its file path and a suggested fix.\"></textarea></label><button type=\"button\" data-dialog=\"template\">Insert template</button><details class=\"section-label\"><summary>Instructions preview</summary><article class=\"markdown\" id=\"create-preview\">Write instructions to preview their formatting.</article></details><div><h3 class=\"section-label\">Before creating another</h3><p id=\"create-scan-status\" class=\"field-help\">{}</p><div id=\"create-candidates\" class=\"candidate-list\">Enter a name or description to find similar skills.</div></div>",
            if scanning { "Discovery is still running. Similar skill suggestions may be incomplete." } else { "" }
        )
    };
    open_dialog(
        if copy { "Create a personal copy" } else { "Create skill" },
        &format!(
            "<form id=\"create-form\">{example}<label>Name<input name=\"name\" required pattern=\"[a-z0-9]+(?:-[a-z0-9]+)*\" maxlength=\"64\" placeholder=\"review-api-docs\" value=\"{name_value}\"><span class=\"field-help\">Use lowercase letters, numbers, and hyphens. This becomes the folder name.</span></label>{target_select}{tail}<div class=\"dialog-form-footer\">{CANCEL_BUTTON}<button class=\"primary\" type=\"submit\">{}</button></div></form>",
            if copy { "Create copy" } else { "Create skill" }
        ),
        "",
        DialogOpts::new()
            .action(if copy { "copy" } else { "create" })
            .context(item_value["id"].clone()),
    );
    Ok(())
}

fn field_value(form: &Element, name: &str) -> Option<String> {
    q_in(form, &format!("[name=\"{name}\"]")).map(|field| input_value(&field))
}

pub fn candidates() {
    let Some(form) = q("#create-form") else {
        return;
    };
    let Some(target) = q("#create-candidates") else {
        return;
    };
    let Some(body) = field_value(&form, "body") else {
        return;
    };
    if let Some(preview) = q("#create-preview") {
        preview.set_inner_html(&sv_view::markdown(&body));
    }
    let name = field_value(&form, "name").unwrap_or_default();
    let description = field_value(&form, "description").unwrap_or_default();
    let text = format!("{name} {description}").to_lowercase();
    let mut terms: Vec<String> = Vec::new();
    for term in text.split(|c: char| !c.is_alphabetic() && !c.is_numeric()) {
        if utf16_len(term) > 3 && !terms.iter().any(|seen| seen == term) {
            terms.push(term.to_string());
        }
    }
    let scan_status = state::with(|s| s.scan["status"].as_str().map(str::to_string));
    let mut matches: Vec<(usize, Value)> = state::with(|s| {
        s.skills()
            .iter()
            .map(|item| {
                let haystack = format!(
                    "{} {}",
                    js_string_or_empty(item.get("name")),
                    sv_view::text::js_string(item.get("description"))
                )
                .to_lowercase();
                let score = terms
                    .iter()
                    .filter(|term| haystack.contains(term.as_str()))
                    .count();
                (score, item.clone())
            })
            .filter(|(score, _)| *score > 0)
            .collect()
    });
    matches.sort_by_key(|a| std::cmp::Reverse(a.0));
    matches.truncate(5);
    if let Some(status) = q("#create-scan-status") {
        status.set_text_content(Some(match scan_status.as_deref() {
            Some("scanning") => {
                "Discovery is still running. Similar skill suggestions may be incomplete."
            }
            Some("error") => {
                "Discovery could not finish. Similar skill suggestions may be incomplete."
            }
            _ => "",
        }));
    }
    let html = if terms.is_empty() {
        "Enter a name or description to find similar skills.".to_string()
    } else if matches.is_empty() {
        "No text matches found. You can continue.".to_string()
    } else {
        matches
            .iter()
            .map(|(_, item)| {
                let description = if t(&item["description"]) {
                    js_string_or_empty(Some(&item["description"]))
                } else {
                    String::new()
                };
                format!(
                    "<p><strong>{}</strong> · {}</p>",
                    e(&item["name"]),
                    esc(&utf16_slice(&description, 130))
                )
            })
            .collect()
    };
    target.set_inner_html(&html);
}

pub fn new_instruction() {
    if !can_leave() {
        return;
    }
    let project_id = state::with(|s| s.project_id.clone());
    let has_project = !project_id.is_empty();
    let options: String = state::with(|s| {
        s.projects()
            .iter()
            .map(|project| {
                format!(
                    "<option value=\"{}\" {}>{}</option>",
                    e(&project["id"]),
                    if project["id"].as_str() == Some(project_id.as_str()) {
                        "selected"
                    } else {
                        ""
                    },
                    e(&project["name"])
                )
            })
            .collect()
    });
    open_dialog(
        "Create instructions",
        &format!(
            "<form id=\"instruction-form\"><div class=\"form-grid\"><label>Scope<select name=\"scope\" id=\"instruction-scope\"><option value=\"global\">Global</option><option value=\"project\" {}>Project or subfolder</option></select></label><label>Client<select name=\"client\"><option value=\"codex\">Codex · AGENTS.md</option><option value=\"claude\">Claude · CLAUDE.md</option></select></label></div><div id=\"instruction-project-fields\" {}><label>Project<select name=\"projectId\">{options}</select></label><label class=\"section-label\">Subfolder<input name=\"directory\" placeholder=\"Leave blank for the project root\"><span class=\"field-help\">Path relative to the project, such as src/frontend.</span></label></div><label>Instructions<textarea name=\"content\" rows=\"10\" required placeholder=\"# Working agreements&#10;&#10;- Write clearly.&#10;- Verify changes before completing the task.\"></textarea></label><div class=\"notice\">If the file already exists, open it from the list to edit it. Creating a file never overwrites an existing one.</div><div class=\"dialog-form-footer\">{CANCEL_BUTTON}<button class=\"primary\" type=\"submit\">Create file</button></div></form>",
            if has_project { "selected" } else { "" },
            if has_project { "" } else { "hidden" }
        ),
        "",
        DialogOpts::new().action("instruction"),
    );
}

pub fn update_connection_submit() {
    let dlg: Element = dialog().unchecked_into();
    let Some(button) = q_in(&dlg, "[data-save-connection]") else {
        return;
    };
    let Some(form) = button
        .dyn_ref::<web_sys::HtmlButtonElement>()
        .and_then(|b| b.form())
    else {
        return;
    };
    let form: Element = form.unchecked_into();
    let checked = q_in(
        &form,
        "input[name=\"review-row\"][type=\"checkbox\"]:enabled:checked",
    );
    button.set_text_content(Some(if checked.is_some() {
        "Save connection and apply changes"
    } else {
        "Save connection"
    }));
}

pub fn update_import_links(input: &Element) {
    let Some(group) = closest(input, ".import-group") else {
        return;
    };
    let Some(dependent) = q_in(&group, "fieldset") else {
        return;
    };
    let checked = input
        .dyn_ref::<web_sys::HtmlInputElement>()
        .is_some_and(|i| i.checked());
    set_disabled(&dependent, !checked);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn personal_copy_names_replace_each_utf16_unit() {
        assert_eq!(personal_copy_name("Review PR"), "review-pr-personal");
        assert_eq!(personal_copy_name("a😀"), "a---personal");
    }

    #[test]
    fn utf16_slice_never_splits_a_pair() {
        assert_eq!(utf16_slice("ab😀c", 3), "ab");
        assert_eq!(utf16_slice("ab😀c", 4), "ab😀");
    }

    #[test]
    fn selection_fields_reflect_the_mode() {
        let explicit = selection_fields(&json!({"mode": "explicit", "clients": ["kiro"]}));
        assert!(explicit.contains("<option value=\"explicit\" selected>"));
        assert!(explicit.contains("value=\"kiro\" checked"));
        assert!(!explicit.contains("data-client-options hidden"));
        assert!(selection_fields(&json!({"mode": "all"})).contains("data-client-options hidden"));
    }

    #[test]
    fn selection_labels_match_the_reference() {
        assert_eq!(
            selection_label(&json!({"mode": "explicit", "clients": []})),
            "Library only"
        );
        assert_eq!(
            selection_label(&json!({"mode": "explicit", "clients": ["codex", "claude"]})),
            "Codex, Claude Code"
        );
    }

    #[test]
    fn review_rows_show_operation_labels_and_required_flags() {
        let row = json!({"id": "r1", "label": "Link", "enabled": true, "required": true, "operation": "create", "path": "/p", "target": "/t"});
        let html = review_row(&row);
        assert!(html.contains("value=\"r1\" checked required "));
        assert!(html.contains("Link · Create link"));
        assert!(html.contains("→ /t"));
    }
}
