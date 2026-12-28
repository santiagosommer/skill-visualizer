use crate::collate::locale_compare;
use crate::render_content::esc;
use crate::text::{encode_uri_component, js_string, js_string_or_empty, truthy};
use regex::Regex;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug)]
pub struct Leaf {
    pub key: String,
    pub item: Value,
    pub path: String,
    pub label: String,
    pub file: Option<String>,
    pub plugin_file: bool,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub key: String,
    pub label: String,
    pub children: Vec<Node>,
    pub leaves: Vec<Leaf>,
    pub plugin_item: Option<Value>,
    pub pending: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct PluginFiles {
    pub pending: bool,
    pub error: Option<String>,
    pub files: Option<Vec<String>>,
}

#[derive(Clone, Debug, Default)]
pub struct HierarchyOptions {
    pub section: String,
    pub project_id: String,
    pub plugin_files: HashMap<String, PluginFiles>,
}

#[derive(Clone, Debug, Default)]
pub struct RenderOptions {
    pub selected: Option<String>,
    pub expanded: HashSet<String>,
    pub collapsed: HashSet<String>,
    pub filtered: bool,
    pub expand_all: bool,
    pub collapse_all: bool,
}

fn slashes(value: &str) -> String {
    value.replace('\\', "/")
}

fn strip_trailing_slash(value: String) -> String {
    match value.strip_suffix('/') {
        Some(rest) => rest.to_string(),
        None => value,
    }
}

fn text(value: &Value, key: &str) -> String {
    js_string_or_empty(value.get(key))
}

pub fn project_file_paths(item: &Value, project: &Value) -> Vec<String> {
    let prefix = format!(
        "{}/",
        strip_trailing_slash(slashes(&js_string(project.get("path"))))
    );
    let paths: Vec<String> = match item.get("discoveredAt").filter(|v| !v.is_null()) {
        Some(found) => found
            .as_array()
            .map(|entries| {
                entries
                    .iter()
                    .filter(|entry| entry.get("projectId") == project.get("id"))
                    .map(|entry| text(entry, "path"))
                    .collect()
            })
            .unwrap_or_default(),
        None => match item.get("locations").filter(|v| !v.is_null()) {
            Some(found) => found
                .as_array()
                .map(|entries| entries.iter().map(|v| js_string(Some(v))).collect())
                .unwrap_or_default(),
            None => vec![js_string(item.get("path"))],
        },
    };
    let mut seen = HashSet::new();
    let mut unique: Vec<String> = Vec::new();
    for path in paths {
        let path = slashes(&path);
        if let Some(rest) = path.strip_prefix(&prefix) {
            if seen.insert(rest.to_string()) {
                unique.push(rest.to_string());
            }
        }
    }
    unique.sort_by(|a, b| locale_compare(a, b, true));
    unique
}

fn folder(key: &str, label: &str) -> Node {
    Node {
        key: key.to_string(),
        label: label.to_string(),
        children: Vec::new(),
        leaves: Vec::new(),
        plugin_item: None,
        pending: false,
        error: None,
    }
}

fn descend<'a>(parent: &'a mut Node, part: &str) -> &'a mut Node {
    let key = format!("{}/{}", parent.key, part);
    let index = match parent.children.iter().position(|child| child.key == key) {
        Some(index) => index,
        None => {
            parent.children.push(folder(&key, part));
            parent.children.len() - 1
        }
    };
    &mut parent.children[index]
}

fn sort_node(mut node: Node, root: bool) -> Node {
    let children = std::mem::take(&mut node.children);
    let mut children: Vec<Node> = children;
    children.sort_by(|a, b| locale_compare(&a.label, &b.label, false));
    node.children = children
        .into_iter()
        .map(|child| sort_node(child, false))
        .collect();
    node.leaves
        .sort_by(|a, b| locale_compare(&a.label, &b.label, false));
    if !root && node.leaves.is_empty() && node.children.len() == 1 {
        let mut child = node.children.remove(0);
        child.label = format!("{}/{}", node.label, child.label);
        return child;
    }
    node
}

fn js_slice_chars(value: &str, end: i64) -> String {
    let count = value.chars().count() as i64;
    let end = if end < 0 {
        (count + end).max(0)
    } else {
        end.min(count)
    };
    value.chars().take(end as usize).collect()
}

