//! Opt-in REST transport for the P9 commands (reference
//! `ratchet/cli/server_client.py`): with `RATCHET_SERVER_URL` set, `status`,
//! `task-create`, `message-send`, `approve`, `room graph` and `discuss`
//! call a running `ratchet serve` instead of opening the ledger.

use std::time::Duration;

use ratchet_domain::json::{Json, parse_strict};

/// The server's base URL, when server mode is on (an empty value is off).
pub fn server_url() -> Option<String> {
    std::env::var("RATCHET_SERVER_URL")
        .ok()
        .filter(|url| !url.is_empty())
}

/// Python `urllib.parse.quote(value, safe="")`.
pub fn quote(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' => {
                char::from(b).to_string()
            }
            other => format!("%{other:02X}"),
        })
        .collect()
}

fn parse(text: &str) -> Option<Json> {
    parse_strict(text, 900).ok()
}

/// One request; `Err` is the text after `ERROR ` (the command exits 1).
pub fn request(method: &str, path: &str, payload: Option<&Json>) -> Result<Json, String> {
    let Some(url) = server_url() else {
        return Err("server mode is not enabled".to_owned());
    };
    let token = std::env::var("RATCHET_SERVER_TOKEN").unwrap_or_default();
    if token.is_empty() {
        return Err("RATCHET_SERVER_TOKEN must be set".to_owned());
    }
    let url = format!("{}/v1{path}", url.trim_end_matches('/'));
    let failed = || "server request failed".to_owned();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| failed())?;
    runtime.block_on(async {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(3600))
            .build()
            .map_err(|_| failed())?;
        let method = reqwest::Method::from_bytes(method.as_bytes()).map_err(|_| failed())?;
        let mut builder = client
            .request(method, &url)
            .header("Authorization", format!("Bearer {token}"));
        if let Some(payload) = payload {
            builder = builder
                .header("Content-Type", "application/json")
                .body(payload.pydantic());
        }
        let response = builder.send().await.map_err(|_| failed())?;
        let status = response.status();
        let body = response.text().await.map_err(|_| failed())?;
        if !status.is_success() {
            let message = parse(&body)
                .and_then(|value| value.get("detail").cloned())
                .and_then(|detail| {
                    detail
                        .get("message")
                        .and_then(Json::as_str)
                        .map(str::to_owned)
                });
            return Err(message.unwrap_or_else(|| status.as_u16().to_string()));
        }
        parse(&body).ok_or_else(failed)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_matches_python() {
        assert_eq!(quote("Build Room"), "Build%20Room");
        assert_eq!(quote("a/b?c"), "a%2Fb%3Fc");
        assert_eq!(quote("Önbellek"), "%C3%96nbellek");
        assert_eq!(quote("x-y_z.~"), "x-y_z.~");
        assert_eq!(quote(""), "");
    }
}
