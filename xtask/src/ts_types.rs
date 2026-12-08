//! Regenerate the desktop app's TypeScript wire types
//! (`apps/desktop/src/shared/api/`) from the `ratchet-api` DTOs through
//! ts-rs (`--check`: fail on drift).

use std::collections::BTreeMap;
use std::path::Path;

use crate::{Result, cargo, repo_root, run_checked};

pub fn run(args: &[String]) -> Result<()> {
    let check = match args {
        [] => false,
        [flag] if flag == "--check" => true,
        _ => return Err("usage: cargo xtask ts-types [--check]".to_owned()),
    };
    let root = repo_root();
    let out = root.join("target").join("ts-types");
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).map_err(|err| format!("{}: {err}", out.display()))?;
    // ts-rs writes one file per `#[ts(export)]` type while the crate's
    // tests run.
    run_checked(
        cargo()
            .args(["test", "--quiet", "-p", "ratchet-api"])
            .env("TS_RS_EXPORT_DIR", &out),
    )?;
    let generated = read_dir(&out)?;
    let target = root
        .join("apps")
        .join("desktop")
        .join("src")
        .join("shared")
        .join("api");
    if check {
        let current = read_dir(&target)?;
        if current != generated {
            return Err(format!(
                "{} is out of date; run `cargo xtask ts-types`",
                target.display()
            ));
        }
        println!("ts-types: {} files up to date", generated.len());
        return Ok(());
    }
    let _ = std::fs::remove_dir_all(&target);
    std::fs::create_dir_all(&target).map_err(|err| format!("{}: {err}", target.display()))?;
    for (name, content) in &generated {
        let path = target.join(name);
        std::fs::write(&path, content).map_err(|err| format!("{}: {err}", path.display()))?;
    }
    println!("ts-types: wrote {} files", generated.len());
    Ok(())
}

/// The `.ts` files of `dir` by name, line endings normalized to LF.
fn read_dir(dir: &Path) -> Result<BTreeMap<String, String>> {
    let mut files = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(files);
    };
    for entry in entries {
        let path = entry.map_err(|err| err.to_string())?.path();
        if path.extension().is_none_or(|ext| ext != "ts") {
            continue;
        }
        let text = std::fs::read_to_string(&path)
            .map_err(|err| format!("{}: {err}", path.display()))?
            .replace("\r\n", "\n");
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        files.insert(name, text);
    }
    Ok(files)
}
