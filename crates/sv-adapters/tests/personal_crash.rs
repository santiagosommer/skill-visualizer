#![allow(clippy::result_large_err)]
mod personal_support;

use personal_support::*;
use serde_json::{json, Value};
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use sv_adapters::store::{create_store, StoreOptions};
use sv_adapters::transactions::Checkpoint;
use sv_app::api::LibraryApi;
use sv_domain::Fail;

#[test]
fn crash_child() {
    let Ok(point) = std::env::var("SV_CRASH_POINT") else {
        return;
    };
    let home = std::env::var("SV_CRASH_HOME").unwrap();
    let data = std::env::var("SV_CRASH_DATA").unwrap();
    let input = std::env::var("SV_CRASH_INPUT").unwrap();
    let occurrence: i64 = std::env::var("SV_CRASH_OCCURRENCE")
        .unwrap()
        .parse()
        .unwrap();
    let remaining = Arc::new(AtomicI64::new(occurrence));
    let target = point.clone();
    let checkpoint: Checkpoint = Arc::new(move |phase| {
        if target == "rollback:unlink" && phase == "link" {
            return Err(Fail::new("Force rollback", 500));
        }
        if phase == target && remaining.fetch_sub(1, Ordering::SeqCst) == 1 {
            unsafe {
                libc::kill(libc::getpid(), libc::SIGKILL);
            }
            std::thread::sleep(std::time::Duration::from_secs(3600));
        }
        Ok(())
    });
    let store = create_store(StoreOptions {
        home_dir: home,
        data_dir: data,
        transaction_checkpoint: Some(checkpoint),
    })
    .unwrap();
    if input == "install" {
        store.create_skill(&payload("interrupted-install")).unwrap();
        return;
    }
    let request: Value = serde_json::from_str(&input).unwrap();
    let review = store.review_library(&request).unwrap();
    let _ = store.apply_library(&json!({
        "token": review["token"],
        "rows": ids(&review, enabled_rows)
    }));
}

fn crash_during(env: &Env, input: &str, phase: &str, occurrence: u32) {
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "crash_child", "--nocapture", "--test-threads=1"])
        .env("SV_CRASH_HOME", &env.home)
        .env("SV_CRASH_DATA", &env.data)
        .env("SV_CRASH_POINT", phase)
        .env("SV_CRASH_INPUT", input)
        .env("SV_CRASH_OCCURRENCE", occurrence.to_string())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert_eq!(status.code(), None);
    assert_eq!(status.signal(), Some(libc::SIGKILL));
}

fn relocation_restart(phase: &str) {
    let f = fixture(&format!("restart-{}", phase.replace(':', "-")), true);
    let skill = f.store.create_skill(&payload("crash-test")).unwrap();
    reviewed(&f.store, claude(), default_rows).unwrap();
    crash_during(
        &f.env,
        &json!({ "action": "relocate", "path": "~/moved" }).to_string(),
        phase,
        1,
    );
    let reopened = f.env.store();
    let committed = phase == "commit";
    let current = f.location(if committed {
        "moved"
    } else {
        "dotfiles/work/agents"
    });
    let alternate = f.location(if committed {
        "dotfiles/work/agents"
    } else {
        "moved"
    });
    let settings = reopened.library_settings().unwrap();
    assert_eq!(settings["recovery"], Value::Null);
    assert_eq!(settings["root"], current);
    assert_eq!(review_status(&settings, &id_of(&skill), "claude"), "owned");
    assert_eq!(
        readlink(&f.location(".claude/skills/crash-test")),
        format!("{current}/skills/crash-test")
    );
    missing(&format!("{alternate}/.skill-library.json"));
    missing(&format!("{}/library-operation.json", f.env.data));
}

#[test]
fn restart_rolls_back_relocation_after_process_death_at_move() {
    relocation_restart("move");
}

#[test]
fn restart_rolls_back_relocation_after_process_death_at_manifest() {
    relocation_restart("manifest");
}

#[test]
fn restart_rolls_back_relocation_after_process_death_at_link() {
    relocation_restart("link");
}

#[test]
fn restart_finishes_relocation_after_process_death_at_commit() {
    relocation_restart("commit");
}

fn bulk_restart(phase: &str, occurrence: u32) {
    let f = fixture(&format!("bulk-{phase}"), true);
    let names = ["first-import", "second-import"];
    for name in names {
        put(
            &f.location(&format!(".claude/skills/{name}/SKILL.md")),
            FIXTURE_SKILL,
        );
    }
    crash_during(
        &f.env,
        &with(claude(), "importMode", json!("client")).to_string(),
        phase,
        occurrence,
    );
    let reopened = f.env.store();
    let settings = reopened.library_settings().unwrap();
    let committed = phase == "commit";
    assert_eq!(settings["recovery"], Value::Null);
    let connected = settings["clients"]
        .as_array()
        .unwrap()
        .iter()
        .find(|client| client["id"] == "claude")
        .unwrap()["connected"]
        .clone();
    assert_eq!(connected, json!(committed));
    assert_eq!(
        settings["skills"].as_array().unwrap().len(),
        if committed { names.len() } else { 0 }
    );
    for name in names {
        let source = f.location(&format!(".claude/skills/{name}"));
        let target = f.location(&format!("dotfiles/work/agents/skills/{name}"));
        assert_eq!(read(&format!("{source}/SKILL.md")), FIXTURE_SKILL);
        if committed {
            let item = settings["skills"]
                .as_array()
                .unwrap()
                .iter()
                .find(|skill| skill["name"] == name)
                .unwrap();
            assert_eq!(review_status(&settings, &id_of(item), "claude"), "owned");
            assert_eq!(readlink(&source), target);
        } else {
            assert!(is_dir(&source));
            missing(&target);
        }
    }
    missing(&format!("{}/library-operation.json", f.env.data));
}

