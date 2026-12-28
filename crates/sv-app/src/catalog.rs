#![allow(clippy::result_large_err)]

use crate::ports::Progress;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex, MutexGuard};
use sv_domain::Outcome;

pub type ScanFn = Arc<dyn Fn(&Value, Option<Progress>) -> Outcome<Value> + Send + Sync>;
pub type StateFn = Arc<dyn Fn() -> Value + Send + Sync>;
pub type VersionFn = Arc<dyn Fn() -> u64 + Send + Sync>;
pub type PublishFn = Arc<dyn Fn(&Value, bool) + Send + Sync>;

const SCAN_ERROR: &str =
    "Could not finish discovery. Your current files are still available. Retry the scan.";

pub fn combine(previous: &Value, next: &Value, key: &str) -> Value {
    let mut order: Vec<Value> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for list in [previous.get(key), next.get(key)] {
        for item in list.and_then(Value::as_array).into_iter().flatten() {
            let id = item
                .get("id")
                .map_or_else(|| "\u{0}undefined".to_string(), |value| value.to_string());
            match index.get(&id) {
                Some(position) => order[*position] = item.clone(),
                None => {
                    index.insert(id, order.len());
                    order.push(item.clone());
                }
            }
        }
    }
    Value::Array(order)
}

pub fn merged(previous: &Value, partial: &Value) -> Value {
    let mut result = partial.as_object().cloned().unwrap_or_default();
    result.insert("skills".into(), combine(previous, partial, "skills"));
    result.insert(
        "instructions".into(),
        combine(previous, partial, "instructions"),
    );
    Value::Object(result)
}

pub fn public_archives(state: &Value) -> Value {
    let archives = state
        .get("archives")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .map(|archive| match archive.as_object() {
                    Some(map) => Value::Object(
                        map.iter()
                            .filter(|(key, _)| {
                                !["directory", "aliases", "entry", "previousClients"]
                                    .contains(&key.as_str())
                            })
                            .map(|(key, value)| (key.clone(), value.clone()))
                            .collect::<Map<String, Value>>(),
                    ),
                    None => archive.clone(),
                })
                .collect()
        })
        .unwrap_or_default();
    Value::Array(archives)
}

pub fn js_number(text: &str) -> f64 {
    let trimmed = sv_domain::skills::js_trim(text);
    if trimmed.is_empty() {
        return 0.0;
    }
    let lower = trimmed.to_ascii_lowercase();
    for (prefix, radix) in [("0x", 16), ("0o", 8), ("0b", 2)] {
        if let Some(digits) = lower.strip_prefix(prefix) {
            return u128::from_str_radix(digits, radix).map_or(f64::NAN, |value| value as f64);
        }
    }
    match trimmed {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    if !trimmed
        .chars()
        .all(|character| character.is_ascii_digit() || ".eE+-".contains(character))
    {
        return f64::NAN;
    }
    trimmed.parse::<f64>().unwrap_or(f64::NAN)
}

struct Data {
    sequence: u64,
    generation: u64,
    observed_version: u64,
    active: bool,
    status: &'static str,
    error: Option<&'static str>,
    snapshot: Value,
}

struct Inner {
    scan: ScanFn,
    state: StateFn,
    version: VersionFn,
    publish: PublishFn,
    data: Mutex<Data>,
}

#[derive(Clone)]
pub struct Catalog {
    inner: Arc<Inner>,
}

fn empty(inner: &Inner) -> Value {
    let state = (inner.state)();
    json!({
        "skills": [],
        "instructions": [],
        "projects": state.get("projects").cloned().unwrap_or(Value::Null),
        "archives": public_archives(&state),
        "warnings": []
    })
}

fn lock(inner: &Inner) -> MutexGuard<'_, Data> {
    inner.data.lock().unwrap_or_else(|error| error.into_inner())
}

fn start(inner: &Arc<Inner>, data: &mut Data) {
    let state = (inner.state)();
    if let Some(snapshot) = data.snapshot.as_object_mut() {
        snapshot.insert(
            "projects".into(),
            state.get("projects").cloned().unwrap_or(Value::Null),
        );
        snapshot.insert("archives".into(), public_archives(&state));
    }
    data.generation += 1;
    let job = data.generation;
    let started = (inner.version)();
    data.observed_version = started;
    data.active = true;
    data.status = "scanning";
    data.error = None;
    data.sequence += 1;
    let worker = Arc::clone(inner);
    std::thread::spawn(move || run(&worker, job, started));
}

fn run(inner: &Inner, job: u64, started: u64) {
    let valid = |data: &Data| data.generation == job && (inner.version)() == started;
    let state = (inner.state)();
    let progress = |partial: Value| {
        let mut data = lock(inner);
        if !valid(&data) {
            return;
        }
        data.snapshot = merged(&data.snapshot, &partial);
        (inner.publish)(&data.snapshot, false);
        data.sequence += 1;
    };
    let outcome = catch_unwind(AssertUnwindSafe(|| (inner.scan)(&state, Some(&progress))));
    let mut data = lock(inner);
    match outcome {
        Ok(Ok(result)) => {
            if valid(&data) {
                data.snapshot = result;
                (inner.publish)(&data.snapshot, true);
                data.status = "complete";
            }
        }
        _ => {
            if valid(&data) {
                data.status = "error";
                data.error = Some(SCAN_ERROR);
            }
        }
    }
    if data.generation == job {
        data.active = false;
        data.sequence += 1;
    }
}

impl Catalog {
    pub fn new(scan: ScanFn, state: StateFn, version: VersionFn, publish: PublishFn) -> Catalog {
        let observed_version = version();
        let inner = Inner {
            scan,
            state,
            version,
            publish,
            data: Mutex::new(Data {
                sequence: 0,
                generation: 0,
                observed_version,
                active: false,
                status: "idle",
                error: None,
                snapshot: Value::Null,
            }),
        };
        let snapshot = empty(&inner);
        lock(&inner).snapshot = snapshot;
        Catalog {
            inner: Arc::new(inner),
        }
    }

    fn read_locked(&self, data: &mut Data, revision: Option<&str>) -> Value {
        if data.observed_version != (self.inner.version)() {
            data.generation += 1;
            data.active = false;
            data.status = "idle";
            data.snapshot = empty(&self.inner);
            data.sequence += 1;
        }
        if data.status == "idle" {
            start(&self.inner, data);
        }
        let scan = json!({
            "status": data.status,
            "revision": data.sequence,
            "error": data.error
        });
        let unchanged = revision.is_some_and(|text| js_number(text) == data.sequence as f64);
        if unchanged {
            return json!({"unchanged": true, "scan": scan});
        }
        let mut result = data.snapshot.as_object().cloned().unwrap_or_default();
        result.insert("scan".into(), scan);
        Value::Object(result)
    }

    pub fn read(&self, revision: Option<&str>) -> Value {
        let mut data = lock(&self.inner);
        self.read_locked(&mut data, revision)
    }

    pub fn refresh(&self) -> Value {
        let mut data = lock(&self.inner);
        if data.observed_version == (self.inner.version)() && !data.active {
            start(&self.inner, &mut data);
        }
        self.read_locked(&mut data, None)
    }
}
