//! Run the oracle suite against one target.
//!
//! The suite (`relay-e2e`) never builds or locates Relay itself: this
//! command resolves the target binary and hands it over in `RELAY_BIN`,
//! together with `RELAY_TARGET` and the artifact directory.

use std::path::PathBuf;

use crate::{Result, cargo, reference, repo_root, run_checked};

pub fn run(args: &[String]) -> Result<()> {
    let (own, test_args) = match args.iter().position(|arg| arg == "--") {
        Some(split) => (&args[..split], &args[split + 1..]),
        None => (args, &[][..]),
    };
    let target = match own {
        [flag, value] if flag == "--target" => value.as_str(),
        _ => return Err("expected --target reference|rust".to_owned()),
    };

    // The Rust target also gets the reference binary: cross-implementation
    // tests (a ledger written by one, read by the other) need both.
    let reference_bin = reference::ensure()?.entry_point;
    let relay_bin = match target {
        "reference" => reference_bin.clone(),
        "rust" => build_rust()?,
        other => return Err(format!("unknown target '{other}'")),
    };

    let out_dir = repo_root().join("e2e").join("out").join(target);
    if out_dir.exists() {
        std::fs::remove_dir_all(&out_dir).map_err(|err| format!("{}: {err}", out_dir.display()))?;
    }

    run_checked(
        cargo()
            .args(["test", "--package", "relay-e2e", "--"])
            .args(test_args)
            .env("RELAY_BIN", &relay_bin)
            .env("RELAY_REFERENCE_BIN", &reference_bin)
            .env("RELAY_TARGET", target)
            .env("RELAY_ORACLE_OUT", &out_dir),
    )
}

fn build_rust() -> Result<PathBuf> {
    run_checked(cargo().args(["build", "--package", "relay-cli"]))?;
    let exe = if cfg!(windows) { "relay.exe" } else { "relay" };
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| repo_root().join("target"));
    Ok(target_dir.join("debug").join(exe))
}
