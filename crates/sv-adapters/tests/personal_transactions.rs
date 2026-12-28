#![allow(clippy::result_large_err)]
mod personal_support;

use personal_support::*;
use serde_json::{json, Value};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex};
use sv_adapters::filesystem::digest;
use sv_adapters::personal_library::tree;
use sv_adapters::transactions::{
    entry, folder_version, move_without_replacing, same_entry, Checkpoint, Transactions,
};
use sv_domain::Fail;

struct Rig {
    _env: Env,
    data: String,
    work: String,
    labels: Arc<Mutex<Vec<String>>>,
}

impl Rig {
    fn new(label: &str) -> Rig {
        let env = Env::new(label);
        let data = format!("{}/data", env.root);
        let work = format!("{}/work", env.root);
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(&work).unwrap();
        Rig {
            _env: env,
            data,
            work,
            labels: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn transactions(
        &self,
        extra: impl Fn(&str) -> Result<(), Fail> + Send + Sync + 'static,
    ) -> Transactions {
        let labels = self.labels.clone();
        let checkpoint: Checkpoint = Arc::new(move |phase| {
            labels.lock().unwrap().push(phase.to_string());
            extra(phase)
        });
        Transactions::new(&self.data, Some(checkpoint), Arc::new(tree))
    }

    fn journal(&self) -> String {
        format!("{}/library-operation.json", self.data)
    }

    fn lock(&self) -> String {
        format!("{}/library-operation.lock", self.data)
    }

    fn operations(&self, manifest_value: Value) -> Vec<Value> {
        let parent = entry(&self.work).unwrap().unwrap();
        let manifest_file = format!("{}/.skill-library.json", self.work);
        let before = entry(&manifest_file).unwrap();
        let previous = fs::read_to_string(&manifest_file).ok();
        vec![
            json!({ "kind": "mkdir", "file": format!("{}/made", self.work), "parent": parent }),
            json!({
                "kind": "manifest",
                "file": manifest_file,
                "before": before,
                "previous": previous,
                "value": manifest_value,
                "parent": parent
            }),
        ]
    }

    fn labels(&self) -> Vec<String> {
        self.labels.lock().unwrap().clone()
    }

    fn leftovers(&self) -> Vec<String> {
        sorted_names(&self.work)
            .into_iter()
            .filter(|name| name.starts_with(".skill-visualizer-"))
            .collect()
    }
}

fn manifest_value(id: &str) -> Value {
    json!({ "version": 1, "id": id, "skills": [] })
}

fn pretty(value: &Value) -> String {
    format!("{}\n", serde_json::to_string_pretty(value).unwrap())
}

fn crash_at(rig: &Rig, phase: &'static str, operations: Vec<Value>) -> String {
    let transactions = rig.transactions(move |label| {
        if label == phase {
            panic!("simulated crash");
        }
        Ok(())
    });
    let id = "operation-crash".to_string();
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let _ = transactions.run(&id, operations, &mut |_| Ok(()), None);
    }));
    assert!(outcome.is_err());
    fs::remove_file(rig.lock()).unwrap();
    id
}

#[test]
fn a_successful_run_writes_a_versioned_journal_then_removes_the_journal_and_lock() {
    let rig = Rig::new("journal");
    let transactions = rig.transactions(|_| Ok(()));
    let journal_path = rig.journal();
    let lock_path = rig.lock();
    let seen = Arc::new(Mutex::new(Value::Null));
    let captured = seen.clone();
    transactions
        .run(
            "operation-1",
            rig.operations(manifest_value("lib-one")),
            &mut |steps| {
                assert_eq!(steps.len(), 2);
                *captured.lock().unwrap() =
                    serde_json::from_str(&fs::read_to_string(&journal_path).unwrap()).unwrap();
                assert!(fs::metadata(&lock_path).is_ok());
                Ok(())
            },
            None,
        )
        .unwrap();
    let journal = seen.lock().unwrap().clone();
    let keys: Vec<&String> = journal.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["version", "id", "steps"]);
    assert_eq!(journal["version"], 1);
    assert_eq!(journal["id"], "operation-1");
    let mkdir: Vec<&String> = journal["steps"][0].as_object().unwrap().keys().collect();
    assert_eq!(mkdir, ["kind", "file", "parent", "parents", "placed"]);
    let manifest: Vec<&String> = journal["steps"][1].as_object().unwrap().keys().collect();
    assert_eq!(
        manifest,
        ["kind", "file", "before", "previous", "value", "parent", "parents", "stage", "staged"]
    );
    assert_eq!(rig.labels(), ["mkdir", "manifest", "commit"]);
    assert!(is_dir(&format!("{}/made", rig.work)));
    assert_eq!(
        read(&format!("{}/.skill-library.json", rig.work)),
        pretty(&manifest_value("lib-one"))
    );
    missing(&rig.journal());
    missing(&rig.lock());
    assert!(rig.leftovers().is_empty());
    let mode = fs::metadata(format!("{}/.skill-library.json", rig.work))
        .unwrap()
        .mode()
        & 0o777;
    assert_eq!(mode & 0o077, 0);
}

