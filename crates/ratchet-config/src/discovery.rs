//! Project discovery (SPEC §13): repository facts written to
//! `.ratchet/profile.yaml`. Never provider configuration.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use regex::Regex;

use crate::yaml::emit_scalar;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectProfile {
    pub languages: Vec<String>,
    pub frameworks: Vec<String>,
    pub package_managers: Vec<String>,
    pub instructions: Vec<String>,
    /// Label → command, in discovery order.
    pub tests: Vec<(String, String)>,
    pub default_branch: String,
}

const LANGUAGE_EXTENSIONS: &[(&str, &str)] = &[
    (".py", "python"),
    (".pyi", "python"),
    (".ts", "typescript"),
    (".tsx", "typescript"),
    (".js", "javascript"),
    (".jsx", "javascript"),
    (".mjs", "javascript"),
    (".cjs", "javascript"),
    (".rs", "rust"),
    (".go", "go"),
    (".java", "java"),
    (".kt", "kotlin"),
    (".kts", "kotlin"),
    (".rb", "ruby"),
    (".php", "php"),
    (".cs", "csharp"),
    (".swift", "swift"),
    (".c", "c"),
    (".h", "c"),
    (".cpp", "cpp"),
    (".hpp", "cpp"),
    (".cc", "cpp"),
    (".html", "html"),
    (".css", "css"),
    (".scss", "scss"),
    (".sh", "shell"),
    (".ps1", "powershell"),
    (".sql", "sql"),
];

const FRAMEWORK_MARKERS: &[(&str, &[&str])] = &[
    (
        "nextjs",
        &["next.config.js", "next.config.mjs", "next.config.ts"],
    ),
    (
        "vite",
        &["vite.config.js", "vite.config.mjs", "vite.config.ts"],
    ),
    ("sveltekit", &["svelte.config.js", "svelte.config.ts"]),
    (
        "astro",
        &["astro.config.js", "astro.config.mjs", "astro.config.ts"],
    ),
    ("tailwindcss", &["tailwind.config.js", "tailwind.config.ts"]),
    ("django", &["manage.py"]),
    ("remix", &["remix.config.js", "remix.config.ts"]),
];

const MANIFEST_PROBES: &[(&str, &[&str])] = &[
    (
        "pyproject.toml",
        &["fastapi", "django", "flask", "streamlit", "pytest"],
    ),
    (
        "package.json",
        &["react", "vue", "angular", "svelte", "express", "next"],
    ),
    ("Cargo.toml", &["axum", "actix", "rocket", "tokio"]),
    ("go.mod", &["gin", "echo", "chi"]),
];

const PACKAGE_MANAGER_MARKERS: &[(&str, &[&str])] = &[
    ("uv", &["uv.lock"]),
    ("pnpm", &["pnpm-lock.yaml"]),
    ("yarn", &["yarn.lock"]),
    ("npm", &["package-lock.json"]),
    ("bun", &["bun.lock", "bun.lockb"]),
    ("poetry", &["poetry.lock"]),
    ("pip", &["requirements.txt", "requirements-dev.txt"]),
    ("pipenv", &["Pipfile.lock"]),
    ("cargo", &["Cargo.lock"]),
    ("go", &["go.mod", "go.sum"]),
];

const INSTRUCTION_FILES: &[&str] = &["AGENTS.md", "CONTRIBUTING.md", "CLAUDE.md"];

const EXCLUDED_DIRS: &[&str] = &[
    ".git",
    ".venv",
    "venv",
    "node_modules",
    "dist",
    "build",
    "__pycache__",
    ".ratchet",
    ".idea",
    ".vscode",
];

pub fn discover_profile(root: &Path) -> ProjectProfile {
    ProjectProfile {
        languages: discover_languages(root),
        frameworks: discover_frameworks(root),
        package_managers: discover_package_managers(root),
        instructions: discover_instructions(root),
        tests: discover_tests(root),
        default_branch: discover_default_branch(root),
    }
}

/// Python `read_text(encoding="utf-8", errors="ignore")`.
fn read_text_ignoring_errors(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let mut out = String::with_capacity(bytes.len());
    let mut rest = bytes.as_slice();
    loop {
        match std::str::from_utf8(rest) {
            Ok(valid) => {
                out.push_str(valid);
                return Some(out);
            }
            Err(err) => {
                let (valid, after) = rest.split_at(err.valid_up_to());
                out.push_str(std::str::from_utf8(valid).unwrap_or_default());
                let skip = err.error_len().unwrap_or(after.len());
                rest = &after[skip..];
            }
        }
    }
}

/// Every file under `root` as `os.walk` sees it: excluded directories are
/// pruned, symlinked directories are listed but not descended into.
fn walk_source_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut subdirs = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            let is_dir = if file_type.is_symlink() {
                std::fs::metadata(&path).is_ok_and(|m| m.is_dir())
            } else {
                file_type.is_dir()
            };
            if is_dir {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !EXCLUDED_DIRS.contains(&name.as_str()) && !file_type.is_symlink() {
                    subdirs.push(path);
                }
            } else {
                files.push(path);
            }
        }
        pending.extend(subdirs);
    }
    files
}

/// Python `PurePath.suffix`: `name[i:]` for the last dot at `0 < i < len - 1`,
/// so dot-files such as `.bashrc` and names ending in a dot have none.
fn suffix(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    match name.rfind('.') {
        Some(i) if i > 0 && i + 1 < name.len() => name[i..].to_owned(),
        _ => String::new(),
    }
}

fn discover_languages(root: &Path) -> Vec<String> {
    let mut languages = BTreeSet::new();
    for path in walk_source_files(root) {
        let ext = suffix(&path).to_lowercase();
        if let Some((_, language)) = LANGUAGE_EXTENSIONS.iter().find(|(e, _)| *e == ext) {
            languages.insert((*language).to_owned());
        }
    }
    languages.into_iter().collect()
}

