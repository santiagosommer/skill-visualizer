mod browser;
mod bundle;
mod dev;
mod release;
mod shell;
mod webkit;

use shell::{root, run, Outcome};

fn usage() -> String {
    "Usage: cargo xtask <command>\n\n  start                          Run the server from source\n  dev                            Rebuild and restart the server when sources change\n  demo                           Run the server with the synthetic demo library\n  test                           Format check, clippy (native and wasm), and all tests\n  desktop-build [--target T] [--version V] [--output DIR]\n                                 Build dist/Skill Visualizer.app\n  desktop                        Build the app and open it\n  package --arch arm64|x64 [--version V] [--output DIR]\n                                 Build, zip, and verify a release archive\n  browser-test                   Drive the demo in headless Chrome and check real interactions\n  webkit-smoke                   Check the app in WKWebView and the built desktop bundle\n"
        .to_owned()
}

fn test() -> Outcome<()> {
    let base = root()?;
    run("cargo", &["fmt", "--all", "--check"], &base)?;
    run(
        "cargo",
        &[
            "clippy",
            "--workspace",
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ],
        &base,
    )?;
    run(
        "cargo",
        &[
            "clippy",
            "-p",
            "sv-web",
            "-p",
            "sv-browser-probe",
            "--target",
            "wasm32-unknown-unknown",
            "--",
            "-D",
            "warnings",
        ],
        &base,
    )?;
    run("cargo", &["test", "--workspace", "--locked"], &base)
}

fn dispatch(arguments: &[String]) -> Outcome<()> {
    let base = root()?;
    let rest = &arguments[1.min(arguments.len())..];
    match arguments.first().map(String::as_str) {
        Some("start") => run(
            "cargo",
            &["run", "--release", "-p", "skill-visualizer"],
            &base,
        ),
        Some("dev") => dev::watch(),
        Some("demo") => run(
            "cargo",
            &["run", "--release", "-p", "skill-visualizer", "--", "demo"],
            &base,
        ),
        Some("test") => test(),
        Some("desktop-build") => bundle::build(rest).map(|_| ()),
        Some("desktop") => {
            let app = bundle::build(rest)?;
            run("open", &[&app], &base)
        }
        Some("ci-package") => release::package(rest),
        Some("ci-publish") => release::publish(),
        Some("package") => bundle::package(rest),
        Some("browser-test") => browser::test(rest),
        Some("webkit-smoke") => webkit::smoke(),
        _ => Err(usage()),
    }
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if let Err(message) = dispatch(&arguments) {
        eprintln!("{}", message.trim_end());
        std::process::exit(1);
    }
}
