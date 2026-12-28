use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::shell::{root, run, Outcome};

const DEFAULT_CHROME: &str = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";

pub fn pause(milliseconds: u64) {
    std::thread::sleep(Duration::from_millis(milliseconds));
}

pub fn unique(label: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{label}-{}-{nanos}", std::process::id())
}

struct Ws {
    stream: TcpStream,
    buffer: Vec<u8>,
}

impl Ws {
    fn connect(port: u16, path: &str) -> Outcome<Ws> {
        let timeout = Duration::from_secs(2);
        let deadline = Instant::now() + timeout;
        let mut stream =
            TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), timeout)
                .map_err(|e| format!("DevTools connection failed: {e}"))?;
        stream.set_nodelay(true).map_err(|e| e.to_string())?;
        stream
            .set_write_timeout(Some(timeout))
            .map_err(|e| e.to_string())?;
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        stream
            .write_all(request.as_bytes())
            .map_err(|e| e.to_string())?;
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || head.len() >= 16384 {
                return Err("DevTools handshake exceeded its time or size limit".to_owned());
            }
            stream
                .set_read_timeout(Some(left))
                .map_err(|e| format!("DevTools handshake failed: {e}"))?;
            stream
                .read_exact(&mut byte)
                .map_err(|e| format!("DevTools handshake failed: {e}"))?;
            head.push(byte[0]);
        }
        if !String::from_utf8_lossy(&head).contains(" 101 ") {
            return Err("DevTools refused the WebSocket upgrade".to_owned());
        }
        stream
            .set_read_timeout(Some(Duration::from_millis(50)))
            .map_err(|e| e.to_string())?;
        Ok(Ws {
            stream,
            buffer: Vec::new(),
        })
    }

    fn send(&mut self, text: &str) -> Outcome<()> {
        let payload = text.as_bytes();
        let mask = [0x12u8, 0x34, 0x56, 0x78];
        let mut frame = vec![0x81u8];
        match payload.len() {
            n if n < 126 => frame.push(0x80 | n as u8),
            n if n <= 65535 => {
                frame.push(0x80 | 126);
                frame.extend_from_slice(&(n as u16).to_be_bytes());
            }
            n => {
                frame.push(0x80 | 127);
                frame.extend_from_slice(&(n as u64).to_be_bytes());
            }
        }
        frame.extend_from_slice(&mask);
        frame.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        self.stream
            .write_all(&frame)
            .map_err(|e| format!("DevTools write failed: {e}"))
    }

    fn frame(&mut self) -> Option<(u8, bool, Vec<u8>)> {
        let b = &self.buffer;
        if b.len() < 2 {
            return None;
        }
        let fin = b[0] & 0x80 != 0;
        let opcode = b[0] & 0x0f;
        let masked = b[1] & 0x80 != 0;
        let (length, mut offset) = match b[1] & 0x7f {
            126 => {
                if b.len() < 4 {
                    return None;
                }
                (u16::from_be_bytes([b[2], b[3]]) as usize, 4)
            }
            127 => {
                if b.len() < 10 {
                    return None;
                }
                let mut raw = [0u8; 8];
                raw.copy_from_slice(&b[2..10]);
                (u64::from_be_bytes(raw) as usize, 10)
            }
            n => (n as usize, 2),
        };
        let mut mask = [0u8; 4];
        if masked {
            if b.len() < offset + 4 {
                return None;
            }
            mask.copy_from_slice(&b[offset..offset + 4]);
            offset += 4;
        }
        if b.len() < offset + length {
            return None;
        }
        let mut payload = b[offset..offset + length].to_vec();
        if masked {
            for (i, byte) in payload.iter_mut().enumerate() {
                *byte ^= mask[i % 4];
            }
        }
        self.buffer.drain(..offset + length);
        Some((opcode, fin, payload))
    }

    fn receive(&mut self, wait: Duration) -> Outcome<Option<String>> {
        let deadline = Instant::now() + wait;
        let mut message = Vec::new();
        loop {
            while let Some((opcode, fin, payload)) = self.frame() {
                match opcode {
                    8 => return Err("DevTools closed the connection".to_owned()),
                    0..=2 => {
                        message.extend_from_slice(&payload);
                        if fin {
                            return String::from_utf8(message)
                                .map(Some)
                                .map_err(|e| e.to_string());
                        }
                    }
                    _ => {}
                }
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
            let mut chunk = [0u8; 65536];
            match self.stream.read(&mut chunk) {
                Ok(0) => return Err("DevTools connection ended".to_owned()),
                Ok(n) => self.buffer.extend_from_slice(&chunk[..n]),
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(e) => return Err(format!("DevTools read failed: {e}")),
            }
        }
    }
}

struct Cdp {
    ws: Ws,
    next: u64,
    events: Vec<Value>,
    dialogs: Vec<String>,
    accept: bool,
}

impl Cdp {
    fn call(&mut self, method: &str, params: Value) -> Outcome<Value> {
        self.next += 1;
        let id = self.next;
        self.ws
            .send(&json!({"id": id, "method": method, "params": params}).to_string())?;
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            let Some(text) = self.ws.receive(Duration::from_millis(200))? else {
                continue;
            };
            let message: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            if message["id"].as_u64() == Some(id) {
                if let Some(error) = message.get("error") {
                    return Err(format!("{method}: {error}"));
                }
                if method == "Page.navigate" {
                    if let Some(reason) = message["result"]["errorText"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                    {
                        return Err(format!("Page.navigate: {reason}"));
                    }
                }
                return Ok(message["result"].clone());
            }
            self.absorb(message)?;
        }
        Err(format!("{method} timed out"))
    }

    fn pump(&mut self, wait: Duration) -> Outcome<()> {
        let deadline = Instant::now() + wait;
        while Instant::now() < deadline {
            if let Some(text) = self.ws.receive(Duration::from_millis(50))? {
                let message: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
                self.absorb(message)?;
            }
        }
        Ok(())
    }

    fn absorb(&mut self, message: Value) -> Outcome<()> {
        if message.get("method").is_none() {
            return Ok(());
        }
        if message["method"] == "Page.javascriptDialogOpening" {
            self.dialogs.push(
                message["params"]["message"]
                    .as_str()
                    .unwrap_or("")
                    .to_owned(),
            );
            self.next += 1;
            let reply = json!({"id": self.next, "method": "Page.handleJavaScriptDialog", "params": {"accept": self.accept}});
            self.ws.send(&reply.to_string())?;
        }
        self.events.push(message);
        Ok(())
    }
}

