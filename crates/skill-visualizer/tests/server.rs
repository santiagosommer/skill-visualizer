#![allow(clippy::result_large_err)]
mod support;

use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use support::Client;
use sv_app::api::LibraryApi;
use sv_domain::{Fail, Outcome};

#[derive(Default)]
struct Fake {
    calls: Mutex<Vec<String>>,
    failure: Mutex<Option<Fail>>,
}

impl Fake {
    fn record(&self, entry: String) -> Outcome<Value> {
        self.calls.lock().unwrap().push(entry.clone());
        match self.failure.lock().unwrap().clone() {
            Some(fail) => Err(fail),
            None => Ok(json!({ "call": entry })),
        }
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    fn count(&self, prefix: &str) -> usize {
        self.calls()
            .iter()
            .filter(|c| c.starts_with(prefix))
            .count()
    }
}

impl LibraryApi for Fake {
    fn overview(&self) -> Outcome<Value> {
        self.record("overview".into())
    }
    fn catalog(&self, revision: Option<&str>) -> Value {
        let _ = self.record(format!("catalog:{revision:?}"));
        json!({ "skills": [], "scan": { "status": "scanning", "revision": 1 } })
    }
    fn refresh_catalog(&self, payload: &Value) -> Outcome<Value> {
        self.record(format!("refresh:{payload}"))
    }
    fn detail(&self, id: Option<&str>) -> Outcome<Value> {
        self.record(format!("detail:{id:?}"))
    }
    fn read_file(&self, id: Option<&str>, file: &str) -> Outcome<Value> {
        self.record(format!("file:{id:?}:{file}"))
    }
    fn history(&self, id: Option<&str>, file: &str) -> Outcome<Value> {
        self.record(format!("history:{id:?}:{file}"))
    }
    fn plugin_files(&self, id: Option<&str>) -> Outcome<Value> {
        self.record(format!("plugin-files:{id:?}"))
    }
    fn read_plugin_file(&self, id: Option<&str>, file: &str) -> Outcome<Value> {
        self.record(format!("plugin-file:{id:?}:{file}"))
    }
    fn save_file(&self, payload: &Value) -> Outcome<Value> {
        self.record(format!("save:{payload}"))
    }
    fn restore_file(&self, payload: &Value) -> Outcome<Value> {
        self.record(format!("restore-file:{payload}"))
    }
    fn metadata(&self, payload: &Value) -> Outcome<Value> {
        self.record(format!("metadata:{payload}"))
    }
    fn create_skill(&self, payload: &Value) -> Outcome<Value> {
        self.record(format!("create-skill:{payload}"))
    }
    fn copy_skill(&self, payload: &Value) -> Outcome<Value> {
        self.record(format!("copy-skill:{payload}"))
    }
    fn retire_skill(&self, payload: &Value) -> Outcome<Value> {
        self.record(format!("retire:{payload}"))
    }
    fn restore_skill(&self, payload: &Value) -> Outcome<Value> {
        self.record(format!("restore-skill:{payload}"))
    }
    fn add_project(&self, payload: &Value) -> Outcome<Value> {
        self.record(format!("projects:{payload}"))
    }
    fn create_instruction(&self, payload: &Value) -> Outcome<Value> {
        self.record(format!("create-instruction:{payload}"))
    }
    fn library_settings(&self) -> Outcome<Value> {
        self.record("library-settings".into())
    }
    fn browse_library_folders(&self, payload: &Value) -> Outcome<Value> {
        self.record(format!("library-folders:{payload}"))
    }
    fn review_library(&self, payload: &Value) -> Outcome<Value> {
        self.record(format!("library-review:{payload}"))
    }
    fn apply_library(&self, payload: &Value) -> Outcome<Value> {
        self.record(format!("library-apply:{payload}"))
    }
}

struct Running {
    fake: Arc<Fake>,
    client: Client,
    handle: Option<skill_visualizer::ServerHandle>,
}

fn setup_with(demo: bool) -> Running {
    let fake = Arc::new(Fake::default());
    let app = skill_visualizer::create_app(skill_visualizer::AppOptions {
        store: Some(fake.clone()),
        demo,
        ..Default::default()
    })
    .expect("app");
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let handle = app.serve(listener).expect("serve");
    let client = Client::new(handle.local_addr());
    Running {
        fake,
        client,
        handle: Some(handle),
    }
}

fn setup() -> Running {
    setup_with(false)
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            handle.shutdown();
        }
    }
}

