mod support;

use serde_json::Value;
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use support::{temp_dir, Client};

fn command(args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_skill-visualizer"));
    command
        .args(args)
        .env_remove("PORT")
        .env_remove("SKILL_VISUALIZER_HOME")
        .env_remove("SKILL_VISUALIZER_DATA")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn wait_exit(child: &mut Child) -> std::process::ExitStatus {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        assert!(Instant::now() < deadline, "the process did not exit");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn first_line(child: &mut Child) -> BufReader<std::process::ChildStdout> {
    BufReader::new(child.stdout.take().unwrap())
}

fn read_line(reader: &mut BufReader<std::process::ChildStdout>) -> String {
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    line
}

fn signal(child: &Child, number: i32) {
    unsafe {
        libc::kill(child.id() as i32, number);
    }
}

struct Cleanup(Vec<PathBuf>, Option<Child>);

impl Drop for Cleanup {
    fn drop(&mut self) {
        if let Some(child) = self.1.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
        for path in &self.0 {
            let _ = fs::remove_dir_all(path);
        }
    }
}

fn client_for(url: &str) -> Client {
    let address = url
        .trim()
        .trim_start_matches("http://")
        .trim_end_matches('/');
    Client::new(address.parse().unwrap())
}

fn desktop_child(home: &Path) -> (Child, BufReader<std::process::ChildStdout>, String) {
    let mut child = command(&["desktop-server"])
        .env("SKILL_VISUALIZER_HOME", home)
        .spawn()
        .unwrap();
    let mut reader = first_line(&mut child);
    let url = read_line(&mut reader);
    (child, reader, url)
}

#[test]
fn desktop_starts_on_a_private_loopback_port_and_stops_when_its_window_process_exits() {
    let home = temp_dir("desktop");
    let _guard = Cleanup(vec![home.clone()], None);
    let (mut child, _reader, line) = desktop_child(&home);
    let url = line.trim_end_matches('\n');
    assert!(line.ends_with("/\n"), "{line:?}");
    let digits = url
        .strip_prefix("http://127.0.0.1:")
        .and_then(|rest| rest.strip_suffix('/'))
        .unwrap();
    assert!(!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()));
    let client = client_for(url);
    assert_eq!(client.get("/", &[]).status, 200);
    assert!(home
        .join("Library/Application Support/Skill Visualizer")
        .is_dir());
    drop(child.stdin.take());
    assert_eq!(wait_exit(&mut child).code(), Some(0));
    assert!(TcpStream::connect(client.addr).is_err());
}

#[test]
fn desktop_server_exits_cleanly_on_sigterm_and_sigint() {
    for number in [libc::SIGTERM, libc::SIGINT] {
        let home = temp_dir("desktop-signal");
        let _guard = Cleanup(vec![home.clone()], None);
        let (mut child, _reader, line) = desktop_child(&home);
        let addr = client_for(&line).addr;
        signal(&child, number);
        assert_eq!(wait_exit(&mut child).code(), Some(0));
        assert!(TcpStream::connect(addr).is_err());
    }
}

#[test]
fn start_prints_its_url_serves_the_app_and_exits_on_sigterm() {
    let directory = temp_dir("start");
    let _guard = Cleanup(vec![directory.clone()], None);
    let home = directory.join("home");
    fs::create_dir(&home).unwrap();
    let port = free_port();
    let mut child = command(&["start"])
        .env("PORT", port.to_string())
        .env("SKILL_VISUALIZER_HOME", &home)
        .env("SKILL_VISUALIZER_DATA", directory.join("data"))
        .spawn()
        .unwrap();
    let mut reader = first_line(&mut child);
    assert_eq!(
        read_line(&mut reader),
        format!("Skill Visualizer · http://127.0.0.1:{port}\n")
    );
    let client = client_for(&format!("127.0.0.1:{port}"));
    let session = client.get("/api/session", &[]).json();
    assert!(session.get("demo").is_none());
    assert_eq!(client.get("/api/overview", &[]).status, 200);
    signal(&child, libc::SIGTERM);
    assert_eq!(wait_exit(&mut child).code(), Some(0));
    assert!(TcpStream::connect(client.addr).is_err());
}

#[test]
fn start_is_the_default_command() {
    let directory = temp_dir("default");
    let _guard = Cleanup(vec![directory.clone()], None);
    let port = free_port();
    let mut child = command(&[])
        .env("PORT", port.to_string())
        .env("SKILL_VISUALIZER_HOME", &directory)
        .env("SKILL_VISUALIZER_DATA", directory.join("data"))
        .spawn()
        .unwrap();
    let mut reader = first_line(&mut child);
    assert!(read_line(&mut reader).starts_with("Skill Visualizer · http://127.0.0.1:"));
    signal(&child, libc::SIGINT);
    assert_eq!(wait_exit(&mut child).code(), Some(0));
}

#[test]
fn start_reports_an_occupied_port_and_exits_with_failure() {
    let directory = temp_dir("occupied");
    let _guard = Cleanup(vec![directory.clone()], None);
    let holder = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = holder.local_addr().unwrap().port();
    let mut child = command(&["start"])
        .env("PORT", port.to_string())
        .env("SKILL_VISUALIZER_HOME", &directory)
        .env("SKILL_VISUALIZER_DATA", directory.join("data"))
        .spawn()
        .unwrap();
    let mut stderr = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .unwrap();
    assert_eq!(wait_exit(&mut child).code(), Some(1));
    assert_eq!(
        stderr,
        format!("Port {port} is in use. Use PORT=4318 cargo xtask start.\n")
    );
}

#[test]
fn start_rejects_an_invalid_port_before_touching_data() {
    let directory = temp_dir("badport");
    let _guard = Cleanup(vec![directory.clone()], None);
    for value in ["0", "70000", "abc", "", "1.5", "-1"] {
        let mut child = command(&["start"])
            .env("PORT", value)
            .env("SKILL_VISUALIZER_HOME", &directory)
            .env("SKILL_VISUALIZER_DATA", directory.join("data"))
            .spawn()
            .unwrap();
        let mut stderr = String::new();
        child
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut stderr)
            .unwrap();
        assert_eq!(wait_exit(&mut child).code(), Some(1), "{value:?}");
        assert_eq!(
            stderr, "PORT must be a port number between 1 and 65535.\n",
            "{value:?}"
        );
    }
    assert!(!directory.join("data").exists());
}