fn http_get(port: u16, path: &str, deadline: Instant) -> Outcome<String> {
    let timeout = Duration::from_secs(2).min(deadline.saturating_duration_since(Instant::now()));
    let mut stream =
        TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), timeout)
            .map_err(|e| format!("connect failed: {e}"))?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    stream
        .write_all(
            format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || raw.len() > 1024 * 1024 {
            return Err("DevTools target list exceeded its time or size limit".to_owned());
        }
        stream
            .set_read_timeout(Some(left.min(timeout)))
            .map_err(|e| e.to_string())?;
        let n = stream
            .read(&mut chunk)
            .map_err(|e| format!("read failed: {e}"))?;
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&chunk[..n]);
        let text = String::from_utf8_lossy(&raw).into_owned();
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let length = head
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .and_then(|v| v.trim().parse::<usize>().ok())
                })
                .unwrap_or(0);
            if body.len() >= length {
                return Ok(body.to_owned());
            }
        }
    }
    String::from_utf8_lossy(&raw)
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.to_owned())
        .ok_or_else(|| "malformed HTTP response".to_owned())
}

pub struct Cleanup {
    pub children: Vec<Child>,
    pub directories: Vec<PathBuf>,
}

impl Cleanup {
    pub fn stop(child: &mut Child, graceful: bool) {
        if graceful {
            let _ = Command::new("kill")
                .args(["-TERM", &child.id().to_string()])
                .status();
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    return;
                }
                pause(50);
            }
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        for child in self.children.iter_mut().rev() {
            Cleanup::stop(child, true);
        }
        for directory in &self.directories {
            let _ = fs::remove_dir_all(directory);
        }
    }
}

struct Ctx {
    cdp: Cdp,
    base: String,
    home: String,
    rows: Vec<(String, Result<(), String>)>,
    seen: usize,
}

impl Ctx {
    fn document(&mut self) -> Outcome<i64> {
        self.cdp.call("DOM.getDocument", json!({"depth":0}))?["root"]["nodeId"]
            .as_i64()
            .ok_or("no document".into())
    }
    fn node(&mut self, selector: &str) -> Outcome<i64> {
        let doc = self.document()?;
        self.cdp.call(
            "DOM.querySelector",
            json!({"nodeId":doc,"selector":selector}),
        )?["nodeId"]
            .as_i64()
            .ok_or("no nodeId".into())
    }
    fn has(&mut self, selector: &str) -> Outcome<bool> {
        Ok(self.node(selector)? != 0)
    }
    fn probe(&mut self, command: Value) -> Outcome<Value> {
        let node = self.node("html[data-probe-ready]")?;
        if node == 0 {
            return Err("probe not ready".into());
        }
        let id = self.cdp.next + 1;
        self.cdp.call("DOM.setAttributeValue",json!({"nodeId":node,"name":"data-probe-request","value":json!([id,command]).to_string()}))?;
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            let v = self.cdp.call("DOM.getAttributes", json!({"nodeId":node}))?;
            let attrs = v["attributes"].as_array().ok_or("missing attributes")?;
            if let Some(reply) = attrs
                .as_chunks::<2>()
                .0
                .iter()
                .find(|p| p[0] == "data-probe-reply")
                .and_then(|p| p[1].as_str())
            {
                let r: Value = serde_json::from_str(reply).map_err(|e| e.to_string())?;
                if r[0] == id {
                    return r[1]
                        .get("ok")
                        .cloned()
                        .ok_or_else(|| format!("probe {command}: {}", r[1]["error"]));
                }
            }
            pause(10);
        }
        Err(format!("probe timed out: {command}"))
    }
    fn count(&mut self, s: &str) -> Outcome<u64> {
        let doc = self.document()?;
        self.cdp
            .call("DOM.querySelectorAll", json!({"nodeId":doc,"selector":s}))?["nodeIds"]
            .as_array()
            .map(|v| v.len() as u64)
            .ok_or("missing node list".into())
    }
    fn wait(
        &mut self,
        label: &str,
        mut predicate: impl FnMut(&mut Ctx) -> Outcome<bool>,
    ) -> Outcome<()> {
        let deadline = Instant::now() + Duration::from_secs(12);
        loop {
            if predicate(self)? {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(format!("timed out waiting for {label}"));
            }
            pause(60);
        }
    }
    fn present(&mut self, s: &str, text: &str) -> Outcome<bool> {
        Ok(self.probe(json!(["present", s, text]))? == true)
    }
    fn wait_for(&mut self, s: &str, text: &str) -> Outcome<()> {
        self.wait(&format!("{s} {text}"), |c| c.present(s, text))
    }
    fn mouse(&mut self, kind: &str, x: f64, y: f64) -> Outcome<()> {
        self.cdp
            .call(
                "Input.dispatchMouseEvent",
                json!({"type": kind, "x": x, "y": y, "button": "left", "clickCount": 1, "buttons": if kind == "mousePressed" { 1 } else { 0 }}),
            )
            .map(|_| ())
    }

    fn click(&mut self, selector: &str, text: &str) -> Outcome<()> {
        self.click_nth(selector, text, false)
    }

    fn click_nth(&mut self, selector: &str, text: &str, last: bool) -> Outcome<()> {
        let started = Instant::now();
        let outcome = self.click_found(selector, text, last);
        if started.elapsed() > Duration::from_secs(2) {
            eprintln!(
                "slow click {selector} {text}: {} ms",
                started.elapsed().as_millis()
            );
        }
        outcome
    }

    fn click_found(&mut self, selector: &str, text: &str, last: bool) -> Outcome<()> {
        self.wait_for(selector, text)?;
        let mut point = Value::Null;
        for _ in 0..80 {
            point = self.probe(json!(["center", selector, text, last]))?;
            if point["ok"].as_bool() == Some(true) {
                break;
            }
            pause(80);
        }
        if point["ok"].as_bool() != Some(true) {
            return Err(format!(
                "{selector} {text} is covered by {}",
                point["hit"].as_str().unwrap_or("nothing")
            ));
        }
        let (x, y) = (
            point["x"].as_f64().unwrap_or(0.0),
            point["y"].as_f64().unwrap_or(0.0),
        );
        let t0 = Instant::now();
        self.mouse("mouseMoved", x, y)?;
        let t1 = t0.elapsed().as_millis();
        self.mouse("mousePressed", x, y)?;
        let t2 = t0.elapsed().as_millis();
        self.mouse("mouseReleased", x, y)?;
        if t0.elapsed() > Duration::from_secs(1) {
            eprintln!("mouse phases {t1} {t2} {}", t0.elapsed().as_millis());
        }
        pause(60);
        Ok(())
    }

    fn type_text(&mut self, text: &str) -> Outcome<()> {
        let started = Instant::now();
        let outcome = self.type_chars(text);
        if started.elapsed() > Duration::from_secs(2) {
            eprintln!("slow typing {text:?}: {} ms", started.elapsed().as_millis());
        }
        outcome
    }

    fn type_chars(&mut self, text: &str) -> Outcome<()> {
        for character in text.chars() {
            let value = character.to_string();
            self.cdp.call(
                "Input.dispatchKeyEvent",
                json!({"type": "keyDown", "text": value, "unmodifiedText": value, "key": value}),
            )?;
            self.cdp.call(
                "Input.dispatchKeyEvent",
                json!({"type": "keyUp", "key": value}),
            )?;
        }
        Ok(())
    }

    fn key(&mut self, key: &str, code: &str, virtual_code: u32, modifiers: u32) -> Outcome<()> {
        for kind in ["keyDown", "keyUp"] {
            self.cdp.call(
                "Input.dispatchKeyEvent",
                json!({"type": kind, "key": key, "code": code, "windowsVirtualKeyCode": virtual_code, "nativeVirtualKeyCode": virtual_code, "modifiers": modifiers}),
            )?;
        }
        pause(60);
        Ok(())
    }

    fn api(&mut self, path: &str, body: Option<Value>) -> Outcome<Value> {
        self.probe(json!(["api", path, body]))
    }
    fn goto_section(&mut self, section: &str) -> Outcome<()> {
        let selector = format!(".desktop-navigation [data-section='{section}']");
        self.click(&selector, "")?;
        self.wait("section active", |c| {
            c.has(&format!("{selector}[aria-current=page]"))
        })
    }
    fn errors_since(&mut self, from: usize) -> Vec<String> {
        let mut found = Vec::new();
        for event in &self.cdp.events[from.min(self.cdp.events.len())..] {
            let method = event["method"].as_str().unwrap_or("");
            let params = &event["params"];
            match method {
                "Runtime.exceptionThrown" => found.push(format!(
                    "exception: {}",
                    params["exceptionDetails"]["exception"]["description"]
                        .as_str()
                        .unwrap_or("unknown")
                )),
                "Runtime.consoleAPICalled" if params["type"] == "error" => {
                    found.push(format!("console.error: {}", params["args"]))
                }
                "Log.entryAdded" if params["entry"]["level"] == "error" => {
                    let entry = &params["entry"];
                    let url = entry["url"].as_str().unwrap_or("");
                    let text = entry["text"].as_str().unwrap_or("");
                    if !(url.ends_with("/api/save") && text.contains("409")) {
                        found.push(format!("log: {text} {url}"));
                    }
                }
                _ => {}
            }
        }
        found
    }

    fn mark(&mut self) -> usize {
        let _ = self.cdp.pump(Duration::from_millis(100));
        self.cdp.events.len()
    }
}

