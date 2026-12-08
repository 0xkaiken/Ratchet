//! Oracle suite runner.
//!
//! Every oracle test drives a `ratchet` executable through its public surface
//! only (argv, stdout/stderr, exit code, REST/WebSocket, files, the SQLite
//! ledger), then writes one normalized JSON artifact to
//! `$RATCHET_ORACLE_OUT/<test>.json`.
//! `cargo xtask parity` requires the reference and Rust artifacts of each
//! test to be identical.
//!
//! Environment (set by `cargo xtask oracle`):
//! * `RATCHET_BIN` — the executable under test (required);
//! * `RATCHET_TARGET` — `reference` or `rust`;
//! * `RATCHET_ORACLE_OUT` — artifact directory (optional).

pub mod fake_openai;
pub mod http;
pub mod ledger;
pub mod normalize;
pub mod scripts;

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::normalize::Normalizer;

/// Rewrite slices, in order. A test declares the slice at which the Rust
/// build must pass it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Slice {
    R1,
    R2,
    R3,
    R4,
    R5,
    /// Rooms land in steps (`R6(1)`…`R6(6)`); each step is its own PR.
    R6(u8),
    /// Provenance and the server land in steps (`R7(1)`…), like Rooms.
    R7(u8),
    /// The sidecar, the endpoint additions and the desktop app (`R8(1)`…).
    R8(u8),
}

/// The last slice the Rust build has completed. Bumped by each slice's PR;
/// oracle tests of later slices are skipped on the Rust target.
pub const RUST_COMPLETED: Option<Slice> = Some(Slice::R8(6));

/// How a step's stdout/stderr is compared.
#[derive(Debug, Clone, Copy)]
pub enum OutputMode {
    /// Human-readable output: box-drawing characters dropped and whitespace
    /// collapsed, so layout may differ while content and order may not.
    Text,
    /// Machine output: compared after placeholder substitution only.
    Exact,
}

#[derive(Debug)]
pub struct Step {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// A running `ratchet serve` for the oracle's workspace; killed on drop. Its
/// log output is not observed (uvicorn's lines are not a contract).
#[derive(Debug)]
pub struct Server {
    child: Child,
    pub port: u16,
    /// A sidecar's stdin, held open: closing it is the parent dying.
    stdin: Option<ChildStdin>,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// What one WebSocket session observed.
#[derive(Debug)]
pub struct WsSession {
    /// `101` when the upgrade succeeded, else the refusal's HTTP status.
    pub status: u16,
    /// Text frames received, in order.
    pub frames: Vec<String>,
    /// The close code the server sent, if it closed the session.
    pub close_code: Option<u16>,
}

#[derive(Debug)]
pub struct Oracle {
    name: String,
    target: String,
    ratchet_bin: PathBuf,
    reference_bin: Option<PathBuf>,
    _root: tempfile::TempDir,
    root: PathBuf,
    workspace: PathBuf,
    home: PathBuf,
    env: BTreeMap<String, OsString>,
    steps: Vec<Value>,
    extra: BTreeMap<String, Value>,
    captured_files: Vec<String>,
    normalizer: Normalizer,
    /// Started by [`Oracle::native`]: no reference counterpart.
    native_only: bool,
}

impl Oracle {
    /// Start an oracle test, or return `None` (and print why) when the Rust
    /// target has not reached `slice` yet.
    pub fn start(name: &str, slice: Slice) -> Option<Oracle> {
        Self::start_in(name, slice, "ws")
    }

