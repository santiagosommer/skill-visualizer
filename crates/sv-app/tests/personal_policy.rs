#![allow(clippy::result_large_err)]
use serde_json::{json, Map, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use sv_app::personal::{PersonalInstall, PersonalWorkflows};
use sv_app::ports::{
    CommitStep, Context, Guarded, PersonalLibraryPort, PopulateStep, Rewrite, ScanContext,
};
use sv_domain::Outcome;

fn point(number: u64) -> Value {
    json!({
        "identity": format!("1:{number}:1"),
        "type": "directory",
        "device": "1",
        "stamp": "1:1:1"
    })
}

struct Clock {
    state: Mutex<Value>,
    counter: AtomicU64,
    millis: AtomicU64,
}

impl Clock {
    fn new() -> Arc<Clock> {
        Arc::new(Clock {
            state: Mutex::new(json!({ "archives": [], "metadata": {} })),
            counter: AtomicU64::new(0),
            millis: AtomicU64::new(1_700_000_000_000),
        })
    }

    fn advance(&self, millis: u64) {
        self.millis.fetch_add(millis, Ordering::SeqCst);
    }

    fn snapshot(&self) -> Value {
        self.state.lock().unwrap().clone()
    }
}

impl Context for Clock {
    fn state(&self) -> Value {
        self.snapshot()
    }

    fn commit_state(&self, next: Value) -> Outcome<()> {
        *self.state.lock().unwrap() = next;
        Ok(())
    }

    fn overview(&self) -> Outcome<Value> {
        Ok(json!({ "skills": [] }))
    }

    fn new_id(&self) -> String {
        format!("id-{}", self.counter.fetch_add(1, Ordering::SeqCst) + 1)
    }

    fn now(&self) -> String {
        sv_adapters_free_iso(self.millis.load(Ordering::SeqCst) as i64)
    }
}

fn sv_adapters_free_iso(millis: i64) -> String {
    let days = millis.div_euclid(86_400_000);
    let rest = millis.rem_euclid(86_400_000);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rest / 3_600_000,
        rest / 60_000 % 60,
        rest / 1000 % 60,
        rest % 1000
    )
}

#[derive(Default)]
struct Disk {
    manifest: Option<Value>,
    links: Vec<String>,
    occupied: Vec<String>,
    retired: Vec<String>,
}

struct Fake {
    disk: Mutex<Disk>,
    ran: Mutex<Vec<Vec<Value>>>,
    client_generation: AtomicU64,
    skill_generation: AtomicU64,
    unsafe_client: Mutex<Option<String>>,
}

impl Fake {
    fn new() -> Arc<Fake> {
        Arc::new(Fake {
            disk: Mutex::new(Disk::default()),
            ran: Mutex::new(Vec::new()),
            client_generation: AtomicU64::new(0),
            skill_generation: AtomicU64::new(0),
            unsafe_client: Mutex::new(None),
        })
    }

    fn operations(&self) -> Vec<Vec<Value>> {
        self.ran.lock().unwrap().clone()
    }

    fn kinds(&self) -> Vec<Vec<String>> {
        self.operations()
            .iter()
            .map(|steps| {
                steps
                    .iter()
                    .map(|step| step["kind"].as_str().unwrap().to_string())
                    .collect()
            })
            .collect()
    }

    fn item(&self, skill: &Value) -> Value {
        let name = skill["path"]
            .as_str()
            .unwrap()
            .trim_start_matches("skills/");
        let generation = self.skill_generation.load(Ordering::SeqCst);
        json!({
            "id": skill["id"],
            "name": name,
            "relative": skill["path"],
            "folder": format!("/lib/skills/{name}"),
            "main": format!("/lib/skills/{name}/SKILL.md"),
            "info": point(500 + generation),
            "mainInfo": { "identity": "1:600:1", "type": "file", "device": "1", "stamp": "1:1:1" },
            "selection": skill["selection"],
            "status": "registered"
        })
    }
}

impl PersonalLibraryPort for Fake {
    fn guard(&self, operation: Guarded) -> Outcome<Value> {
        operation()
    }

    fn recover(&self, _last: &mut dyn FnMut() -> Outcome<Option<String>>) -> Outcome<()> {
        Ok(())
    }

    fn scan_context(&self, _device: Option<&Value>) -> Outcome<ScanContext> {
        Ok(ScanContext::default())
    }

    fn native_root(&self, _folder: &str) -> bool {
        false
    }

    fn active(&self, device: &Value, _strict: bool) -> Outcome<Option<Value>> {
        if device["active"].is_null() {
            return Ok(None);
        }
        Ok(Some(self.inspect_root(&device["active"]["root"])?))
    }