fn step(c: &mut Ctx, name: &str, f: impl FnOnce(&mut Ctx) -> Outcome<()>) -> Outcome<()> {
    let started = Instant::now();
    let result = f(c);
    let mark = c.mark();
    let result = match result {
        Ok(()) => {
            let errors = c.errors_since(c.seen);
            if errors.is_empty() {
                Ok(())
            } else {
                Err(format!("browser errors: {}", errors.join("; ")))
            }
        }
        Err(e) => Err(e),
    };
    c.seen = mark;
    let label = match &result {
        Ok(()) => "PASS".to_owned(),
        Err(_) => "FAIL".to_owned(),
    };
    println!(
        "{label} {name} ({} ms){}",
        started.elapsed().as_millis(),
        result
            .as_ref()
            .err()
            .map(|e| format!("\n     {e}"))
            .unwrap_or_default()
    );
    c.rows.push((name.to_owned(), result.clone()));
    result
}

fn expect(condition: bool, message: &str) -> Outcome<()> {
    if condition {
        Ok(())
    } else {
        Err(message.to_owned())
    }
}

pub fn free_port() -> Outcome<u16> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    listener
        .local_addr()
        .map(|a| a.port())
        .map_err(|e| e.to_string())
}

pub fn start_demo(binary: &Path, cleanup: &mut Cleanup) -> Outcome<(String, String)> {
    let port = free_port()?;
    let mut child = Command::new(binary)
        .arg("demo")
        .env("PORT", port.to_string())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .stdin(Stdio::null())
        .spawn()
        .map_err(|e| format!("demo could not start: {e}"))?;
    let stdout = child.stdout.take().ok_or("demo has no stdout")?;
    cleanup.children.push(child);
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if sender.send(line).is_err() {
                break;
            }
        }
    });
    let mut url = None;
    let mut home = None;
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && (url.is_none() || home.is_none()) {
        match receiver.recv_timeout(Duration::from_millis(200)) {
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err("demo exited before reporting startup".to_owned())
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Ok(line) => {
                if let Some(found) = line.split("http://").nth(1) {
                    url = Some(format!("http://{}", found.trim()));
                }
                if let Some(found) = line.strip_prefix("Test files: ") {
                    home = Some(found.trim().to_owned());
                }
            }
        }
    }
    std::thread::spawn(move || while receiver.recv().is_ok() {});
    Ok((
        url.ok_or("demo did not print its URL")?,
        home.ok_or("demo did not print its test files")?,
    ))
}

fn start_chrome(cleanup: &mut Cleanup) -> Outcome<Cdp> {
    let chrome = std::env::var("CHROME").unwrap_or_else(|_| DEFAULT_CHROME.to_owned());
    if !Path::new(&chrome).exists() {
        return Err(format!("Chrome not found at {chrome}. Set CHROME."));
    }
    let profile = std::env::temp_dir().join(unique("sv-browser-profile"));
    fs::create_dir_all(&profile).map_err(|e| e.to_string())?;
    cleanup.directories.push(profile.clone());
    let child = Command::new(&chrome)
        .args([
            "--headless=new",
            "--remote-debugging-port=0",
            "--no-first-run",
            "--no-default-browser-check",
            "--use-mock-keychain",
            "--disable-component-update",
            "--disable-extensions",
            "--disable-background-networking",
            "--window-size=1280,900",
            "about:blank",
        ])
        .arg(format!("--user-data-dir={}", profile.display()))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Chrome could not start: {e}"))?;
    cleanup.children.push(child);
    let active = profile.join("DevToolsActivePort");
    let deadline = Instant::now() + Duration::from_secs(30);
    let port = loop {
        if let Ok(text) = fs::read_to_string(&active) {
            if let Some(port) = text
                .lines()
                .next()
                .and_then(|l| l.trim().parse::<u16>().ok())
            {
                break port;
            }
        }
        if Instant::now() >= deadline {
            return Err("Chrome did not publish DevToolsActivePort".to_owned());
        }
        pause(100);
    };
    let mut path = None;
    while Instant::now() < deadline {
        if let Ok(body) = http_get(port, "/json/list", deadline) {
            if let Ok(Value::Array(targets)) = serde_json::from_str::<Value>(&body) {
                path = targets
                    .iter()
                    .find(|t| t["type"] == "page")
                    .and_then(|t| t["webSocketDebuggerUrl"].as_str())
                    .and_then(|u| u.split_once(&format!("127.0.0.1:{port}")))
                    .map(|(_, p)| p.to_owned());
            }
        }
        if path.is_some() {
            break;
        }
        pause(100);
    }
    let path = path.ok_or("Chrome did not publish a page target before the deadline")?;
    Ok(Cdp {
        ws: Ws::connect(port, &path)?,
        next: 0,
        events: Vec::new(),
        dialogs: Vec::new(),
        accept: true,
    })
}

