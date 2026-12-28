#![allow(clippy::result_large_err)]

use crate::filesystem::{
    basename, digest, dirname, identifier, ignored, inside, io_fail, join, read_text, realpath,
};
use crate::plugin_location::plugin_location;
use crate::source_roots::SourceRoot;
use icu_collator::options::CollatorOptions;
use icu_collator::{Collator, CollatorBorrowed, CollatorPreferences};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use sv_app::ports::{Discovery, PersonalLibraryPort, Progress, ScanContext};
use sv_domain::skills::{frontmatter, source_access, truthy, SourceAccessInput};
use sv_domain::{Fail, Outcome};

const INSTRUCTION_NAMES: [&str; 4] = [
    "AGENTS.md",
    "AGENTS.override.md",
    "CLAUDE.md",
    "CLAUDE.local.md",
];

pub fn locale_compare(left: &str, right: &str) -> Ordering {
    static CELL: OnceLock<Option<CollatorBorrowed<'static>>> = OnceLock::new();
    let collator = CELL.get_or_init(|| {
        Collator::try_new(CollatorPreferences::default(), CollatorOptions::default()).ok()
    });
    match collator {
        Some(collator) => collator.compare(left, right),
        None => left.cmp(right),
    }
}

pub fn describe_error(code: &str) -> &'static str {
    match code {
        "ENOENT" => "no such file or directory",
        "EACCES" => "permission denied",
        "EPERM" => "operation not permitted",
        "EEXIST" => "file already exists",
        "ENOTDIR" => "not a directory",
        "EISDIR" => "illegal operation on a directory",
        "ELOOP" => "too many symbolic links encountered",
        "ENOTEMPTY" => "directory not empty",
        "EXDEV" => "cross-device link not permitted",
        "ENAMETOOLONG" => "name too long",
        "EBUSY" => "resource busy or locked",
        "EINVAL" => "invalid argument",
        _ => "i/o error",
    }
}

pub fn system_fail(error: io::Error, syscall: &str, path: &str) -> Fail {
    let mut fail = io_fail(error);
    let code = fail.code.clone().unwrap_or_default();
    fail.message = format!("{code}: {}, {syscall} '{path}'", describe_error(&code));
    fail
}

pub fn read_directory(path: &str) -> Outcome<Vec<(String, fs::FileType)>> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(path).map_err(|error| system_fail(error, "scandir", path))? {
        let entry = entry.map_err(|error| system_fail(error, "scandir", path))?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        entries.push((name, kind));
    }
    entries.sort_by(|left, right| left.0.as_bytes().cmp(right.0.as_bytes()));
    Ok(entries)
}

struct Source {
    source: Value,
    scope: String,
    writable: bool,
    project_id: Option<Value>,
    root: Option<String>,
}

struct Ancestors {
    real: String,
    parent: Option<Arc<Ancestors>>,
}

impl Ancestors {
    fn contains(chain: &Option<Arc<Ancestors>>, real: &str) -> bool {
        let mut cursor = chain.as_ref();
        while let Some(node) = cursor {
            if node.real == real {
                return true;
            }
            cursor = node.parent.as_ref();
        }
        false
    }
}

struct Pending {
    directory: String,
    real: String,
    ancestors: Option<Arc<Ancestors>>,
    skills: bool,
}

pub struct FileDiscovery {
    home_dir: String,
    data_dir: String,
    roots: Vec<SourceRoot>,
    personal: Option<Arc<dyn PersonalLibraryPort>>,
}

pub fn create_discovery(
    home_dir: &str,
    data_dir: &str,
    roots: Vec<SourceRoot>,
    personal: Option<Arc<dyn PersonalLibraryPort>>,
) -> FileDiscovery {
    FileDiscovery {
        home_dir: home_dir.into(),
        data_dir: data_dir.into(),
        roots,
        personal,
    }
}

fn import_regex() -> &'static Regex {
    static CELL: OnceLock<Regex> = OnceLock::new();
    CELL.get_or_init(|| {
        Regex::new(&format!(
            r"(?:\A|[{ws}])@([^{ws}`]+\.md)",
            ws = r"\t\n\x0B\x0C\r \u{00a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}"
        ))
        .expect("imports")
    })
}

struct Scan<'a> {
    discovery: &'a FileDiscovery,
    state: &'a Value,
    library: Option<ScanContext>,
    progress: Option<Progress<'a>>,
    last: Option<Instant>,
    found: Vec<Value>,
    index: HashMap<String, usize>,
    warnings: Vec<String>,
}

