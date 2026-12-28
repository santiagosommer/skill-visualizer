#![allow(clippy::result_large_err)]
use crate::discovery::locale_compare;
use crate::filesystem::{
    basename, dirname, identifier, inside, io_fail, join, realpath, relative, resolve,
    write_exclusive, IoOutcome,
};
use crate::transactions::{
    changed, entry, js_cmp, physical_directory, read_names, same_entry, value_of, Checkpoint,
    Transactions,
};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::Arc;
use sv_app::ports::{
    CommitStep, Guarded, PersonalLibraryPort, PopulateStep, Rewrite, ScanContext, Workspace,
};
use sv_domain::personal_library::{
    js_trim, skill_folder, validate_manifest, CLIENTS, MANIFEST_NAME,
};
use sv_domain::{Fail, Outcome};

static NULL: Value = Value::Null;

fn conflict(message: impl Into<String>) -> Fail {
    Fail::coded(message, 409, "LIBRARY_CONFLICT")
}

fn overlapping(a: &str, b: &str) -> bool {
    inside(a, b) || inside(b, a)
}

fn at<'a>(value: &'a Value, key: &str) -> &'a Value {
    value.get(key).unwrap_or(&NULL)
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

fn missing_len(value: &Value) -> usize {
    at(value, "missing").as_array().map_or(0, Vec::len)
}

fn read_manifest(manifest: &str) -> Outcome<String> {
    let mut file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(manifest)
        .fail()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).fail()?;
    let decoded =
        String::from_utf8(bytes).map_err(|_| conflict("The manifest must contain valid UTF-8."))?;
    Ok(decoded
        .strip_prefix('\u{feff}')
        .map(str::to_string)
        .unwrap_or(decoded))
}

pub fn tree(folder: &str) -> Outcome<Value> {
    let initial = physical_directory(folder, None)?;
    let mut stack = vec![folder.to_string()];
    let mut facts: Vec<Value> = Vec::new();
    let mut nested = false;
    while let Some(directory) = stack.pop() {
        let mut names = read_names(&directory)?;
        names.sort_by(|a, b| js_cmp(a, b));
        for name in names {
            let file = join(&[&directory, &name]);
            let item = entry(&file)?.ok_or_else(|| changed(None))?;
            if item.get("device") != initial.get("device") {
                return Err(conflict(format!(
                    "This folder crosses a filesystem boundary: {file}"
                )));
            }
            if name == "SKILL.md" && directory != folder {
                nested = true;
            }
            match text(&item, "type") {
                "directory" => stack.push(file.clone()),
                "link" => {
                    let target = realpath(&file).ok();
                    let link = text(&item, "target");
                    let safe = !link.starts_with('/')
                        && inside(folder, &resolve(&directory, link))
                        && target.as_deref().is_some_and(|real| inside(folder, real));
                    if !safe {
                        return Err(conflict(format!(
                            "This folder has a link that cannot move safely: {file}"
                        )));
                    }
                }
                "file" => {}
                _ => {
                    return Err(conflict(format!(
                        "This folder contains an unsupported file: {file}"
                    )))
                }
            }
            facts.push(json!([
                relative(folder, &file),
                item["type"],
                item["identity"],
                item["stamp"],
                item.get("target").cloned().unwrap_or(Value::Null)
            ]));
        }
    }
    Ok(json!({
        "source": initial,
        "version": crate::filesystem::digest(serde_json::to_string(&facts).unwrap_or_default()),
        "nested": nested
    }))
}

