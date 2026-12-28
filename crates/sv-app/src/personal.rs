#![allow(clippy::result_large_err)]
use crate::ports::{Context, PersonalLibraryPort, Rewrite};
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use sv_domain::personal_library::{
    automatic_compatibility, client_name, compatibility, portable_name, selection, selects_client,
    targets, truthy, validate_manifest, CLIENTS,
};
use sv_domain::{Fail, Outcome};

static NULL: Value = Value::Null;

const REVIEW_LIFETIME: i64 = 10 * 60 * 1000;
const REVIEW_LIMIT: usize = 50;

fn stale() -> Fail {
    Fail::coded(
        "The reviewed files or settings changed. Make a new review.",
        409,
        "STALE_REVIEW",
    )
}

fn conflict(message: impl Into<String>) -> Fail {
    Fail::coded(message, 409, "LIBRARY_CONFLICT")
}

fn cancelled() -> Fail {
    Fail::bad("Select the required rows or cancel the operation.")
}

fn at<'a>(value: &'a Value, key: &str) -> &'a Value {
    value.get(key).unwrap_or(&NULL)
}

fn deep<'a>(value: &'a Value, keys: &[&str]) -> &'a Value {
    keys.iter().fold(value, |current, key| at(current, key))
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn flag(value: &Value, key: &str) -> bool {
    truthy(value.get(key))
}

fn finding(entry: &Value) -> Value {
    json!([
        at(entry, "identity"),
        at(entry, "target"),
        at(entry, "stamp")
    ])
}

fn physical(entry: &Value) -> Value {
    json!([at(entry, "identity"), at(entry, "target")])
}

fn root_fact(root: &Value) -> Value {
    json!([
        at(root, "root"),
        at(root, "hash"),
        physical(deep(root, &["location", "parent"])),
        deep(root, &["location", "missing"]),
        physical(deep(root, &["skills", "parent"])),
        deep(root, &["skills", "missing"]),
        finding(at(root, "stat"))
    ])
}

fn final_row(id: &str, label: &str, details: &[(&str, Value)]) -> Value {
    let mut row = Map::new();
    row.insert("id".into(), json!(id));
    row.insert("label".into(), json!(label));
    row.insert("enabled".into(), json!(true));
    row.insert("required".into(), json!(true));
    for (key, value) in details {
        row.insert((*key).into(), value.clone());
    }
    Value::Object(row)
}

fn empty_device() -> Value {
    json!({ "active": null, "clients": {}, "libraries": {}, "adoptedIds": {} })
}

fn object_mut<'a>(value: &'a mut Value, key: &str) -> &'a mut Map<String, Value> {
    if !value.get(key).is_some_and(Value::is_object) {
        if let Some(map) = value.as_object_mut() {
            map.insert(key.into(), json!({}));
        }
    }
    match value.get_mut(key) {
        Some(Value::Object(map)) => map,
        _ => unreachable!("the object was just inserted"),
    }
}

fn scope(local: &mut Value, root: &Value) {
    let id = text(deep(root, &["value"]), "id").to_string();
    let libraries = object_mut(local, "libraries");
    let existing = libraries
        .get(&id)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut library = Map::new();
    library.insert("root".into(), at(root, "root").clone());
    library.insert("links".into(), json!({}));
    for (key, value) in existing {
        library.insert(key, value);
    }
    library.insert("root".into(), at(root, "root").clone());
    libraries.insert(id, Value::Object(library));
}

fn library_mut<'a>(local: &'a mut Value, id: &str) -> &'a mut Map<String, Value> {
    let libraries = object_mut(local, "libraries");
    if !libraries.get(id).is_some_and(Value::is_object) {
        libraries.insert(id.into(), json!({}));
    }
    match libraries.get_mut(id) {
        Some(Value::Object(map)) => map,
        _ => unreachable!("the library was just inserted"),
    }
}

fn set_ids(local: &mut Value, root: &Value, entries: &[Value]) {
    scope(local, root);
    let id = text(at(root, "value"), "id").to_string();
    let ids: Vec<Value> = entries
        .iter()
        .map(|entry| at(entry, "id").clone())
        .collect();
    library_mut(local, &id).insert("ids".into(), Value::Array(ids));
}

fn owner<'a>(local: &'a Value, library_id: &str) -> Option<&'a Value> {
    local
        .get("libraries")
        .and_then(|libraries| libraries.get(library_id))
        .filter(|value| !value.is_null())
}

fn link_owner<'a>(local: &'a Value, root: &Value, id: &str, client: &str) -> Option<&'a Value> {
    owner(local, text(at(root, "value"), "id"))?
        .get("links")?
        .get(id)?
        .get(client)
        .filter(|value| !value.is_null())
}

fn id_of(value: &Value) -> &str {
    text(value, "id")
}

fn dirname_of(location: &str) -> &str {
    location.rfind('/').map_or("", |index| &location[..index])
}

