//! Scripted stand-in for a harness CLI (codex / claude / agy).
//!
//! Relay passes a harness child only an allow-listed environment, so the
//! script travels through argv instead: tests put
//! `extra_args: ["--fake-script", "<path>"]` in relay.yaml.
//!
//! Modes:
//! * `--version` → prints `fake-harness 1.2.3`;
//! * `--help` → advertises `--disable-slash-commands` (antigravity preflight);
//! * `login status` → prints `Logged in using ChatGPT`;
//! * `--fake-grandchild <pidfile>` → writes its pid, then sleeps (tree-kill probe);
//! * anything else → runs the script named by `--fake-script <path>`.
//!
//! Script (JSON):
//! ```json
//! {
//!   "record": "<path>",          // optional: write argv/stdin/env keys/cwd here
//!   "stdout": ["line", "..."],   // "{{stdin}}" becomes the JSON-escaped stdin
//!   "stderr": "text",
//!   "spawn_grandchild": "<pidfile>",
//!   "sleep_ms": 0,
//!   "exit_code": 0
//! }
//! ```

use std::io::{Read, Write};
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;

use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Script {
    record: Option<String>,
    #[serde(default)]
    stdout: Vec<String>,
    #[serde(default)]
    stderr: String,
    spawn_grandchild: Option<String>,
    #[serde(default)]
    sleep_ms: u64,
    #[serde(default)]
    exit_code: u8,
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [flag] if flag == "--version" => {
            println!("fake-harness 1.2.3");
            return ExitCode::SUCCESS;
        }
        [flag] if flag == "--help" => {
            // Antigravity refuses to spawn unless its help advertises this clamp.
            println!(
                "usage: fake-harness [options]\n  --disable-slash-commands  never run slash commands"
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
        _ => {}
    }

    let script_path = args
        .windows(2)
        .find(|pair| pair[0] == "--fake-script")
        .map(|pair| pair[1].clone())
        .expect("fake-harness: missing --fake-script <path>");
    let script: Script = serde_json::from_str(
        &std::fs::read_to_string(&script_path).expect("fake-harness: read script"),
    )
    .expect("fake-harness: parse script");

    let mut stdin = String::new();
    std::io::stdin()
        .read_to_string(&mut stdin)
        .expect("fake-harness: read stdin");

    if let Some(record) = &script.record {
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
        .expect("fake-harness: write record");
    }

    if let Some(pidfile) = &script.spawn_grandchild {
        #[expect(
            clippy::zombie_processes,
            reason = "the grandchild must live until Relay kills the process tree"
        )]
        let _grandchild = Command::new(std::env::current_exe().expect("current exe"))
            .args(["--fake-grandchild", pidfile])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("fake-harness: spawn grandchild");
        // Give the grandchild time to write its pid before we can be killed.
        for _ in 0..200 {
            if std::path::Path::new(pidfile).exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    let escaped_stdin = serde_json::to_string(&stdin).expect("escape stdin");
    let escaped_stdin = &escaped_stdin[1..escaped_stdin.len() - 1];
    let mut out = std::io::stdout().lock();
    for line in &script.stdout {
        writeln!(out, "{}", line.replace("{{stdin}}", escaped_stdin)).expect("write stdout");
    }
    out.flush().expect("flush stdout");
    drop(out);
    if !script.stderr.is_empty() {
        eprint!("{}", script.stderr);
    }

    std::thread::sleep(Duration::from_millis(script.sleep_ms));
    ExitCode::from(script.exit_code)
}
