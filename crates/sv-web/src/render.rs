use crate::state::{self, filter_options, item_source, skill_item, truthy, State, SECTIONS};
use crate::ui::*;
use crate::util::*;
use serde_json::Value;
use sv_view::hierarchy::{HierarchyOptions, RenderOptions};
use sv_view::text::{js_string, js_string_or_empty, utf16_len};
use wasm_bindgen::JsCast;
use web_sys::Element;

fn t(value: &Value) -> bool {
    truthy(Some(value))
}

fn e(value: &Value) -> String {
    esc(&js_string_or_empty(Some(value)))
}

fn utf16_prefix(value: &str, limit: usize) -> String {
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

fn is_markdown(file: &str) -> bool {
    file.to_ascii_lowercase().ends_with(".md")
}

pub fn search_field(placeholder: &str, query: &str) -> String {
    format!(
        "<div class=\"search-wrap\">{}<label class=\"sr-only\" for=\"search\">{}</label><input id=\"search\" type=\"search\" placeholder=\"{}\" value=\"{}\" autocomplete=\"off\"><span class=\"search-shortcut\" aria-hidden=\"true\">/</span></div>",
        icon("search"),
        esc(&placeholder.replacen('…', "", 1)),
        esc(placeholder),
        esc(query)
    )
}

pub fn app_html(s: &State) -> String {
    let search = s.heading_search();
    let title = s.heading_title();
    let personal = s.section == "personal";
    let modal = s.uses_file_dialog();
    let picker = s.project_picker_visible();
    let nav: String = SECTIONS
        .iter()
        .map(|(section, title, symbol)| {
            let active = s.section == *section;
            format!(
                "<button class=\"nav-button {}\" data-action=\"nav\" data-section=\"{section}\" {}>{}<span>{title}</span></button>",
                if active { "active" } else { "" },
                if active { "aria-current=\"page\"" } else { "" },
                icon(symbol)
            )
        })
        .collect();
    let select_options: String = SECTIONS
        .iter()
        .map(|(key, label, _)| {
            format!(
                "<option value=\"{key}\" {}>{label}</option>",
                if s.section == *key { "selected" } else { "" }
            )
        })
        .collect();
    let create_action: Option<(&str, &str)> = match s.section.as_str() {
        "personal" => Some(("new-skill", "Create skill")),
        "projects" if picker => Some(("add-project", "Add project")),
        "instructions" => Some(("new-instruction", "Create instructions")),
        _ => None,
    };
    let project = s.current_project();
    let heading = match project {
        Some(project) => format!(
            "<div class=\"project-heading\"><button class=\"ghost project-back\" data-action=\"project-picker\">{}Projects</button><h1 id=\"section-title\" tabindex=\"-1\">{}</h1><p class=\"project-path mono\">{}</p></div>",
            icon("back"),
            esc(&title),
            esc(&short_path(&js_string_or_empty(project.get("path"))))
        ),
        None => format!("<h1 id=\"section-title\" tabindex=\"-1\">{}</h1>", esc(&title)),
    };
    let top_search = if !personal && !picker {
        search_field(search, &s.query)
    } else {
        String::new()
    };
    let refresh = if !picker {
        format!(
            "<button class=\"refresh ghost\" data-action=\"refresh\" aria-label=\"Refresh files\" title=\"Refresh files\">{}</button>",
            icon("refresh")
        )
    } else {
        String::new()
    };
    let create = match create_action {
        Some((action, label)) => format!(
            "<button class=\"primary section-create\" data-action=\"{action}\">{}{label}</button>",
            icon("plus")
        ),
        None => String::new(),
    };
    let demo = if s.demo {
        "<p class=\"discovery-status\" role=\"note\"><strong>Demo mode.</strong> These files are temporary. Run <code>cargo xtask start</code> to use your own skills.</p>"
    } else {
        ""
    };
    let body = if picker {
        "<div id=\"project-picker\" class=\"project-picker wide-content\" aria-label=\"Choose a project\"></div>".to_string()
    } else if s.section == "retired" {
        "<div id=\"archives\" class=\"wide-content\"></div>".to_string()
    } else {
        format!(
            "<div class=\"content-split {}\"><div class=\"library-list\" id=\"library-list\" aria-label=\"Discovered files\">{}<div id=\"library-results\"></div></div>{}</div>",
            if modal {
                "file-list-only"
            } else if s.selected.is_some() {
                "has-selection"
            } else {
                ""
            },
            if personal {
                format!("<div class=\"library-search\">{}</div>", search_field(search, &s.query))
            } else {
                String::new()
            },
            if modal {
                ""
            } else {
                "<section class=\"detail\" id=\"detail\" aria-label=\"File details\"></section>"
            }
        )
    };
    format!(
        "\n    <div class=\"layout {}\">\n      <aside class=\"sidebar\" aria-label=\"Main navigation\">\n        <div class=\"brand\"><span class=\"brand-icon\" aria-hidden=\"true\">▥</span><span>Skill Library</span></div>\n        <nav class=\"desktop-navigation\">{nav}</nav>\n        <label class=\"mobile-sections\"><span class=\"sr-only\">Sections</span><select id=\"section-select\">{select_options}</select></label>\n        <div class=\"sidebar-foot\"><button class=\"ghost settings-button\" data-action=\"library-settings\" aria-label=\"Settings\" title=\"Settings\">{}<span>Settings</span></button></div>\n      </aside>\n      <main class=\"workspace {}\" id=\"main\">\n        <header class=\"topbar{}\">\n          {heading}\n          {top_search}\n          {refresh}\n          {create}\n        </header>\n        {demo}\n        <div id=\"scan-status\" class=\"discovery-status\" role=\"status\"></div>\n        <div id=\"filters\"></div>\n        <div id=\"scan-warnings\"></div>\n        {body}\n      </main>\n    </div>",
        if !modal && s.editing { "is-editing" } else { "" },
        icon("settings"),
        if !modal && s.selected.is_some() { "showing-detail" } else { "" },
        if personal { " personal-topbar" } else { "" }
    )
}

pub fn render() {
    remember_list();
    let saved = remember_focus();
    let html = state::with(app_html);
    if let Some(app) = by_id("app") {
        app.set_inner_html(&html);
    }
    render_scan_status();
    render_filters();
    render_list();
    render_detail();
    restore_list();
    restore_focus(&saved);
}

pub fn render_scan_status() {
    let Some(target) = by_id("scan-status") else {
        return;
    };
    let (warnings_value, status, error) = state::with(|s| {
        (
            s.data.get("warnings").cloned().unwrap_or(Value::Null),
            js_string_or_empty(s.scan.get("status")),
            s.scan.get("error").cloned().unwrap_or(Value::Null),
        )
    });
    if let Some(warnings) = by_id("scan-warnings") {
        let list = match &warnings_value {
            Value::Null => Value::Array(Vec::new()),
            other => other.clone(),
        };
        let signature = serde_json::to_string(&list).unwrap_or_default();
        if warnings.get_attribute("data-signature").as_deref() != Some(signature.as_str()) {
            let _ = warnings.set_attribute("data-signature", &signature);
            let items = list.as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                warnings.set_inner_html("");
            } else {
                warnings.set_inner_html(&format!(
                    "<details class=\"scan-warnings\"><summary>{} scan warning{}</summary><ul>{}</ul></details>",
                    items.len(),
                    if items.len() == 1 { "" } else { "s" },
                    items
                        .iter()
                        .map(|warning| format!("<li>{}</li>", e(warning)))
                        .collect::<String>()
                ));
            }
        }
    }
    set_hidden(
        &target,
        !matches!(status.as_str(), "scanning" | "error" | "idle"),
    );
    let content = if status == "error" {
        let message = if t(&error) {
            e(&error)
        } else {
            "Discovery stopped. Your current files are available.".to_string()
        };
        format!("{message} <button data-action=\"refresh\">Retry scan</button>")
    } else {
        "Discovering files in the background. You can keep browsing.".to_string()
    };
    if target.inner_html() != content {
        target.set_inner_html(&content);
    }
}

