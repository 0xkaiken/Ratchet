//! Desktop sidecar mode (native-only, plan §5): `ratchet serve --sidecar`
//! reads its bearer token from the first line of stdin, binds an
//! OS-assigned loopback port, announces it in one JSON ready line, and
//! exits when stdin reaches EOF, taking running runner trees with it.

use std::io::Write;
use std::time::{Duration, Instant};

use ratchet_e2e::scripts::codex_step;
use ratchet_e2e::{Oracle, Slice, fake_runner_path, wait_until_dead, yaml_path};
use serde_json::json;

const TOKEN: &str = "sidecar-oracle-token";

/// One runner stage: the architect speaks first, so a hanging fake
/// runner blocks the discussion inside the sidecar.
const SOLO: &str = "name: solo
version: \"1\"
participants:
  - role: architect
    required_capabilities: [read_only_access]
  - role: moderator
stages:
  - id: opinions
    participants: [architect]
    edges: []
    allowed_message_types: [note, opinion]
    budgets: {max_agent_turns: 1, max_blocking_messages: 0}
    expected_outputs:
      - {role: architect, type: opinion}
  - id: wrap
    participants: [moderator]
    edges: []
    allowed_message_types: [note, synthesis]
    budgets: {max_agent_turns: 1, max_blocking_messages: 0}
    expected_outputs:
      - {role: moderator, type: synthesis}
    completion: {require_synthesis: true}
completion: {require_synthesis: true}
";

fn runner_config() -> String {
    format!(
        "agents:\n  hx:\n    backend: runner\n    adapter: codex_cli\n    model: oracle-model\n    runner:\n      executable_path: {exe}\n      timeout_seconds: 120\nroles:\n  architect: hx\n  moderator: hx\n",
        exe = yaml_path(&fake_runner_path()),
    )
}

/// The ready line is exact; the token comes from stdin only; the API and
/// the event stream answer on the announced port; stdin EOF stops it.
#[test]
fn sidecar_ready_line_and_stdin_token() {
    let Some(mut o) = Oracle::native("sidecar_ready_line_and_stdin_token", Slice::R8(1)) else {
        return;
    };
    let version = o.ratchet_exact(&["--version"]).stdout;
    let version = version
        .trim()
        .strip_prefix("ratchet ")
        .expect("ratchet --version");
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);
    // `ratchet serve`'s variable does not apply to a sidecar.
    o.set_env("RATCHET_SERVER_TOKEN", "environment-token");

    let (mut sidecar, ready) = o.sidecar(TOKEN);
    let port = ready["port"].as_u64().expect("port");
    assert_ne!(port, 0);
    assert_eq!(
        serde_json::to_string(&ready).expect("ready"),
        format!(r#"{{"event":"ready","port":{port},"schema_version":9,"version":"{version}"}}"#)
    );

    let status = o.http(&sidecar, "GET", "/v1/status", Some(TOKEN), None);
    assert_eq!(status.status, 200, "{status:?}");
    let refused = o.http(
        &sidecar,
        "GET",
        "/v1/status",
        Some("environment-token"),
        None,
    );
    assert_eq!(refused.status, 401, "{refused:?}");
    let stream = o.ws(&sidecar, "/v1/events/ws", Some(TOKEN), 0, None);
    assert_eq!(stream.status, 101, "{stream:?}");

    assert_eq!(
        o.close_sidecar(&mut sidecar, Duration::from_secs(20)),
        Some(0),
        "the sidecar must exit cleanly on stdin EOF"
    );
    o.finish();
}