pub struct PersonalLibrary {
    pub home_dir: String,
    pub data_dir: String,
    workspace: Arc<dyn Workspace>,
    transactions: Transactions,
    endpoints: Vec<(&'static str, String)>,
    native_roots: Vec<String>,
    reserved: Vec<String>,
}

impl PersonalLibrary {
    pub fn new(
        home_dir: &str,
        data_dir: &str,
        workspace: Arc<dyn Workspace>,
        checkpoint: Option<Checkpoint>,
    ) -> Arc<Self> {
        let endpoints: Vec<(&'static str, String)> = CLIENTS
            .iter()
            .map(|client| (*client, join(&[home_dir, &format!(".{client}/skills")])))
            .collect();
        let mut native_roots = vec![join(&[home_dir, ".agents/skills"])];
        native_roots.extend(endpoints.iter().map(|(_, path)| path.clone()));
        let mut reserved = vec![data_dir.to_string()];
        for name in ["agents", "codex", "claude", "kiro"] {
            reserved.push(join(&[home_dir, &format!(".{name}")]));
        }
        for fixed in [
            "/etc",
            "/private/etc",
            "/System",
            "/Library",
            "/usr",
            "/dev",
            "/proc",
            "/sys",
        ] {
            reserved.push(fixed.to_string());
        }
        Arc::new(PersonalLibrary {
            home_dir: home_dir.into(),
            data_dir: data_dir.into(),
            workspace,
            transactions: Transactions::new(data_dir, checkpoint, Arc::new(tree)),
            endpoints,
            native_roots,
            reserved,
        })
    }

    fn endpoint_of(&self, client: &str) -> &str {
        self.endpoints
            .iter()
            .find(|(name, _)| *name == client)
            .map(|(_, path)| path.as_str())
            .unwrap_or("")
    }

    fn reserved_segment(folder: &str) -> bool {
        folder
            .split('/')
            .any(|part| [".system", "synced"].contains(&part.to_lowercase().as_str()))
    }

    fn reserved_root(&self, folder: &str) -> bool {
        let lower = folder.to_lowercase();
        self.reserved
            .iter()
            .any(|directory| overlapping(&directory.to_lowercase(), &lower))
    }

    fn library_folder_allowed(&self, folder: &str) -> bool {
        folder != "/"
            && folder != self.home_dir
            && !inside(folder, &self.home_dir)
            && !Self::reserved_segment(folder)
            && !self.reserved_root(folder)
    }

    fn observe(&self, directory: &str) -> Outcome<Value> {
        let mut existing = "/".to_string();
        let mut parent = entry("/")?.unwrap_or(Value::Null);
        let mut missing: Vec<String> = Vec::new();
        for part in relative("/", directory)
            .split('/')
            .filter(|part| !part.is_empty())
        {
            let next = join(&[missing.last().unwrap_or(&existing), part]);
            if !missing.is_empty() {
                missing.push(next);
                continue;
            }
            match entry(&next)? {
                None => missing.push(next),
                Some(info) => {
                    if text(&info, "type") != "directory" || realpath(&next)? != next {
                        return Err(conflict(format!(
                            "Choose a physical folder without symbolic links: {next}"
                        )));
                    }
                    existing = next;
                    parent = info;
                }
            }
        }
        Ok(json!({
            "directory": directory,
            "existing": existing,
            "parent": parent,
            "missing": missing
        }))
    }

    fn input_path(&self, input: &Value) -> Outcome<String> {
        let message = "Enter an absolute library folder or a path beginning with ~/.";
        let Some(raw) = input.as_str() else {
            return Err(Fail::bad(message));
        };
        if js_trim(raw).is_empty() || raw.contains('\0') || raw.split('/').any(|part| part == "..")
        {
            return Err(Fail::bad(message));
        }
        let value = js_trim(raw);
        let home = value.starts_with("~/");
        if !home && !value.starts_with('/') {
            return Err(Fail::bad(message));
        }
        let mut root = if home {
            resolve(&self.home_dir, &value[2..])
        } else {
            resolve("/", value)
        };
        if cfg!(target_os = "macos") {
            for prefix in ["/tmp", "/var"] {
                if root == prefix || root.starts_with(&format!("{prefix}/")) {
                    root = format!("/private{root}");
                    break;
                }
            }
        }
        if !self.library_folder_allowed(&root) {
            return Err(Fail::bad(
                "Choose a library folder separate from your home, app data, and client or system folders.",
            ));
        }
        Ok(root)
    }

    fn can_browse(&self, folder: &str) -> bool {
        let lower = folder.to_lowercase();
        inside(&self.home_dir, folder)
            && !Self::reserved_segment(folder)
            && !self
                .reserved
                .iter()
                .any(|directory| inside(&directory.to_lowercase(), &lower))
    }

    fn direct_skill(&self, folder: &str) -> Outcome<Option<Value>> {
        let Some(info) = entry(folder)? else {
            return Ok(None);
        };
        if text(&info, "type") != "directory" || realpath(folder)? != folder {
            return Ok(None);
        }
        let main = join(&[folder, "SKILL.md"]);
        let Some(main_info) = entry(&main)? else {
            return Ok(None);
        };
        if text(&main_info, "type") != "file" {
            return Ok(None);
        }
        Ok(Some(json!({
            "folder": folder,
            "main": main,
            "info": info,
            "mainInfo": main_info
        })))
    }

    fn client_profile(&self, client: &str) -> Outcome<Value> {
        let endpoint = self.endpoint_of(client).to_string();
        let detected =
            entry(&dirname(&endpoint))?.is_some_and(|found| text(&found, "type") == "directory");
        match self.observe(&endpoint) {
            Ok(Value::Object(mut observed)) => {
                observed.insert("safe".into(), json!(true));
                observed.insert("detected".into(), json!(detected));
                Ok(Value::Object(observed))
            }
            Ok(_) => Err(Fail::new("Unexpected observation.", 500)),
            Err(error) => Ok(json!({
                "directory": endpoint,
                "safe": false,
                "detected": detected,
                "error": error.message
            })),
        }
    }
}

impl PersonalLibraryPort for PersonalLibrary {
    fn guard(&self, operation: Guarded) -> Outcome<Value> {
        self.transactions.guard(operation)
    }

