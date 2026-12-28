#![allow(clippy::result_large_err)]
mod personal_support;

use personal_support::*;
use serde_json::{json, Value};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use sv_adapters::filesystem::{digest, identifier};
use sv_adapters::personal_library::PersonalLibrary;
use sv_adapters::source_roots::source_roots;
use sv_adapters::transactions::entry;
use sv_adapters::workspace::create_workspace;
use sv_app::ports::PersonalLibraryPort;

struct Setup {
    env: Env,
    library: Arc<PersonalLibrary>,
}

fn setup(label: &str) -> Setup {
    let env = Env::new(label);
    fs::create_dir_all(&env.data).unwrap();
    let roots = source_roots(&env.home);
    let workspace = Arc::new(create_workspace(&env.home, &env.data, roots));
    let library = PersonalLibrary::new(&env.home, &env.data, workspace, None);
    Setup { env, library }
}

fn manifest(skills: Value) -> String {
    serde_json::to_string_pretty(&json!({ "version": 1, "id": "lib-id", "skills": skills }))
        .unwrap()
}

#[test]
fn browsing_lists_home_folders_in_locale_order_and_hides_reserved_names() {
    let s = setup("browse");
    for name in ["beta", "Alpha", ".hidden", "synced", ".codex", "gamma"] {
        fs::create_dir_all(s.env.location(name)).unwrap();
    }
    put(&s.env.location("file.txt"), "x");
    link(&s.env.location("gamma"), &s.env.location("linked"));
    let listed = s.library.browse_folders(None).unwrap();
    assert_eq!(listed["path"], s.env.home);
    assert_eq!(listed["parent"], Value::Null);
    assert_eq!(listed["selectable"], json!(false));
    let names: Vec<&str> = listed["folders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|folder| folder["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, [".hidden", "Alpha", "beta", "gamma"]);
    assert_eq!(listed["folders"][1]["path"], s.env.location("Alpha"));
    let child = s
        .library
        .browse_folders(Some(&json!(s.env.location("Alpha"))))
        .unwrap();
    assert_eq!(child["parent"], s.env.home);
    assert_eq!(child["selectable"], json!(true));
    assert_eq!(child["folders"], json!([]));
}

#[test]
fn browsing_rejects_relative_outside_reserved_and_missing_folders() {
    let s = setup("browse-errors");
    let status = |input: Value| s.library.browse_folders(Some(&input)).unwrap_err().status;
    assert_eq!(status(json!("relative")), Some(400));
    assert_eq!(status(json!(7)), Some(400));
    assert_eq!(status(json!("/tmp\u{0}x")), Some(400));
    assert_eq!(status(json!("/")), Some(403));
    assert_eq!(status(json!(format!("{}/..", s.env.home))), Some(403));
    assert_eq!(status(json!(s.env.location(".codex"))), Some(403));
    assert_eq!(status(json!(s.env.location("a/synced/b"))), Some(403));
    assert_eq!(status(json!(s.env.location("absent"))), Some(404));
    let error = s.library.browse_folders(Some(&json!(7))).unwrap_err();
    assert_eq!(error.message, "Choose a folder inside your home directory.");
    link(&s.env.root, &s.env.location("escape"));
    let error = s
        .library
        .browse_folders(Some(&json!(s.env.location("escape"))))
        .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("LIBRARY_CONFLICT"));
}