pub fn filters_html(s: &State) -> String {
    let items: Vec<&Value> = if s.section == "projects" {
        s.project_files()
    } else if s.section == "instructions" {
        s.instructions().iter().collect()
    } else {
        s.skills()
            .iter()
            .filter(|item| {
                let scope = item.get("scope").and_then(Value::as_str).unwrap_or("");
                if s.section == "personal" {
                    scope == "personal"
                } else {
                    matches!(scope, "plugin" | "system")
                }
            })
            .collect()
    };
    let browse = if s.has_hierarchy() {
        format!(
            "<div class=\"browse-controls\">\n    <div class=\"local-views\" role=\"group\" aria-label=\"File view\"><button data-action=\"view\" data-view=\"tree\" aria-pressed=\"{}\">Tree</button><button data-action=\"view\" data-view=\"list\" aria-pressed=\"{}\">List</button></div>\n    {}\n    </div>",
            s.view == "tree",
            s.view == "list",
            if s.view == "tree" {
                "<div class=\"tree-expansion\" role=\"group\" aria-label=\"Tree expansion\"><button data-action=\"expand-all\">Expand all</button><button data-action=\"collapse-all\">Collapse all</button></div>"
            } else {
                ""
            }
        )
    } else {
        String::new()
    };
    let library_views = if s.section == "personal" {
        let buttons: String = [("all", "All"), ("favorites", "Favorites"), ("uncategorized", "Uncategorized")]
            .iter()
            .map(|(key, label)| {
                format!(
                    "<button data-action=\"local-filter\" data-filter=\"{key}\" aria-pressed=\"{}\" class=\"{}\">{label}</button>",
                    s.filter == *key,
                    if s.filter == *key { "active" } else { "" }
                )
            })
            .collect();
        format!("<div class=\"local-views library-views\" role=\"group\" aria-label=\"Library view\">{buttons}</div>")
    } else {
        String::new()
    };
    let origin = if s.section == "plugins" {
        let buttons: String = [("custom", "Custom & third-party"), ("app", "App-provided"), ("all", "All")]
            .iter()
            .map(|(value, label)| {
                format!(
                    "<button data-action=\"plugin-origin\" data-origin=\"{value}\" aria-pressed=\"{}\">{label}</button>",
                    s.plugin_origin == *value
                )
            })
            .collect();
        format!("<div class=\"local-views library-views\" role=\"group\" aria-label=\"Plugin origin\">{buttons}</div>")
    } else {
        String::new()
    };
    let project_filter = if s.section == "instructions" {
        let options: String = s
            .projects()
            .iter()
            .map(|project| {
                format!(
                    "<option value=\"{}\" {}>{}</option>",
                    e(&project["id"]),
                    if project["id"].as_str() == Some(s.project_id.as_str()) {
                        "selected"
                    } else {
                        ""
                    },
                    e(&project["name"])
                )
            })
            .collect();
        format!(
            "<label class=\"project-context\">Project<select id=\"project-filter\"><option value=\"\">All projects and global</option>{options}</select></label><button type=\"button\" data-action=\"instruction-locations\">Instruction locations</button>"
        )
    } else {
        String::new()
    };
    let extra_fields = if s.section != "instructions" {
        format!(
            "<label>Category<select id=\"category-filter\">{}</select></label><label>Tag<select id=\"tag-filter\">{}</select></label>",
            filter_options(
                items.iter().map(|i| js_string_or_empty(i.get("category"))).collect(),
                &s.category,
                "All categories"
            ),
            filter_options(
                items
                    .iter()
                    .flat_map(|i| {
                        i.get("tags")
                            .and_then(Value::as_array)
                            .map(|tags| tags.iter().map(|tag| js_string_or_empty(Some(tag))).collect::<Vec<_>>())
                            .unwrap_or_default()
                    })
                    .collect(),
                &s.tag,
                "All tags"
            )
        )
    } else {
        String::new()
    };
    format!(
        "<div class=\"filterbar\">{browse}\n    {library_views}\n    {origin}\n    {project_filter}\n    <button class=\"filter-trigger\" id=\"filter-trigger\" data-action=\"toggle-filters\" aria-expanded=\"{}\" aria-controls=\"filter-fields\">{}<span>Filters</span><span class=\"filter-count\" hidden></span><span class=\"filter-chevron\">{}</span></button><div class=\"filter-fields\" id=\"filter-fields\" {}><label>Source<select id=\"source-filter\">{}</select></label>{extra_fields}</div>\n  </div><div class=\"filter-status\"><div id=\"active-filters\" class=\"active-filters\"></div><span class=\"count\" id=\"result-count\"></span></div>",
        s.filters_open,
        icon("filters"),
        icon("chevron"),
        if s.filters_open { "" } else { "hidden" },
        filter_options(
            items.iter().map(|i| item_source(i)).collect(),
            &s.source,
            "All sources"
        )
    )
}