#[test]
fn bulk_import_restart_at_move_preserves_the_originals_and_coherent_client_ownership() {
    bulk_restart("move", 2);
}

#[test]
fn bulk_import_restart_at_link_preserves_the_originals_and_coherent_client_ownership() {
    bulk_restart("link", 1);
}

#[test]
fn bulk_import_restart_at_commit_preserves_the_originals_and_coherent_client_ownership() {
    bulk_restart("commit", 1);
}

#[test]
fn restart_preserves_external_additions_to_an_installed_folder_after_an_interrupted_transaction() {
    let f = fixture("install-crash", true);
    crash_during(&f.env, "install", "install", 1);
    let added = f.location("dotfiles/work/agents/skills/interrupted-install/new.txt");
    put(&added, "New file from another editor.");
    let reopened = f.env.store();
    let recovery = reopened.library_settings().unwrap()["recovery"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(recovery.contains("Recovery paused"));
    assert_eq!(read(&added), "New file from another editor.");
    let error = reopened.create_skill(&payload("after-block")).unwrap_err();
    assert_eq!(error.code.as_deref(), Some("RECOVERY_BLOCKED"));
}

#[test]
fn restart_can_repeat_an_inverse_link_step_interrupted_before_its_journal_update() {
    let f = fixture("inverse", true);
    reviewed(&f.store, claude(), default_rows).unwrap();
    let skill = f
        .store
        .create_skill(&payload("inverse-checkpoint"))
        .unwrap();
    crash_during(
        &f.env,
        &json!({ "action": "relocate", "path": "~/moved" }).to_string(),
        "rollback:unlink",
        1,
    );
    let reopened = f.env.store();
    let settings = reopened.library_settings().unwrap();
    assert_eq!(settings["recovery"], Value::Null);
    assert_eq!(review_status(&settings, &id_of(&skill), "claude"), "owned");
    assert_eq!(
        readlink(&f.location(".claude/skills/inverse-checkpoint")),
        f.location("dotfiles/work/agents/skills/inverse-checkpoint")
    );
    missing(&f.location("moved"));
}

fn skeleton(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            if map.contains_key("$entry") {
                return "E".into();
            }
            if map.contains_key("$folderVersion") {
                return "s".into();
            }
            let keys: Vec<&str> = map.keys().map(String::as_str).collect();
            if keys == ["identity", "type", "device", "stamp"]
                || keys == ["identity", "type", "target", "device", "stamp"]
            {
                return "E".into();
            }
            let fields: Vec<String> = map
                .iter()
                .map(|(key, item)| {
                    let name = if key.starts_with('/') || key.starts_with("{{") {
                        "*"
                    } else {
                        key.as_str()
                    };
                    format!("{name}:{}", skeleton(item))
                })
                .collect();
            format!("{{{}}}", fields.join(","))
        }
        Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(skeleton).collect();
            format!("[{}]", parts.join(","))
        }
        Value::String(_) => "s".into(),
        Value::Number(_) => "n".into(),
        Value::Bool(_) => "b".into(),
        Value::Null => "null".into(),
    }
}

fn node_journal(scenario: &str) -> Value {
    let text = std::fs::read_to_string(format!(
        "{}/tests/fixtures/personal/{scenario}/journal.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    serde_json::from_str(&text).unwrap()
}

fn same_shape(scenario: &str, env: &Env) {
    let rust: Value = serde_json::from_str(
        &std::fs::read_to_string(format!("{}/library-operation.json", env.data)).unwrap(),
    )
    .unwrap();
    let node = node_journal(scenario);
    assert_eq!(
        rust.as_object().unwrap().keys().collect::<Vec<_>>(),
        node.as_object().unwrap().keys().collect::<Vec<_>>()
    );
    let rust_steps = rust["steps"].as_array().unwrap();
    let node_steps = node["steps"].as_array().unwrap();
    assert_eq!(rust_steps.len(), node_steps.len());
    for (index, (written, expected)) in rust_steps.iter().zip(node_steps).enumerate() {
        assert_eq!(
            skeleton(written),
            skeleton(expected),
            "step {index} ({})",
            expected["kind"]
        );
    }
}

#[test]
fn the_rust_journal_has_the_same_fields_and_key_order_as_the_node_journal_for_a_relocation() {
    let f = fixture("shape-relocate", true);
    f.store.create_skill(&payload("crash-test")).unwrap();
    reviewed(&f.store, claude(), default_rows).unwrap();
    crash_during(
        &f.env,
        &json!({ "action": "relocate", "path": "~/moved" }).to_string(),
        "link",
        1,
    );
    same_shape("relocate-link", &f.env);
}

#[test]
fn the_rust_journal_has_the_same_fields_and_key_order_as_the_node_journal_for_an_import() {
    let f = fixture("shape-import", true);
    for name in ["first-import", "second-import"] {
        put(
            &f.location(&format!(".claude/skills/{name}/SKILL.md")),
            FIXTURE_SKILL,
        );
    }
    crash_during(
        &f.env,
        &with(claude(), "importMode", json!("client")).to_string(),
        "move",
        2,
    );
    same_shape("import-second-move", &f.env);
}

#[test]
fn the_rust_journal_has_the_same_fields_and_key_order_as_the_node_journal_for_an_install() {
    let f = fixture("shape-install", true);
    reviewed(&f.store, claude(), default_rows).unwrap();
    f.store.create_skill(&payload("existing")).unwrap();
    crash_during(&f.env, "install", "link", 1);
    same_shape("install-linked", &f.env);
}
