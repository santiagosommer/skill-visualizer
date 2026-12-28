use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::shell::{capture, root, run, Outcome};

const APP_NAME: &str = "Skill Visualizer";
const LAUNCHER_NAME: &str = "Skill Visualizer";
const SERVER_NAME: &str = "skill-visualizer";
const BUNDLE_IDENTIFIER: &str = "local.skill-visualizer.desktop";
const MINIMUM_SYSTEM: &str = "13.5";
const ARM_TRIPLE: &str = "aarch64-apple-darwin";
const INTEL_TRIPLE: &str = "x86_64-apple-darwin";

struct Options {
    target: Option<String>,
    version: Option<String>,
    architecture: Option<String>,
    output: Option<String>,
}

fn options(arguments: &[String]) -> Outcome<Options> {
    let mut parsed = Options {
        target: None,
        version: None,
        architecture: None,
        output: None,
    };
    let mut iterator = arguments.iter();
    while let Some(flag) = iterator.next() {
        let slot = match flag.as_str() {
            "--target" => &mut parsed.target,
            "--version" => &mut parsed.version,
            "--arch" => &mut parsed.architecture,
            "--output" => &mut parsed.output,
            other => return Err(format!("Unknown option {other}.")),
        };
        *slot = Some(
            iterator
                .next()
                .ok_or_else(|| format!("{flag} needs a value."))?
                .clone(),
        );
    }
    Ok(parsed)
}

pub fn valid_version(version: &str) -> bool {
    let parts: Vec<&str> = version.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

pub fn workspace_version(manifest: &str) -> Option<String> {
    let mut inside = false;
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == "[workspace.package]";
        } else if inside {
            if let Some(value) = line.strip_prefix("version") {
                let value = value.trim_start().strip_prefix('=')?.trim();
                return Some(value.trim_matches('"').to_owned());
            }
        }
    }
    None
}

fn resolve_version(flag: Option<String>, base: &Path) -> Outcome<String> {
    let version = match flag.or_else(|| std::env::var("SV_VERSION").ok().filter(|v| !v.is_empty()))
    {
        Some(version) => version,
        None => {
            let manifest = fs::read_to_string(base.join("Cargo.toml"))
                .map_err(|error| format!("Could not read Cargo.toml: {error}"))?;
            workspace_version(&manifest)
                .ok_or("Cargo.toml must define a workspace package version.")?
        }
    };
    if valid_version(&version) {
        Ok(version)
    } else {
        Err("The version must be a numeric major.minor.patch value for the macOS bundle.".into())
    }
}

pub fn architecture_of(triple: &str) -> Outcome<&'static str> {
    match triple {
        ARM_TRIPLE => Ok("arm64"),
        INTEL_TRIPLE => Ok("x86_64"),
        other => Err(format!(
            "Unsupported target {other}. Use {ARM_TRIPLE} or {INTEL_TRIPLE}."
        )),
    }
}

fn host_triple() -> Outcome<String> {
    capture("rustc", &["-vV"])?
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .map(str::to_owned)
        .ok_or_else(|| "Could not read the host target from rustc.".into())
}

pub fn info_plist(version: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">
<plist version=\"1.0\">
<dict>
  <key>CFBundleName</key><string>{APP_NAME}</string>
  <key>CFBundleDisplayName</key><string>{APP_NAME}</string>
  <key>CFBundleExecutable</key><string>{LAUNCHER_NAME}</string>
  <key>CFBundleIdentifier</key><string>{BUNDLE_IDENTIFIER}</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>{version}</string>
  <key>CFBundleVersion</key><string>{version}</string>
  <key>LSMinimumSystemVersion</key><string>{MINIMUM_SYSTEM}</string>
  <key>NSAppTransportSecurity</key>
  <dict>
    <key>NSExceptionDomains</key>
    <dict>
      <key>127.0.0.1</key>
      <dict><key>NSExceptionAllowsInsecureHTTPLoads</key><true/></dict>
    </dict>
  </dict>
</dict>
</plist>
"
    )
}

