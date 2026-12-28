#![allow(clippy::result_large_err)]

mod common;
mod personal_support;

use common::snapshot;
use personal_support::{
    claude, default_rows, fixture, link, payload, put, reviewed, Env, FIXTURE_SKILL,
};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use sv_adapters::source_roots::source_roots;
use sv_adapters::workspace::create_workspace;
use sv_app::api::LibraryApi;
use sv_app::ports::{InstallRequest, Workspace};
use sv_domain::Fail;

fn workspace(env: &Env) -> impl Workspace {
    fs::create_dir_all(&env.data).unwrap();
    create_workspace(&env.home, &env.data, source_roots(&env.home))
}

fn shared() -> InstallRequest {
    InstallRequest {
        name: "fixture".into(),
        target: "shared".into(),
        content: Some(FIXTURE_SKILL.into()),
        source: None,
        rewrite: None,
    }
}

fn item(env: &Env) -> Value {
    let main = env.location(".agents/skills/fixture/SKILL.md");
    json!({"id": "one", "name": "fixture", "path": main, "locations": [main, env.location(".claude/skills/fixture/SKILL.md")]})
}

fn archive() -> Value {
    json!({"archiveId": "retired-one", "retiredAt": "2026-01-01T00:00:00Z"})
}

fn retire(env: &Env, space: &impl Workspace) -> Value {
    let mut record = Value::Null;
    space
        .retire_skill(&item(env), &[], &archive(), &mut |value| {
            record = value;
            Ok(())
        })
        .unwrap();
    record
}

fn check_restore_parents(changed: &str) {
    let env = Env::new("restore-parents");
    let space = workspace(&env);
    let formerly_linked = env.location("client-root");
    fs::create_dir(&formerly_linked).unwrap();
    link(&formerly_linked, &env.location(changed));
    space.install_skill(shared(), &mut |_| Ok(())).unwrap();
    let record = retire(&env, &space);
    fs::remove_file(env.location(changed)).unwrap();
    let other = if changed == ".claude" {
        ".agents"
    } else {
        ".claude"
    };
    fs::remove_dir(env.location(&format!("{other}/skills"))).unwrap();
    let before = snapshot(&env.root);
    let error = space
        .restore_skill(&record, &mut || panic!("unexpected commit"))
        .unwrap_err();
    assert_eq!(error.status, Some(409));
    assert_eq!(snapshot(&env.root), before);
}

#[test]
fn refused_restore_does_not_create_original_parents() {
    check_restore_parents(".agents");
}

#[test]
fn refused_restore_does_not_create_alias_or_original_parents() {
    check_restore_parents(".claude");
}

#[test]
fn failed_install_preserves_a_file_added_by_another_writer() {
    let env = Env::new("install-rollback");
    let space = workspace(&env);
    let note = env.location(".agents/skills/fixture/notes.txt");
    let outcome = space.install_skill(shared(), &mut |_| {
        fs::write(&note, "local notes").unwrap();
        Err(Fail::new("state write failed", 500))
    });
    assert!(outcome.is_err());
    assert_eq!(fs::read_to_string(note).unwrap(), "local notes");
}

#[test]
fn failed_retirement_leaves_an_externally_edited_archive_in_place() {
    let env = Env::new("retire-rollback");
    let space = workspace(&env);
    space.install_skill(shared(), &mut |_| Ok(())).unwrap();
    let mut note = PathBuf::new();
    let outcome = space.retire_skill(&item(&env), &[], &archive(), &mut |record| {
        note = Path::new(record["directory"].as_str().unwrap()).join("notes.txt");
        fs::write(&note, "local notes").unwrap();
        Err(Fail::new("state write failed", 500))
    });
    assert!(outcome.is_err());
    assert_eq!(fs::read_to_string(note).unwrap(), "local notes");
}

