#![allow(clippy::result_large_err)]

use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use sv_app::catalog::Catalog;
use sv_domain::Fail;

enum Command {
    Progress(Value, Sender<()>),
    Resolve(Value),
    Reject,
}

struct Fixture {
    catalog: Catalog,
    jobs: Arc<Mutex<Vec<Sender<Command>>>>,
    published: Arc<Mutex<Vec<Value>>>,
    revision: Arc<AtomicU64>,
}

fn snapshot(id: &str) -> Value {
    json!({"skills": [{"id": id}], "instructions": [], "projects": [], "archives": [], "warnings": []})
}

fn wait(mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !condition() {
        assert!(Instant::now() < deadline, "condition not reached");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn fixture() -> Fixture {
    let jobs: Arc<Mutex<Vec<Sender<Command>>>> = Arc::new(Mutex::new(Vec::new()));
    let published = Arc::new(Mutex::new(Vec::new()));
    let revision = Arc::new(AtomicU64::new(0));
    let queue = jobs.clone();
    let sink = published.clone();
    let version = revision.clone();
    let catalog = Catalog::new(
        Arc::new(move |_state, progress| {
            let (sender, receiver) = channel();
            queue.lock().unwrap().push(sender);
            loop {
                match receiver.recv() {
                    Ok(Command::Progress(value, ack)) => {
                        if let Some(progress) = progress {
                            progress(value);
                        }
                        let _ = ack.send(());
                    }
                    Ok(Command::Resolve(value)) => return Ok(value),
                    _ => return Err(Fail::new("offline", 500)),
                }
            }
        }),
        Arc::new(|| json!({"projects": [{"id": "repo"}], "archives": []})),
        Arc::new(move || version.load(Ordering::SeqCst)),
        Arc::new(move |value, _| sink.lock().unwrap().push(value.clone())),
    );
    Fixture {
        catalog,
        jobs,
        published,
        revision,
    }
}

impl Fixture {
    fn jobs(&self) -> usize {
        self.jobs.lock().unwrap().len()
    }

    fn wait_for_jobs(&self, count: usize) {
        wait(|| self.jobs() >= count);
    }

    fn progress(&self, index: usize, value: Value) {
        let (ack, done) = channel();
        let sender = self.jobs.lock().unwrap()[index].clone();
        sender.send(Command::Progress(value, ack)).unwrap();
        done.recv_timeout(Duration::from_secs(10)).unwrap();
    }

    fn resolve(&self, index: usize, value: Value) {
        let sender = self.jobs.lock().unwrap()[index].clone();
        sender.send(Command::Resolve(value)).unwrap();
    }

    fn reject(&self, index: usize) {
        let sender = self.jobs.lock().unwrap()[index].clone();
        sender.send(Command::Reject).unwrap();
    }

    fn status(&self) -> String {
        self.catalog.read(None)["scan"]["status"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }

    fn ids(&self) -> Vec<String> {
        self.catalog.read(None)["skills"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap().to_string())
            .collect()
    }
}

#[test]
fn cold_catalog_responds_before_scanning_completes_publishes_partials_and_avoids_duplicate_scans() {
    let fixture = fixture();
    let first = fixture.catalog.read(None);
    assert_eq!(first["scan"]["status"], "scanning");
    assert_eq!(first["projects"][0]["id"], "repo");
    assert_eq!(first["skills"], json!([]));
    fixture.catalog.read(None);
    fixture.wait_for_jobs(1);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(fixture.jobs(), 1);
    fixture.progress(0, snapshot("personal"));
    let partial = fixture.catalog.read(None);
    assert_eq!(partial["skills"][0]["id"], "personal");
    assert_eq!(partial["scan"]["status"], "scanning");
    let revision = partial["scan"]["revision"].to_string();
    assert_eq!(fixture.catalog.read(Some(&revision))["unchanged"], true);
    fixture.resolve(0, snapshot("project"));
    wait(|| fixture.status() == "complete");
    assert_eq!(fixture.catalog.read(None)["skills"][0]["id"], "project");
    assert_eq!(fixture.published.lock().unwrap().len(), 2);
}

#[test]
fn warm_refresh_keeps_known_files_until_completion_removes_missing_records() {
    let fixture = fixture();
    fixture.catalog.read(None);
    fixture.wait_for_jobs(1);
    fixture.resolve(0, snapshot("old"));
    wait(|| fixture.status() == "complete");
    let warm = fixture.catalog.refresh();
    assert_eq!(warm["skills"][0]["id"], "old");
    fixture.wait_for_jobs(2);
    fixture.progress(1, snapshot("new"));
    assert_eq!(fixture.ids(), ["old", "new"]);
    fixture.resolve(1, snapshot("new"));
    wait(|| fixture.ids() == ["new"]);
}

#[test]
fn mutations_supersede_old_scan_results_and_errors_can_be_retried() {
    let fixture = fixture();
    fixture.catalog.read(None);
    fixture.wait_for_jobs(1);
    fixture.revision.fetch_add(1, Ordering::SeqCst);
    fixture.catalog.read(None);
    fixture.wait_for_jobs(2);
    fixture.progress(0, snapshot("stale"));
    fixture.resolve(0, snapshot("stale"));
    assert_eq!(fixture.published.lock().unwrap().len(), 0);
    fixture.reject(1);
    wait(|| fixture.status() == "error");
    assert_eq!(
        fixture.catalog.read(None)["scan"]["error"],
        "Could not finish discovery. Your current files are still available. Retry the scan."
    );
    fixture.catalog.refresh();
    fixture.wait_for_jobs(3);
    fixture.resolve(2, snapshot("current"));
    wait(|| fixture.status() == "complete");
    assert_eq!(fixture.ids(), ["current"]);
    assert_eq!(fixture.published.lock().unwrap().len(), 1);
}

#[test]
fn revision_strings_follow_javascript_number_conversion() {
    let fixture = fixture();
    let first = fixture.catalog.read(None);
    let sequence = first["scan"]["revision"].as_u64().unwrap();
    assert_eq!(
        fixture.catalog.read(Some(&format!(" {sequence} ")))["unchanged"],
        true
    );
    assert_eq!(
        fixture.catalog.read(Some(&format!("0x{sequence:x}")))["unchanged"],
        true
    );
    assert!(fixture.catalog.read(Some("abc")).get("unchanged").is_none());
    assert!(fixture.catalog.read(Some("")).get("unchanged").is_none());
    assert!(fixture.catalog.read(None).get("unchanged").is_none());
    fixture.wait_for_jobs(1);
    fixture.resolve(0, snapshot("done"));
    wait(|| fixture.status() == "complete");
}

#[test]
fn a_panicking_scan_is_reported_as_an_error_and_can_be_retried() {
    let calls = Arc::new(AtomicU64::new(0));
    let counter = calls.clone();
    let catalog = Catalog::new(
        Arc::new(move |_state, _progress| {
            if counter.fetch_add(1, Ordering::SeqCst) == 0 {
                panic!("scan failed");
            }
            Ok(snapshot("again"))
        }),
        Arc::new(|| json!({"projects": [], "archives": []})),
        Arc::new(|| 0),
        Arc::new(|_, _| {}),
    );
    catalog.read(None);
    wait(|| catalog.read(None)["scan"]["status"] == "error");
    catalog.refresh();
    wait(|| catalog.read(None)["scan"]["status"] == "complete");
    assert_eq!(catalog.read(None)["skills"][0]["id"], "again");
}
