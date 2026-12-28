#![allow(clippy::result_large_err)]

mod common;

use common::{failure, fixture, names, status, write, Env};
use serde_json::{json, Value};
use std::fs;
use std::os::unix::fs::symlink;
use sv_adapters::discovery::create_discovery;
use sv_adapters::local_data::create_local_data;
use sv_adapters::source_roots::source_roots;
use sv_adapters::workspace::create_workspace;
use sv_app::api::LibraryApi;
use sv_app::library::{Library, LibraryPorts};
use sv_app::ports::LocalData;
use sv_domain::{Fail, Outcome};

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

fn create(store: &Library) -> Value {
    store
        .create_skill(&json!({
            "name": "review-code",
            "description": "Review code changes",
            "body": "# Review\nInspect each changed file.",
            "target": "shared"
        }))
        .unwrap()
}

fn id_of(value: &Value) -> String {
    value["id"].as_str().unwrap().to_string()
}

fn read(store: &Library, id: &str, file: &str) -> Value {
    store.read_file(Some(id), file).unwrap()
}

fn save(store: &Library, id: &str, file: &str, content: &str, version: &Value) -> Outcome<Value> {
    store.save_file(&json!({"id": id, "file": file, "content": content, "version": version}))
}

fn is_link(file: &str) -> bool {
    fs::symlink_metadata(file).unwrap().file_type().is_symlink()
}

fn missing(file: &str) -> bool {
    matches!(fs::symlink_metadata(file), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
}

fn skills(store: &Library) -> Vec<Value> {
    store.overview().unwrap()["skills"]
        .as_array()
        .unwrap()
        .clone()
}

#[test]
fn claude_plugin_cache_is_discovered_as_readonly_even_through_a_personal_alias() {
    let env = Env::new("store");
    let store = env.store();
    let folder = env.path(".claude/plugins/cache/provider/tool/1/skills/review");
    write(&format!("{folder}/SKILL.md"), fixture("claude-review"));
    fs::create_dir_all(env.path(".agents/skills")).unwrap();
    symlink(&folder, env.path(".agents/skills/review")).unwrap();
    let inventory = store.overview().unwrap();
    assert_eq!(inventory["skills"].as_array().unwrap().len(), 1);
    let item = &inventory["skills"][0];
    assert_eq!(item["writable"], false);
    assert_eq!(item["scope"], "plugin");
    assert_eq!(
        status(store.retire_skill(&json!({"id": item["id"]}))),
        Some(403)
    );
}

#[test]
fn shared_creation_discovers_one_original_with_two_locations_and_persistent_metadata() {
    let env = Env::new("store");
    let store = env.store();
    let id = id_of(&create(&store));
    let overview = store.overview().unwrap();
    assert_eq!(overview["skills"].as_array().unwrap().len(), 1);
    assert_eq!(
        overview["skills"][0]["locations"].as_array().unwrap().len(),
        2
    );
    assert_eq!(overview["skills"][0]["id"], id);
    assert_eq!(
        fs::canonicalize(env.path(".claude/skills/review-code")).unwrap(),
        std::path::PathBuf::from(env.path(".agents/skills/review-code"))
    );
    store
        .metadata(&json!({"id": id, "category": "Engineering", "tags": ["review", "review"], "favorite": true}))
        .unwrap();
    let reopened = env.store();
    let again = reopened.overview().unwrap();
    assert_eq!(again["skills"][0]["tags"], json!(["review"]));
    assert_eq!(again["skills"][0]["favorite"], true);
    let duplicate = store.create_skill(&json!({
        "name": "review-code", "description": "Review code changes",
        "body": "# Review\nInspect each changed file.", "target": "shared"
    }));
    assert_eq!(status(duplicate), Some(409));
}

#[test]
fn edits_preserve_original_links_retain_history_and_detect_external_changes() {
    let env = Env::new("store");
    let store = env.store();
    let id = id_of(&create(&store));
    let first = read(&store, &id, "SKILL.md");
    let updated = format!("{}\nUpdated", first["content"].as_str().unwrap());
    let second = save(&store, &id, "SKILL.md", &updated, &first["version"]).unwrap();
    assert_ne!(second["version"], first["version"]);
    assert!(is_link(&env.path(".claude/skills/review-code")));
    let history = store.history(Some(&id), "SKILL.md").unwrap();
    assert_eq!(history["revisions"][0]["content"], first["content"]);
    let restored = store
        .restore_file(&json!({
            "id": id, "file": "SKILL.md",
            "revision": history["revisions"][0]["id"], "version": second["version"]
        }))
        .unwrap();
    assert_eq!(restored["content"], first["content"]);
    fs::write(
        restored["path"].as_str().unwrap(),
        format!("{}\nExternal", first["content"].as_str().unwrap()),
    )
    .unwrap();
    let error = failure(save(&store, &id, "SKILL.md", "stale", &restored["version"]));
    assert_eq!(error.status, Some(409));
    assert_eq!(error.code.as_deref(), Some("CONFLICT"));
    assert!(error.current.unwrap()["content"]
        .as_str()
        .unwrap()
        .ends_with("External"));
}

#[test]
fn serial_writes_cannot_both_overwrite_the_same_version() {
    let env = Env::new("store");
    let store = env.store();
    let id = id_of(&create(&store));
    let current = read(&store, &id, "SKILL.md");
    let handles: Vec<_> = ["one", "two"]
        .into_iter()
        .map(|text| {
            let store = store.clone();
            let id = id.clone();
            let current = current.clone();
            std::thread::spawn(move || {
                save(
                    &store,
                    &id,
                    "SKILL.md",
                    &format!("{}{text}", current["content"].as_str().unwrap()),
                    &current["version"],
                )
            })
        })
        .collect();
    let results: Vec<_> = handles
        .into_iter()
        .map(|handle| handle.join().unwrap())
        .collect();
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|result| matches!(result, Err(error) if error.status == Some(409)))
            .count(),
        1
    );
}