#[test]
fn library_folders_must_be_absolute_or_home_relative_and_outside_reserved_places() {
    let s = setup("input");
    let reject = |input: Value| {
        let error = s.library.inspect_root(&input).unwrap_err();
        assert_eq!(error.status, Some(400), "{input}");
        error.message
    };
    assert_eq!(
        reject(json!("")),
        "Enter an absolute library folder or a path beginning with ~/."
    );
    reject(json!(null));
    reject(json!("   "));
    reject(json!("relative/path"));
    reject(json!("~/a/../b"));
    reject(json!("/a/\u{0}b"));
    assert_eq!(
        reject(json!("~/")),
        "Choose a library folder separate from your home, app data, and client or system folders."
    );
    for blocked in [
        "/",
        "~/.codex/library",
        "~/.agents",
        "~/.claude/x",
        "~/.kiro",
        "~/p/synced/q",
        "~/.System/q",
        "/etc/library",
        "/usr/local/library",
        "/System/library",
    ] {
        reject(json!(blocked));
    }
    reject(json!(s.env.data.clone()));
    reject(json!(format!("{}/inner", s.env.data)));
    reject(json!(s.env.root.clone()));
    let ok = s
        .library
        .inspect_root(&json!("  ~/fine/library  "))
        .unwrap();
    assert_eq!(ok["root"], s.env.location("fine/library"));
    assert_eq!(ok["location"]["missing"].as_array().unwrap().len(), 2);
    assert_eq!(ok["location"]["existing"], s.env.home);
    assert_eq!(ok["skills"]["missing"].as_array().unwrap().len(), 3);
    assert_eq!(ok["value"], Value::Null);
    assert_eq!(ok["raw"], Value::Null);
    assert_eq!(ok["hash"], Value::Null);
    assert_eq!(ok["stat"], Value::Null);
    let keys: Vec<&String> = ok.as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        ["root", "location", "skills", "manifest", "stat", "raw", "value", "hash"]
    );
}

#[test]
fn inspecting_a_root_reads_validates_and_hashes_the_manifest_without_the_byte_order_mark() {
    let s = setup("manifest");
    let root = s.env.location("library");
    fs::create_dir_all(format!("{root}/skills")).unwrap();
    let text = manifest(json!([
        { "path": "skills/Alpha", "id": "a1", "selection": { "mode": "explicit", "clients": ["kiro", "codex"] } }
    ]));
    fs::write(
        format!("{root}/.skill-library.json"),
        format!("\u{feff}{text}"),
    )
    .unwrap();
    let found = s.library.inspect_root(&json!("~/library")).unwrap();
    assert_eq!(found["raw"], text);
    assert_eq!(found["hash"], digest(&text));
    assert_eq!(found["stat"]["type"], "file");
    assert_eq!(
        found["value"]["skills"][0],
        json!({ "path": "skills/Alpha", "id": "a1", "selection": { "mode": "explicit", "clients": ["codex", "kiro"] } })
    );
    let keys: Vec<&String> = found["value"]["skills"][0]
        .as_object()
        .unwrap()
        .keys()
        .collect();
    assert_eq!(keys, ["path", "id", "selection"]);
    assert_eq!(found["skills"]["missing"], json!([]));
    assert_eq!(found["location"]["parent"]["type"], "directory");

    fs::write(format!("{root}/.skill-library.json"), b"\xff\xfe").unwrap();
    let error = s.library.inspect_root(&json!("~/library")).unwrap_err();
    assert_eq!(error.code.as_deref(), Some("LIBRARY_CONFLICT"));
    assert_eq!(error.message, "The manifest must contain valid UTF-8.");
    fs::write(format!("{root}/.skill-library.json"), "{ nope").unwrap();
    let error = s.library.inspect_root(&json!("~/library")).unwrap_err();
    assert_eq!(error.message, "The library manifest is not valid JSON.");
    fs::write(format!("{root}/.skill-library.json"), "{\"version\":3}").unwrap();
    let error = s.library.inspect_root(&json!("~/library")).unwrap_err();
    assert_eq!(error.code.as_deref(), Some("INVALID_MANIFEST"));
    fs::remove_file(format!("{root}/.skill-library.json")).unwrap();
    fs::create_dir(format!("{root}/.skill-library.json")).unwrap();
    let error = s.library.inspect_root(&json!("~/library")).unwrap_err();
    assert_eq!(error.message, "The manifest must be a physical file.");
}

#[test]
fn a_root_below_a_symbolic_link_is_refused() {
    let s = setup("symlinked");
    fs::create_dir_all(s.env.location("real")).unwrap();
    link(&s.env.location("real"), &s.env.location("alias"));
    let error = s
        .library
        .inspect_root(&json!("~/alias/library"))
        .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("LIBRARY_CONFLICT"));
    assert!(error
        .message
        .starts_with("Choose a physical folder without symbolic links: "));
}

