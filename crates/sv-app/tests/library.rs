#![allow(clippy::result_large_err)]

use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use sv_app::api::LibraryApi;
use sv_app::library::{Library, LibraryPorts};
use sv_app::ports::{
    Discovery, Guarded, InstallRequest, LocalData, PersonalLibraryPort, Progress, Record,
    ScanContext, Workspace,
};
use sv_domain::{Fail, Outcome};

type InstallHook = Box<dyn Fn(InstallRequest, Record) -> Outcome<Value> + Send + Sync>;
type ScanHook = Box<dyn Fn(&Value, Option<Progress>) -> Outcome<Value> + Send + Sync>;

struct Fake {
    item: Mutex<Value>,
    persisted: Mutex<Value>,
    current: Mutex<Value>,
    revisions: Mutex<Value>,
    reject_state: AtomicBool,
    reject_history: AtomicBool,
    forbid_read: AtomicBool,
    events: Mutex<Vec<String>>,
    scans: AtomicUsize,
    full_scans: AtomicUsize,
    file_list: Mutex<Value>,
    install: Mutex<Option<InstallHook>>,
    scan_hook: Mutex<Option<ScanHook>>,
}

impl Fake {
    fn new() -> Arc<Fake> {
        Arc::new(Fake {
            item: Mutex::new(json!({
                "id": "skill",
                "kind": "skill",
                "scope": "personal",
                "writable": true,
                "name": "Review",
                "content": "first",
                "path": "/skill/SKILL.md"
            })),
            persisted: Mutex::new(json!({"projects": [], "metadata": {}, "archives": []})),
            current: Mutex::new(
                json!({"content": "first", "version": "v1", "path": "/skill/SKILL.md"}),
            ),
            revisions: Mutex::new(json!([])),
            reject_state: AtomicBool::new(false),
            reject_history: AtomicBool::new(false),
            forbid_read: AtomicBool::new(false),
            events: Mutex::new(Vec::new()),
            scans: AtomicUsize::new(0),
            full_scans: AtomicUsize::new(0),
            file_list: Mutex::new(json!([{"path": "SKILL.md", "size": 5}])),
            install: Mutex::new(None),
            scan_hook: Mutex::new(None),
        })
    }

    fn base_scan(&self, state: &Value) -> Value {
        let mut item = self.item.lock().unwrap().clone();
        if let (Some(map), Some(extra)) =
            (item.as_object_mut(), state["metadata"]["skill"].as_object())
        {
            for (key, value) in extra {
                map.insert(key.clone(), value.clone());
            }
        }
        json!({
            "skills": [item],
            "instructions": [],
            "projects": state["projects"],
            "archives": state["archives"]
        })
    }

    fn event(&self, name: &str) {
        self.events.lock().unwrap().push(name.into());
    }

    fn events(&self) -> Vec<String> {
        self.events.lock().unwrap().clone()
    }

    fn set_writable(&self, writable: bool) {
        self.item.lock().unwrap()["writable"] = json!(writable);
    }
}

impl Discovery for Fake {
    fn scan(&self, state: &Value, progress: Option<Progress>) -> Outcome<Value> {
        self.scans.fetch_add(1, Ordering::SeqCst);
        if progress.is_none() {
            self.full_scans.fetch_add(1, Ordering::SeqCst);
        }
        match self.scan_hook.lock().unwrap().as_ref() {
            Some(hook) => hook(state, progress),
            None => Ok(self.base_scan(state)),
        }
    }
}

impl LocalData for Fake {
    fn load_stored_state(&self) -> Outcome<Option<Value>> {
        Ok(Some(self.persisted.lock().unwrap().clone()))
    }

    fn load_state(&self) -> Outcome<Value> {
        Ok(self.persisted.lock().unwrap().clone())
    }

    fn save_state(&self, state: &Value) -> Outcome<()> {
        if self.reject_state.load(Ordering::SeqCst) {
            return Err(Fail::new("Storage unavailable", 500));
        }
        *self.persisted.lock().unwrap() = state.clone();
        Ok(())
    }