#[test]
fn local_api_requires_a_session_token_and_refuses_foreign_origins() {
    let app = setup();
    assert_eq!(app.client.get("/api/overview", &[]).status, 200);
    let token = app.client.token();
    let send = |headers: &[(&str, &str)]| app.client.post("/api/metadata", headers, &json!({}));
    assert_eq!(send(&[]).status, 403);
    assert_eq!(
        send(&[
            ("x-session-token", &token),
            ("origin", "https://example.com")
        ])
        .status,
        403
    );
    assert_eq!(
        send(&[("x-session-token", &token), ("origin", &app.client.base())]).status,
        200
    );
    assert_eq!(app.fake.count("metadata"), 1);
}

#[test]
fn rejects_dns_rebinding_hosts_and_cross_site_reads() {
    let app = setup();
    let rebinding = app.client.get("/api/session", &[("host", "evil.example")]);
    assert_eq!(rebinding.status, 403);
    assert_eq!(rebinding.json(), json!({ "error": "Host not allowed." }));
    let wrong_port = app.client.get("/api/session", &[("host", "127.0.0.1:1")]);
    assert_eq!(wrong_port.status, 403);
    let localhost = format!("localhost:{}", app.client.addr.port());
    assert_eq!(
        app.client
            .get("/api/session", &[("host", &localhost)])
            .status,
        200
    );
    let cross = app
        .client
        .get("/api/overview", &[("sec-fetch-site", "cross-site")]);
    assert_eq!(cross.status, 403);
    assert_eq!(
        cross.json(),
        json!({ "error": "The app only accepts requests from its own local page." })
    );
}

#[test]
fn does_not_expose_application_state_or_server_sources() {
    let app = setup();
    for path in [
        "/.data/state.json",
        "/server.js",
        "/%2e%2e%2fserver.js",
        "/package.json",
        "/probe.html",
        "/probe.js",
        "/probe_bg.wasm",
        "/render-content.js",
        "/../Cargo.toml",
        "/public/index.html",
        "/index.html/..%2f..%2fCargo.toml",
    ] {
        assert_eq!(app.client.get(path, &[]).status, 404, "{path}");
    }
    let bad = app.client.get("/%E0%A4%A", &[]);
    assert_eq!(bad.status, 400);
    assert_eq!(bad.json(), json!({ "error": "URI malformed" }));
}

#[test]
fn serves_embedded_browser_assets_under_the_security_policy() {
    let app = setup();
    for (path, mime) in [
        ("/", "text/html; charset=utf-8"),
        ("/index.html", "text/html; charset=utf-8"),
        ("/style.css", "text/css; charset=utf-8"),
        ("/app.js", "text/javascript; charset=utf-8"),
        ("/sv_web.js", "text/javascript; charset=utf-8"),
        ("/sv_web_bg.wasm", "application/wasm"),
    ] {
        let response = app.client.get(path, &[]);
        assert_eq!(response.status, 200, "{path}");
        assert_eq!(response.header("content-type"), Some(mime), "{path}");
        assert_eq!(response.header("cache-control"), Some("no-store"));
        assert_eq!(response.header("x-content-type-options"), Some("nosniff"));
        assert_eq!(response.header("referrer-policy"), Some("no-referrer"));
        assert_eq!(response.header("x-frame-options"), Some("DENY"));
        assert!(response.header("access-control-allow-origin").is_none());
        let csp = response.header("content-security-policy").unwrap();
        assert!(
            csp.contains("script-src 'self' 'wasm-unsafe-eval';"),
            "{csp}"
        );
        assert!(csp.contains("default-src 'self'") && csp.contains("frame-ancestors 'none'"));
    }
    let bootstrap = app.client.get("/app.js", &[]).text();
    assert_eq!(bootstrap, app.client.get("/sv_web.js", &[]).text());
    assert!(bootstrap.contains("sv_web_bg.wasm"));
    let wasm = app.client.get("/sv_web_bg.wasm", &[]);
    assert_eq!(&wasm.body[..4], b"\0asm");
}