#[test]
fn inventory_reports_registered_missing_and_pending_folders_with_stable_pending_ids() {
    let s = setup("inventory");
    let root = s.env.location("library");
    for name in ["registered", "pending", "Zeta", "synced", "node_modules"] {
        put(&format!("{root}/skills/{name}/SKILL.md"), FIXTURE_SKILL);
    }
    put(&format!("{root}/skills/not-a-skill/readme.md"), "x");
    fs::write(
        format!("{root}/.skill-library.json"),
        manifest(json!([
            { "id": "reg-1", "path": "skills/registered", "selection": { "mode": "all" } },
            { "id": "gone-1", "path": "skills/gone", "selection": { "mode": "explicit", "clients": [] } }
        ])),
    )
    .unwrap();
    let found = s.library.inspect_root(&json!("~/library")).unwrap();
    let list = s.library.inventory(&found).unwrap();
    let names: Vec<&str> = list
        .iter()
        .map(|item| item["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["gone", "pending", "registered", "Zeta"]);
    let by = |name: &str| {
        list.iter()
            .find(|item| item["name"] == name)
            .unwrap()
            .clone()
    };
    assert_eq!(by("registered")["status"], "registered");
    assert_eq!(by("registered")["id"], "reg-1");
    assert_eq!(by("registered")["selection"], json!({ "mode": "all" }));
    assert_eq!(by("gone")["status"], "missing");
    assert!(by("gone").get("main").is_none());
    assert_eq!(by("pending")["status"], "pending");
    assert_eq!(by("pending")["selection"], Value::Null);
    assert_eq!(by("pending")["id"], identifier("pending\0lib-id\0pending"));
    assert_eq!(
        by("pending")["main"],
        format!("{root}/skills/pending/SKILL.md")
    );
    let registered = by("registered");
    let keys: Vec<&String> = registered.as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        [
            "id",
            "name",
            "relative",
            "folder",
            "main",
            "info",
            "mainInfo",
            "selection",
            "status"
        ]
    );
    let gone = by("gone");
    let missing_keys: Vec<&String> = gone.as_object().unwrap().keys().collect();
    assert_eq!(
        missing_keys,
        ["id", "name", "relative", "folder", "selection", "status"]
    );
    assert_eq!(s.library.library_names(&found).unwrap().len(), 6);
    let without = s.library.inspect_root(&json!("~/nowhere")).unwrap();
    assert_eq!(s.library.inventory(&without).unwrap(), Vec::<Value>::new());
}

#[test]
fn link_status_distinguishes_owned_stale_foreign_conflicting_missing_and_unsafe() {
    let s = setup("links");
    let root = s.env.location("library");
    put(&format!("{root}/skills/alpha/SKILL.md"), FIXTURE_SKILL);
    fs::write(format!("{root}/.skill-library.json"), manifest(json!([]))).unwrap();
    let found = s.library.inspect_root(&json!("~/library")).unwrap();
    let item = s.library.inventory(&found).unwrap().remove(0);
    let profile = s.library.client_root("claude").unwrap();
    assert_eq!(profile["safe"], json!(true));
    assert_eq!(profile["detected"], json!(false));
    let keys: Vec<&String> = profile.as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        [
            "directory",
            "existing",
            "parent",
            "missing",
            "safe",
            "detected"
        ]
    );
    assert_eq!(profile["missing"].as_array().unwrap().len(), 2);
    let state = s.library.link(&profile, &item, None).unwrap();
    assert_eq!(state["status"], "missing");
    assert_eq!(state["found"], Value::Null);
    assert_eq!(state["file"], s.env.location(".claude/skills/alpha"));

    fs::create_dir_all(s.env.location(".claude/skills")).unwrap();
    let profile = s.library.client_root("claude").unwrap();
    assert_eq!(profile["detected"], json!(true));
    assert_eq!(profile["missing"], json!([]));
    let file = s.env.location(".claude/skills/alpha");
    link(item["folder"].as_str().unwrap(), &file);
    let foreign = s.library.link(&profile, &item, None).unwrap();
    assert_eq!(foreign["status"], "foreign-matching");
    assert_eq!(foreign.get("owned"), None);
    let ownership =
        json!({ "name": "alpha", "link": entry(&file).unwrap(), "parent": profile["parent"] });
    let owned = s.library.link(&profile, &item, Some(&ownership)).unwrap();
    assert_eq!(owned["status"], "owned");
    assert_eq!(owned["owned"], json!(true));
    assert_eq!(owned["target"], item["folder"]);
    let mut moved = item.clone();
    moved["folder"] = json!(s.env.location("elsewhere"));
    assert_eq!(
        s.library.link(&profile, &moved, Some(&ownership)).unwrap()["status"],
        "owned-stale"
    );
    let other = json!({ "name": "alpha", "link": entry(&file).unwrap(), "parent": { "identity": "9:9:9", "type": "directory" } });
    assert_eq!(
        s.library.link(&profile, &item, Some(&other)).unwrap()["status"],
        "foreign-matching"
    );
    fs::remove_file(&file).unwrap();
    link("nowhere", &file);
    assert_eq!(
        s.library.link(&profile, &item, None).unwrap()["status"],
        "conflict"
    );
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    let conflict = s.library.link(&profile, &item, None).unwrap();
    assert_eq!(conflict["status"], "conflict");
    assert!(conflict.get("target").is_none());
    let unsafe_profile =
        json!({ "directory": "/x", "safe": false, "detected": true, "error": "bad" });
    let unsafe_link = s.library.link(&unsafe_profile, &item, None).unwrap();
    assert_eq!(
        unsafe_link,
        json!({ "file": "/x/alpha", "status": "unsafe", "message": "bad" })
    );
}

