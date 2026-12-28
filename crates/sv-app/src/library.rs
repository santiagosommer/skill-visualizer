#![allow(clippy::result_large_err)]

use crate::api::LibraryApi;
use crate::catalog::{merged, Catalog};
use crate::personal::{PersonalInstall, PersonalWorkflows};
use crate::ports::{
    Context, Discovery, InstallRequest, LocalData, PersonalLibraryPort, Rewrite, Workspace,
};
use serde_json::{json, Map, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use sv_domain::skills::{
    copy_content, js_trim, similarities, skill_content, truthy, updated_metadata, validate_content,
    validate_destination, validate_text,
};
use sv_domain::{Fail, Outcome};

pub type IdFn = Arc<dyn Fn() -> String + Send + Sync>;

#[derive(Clone)]
pub struct LibraryPorts {
    pub discovery: Arc<dyn Discovery>,
    pub workspace: Arc<dyn Workspace>,
    pub local_data: Arc<dyn LocalData>,
    pub personal_library: Option<Arc<dyn PersonalLibraryPort>>,
    pub new_id: IdFn,
    pub now: IdFn,
}

struct Core {
    discovery: Arc<dyn Discovery>,
    local_data: Arc<dyn LocalData>,
    new_id: IdFn,
    now: IdFn,
    state: Mutex<Value>,
    snapshot: Mutex<Option<Arc<Value>>>,
    version: AtomicU64,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

impl Core {
    fn state(&self) -> Value {
        locked(&self.state).clone()
    }

    fn commit(&self, next: Value) -> Outcome<()> {
        self.local_data.save_state(&next)?;
        *locked(&self.state) = next;
        Ok(())
    }

    fn overview_snapshot(&self) -> Outcome<Arc<Value>> {
        let version = self.version.load(Ordering::SeqCst);
        let snapshot = Arc::new(self.discovery.scan(&self.state(), None)?);
        if version == self.version.load(Ordering::SeqCst) {
            *locked(&self.snapshot) = Some(Arc::clone(&snapshot));
        }
        Ok(snapshot)
    }

    fn publish(&self, snapshot: &Value, complete: bool) {
        let mut slot = locked(&self.snapshot);
        match slot.as_ref() {
            Some(current) if !complete => {
                let next = merged(current, snapshot);
                *slot = Some(Arc::new(next));
            }
            _ => *slot = Some(Arc::new(snapshot.clone())),
        }
    }
}

impl Context for Core {
    fn state(&self) -> Value {
        Core::state(self)
    }

    fn commit_state(&self, next: Value) -> Outcome<()> {
        self.commit(next)
    }

    fn overview(&self) -> Outcome<Value> {
        self.overview_snapshot().map(|snapshot| (*snapshot).clone())
    }

    fn new_id(&self) -> String {
        (self.new_id)()
    }

    fn now(&self) -> String {
        (self.now)()
    }
}

pub struct Library {
    core: Arc<Core>,
    workspace: Arc<dyn Workspace>,
    local_data: Arc<dyn LocalData>,
    personal_port: Option<Arc<dyn PersonalLibraryPort>>,
    personal: Option<PersonalWorkflows>,
    write_queue: Mutex<()>,
    progressive: Catalog,
}

fn object() -> Map<String, Value> {
    Map::new()
}

fn text(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str)
}

fn unexpected() -> Fail {
    Fail::new(
        "Could not complete the operation. Check permissions and try again.",
        500,
    )
}

fn items_of(snapshot: &Value) -> impl Iterator<Item = &Value> {
    ["skills", "instructions"].into_iter().flat_map(|key| {
        snapshot
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    })
}

fn with_key(mut base: Value, key: &str, value: Value) -> Value {
    if let Some(map) = base.as_object_mut() {
        map.insert(key.into(), value);
    }
    base
}

fn file_name(value: Option<&Value>) -> Outcome<&str> {
    text(value).ok_or_else(|| Fail::bad("Invalid file path."))
}

fn explicit_client(target: &str) -> Value {
    json!({"mode": "explicit", "clients": [target]})
}

fn selected_clients(selection: Option<&Value>, target: &str) -> Option<Value> {
    match selection {
        Some(value) if !value.is_null() => Some(value.clone()),
        _ if target == "shared" => None,
        _ => Some(explicit_client(target)),
    }
}

fn target_of(payload: &Value) -> Value {
    payload
        .get("target")
        .cloned()
        .unwrap_or_else(|| Value::String("shared".into()))
}

impl Library {
    pub fn new(ports: LibraryPorts) -> Outcome<Arc<Library>> {
        let mut state = ports.local_data.load_state()?;
        if let Some(port) = &ports.personal_library {
            let local_data = Arc::clone(&ports.local_data);
            port.recover(&mut || {
                Ok(local_data
                    .load_state()?
                    .get("libraryOperation")
                    .and_then(Value::as_str)
                    .map(str::to_string))
            })?;
            state = ports.local_data.load_state()?;
        }
        let core = Arc::new(Core {
            discovery: Arc::clone(&ports.discovery),
            local_data: Arc::clone(&ports.local_data),
            new_id: Arc::clone(&ports.new_id),
            now: Arc::clone(&ports.now),
            state: Mutex::new(state),
            snapshot: Mutex::new(None),
            version: AtomicU64::new(0),
        });
        let personal = ports.personal_library.as_ref().map(|port| {
            PersonalWorkflows::new(Arc::clone(port), Arc::clone(&core) as Arc<dyn Context>)
        });
        let scan_core = Arc::clone(&core);
        let state_core = Arc::clone(&core);
        let version_core = Arc::clone(&core);
        let publish_core = Arc::clone(&core);
        let progressive = Catalog::new(
            Arc::new(move |state, progress| scan_core.discovery.scan(state, progress)),
            Arc::new(move || state_core.state()),
            Arc::new(move || version_core.version.load(Ordering::SeqCst)),
            Arc::new(move |snapshot, complete| publish_core.publish(snapshot, complete)),
        );
        Ok(Arc::new(Library {
            core,
            workspace: ports.workspace,
            local_data: ports.local_data,
            personal_port: ports.personal_library,
            personal,
            write_queue: Mutex::new(()),
            progressive,
        }))
    }

    fn serial<F>(&self, operation: F) -> Outcome<Value>
    where
        F: FnOnce() -> Outcome<Value>,
    {
        let _turn = locked(&self.write_queue);
        self.core.version.fetch_add(1, Ordering::SeqCst);
        let mut operation = Some(operation);
        let result = match &self.personal_port {
            None => operation.take().map_or_else(|| Err(unexpected()), |run| run()),
            Some(port) => port.guard(&mut || {
                let durable = self.local_data.load_stored_state()?;
                let state = self.core.state();
                let changed = match &durable {
                    None => state.get("personalLibrary").is_some_and(truthy),
                    Some(stored) => {
                        serde_json::to_string(stored).ok() != serde_json::to_string(&state).ok()
                    }
                };
                if changed {
                    return Err(Fail::coded(
                        "App data changed in another process. Restart this app to load the current settings.",
                        409,
                        "STALE_DEVICE_STATE",
                    ));
                }
                operation.take().map_or_else(|| Err(unexpected()), |run| run())
            }),
        };
        self.core.version.fetch_add(1, Ordering::SeqCst);
        *locked(&self.core.snapshot) = None;
        result
    }

    fn lookup(
        &self,
        id: Option<&Value>,
        writable: bool,
        refresh: bool,
    ) -> Outcome<(Value, Arc<Value>)> {
        let Some(id) = text(id) else {
            return Err(Fail::bad("Invalid identifier."));
        };
        let cached = if refresh {
            None
        } else {
            locked(&self.core.snapshot).clone()
        };
        let snapshot = match cached {
            Some(snapshot) => snapshot,
            None => self.core.overview_snapshot()?,
        };
        let item = items_of(&snapshot)
            .find(|value| text(value.get("id")) == Some(id))
            .cloned()
            .ok_or_else(|| {
                Fail::new("The file is no longer available. Refresh the library.", 404)
            })?;
        if writable && !item.get("writable").is_some_and(truthy) {
            return Err(Fail::new(
                "This source is read-only. Create a personal copy.",
                403,
            ));
        }
        Ok((item, snapshot))
    }

    fn lookup_id(&self, id: Option<&str>, refresh: bool) -> Outcome<(Value, Arc<Value>)> {
        let value = id.map(|text| Value::String(text.into()));
        self.lookup(value.as_ref(), false, refresh)
    }

    fn save_inner(&self, payload: &Value) -> Outcome<Value> {
        validate_content(payload.get("content"))?;
        let (item, _) = self.lookup(payload.get("id"), true, true)?;
        let id = text(payload.get("id")).unwrap_or_default();
        let file = file_name(payload.get("file"))?;
        let current = self.workspace.read_file(&item, file)?;
        if payload.get("version") != current.get("version") {
            return Err(Fail::coded(
                "The file changed outside this window. Review the current version before saving.",
                409,
                "CONFLICT",
            )
            .with_current(current));
        }
        let content = text(payload.get("content")).unwrap_or_default();
        if Some(content) == text(current.get("content")) {
            return Ok(current);
        }
        let revisions = self.local_data.read_history(id, file)?;
        let revision = json!({
            "id": self.core.new_id(),
            "createdAt": self.core.now(),
            "content": current.get("content").cloned()
        });
        let mut next = vec![revision];
        match revisions {
            Value::Array(list) => next.extend(list),
            _ => return Err(unexpected()),
        }
        next.truncate(100);
        self.local_data
            .write_history(id, file, &Value::Array(next))?;
        self.workspace.replace_file(&item, file, &current, content)
    }

    fn history_inner(&self, id: Option<&Value>, file: Option<&Value>) -> Outcome<Value> {
        let (item, _) = self.lookup(id, false, false)?;
        let file = file_name(file)?;
        self.workspace.resolve_file(&item, file)?;
        let revisions = self
            .local_data
            .read_history(text(id).unwrap_or_default(), file)?;
        Ok(json!({"revisions": revisions}))
    }

    fn restore_inner(&self, payload: &Value) -> Outcome<Value> {
        let revisions = self.history_inner(payload.get("id"), payload.get("file"))?;
        let previous = revisions["revisions"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|value| value.get("id") == payload.get("revision"))
            .cloned()
            .ok_or_else(|| Fail::new("The revision is no longer available.", 404))?;
        let mut next = object();
        for key in ["id", "file"] {
            if let Some(value) = payload.get(key) {
                next.insert(key.into(), value.clone());
            }
        }
        if let Some(content) = previous.get("content") {
            next.insert("content".into(), content.clone());
        }
        if let Some(version) = payload.get("version") {
            next.insert("version".into(), version.clone());
        }
        self.save_inner(&Value::Object(next))
    }

    fn metadata_inner(&self, payload: &Value) -> Outcome<Value> {
        self.lookup(payload.get("id"), false, true)?;
        let id = text(payload.get("id")).unwrap_or_default();
        let state = self.core.state();
        let previous = state
            .get("metadata")
            .and_then(|map| map.get(id))
            .filter(|value| truthy(value))
            .cloned()
            .unwrap_or_else(|| json!({}));
        let mut changes = payload.as_object().cloned().unwrap_or_default();
        changes.shift_remove("id");
        let value = updated_metadata(&previous, &Value::Object(changes))?;
        let mut metadata = state
            .get("metadata")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        metadata.insert(id.into(), value);
        self.core
            .commit(with_key(state, "metadata", Value::Object(metadata)))?;
        Ok(json!({"ok": true}))
    }

    fn create_skill_inner(&self, payload: &Value) -> Outcome<Value> {
        let target = target_of(payload);
        validate_destination(payload.get("name"), Some(&target))?;
        let name = text(payload.get("name")).unwrap_or_default();
        let target_name = text(Some(&target)).unwrap_or_default();
        let content = skill_content(name, payload.get("description"), payload.get("body"))?;
        let selection = payload.get("selection");
        if let Some(personal) = self.personal.as_ref().filter(|value| value.configured()) {
            return personal.install(
                PersonalInstall {
                    name: name.into(),
                    selection: selected_clients(selection, target_name),
                    source: None,
                    rewrite: None,
                },
                Some(content),
                None,
            );
        }
        if selection.is_some() {
            return Err(Fail::new(
                "Choose a personal library in Settings before selecting clients.",
                409,
            ));
        }
        self.workspace.install_skill(
            InstallRequest {
                name: name.into(),
                target: target_name.into(),
                content: Some(content),
                source: None,
                rewrite: None,
            },
            &mut |_| Ok(()),
        )
    }

    fn copy_skill_inner(&self, payload: &Value) -> Outcome<Value> {
        let target = target_of(payload);
        validate_destination(payload.get("name"), Some(&target))?;
        let name = text(payload.get("name")).unwrap_or_default().to_string();
        let target_name = text(Some(&target)).unwrap_or_default();
        let (item, _) = self.lookup(payload.get("id"), false, true)?;
        if text(item.get("kind")) != Some("skill") {
            return Err(Fail::bad("Only skills can be copied."));
        }
        let description = text(item.get("description")).map(str::to_string);
        let rewrite: Rewrite =
            Arc::new(move |content| copy_content(content, &name, description.as_deref()));
        if let Some(content) = text(item.get("content")) {
            validate_text(&rewrite(content))?;
        }
        let mut copied = object();
        for key in ["name", "path", "source"] {
            if let Some(value) = item.get(key) {
                copied.insert(key.into(), value.clone());
            }
        }
        copied.insert("copiedAt".into(), Value::String(self.core.now()));
        let copied_from = Value::Object(copied);
        let selection = payload.get("selection");
        let name = text(payload.get("name")).unwrap_or_default().to_string();
        if let Some(personal) = self.personal.as_ref().filter(|value| value.configured()) {
            return personal.install(
                PersonalInstall {
                    name,
                    selection: selected_clients(selection, target_name),
                    source: Some(item),
                    rewrite: Some(rewrite),
                },
                None,
                Some(copied_from),
            );
        }
        if selection.is_some() {
            return Err(Fail::new(
                "Choose a personal library in Settings before selecting clients.",
                409,
            ));
        }
        self.workspace.install_skill(
            InstallRequest {
                name,
                target: target_name.into(),
                content: None,
                source: Some(item),
                rewrite: Some(rewrite),
            },
            &mut |installed| {
                let state = self.core.state();
                let mut metadata = state
                    .get("metadata")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                let id = text(installed.get("id")).unwrap_or_default();
                metadata.insert(id.into(), json!({"copiedFrom": copied_from}));
                self.core
                    .commit(with_key(state, "metadata", Value::Object(metadata)))
            },
        )
    }

    fn retire_inner(&self, payload: &Value) -> Outcome<Value> {
        let (item, snapshot) = self.lookup(payload.get("id"), true, true)?;
        if text(item.get("kind")) != Some("skill") || text(item.get("scope")) != Some("personal") {
            return Err(Fail::new("Only personal skills can be retired.", 403));
        }
        if text(
            item.get("library")
                .and_then(|library| library.get("status")),
        ) == Some("registered")
        {
            return self.personal.as_ref().ok_or_else(unexpected)?.retire(&item);
        }
        let archive = json!({"archiveId": self.core.new_id(), "retiredAt": self.core.now()});
        let items: Vec<Value> = items_of(&snapshot).cloned().collect();
        self.workspace
            .retire_skill(&item, &items, &archive, &mut |value| {
                let state = self.core.state();
                let mut archives = state
                    .get("archives")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                archives.push(value);
                self.core
                    .commit(with_key(state, "archives", Value::Array(archives)))
            })
    }

    fn restore_skill_inner(&self, payload: &Value) -> Outcome<Value> {
        let state = self.core.state();
        let archive = state
            .get("archives")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|value| value.get("id") == payload.get("archiveId"))
            .cloned()
            .ok_or_else(|| Fail::new("The retired skill was not found.", 404))?;
        if archive.get("libraryId").is_some_and(truthy) {
            return self
                .personal
                .as_ref()
                .ok_or_else(unexpected)?
                .restore(&archive);
        }
        let archive_id = archive.get("id").cloned();
        self.workspace.restore_skill(&archive, &mut || {
            let state = self.core.state();
            let archives: Vec<Value> = state
                .get("archives")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|value| value.get("id") != archive_id.as_ref())
                .cloned()
                .collect();
            self.core
                .commit(with_key(state, "archives", Value::Array(archives)))
        })
    }

    fn add_project_inner(&self, payload: &Value) -> Outcome<Value> {
        let path = payload.get("path").cloned().unwrap_or(Value::Null);
        let project = self.workspace.resolve_project(&path)?;
        let state = self.core.state();
        let mut projects = state
            .get("projects")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if let Some(existing) = projects
            .iter()
            .find(|value| value.get("path") == project.get("path"))
        {
            return Ok(existing.clone());
        }
        projects.push(project.clone());
        self.core
            .commit(with_key(state, "projects", Value::Array(projects)))?;
        Ok(project)
    }

    fn create_instruction_inner(&self, payload: &Value) -> Outcome<Value> {
        let scope = text(payload.get("scope"));
        let client = text(payload.get("client"));
        if !matches!(scope, Some("global" | "project"))
            || !matches!(client, Some("codex" | "claude"))
        {
            return Err(Fail::bad("Invalid scope or client."));
        }
        validate_content(payload.get("content"))?;
        let content = text(payload.get("content")).unwrap_or_default();
        if js_trim(content).is_empty() {
            return Err(Fail::bad("Add valid instructions."));
        }
        let state = self.core.state();
        let project = state
            .get("projects")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|value| value.get("id") == payload.get("projectId"))
            .cloned();
        if scope == Some("project") && project.is_none() {
            return Err(Fail::new("Select a project.", 404));
        }
        let mut request = object();
        request.insert("scope".into(), json!(scope));
        request.insert("client".into(), json!(client));
        if let Some(project) = project {
            request.insert("project".into(), project);
        }
        request.insert(
            "directory".into(),
            payload
                .get("directory")
                .cloned()
                .unwrap_or_else(|| Value::String(String::new())),
        );
        request.insert("content".into(), json!(content));
        self.workspace.create_instruction(&Value::Object(request))
    }

    fn personal_ref(&self) -> Outcome<&PersonalWorkflows> {
        self.personal.as_ref().ok_or_else(unexpected)
    }
}