pub fn render_filters() {
    let Some(target) = by_id("filters") else {
        return;
    };
    if state::with(|s| s.project_picker_visible()) {
        target.set_inner_html("");
        return;
    }
    if let Some(search) = q("#search") {
        let placeholder = state::with(|s| s.heading_search());
        if let Some(input) = search.dyn_ref::<web_sys::HtmlInputElement>() {
            input.set_placeholder(placeholder);
        }
        let _ = search.set_attribute("aria-label", &placeholder.replacen('…', "", 1));
    }
    if state::with(|s| s.section == "retired") {
        target.set_inner_html("<div class=\"filter-status\"><div id=\"active-filters\" class=\"active-filters\"></div><span class=\"count\" id=\"result-count\"></span></div>");
        render_active_filters();
        return;
    }
    let html = state::with(filters_html);
    target.set_inner_html(&html);
    render_active_filters();
}

pub fn render_active_filters() {
    let Some(target) = by_id("active-filters") else {
        return;
    };
    let (query, source, category, tag) = state::with(|s| {
        (
            s.query.clone(),
            s.source.clone(),
            s.category.clone(),
            s.tag.clone(),
        )
    });
    let filter_count = [&source, &category, &tag]
        .iter()
        .filter(|v| !v.is_empty())
        .count();
    let disclosure = by_id("filter-trigger");
    let count = match &disclosure {
        Some(d) => q_in(d, ".filter-count"),
        None => q(".filter-count"),
    };
    if let Some(d) = &disclosure {
        let _ = d
            .class_list()
            .toggle_with_force("has-filters", filter_count > 0);
    }
    if let Some(count) = count {
        set_hidden(&count, filter_count == 0);
        count.set_text_content(Some(&filter_count.to_string()));
        let _ = count.set_attribute(
            "aria-label",
            &format!(
                "{filter_count} active {}",
                if filter_count == 1 {
                    "filter"
                } else {
                    "filters"
                }
            ),
        );
    }
    let chips: Vec<(&str, String)> = [
        (
            "query",
            if query.is_empty() {
                String::new()
            } else {
                format!("Search: {query}")
            },
        ),
        (
            "source",
            if source.is_empty() {
                String::new()
            } else {
                format!("Source: {source}")
            },
        ),
        (
            "category",
            if category.is_empty() {
                String::new()
            } else {
                format!("Category: {category}")
            },
        ),
        (
            "tag",
            if tag.is_empty() {
                String::new()
            } else {
                format!("Tag: {tag}")
            },
        ),
    ]
    .into_iter()
    .filter(|(_, label)| !label.is_empty())
    .collect();
    let mut html: String = chips
        .iter()
        .map(|(key, label)| {
            format!(
                "<button class=\"filter-chip\" data-action=\"remove-filter\" data-key=\"{key}\" aria-label=\"Remove {}\">{}<span aria-hidden=\"true\">×</span></button>",
                esc(label),
                esc(label)
            )
        })
        .collect();
    if !chips.is_empty() {
        html.push_str("<button class=\"clear-filters ghost\" data-action=\"clear-filters\">Clear filters</button>");
    }
    target.set_inner_html(&html);
}

pub fn project_picker_html(s: &State) -> String {
    let mut projects: Vec<&Value> = s.projects().iter().collect();
    projects.sort_by(|a, b| {
        sv_view::collate::locale_compare(&jstr(a, "name"), &jstr(b, "name"), true).then_with(|| {
            sv_view::collate::locale_compare(&jstr(a, "path"), &jstr(b, "path"), false)
        })
    });
    if projects.is_empty() {
        return "<div class=\"empty project-empty\"><h2>Add your first project</h2><p>Choose a repository folder to browse its skills and instructions.</p></div>".to_string();
    }
    let rows: String = projects
        .iter()
        .map(|project| {
            format!(
                "<li><button class=\"project-choice\" data-action=\"open-project\" data-id=\"{}\">{}<span class=\"project-choice-copy\"><strong>{}</strong><span class=\"project-path mono\">{}</span></span><span class=\"project-choice-arrow\">{}</span></button></li>",
                e(&project["id"]),
                icon("folder"),
                e(&project["name"]),
                esc(&short_path(&jstr(project, "path"))),
                icon("chevron")
            )
        })
        .collect();
    format!("<ul class=\"project-choices\">{rows}</ul>")
}

fn render_project_picker() {
    if let Some(target) = by_id("project-picker") {
        target.set_inner_html(&state::with(project_picker_html));
    }
}

pub struct ListView {
    pub count: String,
    pub html: String,
}