    fn recover(&self, last: &mut dyn FnMut() -> Outcome<Option<String>>) -> Outcome<()> {
        self.transactions.recover(last)
    }

    fn scan_context(&self, device: Option<&Value>) -> Outcome<ScanContext> {
        let device_value = device.unwrap_or(&NULL);
        let root = self.active(device_value, false)?;
        let has_value = root
            .as_ref()
            .is_some_and(|found| !at(found, "value").is_null());
        let catalog = match (&root, has_value) {
            (Some(found), true) => self.inventory(found)?,
            _ => Vec::new(),
        };
        let libraries = at(device_value, "libraries")
            .as_object()
            .map(|map| {
                map.values()
                    .map(|library| join(&[text(library, "root"), "skills"]))
                    .collect()
            })
            .unwrap_or_default();
        let mut entries = BTreeMap::new();
        for item in catalog.iter().filter(|item| !at(item, "main").is_null()) {
            entries.insert(text(item, "main").to_string(), item.clone());
        }
        let mut reserved_ids = BTreeSet::new();
        if let Some(found) = root.as_ref().filter(|_| has_value) {
            for skill in at(at(found, "value"), "skills")
                .as_array()
                .into_iter()
                .flatten()
            {
                reserved_ids.insert(text(skill, "id").to_string());
            }
        }
        for item in &catalog {
            reserved_ids.insert(text(item, "id").to_string());
        }
        if let Some(adopted) = at(device_value, "adoptedIds").as_object() {
            reserved_ids.extend(adopted.keys().cloned());
        }
        Ok(ScanContext {
            root: if has_value {
                root.as_ref()
                    .map(|found| text(at(found, "skills"), "directory").to_string())
            } else {
                None
            },
            entries,
            reserved_ids,
            old_roots: libraries,
            configured: !at(device_value, "active").is_null(),
            warning: root
                .as_ref()
                .and_then(|found| found.get("error"))
                .and_then(Value::as_str)
                .map(str::to_string),
        })
    }

    fn native_root(&self, folder: &str) -> bool {
        self.native_roots.contains(&dirname(folder))
    }

