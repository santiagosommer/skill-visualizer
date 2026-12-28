use std::fs;
use std::path::Path;
use std::process::{Child, Command};
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime};

use crate::shell::{root, run, Outcome};

fn scan(path: &Path, newest: &mut SystemTime, count: &mut usize) {
    let Ok(entries) = fs::read_dir(path) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') || name == "target" {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_dir() {
            scan(&entry.path(), newest, count);
        } else {
            *count += 1;
            if let Ok(modified) = meta.modified() {
                *newest = (*newest).max(modified);
            }
        }
    }
}

fn snapshot(base: &Path) -> (SystemTime, usize) {
    let mut newest = SystemTime::UNIX_EPOCH;
    let mut count = 0;
    for directory in ["crates", "public"] {
        scan(&base.join(directory), &mut newest, &mut count);
    }
    for file in ["Cargo.toml", "Cargo.lock"] {
        if let Ok(modified) = fs::metadata(base.join(file)).and_then(|meta| meta.modified()) {
            newest = newest.max(modified);
            count += 1;
        }
    }
    (newest, count)
}

fn stop(child: &mut Child) {
    let _ = Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status();
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn build(base: &Path) -> Outcome<()> {
    run(
        "cargo",
        &["build", "--release", "-p", "skill-visualizer"],
        base,
    )
}

fn start(base: &Path) -> Option<Child> {
    if let Err(message) = build(base) {
        eprintln!("{message}\nWaiting for changes.");
        return None;
    }
    Command::new("cargo")
        .args(["run", "--release", "-p", "skill-visualizer"])
        .current_dir(base)
        .spawn()
        .map_err(|error| eprintln!("The server could not start: {error}"))
        .ok()
}

pub fn watch() -> Outcome<()> {
    let base = root()?;
    let mut seen = snapshot(&base);
    let mut child = start(&base);
    loop {
        sleep(Duration::from_millis(500));
        let now = snapshot(&base);
        if now == seen {
            continue;
        }
        sleep(Duration::from_millis(300));
        seen = snapshot(&base);
        if let Some(mut running) = child.take() {
            stop(&mut running);
        }
        eprintln!("Sources changed. Restarting.");
        child = start(&base);
    }
}
