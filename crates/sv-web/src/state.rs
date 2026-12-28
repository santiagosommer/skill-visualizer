use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use sv_view::hierarchy::PluginFiles;
use sv_view::text::{is_js_space, js_string, js_string_or_empty};
use web_sys::Element;

pub use sv_view::text::truthy;

#[derive(Clone)]
pub struct SavedFocus {
    pub element: Element,
    pub id: String,
    pub action: Option<String>,
    pub view: Option<String>,
    pub origin: Option<String>,
    pub item: Option<String>,
    pub filter: Option<String>,
    pub section: Option<String>,
    pub tree_key: Option<String>,
}

pub struct State {
    pub data: Value,
    pub view: String,
    pub expanded: HashSet<String>,
    pub expand_all: bool,
    pub collapse_all: bool,
    pub collapsed: HashSet<String>,
    pub tree_key: Option<String>,
    pub plugin_files: HashMap<String, Value>,
    pub plugin_revision: u64,
    pub scan: Value,
    pub section: String,
    pub filter: String,
    pub plugin_origin: String,
    pub query: String,
    pub source: String,
    pub category: String,
    pub tag: String,
    pub project_id: String,
    pub selected: Option<String>,
    pub detail: Option<Value>,
    pub file: String,
    pub loaded: Option<Value>,
    pub draft: String,
    pub editing: bool,
    pub file_view: String,
    pub history: Vec<Value>,
    pub loading: bool,
    pub token: String,
    pub demo: bool,
    pub request: u64,
    pub filters_open: bool,
    pub connections_tab: Option<String>,
    pub list_scroll: f64,
    pub list_window_scroll: f64,
    pub pending_filters: bool,
    pub dialog_action: Option<String>,
    pub dialog_context: Value,
    pub dialog_invoker: Option<SavedFocus>,
    pub action_invoker: Option<SavedFocus>,
    pub discovery_timer: i32,
    pub discovery_intent: u64,
}

impl Default for State {
    fn default() -> Self {
        State {
            data: empty_data(),
            view: "tree".to_string(),
            expanded: HashSet::new(),
            expand_all: false,
            collapse_all: false,
            collapsed: HashSet::new(),
            tree_key: None,
            plugin_files: HashMap::new(),
            plugin_revision: 0,
            scan: json!({"status": "idle", "revision": -1}),
            section: "personal".to_string(),
            filter: "all".to_string(),
            plugin_origin: "custom".to_string(),
            query: String::new(),
            source: String::new(),
            category: String::new(),
            tag: String::new(),
            project_id: String::new(),
            selected: None,
            detail: None,
            file: String::new(),
            loaded: None,
            draft: String::new(),
            editing: false,
            file_view: "content".to_string(),
            history: Vec::new(),
            loading: false,
            token: String::new(),
            demo: false,
            request: 0,
            filters_open: false,
            connections_tab: None,
            list_scroll: 0.0,
            list_window_scroll: 0.0,
            pending_filters: false,
            dialog_action: None,
            dialog_context: Value::Null,
            dialog_invoker: None,
            action_invoker: None,
            discovery_timer: 0,
            discovery_intent: 0,
        }
    }
}

pub fn empty_data() -> Value {
    json!({"skills": [], "instructions": [], "projects": [], "archives": [], "warnings": []})
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

pub fn with<R>(f: impl FnOnce(&State) -> R) -> R {
    STATE.with(|state| f(&state.borrow()))
}

pub fn update<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|state| f(&mut state.borrow_mut()))
}

pub const SECTIONS: [(&str, &str, &str); 5] = [
    ("personal", "My skills", "library"),
    ("projects", "Projects", "folder"),
    ("instructions", "Instructions", "file"),
    ("plugins", "Plugins & system", "layers"),
    ("retired", "Retired", "archive"),
];

fn list<'a>(data: &'a Value, key: &str) -> &'a [Value] {
    data.get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

pub fn skill_item(item: &Value) -> bool {
    item.as_object()
        .is_some_and(|o| o.contains_key("description"))
}

pub fn item_source(item: &Value) -> String {
    if skill_item(item) {
        return js_string_or_empty(item.get("source"));
    }
    match item.get("client").filter(|v| truthy(Some(v))) {
        Some(client) => js_string(Some(client)),
        None => js_string_or_empty(item.get("source")),
    }
}

pub fn in_project(item: &Value, project_id: &str) -> bool {
    item.get("projectId").and_then(Value::as_str) == Some(project_id)
        || item
            .get("projectIds")
            .and_then(Value::as_array)
            .is_some_and(|ids| ids.iter().any(|id| id.as_str() == Some(project_id)))
}

impl State {
    pub fn dirty(&self) -> bool {
        self.editing
            && self
                .loaded
                .as_ref()
                .is_some_and(|loaded| self.draft != js_string_or_empty(loaded.get("content")))
    }