#[test]
fn a_client_folder_below_a_symbolic_link_is_unsafe() {
    let s = setup("unsafe-client");
    fs::create_dir_all(s.env.location("real")).unwrap();
    link(&s.env.location("real"), &s.env.location(".codex"));
    let profile = s.library.client_root("codex").unwrap();
    assert_eq!(profile["safe"], json!(false));
    assert_eq!(profile["detected"], json!(false));
    assert!(profile["error"]
        .as_str()
        .unwrap()
        .starts_with("Choose a physical folder without symbolic links"));
    assert_eq!(
        s.library.client_inventory(&profile).unwrap(),
        Vec::<Value>::new()
    );
}

#[test]
fn client_inventory_lists_links_and_native_skill_folders_only() {
    let s = setup("client-inventory");
    let skills = s.env.location(".kiro/skills");
    put(&format!("{skills}/native/SKILL.md"), FIXTURE_SKILL);
    put(&format!("{skills}/Plain/notes.md"), "x");
    put(&format!("{skills}/dist/SKILL.md"), FIXTURE_SKILL);
    link("elsewhere", &format!("{skills}/dangling"));
    put(&format!("{skills}/file-only"), "x");
    let profile = s.library.client_root("kiro").unwrap();
    let list = s.library.client_inventory(&profile).unwrap();
    assert_eq!(
        list,
        vec![
            json!({ "name": "dangling", "path": format!("{skills}/dangling"), "kind": "link" }),
            json!({ "name": "native", "path": format!("{skills}/native"), "kind": "native" }),
        ]
    );
}