    fn read_history(&self, _id: &str, _file: &str) -> Outcome<Value> {
        Ok(self.revisions.lock().unwrap().clone())
    }

    fn write_history(&self, _id: &str, _file: &str, revisions: &Value) -> Outcome<()> {
        if self.reject_history.load(Ordering::SeqCst) {
            return Err(Fail::new("History unavailable", 500));
        }
        self.event("history");
        *self.revisions.lock().unwrap() = revisions.clone();
        Ok(())
    }
}

impl Workspace for Fake {
    fn resolve_file(&self, _item: &Value, _relative: &str) -> Outcome<Value> {
        Ok(json!("/skill/SKILL.md"))
    }

    fn plugin_files(&self, _item: &Value) -> Outcome<Value> {
        Err(Fail::new("unused", 500))
    }

    fn read_plugin_file(&self, _item: &Value, _relative: &str) -> Outcome<Value> {
        Err(Fail::new("unused", 500))
    }

    fn file_list(&self, _item: &Value) -> Outcome<Value> {
        Ok(self.file_list.lock().unwrap().clone())
    }

    fn read_file(&self, _item: &Value, _file: &str) -> Outcome<Value> {
        assert!(
            !self.forbid_read.load(Ordering::SeqCst),
            "A readonly mutation must not read a target"
        );
        Ok(self.current.lock().unwrap().clone())
    }

    fn replace_file(
        &self,
        _item: &Value,
        _file: &str,
        previous: &Value,
        content: &str,
    ) -> Outcome<Value> {
        self.event("replace");
        let mut current = self.current.lock().unwrap();
        assert_eq!(previous["version"], current["version"]);
        *current = json!({"content": content, "version": "v2", "path": "/skill/SKILL.md"});
        Ok(current.clone())
    }

    fn install_skill(&self, request: InstallRequest, record: Record) -> Outcome<Value> {
        match self.install.lock().unwrap().as_ref() {
            Some(hook) => hook(request, record),
            None => Err(Fail::new("unused", 500)),
        }
    }

    fn copy_resources(&self, _item: &Value, _directory: &str) -> Outcome<()> {
        Ok(())
    }

    fn retire_skill(&self, _: &Value, _: &[Value], _: &Value, _: Record) -> Outcome<Value> {
        Err(Fail::new("unused", 500))
    }

    fn restore_skill(&self, _: &Value, _: &mut dyn FnMut() -> Outcome<()>) -> Outcome<Value> {
        Err(Fail::new("unused", 500))
    }

    fn resolve_project(&self, _input: &Value) -> Outcome<Value> {
        Err(Fail::new("unused", 500))
    }

    fn create_instruction(&self, _request: &Value) -> Outcome<Value> {
        Err(Fail::new("unused", 500))
    }
}

fn library(fake: &Arc<Fake>) -> Arc<Library> {
    library_with(fake, None)
}

fn library_with(fake: &Arc<Fake>, port: Option<Arc<dyn PersonalLibraryPort>>) -> Arc<Library> {
    Library::new(LibraryPorts {
        discovery: fake.clone(),
        workspace: fake.clone(),
        local_data: fake.clone(),
        personal_library: port,
        new_id: Arc::new(|| "revision-id".into()),
        now: Arc::new(|| "2026-11-30T12:00:00.000Z".into()),
    })
    .expect("library")
}

fn save(content: &str, version: &str) -> Value {
    json!({"id": "skill", "file": "SKILL.md", "content": content, "version": version})
}

