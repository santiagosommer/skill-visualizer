#![allow(clippy::result_large_err)]
#![allow(dead_code)]

use serde_json::{json, Value};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use sv_adapters::store::{create_store, StoreOptions};
use sv_adapters::transactions::Checkpoint;
use sv_app::api::LibraryApi;
use sv_app::library::Library;
use sv_domain::Outcome;

static COUNTER: AtomicU64 = AtomicU64::new(0);

pub const FIXTURE_SKILL: &str =
    "---\nname: fixture\ndescription: Review changes.\n---\n\nRead the diff.";

pub struct Env {
    pub root: String,
    pub home: String,
    pub data: String,
    keep: bool,
}

impl Env {
    pub fn new(label: &str) -> Env {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "sv-personal-{label}-{}-{}-{nanos}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&base).unwrap();
        let root = fs::canonicalize(&base)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        let home = format!("{root}/home");
        let data = format!("{root}/data");
        fs::create_dir(&home).unwrap();
        Env {
            root,
            home,
            data,
            keep: false,
        }
    }

    pub fn with_checkpoint(&self, checkpoint: Option<Checkpoint>) -> Arc<Library> {
        create_store(StoreOptions {
            home_dir: self.home.clone(),
            data_dir: self.data.clone(),
            transaction_checkpoint: checkpoint,
        })
        .expect("store")
    }

    pub fn store(&self) -> Arc<Library> {
        self.with_checkpoint(None)
    }

    pub fn location(&self, relative: &str) -> String {
        format!("{}/{relative}", self.home)
    }

    pub fn retain(&mut self) {
        self.keep = true;
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        if !self.keep {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

pub struct Fixture {
    pub env: Env,
    pub store: Arc<Library>,
}

impl Fixture {
    pub fn location(&self, relative: &str) -> String {
        self.env.location(relative)
    }
}

pub fn fixture(label: &str, configured: bool) -> Fixture {
    let env = Env::new(label);
    let store = env.store();
    if configured {
        reviewed(
            &store,
            json!({ "action": "create", "path": "~/dotfiles/work/agents" }),
            default_rows,
        )
        .expect("create library");
    }
    Fixture { env, store }
}

pub fn default_rows(row: &Value) -> bool {
    row["enabled"] == json!(true) && row["checked"] != json!(false)
}

pub fn enabled_rows(row: &Value) -> bool {
    row["enabled"] == json!(true)
}

pub fn ids(review: &Value, included: impl Fn(&Value) -> bool) -> Vec<Value> {
    review["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| included(row))
        .map(|row| row["id"].clone())
        .collect()
}

pub fn reviewed(
    store: &Arc<Library>,
    input: Value,
    included: impl Fn(&Value) -> bool,
) -> Outcome<Value> {
    let review = store.review_library(&input)?;
    store.apply_library(&json!({ "token": review["token"], "rows": ids(&review, included) }))
}

pub fn payload(name: &str) -> Value {
    json!({ "name": name, "description": "Review changes.", "body": "Read the complete diff." })
}

pub fn explicit(clients: &[&str]) -> Value {
    json!({ "mode": "explicit", "clients": clients })
}

pub fn claude() -> Value {
    json!({ "action": "connect", "client": "claude" })
}

pub fn codex() -> Value {
    json!({
        "action": "connect",
        "client": "codex",
        "evidence": { "surface": "cli", "version": "1.2.3", "status": "confirmed" }
    })
}

pub fn kiro() -> Value {
    json!({
        "action": "connect",
        "client": "kiro",
        "evidence": { "surface": "ide", "version": "2.1", "status": "trial" }
    })
}

pub fn with(base: Value, key: &str, value: Value) -> Value {
    let mut next = base;
    next[key] = value;
    next
}

pub fn put(file: &str, text: &str) {
    if let Some(parent) = Path::new(file).parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(file, text).unwrap();
}

pub fn missing(file: &str) {
    match fs::symlink_metadata(file) {
        Err(error) => assert_eq!(error.kind(), std::io::ErrorKind::NotFound, "{file}"),
        Ok(_) => panic!("{file} exists"),
    }
}

pub fn is_dir(file: &str) -> bool {
    fs::symlink_metadata(file).is_ok_and(|stat| stat.is_dir())
}

pub fn is_link(file: &str) -> bool {
    fs::symlink_metadata(file).is_ok_and(|stat| stat.file_type().is_symlink())
}

pub fn readlink(file: &str) -> String {
    fs::read_link(file).unwrap().to_str().unwrap().to_string()
}

pub fn link(target: &str, file: &str) {
    if let Some(parent) = Path::new(file).parent() {
        fs::create_dir_all(parent).unwrap();
    }
    symlink(target, file).unwrap();
}

pub fn read(file: &str) -> String {
    fs::read_to_string(file).unwrap()
}

pub fn review_status(settings: &Value, id: &str, client: &str) -> String {
    settings["skills"]
        .as_array()
        .unwrap()
        .iter()
        .find(|skill| skill["id"] == id)
        .unwrap()["links"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["client"] == client)
        .unwrap()["status"]
        .as_str()
        .unwrap()
        .to_string()
}

pub fn id_of(value: &Value) -> String {
    value["id"].as_str().unwrap().to_string()
}

pub fn sorted_names(directory: &str) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(directory)
        .unwrap()
        .map(|item| item.unwrap().file_name().to_str().unwrap().to_string())
        .collect();
    names.sort();
    names
}
