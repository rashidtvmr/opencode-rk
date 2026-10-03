//! G0 runtime contracts for configured agent roles across provider, history,
//! and denied tool execution boundaries.
#![forbid(unsafe_code)]

use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
};
use opencode_rk_catalog::Catalog;
use opencode_rk_server::{router, AppState};
use opencode_rk_sessions::SessionService;
use opencode_rk_storage::Storage;
use serde_json::{json, Value};
use tempfile::tempdir;
use tower::ServiceExt;

const ROLE_MARKER: &str = "OPAQUE_ROLE_MARKER_G0";
const MAX_HTTP_BYTES: usize = 256 * 1024;
const MAX_CHILD_OUTPUT: usize = 64 * 1024;
const CHILD_DEADLINE: Duration = Duration::from_secs(25);
const PROVIDER_DEADLINE: Duration = Duration::from_secs(12);

/// Parent tests execute only this test in a clean child process. Each child gets
/// one isolated environment, workspace, in-memory storage, and public router.
#[tokio::test]
async fn agent_role_runtime_child() {
    let Ok(case) = std::env::var("G0_AGENT_ROLE_CASE") else {
        return;
    };
    assert!(matches!(
        case.as_str(),
        "provider-input" | "durable-history" | "denied-write"
    ));

    let workspace = std::env::current_dir().expect("child-owned workspace");
    let agents = workspace.join(".opencode/agents");
    std::fs::create_dir_all(&agents).expect("agent fixture directory");
    let permissions = if case == "denied-write" {
        "permissions:\n  - action: write\n    resource: \"**\"\n    effect: deny\n"
    } else {
        ""
    };
    std::fs::write(
        agents.join("researcher.md"),
        format!(
            "---\ndescription: Isolated test researcher\n{permissions}---\nYou are a researcher. {ROLE_MARKER}\n"
        ),
    )
    .expect("agent markdown fixture");

    let storage = Storage::open_in_memory(workspace.join("blobs")).expect("in-memory storage");
    let sessions = SessionService::new(std::sync::Arc::new(storage));
    let app = router(AppState {
        sessions,
        catalog: std::sync::Arc::new(Catalog::default()),
    });
    let session_id = create_session(&app).await;
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/sessions/{session_id}/turns/stream"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "text": "Run the configured researcher role",
                        "model": "openai/fixture",
                        "reasoning_effort": "low",
                        "agent": "researcher"
                    })
                    .to_string(),
                ))
                .expect("turn request"),
        )
        .await
        .expect("public turn route");
    assert_eq!(response.status(), StatusCode::CREATED);
    let bytes = to_bytes(response.into_body(), MAX_HTTP_BYTES)
        .await
        .expect("bounded turn response");
    let events: Vec<Value> = std::str::from_utf8(&bytes)
        .expect("NDJSON UTF-8")
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("NDJSON event"))
        .collect();

    if case == "denied-write" {
        assert!(
            events.iter().any(|event| {
                event["type"] == "tool_output"
                    && event["name"] == "write"
                    && event["output"]
                        .as_str()
                        .is_some_and(|text| text.contains("denied"))
            }),
            "denied write must settle a typed tool output: {events:?}"
        );
        assert!(
            !workspace.join("role-denied-write.txt").exists(),
            "denial must leave no file"
        );
        assert!(
            events.iter().any(|event| {
                event["type"] == "assistant_message" && event["stop_reason"] == "completed"
            }),
            "denied tool must continue to a completed assistant turn: {events:?}"
        );
    } else {
        assert!(
            events.iter().any(|event| {
                event["type"] == "assistant_message" && event["stop_reason"] == "completed"
            }),
            "turn must complete: {events:?}"
        );
    }

    let history = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/sessions/{session_id}/messages?limit=50"))
                .body(Body::empty())
                .expect("history request"),
        )
        .await
        .expect("public history route");
    assert_eq!(history.status(), StatusCode::OK);
    let history = to_bytes(history.into_body(), MAX_HTTP_BYTES)
        .await
        .expect("bounded history");
    let history: Value = serde_json::from_slice(&history).expect("history JSON");
    let messages = history["messages"].as_array().expect("typed message array");
    assert!(
        messages.iter().any(|message| {
            message["role"] == "user"
                && message["body"]["text"] == "Run the configured researcher role"
        }),
        "public history must contain the user message: {messages:?}"
    );
    assert!(
        messages.iter().any(|message| {
            message["role"] == "assistant"
                && message["body"]["text"].as_str().is_some_and(|text| {
                    if case == "denied-write" {
                        text.contains("settled after denied call")
                    } else {
                        text.contains("fixture answer")
                    }
                })
        }),
        "completed assistant response must be durable: {messages:?}"
    );
    if case == "denied-write" {
        assert!(
            messages.iter().any(|message| {
                message["role"] == "tool"
                    && message["body"]["text"]
                        .as_str()
                        .is_some_and(|text| text.contains("denied"))
            }),
            "denial settlement must be durable: {messages:?}"
        );
    }
}

