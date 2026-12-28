#![allow(clippy::result_large_err)]
mod personal_support;

use personal_support::*;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::Path;
use sv_adapters::transactions::{entry, folder_version};
use sv_app::api::LibraryApi;

fn fixture_path(scenario: &str, file: &str) -> String {
    format!(
        "{}/tests/fixtures/personal/{scenario}/{file}",
        env!("CARGO_MANIFEST_DIR")
    )
}

fn load(scenario: &str, file: &str, env: &Env) -> Value {
    let text = fs::read_to_string(fixture_path(scenario, file)).unwrap();
    serde_json::from_str(&fill(&text, env)).unwrap()
}

fn fill(text: &str, env: &Env) -> String {
    text.replace("{{HOME}}", &env.home)
        .replace("{{DATA}}", &env.data)
}

fn materialize(tree: &[Value]) {
    for item in tree {
        let path = item["path"].as_str().unwrap();
        if path.contains("/data/") || path.ends_with("/data") {
            continue;
        }
        let mode = item["mode"].as_u64().unwrap() as u32;
        match item["type"].as_str().unwrap() {
            "dir" => {
                fs::DirBuilder::new().mode(0o700).create(path).unwrap();
                fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
            }
            "link" => std::os::unix::fs::symlink(item["target"].as_str().unwrap(), path).unwrap(),
            _ => {
                if let Some(first) = item.get("hardlink").and_then(Value::as_str) {
                    fs::hard_link(first, path).unwrap();
                } else {
                    fs::write(path, item["content"].as_str().unwrap()).unwrap();
                    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
                }
            }
        }
    }
}

fn resolve_entries(value: &Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.iter().map(resolve_entries).collect()),
        Value::Object(map) => {
            if let Some(Value::String(path)) = map.get("$folderVersion") {
                return json!(folder_version(path).unwrap());
            }
            if let Some(Value::String(path)) = map.get("$entry") {
                return entry(path)
                    .unwrap()
                    .unwrap_or_else(|| panic!("fixture path is missing: {path}"));
            }
            Value::Object(
                map.iter()
                    .map(|(key, item)| (key.clone(), resolve_entries(item)))
                    .collect(),
            )
        }
        other => other.clone(),
    }
}

fn dead_pid() -> u32 {
    let mut child = std::process::Command::new("true").spawn().unwrap();
    let pid = child.id();
    child.wait().unwrap();
    pid
}

fn snapshot(home: &str) -> BTreeMap<String, Value> {
    let mut list = BTreeMap::new();
    let mut inodes: BTreeMap<(u64, u64), String> = BTreeMap::new();
    fn visit(
        directory: &str,
        list: &mut BTreeMap<String, Value>,
        inodes: &mut BTreeMap<(u64, u64), String>,
    ) {
        let mut names: Vec<String> = fs::read_dir(directory)
            .unwrap()
            .map(|item| item.unwrap().file_name().to_str().unwrap().to_string())
            .collect();
        names.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        for name in names {
            let path = format!("{directory}/{name}");
            let stat = fs::symlink_metadata(&path).unwrap();
            let mode = stat.mode() & 0o7777;
            let mut item = Map::new();
            item.insert("path".into(), json!(path));
            if stat.file_type().is_symlink() {
                item.insert("type".into(), json!("link"));
                item.insert(
                    "target".into(),
                    json!(fs::read_link(&path).unwrap().to_str().unwrap()),
                );
            } else if stat.is_dir() {
                item.insert("type".into(), json!("dir"));
                item.insert("mode".into(), json!(mode));
            } else {
                item.insert("type".into(), json!("file"));
                item.insert("mode".into(), json!(mode));
                match inodes.get(&(stat.dev(), stat.ino())) {
                    Some(first) => {
                        item.insert("hardlink".into(), json!(first));
                    }
                    None => {
                        inodes.insert((stat.dev(), stat.ino()), path.clone());
                        item.insert("content".into(), json!(fs::read_to_string(&path).unwrap()));
                    }
                }
            }
            list.insert(path.clone(), Value::Object(item));
            if stat.is_dir() {
                visit(&path, list, inodes);
            }
        }
    }
    visit(home, &mut list, &mut inodes);
    list
}