pub fn minimum_os(build_info: &str) -> Option<String> {
    build_info.lines().find_map(|line| {
        let mut words = line.split_whitespace();
        match (words.next(), words.next(), words.next()) {
            (Some("minos" | "version"), Some(value), None)
                if value.split('.').all(|part| {
                    !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())
                }) =>
            {
                Some(value.to_owned())
            }
            _ => None,
        }
    })
}

pub fn external_libraries(otool: &str) -> Vec<String> {
    otool
        .lines()
        .skip(1)
        .filter_map(|line| line.trim_start().split(" (compatibility version ").next())
        .filter(|file| !file.is_empty())
        .filter(|file| !file.starts_with("/usr/lib/") && !file.starts_with("/System/Library/"))
        .map(str::to_owned)
        .collect()
}

pub fn unexpected_entries(entries: &[String]) -> Vec<String> {
    let allowed: BTreeSet<String> = [
        "Contents",
        "Contents/Info.plist",
        "Contents/MacOS",
        &format!("Contents/MacOS/{LAUNCHER_NAME}"),
        &format!("Contents/MacOS/{SERVER_NAME}"),
        "Contents/_CodeSignature",
        "Contents/_CodeSignature/CodeResources",
    ]
    .iter()
    .map(|entry| (*entry).to_owned())
    .collect();
    entries
        .iter()
        .filter(|entry| !allowed.contains(*entry))
        .cloned()
        .collect()
}

fn walk(base: &Path, current: &Path, entries: &mut Vec<String>) -> Outcome<()> {
    for entry in fs::read_dir(current).map_err(|error| error.to_string())? {
        let path = entry.map_err(|error| error.to_string())?.path();
        let relative = path
            .strip_prefix(base)
            .map_err(|error| error.to_string())?
            .to_string_lossy()
            .into_owned();
        let meta = fs::symlink_metadata(&path).map_err(|error| error.to_string())?;
        entries.push(relative);
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            walk(base, &path, entries)?;
        }
    }
    Ok(())
}