fn text_of(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

impl Scan<'_> {
    fn publish(&mut self, force: bool) {
        let Some(progress) = self.progress else {
            return;
        };
        if force
            || self
                .last
                .is_none_or(|last| last.elapsed() > Duration::from_millis(150))
        {
            self.last = Some(Instant::now());
            progress(self.snapshot());
        }
    }

    fn snapshot(&self) -> Value {
        let mut skills: Vec<&Value> = Vec::new();
        let mut instructions: Vec<&Value> = Vec::new();
        for item in &self.found {
            match item.get("kind").and_then(Value::as_str) {
                Some("skill") => skills.push(item),
                _ => instructions.push(item),
            }
        }
        skills
            .sort_by(|left, right| locale_compare(&text_of(left, "name"), &text_of(right, "name")));
        instructions
            .sort_by(|left, right| locale_compare(&text_of(left, "path"), &text_of(right, "path")));
        let mut seen = HashSet::new();
        let warnings: Vec<Value> = self
            .warnings
            .iter()
            .filter(|warning| seen.insert(warning.as_str()))
            .map(|warning| Value::String(warning.clone()))
            .collect();
        json!({
            "skills": skills,
            "instructions": instructions,
            "projects": self.state.get("projects").cloned().unwrap_or(Value::Null),
            "archives": sv_app::catalog::public_archives(self.state),
            "warnings": warnings
        })
    }

    fn add(&mut self, file: &str, source: &Source, kind: &str) {
        if let Err(error) = self.try_add(file, source, kind) {
            if !error.is_code("ENOENT") {
                self.warnings
                    .push(format!("Could not read {file}: {}", error.message));
            }
        }
    }

    fn try_add(&mut self, file: &str, source: &Source, kind: &str) -> Outcome<()> {
        let home_dir = self.discovery.home_dir.clone();
        if kind == "skill"
            && fs::symlink_metadata(file)
                .map_err(|error| system_fail(error, "lstat", file))?
                .file_type()
                .is_symlink()
        {
            self.warnings.push(format!(
                "Skipped an individually linked SKILL.md; link the entire folder to preserve its boundaries: {file}"
            ));
            return Ok(());
        }
        let real = fs::canonicalize(file)
            .map_err(|error| system_fail(error, "realpath", file))
            .and_then(|path| crate::filesystem::utf8(&path))?;
        let canonical = if kind == "skill" {
            self.library
                .as_ref()
                .and_then(|library| library.entries.get(&real))
                .cloned()
        } else {
            None
        };
        if canonical.is_none() && !inside(&home_dir, &real) && source.scope != "project" {
            self.warnings
                .push(format!("Skipped a link outside your home folder: {file}"));
            return Ok(());
        }
        let mut id = match canonical.as_ref().and_then(|entry| entry.get("id")) {
            Some(Value::String(value)) if !value.is_empty() => value.clone(),
            _ => identifier(&real),
        };
        if canonical.is_none() {
            if let Some(library) = &self.library {
                if library.reserved_ids.contains(&id) {
                    let mut salt = 0;
                    loop {
                        id = identifier(format!("original\0{salt}\0{real}"));
                        salt += 1;
                        if !library.reserved_ids.contains(&id) {
                            break;
                        }
                    }
                }
            }
        }
        let mut occurrence = Map::new();
        occurrence.insert("path".into(), json!(file));
        occurrence.insert("scope".into(), json!(source.scope));
        if let Some(project) = &source.project_id {
            occurrence.insert("projectId".into(), project.clone());
        }
        let shared = self.index.get(&real).copied();
        let known_personal = shared.is_some_and(|position| {
            matches!(
                self.found[position].get("scope").and_then(Value::as_str),
                Some("personal" | "global")
            )
        });
        let within_project = source.scope != "project"
            || source
                .root
                .as_deref()
                .is_some_and(|root| inside(root, &real));
        let access = source_access(&SourceAccessInput {
            file,
            real: &real,
            scope: &source.scope,
            writable: source.writable,
            within_project,
            known_personal,
        });
        if access.external {
            self.warnings
                .push(format!("Read-only external link: {file}"));
        }
        let scope = access.scope.clone();
        let configured = self
            .library
            .as_ref()
            .is_some_and(|library| library.configured);
        let native = kind == "skill"
            && canonical.is_none()
            && configured
            && (source.scope == "personal"
                || self.library.as_ref().is_some_and(|library| {
                    library.old_roots.iter().any(|root| inside(root, &real))
                }));
        let writable = match &canonical {
            Some(entry) => {
                entry.get("status").and_then(Value::as_str) == Some("registered")
                    && scope == "personal"
            }
            None => access.writable && !native,
        };
        if let Some(position) = shared {
            let item = self.found[position]
                .as_object_mut()
                .ok_or_else(|| Fail::new("The local data format is invalid.", 500))?;
            if let Some(Value::Array(locations)) = item.get_mut("locations") {
                if !locations.iter().any(|value| value.as_str() == Some(file)) {
                    locations.push(json!(file));
                }
            }
            let project = source.project_id.clone();
            if let Some(Value::Array(found)) = item.get_mut("discoveredAt") {
                if !found.iter().any(|value| {
                    value.get("path").and_then(Value::as_str) == Some(file)
                        && value.get("projectId") == project.as_ref()
                }) {
                    found.push(Value::Object(occurrence));
                }
            }
            if let Some(project) = &source.project_id {
                let mut ids: Vec<Value> = item
                    .get("projectIds")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if !ids.contains(project) {
                    ids.push(project.clone());
                }
                item.insert("projectIds".into(), Value::Array(ids));
            }
            let canonical_missing = canonical.is_none();
            if !writable && (canonical_missing || matches!(scope.as_str(), "plugin" | "system")) {
                item.insert("writable".into(), Value::Bool(false));
                if matches!(scope.as_str(), "plugin" | "system") {
                    item.insert("scope".into(), json!(scope));
                    item.shift_remove("library");
                }
            }
            self.publish(false);
            return Ok(());
        }
        let content = read_text(&real)?;
        let plugin = plugin_location(&real, &self.discovery.roots);
        let mut item = Map::new();
        if let Some(plugin) = &plugin {
            item.insert("plugin".into(), plugin.clone());
        }
        let app_provided = plugin
            .as_ref()
            .and_then(|value| value.get("appProvided"))
            .and_then(Value::as_bool)
            == Some(true)
            || inside(&join(&[&home_dir, ".codex/skills/.system"]), &real);
        item.insert("appProvided".into(), json!(app_provided));
        item.insert("id".into(), json!(id));
        item.insert("name".into(), json!(basename(&real)));
        item.insert("path".into(), json!(real));
        item.insert("source".into(), source.source.clone());
        item.insert("scope".into(), json!(scope));
        if let Some(project) = &source.project_id {
            item.insert("projectId".into(), project.clone());
        }
        item.insert(
            "projectIds".into(),
            match &source.project_id {
                Some(project) => json!([project]),
                None => json!([]),
            },
        );
        item.insert("writable".into(), json!(writable));
        item.insert("locations".into(), json!([file]));
        item.insert("discoveredAt".into(), json!([Value::Object(occurrence)]));
        item.insert("kind".into(), json!(kind));
        if let Some(entry) = &canonical {
            item.insert(
                "library".into(),
                json!({"status": entry.get("status"), "selection": entry.get("selection")}),
            );
        } else if native && scope == "personal" {
            let adoptable = self
                .discovery
                .personal
                .as_ref()
                .is_some_and(|port| port.native_root(&dirname(&real)));
            item.insert(
                "library".into(),
                json!({"status": "native", "adoptable": adoptable}),
            );
        }
        if kind == "skill" {
            let parsed = frontmatter(&content, &basename(&dirname(&real)));
            for (key, value) in parsed.as_object().into_iter().flatten() {
                item.insert(key.clone(), value.clone());
            }
            item.insert("content".into(), json!(content));
            item.insert("hash".into(), json!(digest(&content)));
            item.insert("category".into(), json!(""));
            item.insert("tags".into(), json!([]));
            item.insert("favorite".into(), json!(false));
            if let Some(extra) = self
                .state
                .get("metadata")
                .and_then(|metadata| metadata.get(&id))
                .filter(|value| truthy(value))
                .and_then(Value::as_object)
            {
                for (key, value) in extra {
                    item.insert(key.clone(), value.clone());
                }
            }
        } else {
            let name = basename(file);
            item.insert(
                "client".into(),
                json!(if name.contains("CLAUDE") {
                    "claude"
                } else {
                    "codex"
                }),
            );
            let imports: Vec<Value> = import_regex()
                .captures_iter(&content)
                .filter_map(|found| found.get(1).map(|item| json!(item.as_str())))
                .collect();
            item.insert("imports".into(), Value::Array(imports));
        }
        self.index.insert(real, self.found.len());
        self.found.push(Value::Object(item));
        self.publish(false);
        Ok(())
    }

    fn walk(&mut self, directory: &str, source: &Source, project_mode: bool) {
        let root_real = match fs::canonicalize(directory) {
            Ok(path) => match crate::filesystem::utf8(&path) {
                Ok(path) => path,
                Err(_) => {
                    self.warnings.push(format!("Could not scan {directory}."));
                    return;
                }
            },
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    self.warnings.push(format!("Could not scan {directory}."));
                }
                return;
            }
        };
        let data_dir = self.discovery.data_dir.clone();
        let mut pending = vec![Pending {
            directory: directory.to_string(),
            real: root_real,
            ancestors: None,
            skills: !project_mode,
        }];
        while let Some(current) = pending.pop() {
            if Ancestors::contains(&current.ancestors, &current.real)
                || inside(&data_dir, &current.real)
            {
                continue;
            }
            let ancestors = Some(Arc::new(Ancestors {
                real: current.real.clone(),
                parent: current.ancestors.clone(),
            }));
            let Ok(entries) = read_directory(&current.directory) else {
                self.warnings
                    .push(format!("Could not scan {}.", current.directory));
                continue;
            };
            for (name, kind) in entries {
                if ignored(&name) || (project_mode && name == "target") {
                    continue;
                }
                let target = join(&[&current.directory, &name]);
                if name == "SKILL.md" {
                    self.add(&target, source, "skill");
                }
                if project_mode && INSTRUCTION_NAMES.contains(&name.as_str()) {
                    self.add(&target, source, "instruction");
                }
                let skills = current.skills || name.to_lowercase() == "skills";
                if kind.is_dir() {
                    pending.push(Pending {
                        directory: target,
                        real: join(&[&current.real, &name]),
                        ancestors: ancestors.clone(),
                        skills,
                    });
                } else if kind.is_symlink() && skills {
                    match fs::metadata(&target) {
                        Ok(stat) if stat.is_dir() => match realpath(&target) {
                            Ok(real) => pending.push(Pending {
                                directory: target,
                                real,
                                ancestors: ancestors.clone(),
                                skills,
                            }),
                            Err(error) => {
                                if !error.is_code("ENOENT") {
                                    self.warnings.push(format!("Could not scan {target}."));
                                }
                            }
                        },
                        Ok(_) => {}
                        Err(error) => {
                            if error.kind() != io::ErrorKind::NotFound {
                                self.warnings.push(format!("Could not scan {target}."));
                            }
                        }
                    }
                }
            }
        }
    }

    fn run(&mut self) -> Value {
        if let Some(root) = self
            .library
            .as_ref()
            .and_then(|library| library.root.clone())
        {
            let source = Source {
                source: json!("Library"),
                scope: "personal".into(),
                writable: true,
                project_id: None,
                root: Some(root),
            };
            let files: Vec<String> = self
                .library
                .as_ref()
                .map(|library| library.entries.keys().cloned().collect())
                .unwrap_or_default();
            for file in files {
                self.add(&file, &source, "skill");
            }
            self.publish(true);
        }
        let roots = self.discovery.roots.clone();
        for root in &roots {
            let source = Source {
                source: json!(root.source),
                scope: root.scope.clone(),
                writable: root.writable,
                project_id: None,
                root: None,
            };
            self.walk(&root.path, &source, false);
            self.publish(true);
        }
        let home_dir = self.discovery.home_dir.clone();
        for filename in [
            ".codex/AGENTS.md",
            ".codex/AGENTS.override.md",
            ".claude/CLAUDE.md",
        ] {
            let source = Source {
                source: json!("Global"),
                scope: "global".into(),
                writable: true,
                project_id: None,
                root: None,
            };
            self.add(&join(&[&home_dir, filename]), &source, "instruction");
        }
        let projects: Vec<Value> = self
            .state
            .get("projects")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for project in &projects {
            let path = text_of(project, "path");
            let source = Source {
                source: project.get("name").cloned().unwrap_or(Value::Null),
                scope: "project".into(),
                writable: true,
                project_id: project.get("id").cloned(),
                root: Some(path.clone()),
            };
            self.walk(&path, &source, true);
            self.publish(true);
        }
        self.publish(true);
        self.snapshot()
    }
}

impl Discovery for FileDiscovery {
    fn scan(&self, state: &Value, progress: Option<Progress>) -> Outcome<Value> {
        let library = match &self.personal {
            Some(port) => Some(port.scan_context(state.get("personalLibrary"))?),
            None => None,
        };
        let mut scan = Scan {
            discovery: self,
            state,
            library,
            progress,
            last: None,
            found: Vec::new(),
            index: HashMap::new(),
            warnings: Vec::new(),
        };
        if let Some(warning) = scan
            .library
            .as_ref()
            .and_then(|library| library.warning.clone())
        {
            scan.warnings.push(warning);
        }
        Ok(scan.run())
    }
}