#[test]
fn head_requests_return_asset_headers_without_a_body() {
    let app = setup();
    let get = app.client.get("/style.css", &[]);
    let head = app.client.request("HEAD", "/style.css", &[], None);
    assert_eq!(head.status, 200);
    assert!(head.body.is_empty());
    assert_eq!(head.header("content-type"), get.header("content-type"));
    assert_eq!(
        head.header("content-length"),
        Some(get.body.len().to_string().as_str())
    );
    assert_eq!(
        app.client.request("HEAD", "/missing.js", &[], None).status,
        404
    );
    assert_eq!(
        app.client
            .request("HEAD", "/api/overview", &[], None)
            .status,
        404
    );
}

#[test]
fn external_links_can_open_the_app_document_but_cannot_read_local_data_or_mutate_it() {
    let app = setup();
    let navigate = [
        ("sec-fetch-site", "cross-site"),
        ("sec-fetch-mode", "navigate"),
        ("sec-fetch-dest", "document"),
    ];
    for path in ["/", "/index.html"] {
        let response = app.client.get(path, &navigate);
        assert_eq!(response.status, 200);
        assert!(response
            .header("content-type")
            .unwrap()
            .contains("text/html"));
        assert!(response.header("access-control-allow-origin").is_none());
    }
    for path in ["/api/session", "/api/overview", "/app.js"] {
        assert_eq!(app.client.get(path, &navigate).status, 403, "{path}");
    }
    fn with<'a>(
        navigate: &[(&'a str, &'a str)],
        key: &'a str,
        value: &'a str,
    ) -> Vec<(&'a str, &'a str)> {
        let mut headers = navigate.to_vec();
        headers.retain(|(k, _)| *k != key);
        headers.push((key, value));
        headers
    }
    assert_eq!(
        app.client
            .get("/", &with(&navigate, "sec-fetch-dest", "iframe"))
            .status,
        403
    );
    assert_eq!(
        app.client
            .get("/", &with(&navigate, "sec-fetch-mode", "cors"))
            .status,
        403
    );
    assert_eq!(
        app.client
            .get("/", &with(&navigate, "origin", "https://example.com"))
            .status,
        403
    );
    let token = app.client.token();
    let mut headers = navigate.to_vec();
    headers.push(("x-session-token", &token));
    assert_eq!(
        app.client
            .post("/api/metadata", &headers, &json!({}))
            .status,
        403
    );
    assert_eq!(app.fake.count("metadata"), 0);
}

#[test]
fn progressive_catalog_accepts_revision_polling_and_refresh_requires_a_session_token() {
    let app = setup();
    let result = app.client.get("/api/catalog?revision=7", &[]).json();
    assert_eq!(result["scan"]["status"], "scanning");
    assert_eq!(app.fake.calls()[0], "catalog:Some(\"7\")");
    app.client.get("/api/catalog", &[]);
    assert_eq!(app.fake.calls()[1], "catalog:None");
    let send = |token: &str| {
        app.client.post(
            "/api/refresh-library",
            &[("x-session-token", token)],
            &json!({}),
        )
    };
    assert_eq!(send("bad").status, 403);
    assert_eq!(send(&app.client.token()).status, 200);
    assert_eq!(app.fake.count("refresh"), 1);
}