pub fn build_hierarchy(
    items: &[&Value],
    projects: &[Value],
    options: &HierarchyOptions,
) -> Vec<Node> {
    let section = options.section.as_str();
    let marker_re = Regex::new(r"/(\.(?:codex|claude)/skills)/").expect("valid pattern");
    let mut roots: Vec<Node> = Vec::new();
    for item in items {
        let occurrences: Vec<(String, Value, Option<Value>)> =
            match item.get("discoveredAt").filter(|v| !v.is_null()) {
                Some(found) => found
                    .as_array()
                    .map(|entries| {
                        entries
                            .iter()
                            .map(|entry| {
                                (
                                    text(entry, "path"),
                                    entry.get("scope").cloned().unwrap_or(Value::Null),
                                    entry.get("projectId").cloned(),
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                None => item
                    .get("locations")
                    .and_then(Value::as_array)
                    .map(|paths| {
                        paths
                            .iter()
                            .map(|path| {
                                (
                                    js_string(Some(path)),
                                    item.get("scope").cloned().unwrap_or(Value::Null),
                                    item.get("projectId").cloned(),
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
            };
        for (occurrence_path, occurrence_scope, occurrence_project) in occurrences {
            let project = occurrence_project.as_ref().and_then(|id| {
                projects
                    .iter()
                    .find(|value| value.get("id") == Some(id) && !id.is_null())
            });
            if !options.project_id.is_empty() {
                if let Some(project) = project {
                    if project.get("id").and_then(Value::as_str)
                        != Some(options.project_id.as_str())
                    {
                        continue;
                    }
                }
            }
            if section == "projects" && project.is_none() {
                continue;
            }
            if section == "instructions"
                && item.get("kind").and_then(Value::as_str) == Some("skill")
            {
                continue;
            }
            let mut root_key = match project {
                Some(project) => format!("project:{}", js_string(project.get("id"))),
                None => "global".to_string(),
            };
            let mut root_label = match project {
                Some(project) if truthy(project.get("name")) => js_string(project.get("name")),
                _ => "Global instructions".to_string(),
            };
            if project.is_none() && occurrence_scope.as_str() == Some("project") {
                continue;
            }
            let plugin = item.get("plugin").filter(|v| truthy(Some(v)));
            let location = slashes(&if section == "plugins" && plugin.is_some() {
                text(item, "path")
            } else {
                occurrence_path.clone()
            });
            let mut base: Option<String> = project
                .map(|project| strip_trailing_slash(slashes(&js_string(project.get("path")))));
            if section == "plugins" {
                if let Some(plugin) = plugin {
                    base = Some(slashes(&js_string(plugin.get("path"))));
                    root_key = format!("plugin:{}", js_string(plugin.get("id")));
                    let version = if truthy(plugin.get("version")) {
                        format!(" · {}", js_string(plugin.get("version")))
                    } else {
                        String::new()
                    };
                    root_label = format!(
                        "{} · {}{}",
                        js_string(plugin.get("name")),
                        js_string(plugin.get("client")),
                        version
                    );
                } else {
                    let marker = marker_re.captures(&location);
                    let computed = match &marker {
                        Some(found) => {
                            let whole = found.get(0).expect("match");
                            location[..whole.end() - 1].to_string()
                        }
                        None => {
                            let chars = location.chars().count() as i64;
                            let last = location
                                .chars()
                                .collect::<Vec<_>>()
                                .iter()
                                .rposition(|c| *c == '/')
                                .map(|i| i as i64)
                                .unwrap_or(-1);
                            let _ = chars;
                            js_slice_chars(&location, last)
                        }
                    };
                    let app = truthy(item.get("appProvided"));
                    root_key = format!("system:{}:{}", computed, if app { "app" } else { "other" });
                    root_label = format!(
                        "{} · {}",
                        if app {
                            "App-provided skills"
                        } else {
                            "Managed skills"
                        },
                        match &marker {
                            Some(found) => format!("~/{}", &found[1]),
                            None => js_string(item.get("source")),
                        }
                    );
                    base = Some(computed);
                }
            }
            let relative = match base.as_deref().filter(|b| !b.is_empty()) {
                Some(base) => {
                    let Some(rest) = location.strip_prefix(&format!("{base}/")) else {
                        continue;
                    };
                    rest.to_string()
                }
                None => {
                    let parts: Vec<&str> = location.split('/').collect();
                    parts[parts.len().saturating_sub(2)..].join("/")
                }
            };
            let parts: Vec<&str> = relative.split('/').filter(|p| !p.is_empty()).collect();
            let index = match roots.iter().position(|root| root.key == root_key) {
                Some(index) => index,
                None => {
                    roots.push(folder(&root_key, &root_label));
                    roots.len() - 1
                }
            };
            let root = &mut roots[index];
            if section == "plugins" && plugin.is_some() {
                root.plugin_item = Some((*item).clone());
            }
            let mut parent: &mut Node = root;
            for part in parts.iter().take(parts.len().saturating_sub(1)) {
                parent = descend(parent, part);
            }
            let item_id = js_string(item.get("id"));
            let key = format!("{root_key}:{location}:{item_id}");
            if !parent.leaves.iter().any(|leaf| leaf.key == key) {
                parent.leaves.push(Leaf {
                    key,
                    item: (*item).clone(),
                    path: occurrence_path,
                    label: parts.last().map(|p| p.to_string()).unwrap_or_default(),
                    file: None,
                    plugin_file: false,
                });
            }
        }
    }
    for root in roots.iter_mut() {
        let Some(plugin_item) = root.plugin_item.clone() else {
            continue;
        };
        let loaded = options.plugin_files.get(&root.key);
        root.pending = loaded.is_some_and(|l| l.pending);
        root.error = loaded
            .and_then(|l| l.error.clone())
            .filter(|e| !e.is_empty());
        let Some(files) = loaded.and_then(|l| l.files.as_ref()) else {
            continue;
        };
        root.children.clear();
        root.leaves.clear();
        let root_key = root.key.clone();
        for file in files {
            let normalized = slashes(file);
            let parts: Vec<&str> = normalized.split('/').collect();
            let mut parent: &mut Node = root;
            for part in &parts[..parts.len() - 1] {
                parent = descend(parent, part);
            }
            parent.leaves.push(Leaf {
                key: format!("{root_key}:{file}"),
                item: plugin_item.clone(),
                path: format!(
                    "{}/{}",
                    js_string(plugin_item.get("plugin").and_then(|p| p.get("path"))),
                    file
                ),
                label: parts[parts.len() - 1].to_string(),
                file: Some(file.clone()),
                plugin_file: true,
            });
        }
    }
    roots.sort_by(|a, b| locale_compare(&a.label, &b.label, false));
    roots
        .into_iter()
        .map(|node| sort_node(node, true))
        .collect()
}

fn render_node(node: &Node, options: &RenderOptions) -> String {
    let plugin_id = node.plugin_item.as_ref().and_then(|item| item.get("id"));
    let plugin_id_text = js_string_or_empty(plugin_id);
    let has_plugin_id = truthy(plugin_id);
    let open = options.expanded.contains(&node.key)
        || (options.expand_all && !options.collapsed.contains(&node.key))
        || (options.filtered && !options.collapse_all && !options.collapsed.contains(&node.key));
    let mut out = format!(
        "<li><details class=\"hierarchy-folder\" data-folder=\"{}\" {} {}>",
        esc(&node.key),
        if has_plugin_id {
            format!("data-plugin-id=\"{}\"", esc(&plugin_id_text))
        } else {
            String::new()
        },
        if open { "open" } else { "" }
    );
    out.push_str(&format!(
        "<summary id=\"folder-{}\" title=\"{}\">{}{}</summary>",
        encode_uri_component(&node.key),
        esc(&node.label),
        esc(&node.label),
        match &node.plugin_item {
            Some(item) => format!(
                "<span class=\"hierarchy-origin\">{}</span>",
                if truthy(item.get("appProvided")) {
                    "App-provided"
                } else {
                    "Custom & third-party"
                }
            ),
            None => String::new(),
        }
    ));
    if node.pending {
        out.push_str("<p class=\"field-help\">Loading plugin files…</p>");
    }
    if let Some(error) = &node.error {
        out.push_str(&format!(
            "<p class=\"notice error\">{} <button data-action=\"load-plugin\" data-id=\"{}\" data-root=\"{}\">Retry</button></p>",
            esc(error),
            esc(&plugin_id_text),
            esc(&node.key)
        ));
    }
    out.push_str("<ul>");
    for child in &node.children {
        out.push_str(&render_node(child, options));
    }
    for leaf in &node.leaves {
        out.push_str(&render_leaf(leaf, options));
    }
    out.push_str("</ul></details></li>");
    out
}

fn render_leaf(leaf: &Leaf, options: &RenderOptions) -> String {
    let id = js_string_or_empty(leaf.item.get("id"));
    let selected = !leaf.plugin_file && options.selected.as_deref() == Some(id.as_str());
    let item = &leaf.item;
    let meta = if leaf.plugin_file {
        "Read-only".to_string()
    } else if item.get("kind").and_then(Value::as_str) == Some("skill") {
        js_string_or_empty(item.get("name"))
    } else {
        "Instructions".to_string()
    };
    let mut suffix = String::new();
    if !leaf.plugin_file && !truthy(item.get("writable")) {
        let pending = item
            .get("library")
            .and_then(|library| library.get("status"))
            .and_then(Value::as_str)
            == Some("pending");
        suffix.push_str(if pending {
            " · Pending registration"
        } else {
            " · Read-only"
        });
    }
    if !leaf.plugin_file
        && item
            .get("locations")
            .and_then(Value::as_array)
            .is_some_and(|locations| locations.len() > 1)
    {
        suffix.push_str(" · Linked original");
    }
    format!(
        "<li><button class=\"skill-row hierarchy-leaf {}\" data-action=\"{}\" data-id=\"{}\" {} data-tree-key=\"{}\" aria-pressed=\"{}\" title=\"{}\"><span class=\"row-title\">{}</span><span class=\"row-meta\">{}{}</span></button></li>",
        if selected { "selected" } else { "" },
        if leaf.plugin_file { "plugin-file" } else { "select" },
        esc(&id),
        match (&leaf.file, leaf.plugin_file) {
            (Some(file), true) => format!("data-file=\"{}\"", esc(file)),
            _ => String::new(),
        },
        esc(&leaf.key),
        selected,
        esc(&leaf.path),
        esc(&leaf.label),
        esc(&meta),
        suffix
    )
}

pub fn render_hierarchy(nodes: &[Node], options: &RenderOptions) -> String {
    format!(
        "<ul class=\"hierarchy\" aria-label=\"File hierarchy\">{}</ul>",
        nodes
            .iter()
            .map(|node| render_node(node, options))
            .collect::<String>()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn projects() -> Vec<Value> {
        vec![
            json!({"id": "outer", "name": "repo", "path": "/repo"}),
            json!({"id": "inner", "name": "package", "path": "/repo/packages/a"}),
        ]
    }

    fn shared() -> Value {
        json!({
            "id": "original",
            "kind": "skill",
            "name": "<review>",
            "writable": true,
            "locations": ["/repo/skills/review/SKILL.md", "/repo/packages/a/skills/link/SKILL.md"],
            "discoveredAt": [
                {"path": "/repo/skills/review/SKILL.md", "scope": "project", "projectId": "outer"},
                {"path": "/repo/packages/a/skills/link/SKILL.md", "scope": "project", "projectId": "inner"}
            ]
        })
    }

    fn flatten(node: &Node) -> Vec<Leaf> {
        let mut leaves = node.leaves.clone();
        for child in &node.children {
            leaves.extend(flatten(child));
        }
        leaves
    }

    fn options(section: &str) -> HierarchyOptions {
        HierarchyOptions {
            section: section.to_string(),
            ..Default::default()
        }
    }

    fn count(roots: &[Node]) -> usize {
        roots.iter().flat_map(flatten).count()
    }

    #[test]
    fn project_list_paths_describe_where_the_original_is_discovered_in_the_selected_project() {
        let projects = projects();
        let mut paths = shared();
        let extra = json!([
            {"path": "/repo/another/skills/review/SKILL.md", "projectId": "outer"},
            {"path": "/repo-other/skills/review/SKILL.md", "projectId": "outer"}
        ]);
        paths["discoveredAt"]
            .as_array_mut()
            .unwrap()
            .extend(extra.as_array().unwrap().clone());
        assert_eq!(
            project_file_paths(&paths, &projects[0]),
            vec!["another/skills/review/SKILL.md", "skills/review/SKILL.md"]
        );
        assert_eq!(
            project_file_paths(&paths, &projects[1]),
            vec!["skills/link/SKILL.md"]
        );
    }

    #[test]
    fn hierarchy_uses_exact_occurrence_provenance_across_nested_projects_and_shared_originals() {
        let projects = projects();
        let shared = shared();
        let roots = build_hierarchy(&[&shared], &projects, &options("projects"));
        assert_eq!(roots.len(), 2);
        let leaves: Vec<Leaf> = roots.iter().flat_map(flatten).collect();
        assert_eq!(leaves.len(), 2);
        assert_eq!(leaves[0].item["id"], leaves[1].item["id"]);
        assert_ne!(leaves[0].key, leaves[1].key);
        let mut inner = options("projects");
        inner.project_id = "inner".to_string();
        assert_eq!(build_hierarchy(&[&shared], &projects, &inner).len(), 1);
        let html = render_hierarchy(
            &roots,
            &RenderOptions {
                filtered: true,
                ..Default::default()
            },
        );
        assert!(html.contains("&lt;review&gt;"));
        assert!(!html.contains("<review>"));
        assert!(html.contains("data-action=\"select\""));
    }

    #[test]
    fn project_trees_mix_instruction_and_skill_leaves_while_instructions_exclude_skills() {
        let projects = projects();
        let shared = shared();
        let instruction = json!({
            "id": "rules", "kind": "instruction", "name": "AGENTS.md",
            "locations": ["/repo/AGENTS.md"],
            "discoveredAt": [{"path": "/repo/AGENTS.md", "scope": "project", "projectId": "outer"}],
            "writable": true
        });
        let mut global = instruction.clone();
        global["id"] = json!("global");
        global["locations"] = json!(["/home/.codex/AGENTS.md"]);
        global["discoveredAt"] = json!([{"path": "/home/.codex/AGENTS.md", "scope": "global"}]);
        let items = [&shared, &instruction, &global];
        let mixed = build_hierarchy(&items, &projects, &options("projects"));
        assert_eq!(count(&mixed), 3);
        let instructions = build_hierarchy(&items, &projects, &options("instructions"));
        assert_eq!(count(&instructions), 2);
        assert!(instructions.iter().any(|x| x.key == "global"));
    }

    #[test]
    fn folders_are_collapsed_by_default_and_explicit_expand_collapse_controls_apply_to_all_levels()
    {
        let projects = projects();
        let shared = shared();
        let roots = build_hierarchy(&[&shared], &projects, &options("projects"));
        let open = |html: &str| html.contains(" open>");
        assert!(!open(&render_hierarchy(&roots, &RenderOptions::default())));
        assert!(open(&render_hierarchy(
            &roots,
            &RenderOptions {
                expand_all: true,
                ..Default::default()
            }
        )));
        assert!(!open(&render_hierarchy(
            &roots,
            &RenderOptions {
                filtered: true,
                collapse_all: true,
                ..Default::default()
            }
        )));
    }

    #[test]
    fn plugin_tree_groups_multiple_skills_by_plugin_and_replaces_them_with_lazily_loaded_files() {
        let plugin = json!({
            "id": "plugin-id", "name": "example", "client": "Codex", "version": "1",
            "path": "/home/.codex/plugins/cache/provider/example/1"
        });
        let base = "/home/.codex/plugins/cache/provider/example/1";
        let item = json!({
            "id": "plugin-skill", "kind": "skill", "name": "review", "scope": "plugin",
            "writable": false, "plugin": plugin,
            "path": format!("{base}/skills/review/SKILL.md"),
            "locations": [format!("{base}/skills/review/SKILL.md")]
        });
        let mut other = item.clone();
        other["id"] = json!("plugin-other");
        other["path"] = json!(format!("{base}/skills/other/SKILL.md"));
        other["locations"] = json!([format!("{base}/skills/other/SKILL.md")]);
        let roots = build_hierarchy(&[&item, &other], &[], &options("plugins"));
        assert_eq!(roots.len(), 1);
        assert_eq!(
            roots[0].plugin_item.as_ref().unwrap()["plugin"]["id"],
            plugin["id"]
        );
        let mut loaded_options = options("plugins");
        loaded_options.plugin_files.insert(
            "plugin:plugin-id".to_string(),
            PluginFiles {
                files: Some(vec![
                    "README.md".to_string(),
                    ".claude-plugin/plugin.json".to_string(),
                ]),
                ..Default::default()
            },
        );
        let loaded = build_hierarchy(&[&item, &other], &[], &loaded_options);
        assert_eq!(count(&loaded), 2);
        let html = render_hierarchy(&loaded, &RenderOptions::default());
        assert!(html.contains("data-action=\"plugin-file\""));
        assert!(html.contains("README.md"));
    }

    #[test]
    fn rendered_nodes_match_the_reference_markup() {
        let projects = projects();
        let shared = shared();
        let roots = build_hierarchy(&[&shared], &projects, &options("projects"));
        let html = render_hierarchy(
            &roots,
            &RenderOptions {
                selected: Some("original".to_string()),
                ..Default::default()
            },
        );
        assert!(html.starts_with("<ul class=\"hierarchy\" aria-label=\"File hierarchy\"><li><details class=\"hierarchy-folder\" data-folder=\"project:inner\"  >"));
        assert!(html.contains(
            "<summary id=\"folder-project%3Ainner\" title=\"package\">package</summary>"
        ));
        assert!(html.contains("class=\"skill-row hierarchy-leaf selected\""));
        assert!(html.contains("<span class=\"row-meta\">&lt;review&gt; · Linked original</span>"));
    }
}