#[test]
fn steps_and_roots_have_the_same_shape_as_the_node_adapter() {
    let s = setup("steps");
    let found = s.library.inspect_root(&json!("~/shape/library")).unwrap();
    let steps = s.library.directory_steps(&found["skills"]);
    assert_eq!(steps.len(), 3);
    let first: Vec<&String> = steps[0].as_object().unwrap().keys().collect();
    assert_eq!(first, ["kind", "file", "parent"]);
    let second: Vec<&String> = steps[1].as_object().unwrap().keys().collect();
    assert_eq!(second, ["kind", "file"]);
    let step = s.library.manifest_step(&found, &json!({ "version": 1 }));
    let keys: Vec<&String> = step.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["kind", "file", "before", "previous", "value"]);
    assert_eq!(step["before"], Value::Null);
    assert_eq!(step["previous"], Value::Null);
    fs::create_dir_all(s.env.location("shape/library")).unwrap();
    let existing = s.library.inspect_root(&json!("~/shape/library")).unwrap();
    let step = s.library.manifest_step(&existing, &json!({ "version": 1 }));
    let keys: Vec<&String> = step.as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        ["kind", "file", "before", "previous", "value", "parent"]
    );
    let source = entry(&s.env.location("shape")).unwrap().unwrap();
    let destination = s.library.inspect_root(&json!("~/shape/library")).unwrap();
    let moved = s
        .library
        .move_step(
            &s.env.location("a"),
            &s.env.location("shape/library/skills/a"),
            &source,
            &destination["skills"],
            Some(&json!({ "version": "v", "parent": destination["location"]["parent"] })),
        )
        .unwrap();
    let keys: Vec<&String> = moved.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["kind", "from", "to", "source", "reviewedSource"]);
    let mut foreign = source.clone();
    foreign["device"] = json!("other-device");
    let error = s
        .library
        .move_step("/a", "/b", &foreign, &destination["skills"], None)
        .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("CROSS_VOLUME"));
    assert_eq!(error.status, Some(409));
}

#[test]
fn adoption_accepts_only_physical_native_personal_skills_in_known_folders() {
    let s = setup("adoption");
    let folder = s.env.location(".claude/skills/native-one");
    put(&format!("{folder}/SKILL.md"), FIXTURE_SKILL);
    let item = json!({
        "scope": "personal",
        "library": { "status": "native" },
        "path": format!("{folder}/SKILL.md"),
        "locations": [format!("{folder}/SKILL.md")]
    });
    let found = s.library.adoption(&item).unwrap();
    assert_eq!(found["folder"], folder);
    assert_eq!(found["name"], "native-one");
    assert_eq!(found["aliases"], json!([]));
    assert_eq!(found["nested"], json!(false));
    let keys: Vec<&String> = found.as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        ["folder", "name", "source", "version", "nested", "aliases"]
    );
    let mut project = item.clone();
    project["scope"] = json!("project");
    assert_eq!(s.library.adoption(&project).unwrap_err().status, Some(403));
    let mut registered = item.clone();
    registered["library"] = json!({ "status": "registered" });
    assert_eq!(
        s.library.adoption(&registered).unwrap_err().status,
        Some(403)
    );
    let mut unknown = item.clone();
    unknown["path"] = json!(s.env.location("elsewhere/native-one/SKILL.md"));
    assert_eq!(s.library.adoption(&unknown).unwrap_err().status, Some(403));
    put(&format!("{folder}/inner/SKILL.md"), FIXTURE_SKILL);
    let error = s.library.adoption(&item).unwrap_err();
    assert_eq!(error.code.as_deref(), Some("LIBRARY_CONFLICT"));
    fs::remove_dir_all(format!("{folder}/inner")).unwrap();
    let alias = s.env.location(".codex/skills/native-one");
    link(&folder, &alias);
    let mut aliased = item.clone();
    aliased["locations"] = json!([format!("{folder}/SKILL.md"), format!("{alias}/SKILL.md")]);
    let found = s.library.adoption(&aliased).unwrap();
    assert_eq!(found["aliases"][0]["client"], "codex");
    assert_eq!(found["aliases"][0]["file"], alias);
    assert_eq!(found["aliases"][0]["found"]["type"], "link");
    let stray = s.env.location("stray/native-one");
    link(&folder, &stray);
    aliased["locations"] = json!([format!("{folder}/SKILL.md"), format!("{stray}/SKILL.md")]);
    let error = s.library.adoption(&aliased).unwrap_err();
    assert_eq!(error.code.as_deref(), Some("LIBRARY_CONFLICT"));
    assert!(error
        .message
        .starts_with("This skill has an external location that needs attention: "));
}