    fn assert_ready(&self) -> Outcome<()> {
        self.transactions.assert_ready()
    }

    fn recovery(&self) -> Option<String> {
        self.transactions.recovery()
    }

    fn active(&self, device: &Value, strict: bool) -> Outcome<Option<Value>> {
        let active = at(device, "active");
        if !sv_domain::personal_library::truthy(Some(active)) {
            return Ok(None);
        }
        let attempt = (|| -> Outcome<Value> {
            let root = self.inspect_root(at(active, "root"))?;
            let id_matches =
                at(at(&root, "value"), "id") == at(active, "id") && !at(active, "id").is_null();
            if !id_matches
                || !same_entry(at(at(&root, "location"), "parent"), at(active, "identity"))
            {
                return Err(conflict(
                    "The active library folder or its manifest changed. Open the library again in Settings.",
                ));
            }
            if missing_len(at(&root, "skills")) > 0 {
                return Err(conflict("The active library has no skills folder."));
            }
            Ok(root)
        })();
        match attempt {
            Ok(root) => Ok(Some(root)),
            Err(error) if strict => Err(error),
            Err(error) => Ok(Some(json!({
                "root": at(active, "root"),
                "error": error.message
            }))),
        }
    }

    fn inspect_root(&self, input: &Value) -> Outcome<Value> {
        let root = self.input_path(input)?;
        let location = self.observe(&root)?;
        let skills = self.observe(&join(&[&root, "skills"]))?;
        let manifest = join(&[&root, MANIFEST_NAME]);
        let stat = if missing_len(&location) > 0 {
            None
        } else {
            entry(&manifest)?
        };
        let mut raw: Option<String> = None;
        let mut value = Value::Null;
        if let Some(found) = &stat {
            if text(found, "type") != "file" {
                return Err(conflict("The manifest must be a physical file."));
            }
            physical_directory(&root, Some(at(&location, "parent")))?;
            let content = read_manifest(&manifest)?;
            let current = entry(&manifest)?;
            if !same_entry(value_of(&current), found)
                || value_of(&current).get("stamp") != found.get("stamp")
            {
                return Err(changed(None));
            }
            physical_directory(&root, Some(at(&location, "parent")))?;
            let parsed: Value = serde_json::from_str(&content)
                .map_err(|_| conflict("The library manifest is not valid JSON."))?;
            value = validate_manifest(&parsed)?;
            raw = Some(content);
        }
        Ok(json!({
            "root": root,
            "location": location,
            "skills": skills,
            "manifest": manifest,
            "stat": stat,
            "raw": raw,
            "value": value,
            "hash": raw.as_ref().map(crate::filesystem::digest)
        }))
    }

    fn browse_folders(&self, input: Option<&Value>) -> Outcome<Value> {
        let denied = "Choose a folder inside your home directory.";
        let folder = match input {
            None => self.home_dir.clone(),
            Some(value) => match value.as_str() {
                Some(path) if path.starts_with('/') && !path.contains('\0') => resolve("/", path),
                _ => return Err(Fail::bad(denied)),
            },
        };
        if !self.can_browse(&folder) {
            return Err(Fail::new(denied, 403));
        }
        let location = self.observe(&folder)?;
        if missing_len(&location) > 0 {
            return Err(Fail::new("The folder no longer exists.", 404));
        }
        physical_directory(&folder, Some(at(&location, "parent")))?;
        let names = fs::read_dir(&folder).map_err(|error| {
            let failure = io_fail(error);
            if failure.is_code("EACCES") || failure.is_code("EPERM") {
                Fail::new("The app cannot read this folder.", 403)
            } else {
                failure
            }
        })?;
        let mut folders: Vec<(String, String)> = Vec::new();
        for item in names {
            let item = item.fail()?;
            if item.file_type().fail()?.is_dir() {
                let name = crate::filesystem::utf8(std::path::Path::new(&item.file_name()))?;
                let path = join(&[&folder, &name]);
                if self.can_browse(&path) {
                    folders.push((name, path));
                }
            }
        }
        physical_directory(&folder, Some(at(&location, "parent")))?;
        folders.sort_by(|a, b| locale_compare(&a.0, &b.0));
        let list: Vec<Value> = folders
            .into_iter()
            .map(|(name, path)| json!({ "name": name, "path": path }))
            .collect();
        Ok(json!({
            "path": folder,
            "parent": if folder == self.home_dir { Value::Null } else { json!(dirname(&folder)) },
            "selectable": self.library_folder_allowed(&folder),
            "folders": list
        }))
    }