fn external_edit(home: &str, relative: &str, from: &str, to: &str) -> Outcome<()> {
    let path = Path::new(home).join(relative);
    let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    expect(text.contains(from), "external edit target text not found")?;
    fs::write(&path, text.replacen(from, to, 1)).map_err(|e| e.to_string())
}

pub fn test(arguments: &[String]) -> Outcome<()> {
    let repl = arguments.iter().any(|a| a == "--repl");
    let base = root()?;
    let target = std::env::var("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| base.join("target"));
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
        &base,
    )?;
    let binary = target.join("release").join("skill-visualizer");
    let mut cleanup = Cleanup {
        children: Vec::new(),
        directories: Vec::new(),
    };
    let (url, home) = start_demo(&binary, &mut cleanup)?;
    println!("demo: {url} home: {home}");
    let cdp = start_chrome(&mut cleanup)?;
    let mut ctx = Ctx {
        cdp,
        base: url,
        home,
        rows: Vec::new(),
        seen: 0,
    };
    for domain in ["Page", "Runtime", "Log", "Network", "DOM"] {
        ctx.cdp.call(&format!("{domain}.enable"), json!({}))?;
    }
    ctx.cdp.call(
        "Emulation.setFocusEmulationEnabled",
        json!({"enabled": true}),
    )?;
    if repl {
        return explore(&mut ctx);
    }
    let outcome = scenarios(&mut ctx);
    let failed: Vec<&str> = ctx
        .rows
        .iter()
        .filter(|(_, r)| r.is_err())
        .map(|(n, _)| n.as_str())
        .collect();
    println!(
        "\n{} checks, {} passed, {} failed",
        ctx.rows.len(),
        ctx.rows.len() - failed.len(),
        failed.len()
    );
    outcome
}

fn explore(ctx: &mut Ctx) -> Outcome<()> {
    let navigate = format!("{}/probe.html", ctx.base);
    ctx.cdp.call("Page.navigate", json!({"url": navigate}))?;
    pause(1500);
    ctx.wait("probe", |c| c.has("html[data-probe-ready]"))?;
    let stdin = std::io::stdin();
    for line in stdin.lock().lines().map_while(Result::ok) {
        let line = line.trim().to_owned();
        if line.is_empty() {
            continue;
        }
        let outcome = if let Some(rest) = line.strip_prefix("click ") {
            let (selector, text) = rest.split_once('|').unwrap_or((rest, ""));
            let started = Instant::now();
            ctx.click(selector, text)
                .map(|_| json!(started.elapsed().as_millis()))
        } else if let Some(rest) = line.strip_prefix("type ") {
            ctx.type_text(rest).map(|_| Value::Null)
        } else if let Some(rest) = line.strip_prefix("press ") {
            let started = Instant::now();
            let parts: Vec<&str> = rest.split(' ').collect();
            let r = ctx.key(
                parts[0],
                parts[0],
                parts[1].parse().unwrap_or(0),
                parts.get(2).and_then(|m| m.parse().ok()).unwrap_or(0),
            );
            r.map(|_| json!(started.elapsed().as_millis()))
        } else if let Some(rest) = line.strip_prefix("mkskill ") {
            let dir = Path::new(&ctx.home).join(rest);
            fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            fs::write(
                dir.join("SKILL.md"),
                "---\nname: repl-new\ndescription: \"x\"\n---\n\nBody\n",
            )
            .map(|_| json!("ok"))
            .map_err(|e| e.to_string())
        } else if let Some(rest) = line.strip_prefix("home ") {
            Ok(json!(format!("{}/{rest}", ctx.home)))
        } else {
            serde_json::from_str(&line)
                .map_err(|e| e.to_string())
                .and_then(|command| ctx.probe(command))
        };
        match outcome {
            Ok(value) => println!("{value}"),
            Err(e) => println!("ERR {e}"),
        }
        let _ = ctx.cdp.pump(Duration::from_millis(50));
    }
    Ok(())
}

const PLAN: &str = "dotfiles/work/agents/skills/plan-release/SKILL.md";

impl Ctx {
    fn set_select(&mut self, selector: &str, value: &str) -> Outcome<()> {
        self.probe(json!(["select", selector, value])).map(|_| ())
    }
    fn reload(&mut self) -> Outcome<()> {
        let mark = self.cdp.events.len();
        self.cdp.call("Page.reload", json!({}))?;
        self.wait("new document", |c| {
            c.cdp.pump(Duration::from_millis(50))?;
            Ok(c.cdp.events[mark..]
                .iter()
                .any(|v| v["method"] == "Page.frameNavigated"))
        })?;
        self.wait(
            "app boot",
            |c| Ok(c.has(".nav-button")? && !c.has(".boot")?),
        )?;
        self.wait("catalog scan finished", |c| c.has("#scan-status[hidden]"))
    }
    fn text_of(&mut self, s: &str) -> Outcome<String> {
        self.probe(json!(["text", s]))?
            .as_str()
            .map(str::to_owned)
            .ok_or("expected text".into())
    }
    fn settle(&mut self) -> Outcome<()> {
        for _ in 0..20 {
            if !self.has("dialog[open]")? {
                return Ok(());
            }
            self.key("Escape", "Escape", 27, 0)?;
            pause(100);
        }
        Err("dialogs did not close".into())
    }
    fn open_skill(&mut self, name: &str) -> Outcome<()> {
        self.settle()?;
        self.goto_section("personal")?;
        self.click(".skill-row", name)?;
        self.wait("file dialog", |c| {
            Ok(c.has("#file-dialog[open]")? && c.text_of("#detail-title")?.contains(name))
        })
    }
    fn begin_edit(&mut self) -> Outcome<()> {
        self.click("#file-dialog [data-action=edit]", "")?;
        self.wait("editor focus", |c| c.has("#editor:focus"))
    }
    fn append_to_editor(&mut self, text: &str) -> Outcome<()> {
        self.probe(json!(["range"]))?;
        self.type_text(text)
    }
    fn save_shortcut(&mut self) -> Outcome<()> {
        self.key("s", "KeyS", 83, 4)?;
        self.wait("review dialog", |c| {
            Ok(c.text_of("#dialog-title")? == "Review changes")
        })
    }

    fn more_actions(&mut self, label: &str) -> Outcome<()> {
        if !self.present("#file-dialog button", label)? {
            self.click("#file-dialog summary", "More actions")?;
        }
        self.click("#file-dialog button", label)
    }

    fn read_plan(&self) -> Outcome<String> {
        fs::read_to_string(Path::new(&self.home).join(PLAN)).map_err(|e| e.to_string())
    }
}

