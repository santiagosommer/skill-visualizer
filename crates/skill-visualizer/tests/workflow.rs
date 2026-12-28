mod support;

use serde_json::{json, Value};
use std::fs;
use std::net::TcpListener;
use std::path::Path;
use support::{temp_dir, Client};

struct Running {
    client: Client,
    token: String,
    handle: Option<skill_visualizer::ServerHandle>,
    directory: std::path::PathBuf,
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            handle.shutdown();
        }
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn start(label: &str) -> (Running, std::path::PathBuf) {
    let directory = temp_dir(label);
    let home = directory.join("home");
    fs::create_dir(&home).unwrap();
    let app = skill_visualizer::create_app(skill_visualizer::AppOptions {
        home_dir: Some(home.to_string_lossy().into_owned()),
        data_dir: Some(directory.join("data").to_string_lossy().into_owned()),
        ..Default::default()
    })
    .expect("app");
    let handle = app
        .serve(TcpListener::bind("127.0.0.1:0").unwrap())
        .expect("serve");
    let client = Client::new(handle.local_addr());
    let token = client.token();
    (
        Running {
            client,
            token,
            handle: Some(handle),
            directory,
        },
        home,
    )
}

impl Running {
    fn get(&self, endpoint: &str) -> Value {
        let response = self.client.get(endpoint, &[]);
        assert_eq!(response.status, 200, "{}", response.text());
        response.json()
    }

    fn post(&self, endpoint: &str, payload: Value, status: u16) -> Value {
        let response = self
            .client
            .post(endpoint, &[("x-session-token", &self.token)], &payload);
        assert_eq!(response.status, status, "{}", response.text());
        response.json()
    }
}

#[test]
fn http_workflow_creates_edits_detects_conflict_recovers_and_retires_a_shared_skill() {
    let (app, _home) = start("skill-http");
    app.post(
        "/api/create-skill",
        json!({ "name": "../escape", "description": "No", "body": "No", "target": "shared" }),
        400,
    );
    let created = app.post(
        "/api/create-skill",
        json!({ "name": "review-api", "description": "Review API changes", "body": "# Review\n\nCheck input validation.", "target": "shared" }),
        200,
    );
    let id = created["id"].as_str().unwrap().to_string();
    let overview = app.get("/api/overview");
    assert_eq!(overview["skills"].as_array().unwrap().len(), 1);
    assert_eq!(
        overview["skills"][0]["locations"].as_array().unwrap().len(),
        2
    );
    let file = app.get(&format!("/api/file?id={id}&file=SKILL.md"));
    let original = file["content"].as_str().unwrap().to_string();
    let path = file["path"].as_str().unwrap().to_string();
    let next = app.post(
        "/api/save",
        json!({ "id": id, "file": "SKILL.md", "content": format!("{original}\nCheck authorization.\n"), "version": file["version"] }),
        200,
    );
    let history = app.get(&format!("/api/history?id={id}&file=SKILL.md"));
    assert_eq!(history["revisions"][0]["content"], original);
    fs::write(
        &path,
        format!("{}\nExternal change.\n", next["content"].as_str().unwrap()),
    )
    .unwrap();
    let conflict = app.post(
        "/api/save",
        json!({ "id": id, "file": "SKILL.md", "content": "Draft", "version": next["version"] }),
        409,
    );
    assert_eq!(conflict["code"], "CONFLICT");
    assert!(conflict["current"]["content"]
        .as_str()
        .unwrap()
        .contains("External change"));
    let restored = app.post(
        "/api/restore-file",
        json!({ "id": id, "file": "SKILL.md", "revision": history["revisions"][0]["id"], "version": conflict["current"]["version"] }),
        200,
    );
    assert_eq!(restored["content"], original);
    let archive = app.post("/api/retire", json!({ "id": id }), 200);
    assert_eq!(
        app.get("/api/overview")["skills"].as_array().unwrap().len(),
        0
    );
    app.post(
        "/api/restore-skill",
        json!({ "archiveId": archive["id"] }),
        200,
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    assert_eq!(
        app.get("/api/overview")["skills"][0]["locations"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn configured_library_reviews_use_local_http_protection_binding_and_one_shot_tokens() {
    let (app, home) = start("skill-http-library");
    let physical_home = fs::canonicalize(&home).unwrap();
    let parent = physical_home.join("work");
    fs::create_dir_all(parent.join("workspace")).unwrap();
    fs::create_dir(physical_home.join(".claude")).unwrap();
    fs::write(physical_home.join("notes.txt"), "Not a folder").unwrap();
    std::os::unix::fs::symlink(&parent, physical_home.join("linked-work")).unwrap();
    let text = |path: &Path| path.to_string_lossy().into_owned();
    let post = |endpoint: &str, payload: Value, headers: &[(&str, &str)]| {
        let response = app
            .client
            .post(&format!("/api/{endpoint}"), headers, &payload);
        (response.status, response.json())
    };
    let auth = [("x-session-token", app.token.as_str())];
    let foreign = [
        ("x-session-token", app.token.as_str()),
        ("Origin", "https://invalid.example"),
    ];
    assert_eq!(post("library-folders", json!({}), &[]).0, 403);
    assert_eq!(post("library-folders", json!({}), &foreign).0, 403);
    assert_eq!(
        post("library-folders", json!({}), &auth),
        (
            200,
            json!({ "path": text(&physical_home), "parent": null, "selectable": false, "folders": [{ "name": "work", "path": text(&parent) }] })
        )
    );
    assert_eq!(
        post("library-folders", json!({ "path": text(&parent) }), &auth),
        (
            200,
            json!({ "path": text(&parent), "parent": text(&physical_home), "selectable": true, "folders": [{ "name": "workspace", "path": text(&parent.join("workspace")) }] })
        )
    );
    let above = physical_home.parent().unwrap();
    assert_eq!(
        post("library-folders", json!({ "path": text(above) }), &auth).0,
        403
    );
    assert_eq!(
        post(
            "library-folders",
            json!({ "path": text(&physical_home.join("linked-work")) }),
            &auth
        )
        .0,
        409
    );
    let input = json!({ "action": "create", "path": "~/library" });
    assert_eq!(post("library-review", input.clone(), &[]).0, 403);
    assert_eq!(post("library-review", input.clone(), &foreign).0, 403);
    let (status, review) = post("library-review", input, &auth);
    assert_eq!(status, 200);
    let apply = json!({ "token": review["token"], "rows": ["root"] });
    assert_eq!(post("library-apply", apply.clone(), &[]).0, 403);
    assert_eq!(post("library-apply", apply.clone(), &auth).0, 200);
    let (again, failure) = post("library-apply", apply, &auth);
    assert_eq!(again, 409);
    assert_eq!(failure["code"], "STALE_REVIEW");
    let settings = app.get("/api/library-settings");
    assert_eq!(
        Path::new(settings["root"].as_str().unwrap())
            .file_name()
            .unwrap(),
        "library"
    );
}