    fn inventory(&self, root: &Value) -> Outcome<Vec<Value>> {
        if missing_len(at(root, "skills")) > 0 {
            return Ok(Vec::new());
        }
        let value = at(root, "value");
        let mut registered: BTreeMap<String, Value> = BTreeMap::new();
        for skill in at(value, "skills").as_array().into_iter().flatten() {
            let path = text(skill, "path");
            registered.insert(path.get(7..).unwrap_or("").to_string(), skill.clone());
        }
        let mut names: Vec<String> = Vec::new();
        for name in registered.keys().cloned().chain(self.library_names(root)?) {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        names.retain(|name| skill_folder(name));
        names.sort_by(|a, b| locale_compare(a, b));
        let library_id = value
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("undefined");
        let mut listed = Vec::new();
        for name in names {
            let folder = join(&[text(at(root, "skills"), "directory"), &name]);
            let skill = registered.get(&name);
            let physical = self.direct_skill(&folder)?;
            if physical.is_none() && skill.is_none() {
                continue;
            }
            let mut item = Map::new();
            let id = match skill {
                Some(found) => text(found, "id").to_string(),
                None => identifier(format!("pending\0{library_id}\0{name}")),
            };
            item.insert("id".into(), json!(id));
            item.insert("name".into(), json!(name));
            item.insert("relative".into(), json!(format!("skills/{name}")));
            item.insert("folder".into(), json!(folder));
            if let Some(Value::Object(extra)) = &physical {
                for (key, entry) in extra {
                    item.insert(key.clone(), entry.clone());
                }
            }
            item.insert(
                "selection".into(),
                skill.map_or(Value::Null, |found| at(found, "selection").clone()),
            );
            let status = match (&physical, skill) {
                (None, _) => "missing",
                (Some(_), Some(_)) => "registered",
                (Some(_), None) => "pending",
            };
            item.insert("status".into(), json!(status));
            listed.push(Value::Object(item));
        }
        Ok(listed)
    }

    fn library_names(&self, root: &Value) -> Outcome<Vec<String>> {
        let skills = at(root, "skills");
        physical_directory(text(skills, "directory"), Some(at(skills, "parent")))?;
        read_names(text(skills, "directory"))
    }

    fn client_root(&self, client: &str) -> Outcome<Value> {
        self.client_profile(client)
    }

    fn client_inventory(&self, profile: &Value) -> Outcome<Vec<Value>> {
        if at(profile, "safe") != &json!(true) || missing_len(profile) > 0 {
            return Ok(Vec::new());
        }
        let directory = text(profile, "directory");
        physical_directory(directory, Some(at(profile, "parent")))?;
        let mut list: Vec<(String, Value)> = Vec::new();
        for name in read_names(directory)? {
            if !skill_folder(&name) {
                continue;
            }
            let file = join(&[directory, &name]);
            let found = entry(&file)?;
            let is_link = found
                .as_ref()
                .is_some_and(|item| text(item, "type") == "link");
            if is_link || self.direct_skill(&file)?.is_some() {
                list.push((
                    name.clone(),
                    json!({ "name": name, "path": file, "kind": if is_link { "link" } else { "native" } }),
                ));
            }
        }
        list.sort_by(|a, b| locale_compare(&a.0, &b.0));
        Ok(list.into_iter().map(|(_, value)| value).collect())
    }

    fn link(
        &self,
        profile: &Value,
        registered: &Value,
        ownership: Option<&Value>,
    ) -> Outcome<Value> {
        let file = join(&[text(profile, "directory"), text(registered, "name")]);
        if at(profile, "safe") != &json!(true) {
            let mut result = Map::new();
            result.insert("file".into(), json!(file));
            result.insert("status".into(), json!("unsafe"));
            if let Some(message) = profile.get("error") {
                result.insert("message".into(), message.clone());
            }
            return Ok(Value::Object(result));
        }
        let found = if missing_len(profile) > 0 {
            None
        } else {
            entry(&file)?
        };
        let Some(found) = found else {
            return Ok(json!({ "file": file, "found": null, "status": "missing" }));
        };
        let ownership = ownership.filter(|value| !value.is_null());
        let owned = text(&found, "type") == "link"
            && ownership.is_some_and(|record| {
                same_entry(&found, at(record, "link"))
                    && same_entry(at(profile, "parent"), at(record, "parent"))
            });
        if owned {
            let status = if found.get("target") == registered.get("folder") {
                "owned"
            } else {
                "owned-stale"
            };
            return Ok(json!({
                "file": file,
                "found": found,
                "status": status,
                "owned": true,
                "target": at(&found, "target")
            }));
        }
        let actual = if text(&found, "type") == "link" {
            realpath(&file).ok()
        } else {
            None
        };
        let status = if actual.is_some()
            && actual.as_deref() == registered.get("folder").and_then(Value::as_str)
        {
            "foreign-matching"
        } else {
            "conflict"
        };
        let mut result = Map::new();
        result.insert("file".into(), json!(file));
        result.insert("found".into(), found.clone());
        if let Some(target) = found.get("target") {
            result.insert("target".into(), target.clone());
        }
        result.insert("status".into(), json!(status));
        Ok(Value::Object(result))
    }

    fn adoption(&self, item: &Value) -> Outcome<Value> {
        let path = text(item, "path");
        let folder = dirname(path);
        let native = text(at(item, "library"), "status") == "native";
        if text(item, "scope") != "personal"
            || !native
            || !self.native_roots.contains(&dirname(&folder))
            || !skill_folder(&basename(&folder))
            || self.direct_skill(&folder)?.is_none()
        {
            return Err(Fail::new(
                "Choose a physical personal skill in a known skill folder.",
                403,
            ));
        }
        let contents = tree(&folder)?;
        if contents["nested"] == json!(true) {
            return Err(conflict(
                "The folder contains another skill. Move nested skills separately.",
            ));
        }
        let mut aliases = Vec::new();
        for location in at(item, "locations").as_array().into_iter().flatten() {
            let location = location.as_str().unwrap_or("");
            if location == path {
                continue;
            }
            let file = dirname(location);
            let client = CLIENTS
                .iter()
                .find(|name| self.endpoint_of(name) == dirname(&file));
            let found = entry(&file)?;
            let linked = found
                .as_ref()
                .is_some_and(|value| text(value, "type") == "link");
            let (Some(client), true, true) = (client, basename(&file) == basename(&folder), linked)
            else {
                return Err(conflict(format!(
                    "This skill has an external location that needs attention: {location}"
                )));
            };
            if realpath(&file)? != folder {
                return Err(conflict(format!(
                    "This skill has an external location that needs attention: {location}"
                )));
            }
            let profile = self.client_profile(client)?;
            if at(&profile, "safe") != &json!(true) || missing_len(&profile) > 0 {
                return Err(conflict(format!("Could not inspect the alias: {file}")));
            }
            aliases.push(json!({
                "client": client,
                "file": file,
                "found": found,
                "parent": at(&profile, "parent")
            }));
        }
        let mut result = Map::new();
        result.insert("folder".into(), json!(folder));
        result.insert("name".into(), json!(basename(&folder)));
        if let Value::Object(map) = contents {
            for (key, value) in map {
                result.insert(key, value);
            }
        }
        result.insert("aliases".into(), Value::Array(aliases));
        Ok(Value::Object(result))
    }

    fn tree(&self, folder: &str) -> Outcome<Value> {
        tree(folder)
    }

    fn entry(&self, file: &str) -> Outcome<Option<Value>> {
        entry(file)
    }

    fn archive_location(&self, id: &str) -> Outcome<Value> {
        self.observe(&join(&[&self.data_dir, "retired", id]))
    }

    fn directory_steps(&self, observed: &Value) -> Vec<Value> {
        at(observed, "missing")
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(index, file)| {
                let mut step = Map::new();
                step.insert("kind".into(), json!("mkdir"));
                step.insert("file".into(), file.clone());
                if index == 0 {
                    step.insert("parent".into(), at(observed, "parent").clone());
                }
                Value::Object(step)
            })
            .collect()
    }