async fn create_session(app: &axum::Router) -> String {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/sessions")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"title":"isolated agent role"}"#))
                .expect("create-session request"),
        )
        .await
        .expect("create-session route");
    assert_eq!(response.status(), StatusCode::CREATED);
    let bytes = to_bytes(response.into_body(), 16 * 1024)
        .await
        .expect("bounded session response");
    serde_json::from_slice::<Value>(&bytes).expect("session JSON")["session"]["id"]
        .as_str()
        .expect("session ID")
        .to_owned()
}

fn read_request(stream: &mut TcpStream) -> Result<Value, String> {
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    let mut buffer = [0_u8; 4096];
    loop {
        let count = stream
            .read(&mut buffer)
            .map_err(|error| error.to_string())?;
        if count == 0 {
            return Err("provider request ended early".to_owned());
        }
        bytes.extend_from_slice(&buffer[..count]);
        if bytes.len() > MAX_HTTP_BYTES {
            return Err("provider request exceeded 256 KiB".to_owned());
        }
        let Some(header_end) = bytes.windows(4).position(|window| window == b"\r\n\r\n") else {
            continue;
        };
        let headers = String::from_utf8_lossy(&bytes[..header_end]);
        let length = headers
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())
                    .flatten()
            })
            .ok_or_else(|| "provider Content-Length missing or invalid".to_owned())?;
        if length > MAX_HTTP_BYTES.saturating_sub(header_end + 4) {
            return Err("provider payload exceeded 256 KiB".to_owned());
        }
        if bytes.len() >= header_end + 4 + length {
            return serde_json::from_slice(&bytes[header_end + 4..header_end + 4 + length])
                .map_err(|error| format!("provider JSON: {error}"));
        }
    }
}

fn write_response(stream: &mut TcpStream, response: &str) -> Result<(), String> {
    stream
        .set_write_timeout(Some(Duration::from_secs(3)))
        .map_err(|error| error.to_string())?;
    stream
        .write_all(
            b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n",
        )
        .map_err(|error| error.to_string())?;
    if response == "write" {
        let args = json!({"path":"role-denied-write.txt","content":"must not persist"}).to_string();
        let call = json!({
            "type":"response.output_item.done",
            "item":{"type":"function_call","id":"fc_role_1","call_id":"call_role_1","name":"write","arguments":args}
        });
        let event = format!(
            "event: response.output_item.done\ndata: {call}\n\nevent: response.completed\ndata: {{\"type\":\"response.completed\",\"response\":{{\"id\":\"resp_role_1\",\"status\":\"completed\"}}}}\n\n"
        );
        stream
            .write_all(event.as_bytes())
            .map_err(|error| error.to_string())?;
    } else {
        let answer = if response == "denied-continuation" {
            "settled after denied call"
        } else {
            "fixture answer"
        };
        let delta = json!({"type":"response.output_text.delta","delta":answer});
        let complete = json!({"type":"response.completed","response":{"id":"resp_role_2","status":"completed"}});
        let event = format!(
            "event: response.output_text.delta\ndata: {delta}\n\nevent: response.completed\ndata: {complete}\n\n"
        );
        stream
            .write_all(event.as_bytes())
            .map_err(|error| error.to_string())?;
    }
    stream.flush().map_err(|error| error.to_string())?;
    stream
        .shutdown(std::net::Shutdown::Both)
        .map_err(|error| error.to_string())
}