/// Refusals print `ERROR <message>` instead of the ready line and exit 1;
/// flags that don't apply to a sidecar are usage errors.
#[test]
fn sidecar_refusals() {
    let Some(mut o) = Oracle::native("sidecar_refusals", Slice::R8(1)) else {
        return;
    };
    let workspace = o.workspace().to_string_lossy().into_owned();
    let sidecar = ["serve", "--sidecar", "--workspace", workspace.as_str()];
    let refused = |o: &mut Oracle, stdin: &str, expected: &str| {
        let step = o.ratchet_stdin(&sidecar, stdin);
        assert_eq!(step.exit_code, 1, "{step:?}");
        assert_eq!(step.stdout.trim_end(), expected, "{step:?}");
    };

    refused(
        &mut o,
        &format!("{TOKEN}\n"),
        "ERROR workspace is not initialized",
    );
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);
    for stdin in ["", "\n", "\r\n"] {
        refused(
            &mut o,
            stdin,
            "ERROR the sidecar token must be the first line of stdin",
        );
    }
    let missing = o.scratch("missing");
    let missing = missing.to_string_lossy().into_owned();
    let step = o.ratchet_stdin(
        &["serve", "--sidecar", "--workspace", missing.as_str()],
        &format!("{TOKEN}\n"),
    );
    assert_eq!(step.exit_code, 1, "{step:?}");
    assert!(step.stdout.starts_with("ERROR "), "{step:?}");

    for args in [
        &["serve", "--sidecar"][..],
        &["serve", "--workspace", workspace.as_str()],
        &[
            "serve",
            "--sidecar",
            "--workspace",
            workspace.as_str(),
            "--port",
            "9000",
        ],
        &[
            "serve",
            "--sidecar",
            "--workspace",
            workspace.as_str(),
            "--host",
            "127.0.0.1",
        ],
    ] {
        let step = o.ratchet_stdin(args, &format!("{TOKEN}\n"));
        assert_eq!(step.exit_code, 2, "{args:?}: {step:?}");
    }
    o.finish();
}

/// Closing stdin while a runner turn runs kills the runner tree (the
/// fake's grandchild included) and exits; the interrupted run is left as
/// after a crash.
#[test]
fn sidecar_stdin_eof_kills_runner_tree() {
    let Some(mut o) = Oracle::native("sidecar_stdin_eof_kills_runner_tree", Slice::R8(1)) else {
        return;
    };
    let pidfile = o.scratch("grandchild.pid");
    let mut hang = codex_step("Architect: still thinking.");
    hang["spawn_grandchild"] = json!(pidfile);
    hang["sleep_ms"] = json!(110_000);
    o.write("ratchet.yaml", &runner_config());
    o.write("protocols/solo.yaml", SOLO);
    o.write(".fake-runner.json", &json!({"steps": [hang]}).to_string());
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);

    let (mut sidecar, _) = o.sidecar(TOKEN);
    // Sent raw and never read: the request is still in flight at EOF.
    let body = json!({"topic": "Cache?", "protocol": "protocols/solo.yaml"}).to_string();
    let mut request =
        std::net::TcpStream::connect(("127.0.0.1", sidecar.port)).expect("connect to sidecar");
    write!(
        request,
        "POST /v1/discussions HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .expect("send discussion request");

    let deadline = Instant::now() + Duration::from_secs(60);
    let grandchild: u32 = loop {
        if let Some(pid) = std::fs::read_to_string(&pidfile)
            .ok()
            .and_then(|text| text.trim().parse().ok())
        {
            break pid;
        }
        assert!(Instant::now() < deadline, "the runner never started");
        std::thread::sleep(Duration::from_millis(50));
    };

    let started = Instant::now();
    assert_eq!(
        o.close_sidecar(&mut sidecar, Duration::from_secs(30)),
        Some(0),
        "the sidecar must exit on stdin EOF while a runner runs"
    );
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "EOF must not wait for the runner"
    );
    assert!(
        wait_until_dead(grandchild, Duration::from_secs(10)),
        "grandchild {grandchild} survived the sidecar"
    );
    drop(request);

    let runs = o.ledger().rows("runs");
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert_eq!(
        runs[0]["status"], "running",
        "an interrupted run is left as is"
    );
    o.finish();
}
