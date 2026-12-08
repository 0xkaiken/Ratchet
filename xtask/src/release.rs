//! Release automation (plan §10, R9). `release.yml` calls these so every
//! release step also runs locally.
//!
//! * `release-check [<tag>] [--notes-out <path>]` — the tag/version parity
//!   gate: `vX.Y.Z` must equal `[workspace.package].version`, the desktop
//!   app's `package.json` and `package-lock.json` versions, and name a
//!   dated `CHANGELOG.md` section, whose body `--notes-out` writes as the
//!   release notes. Without a tag the workspace version is checked as if
//!   it were tagged.
//! * `dist-cli --target <triple> --bin <path> --out <dir>` — the CLI
//!   archive for one target (`ratchet-vX.Y.Z-<triple>.zip` on Windows,
//!   `.tar.gz` elsewhere) with README, LICENSE and CHANGELOG, plus its
//!   `.sha256` file.
//! * `smoke-cli <archive>` — unpack an archive into a temp directory and
//!   run the installed `ratchet --version`, `init` and `status` in an empty
//!   workspace, outside the checkout.

use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};

use crate::{Result, repo_root, run_checked};

/// Files every CLI archive carries beside the binary.
const ARCHIVE_DOCS: [&str; 3] = ["README.md", "LICENSE", "CHANGELOG.md"];

pub fn check(args: &[String]) -> Result<()> {
    let mut tag = None;
    let mut notes_out = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--notes-out" => {
                notes_out = Some(PathBuf::from(
                    rest.next().ok_or("--notes-out needs a path")?,
                ));
            }
            other if tag.is_none() && !other.starts_with("--") => tag = Some(other.to_owned()),
            _ => {
                return Err(
                    "usage: cargo xtask release-check [<tag>] [--notes-out <path>]".to_owned(),
                );
            }
        }
    }

    let root = repo_root();
    let versions = Versions::read(&root)?;
    let tag = tag.unwrap_or_else(|| format!("v{}", versions.workspace));
    let version = tag_version(&tag)?;
    versions.expect(version)?;
    let changelog = read(&root.join("CHANGELOG.md"))?;
    let notes = changelog_section(&changelog, version)?;
    if let Some(path) = notes_out {
        std::fs::write(&path, &notes).map_err(|err| format!("{}: {err}", path.display()))?;
    }
    println!(
        "release-check: {tag} == workspace == desktop package == lockfile; CHANGELOG has {version}"
    );
    Ok(())
}

pub fn dist_cli(args: &[String]) -> Result<()> {
    let usage = || "usage: cargo xtask dist-cli --target <triple> --bin <path> --out <dir>";
    let (mut target, mut bin, mut out) = (None, None, None);
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let value = rest.next().ok_or_else(usage)?;
        match arg.as_str() {
            "--target" => target = Some(value.clone()),
            "--bin" => bin = Some(PathBuf::from(value)),
            "--out" => out = Some(PathBuf::from(value)),
            _ => return Err(usage().to_owned()),
        }
    }
    let (Some(target), Some(bin), Some(out)) = (target, bin, out) else {
        return Err(usage().to_owned());
    };

    let root = repo_root();
    let version = Versions::read(&root)?.workspace;
    let windows = target.contains("windows");
    let name = format!("ratchet-v{version}-{target}");
    let stage = out.join(&name);
    let _ = std::fs::remove_dir_all(&stage);
    std::fs::create_dir_all(&stage).map_err(|err| format!("{}: {err}", stage.display()))?;
    copy(
        &bin,
        &stage.join(if windows { "ratchet.exe" } else { "ratchet" }),
    )?;
    for doc in ARCHIVE_DOCS {
        copy(&root.join(doc), &stage.join(doc))?;
    }

    let archive_name = format!("{name}.{}", if windows { "zip" } else { "tar.gz" });
    let archive = out.join(&archive_name);
    let _ = std::fs::remove_file(&archive);
    let mut tar = tar();
    if windows {
        // bsdtar picks the zip format from the extension.
        tar.arg("-a");
    } else {
        tar.arg("-z");
    }
    run_checked(tar.arg("-cf").arg(&archive).arg("-C").arg(&out).arg(&name))?;
    std::fs::remove_dir_all(&stage).map_err(|err| format!("{}: {err}", stage.display()))?;

    let digest = sha256_file(&archive)?;
    let checksum = out.join(format!("{archive_name}.sha256"));
    std::fs::write(&checksum, format!("{digest}  {archive_name}\n"))
        .map_err(|err| format!("{}: {err}", checksum.display()))?;
    println!("{}", archive.display());
    Ok(())
}