impl LibraryApi for Library {
    fn overview(&self) -> Outcome<Value> {
        self.core.overview_snapshot().map(|value| (*value).clone())
    }

    fn catalog(&self, revision: Option<&str>) -> Value {
        self.progressive.read(revision)
    }

    fn refresh_catalog(&self, _payload: &Value) -> Outcome<Value> {
        Ok(self.progressive.refresh())
    }

    fn detail(&self, id: Option<&str>) -> Outcome<Value> {
        let (item, snapshot) = self.lookup_id(id, false)?;
        let last = text(item.get("path"))
            .unwrap_or_default()
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default()
            .to_string();
        self.workspace.resolve_file(&item, &last)?;
        let files = self.workspace.file_list(&item)?;
        let all: Vec<Value> = items_of(&snapshot).cloned().collect();
        Ok(json!({
            "item": item,
            "files": files,
            "similarities": similarities(&item, &all)
        }))
    }

    fn read_file(&self, id: Option<&str>, file: &str) -> Outcome<Value> {
        let (item, _) = self.lookup_id(id, false)?;
        self.workspace.read_file(&item, file)
    }

    fn history(&self, id: Option<&str>, file: &str) -> Outcome<Value> {
        let id = id.map(|text| Value::String(text.into()));
        self.history_inner(id.as_ref(), Some(&Value::String(file.into())))
    }

