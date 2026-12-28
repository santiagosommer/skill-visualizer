use crate::assets::ASSETS;
use serde_json::{json, Map, Value};
use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use sv_app::api::LibraryApi;
use sv_domain::{Fail, Outcome};

const BODY_LIMIT: usize = 2 * 1024 * 1024;
const HEAD_LIMIT: usize = 16 * 1024;
const HEADER_COUNT_LIMIT: usize = 100;
const POLL: Duration = Duration::from_millis(250);
const FIRST_REQUEST_WAIT: Duration = Duration::from_secs(60);
const KEEP_ALIVE_WAIT: Duration = Duration::from_secs(5);
const HEAD_WAIT: Duration = Duration::from_secs(60);
const BODY_WAIT: Duration = Duration::from_secs(300);
const MASKED: &str = "Could not complete the operation. Check permissions and try again.";
const CSP: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self' data:; connect-src 'self'; object-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

type Handler = fn(&dyn LibraryApi, &Value) -> Outcome<Value>;

const MUTATIONS: &[(&str, Handler)] = &[
    ("/api/refresh-library", |l, p| l.refresh_catalog(p)),
    ("/api/library-folders", |l, p| l.browse_library_folders(p)),
    ("/api/library-review", |l, p| l.review_library(p)),
    ("/api/library-apply", |l, p| l.apply_library(p)),
    ("/api/save", |l, p| l.save_file(p)),
    ("/api/metadata", |l, p| l.metadata(p)),
    ("/api/create-skill", |l, p| l.create_skill(p)),
    ("/api/copy-skill", |l, p| l.copy_skill(p)),
    ("/api/retire", |l, p| l.retire_skill(p)),
    ("/api/restore-skill", |l, p| l.restore_skill(p)),
    ("/api/restore-file", |l, p| l.restore_file(p)),
    ("/api/projects", |l, p| l.add_project(p)),
    ("/api/create-instruction", |l, p| l.create_instruction(p)),
];

struct Response {
    status: u16,
    content_type: &'static str,
    body: Vec<u8>,
    close: bool,
}

impl Response {
    fn json(status: u16, data: &Value) -> Response {
        Response {
            status,
            content_type: "application/json; charset=utf-8",
            body: serde_json::to_vec(data).unwrap_or_default(),
            close: false,
        }
    }

    fn message(status: u16, message: &str) -> Response {
        Response::json(status, &json!({ "error": message }))
    }

    fn closing(mut self) -> Response {
        self.close = true;
        self
    }
}

fn failure(fail: &Fail) -> Response {
    let status = fail
        .status
        .unwrap_or(if fail.code.as_deref() == Some("ENOENT") {
            404
        } else {
            500
        });
    let mut body = Map::new();
    body.insert(
        "error".into(),
        Value::String(if status == 500 {
            MASKED.into()
        } else {
            fail.message.clone()
        }),
    );
    if let Some(code) = &fail.code {
        body.insert("code".into(), Value::String(code.clone()));
    }
    if let Some(current) = &fail.current {
        if !current.is_null() {
            body.insert("current".into(), current.clone());
        }
    }
    let mut response = Response::json(status, &Value::Object(body));
    response.close = status == 413;
    response
}

struct Request {
    method: String,
    target: String,
    minor: u8,
    headers: Vec<(String, String)>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn wants_keep_alive(&self) -> bool {
        let connection = self.header("connection").unwrap_or("").to_ascii_lowercase();
        let has = |token: &str| connection.split(',').any(|part| part.trim() == token);
        if self.minor == 0 {
            has("keep-alive")
        } else {
            !has("close")
        }
    }

    fn chunked(&self) -> bool {
        self.header("transfer-encoding")
            .map(|value| value.to_ascii_lowercase().contains("chunked"))
            .unwrap_or(false)
    }

    fn declared_length(&self) -> Option<usize> {
        self.header("content-length")
            .and_then(|value| value.parse().ok())
    }
}

enum Fill {
    Data,
    Closed,
}