fn expected_tree(expect: &Value) -> BTreeMap<String, Value> {
    expect["home"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            let mut item = item.clone();
            if item["type"] == "link" {
                item.as_object_mut().unwrap().remove("mode");
            }
            (item["path"].as_str().unwrap().to_string(), item)
        })
        .collect()
}

fn recover_scenario(scenario: &str) {
    let env = Env::new(&format!("node-{scenario}"));
    fs::DirBuilder::new().mode(0o700).create(&env.data).unwrap();
    let tree = load(scenario, "tree.json", &env);
    materialize(tree.as_array().unwrap());
    let journal = resolve_entries(&load(scenario, "journal.json", &env));
    let state = resolve_entries(&load(scenario, "state.json", &env));
    let expect = load(scenario, "expect.json", &env);
    fs::write(
        format!("{}/library-operation.json", env.data),
        serde_json::to_string(&journal).unwrap(),
    )
    .unwrap();
    fs::write(
        format!("{}/state.json", env.data),
        serde_json::to_string_pretty(&state).unwrap(),
    )
    .unwrap();
    if expect["lock"] == json!(true) {
        fs::write(
            format!("{}/library-operation.lock", env.data),
            dead_pid().to_string(),
        )
        .unwrap();
    }
    assert_eq!(
        state["libraryOperation"] == journal["id"],
        expect["committed"].as_bool().unwrap()
    );
    let store = env.store();
    let settings = store.library_settings().unwrap();
    assert_eq!(settings["recovery"], expect["recovery"]);
    assert_eq!(settings["root"], expect["root"]);
    missing(&format!("{}/library-operation.json", env.data));
    missing(&format!("{}/library-operation.lock", env.data));
    let mut actual = snapshot(&env.home);
    for item in actual.values_mut() {
        if item["type"] == "link" {
            item.as_object_mut().unwrap().remove("mode");
        }
    }
    let wanted = expected_tree(&expect);
    assert_eq!(
        actual.keys().collect::<Vec<_>>(),
        wanted.keys().collect::<Vec<_>>()
    );
    for (path, item) in &wanted {
        assert_eq!(&actual[path], item, "{path}");
    }
    let mut data: Vec<String> = sorted_names(&env.data);
    data.retain(|name| !Path::new(name).starts_with("history"));
    let wanted_data: Vec<String> = expect["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            item["path"]
                .as_str()
                .unwrap()
                .trim_start_matches(&format!("{}/", env.data))
                .to_string()
        })
        .collect();
    assert_eq!(data, wanted_data);
}

#[test]
fn node_journal_relocate_move_recovers_like_node() {
    recover_scenario("relocate-move");
}

#[test]
fn node_journal_relocate_manifest_recovers_like_node() {
    recover_scenario("relocate-manifest");
}

#[test]
fn node_journal_relocate_link_recovers_like_node() {
    recover_scenario("relocate-link");
}

#[test]
fn node_journal_relocate_commit_recovers_like_node() {
    recover_scenario("relocate-commit");
}

#[test]
fn node_journal_interrupted_inverse_link_recovers_like_node() {
    recover_scenario("relocate-inverse-unlink");
}

#[test]
fn node_journal_import_second_move_recovers_like_node() {
    recover_scenario("import-second-move");
}

#[test]
fn node_journal_import_commit_recovers_like_node() {
    recover_scenario("import-commit");
}

#[test]
fn node_journal_install_placed_recovers_like_node() {
    recover_scenario("install-placed");
}

#[test]
fn node_journal_install_linked_recovers_like_node() {
    recover_scenario("install-linked");
}

#[test]
fn node_journal_install_commit_recovers_like_node() {
    recover_scenario("install-commit");
}