    fn plugin_files(&self, id: Option<&str>) -> Outcome<Value> {
        let (item, _) = self.lookup_id(id, false)?;
        self.workspace.plugin_files(&item)
    }

    fn read_plugin_file(&self, id: Option<&str>, file: &str) -> Outcome<Value> {
        let (item, _) = self.lookup_id(id, false)?;
        self.workspace.read_plugin_file(&item, file)
    }

    fn save_file(&self, payload: &Value) -> Outcome<Value> {
        self.serial(|| self.save_inner(payload))
    }

    fn restore_file(&self, payload: &Value) -> Outcome<Value> {
        self.serial(|| self.restore_inner(payload))
    }

    fn metadata(&self, payload: &Value) -> Outcome<Value> {
        self.serial(|| self.metadata_inner(payload))
    }

    fn create_skill(&self, payload: &Value) -> Outcome<Value> {
        self.serial(|| self.create_skill_inner(payload))
    }

    fn copy_skill(&self, payload: &Value) -> Outcome<Value> {
        self.serial(|| self.copy_skill_inner(payload))
    }

    fn retire_skill(&self, payload: &Value) -> Outcome<Value> {
        self.serial(|| self.retire_inner(payload))
    }

    fn restore_skill(&self, payload: &Value) -> Outcome<Value> {
        self.serial(|| self.restore_skill_inner(payload))
    }

    fn add_project(&self, payload: &Value) -> Outcome<Value> {
        self.serial(|| self.add_project_inner(payload))
    }

    fn create_instruction(&self, payload: &Value) -> Outcome<Value> {
        self.serial(|| self.create_instruction_inner(payload))
    }

    fn library_settings(&self) -> Outcome<Value> {
        self.personal_ref()?.settings()
    }

    fn browse_library_folders(&self, payload: &Value) -> Outcome<Value> {
        self.personal_ref()?.browse_folders(payload)
    }

    fn review_library(&self, payload: &Value) -> Outcome<Value> {
        self.personal_ref()?.review(payload)
    }

    fn apply_library(&self, payload: &Value) -> Outcome<Value> {
        let personal = self.personal_ref()?;
        self.serial(|| personal.apply(payload))
    }
}