    fn inspect_root(&self, input: &Value) -> Outcome<Value> {
        let path = input.as_str().unwrap_or("");
        if !path.starts_with('/') {
            return Err(sv_domain::Fail::bad(
                "Enter an absolute library folder or a path beginning with ~/.",
            ));
        }
        let disk = self.disk.lock().unwrap();
        let has_manifest = disk.manifest.is_some();
        let manifest = disk.manifest.clone().unwrap_or(Value::Null);
        Ok(json!({
            "root": path,
            "location": { "directory": path, "existing": path, "parent": point(1), "missing": [] },
            "skills": {
                "directory": format!("{path}/skills"),
                "existing": if has_manifest { json!(format!("{path}/skills")) } else { json!(path) },
                "parent": if has_manifest { point(2) } else { point(1) },
                "missing": if has_manifest { json!([]) } else { json!([format!("{path}/skills")]) }
            },
            "manifest": format!("{path}/.skill-library.json"),
            "stat": if has_manifest { json!({ "identity": "1:3:1", "type": "file", "device": "1", "stamp": "1:1:1" }) } else { Value::Null },
            "raw": if has_manifest { json!("raw") } else { Value::Null },
            "value": manifest,
            "hash": if has_manifest { json!("hash") } else { Value::Null }
        }))
    }

    fn inventory(&self, root: &Value) -> Outcome<Vec<Value>> {
        Ok(root["value"]["skills"]
            .as_array()
            .map(|skills| skills.iter().map(|skill| self.item(skill)).collect())
            .unwrap_or_default())
    }

    fn client_root(&self, client: &str) -> Outcome<Value> {
        let generation = self.client_generation.load(Ordering::SeqCst);
        if self.unsafe_client.lock().unwrap().as_deref() == Some(client) {
            return Ok(json!({
                "directory": format!("/home/.{client}/skills"),
                "safe": false,
                "detected": true,
                "error": "Choose a physical folder without symbolic links: /home"
            }));
        }
        Ok(json!({
            "directory": format!("/home/.{client}/skills"),
            "existing": format!("/home/.{client}/skills"),
            "parent": point(900 + generation),
            "missing": [],
            "safe": true,
            "detected": true
        }))
    }

    fn client_inventory(&self, _profile: &Value) -> Outcome<Vec<Value>> {
        Ok(Vec::new())
    }

    fn link(
        &self,
        profile: &Value,
        registered: &Value,
        _ownership: Option<&Value>,
    ) -> Outcome<Value> {
        let file = format!(
            "{}/{}",
            profile["directory"].as_str().unwrap(),
            registered["name"].as_str().unwrap()
        );
        if profile["safe"] != json!(true) {
            return Ok(json!({ "file": file, "status": "unsafe", "message": profile["error"] }));
        }
        if self.disk.lock().unwrap().links.contains(&file) {
            return Ok(json!({
                "file": file,
                "found": { "identity": "1:700:1", "type": "link", "target": registered["folder"], "device": "1", "stamp": "1:1:1" },
                "status": "owned",
                "owned": true,
                "target": registered["folder"]
            }));
        }
        Ok(json!({ "file": file, "found": null, "status": "missing" }))
    }

    fn tree(&self, _folder: &str) -> Outcome<Value> {
        Ok(json!({ "source": point(800), "version": "tree", "nested": false }))
    }

    fn entry(&self, file: &str) -> Outcome<Option<Value>> {
        Ok(self
            .disk
            .lock()
            .unwrap()
            .occupied
            .iter()
            .any(|path| path == file)
            .then(|| point(1)))
    }

    fn archive_location(&self, id: &str) -> Outcome<Value> {
        let kept = self
            .disk
            .lock()
            .unwrap()
            .retired
            .iter()
            .any(|name| name == id);
        let directory = format!("/data/retired/{id}");
        Ok(json!({
            "directory": directory,
            "existing": if kept { json!(directory) } else { json!("/data") },
            "parent": point(7),
            "missing": if kept { json!([]) } else { json!(["/data/retired", directory]) }
        }))
    }

    fn move_step(
        &self,
        from: &str,
        to: &str,
        source: &Value,
        _destination: &Value,
        _reviewed: Option<&Value>,
    ) -> Outcome<Value> {
        Ok(json!({ "kind": "move", "from": from, "to": to, "source": source }))
    }

    fn directory_steps(&self, observed: &Value) -> Vec<Value> {
        observed["missing"]
            .as_array()
            .unwrap()
            .iter()
            .map(|file| json!({ "kind": "mkdir", "file": file }))
            .collect()
    }

    fn manifest_step(&self, root: &Value, value: &Value) -> Value {
        json!({ "kind": "manifest", "file": root["manifest"], "before": root["stat"], "previous": root["raw"], "value": value })
    }

    fn populate(
        &self,
        _directory: &str,
        _source: Option<&Value>,
        _content: Option<&str>,
        _rewrite: Option<&Rewrite>,
    ) -> Outcome<()> {
        Ok(())
    }