pub fn list_view(s: &State) -> ListView {
    let items = s.visible_items();
    let plural = |n: usize| if n == 1 { "" } else { "s" };
    if s.has_hierarchy() && s.view == "tree" {
        let mut count = format!(
            "{} {}",
            items.len(),
            if items.len() == 1 { "file" } else { "files" }
        );
        let nodes = sv_view::build_hierarchy(
            &items,
            s.projects(),
            &HierarchyOptions {
                section: s.section.clone(),
                project_id: s.project_id.clone(),
                plugin_files: s.plugin_files_view(),
            },
        );
        if s.section == "plugins" {
            count = format!(
                "{} {} in {} {}",
                items.len(),
                if items.len() == 1 { "skill" } else { "skills" },
                nodes.len(),
                if nodes.len() == 1 { "group" } else { "groups" }
            );
        }
        let note = if s.section == "plugins" {
            "Open a plugin to load its read-only files."
        } else {
            "Discovered files, not verified session loading."
        };
        let body = if nodes.is_empty() {
            format!(
                "<div class=\"list-empty\">{}</div>",
                if js_string_or_empty(s.scan.get("status")) == "scanning" {
                    "Looking for skills and instructions…"
                } else {
                    "No files match this view."
                }
            )
        } else {
            sv_view::render_hierarchy(
                &nodes,
                &RenderOptions {
                    selected: s.selected.clone(),
                    expanded: s.expanded.clone(),
                    collapsed: s.collapsed.clone(),
                    expand_all: s.expand_all,
                    collapse_all: s.collapse_all,
                    filtered: s.filtered(),
                },
            )
        };
        return ListView {
            count,
            html: format!("<p class=\"hierarchy-note\">{note}</p>{body}"),
        };
    }
    let project = s.current_project();
    let noun = if matches!(s.section.as_str(), "projects" | "instructions") {
        "file"
    } else {
        "skill"
    };
    let count = format!("{} {noun}{}", items.len(), plural(items.len()));
    if items.is_empty() {
        let message = if s.section == "projects" && s.projects().is_empty() {
            "Add a project to explore its skills."
        } else if js_string_or_empty(s.scan.get("status")) == "scanning" {
            "Looking for files…"
        } else {
            "No results match this view."
        };
        return ListView {
            count,
            html: format!("<div class=\"list-empty\">{message}</div>"),
        };
    }
    let html: String = items
        .iter()
        .map(|item| {
            let is_skill = skill_item(item);
            let first = item
                .get("locations")
                .and_then(Value::as_array)
                .and_then(|l| l.first())
                .filter(|v| t(v))
                .or_else(|| item.get("path"));
            let location = short_path(&js_string_or_empty(first));
            let paths = project
                .map(|p| sv_view::project_file_paths(item, p))
                .unwrap_or_default();
            let description = if project.is_some() {
                if is_skill {
                    js_string_or_empty(item.get("description"))
                } else {
                    String::new()
                }
            } else if is_skill && t(&item["description"]) {
                js_string_or_empty(item.get("description"))
            } else {
                location.clone()
            };
            let selected = s.selected.as_deref() == item.get("id").and_then(Value::as_str);
            let project_paths = if project.is_some() {
                let shown = if paths.is_empty() { vec![location.clone()] } else { paths.clone() };
                shown
                    .iter()
                    .map(|path| format!("<span class=\"project-file-path mono\">{}</span>", esc(path)))
                    .collect::<String>()
            } else {
                String::new()
            };
            let source = item_source(item);
            let source = if source.is_empty() {
                scope_name(&js_string_or_empty(item.get("scope")))
            } else {
                source
            };
            format!(
                "<button class=\"skill-row {}\" data-action=\"select\" data-id=\"{}\" aria-pressed=\"{}\"><span class=\"row-title\">{}{}</span>{project_paths}{}<span class=\"row-meta\">{}<span>{}</span>{}{}</span></button>",
                if selected { "selected" } else { "" },
                e(&item["id"]),
                selected,
                e(&item["name"]),
                if t(&item["favorite"]) { "<span class=\"star\" aria-label=\"Favorite\">★</span>" } else { "" },
                if description.is_empty() {
                    String::new()
                } else {
                    format!(
                        "<span class=\"row-description {}\">{}</span>",
                        if is_skill { "" } else { "mono" },
                        esc(&description)
                    )
                },
                if project.is_some() {
                    format!("<span>{}</span>", if is_skill { "Skill" } else { "Instructions" })
                } else {
                    String::new()
                },
                esc(&source),
                if s.section == "plugins" {
                    format!(
                        "<span class=\"pill\">{}</span>",
                        if t(&item["appProvided"]) { "App-provided" } else { "Custom & third-party" }
                    )
                } else {
                    String::new()
                },
                if t(&item["writable"]) {
                    String::new()
                } else {
                    format!(
                        "<span class=\"pill readonly\">{}</span>",
                        if item["library"]["status"].as_str() == Some("pending") {
                            "Pending registration"
                        } else {
                            "Read-only"
                        }
                    )
                }
            )
        })
        .collect();
    ListView { count, html }
}

pub fn render_list() {
    if state::with(|s| s.project_picker_visible()) {
        render_project_picker();
        return;
    }
    if state::with(|s| s.section == "retired") {
        render_archives();
        return;
    }
    let Some(list) = by_id("library-results") else {
        return;
    };
    let view = state::with(list_view);
    text_of("#result-count", &view.count);
    list.set_inner_html(&view.html);
}

pub fn archives_html(s: &State) -> (String, String) {
    let query = s.query.to_lowercase();
    let items: Vec<&Value> = s
        .archives()
        .iter()
        .filter(|item| {
            format!(
                "{} {}",
                js_string(item.get("name")),
                js_string(item.get("originalPath"))
            )
            .to_lowercase()
            .contains(&query)
        })
        .collect();
    let count = format!(
        "{} {}",
        items.len(),
        if items.len() == 1 { "skill" } else { "skills" }
    );
    let html = if items.is_empty() {
        "<div class=\"empty\"><h2>No retired skills</h2><p>Retired personal skills can be restored here.</p></div>".to_string()
    } else {
        items
            .iter()
            .map(|item| {
                format!(
                    "<div class=\"archive-row\"><div><h3>{}</h3><p>{}</p><small>Retired on {}</small></div><button data-action=\"restore-skill\" data-id=\"{}\">Restore skill</button></div>",
                    e(&item["name"]),
                    esc(&short_path(&jstr(item, "originalPath"))),
                    esc(&date(&js_string(item.get("retiredAt")))),
                    e(&item["id"])
                )
            })
            .collect()
    };
    (count, html)
}

pub fn render_archives() {
    let Some(target) = by_id("archives") else {
        return;
    };
    let (count, html) = state::with(archives_html);
    if q("#result-count").is_some() {
        text_of("#result-count", &count);
    }
    target.set_inner_html(&html);
}

pub fn detail_selector() -> &'static str {
    if state::with(|s| s.uses_file_dialog()) {
        "#modal-detail"
    } else {
        "#detail"
    }
}

