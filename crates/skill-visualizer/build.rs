use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use wasm_bindgen_cli_support::Bindgen;

fn mime(name: &str) -> &'static str {
    match Path::new(name).extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("svg") => "image/svg+xml",
        _ => "application/octet-stream",
    }
}

fn collect(base: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .expect("read bindgen output")
        .map(|e| e.expect("entry").path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect(base, &path, out);
        } else {
            let name = path
                .strip_prefix(base)
                .expect("relative")
                .to_string_lossy()
                .replace('\\', "/");
            out.push((name, path));
        }
    }
}

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let root = manifest.join("..").join("..");
    let out = PathBuf::from(env::var("OUT_DIR").expect("out dir"));
    for watched in [
        "public/index.html",
        "public/style.css",
        "crates/sv-web",
        "crates/sv-view",
        "crates/sv-browser-probe",
    ] {
        println!("cargo:rerun-if-changed={}", root.join(watched).display());
    }
    println!("cargo:rerun-if-changed=build.rs");

    let web_target = out.join("web-target");
    let mut command = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    command.args([
        "build",
        "--release",
        "--locked",
        "--target",
        "wasm32-unknown-unknown",
        "-p",
        "sv-web",
    ]);
    let probe = env::var_os("CARGO_FEATURE_BROWSER_PROBE").is_some();
    if probe {
        command.args(["-p", "sv-browser-probe"]);
    }
    command
        .args(["--manifest-path"])
        .arg(root.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(&web_target);
    for (key, _) in env::vars_os() {
        let key = key.to_string_lossy().into_owned();
        let leaked = matches!(
            key.as_str(),
            "RUSTFLAGS"
                | "CARGO_ENCODED_RUSTFLAGS"
                | "RUSTDOCFLAGS"
                | "CARGO_ENCODED_RUSTDOCFLAGS"
                | "CARGO_TARGET_DIR"
                | "CARGO_BUILD_TARGET"
                | "RUSTC_WORKSPACE_WRAPPER"
                | "CARGO_MAKEFLAGS"
                | "CARGO_PRIMARY_PACKAGE"
                | "TARGET"
                | "HOST"
                | "PROFILE"
                | "OPT_LEVEL"
                | "DEBUG"
                | "NUM_JOBS"
                | "OUT_DIR"
        ) || key.starts_with("CARGO_CFG_")
            || key.starts_with("CARGO_FEATURE_")
            || key.starts_with("CARGO_PKG_")
            || key.starts_with("CARGO_MANIFEST_");
        if leaked {
            command.env_remove(key);
        }
    }
    let status = command.status().expect("run cargo to build sv-web");
    assert!(status.success(), "building sv-web for wasm32 failed");

    let wasm = web_target
        .join("wasm32-unknown-unknown")
        .join("release")
        .join("sv_web.wasm");
    let bindgen_out = out.join("web");
    let _ = fs::remove_dir_all(&bindgen_out);
    fs::create_dir_all(&bindgen_out).expect("create web output");
    let generate = |wasm: &Path, name: &str| {
        Bindgen::new()
            .input_path(wasm)
            .out_name(name)
            .deno(true)
            .expect("self-starting ES module")
            .typescript(false)
            .generate(&bindgen_out)
            .expect("wasm-bindgen");
    };
    generate(&wasm, "sv_web");
    if probe {
        generate(&wasm.with_file_name("sv_browser_probe.wasm"), "probe");
        let index = fs::read_to_string(root.join("public/index.html")).expect("index");
        let fixture = index.replace("<script type=\"module\"", "<script type=\"module\" src=\"/probe.js\"></script><script type=\"application/sv-probe-entry\"");
        fs::write(bindgen_out.join("probe.html"), fixture).expect("probe document");
    }
    let mut files = Vec::new();
    collect(&bindgen_out, &bindgen_out, &mut files);
    files.push(("app.js".into(), bindgen_out.join("sv_web.js")));
    files.push(("index.html".into(), root.join("public/index.html")));
    files.push(("style.css".into(), root.join("public/style.css")));
    let mut table = String::from("pub static ASSETS: &[(&str, &str, &[u8])] = &[\n");
    for (name, path) in files {
        let path = fs::canonicalize(&path).expect("asset path");
        table.push_str(&format!(
            "    ({:?}, {:?}, include_bytes!({:?})),\n",
            name,
            mime(&name),
            path.to_string_lossy()
        ));
    }
    table.push_str("];\n");
    fs::write(out.join("assets.rs"), table).expect("write asset table");
}