#[test]
fn scan_context_reports_the_active_library_reserved_ids_and_old_roots() {
    let s = setup("scan");
    let root = s.env.location("library");
    put(&format!("{root}/skills/alpha/SKILL.md"), FIXTURE_SKILL);
    fs::write(
        format!("{root}/.skill-library.json"),
        manifest(json!([{ "id": "a1", "path": "skills/alpha", "selection": { "mode": "all" } }])),
    )
    .unwrap();
    let found = s.library.inspect_root(&json!("~/library")).unwrap();
    let empty = s.library.scan_context(None).unwrap();
    assert!(!empty.configured);
    assert!(empty.root.is_none());
    let device = json!({
        "active": s.library.library_root(&found),
        "clients": {},
        "libraries": { "lib-id": { "root": root.clone() }, "other": { "root": s.env.location("older") } },
        "adoptedIds": { "adopted-1": true }
    });
    let context = s.library.scan_context(Some(&device)).unwrap();
    assert!(context.configured);
    assert_eq!(
        context.root.as_deref(),
        Some(format!("{root}/skills").as_str())
    );
    assert_eq!(context.warning, None);
    let ids: Vec<&str> = context.reserved_ids.iter().map(String::as_str).collect();
    assert_eq!(ids, ["a1", "adopted-1"]);
    assert_eq!(
        context.entries.keys().collect::<Vec<_>>(),
        [&format!("{root}/skills/alpha/SKILL.md")]
    );
    assert_eq!(
        context.old_roots,
        [format!("{root}/skills"), s.env.location("older/skills")]
    );
    let mut stale = device.clone();
    stale["active"]["identity"] = json!({ "identity": "0:0:0", "type": "directory" });
    let context = s.library.scan_context(Some(&stale)).unwrap();
    assert!(context.root.is_none());
    assert!(context
        .warning
        .unwrap()
        .starts_with("The active library folder or its manifest changed."));
    let error = s.library.active(&stale, true).unwrap_err();
    assert_eq!(error.code.as_deref(), Some("LIBRARY_CONFLICT"));
    assert!(s.library.native_root(&s.env.location(".claude/skills/x")));
    assert!(s.library.native_root(&s.env.location(".agents/skills/x")));
    assert!(!s.library.native_root(&s.env.location("library/skills/x")));
}

#[test]
fn populate_writes_new_content_exclusively_with_private_permissions() {
    let s = setup("populate");
    let folder = s.env.location("stage");
    fs::create_dir_all(&folder).unwrap();
    s.library
        .populate(&folder, None, Some("hello"), None)
        .unwrap();
    assert_eq!(read(&format!("{folder}/SKILL.md")), "hello");
    let mode = fs::metadata(format!("{folder}/SKILL.md"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode & 0o077, 0);
    let error = s
        .library
        .populate(&folder, None, Some("again"), None)
        .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("EEXIST"));
    assert_eq!(read(&format!("{folder}/SKILL.md")), "hello");
    assert!(s.library.populate(&folder, None, None, None).is_err());
}

#[test]
fn locale_ordering_matches_node_locale_compare() {
    let expected = [
        "_under", ".hidden", "1", "10-ten", "2-two", "a", "A", "a b", "a_b", "a-b", "a1", "a10",
        "a2", "ab", "alpha", "Alpha", "b", "B", "beta", "e", "é", "eclair", "Éclair", "f", "x-y",
        "x.y", "xy", "zeta", "Zeta", "zeta2",
    ];
    let mut names = vec![
        "beta", "Alpha", "alpha", "_under", "10-ten", "2-two", "Éclair", "eclair", "zeta", "a b",
        "a-b", "ab", "a_b", "A", "a", "B", "b", "Zeta", "zeta2", "é", "e", "f", ".hidden", "1",
        "a1", "a10", "a2", "x.y", "x-y", "xy",
    ];
    names.sort_by(|a, b| sv_adapters::discovery::locale_compare(a, b));
    assert_eq!(names, expected);
}