#[test]
fn a_failed_commit_rolls_back_every_step_in_reverse_order() {
    let rig = Rig::new("rollback");
    let manifest_file = format!("{}/.skill-library.json", rig.work);
    fs::write(&manifest_file, "old manifest").unwrap();
    let transactions = rig.transactions(|_| Ok(()));
    let error = transactions
        .run(
            "operation-2",
            rig.operations(manifest_value("lib-two")),
            &mut |_| Err(Fail::new("commit failed", 500)),
            None,
        )
        .unwrap_err();
    assert_eq!(error.message, "commit failed");
    assert_eq!(
        rig.labels(),
        ["mkdir", "manifest", "rollback:manifest", "rollback:mkdir"]
    );
    assert_eq!(read(&manifest_file), "old manifest");
    missing(&format!("{}/made", rig.work));
    missing(&rig.journal());
    missing(&rig.lock());
    assert!(rig.leftovers().is_empty());
    assert!(transactions.assert_ready().is_ok());
}

#[test]
fn an_error_after_the_commit_checkpoint_finishes_cleanup_and_keeps_the_committed_changes() {
    let rig = Rig::new("committed");
    let transactions = rig.transactions(|label| {
        if label == "commit" {
            Err(Fail::new("after commit", 500))
        } else {
            Ok(())
        }
    });
    let error = transactions
        .run(
            "operation-3",
            rig.operations(manifest_value("lib-three")),
            &mut |_| Ok(()),
            None,
        )
        .unwrap_err();
    assert_eq!(error.message, "after commit");
    assert!(is_dir(&format!("{}/made", rig.work)));
    assert_eq!(
        read(&format!("{}/.skill-library.json", rig.work)),
        pretty(&manifest_value("lib-three"))
    );
    missing(&rig.journal());
    assert!(rig.leftovers().is_empty());
}

#[test]
fn recovery_rolls_back_an_uncommitted_journal_restoring_the_previous_manifest_bytes() {
    let rig = Rig::new("recover-rollback");
    let manifest_file = format!("{}/.skill-library.json", rig.work);
    fs::write(&manifest_file, "old manifest").unwrap();
    let id = crash_at(&rig, "manifest", rig.operations(manifest_value("lib-four")));
    assert!(fs::metadata(rig.journal()).is_ok());
    assert_eq!(read(&manifest_file), pretty(&manifest_value("lib-four")));
    let fresh = rig.transactions(|_| Ok(()));
    fresh
        .recover(&mut || Ok(Some("another-operation".to_string())))
        .unwrap();
    assert!(fresh.recovery().is_none());
    assert_eq!(read(&manifest_file), "old manifest");
    missing(&format!("{}/made", rig.work));
    missing(&rig.journal());
    missing(&rig.lock());
    assert!(rig.leftovers().is_empty());
    assert!(id.starts_with("operation"));
}

#[test]
fn recovery_finishes_cleanup_when_the_state_marker_names_the_journal() {
    let rig = Rig::new("recover-commit");
    let manifest_file = format!("{}/.skill-library.json", rig.work);
    fs::write(&manifest_file, "old manifest").unwrap();
    let id = crash_at(&rig, "manifest", rig.operations(manifest_value("lib-five")));
    let fresh = rig.transactions(|_| Ok(()));
    fresh.recover(&mut || Ok(Some(id.clone()))).unwrap();
    assert!(fresh.recovery().is_none());
    assert_eq!(read(&manifest_file), pretty(&manifest_value("lib-five")));
    assert!(is_dir(&format!("{}/made", rig.work)));
    missing(&rig.journal());
    assert!(rig.leftovers().is_empty());
}

