#![allow(clippy::result_large_err)]

mod common;

use common::{write, Env};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{symlink, MetadataExt};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use sv_adapters::discovery::create_discovery;
use sv_adapters::filesystem::identifier;
use sv_adapters::local_data::create_local_data;
use sv_adapters::source_roots::source_roots;
use sv_adapters::workspace::create_workspace;
use sv_app::api::LibraryApi;
use sv_app::library::{Library, LibraryPorts};
use sv_domain::Outcome;

fn same(left: &Value, right: &Value, label: &str) {
    let left = serde_json::to_string(left).unwrap();
    let right = serde_json::to_string(right).unwrap();
    if left != right {
        let at = left
            .chars()
            .zip(right.chars())
            .take_while(|(a, b)| a == b)
            .count();
        let window = |text: &str| {
            text.chars()
                .skip(at.saturating_sub(80))
                .take(200)
                .collect::<String>()
        };
        panic!(
            "{label} differs at {at}\n actual: {}\nexpected: {}",
            window(&left),
            window(&right)
        );
    }
}

fn golden() -> Value {
    serde_json::from_str(include_str!("fixtures/golden.json")).unwrap()
}

struct Paths {
    home: String,
    data: String,
}

impl Paths {
    fn id(&self, relative: &str) -> String {
        identifier(format!("{}/{relative}", self.home))
    }

    fn text(&self, input: &str) -> String {
        let mut output = String::new();
        let mut rest = input;
        while let Some(start) = rest.find('{') {
            output.push_str(&rest[..start]);
            let tail = &rest[start..];
            let Some(end) = tail.find('}') else {
                output.push_str(tail);
                rest = "";
                break;
            };
            let token = &tail[1..end];
            let replaced = if token == "HOME" {
                Some(self.home.clone())
            } else if token == "DATA" {
                Some(self.data.clone())
            } else if let Some(relative) = token.strip_prefix("ID:") {
                Some(self.id(relative))
            } else if let Some(pair) = token.strip_prefix("HIST:") {
                pair.split_once('|')
                    .map(|(relative, file)| identifier(format!("{}\0{file}", self.id(relative))))
            } else {
                None
            };
            match replaced {
                Some(value) => {
                    output.push_str(&value);
                    rest = &tail[end + 1..];
                }
                None => {
                    output.push('{');
                    rest = &tail[1..];
                }
            }
        }
        output.push_str(rest);
        output
    }

    fn value(&self, input: &Value) -> Value {
        match input {
            Value::String(text) => Value::String(self.text(text)),
            Value::Array(list) => Value::Array(list.iter().map(|item| self.value(item)).collect()),
            Value::Object(map) => Value::Object(
                map.iter()
                    .map(|(key, value)| (self.text(key), self.value(value)))
                    .collect::<Map<String, Value>>(),
            ),
            other => other.clone(),
        }
    }
}

fn resolve(paths: &Paths, results: &[Value], input: &Value) -> Value {
    match input {
        Value::Object(map) if map.len() == 1 && map.contains_key("$result") => {
            let reference = map["$result"].as_array().unwrap();
            let mut current = &results[reference[0].as_u64().unwrap() as usize]["ok"];
            for key in &reference[1..] {
                current = &current[key.as_str().unwrap()];
            }
            current.clone()
        }
        Value::Object(map) if map.len() == 1 && map.contains_key("$concat") => Value::String(
            map["$concat"]
                .as_array()
                .unwrap()
                .iter()
                .map(|part| match part {
                    Value::String(text) => paths.text(text),
                    other => resolve(paths, results, other)
                        .as_str()
                        .unwrap_or("")
                        .to_string(),
                })
                .collect(),
        ),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, value)| (key.clone(), resolve(paths, results, value)))
                .collect(),
        ),
        Value::Array(list) => Value::Array(
            list.iter()
                .map(|item| resolve(paths, results, item))
                .collect(),
        ),
        Value::String(text) => Value::String(paths.text(text)),
        other => other.clone(),
    }
}

