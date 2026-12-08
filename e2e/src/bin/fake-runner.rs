//! Scripted stand-in for a runner CLI (codex / claude / agy), also usable
//! as a verification command.
//!
//! Ratchet passes a runner child only an allow-listed environment, so the
//! script travels through argv instead: tests put
//! `extra_args: ["--fake-script", "<path>"]` in ratchet.yaml.
//!
//! Modes:
//! * `--version` → prints `fake-runner 1.2.3`;
//! * `--help` → advertises `--disable-slash-commands` (antigravity preflight);
//! * `login status` → prints `Logged in using ChatGPT`;
//! * `--fake-grandchild <pidfile>` → writes its pid, then sleeps (tree-kill probe);
//! * `--fake-check <file> <needle>` → verification stand-in: exit 0 when the
//!   workspace file contains `needle`, else exit 1;
//! * anything else → runs the script named by `--fake-script <path>`, or
//!   `.fake-runner.json` in the working directory when no `--fake-script`
//!   is given (protocol participants may not carry `extra_args`).
//!
//! Script (JSON): one step, or `{"steps": [step, ...]}` consumed one per
//! invocation (a `<script>.count` file next to the script keeps the cursor).
//! ```json
//! {
//!   "record": "<path>",          // optional: write argv/stdin/env keys/cwd here
//!   "stdout": ["line", "..."],   // "{{stdin}}" becomes the JSON-escaped stdin
//!   "stderr": "text",
//!   "write_files": {"rel/path": "content"},   // relative to the working dir
//!   "delete_files": ["rel/path"],
//!   "spawn_grandchild": "<pidfile>",
//!   "sleep_ms": 0,
//!   "exit_code": 0
//! }
//! ```

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;

use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize, Default, Clone)]
#[serde(deny_unknown_fields)]
struct Step {
    record: Option<String>,
    #[serde(default)]
    stdout: Vec<String>,
    #[serde(default)]
    stderr: String,
    #[serde(default)]
    write_files: BTreeMap<String, String>,
    #[serde(default)]
    delete_files: Vec<String>,
    spawn_grandchild: Option<String>,
    #[serde(default)]
    sleep_ms: u64,
    #[serde(default)]
    exit_code: u8,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Script {
    Steps { steps: Vec<Step> },
    Single(Step),
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().map(String::as_str).eq(["debug", "models"])
        && let Some(home) = std::env::var_os("CODEX_HOME")
    {
        let file = std::path::PathBuf::from(home).join("ratchet-test-models.json");
        print!(
            "{}",
            std::fs::read_to_string(file).expect("fake models catalog")
        );
        return ExitCode::SUCCESS;
    }
    if args
        .iter()
        .map(String::as_str)
        .rev()
        .take(3)
        .eq(["--json", "list", "mcp"])
        && let Some(home) = std::env::var_os("CODEX_HOME")
    {
        let file = std::path::PathBuf::from(home).join("ratchet-test-mcp.json");
        print!(
            "{}",
            std::fs::read_to_string(file).expect("fake MCP registry")
        );
        return ExitCode::SUCCESS;
    }
    match args.as_slice() {
        [flag] if flag == "--version" => {
            println!("fake-runner 1.2.3");
            return ExitCode::SUCCESS;
        }
        [flag] if flag == "--help" => {
            // Antigravity refuses to spawn unless its help advertises this clamp.
            println!(
                "usage: fake-runner [options]\n  --disable-slash-commands  never run slash commands"
            );
            return ExitCode::SUCCESS;
        }
        [login, status] if login == "login" && status == "status" => {
            println!("Logged in using ChatGPT");
            return ExitCode::SUCCESS;
        }
        [flag, pidfile] if flag == "--fake-grandchild" => {
            std::fs::write(pidfile, std::process::id().to_string()).expect("write pidfile");
            std::thread::sleep(Duration::from_secs(120));
            return ExitCode::SUCCESS;
        }
        [flag, file, needle] if flag == "--fake-check" => {
            let content = std::fs::read_to_string(file).unwrap_or_default();
            return if content.contains(needle.as_str()) {
                println!("check {file}: ok");
                ExitCode::SUCCESS
            } else {
                println!("check {file}: missing {needle:?}");
                ExitCode::from(1)
            };
        }
        _ => {}
    }

    let script_path = args
        .windows(2)
        .find(|pair| pair[0] == "--fake-script")
        .map_or_else(|| ".fake-runner.json".to_owned(), |pair| pair[1].clone());
    let script: Script = serde_json::from_str(
        &std::fs::read_to_string(&script_path).expect("fake-runner: read script"),
    )
    .expect("fake-runner: parse script");
    let step = match script {
        Script::Single(step) => step,
        Script::Steps { steps } => {
            let cursor_path = format!("{script_path}.count");
            let cursor: usize = std::fs::read_to_string(&cursor_path)
                .ok()
                .and_then(|c| c.trim().parse().ok())
                .unwrap_or(0);
            std::fs::write(&cursor_path, (cursor + 1).to_string()).expect("write cursor");
            match steps.get(cursor) {
                Some(step) => step.clone(),
                None => {
                    eprintln!("fake-runner: script exhausted at step {}", cursor + 1);
                    return ExitCode::from(99);
                }
            }
        }
    };

    let mut stdin = String::new();
    std::io::stdin()
        .read_to_string(&mut stdin)
        .expect("fake-runner: read stdin");

    if let Some(record) = &step.record {
        let mut env_keys: Vec<String> = std::env::vars_os()
            .map(|(k, _)| k.to_string_lossy().into_owned())
            .collect();
        env_keys.sort();
        let cwd = std::env::current_dir()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let payload = json!({
            "argv": args,
            "stdin": stdin,
            "env_keys": env_keys,
            "cwd": cwd.strip_prefix(r"\\?\").unwrap_or(&cwd),
        });
        std::fs::write(
            record,
            serde_json::to_string_pretty(&payload).expect("serialize record"),
        )
        .expect("fake-runner: write record");
    }

    for (relative, content) in &step.write_files {
        let path = Path::new(relative);
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).expect("fake-runner: create dirs");
        }
        std::fs::write(path, content).expect("fake-runner: write file");
    }
    for relative in &step.delete_files {
        let _ = std::fs::remove_file(relative);
    }

    if let Some(pidfile) = &step.spawn_grandchild {
        #[expect(
            clippy::zombie_processes,
            reason = "the grandchild must live until Ratchet kills the process tree"
        )]
        let _grandchild = Command::new(std::env::current_exe().expect("current exe"))
            .args(["--fake-grandchild", pidfile])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("fake-runner: spawn grandchild");
        // Give the grandchild time to write its pid before we can be killed.
        for _ in 0..200 {
            if Path::new(pidfile).exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    let escaped_stdin = serde_json::to_string(&stdin).expect("escape stdin");
    let escaped_stdin = &escaped_stdin[1..escaped_stdin.len() - 1];
    let model_arg = args
        .windows(2)
        .find(|pair| pair[0] == "-m" || pair[0] == "--model")
        .map(|pair| pair[1].as_str())
        .unwrap_or("");
    let mut out = std::io::stdout().lock();
    for line in &step.stdout {
        writeln!(
            out,
            "{}",
            line.replace("{{stdin}}", escaped_stdin)
                .replace("{{model}}", model_arg)
        )
        .expect("write stdout");
    }
    out.flush().expect("flush stdout");
    drop(out);
    if !step.stderr.is_empty() {
        eprint!("{}", step.stderr);
    }

    std::thread::sleep(Duration::from_millis(step.sleep_ms));
    ExitCode::from(step.exit_code)
}