fn discover_frameworks(root: &Path) -> Vec<String> {
    let mut frameworks = BTreeSet::new();
    for (framework, markers) in FRAMEWORK_MARKERS {
        if markers.iter().any(|m| root.join(m).is_file()) {
            frameworks.insert((*framework).to_owned());
        }
    }
    for (manifest, probes) in MANIFEST_PROBES {
        let path = root.join(manifest);
        if !path.is_file() {
            continue;
        }
        let Some(text) = read_text_ignoring_errors(&path) else {
            continue;
        };
        for probe in *probes {
            let pattern = format!(r"\b{}\b", regex::escape(probe));
            if Regex::new(&pattern).is_ok_and(|re| re.is_match(&text)) {
                frameworks.insert((*probe).to_owned());
            }
        }
    }
    frameworks.into_iter().collect()
}

fn discover_package_managers(root: &Path) -> Vec<String> {
    let mut managers = BTreeSet::new();
    for (manager, markers) in PACKAGE_MANAGER_MARKERS {
        if markers.iter().any(|m| root.join(m).is_file()) {
            managers.insert((*manager).to_owned());
        }
    }
    managers.into_iter().collect()
}

fn discover_instructions(root: &Path) -> Vec<String> {
    let mut instructions = Vec::new();
    for name in INSTRUCTION_FILES {
        if root.join(name).is_file() {
            instructions.push((*name).to_owned());
        } else if root.join("docs").join(name).is_file() {
            instructions.push(format!("docs/{name}"));
        }
    }
    instructions
}

/// Python truthiness of a JSON value.
fn truthy(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Null => false,
        serde_json::Value::Bool(b) => *b,
        serde_json::Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        serde_json::Value::String(s) => !s.is_empty(),
        serde_json::Value::Array(a) => !a.is_empty(),
        serde_json::Value::Object(o) => !o.is_empty(),
    }
}

fn discover_tests(root: &Path) -> Vec<(String, String)> {
    let mut tests = Vec::new();
    let pyproject = root.join("pyproject.toml");
    if pyproject.is_file() {
        let text = read_text_ignoring_errors(&pyproject).unwrap_or_default();
        if text.contains("[tool.pytest") {
            let command = if root.join("uv.lock").is_file() {
                "uv run pytest"
            } else {
                "pytest"
            };
            tests.push(("backend".to_owned(), command.to_owned()));
        }
    }
    let package_json = root.join("package.json");
    if package_json.is_file() {
        let data = std::fs::read_to_string(&package_json)
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
        let has_test_script = data
            .as_ref()
            .and_then(|d| d.get("scripts"))
            .and_then(|s| s.get("test"))
            .is_some_and(truthy);
        if has_test_script {
            let prefix = if root.join("pnpm-lock.yaml").is_file() {
                "pnpm"
            } else if root.join("yarn.lock").is_file() {
                "yarn"
            } else if root.join("bun.lock").is_file() || root.join("bun.lockb").is_file() {
                "bun"
            } else {
                "npm"
            };
            tests.push(("frontend".to_owned(), format!("{prefix} test")));
        }
    }
    if root.join("Cargo.toml").is_file() {
        tests.push(("rust".to_owned(), "cargo test".to_owned()));
    }
    if root.join("go.mod").is_file() {
        tests.push(("go".to_owned(), "go test ./...".to_owned()));
    }
    tests
}

fn discover_default_branch(root: &Path) -> String {
    let head = root.join(".git").join("HEAD");
    if head.is_file() {
        let reference = read_text_ignoring_errors(&head).unwrap_or_default();
        if let Some(branch) = reference.trim().strip_prefix("ref: refs/heads/") {
            return branch.to_owned();
        }
    }
    "main".to_owned()
}

impl ProjectProfile {
    /// `yaml.safe_dump({"project": profile}, sort_keys=False)`.
    pub fn to_yaml(&self) -> String {
        let mut out = String::from("project:\n");
        let lists = [
            ("languages", &self.languages),
            ("frameworks", &self.frameworks),
            ("package_managers", &self.package_managers),
            ("instructions", &self.instructions),
        ];
        for (key, items) in lists {
            if items.is_empty() {
                out.push_str(&format!("  {key}: []\n"));
            } else {
                out.push_str(&format!("  {key}:\n"));
                for item in items {
                    out.push_str(&format!("  - {}\n", emit_scalar(item)));
                }
            }
        }
        if self.tests.is_empty() {
            out.push_str("  tests: {}\n");
        } else {
            out.push_str("  tests:\n");
            for (label, command) in &self.tests {
                out.push_str(&format!(
                    "    {}: {}\n",
                    emit_scalar(label),
                    emit_scalar(command)
                ));
            }
        }
        out.push_str(&format!(
            "  default_branch: {}\n",
            emit_scalar(&self.default_branch)
        ));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suffix_matches_purepath() {
        assert_eq!(suffix(Path::new("a/b.PY")), ".PY");
        assert_eq!(suffix(Path::new(".bashrc")), "");
        assert_eq!(suffix(Path::new("archive.tar.gz")), ".gz");
        assert_eq!(suffix(Path::new("noext")), "");
        assert_eq!(suffix(Path::new("trailing.")), "");
        assert_eq!(suffix(Path::new("..py")), ".py");
    }

    #[test]
    fn empty_profile_yaml() {
        let profile = ProjectProfile {
            default_branch: "main".into(),
            ..Default::default()
        };
        assert_eq!(
            profile.to_yaml(),
            "project:\n  languages: []\n  frameworks: []\n  package_managers: []\n  instructions: []\n  tests: {}\n  default_branch: main\n"
        );
    }
}
