#![allow(clippy::result_large_err)]
mod personal_support;

use personal_support::*;
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::sync::Arc;
use sv_adapters::store::{create_store, StoreOptions};
use sv_adapters::transactions::Checkpoint;
use sv_app::api::LibraryApi;
use sv_domain::Fail;

fn skills_of(store: &Arc<sv_app::library::Library>) -> Vec<Value> {
    store.overview().unwrap()["skills"]
        .as_array()
        .unwrap()
        .clone()
}

fn skill_at(store: &Arc<sv_app::library::Library>, path: &str) -> Value {
    skills_of(store)
        .into_iter()
        .find(|skill| skill["path"] == path)
        .unwrap_or_else(|| panic!("no skill at {path}"))
}

fn skill_with(store: &Arc<sv_app::library::Library>, id: &str) -> Value {
    skills_of(store)
        .into_iter()
        .find(|skill| skill["id"] == id)
        .unwrap_or_else(|| panic!("no skill {id}"))
}

fn copy_all(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for item in fs::read_dir(from).unwrap() {
        let item = item.unwrap();
        let target = to.join(item.file_name());
        let kind = item.file_type().unwrap();
        if kind.is_dir() {
            copy_all(&item.path(), &target);
        } else if kind.is_symlink() {
            std::os::unix::fs::symlink(fs::read_link(item.path()).unwrap(), target).unwrap();
        } else {
            fs::copy(item.path(), target).unwrap();
        }
    }
}

