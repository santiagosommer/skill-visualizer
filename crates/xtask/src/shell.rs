use std::path::{Path, PathBuf};
use std::process::Command;

pub type Outcome<T> = Result<T, String>;

pub fn root() -> Outcome<PathBuf> {
    let current = std::env::current_dir().map_err(|error| error.to_string())?;
    workspace_root(&current)
}

fn workspace_root(current: &Path) -> Outcome<PathBuf> {
    current
        .ancestors()
        .find(|dir| {
            dir.join("Cargo.toml").is_file()
                && dir.join("crates/xtask/Cargo.toml").is_file()
                && dir.join("crates/skill-visualizer/Cargo.toml").is_file()
        })
        .map(Path::to_path_buf)
        .ok_or_else(|| {
            format!(
                "No Skill Visualizer workspace at or above {}.",
                current.display()
            )
        })
}

pub fn run(program: &str, arguments: &[&str], directory: &Path) -> Outcome<()> {
    let status = Command::new(program)
        .args(arguments)
        .current_dir(directory)
        .status()
        .map_err(|error| format!("{program} could not start: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "{program} {} failed with {status}",
            arguments.join(" ")
        ))
    }
}

pub fn capture(program: &str, arguments: &[&str]) -> Outcome<String> {
    let output = Command::new(program)
        .args(arguments)
        .output()
        .map_err(|error| format!("{program} could not start: {error}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    } else {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let detail = if detail.is_empty() {
            String::from_utf8_lossy(&output.stdout).trim().to_owned()
        } else {
            detail
        };
        Err(format!(
            "{program} {} failed: {detail}",
            arguments.first().copied().unwrap_or("")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn the_starting_directory_selects_the_workspace_copy() {
        let temp = std::env::temp_dir().join(crate::browser::unique("sv-workspace-root"));
        fs::create_dir(&temp).unwrap();
        for copy in [temp.join("a"), temp.join("b")] {
            for member in ["crates/xtask", "crates/skill-visualizer"] {
                fs::create_dir_all(copy.join(member)).unwrap();
                fs::write(copy.join(member).join("Cargo.toml"), "").unwrap();
            }
            fs::write(copy.join("Cargo.toml"), "").unwrap();
            assert_eq!(workspace_root(&copy).unwrap(), copy);
            assert_eq!(workspace_root(&copy.join("crates/xtask")).unwrap(), copy);
        }
        fs::remove_dir_all(temp).unwrap();
    }
}