    pub fn project_picker_visible(&self) -> bool {
        self.section == "projects" && self.project_id.is_empty()
    }

    pub fn has_hierarchy(&self) -> bool {
        matches!(
            self.section.as_str(),
            "projects" | "instructions" | "plugins"
        )
    }

    pub fn uses_file_dialog(&self) -> bool {
        self.section == "personal" || self.section == "projects"
    }

    pub fn skills(&self) -> &[Value] {
        list(&self.data, "skills")
    }

    pub fn instructions(&self) -> &[Value] {
        list(&self.data, "instructions")
    }

    pub fn projects(&self) -> &[Value] {
        list(&self.data, "projects")
    }

    pub fn archives(&self) -> &[Value] {
        list(&self.data, "archives")
    }

    pub fn all_files(&self) -> impl Iterator<Item = &Value> {
        self.skills().iter().chain(self.instructions().iter())
    }

    pub fn project_files(&self) -> Vec<&Value> {
        self.all_files()
            .filter(|item| in_project(item, &self.project_id))
            .collect()
    }

    pub fn find_project(&self, id: &str) -> Option<&Value> {
        self.projects()
            .iter()
            .find(|project| project.get("id").and_then(Value::as_str) == Some(id))
    }

    pub fn current_project(&self) -> Option<&Value> {
        if self.section == "projects" {
            self.find_project(&self.project_id)
        } else {
            None
        }
    }

    pub fn heading_title(&self) -> String {
        if self.section == "projects" && !self.project_id.is_empty() {
            return match self
                .find_project(&self.project_id)
                .and_then(|p| p.get("name"))
                .filter(|v| truthy(Some(v)))
            {
                Some(name) => js_string(Some(name)),
                None => "Project".to_string(),
            };
        }
        SECTIONS
            .iter()
            .find(|(key, _, _)| *key == self.section)
            .map(|(_, title, _)| title.to_string())
            .unwrap_or_else(|| "My skills".to_string())
    }

    pub fn heading_search(&self) -> &'static str {
        match self.section.as_str() {
            "personal" => "Search my skills…",
            "projects" => "Search project files…",
            "instructions" => "Search instructions…",
            "plugins" => "Search plugins and system skills…",
            "retired" => "Search retired skills…",
            _ => "",
        }
    }

    pub fn visible_items(&self) -> Vec<&Value> {
        let mut items: Vec<&Value> = if self.section == "instructions" {
            self.instructions().iter().collect()
        } else {
            self.skills().iter().collect()
        };
        fn scope_of(item: &Value) -> &str {
            item.get("scope").and_then(Value::as_str).unwrap_or("")
        }
        if self.section == "personal" {
            items.retain(|item| scope_of(item) == "personal");
        }
        if self.section == "plugins" {
            items.retain(|item| matches!(scope_of(item), "plugin" | "system"));
            if self.plugin_origin != "all" {
                let app = self.plugin_origin == "app";
                items.retain(|item| truthy(item.get("appProvided")) == app);
            }
        }
        if self.section == "projects" {
            items = self.project_files();
        }
        if !self.project_id.is_empty() && self.section == "instructions" {
            items.retain(|item| in_project(item, &self.project_id) || scope_of(item) == "global");
        }
        if self.filter == "favorites" && self.section == "personal" {
            items.retain(|item| truthy(item.get("favorite")));
        }
        if self.filter == "uncategorized" && self.section == "personal" {
            items.retain(|item| !truthy(item.get("category")));
        }
        if !self.source.is_empty() {
            items.retain(|item| item_source(item) == self.source);
        }
        if !self.category.is_empty() {
            items.retain(|item| {
                item.get("category").and_then(Value::as_str) == Some(&self.category)
            });
        }
        if !self.tag.is_empty() {
            items.retain(|item| {
                item.get("tags")
                    .and_then(Value::as_array)
                    .is_some_and(|tags| tags.iter().any(|t| t.as_str() == Some(&self.tag)))
            });
        }
        if self.section == "personal" {
            return sv_view::search_skills(&items, &self.query);
        }
        let project = self.current_project();
        let query = self.query.to_lowercase();
        let terms: Vec<&str> = query.split(is_js_space).filter(|t| !t.is_empty()).collect();
        if !terms.is_empty() {
            items.retain(|item| {
                let mut parts: Vec<String> = ["name", "description", "content", "path"]
                    .iter()
                    .map(|key| js_string_or_empty(item.get(key)))
                    .collect();
                if let Some(project) = project {
                    parts.extend(sv_view::project_file_paths(item, project));
                }
                parts.push(js_string_or_empty(item.get("category")));
                let plugin = item.get("plugin");
                for key in ["name", "version", "client"] {
                    parts.push(js_string_or_empty(plugin.and_then(|p| p.get(key))));
                }
                if let Some(tags) = item.get("tags").and_then(Value::as_array) {
                    parts.extend(tags.iter().map(|t| js_string_or_empty(Some(t))));
                }
                let haystack = parts.join(" ").to_lowercase();
                terms.iter().all(|term| haystack.contains(term))
            });
        }
        items.sort_by(|a, b| {
            sv_view::collate::locale_compare(
                &js_string_or_empty(a.get("name")),
                &js_string_or_empty(b.get("name")),
                true,
            )
        });
        items
    }

    pub fn plugin_files_view(&self) -> HashMap<String, PluginFiles> {
        self.plugin_files
            .iter()
            .map(|(key, value)| {
                let files = value.get("files").and_then(Value::as_array).map(|files| {
                    files
                        .iter()
                        .map(|file| js_string_or_empty(file.get("path")))
                        .collect()
                });
                (
                    key.clone(),
                    PluginFiles {
                        pending: truthy(value.get("pending")),
                        error: value
                            .get("error")
                            .filter(|v| truthy(Some(v)))
                            .map(|v| js_string(Some(v))),
                        files,
                    },
                )
            })
            .collect()
    }

    pub fn filtered(&self) -> bool {
        !self.query.is_empty()
            || !self.source.is_empty()
            || !self.category.is_empty()
            || !self.tag.is_empty()
    }
}

