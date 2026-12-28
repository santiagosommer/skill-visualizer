#![allow(clippy::result_large_err)]

mod common;

use common::{failure, fixture, snapshot, write, Env};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::sync::Arc;
use sv_adapters::discovery::create_discovery;
use sv_adapters::filesystem::identifier;
use sv_adapters::local_data::create_local_data;
use sv_adapters::source_roots::source_roots;
use sv_adapters::workspace::create_workspace;
use sv_app::ports::{
    Discovery, Guarded, InstallRequest, LocalData, PersonalLibraryPort, ScanContext, Workspace,
};
use sv_domain::Outcome;

fn workspace(env: &Env) -> impl Workspace {
    fs::create_dir_all(&env.data).unwrap();
    create_workspace(&env.home, &env.data, source_roots(&env.home))
}

#[test]
fn project_resolution_rejects_unsafe_inputs_and_expands_the_home_shortcut() {
    let env = Env::new("workspace");
    let space = workspace(&env);
    fs::create_dir_all(env.path("projects/app")).unwrap();
    let project = space.resolve_project(&json!("~/projects/app")).unwrap();
    assert_eq!(project["path"], env.path("projects/app"));
    assert_eq!(project["name"], "app");
    assert_eq!(project["id"], identifier(env.path("projects/app")));
    for (input, message, status) in [
        (json!(5), "Enter the project folder.", 400),
        (json!("   "), "Enter the project folder.", 400),
        (
            json!("relative/path"),
            "Use an absolute path for the project.",
            400,
        ),
        (
            json!("~"),
            "Select a specific project rather than the home or data folder.",
            400,
        ),
        (
            json!("/"),
            "Select a specific project rather than the home or data folder.",
            400,
        ),
        (
            json!(env.data.clone()),
            "Select a specific project rather than the home or data folder.",
            400,
        ),
        (
            json!(env.path("missing")),
            "The project folder does not exist.",
            404,
        ),
    ] {
        let error = failure(space.resolve_project(&input));
        assert_eq!(
            (error.message.as_str(), error.status),
            (message, Some(status))
        );
    }
    write(&env.path("file.txt"), "x");
    assert_eq!(
        failure(space.resolve_project(&json!(env.path("file.txt")))).message,
        "The project must be a folder."
    );
}

#[test]
fn copy_limit_stops_at_fifteen_hundred_entries_and_removes_the_partial_destination() {
    let env = Env::new("workspace");
    let space = workspace(&env);
    let source = env.path(".codex/plugins/cache/p/n/1/skills/big");
    write(&format!("{source}/SKILL.md"), fixture("big"));
    for index in 0..1500 {
        write(&format!("{source}/files/f{index}.txt"), "x");
    }
    let item = json!({"path": format!("{source}/SKILL.md"), "kind": "skill"});
    let request = InstallRequest {
        name: "big-copy".into(),
        target: "shared".into(),
        content: None,
        source: Some(item),
        rewrite: Some(Arc::new(|content| content.to_string())),
    };
    let error = failure(space.install_skill(request, &mut |_| Ok(())));
    assert_eq!(error.status, Some(413));
    assert_eq!(
        error.message,
        "The skill exceeds the copy limit of 40 MB or 1500 files."
    );
    assert!(fs::symlink_metadata(env.path(".agents/skills/big-copy")).is_err());
    assert!(fs::symlink_metadata(env.path(".claude/skills/big-copy")).is_err());
}

#[test]
fn install_refuses_occupied_destinations_and_a_parent_that_leaves_the_home() {
    let env = Env::new("workspace");
    let space = workspace(&env);
    let request = |name: &str, target: &str| InstallRequest {
        name: name.into(),
        target: target.into(),
        content: Some("content".into()),
        source: None,
        rewrite: None,
    };
    fs::create_dir_all(env.path(".claude/skills")).unwrap();
    write(&env.path(".claude/skills/taken"), "x");
    let error = failure(space.install_skill(request("taken", "shared"), &mut |_| Ok(())));
    assert_eq!(error.status, Some(409));
    assert!(fs::symlink_metadata(env.path(".agents/skills/taken")).is_err());
    let outside = format!("{}/outside", env.root);
    fs::create_dir_all(&outside).unwrap();
    symlink(&outside, env.path(".codex")).unwrap();
    let before = snapshot(&env.root);
    let error = failure(space.install_skill(request("escape", "codex"), &mut |_| {
        panic!("unexpected commit")
    }));
    assert_eq!(error.status, Some(403));
    assert_eq!(snapshot(&env.root), before);
}