fn close_file_button(s: &State) -> String {
    let label = if s.section == "personal" {
        "Close skill"
    } else {
        "Close file"
    };
    format!(
        "<button type=\"button\" class=\"icon-button ghost close-file\" data-action=\"back\" aria-label=\"{label}\" title=\"{label}\">{}</button>",
        icon("close")
    )
}

pub fn sync_editing_layout() {
    let (modal, editing, selected) =
        state::with(|s| (s.uses_file_dialog(), s.editing, s.selected.is_some()));
    let layout = q(".layout");
    let was_editing = layout
        .as_ref()
        .is_some_and(|l| l.class_list().contains("is-editing"));
    if editing && !was_editing {
        remember_list();
    }
    if let Some(layout) = &layout {
        let _ = layout
            .class_list()
            .toggle_with_force("is-editing", !modal && editing);
    }
    if let Some(workspace) = q(".workspace") {
        let _ = workspace
            .class_list()
            .toggle_with_force("showing-detail", !modal && selected);
    }
    let _ = file_dialog()
        .class_list()
        .toggle_with_force("is-editing", modal && editing);
    if was_editing && !editing {
        restore_list();
    }
}

pub fn detail_html(s: &State) -> String {
    let modal = s.uses_file_dialog();
    let Some(detail) = &s.detail else {
        return format!(
            "<div class=\"empty\"><h2>Select {}</h2><p>Read it here, then edit when you need to.</p></div>",
            if s.section == "instructions" {
                "an instruction file"
            } else if s.section == "projects" {
                "a file"
            } else {
                "a skill"
            }
        );
    };
    let item = &detail["item"];
    let is_skill = skill_item(item);
    let registration = item["library"]["status"].as_str() == Some("pending");
    let adoption = t(&item["library"]["adoptable"]);
    let writable = t(&item["writable"]);
    let primary: Option<(&str, &str)> = if writable {
        Some(("edit", "Edit file"))
    } else if registration {
        Some(("skill-connections", "Review registration"))
    } else if adoption {
        Some(("skill-connections", "Review adoption"))
    } else if is_skill {
        Some(("copy", "Create personal copy"))
    } else {
        None
    };
    let file_path = s
        .loaded
        .as_ref()
        .and_then(|l| l.get("path").filter(|v| t(v)))
        .or_else(|| item.get("path"))
        .map(|v| js_string_or_empty(Some(v)))
        .unwrap_or_default();
    let favorite = t(&item["favorite"]);
    let title = format!(
        "<div class=\"detail-title-row{}\"><div class=\"detail-title-text\"><h2 id=\"detail-title\" tabindex=\"-1\">{}</h2><p class=\"detail-file-path mono\" title=\"{}\">{}</p></div>{}{}</div>",
        if modal { " file-dialog-title" } else { "" },
        e(&item["name"]),
        esc(&file_path),
        esc(&short_path(&file_path)),
        if is_skill && !s.editing {
            format!(
                "<button class=\"icon-button ghost\" data-action=\"favorite\" aria-label=\"{0}\" aria-pressed=\"{1}\" title=\"{0}\">{2}</button>",
                if favorite { "Remove from favorites" } else { "Add to favorites" },
                favorite,
                if favorite { "★" } else { "☆" }
            )
        } else {
            String::new()
        },
        if modal || !s.editing { close_file_button(s) } else { String::new() }
    );
    let description = js_string_or_empty(item.get("description"));
    let long_description = utf16_len(&description) > 220;
    let description_html = if is_skill && !description.is_empty() && !s.editing {
        format!(
            "<p class=\"detail-description\">{}</p>{}",
            esc(&if long_description {
                format!("{}…", utf16_prefix(&description, 220))
            } else {
                description.clone()
            }),
            if long_description {
                format!(
                    "<details class=\"description-disclosure\"><summary>Full description</summary><p>{}</p></details>",
                    esc(&description)
                )
            } else {
                String::new()
            }
        )
    } else {
        String::new()
    };
    let actions = if !s.editing {
        format!(
            "<div class=\"detail-actions\">{}{}<details class=\"more-actions\"><summary>More actions</summary><div class=\"more-action-items\"><button data-action=\"history\">View history</button>{}{}{}</div></details></div>",
            match primary {
                Some((action, label)) => format!("<button class=\"primary\" data-action=\"{action}\">{label}</button>"),
                None => String::new(),
            },
            if item["library"]["status"].as_str() == Some("registered") {
                "<button data-action=\"skill-connections\">Manage clients</button>"
            } else {
                ""
            },
            if is_skill { "<button data-action=\"similar\">Find similar skills</button>" } else { "" },
            if is_skill && (writable || adoption) { "<button data-action=\"copy\">Create personal copy</button>" } else { "" },
            if item["scope"].as_str() == Some("personal") && writable {
                "<button class=\"danger\" data-action=\"retire\">Retire skill</button>"
            } else {
                ""
            }
        )
    } else {
        String::new()
    };
    format!(
        "{}<div class=\"detail-top\">\n    {}\n    {}\n    {}\n    {}\n    {actions}\n    </div>\n    <div class=\"file-content\" id=\"file-content\" role=\"region\" aria-labelledby=\"detail-title\" tabindex=\"0\"></div>",
        if modal { title.as_str() } else { "" },
        if !modal && !s.editing {
            format!("<button class=\"mobile-back ghost\" data-action=\"back\">{}Back to list</button>", icon("back"))
        } else {
            String::new()
        },
        if modal { "" } else { title.as_str() },
        if !writable {
            format!(
                "<p class=\"field-help\">{}</p>",
                if registration { "Pending registration" } else { "Read-only" }
            )
        } else {
            String::new()
        },
        description_html
    )
}