struct ProviderFixture {
    base_url: String,
    task: Option<thread::JoinHandle<Result<Vec<Value>, String>>>,
}

impl ProviderFixture {
    fn start(case: &'static str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("loopback provider bind");
        listener
            .set_nonblocking(true)
            .expect("bounded provider accept");
        let address = listener.local_addr().expect("provider address");
        let task = thread::spawn(move || {
            let expected = if case == "denied-write" { 2 } else { 1 };
            let deadline = Instant::now() + PROVIDER_DEADLINE;
            let mut requests = Vec::with_capacity(expected);
            while requests.len() < expected {
                if Instant::now() >= deadline {
                    return Err(format!(
                        "provider deadline; received {} of {expected} requests",
                        requests.len()
                    ));
                }
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let request = read_request(&mut stream)?;
                        let response = if case == "denied-write" {
                            if requests.is_empty() {
                                "write"
                            } else {
                                "denied-continuation"
                            }
                        } else {
                            "answer"
                        };
                        write_response(&mut stream, response)?;
                        requests.push(request);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(error) => return Err(format!("provider accept: {error}")),
                }
            }
            Ok(requests)
        });
        Self {
            base_url: format!("http://{address}/v1"),
            task: Some(task),
        }
    }

    fn join(&mut self) -> Result<Vec<Value>, String> {
        self.task
            .take()
            .expect("owned provider fixture joins once")
            .join()
            .expect("owned provider fixture thread")
    }
}

impl Drop for ProviderFixture {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            let _ = task.join();
        }
    }
}

fn child_output<R: Read + Send + 'static>(mut reader: R) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut retained = Vec::with_capacity(MAX_CHILD_OUTPUT + 1);
        let mut buffer = [0_u8; 4096];
        loop {
            let remaining = MAX_CHILD_OUTPUT + 1 - retained.len();
            if remaining == 0 {
                break;
            }
            let read_len = remaining.min(buffer.len());
            match reader.read(&mut buffer[..read_len]) {
                Ok(0) | Err(_) => break,
                Ok(count) => retained.extend_from_slice(&buffer[..count]),
            }
        }
        retained
    })
}