#[test]
fn file_boundaries_reject_traversal_external_links_and_binary_text_reads() {
    let env = Env::new("store");
    let store = env.store();
    let id = id_of(&create(&store));
    let skill = env.path(".agents/skills/review-code");
    write(&env.path("private.txt"), "private");
    symlink(env.path("private.txt"), format!("{skill}/external.txt")).unwrap();
    fs::write(format!("{skill}/image.bin"), [0u8, 1, 2]).unwrap();
    assert_eq!(
        status(store.read_file(Some(&id), "../private.txt")),
        Some(400)
    );
    assert_eq!(status(store.read_file(Some(&id), "/etc/passwd")), Some(400));
    assert_eq!(
        status(store.read_file(Some(&id), "external.txt")),
        Some(403)
    );
    assert_eq!(status(store.read_file(Some(&id), "image.bin")), Some(415));
    let detail = store.detail(Some(&id)).unwrap();
    assert!(!detail["files"]
        .as_array()
        .unwrap()
        .iter()
        .any(|file| file["path"] == "external.txt"));
}

#[test]
fn readonly_managed_skills_can_be_copied_with_references_and_assets() {
    let env = Env::new("store");
    let store = env.store();
    let managed = env.path(".codex/plugins/cache/provider/package/1/skills/review");
    write(&format!("{managed}/SKILL.md"), fixture("review"));
    write(&format!("{managed}/references/checks.md"), "Checks");
    write(&format!("{managed}/assets/icon.bin"), [0u8, 2, 4]);
    let item = skills(&store)[0].clone();
    assert_eq!(item["writable"], false);
    let item_id = id_of(&item);
    let current = read(&store, &item_id, "SKILL.md");
    assert_eq!(
        status(save(
            &store,
            &item_id,
            "SKILL.md",
            "bad",
            &current["version"]
        )),
        Some(403)
    );
    let copied = store
        .copy_skill(&json!({"id": item_id, "name": "my-review", "target": "shared"}))
        .unwrap();
    let copied_id = id_of(&copied);
    let detail = store.detail(Some(&copied_id)).unwrap();
    assert_eq!(detail["item"]["name"], "my-review");
    assert_eq!(detail["item"]["writable"], true);
    assert_eq!(detail["item"]["copiedFrom"]["name"], item["name"]);
    assert_eq!(detail["item"]["copiedFrom"]["path"], item["path"]);
    assert_eq!(detail["item"]["copiedFrom"]["source"], item["source"]);
    assert!(detail["item"]["copiedFrom"]["copiedAt"]
        .as_str()
        .unwrap()
        .ends_with('Z'));
    store
        .metadata(&json!({"id": copied_id, "favorite": true}))
        .unwrap();
    let reopened = env.store();
    assert_eq!(
        reopened.detail(Some(&copied_id)).unwrap()["item"]["copiedFrom"],
        detail["item"]["copiedFrom"]
    );
    let mut files: Vec<String> = detail["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["path"].as_str().unwrap().to_string())
        .collect();
    files.sort();
    assert_eq!(
        files,
        ["SKILL.md", "assets/icon.bin", "references/checks.md"]
    );
    assert_eq!(
        fs::read(env.path(".agents/skills/my-review/assets/icon.bin")).unwrap(),
        [0u8, 2, 4]
    );
}

#[test]
fn copy_rejects_external_resource_links_and_rolls_back_partial_files() {
    let env = Env::new("store");
    let store = env.store();
    let id = id_of(&create(&store));
    write(&env.path("private.txt"), "private");
    symlink(
        env.path("private.txt"),
        env.path(".agents/skills/review-code/private.txt"),
    )
    .unwrap();
    assert_eq!(
        status(store.copy_skill(&json!({"id": id, "name": "unsafe-copy", "target": "shared"}))),
        Some(403)
    );
    assert!(missing(&env.path(".agents/skills/unsafe-copy")));
}

#[test]
fn retire_and_restore_preserve_shared_aliases_metadata_and_original_files() {
    let env = Env::new("store");
    let store = env.store();
    let id = id_of(&create(&store));
    store
        .metadata(&json!({"id": id, "favorite": true}))
        .unwrap();
    let before = read(&store, &id, "SKILL.md");
    let archive = store.retire_skill(&json!({"id": id})).unwrap();
    assert_eq!(
        store.overview().unwrap()["skills"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    assert_eq!(
        store.overview().unwrap()["archives"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(missing(&env.path(".claude/skills/review-code")));
    let restored = store
        .restore_skill(&json!({"archiveId": archive["id"]}))
        .unwrap();
    assert_eq!(restored["id"], id);
    assert_eq!(store.overview().unwrap()["skills"][0]["favorite"], true);
    assert_eq!(
        store.overview().unwrap()["archives"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    assert_eq!(read(&store, &id, "SKILL.md")["content"], before["content"]);
    assert!(is_link(&env.path(".claude/skills/review-code")));
}

#[test]
fn restore_refuses_occupied_destinations_without_losing_retired_files() {
    let env = Env::new("store");
    let store = env.store();
    let id = id_of(&create(&store));
    let archive = store.retire_skill(&json!({"id": id})).unwrap();
    create(&store);
    assert_eq!(
        status(store.restore_skill(&json!({"archiveId": archive["id"]}))),
        Some(409)
    );
    assert_eq!(
        store.overview().unwrap()["archives"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        store.overview().unwrap()["skills"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn projects_expose_directly_editable_skills_and_scoped_instruction_files() {
    let env = Env::new("store");
    let store = env.store();
    let project_path = env.path("my-project");
    write(
        &format!("{project_path}/.claude/skills/project-review/SKILL.md"),
        fixture("project-review"),
    );
    write(&format!("{project_path}/AGENTS.md"), "# Project");
    write(&format!("{project_path}/src/CLAUDE.md"), "# Module");
    let project = store.add_project(&json!({"path": project_path})).unwrap();
    let overview = store.overview().unwrap();
    assert_eq!(overview["instructions"].as_array().unwrap().len(), 2);
    assert_eq!(overview["skills"][0]["scope"], "project");
    assert_eq!(overview["skills"][0]["projectId"], project["id"]);
    let item = overview["instructions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["name"] == "AGENTS.md")
        .unwrap()
        .clone();
    let item_id = id_of(&item);
    let current = read(&store, &item_id, "AGENTS.md");
    save(
        &store,
        &item_id,
        "AGENTS.md",
        "# Updated project",
        &current["version"],
    )
    .unwrap();
    assert_eq!(
        fs::read_to_string(format!("{project_path}/AGENTS.md")).unwrap(),
        "# Updated project"
    );
    assert_eq!(
        status(store.retire_skill(&json!({"id": overview["skills"][0]["id"]}))),
        Some(403)
    );
    let made = store
        .create_instruction(&json!({
            "scope": "project", "client": "codex", "projectId": project["id"],
            "directory": "src", "content": "# Source instructions"
        }))
        .unwrap();
    assert_eq!(
        store.detail(Some(&id_of(&made))).unwrap()["item"]["name"],
        "AGENTS.md"
    );
    assert_eq!(
        status(store.create_instruction(&json!({
            "scope": "project", "client": "codex", "projectId": project["id"],
            "directory": "../", "content": "escape"
        }))),
        Some(400)
    );
}

#[test]
fn global_linked_instructions_preserve_their_target_and_are_deduplicated() {
    let env = Env::new("store");
    let store = env.store();
    let original = env.path("dotfiles/AGENTS.md");
    write(&original, "# Shared instructions");
    fs::create_dir_all(env.path(".claude")).unwrap();
    symlink(&original, env.path(".claude/CLAUDE.md")).unwrap();
    let item = store.overview().unwrap()["instructions"][0].clone();
    let item_id = id_of(&item);
    let current = read(&store, &item_id, "AGENTS.md");
    save(
        &store,
        &item_id,
        "AGENTS.md",
        "# Edited",
        &current["version"],
    )
    .unwrap();
    assert_eq!(fs::read_to_string(&original).unwrap(), "# Edited");
    assert!(is_link(&env.path(".claude/CLAUDE.md")));
    assert_eq!(
        status(store.create_instruction(
            &json!({"scope": "global", "client": "claude", "content": "overwrite"})
        )),
        Some(409)
    );
}

#[test]
fn system_and_synced_skills_are_readonly_and_duplicate_content_explains_matches() {
    let env = Env::new("store");
    let store = env.store();
    write(
        &env.path(".codex/skills/.system/system-skill/SKILL.md"),
        fixture("example"),
    );
    write(
        &env.path(".claude/skills/synced/other/SKILL.md"),
        fixture("example"),
    );
    let overview = store.overview().unwrap();
    assert_eq!(overview["skills"].as_array().unwrap().len(), 2);
    assert!(overview["skills"]
        .as_array()
        .unwrap()
        .iter()
        .all(|item| item["writable"] == false));
    let detail = store.detail(Some(&id_of(&overview["skills"][0]))).unwrap();
    assert_eq!(detail["similarities"][0]["score"], 1);
    assert!(detail["similarities"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("SKILL.md"));
}

#[test]
fn individual_skill_md_symlink_cannot_expose_or_retire_an_unrelated_directory() {
    let env = Env::new("store");
    let store = env.store();
    let target = env.path("documents/workflow.md");
    write(&target, fixture("linked"));
    write(&env.path("documents/unrelated.txt"), "keep this");
    let location = env.path(".agents/skills/linked/SKILL.md");
    fs::create_dir_all(env.path(".agents/skills/linked")).unwrap();
    symlink(&target, &location).unwrap();
    let overview = store.overview().unwrap();
    assert_eq!(overview["skills"].as_array().unwrap().len(), 0);
    assert!(overview["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|warning| warning.as_str().unwrap().contains("individually linked")));
    assert_eq!(
        fs::read_to_string(env.path("documents/unrelated.txt")).unwrap(),
        "keep this"
    );
    assert_eq!(fs::read_to_string(&target).unwrap(), fixture("linked"));
}

#[test]
fn invalid_utf8_is_rejected_without_rewriting_bytes() {
    let env = Env::new("store");
    let store = env.store();
    let id = id_of(&create(&store));
    let file = env.path(".agents/skills/review-code/invalid.txt");
    fs::write(&file, [0xffu8, 0xfe, 0x61]).unwrap();
    assert_eq!(status(store.read_file(Some(&id), "invalid.txt")), Some(415));
    assert_eq!(fs::read(&file).unwrap(), [0xffu8, 0xfe, 0x61]);
}

#[test]
fn copy_adds_a_name_when_an_existing_frontmatter_lacks_one() {
    let env = Env::new("store");
    let store = env.store();
    write(
        &env.path(".agents/skills/no-name/SKILL.md"),
        "---\ndescription: A description\n---\n\nInstructions",
    );
    let item = skills(&store)[0].clone();
    let copied = store
        .copy_skill(&json!({"id": item["id"], "name": "named-copy", "target": "codex"}))
        .unwrap();
    let content = read(&store, &id_of(&copied), "SKILL.md")["content"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(content.starts_with("---\nname: named-copy\n"));
}

#[test]
fn external_project_instruction_links_are_readonly_while_known_personal_originals_remain_writable()
{
    let env = Env::new("store");
    let store = env.store();
    let outside = env.path("documents/rules.md");
    write(&outside, "# External");
    let project_path = env.path("project");
    fs::create_dir(&project_path).unwrap();
    symlink(&outside, format!("{project_path}/AGENTS.md")).unwrap();
    store.add_project(&json!({"path": project_path})).unwrap();
    let mut overview = store.overview().unwrap();
    assert_eq!(overview["instructions"][0]["writable"], false);
    let item_id = id_of(&overview["instructions"][0]);
    let current = read(&store, &item_id, "rules.md");
    assert_eq!(
        status(save(
            &store,
            &item_id,
            "rules.md",
            "No",
            &current["version"]
        )),
        Some(403)
    );
    assert_eq!(fs::read_to_string(&outside).unwrap(), "# External");
    write(&env.path(".codex/AGENTS.md"), "# Approved global");
    fs::remove_file(format!("{project_path}/AGENTS.md")).unwrap();
    symlink(
        env.path(".codex/AGENTS.md"),
        format!("{project_path}/AGENTS.md"),
    )
    .unwrap();
    overview = store.overview().unwrap();
    assert_eq!(overview["instructions"][0]["writable"], true);
    assert_eq!(
        overview["instructions"][0]["projectIds"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn restore_refuses_a_changed_parent_symlink_target() {
    let env = Env::new("store");
    let store = env.store();
    let id = id_of(&create(&store));
    let archive = store.retire_skill(&json!({"id": id})).unwrap();
    let skill_root = env.path(".agents/skills");
    fs::remove_dir(&skill_root).unwrap();
    let other = env.path("other");
    fs::create_dir(&other).unwrap();
    symlink(&other, &skill_root).unwrap();
    assert_eq!(
        status(store.restore_skill(&json!({"archiveId": archive["id"]}))),
        Some(409)
    );
    assert_eq!(
        store.overview().unwrap()["archives"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(fs::read_dir(&other).unwrap().count(), 0);
}

#[test]
fn project_discovery_reaches_skills_and_instructions_beyond_eighteen_folders() {
    let env = Env::new("store");
    let store = env.store();
    let project_path = env.path("deep-project");
    let levels: Vec<String> = (0..24).map(|index| format!("level-{index}")).collect();
    let nested = format!("{project_path}/{}", levels.join("/"));
    let skill_path = format!("{nested}/.agents/skills/deep-review/SKILL.md");
    write(&skill_path, fixture("deep-review"));
    write(&format!("{nested}/AGENTS.md"), "# Deep instructions");
    symlink(&project_path, format!("{nested}/.agents/skills/cycle")).unwrap();
    let project = store.add_project(&json!({"path": project_path})).unwrap();
    let overview = store.overview().unwrap();
    let skill = overview["skills"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["name"] == "deep-review")
        .unwrap()
        .clone();
    assert_eq!(skill["projectId"], project["id"]);
    assert_eq!(skill["writable"], true);
    assert!(overview["instructions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["path"] == format!("{nested}/AGENTS.md")));
    assert_eq!(overview["warnings"], json!([]));
    let skill_id = id_of(&skill);
    let current = read(&store, &skill_id, "SKILL.md");
    let content = format!("{}\nDeep edit.\n", current["content"].as_str().unwrap());
    save(&store, &skill_id, "SKILL.md", &content, &current["version"]).unwrap();
    assert!(fs::read_to_string(&skill_path)
        .unwrap()
        .contains("Deep edit"));
}

#[test]
fn retirement_rolls_back_original_files_and_aliases_when_state_persistence_fails() {
    let env = Env::new("store");
    let store = env.store();
    let id = id_of(&create(&store));
    fs::create_dir(format!("{}/state.json", env.data)).unwrap();
    assert!(store.retire_skill(&json!({"id": id})).is_err());
    let overview = store.overview().unwrap();
    assert_eq!(overview["skills"].as_array().unwrap().len(), 1);
    assert_eq!(overview["archives"].as_array().unwrap().len(), 0);
    assert_eq!(
        overview["skills"][0]["locations"].as_array().unwrap().len(),
        2
    );
    assert!(is_link(&env.path(".claude/skills/review-code")));
    fs::remove_dir(format!("{}/state.json", env.data)).unwrap();
    assert!(store.retire_skill(&json!({"id": id})).unwrap()["id"].is_string());
}

#[test]
fn restore_rolls_back_to_the_archive_when_state_persistence_fails() {
    let env = Env::new("store");
    let store = env.store();
    let id = id_of(&create(&store));
    let archive = store.retire_skill(&json!({"id": id})).unwrap();
    fs::remove_file(format!("{}/state.json", env.data)).unwrap();
    fs::create_dir(format!("{}/state.json", env.data)).unwrap();
    assert!(store
        .restore_skill(&json!({"archiveId": archive["id"]}))
        .is_err());
    let overview = store.overview().unwrap();
    assert_eq!(overview["skills"].as_array().unwrap().len(), 0);
    assert_eq!(overview["archives"].as_array().unwrap().len(), 1);
    assert!(missing(&env.path(".claude/skills/review-code")));
    fs::remove_dir(format!("{}/state.json", env.data)).unwrap();
    assert_eq!(
        store
            .restore_skill(&json!({"archiveId": archive["id"]}))
            .unwrap(),
        json!({"id": id})
    );
}

#[test]
fn copy_removes_installed_files_and_aliases_when_provenance_persistence_fails() {
    let env = Env::new("store");
    let store = env.store();
    let id = id_of(&create(&store));
    fs::create_dir(format!("{}/state.json", env.data)).unwrap();
    assert!(store
        .copy_skill(&json!({"id": id, "name": "failed-copy", "target": "shared"}))
        .is_err());
    for relative in [".agents/skills/failed-copy", ".claude/skills/failed-copy"] {
        assert!(missing(&env.path(relative)));
    }
    assert_eq!(skills(&store).len(), 1);
    fs::remove_dir(format!("{}/state.json", env.data)).unwrap();
    let copied = store
        .copy_skill(&json!({"id": id, "name": "failed-copy", "target": "shared"}))
        .unwrap();
    assert_eq!(
        store.detail(Some(&id_of(&copied))).unwrap()["item"]["copiedFrom"]["name"],
        "review-code"
    );
}

#[test]
fn project_discovery_has_no_entry_cutoff_and_recognizes_skills_outside_client_roots() {
    let env = Env::new("store");
    let store = env.store();
    let project_path = env.path("large-project");
    let noise = format!("{project_path}/a-documents");
    fs::create_dir_all(&noise).unwrap();
    for index in 0..8100 {
        fs::write(format!("{noise}/document-{index}.md"), [0u8]).unwrap();
    }
    write(
        &format!("{project_path}/z-tools/.kiro/skills/review/SKILL.md"),
        fixture("kiro-review"),
    );
    write(
        &format!("{project_path}/z-tools/custom-workflow/SKILL.md"),
        fixture("custom-review"),
    );
    write(
        &format!("{project_path}/z-tools/AGENTS.md"),
        "# Instructions",
    );
    write(
        &format!("{project_path}/node_modules/package/skills/skipped/SKILL.md"),
        fixture("dependency"),
    );
    store.add_project(&json!({"path": project_path})).unwrap();
    let overview = store.overview().unwrap();
    let mut found = names(&overview, "skills");
    found.sort();
    assert_eq!(found, ["custom-review", "kiro-review"]);
    assert_eq!(overview["instructions"].as_array().unwrap().len(), 1);
    assert_eq!(overview["warnings"], json!([]));
}

#[test]
fn nested_skills_folders_follow_directory_aliases_without_cycles_or_writable_external_targets() {
    let env = Env::new("store");
    let store = env.store();
    let project_path = env.path("linked-project");
    let skills_folder = format!("{project_path}/packages/tool/skills");
    let outside = env.path("outside-review");
    write(&format!("{outside}/SKILL.md"), fixture("external-review"));
    write(
        &format!("{skills_folder}/local/SKILL.md"),
        fixture("local-review"),
    );
    symlink(&outside, format!("{skills_folder}/external")).unwrap();
    symlink(&skills_folder, format!("{skills_folder}/cycle")).unwrap();
    store.add_project(&json!({"path": project_path})).unwrap();
    let overview = store.overview().unwrap();
    assert_eq!(overview["skills"].as_array().unwrap().len(), 2);
    let find = |name: &str| {
        overview["skills"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["name"] == name)
            .unwrap()
            .clone()
    };
    let external = find("external-review");
    assert_eq!(external["writable"], false);
    assert_eq!(find("local-review")["writable"], true);
    assert_eq!(
        status(save(
            &store,
            &id_of(&external),
            "SKILL.md",
            "No",
            &json!("")
        )),
        Some(403)
    );
}

#[test]
fn known_plugin_contents_include_manifests_and_supporting_files_while_external_links_and_traversal_stay_blocked(
) {
    let env = Env::new("store");
    let store = env.store();
    let root = env.path(".codex/plugins/cache/provider/example/1");
    write(
        &format!("{root}/skills/review/SKILL.md"),
        fixture("plugin-review"),
    );
    write(
        &format!("{root}/.claude-plugin/plugin.json"),
        r#"{"name":"example"}"#,
    );
    write(&format!("{root}/commands/review.md"), "# Command");
    write(
        &format!("{root}/.openclaw/skills/nested/SKILL.md"),
        fixture("nested"),
    );
    write(&format!("{root}/alternate/SKILL.md"), fixture("alternate"));
    write(&env.path("private.txt"), "Outside plugin");
    symlink(env.path("private.txt"), format!("{root}/external.txt")).unwrap();
    symlink(&root, format!("{root}/cycle")).unwrap();
    let overview = store.overview().unwrap();
    let item = overview["skills"]
        .as_array()
        .unwrap()
        .iter()
        .find(|value| value["name"] == "plugin-review")
        .unwrap()
        .clone();
    assert!(overview["skills"]
        .as_array()
        .unwrap()
        .iter()
        .all(|value| value["plugin"]["id"] == item["plugin"]["id"]));
    assert_eq!(item["plugin"]["name"], "example");
    assert_eq!(item["plugin"]["path"], root);
    let item_id = id_of(&item);
    let contents = store.plugin_files(Some(&item_id)).unwrap();
    let mut files: Vec<String> = contents["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["path"].as_str().unwrap().to_string())
        .collect();
    files.sort();
    assert_eq!(
        files,
        [
            ".claude-plugin/plugin.json",
            ".openclaw/skills/nested/SKILL.md",
            "alternate/SKILL.md",
            "commands/review.md",
            "skills/review/SKILL.md"
        ]
    );
    assert_eq!(
        store
            .read_plugin_file(Some(&item_id), ".claude-plugin/plugin.json")
            .unwrap()["content"],
        r#"{"name":"example"}"#
    );
    assert_eq!(
        status(store.read_plugin_file(Some(&item_id), "../private.txt")),
        Some(400)
    );
    assert_eq!(
        status(store.read_plugin_file(Some(&item_id), "external.txt")),
        Some(403)
    );
    let personal = create(&store);
    assert_eq!(
        status(store.plugin_files(Some(&id_of(&personal)))),
        Some(403)
    );
}

#[test]
fn app_provided_origins_use_known_canonical_codex_providers_and_system_sources_without_implying_authorship(
) {
    let env = Env::new("store");
    let store = env.store();
    let providers = [
        "openai-bundled",
        "openai-curated",
        "openai-curated-remote",
        "openai-primary-runtime",
    ];
    for provider in providers {
        write(
            &env.path(&format!(
                ".codex/plugins/cache/{provider}/sample/1/skills/review/SKILL.md"
            )),
            fixture(provider),
        );
    }
    let app_folder = env.path(".codex/plugins/cache/openai-curated-remote/sample/1/skills/review");
    fs::create_dir_all(env.path(".agents/skills")).unwrap();
    symlink(&app_folder, env.path(".agents/skills/app-alias")).unwrap();
    write(
        &env.path(".codex/skills/.system/helper/SKILL.md"),
        fixture("system-helper"),
    );
    write(
        &env.path(".codex/skills/synced/review/SKILL.md"),
        fixture("synced-review"),
    );
    write(
        &env.path(".codex/plugins/cache/openai-custom/sample/1/skills/review/SKILL.md"),
        fixture("custom-provider"),
    );
    write(
        &env.path(".claude/plugins/cache/openai-curated-remote/sample/1/skills/review/SKILL.md"),
        fixture("other-client"),
    );
    create(&store);
    let items = skills(&store);
    let find = |name: &str| {
        items
            .iter()
            .find(|value| value["name"] == name)
            .unwrap()
            .clone()
    };
    for name in providers.iter().chain(&["system-helper"]) {
        let item = find(name);
        assert_eq!(item["appProvided"], true);
        assert_eq!(item["writable"], false);
    }
    for name in [
        "synced-review",
        "custom-provider",
        "other-client",
        "review-code",
    ] {
        assert_eq!(find(name)["appProvided"], false);
    }
    let app = find("openai-curated-remote");
    assert_eq!(app["plugin"]["provider"], "openai-curated-remote");
    assert_eq!(app["locations"].as_array().unwrap().len(), 2);
    assert_eq!(
        items
            .iter()
            .filter(|item| item["appProvided"] == true)
            .count(),
        5
    );
}

struct Switch {
    inner: Box<dyn LocalData>,
    fail_save: Arc<AtomicBool>,
}

impl LocalData for Switch {
    fn load_stored_state(&self) -> Outcome<Option<Value>> {
        self.inner.load_stored_state()
    }
    fn load_state(&self) -> Outcome<Value> {
        self.inner.load_state()
    }
    fn save_state(&self, state: &Value) -> Outcome<()> {
        if self.fail_save.load(Ordering::SeqCst) {
            return Err(Fail::new("Storage unavailable", 500));
        }
        self.inner.save_state(state)
    }
    fn read_history(&self, id: &str, file: &str) -> Outcome<Value> {
        self.inner.read_history(id, file)
    }
    fn write_history(&self, id: &str, file: &str, revisions: &Value) -> Outcome<()> {
        self.inner.write_history(id, file, revisions)
    }
}

fn switched(env: &Env) -> (Arc<Library>, Arc<AtomicBool>) {
    let home = fs::canonicalize(&env.home)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    fs::create_dir_all(&env.data).unwrap();
    let data = fs::canonicalize(&env.data)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let roots = source_roots(&home);
    let flag = Arc::new(AtomicBool::new(false));
    let library = Library::new(LibraryPorts {
        discovery: Arc::new(create_discovery(&home, &data, roots.clone(), None)),
        workspace: Arc::new(create_workspace(&home, &data, roots)),
        local_data: Arc::new(Switch {
            inner: Box::new(create_local_data(&data)),
            fail_save: flag.clone(),
        }),
        personal_library: None,
        new_id: Arc::new(sv_adapters::filesystem::random_uuid),
        now: Arc::new(sv_adapters::filesystem::now_iso),
    })
    .unwrap();
    (library, flag)
}

#[test]
fn injected_state_failure_rolls_back_retire_restore_and_copy_installations() {
    let env = Env::new("store");
    let (store, fail_save) = switched(&env);
    let id = id_of(&create(&store));
    fail_save.store(true, Ordering::SeqCst);
    assert!(store.retire_skill(&json!({"id": id})).is_err());
    assert!(is_link(&env.path(".claude/skills/review-code")));
    assert_eq!(skills(&store).len(), 1);
    assert!(store
        .copy_skill(&json!({"id": id, "name": "failed-copy", "target": "shared"}))
        .is_err());
    assert!(missing(&env.path(".agents/skills/failed-copy")));
    assert!(missing(&env.path(".claude/skills/failed-copy")));
    fail_save.store(false, Ordering::SeqCst);
    let archive = store.retire_skill(&json!({"id": id})).unwrap();
    fail_save.store(true, Ordering::SeqCst);
    assert!(store
        .restore_skill(&json!({"archiveId": archive["id"]}))
        .is_err());
    assert!(missing(&env.path(".agents/skills/review-code")));
    assert!(missing(&env.path(".claude/skills/review-code")));
    assert_eq!(
        store.overview().unwrap()["archives"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    fail_save.store(false, Ordering::SeqCst);
    assert_eq!(
        store
            .restore_skill(&json!({"archiveId": archive["id"]}))
            .unwrap()["id"],
        id
    );
}