pub fn render_detail() {
    let (modal, selected) = state::with(|s| (s.uses_file_dialog(), s.selected.is_some()));
    let fdialog = file_dialog();
    if (!modal || !selected) && fdialog.open() {
        fdialog.close();
        if let Some(modal_detail) = by_id("modal-detail") {
            modal_detail.replace_children_with_node_0();
        }
    }
    if modal && !selected {
        return;
    }
    let Some(target) = q(detail_selector()) else {
        return;
    };
    let saved = remember_focus();
    sync_editing_layout();
    if state::with(|s| s.loading) {
        let close = state::with(close_file_button);
        target.set_inner_html(&format!(
            "{}<div class=\"file-content\" aria-label=\"Loading file\"><div class=\"skeleton short\"></div><div class=\"skeleton\"></div><div class=\"skeleton tall\"></div></div>",
            if modal {
                format!("<div class=\"file-dialog-title detail-title-row\"><h2 id=\"detail-title\" tabindex=\"-1\">Loading file…</h2>{close}</div>")
            } else {
                String::new()
            }
        ));
        if modal && !fdialog.open() {
            let _ = fdialog.show_modal();
            focus_element(q("#detail-title").as_ref());
        }
        return;
    }
    let html = state::with(detail_html);
    target.set_inner_html(&html);
    if state::with(|s| s.detail.is_some()) {
        render_file_content();
        restore_focus(&saved);
    }
}

pub fn file_content_html(s: &State) -> Option<String> {
    let detail = s.detail.as_ref()?;
    match s.file_view.as_str() {
        "content" => {
            let Some(loaded) = &s.loaded else {
                return Some("<div class=\"notice\">No file content is available.</div>".to_string());
            };
            if s.editing {
                let dirty = s.dirty();
                Some(format!(
                    "<div class=\"editor-toolbar\"><div><span class=\"mono\">{0}</span><span class=\"edit-status {1}\" id=\"edit-status\">{2}</span></div><div class=\"editor-toolbar-actions\"><button data-action=\"preview-draft\">Preview</button><button data-action=\"cancel-edit\">Cancel</button><button class=\"primary\" data-action=\"review\" {3}>Review changes</button></div></div><label class=\"sr-only\" for=\"editor\">Content of {0}</label><textarea class=\"editor\" id=\"editor\" spellcheck=\"false\" autocapitalize=\"off\" autocomplete=\"off\">{4}</textarea>",
                    esc(&s.file),
                    if dirty { "dirty" } else { "" },
                    if dirty { "Unsaved changes" } else { "No changes" },
                    if dirty { "" } else { "disabled" },
                    esc(&s.draft)
                ))
            } else {
                let content = js_string_or_empty(loaded.get("content"));
                Some(format!(
                    "<article class=\"markdown\">{}</article>",
                    if is_markdown(&s.file) {
                        sv_view::markdown(&content)
                    } else {
                        format!("<pre><code>{}</code></pre>", esc(&content))
                    }
                ))
            }
        }
        "similar" => {
            let similarities = array(detail, "similarities");
            Some(format!(
                "<div class=\"auxiliary-heading\"><button class=\"ghost\" data-action=\"back-content\">{}Back to content</button><h3 id=\"detail-view-title\" tabindex=\"-1\">Similar skills</h3></div><p class=\"field-help files-help\">Local text matches for your review. Files are never merged automatically.</p>{}",
                icon("back"),
                if similarities.is_empty() {
                    "<div class=\"empty\"><h3>No close matches found</h3><p>Text matching may miss skills with the same purpose.</p></div>".to_string()
                } else {
                    similarities
                        .iter()
                        .map(|similar| {
                            format!(
                                "<div class=\"similarity\"><button class=\"ghost\" data-action=\"select-any\" data-id=\"{}\">{}</button><p>{}</p></div>",
                                e(&similar["id"]),
                                e(&similar["name"]),
                                e(&similar["reason"])
                            )
                        })
                        .collect()
                }
            ))
        }
        "history" => Some(format!(
            "<div class=\"auxiliary-heading\"><button class=\"ghost\" data-action=\"back-content\">{}Back to content</button><h3 id=\"detail-view-title\" tabindex=\"-1\">History</h3></div><p class=\"field-help files-help\">{} · Versions saved by this app.</p>{}",
            icon("back"),
            esc(&s.file),
            if s.history.is_empty() {
                "<div class=\"empty\"><h3>No saved versions yet</h3><p>Saving an edit preserves the previous version.</p></div>".to_string()
            } else {
                s.history
                    .iter()
                    .map(|revision| {
                        let length = utf16_len(&js_string_or_empty(revision.get("content")));
                        format!(
                            "<div class=\"history-row\"><div><p>{}</p><small>{} {}</small></div><button data-action=\"revision\" data-id=\"{}\">Review version</button></div>",
                            esc(&date(&js_string(revision.get("createdAt")))),
                            locale_number(length),
                            if length == 1 { "character" } else { "characters" },
                            e(&revision["id"])
                        )
                    })
                    .collect()
            }
        )),
        _ => None,
    }
}

pub fn render_file_content() {
    let Some(target) = by_id("file-content") else {
        return;
    };
    if let Some(html) = state::with(file_content_html) {
        target.set_inner_html(&html);
    }
}

