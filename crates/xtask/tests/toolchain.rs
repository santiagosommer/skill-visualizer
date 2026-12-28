use std::process::Command;

#[test]
fn the_build_uses_the_pinned_release_compiler() {
    let config = include_str!("../../../rust-toolchain.toml");
    let channel = config
        .lines()
        .filter_map(|line| line.split_once('='))
        .find(|(key, _)| key.trim() == "channel")
        .unwrap()
        .1
        .trim()
        .trim_matches('"');
    let parts: Vec<_> = channel.split('.').collect();
    assert!(
        parts.len() == 3
            && parts
                .iter()
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())),
        "expected a pinned major.minor.patch release, got {channel}"
    );
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let output = Command::new(rustc).arg("-V").output().unwrap();
    assert!(output.status.success());
    let version = std::str::from_utf8(&output.stdout).unwrap();
    assert_eq!(
        version.split_whitespace().nth(1),
        Some(channel),
        "{version}"
    );
}