fn regular_file(path: &Path) -> Outcome<PathBuf> {
    let meta = fs::symlink_metadata(path)
        .map_err(|error| format!("Missing {}: {error}", path.display()))?;
    if !meta.is_file() {
        return Err(format!(
            "Expected a regular file without symlinks: {}",
            path.display()
        ));
    }
    Ok(path.to_path_buf())
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub fn verify_bundle(bundle: &Path, architecture: &str) -> Outcome<()> {
    let bundle_text = text(bundle);
    run(
        "codesign",
        &["--verify", "--deep", "--strict", &bundle_text],
        Path::new("/"),
    )?;

    let plist = text(&bundle.join("Contents/Info.plist"));
    let minimum = capture(
        "plutil",
        &[
            "-extract",
            "LSMinimumSystemVersion",
            "raw",
            "-o",
            "-",
            &plist,
        ],
    )?;
    if minimum != MINIMUM_SYSTEM {
        return Err(format!(
            "Info.plist targets macOS {minimum}, expected {MINIMUM_SYSTEM}."
        ));
    }
    let mut entries = Vec::new();
    walk(bundle, bundle, &mut entries)?;
    let unexpected = unexpected_entries(&entries);
    if !unexpected.is_empty() {
        return Err(format!(
            "The bundle contains files outside the allowlist: {}",
            unexpected.join(", ")
        ));
    }

    for name in [LAUNCHER_NAME, SERVER_NAME] {
        let executable = regular_file(&bundle.join("Contents/MacOS").join(name))?;
        let file = text(&executable);
        let archs = capture("lipo", &["-archs", &file])?;
        if archs != architecture {
            return Err(format!("{name} is {archs}, expected {architecture}."));
        }
        let build_info = capture(
            "xcrun",
            &["vtool", "-arch", architecture, "-show-build", &file],
        )?;
        match minimum_os(&build_info) {
            Some(minimum) if minimum == MINIMUM_SYSTEM => {}
            Some(minimum) => {
                return Err(format!(
                    "{name} targets macOS {minimum}, expected {MINIMUM_SYSTEM}."
                ))
            }
            None => {
                return Err(format!(
                    "Could not read the minimum macOS version of {name}."
                ))
            }
        }
        let libraries = capture("xcrun", &["otool", "-arch", architecture, "-L", &file])?;
        let external = external_libraries(&libraries);
        if !external.is_empty() {
            return Err(format!(
                "{name} depends on external libraries: {}",
                external.join(", ")
            ));
        }
    }
    Ok(())
}

fn unique_name(prefix: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{prefix}{}-{nanos}", std::process::id())
}

fn temporary_directory(parent: &Path, prefix: &str) -> Outcome<PathBuf> {
    let directory = parent.join(unique_name(prefix));
    fs::create_dir(&directory).map_err(|error| error.to_string())?;
    Ok(directory)
}

fn ensure_build_directory(directory: &Path) -> Outcome<()> {
    fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    let meta = fs::symlink_metadata(directory).map_err(|error| error.to_string())?;
    if meta.is_dir() {
        Ok(())
    } else {
        Err(format!(
            "Expected a regular build directory at {}.",
            directory.display()
        ))
    }
}

fn publish(bundle: &Path, destination: &Path) -> Outcome<()> {
    let parent = destination.parent().ok_or("Invalid destination.")?;
    let install = parent.join(".desktop-install");
    let previous = install.join(destination.file_name().ok_or("Invalid destination.")?);
    fs::create_dir(&install).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            format!(
                "Another build is publishing, or a previous publish was interrupted. Check {}.",
                install.display()
            )
        } else {
            error.to_string()
        }
    })?;

    let mut keep_previous = false;
    let result = (|| -> Outcome<()> {
        if let Ok(existing) = fs::symlink_metadata(destination) {
            let refusal = || {
                format!(
                    "Refusing to replace an unrelated bundle at {}.",
                    destination.display()
                )
            };
            if !existing.is_dir() {
                return Err(refusal());
            }
            let plist =
                regular_file(&destination.join("Contents/Info.plist")).map_err(|_| refusal())?;
            let identifier = capture(
                "plutil",
                &[
                    "-extract",
                    "CFBundleIdentifier",
                    "raw",
                    "-o",
                    "-",
                    &text(&plist),
                ],
            )
            .map_err(|_| refusal())?;
            if identifier != BUNDLE_IDENTIFIER {
                return Err(refusal());
            }
            fs::rename(destination, &previous).map_err(|error| error.to_string())?;
            keep_previous = true;
        }
        if let Err(error) = fs::rename(bundle, destination) {
            if keep_previous {
                return match fs::rename(&previous, destination) {
                    Ok(()) => {
                        keep_previous = false;
                        Err(error.to_string())
                    }
                    Err(_) => Err(format!(
                        "Could not install the bundle: {error}. The previous build is still at {}.",
                        previous.display()
                    )),
                };
            }
            return Err(error.to_string());
        }
        keep_previous = false;
        Ok(())
    })();
    if !keep_previous {
        let _ = fs::remove_dir_all(&install);
    }
    result
}

fn target_directory(base: &Path) -> PathBuf {
    match std::env::var_os("CARGO_TARGET_DIR") {
        Some(directory) => {
            let directory = PathBuf::from(directory);
            if directory.is_absolute() {
                directory
            } else {
                base.join(directory)
            }
        }
        None => base.join("target"),
    }
}

pub fn build(arguments: &[String]) -> Outcome<String> {
    if !cfg!(target_os = "macos") {
        return Err("Building the desktop app requires macOS.".into());
    }
    let parsed = options(arguments)?;
    if parsed.architecture.is_some() {
        return Err("--arch is only valid for package.".into());
    }
    let base = root()?;
    let triple = match parsed.target {
        Some(triple) => triple,
        None => host_triple()?,
    };
    let architecture = architecture_of(&triple)?;
    let version = resolve_version(parsed.version, &base)?;
    let built = compile(&base, &triple)?;
    let output = output_directory(&base, parsed.output);
    assemble(&output, &built, &version, architecture)
}