fn row_ids(review: &Value) -> Vec<String> {
    review["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(id_of)
        .collect()
}

fn apply(
    store: &Arc<sv_app::library::Library>,
    review: &Value,
    rows: Vec<Value>,
) -> Result<Value, Fail> {
    store.apply_library(&json!({ "token": review["token"], "rows": rows }))
}

#[test]
fn a_configured_library_separates_portable_selection_native_inventory_checked_links_and_trial_clients(
) {
    let f = fixture("separates", true);
    let store = &f.store;
    let native_file = f.location(".claude/skills/native/SKILL.md");
    put(&native_file, FIXTURE_SKILL);
    let all = store.create_skill(&payload("all-clients")).unwrap();
    let none = store
        .create_skill(&with(payload("library-only"), "selection", explicit(&[])))
        .unwrap();
    let codex_only = store
        .create_skill(&with(payload("codex-only"), "target", json!("codex")))
        .unwrap();

    let review = store.review_library(&claude()).unwrap();
    assert_eq!(
        review["inventory"],
        json!([{ "name": "native", "path": Path::new(&native_file).parent().unwrap().to_str().unwrap(), "kind": "native" }])
    );
    assert_eq!(
        row_ids(&review),
        vec!["client".to_string(), format!("link:{}:claude", id_of(&all))]
    );
    apply(store, &review, vec![json!("client")]).unwrap();
    assert_eq!(read(&native_file), FIXTURE_SKILL);
    let native = skill_at(store, &native_file);
    assert_eq!(native["writable"], json!(false));
    missing(&f.location(".claude/skills/all-clients"));

    reviewed(
        store,
        json!({ "action": "reconcile", "id": all["id"] }),
        default_rows,
    )
    .unwrap();
    let original = f.location("dotfiles/work/agents/skills/all-clients");
    assert_eq!(
        readlink(&f.location(".claude/skills/all-clients")),
        original
    );
    let foreign_link = f.location(".claude/skills/library-only");
    link(
        &f.location("dotfiles/work/agents/skills/library-only"),
        &foreign_link,
    );
    assert_eq!(
        store.review_library(&claude()).unwrap()["inventory"],
        json!([
            { "name": "library-only", "path": foreign_link, "kind": "link" },
            { "name": "native", "path": Path::new(&native_file).parent().unwrap().to_str().unwrap(), "kind": "native" }
        ])
    );
    fs::remove_file(&foreign_link).unwrap();
    reviewed(store, codex(), default_rows).unwrap();
    reviewed(store, kiro(), default_rows).unwrap();
    let newly_created = store.create_skill(&payload("new-defaults")).unwrap();
    let settings = store.library_settings().unwrap();
    let kiro_profile = settings["clients"]
        .as_array()
        .unwrap()
        .iter()
        .find(|client| client["id"] == "kiro")
        .unwrap();
    assert_eq!(kiro_profile["automatic"], json!(false));
    assert_eq!(
        review_status(&settings, &id_of(&newly_created), "kiro"),
        "missing"
    );
    assert_eq!(
        review_status(&settings, &id_of(&newly_created), "codex"),
        "owned"
    );
    assert_eq!(review_status(&settings, &id_of(&none), "claude"), "missing");
    assert_eq!(
        review_status(&settings, &id_of(&codex_only), "claude"),
        "missing"
    );
    let trial = store
        .review_library(&json!({ "action": "reconcile", "id": newly_created["id"] }))
        .unwrap();
    let trial_row = trial["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| id_of(row).ends_with(":kiro"))
        .unwrap()
        .clone();
    assert_eq!(trial_row["checked"], json!(false));
    apply(store, &trial, vec![trial_row["id"].clone()]).unwrap();
    assert_eq!(
        readlink(&f.location(".kiro/skills/new-defaults")),
        f.location("dotfiles/work/agents/skills/new-defaults")
    );
    missing(&f.location(".agents/skills"));
    let manifest: Value = serde_json::from_str(&read(
        &f.location("dotfiles/work/agents/.skill-library.json"),
    ))
    .unwrap();
    let entry = manifest["skills"]
        .as_array()
        .unwrap()
        .iter()
        .find(|skill| skill["id"] == codex_only["id"])
        .unwrap();
    assert_eq!(entry["selection"], explicit(&["codex"]));
    assert!(!manifest.to_string().contains(&f.env.home));
}

#[test]
fn compatibility_works_without_test_details_and_the_latest_answer_controls_new_links() {
    let f = fixture("compat", true);
    let store = &f.store;
    let connect = |evidence: Value| {
        reviewed(
            store,
            json!({ "action": "connect", "client": "codex", "evidence": evidence }),
            default_rows,
        )
        .unwrap()
    };
    connect(codex()["evidence"].clone());
    connect(json!({ "status": "trial", "version": "2.0" }));
    let settings = store.library_settings().unwrap();
    let profile = settings["clients"]
        .as_array()
        .unwrap()
        .iter()
        .find(|client| client["id"] == "codex")
        .unwrap();
    assert_eq!(profile["automatic"], json!(false));
    assert_eq!(profile["evidence"]["cli"]["version"], "1.2.3");
    assert_eq!(profile["evidence"]["general"]["version"], "2.0");
    store.create_skill(&payload("manual-link")).unwrap();
    missing(&f.location(".codex/skills/manual-link"));
    connect(json!({ "status": "confirmed" }));
    store.create_skill(&payload("automatic-link")).unwrap();
    assert_eq!(
        readlink(&f.location(".codex/skills/automatic-link")),
        f.location("dotfiles/work/agents/skills/automatic-link")
    );
}

#[test]
fn connecting_adopts_only_the_reviewed_originals_with_their_identity_history_and_client_preference()
{
    let f = fixture("adopts", false);
    let store = &f.store;
    let original = store
        .create_skill(&with(payload("local-review"), "target", json!("codex")))
        .unwrap();
    let source = f.location(".codex/skills/local-review");
    let target = f.location("library/skills/local-review");
    put(&format!("{source}/references/check.md"), "Before");
    let file = store
        .read_file(Some(&id_of(&original)), "references/check.md")
        .unwrap();
    store
        .save_file(&json!({
            "id": original["id"],
            "file": "references/check.md",
            "version": file["version"],
            "content": "After"
        }))
        .unwrap();
    store
        .metadata(&json!({ "id": original["id"], "favorite": true }))
        .unwrap();
    let skipped = f.location(".codex/skills/skip-this");
    put(&format!("{skipped}/SKILL.md"), FIXTURE_SKILL);
    reviewed(
        store,
        json!({ "action": "create", "path": "~/library" }),
        default_rows,
    )
    .unwrap();
    reviewed(store, claude(), default_rows).unwrap();
    let input = with(codex(), "importMode", json!("client"));
    let review = store.review_library(&input).unwrap();
    let adopt_id = format!("adopt:{}", id_of(&original));
    let adopt = review["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == adopt_id)
        .unwrap()
        .clone();
    assert_eq!(adopt["path"], source);
    assert_eq!(adopt["target"], target);
    assert!(is_dir(&source));
    missing(&target);
    apply(store, &review, vec![json!("client"), adopt["id"].clone()]).unwrap();
    assert_eq!(readlink(&source), target);
    assert!(is_dir(&skipped));
    missing(&f.location("library/skills/skip-this"));
    missing(&f.location(".claude/skills/local-review"));
    let settings = store.library_settings().unwrap();
    let adopted = settings["skills"]
        .as_array()
        .unwrap()
        .iter()
        .find(|skill| skill["id"] == original["id"])
        .unwrap();
    assert_eq!(adopted["selection"], explicit(&["codex"]));
    assert_eq!(
        review_status(&settings, &id_of(&original), "codex"),
        "owned"
    );
    assert_eq!(
        store
            .read_file(Some(&id_of(&original)), "references/check.md")
            .unwrap()["content"],
        "After"
    );
    assert_eq!(
        store
            .history(Some(&id_of(&original)), "references/check.md")
            .unwrap()["revisions"][0]["content"],
        "Before"
    );
    assert_eq!(
        skill_with(store, &id_of(&original))["favorite"],
        json!(true)
    );
    let again = store.review_library(&codex()).unwrap();
    assert!(!again["inventory"]
        .as_array()
        .unwrap()
        .iter()
        .any(|entry| entry["path"] == source));
}

#[test]
fn trial_imports_require_a_group_choice_child_links_depend_on_it_and_all_follows_future_connections(
) {
    let f = fixture("trial", true);
    let store = &f.store;
    reviewed(store, claude(), default_rows).unwrap();
    let source = f.location(".kiro/skills/share-later");
    put(&format!("{source}/SKILL.md"), FIXTURE_SKILL);
    let input = with(kiro(), "importMode", json!("all"));
    let review = store.review_library(&input).unwrap();
    let rows = review["rows"].as_array().unwrap();
    let group = rows
        .iter()
        .find(|row| row["operation"] == "adopt")
        .unwrap()
        .clone();
    let child = rows
        .iter()
        .find(|row| row["group"] == group["id"])
        .unwrap()
        .clone();
    assert_eq!(group["checked"], json!(false));
    assert_eq!(child["path"], f.location(".claude/skills/share-later"));
    let error = apply(store, &review, vec![json!("client"), child["id"].clone()]).unwrap_err();
    assert_eq!(error.status, Some(400));
    reviewed(store, input.clone(), |row| row["id"] == "client").unwrap();
    assert!(is_dir(&source));
    assert_eq!(
        store.library_settings().unwrap()["skills"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    reviewed(
        store,
        json!({ "action": "disconnect", "client": "kiro" }),
        default_rows,
    )
    .unwrap();
    let next = store.review_library(&input).unwrap();
    apply(
        store,
        &next,
        vec![json!("client"), group["id"].clone(), child["id"].clone()],
    )
    .unwrap();
    let target = f.location("dotfiles/work/agents/skills/share-later");
    assert_eq!(readlink(&source), target);
    assert_eq!(readlink(child["path"].as_str().unwrap()), target);
    missing(&f.location(".codex/skills/share-later"));
    reviewed(store, codex(), default_rows).unwrap();
    let settings = store.library_settings().unwrap();
    let skill = settings["skills"][0].clone();
    assert_eq!(skill["selection"], json!({ "mode": "all" }));
    assert_eq!(review_status(&settings, &id_of(&skill), "codex"), "owned");
    assert!(skill["links"]
        .as_array()
        .unwrap()
        .iter()
        .all(|entry| entry["runtime"] == "unverified"));
}

#[test]
fn explicit_availability_survives_disconnect_and_reconnect_including_the_library_only_choice() {
    let f = fixture("explicit", true);
    let store = &f.store;
    reviewed(store, claude(), default_rows).unwrap();
    let id = id_of(&store.create_skill(&payload("toggle-clients")).unwrap());
    let set = |selection: Value| {
        reviewed(
            store,
            json!({ "action": "policy", "id": id, "selection": selection }),
            enabled_rows,
        )
        .unwrap()
    };
    set(explicit(&["codex", "kiro"]));
    missing(&f.location(".claude/skills/toggle-clients"));
    reviewed(store, codex(), default_rows).unwrap();
    assert_eq!(
        review_status(&store.library_settings().unwrap(), &id, "codex"),
        "owned"
    );
    reviewed(
        store,
        json!({ "action": "disconnect", "client": "codex" }),
        default_rows,
    )
    .unwrap();
    missing(&f.location(".codex/skills/toggle-clients"));
    reviewed(store, codex(), default_rows).unwrap();
    assert_eq!(
        review_status(&store.library_settings().unwrap(), &id, "codex"),
        "owned"
    );
    set(explicit(&[]));
    reviewed(store, kiro(), default_rows).unwrap();
    assert!(is_dir(
        &f.location("dotfiles/work/agents/skills/toggle-clients")
    ));
    let settings = store.library_settings().unwrap();
    assert!(settings["skills"][0]["links"]
        .as_array()
        .unwrap()
        .iter()
        .all(|entry| entry["status"] == "missing"));
}

#[test]
fn bulk_connection_leaves_aliased_conflicting_and_nested_originals_in_place_and_preserves_foreign_links(
) {
    let f = fixture("bulk", true);
    let store = &f.store;
    let native = f.location(".claude/skills");
    let library = f.location("dotfiles/work/agents/skills");
    store
        .create_skill(&with(payload("collision"), "selection", explicit(&[])))
        .unwrap();
    store
        .create_skill(&with(payload("foreign"), "selection", explicit(&[])))
        .unwrap();
    put(&format!("{native}/COLLISION/SKILL.md"), FIXTURE_SKILL);
    put(&format!("{native}/has-alias/SKILL.md"), FIXTURE_SKILL);
    put(&format!("{native}/nested/SKILL.md"), FIXTURE_SKILL);
    put(&format!("{native}/nested/child/SKILL.md"), FIXTURE_SKILL);
    put(&format!("{native}/eligible/SKILL.md"), FIXTURE_SKILL);
    fs::create_dir_all(f.location(".codex/skills")).unwrap();
    let alias = f.location(".codex/skills/has-alias");
    link(&format!("{native}/has-alias"), &alias);
    link(&format!("{library}/foreign"), &format!("{native}/foreign"));
    link("missing", &format!("{native}/dangling"));
    let review = store
        .review_library(&with(claude(), "importMode", json!("all")))
        .unwrap();
    let adopts: Vec<String> = review["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["operation"] == "adopt")
        .map(|row| row["path"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(adopts, vec![format!("{native}/eligible")]);
    let mut inventory: Vec<String> = review["inventory"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["name"].as_str().unwrap().to_string())
        .collect();
    inventory.sort();
    let mut expected = vec!["COLLISION", "dangling", "foreign", "has-alias", "nested"];
    expected.sort();
    assert_eq!(inventory, expected);
    apply(store, &review, ids(&review, enabled_rows)).unwrap();
    assert_eq!(
        readlink(&format!("{native}/eligible")),
        format!("{library}/eligible")
    );
    for name in ["COLLISION", "has-alias", "nested"] {
        assert!(is_dir(&format!("{native}/{name}")));
    }
    assert_eq!(readlink(&alias), format!("{native}/has-alias"));
    assert_eq!(
        readlink(&format!("{native}/foreign")),
        format!("{library}/foreign")
    );
    assert_eq!(readlink(&format!("{native}/dangling")), "missing");
}

#[test]
fn stale_imported_originals_invalidate_the_batch_before_any_chosen_skill_moves() {
    let f = fixture("stale-batch", true);
    let store = &f.store;
    let client = f.location(".claude/skills");
    put(&format!("{client}/one/SKILL.md"), FIXTURE_SKILL);
    put(&format!("{client}/two/SKILL.md"), FIXTURE_SKILL);
    let review = store
        .review_library(&with(claude(), "importMode", json!("client")))
        .unwrap();
    fs::rename(format!("{client}/two"), f.location("displaced")).unwrap();
    link(&f.location("displaced"), &format!("{client}/two"));
    let error = apply(store, &review, ids(&review, enabled_rows)).unwrap_err();
    assert_eq!(error.code.as_deref(), Some("STALE_REVIEW"));
    assert!(is_dir(&format!("{client}/one")));
    assert_eq!(readlink(&format!("{client}/two")), f.location("displaced"));
    assert!(!store.library_settings().unwrap()["clients"]
        .as_array()
        .unwrap()
        .iter()
        .any(|entry| entry["connected"] == json!(true)));
    assert!(sorted_names(&f.location("dotfiles/work/agents/skills")).is_empty());
}

#[test]
fn changes_to_skipped_originals_or_optional_links_never_move_a_skipped_skill_or_unlink_a_foreign_entry(
) {
    let f = fixture("skipped", true);
    let store = &f.store;
    reviewed(store, codex(), default_rows).unwrap();
    let client = f.location(".claude/skills");
    put(&format!("{client}/included/SKILL.md"), FIXTURE_SKILL);
    put(&format!("{client}/skipped/SKILL.md"), FIXTURE_SKILL);
    let review = store
        .review_library(&with(claude(), "importMode", json!("all")))
        .unwrap();
    let rows = review["rows"].as_array().unwrap();
    let group = rows
        .iter()
        .find(|row| row["operation"] == "adopt" && row["label"] == "included")
        .unwrap()
        .clone();
    let child = rows
        .iter()
        .find(|row| row["group"] == group["id"])
        .unwrap()
        .clone();
    put(&format!("{client}/skipped/new-file.md"), "External edit");
    put(
        &format!("{}/occupied.txt", child["path"].as_str().unwrap()),
        "External file",
    );
    let applied = apply(
        store,
        &review,
        vec![json!("client"), group["id"].clone(), child["id"].clone()],
    )
    .unwrap();
    assert_eq!(applied["pending"], json!([child["id"]]));
    let settings = store.library_settings().unwrap();
    assert_eq!(settings["skills"].as_array().unwrap().len(), 1);
    let id = id_of(&settings["skills"][0]);
    assert_eq!(review_status(&settings, &id, "claude"), "owned");
    assert_eq!(review_status(&settings, &id, "codex"), "conflict");
    assert_eq!(
        read(&format!("{}/occupied.txt", child["path"].as_str().unwrap())),
        "External file"
    );
    assert_eq!(
        read(&format!("{client}/skipped/new-file.md")),
        "External edit"
    );
    missing(&f.location("dotfiles/work/agents/skills/skipped"));
}

#[test]
fn an_external_edit_during_a_multi_skill_move_rolls_back_earlier_moves_and_preserves_the_edit() {
    let f = fixture("external-edit", true);
    let client = f.location(".claude/skills");
    for name in ["first", "second"] {
        put(&format!("{client}/{name}/SKILL.md"), FIXTURE_SKILL);
    }
    let edited = client.clone();
    let checkpoint: Checkpoint = Arc::new(move |phase| {
        if phase == "move" {
            put(
                &format!("{edited}/second/external.md"),
                "Someone else is editing",
            );
        }
        Ok(())
    });
    let store = f.env.with_checkpoint(Some(checkpoint));
    let error = reviewed(
        &store,
        with(claude(), "importMode", json!("client")),
        default_rows,
    )
    .unwrap_err();
    assert_eq!(error.status, Some(409));
    let settings = store.library_settings().unwrap();
    assert_eq!(settings["recovery"], Value::Null);
    assert!(!settings["clients"]
        .as_array()
        .unwrap()
        .iter()
        .any(|entry| entry["connected"] == json!(true)));
    assert_eq!(settings["skills"], json!([]));
    for name in ["first", "second"] {
        assert!(is_dir(&format!("{client}/{name}")));
        assert_eq!(read(&format!("{client}/{name}/SKILL.md")), FIXTURE_SKILL);
    }
    assert_eq!(
        read(&format!("{client}/second/external.md")),
        "Someone else is editing"
    );
}

#[test]
fn opening_a_copied_manifest_on_another_device_keeps_stable_ids_and_never_installs_links() {
    let f = fixture("copied", true);
    let store = &f.store;
    let created = store.create_skill(&payload("portable-review")).unwrap();
    store
        .metadata(&json!({ "id": created["id"], "favorite": true }))
        .unwrap();
    let second_home = format!("{}/second-home", f.env.root);
    fs::create_dir(&second_home).unwrap();
    copy_all(
        Path::new(&f.location("dotfiles/work/agents")),
        Path::new(&format!("{second_home}/library")),
    );
    put(
        &format!("{second_home}/.claude/skills/unshared/SKILL.md"),
        FIXTURE_SKILL,
    );
    let second = create_store(StoreOptions {
        home_dir: second_home.clone(),
        data_dir: format!("{}/second-data", f.env.root),
        transaction_checkpoint: None,
    })
    .unwrap();
    reviewed(
        &second,
        json!({ "action": "open", "path": "~/library" }),
        default_rows,
    )
    .unwrap();
    let item = skill_with(&second, &id_of(&created));
    assert_eq!(
        item["path"],
        format!("{second_home}/library/skills/portable-review/SKILL.md")
    );
    assert_eq!(item["favorite"], json!(false));
    missing(&format!("{second_home}/.claude/skills/portable-review"));
    assert!(second.library_settings().unwrap()["clients"]
        .as_array()
        .unwrap()
        .iter()
        .all(|entry| entry["connected"] != json!(true)));
}

#[test]
fn manual_folders_are_review_only_and_registration_preserves_their_provisional_identity() {
    let f = fixture("manual", true);
    let store = &f.store;
    let file = f.location("dotfiles/work/agents/skills/manual-review/SKILL.md");
    put(&file, FIXTURE_SKILL);
    let original = skill_at(store, &file);
    assert_eq!(original["library"]["status"], "pending");
    assert_eq!(original["writable"], json!(false));
    let error = store
        .save_file(&json!({
            "id": original["id"],
            "file": "SKILL.md",
            "version": original["hash"],
            "content": "Change"
        }))
        .unwrap_err();
    assert_eq!(error.status, Some(403));
    reviewed(
        store,
        json!({ "action": "register", "id": original["id"], "selection": explicit(&[]) }),
        default_rows,
    )
    .unwrap();
    let known = skill_at(store, &file);
    assert_eq!(known["library"]["status"], "registered");
    assert_eq!(known["id"], original["id"]);
    assert_eq!(known["writable"], json!(true));
}

#[test]
fn legacy_adoption_requires_exact_alias_review_and_keeps_supporting_files_history_and_metadata_with_the_original(
) {
    let f = fixture("legacy", false);
    let store = &f.store;
    let legacy = store.create_skill(&payload("legacy-review")).unwrap();
    let folder = f.location(".agents/skills/legacy-review");
    let alias = f.location(".claude/skills/legacy-review");
    put(&format!("{folder}/references/checklist.md"), "First");
    put(&format!("{folder}/dist/retained.txt"), "Keep this file");
    link(
        "references/checklist.md",
        &format!("{folder}/checklist-link"),
    );
    let id = id_of(&legacy);
    let old = store
        .read_file(Some(&id), "references/checklist.md")
        .unwrap();
    store
        .save_file(&json!({
            "id": id,
            "file": "references/checklist.md",
            "version": old["version"],
            "content": "Second"
        }))
        .unwrap();
    store
        .metadata(&json!({ "id": id, "favorite": true, "category": "Review" }))
        .unwrap();
    reviewed(
        store,
        json!({ "action": "create", "path": "~/library" }),
        default_rows,
    )
    .unwrap();
    reviewed(store, claude(), default_rows).unwrap();
    let error = store
        .review_library(&json!({ "action": "adopt", "id": id }))
        .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("LIBRARY_CONFLICT"));
    let review = store
        .review_library(&json!({ "action": "adopt", "id": id, "migrateAliases": true }))
        .unwrap();
    let alias_row = review["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["path"] == alias)
        .unwrap();
    assert_eq!(alias_row["checked"], json!(false));
    let error = apply(store, &review, vec![json!("skill")]).unwrap_err();
    assert_eq!(error.status, Some(400));
    reviewed(
        store,
        json!({ "action": "adopt", "id": id, "migrateAliases": true }),
        enabled_rows,
    )
    .unwrap();
    let target = f.location("library/skills/legacy-review");
    assert_eq!(readlink(&alias), target);
    assert_eq!(
        readlink(&format!("{target}/checklist-link")),
        "references/checklist.md"
    );
    assert_eq!(
        read(&format!("{target}/dist/retained.txt")),
        "Keep this file"
    );
    missing(&folder);
    put(&format!("{folder}/SKILL.md"), FIXTURE_SKILL);
    let skills = skills_of(store);
    let moved = skills
        .iter()
        .find(|skill| skill["path"] == format!("{target}/SKILL.md"))
        .unwrap();
    assert_eq!(moved["id"], id);
    let fresh = skills
        .iter()
        .find(|skill| skill["path"] == format!("{folder}/SKILL.md"))
        .unwrap();
    assert_ne!(fresh["id"], json!(id));
    assert_eq!(skill_with(store, &id)["favorite"], json!(true));
    assert_eq!(
        store.history(Some(&id), "references/checklist.md").unwrap()["revisions"][0]["content"],
        "First"
    );
}

#[test]
fn foreign_dangling_and_replaced_links_stay_untouched_while_remaining_safe_rows_proceed() {
    let f = fixture("foreign", true);
    let store = &f.store;
    let first = store.create_skill(&payload("same-target")).unwrap();
    let second = store.create_skill(&payload("dangling")).unwrap();
    let third = store
        .create_skill(&payload("changed-after-review"))
        .unwrap();
    let fourth = store.create_skill(&payload("safe-skill")).unwrap();
    let directory = f.location(".claude/skills");
    fs::create_dir_all(&directory).unwrap();
    let first_target = f.location("dotfiles/work/agents/skills/same-target");
    link(&first_target, &format!("{directory}/same-target"));
    link("missing-target", &format!("{directory}/dangling"));
    let review = store.review_library(&claude()).unwrap();
    put(
        &format!("{directory}/changed-after-review/SKILL.md"),
        FIXTURE_SKILL,
    );
    let result = apply(store, &review, ids(&review, enabled_rows)).unwrap();
    assert_eq!(
        result["pending"],
        json!([format!("link:{}:claude", id_of(&third))])
    );
    let settings = store.library_settings().unwrap();
    assert_eq!(
        review_status(&settings, &id_of(&first), "claude"),
        "foreign-matching"
    );
    assert_eq!(
        review_status(&settings, &id_of(&second), "claude"),
        "conflict"
    );
    assert_eq!(review_status(&settings, &id_of(&fourth), "claude"), "owned");
    let replaced = format!("{directory}/safe-skill");
    let target = readlink(&replaced);
    fs::remove_file(&replaced).unwrap();
    link(&target, &replaced);
    reviewed(
        store,
        json!({ "action": "disconnect", "client": "claude" }),
        default_rows,
    )
    .unwrap();
    assert_eq!(readlink(&replaced), target);
    assert_eq!(readlink(&format!("{directory}/same-target")), first_target);
    assert_eq!(readlink(&format!("{directory}/dangling")), "missing-target");
}

#[test]
fn relocation_moves_reviewed_assets_preserves_siblings_and_restores_archives_under_the_current_root(
) {
    let f = fixture("relocation", true);
    let store = &f.store;
    let retired = store.create_skill(&payload("retired-review")).unwrap();
    let active = store.create_skill(&payload("active-review")).unwrap();
    put(
        &f.location("dotfiles/work/agents/README.md"),
        "Keep at original root.",
    );
    put(
        &f.location("dotfiles/work/agents/skills/custom.txt"),
        "Keep with its owner.",
    );
    let retired_link = format!("link:{}:claude", id_of(&retired));
    reviewed(store, claude(), |row| {
        row["enabled"] == json!(true) && row["checked"] != json!(false) && row["id"] != retired_link
    })
    .unwrap();
    let archive = store.retire_skill(&json!({ "id": retired["id"] })).unwrap();
    reviewed(
        store,
        json!({ "action": "relocate", "path": "~/moved" }),
        default_rows,
    )
    .unwrap();
    assert_eq!(
        read(&f.location("dotfiles/work/agents/README.md")),
        "Keep at original root."
    );
    assert_eq!(
        read(&f.location("dotfiles/work/agents/skills/custom.txt")),
        "Keep with its owner."
    );
    missing(&f.location("dotfiles/work/agents/.skill-library.json"));
    assert_eq!(
        readlink(&f.location(".claude/skills/active-review")),
        f.location("moved/skills/active-review")
    );
    assert_eq!(
        skill_with(store, &id_of(&active))["path"],
        f.location("moved/skills/active-review/SKILL.md")
    );
    store
        .restore_skill(&json!({ "archiveId": archive["id"] }))
        .unwrap();
    assert_eq!(
        skill_with(store, &id_of(&retired))["path"],
        f.location("moved/skills/retired-review/SKILL.md")
    );
    missing(&f.location(".claude/skills/retired-review"));
}

#[test]
fn unsafe_and_invalid_manifests_stale_relocations_and_client_parent_replacements_fail_before_modifying_sources(
) {
    let f = fixture("invalid", true);
    let store = &f.store;
    let original = f.location("dotfiles/work/agents/skills/unchanged");
    let id = id_of(&store.create_skill(&payload("unchanged")).unwrap());
    let cases = [
        json!({ "version": 2, "id": "new-library", "skills": [] }),
        json!({ "version": 1, "id": "__proto__", "skills": [] }),
        json!({ "version": 1, "id": "new-library", "skills": [{ "id": id, "path": "skills/../other", "selection": explicit(&[]) }] }),
        json!({ "version": 1, "id": "new-library", "skills": [
            { "id": "a", "path": "skills/duplicate", "selection": explicit(&[]) },
            { "id": "b", "path": "skills/DUPLICATE", "selection": explicit(&[]) }
        ] }),
    ];
    for manifest in cases {
        put(
            &f.location("invalid/.skill-library.json"),
            &manifest.to_string(),
        );
        fs::create_dir_all(f.location("invalid/skills")).unwrap();
        let error = store
            .review_library(&json!({ "action": "open", "path": "~/invalid" }))
            .unwrap_err();
        assert_eq!(error.code.as_deref(), Some("INVALID_MANIFEST"));
    }
    let error = store
        .review_library(&json!({ "action": "create", "path": "~/.codex/library" }))
        .unwrap_err();
    assert_eq!(error.status, Some(400));
    let error = store
        .review_library(&json!({ "action": "create", "path": "~/unused/synced/library" }))
        .unwrap_err();
    assert_eq!(error.status, Some(400));
    let relocation = store
        .review_library(&json!({ "action": "relocate", "path": "~/moved" }))
        .unwrap();
    put(&format!("{original}/new-reference.md"), FIXTURE_SKILL);
    let error = apply(
        store,
        &relocation,
        row_ids(&relocation).into_iter().map(Value::from).collect(),
    )
    .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("STALE_REVIEW"));
    missing(&f.location("moved"));
    fs::create_dir_all(f.location(".claude/skills")).unwrap();
    let connect = store.review_library(&claude()).unwrap();
    fs::rename(
        f.location(".claude/skills"),
        f.location(".claude/old-skills"),
    )
    .unwrap();
    fs::create_dir(f.location(".claude/skills")).unwrap();
    let error = apply(
        store,
        &connect,
        row_ids(&connect).into_iter().map(Value::from).collect(),
    )
    .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("STALE_REVIEW"));
    missing(&f.location(".claude/skills/unchanged"));
}

#[test]
fn a_second_stale_store_cannot_overwrite_durable_link_ownership_or_ordinary_metadata() {
    let f = fixture("stale-store", true);
    let store = &f.store;
    let skill = store.create_skill(&payload("shared-state")).unwrap();
    let stale = f.env.store();
    reviewed(store, claude(), default_rows).unwrap();
    let error = stale.create_skill(&payload("stale-create")).unwrap_err();
    assert_eq!(error.code.as_deref(), Some("STALE_DEVICE_STATE"));
    let error = stale
        .metadata(&json!({ "id": skill["id"], "favorite": true }))
        .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("STALE_DEVICE_STATE"));
    let reloaded = f.env.store();
    assert_eq!(
        review_status(
            &reloaded.library_settings().unwrap(),
            &id_of(&skill),
            "claude"
        ),
        "owned"
    );
    missing(&f.location("dotfiles/work/agents/skills/stale-create"));
}

#[test]
fn disconnect_reviews_ledger_owned_links_for_entries_removed_from_a_synced_manifest() {
    let f = fixture("ledger", true);
    let store = &f.store;
    reviewed(store, claude(), default_rows).unwrap();
    let skill = store.create_skill(&payload("removed-on-disk")).unwrap();
    let manifest_path = f.location("dotfiles/work/agents/.skill-library.json");
    let mut manifest: Value = serde_json::from_str(&read(&manifest_path)).unwrap();
    manifest["skills"] = json!([]);
    fs::write(&manifest_path, manifest.to_string()).unwrap();
    fs::remove_dir_all(f.location("dotfiles/work/agents/skills/removed-on-disk")).unwrap();
    let review = store
        .review_library(&json!({ "action": "disconnect", "client": "claude" }))
        .unwrap();
    assert!(review["rows"].as_array().unwrap().iter().any(|row| {
        row["id"] == format!("link:{}:claude", id_of(&skill))
            && row["operation"] == "remove"
            && row["required"] == json!(true)
    }));
    let error = apply(store, &review, vec![json!("client")]).unwrap_err();
    assert_eq!(error.status, Some(400));
    assert!(is_link(&f.location(".claude/skills/removed-on-disk")));
    reviewed(
        store,
        json!({ "action": "disconnect", "client": "claude" }),
        default_rows,
    )
    .unwrap();
    missing(&f.location(".claude/skills/removed-on-disk"));
}

#[test]
fn a_library_switch_resets_the_progressive_catalog_and_leaves_the_earlier_aliases_intact() {
    let f = fixture("switch", true);
    let store = &f.store;
    reviewed(store, claude(), default_rows).unwrap();
    let first = store.create_skill(&payload("first-library")).unwrap();
    let old_alias = f.location(".claude/skills/first-library");
    let original = readlink(&old_alias);
    let scan = || -> Value {
        let mut revision: Option<String> = None;
        for _ in 0..4000 {
            let result = store.catalog(revision.as_deref());
            revision = Some(result["scan"]["revision"].to_string());
            if result["scan"]["status"] == "complete" {
                return store.catalog(None);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the catalog scan did not complete");
    };
    assert!(scan()["skills"]
        .as_array()
        .unwrap()
        .iter()
        .any(|skill| skill["id"] == first["id"]));
    reviewed(
        store,
        json!({ "action": "create", "path": "~/second-library" }),
        default_rows,
    )
    .unwrap();
    let second = store.refresh_catalog(&json!({})).unwrap();
    assert_eq!(second["skills"], json!([]));
    let available = scan()["skills"]
        .as_array()
        .unwrap()
        .iter()
        .find(|skill| {
            skill["path"]
                .as_str()
                .unwrap()
                .ends_with("/first-library/SKILL.md")
        })
        .unwrap()
        .clone();
    assert_eq!(available["writable"], json!(false));
    assert_eq!(available["library"]["adoptable"], json!(false));
    let error = store
        .review_library(&json!({ "action": "adopt", "id": available["id"] }))
        .unwrap_err();
    assert_eq!(error.status, Some(403));
    assert_eq!(readlink(&old_alias), original);
}

#[test]
fn relocation_pauses_for_a_missing_registered_original_and_preserves_its_unchanged_link() {
    let f = fixture("missing-original", true);
    let store = &f.store;
    reviewed(store, claude(), default_rows).unwrap();
    store.create_skill(&payload("missing-original")).unwrap();
    let original = f.location("dotfiles/work/agents/skills/missing-original");
    fs::rename(&original, f.location("temporarily-moved")).unwrap();
    let error = store
        .review_library(&json!({ "action": "relocate", "path": "~/new" }))
        .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("LIBRARY_CONFLICT"));
    assert!(error
        .message
        .contains("Restore the registered skill folder"));
    assert_eq!(
        readlink(&f.location(".claude/skills/missing-original")),
        original
    );
    missing(&f.location("new"));
}

#[test]
fn library_relocation_restores_the_original_and_links_when_committing_device_state_fails() {
    let f = fixture("persist-failure", true);
    let store = &f.store;
    reviewed(store, claude(), default_rows).unwrap();
    let skill = store.create_skill(&payload("persist-failure")).unwrap();
    let state_file = format!("{}/state.json", f.env.data);
    let backup = format!("{state_file}.backup");
    let (state, held) = (state_file.clone(), backup.clone());
    let checkpoint: Checkpoint = Arc::new(move |phase| {
        if phase == "link" && !Path::new(&held).exists() {
            fs::rename(&state, &held).unwrap();
            fs::create_dir(&state).unwrap();
        }
        Ok(())
    });
    let writer = f.env.with_checkpoint(Some(checkpoint));
    let outcome = reviewed(
        &writer,
        json!({ "action": "relocate", "path": "~/moved" }),
        default_rows,
    );
    if Path::new(&state_file).is_dir() {
        fs::remove_dir(&state_file).unwrap();
    }
    fs::rename(&backup, &state_file).unwrap();
    assert!(outcome.is_err());
    let reopened = f.env.store();
    let settings = reopened.library_settings().unwrap();
    assert_eq!(settings["recovery"], Value::Null);
    assert_eq!(review_status(&settings, &id_of(&skill), "claude"), "owned");
    assert_eq!(
        readlink(&f.location(".claude/skills/persist-failure")),
        f.location("dotfiles/work/agents/skills/persist-failure")
    );
    missing(&f.location("moved"));
}

#[test]
fn opening_a_library_registered_elsewhere_or_creating_over_the_active_one_is_refused() {
    let f = fixture("registered-elsewhere", true);
    let store = &f.store;
    store.create_skill(&payload("shared-name")).unwrap();
    copy_all(
        Path::new(&f.location("dotfiles/work/agents")),
        Path::new(&f.location("copy")),
    );
    let error = store
        .review_library(&json!({ "action": "open", "path": "~/copy" }))
        .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("LIBRARY_CONFLICT"));
    assert!(error
        .message
        .contains("already registered at another location"));
    let error = store
        .review_library(&json!({ "action": "create", "path": "~/dotfiles/work/agents/nested" }))
        .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("LIBRARY_CONFLICT"));
    assert_eq!(
        error.message,
        "Choose a destination separate from the current library."
    );
    let error = store
        .review_library(&json!({ "action": "create", "path": "~/dotfiles/work/agents" }))
        .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("LIBRARY_CONFLICT"));
    assert!(error.message.contains("already has a library"));
    let error = store
        .review_library(&json!({ "action": "relocate", "path": "~/copy" }))
        .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("LIBRARY_CONFLICT"));
    let error = store
        .review_library(&json!({ "action": "explode" }))
        .unwrap_err();
    assert_eq!(error.status, Some(400));
    let error = store
        .browse_library_folders(&json!({ "path": f.env.root }))
        .unwrap_err();
    assert_eq!(error.status, Some(403));
    let listing = store
        .browse_library_folders(&json!({ "path": f.location("dotfiles") }))
        .unwrap();
    assert_eq!(listing["folders"][0]["name"], "work");
    assert_eq!(listing["selectable"], json!(true));
}
