//! Crate dependency directions (docs/plans/native-rewrite-plan.md §2).
//!
//! Every workspace crate may depend only on the internal crates listed for
//! it here. The oracle suite (`relay-e2e`) and `xtask` depend on no relay
//! crate at all: the oracle stays black-box by construction.

use std::collections::BTreeSet;

use serde::Deserialize;

use crate::{Result, cargo};

const ALLOWED: &[(&str, &[&str])] = &[
    ("relay-domain", &[]),
    ("relay-store", &["relay-domain"]),
    ("relay-config", &["relay-domain"]),
    ("relay-harness", &["relay-domain"]),
    ("relay-providers", &["relay-domain"]),
    (
        "relay-engine",
        &[
            "relay-domain",
            "relay-store",
            "relay-config",
            "relay-harness",
        ],
    ),
    ("relay-api", &["relay-domain"]),
    (
        "relay-ops",
        &[
            "relay-domain",
            "relay-store",
            "relay-config",
            "relay-harness",
            "relay-providers",
            "relay-engine",
            "relay-api",
        ],
    ),
    ("relay-server", &["relay-domain", "relay-api", "relay-ops"]),
    (
        "relay-cli",
        &["relay-domain", "relay-api", "relay-ops", "relay-server"],
    ),
    ("relay-e2e", &[]),
    ("xtask", &[]),
];

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<Package>,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    dependencies: Vec<Dependency>,
}

#[derive(Deserialize)]
struct Dependency {
    name: String,
    path: Option<String>,
}

pub fn run() -> Result<()> {
    let output = cargo()
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .output()
        .map_err(|err| format!("cannot run cargo metadata: {err}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    let metadata: Metadata = serde_json::from_slice(&output.stdout)
        .map_err(|err| format!("cannot parse cargo metadata: {err}"))?;
    let violations = check(&metadata.packages);
    if violations.is_empty() {
        println!(
            "arch: {} crates, all dependency edges allowed",
            metadata.packages.len()
        );
        Ok(())
    } else {
        Err(format!(
            "forbidden dependency edges:\n  {}",
            violations.join("\n  ")
        ))
    }
}

fn check(packages: &[Package]) -> Vec<String> {
    let workspace: BTreeSet<&str> = packages.iter().map(|p| p.name.as_str()).collect();
    let mut violations = Vec::new();
    for package in packages {
        let Some((_, allowed)) = ALLOWED.iter().find(|(name, _)| *name == package.name) else {
            violations.push(format!(
                "{}: crate is missing from the ALLOWED table",
                package.name
            ));
            continue;
        };
        for dep in &package.dependencies {
            let internal = dep.path.is_some() || workspace.contains(dep.name.as_str());
            if internal && !allowed.contains(&dep.name.as_str()) {
                violations.push(format!("{} -> {}", package.name, dep.name));
            }
        }
    }
    violations
}
