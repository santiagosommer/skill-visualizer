use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::browser::{pause, start_demo, unique, Cleanup};
use crate::shell::{capture, root, run, Outcome};

struct Report {
    rows: Vec<(String, Result<String, String>)>,
}

impl Report {
    fn record(&mut self, name: &str, result: Result<String, String>) {
        match &result {
            Ok(detail) => println!("PASS {name}: {detail}"),
            Err(error) => println!("FAIL {name}: {error}"),
        }
        self.rows.push((name.to_owned(), result));
    }
}

fn target_directory(base: &Path) -> PathBuf {
    std::env::var("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| base.join("target"))
}

fn fetch(port: u16, path: &str) -> Outcome<(String, String)> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| e.to_string())?;
    stream
        .write_all(
            format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    let _ = stream.read_to_end(&mut raw);
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = text
        .split_once("\r\n\r\n")
        .ok_or("malformed HTTP response")?;
    Ok((head.to_owned(), body.to_owned()))
}

fn webview_smoke(report: &mut Report, base: &Path, cleanup: &mut Cleanup) -> Outcome<()> {
    run(
        "cargo",
        &[
            "build",
            "--release",
            "--locked",
            "-p",
            "skill-visualizer",
            "--features",
            "browser-probe",
        ],
        base,
    )?;
    run(
        "cargo",
        &["build", "-p", "sv-desktop", "--example", "webkit_smoke"],
        base,
    )?;
    let target = target_directory(base);
    let (url, _) = start_demo(&target.join("release").join("skill-visualizer"), cleanup)?;
    let helper = target.join("debug").join("examples").join("webkit_smoke");
    let output = Command::new(&helper)
        .arg(format!("{url}/probe.html#webkit"))
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("webkit_smoke could not start: {e}"))?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let errors = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    if output.status.success() {
        report.record(
            "WKWebView renders the Rust app under the production CSP",
            Ok(text),
        );
    } else {
        report.record(
            "WKWebView renders the Rust app under the production CSP",
            Err(format!("{text} {errors}")),
        );
    }
    Ok(())
}

fn alive(pid: u32) -> bool {
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn listening_port(pid: u32) -> Option<u16> {
    let listing = capture(
        "lsof",
        &["-nP", "-a", "-p", &pid.to_string(), "-iTCP", "-sTCP:LISTEN"],
    )
    .ok()?;
    listing.lines().find_map(|line| {
        line.split("127.0.0.1:")
            .nth(1)
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|port| port.parse().ok())
    })
}

fn bundle_start(report: &mut Report, cleanup: &mut Cleanup) -> Outcome<()> {
    let name = "desktop bundle starts, serves the app and quits without leftovers";
    let output = std::env::temp_dir().join(unique("sv-webkit-bundle"));
    let home = std::env::temp_dir().join(unique("sv-webkit-home"));
    let data = std::env::temp_dir().join(unique("sv-webkit-data"));
    for directory in [&output, &home, &data] {
        fs::create_dir_all(directory).map_err(|e| e.to_string())?;
        cleanup.directories.push(directory.clone());
    }
    let app =
        crate::bundle::build(&["--output".to_owned(), output.to_string_lossy().into_owned()])?;
    let launcher = Path::new(&app)
        .join("Contents")
        .join("MacOS")
        .join("Skill Visualizer");
    let mut child = Command::new(&launcher)
        .env("SKILL_VISUALIZER_HOME", &home)
        .env("SKILL_VISUALIZER_DATA", &data)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("launcher could not start: {e}"))?;
    let launcher_pid = child.id();
    let result = (|| -> Outcome<String> {
        let deadline = Instant::now() + Duration::from_secs(30);
        let (server_pid, port) = loop {
            if matches!(child.try_wait(), Ok(Some(_))) {
                return Err("the launcher exited early".to_owned());
            }
            let children = capture("pgrep", &["-P", &launcher_pid.to_string()]).unwrap_or_default();
            let found = children.lines().find_map(|line| {
                let pid: u32 = line.trim().parse().ok()?;
                listening_port(pid).map(|port| (pid, port))
            });
            if let Some(found) = found {
                break found;
            }
            if Instant::now() > deadline {
                return Err("no server child with a listening port appeared".to_owned());
            }
            pause(200);
        };
        let (head, body) = fetch(port, "/")?;
        if !head.starts_with("HTTP/1.1 200") || !body.contains("id=\"app\"") {
            return Err(format!("the server child did not serve the app: {head}"));
        }
        let (wasm_head, wasm_body) = fetch(port, "/sv_web_bg.wasm")?;
        if !wasm_head
            .to_ascii_lowercase()
            .contains("content-type: application/wasm")
            || wasm_body.is_empty()
        {
            return Err("the bundled server does not serve wasm".to_owned());
        }
        pause(2500);
        let connections = capture("lsof", &["-nP", &format!("-iTCP:{port}")]).unwrap_or_default();
        let webkit = connections
            .lines()
            .filter(|l| {
                l.contains("ESTABLISHED")
                    && l.split_whitespace().nth(1) != Some(server_pid.to_string().as_str())
            })
            .count();
        let mut detail = format!(
            "server pid {server_pid} on 127.0.0.1:{port} serves the app; client connections from other processes (WebKit networking): {webkit}"
        );
        #[cfg(target_os = "macos")]
        if !objc2_app_kit::NSRunningApplication::runningApplicationWithProcessIdentifier(
            launcher_pid as i32,
        )
        .is_some_and(|app| app.terminate())
        {
            return Err("AppKit refused the quit request".into());
        }

        let stop = Instant::now() + Duration::from_secs(15);
        while Instant::now() < stop && child.try_wait().ok().flatten().is_none() {
            pause(100);
        }
        if child.try_wait().ok().flatten().is_none() {
            return Err(format!("normal quit did not complete. {detail}"));
        }
        let gone = Instant::now() + Duration::from_secs(10);
        while Instant::now() < gone && alive(server_pid) {
            pause(100);
        }
        if alive(server_pid) {
            let _ = Command::new("kill")
                .args(["-KILL", &server_pid.to_string()])
                .status();
            return Err(format!("server child {server_pid} outlived the launcher"));
        }
        detail.push_str("; normal AppKit quit completed and the server child exited");
        Ok(detail)
    })();
    let _ = child.kill();
    let _ = child.wait();
    report.record(name, result);
    Ok(())
}

pub fn smoke() -> Outcome<()> {
    let base = root()?;
    let mut report = Report { rows: Vec::new() };
    let mut cleanup = Cleanup {
        children: Vec::new(),
        directories: Vec::new(),
    };
    webview_smoke(&mut report, &base, &mut cleanup)?;
    bundle_start(&mut report, &mut cleanup)?;
    let failed = report.rows.iter().filter(|(_, r)| r.is_err()).count();
    println!(
        "\n{} checks, {} passed, {} failed",
        report.rows.len(),
        report.rows.len() - failed,
        failed
    );
    if failed == 0 {
        Ok(())
    } else {
        Err("webkit-smoke failed".to_owned())
    }
}