    fn run(
        &self,
        id: &str,
        operations: Vec<Value>,
        commit: CommitStep,
        _populate: Option<PopulateStep>,
    ) -> Outcome<()> {
        let mut completed = Vec::new();
        for operation in &operations {
            let mut step = operation.clone();
            let mut disk = self.disk.lock().unwrap();
            match operation["kind"].as_str().unwrap() {
                "manifest" => disk.manifest = Some(operation["value"].clone()),
                "link" => {
                    disk.links
                        .push(operation["file"].as_str().unwrap().to_string());
                    let file = operation["file"].as_str().unwrap();
                    let directory = &file[..file.rfind('/').unwrap()];
                    let mut parents = Map::new();
                    parents.insert(directory.to_string(), point(901));
                    step["parents"] = Value::Object(parents);
                    step["staged"] = json!({ "identity": "1:700:1", "type": "link", "target": operation["target"], "device": "1", "stamp": "1:1:1" });
                }
                "move" => {
                    let from = operation["from"].as_str().unwrap();
                    let to = operation["to"].as_str().unwrap();
                    if let Some(id) = to.strip_prefix("/data/retired/") {
                        disk.retired.push(id.to_string());
                    }
                    if let Some(id) = from.strip_prefix("/data/retired/") {
                        disk.retired.retain(|name| name != id);
                    }
                }
                "unlink" => {
                    let file = operation["file"].as_str().unwrap();
                    disk.links.retain(|path| path != file);
                }
                _ => {}
            }
            completed.push(step);
        }
        self.ran.lock().unwrap().push(operations);
        let _ = id;
        commit(&completed)
    }

    fn endpoint(&self, client: &str) -> String {
        format!("/home/.{client}/skills")
    }

    fn overlaps(&self, a: &str, b: &str) -> bool {
        a == b || a.starts_with(&format!("{b}/")) || b.starts_with(&format!("{a}/"))
    }

    fn target(&self, root: &Value, name: &str) -> String {
        format!("{}/{name}", root["skills"]["directory"].as_str().unwrap())
    }

    fn library_root(&self, root: &Value) -> Value {
        json!({ "id": root["value"]["id"], "root": root["root"], "identity": root["location"]["parent"] })
    }

    fn equal(&self, a: &Value, b: &Value) -> bool {
        a == b
    }
}

struct Rig {
    clock: Arc<Clock>,
    fake: Arc<Fake>,
    workflows: PersonalWorkflows,
}

fn rig() -> Rig {
    let clock = Clock::new();
    let fake = Fake::new();
    let workflows = PersonalWorkflows::new(fake.clone(), clock.clone());
    Rig {
        clock,
        fake,
        workflows,
    }
}

fn all_rows(review: &Value) -> Vec<Value> {
    review["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["enabled"] == json!(true))
        .map(|row| row["id"].clone())
        .collect()
}

fn go(rig: &Rig, input: Value) -> Outcome<Value> {
    let review = rig.workflows.review(&input)?;
    rig.workflows
        .apply(&json!({ "token": review["token"], "rows": all_rows(&review) }))
}

fn configured() -> Rig {
    let rig = rig();
    go(&rig, json!({ "action": "create", "path": "/lib" })).unwrap();
    rig
}

fn with_skill(rig: &Rig, name: &str) -> String {
    let created = rig
        .workflows
        .install(
            PersonalInstall {
                name: name.into(),
                selection: None,
                source: None,
                rewrite: None,
            },
            Some("content".into()),
            None,
        )
        .unwrap();
    created["id"].as_str().unwrap().to_string()
}

fn connect(client: &str) -> Value {
    let evidence = if client == "claude" {
        Value::Null
    } else {
        json!({ "status": "confirmed", "surface": "cli" })
    };
    json!({ "action": "connect", "client": client, "evidence": evidence })
}

#[test]
fn creating_a_library_commits_the_active_root_and_the_operation_marker() {
    let rig = rig();
    assert!(!rig.workflows.configured());
    let review = rig
        .workflows
        .review(&json!({ "action": "create", "path": "/lib" }))
        .unwrap();
    assert_eq!(review["action"], "create");
    assert_eq!(review["inventory"], json!([]));
    let row = &review["rows"][0];
    assert_eq!(row["id"], "root");
    assert_eq!(row["required"], json!(true));
    assert_eq!(row["enabled"], json!(true));
    let applied = rig
        .workflows
        .apply(&json!({ "token": review["token"], "rows": ["root"] }))
        .unwrap();
    assert_eq!(applied, json!({ "ok": true, "pending": [] }));
    assert!(rig.workflows.configured());
    let state = rig.clock.snapshot();
    assert_eq!(state["libraryOperation"], "id-3");
    let device = &state["personalLibrary"];
    assert_eq!(device["active"]["root"], "/lib");
    assert_eq!(device["active"]["id"], "id-1");
    assert_eq!(device["libraries"]["id-1"]["root"], "/lib");
    assert_eq!(rig.fake.kinds(), [["mkdir", "manifest"]]);
    let keys: Vec<&String> = state.as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        [
            "archives",
            "metadata",
            "personalLibrary",
            "libraryOperation"
        ]
    );
    let device_keys: Vec<&String> = device.as_object().unwrap().keys().collect();
    assert_eq!(
        device_keys,
        ["active", "clients", "libraries", "adoptedIds"]
    );
}