pub fn show_instruction_locations(project_id: Option<String>, directory: &str) {
    let project_id = project_id.unwrap_or_else(|| state::with(|s| s.project_id.clone()));
    struct Entry {
        item: Value,
        paths: Vec<String>,
    }
    let (project, instructions) = state::with(|s| {
        (
            s.find_project(&project_id).cloned(),
            s.instructions().to_vec(),
        )
    });
    let mut global_files: Vec<Entry> = Vec::new();
    let mut project_files: Vec<Entry> = Vec::new();
    for item in instructions {
        if item["scope"].as_str() == Some("global") {
            let path = short_path(&jstr(&item, "path"));
            global_files.push(Entry {
                item,
                paths: vec![path],
            });
        } else if let Some(project) = project
            .as_ref()
            .filter(|p| state::in_project(&item, p["id"].as_str().unwrap_or("\u{0}undefined")))
        {
            let paths: Vec<String> = sv_view::project_file_paths(&item, project)
                .into_iter()
                .filter(|file| {
                    if directory.is_empty() {
                        return true;
                    }
                    let mut parts: Vec<&str> = file.split('/').collect();
                    parts.pop();
                    if parts.last() == Some(&".claude") {
                        parts.pop();
                    }
                    let parent = parts.join("/");
                    parent.is_empty()
                        || directory == parent
                        || directory.starts_with(&format!("{parent}/"))
                })
                .collect();
            if !paths.is_empty() {
                project_files.push(Entry { item, paths });
            }
        }
    }
    let section = |title: &str, mut files: Vec<Entry>| -> String {
        let body = if files.is_empty() {
            "<p class=\"field-help\">No instruction files found.</p>".to_string()
        } else {
            files.sort_by(|a, b| sv_view::collate::locale_compare(&a.paths[0], &b.paths[0], true));
            format!(
                "<ul>{}</ul>",
                files
                    .iter()
                    .map(|Entry { item, paths }| format!(
                        "<li><button type=\"button\" class=\"skill-row instruction-location\" data-dialog=\"open-instruction\" data-id=\"{}\"><span class=\"row-title\">{}{}</span>{}</button></li>",
                        e(&item["id"]),
                        e(&item["name"]),
                        if t(&item["client"]) {
                            format!("<small>{}</small>", e(&item["client"]))
                        } else {
                            String::new()
                        },
                        paths
                            .iter()
                            .map(|path| format!("<span class=\"project-file-path mono\">{}</span>", esc(path)))
                            .collect::<String>()
                    ))
                    .collect::<String>()
            )
        };
        format!(
            "<section class=\"instruction-location-group\"><h3>{}</h3>{body}</section>",
            esc(title)
        )
    };
    let project_title = if directory == "." {
        "Project instructions at the root".to_string()
    } else if !directory.is_empty() {
        format!("Project instructions for {directory}")
    } else {
        "Project instructions".to_string()
    };
    let selected_id = project.as_ref().map(|p| jstr(p, "id"));
    let options: String = state::with(|s| {
        s.projects()
            .iter()
            .map(|p| {
                format!(
                    "<option value=\"{}\" {}>{}</option>",
                    e(&p["id"]),
                    if Some(jstr(p, "id")) == selected_id && project.is_some() {
                        "selected"
                    } else {
                        ""
                    },
                    e(&p["name"])
                )
            })
            .collect()
    });
    let form = if options.is_empty() {
        String::new()
    } else {
        format!(
            "<form id=\"instruction-folder-form\" class=\"instruction-folder-form\"><div><label for=\"instruction-locations-project\">Project</label><select id=\"instruction-locations-project\" name=\"projectId\"><option value=\"\">Global only</option>{options}</select></div>{}</form>",
            if project.is_some() {
                format!(
                    "<div><label for=\"map-directory\">Project folder</label><input id=\"map-directory\" name=\"folder\" value=\"{}\" placeholder=\"All folders\" aria-describedby=\"instruction-folder-help\" autocomplete=\"off\"></div><button type=\"submit\">Show instructions</button>{}<p id=\"instruction-folder-help\" class=\"field-help\">Enter a relative path to include instructions in that folder and its parent folders. Use <code>.</code> for the project root.</p>",
                    esc(directory),
                    if directory.is_empty() { "" } else { "<button type=\"submit\" name=\"reset\">Show all</button>" }
                )
            } else {
                String::new()
            }
        )
    };
    let project_section = if project.is_some() {
        section(&project_title, project_files)
    } else {
        String::new()
    };
    open_dialog(
        "Instruction locations",
        &format!(
            "<div class=\"instruction-locations\">\n    <p class=\"field-help\">The app found these files on disk. Your client determines which files it loads.</p>\n    {form}\n    {project_section}\n    {}\n  </div>",
            section("Global instructions", global_files)
        ),
        "<button data-dialog=\"close\">Close</button>",
        DialogOpts::wide(),
    );
}

pub async fn refresh(preserve: bool) -> Res<()> {
    apply_overview(api("overview", None).await?, preserve);
    Ok(())
}

pub fn apply_overview(data: Value, preserve: bool) {
    state::update(|s| s.data = data);
    if !preserve {
        reset_detail();
    }
    let missing = state::with(|s| {
        s.selected.as_ref().is_some_and(|id| {
            !s.all_files()
                .any(|item| item["id"].as_str() == Some(id.as_str()))
        })
    });
    if missing {
        reset_detail();
    }
    render();
}

pub fn reset_detail() {
    state::update(|s| {
        s.request += 1;
        s.selected = None;
        s.detail = None;
        s.loaded = None;
        s.file = String::new();
        s.draft = String::new();
        s.editing = false;
        s.file_view = "content".to_string();
        s.loading = false;
    });
}

pub fn focus_row(id: &str) -> bool {
    let rows = qa(".skill-row");
    let tree_key = state::with(|s| s.tree_key.clone());
    let row = rows
        .iter()
        .find(|row| {
            dataset(row, "id").as_deref() == Some(id)
                && dataset(row, "tree-key").is_some()
                && dataset(row, "tree-key") == tree_key
        })
        .or_else(|| {
            rows.iter()
                .find(|row| dataset(row, "id").as_deref() == Some(id))
        })
        .cloned();
    restore_list();
    focus_element(row.as_ref())
}

fn scroll_window(top: f64) {
    let options = web_sys::ScrollToOptions::new();
    options.set_top(top);
    options.set_behavior(web_sys::ScrollBehavior::Instant);
    window().scroll_to_with_scroll_to_options(&options);
}

pub fn close_detail() {
    if !can_leave() {
        return;
    }
    let id = state::with(|s| s.selected.clone());
    reset_detail();
    render();
    let focused = id.as_deref().is_some_and(focus_row);
    if !focused {
        let fallback = q("#search").or_else(|| q("#section-title"));
        focus_element(fallback.as_ref());
    }
    if matches_media("(max-width: 900px)") {
        scroll_window(state::with(|s| s.list_window_scroll));
    }
}