pub fn filter_options(values: Vec<String>, selected: &str, placeholder: &str) -> String {
    let mut unique: Vec<String> = Vec::new();
    for value in values.into_iter().filter(|v| !v.is_empty()) {
        if !unique.contains(&value) {
            unique.push(value);
        }
    }
    unique.sort_by(|a, b| sv_view::collate::locale_compare(a, b, true));
    let mut out = format!("<option value=\"\">{}</option>", sv_view::esc(placeholder));
    for value in unique {
        out.push_str(&format!(
            "<option value=\"{0}\" {1}>{0}</option>",
            sv_view::esc(&value),
            if selected == value { "selected" } else { "" }
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_with(data: Value) -> State {
        State {
            data,
            ..State::default()
        }
    }

    #[test]
    fn dirty_requires_editing_and_a_changed_draft() {
        let mut state = State {
            loaded: Some(json!({"content": "a"})),
            draft: "a".to_string(),
            ..State::default()
        };
        assert!(!state.dirty());
        state.editing = true;
        assert!(!state.dirty());
        state.draft = "b".to_string();
        assert!(state.dirty());
    }

    #[test]
    fn personal_section_filters_by_scope_favorites_and_tags() {
        let mut state = state_with(json!({
            "skills": [
                {"id": "1", "name": "b", "description": "", "scope": "personal", "favorite": true, "tags": ["x"]},
                {"id": "2", "name": "a", "description": "", "scope": "personal"},
                {"id": "3", "name": "c", "description": "", "scope": "plugin"}
            ],
            "instructions": []
        }));
        let ids = |s: &State| {
            s.visible_items()
                .iter()
                .map(|i| i["id"].as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&state), ["2", "1"]);
        state.filter = "favorites".to_string();
        assert_eq!(ids(&state), ["1"]);
        state.filter = "all".to_string();
        state.tag = "x".to_string();
        assert_eq!(ids(&state), ["1"]);
    }

    #[test]
    fn plugin_section_respects_the_origin_switch() {
        let mut state = state_with(json!({
            "skills": [
                {"id": "1", "name": "a", "description": "", "scope": "plugin", "appProvided": true},
                {"id": "2", "name": "b", "description": "", "scope": "system"}
            ],
            "instructions": []
        }));
        state.section = "plugins".to_string();
        let count = |s: &State| s.visible_items().len();
        assert_eq!(count(&state), 1);
        state.plugin_origin = "app".to_string();
        assert_eq!(count(&state), 1);
        state.plugin_origin = "all".to_string();
        assert_eq!(count(&state), 2);
    }

    #[test]
    fn instruction_search_matches_every_term_in_any_field() {
        let mut state = state_with(json!({
            "skills": [],
            "instructions": [
                {"id": "1", "name": "AGENTS.md", "path": "/repo/AGENTS.md", "client": "codex", "scope": "global"},
                {"id": "2", "name": "CLAUDE.md", "path": "/repo/CLAUDE.md", "scope": "global"}
            ]
        }));
        state.section = "instructions".to_string();
        state.query = "agents  REPO".to_string();
        assert_eq!(state.visible_items().len(), 1);
    }

    #[test]
    fn filter_options_dedupe_and_mark_the_selection() {
        let html = filter_options(
            vec!["b".into(), "a".into(), "b".into(), String::new()],
            "b",
            "All",
        );
        assert_eq!(
            html,
            "<option value=\"\">All</option><option value=\"a\" >a</option><option value=\"b\" selected>b</option>"
        );
    }
}