#[test]
fn session_reports_demo_only_for_demo_instances() {
    assert!(setup()
        .client
        .get("/api/session", &[])
        .json()
        .get("demo")
        .is_none());
    let demo = setup_with(true);
    let session = demo.client.get("/api/session", &[]).json();
    assert_eq!(session["demo"], true);
    let token = session["token"].as_str().unwrap();
    assert_eq!(token.len(), 64);
    assert!(token.bytes().all(|b| b.is_ascii_hexdigit()));
}

#[test]
fn every_documented_route_reaches_the_library() {
    let app = setup();
    let token = app.client.token();
    for (path, expected) in [
        ("/api/catalog?revision=2", "catalog:Some(\"2\")"),
        ("/api/overview", "overview"),
        ("/api/detail?id=a%20b", "detail:Some(\"a b\")"),
        ("/api/file?id=x", "file:Some(\"x\"):SKILL.md"),
        (
            "/api/file?id=x&file=references%2Fa.md",
            "file:Some(\"x\"):references/a.md",
        ),
        ("/api/file?file=", "file:None:"),
        ("/api/plugin-files?id=p", "plugin-files:Some(\"p\")"),
        (
            "/api/plugin-file?id=p&file=README.md",
            "plugin-file:Some(\"p\"):README.md",
        ),
        (
            "/api/history?id=h+i&file=SKILL.md",
            "history:Some(\"h i\"):SKILL.md",
        ),
        ("/api/library-settings", "library-settings"),
    ] {
        let response = app.client.get(path, &[]);
        assert_eq!(response.status, 200, "{path}");
        assert!(
            app.fake.calls().contains(&expected.to_string()),
            "{expected}"
        );
    }
    for (route, prefix) in [
        ("refresh-library", "refresh"),
        ("library-folders", "library-folders"),
        ("library-review", "library-review"),
        ("library-apply", "library-apply"),
        ("save", "save"),
        ("metadata", "metadata"),
        ("create-skill", "create-skill"),
        ("copy-skill", "copy-skill"),
        ("retire", "retire"),
        ("restore-skill", "restore-skill"),
        ("restore-file", "restore-file"),
        ("projects", "projects"),
        ("create-instruction", "create-instruction"),
    ] {
        let path = format!("/api/{route}");
        let payload = json!({ "route": route });
        assert_eq!(app.client.post(&path, &[], &payload).status, 403, "{route}");
        assert_eq!(app.fake.count(prefix), 0, "{route}");
        let response = app
            .client
            .post(&path, &[("x-session-token", &token)], &payload);
        assert_eq!(response.status, 200, "{route}");
        assert_eq!(response.json()["call"], format!("{prefix}:{payload}"));
    }
}

#[test]
fn method_and_route_matrix_follows_the_local_contract() {
    let app = setup();
    let token = app.client.token();
    assert_eq!(app.client.get("/api/unknown", &[]).status, 404);
    assert_eq!(
        app.client.get("/api/unknown", &[]).json(),
        json!({ "error": "Route not found." })
    );
    assert_eq!(app.client.get("/api/save", &[]).status, 404);
    for method in ["PUT", "DELETE", "PATCH", "OPTIONS"] {
        let response = app.client.request(method, "/api/overview", &[], None);
        assert_eq!(response.status, 405, "{method}");
        assert_eq!(response.json(), json!({ "error": "Method not allowed." }));
    }
    let post_static = app.client.request("POST", "/index.html", &[], Some(b"{}"));
    assert_eq!(post_static.status, 405);
    let unknown_post = app
        .client
        .post("/api/nope", &[("x-session-token", &token)], &json!({}));
    assert_eq!(unknown_post.status, 405);
    assert_eq!(
        app.client.get("/missing.html", &[]).json(),
        json!({ "error": "File not found." })
    );
}