    fn manifest_step(&self, root: &Value, value: &Value) -> Value {
        let mut step = Map::new();
        step.insert("kind".into(), json!("manifest"));
        step.insert("file".into(), at(root, "manifest").clone());
        step.insert("before".into(), at(root, "stat").clone());
        step.insert("previous".into(), at(root, "raw").clone());
        step.insert("value".into(), value.clone());
        if missing_len(at(root, "location")) == 0 {
            step.insert("parent".into(), at(at(root, "location"), "parent").clone());
        }
        Value::Object(step)
    }

    fn move_step(
        &self,
        from: &str,
        to: &str,
        source: &Value,
        destination: &Value,
        reviewed_source: Option<&Value>,
    ) -> Outcome<Value> {
        if source.get("device") != at(destination, "parent").get("device") {
            return Err(Fail::coded(
                "The folders are on different volumes. Choose a destination on the same volume.",
                409,
                "CROSS_VOLUME",
            ));
        }
        let mut step = Map::new();
        step.insert("kind".into(), json!("move"));
        step.insert("from".into(), json!(from));
        step.insert("to".into(), json!(to));
        step.insert("source".into(), source.clone());
        if text(destination, "existing") == dirname(to) {
            step.insert("parent".into(), at(destination, "parent").clone());
        }
        if let Some(reviewed) = reviewed_source {
            step.insert("reviewedSource".into(), reviewed.clone());
        }
        Ok(Value::Object(step))
    }

