//! The pinned reference implementation (`reference.toml`).
//!
//! Default location is `<repo>/.reference`, which xtask owns and moves to
//! the pinned commit freely. `RATCHET_REFERENCE_DIR` points at an existing
//! checkout instead; that one is only verified, never modified.

use std::path::PathBuf;
use std::process::Command;

use serde::Deserialize;

use crate::{Result, repo_root, run_checked};

#[derive(Deserialize)]
struct ReferenceFile {
    reference: Reference,
}

#[derive(Deserialize)]
struct Reference {
    repository: String,
    commit: String,
    python: String,
}

#[derive(Debug)]
pub struct Installed {
    pub entry_point: PathBuf,
    /// The pinned commit the checkout is at.
    pub commit: String,
}

pub fn ensure() -> Result<Installed> {
    let pin = read_pin()?;
    let (dir, managed) = match std::env::var_os("RATCHET_REFERENCE_DIR")
        .or_else(|| std::env::var_os("RELAY_REFERENCE_DIR"))
    {
        Some(dir) => (PathBuf::from(dir), false),
        None => (repo_root().join(".reference"), true),
    };

    if !dir.join(".git").exists() {
        if !managed {
            return Err(format!(
                "RATCHET_REFERENCE_DIR {} is not a git checkout",
                dir.display()
            ));
        }
        run_checked(
            Command::new("git")
                .arg("clone")
                .arg(&pin.repository)
                .arg(&dir),
        )?;
    }

    if head(&dir)? != pin.commit {
        if !managed {
            return Err(format!(
                "RATCHET_REFERENCE_DIR {} is not at the pinned commit {}",
                dir.display(),
                pin.commit
            ));
        }
        run_checked(Command::new("git").arg("-C").arg(&dir).args([
            "fetch",
            "origin",
            &pin.commit,
        ]))?;
        run_checked(Command::new("git").arg("-C").arg(&dir).args([
            "checkout",
            "--quiet",
            "--detach",
            &pin.commit,
        ]))?;
    }

    run_checked(
        Command::new("uv")
            .args(["sync", "--locked", "--no-dev", "--python", &pin.python])
            .current_dir(&dir),
    )?;

    let entry_point = if cfg!(windows) {
        dir.join(".venv").join("Scripts").join("relay.exe")
    } else {
        dir.join(".venv").join("bin").join("relay")
    };
    if !entry_point.is_file() {
        return Err(format!(
            "reference entry point missing: {}",
            entry_point.display()
        ));
    }
    Ok(Installed {
        entry_point,
        commit: pin.commit,
    })
}

fn read_pin() -> Result<Reference> {
    let path = repo_root().join("reference.toml");
    let text =
        std::fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()))?;
    let file: ReferenceFile =
        toml::from_str(&text).map_err(|err| format!("{}: {err}", path.display()))?;
    Ok(file.reference)
}

fn head(dir: &std::path::Path) -> Result<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "HEAD"])
        .output()
        .map_err(|err| format!("cannot run git: {err}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}