enum Head {
    Request(Request),
    Closed,
    Invalid(u16, &'static str),
}

struct Connection {
    stream: TcpStream,
    buffer: Vec<u8>,
    stop: Arc<AtomicBool>,
    body_consumed: bool,
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

impl Connection {
    fn fill(&mut self, deadline: Instant) -> Fill {
        let mut chunk = [0u8; 16384];
        loop {
            match self.stream.read(&mut chunk) {
                Ok(0) => return Fill::Closed,
                Ok(count) => {
                    self.buffer.extend_from_slice(&chunk[..count]);
                    return Fill::Data;
                }
                Err(error) => match error.kind() {
                    io::ErrorKind::Interrupted => continue,
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => {
                        if self.stop.load(Ordering::SeqCst) || Instant::now() >= deadline {
                            return Fill::Closed;
                        }
                    }
                    _ => return Fill::Closed,
                },
            }
        }
    }

    fn need(&mut self, count: usize, deadline: Instant) -> bool {
        while self.buffer.len() < count {
            if matches!(self.fill(deadline), Fill::Closed) {
                return false;
            }
        }
        true
    }

    fn line(&mut self, deadline: Instant) -> Option<String> {
        loop {
            if let Some(end) = find(&self.buffer, b"\r\n") {
                let line = String::from_utf8_lossy(&self.buffer[..end]).into_owned();
                self.buffer.drain(..end + 2);
                return Some(line);
            }
            if self.buffer.len() > HEAD_LIMIT || matches!(self.fill(deadline), Fill::Closed) {
                return None;
            }
        }
    }

    fn read_head(&mut self, idle: Duration) -> Head {
        while self.buffer.starts_with(b"\r\n") {
            self.buffer.drain(..2);
        }
        let mut started = !self.buffer.is_empty();
        let mut deadline = Instant::now() + if started { HEAD_WAIT } else { idle };
        loop {
            while self.buffer.starts_with(b"\r\n") {
                self.buffer.drain(..2);
            }
            if let Some(end) = find(&self.buffer, b"\r\n\r\n") {
                if end > HEAD_LIMIT {
                    return Head::Invalid(431, "Request header fields too large.");
                }
                let text = String::from_utf8_lossy(&self.buffer[..end]).into_owned();
                self.buffer.drain(..end + 4);
                return parse_head(&text);
            }
            if self.buffer.len() > HEAD_LIMIT {
                return Head::Invalid(431, "Request header fields too large.");
            }
            match self.fill(deadline) {
                Fill::Closed => return Head::Closed,
                Fill::Data => {
                    if !started {
                        started = true;
                        deadline = Instant::now() + HEAD_WAIT;
                    }
                }
            }
        }
    }

    fn read_body(&mut self, request: &Request) -> Outcome<Vec<u8>> {
        self.body_consumed = true;
        if request
            .header("expect")
            .map(|v| v.eq_ignore_ascii_case("100-continue"))
            == Some(true)
        {
            let _ = self.stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
        }
        let deadline = Instant::now() + BODY_WAIT;
        let incomplete = || Fail::bad("The request body was not received.");
        if request.chunked() {
            let mut body = Vec::new();
            loop {
                let line = self.line(deadline).ok_or_else(incomplete)?;
                let size = line.split(';').next().unwrap_or("").trim();
                let size = usize::from_str_radix(size, 16)
                    .map_err(|_| Fail::bad("The request body is malformed."))?;
                if size == 0 {
                    loop {
                        if self.line(deadline).ok_or_else(incomplete)?.is_empty() {
                            return Ok(body);
                        }
                    }
                }
                if body.len().saturating_add(size) > BODY_LIMIT {
                    return Err(Fail::new("The content exceeds the 2 MB limit.", 413));
                }
                if !self.need(size + 2, deadline) {
                    return Err(incomplete());
                }
                body.extend_from_slice(&self.buffer[..size]);
                self.buffer.drain(..size + 2);
            }
        }
        let length = request.declared_length().unwrap_or(0);
        if length > BODY_LIMIT {
            return Err(Fail::new("The content exceeds the 2 MB limit.", 413));
        }
        if !self.need(length, deadline) {
            return Err(incomplete());
        }
        Ok(self.buffer.drain(..length).collect())
    }
}

fn parse_head(text: &str) -> Head {
    let mut lines = text.split("\r\n");
    let first = lines.next().unwrap_or("");
    let parts: Vec<&str> = first.split(' ').collect();
    if parts.len() != 3 || parts[0].is_empty() || !parts[0].bytes().all(|b| b.is_ascii_uppercase())
    {
        return Head::Invalid(400, "The request is malformed.");
    }
    let minor = match parts[2] {
        "HTTP/1.1" => 1,
        "HTTP/1.0" => 0,
        _ => return Head::Invalid(400, "The request is malformed."),
    };
    let mut headers: Vec<(String, String)> = Vec::new();
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            return Head::Invalid(400, "The request is malformed.");
        };
        let valid = !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b));
        if !valid {
            return Head::Invalid(400, "The request is malformed.");
        }
        if headers.len() >= HEADER_COUNT_LIMIT {
            return Head::Invalid(431, "Request header fields too large.");
        }
        let name = name.to_ascii_lowercase();
        let value = value.trim_matches(|c| c == ' ' || c == '\t').to_string();
        if let Some(existing) = headers.iter_mut().find(|(key, _)| *key == name) {
            if name == "host" || name == "content-length" {
                return Head::Invalid(400, "The request is malformed.");
            }
            existing.1.push_str(", ");
            existing.1.push_str(&value);
        } else {
            headers.push((name, value));
        }
    }
    let request = Request {
        method: parts[0].to_string(),
        target: parts[1].to_string(),
        minor,
        headers,
    };
    if request.header("content-length").is_some()
        && (request.declared_length().is_none() || request.header("transfer-encoding").is_some())
    {
        return Head::Invalid(400, "The request is malformed.");
    }
    Head::Request(request)
}