#[test]
fn recovery_pauses_when_a_journaled_path_changed_and_reports_the_path() {
    let rig = Rig::new("blocked");
    crash_at(&rig, "mkdir", rig.operations(manifest_value("lib-six")));
    let made = format!("{}/made", rig.work);
    fs::remove_dir(&made).unwrap();
    fs::create_dir(&made).unwrap();
    let fresh = rig.transactions(|_| Ok(()));
    fresh.recover(&mut || Ok(None)).unwrap();
    let message = fresh.recovery().expect("recovery pause");
    assert!(message.starts_with("Recovery paused because this path changed: "));
    assert!(message.contains(&made));
    assert!(message.ends_with("Restore the reviewed location and restart the app."));
    let blocked = fresh.assert_ready().unwrap_err();
    assert_eq!(blocked.code.as_deref(), Some("RECOVERY_BLOCKED"));
    assert_eq!(blocked.status, Some(409));
    let guard = fresh.guard(&mut || Ok(Value::Null)).unwrap_err();
    assert_eq!(guard.code.as_deref(), Some("RECOVERY_BLOCKED"));
    assert!(fs::metadata(rig.journal()).is_ok());
    missing(&rig.lock());
    assert!(is_dir(&made));
}

#[test]
fn a_malformed_or_foreign_journal_pauses_recovery() {
    for (index, content) in [
        "not json",
        "{\"version\":2,\"id\":\"x\",\"steps\":[]}",
        "{\"version\":1,\"id\":3,\"steps\":[]}",
        "{\"version\":1,\"id\":\"x\"}",
    ]
    .iter()
    .enumerate()
    {
        let rig = Rig::new(&format!("malformed-{index}"));
        fs::write(rig.journal(), content).unwrap();
        let fresh = rig.transactions(|_| Ok(()));
        fresh.recover(&mut || Ok(None)).unwrap();
        let message = fresh.recovery().expect("recovery pause");
        assert!(message.contains(&rig.journal()));
        missing(&rig.lock());
    }
}

#[test]
fn a_leftover_journal_blocks_a_new_run() {
    let rig = Rig::new("leftover");
    fs::write(rig.journal(), "{\"version\":1,\"id\":\"old\",\"steps\":[]}").unwrap();
    let transactions = rig.transactions(|_| Ok(()));
    let error = transactions
        .run("operation-7", Vec::new(), &mut |_| Ok(()), None)
        .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("RECOVERY_BLOCKED"));
    assert_eq!(
        read(&rig.journal()),
        "{\"version\":1,\"id\":\"old\",\"steps\":[]}"
    );
    missing(&rig.lock());
}

#[test]
fn a_lock_left_by_a_dead_process_is_replaced_and_a_live_lock_blocks() {
    let rig = Rig::new("lock");
    let mut child = std::process::Command::new("true").spawn().unwrap();
    let dead = child.id();
    child.wait().unwrap();
    fs::write(rig.lock(), dead.to_string()).unwrap();
    let transactions = rig.transactions(|_| Ok(()));
    let seen = Arc::new(Mutex::new(String::new()));
    let captured = seen.clone();
    let lock_path = rig.lock();
    transactions
        .guard(&mut || {
            *captured.lock().unwrap() = fs::read_to_string(&lock_path).unwrap();
            Ok(Value::Null)
        })
        .unwrap();
    assert_eq!(*seen.lock().unwrap(), std::process::id().to_string());
    missing(&rig.lock());

    fs::write(rig.lock(), std::process::id().to_string()).unwrap();
    let busy = transactions.guard(&mut || Ok(Value::Null)).unwrap_err();
    assert_eq!(busy.code.as_deref(), Some("LIBRARY_BUSY"));
    assert_eq!(read(&rig.lock()), std::process::id().to_string());

    fs::write(rig.lock(), "not a pid").unwrap();
    let busy = transactions.guard(&mut || Ok(Value::Null)).unwrap_err();
    assert_eq!(busy.code.as_deref(), Some("LIBRARY_BUSY"));
    fs::remove_file(rig.lock()).unwrap();
    assert!(rig.leftovers().is_empty());
    let temp: Vec<String> = sorted_names(&rig.data)
        .into_iter()
        .filter(|name| name.starts_with(".skill-visualizer-"))
        .collect();
    assert!(temp.is_empty());
}

#[test]
fn a_guard_inside_a_guard_is_refused_but_runs_inside_a_guard_reuse_it() {
    let rig = Rig::new("nested");
    let transactions = Arc::new(rig.transactions(|_| Ok(())));
    let inner = transactions.clone();
    let operations = rig.operations(manifest_value("lib-eight"));
    transactions
        .guard(&mut || {
            let busy = inner.guard(&mut || Ok(Value::Null)).unwrap_err();
            assert_eq!(busy.code.as_deref(), Some("LIBRARY_BUSY"));
            inner
                .run("operation-8", operations.clone(), &mut |_| Ok(()), None)
                .map(|_| Value::Null)
        })
        .unwrap();
    assert!(is_dir(&format!("{}/made", rig.work)));
    missing(&rig.lock());
}