#[test]
fn a_review_token_is_single_use() {
    let rig = rig();
    let review = rig
        .workflows
        .review(&json!({ "action": "create", "path": "/lib" }))
        .unwrap();
    let body = json!({ "token": review["token"], "rows": ["root"] });
    rig.workflows.apply(&body).unwrap();
    let error = rig.workflows.apply(&body).unwrap_err();
    assert_eq!(error.code.as_deref(), Some("STALE_REVIEW"));
    assert_eq!(error.status, Some(409));
}

#[test]
fn an_unknown_token_is_stale() {
    let rig = rig();
    for body in [
        json!({ "token": "missing", "rows": [] }),
        json!({ "rows": [] }),
        json!({ "token": 7, "rows": [] }),
    ] {
        let error = rig.workflows.apply(&body).unwrap_err();
        assert_eq!(error.code.as_deref(), Some("STALE_REVIEW"));
    }
}

#[test]
fn a_review_expires_after_ten_minutes_but_not_before() {
    let rig = rig();
    let early = rig
        .workflows
        .review(&json!({ "action": "create", "path": "/lib" }))
        .unwrap();
    rig.clock.advance(10 * 60 * 1000 - 1);
    rig.workflows
        .apply(&json!({ "token": early["token"], "rows": ["root"] }))
        .unwrap();

    let late = configured_with_review();
    late.0.clock.advance(10 * 60 * 1000);
    let error = late
        .0
        .workflows
        .apply(&json!({ "token": late.1["token"], "rows": ["root"] }))
        .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("STALE_REVIEW"));
}

fn configured_with_review() -> (Rig, Value) {
    let rig = rig();
    let review = rig
        .workflows
        .review(&json!({ "action": "create", "path": "/lib" }))
        .unwrap();
    (rig, review)
}

#[test]
fn only_fifty_reviews_stay_open_and_the_oldest_is_evicted() {
    let rig = rig();
    let mut tokens = Vec::new();
    for _ in 0..51 {
        let review = rig
            .workflows
            .review(&json!({ "action": "create", "path": "/lib" }))
            .unwrap();
        tokens.push(review["token"].clone());
    }
    let error = rig
        .workflows
        .apply(&json!({ "token": tokens[0], "rows": ["root"] }))
        .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("STALE_REVIEW"));
    rig.workflows
        .apply(&json!({ "token": tokens[1], "rows": ["root"] }))
        .unwrap();
}

#[test]
fn expired_reviews_are_pruned_when_a_new_review_starts() {
    let rig = rig();
    let old = rig
        .workflows
        .review(&json!({ "action": "create", "path": "/lib" }))
        .unwrap();
    rig.clock.advance(11 * 60 * 1000);
    rig.workflows
        .review(&json!({ "action": "create", "path": "/lib" }))
        .unwrap();
    let error = rig
        .workflows
        .apply(&json!({ "token": old["token"], "rows": ["root"] }))
        .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("STALE_REVIEW"));
}

#[test]
fn rows_must_be_enabled_unique_and_include_every_required_row() {
    let rig = rig();
    for rows in [
        json!(["root", "root"]),
        json!(["root", "unknown"]),
        json!([]),
        json!("root"),
        json!([1]),
    ] {
        let review = rig
            .workflows
            .review(&json!({ "action": "create", "path": "/lib" }))
            .unwrap();
        let error = rig
            .workflows
            .apply(&json!({ "token": review["token"], "rows": rows }))
            .unwrap_err();
        assert_eq!(error.status, Some(400), "{rows}");
        assert_eq!(
            error.message,
            "Select the required rows or cancel the operation."
        );
    }
    let review = rig
        .workflows
        .review(&json!({ "action": "create", "path": "/lib" }))
        .unwrap();
    let error = rig
        .workflows
        .apply(&json!({ "token": review["token"] }))
        .unwrap_err();
    assert_eq!(error.status, Some(400));
    assert!(rig.fake.operations().is_empty());
}