fn alias_folders(locations: &[Value], skip: &str) -> Vec<String> {
    let mut folders: Vec<String> = Vec::new();
    for location in locations {
        let location = location.as_str().unwrap_or("");
        if location == skip {
            continue;
        }
        let folder = dirname_of(location).to_string();
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    folders
}

fn civil_days(year: i64, month: i64, day: i64) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let shifted = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * shifted + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn parse_millis(value: &str) -> Option<i64> {
    let (date, rest) = value.split_once('T')?;
    let mut parts = date.split('-');
    let (year, month, day) = (
        parts.next()?.parse::<i64>().ok()?,
        parts.next()?.parse::<i64>().ok()?,
        parts.next()?.parse::<i64>().ok()?,
    );
    let clock = rest.trim_end_matches('Z');
    let (clock, fraction) = clock.split_once('.').unwrap_or((clock, "0"));
    let mut fields = clock.split(':');
    let (hour, minute, second) = (
        fields.next()?.parse::<i64>().ok()?,
        fields.next()?.parse::<i64>().ok()?,
        fields.next()?.parse::<i64>().ok()?,
    );
    let milli: String = format!("{fraction:0<3}").chars().take(3).collect();
    let milli = milli.parse::<i64>().ok()?;
    Some(
        civil_days(year, month, day) * 86_400_000
            + hour * 3_600_000
            + minute * 60_000
            + second * 1000
            + milli,
    )
}

#[derive(Clone)]
pub struct PersonalInstall {
    pub name: String,
    pub selection: Option<Value>,
    pub source: Option<Value>,
    pub rewrite: Option<Rewrite>,
}

#[derive(Clone)]
struct LinkOp {
    row: Value,
    client: &'static str,
    profile: Value,
    file: String,
    skill: Value,
    operation: Option<String>,
    found: Value,
    target: String,
    fact: Value,
}

struct Import {
    row: Value,
    step: Value,
    entry: Value,
}

#[derive(Default)]
struct Plan {
    local: Value,
    root: Value,
    rows: Vec<Value>,
    links: Vec<LinkOp>,
    imports: Vec<Import>,
    steps: Vec<Value>,
    binding: Vec<Value>,
    items: Vec<Value>,
    inventory: Vec<Value>,
    activate: bool,
}

#[derive(Default)]
struct LinkOptions {
    alias: Option<Value>,
    skip: Option<String>,
    foreign_only: bool,
    target: Option<String>,
    source_client: Option<&'static str>,
    group: Option<String>,
    required: bool,
}

struct Review {
    input: Value,
    binding: Vec<Value>,
    rows: Vec<Value>,
    links: Vec<LinkOp>,
    expires: i64,
}

struct Installation {
    source: Option<Value>,
    content: Option<String>,
    rewrite: Option<Rewrite>,
}

pub struct PersonalWorkflows {
    port: Arc<dyn PersonalLibraryPort>,
    context: Arc<dyn Context>,
    reviews: Mutex<Vec<(String, Review)>>,
}

impl PersonalWorkflows {
    pub fn new(port: Arc<dyn PersonalLibraryPort>, context: Arc<dyn Context>) -> Self {
        PersonalWorkflows {
            port,
            context,
            reviews: Mutex::new(Vec::new()),
        }
    }

    fn device(&self) -> Value {
        match self.context.state().get("personalLibrary") {
            Some(value) if !value.is_null() => value.clone(),
            _ => empty_device(),
        }
    }

    fn current(&self) -> Outcome<Option<Value>> {
        self.port.active(&self.device(), true)
    }

    fn now_millis(&self) -> i64 {
        parse_millis(&self.context.now()).unwrap_or(0)
    }

    pub fn configured(&self) -> bool {
        truthy(self.device().get("active"))
    }

    fn with_ledger(&self, root: &Value, local: &Value, items: &[Value]) -> Vec<Value> {
        let mut all: Vec<Value> = items.to_vec();
        let known: HashSet<&str> = items.iter().map(id_of).collect();
        let links = owner(local, text(at(root, "value"), "id"))
            .and_then(|library| library.get("links"))
            .and_then(Value::as_object);
        for (id, records) in links.into_iter().flatten() {
            if known.contains(id.as_str()) {
                continue;
            }
            let name = records
                .as_object()
                .into_iter()
                .flat_map(|map| map.values())
                .find(|record| truthy(record.get("name")))
                .map(|record| text(record, "name").to_string());
            if let Some(name) = name {
                all.push(json!({
                    "id": id,
                    "name": name,
                    "folder": self.port.target(root, &name),
                    "selection": null,
                    "status": "untracked"
                }));
            }
        }
        all
    }

    fn profiles(&self) -> Outcome<Vec<Value>> {
        CLIENTS
            .iter()
            .map(|client| self.port.client_root(client))
            .collect()
    }

    fn profile<'a>(profiles: &'a [Value], client: &str) -> &'a Value {
        let index = CLIENTS.iter().position(|name| *name == client).unwrap_or(0);
        &profiles[index]
    }

    pub fn settings(&self) -> Outcome<Value> {
        let local = self.device();
        let root = self.port.active(&local, false)?;
        let has_value = root
            .as_ref()
            .is_some_and(|found| !at(found, "value").is_null());
        let candidates = match (&root, has_value) {
            (Some(found), true) => {
                let items = self.port.inventory(found)?;
                self.with_ledger(found, &local, &items)
            }
            _ => Vec::new(),
        };
        let destinations = self.profiles()?;
        let local_clients = at(&local, "clients");
        let mut available = Vec::new();
        for client in CLIENTS {
            let profile = Self::profile(&destinations, client);
            let connection = local_clients.get(client).filter(|value| !value.is_null());
            let mut entry = Map::new();
            entry.insert("id".into(), json!(client));
            entry.insert("name".into(), json!(client_name(client)));
            entry.insert("path".into(), at(profile, "directory").clone());
            entry.insert("connected".into(), json!(connection.is_some()));
            entry.insert(
                "automatic".into(),
                json!(automatic_compatibility(connection)),
            );
            entry.insert("detected".into(), at(profile, "detected").clone());
            entry.insert(
                "evidence".into(),
                connection
                    .and_then(|value| value.get("evidence"))
                    .filter(|value| !value.is_null())
                    .cloned()
                    .unwrap_or_else(|| json!({})),
            );
            entry.insert("safe".into(), at(profile, "safe").clone());
            if let Some(error) = profile.get("error") {
                entry.insert("error".into(), error.clone());
            }
            entry.insert("documented".into(), json!(client == "claude"));
            available.push(Value::Object(entry));
        }
        let mut skills = Vec::new();
        for item in &candidates {
            let desired = if truthy(item.get("selection")) {
                targets(at(item, "selection"), local_clients, true)
            } else {
                Vec::new()
            };
            let mut links = Vec::new();
            for client in CLIENTS {
                let profile = Self::profile(&destinations, client);
                let found_root = root.as_ref().unwrap_or(&NULL);
                let ownership = link_owner(&local, found_root, id_of(item), client);
                let link = self.port.link(profile, item, ownership)?;
                let mut entry = Map::new();
                entry.insert("client".into(), json!(client));
                entry.insert("path".into(), at(&link, "file").clone());
                if let Some(target) = link.get("target") {
                    entry.insert("target".into(), target.clone());
                }
                entry.insert("status".into(), at(&link, "status").clone());
                entry.insert("desired".into(), json!(desired.contains(&client)));
                entry.insert("owned".into(), json!(flag(&link, "owned")));
                entry.insert(
                    "connected".into(),
                    json!(local_clients.get(client).is_some_and(|v| !v.is_null())),
                );
                entry.insert("runtime".into(), json!("unverified"));
                links.push(Value::Object(entry));
            }
            skills.push(json!({
                "id": at(item, "id"),
                "name": at(item, "name"),
                "folder": at(item, "folder"),
                "status": at(item, "status"),
                "selection": at(item, "selection"),
                "links": links
            }));
        }
        let active_root = deep(&local, &["active", "root"]);
        Ok(json!({
            "root": if active_root.is_null() { Value::Null } else { active_root.clone() },
            "libraryId": root.as_ref().map_or(Value::Null, |found| at(at(found, "value"), "id").clone()),
            "error": root.as_ref().map_or(Value::Null, |found| at(found, "error").clone()),
            "recovery": self.port.recovery(),
            "clients": available,
            "skills": skills
        }))
    }

    pub fn browse_folders(&self, input: &Value) -> Outcome<Value> {
        self.port.browse_folders(input.get("path"))
    }

    fn link_plan(
        &self,
        plan: &mut Plan,
        item: &Value,
        client: &'static str,
        desired: bool,
        profile: &Value,
        options: LinkOptions,
    ) -> Outcome<()> {
        let record = link_owner(&plan.local, &plan.root, id_of(item), client).cloned();
        let actual = self.port.link(profile, item, record.as_ref())?;
        let status_of = text(&actual, "status").to_string();
        if options.foreign_only && status_of != "foreign-matching" {
            return Ok(());
        }
        let target = options
            .target
            .clone()
            .unwrap_or_else(|| text(item, "folder").to_string());
        let mut operation: Option<&str> = None;
        let mut status = status_of.clone();
        let mut message: Option<String> = None;
        let owned = flag(&actual, "owned");
        if let Some(alias) = &options.alias {
            if at(profile, "safe") != &json!(true)
                || !self.port.equal(at(&actual, "found"), at(alias, "found"))
                || !self.port.equal(at(profile, "parent"), at(alias, "parent"))
            {
                return Err(stale());
            }
            operation = Some(if desired { "retarget" } else { "remove" });
            status = "legacy-alias".into();
        } else if let Some(skip) = &options.skip {
            status = "pending".into();
            message = Some(skip.clone());
        } else if owned && (!desired || text(&actual, "target") != target) {
            operation = Some(if desired { "retarget" } else { "remove" });
        } else if desired && status_of == "missing" {
            operation = Some("create");
        } else if status_of == "conflict" || status_of == "unsafe" {
            message = Some(
                actual
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("An existing folder or link occupies this path.")
                    .to_string(),
            );
        } else if status_of == "foreign-matching" {
            message = Some(
                if desired {
                    "Existing link points here. It remains under its current ownership."
                } else {
                    "This external link will remain in place. The client may still load this skill."
                }
                .to_string(),
            );
        }
        if operation == Some("create") && options.source_client == Some(client) {
            operation = None;
        }
        if options.source_client == Some(client) && desired && options.alias.is_none() {
            operation = Some("create");
            status = "native-move".into();
            message = Some("The reviewed original moves before this link is created.".into());
        }
        let connection = deep(&plan.local, &["clients", client]);
        let trial = desired && !connection.is_null() && !automatic_compatibility(Some(connection));
        let mut row = Map::new();
        row.insert(
            "id".into(),
            json!(format!("link:{}:{}", id_of(item), client)),
        );
        row.insert(
            "label".into(),
            json!(format!("{} · {}", client_name(client), text(item, "name"))),
        );
        row.insert("path".into(), at(&actual, "file").clone());
        row.insert("target".into(), json!(target));
        row.insert("status".into(), json!(status));
        if let Some(group) = &options.group {
            row.insert("group".into(), json!(group));
        }
        if options.required && operation.is_some() {
            row.insert("required".into(), json!(true));
        }
        row.insert("checked".into(), json!(!trial && options.alias.is_none()));
        row.insert("enabled".into(), json!(operation.is_some()));
        let shown = if let Some(alias) = &options.alias {
            let found = text(at(alias, "found"), "target");
            Some(if desired {
                format!("Replace the reviewed link to {found} and manage the new link.")
            } else {
                format!("Remove the reviewed link to {found} as part of the move.")
            })
        } else {
            message.or_else(|| {
                (trial && operation.is_some())
                    .then(|| "Trial link. Runtime loading is unverified.".to_string())
            })
        };
        if let Some(shown) = shown {
            row.insert("message".into(), json!(shown));
        }
        if let Some(operation) = operation {
            row.insert("operation".into(), json!(operation));
        }
        let row = Value::Object(row);
        plan.rows.push(row.clone());
        let fact = json!([
            at(profile, "safe"),
            physical(at(profile, "parent")),
            at(profile, "missing"),
            physical(at(&actual, "found")),
            physical(at(item, "info")),
            finding(at(item, "mainInfo")),
            operation,
            target
        ]);
        plan.links.push(LinkOp {
            row,
            client,
            profile: profile.clone(),
            file: text(&actual, "file").to_string(),
            skill: item.clone(),
            operation: operation.map(str::to_string),
            found: at(&actual, "found").clone(),
            target,
            fact,
        });
        Ok(())
    }

    fn entry_in(&self, plan: &Plan, id: &str) -> Outcome<Value> {
        plan.items
            .iter()
            .find(|value| id_of(value) == id)
            .cloned()
            .ok_or_else(|| Fail::new("The skill is no longer available. Refresh the files.", 404))
    }

    fn manifest_with(&self, plan: &mut Plan, entries: &[Value]) -> Outcome<()> {
        let mut value = plan.root.get("value").cloned().unwrap_or(Value::Null);
        if let Some(map) = value.as_object_mut() {
            map.insert("skills".into(), Value::Array(entries.to_vec()));
        } else {
            value = json!({ "skills": entries });
        }
        let value = validate_manifest(&value)?;
        plan.steps.push(self.port.manifest_step(&plan.root, &value));
        Ok(())
    }

    fn prepare_root(&self, plan: &mut Plan, input: &Value) -> Outcome<()> {
        let destination = self.port.inspect_root(at(input, "path"))?;
        plan.binding.push(root_fact(&destination));
        if text(input, "action") == "open" {
            let value = at(&destination, "value");
            if value.is_null()
                || !deep(&destination, &["skills", "missing"])
                    .as_array()
                    .is_none_or(Vec::is_empty)
            {
                return Err(conflict(
                    "Choose an existing library with a manifest and a skills folder.",
                ));
            }
            let library_id = text(value, "id").to_string();
            if let Some(known) = owner(&plan.local, &library_id) {
                let known_root = text(known, "root");
                if !known_root.is_empty() && known_root != text(&destination, "root") {
                    let previous = self.port.inspect_root(&json!(known_root))?;
                    if text(at(&previous, "value"), "id") == library_id {
                        return Err(conflict(
                            "This library is already registered at another location. Use Relocate to move it.",
                        ));
                    }
                }
            }
            let seen = self.context.overview()?;
            let assets = self.port.inventory(&destination)?;
            for item in list(value, "skills") {
                let physical_item = assets.iter().find(|asset| id_of(asset) == id_of(item));
                let main = physical_item
                    .and_then(|asset| asset.get("main"))
                    .and_then(Value::as_str);
                if list(&seen, "skills")
                    .iter()
                    .any(|other| id_of(other) == id_of(item) && Some(text(other, "path")) != main)
                {
                    return Err(conflict(format!(
                        "A skill ID is already used by a different original: {}",
                        text(item, "path")
                    )));
                }
                let libraries = at(&plan.local, "libraries").as_object();
                if libraries.into_iter().flatten().any(|(id, other)| {
                    *id != library_id
                        && list(other, "ids")
                            .iter()
                            .any(|known| known.as_str() == Some(id_of(item)))
                }) {
                    return Err(conflict(format!(
                        "A skill ID already belongs to another library: {}",
                        text(item, "path")
                    )));
                }
            }
            plan.root = destination.clone();
            plan.rows.push(final_row(
                "root",
                "Open library",
                &[("path", at(&destination, "root").clone())],
            ));
            for item in &assets {
                plan.rows.push(json!({
                    "id": format!("inventory:{}", id_of(item)),
                    "label": at(item, "name"),
                    "path": at(item, "folder"),
                    "status": at(item, "status"),
                    "enabled": false
                }));
            }
            let entries = list(value, "skills").to_vec();
            set_ids(&mut plan.local, &destination, &entries);
        } else {
            if !at(&destination, "value").is_null() {
                return Err(conflict(
                    "That folder already has a library. Use Open existing library.",
                ));
            }
            let active = at(&plan.local, "active");
            if truthy(Some(active))
                && self
                    .port
                    .overlaps(text(&destination, "root"), text(active, "root"))
            {
                return Err(conflict(
                    "Choose a destination separate from the current library.",
                ));
            }
            let manifest = json!({ "version": 1, "id": at(input, "libraryId"), "skills": [] });
            plan.steps
                .extend(self.port.directory_steps(at(&destination, "skills")));
            plan.steps
                .push(self.port.manifest_step(&destination, &manifest));
            let mut root = destination.clone();
            if let Some(map) = root.as_object_mut() {
                map.insert("value".into(), manifest);
            }
            plan.root = root;
            plan.rows.push(final_row(
                "root",
                "Create library manifest",
                &[("path", at(&destination, "manifest").clone())],
            ));
            for item in self.port.inventory(&plan.root)? {
                plan.rows.push(json!({
                    "id": format!("inventory:{}", id_of(&item)),
                    "label": at(&item, "name"),
                    "path": at(&item, "folder"),
                    "status": "pending",
                    "enabled": false
                }));
            }
        }
        plan.activate = true;
        Ok(())
    }

    fn relocate(&self, plan: &mut Plan, input: &Value) -> Outcome<()> {
        let source = plan.root.clone();
        let destination = self.port.inspect_root(at(input, "path"))?;
        let overlapping = at(&plan.local, "libraries")
            .as_object()
            .into_iter()
            .flatten()
            .any(|(_, library)| {
                self.port
                    .overlaps(text(&destination, "root"), text(library, "root"))
            });
        if !at(&destination, "value").is_null() || overlapping {
            return Err(conflict(
                "Choose a destination separate from every known library.",
            ));
        }
        for candidate in self.port.inventory(&destination)? {
            if text(&candidate, "status") == "pending" {
                return Err(conflict(format!(
                    "A skill already exists at the destination: {}",
                    text(&candidate, "folder")
                )));
            }
        }
        plan.binding.push(root_fact(&destination));
        plan.rows.push(final_row(
            "root",
            "Move library manifest",
            &[
                ("path", at(&source, "manifest").clone()),
                ("target", at(&destination, "manifest").clone()),
            ],
        ));
        plan.steps
            .extend(self.port.directory_steps(at(&destination, "skills")));
        let snapshot = self.context.overview()?;
        let destinations = self.profiles()?;
        for item in self
            .with_ledger(&source, &plan.local, &plan.items)
            .iter()
            .filter(|item| text(item, "status") == "untracked")
        {
            for client in CLIENTS {
                let ownership = link_owner(&plan.local, &source, id_of(item), client);
                let actual =
                    self.port
                        .link(Self::profile(&destinations, client), item, ownership)?;
                if flag(&actual, "owned") {
                    return Err(conflict(format!(
                        "Review the pending link before relocating: {}",
                        text(&actual, "file")
                    )));
                }
            }
        }
        for item in plan.items.clone() {
            if at(&item, "main").is_null() {
                return Err(conflict(format!(
                    "Restore the registered skill folder before relocating: {}",
                    text(&item, "folder")
                )));
            }
            let contents = self.port.tree(text(&item, "folder"))?;
            let target = self.port.target(&destination, text(&item, "name"));
            if self.port.entry(&target)?.is_some() {
                return Err(conflict(format!("The destination is occupied: {target}")));
            }
            plan.binding.push(json!([
                at(&item, "id"),
                at(&contents, "version"),
                finding(at(&contents, "source")),
                target
            ]));
            let catalog_item = list(&snapshot, "skills")
                .iter()
                .find(|value| id_of(value) == id_of(&item));
            let mut aliases = catalog_item.map_or_else(Vec::new, |found| {
                alias_folders(list(found, "locations"), text(&item, "main"))
            });
            for client in CLIENTS {
                let profile = Self::profile(&destinations, client);
                let ownership = link_owner(&plan.local, &source, id_of(&item), client);
                let actual = self.port.link(profile, &item, ownership)?;
                if flag(&actual, "owned") {
                    aliases.retain(|folder| folder != text(&actual, "file"));
                    self.link_plan(
                        plan,
                        &item,
                        client,
                        true,
                        profile,
                        LinkOptions {
                            target: Some(target.clone()),
                            required: true,
                            ..Default::default()
                        },
                    )?;
                }
            }
            if let Some(first) = aliases.first() {
                return Err(conflict(format!(
                    "Relocation would break an unowned link: {first}"
                )));
            }
            plan.rows.push(final_row(
                &format!("move:{}", id_of(&item)),
                text(&item, "name"),
                &[
                    ("path", at(&item, "folder").clone()),
                    ("target", json!(target)),
                ],
            ));
            plan.steps.push(self.port.move_step(
                text(&item, "folder"),
                &target,
                at(&contents, "source"),
                at(&destination, "skills"),
                None,
            )?);
        }
        plan.steps
            .push(self.port.manifest_step(&destination, at(&source, "value")));
        plan.steps.push(json!({
            "kind": "unlink",
            "file": at(&source, "manifest"),
            "before": at(&source, "stat"),
            "parent": deep(&source, &["location", "parent"]),
            "previous": at(&source, "raw")
        }));
        let mut root = destination.clone();
        if let Some(map) = root.as_object_mut() {
            map.insert("value".into(), at(&source, "value").clone());
        }
        plan.root = root;
        plan.activate = true;
        Ok(())
    }

    fn prepare_skill(&self, plan: &mut Plan, input: &Value) -> Outcome<()> {
        let action = text(input, "action").to_string();
        let mut aliases: Vec<Value> = Vec::new();
        let mut source_client: Option<&'static str> = None;
        let value = selection(input.get("selection"))?;
        let item: Value;
        if action == "adopt" {
            let snapshot = self.context.overview()?;
            let initial = list(&snapshot, "skills")
                .iter()
                .find(|skill| id_of(skill) == text(input, "id"))
                .cloned()
                .ok_or_else(|| Fail::new("The skill is no longer available.", 404))?;
            let original = self.port.adoption(&initial)?;
            if !list(&original, "aliases").is_empty() && !flag(input, "migrateAliases") {
                return Err(conflict(
                    "This skill has client links. Choose “Review existing client aliases” to include their exact paths in the review.",
                ));
            }
            aliases = list(&original, "aliases").to_vec();
            source_client = CLIENTS.iter().copied().find(|client| {
                let root = json!({ "skills": { "directory": self.port.endpoint(client) } });
                self.port.target(&root, text(&original, "name")) == text(&original, "folder")
            });
            let folder = self.port.target(&plan.root, text(&original, "name"));
            if self.port.entry(&folder)?.is_some() {
                return Err(conflict(format!("The library already contains: {folder}")));
            }
            item = json!({
                "id": at(&initial, "id"),
                "name": at(&original, "name"),
                "relative": format!("skills/{}", text(&original, "name")),
                "folder": folder
            });
            plan.rows.push(final_row(
                "skill",
                "Move original folder",
                &[
                    ("path", at(&original, "folder").clone()),
                    ("target", json!(folder)),
                ],
            ));
            let alias_facts: Vec<Value> = aliases
                .iter()
                .map(|alias| {
                    json!([
                        at(alias, "file"),
                        physical(at(alias, "found")),
                        physical(at(alias, "parent"))
                    ])
                })
                .collect();
            plan.binding.push(json!([
                at(&initial, "id"),
                at(&original, "version"),
                finding(at(&original, "source")),
                alias_facts
            ]));
            plan.steps.push(self.port.move_step(
                text(&original, "folder"),
                &folder,
                at(&original, "source"),
                at(&plan.root, "skills"),
                None,
            )?);
            object_mut(&mut plan.local, "adoptedIds").insert(id_of(&initial).into(), json!(true));
        } else {
            item = self.entry_in(plan, text(input, "id"))?;
            let wanted = if action == "register" {
                "pending"
            } else {
                "registered"
            };
            if text(&item, "status") != wanted {
                return Err(conflict(
                    "This skill is unavailable for the selected operation.",
                ));
            }
            let contents = self.port.tree(text(&item, "folder"))?;
            plan.binding.push(json!([
                at(&item, "id"),
                at(&item, "status"),
                at(&contents, "version"),
                finding(at(&contents, "source"))
            ]));
            plan.rows.push(final_row(
                "skill",
                if action == "register" {
                    "Register library folder"
                } else {
                    "Save client selection"
                },
                &[("path", at(&item, "folder").clone())],
            ));
        }

        let mut entries: Vec<Value> = list(at(&plan.root, "value"), "skills")
            .iter()
            .filter(|entry| id_of(entry) != id_of(&item))
            .cloned()
            .collect();
        entries.push(json!({
            "id": at(&item, "id"),
            "path": at(&item, "relative"),
            "selection": value
        }));
        self.manifest_with(plan, &entries)?;
        let root = plan.root.clone();
        set_ids(&mut plan.local, &root, &entries);
        let destinations = self.profiles()?;
        let desired = targets(&value, at(&plan.local, "clients"), true);
        for client in CLIENTS {
            let alias = aliases
                .iter()
                .find(|candidate| text(candidate, "client") == client)
                .cloned();
            let existing = link_owner(&plan.local, &plan.root, id_of(&item), client).is_some();
            let foreign_only = !desired.contains(&client) && alias.is_none() && !existing;
            if foreign_only
                && !(action == "policy"
                    && selects_client(at(&item, "selection"), client)
                    && !selects_client(&value, client))
            {
                continue;
            }
            let required = alias.is_some();
            self.link_plan(
                plan,
                &item,
                client,
                desired.contains(&client),
                Self::profile(&destinations, client),
                LinkOptions {
                    alias,
                    source_client,
                    required,
                    foreign_only,
                    ..Default::default()
                },
            )?;
        }
        Ok(())
    }

    fn prepare_imports(
        &self,
        plan: &mut Plan,
        input: &Value,
        profile: &Value,
        selected: Option<&HashSet<String>>,
    ) -> Outcome<()> {
        let client = CLIENTS
            .iter()
            .copied()
            .find(|name| *name == text(input, "client"))
            .unwrap_or("");
        if let Some(selected) = selected {
            if !selected.iter().any(|id| id.starts_with("adopt:")) {
                return Ok(());
            }
        }
        plan.inventory = plan
            .inventory
            .iter()
            .map(|candidate| {
                if text(candidate, "kind") == "link" {
                    let mut next = candidate.clone();
                    next["message"] = json!("Only original skill folders can be imported.");
                    next
                } else {
                    candidate.clone()
                }
            })
            .collect();
        let native: Vec<Value> = plan
            .inventory
            .iter()
            .filter(|candidate| text(candidate, "kind") == "native")
            .cloned()
            .collect();
        if native.is_empty() {
            return Ok(());
        }
        let snapshot = self.context.overview()?;
        let by_path: Vec<(&str, &Value)> = list(&snapshot, "skills")
            .iter()
            .map(|skill| (text(skill, "path"), skill))
            .collect();
        let mut names: HashSet<String> = self
            .port
            .library_names(&plan.root)?
            .iter()
            .map(|name| portable_name(name))
            .collect();
        for item in &plan.items {
            names.insert(portable_name(text(item, "name")));
        }
        let mut source_names: HashSet<String> = HashSet::new();
        for item in &native {
            let name = portable_name(text(item, "name"));
            if source_names.contains(&name) {
                names.insert(name.clone());
            }
            source_names.insert(name);
        }
        let mut reserved: HashSet<String> = HashSet::new();
        for library in at(&plan.local, "libraries")
            .as_object()
            .into_iter()
            .flat_map(|m| m.values())
        {
            for id in list(library, "ids") {
                reserved.insert(id.as_str().unwrap_or("").to_string());
            }
        }
        for archive in list(&self.context.state(), "archives") {
            reserved.insert(text(archive, "skillId").to_string());
        }
        let value = selection(Some(&if text(input, "importMode") == "client" {
            json!({ "mode": "explicit", "clients": [client] })
        } else {
            json!({ "mode": "all" })
        }))?;
        let other_clients: Vec<&'static str> = targets(&value, at(&plan.local, "clients"), true)
            .into_iter()
            .filter(|target| *target != client)
            .collect();
        let destinations = self.profiles()?;
        let mut skipped: Vec<Value> = Vec::new();
        let candidates = plan.inventory.clone();
        for candidate in &candidates {
            if text(candidate, "kind") != "native" {
                skipped.push(candidate.clone());
                continue;
            }
            let wanted = format!("{}/SKILL.md", text(candidate, "path"));
            let item = by_path
                .iter()
                .find(|(path, _)| *path == wanted)
                .map(|(_, skill)| *skill);
            if let Some(selected) = selected {
                let id = item.map_or("undefined", |skill| id_of(skill));
                if !selected.contains(&format!("adopt:{id}")) {
                    continue;
                }
            }
            let target = self.port.target(&plan.root, text(candidate, "name"));
            let attempt = (|| -> Outcome<(Value, Value)> {
                let item = item
                    .filter(|skill| flag(at(skill, "library"), "adoptable"))
                    .ok_or_else(|| conflict("This folder is unavailable for adoption."))?;
                if names.contains(&portable_name(text(candidate, "name")))
                    || self.port.entry(&target)?.is_some()
                {
                    return Err(conflict(format!(
                        "A skill or folder has the same library destination: {target}"
                    )));
                }
                if reserved.contains(id_of(item)) {
                    return Err(conflict(
                        "This skill ID already belongs to a library or archive.",
                    ));
                }
                let original = self.port.adoption(item)?;
                if !list(&original, "aliases").is_empty() {
                    return Err(conflict(
                        "This skill already has links in other locations. Open the skill to review adoption individually.",
                    ));
                }
                let step = self.port.move_step(
                    text(&original, "folder"),
                    &target,
                    at(&original, "source"),
                    at(&plan.root, "skills"),
                    Some(&json!({
                        "version": at(&original, "version"),
                        "parent": at(profile, "parent")
                    })),
                )?;
                Ok((original, step))
            })();
            let (original, step) = match attempt {
                Ok(done) => done,
                Err(error) => {
                    let tolerated = error.status == Some(403)
                        || error.status == Some(409)
                        || ["ENOENT", "EACCES", "EPERM"]
                            .iter()
                            .any(|code| error.is_code(code));
                    if !tolerated {
                        return Err(error);
                    }
                    let mut next = candidate.clone();
                    next["message"] = json!(error.message);
                    skipped.push(next);
                    continue;
                }
            };
            let item = item.unwrap_or(&NULL);
            let skill = json!({
                "id": at(item, "id"),
                "name": at(candidate, "name"),
                "folder": target
            });
            let row = json!({
                "id": format!("adopt:{}", id_of(&skill)),
                "operation": "adopt",
                "label": at(&skill, "name"),
                "path": at(&original, "folder"),
                "target": target,
                "enabled": true,
                "checked": automatic_compatibility(plan.local.get("clients").and_then(|c| c.get(client)))
            });
            plan.rows.push(row.clone());
            plan.imports.push(Import {
                row: row.clone(),
                step,
                entry: json!({
                    "id": at(&skill, "id"),
                    "path": format!("skills/{}", text(&skill, "name")),
                    "selection": value
                }),
            });
            plan.links.push(LinkOp {
                row: row.clone(),
                client,
                profile: profile.clone(),
                file: text(&original, "folder").to_string(),
                skill: skill.clone(),
                operation: Some("create".into()),
                found: Value::Null,
                target: target.clone(),
                fact: json!([
                    at(&original, "folder"),
                    target,
                    finding(at(&original, "source")),
                    at(&original, "version")
                ]),
            });
            for other in &other_clients {
                self.link_plan(
                    plan,
                    &skill,
                    other,
                    true,
                    Self::profile(&destinations, other),
                    LinkOptions {
                        group: Some(id_of(&row).to_string()),
                        ..Default::default()
                    },
                )?;
            }
        }
        plan.inventory = skipped;
        Ok(())
    }

    fn prepare_client(
        &self,
        plan: &mut Plan,
        input: &Value,
        selected: Option<&HashSet<String>>,
    ) -> Outcome<()> {
        let Some(client) = CLIENTS
            .iter()
            .copied()
            .find(|name| input.get("client").and_then(Value::as_str) == Some(*name))
        else {
            return Err(Fail::bad("Select a supported client."));
        };
        let profile = self.port.client_root(client)?;
        let connecting = text(input, "action") == "connect";
        if let Some(mode) = input.get("importMode") {
            if !connecting || !matches!(mode.as_str(), Some("client") | Some("all")) {
                return Err(Fail::bad(
                    "Choose this client or all connected clients for imported skills.",
                ));
            }
        }
        if at(&profile, "safe") != &json!(true) && connecting {
            return Err(conflict(text(&profile, "error")));
        }
        if connecting {
            let evidence = compatibility(client, input.get("evidence"), at(input, "reviewedAt"))?;
            let key = match evidence.get("surface").and_then(Value::as_str) {
                Some(surface) => surface.to_string(),
                None if flag(&evidence, "documented") => "documented".into(),
                None => "general".into(),
            };
            let mut merged = deep(&plan.local, &["clients", client, "evidence"])
                .as_object()
                .cloned()
                .unwrap_or_default();
            merged.insert(key, evidence.clone());
            let mut connection = Map::new();
            if let Some(status) = evidence.get("status").filter(|s| truthy(Some(s))) {
                connection.insert("status".into(), status.clone());
            }
            connection.insert("evidence".into(), Value::Object(merged));
            object_mut(&mut plan.local, "clients").insert(client.into(), Value::Object(connection));
        } else {
            let clients = object_mut(&mut plan.local, "clients");
            if clients.get(client).is_none_or(Value::is_null) {
                return Err(conflict("That client is already disconnected."));
            }
            clients.remove(client);
        }
        plan.inventory = self.port.client_inventory(&profile)?;
        if connecting {
            let mut visible = Vec::new();
            for entry in plan.inventory.clone() {
                let registered = if text(&entry, "kind") == "link" {
                    plan.items.iter().find(|item| {
                        !at(item, "main").is_null()
                            && truthy(item.get("selection"))
                            && text(item, "name") == text(&entry, "name")
                    })
                } else {
                    None
                };
                let ownership = registered
                    .and_then(|item| link_owner(&plan.local, &plan.root, id_of(item), client));
                match (registered, ownership) {
                    (Some(item), Some(record)) => {
                        let link = self.port.link(&profile, item, Some(record))?;
                        if text(&link, "status") != "owned" {
                            visible.push(entry);
                        }
                    }
                    _ => visible.push(entry),
                }
            }
            plan.inventory = visible;
        }
        plan.binding.push(json!([
            client,
            at(&profile, "safe"),
            physical(at(&profile, "parent")),
            at(&profile, "missing")
        ]));
        plan.rows.push(final_row(
            "client",
            &format!(
                "{} {}",
                if connecting { "Connect" } else { "Disconnect" },
                client_name(client)
            ),
            &[("path", at(&profile, "directory").clone())],
        ));
        if connecting && truthy(input.get("importMode")) {
            self.prepare_imports(plan, input, &profile, selected)?;
        }
        let candidates = if connecting {
            plan.items.clone()
        } else {
            self.with_ledger(&plan.root, &plan.local, &plan.items)
        };
        for item in candidates {
            if connecting
                && (at(&item, "main").is_null()
                    || !truthy(item.get("selection"))
                    || !selects_client(at(&item, "selection"), client))
            {
                continue;
            }
            if !connecting && link_owner(&plan.local, &plan.root, id_of(&item), client).is_none() {
                continue;
            }
            self.link_plan(
                plan,
                &item,
                client,
                connecting,
                &profile,
                LinkOptions {
                    required: !connecting,
                    ..Default::default()
                },
            )?;
        }
        Ok(())
    }

    fn reconcile(&self, plan: &mut Plan, input: &Value) -> Outcome<()> {
        let items = if truthy(input.get("id")) {
            vec![self.entry_in(plan, text(input, "id"))?]
        } else {
            self.with_ledger(&plan.root, &plan.local, &plan.items)
        };
        let destinations = self.profiles()?;
        for item in items {
            let desired = if truthy(item.get("selection")) {
                targets(at(&item, "selection"), at(&plan.local, "clients"), true)
            } else {
                Vec::new()
            };
            for client in CLIENTS {
                if !desired.contains(&client)
                    && link_owner(&plan.local, &plan.root, id_of(&item), client).is_none()
                {
                    continue;
                }
                let skip = (at(&item, "main").is_null() && desired.contains(&client))
                    .then(|| "The original skill folder is missing.".to_string());
                self.link_plan(
                    plan,
                    &item,
                    client,
                    desired.contains(&client),
                    Self::profile(&destinations, client),
                    LinkOptions {
                        skip,
                        ..Default::default()
                    },
                )?;
            }
        }
        Ok(())
    }

    fn prepare(&self, input: &Value, selected: Option<&HashSet<String>>) -> Outcome<Plan> {
        self.port.assert_ready()?;
        let local = self.device();
        let mut plan = Plan {
            binding: vec![at(&local, "active").clone()],
            local,
            ..Default::default()
        };
        let action = text(input, "action");
        if action == "create" || action == "open" {
            self.prepare_root(&mut plan, input)?;
            return Ok(plan);
        }
        plan.root = self
            .current()?
            .ok_or_else(|| conflict("Choose a library folder in Settings first."))?;
        plan.binding.push(root_fact(&plan.root));
        plan.binding.push(at(&self.device(), "clients").clone());
        plan.items = self.port.inventory(&plan.root)?;
        match action {
            "relocate" => self.relocate(&mut plan, input)?,
            "connect" | "disconnect" => self.prepare_client(&mut plan, input, selected)?,
            "adopt" | "register" | "policy" => self.prepare_skill(&mut plan, input)?,
            "reconcile" => self.reconcile(&mut plan, input)?,
            _ => return Err(Fail::bad("Unknown library operation.")),
        }
        Ok(plan)
    }

    pub fn review(&self, payload: &Value) -> Outcome<Value> {
        let mut input = payload.as_object().cloned().unwrap_or_default();
        input.insert("libraryId".into(), json!(self.context.new_id()));
        input.insert("reviewedAt".into(), json!(self.context.now()));
        let input = Value::Object(input);
        let plan = self.prepare(&input, None)?;
        let token = self.context.new_id();
        let now = self.now_millis();
        let mut reviews = self.reviews.lock().unwrap_or_else(|e| e.into_inner());
        reviews.retain(|(_, review)| review.expires > now);
        if reviews.len() >= REVIEW_LIMIT {
            reviews.remove(0);
        }
        let result = json!({
            "token": token,
            "action": at(&input, "action"),
            "rows": plan.rows,
            "inventory": plan.inventory
        });
        reviews.push((
            token,
            Review {
                input,
                binding: plan.binding,
                rows: plan.rows,
                links: plan.links,
                expires: now + REVIEW_LIFETIME,
            },
        ));
        Ok(result)
    }

    pub fn apply(&self, input: &Value) -> Outcome<Value> {
        let token = input.get("token").and_then(Value::as_str);
        let review = {
            let mut reviews = self.reviews.lock().unwrap_or_else(|e| e.into_inner());
            token
                .and_then(|token| reviews.iter().position(|(key, _)| key == token))
                .map(|index| reviews.remove(index).1)
        };
        let Some(review) = review.filter(|review| review.expires > self.now_millis()) else {
            return Err(stale());
        };
        let enabled: HashSet<&str> = review
            .rows
            .iter()
            .filter(|row| flag(row, "enabled"))
            .map(id_of)
            .collect();
        let Some(Value::Array(chosen)) = input.get("rows") else {
            return Err(cancelled());
        };
        let mut selected: HashSet<String> = HashSet::new();
        for id in chosen {
            let Some(id) = id.as_str().filter(|id| enabled.contains(id)) else {
                return Err(cancelled());
            };
            if !selected.insert(id.to_string()) {
                return Err(cancelled());
            }
        }
        if review.rows.iter().any(|row| {
            (flag(row, "required") && !selected.contains(id_of(row)))
                || (flag(row, "group")
                    && selected.contains(id_of(row))
                    && !selected.contains(text(row, "group")))
        }) {
            return Err(cancelled());
        }
        let plan = self
            .prepare(&review.input, Some(&selected))
            .map_err(|error| {
                if error.status == Some(409) || error.status == Some(404) {
                    stale()
                } else {
                    error
                }
            })?;
        let bound = |binding: &[Value]| serde_json::to_string(binding).unwrap_or_default();
        if bound(&plan.binding) != bound(&review.binding)
            || plan
                .rows
                .iter()
                .any(|row| flag(row, "required") && !selected.contains(id_of(row)))
        {
            return Err(stale());
        }
        let mut pending: Vec<Value> = Vec::new();
        let chosen_links: Vec<&LinkOp> = review
            .links
            .iter()
            .filter(|link| selected.contains(id_of(&link.row)))
            .collect();
        for link in chosen_links {
            let current = plan
                .links
                .iter()
                .find(|candidate| id_of(&candidate.row) == id_of(&link.row));
            let same = current.is_some_and(|found| {
                serde_json::to_string(&found.fact).ok() == serde_json::to_string(&link.fact).ok()
            });
            if !same {
                if flag(&link.row, "required") || text(&link.row, "operation") == "adopt" {
                    return Err(stale());
                }
                pending.push(json!(id_of(&link.row)));
                selected.remove(id_of(&link.row));
            }
        }
        if !selected.is_empty() {
            self.run(plan, &selected, Map::new(), None)?;
        }
        let mut result = Map::new();
        result.insert("ok".into(), json!(true));
        result.insert("pending".into(), Value::Array(pending));
        if truthy(review.input.get("id")) {
            result.insert("id".into(), at(&review.input, "id").clone());
        }
        Ok(Value::Object(result))
    }

    fn run(
        &self,
        mut plan: Plan,
        selected: &HashSet<String>,
        extra: Map<String, Value>,
        install: Option<Installation>,
    ) -> Outcome<()> {
        let mut local = std::mem::take(&mut plan.local);
        let root = plan.root.clone();
        let library_id = text(at(&root, "value"), "id").to_string();
        let has_library = !at(&root, "value").is_null();
        let mut entries: Vec<Value> = list(at(&root, "value"), "skills").to_vec();
        let imports: Vec<&Import> = plan
            .imports
            .iter()
            .filter(|import| selected.contains(id_of(&import.row)))
            .collect();
        let mut steps = plan.steps.clone();
        if !imports.is_empty() {
            for imported in &imports {
                steps.push(imported.step.clone());
                entries.push(imported.entry.clone());
                object_mut(&mut local, "adoptedIds")
                    .insert(id_of(&imported.entry).into(), json!(true));
            }
            let mut holder = Plan {
                root: root.clone(),
                ..Default::default()
            };
            self.manifest_with_entries(&mut holder, &entries)?;
            steps.extend(holder.steps);
            set_ids(&mut local, &root, &entries);
        }
        let mut operations = steps;
        let mut initialized: HashSet<&str> = HashSet::new();
        if has_library {
            scope(&mut local, &root);
            for link in plan
                .links
                .iter()
                .filter(|link| selected.contains(id_of(&link.row)))
            {
                let operation = link.operation.as_deref();
                if operation == Some("create") && !initialized.contains(link.client) {
                    operations.extend(self.port.directory_steps(&link.profile));
                    initialized.insert(link.client);
                }
                if operation == Some("remove") || operation == Some("retarget") {
                    operations.push(json!({
                        "kind": "unlink",
                        "file": link.file,
                        "before": link.found,
                        "parent": at(&link.profile, "parent")
                    }));
                    if let Some(Value::Object(records)) = library_mut(&mut local, &library_id)
                        .get_mut("links")
                        .and_then(|links| links.get_mut(id_of(&link.skill)))
                    {
                        records.remove(link.client);
                    }
                }
                if operation == Some("create") || operation == Some("retarget") {
                    let mut step = Map::new();
                    step.insert("kind".into(), json!("link"));
                    step.insert("file".into(), json!(link.file));
                    step.insert("target".into(), json!(link.target));
                    step.insert("client".into(), json!(link.client));
                    step.insert("skillId".into(), at(&link.skill, "id").clone());
                    step.insert("skillName".into(), at(&link.skill, "name").clone());
                    if at(&link.profile, "missing")
                        .as_array()
                        .is_none_or(Vec::is_empty)
                    {
                        step.insert("parent".into(), at(&link.profile, "parent").clone());
                    }
                    operations.push(Value::Object(step));
                }
            }
        }
        let operation_id = self.context.new_id();
        let activate = plan.activate;
        let mut commit = |completed: &[Value]| -> Outcome<()> {
            if activate {
                let inspected = self.port.inspect_root(at(&root, "root"))?;
                local["active"] = self.port.library_root(&inspected);
            }
            for step in completed {
                if text(step, "kind") != "link" {
                    continue;
                }
                let file = text(step, "file");
                let record = json!({
                    "name": at(step, "skillName"),
                    "link": at(step, "staged"),
                    "parent": deep(step, &["parents", dirname_of(file)])
                });
                let library = library_mut(&mut local, &library_id);
                if !library.get("links").is_some_and(Value::is_object) {
                    library.insert("links".into(), json!({}));
                }
                if let Some(Value::Object(links)) = library.get_mut("links") {
                    if !links
                        .get(text(step, "skillId"))
                        .is_some_and(Value::is_object)
                    {
                        links.insert(text(step, "skillId").into(), json!({}));
                    }
                    if let Some(Value::Object(ledger)) = links.get_mut(text(step, "skillId")) {
                        ledger.insert(text(step, "client").into(), record);
                    }
                }
            }
            let mut next = self
                .context
                .state()
                .as_object()
                .cloned()
                .unwrap_or_default();
            for (key, value) in &extra {
                next.insert(key.clone(), value.clone());
            }
            next.insert("personalLibrary".into(), local.clone());
            next.insert("libraryOperation".into(), json!(operation_id));
            self.context.commit_state(Value::Object(next))
        };
        match install {
            Some(spec) => {
                let mut populate = |directory: &str| {
                    self.port.populate(
                        directory,
                        spec.source.as_ref(),
                        spec.content.as_deref(),
                        spec.rewrite.as_ref(),
                    )
                };
                self.port
                    .run(&operation_id, operations, &mut commit, Some(&mut populate))
            }
            None => self.port.run(&operation_id, operations, &mut commit, None),
        }
    }

    fn manifest_with_entries(&self, plan: &mut Plan, entries: &[Value]) -> Outcome<()> {
        self.manifest_with(plan, entries)
    }

    pub fn install(
        &self,
        request: PersonalInstall,
        content: Option<String>,
        copied_from: Option<Value>,
    ) -> Outcome<Value> {
        let root = self
            .current()?
            .ok_or_else(|| conflict("Choose a library folder in Settings first."))?;
        let local = self.device();
        let value = selection(request.selection.as_ref())?;
        let name = request.name.as_str();
        let skill = json!({
            "id": self.context.new_id(),
            "name": name,
            "folder": self.port.target(&root, name),
            "relative": format!("skills/{name}")
        });
        if self.port.entry(text(&skill, "folder"))?.is_some() {
            return Err(conflict("A skill folder already exists at this location."));
        }
        let mut plan = Plan {
            root: root.clone(),
            local,
            steps: vec![json!({
                "kind": "install",
                "file": at(&skill, "folder"),
                "parent": deep(&root, &["skills", "parent"])
            })],
            ..Default::default()
        };
        let mut entries: Vec<Value> = list(at(&root, "value"), "skills").to_vec();
        entries.push(json!({
            "id": at(&skill, "id"),
            "path": at(&skill, "relative"),
            "selection": value
        }));
        self.manifest_with(&mut plan, &entries)?;
        let mut local = std::mem::take(&mut plan.local);
        set_ids(&mut local, &root, &entries);
        plan.local = local;
        let chosen = targets(&value, at(&plan.local, "clients"), false);
        for client in chosen {
            let profile = self.port.client_root(client)?;
            self.link_plan(
                &mut plan,
                &skill,
                client,
                true,
                &profile,
                LinkOptions::default(),
            )?;
        }
        let mut extra = Map::new();
        if let Some(copied) = copied_from {
            let mut metadata = self
                .context
                .state()
                .get("metadata")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            metadata.insert(id_of(&skill).into(), json!({ "copiedFrom": copied }));
            extra.insert("metadata".into(), Value::Object(metadata));
        }
        let all = self.enabled_rows(&plan);
        self.run(
            plan,
            &all,
            extra,
            Some(Installation {
                source: request.source,
                content,
                rewrite: request.rewrite,
            }),
        )?;
        Ok(json!({ "id": at(&skill, "id") }))
    }

    fn enabled_rows(&self, plan: &Plan) -> HashSet<String> {
        plan.rows
            .iter()
            .filter(|row| flag(row, "enabled"))
            .map(|row| id_of(row).to_string())
            .collect()
    }

    pub fn retire(&self, item: &Value) -> Outcome<Value> {
        let root = self
            .current()?
            .ok_or_else(|| conflict("Choose a library folder in Settings first."))?;
        let local = self.device();
        let mut plan = Plan {
            items: self.port.inventory(&root)?,
            root: root.clone(),
            local,
            ..Default::default()
        };
        let skill = self.entry_in(&plan, id_of(item))?;
        if text(&skill, "status") != "registered" {
            return Err(conflict("Register the skill before retiring it."));
        }
        let contents = self.port.tree(text(&skill, "folder"))?;
        if flag(&contents, "nested") {
            return Err(conflict("The folder contains another skill."));
        }
        let mut aliases = alias_folders(list(item, "locations"), text(item, "path"));
        for client in CLIENTS {
            let profile = self.port.client_root(client)?;
            let ownership = link_owner(&plan.local, &root, id_of(item), client).cloned();
            let actual = self.port.link(&profile, &skill, ownership.as_ref())?;
            if !flag(&actual, "owned") {
                continue;
            }
            aliases.retain(|folder| folder != text(&actual, "file"));
            self.link_plan(
                &mut plan,
                &skill,
                client,
                false,
                &profile,
                LinkOptions::default(),
            )?;
        }
        if let Some(first) = aliases.first() {
            return Err(conflict(format!(
                "Retiring would break an unowned link: {first}"
            )));
        }
        let archive_id = self.context.new_id();
        let destination = self.port.archive_location(&archive_id)?;
        let previous: Vec<Value> = plan
            .links
            .iter()
            .filter(|link| flag(&link.row, "enabled"))
            .map(|link| json!(link.client))
            .collect();
        let archive = json!({
            "id": archive_id,
            "skillId": at(item, "id"),
            "name": at(item, "name"),
            "originalPath": at(&skill, "folder"),
            "originalParent": deep(&root, &["skills", "directory"]),
            "retiredAt": self.context.now(),
            "locations": at(item, "locations"),
            "directory": at(&destination, "directory"),
            "libraryId": deep(&root, &["value", "id"]),
            "entry": list(at(&root, "value"), "skills").iter().find(|entry| id_of(entry) == id_of(item)).cloned().unwrap_or(Value::Null),
            "previousClients": previous
        });
        let mut parent = destination.clone();
        let mut missing = list(&destination, "missing").to_vec();
        missing.pop();
        parent["missing"] = Value::Array(missing);
        plan.steps.extend(self.port.directory_steps(&parent));
        plan.steps.push(self.port.move_step(
            text(&skill, "folder"),
            text(&archive, "directory"),
            at(&contents, "source"),
            &parent,
            None,
        )?);
        let remaining: Vec<Value> = list(at(&root, "value"), "skills")
            .iter()
            .filter(|entry| id_of(entry) != id_of(item))
            .cloned()
            .collect();
        self.manifest_with(&mut plan, &remaining)?;
        let mut archives = list(&self.context.state(), "archives").to_vec();
        archives.push(archive);
        let mut extra = Map::new();
        extra.insert("archives".into(), Value::Array(archives));
        let all = self.enabled_rows(&plan);
        self.run(plan, &all, extra, None)?;
        Ok(json!({ "id": archive_id }))
    }

    pub fn restore(&self, archive: &Value) -> Outcome<Value> {
        let root = self.current()?;
        let Some(root) =
            root.filter(|found| text(at(found, "value"), "id") == text(archive, "libraryId"))
        else {
            return Err(conflict(
                "Open the library that owns this archive before restoring it.",
            ));
        };
        let entry = at(archive, "entry");
        let folder_name = text(entry, "path").get(7..).unwrap_or("").to_string();
        let folder = self.port.target(&root, &folder_name);
        if self.port.entry(&folder)?.is_some() {
            return Err(conflict("The restore location is occupied."));
        }
        let original = self.port.archive_location(text(archive, "id"))?;
        if text(&original, "directory") != text(archive, "directory")
            || !list(&original, "missing").is_empty()
        {
            return Err(conflict("The retired folder is missing."));
        }
        let contents = self.port.tree(text(&original, "directory"))?;
        let skill = json!({
            "id": at(archive, "skillId"),
            "name": folder_name,
            "folder": folder
        });
        let mut plan = Plan {
            root: root.clone(),
            local: self.device(),
            ..Default::default()
        };
        plan.steps.push(self.port.move_step(
            text(archive, "directory"),
            &folder,
            at(&contents, "source"),
            at(&root, "skills"),
            None,
        )?);
        let mut entries: Vec<Value> = list(at(&root, "value"), "skills").to_vec();
        entries.push(entry.clone());
        self.manifest_with(&mut plan, &entries)?;
        let previous = list(archive, "previousClients");
        let chosen = targets(at(entry, "selection"), at(&plan.local, "clients"), false);
        for client in chosen
            .into_iter()
            .filter(|client| previous.iter().any(|value| value.as_str() == Some(*client)))
        {
            let profile = self.port.client_root(client)?;
            self.link_plan(
                &mut plan,
                &skill,
                client,
                true,
                &profile,
                LinkOptions::default(),
            )?;
        }
        let remaining: Vec<Value> = list(&self.context.state(), "archives")
            .iter()
            .filter(|value| id_of(value) != text(archive, "id"))
            .cloned()
            .collect();
        let mut extra = Map::new();
        extra.insert("archives".into(), Value::Array(remaining));
        let all = self.enabled_rows(&plan);
        self.run(plan, &all, extra, None)?;
        Ok(json!({ "id": at(archive, "skillId") }))
    }
}