pub async fn select_item(id: &str, any: bool) {
    if !can_leave() {
        return;
    }
    remember_list();
    if state::with(|s| s.selected.is_none()) {
        let y = window().scroll_y().unwrap_or(0.0);
        state::update(|s| s.list_window_scroll = y);
    }
    if any {
        state::update(|s| {
            let found = s
                .all_files()
                .find(|entry| entry["id"].as_str() == Some(id))
                .cloned();
            if let Some(item) = found {
                s.section = if !skill_item(&item) {
                    "instructions"
                } else if item["scope"].as_str() == Some("personal") {
                    "personal"
                } else if item["scope"].as_str() == Some("project") {
                    "projects"
                } else {
                    "plugins"
                }
                .to_string();
                s.filter = "all".to_string();
                s.query = String::new();
                s.source = String::new();
                s.category = String::new();
                s.tag = String::new();
                s.project_id = if t(&item["projectId"]) {
                    js_string_or_empty(item.get("projectId"))
                } else {
                    String::new()
                };
            }
        });
    }
    reset_detail();
    let request = state::update(|s| {
        s.selected = Some(id.to_string());
        s.loading = true;
        s.request += 1;
        s.request
    });
    render();
    let outcome: Res<bool> = async {
        let detail = api(&format!("detail?id={}", encode(id)), None).await?;
        if request != state::with(|s| s.request) {
            return Ok(false);
        }
        let files = array(&detail, "files").to_vec();
        let name = jstr(&detail["item"], "name");
        let file = files
            .iter()
            .find(|f| f["path"].as_str() == Some("SKILL.md"))
            .or_else(|| {
                files
                    .iter()
                    .find(|f| f["path"].as_str() == Some(name.as_str()))
            })
            .or_else(|| files.first())
            .cloned();
        state::update(|s| s.detail = Some(detail.clone()));
        if let Some(file) = file {
            let path = jstr(&file, "path");
            let loaded = api(
                &format!("file?id={}&file={}", encode(id), encode(&path)),
                None,
            )
            .await?;
            if request != state::with(|s| s.request) {
                return Ok(false);
            }
            state::update(|s| {
                s.file = path;
                s.draft = js_string_or_empty(loaded.get("content"));
                s.loaded = Some(loaded);
            });
        }
        state::update(|s| s.loading = false);
        render();
        let fdialog = file_dialog();
        if !fdialog.open() {
            transition_region(detail_selector());
        }
        announce(&format!("Opened {}", jstr(&detail["item"], "name")));
        if fdialog.open() {
            let dlg: Element = fdialog.unchecked_into();
            focus_element(q_in(&dlg, "#detail-title").as_ref());
        } else if matches_media("(max-width: 900px)") {
            scroll_window(0.0);
            focus_element(q("#detail-title").as_ref());
        } else {
            focus_row(id);
        }
        Ok(true)
    }
    .await;
    if let Err(error) = outcome {
        if request != state::with(|s| s.request) {
            return;
        }
        if file_dialog().open() {
            close_detail();
        } else {
            state::update(|s| s.loading = false);
            render();
        }
        notify(&error.message, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> State {
        State {
            data: json!({
                "skills": [
                    {"id": "a", "name": "alpha <x>", "description": "First", "scope": "personal", "source": "Library", "writable": true, "favorite": true, "locations": ["/Users/me/.agents/skills/alpha/SKILL.md"]},
                    {"id": "b", "name": "beta", "description": "Second", "scope": "personal", "source": "Library", "writable": false, "library": {"status": "pending"}}
                ],
                "instructions": [],
                "projects": [{"id": "p", "name": "repo", "path": "/Users/me/repo"}],
                "archives": [],
                "warnings": []
            }),
            ..State::default()
        }
    }

    #[test]
    fn app_html_marks_the_active_section_and_escapes_text() {
        let mut state = sample();
        let html = app_html(&state);
        assert!(html.contains("data-section=\"personal\" aria-current=\"page\""));
        assert!(html.contains("<h1 id=\"section-title\" tabindex=\"-1\">My skills</h1>"));
        assert!(html.contains("data-action=\"new-skill\""));
        assert!(!html.contains("id=\"project-picker\""));
        state.section = "projects".to_string();
        let html = app_html(&state);
        assert!(html.contains("id=\"project-picker\""));
        assert!(html.contains("data-action=\"add-project\""));
        assert!(!html.contains("data-action=\"refresh\""));
    }

    #[test]
    fn personal_list_rows_show_favorites_and_read_only_pills() {
        let view = list_view(&sample());
        assert_eq!(view.count, "2 skills");
        assert!(view
            .html
            .contains("alpha &lt;x&gt;<span class=\"star\" aria-label=\"Favorite\">★</span>"));
        assert!(view
            .html
            .contains("<span class=\"pill readonly\">Pending registration</span>"));
        assert!(view
            .html
            .contains("<span class=\"row-description \">First</span>"));
    }

    #[test]
    fn project_picker_lists_projects_with_shortened_paths() {
        let html = project_picker_html(&sample());
        assert!(html.contains("data-action=\"open-project\" data-id=\"p\""));
        assert!(html.contains("~/repo"));
        let empty = project_picker_html(&State::default());
        assert!(empty.contains("Add your first project"));
    }

    #[test]
    fn filters_include_tree_controls_only_for_hierarchy_sections() {
        let mut state = sample();
        assert!(!filters_html(&state).contains("File view"));
        state.section = "instructions".to_string();
        let html = filters_html(&state);
        assert!(html.contains("aria-label=\"File view\""));
        assert!(html.contains("All projects and global"));
        assert!(!html.contains("category-filter"));
        state.view = "list".to_string();
        assert!(!filters_html(&state).contains("Tree expansion"));
    }

    #[test]
    fn empty_detail_prompts_per_section() {
        let mut state = sample();
        assert!(detail_html(&state).contains("Select a skill"));
        state.section = "instructions".to_string();
        assert!(detail_html(&state).contains("Select an instruction file"));
    }

    #[test]
    fn file_content_renders_editor_state_and_markdown() {
        let mut state = sample();
        state.detail = Some(json!({"item": {"id": "a", "name": "alpha"}}));
        state.loaded = Some(json!({"content": "# Hi", "path": "/x/SKILL.md"}));
        state.file = "SKILL.md".to_string();
        assert_eq!(
            file_content_html(&state).unwrap(),
            "<article class=\"markdown\"><h1>Hi</h1></article>"
        );
        state.editing = true;
        state.draft = "# Hi".to_string();
        assert!(file_content_html(&state)
            .unwrap()
            .contains("data-action=\"review\" disabled"));
        state.draft = "changed".to_string();
        assert!(file_content_html(&state)
            .unwrap()
            .contains("edit-status dirty"));
    }
}