fn compile(base: &Path, triple: &str) -> Outcome<PathBuf> {
    let status = Command::new("cargo")
        .args([
            "build",
            "--release",
            "--locked",
            "-p",
            "skill-visualizer",
            "-p",
            "sv-desktop",
            "--target",
            triple,
        ])
        .env("MACOSX_DEPLOYMENT_TARGET", MINIMUM_SYSTEM)
        .current_dir(base)
        .status()
        .map_err(|error| format!("cargo could not start: {error}"))?;
    if !status.success() {
        return Err(format!("cargo build failed with {status}"));
    }
    Ok(target_directory(base).join(triple).join("release"))
}

fn output_directory(base: &Path, flag: Option<String>) -> PathBuf {
    flag.map(PathBuf::from)
        .map(|path| {
            if path.is_absolute() {
                path
            } else {
                base.join(path)
            }
        })
        .unwrap_or_else(|| base.join("dist"))
}

fn assemble(output: &Path, built: &Path, version: &str, architecture: &str) -> Outcome<String> {
    let base = output;
    ensure_build_directory(output)?;
    let bundle_name = format!("{APP_NAME}.app");
    let destination = output.join(&bundle_name);
    let staging = temporary_directory(output, ".desktop-build-")?;
    let result = (|| -> Outcome<()> {
        let bundle = staging.join(&bundle_name);
        let macos = bundle.join("Contents/MacOS");
        fs::create_dir_all(&macos).map_err(|error| error.to_string())?;
        fs::write(bundle.join("Contents/Info.plist"), info_plist(version))
            .map_err(|error| error.to_string())?;
        for (source, name) in [
            ("skill-visualizer-desktop", LAUNCHER_NAME),
            ("skill-visualizer", SERVER_NAME),
        ] {
            let target = macos.join(name);
            fs::copy(regular_file(&built.join(source))?, &target)
                .map_err(|error| error.to_string())?;
        }
        for name in [SERVER_NAME, LAUNCHER_NAME] {
            run(
                "codesign",
                &["--force", "--sign", "-", &text(&macos.join(name))],
                base,
            )?;
        }
        run(
            "codesign",
            &["--force", "--sign", "-", &text(&bundle)],
            base,
        )?;
        verify_bundle(&bundle, architecture)?;
        publish(&bundle, &destination)
    })();
    let _ = fs::remove_dir_all(&staging);
    result?;
    println!("Built {}", destination.display());
    Ok(text(&destination))
}