    /// Like [`Oracle::start`], with a custom workspace directory name
    /// (e.g. non-ASCII names).
    pub fn start_in(name: &str, slice: Slice, workspace_dir: &str) -> Option<Oracle> {
        let ratchet_bin = PathBuf::from(
            std::env::var_os("RATCHET_BIN")
                .expect("RATCHET_BIN is not set; run the suite through `cargo xtask oracle`"),
        );
        let target = std::env::var("RATCHET_TARGET").unwrap_or_else(|_| "reference".to_owned());
        if target == "rust" && RUST_COMPLETED.is_none_or(|done| slice > done) {
            println!("oracle {name}: skipped on rust until slice {slice:?}");
            return None;
        }

        let tmp = tempfile::Builder::new()
            .prefix("oracle-")
            .tempdir_in({
                let tmp = target_dir().join("tmp");
                std::fs::create_dir_all(&tmp).expect("create target tmp");
                tmp
            })
            .expect("create oracle temp dir");
        let root = canonical(tmp.path());
        let workspace = root.join(workspace_dir);
        let home = root.join("home");
        for dir in [&workspace, &home, &root.join("tmp")] {
            std::fs::create_dir_all(dir).expect("create oracle dirs");
        }

        let mut normalizer = Normalizer::new();
        normalizer.path(&workspace, "<workspace>");
        normalizer.path(&home, "<home>");
        normalizer.path(&root, "<root>");
        normalizer.path(&fake_runner_path(), "<fake-runner>");

        let mut oracle = Oracle {
            name: name.to_owned(),
            target,
            ratchet_bin,
            reference_bin: None,
            _root: tmp,
            env: BTreeMap::new(),
            steps: Vec::new(),
            extra: BTreeMap::new(),
            captured_files: Vec::new(),
            normalizer,
            native_only: false,
            workspace,
            home,
            root,
        };
        oracle.env = oracle.base_env();
        Some(oracle)
    }

    /// Start a native-only test: behavior the reference doesn't have (R8
    /// sidecar mode and endpoint additions). Skipped on the reference
    /// target; its artifact is marked `native_only` and parity skips it.
    pub fn native(name: &str, slice: Slice) -> Option<Oracle> {
        if std::env::var("RATCHET_TARGET").as_deref() != Ok("rust") {
            println!("oracle {name}: native-only test, runs on the rust target only");
            return None;
        }
        let mut oracle = Self::start(name, slice)?;
        oracle.native_only = true;
        Some(oracle)
    }

    /// Start a cross-implementation test: runs only on the Rust target and
    /// needs `RATCHET_REFERENCE_BIN` (set by `cargo xtask oracle --target rust`).
    /// Cross tests assert directly and write no artifact.
    pub fn cross(name: &str, slice: Slice) -> Option<Oracle> {
        if std::env::var("RATCHET_TARGET").as_deref() != Ok("rust") {
            println!("oracle {name}: cross-implementation test, runs on the rust target only");
            return None;
        }
        let reference = std::env::var_os("RATCHET_REFERENCE_BIN").expect(
            "RATCHET_REFERENCE_BIN is not set; run through `cargo xtask oracle --target rust`",
        );
        let mut oracle = Self::start(name, slice)?;
        oracle.reference_bin = Some(PathBuf::from(reference));
        Some(oracle)
    }

    /// The workspace directory every command runs in.
    pub fn workspace(&self) -> &Path {
        &self.workspace
    }

    /// A scratch directory outside the workspace (scripts, records, pid files).
    pub fn scratch(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    /// Write a file relative to the workspace, creating parent directories.
    pub fn write(&self, relative: &str, content: &str) {
        let path = self.workspace.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create parent dir");
        }
        std::fs::write(&path, content).expect("write workspace file");
    }

