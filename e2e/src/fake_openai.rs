//! Scripted OpenAI-compatible chat-completions server on loopback.
//!
//! Serves one scripted response per incoming request, in order, and records
//! what each request carried (method, path, Authorization, JSON body).
//! Client-specific headers (User-Agent, etc.) are not recorded: they are
//! not part of Ratchet's contract.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use serde_json::{Value, json};

#[derive(Debug, Clone)]
pub struct FakeResponse {
    pub status: u16,
    pub body: String,
}

impl FakeResponse {
    /// A successful completion with token usage.
    pub fn completion(content: &str, prompt_tokens: u64, completion_tokens: u64) -> FakeResponse {
        FakeResponse {
            status: 200,
            body: json!({
                "id": "chatcmpl-oracle",
                "object": "chat.completion",
                "choices": [{
                    "index": 0,
                    "message": { "role": "assistant", "content": content },
                    "finish_reason": "stop",
                }],
                "usage": {
                    "prompt_tokens": prompt_tokens,
                    "completion_tokens": completion_tokens,
                    "total_tokens": prompt_tokens + completion_tokens,
                },
            })
            .to_string(),
        }
    }

    pub fn error(status: u16, body: &str) -> FakeResponse {
        FakeResponse {
            status,
            body: body.to_owned(),
        }
    }
}

#[derive(Debug)]
pub struct FakeOpenAi {
    port: u16,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<Vec<Value>>>,
}

impl FakeOpenAi {
    pub fn start(responses: Vec<FakeResponse>) -> FakeOpenAi {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind fake openai");
        listener
            .set_nonblocking(true)
            .expect("nonblocking listener");
        let port = listener.local_addr().expect("local addr").port();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);
        let worker = std::thread::spawn(move || serve(listener, responses, &stop_flag));
        FakeOpenAi {
            port,
            stop,
            worker: Some(worker),
        }
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Base URL in the form ratchet.yaml expects (`.../v1`).
    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.port)
    }

    /// Stop serving and return the recorded requests.
    pub fn finish(mut self) -> Value {
        self.stop.store(true, Ordering::SeqCst);
        let requests = self
            .worker
            .take()
            .map(|w| w.join().expect("fake openai thread"))
            .unwrap_or_default();
        Value::Array(requests)
    }
}

impl Drop for FakeOpenAi {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn serve(listener: TcpListener, responses: Vec<FakeResponse>, stop: &AtomicBool) -> Vec<Value> {
    let mut recorded = Vec::new();
    let mut script = responses.into_iter();
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                let response = script.next().unwrap_or_else(|| {
                    FakeResponse::error(599, r#"{"error":"oracle script exhausted"}"#)
                });
                if let Some(request) = handle(stream, &response) {
                    recorded.push(request);
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(_) => break,
        }
    }
    recorded
}

fn handle(stream: TcpStream, response: &FakeResponse) -> Option<Value> {
    stream.set_nonblocking(false).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .ok()?;
    let mut reader = BufReader::new(stream.try_clone().ok()?);

    let mut request_line = String::new();
    reader.read_line(&mut request_line).ok()?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_owned();
    let path = parts.next()?.to_owned();

    let mut content_length = 0usize;
    let mut authorization = Value::Null;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            let value = value.trim();
            match name.to_ascii_lowercase().as_str() {
                "content-length" => content_length = value.parse().unwrap_or(0),
                "authorization" => authorization = Value::String(value.to_owned()),
                _ => {}
            }
        }
    }
    let mut body = vec![0u8; content_length];
    reader.read_exact(&mut body).ok()?;
    let body = serde_json::from_slice::<Value>(&body)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&body).into_owned()));

    let reason = match response.status {
        200 => "OK",
        401 => "Unauthorized",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        _ => "Status",
    };
    let mut stream = stream;
    let head = format!(
        "HTTP/1.1 {} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        response.status,
        response.body.len()
    );
    stream.write_all(head.as_bytes()).ok()?;
    stream.write_all(response.body.as_bytes()).ok()?;
    stream.flush().ok()?;

    Some(json!({
        "method": method,
        "path": path,
        "authorization": authorization,
        "body": body,
    }))
}
