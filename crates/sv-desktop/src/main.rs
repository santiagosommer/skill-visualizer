#[cfg(target_os = "macos")]
mod app;
mod logic;

#[cfg(target_os = "macos")]
fn main() {
    app::run();
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("Skill Visualizer desktop requires macOS.");
    std::process::exit(1);
}