fn run_isolated(case: &'static str) -> (String, String, Vec<Value>) {
    let root = tempdir().expect("parent-owned child fixture");
    let home = root.path().join("home");
    let tmp = root.path().join("tmp");
    let workspace = root.path().join("workspace");
    for directory in [&home, &tmp, &workspace] {
        std::fs::create_dir_all(directory).expect("isolated child directory");
    }
    let mut provider = ProviderFixture::start(case);
    let mut command = Command::new(std::env::current_exe().expect("test executable"));
    command
        .arg("--exact")
        .arg("agent_role_runtime_child")
        .arg("--nocapture")
        .arg("--test-threads=1")
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", &home)
        .env("TMPDIR", &tmp)
        .env("OPENAI_BASE_URL", &provider.base_url)
        .env(
            "OPENCODE_AUTH_CONTENT",
            r#"{"openai":{"type":"api","key":"g0-disposable-key"}}"#,
        )
        .env("OPENCODE_RK_TURN_TOOLS", "write")
        .env("OPENCODE_RK_TURN_MAX_STEPS", "2")
        .env("G0_AGENT_ROLE_CASE", case)
        .current_dir(&workspace)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().expect("spawn isolated contract child");
    let stdout = child_output(child.stdout.take().expect("child stdout"));
    let stderr = child_output(child.stderr.take().expect("child stderr"));
    let deadline = Instant::now() + CHILD_DEADLINE;
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                timed_out = true;
                let _ = child.kill();
                break child.wait().expect("reap timed-out child");
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("child wait failed: {error}");
            }
        }
    };
    let stdout = stdout.join().expect("drain child stdout");
    let stderr = stderr.join().expect("drain child stderr");
    assert!(
        !timed_out,
        "isolated child exceeded 25 seconds; stdout={}; stderr={}",
        String::from_utf8_lossy(&stdout[..MAX_CHILD_OUTPUT.min(stdout.len())]),
        String::from_utf8_lossy(&stderr[..MAX_CHILD_OUTPUT.min(stderr.len())])
    );
    assert!(
        stdout.len() <= MAX_CHILD_OUTPUT && stderr.len() <= MAX_CHILD_OUTPUT,
        "isolated child exceeded the {MAX_CHILD_OUTPUT}-byte output bound"
    );
    assert!(
        status.success(),
        "isolated child failed ({status}); stdout={}; stderr={}",
        String::from_utf8_lossy(&stdout[..MAX_CHILD_OUTPUT.min(stdout.len())]),
        String::from_utf8_lossy(&stderr[..MAX_CHILD_OUTPUT.min(stderr.len())])
    );
    let requests = provider.join().expect("bounded provider fixture");
    (
        String::from_utf8_lossy(&stdout).into_owned(),
        String::from_utf8_lossy(&stderr).into_owned(),
        requests,
    )
}

fn role_text_is_in_supported_provider_field(request: &Value) -> bool {
    request["instructions"]
        .as_str()
        .is_some_and(|text| text.contains(ROLE_MARKER))
        || request["input"].as_array().is_some_and(|items| {
            items.iter().any(|item| {
                matches!(item["role"].as_str(), Some("system" | "developer"))
                    && item["content"]
                        .as_str()
                        .is_some_and(|text| text.contains(ROLE_MARKER))
            })
        })
}

#[test]
fn resolved_markdown_role_reaches_provider_system_or_developer_input() {
    let (_, _, requests) = run_isolated("provider-input");
    assert_eq!(requests.len(), 1);
    assert!(
        role_text_is_in_supported_provider_field(&requests[0]),
        "parsed provider JSON must carry the role marker in instructions or system/developer input: {}",
        requests[0]
    );
}

#[test]
fn configured_role_turn_completes_and_persists_public_typed_history() {
    let (_, _, requests) = run_isolated("durable-history");
    assert_eq!(requests.len(), 1);
    assert!(
        role_text_is_in_supported_provider_field(&requests[0]),
        "role absent from provider request: {}",
        requests[0]
    );
}

#[test]
fn role_deny_overrides_operator_write_allow_and_settles_without_side_effect() {
    let (_, _, requests) = run_isolated("denied-write");
    assert_eq!(
        requests.len(),
        2,
        "denied tool call must continue in a second provider round"
    );
    assert!(
        role_text_is_in_supported_provider_field(&requests[0]),
        "role absent from provider request: {}",
        requests[0]
    );
    let tools = requests[0]["tools"]
        .as_array()
        .expect("first-round tool definitions");
    assert!(
        !tools.iter().any(|tool| tool["name"] == "write"),
        "role-denied write must not be advertised: {tools:?}"
    );
    let continuation = requests[1]["input"]
        .as_array()
        .expect("typed continuation input");
    assert!(
        continuation.iter().any(|item| {
            item["type"] == "function_call_output"
                && item["call_id"] == "call_role_1"
                && item["output"]
                    .as_str()
                    .is_some_and(|text| text.contains("denied"))
        }),
        "provider continuation must carry the settled denial: {continuation:?}"
    );
}