    /// Run `git <args>` in the workspace (fixed identity, no host config).
    pub fn git(&self, args: &[&str]) {
        let status = Command::new("git")
            .args([
                "-c",
                "user.name=oracle",
                "-c",
                "user.email=oracle@example.invalid",
            ])
            .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
            .args(args)
            .current_dir(&self.workspace)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.root.join("gitconfig"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("run git");
        assert!(status.success(), "git {args:?} failed");
    }

    /// Initialize the workspace as a git repository and commit everything.
    pub fn git_commit_all(&self, message: &str) {
        if !self.workspace.join(".git").exists() {
            self.git(&["init", "-q", "-b", "main"]);
        }
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", message]);
    }

    /// Set an environment variable for all following `ratchet` invocations.
    pub fn set_env(&mut self, key: &str, value: impl Into<OsString>) {
        self.env.insert(key.to_owned(), value.into());
    }

    pub fn remove_env(&mut self, key: &str) {
        self.env.remove(key);
    }

    /// Register a literal that varies between runs (e.g. a server port) so
    /// artifacts stay comparable.
    pub fn placeholder(&mut self, literal: &str, placeholder: &str) {
        self.normalizer.literal(literal, placeholder);
    }

    /// Run `ratchet <args>` in the workspace; human-readable output.
    pub fn ratchet(&mut self, args: &[&str]) -> Step {
        self.ratchet_mode(args, OutputMode::Text)
    }

    /// Run `ratchet <args>` whose stdout is machine output (JSON).
    pub fn ratchet_exact(&mut self, args: &[&str]) -> Step {
        self.ratchet_mode(args, OutputMode::Exact)
    }

    /// Run `ratchet <args>` with the reference implementation (cross tests).
    pub fn reference(&mut self, args: &[&str]) -> Step {
        let bin = self
            .reference_bin
            .clone()
            .expect("reference() is only available in Oracle::cross tests");
        self.run_bin(&bin, args, OutputMode::Text)
    }

    fn ratchet_mode(&mut self, args: &[&str], mode: OutputMode) -> Step {
        let bin = self.ratchet_bin.clone();
        self.run_bin(&bin, args, mode)
    }

    /// Run `ratchet <args>` with `stdin` as its whole standard input.
    pub fn ratchet_stdin(&mut self, args: &[&str], stdin: &str) -> Step {
        let bin = self.ratchet_bin.clone();
        self.run_bin_with(&bin, args, OutputMode::Text, Some(stdin))
    }

    fn run_bin(&mut self, bin: &Path, args: &[&str], mode: OutputMode) -> Step {
        self.run_bin_with(bin, args, mode, None)
    }

    fn run_bin_with(
        &mut self,
        bin: &Path,
        args: &[&str],
        mode: OutputMode,
        stdin: Option<&str>,
    ) -> Step {
        let mut child = Command::new(bin)
            .args(args)
            .current_dir(&self.workspace)
            .env_clear()
            .envs(&self.env)
            .stdin(if stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|err| panic!("cannot run {}: {err}", bin.display()));
        if let (Some(data), Some(mut pipe)) = (stdin, child.stdin.take()) {
            // A child that refuses before reading everything is fine.
            let _ = pipe.write_all(data.as_bytes());
        }
        let output = child
            .wait_with_output()
            .unwrap_or_else(|err| panic!("cannot run {}: {err}", bin.display()));
        let step = Step {
            exit_code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        };
        self.steps.push(json!({
            "argv": args,
            "exit_code": step.exit_code,
            "mode": format!("{mode:?}"),
            "stdout": step.stdout,
            "stderr": step.stderr,
        }));
        step
    }

    /// Include these workspace files (relative paths) in the artifact.
    pub fn capture_files(&mut self, relative: &[&str]) {
        self.captured_files
            .extend(relative.iter().map(|s| (*s).to_owned()));
    }

    /// Attach extra observed data (fake server requests, runner records).
    pub fn attach(&mut self, key: &str, value: Value) {
        self.extra.insert(key.to_owned(), value);
    }

    /// Read-only view of the workspace ledger.
    pub fn ledger(&self) -> ledger::Ledger {
        ledger::Ledger::open(&self.workspace.join(".ratchet").join("ratchet.sqlite3"))
    }

    /// Write `sql` straight into the workspace ledger. Only for rows no
    /// current command writes: records an older Ratchet left behind (decisions
    /// without their exchange) or a damaged ledger's contradictions.
    pub fn ledger_sql(&self, sql: &str) {
        let path = self.workspace.join(".ratchet").join("ratchet.sqlite3");
        let conn = rusqlite::Connection::open(&path)
            .unwrap_or_else(|err| panic!("open ledger {}: {err}", path.display()));
        conn.execute_batch(sql)
            .unwrap_or_else(|err| panic!("{sql}: {err}"));
    }

    /// Start `ratchet serve --port <free port> <args>` in the workspace with
    /// the current environment and wait until it accepts connections. The
    /// port becomes the `<server-port>` placeholder.
    pub fn serve(&mut self, args: &[&str]) -> Server {
        let port = std::net::TcpListener::bind(("127.0.0.1", 0))
            .and_then(|listener| listener.local_addr())
            .map(|address| address.port())
            .expect("pick a free port");
        self.placeholder(&port.to_string(), "<server-port>");
        let mut child = Command::new(&self.ratchet_bin)
            .args(["serve", "--port", &port.to_string()])
            .args(args)
            .current_dir(&self.workspace)
            .env_clear()
            .envs(&self.env)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("start ratchet serve");
        let deadline = Instant::now() + Duration::from_secs(60);
        while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
            if let Some(status) = child.try_wait().expect("poll ratchet serve") {
                panic!("ratchet serve exited before listening: {status}");
            }
            assert!(Instant::now() < deadline, "ratchet serve never listened");
            std::thread::sleep(Duration::from_millis(50));
        }
        Server {
            child,
            port,
            stdin: None,
        }
    }