#[test]
fn the_install_step_populates_a_stage_and_recovery_preserves_external_additions() {
    let rig = Rig::new("install");
    let parent = entry(&rig.work).unwrap().unwrap();
    let target = format!("{}/installed", rig.work);
    let operation = json!({ "kind": "install", "file": target, "parent": parent });
    let transactions = rig.transactions(|_| Ok(()));
    transactions
        .run(
            "operation-9",
            vec![operation.clone()],
            &mut |_| Ok(()),
            Some(&mut |directory: &str| {
                fs::write(format!("{directory}/SKILL.md"), "content")
                    .map_err(|error| Fail::new(error.to_string(), 500))
            }),
        )
        .unwrap();
    assert_eq!(read(&format!("{target}/SKILL.md")), "content");
    assert!(rig.leftovers().is_empty());

    let rig = Rig::new("install-blocked");
    let target = format!("{}/installed", rig.work);
    let parent = entry(&rig.work).unwrap().unwrap();
    let operation = json!({ "kind": "install", "file": target, "parent": parent });
    let crashing = rig.transactions(|label| {
        if label == "install" {
            panic!("simulated crash");
        }
        Ok(())
    });
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let _ = crashing.run(
            "operation-10",
            vec![operation],
            &mut |_| Ok(()),
            Some(&mut |directory: &str| {
                fs::write(format!("{directory}/SKILL.md"), "content")
                    .map_err(|error| Fail::new(error.to_string(), 500))
            }),
        );
    }));
    assert!(outcome.is_err());
    fs::remove_file(rig.lock()).unwrap();
    fs::write(format!("{target}/new.txt"), "external").unwrap();
    let fresh = rig.transactions(|_| Ok(()));
    fresh.recover(&mut || Ok(None)).unwrap();
    assert!(fresh.recovery().unwrap().contains("Recovery paused"));
    assert_eq!(read(&format!("{target}/new.txt")), "external");
}

#[test]
fn a_failing_populate_rolls_the_install_back_without_leaving_a_stage() {
    let rig = Rig::new("install-fail");
    let parent = entry(&rig.work).unwrap().unwrap();
    let target = format!("{}/installed", rig.work);
    let operation = json!({ "kind": "install", "file": target, "parent": parent });
    let transactions = rig.transactions(|_| Ok(()));
    let error = transactions
        .run(
            "operation-11",
            vec![operation],
            &mut |_| Ok(()),
            Some(&mut |directory: &str| {
                fs::write(format!("{directory}/partial.md"), "partial").unwrap();
                Err(Fail::new("populate failed", 500))
            }),
        )
        .unwrap_err();
    assert_eq!(error.message, "populate failed");
    missing(&target);
    assert!(rig.leftovers().is_empty());
    missing(&rig.journal());
}

#[test]
fn entries_use_the_dev_ino_birthtime_identity_and_size_mtime_ctime_stamp() {
    let env = Env::new("entry");
    let file = format!("{}/file.txt", env.root);
    fs::write(&file, "hello").unwrap();
    let found = entry(&file).unwrap().unwrap();
    let stat = fs::symlink_metadata(&file).unwrap();
    let identity = found["identity"].as_str().unwrap();
    let parts: Vec<&str> = identity.split(':').collect();
    assert_eq!(parts.len(), 3);
    assert_eq!(parts[0], stat.dev().to_string());
    assert_eq!(parts[1], stat.ino().to_string());
    let birth = stat
        .created()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    assert_eq!(parts[2], birth.to_string());
    assert_eq!(found["type"], "file");
    assert_eq!(found["device"], stat.dev().to_string());
    let stamp: Vec<String> = found["stamp"]
        .as_str()
        .unwrap()
        .split(':')
        .map(str::to_string)
        .collect();
    assert_eq!(stamp[0], "5");
    assert_eq!(
        stamp[1],
        (i128::from(stat.mtime()) * 1_000_000_000 + i128::from(stat.mtime_nsec())).to_string()
    );
    assert_eq!(
        stamp[2],
        (i128::from(stat.ctime()) * 1_000_000_000 + i128::from(stat.ctime_nsec())).to_string()
    );
    let keys: Vec<&String> = found.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["identity", "type", "device", "stamp"]);
    let alias = format!("{}/alias", env.root);
    link("file.txt", &alias);
    let linked = entry(&alias).unwrap().unwrap();
    assert_eq!(linked["type"], "link");
    assert_eq!(linked["target"], "file.txt");
    let keys: Vec<&String> = linked.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["identity", "type", "target", "device", "stamp"]);
    assert!(!same_entry(&found, &linked));
    assert!(same_entry(&found, &entry(&file).unwrap().unwrap()));
    assert!(entry(&format!("{}/absent", env.root)).unwrap().is_none());
    assert_eq!(entry(&env.root).unwrap().unwrap()["type"], "directory");
}