#[test]
fn unknown_commands_fail_with_a_message() {
    let mut child = command(&["bogus"]).spawn().unwrap();
    let mut stderr = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .unwrap();
    assert_eq!(wait_exit(&mut child).code(), Some(1));
    assert!(stderr.starts_with("Unknown command bogus."));
}

#[test]
fn demo_child_serves_the_synthetic_library_flags_demo_and_removes_its_sandbox() {
    let temp = temp_dir("demo-tmp");
    let _guard = Cleanup(vec![temp.clone()], None);
    let port = free_port();
    let mut child = command(&["demo"])
        .env("PORT", port.to_string())
        .env("TMPDIR", &temp)
        .spawn()
        .unwrap();
    let mut reader = first_line(&mut child);
    assert_eq!(
        read_line(&mut reader),
        format!("Isolated demo · http://127.0.0.1:{port}\n")
    );
    let files = read_line(&mut reader);
    let home = files.trim_end().strip_prefix("Test files: ").unwrap();
    assert!(Path::new(home)
        .join(".agents/skills/review-pr/SKILL.md")
        .is_file());
    let client = client_for(&format!("127.0.0.1:{port}"));
    let session = client.get("/api/session", &[]).json();
    assert_eq!(session["demo"], true);
    let overview = client.get("/api/overview", &[]).json();
    let names: Vec<&str> = overview["skills"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|skill| skill["name"].as_str())
        .collect();
    for name in [
        "review-pr",
        "write-documentation",
        "prepare-meeting",
        "refine-idea",
        "audit-accessibility",
        "sample-review",
        "test-api",
        "pending-notes",
        "plan-release",
        "summarize-logs",
    ] {
        assert!(names.contains(&name), "{name} missing from {names:?}");
    }
    let review = overview["skills"]
        .as_array()
        .unwrap()
        .iter()
        .find(|skill| skill["name"] == "review-pr")
        .unwrap();
    assert_eq!(review["category"], "Engineering");
    assert_eq!(review["tags"], Value::from(vec!["code", "review"]));
    assert_eq!(review["favorite"], true);
    assert_eq!(overview["projects"].as_array().unwrap().len(), 1);
    signal(&child, libc::SIGTERM);
    assert_eq!(wait_exit(&mut child).code(), Some(0));
    assert!(!Path::new(home).exists());
    assert_eq!(fs::read_dir(&temp).unwrap().count(), 0);
}

#[test]
fn demo_reports_an_occupied_port_and_removes_its_sandbox() {
    let temp = temp_dir("demo-busy");
    let _guard = Cleanup(vec![temp.clone()], None);
    let holder = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = holder.local_addr().unwrap().port();
    let mut child = command(&["demo"])
        .env("PORT", port.to_string())
        .env("TMPDIR", &temp)
        .spawn()
        .unwrap();
    let mut stderr = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .unwrap();
    assert_eq!(wait_exit(&mut child).code(), Some(1));
    assert!(stderr.contains("EADDRINUSE"), "{stderr}");
    assert_eq!(fs::read_dir(&temp).unwrap().count(), 0);
}