#[test]
fn an_unknown_action_and_a_missing_library_are_rejected() {
    let rig = rig();
    let error = rig
        .workflows
        .review(&json!({ "action": "connect", "client": "claude" }))
        .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("LIBRARY_CONFLICT"));
    assert_eq!(error.message, "Choose a library folder in Settings first.");
    let rig = configured();
    let error = rig
        .workflows
        .review(&json!({ "action": "explode" }))
        .unwrap_err();
    assert_eq!(error.status, Some(400));
    assert_eq!(error.message, "Unknown library operation.");
    let error = rig.workflows.review(&json!({})).unwrap_err();
    assert_eq!(error.message, "Unknown library operation.");
}

#[test]
fn creating_where_a_library_exists_conflicts_and_opening_needs_a_manifest() {
    let rig = configured();
    let error = rig
        .workflows
        .review(&json!({ "action": "create", "path": "/lib" }))
        .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("LIBRARY_CONFLICT"));
    let rig = rig_without_manifest();
    let error = rig
        .workflows
        .review(&json!({ "action": "open", "path": "/lib" }))
        .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("LIBRARY_CONFLICT"));
    assert_eq!(
        error.message,
        "Choose an existing library with a manifest and a skills folder."
    );
    let error = rig
        .workflows
        .review(&json!({ "action": "create", "path": "relative" }))
        .unwrap_err();
    assert_eq!(error.status, Some(400));
}

fn rig_without_manifest() -> Rig {
    rig()
}

#[test]
fn a_connected_client_gets_checked_links_and_a_trial_client_gets_unchecked_ones() {
    let rig = configured();
    let skill = with_skill(&rig, "alpha");
    let review = rig.workflows.review(&connect("claude")).unwrap();
    let ids: Vec<&str> = review["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["client", format!("link:{skill}:claude").as_str()]);
    let link = &review["rows"][1];
    assert_eq!(link["checked"], json!(true));
    assert_eq!(link["operation"], "create");
    assert_eq!(link["enabled"], json!(true));
    assert_eq!(link["target"], "/lib/skills/alpha");
    assert_eq!(link["path"], "/home/.claude/skills/alpha");
    assert!(link.get("required").is_none());
    assert!(link.get("message").is_none());
    let trial = rig
        .workflows
        .review(&json!({
            "action": "connect",
            "client": "kiro",
            "evidence": { "status": "trial", "surface": "ide", "version": " 2.1 " }
        }))
        .unwrap();
    let row = &trial["rows"][1];
    assert_eq!(row["checked"], json!(false));
    assert_eq!(row["message"], "Trial link. Runtime loading is unverified.");
    let confirmed = rig.workflows.review(&connect("codex")).unwrap();
    assert_eq!(confirmed["rows"][1]["checked"], json!(true));
}

#[test]
fn connecting_records_evidence_by_surface_and_keeps_earlier_answers() {
    let rig = configured();
    go(&rig, connect("codex")).unwrap();
    go(
        &rig,
        json!({ "action": "connect", "client": "codex", "evidence": { "status": "trial", "version": "2.0" } }),
    )
    .unwrap();
    let state = rig.clock.snapshot();
    let codex = &state["personalLibrary"]["clients"]["codex"];
    assert_eq!(codex["status"], "trial");
    assert_eq!(codex["evidence"]["cli"]["status"], "confirmed");
    assert_eq!(codex["evidence"]["general"]["version"], "2.0");
    let keys: Vec<&String> = codex["evidence"].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["cli", "general"]);
    go(&rig, connect("claude")).unwrap();
    let claude = &rig.clock.snapshot()["personalLibrary"]["clients"]["claude"];
    assert!(claude.get("status").is_none());
    assert_eq!(claude["evidence"]["documented"]["documented"], json!(true));
}

#[test]
fn invalid_client_requests_are_rejected_before_any_change() {
    let rig = configured();
    let error = rig
        .workflows
        .review(&json!({ "action": "connect", "client": "vim" }))
        .unwrap_err();
    assert_eq!(error.status, Some(400));
    assert_eq!(error.message, "Select a supported client.");
    let error = rig
        .workflows
        .review(&json!({ "action": "disconnect", "client": "codex" }))
        .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("LIBRARY_CONFLICT"));
    assert_eq!(error.message, "That client is already disconnected.");
    let error = rig
        .workflows
        .review(
            &json!({ "action": "connect", "client": "codex", "evidence": { "surface": "cli" } }),
        )
        .unwrap_err();
    assert_eq!(error.message, "Answer the compatibility question.");
    let error = rig
        .workflows
        .review(&json!({ "action": "disconnect", "client": "claude", "importMode": "all" }))
        .unwrap_err();
    assert_eq!(
        error.message,
        "Choose this client or all connected clients for imported skills."
    );
    let error = rig
        .workflows
        .review(&json!({ "action": "connect", "client": "claude", "importMode": "everyone" }))
        .unwrap_err();
    assert_eq!(error.status, Some(400));
    *rig.fake.unsafe_client.lock().unwrap() = Some("claude".into());
    let error = rig.workflows.review(&connect("claude")).unwrap_err();
    assert_eq!(error.code.as_deref(), Some("LIBRARY_CONFLICT"));
    assert!(error.message.starts_with("Choose a physical folder"));
}

