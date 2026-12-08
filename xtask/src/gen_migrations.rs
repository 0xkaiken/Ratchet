//! Regenerate `crates/ratchet-store/src/migrations_generated.rs` from the
//! pinned reference's `relay/storage/db.py` (`--check`: fail on drift).

use std::process::Command;

use crate::{Result, reference, repo_root};

pub fn run(args: &[String]) -> Result<()> {
    let check = match args {
        [] => false,
        [flag] if flag == "--check" => true,
        _ => return Err("usage: cargo xtask gen-migrations [--check]".to_owned()),
    };
    let installed = reference::ensure()?;
    let python = installed
        .entry_point
        .parent()
        .map(|dir| {
            dir.join(if cfg!(windows) {
                "python.exe"
            } else {
                "python"
            })
        })
        .ok_or("reference entry point has no parent directory")?;
    let script = repo_root()
        .join("xtask")
        .join("scripts")
        .join("gen_migrations.py");
    let output = Command::new(&python)
        .arg(&script)
        .arg(&installed.commit)
        .env("PYTHONIOENCODING", "utf-8")
        .output()
        .map_err(|err| format!("cannot run {}: {err}", python.display()))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    // Python's text-mode stdout writes CRLF on Windows; the file is LF.
    let generated = String::from_utf8(output.stdout)
        .map_err(|err| err.to_string())?
        .replace("\r\n", "\n");

    let target = repo_root()
        .join("crates")
        .join("ratchet-store")
        .join("src")
        .join("migrations_generated.rs");
    let current = std::fs::read_to_string(&target).unwrap_or_default();
    // Compare modulo line endings: git may check the file out with CRLF.
    if current.replace("\r\n", "\n") == generated {
        println!("gen-migrations: {} is up to date", target.display());
        return Ok(());
    }
    if check {
        return Err(format!(
            "{} is out of date with the reference; run `cargo xtask gen-migrations`",
            target.display()
        ));
    }
    std::fs::write(&target, generated).map_err(|err| format!("{}: {err}", target.display()))?;
    println!("gen-migrations: wrote {}", target.display());
    Ok(())
}