    fn populate(
        &self,
        directory: &str,
        source: Option<&Value>,
        content: Option<&str>,
        rewrite: Option<&Rewrite>,
    ) -> Outcome<()> {
        let main = join(&[directory, "SKILL.md"]);
        let body = if let Some(source) = source {
            self.workspace.copy_resources(source, directory)?;
            let rewrite = rewrite.ok_or_else(|| Fail::new("The skill content is missing.", 500))?;
            crate::workspace::rewritten_copy(&main, rewrite)?
        } else {
            content
                .ok_or_else(|| Fail::new("The skill content is missing.", 500))?
                .to_string()
        };
        if source.is_some() {
            use std::io::Write;
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&main)
                .fail()?;
            file.write_all(body.as_bytes()).fail()
        } else {
            write_exclusive(&main, body.as_bytes(), 0o600)
        }
    }

    fn run(
        &self,
        id: &str,
        operations: Vec<Value>,
        commit: CommitStep,
        populate: Option<PopulateStep>,
    ) -> Outcome<()> {
        self.transactions.run(id, operations, commit, populate)
    }

    fn endpoint(&self, client: &str) -> String {
        self.endpoint_of(client).to_string()
    }

    fn overlaps(&self, a: &str, b: &str) -> bool {
        overlapping(a, b)
    }

    fn target(&self, root: &Value, name: &str) -> String {
        join(&[text(at(root, "skills"), "directory"), name])
    }

    fn library_root(&self, root: &Value) -> Value {
        json!({
            "id": at(at(root, "value"), "id"),
            "root": at(root, "root"),
            "identity": at(at(root, "location"), "parent")
        })
    }

    fn equal(&self, a: &Value, b: &Value) -> bool {
        same_entry(a, b)
    }
}
