use crate::shell::{capture, root, run, Outcome};
use std::{env, fs};

fn version(tag: &str) -> Outcome<&str> {
    tag.strip_prefix('v')
        .filter(|v| {
            crate::bundle::valid_version(v) && v.split('.').all(|s| s == "0" || !s.starts_with('0'))
        })
        .ok_or_else(|| "Expected a vMAJOR.MINOR.PATCH tag".into())
}

pub fn package(arguments: &[String]) -> Outcome<()> {
    let arch = env::var("ARCH").map_err(|e| e.to_string())?;
    if !matches!(
        (arch.as_str(), env::consts::ARCH),
        ("arm64", "aarch64") | ("x64", "x86_64")
    ) {
        return Err(format!("This runner does not match {arch}"));
    }
    let mut args = vec!["--arch".into(), arch];
    if env::var("GITHUB_REF_TYPE").as_deref() == Ok("tag") {
        let tag = env::var("GITHUB_REF_NAME").map_err(|e| e.to_string())?;
        args.extend(["--version".into(), version(&tag)?.to_owned()]);
    }
    match arguments {
        [] => (),
        [flag, _] if flag == "--output" => args.extend_from_slice(arguments),
        _ => return Err("Usage: cargo xtask ci-package [--output DIR]".into()),
    }
    crate::bundle::package(&args)
}

pub fn publish() -> Outcome<()> {
    if env::var("GITHUB_EVENT_NAME").as_deref() != Ok("push")
        || env::var("GITHUB_REF_TYPE").as_deref() != Ok("tag")
    {
        return Err("Publishing requires a tag push".into());
    }
    let tag = env::var("GITHUB_REF_NAME").map_err(|e| e.to_string())?;
    let version = version(&tag)?;
    let repo = env::var("GH_REPO").map_err(|e| e.to_string())?;
    let base = root()?;
    let assets = [
        "assets/Skill-Visualizer-macOS-arm64.zip",
        "assets/Skill-Visualizer-macOS-x64.zip",
    ];
    for asset in assets {
        if !fs::metadata(base.join(asset)).is_ok_and(|m| m.is_file() && m.len() > 0) {
            return Err(format!("Missing {asset}"));
        }
    }
    let draft = capture(
        "gh",
        &[
            "release", "view", &tag, "--json", "isDraft", "--jq", ".isDraft",
        ],
    );
    match draft.as_deref() {
        Ok("false") => {
            println!("Release {tag} is already published.");
            return Ok(());
        }
        Ok("true") => (),
        Ok(_) => return Err("Unknown draft status".into()),
        Err(_) => {
            let title = format!("Skill Visualizer {version} for macOS");
            let notes = format!("Requires macOS 13.5 or later. Download the arm64 ZIP for Apple silicon or the x64 ZIP for Intel. The app uses an ad hoc signature. See the [installation steps](https://github.com/{repo}#install-on-mac) for first launch.");
            run(
                "gh",
                &[
                    "release",
                    "create",
                    &tag,
                    "--verify-tag",
                    "--draft",
                    "--title",
                    &title,
                    "--generate-notes",
                    "--notes",
                    &notes,
                ],
                &base,
            )?;
        }
    }
    run(
        "gh",
        &["release", "upload", &tag, assets[0], assets[1], "--clobber"],
        &base,
    )?;
    let id = capture(
        "gh",
        &[
            "release",
            "view",
            &tag,
            "--json",
            "databaseId",
            "--jq",
            ".databaseId",
        ],
    )?
    .parse::<u64>()
    .map_err(|e| e.to_string())?;
    run(
        "gh",
        &[
            "api",
            "--method",
            "PATCH",
            &format!("repos/{repo}/releases/{id}"),
            "-F",
            "draft=false",
            "-f",
            "make_latest=legacy",
            "--silent",
        ],
        &base,
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn tag_versions_match_the_release_contract() {
        assert_eq!(super::version("v10.2.0").unwrap(), "10.2.0");
        for bad in ["1.2.3", "v01.2.3", "v1.2", "v0.0.0-rc", "v1.2.x"] {
            assert!(super::version(bad).is_err());
        }
    }
}