#[test]
fn replace_file_keeps_the_mode_and_rejects_a_file_changed_since_it_was_read() {
    let env = Env::new("workspace");
    let space = workspace(&env);
    let file = env.path(".agents/skills/mode/SKILL.md");
    write(&file, fixture("mode"));
    fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
    let item = json!({"path": file, "kind": "skill"});
    let current = space.read_file(&item, "SKILL.md").unwrap();
    let saved = space
        .replace_file(&item, "SKILL.md", &current, "new")
        .unwrap();
    assert_eq!(saved["content"], "new");
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o640
    );
    fs::write(&file, "other").unwrap();
    let error = failure(space.replace_file(&item, "SKILL.md", &saved, "again"));
    assert_eq!(error.code.as_deref(), Some("CONFLICT"));
    assert_eq!(fs::read_to_string(&file).unwrap(), "other");
    let leftovers: Vec<_> = fs::read_dir(env.path(".agents/skills/mode"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(leftovers.len(), 1);
}

#[test]
fn replace_file_keeps_the_existing_mode_under_a_restrictive_umask() {
    use std::os::unix::process::CommandExt;
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    unsafe {
        command.pre_exec(|| {
            libc::umask(0o077);
            Ok(())
        });
    }
    let output = command
        .args([
            "--exact",
            "replace_file_keeps_the_mode_and_rejects_a_file_changed_since_it_was_read",
        ])
        .output()
        .unwrap();
    let report = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && report.contains("1 passed"),
        "{report}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn retire_refuses_folders_that_contain_a_whole_library_or_other_skills() {
    let env = Env::new("workspace");
    let space = workspace(&env);
    let archive = json!({"archiveId": "a1", "retiredAt": "now"});
    let root_item =
        json!({"id": "x", "path": env.path(".agents/skills/SKILL.md"), "locations": []});
    assert_eq!(
        failure(space.retire_skill(&root_item, &[], &archive, &mut |_| Ok(()))).status,
        Some(403)
    );
    let item =
        json!({"id": "x", "path": env.path(".agents/skills/outer/SKILL.md"), "locations": []});
    let other = json!({"id": "y", "path": env.path(".agents/skills/outer/inner/SKILL.md")});
    assert_eq!(
        failure(space.retire_skill(&item, &[item.clone(), other], &archive, &mut |_| Ok(())))
            .status,
        Some(409)
    );
}

#[test]
fn instruction_creation_is_exclusive_and_confined_to_the_project() {
    let env = Env::new("workspace");
    let space = workspace(&env);
    let project = json!({"id": "p", "name": "p", "path": env.path("p")});
    fs::create_dir_all(env.path("p/sub")).unwrap();
    symlink(env.home.clone(), env.path("p/link")).unwrap();
    let request = |directory: Value| json!({"scope": "project", "client": "claude", "project": project, "directory": directory, "content": "c"});
    assert_eq!(
        failure(space.create_instruction(&request(json!("link")))).status,
        Some(403)
    );
    assert_eq!(
        failure(space.create_instruction(&request(json!("missing")))).status,
        Some(404)
    );
    assert_eq!(
        failure(space.create_instruction(&request(json!("/abs")))).status,
        Some(400)
    );
    assert_eq!(
        failure(space.create_instruction(&request(json!(3)))).status,
        Some(400)
    );
    let made = space.create_instruction(&request(json!("sub"))).unwrap();
    assert_eq!(made["id"], identifier(env.path("p/sub/CLAUDE.md")));
    assert_eq!(
        failure(space.create_instruction(&request(json!("sub")))).status,
        Some(409)
    );
    assert_eq!(
        fs::metadata(env.path("p/sub/CLAUDE.md"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
}

struct Context(ScanContext, Vec<String>);

impl PersonalLibraryPort for Context {
    fn guard(&self, operation: Guarded) -> Outcome<Value> {
        operation()
    }
    fn recover(&self, _: &mut dyn FnMut() -> Outcome<Option<String>>) -> Outcome<()> {
        Ok(())
    }
    fn scan_context(&self, _: Option<&Value>) -> Outcome<ScanContext> {
        Ok(self.0.clone())
    }
    fn native_root(&self, folder: &str) -> bool {
        self.1.contains(&sv_adapters::filesystem::dirname(folder))
    }
}

fn discovery(env: &Env, context: ScanContext, native: Vec<String>) -> impl Discovery {
    fs::create_dir_all(&env.data).unwrap();
    create_discovery(
        &env.home,
        &env.data,
        source_roots(&env.home),
        Some(Arc::new(Context(context, native))),
    )
}

fn empty_state() -> Value {
    json!({"projects": [], "metadata": {}, "archives": []})
}

#[test]
fn discovery_salts_reserved_identifiers_and_marks_native_skills_read_only() {
    let env = Env::new("discovery");
    let file = env.path(".agents/skills/native/SKILL.md");
    write(&file, fixture("native"));
    let real = fs::canonicalize(&file)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let reserved = BTreeSet::from([identifier(&real)]);
    let context = ScanContext {
        configured: true,
        reserved_ids: reserved,
        ..ScanContext::default()
    };
    let native_root = env.path(".agents/skills");
    let result = discovery(&env, context, vec![native_root])
        .scan(&empty_state(), None)
        .unwrap();
    let item = &result["skills"][0];
    assert_eq!(item["id"], identifier(format!("original\00\0{real}")));
    assert_eq!(item["writable"], false);
    assert_eq!(
        item["library"],
        json!({"status": "native", "adoptable": true})
    );
}

#[test]
fn discovery_uses_canonical_library_entries_and_their_identifiers() {
    let env = Env::new("discovery");
    let file = env.path("library/skills/review/SKILL.md");
    write(&file, fixture("review"));
    let real = fs::canonicalize(&file)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let mut entries = BTreeMap::new();
    entries.insert(
        real.clone(),
        json!({"id": "canonical-id", "status": "registered", "selection": {"mode": "all"}}),
    );
    let context = ScanContext {
        root: Some(env.path("library")),
        entries,
        configured: true,
        warning: Some("Library warning".into()),
        ..ScanContext::default()
    };
    let result = discovery(&env, context, vec![])
        .scan(&empty_state(), None)
        .unwrap();
    let item = &result["skills"][0];
    assert_eq!(item["id"], "canonical-id");
    assert_eq!(item["writable"], true);
    assert_eq!(item["source"], "Library");
    assert_eq!(
        item["library"],
        json!({"status": "registered", "selection": {"mode": "all"}})
    );
    assert_eq!(result["warnings"], json!(["Library warning"]));
}

#[test]
fn discovery_publishes_progress_snapshots_and_a_final_complete_snapshot() {
    let env = Env::new("discovery");
    write(&env.path(".agents/skills/one/SKILL.md"), fixture("one"));
    write(&env.path(".codex/skills/two/SKILL.md"), fixture("two"));
    let seen = std::sync::Mutex::new(Vec::<usize>::new());
    let progress = |value: Value| {
        seen.lock()
            .unwrap()
            .push(value["skills"].as_array().unwrap().len())
    };
    let result = discovery(&env, ScanContext::default(), vec![])
        .scan(&empty_state(), Some(&progress))
        .unwrap();
    assert_eq!(result["skills"].as_array().unwrap().len(), 2);
    let seen = seen.lock().unwrap();
    assert!(seen.len() >= 3);
    assert_eq!(*seen.last().unwrap(), 2);
}

#[test]
fn local_data_keeps_node_formats_and_rejects_invalid_state() {
    let env = Env::new("local");
    fs::create_dir_all(&env.data).unwrap();
    let data = create_local_data(&env.data);
    assert_eq!(data.load_stored_state().unwrap(), None);
    assert_eq!(data.load_state().unwrap(), empty_state());
    assert_eq!(data.read_history("id", "SKILL.md").unwrap(), json!([]));
    let state = json!({"projects": [], "metadata": {"k": {"tags": []}}, "archives": [], "future": {"keep": 1}});
    data.save_state(&state).unwrap();
    let text = fs::read_to_string(format!("{}/state.json", env.data)).unwrap();
    assert_eq!(text, "{\n  \"projects\": [],\n  \"metadata\": {\n    \"k\": {\n      \"tags\": []\n    }\n  },\n  \"archives\": [],\n  \"future\": {\n    \"keep\": 1\n  }\n}");
    assert_eq!(data.load_state().unwrap(), state);
    data.write_history("id", "SKILL.md", &json!([{"id": "r"}]))
        .unwrap();
    let name = identifier("id\0SKILL.md");
    assert_eq!(
        fs::read_to_string(format!("{}/history/{name}.json", env.data)).unwrap(),
        r#"[{"id":"r"}]"#
    );
    for invalid in [
        "null",
        "[]",
        r#"{"projects":[],"archives":[]}"#,
        r#"{"projects":{},"metadata":{},"archives":[]}"#,
    ] {
        fs::write(format!("{}/state.json", env.data), invalid).unwrap();
        let error = failure(data.load_state());
        assert_eq!(
            (error.message.as_str(), error.status),
            ("The local data format is invalid.", Some(500))
        );
    }
    fs::write(format!("{}/state.json", env.data), "{broken").unwrap();
    assert_eq!(
        failure(data.load_state()).message,
        "Could not read the data file: state.json."
    );
}