fn hex(byte: u8) -> Option<u8> {
    (byte as char).to_digit(16).map(|d| d as u8)
}

fn decode_component(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = bytes.get(index + 1).and_then(|b| hex(*b))?;
            let low = bytes.get(index + 2).and_then(|b| hex(*b))?;
            out.push(high * 16 + low);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn decode_query(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            b'%' => {
                let pair = bytes
                    .get(index + 1)
                    .and_then(|b| hex(*b))
                    .zip(bytes.get(index + 2).and_then(|b| hex(*b)));
                if let Some((high, low)) = pair {
                    out.push(high * 16 + low);
                    index += 3;
                } else {
                    out.push(b'%');
                    index += 1;
                }
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_query(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (decode_query(key), decode_query(value))
        })
        .collect()
}

fn normalize_path(path: &str) -> String {
    let mut segments: Vec<&str> = Vec::new();
    let parts: Vec<&str> = path.split('/').skip(1).collect();
    let count = parts.len();
    for (index, part) in parts.into_iter().enumerate() {
        let lower = part.to_ascii_lowercase();
        let single = matches!(lower.as_str(), "." | "%2e");
        let double = matches!(lower.as_str(), ".." | ".%2e" | "%2e." | "%2e%2e");
        if double {
            segments.pop();
            if index + 1 == count {
                segments.push("");
            }
        } else if single {
            if index + 1 == count {
                segments.push("");
            }
        } else {
            segments.push(part);
        }
    }
    format!("/{}", segments.join("/"))
}

fn constant_time_equal(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len() && left.iter().zip(right).fold(0u8, |a, (l, r)| a | (l ^ r)) == 0
}

fn random_token() -> Outcome<String> {
    let mut bytes = [0u8; 32];
    getrandom::getrandom(&mut bytes).map_err(|_| Fail::new(MASKED, 500))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn static_asset(relative: &str) -> Option<(&'static str, &'static [u8])> {
    ASSETS
        .iter()
        .find(|(name, _, _)| *name == relative)
        .map(|(_, mime, bytes)| (*mime, *bytes))
}

pub struct Server {
    library: Arc<dyn LibraryApi>,
    token: String,
    demo: bool,
}

impl Server {
    fn get_route(&self, path: &str, query: &[(String, String)]) -> Response {
        let get = |key: &str| {
            query
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.as_str())
        };
        let id = get("id");
        let file = get("file").unwrap_or("SKILL.md");
        let library = self.library.as_ref();
        let result = match path {
            "/api/catalog" => Ok(library.catalog(get("revision"))),
            "/api/library-settings" => library.library_settings(),
            "/api/plugin-files" => library.plugin_files(id),
            "/api/plugin-file" => library.read_plugin_file(id, file),
            "/api/overview" => library.overview(),
            "/api/detail" => library.detail(id),
            "/api/file" => library.read_file(id, file),
            "/api/history" => library.history(id, file),
            _ => return Response::message(404, "Route not found."),
        };
        match result {
            Ok(value) => Response::json(200, &value),
            Err(fail) => failure(&fail),
        }
    }

    fn handle(&self, request: &Request, connection: &mut Connection, port: u16) -> Response {
        let host = request.header("host").unwrap_or("");
        if host != format!("127.0.0.1:{port}") && host != format!("localhost:{port}") {
            return Response::message(403, "Host not allowed.");
        }
        let origin = format!("http://{host}");
        let target = request.target.split('#').next().unwrap_or("");
        if !target.starts_with('/') {
            return Response::message(400, "The request target is invalid.");
        }
        let (raw_path, raw_query) = target.split_once('?').unwrap_or((target, ""));
        let path = normalize_path(raw_path);
        let query = parse_query(raw_query);
        let method = request.method.as_str();
        let reading = method == "GET" || method == "HEAD";
        let opening_app = reading
            && (path == "/" || path == "/index.html")
            && request.header("sec-fetch-mode") == Some("navigate")
            && request.header("sec-fetch-dest") == Some("document");
        let foreign_origin = request
            .header("origin")
            .map(|value| !value.is_empty() && value != origin)
            .unwrap_or(false);
        if foreign_origin
            || (request.header("sec-fetch-site") == Some("cross-site") && !opening_app)
        {
            return Response::message(
                403,
                "The app only accepts requests from its own local page.",
            );
        }
        if method == "GET" && path == "/api/session" {
            let data = if self.demo {
                json!({ "token": self.token, "demo": true })
            } else {
                json!({ "token": self.token })
            };
            return Response::json(200, &data);
        }
        if method == "GET" && path.starts_with("/api/") {
            return self.get_route(&path, &query);
        }
        if method == "POST" {
            if let Some((_, handler)) = MUTATIONS.iter().find(|(route, _)| *route == path) {
                let supplied = request.header("x-session-token").unwrap_or("");
                if !constant_time_equal(supplied.as_bytes(), self.token.as_bytes()) {
                    return Response::message(
                        403,
                        "The session changed. Reload the page before saving.",
                    );
                }
                return match self.read_json(request, connection) {
                    Ok(payload) => match handler(self.library.as_ref(), &payload) {
                        Ok(value) => Response::json(200, &value),
                        Err(fail) => failure(&fail),
                    },
                    Err(fail) => failure(&fail),
                };
            }
        }
        if !reading {
            return Response::message(405, "Method not allowed.");
        }
        let relative = if path == "/" {
            "index.html".to_string()
        } else {
            match decode_component(&path[1..]) {
                Some(value) => value,
                None => return Response::message(400, "URI malformed"),
            }
        };
        let valid = !relative.is_empty()
            && relative
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_./-".contains(&b))
            && !relative.split('/').any(|part| part.starts_with('.'));
        if !valid {
            return Response::message(404, "File not found.");
        }
        if !self.demo && relative.starts_with("probe") {
            return Response::message(404, "File not found.");
        }
        match static_asset(&relative) {
            Some((mime, bytes)) => Response {
                status: 200,
                content_type: mime,
                body: bytes.to_vec(),
                close: false,
            },
            None => Response::message(404, "File not found."),
        }
    }

    fn read_json(&self, request: &Request, connection: &mut Connection) -> Outcome<Value> {
        let typed = request
            .header("content-type")
            .map(|value| value.starts_with("application/json"))
            .unwrap_or(false);
        if !typed {
            return Err(Fail::new("Send the data as JSON.", 415));
        }
        let bytes = connection.read_body(request)?;
        let text = String::from_utf8_lossy(&bytes);
        let data: Value =
            serde_json::from_str(&text).map_err(|_| Fail::bad("The JSON is invalid."))?;
        if !data.is_object() {
            return Err(Fail::bad("Expected a JSON object."));
        }
        Ok(data)
    }

    fn run(self: &Arc<Self>, stream: TcpStream, stop: Arc<AtomicBool>) {
        let Ok(local) = stream.local_addr() else {
            return;
        };
        let _ = stream.set_read_timeout(Some(POLL));
        let _ = stream.set_nodelay(true);
        let mut connection = Connection {
            stream,
            buffer: Vec::new(),
            stop: stop.clone(),
            body_consumed: false,
        };
        let mut served = 0usize;
        loop {
            let idle = if served == 0 {
                FIRST_REQUEST_WAIT
            } else {
                KEEP_ALIVE_WAIT
            };
            connection.body_consumed = false;
            let (request, mut response) = match connection.read_head(idle) {
                Head::Closed => break,
                Head::Invalid(status, message) => {
                    let response = Response::message(status, message).closing();
                    let _ = write_response(&mut connection.stream, &response, false, false);
                    break;
                }
                Head::Request(request) => {
                    let response = catch_unwind(AssertUnwindSafe(|| {
                        self.handle(&request, &mut connection, local.port())
                    }))
                    .unwrap_or_else(|_| Response::message(500, MASKED).closing());
                    (request, response)
                }
            };
            served += 1;
            let has_body = request.chunked() || request.declared_length().unwrap_or(0) > 0;
            if has_body && !connection.body_consumed {
                response.close = true;
            }
            let keep =
                request.wants_keep_alive() && !response.close && !stop.load(Ordering::SeqCst);
            let head = request.method == "HEAD";
            if write_response(&mut connection.stream, &response, head, keep).is_err() || !keep {
                break;
            }
        }
        let _ = connection.stream.shutdown(Shutdown::Both);
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        _ => "Status",
    }
}

fn write_response(
    stream: &mut TcpStream,
    response: &Response,
    head_only: bool,
    keep: bool,
) -> io::Result<()> {
    let mut out = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nX-Frame-Options: DENY\r\nContent-Security-Policy: {}\r\nContent-Length: {}\r\nConnection: {}\r\n\r\n",
        response.status,
        reason(response.status),
        response.content_type,
        CSP,
        response.body.len(),
        if keep { "keep-alive" } else { "close" }
    )
    .into_bytes();
    if !head_only {
        out.extend_from_slice(&response.body);
    }
    stream.write_all(&out)?;
    stream.flush()
}