#[test]
fn failed_restore_leaves_an_externally_edited_original_in_place() {
    let env = Env::new("restore-rollback");
    let space = workspace(&env);
    space.install_skill(shared(), &mut |_| Ok(())).unwrap();
    let record = retire(&env, &space);
    let note = env.location(".agents/skills/fixture/notes.txt");
    let outcome = space.restore_skill(&record, &mut || {
        fs::write(&note, "local notes").unwrap();
        Err(Fail::new("state write failed", 500))
    });
    assert!(outcome.is_err());
    assert_eq!(fs::read_to_string(note).unwrap(), "local notes");
}

#[test]
fn project_catalog_omits_cargo_output_but_keeps_the_neighboring_original() {
    let env = Env::new("cargo-output");
    let store = env.store();
    let project = env.location("project");
    let original = format!("{project}/source/fixture/SKILL.md");
    put(&original, FIXTURE_SKILL);
    put(
        &format!("{project}/target/debug/out/generated/SKILL.md"),
        FIXTURE_SKILL,
    );
    store.add_project(&json!({"path": project})).unwrap();
    let overview = store.overview().unwrap();
    let paths: Vec<_> = overview["skills"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, [original]);
    assert_eq!(overview["skills"][0]["writable"], true);
    assert_eq!(overview["warnings"], json!([]));
}

fn check_rejected_creation(configured: bool, oversized: bool) {
    let f = fixture("unreadable-create", configured);
    if configured {
        reviewed(&f.store, claude(), default_rows).unwrap();
    }
    f.store.create_skill(&payload("existing")).unwrap();
    let mut input = payload("invalid");
    if oversized {
        input["description"] = json!("界".repeat(2000));
        input["body"] = json!("a".repeat(2 * 1024 * 1024 - 5000));
    } else {
        input["body"] = json!("line one\0line two");
    }
    let before = snapshot(&f.env.root);
    let outcome = f.store.create_skill(&input);
    assert_eq!(
        snapshot(&f.env.root),
        before,
        "creation returned {outcome:?}"
    );
    let status = outcome.unwrap_err().status;
    assert!(
        status == Some(400) || (oversized && status == Some(413)),
        "unexpected status: {status:?}"
    );
}

#[test]
fn legacy_creation_rejects_nul_without_changes() {
    check_rejected_creation(false, false);
}

#[test]
fn library_creation_rejects_nul_without_changes() {
    check_rejected_creation(true, false);
}

#[test]
fn legacy_creation_rejects_an_oversized_final_document_without_changes() {
    check_rejected_creation(false, true);
}

#[test]
fn library_creation_rejects_an_oversized_final_document_without_changes() {
    check_rejected_creation(true, true);
}

fn check_oversized_copy(configured: bool) {
    let f = fixture("oversized-copy", configured);
    if configured {
        reviewed(&f.store, claude(), default_rows).unwrap();
    }
    let mut content = String::from("---\nname: a\ndescription: d\n---\n");
    content.push_str(&"x".repeat(2 * 1024 * 1024 - content.len()));
    put(&f.location(".codex/skills/a/SKILL.md"), &content);
    let overview = f.store.overview().unwrap();
    let id = overview["skills"][0]["id"].as_str().unwrap();
    assert_eq!(
        f.store.read_file(Some(id), "SKILL.md").unwrap()["content"],
        content
    );
    let before = snapshot(&f.env.root);
    let error = f
        .store
        .copy_skill(&json!({"id": id, "name": "longer-copy", "target": "shared"}))
        .unwrap_err();
    assert_eq!(error.status, Some(400));
    assert_eq!(snapshot(&f.env.root), before);
    let copied = f
        .store
        .copy_skill(&json!({"id": id, "name": "b", "target": "shared"}))
        .unwrap();
    let file = f
        .store
        .read_file(copied["id"].as_str(), "SKILL.md")
        .unwrap();
    assert_eq!(file["content"], content.replacen("name: a", "name: b", 1));
}

#[test]
fn legacy_copy_rejects_an_oversized_rewrite_without_changes() {
    check_oversized_copy(false);
}

#[test]
fn library_copy_rejects_an_oversized_rewrite_without_changes() {
    check_oversized_copy(true);
}
