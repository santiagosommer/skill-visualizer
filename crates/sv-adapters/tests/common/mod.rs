#![allow(dead_code)]

use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use sv_adapters::filesystem::digest;
use sv_adapters::store::{create_store, StoreOptions};
use sv_app::library::Library;
use sv_domain::{Fail, Outcome};

static COUNTER: AtomicU64 = AtomicU64::new(0);

pub struct Env {
    pub root: String,
    pub home: String,
    pub data: String,
}

impl Env {
    pub fn new(label: &str) -> Env {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "sv-{label}-{}-{}-{nanos}",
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
        Env { root, home, data }
    }

    pub fn store(&self) -> Arc<Library> {
        create_store(StoreOptions {
            home_dir: self.home.clone(),
            data_dir: self.data.clone(),
            transaction_checkpoint: None,
        })
        .expect("store")
    }

    pub fn path(&self, relative: &str) -> String {
        format!("{}/{relative}", self.home)
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub fn write(file: &str, content: impl AsRef<[u8]>) {
    if let Some(parent) = Path::new(file).parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(file, content).unwrap();
}

pub fn fixture(name: &str) -> String {
    format!("---\nname: {name}\ndescription: A skill to review code\n---\n\n# Review\nCheck the result.\n")
}

pub fn status<T: std::fmt::Debug>(result: Outcome<T>) -> Option<u16> {
    result.expect_err("expected a failure").status
}

pub fn failure<T: std::fmt::Debug>(result: Outcome<T>) -> Fail {
    result.expect_err("expected a failure")
}

pub fn names(value: &Value, key: &str) -> Vec<String> {
    value[key]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["name"].as_str().unwrap().to_string())
        .collect()
}

pub fn snapshot(root: &str) -> BTreeMap<PathBuf, Value> {
    let mut entries = BTreeMap::new();
    let mut pending = vec![PathBuf::from(root)];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let kind = entry.file_type().unwrap();
            let value = if kind.is_dir() {
                pending.push(path.clone());
                json!("directory")
            } else if kind.is_symlink() {
                json!({"link": fs::read_link(&path).unwrap()})
            } else {
                assert!(kind.is_file());
                json!({"sha256": digest(fs::read(&path).unwrap())})
            };
            entries.insert(path.strip_prefix(root).unwrap().to_path_buf(), value);
        }
    }
    entries
}