pub fn package(arguments: &[String]) -> Outcome<()> {
    let parsed = options(arguments)?;
    if parsed.target.is_some() {
        return Err("package selects the target from --arch.".into());
    }
    let (label, triple, architecture) = match parsed.architecture.as_deref() {
        Some("arm64") => ("arm64", ARM_TRIPLE, "arm64"),
        Some("x64") => ("x64", INTEL_TRIPLE, "x86_64"),
        _ => return Err("package needs --arch arm64 or --arch x64.".into()),
    };
    if !cfg!(target_os = "macos") {
        return Err("Packaging the desktop app requires macOS.".into());
    }
    let base = root()?;
    let version = resolve_version(parsed.version, &base)?;
    let built = compile(&base, triple)?;
    let dist = output_directory(&base, parsed.output);
    assemble(&dist, &built, &version, architecture)?;

    let archive = format!("Skill-Visualizer-macOS-{label}.zip");
    let _ = fs::remove_file(dist.join(&archive));
    let bundle_name = format!("{APP_NAME}.app");
    run("zip", &["-Xqr", &archive, &bundle_name], &dist)?;

    let unpacked = temporary_directory(&std::env::temp_dir(), "skill-visualizer-package-")?;
    let result = run(
        "unzip",
        &["-q", &text(&dist.join(&archive)), "-d", &text(&unpacked)],
        &dist,
    )
    .and_then(|()| verify_bundle(&unpacked.join(&bundle_name), architecture));
    let _ = fs::remove_dir_all(&unpacked);
    result?;
    println!("Packaged {}", dist.join(&archive).display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_must_be_numeric_triples() {
        assert!(valid_version("1.0.0"));
        assert!(valid_version("12.3.45"));
        for bad in ["1.0", "1.0.0.0", "v1.0.0", "1.0.x", "", "1..0", "1.0.0-rc1"] {
            assert!(!valid_version(bad), "{bad}");
        }
    }

    #[test]
    fn workspace_version_is_read_from_the_package_table() {
        let manifest = "[workspace]\nmembers = []\n\n[workspace.package]\nversion = \"2.3.4\"\nedition = \"2021\"\n\n[profile.release]\nversion = \"9.9.9\"\n";
        assert_eq!(workspace_version(manifest), Some("2.3.4".into()));
        assert_eq!(workspace_version("[workspace]\n"), None);
    }

    #[test]
    fn targets_map_to_architecture_labels() {
        assert_eq!(architecture_of(ARM_TRIPLE), Ok("arm64"));
        assert_eq!(architecture_of(INTEL_TRIPLE), Ok("x86_64"));
        assert!(architecture_of("x86_64-unknown-linux-gnu").is_err());
    }

    #[test]
    fn info_plist_carries_identity_version_and_minimum_system() {
        let plist = info_plist("1.2.3");
        for expected in [
            "<key>CFBundleIdentifier</key><string>local.skill-visualizer.desktop</string>",
            "<key>CFBundleShortVersionString</key><string>1.2.3</string>",
            "<key>CFBundleVersion</key><string>1.2.3</string>",
            "<key>LSMinimumSystemVersion</key><string>13.5</string>",
            "<key>CFBundleExecutable</key><string>Skill Visualizer</string>",
            "<key>NSExceptionAllowsInsecureHTTPLoads</key><true/>",
        ] {
            assert!(plist.contains(expected), "{expected}");
        }
    }

    #[test]
    fn minimum_os_reads_vtool_output() {
        let modern = "Load command 9\n      cmd LC_BUILD_VERSION\n  cmdsize 32\n platform MACOS\n    minos 13.5\n      sdk 15.0\n";
        assert_eq!(minimum_os(modern), Some("13.5".into()));
        let legacy = "      cmd LC_VERSION_MIN_MACOSX\n  version 10.15\n      sdk 11.0\n";
        assert_eq!(minimum_os(legacy), Some("10.15".into()));
        assert_eq!(minimum_os("nothing"), None);
    }

    #[test]
    fn only_system_libraries_are_allowed() {
        let output = "/x/bin:\n\t/usr/lib/libSystem.B.dylib (compatibility version 1.0.0)\n\t/System/Library/Frameworks/AppKit.framework/Versions/C/AppKit (compatibility version 45.0.0)\n\t/opt/homebrew/lib/libfoo.dylib (compatibility version 1.0.0)\n";
        assert_eq!(
            external_libraries(output),
            vec!["/opt/homebrew/lib/libfoo.dylib"]
        );
    }

    #[test]
    fn bundle_allowlist_rejects_runtimes_and_test_data() {
        let good: Vec<String> = [
            "Contents",
            "Contents/Info.plist",
            "Contents/MacOS",
            "Contents/MacOS/Skill Visualizer",
            "Contents/MacOS/skill-visualizer",
            "Contents/_CodeSignature",
            "Contents/_CodeSignature/CodeResources",
        ]
        .map(String::from)
        .to_vec();
        assert!(unexpected_entries(&good).is_empty());
        let mut bad = good;
        bad.push("Contents/Resources/runtime/node".into());
        bad.push("Contents/MacOS/test".into());
        assert_eq!(unexpected_entries(&bad).len(), 2);
    }
}