fn wait(mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !condition() {
        assert!(Instant::now() < deadline, "condition not reached");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn application_backs_up_before_replacing_and_rejects_concurrent_stale_writes_through_injected_ports(
) {
    let fake = Fake::new();
    let library = library(&fake);
    let handles: Vec<_> = ["second", "third"]
        .into_iter()
        .map(|content| {
            let library = library.clone();
            std::thread::spawn(move || library.save_file(&save(content, "v1")))
        })
        .collect();
    let results: Vec<Outcome<Value>> = handles
        .into_iter()
        .map(|handle| handle.join().unwrap())
        .collect();
    let winners: Vec<&Value> = results
        .iter()
        .filter_map(|result| result.as_ref().ok())
        .collect();
    let losers: Vec<&Fail> = results
        .iter()
        .filter_map(|result| result.as_ref().err())
        .collect();
    assert_eq!(winners.len(), 1);
    assert_eq!(losers.len(), 1);
    assert_eq!(losers[0].code.as_deref(), Some("CONFLICT"));
    assert_eq!(losers[0].status, Some(409));
    assert_eq!(
        losers[0].current.as_ref().unwrap()["content"],
        winners[0]["content"]
    );
    assert_eq!(fake.events(), ["history", "replace"]);
    assert_eq!(
        *fake.revisions.lock().unwrap(),
        json!([{"id": "revision-id", "createdAt": "2026-11-30T12:00:00.000Z", "content": "first"}])
    );
}

#[test]
fn application_denies_writes_to_readonly_sources_before_touching_file_ports() {
    let fake = Fake::new();
    let library = library(&fake);
    fake.set_writable(false);
    fake.forbid_read.store(true, Ordering::SeqCst);
    let error = library.save_file(&save("second", "v1")).unwrap_err();
    assert_eq!(error.status, Some(403));
    assert!(fake.events().is_empty());
}

#[test]
fn failed_history_persistence_prevents_replacement_and_the_mutation_queue_recovers() {
    let fake = Fake::new();
    let library = library(&fake);
    fake.reject_history.store(true, Ordering::SeqCst);
    let error = library.save_file(&save("second", "v1")).unwrap_err();
    assert!(error.message.contains("History unavailable"));
    assert!(fake.events().is_empty());
    fake.reject_history.store(false, Ordering::SeqCst);
    let saved = library.save_file(&save("second", "v1")).unwrap();
    assert_eq!(saved["content"], "second");
}

#[test]
fn failed_state_persistence_does_not_publish_metadata_and_later_mutations_can_succeed() {
    let fake = Fake::new();
    let library = library(&fake);
    fake.reject_state.store(true, Ordering::SeqCst);
    let error = library
        .metadata(&json!({"id": "skill", "favorite": true}))
        .unwrap_err();
    assert!(error.message.contains("Storage unavailable"));
    assert!(library.overview().unwrap()["skills"][0]
        .get("favorite")
        .is_none());
    assert_eq!(fake.persisted.lock().unwrap()["metadata"], json!({}));
    fake.reject_state.store(false, Ordering::SeqCst);
    library
        .metadata(&json!({"id": "skill", "tags": [" code ", "code"], "favorite": true}))
        .unwrap();
    assert_eq!(
        fake.persisted.lock().unwrap()["metadata"]["skill"],
        json!({"category": "", "tags": ["code"], "favorite": true})
    );
}

#[test]
fn copy_rewrites_the_freshly_copied_content_and_records_provenance_after_installation() {
    let fake = Fake::new();
    let library = library(&fake);
    {
        let mut item = fake.item.lock().unwrap();
        item["description"] = json!("Review changes");
        item["source"] = json!("Plugin");
        item["writable"] = json!(false);
    }
    let probe = fake.clone();
    *fake.install.lock().unwrap() = Some(Box::new(move |request, record| {
        assert_eq!(request.source.as_ref().unwrap()["id"], "skill");
        let fresh = "---\nname: old\ndescription: New description\n---\nFresh instructions";
        let rewrite = request.rewrite.as_ref().unwrap();
        assert_eq!(
            rewrite(fresh),
            fresh.replace("name: old", "name: personal-review")
        );
        assert_eq!(probe.persisted.lock().unwrap()["metadata"], json!({}));
        record(json!({"id": "copy"}))?;
        Ok(json!({"id": "copy"}))
    }));
    let copied = library
        .copy_skill(&json!({"id": "skill", "name": "personal-review"}))
        .unwrap();
    assert_eq!(copied, json!({"id": "copy"}));
    assert_eq!(
        fake.persisted.lock().unwrap()["metadata"]["copy"]["copiedFrom"],
        json!({
            "name": "Review",
            "path": "/skill/SKILL.md",
            "source": "Plugin",
            "copiedAt": "2026-11-30T12:00:00.000Z"
        })
    );
}

#[test]
fn selection_reuses_discovery_while_file_reads_stay_live_and_refresh_rescans() {
    let fake = Fake::new();
    let library = library(&fake);
    library.overview().unwrap();
    library.detail(Some("skill")).unwrap();
    assert_eq!(
        library.read_file(Some("skill"), "SKILL.md").unwrap()["content"],
        "first"
    );
    library.history(Some("skill"), "SKILL.md").unwrap();
    assert_eq!(fake.scans.load(Ordering::SeqCst), 1);
    *fake.current.lock().unwrap() =
        json!({"content": "External edit", "version": "v2", "path": "/skill/SKILL.md"});
    assert_eq!(
        library.read_file(Some("skill"), "SKILL.md").unwrap()["content"],
        "External edit"
    );
    assert_eq!(fake.scans.load(Ordering::SeqCst), 1);
    library.overview().unwrap();
    assert_eq!(fake.scans.load(Ordering::SeqCst), 2);
}

#[test]
fn writes_rediscover_permissions_even_after_a_catalog_has_been_cached() {
    let fake = Fake::new();
    let library = library(&fake);
    library.overview().unwrap();
    fake.set_writable(false);
    fake.forbid_read.store(true, Ordering::SeqCst);
    let error = library.save_file(&save("draft", "v1")).unwrap_err();
    assert_eq!(error.status, Some(403));
    assert_eq!(fake.scans.load(Ordering::SeqCst), 2);
}

#[test]
fn published_files_remain_readable_while_the_full_background_scan_is_still_blocked() {
    let fake = Fake::new();
    let library = library(&fake);
    let (release, gate): (_, Receiver<()>) = channel();
    let gate = Mutex::new(gate);
    let probe = fake.clone();
    *fake.scan_hook.lock().unwrap() = Some(Box::new(move |state, progress| {
        let partial = probe.base_scan(state);
        match progress {
            None => Ok(partial),
            Some(progress) => {
                progress(partial.clone());
                let _ = gate.lock().unwrap().recv_timeout(Duration::from_secs(20));
                Ok(partial)
            }
        }
    }));
    assert_eq!(library.catalog(None)["scan"]["status"], "scanning");
    let started = fake.clone();
    wait(|| started.scans.load(Ordering::SeqCst) == 1);
    let reader = library.clone();
    wait(|| {
        !reader.catalog(None)["skills"]
            .as_array()
            .unwrap()
            .is_empty()
    });
    assert_eq!(reader.detail(Some("skill")).unwrap()["item"]["id"], "skill");
    assert_eq!(
        library.read_file(Some("skill"), "SKILL.md").unwrap()["content"],
        "first"
    );
    assert_eq!(fake.full_scans.load(Ordering::SeqCst), 0);
    assert_eq!(library.catalog(None)["scan"]["status"], "scanning");
    let _ = release.send(());
    wait(|| library.catalog(None)["scan"]["status"] == "complete");
}

#[test]
fn invalid_identifiers_and_content_types_fail_like_the_original() {
    let fake = Fake::new();
    let library = library(&fake);
    assert_eq!(
        library.detail(None).unwrap_err().message,
        "Invalid identifier."
    );
    assert_eq!(
        library.read_file(None, "SKILL.md").unwrap_err().status,
        Some(400)
    );
    assert_eq!(
        library
            .save_file(&json!({"id": "skill", "file": "SKILL.md", "content": 5, "version": "v1"}))
            .unwrap_err()
            .message,
        "Content is invalid or too large."
    );
    assert_eq!(
        library
            .save_file(&json!({"id": 5, "file": "SKILL.md", "content": "x", "version": "v1"}))
            .unwrap_err()
            .message,
        "Invalid identifier."
    );
    assert_eq!(
        library
            .save_file(&json!({"id": "skill", "file": 3, "content": "x", "version": "v1"}))
            .unwrap_err()
            .message,
        "Invalid file path."
    );
    assert_eq!(
        library
            .save_file(
                &json!({"id": "missing", "file": "SKILL.md", "content": "x", "version": "v1"})
            )
            .unwrap_err()
            .status,
        Some(404)
    );
}

#[test]
fn create_skill_and_instruction_validate_payloads_before_touching_ports() {
    let fake = Fake::new();
    let library = library(&fake);
    let bad_name = library
        .create_skill(&json!({"name": "Bad Name", "description": "d", "body": "b"}))
        .unwrap_err();
    assert!(bad_name
        .message
        .starts_with("Use a name of up to 64 characters"));
    assert_eq!(
        library
            .create_skill(&json!({"name": "ok", "description": "d", "body": "b", "target": null}))
            .unwrap_err()
            .message,
        "Invalid destination."
    );
    assert_eq!(
        library
            .create_skill(&json!({"name": "ok", "description": " ", "body": "b"}))
            .unwrap_err()
            .message,
        "Add a description and instructions for the skill."
    );
    assert_eq!(
        library
            .create_skill(
                &json!({"name": "ok", "description": "d", "body": "b", "selection": null})
            )
            .unwrap_err()
            .status,
        Some(409)
    );
    assert_eq!(
        library
            .create_instruction(&json!({"scope": "x", "client": "codex", "content": "c"}))
            .unwrap_err()
            .message,
        "Invalid scope or client."
    );
    assert_eq!(
        library
            .create_instruction(&json!({"scope": "global", "client": "codex", "content": "  "}))
            .unwrap_err()
            .message,
        "Add valid instructions."
    );
    assert_eq!(
        library
            .create_instruction(
                &json!({"scope": "project", "client": "codex", "content": "c", "projectId": "nope"})
            )
            .unwrap_err()
            .status,
        Some(404)
    );
}

struct StalePort {
    durable_marker: Mutex<Option<String>>,
    guards: AtomicUsize,
}

impl PersonalLibraryPort for StalePort {
    fn guard(&self, operation: Guarded) -> Outcome<Value> {
        self.guards.fetch_add(1, Ordering::SeqCst);
        operation()
    }

    fn recover(&self, last: &mut dyn FnMut() -> Outcome<Option<String>>) -> Outcome<()> {
        *self.durable_marker.lock().unwrap() = last()?;
        Ok(())
    }

    fn scan_context(&self, _device: Option<&Value>) -> Outcome<ScanContext> {
        Ok(ScanContext::default())
    }

    fn native_root(&self, _folder: &str) -> bool {
        false
    }
}

#[test]
fn mutations_under_a_personal_guard_reject_state_changed_by_another_process() {
    let fake = Fake::new();
    *fake.persisted.lock().unwrap() =
        json!({"projects": [], "metadata": {}, "archives": [], "libraryOperation": "op-1"});
    let port = Arc::new(StalePort {
        durable_marker: Mutex::new(None),
        guards: AtomicUsize::new(0),
    });
    let library = library_with(&fake, Some(port.clone()));
    assert_eq!(port.durable_marker.lock().unwrap().as_deref(), Some("op-1"));
    library
        .metadata(&json!({"id": "skill", "favorite": true}))
        .unwrap();
    assert_eq!(port.guards.load(Ordering::SeqCst), 1);
    fake.persisted.lock().unwrap()["metadata"]["other"] = json!({"favorite": true});
    let error = library
        .metadata(&json!({"id": "skill", "category": "x"}))
        .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("STALE_DEVICE_STATE"));
    assert_eq!(error.status, Some(409));
    assert_eq!(
        error.message,
        "App data changed in another process. Restart this app to load the current settings."
    );
}