fn call(library: &Library, method: &str, args: &[Value]) -> Outcome<Value> {
    let text = |index: usize| args[index].as_str().unwrap_or_default();
    match method {
        "createSkill" => library.create_skill(&args[0]),
        "addProject" => library.add_project(&args[0]),
        "metadata" => library.metadata(&args[0]),
        "saveFile" => library.save_file(&args[0]),
        "restoreFile" => library.restore_file(&args[0]),
        "copySkill" => library.copy_skill(&args[0]),
        "retireSkill" => library.retire_skill(&args[0]),
        "restoreSkill" => library.restore_skill(&args[0]),
        "createInstruction" => library.create_instruction(&args[0]),
        "readFile" => library.read_file(Some(text(0)), text(1)),
        "history" => library.history(Some(text(0)), text(1)),
        "readPluginFile" => library.read_plugin_file(Some(text(0)), text(1)),
        "detail" => library.detail(Some(text(0))),
        "pluginFiles" => library.plugin_files(Some(text(0))),
        "overview" => library.overview(),
        other => panic!("unknown method {other}"),
    }
}

fn outcome(result: Outcome<Value>) -> Value {
    match result {
        Ok(value) => json!({"ok": value}),
        Err(error) => {
            let mut map = Map::new();
            map.insert("message".into(), json!(error.message));
            if let Some(status) = error.status {
                map.insert("status".into(), json!(status));
            }
            if let Some(code) = error.code {
                map.insert("code".into(), json!(code));
            }
            if let Some(current) = error.current {
                map.insert("current".into(), current);
            }
            json!({"error": map})
        }
    }
}

fn tree(base: &str, label: &str, output: &mut BTreeMap<String, Value>) {
    fn walk(directory: &str, prefix: &str, label: &str, output: &mut BTreeMap<String, Value>) {
        for entry in fs::read_dir(directory).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            let relative = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            let full = format!("{directory}/{name}");
            let kind = entry.file_type().unwrap();
            let key = format!("{label}:{relative}");
            if kind.is_symlink() {
                let target = fs::read_link(&full).unwrap().to_str().unwrap().to_string();
                output.insert(key, json!({"link": target}));
            } else if kind.is_dir() {
                output.insert(key, json!({"dir": true}));
                walk(&full, &relative, label, output);
            } else {
                output.insert(key, json!({"text": fs::read_to_string(&full).unwrap()}));
            }
        }
    }
    walk(base, "", label, output);
}

fn strip_modes(value: &Value) -> BTreeMap<String, Value> {
    value
        .as_object()
        .unwrap()
        .iter()
        .map(|(key, entry)| {
            let mut entry = entry.clone();
            if let Some(map) = entry.as_object_mut() {
                map.shift_remove("mode");
            }
            (key.clone(), entry)
        })
        .collect()
}

fn lay_out_files(env: &Env, golden: &Value) {
    for (relative, content) in golden["initialFiles"].as_object().unwrap() {
        write(&env.path(relative), content.as_str().unwrap());
    }
}

#[test]
fn identifiers_match_node_vectors() {
    for vector in golden()["vectors"].as_array().unwrap() {
        assert_eq!(
            identifier(vector["input"].as_str().unwrap()),
            vector["identifier"].as_str().unwrap()
        );
    }
}