pub struct ServerHandle {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    accept: Option<JoinHandle<()>>,
    workers: Arc<Mutex<Vec<JoinHandle<()>>>>,
}

impl ServerHandle {
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn shutdown(mut self) {
        self.halt();
    }

    fn halt(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(accept) = self.accept.take() {
            let _ = TcpStream::connect_timeout(
                &SocketAddr::new(self.addr.ip(), self.addr.port()),
                Duration::from_secs(2),
            );
            let _ = accept.join();
            let workers: Vec<_> = self
                .workers
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .drain(..)
                .collect();
            for worker in workers {
                let _ = worker.join();
            }
        }
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.halt();
    }
}

pub fn validate_listener_address(addr: SocketAddr) -> Outcome<()> {
    if addr.ip().is_loopback() {
        Ok(())
    } else {
        Err(Fail::bad("The server only binds to a loopback address."))
    }
}

pub fn start(
    listener: TcpListener,
    library: Arc<dyn LibraryApi>,
    demo: bool,
) -> Outcome<ServerHandle> {
    let addr = listener
        .local_addr()
        .map_err(|_| Fail::bad("The listener has no address."))?;
    validate_listener_address(addr)?;
    let server = Arc::new(Server {
        library,
        token: random_token()?,
        demo,
    });
    let stop = Arc::new(AtomicBool::new(false));
    let workers: Arc<Mutex<Vec<JoinHandle<()>>>> = Arc::new(Mutex::new(Vec::new()));
    let accept = {
        let stop = stop.clone();
        let workers = workers.clone();
        thread::Builder::new()
            .name("http-accept".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    let Ok(stream) = stream else { continue };
                    let server = server.clone();
                    let stop = stop.clone();
                    let spawned = thread::Builder::new()
                        .name("http-connection".into())
                        .spawn(move || server.run(stream, stop));
                    if let Ok(handle) = spawned {
                        let mut guard = workers.lock().unwrap_or_else(|e| e.into_inner());
                        guard.retain(|worker| !worker.is_finished());
                        guard.push(handle);
                    }
                }
            })
            .map_err(|_| Fail::new(MASKED, 500))?
    };
    Ok(ServerHandle {
        addr,
        stop,
        accept: Some(accept),
        workers,
    })
}