pub fn smoke_cli(args: &[String]) -> Result<()> {
    let [archive] = args else {
        return Err("usage: cargo xtask smoke-cli <archive>".to_owned());
    };
    let archive = std::path::absolute(archive).map_err(|err| err.to_string())?;
    let file_name = archive
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("archive has no file name")?;
    let name = file_name
        .strip_suffix(".zip")
        .or_else(|| file_name.strip_suffix(".tar.gz"))
        .ok_or("archive must be a .zip or .tar.gz")?;
    let version = Versions::read(&repo_root())?.workspace;

    let temp = std::env::temp_dir().join(format!("ratchet-smoke-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    let unpacked = temp.join("unpacked");
    let workspace = temp.join("workspace");
    for dir in [&unpacked, &workspace] {
        std::fs::create_dir_all(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    }
    let outcome = (|| {
        run_checked(tar().arg("-xf").arg(&archive).arg("-C").arg(&unpacked))?;
        let dir = unpacked.join(name);
        for doc in ARCHIVE_DOCS {
            if !dir.join(doc).is_file() {
                return Err(format!("{file_name} has no {doc}"));
            }
        }
        let ratchet = dir.join(if file_name.ends_with(".zip") {
            "ratchet.exe"
        } else {
            "ratchet"
        });
        let printed = output(Command::new(&ratchet).arg("--version"))?;
        if !printed.contains(&version) {
            return Err(format!(
                "`ratchet --version` printed {printed:?}, expected {version}"
            ));
        }
        for command in ["init", "status"] {
            output(Command::new(&ratchet).arg(command).current_dir(&workspace))?;
        }
        if !workspace.join(".ratchet").is_dir() {
            return Err("`ratchet init` created no .ratchet directory".to_owned());
        }
        println!("smoke-cli: {file_name}: --version, init and status ok");
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&temp);
    outcome
}

/// The three places a release version is declared.
#[derive(Debug)]
struct Versions {
    workspace: String,
    package: String,
    lockfile: Vec<String>,
}

impl Versions {
    fn read(root: &Path) -> Result<Self> {
        let manifest: toml::Table = toml::from_str(&read(&root.join("Cargo.toml"))?)
            .map_err(|err| format!("Cargo.toml: {err}"))?;
        let workspace = manifest
            .get("workspace")
            .and_then(|it| it.get("package"))
            .and_then(|it| it.get("version"))
            .and_then(toml::Value::as_str)
            .ok_or("Cargo.toml has no [workspace.package].version")?
            .to_owned();
        let desktop = root.join("apps").join("desktop");
        let package = json(&desktop.join("package.json"))?;
        let package = package["version"]
            .as_str()
            .ok_or("package.json has no version")?
            .to_owned();
        let lock = json(&desktop.join("package-lock.json"))?;
        let lockfile = [&lock["version"], &lock["packages"][""]["version"]]
            .iter()
            .map(|it| it.as_str().unwrap_or("<missing>").to_owned())
            .collect();
        Ok(Self {
            workspace,
            package,
            lockfile,
        })
    }

    fn expect(&self, version: &str) -> Result<()> {
        let declared = [
            ("Cargo.toml [workspace.package].version", &self.workspace),
            ("apps/desktop/package.json version", &self.package),
        ]
        .into_iter()
        .chain(
            self.lockfile
                .iter()
                .map(|it| ("apps/desktop/package-lock.json version", it)),
        );
        for (place, declared) in declared {
            if declared != version {
                return Err(format!("{place} is {declared:?}, the tag says {version:?}"));
            }
        }
        Ok(())
    }
}

/// `vX.Y.Z` or `vX.Y.Z-<pre>` → the version. A `-dev` version never
/// releases.
fn tag_version(tag: &str) -> Result<&str> {
    let bad = || format!("tag {tag:?} is not vX.Y.Z or vX.Y.Z-<prerelease>");
    let version = tag.strip_prefix('v').ok_or_else(bad)?;
    let (core, pre) = match version.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (version, None),
    };
    let parts: Vec<&str> = core.split('.').collect();
    let numeric = |part: &&str| {
        !part.is_empty()
            && part.bytes().all(|b| b.is_ascii_digit())
            && (*part == "0" || !part.starts_with('0'))
    };
    if parts.len() != 3 || !parts.iter().all(numeric) {
        return Err(bad());
    }
    if let Some(pre) = pre {
        let valid = pre
            .split('.')
            .all(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
        if !valid {
            return Err(bad());
        }
        if pre == "dev" || pre.starts_with("dev.") {
            return Err(format!(
                "{version} is a development version; bump it before tagging"
            ));
        }
    }
    Ok(version)
}

/// The body of `## [<version>] - YYYY-MM-DD` up to the next `## ` heading.
fn changelog_section(changelog: &str, version: &str) -> Result<String> {
    let heading = format!("## [{version}]");
    let mut lines = changelog.lines();
    let first = lines
        .by_ref()
        .find(|line| line.starts_with(&heading))
        .ok_or_else(|| format!("CHANGELOG.md has no `{heading} - YYYY-MM-DD` section"))?;
    let date = first[heading.len()..]
        .trim()
        .strip_prefix("- ")
        .unwrap_or("");
    let dated = date.len() == 10
        && date.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        });
    if !dated {
        return Err(format!(
            "CHANGELOG.md `{first}` needs a release date: `{heading} - YYYY-MM-DD`"
        ));
    }
    let body: Vec<&str> = lines.take_while(|line| !line.starts_with("## ")).collect();
    let body = body.join("\n").trim().to_owned();
    if body.is_empty() {
        return Err(format!("CHANGELOG.md section {heading} is empty"));
    }
    Ok(body + "\n")
}

/// Windows' own bsdtar (zip support); Git for Windows puts GNU tar first
/// on `PATH`.
fn tar() -> Command {
    match std::env::var_os("SystemRoot") {
        Some(root) if cfg!(windows) => {
            Command::new(Path::new(&root).join("System32").join("tar.exe"))
        }
        _ => Command::new("tar"),
    }
}

fn output(command: &mut Command) -> Result<String> {
    let output = command
        .output()
        .map_err(|err| format!("cannot run {command:?}: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "{command:?} exited with {}:\n{}{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn sha256_file(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path).map_err(|err| format!("{}: {err}", path.display()))?;
    Ok(Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

fn read(path: &Path) -> Result<String> {
    std::fs::read_to_string(path).map_err(|err| format!("{}: {err}", path.display()))
}

fn json(path: &Path) -> Result<serde_json::Value> {
    serde_json::from_str(&read(path)?).map_err(|err| format!("{}: {err}", path.display()))
}

fn copy(from: &Path, to: &Path) -> Result<()> {
    std::fs::copy(from, to)
        .map(drop)
        .map_err(|err| format!("{} -> {}: {err}", from.display(), to.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_name_a_release_version() {
        assert_eq!(tag_version("v0.2.0"), Ok("0.2.0"));
        assert_eq!(tag_version("v1.10.3-rc.1"), Ok("1.10.3-rc.1"));
        for bad in [
            "0.2.0",
            "v0.2",
            "v0.2.0.1",
            "v01.2.0",
            "v0.2.x",
            "v0.2.0-",
            "v0.2.0-a..b",
            "v",
        ] {
            assert!(tag_version(bad).is_err(), "{bad} was accepted");
        }
        for dev in ["v0.2.0-dev", "v0.2.0-dev.3"] {
            let err = tag_version(dev).expect_err(dev);
            assert!(err.contains("development version"), "{dev}: {err}");
        }
    }

    #[test]
    fn the_changelog_section_is_the_release_notes() {
        let changelog = "# Changelog\n\n## [Unreleased]\n\n- next\n\n## [0.2.0] - 2026-11-21\n\n### Added\n\n- the CLI\n\n## [0.1.0] - 2026-01-01\n\n- old\n";
        assert_eq!(
            changelog_section(changelog, "0.2.0"),
            Ok("### Added\n\n- the CLI\n".to_owned())
        );
        assert!(changelog_section(changelog, "0.3.0").is_err());
        let undated = "## [0.2.0]\n\n- the CLI\n";
        assert!(
            changelog_section(undated, "0.2.0")
                .expect_err("undated")
                .contains("release date")
        );
        let empty = "## [0.2.0] - 2026-11-21\n\n## [0.1.0] - 2026-01-01\n";
        assert!(
            changelog_section(empty, "0.2.0")
                .expect_err("empty")
                .contains("empty")
        );
    }

    #[test]
    fn every_declared_version_must_match_the_tag() {
        let versions = Versions {
            workspace: "0.2.0".to_owned(),
            package: "0.2.0".to_owned(),
            lockfile: vec!["0.2.0".to_owned(), "0.2.0-dev".to_owned()],
        };
        let err = versions.expect("0.2.0").expect_err("lockfile mismatch");
        assert!(err.contains("package-lock.json"), "{err}");
        assert!(
            versions
                .expect("0.2.1")
                .expect_err("tag mismatch")
                .contains("Cargo.toml")
        );
    }
}