#[test]
fn a_changed_client_folder_after_review_makes_the_review_stale() {
    let rig = configured();
    with_skill(&rig, "alpha");
    let review = rig.workflows.review(&connect("claude")).unwrap();
    rig.fake.client_generation.fetch_add(1, Ordering::SeqCst);
    let error = rig
        .workflows
        .apply(&json!({ "token": review["token"], "rows": all_rows(&review) }))
        .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("STALE_REVIEW"));
    assert!(rig.clock.snapshot()["personalLibrary"]["clients"]["claude"].is_null());
}

#[test]
fn an_optional_link_whose_facts_changed_is_reported_pending_and_skipped() {
    let rig = configured();
    let skill = with_skill(&rig, "alpha");
    let review = rig.workflows.review(&connect("claude")).unwrap();
    let before = rig.fake.operations().len();
    rig.fake.skill_generation.fetch_add(1, Ordering::SeqCst);
    let link_id = format!("link:{skill}:claude");
    let applied = rig
        .workflows
        .apply(&json!({ "token": review["token"], "rows": ["client", link_id] }))
        .unwrap();
    assert_eq!(applied["pending"], json!([link_id]));
    assert_eq!(applied["ok"], json!(true));
    let operations = rig.fake.operations();
    assert_eq!(operations.len(), before + 1);
    assert!(operations
        .last()
        .unwrap()
        .iter()
        .all(|step| step["kind"] != "link"));
    assert!(rig.clock.snapshot()["personalLibrary"]["clients"]["claude"].is_object());
}

#[test]
fn a_required_link_whose_facts_changed_makes_the_review_stale() {
    let rig = configured();
    let skill = with_skill(&rig, "alpha");
    go(&rig, connect("claude")).unwrap();
    let review = rig
        .workflows
        .review(&json!({ "action": "disconnect", "client": "claude" }))
        .unwrap();
    let link = review["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == format!("link:{skill}:claude"))
        .unwrap();
    assert_eq!(link["required"], json!(true));
    assert_eq!(link["operation"], "remove");
    rig.fake.skill_generation.fetch_add(1, Ordering::SeqCst);
    let error = rig
        .workflows
        .apply(&json!({ "token": review["token"], "rows": all_rows(&review) }))
        .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("STALE_REVIEW"));
    let error = rig
        .workflows
        .apply(&json!({ "token": review["token"], "rows": ["client"] }))
        .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("STALE_REVIEW"));
}

#[test]
fn disconnecting_requires_every_owned_link_row() {
    let rig = configured();
    let skill = with_skill(&rig, "alpha");
    go(&rig, connect("claude")).unwrap();
    let review = rig
        .workflows
        .review(&json!({ "action": "disconnect", "client": "claude" }))
        .unwrap();
    let error = rig
        .workflows
        .apply(&json!({ "token": review["token"], "rows": ["client"] }))
        .unwrap_err();
    assert_eq!(error.status, Some(400));
    assert!(rig.workflows.configured());
    let review = rig
        .workflows
        .review(&json!({ "action": "disconnect", "client": "claude" }))
        .unwrap();
    rig.workflows
        .apply(&json!({ "token": review["token"], "rows": all_rows(&review) }))
        .unwrap();
    let state = rig.clock.snapshot();
    assert!(state["personalLibrary"]["clients"]["claude"].is_null());
    let settings = rig.workflows.settings().unwrap();
    let alpha = &settings["skills"][0];
    assert_eq!(alpha["id"], skill);
    assert!(alpha["links"]
        .as_array()
        .unwrap()
        .iter()
        .all(|link| link["status"] == "missing"));
}

