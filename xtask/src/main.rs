//! `cargo xtask <command>` — repository automation.
//!
//! * `arch` — enforce the crate dependency directions.
//! * `reference` — check out and install the pinned reference implementation.
//! * `oracle [--target rust|reference] [-- <cargo test args>]` — run the oracle suite.
//! * `parity` — diff the normalized oracle artifacts of both targets.
//! * `gen-migrations [--check]` — regenerate the store's migration statements
//!   from the reference (`--check` fails on drift).
//! * `ts-types [--check]` — regenerate the desktop app's TypeScript wire
//!   types from `ratchet-api` (`--check` fails on drift).
//! * `release-check [<tag>] [--notes-out <path>]` — tag/version/CHANGELOG
//!   parity gate for a release.
//! * `dist-cli --target <triple> --bin <path> --out <dir>` — one CLI
//!   release archive and its checksum.
//! * `smoke-cli <archive>` — run an unpacked archive's `ratchet` outside the
//!   checkout.

mod arch;
mod gen_migrations;
mod oracle;
mod parity;
mod reference;
mod release;
mod ts_types;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

type Result<T> = std::result::Result<T, String>;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (command, rest) = match args.split_first() {
        Some((command, rest)) => (command.as_str(), rest),
        None => ("help", &[][..]),
    };
    let outcome = match command {
        "arch" => arch::run(),
        "reference" => {
            reference::ensure().map(|installed| println!("{}", installed.entry_point.display()))
        }
        "oracle" => oracle::run(rest),
        "parity" => parity::run(),
        "gen-migrations" => gen_migrations::run(rest),
        "ts-types" => ts_types::run(rest),
        "release-check" => release::check(rest),
        "dist-cli" => release::dist_cli(rest),
        "smoke-cli" => release::smoke_cli(rest),
        _ => {
            eprintln!(
                "usage: cargo xtask <arch | reference | oracle [--target rust|reference] [-- <test args>] | parity | gen-migrations [--check] | ts-types [--check] | release-check [<tag>] [--notes-out <path>] | dist-cli --target <triple> --bin <path> --out <dir> | smoke-cli <archive>>"
            );
            return ExitCode::from(2);
        }
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("xtask {command}: {message}");
            ExitCode::FAILURE
        }
    }
}

/// The repository root (the parent of this crate's directory).
fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn cargo() -> std::process::Command {
    std::process::Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned()))
}

fn run_checked(command: &mut std::process::Command) -> Result<()> {
    let status = command
        .status()
        .map_err(|err| format!("cannot run {command:?}: {err}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{command:?} exited with {status}"))
    }
}
