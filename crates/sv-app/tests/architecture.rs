#![allow(clippy::result_large_err)]

use std::fs;
use std::path::{Path, PathBuf};

fn crates_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

fn dependencies(name: &str) -> Vec<String> {
    let manifest = fs::read_to_string(crates_dir().join(name).join("Cargo.toml")).unwrap();
    let mut active = false;
    let mut found = Vec::new();
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            active = line.contains("dependencies") && !line.contains("wasm32");
            continue;
        }
        if active {
            if let Some((key, _)) = line.split_once('=') {
                found.push(key.trim().to_string());
            }
        }
    }
    found
}

fn sources(directory: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(sources(&path));
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            files.push(path);
        }
    }
    files
}

const OUTER: [&str; 5] = [
    "sv-adapters",
    "skill-visualizer",
    "sv-web",
    "sv-desktop",
    "xtask",
];
const PLATFORM: [&str; 8] = [
    "libc",
    "getrandom",
    "web-sys",
    "js-sys",
    "wasm-bindgen",
    "wasm-bindgen-futures",
    "tokio",
    "reqwest",
];
const FORBIDDEN_PATHS: [&str; 4] = ["std::fs", "std::net", "std::process", "std::env"];

fn grouped_imports(source: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = source;
    while let Some(index) = rest.find("std::{") {
        let tail = &rest[index + 6..];
        let end = tail.find('}').unwrap_or(tail.len());
        found.extend(
            tail[..end]
                .split(|character: char| !(character.is_alphanumeric() || character == '_'))
                .filter(|word| !word.is_empty())
                .map(str::to_string),
        );
        rest = &tail[end..];
    }
    found
}

fn assert_pure(name: &str) {
    for file in sources(&crates_dir().join(name).join("src")) {
        let source = fs::read_to_string(&file).unwrap();
        for forbidden in FORBIDDEN_PATHS {
            assert!(
                !source.contains(forbidden),
                "{} uses {forbidden}; inject effects through a port",
                file.display()
            );
        }
        for word in grouped_imports(&source) {
            assert!(
                !["fs", "net", "process", "env"].contains(&word.as_str()),
                "{} imports std::{word}; inject effects through a port",
                file.display()
            );
        }
        assert!(
            !source.contains("libc::") && !source.contains("extern crate"),
            "{} reaches the platform directly",
            file.display()
        );
    }
}

fn assert_without(name: &str, forbidden: &[&[&str]]) {
    let found = dependencies(name);
    for group in forbidden {
        for dependency in *group {
            assert!(
                !found.iter().any(|value| value == dependency),
                "{name} must not depend on {dependency}"
            );
        }
    }
}

#[test]
fn domain_depends_on_nothing_outward_and_has_no_platform_effects() {
    assert_without("sv-domain", &[&OUTER, &PLATFORM, &["sv-app", "sv-view"]]);
    assert_pure("sv-domain");
}

#[test]
fn application_depends_only_inward_and_has_no_platform_effects() {
    assert_without("sv-app", &[&OUTER, &PLATFORM, &["sv-view"]]);
    assert!(dependencies("sv-app")
        .iter()
        .any(|value| value == "sv-domain"));
    assert_pure("sv-app");
}

#[test]
fn view_logic_stays_free_of_adapters_and_platform_effects() {
    assert_without("sv-view", &[&OUTER, &PLATFORM, &["sv-app"]]);
    assert_pure("sv-view");
}

#[test]
fn adapters_and_web_follow_the_documented_directions() {
    assert_without(
        "sv-adapters",
        &[&[
            "skill-visualizer",
            "sv-web",
            "sv-desktop",
            "xtask",
            "sv-view",
        ]],
    );
    assert_without(
        "sv-web",
        &[&["sv-adapters", "skill-visualizer", "sv-desktop", "libc"]],
    );
    let composition = dependencies("skill-visualizer");
    assert!(composition.iter().any(|value| value == "sv-adapters"));
}