#[test]
fn settings_describe_clients_skills_links_and_recovery() {
    let rig = configured();
    let skill = with_skill(&rig, "alpha");
    go(&rig, connect("claude")).unwrap();
    let settings = rig.workflows.settings().unwrap();
    let keys: Vec<&String> = settings.as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        [
            "root",
            "libraryId",
            "error",
            "recovery",
            "clients",
            "skills"
        ]
    );
    assert_eq!(settings["root"], "/lib");
    assert_eq!(settings["libraryId"], "id-1");
    assert_eq!(settings["error"], Value::Null);
    assert_eq!(settings["recovery"], Value::Null);
    let clients = settings["clients"].as_array().unwrap();
    let ids: Vec<&str> = clients
        .iter()
        .map(|client| client["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["codex", "claude", "kiro"]);
    let claude = &clients[1];
    assert_eq!(claude["name"], "Claude Code");
    assert_eq!(claude["connected"], json!(true));
    assert_eq!(claude["automatic"], json!(true));
    assert_eq!(claude["documented"], json!(true));
    assert_eq!(claude["path"], "/home/.claude/skills");
    assert!(claude.get("error").is_none());
    assert_eq!(clients[0]["connected"], json!(false));
    assert_eq!(clients[0]["automatic"], json!(false));
    assert_eq!(clients[0]["evidence"], json!({}));
    let alpha = &settings["skills"][0];
    assert_eq!(alpha["id"], skill);
    assert_eq!(alpha["folder"], "/lib/skills/alpha");
    assert_eq!(alpha["status"], "registered");
    let link = &alpha["links"][1];
    assert_eq!(link["client"], "claude");
    assert_eq!(link["status"], "owned");
    assert_eq!(link["owned"], json!(true));
    assert_eq!(link["desired"], json!(true));
    assert_eq!(link["runtime"], "unverified");
    assert_eq!(link["target"], "/lib/skills/alpha");
    let missing = &alpha["links"][0];
    assert!(missing.get("target").is_none());
    assert_eq!(missing["desired"], json!(false));
}

#[test]
fn installing_a_skill_validates_selection_and_refuses_an_occupied_folder() {
    let rig = configured();
    let error = rig
        .workflows
        .install(
            PersonalInstall {
                name: "alpha".into(),
                selection: Some(json!({ "mode": "explicit", "clients": ["vim"] })),
                source: None,
                rewrite: None,
            },
            Some("content".into()),
            None,
        )
        .unwrap_err();
    assert_eq!(error.status, Some(400));
    rig.fake
        .disk
        .lock()
        .unwrap()
        .occupied
        .push("/lib/skills/taken".into());
    let error = rig
        .workflows
        .install(
            PersonalInstall {
                name: "taken".into(),
                selection: None,
                source: None,
                rewrite: None,
            },
            Some("content".into()),
            None,
        )
        .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("LIBRARY_CONFLICT"));
    assert_eq!(
        error.message,
        "A skill folder already exists at this location."
    );
}

#[test]
fn installing_records_the_manifest_ids_the_ledger_and_copied_from_metadata() {
    let rig = configured();
    go(&rig, connect("claude")).unwrap();
    go(&rig, connect("codex")).unwrap();
    let copied = json!({ "name": "origin", "copiedAt": "2026-01-01T00:00:00.000Z" });
    let created = rig
        .workflows
        .install(
            PersonalInstall {
                name: "beta".into(),
                selection: Some(json!({ "mode": "explicit", "clients": ["kiro", "claude"] })),
                source: None,
                rewrite: None,
            },
            Some("content".into()),
            Some(copied.clone()),
        )
        .unwrap();
    let id = created["id"].as_str().unwrap();
    let state = rig.clock.snapshot();
    assert_eq!(state["metadata"][id]["copiedFrom"], copied);
    let library = &state["personalLibrary"]["libraries"]["id-1"];
    assert_eq!(library["ids"], json!([id]));
    let record = &library["links"][id]["claude"];
    assert_eq!(record["name"], "beta");
    assert_eq!(record["link"]["type"], "link");
    assert_eq!(record["parent"]["identity"], "1:901:1");
    assert!(library["links"][id].get("kiro").is_none());
    assert!(library["links"][id].get("codex").is_none());
    let kinds = rig.fake.kinds();
    assert_eq!(kinds.last().unwrap(), &["install", "manifest", "link"]);
    let manifest = rig.fake.disk.lock().unwrap().manifest.clone().unwrap();
    assert_eq!(
        manifest["skills"][0],
        json!({ "id": id, "path": "skills/beta", "selection": { "mode": "explicit", "clients": ["claude", "kiro"] } })
    );
}

#[test]
fn registering_requires_a_pending_skill_and_policy_requires_a_registered_one() {
    let rig = configured();
    let skill = with_skill(&rig, "alpha");
    let error = rig
        .workflows
        .review(&json!({ "action": "register", "id": skill }))
        .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("LIBRARY_CONFLICT"));
    assert_eq!(
        error.message,
        "This skill is unavailable for the selected operation."
    );
    let error = rig
        .workflows
        .review(&json!({ "action": "policy", "id": "unknown", "selection": { "mode": "all" } }))
        .unwrap_err();
    assert_eq!(error.status, Some(404));
    let error = rig
        .workflows
        .review(&json!({ "action": "policy", "id": skill, "selection": { "mode": "some" } }))
        .unwrap_err();
    assert_eq!(error.status, Some(400));
    let review = rig
        .workflows
        .review(&json!({ "action": "policy", "id": skill, "selection": { "mode": "explicit", "clients": [] } }))
        .unwrap();
    assert_eq!(review["rows"][0]["id"], "skill");
    assert_eq!(review["rows"][0]["label"], "Save client selection");
    let applied = rig
        .workflows
        .apply(&json!({ "token": review["token"], "rows": ["skill"] }))
        .unwrap();
    assert_eq!(applied["id"], skill);
}