#[test]
fn json_bodies_are_validated_before_reaching_the_library() {
    let app = setup();
    let token = app.client.token();
    let auth = ("x-session-token", token.as_str());
    let missing = app
        .client
        .request("POST", "/api/metadata", &[auth], Some(b"{}"));
    assert_eq!(missing.status, 415);
    assert_eq!(missing.json(), json!({ "error": "Send the data as JSON." }));
    let text = app.client.request(
        "POST",
        "/api/metadata",
        &[auth, ("content-type", "text/plain")],
        Some(b"{}"),
    );
    assert_eq!(text.status, 415);
    let json_type = ("content-type", "application/json; charset=utf-8");
    for (body, message) in [
        (&b"{"[..], "The JSON is invalid."),
        (&b""[..], "The JSON is invalid."),
        (&b"[]"[..], "Expected a JSON object."),
        (&b"null"[..], "Expected a JSON object."),
        (&b"7"[..], "Expected a JSON object."),
        (&b"\"x\""[..], "Expected a JSON object."),
    ] {
        let response = app
            .client
            .request("POST", "/api/metadata", &[auth, json_type], Some(body));
        assert_eq!(response.status, 400, "{body:?}");
        assert_eq!(response.json(), json!({ "error": message }));
    }
    let wrong_token = app.client.request(
        "POST",
        "/api/metadata",
        &[("x-session-token", "nope"), json_type],
        Some(b"{}"),
    );
    assert_eq!(wrong_token.status, 403);
    assert_eq!(
        wrong_token.json(),
        json!({ "error": "The session changed. Reload the page before saving." })
    );
    assert_eq!(app.fake.count("metadata"), 0);
}

#[test]
fn bodies_over_two_mebibytes_are_refused() {
    let app = setup();
    let token = app.client.token();
    let auth = ("x-session-token", token.as_str());
    let json_type = ("content-type", "application/json");
    let big = vec![b' '; 2 * 1024 * 1024 + 1];
    let mut stream = app.client.connect();
    let head = format!(
        "POST /api/metadata HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nX-Session-Token: {token}\r\nContent-Length: {}\r\n\r\n",
        app.client.addr.port(),
        big.len()
    );
    stream.write_all(head.as_bytes()).unwrap();
    let _ = stream.write_all(&big);
    let mut raw = Vec::new();
    let _ = stream.read_to_end(&mut raw);
    let text = String::from_utf8_lossy(&raw);
    assert!(text.starts_with("HTTP/1.1 413"), "{text}");
    assert!(text.contains("The content exceeds the 2 MB limit."));
    let mut chunked = app.client.connect();
    chunked
        .write_all(
            format!(
                "POST /api/metadata HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nX-Session-Token: {token}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n",
                app.client.addr.port(),
                big.len()
            )
            .as_bytes(),
        )
        .unwrap();
    let mut raw = Vec::new();
    let _ = chunked.read_to_end(&mut raw);
    assert!(String::from_utf8_lossy(&raw).starts_with("HTTP/1.1 413"));
    let exact = vec![b' '; 2 * 1024 * 1024 - 2];
    let mut body = exact;
    body.extend_from_slice(b"{}");
    let ok = app
        .client
        .request("POST", "/api/metadata", &[auth, json_type], Some(&body));
    assert_eq!(ok.status, 200);
    assert_eq!(app.fake.count("metadata"), 1);
}

#[test]
fn chunked_bodies_are_decoded() {
    let app = setup();
    let token = app.client.token();
    let mut stream = app.client.connect();
    let request = format!(
        "POST /api/metadata HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nX-Session-Token: {token}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n3\r\n{{\"a\r\n6\r\n\":true\r\n1\r\n}}\r\n0\r\n\r\n",
        app.client.addr.port()
    );
    stream.write_all(request.as_bytes()).unwrap();
    let mut raw = Vec::new();
    let _ = stream.read_to_end(&mut raw);
    assert!(String::from_utf8_lossy(&raw).starts_with("HTTP/1.1 200"));
    assert_eq!(app.fake.calls(), vec!["metadata:{\"a\":true}".to_string()]);
}

