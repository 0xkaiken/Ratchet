//! Parity gate: every artifact the Rust target produced must equal the
//! reference artifact of the same test, apart from the `target` field.
//! Native-only artifacts (behavior the reference doesn't have) are counted
//! but not compared.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;

use crate::{Result, repo_root};

pub fn run() -> Result<()> {
    let out = repo_root().join("e2e").join("out");
    let rust = read_dir(&out.join("rust"))?;
    let reference = read_dir(&out.join("reference"))?;

    let mut failures = Vec::new();
    let mut native_only = 0;
    for (name, rust_artifact) in &rust {
        if rust_artifact.get("native_only") == Some(&Value::Bool(true)) {
            native_only += 1;
            continue;
        }
        match reference.get(name) {
            None => failures.push(format!("{name}: no reference artifact")),
            Some(reference_artifact) if reference_artifact != rust_artifact => {
                failures.push(format!("{name}: artifacts differ"));
            }
            Some(_) => {}
        }
    }

    println!(
        "parity: {} rust artifacts compared, {} differ ({native_only} native-only not compared)",
        rust.len() - native_only,
        failures.len()
    );
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

fn read_dir(dir: &Path) -> Result<BTreeMap<String, Value>> {
    let mut artifacts = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(artifacts);
    };
    for entry in entries {
        let path = entry.map_err(|err| err.to_string())?.path();
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let text =
            std::fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()))?;
        let mut value: Value =
            serde_json::from_str(&text).map_err(|err| format!("{}: {err}", path.display()))?;
        if let Value::Object(map) = &mut value {
            map.remove("target");
        }
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        artifacts.insert(name, value);
    }
    Ok(artifacts)
}