#[test]
fn retiring_archives_the_skill_and_restoring_puts_it_back_in_the_owning_library() {
    let rig = configured();
    go(&rig, connect("claude")).unwrap();
    let skill = with_skill(&rig, "alpha");
    let item = json!({
        "id": skill,
        "name": "alpha",
        "path": "/lib/skills/alpha/SKILL.md",
        "locations": ["/lib/skills/alpha/SKILL.md"]
    });
    let error = rig
        .workflows
        .retire(&json!({ "id": "unknown", "locations": [] }))
        .unwrap_err();
    assert_eq!(error.status, Some(404));
    let outside = json!({
        "id": skill,
        "name": "alpha",
        "path": "/lib/skills/alpha/SKILL.md",
        "locations": ["/lib/skills/alpha/SKILL.md", "/elsewhere/alpha/SKILL.md"]
    });
    let error = rig.workflows.retire(&outside).unwrap_err();
    assert_eq!(error.code.as_deref(), Some("LIBRARY_CONFLICT"));
    assert_eq!(
        error.message,
        "Retiring would break an unowned link: /elsewhere/alpha"
    );
    let archived = rig.workflows.retire(&item).unwrap();
    let archive_id = archived["id"].as_str().unwrap().to_string();
    let state = rig.clock.snapshot();
    let archive = state["archives"][0].clone();
    assert_eq!(archive["id"], archive_id);
    assert_eq!(archive["skillId"], skill);
    assert_eq!(archive["originalPath"], "/lib/skills/alpha");
    assert_eq!(archive["directory"], format!("/data/retired/{archive_id}"));
    assert_eq!(archive["libraryId"], "id-1");
    assert_eq!(archive["previousClients"], json!(["claude"]));
    assert_eq!(archive["entry"]["path"], "skills/alpha");
    let kinds = rig.fake.kinds();
    assert_eq!(
        kinds.last().unwrap(),
        &["mkdir", "move", "manifest", "unlink"]
    );
    assert_eq!(
        rig.fake.disk.lock().unwrap().manifest.as_ref().unwrap()["skills"],
        json!([])
    );
    let wrong = json!({ "id": "a1", "libraryId": "other", "skillId": "s", "entry": { "path": "skills/alpha", "selection": { "mode": "all" } } });
    let error = rig.workflows.restore(&wrong).unwrap_err();
    assert_eq!(error.code.as_deref(), Some("LIBRARY_CONFLICT"));
    assert_eq!(
        error.message,
        "Open the library that owns this archive before restoring it."
    );
    let restored = rig.workflows.restore(&archive).unwrap();
    assert_eq!(restored["id"], skill);
    let state = rig.clock.snapshot();
    assert_eq!(state["archives"], json!([]));
    assert_eq!(
        rig.fake.disk.lock().unwrap().manifest.as_ref().unwrap()["skills"][0]["id"],
        skill
    );
    assert_eq!(
        rig.fake.kinds().last().unwrap(),
        &["move", "manifest", "link"]
    );
    let again = rig.workflows.restore(&archive).unwrap_err();
    assert_eq!(again.code.as_deref(), Some("LIBRARY_CONFLICT"));
    let bare = self::rig();
    let error = bare.workflows.restore(&archive).unwrap_err();
    assert_eq!(error.code.as_deref(), Some("LIBRARY_CONFLICT"));
}

#[test]
fn the_review_payload_never_exposes_internal_planning_state() {
    let rig = configured();
    with_skill(&rig, "alpha");
    let review = rig.workflows.review(&connect("claude")).unwrap();
    let keys: Vec<&String> = review.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["token", "action", "rows", "inventory"]);
    assert_eq!(review["inventory"], json!([]));
    let row_keys: Vec<&String> = review["rows"][1].as_object().unwrap().keys().collect();
    assert_eq!(
        row_keys,
        [
            "id",
            "label",
            "path",
            "target",
            "status",
            "checked",
            "enabled",
            "operation"
        ]
    );
    let first: Vec<&String> = review["rows"][0].as_object().unwrap().keys().collect();
    assert_eq!(first, ["id", "label", "enabled", "required", "path"]);
}

#[test]
fn browsing_forwards_the_path_and_reports_a_missing_port_operation() {
    let rig = rig();
    let error = rig
        .workflows
        .browse_folders(&json!({ "path": "/x" }))
        .unwrap_err();
    assert_eq!(error.status, Some(500));
}