#[test]
fn folder_version_hashes_the_listing_in_node_field_order() {
    let env = Env::new("version");
    let folder = format!("{}/folder", env.root);
    put(&format!("{folder}/b/c.txt"), "c");
    put(&format!("{folder}/a.txt"), "a");
    link("a.txt", &format!("{folder}/z-link"));
    let facts = |relative: &str| {
        let item = entry(&format!("{folder}/{relative}")).unwrap().unwrap();
        json!([
            relative,
            item["identity"],
            item["stamp"],
            item.get("target").cloned().unwrap_or(Value::Null)
        ])
    };
    let expected = digest(
        serde_json::to_string(&json!([
            facts("a.txt"),
            facts("b"),
            facts("z-link"),
            facts("b/c.txt")
        ]))
        .unwrap(),
    );
    assert_eq!(folder_version(&folder).unwrap(), expected);
    put(&format!("{folder}/b/d.txt"), "d");
    assert_ne!(folder_version(&folder).unwrap(), expected);
}

#[test]
fn tree_hashes_relative_type_identity_stamp_target_and_flags_nested_skills() {
    let env = Env::new("tree");
    let folder = format!("{}/skill", env.root);
    put(&format!("{folder}/SKILL.md"), "x");
    put(&format!("{folder}/references/a.md"), "a");
    link("references/a.md", &format!("{folder}/pointer"));
    let found = tree(&folder).unwrap();
    assert_eq!(found["nested"], json!(false));
    assert_eq!(found["source"], entry(&folder).unwrap().unwrap());
    let fact = |relative: &str| {
        let item = entry(&format!("{folder}/{relative}")).unwrap().unwrap();
        json!([
            relative,
            item["type"],
            item["identity"],
            item["stamp"],
            item.get("target").cloned().unwrap_or(Value::Null)
        ])
    };
    let expected = digest(
        serde_json::to_string(&json!([
            fact("SKILL.md"),
            fact("pointer"),
            fact("references"),
            fact("references/a.md")
        ]))
        .unwrap(),
    );
    assert_eq!(found["version"], expected);
    put(&format!("{folder}/references/SKILL.md"), "nested");
    assert_eq!(tree(&folder).unwrap()["nested"], json!(true));
    link("/etc/hosts", &format!("{folder}/absolute"));
    let error = tree(&folder).unwrap_err();
    assert_eq!(error.code.as_deref(), Some("LIBRARY_CONFLICT"));
    assert!(error.message.contains("cannot move safely"));
}

#[test]
fn move_without_replacing_refuses_an_occupied_destination_and_changed_sources() {
    let env = Env::new("move");
    let source = format!("{}/source", env.root);
    let destination = format!("{}/destination", env.root);
    put(&format!("{source}/file.txt"), "x");
    let info = entry(&source).unwrap().unwrap();
    move_without_replacing(&source, &destination, &info).unwrap();
    assert_eq!(read(&format!("{destination}/file.txt")), "x");
    missing(&source);
    fs::create_dir(&source).unwrap();
    let again = entry(&source).unwrap().unwrap();
    let error = move_without_replacing(&source, &destination, &again).unwrap_err();
    assert_eq!(error.code.as_deref(), Some("STALE_REVIEW"));
    let stale = entry(&destination).unwrap().unwrap();
    fs::remove_dir(&source).unwrap();
    fs::create_dir(&source).unwrap();
    let error =
        move_without_replacing(&source, &format!("{}/other", env.root), &stale).unwrap_err();
    assert_eq!(error.code.as_deref(), Some("STALE_REVIEW"));
    missing(&format!("{}/other", env.root));
    let file = format!("{}/file.txt", env.root);
    put(&file, "data");
    let file_info = entry(&file).unwrap().unwrap();
    move_without_replacing(&file, &format!("{}/moved.txt", env.root), &file_info).unwrap();
    assert_eq!(read(&format!("{}/moved.txt", env.root)), "data");
}
