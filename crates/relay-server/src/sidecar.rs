//! Desktop sidecar mode (plan §5): the bearer token arrives as the first
//! line of stdin, the server binds an OS-assigned loopback port and
//! announces it in one JSON line on stdout, and stdin EOF (the parent
//! died) kills every running harness tree and stops the process.

use std::io::{BufRead, Write};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use crate::{AppState, app};

/// How long stdin EOF waits for harness trees to finish their kill ladder.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(15);

/// The token: the first line of stdin without its line terminator.
pub fn read_token(stdin: &mut impl BufRead) -> Result<String, String> {
    let mut line = String::new();
    stdin.read_line(&mut line).map_err(|err| err.to_string())?;
    let token = line.trim_end_matches(['\r', '\n']);
    if token.is_empty() {
        return Err("the sidecar token must be the first line of stdin".to_owned());
    }
    Ok(token.to_owned())
}

/// Serve `root` on `127.0.0.1:0` until stdin reaches EOF. The ready line
/// is printed once the port is bound; an error before it is a refusal.
/// In-flight requests are abandoned, not drained, so the caller must not
/// wait for the runtime's blocking tasks.
pub async fn serve(root: PathBuf, token: &str, version: &str) -> Result<(), String> {
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .map_err(|err| format!("cannot bind 127.0.0.1:0: {err}"))?;
    let port = listener.local_addr().map_err(|err| err.to_string())?.port();
    let state = Arc::new(AppState {
        root,
        expected: format!("Bearer {token}"),
    });

    let mut stdout = std::io::stdout().lock();
    writeln!(
        stdout,
        r#"{{"event":"ready","port":{port},"schema_version":{schema},"version":"{version}"}}"#,
        schema = relay_ops::SCHEMA_VERSION,
    )
    .and_then(|()| stdout.flush())
    .map_err(|err| err.to_string())?;
    drop(stdout);

    // The rest of stdin is ignored; only its end matters.
    let eof = tokio::task::spawn_blocking(|| {
        let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
    });
    let served = tokio::select! {
        served = axum::serve(listener, app(state)).into_future() => served.map_err(|err| err.to_string()),
        _ = eof => Ok(()),
    };
    relay_ops::shut_down_harnesses(SHUTDOWN_GRACE).await;
    served
}