fn scenarios(c: &mut Ctx) -> Outcome<()> {
    let url = format!("{}/", c.base);
    step(c, "boot without console errors", |c| {
        c.cdp.call("Page.navigate", json!({"url": url}))?;
        c.wait("app boot", |c| c.has(".nav-button"))?;
        c.cdp.call(
            "Page.navigate",
            json!({"url":format!("{}/probe.html",c.base)}),
        )?;
        c.wait("instrumented app", |c| {
            Ok(c.has("html[data-probe-ready]")? && c.has(".nav-button")?)
        })?;
        expect(!c.has(".boot")?, "boot screen still present")?;
        let title = c.text_of("#section-title")?;
        expect(title == "My skills", &format!("first section is {title}"))
    })?;
    step(c, "CSP allows wasm and nothing is violated", |c| {
        let headers = c.probe(json!(["headers"]))?;
        let csp = headers["csp"].as_str().unwrap_or("");
        expect(
            csp.contains("'wasm-unsafe-eval'"),
            &format!("CSP lacks wasm-unsafe-eval: {csp}"),
        )?;
        expect(
            !csp.contains("'unsafe-eval'") && !csp.contains("'unsafe-inline'"),
            "CSP allows unsafe-eval or unsafe-inline",
        )?;
        expect(
            headers["wasm"] == "application/wasm",
            &format!("wasm type {}", headers["wasm"]),
        )?;
        expect(
            headers["script"]
                .as_str()
                .unwrap_or("")
                .starts_with("text/javascript"),
            &format!("script type {}", headers["script"]),
        )?;
        expect(
            headers["wasm_bytes"].as_u64().unwrap_or(0) > 100_000,
            "wasm body too small",
        )?;
        let violations = c.probe(json!(["csp"]))?;
        expect(
            violations.as_array().is_some_and(|a| a.is_empty()),
            &format!("CSP violations: {violations}"),
        )?;
        let demo = c.api("/api/session", None)?;
        expect(demo["status"] == 200, "session endpoint failed")
    })?;
    step(c, "five sections navigate", |c| {
        for (section, title) in [
            ("projects", "Projects"),
            ("instructions", "Instructions"),
            ("plugins", "Plugins & system"),
            ("retired", "Retired"),
            ("personal", "My skills"),
        ] {
            c.goto_section(section)?;
            c.wait(title, |c| Ok(c.text_of("#section-title")? == title))?;
            let current = c.count(".desktop-navigation [aria-current=\"page\"]")? == 1;
            expect(
                current,
                &format!("{section}: aria-current count is not one"),
            )?;
        }
        Ok(())
    })?;
    step(c, "search typing filters the list", |c| {
        c.goto_section("personal")?;
        c.wait("all skills", |c| Ok(c.count(".skill-row")? >= 5))?;
        c.click("#search", "")?;
        c.type_text("plan")?;
        c.wait("plan-release first", |c| {
            Ok(c.count(".skill-row")? >= 1
                && c.count(".skill-row")? < 5
                && c.text_of(".skill-row")?.starts_with("plan-release"))
        })?;
        c.type_text("zzz")?;
        c.wait("no match", |c| Ok(c.count(".skill-row")? == 0))?;
        c.click("[data-action=\"clear-filters\"]", "")?;
        c.wait("all again", |c| Ok(c.count(".skill-row")? >= 5))?;
        let value = c.probe(json!(["value", "#search"]))?;
        expect(value == "", "search box not cleared")
    })?;
    step(c, "filters panel narrows by tag and clears", |c| {
        c.api("/api/overview", None).map(|_| ())?;
        c.click("#filter-trigger", "")?;
        c.wait("panel open", |c| {
            Ok(c.has("#filter-trigger[aria-expanded=true]")? && c.present("#tag-filter", "")?)
        })?;
        c.set_select("#tag-filter", "review")?;
        c.wait("tag filter", |c| {
            Ok(c.count(".skill-row")? == 1
                && c.text_of(".skill-row")?.starts_with("review-pr")
                && c.present(".filter-chip", "review")?)
        })?;
        c.click("[data-action=\"clear-filters\"]", "")?;
        c.wait("cleared", |c| Ok(c.count(".skill-row")? >= 5))?;
        c.click("#filter-trigger", "")?;
        c.wait("panel closed", |c| {
            c.has("#filter-trigger[aria-expanded=false]")
        })
    })?;
    step(c, "project tree, list toggle, expand and collapse", |c| {
        c.goto_section("projects")?;
        c.click("[data-action=\"open-project\"]", "")?;
        c.wait_for("#filter-trigger", "")?;
        c.click("[data-action=\"expand-all\"]", "")?;
        c.wait("all expanded", |c| {
            Ok(c.count("#library-list details:not([open])")? == 0
                && c.count("#library-list details")? >= 3)
        })?;
        c.click("[data-action=\"collapse-all\"]", "")?;
        c.wait("all collapsed", |c| {
            Ok(c.count("#library-list details[open]")? == 0)
        })?;
        c.click("[data-action=\"view\"][data-view=\"list\"]", "")?;
        c.wait("list view", |c| {
            Ok(c.count("#library-list details")? == 0
                && c.count(".skill-row")? >= 3
                && c.has("[data-view=\"list\"][aria-pressed=true]")?)
        })?;
        c.click("[data-action=\"view\"][data-view=\"tree\"]", "")?;
        c.wait("tree view", |c| {
            Ok(c.count("#library-list details")? >= 3
                && c.has("[data-view=\"tree\"][aria-pressed=true]")?)
        })?;
        c.click("[data-action=\"expand-all\"]", "")?;
        c.click("button.skill-row", "test-api")?;
        c.wait("project skill dialog", |c| c.has("#file-dialog[open]"))?;
        c.settle()
    })?;
    step(c, "open a skill in the dialog", |c| {
        c.open_skill("plan-release")?;
        let body = c.text_of("#file-dialog")?;
        expect(
            body.contains("Prepare a release checklist") && body.contains("Edit file"),
            "skill detail is incomplete",
        )?;
        let modal = c.has("#file-dialog:modal")?;
        expect(modal, "file dialog is not modal")
    })?;
    step(c, "edit then Cmd-S shows a review diff", |c| {
        c.begin_edit()?;
        c.append_to_editor("\nBROWSER-EDIT-ONE")?;
        c.wait("dirty status", |c| {
            Ok(c.text_of("#edit-status")? == "Unsaved changes")
        })?;
        c.save_shortcut()?;
        let diff = c.probe(json!([
            "contains",
            "#dialog .diff-line.add",
            "BROWSER-EDIT-ONE"
        ]))? == true;
        expect(diff, "diff does not show the added line")
    })?;
    step(c, "save writes the file and closes the editor", |c| {
        c.click("#dialog [data-dialog=\"save\"]", "")?;
        c.wait("saved toast", |c| {
            Ok(c.text_of("#toast")?.starts_with("Changes saved"))
        })?;
        c.wait("editor gone", |c| Ok(!c.has("#editor")?))?;
        expect(
            c.read_plan()?.contains("BROWSER-EDIT-ONE"),
            "file on disk lacks the edit",
        )
    })?;
    step(c, "external edit then save shows the conflict UI", |c| {
        c.begin_edit()?;
        c.append_to_editor("\nBROWSER-DRAFT-TWO")?;
        external_edit(&c.home.clone(), PLAN, "Run tests.", "Run external tests.")?;
        c.save_shortcut()?;
        c.click("#dialog [data-dialog=\"save\"]", "")?;
        c.wait("conflict dialog", |c| {
            Ok(c.text_of("#dialog-title")? == "The file changed outside the app")
        })?;
        let compare = c.has("#dialog .diff-line.add")?
            && c.has("#dialog .diff-line.remove")?
            && c.text_of("#dialog")?.contains("Your draft is intact");
        expect(compare, "conflict compare is missing")?;
        let draft = c.probe(json!(["value", "#editor"]))?;
        expect(
            draft.as_str().unwrap_or("").contains("BROWSER-DRAFT-TWO"),
            "draft lost behind the conflict dialog",
        )?;
        let disk = c.read_plan()?;
        expect(
            disk.contains("Run external tests.") && !disk.contains("BROWSER-DRAFT-TWO"),
            "conflict overwrote the external edit",
        )
    })?;
    step(c, "conflict reload uses the current version as base", |c| {
        c.click("#dialog [data-dialog=\"conflict-base\"]", "")?;
        c.wait("review", |c| {
            Ok(c.text_of("#dialog-title")? == "Review changes")
        })?;
        c.click("#dialog [data-dialog=\"save\"]", "")?;
        c.wait("saved", |c| {
            Ok(c.text_of("#toast")?.starts_with("Changes saved"))
        })?;
        expect(
            c.read_plan()?.contains("BROWSER-DRAFT-TWO"),
            "reviewed draft was not saved",
        )
    })?;
    step(
        c,
        "history lists versions and restores one into the editor",
        |c| {
            c.more_actions("View history")?;
            c.wait("history rows", |c| Ok(c.count(".history-row")? >= 2))?;
            let rows = c.count(".history-row")?;
            expect(rows >= 2, "history has fewer than two versions")?;
            c.click_nth("[data-action=\"revision\"]", "", true)?;
            c.wait("revision review", |c| {
                Ok(c.text_of("#dialog-title")? == "Review previous version"
                    && c.has("#dialog .diff-line")?)
            })?;
            c.click("#dialog [data-dialog=\"load-revision\"]", "")?;
            c.wait("editor", |c| c.has("#editor"))?;
            let value = c.probe(json!(["value", "#editor"]))?;
            let value = value.as_str().unwrap_or("");
            expect(
                !value.contains("BROWSER-DRAFT-TWO") && !value.contains("BROWSER-EDIT-ONE"),
                "editor does not hold an older version",
            )?;
            c.click("[data-action=\"cancel-edit\"]", "")?;
            c.wait("editor closed", |c| Ok(!c.has("#editor")?))?;
            expect(
                !c.cdp.dialogs.is_empty(),
                "discarding a dirty draft did not ask for confirmation",
            )?;
            expect(
                c.read_plan()?.contains("BROWSER-DRAFT-TWO"),
                "loading a revision changed the file before saving",
            )
        },
    )?;
    step(c, "a late favorite leaves the next detail intact", |c| {
        let button = "#file-dialog [data-action=favorite]";
        c.open_skill("prepare-meeting")?;
        expect(
            c.has("#file-dialog [data-action=favorite][aria-pressed=false]")?,
            "prepare-meeting already starred",
        )?;
        let mark = c.cdp.events.len();
        c.cdp.call("Fetch.enable",json!({"patterns":[{"urlPattern":format!("{}/api/metadata",c.base),"requestStage":"Response"}]}))?;
        c.click(button, "")?;
        c.wait("metadata response held", |c| {
            c.cdp.pump(Duration::from_millis(50))?;
            Ok(c.cdp.events[mark..].iter().any(|e| {
                e["method"] == "Fetch.requestPaused" && e["params"]["responseStatusCode"] == 200
            }))
        })?;
        let request = c.cdp.events[mark..]
            .iter()
            .find(|e| e["method"] == "Fetch.requestPaused")
            .ok_or("metadata response missing")?["params"]["requestId"]
            .clone();
        c.open_skill("write-documentation")?;
        c.probe(json!(["bookmark", button]))?;
        expect(
            c.has("#file-dialog [data-action=favorite][aria-pressed=false]")?,
            "write-documentation already starred",
        )?;
        c.cdp
            .call("Fetch.continueRequest", json!({"requestId":request}))?;
        c.cdp.call("Fetch.disable", json!({}))?;
        c.wait("prepare-meeting row updated", |c| {
            Ok(c.probe(json!(["starred", "prepare-meeting"]))? == true)
        })?;
        expect(
            c.probe(json!(["same", button]))? == true
                && c.has("#file-dialog [data-action=favorite][aria-pressed=false]")?,
            "the late response changed or rebuilt write-documentation's favorite button",
        )?;
        let overview = c.api("/api/overview", None)?;
        let skills = overview["data"]["skills"]
            .as_array()
            .ok_or("missing skills")?;
        for (name, favorite) in [("prepare-meeting", true), ("write-documentation", false)] {
            expect(
                skills
                    .iter()
                    .any(|s| s["name"] == name && s["favorite"] == favorite),
                &format!("unexpected persisted favorite for {name}"),
            )?;
        }
        Ok(())
    })?;
    step(c, "favorite toggle persists", |c| {
        c.open_skill("plan-release")?;
        let before = c.has("#file-dialog [data-action=\"favorite\"][aria-pressed=true]")?;
        expect(!before, "plan-release starts as a favorite")?;
        c.click("#file-dialog [data-action=\"favorite\"]", "")?;
        c.wait("favorite set", |c| {
            c.has("#file-dialog [data-action=\"favorite\"][aria-pressed=true]")
        })?;
        let overview = c.api("/api/overview", None)?;
        let saved = overview["data"]["skills"]
            .as_array()
            .and_then(|skills| skills.iter().find(|s| s["name"] == "plan-release"))
            .map(|s| s["favorite"] == true)
            .unwrap_or(false);
        expect(saved, "favorite is not in the library overview")?;
        c.settle()?;
        c.click(
            "[data-action=\"local-filter\"][data-filter=\"favorites\"]",
            "",
        )
        .or_else(|_| c.click("[data-action=\"local-filter\"]", "Favorites"))?;
        c.wait("favorites list", |c| {
            Ok(c.probe(json!(["contains", ".skill-row", "plan-release"]))? == true)
        })?;
        c.click("[data-action=\"local-filter\"]", "All")
    })?;
    step(
        c,
        "tag edit through the library API shows in the tag filter after reload",
        |c| {
            let overview = c.api("/api/overview", None)?;
            let id = overview["data"]["skills"]
                .as_array()
                .and_then(|skills| skills.iter().find(|s| s["name"] == "plan-release"))
                .map(|s| s["id"].clone())
                .ok_or("plan-release missing from overview")?;
            let saved = c.api(
                "/api/metadata",
                Some(
                    json!({"id": id, "category": "Ops", "tags": ["browser-tag"], "favorite": true}),
                ),
            )?;
            expect(saved["status"] == 200, &format!("metadata failed: {saved}"))?;
            c.reload()?;
            c.click("#filter-trigger", "")?;
            c.wait("tag option", |c| {
                c.has("#tag-filter option[value=browser-tag]")
            })?;
            c.set_select("#tag-filter", "browser-tag")?;
            c.wait("tag filtered", |c| Ok(c.count(".skill-row")? == 1))?;
            c.click("[data-action=\"clear-filters\"]", "")?;
            c.click("#filter-trigger", "")
        },
    )?;
    step(c, "plugin files load lazily and preview read-only", |c| {
        c.goto_section("plugins")?;
        c.wait_for("#library-list summary", "example")?;
        expect(
            !c.has("[data-action=\"plugin-file\"]")?,
            "plugin files were loaded before the plugin was opened",
        )?;
        c.click("#library-list summary", "example")?;
        c.wait("plugin files", |c| {
            c.present("[data-action=\"plugin-file\"]", "README.md")
        })?;
        c.click("[data-action=\"plugin-file\"]", "README.md")?;
        c.wait("preview", |c| {
            Ok(c.has("#dialog[open]")? && c.text_of("#dialog")?.contains("Read-only"))
        })?;
        let editable = c.has("#dialog textarea, #dialog input, #dialog [data-action=\"edit\"]")?;
        expect(!editable, "plugin preview has editing controls")?;
        c.settle()
    })?;
    step(
        c,
        "projects chooser hides file controls until a project opens",
        |c| {
            c.goto_section("projects")?;
            c.wait_for("#project-picker [data-action=\"open-project\"]", "")?;
            let controls = c.has(
                "#filter-trigger, #search, .skill-row, #library-list, [data-action=\"view\"]",
            )?;
            expect(
                !controls,
                "file controls are visible before choosing a project",
            )?;
            c.click("[data-action=\"open-project\"]", "my-app")?;
            c.wait_for("#filter-trigger", "")?;
            let title = c.text_of("#section-title")?;
            expect(title == "my-app", &format!("project title {title}"))?;
            let root_open = c.probe(json!(["first-open", "#library-list details"]))? == true;
            expect(root_open, "project root folder is not open on entry")?;
            c.click("[data-action=\"project-picker\"]", "")?;
            c.wait_for("#project-picker", "")
        },
    )?;
    step(c, "settings tabs follow arrow keys", |c| {
        c.settle()?;
        c.click("[data-action=\"library-settings\"]", "")?;
        c.wait("settings", |c| Ok(c.count("#dialog [role=\"tab\"]")? == 2))?;
        c.click("#dialog [role=\"tab\"][aria-selected=\"true\"]", "")?;
        c.key("ArrowRight", "ArrowRight", 39, 0)?;
        c.wait("second tab", |c| {
            Ok(
                c.has("#dialog [role=tab]:nth-child(2)[aria-selected=true]")?
                    && c.has("#dialog [role=tab]:nth-child(2):focus")?,
            )
        })?;
        c.key("ArrowLeft", "ArrowLeft", 37, 0)?;
        c.wait("first tab", |c| {
            c.has("#dialog [role=tab]:nth-child(1)[aria-selected=true]")
        })?;
        c.key("End", "End", 35, 0)?;
        c.wait("last tab", |c| {
            c.has("#dialog [role=tab]:nth-child(2)[aria-selected=true]")
        })?;
        c.key("Home", "Home", 36, 0)?;
        c.wait("home tab", |c| {
            c.has("#dialog [role=tab]:nth-child(1)[aria-selected=true]")
        })?;
        c.key("Escape", "Escape", 27, 0)?;
        c.wait("closed", |c| Ok(!c.has("#dialog[open]")?))
    })?;
    step(c, "create skill dialog creates a skill", |c| {
        c.settle()?;
        c.goto_section("personal")?;
        c.click("[data-action=\"new-skill\"]", "")?;
        c.wait("create form", |c| c.has("#create-form"))?;
        c.click("#create-form [name=\"name\"]", "")?;
        c.type_text("browser-made")?;
        c.click("#create-form [name=\"description\"]", "")?;
        c.type_text("Created by the browser test.")?;
        c.click("#create-form [name=\"body\"]", "")?;
        c.type_text("Check the page.")?;
        c.wait("similar scan", |c| {
            Ok(c.has("#create-preview")?
                && c.text_of("#create-preview")?.contains("Check the page"))
        })?;
        c.click("#create-form [type=\"submit\"]", "")?;
        c.wait("created and opened", |c| {
            Ok(!c.has("#dialog[open]")?
                && c.probe(json!(["contains", ".skill-row", "browser-made"]))? == true
                && c.has("#file-dialog[open]")?
                && c.text_of("#detail-title")?.contains("browser-made"))
        })?;
        let on_disk = Path::new(&c.home)
            .join("dotfiles/work/agents/skills/browser-made/SKILL.md")
            .exists();
        expect(on_disk, "created skill file is missing on disk")
    })?;
    step(c, "copy makes a separate personal skill", |c| {
        c.open_skill("review-pr")?;
        c.more_actions("Create personal copy")?;
        c.wait("copy form", |c| c.has("#create-form"))?;
        let name = c.probe(json!(["value", "#create-form [name=\"name\"]"]))?;
        expect(
            name.as_str().unwrap_or("").starts_with("review-pr"),
            &format!("copy name is {name}"),
        )?;
        c.click("#create-form [type=\"submit\"]", "")?;
        c.wait("copy exists and opened", |c| {
            Ok(!c.has("#dialog[open]")?
                && c.count(".skill-row")? >= 9
                && c.has("#file-dialog[open]")?
                && c.text_of("#detail-title")?.starts_with("review-pr"))
        })?;
        c.settle()
    })?;
    step(c, "retire then restore a skill", |c| {
        c.open_skill("browser-made")?;
        c.more_actions("Retire skill")?;
        c.wait("retire dialog", |c| {
            Ok(c.text_of("#dialog-title")? == "Retire browser-made")
        })?;
        c.click("#dialog [data-dialog=\"retire\"]", "")?;
        c.wait("retired", |c| {
            Ok(c.probe(json!(["contains", ".skill-row", "browser-made"]))? == false)
        })?;
        c.goto_section("retired")?;
        c.wait_for(".archive-row", "browser-made")?;
        c.click("[data-action=\"restore-skill\"]", "")?;
        c.wait("restore dialog", |c| {
            Ok(c.text_of("#dialog-title")? == "Restore skill")
        })?;
        c.click("#dialog [data-dialog=\"restore-skill\"]", "")?;
        c.wait("restored and opened", |c| {
            Ok(!c.has("#dialog[open]")?
                && c.has("#file-dialog[open]")?
                && c.text_of("#detail-title")?.contains("browser-made"))
        })?;
        c.settle()?;
        c.wait_for(".skill-row", "browser-made")
    })?;
    step(c, "hostile description renders as text", |c| {
        let made = c.api(
            "/api/create-skill",
            Some(json!({
                "name": "xss-probe",
                "description": "<img src=x onerror=window.__pwn=1> <script>window.__pwn=2</script>",
                "body": "Body with <b>markup</b> and [link](javascript:window.__pwn=3)."
            })),
        )?;
        expect(
            made["status"] == 200,
            &format!("create-skill failed: {made}"),
        )?;
        c.settle()?;
        c.goto_section("personal")?;
        c.click("[data-action=\"refresh\"]", "")?;
        c.wait_for(".skill-row", "xss-probe")?;
        let in_list = c.probe(json!([
            "contains",
            ".skill-row",
            "<img src=x onerror=window.__pwn=1>"
        ]))? == true;
        expect(
            in_list,
            "description is not shown as literal text in the list",
        )?;
        c.click(".skill-row", "xss-probe")?;
        c.wait("detail", |c| c.has("#file-dialog[open]"))?;
        pause(300);
        let injected =
            c.has("img[src=\"x\"], #app img, dialog img, dialog script, #app script, [onerror]")?;
        expect(!injected, "markup produced live elements")?;
        let pwned = c.probe(json!(["pwned"]))?;
        expect(pwned == false, "injected script ran")?;
        let link = c.has("#file-dialog a[href^='javascript:' i]")?;
        expect(!link, "javascript: link was rendered")?;
        c.settle()
    })?;
    step(c, "dirty draft prevents beforeunload", |c| {
        c.open_skill("plan-release")?;
        let clean = c.probe(json!(["beforeunload"]))? == true;
        expect(!clean, "clean state prevents unload")?;
        c.begin_edit()?;
        let still_clean = c.probe(json!(["beforeunload"]))? == true;
        expect(!still_clean, "unchanged editor prevents unload")?;
        c.append_to_editor(" draft")?;
        let dirty = c.probe(json!(["beforeunload"]))? == true;
        expect(dirty, "dirty draft does not prevent unload")
    })?;
    step(
        c,
        "background refresh keeps the draft, cursor and focus",
        |c| {
            c.probe(json!(["range", 10, 18]))?;
            let before = c.probe(json!(["editor"]))?;
            let dir = Path::new(&c.home).join(".agents/skills/background-new");
            fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            fs::write(
                dir.join("SKILL.md"),
                "---\nname: background-new\ndescription: \"Added while editing.\"\n---\n\nBody\n",
            )
            .map_err(|e| e.to_string())?;
            c.probe(json!(["click", "[data-action=refresh]"]))?;
            c.wait("list updated behind the dialog", |c| {
                Ok(c.probe(json!(["contains", ".skill-row", "background-new"]))? == true)
            })?;
            pause(500);
            let after = c.probe(json!(["editor"]))?;
            expect(after["value"] == before["value"], "textarea value changed")?;
            expect(
                after["start"] == before["start"] && after["end"] == before["end"],
                &format!("selection moved: {before} -> {after}"),
            )?;
            expect(after["focused"] == true, "textarea lost focus")
        },
    )?;
    step(
        c,
        "cancel edit discards the draft after confirmation",
        |c| {
            c.click("[data-action=\"cancel-edit\"]", "")?;
            c.wait("editor closed", |c| Ok(!c.has("#editor")?))?;
            c.settle()
        },
    )?;
    step(
        c,
        "inline instruction editor survives a background refresh",
        |c| {
            c.settle()?;
            c.goto_section("instructions")?;
            c.click("[data-action=\"expand-all\"]", "")?;
            c.click(".skill-row", "CLAUDE.md")?;
            c.click("#detail [data-action=\"edit\"]", "")?;
            c.wait("editor focus", |c| c.has("#editor:focus"))?;
            c.append_to_editor(" inline-draft")?;
            c.probe(json!(["range", 3, 9]))?;
            let before = c.probe(json!(["editor"]))?;
            let dir = Path::new(&c.home).join(".claude/skills/inline-new");
            fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            fs::write(
                dir.join("SKILL.md"),
                "---\nname: inline-new\ndescription: \"Added while editing.\"\n---\n\nBody\n",
            )
            .map_err(|e| e.to_string())?;
            c.probe(json!(["click", "[data-action=\"refresh\"]"]))?;
            c.wait("scan finished with the new skill", |c| {
                Ok(c.api("/api/catalog", None)?["data"]["skills"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|v| v["name"] == "inline-new"))
                    && c.has("#scan-status[hidden]")?)
            })?;
            pause(400);
            let after = c.probe(json!(["editor"]))?;
            expect(after["value"] == before["value"], "textarea value changed")?;
            expect(
                after["start"] == before["start"] && after["end"] == before["end"],
                &format!("selection moved: {before} -> {after}"),
            )?;
            expect(after["focused"] == true, "textarea lost focus")?;
            c.click("[data-action=\"cancel-edit\"]", "")?;
            c.wait("editor closed", |c| Ok(!c.has("#editor")?))
        },
    )?;
    step(
        c,
        "narrow viewport lays out without horizontal overflow",
        |c| {
            c.settle()?;
            c.cdp.call(
                "Emulation.setDeviceMetricsOverride",
                json!({"width": 390, "height": 800, "deviceScaleFactor": 1, "mobile": false}),
            )?;
            c.reload()?;
            c.wait_for("#section-select", "")?;
            let metrics = c.probe(json!(["metrics"]))?;
            expect(
                metrics["scroll"].as_u64() <= metrics["inner"].as_u64()
                    && metrics["body"].as_u64() <= metrics["inner"].as_u64(),
                &format!("horizontal overflow: {metrics}"),
            )?;
            expect(
                metrics["select"] == true && metrics["nav"] == false,
                &format!("mobile navigation is wrong: {metrics}"),
            )?;
            c.set_select("#section-select", "projects")?;
            c.wait("projects", |c| {
                Ok(c.text_of("#section-title")? == "Projects")
            })?;
            let m = c.probe(json!(["metrics"]))?;
            let again = m["scroll"].as_f64() <= m["inner"].as_f64();
            expect(again, "overflow after switching section")?;
            c.cdp
                .call("Emulation.clearDeviceMetricsOverride", json!({}))?;
            Ok(())
        },
    )?;
    step(c, "no console errors during the whole run", |c| {
        let errors = c.errors_since(0);
        expect(errors.is_empty(), &errors.join("; "))
    })?;
    Ok(())
}
