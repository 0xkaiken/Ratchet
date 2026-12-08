//! Run the oracle suite against one target.
//!
//! The suite (`ratchet-e2e`) never builds or locates Ratchet itself: this
//! command resolves the target binary and hands it over in `RATCHET_BIN`,
//! together with `RATCHET_TARGET` and the artifact directory.

use std::path::PathBuf;

use crate::{Result, cargo, reference, repo_root, run_checked};

pub fn run(args: &[String]) -> Result<()> {
    let (own, test_args) = match args.iter().position(|arg| arg == "--") {
        Some(split) => (&args[..split], &args[split + 1..]),
        None => (args, &[][..]),
    };
    let target = match own {
        [] => "rust",
        [flag, value] if flag == "--target" => value.as_str(),
        _ => return Err("expected [--target rust|reference]".to_owned()),
    };

    let (ratchet_bin, reference_bin) = match target {
        "rust" => (build_rust()?, None),
        "reference" => {
            let reference_bin = reference::ensure()?.entry_point;
            (reference_bin.clone(), Some(reference_bin))
        }
        other => return Err(format!("unknown target '{other}'")),
    };

    let out_dir = repo_root().join("e2e").join("out").join(target);
    if out_dir.exists() {
        std::fs::remove_dir_all(&out_dir).map_err(|err| format!("{}: {err}", out_dir.display()))?;
    }

    let mut command = cargo();
    command
        .args(["test", "--package", "ratchet-e2e", "--"])
        .args(test_args)
        .env("RATCHET_BIN", &ratchet_bin)
        .env("RATCHET_TARGET", target)
        .env("RATCHET_ORACLE_OUT", &out_dir);
    if let Some(reference_bin) = &reference_bin {
        command.env("RATCHET_REFERENCE_BIN", reference_bin);
    }
    run_checked(&mut command)
}

fn build_rust() -> Result<PathBuf> {
    run_checked(cargo().args(["build", "--package", "ratchet-cli"]))?;
    let exe = if cfg!(windows) {
        "ratchet.exe"
    } else {
        "ratchet"
    };
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| repo_root().join("target"));
    Ok(target_dir.join("debug").join(exe))
}