#[test]
fn rust_reproduces_node_ids_versions_state_history_and_file_layout() {
    let golden = golden();
    let env = Env::new("golden");
    let paths = Paths {
        home: env.home.clone(),
        data: env.data.clone(),
    };
    lay_out_files(&env, &golden);
    fs::create_dir_all(&env.data).unwrap();
    let roots = source_roots(&env.home);
    let counter = Arc::new(AtomicU64::new(0));
    let ids = counter.clone();
    let library = Library::new(LibraryPorts {
        discovery: Arc::new(create_discovery(&env.home, &env.data, roots.clone(), None)),
        workspace: Arc::new(create_workspace(&env.home, &env.data, roots)),
        local_data: Arc::new(create_local_data(&env.data)),
        personal_library: None,
        new_id: Arc::new(move || format!("id-{}", ids.fetch_add(1, Ordering::SeqCst) + 1)),
        now: Arc::new(|| "2026-01-01T00:00:00.000Z".into()),
    })
    .unwrap();
    let mut results: Vec<Value> = Vec::new();
    let expected_results = paths.value(&golden["results"]);
    for (index, step) in golden["steps"].as_array().unwrap().iter().enumerate() {
        if step["op"] == "write" {
            write(
                &env.path(step["path"].as_str().unwrap()),
                step["content"].as_str().unwrap(),
            );
            results.push(json!({"ok": null}));
            continue;
        }
        let args: Vec<Value> = step["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|arg| resolve(&paths, &results, arg))
            .collect();
        let result = outcome(call(&library, step["method"].as_str().unwrap(), &args));
        same(
            &result,
            &expected_results[index],
            &format!("step {index} {}", step["method"]),
        );
        results.push(result);
    }
    let mut actual = BTreeMap::new();
    tree(&env.home, "home", &mut actual);
    tree(&env.data, "data", &mut actual);
    let expected = strip_modes(&paths.value(&golden["finalTree"]));
    assert_eq!(
        actual.keys().collect::<Vec<_>>(),
        expected.keys().collect::<Vec<_>>()
    );
    for (key, value) in &expected {
        same(&actual[key], value, key);
    }
    for entry in fs::read_dir(format!("{}/history", env.data)).unwrap() {
        let mode = entry.unwrap().metadata().unwrap().mode() & 0o777;
        assert_eq!(mode & 0o077, 0);
    }
    let state = fs::metadata(format!("{}/state.json", env.data)).unwrap();
    assert_eq!(state.mode() & 0o077, 0);
    assert!(!fs::read_to_string(format!("{}/state.json", env.data))
        .unwrap()
        .ends_with('\n'));
}

fn materialize(env: &Env, paths: &Paths, golden: &Value) {
    fs::create_dir_all(&env.data).unwrap();
    let tree = paths.value(&golden["finalTree"]);
    let mut entries: Vec<(&String, &Value)> = tree.as_object().unwrap().iter().collect();
    entries.sort_by_key(|(key, _)| key.len());
    for (key, entry) in entries {
        let (label, relative) = key.split_once(':').unwrap();
        let base = if label == "home" {
            &env.home
        } else {
            &env.data
        };
        let full = format!("{base}/{relative}");
        if entry.get("dir").is_some() {
            fs::create_dir_all(&full).unwrap();
        } else if let Some(target) = entry.get("link") {
            symlink(target.as_str().unwrap(), &full).unwrap();
        } else {
            write(&full, entry["text"].as_str().unwrap());
        }
    }
}

#[test]
fn rust_reads_a_node_written_installation_in_place() {
    let golden = golden();
    let env = Env::new("golden-read");
    let paths = Paths {
        home: env.home.clone(),
        data: env.data.clone(),
    };
    materialize(&env, &paths, &golden);
    let store = env.store();
    let expected =
        paths.value(&golden["results"][golden["results"].as_array().unwrap().len() - 1]["ok"]);
    let actual = store.overview().unwrap();
    same(&actual, &expected, "overview");
    let alpha = paths.id(".agents/skills/alpha/SKILL.md");
    let history = store.history(Some(&alpha), "SKILL.md").unwrap();
    let stored = paths.value(&golden["finalTree"]);
    let stored = stored["data:history/{HIST:.agents/skills/alpha/SKILL.md|SKILL.md}.json"].clone();
    let key = format!(
        "data:history/{}.json",
        identifier(format!("{alpha}\0SKILL.md"))
    );
    let file = paths.value(&golden["finalTree"])[&key]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(stored.is_null());
    let expected_history = json!({"revisions": serde_json::from_str::<Value>(&file).unwrap()});
    assert_eq!(history, expected_history);
    assert_eq!(history["revisions"].as_array().unwrap().len(), 3);
    let current = store.read_file(Some(&alpha), "SKILL.md").unwrap();
    let revision = history["revisions"][1]["id"].clone();
    let restored = store
        .restore_file(&json!({"id": alpha, "file": "SKILL.md", "revision": revision, "version": current["version"]}))
        .unwrap();
    assert_eq!(restored["content"], history["revisions"][1]["content"]);
    let after = store.history(Some(&alpha), "SKILL.md").unwrap();
    assert_eq!(after["revisions"].as_array().unwrap().len(), 4);
    assert_eq!(after["revisions"][1], history["revisions"][0]);
    assert_eq!(after["revisions"][0]["content"], current["content"]);
    let restored_archive = store.restore_skill(&json!({"archiveId": "id-4"})).unwrap();
    assert_eq!(
        restored_archive["id"],
        paths.id(".codex/skills/beta/SKILL.md")
    );
    assert!(fs::metadata(env.path(".codex/skills/beta/SKILL.md")).is_ok());
}