#[test]
fn library_failures_keep_status_code_and_current_and_mask_internal_errors() {
    let app = setup();
    let token = app.client.token();
    let auth = [("x-session-token", token.as_str())];
    let set = |fail: Fail| *app.fake.failure.lock().unwrap() = Some(fail);
    set(Fail::coded("The file changed.", 409, "CONFLICT")
        .with_current(json!({ "content": "x", "version": "v", "path": "/p" })));
    let conflict = app.client.post("/api/save", &auth, &json!({}));
    assert_eq!(conflict.status, 409);
    assert_eq!(
        conflict.json(),
        json!({ "error": "The file changed.", "code": "CONFLICT", "current": { "content": "x", "version": "v", "path": "/p" } })
    );
    assert!(
        conflict.text().find("\"code\"").unwrap() < conflict.text().find("\"current\"").unwrap()
    );
    set(Fail::bad("Name is required."));
    let bad = app.client.post("/api/save", &auth, &json!({}));
    assert_eq!(
        (bad.status, bad.json()),
        (400, json!({ "error": "Name is required." }))
    );
    set(Fail::system("ENOENT", "ENOENT: no such file"));
    let missing = app.client.get("/api/overview", &[]);
    assert_eq!(missing.status, 404);
    assert_eq!(missing.json()["error"], "ENOENT: no such file");
    set(Fail::system("EACCES", "EACCES: /secret/path"));
    let denied = app.client.get("/api/overview", &[]);
    assert_eq!(denied.status, 500);
    assert_eq!(
        denied.json(),
        json!({ "error": "Could not complete the operation. Check permissions and try again.", "code": "EACCES" })
    );
    set(Fail::new("internal /secret/path", 500));
    let internal = app.client.get("/api/overview", &[]);
    assert_eq!(internal.status, 500);
    assert!(!internal.text().contains("/secret"));
}

#[test]
fn keep_alive_connections_serve_several_requests_and_close_when_asked() {
    let app = setup();
    let mut client = Client::new(app.client.addr);
    let first = client.send("GET", "/api/session", false).expect("first");
    assert_eq!(first.header("connection"), Some("keep-alive"));
    let second = client.send("HEAD", "/style.css", true).expect("second");
    assert_eq!(second.status, 200);
    let third = client.send("GET", "/api/overview", false).expect("third");
    assert_eq!(third.status, 200);
    let closing = app.client.get("/api/session", &[]);
    assert_eq!(closing.header("connection"), Some("close"));
}

#[test]
fn malformed_requests_are_rejected_and_oversized_headers_get_431() {
    let app = setup();
    let mut stream = app.client.connect();
    stream.write_all(b"NONSENSE\r\n\r\n").unwrap();
    let mut raw = String::new();
    let _ = stream.read_to_string(&mut raw);
    assert!(raw.starts_with("HTTP/1.1 400"), "{raw}");
    let mut stream = app.client.connect();
    let huge = "a".repeat(20 * 1024);
    let _ = stream.write_all(
        format!(
            "GET / HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-Big: {huge}\r\n\r\n",
            app.client.addr.port()
        )
        .as_bytes(),
    );
    let mut raw = Vec::new();
    let _ = stream.read_to_end(&mut raw);
    assert!(String::from_utf8_lossy(&raw).starts_with("HTTP/1.1 431"));
    assert_eq!(app.client.get("/api/session", &[]).status, 200);
}

#[test]
fn shutdown_stops_accepting_connections() {
    let mut app = setup();
    let addr = app.client.addr;
    let mut idle = app.client.connect();
    app.handle.take().unwrap().shutdown();
    assert!(std::net::TcpStream::connect(addr).is_err());
    let mut rest = Vec::new();
    let _ = idle.read_to_end(&mut rest);
}

#[test]
fn serve_refuses_a_non_loopback_listener() {
    for address in ["0.0.0.0:0", "[::]:0", "192.0.2.1:80"] {
        assert!(
            skill_visualizer::http::validate_listener_address(address.parse().unwrap()).is_err()
        );
    }
}