    /// Start `ratchet serve --sidecar --workspace <workspace>`, write `token`
    /// as the first line of its stdin (kept open), and wait for the ready
    /// line, which is recorded as a step and returned parsed. The port
    /// becomes the `<server-port>` placeholder.
    pub fn sidecar(&mut self, token: &str) -> (Server, Value) {
        let workspace = self.workspace.to_string_lossy().into_owned();
        let args = ["serve", "--sidecar", "--workspace", workspace.as_str()];
        let mut child = Command::new(&self.ratchet_bin)
            .args(args)
            .current_dir(&self.root)
            .env_clear()
            .envs(&self.env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("start ratchet serve --sidecar");
        let mut stdin = child.stdin.take().expect("sidecar stdin");
        writeln!(stdin, "{token}").expect("write sidecar token");
        stdin.flush().expect("flush sidecar token");
        let mut line = String::new();
        BufReader::new(child.stdout.take().expect("sidecar stdout"))
            .read_line(&mut line)
            .expect("read sidecar ready line");
        let ready: Value = serde_json::from_str(line.trim_end())
            .unwrap_or_else(|err| panic!("sidecar ready line {line:?}: {err}"));
        let port = ready["port"]
            .as_u64()
            .and_then(|p| u16::try_from(p).ok())
            .unwrap_or_else(|| panic!("sidecar ready line without a port: {ready}"));
        self.placeholder(&port.to_string(), "<server-port>");
        self.steps.push(json!({
            "argv": args,
            "exit_code": Value::Null,
            "mode": format!("{:?}", OutputMode::Exact),
            "stdout": line,
            "stderr": "",
        }));
        let server = Server {
            child,
            port,
            stdin: Some(stdin),
        };
        (server, ready)
    }

    /// Close a sidecar's stdin, as when its parent dies, and wait up to
    /// `within` for it to exit. Recorded as a step; `None` if it is still
    /// running.
    pub fn close_sidecar(&mut self, server: &mut Server, within: Duration) -> Option<i32> {
        drop(server.stdin.take());
        let deadline = Instant::now() + within;
        let code = loop {
            if let Some(status) = server.child.try_wait().expect("poll sidecar") {
                break Some(status.code().unwrap_or(-1));
            }
            if Instant::now() >= deadline {
                break None;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        self.steps
            .push(json!({"sidecar_stdin_closed": {"exit_code": code}}));
        code
    }

    /// Send one HTTP request to `server` and record it as a step; `token`
    /// travels as `Authorization: Bearer <token>`.
    pub fn http(
        &mut self,
        server: &Server,
        method: &str,
        path: &str,
        token: Option<&str>,
        body: Option<&str>,
    ) -> http::Response {
        let authorization = token.map(|t| format!("Bearer {t}"));
        let response = http::request(server.port, method, path, authorization.as_deref(), body);
        let headers: serde_json::Map<String, Value> = ["allow", "content-type", "www-authenticate"]
            .iter()
            .filter_map(|name| {
                response
                    .header(name)
                    .map(|value| ((*name).to_owned(), Value::String(value.to_owned())))
            })
            .collect();
        self.steps.push(json!({
            "http": {"method": method, "path": path, "authorization": authorization, "body": body},
            "status": response.status,
            "headers": headers,
            "body": response.body,
        }));
        response
    }

    /// Open `path` as a WebSocket on `server`, read `frames` text frames,
    /// then send `reply` (if any) and read until the server closes. Recorded
    /// as a step.
    pub fn ws(
        &mut self,
        server: &Server,
        path: &str,
        token: Option<&str>,
        frames: usize,
        reply: Option<&str>,
    ) -> WsSession {
        use tungstenite::client::IntoClientRequest;
        use tungstenite::{Error, HandshakeError, Message};

        let authorization = token.map(|t| format!("Bearer {t}"));
        let mut request = format!("ws://127.0.0.1:{}{path}", server.port)
            .into_client_request()
            .expect("websocket request");
        if let Some(value) = &authorization {
            request
                .headers_mut()
                .insert("authorization", value.parse().expect("header value"));
        }
        let stream =
            std::net::TcpStream::connect(("127.0.0.1", server.port)).expect("connect to server");
        stream
            .set_read_timeout(Some(Duration::from_secs(30)))
            .expect("set read timeout");
        let session = match tungstenite::client(request, stream) {
            Err(HandshakeError::Failure(Error::Http(response))) => WsSession {
                status: response.status().as_u16(),
                frames: Vec::new(),
                close_code: None,
            },
            Err(err) => panic!("websocket handshake {path}: {err}"),
            Ok((mut socket, _)) => {
                let mut received = Vec::new();
                let mut close_code = None;
                let mut read = |socket: &mut tungstenite::WebSocket<std::net::TcpStream>,
                                received: &mut Vec<String>|
                 -> bool {
                    match socket.read() {
                        Ok(Message::Text(text)) => {
                            received.push(text.to_string());
                            true
                        }
                        Ok(Message::Close(frame)) => {
                            close_code = frame.map(|f| u16::from(f.code));
                            false
                        }
                        Ok(_) => true,
                        Err(_) => false,
                    }
                };
                while received.len() < frames && read(&mut socket, &mut received) {}
                match reply {
                    Some(reply) => {
                        socket.send(Message::text(reply)).expect("send frame");
                        while read(&mut socket, &mut received) {}
                    }
                    None => {
                        let _ = socket.close(None);
                        while read(&mut socket, &mut Vec::new()) {}
                        close_code = None;
                    }
                }
                WsSession {
                    status: 101,
                    frames: received,
                    close_code,
                }
            }
        };
        self.steps.push(json!({
            "ws": {"path": path, "authorization": authorization, "reply": reply},
            "status": session.status,
            "frames": session.frames,
            "close_code": session.close_code,
        }));
        session
    }

    /// Normalize everything observed and write the artifact.
    pub fn finish(mut self) {
        let ledger_path = self.workspace.join(".ratchet").join("ratchet.sqlite3");
        let ledger = if ledger_path.exists() {
            ledger::Ledger::open(&ledger_path).dump()
        } else {
            Value::Null
        };

        let mut files = serde_json::Map::new();
        for relative in &self.captured_files {
            let content = std::fs::read_to_string(self.workspace.join(relative)).ok();
            files.insert(relative.clone(), content.map_or(Value::Null, Value::String));
        }

        // Normalization order is part of the contract: the ledger first (so
        // full ids are known before short id prefixes appear in output).
        let ledger = self.normalizer.value(ledger);
        let files = self.normalizer.value(Value::Object(files));
        let extra = self.normalizer.value(json!(self.extra));
        let steps: Vec<Value> = std::mem::take(&mut self.steps)
            .into_iter()
            .map(|step| self.normalize_step(step))
            .collect();
        // Last, and sorted after normalization: raw names sort by content
        // hashes, which would otherwise decide placeholder numbering.
        let mut listing: Vec<String> = workspace_listing(&self.workspace)
            .iter()
            .map(|path| self.normalizer.text(path))
            .collect();
        listing.sort();

        let mut artifact = json!({
            "test": self.name,
            "target": self.target,
            "steps": steps,
            "workspace_listing": listing,
            "files": files,
            "ledger": ledger,
            "observed": extra,
        });
        if self.native_only {
            artifact["native_only"] = Value::Bool(true);
        }

        if let Some(out) = std::env::var_os("RATCHET_ORACLE_OUT") {
            let out = PathBuf::from(out);
            std::fs::create_dir_all(&out).expect("create oracle out dir");
            let text = serde_json::to_string_pretty(&artifact).expect("serialize artifact");
            std::fs::write(out.join(format!("{}.json", self.name)), text + "\n")
                .expect("write oracle artifact");
        }
    }

    fn normalize_step(&mut self, mut step: Value) -> Value {
        if step.get("argv").is_none() {
            // Wire steps (HTTP, WebSocket) are machine output, normalized as data.
            return self.normalizer.value(step);
        }
        let argv = std::mem::take(&mut step["argv"]);
        step["argv"] = self.normalizer.value(argv);
        let text_mode = step["mode"] == "Text";
        for stream in ["stdout", "stderr"] {
            let raw = step[stream].as_str().unwrap_or_default().to_owned();
            let mut normalized = self.normalizer.text(&raw);
            if text_mode {
                normalized = normalize::layout_free(&normalized);
            } else {
                // Stream line terminators are presentation: Python text-mode
                // stdout writes CRLF on Windows, a native binary writes LF.
                normalized = normalized.replace("\r\n", "\n");
            }
            step[stream] = Value::String(normalized);
        }
        step
    }

    fn base_env(&self) -> BTreeMap<String, OsString> {
        let mut env = BTreeMap::new();
        // OS floor needed to start processes at all; everything else is
        // explicit so the host environment cannot leak into results.
        for key in [
            "PATH",
            "PATHEXT",
            "COMSPEC",
            "SYSTEMROOT",
            "SYSTEMDRIVE",
            "WINDIR",
        ] {
            if let Some(value) = std::env::var_os(key) {
                env.insert(key.to_owned(), value);
            }
        }
        let tmp = self.root.join("tmp");
        env.insert("TEMP".to_owned(), tmp.clone().into());
        env.insert("TMP".to_owned(), tmp.clone().into());
        env.insert("TMPDIR".to_owned(), tmp.into());
        env.insert("HOME".to_owned(), self.home.clone().into());
        env.insert("USERPROFILE".to_owned(), self.home.clone().into());
        env.insert(
            "APPDATA".to_owned(),
            self.home.join("AppData").join("Roaming").into(),
        );
        env.insert(
            "LOCALAPPDATA".to_owned(),
            self.home.join("AppData").join("Local").into(),
        );
        // Terminal facts a user's shell would provide: a wide UTF-8 console.
        env.insert("COLUMNS".to_owned(), "200".into());
        env.insert("LANG".to_owned(), "C.UTF-8".into());
        env.insert("PYTHONIOENCODING".to_owned(), "utf-8".into());
        env
    }
}

/// Absolute, symlink-free path without the Windows verbatim prefix.
/// Whether process `pid` is gone within `within` (tree-kill probes).
pub fn wait_until_dead(pid: u32, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    while Instant::now() < deadline {
        if !process_alive(pid) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    !process_alive(pid)
}

fn process_alive(pid: u32) -> bool {
    if cfg!(windows) {
        let output = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .output()
            .expect("run tasklist");
        String::from_utf8_lossy(&output.stdout).contains(&format!("\"{pid}\""))
    } else {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
}

pub fn canonical(path: &Path) -> PathBuf {
    let canonical = std::fs::canonicalize(path).expect("canonicalize path");
    let text = canonical.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(stripped) => PathBuf::from(stripped),
        None => canonical,
    }
}

/// Sorted relative paths of every file under the workspace, minus SQLite
/// side files (journal mode is not observable behavior).
fn workspace_listing(workspace: &Path) -> Vec<String> {
    let mut paths = Vec::new();
    let mut pending = vec![workspace.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                // Git internals (object ids embed commit times) are not Ratchet's output.
                if entry.file_name() != ".git" {
                    pending.push(path);
                }
                continue;
            }
            let relative = path
                .strip_prefix(workspace)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            if ["-wal", "-shm", "-journal"]
                .iter()
                .any(|suffix| relative.ends_with(suffix))
            {
                continue;
            }
            paths.push(relative);
        }
    }
    paths.sort();
    paths
}

/// Cargo's target directory, derived from the running test binary
/// (`<target>/<profile>/deps/<test>`).
fn target_dir() -> PathBuf {
    let exe = std::env::current_exe().expect("current test executable");
    exe.ancestors()
        .nth(3)
        .map(Path::to_path_buf)
        .expect("test binary lives in <target>/<profile>/deps")
}

/// Path of the fake runner binary cargo builds next to the test binaries.
pub fn fake_runner_path() -> PathBuf {
    let exe = std::env::current_exe().expect("current test executable");
    let profile_dir = exe.ancestors().nth(2).expect("<target>/<profile>");
    let name = if cfg!(windows) {
        "fake-runner.exe"
    } else {
        "fake-runner"
    };
    canonical(&profile_dir.join(name))
}

/// Same as [`fake_runner_path`], as a string for configs.
pub fn fake_runner() -> String {
    fake_runner_path().to_string_lossy().into_owned()
}

/// Quote a path for a single-quoted YAML scalar.
pub fn yaml_path(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "''"))
}

/// Lower-case hex SHA-256 of UTF-8 text.
pub fn sha256_hex(text: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
