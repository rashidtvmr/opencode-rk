//! Real bounded local MCP stdio lifecycle, including server elicitation.
//!
//! One argv-direct child belongs to one configured server. The daemon captures
//! bounded `elicitation/create` requests, projects them into the real
//! location-global `FormService`, and answers/rejects the original JSON-RPC id
//! exactly once after the form reaches a terminal state.
#![forbid(unsafe_code)]

use crate::{
    event_bus::{EventBus, ServerEvent},
    form_http::{FormCompletion, FormService, MAX_FIELDS, MAX_FORM_BYTES},
};
use opencode_rk_contracts::{FormField, FormId, FormInfo, FormOwner, FormStatus};
use opencode_rk_security::{Decision, OperationIntent, PermissionBroker, SecurityPolicy};
use serde_json::{Value, json};
use std::{collections::{BTreeMap, HashMap}, fmt, future::Future, path::PathBuf, process::Stdio, sync::{Arc, atomic::{AtomicBool, Ordering}}, time::Duration};
use tokio::{io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader}, process::{Child, ChildStdin, ChildStdout, Command}, sync::{Mutex, Semaphore}, time::{timeout, Instant}};

pub const MAX_FRAME_BYTES: usize = 64 * 1024;
pub const MAX_TOOLS: usize = 128;
pub const IO_TIMEOUT: Duration = Duration::from_secs(5);
pub const MAX_NOTIFICATIONS_SKIPPED: usize = 32;
pub const MAX_TOOL_NAME_CHARS: usize = 128;
/// Cap on captured, still-unanswered server→client requests.
pub const MAX_PENDING_REQUESTS: usize = 8;
/// The tool wait covers the form's complete bounded lifetime plus transport
/// slack; individual stdio writes/reads still retain `IO_TIMEOUT` at callers.
pub const TOOL_TIMEOUT: Duration = Duration::from_secs(305);

#[derive(Clone, Debug)]
pub struct LocalConfig {
    pub command: String,
    pub args: Vec<String>,
    pub environment: HashMap<String, String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DiscoveredTool {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

/// JSON-RPC request ids are echoed byte-for-byte at the value level. MCP
/// permits both numbers and strings; reducing them to `u64` would answer a
/// different request.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum RequestId {
    Number(u64),
    String(String),
}

impl RequestId {
    fn to_value(&self) -> Value {
        match self {
            Self::Number(id) => json!(id),
            Self::String(id) => Value::String(id.clone()),
        }
    }
}

impl From<u64> for RequestId {
    fn from(value: u64) -> Self { Self::Number(value) }
}

impl PartialEq<u64> for RequestId {
    fn eq(&self, other: &u64) -> bool {
        matches!(self, Self::Number(id) if id == other)
    }
}

/// One bounded server→client request captured while an outbound response is in
/// flight. The original id and params remain private to the daemon until the
/// form broker resolves them.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingRequest {
    pub id: RequestId,
    pub method: String,
    pub params: Value,
}

#[derive(Debug)]
pub enum RuntimeError {
    Denied(String),
    Process(String),
    Protocol(String),
    NeedsAuth(String),
    NeedsClientRegistration(String),
    Timeout,
}

impl fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Denied(message) => write!(f, "MCP process denied: {message}"),
            Self::Process(message) => write!(f, "MCP process failed: {message}"),
            Self::Protocol(message) => write!(f, "MCP protocol failed: {message}"),
            Self::NeedsAuth(message) => write!(f, "MCP authentication required: {message}"),
            Self::NeedsClientRegistration(message) => write!(f, "MCP client registration required: {message}"),
            Self::Timeout => f.write_str("MCP operation timed out"),
        }
    }
}

impl std::error::Error for RuntimeError {}

/// Per-connect bridge to the owning router. It is propagated through a Tokio
/// task-local by `server::connect_mcp_with_form_bridge`, never through a
/// process-global static, so independent routers/locations cannot leak forms.
#[derive(Clone)]
pub(crate) struct FormBridge {
    forms: FormService,
    events: EventBus,
    location: String,
}

tokio::task_local! {
    static FORM_BRIDGE: Option<FormBridge>;
}

impl FormBridge {
    pub(crate) fn new(forms: FormService, events: EventBus, location: String) -> Result<Self, crate::ApiFailure> {
        crate::form_http::validate_location(&location)?;
        Ok(Self { forms, events, location })
    }

    async fn capture(&self, runtime: McpRuntime, request: PendingRequest) -> Result<(), RuntimeError> {
        let form = match elicitation_form(&request.params, &self.location) {
            Ok(form) => form,
            Err(_) => {
                runtime.reject_request(request.id, -32602, "invalid elicitation/create params").await?;
                return Ok(());
            }
        };
        let form_id = form.id.clone();
        let request_id = request.id.clone();
        let response_runtime = runtime.clone();
        let completion: FormCompletion = Arc::new(move |detail: opencode_rk_contracts::FormDetail| {
            let runtime = response_runtime.clone();
            tokio::spawn(async move {
                match detail.state.status {
                    FormStatus::Answered => {
                        let content = detail.state.answer.unwrap_or_default();
                        let _ = runtime.answer_request(
                            request_id.clone(),
                            json!({"action":"accept","content":content}),
                        ).await;
                    }
                    FormStatus::Cancelled => {
                        let message = detail.state.message.unwrap_or_else(|| "cancelled".into());
                        let _ = runtime.reject_request(request_id.clone(), -32800, &message).await;
                    }
                    FormStatus::Pending => {}
                }
            });
        });
        match self.forms.create_global(form, completion) {
            Ok(detail) => {
                let _ = self.events.publish(ServerEvent::FormCreated { form: detail.form });
                Ok(())
            }
            Err(error) => {
                let message = if error.status == axum::http::StatusCode::SERVICE_UNAVAILABLE {
                    "form capacity reached"
                } else {
                    "unable to create elicitation form"
                };
                runtime.reject_request(request.id, -32603, message).await?;
                Ok(())
            }
        }
    }
}

/// Scope one MCP connect attempt to its router-owned form service. The scope
/// is read by `McpRuntime::connect` before the runtime escapes the request.
pub(crate) async fn with_form_bridge<F>(bridge: Option<FormBridge>, future: F) -> F::Output
where
    F: Future,
{
    FORM_BRIDGE.scope(bridge, future).await
}

struct Connection {
    child: Mutex<Child>,
    stdin: Mutex<ChildStdin>,
    stdout: Mutex<BufReader<ChildStdout>>,
    serial: Semaphore,
    next_id: Mutex<u64>,
    pending: Mutex<Vec<PendingRequest>>,
    active: AtomicBool,
    form_bridge: Option<FormBridge>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        if let Ok(mut child) = self.child.try_lock() {
            let _ = child.start_kill();
        }
    }
}

#[derive(Clone)]
pub struct McpRuntime {
    connection: Arc<Connection>,
    tools: Arc<Vec<DiscoveredTool>>,
}

impl McpRuntime {
    pub async fn connect(config: LocalConfig, cwd: PathBuf) -> Result<Self, RuntimeError> {
        if config.command.is_empty() || config.args.len() > 32 {
            return Err(RuntimeError::Protocol("invalid command bounds".into()));
        }
        let broker = PermissionBroker::new(SecurityPolicy::lean_default(cwd.clone()));
        let intent = OperationIntent::Process { program: config.command.clone(), args: config.args.clone(), cwd: cwd.clone() };
        match broker.authorize(&intent) {
            Decision::Allow => {}
            Decision::Deny { reason } | Decision::RequireHuman { reason, .. } => return Err(RuntimeError::Denied(reason)),
        }
        let mut command = Command::new(&config.command);
        command.args(&config.args).env_clear().envs(config.environment).current_dir(cwd)
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
        let mut child = command.spawn().map_err(|e| RuntimeError::Process(e.to_string()))?;
        let stdin = child.stdin.take().ok_or_else(|| RuntimeError::Process("missing MCP stdin".into()))?;
        let stdout = child.stdout.take().ok_or_else(|| RuntimeError::Process("missing MCP stdout".into()))?;
        let form_bridge = FORM_BRIDGE.try_with(|bridge| (*bridge).clone()).ok().flatten();
        let runtime = Self {
            connection: Arc::new(Connection {
                child: Mutex::new(child), stdin: Mutex::new(stdin), stdout: Mutex::new(BufReader::new(stdout)),
                serial: Semaphore::new(1), next_id: Mutex::new(0), pending: Mutex::new(Vec::new()),
                active: AtomicBool::new(true), form_bridge,
            }),
            tools: Arc::new(Vec::new()),
        };
        runtime.handshake().await
    }

    async fn handshake(mut self) -> Result<Self, RuntimeError> {
        let _permit = self.connection.serial.acquire().await.map_err(|_| RuntimeError::Process("connection closed".into()))?;
        let init_id = self.id().await;
        let init = self.request(json!({"jsonrpc":"2.0","id":init_id,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"opencode-rk","version":"0.1.0"}}}), init_id).await?;
        let init_result = match init.get("result") {
            Some(result) => result,
            None => {
                let error = init.get("error").and_then(|value| value.get("message")).and_then(Value::as_str).unwrap_or("initialize rejected");
                return Err(classify_handshake_error(error));
            }
        };
        if init_result.get("protocolVersion").and_then(Value::as_str).is_none() || init_result.get("capabilities").and_then(Value::as_object).is_none() {
            return Err(RuntimeError::Protocol("invalid initialize result".into()));
        }
        self.notify(json!({"jsonrpc":"2.0","method":"notifications/initialized","params":{}})).await?;
        let mut cursor = None;
        let mut rows_all = Vec::new();
        loop {
            let list_id = self.id().await;
            let mut params = json!({});
            if let Some(cursor) = cursor.take() { params["cursor"] = Value::String(cursor); }
            let listed = self.request(json!({"jsonrpc":"2.0","id":list_id,"method":"tools/list","params":params}), list_id).await?;
            let rows = listed.get("result").and_then(|v| v.get("tools")).and_then(Value::as_array).ok_or_else(|| RuntimeError::Protocol("tools/list missing tools".into()))?;
            rows_all.extend(rows.iter().cloned());
            if rows_all.len() > MAX_TOOLS { return Err(RuntimeError::Protocol("too many MCP tools".into())); }
            cursor = listed.get("result").and_then(|v| v.get("nextCursor")).and_then(Value::as_str).map(str::to_owned);
            if cursor.is_none() { break; }
        }
        let tools = rows_all.iter().map(|row| {
            let name = row.get("name").and_then(Value::as_str).filter(|v| !v.is_empty()).ok_or_else(|| RuntimeError::Protocol("tool name missing".into()))?;
            if name.chars().count() > MAX_TOOL_NAME_CHARS { return Err(RuntimeError::Protocol("tool name too long".into())); }
            let schema = row.get("inputSchema").cloned().ok_or_else(|| RuntimeError::Protocol("tool schema missing".into()))?;
            if !schema.is_object() { return Err(RuntimeError::Protocol("tool schema must be an object".into())); }
            Ok(DiscoveredTool { name: name.to_owned(), description: row.get("description").and_then(Value::as_str).unwrap_or("").chars().take(2048).collect(), input_schema: schema })
        }).collect::<Result<Vec<_>, RuntimeError>>()?;
        if tools.windows(2).any(|pair| pair[0].name == pair[1].name) || { let mut names = tools.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(); names.sort_unstable(); names.windows(2).any(|p| p[0] == p[1]) } {
            return Err(RuntimeError::Protocol("duplicate MCP tool name".into()));
        }
        self.tools = Arc::new(tools);
        drop(_permit);
        Ok(self)
    }

    async fn id(&self) -> u64 { let mut id = self.connection.next_id.lock().await; *id = id.saturating_add(1); *id }
    async fn notify(&self, value: Value) -> Result<(), RuntimeError> {
        timeout(IO_TIMEOUT, self.write(value)).await.map_err(|_| RuntimeError::Timeout)??;
        Ok(())
    }
    async fn request(&self, value: Value, expected_id: u64) -> Result<Value, RuntimeError> {
        self.request_with_timeout(value, expected_id, IO_TIMEOUT).await
    }
    async fn request_with_timeout(&self, value: Value, expected_id: u64, duration: Duration) -> Result<Value, RuntimeError> {
        timeout(duration, async { self.write(value).await?; self.read_response(expected_id).await }).await.map_err(|_| RuntimeError::Timeout)?
    }
    async fn write(&self, value: Value) -> Result<(), RuntimeError> {
        if !self.connection.active.load(Ordering::Acquire) { return Err(RuntimeError::Process("MCP connection is closed".into())); }
        let body = serde_json::to_vec(&value).map_err(|e| RuntimeError::Protocol(e.to_string()))?;
        if body.len() > MAX_FRAME_BYTES { return Err(RuntimeError::Protocol("frame too large".into())); }
        let mut stdin = self.connection.stdin.lock().await;
        stdin.write_all(&body).await.map_err(|e| RuntimeError::Process(e.to_string()))?;
        stdin.write_all(b"\n").await.map_err(|e| RuntimeError::Process(e.to_string()))?;
        stdin.flush().await.map_err(|e| RuntimeError::Process(e.to_string()))
    }
    async fn read_response(&self, expected_id: u64) -> Result<Value, RuntimeError> {
        let mut stdout = self.connection.stdout.lock().await;
        for _ in 0..MAX_NOTIFICATIONS_SKIPPED {
            let value = read_frame(&mut *stdout).await?;
            match route_frame(&value, expected_id)? {
                FrameRoute::Expected => return Ok(value),
                FrameRoute::Notification => {}
                FrameRoute::ServerRequest(request) => {
                    let mut pending = self.connection.pending.lock().await;
                    queue_request(&mut pending, request.clone())?;
                    drop(pending);
                    if request.method == "elicitation/create" {
                        let Some(bridge) = self.connection.form_bridge.clone() else {
                            self.reject_request(request.id, -32603, "form broker unavailable").await?;
                            continue;
                        };
                        bridge.capture(self.clone(), request).await?;
                    } else {
                        self.reject_request(request.id, -32601, "server request method not supported").await?;
                    }
                }
            }
        }
        Err(RuntimeError::Protocol("too many MCP notifications".into()))
    }
    pub fn tools(&self) -> &[DiscoveredTool] { &self.tools }
    /// Snapshot of captured, still-unanswered server→client requests.
    pub async fn pending_requests(&self) -> Vec<PendingRequest> { self.connection.pending.lock().await.clone() }
    /// Answer one captured request. Removal from `pending` happens before the
    /// write, so concurrent duplicate answers cannot emit two JSON-RPC replies.
    pub async fn answer_request(&self, id: impl Into<RequestId>, result: Value) -> Result<(), RuntimeError> {
        let id = id.into();
        self.respond(id.clone(), answer_frame(id, result)).await
    }
    /// Answer one captured request with a JSON-RPC error (decline/cancel).
    pub async fn reject_request(&self, id: impl Into<RequestId>, code: i64, message: &str) -> Result<(), RuntimeError> {
        let id = id.into();
        self.respond(id.clone(), reject_frame(id, code, message)).await
    }
    async fn respond(&self, id: RequestId, frame: Value) -> Result<(), RuntimeError> {
        {
            let mut pending = self.connection.pending.lock().await;
            let at = pending.iter().position(|request| request.id == id).ok_or_else(|| RuntimeError::Protocol("unknown MCP request id".into()))?;
            pending.remove(at);
        }
        timeout(IO_TIMEOUT, self.write(frame)).await.map_err(|_| RuntimeError::Timeout)??;
        Ok(())
    }
    /// Invoke one discovered tool. The caller owns the normal permission
    /// decision; this method is transport plumbing only.
    pub async fn call_tool(&self, name: &str, arguments: Value) -> Result<Value, RuntimeError> {
        if !self.connection.active.load(Ordering::Acquire) { return Err(RuntimeError::Process("MCP connection is closed".into())); }
        if !self.tools.iter().any(|tool| tool.name == name) { return Err(RuntimeError::Protocol("unknown MCP tool".into())); }
        let encoded = serde_json::to_vec(&arguments).map_err(|e| RuntimeError::Protocol(e.to_string()))?;
        if encoded.len() > MAX_FRAME_BYTES { return Err(RuntimeError::Protocol("tool arguments too large".into())); }
        let permit = timeout(IO_TIMEOUT, self.connection.serial.acquire()).await.map_err(|_| RuntimeError::Timeout)?.map_err(|_| RuntimeError::Process("connection closed".into()))?;
        let id = self.id().await;
        let response = self.request_with_timeout(json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":arguments}}), id, TOOL_TIMEOUT).await?;
        drop(permit);
        let bytes = serde_json::to_vec(&response).map_err(|e| RuntimeError::Protocol(e.to_string()))?;
        if bytes.len() > MAX_FRAME_BYTES { return Err(RuntimeError::Protocol("tool result too large".into())); }
        Ok(response)
    }
    pub async fn disconnect(&self) -> Result<(), RuntimeError> {
        self.connection.active.store(false, Ordering::Release);
        let mut child = self.connection.child.lock().await;
        child.start_kill().map_err(|e| RuntimeError::Process(e.to_string()))?;
        timeout(IO_TIMEOUT, child.wait()).await.map_err(|_| RuntimeError::Timeout)?.map_err(|e| RuntimeError::Process(e.to_string()))?;
        Ok(())
    }
}

/// Convert the bounded handshake reason into the two statuses understood by
/// the upstream MCP dialog. Other failures remain ordinary protocol errors.
fn classify_handshake_error(message: &str) -> RuntimeError {
    let lower = message.to_ascii_lowercase();
    if lower.contains("client registration") || lower.contains("dynamic registration") {
        RuntimeError::NeedsClientRegistration("client registration required".into())
    } else if lower.contains("unauthorized")
        || lower.contains("authentication required")
        || lower.contains("login required")
        || lower.contains("requires a login")
    {
        RuntimeError::NeedsAuth("authentication required".into())
    } else {
        RuntimeError::Protocol("initialize rejected".into())
    }
}

#[derive(Debug)]
enum FrameRoute {
    Expected,
    Notification,
    ServerRequest(PendingRequest),
}

fn route_frame(value: &Value, expected_id: u64) -> Result<FrameRoute, RuntimeError> {
    if value.get("jsonrpc").and_then(Value::as_str) != Some("2.0") { return Err(RuntimeError::Protocol("invalid jsonrpc version".into())); }
    match value.get("id") {
        Some(Value::Number(id)) if id.as_u64() == Some(expected_id) => Ok(FrameRoute::Expected),
        Some(Value::Number(id)) if value.get("method").is_some() => {
            let id = id.as_u64().ok_or_else(|| RuntimeError::Protocol("invalid MCP request id".into()))?;
            server_request_frame(value, RequestId::Number(id))
        }
        Some(Value::String(id)) if value.get("method").is_some() => {
            if id.is_empty() || id.len() > 128 || id.chars().any(char::is_control) {
                return Err(RuntimeError::Protocol("invalid MCP request id".into()));
            }
            server_request_frame(value, RequestId::String(id.clone()))
        }
        Some(Value::String(_)) => Err(RuntimeError::Protocol("unexpected response id".into())),
        Some(_) if value.get("method").is_some() => Err(RuntimeError::Protocol("invalid MCP request id".into())),
        Some(_) => Err(RuntimeError::Protocol("unexpected response id".into())),
        None => Ok(FrameRoute::Notification),
    }
}

fn server_request_frame(value: &Value, id: RequestId) -> Result<FrameRoute, RuntimeError> {
    let method = value.get("method").and_then(Value::as_str).filter(|m| !m.is_empty()).ok_or_else(|| RuntimeError::Protocol("request method missing".into()))?;
    let params = value.get("params").cloned().unwrap_or(Value::Null);
    let bytes = serde_json::to_vec(&params).map_err(|error| RuntimeError::Protocol(error.to_string()))?;
    if bytes.len() > MAX_FRAME_BYTES { return Err(RuntimeError::Protocol("request params too large".into())); }
    Ok(FrameRoute::ServerRequest(PendingRequest { id, method: method.to_owned(), params }))
}

fn queue_request(queue: &mut Vec<PendingRequest>, request: PendingRequest) -> Result<(), RuntimeError> {
    if queue.iter().any(|pending| pending.id == request.id) { return Err(RuntimeError::Protocol("duplicate MCP request id".into())); }
    if queue.len() >= MAX_PENDING_REQUESTS { return Err(RuntimeError::Protocol("too many pending MCP requests".into())); }
    queue.push(request);
    Ok(())
}

fn answer_frame(id: impl Into<RequestId>, result: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id.into().to_value(),"result":result})
}
fn reject_frame(id: impl Into<RequestId>, code: i64, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id.into().to_value(),"error":{"code":code,"message":message}})
}

/// Project the bounded MCP elicitation schema into the same `FormInfo` model
/// consumed by session question forms and the native CLI. Primitive field
/// types, enum-backed choices, defaults, constraints, conditional `when`, and
/// explicit external-action fields are preserved rather than flattened.
fn elicitation_form(params: &Value, location: &str) -> Result<FormInfo, RuntimeError> {
    let params = params.as_object().ok_or_else(|| RuntimeError::Protocol("elicitation params must be an object".into()))?;
    let message = params.get("message").and_then(Value::as_str).filter(|message| !message.is_empty()).ok_or_else(|| RuntimeError::Protocol("elicitation message missing".into()))?;
    if message.len() > 4096 { return Err(RuntimeError::Protocol("elicitation message too large".into())); }
    let schema = params.get("requestedSchema").and_then(Value::as_object).ok_or_else(|| RuntimeError::Protocol("requestedSchema missing".into()))?;
    let properties = schema.get("properties").and_then(Value::as_object).ok_or_else(|| RuntimeError::Protocol("requestedSchema.properties missing".into()))?;
    if properties.is_empty() || properties.len() > MAX_FIELDS { return Err(RuntimeError::Protocol("invalid elicitation field count".into())); }
    let required = schema.get("required").and_then(Value::as_array).map(|items| items.iter().filter_map(Value::as_str).collect::<std::collections::BTreeSet<_>>()).unwrap_or_default();
    let mut fields = Vec::with_capacity(properties.len());
    for (key, raw) in properties {
        if key.is_empty() || key.len() > 128 || key.chars().any(char::is_control) { return Err(RuntimeError::Protocol("invalid elicitation field key".into())); }
        let raw = raw.as_object().ok_or_else(|| RuntimeError::Protocol("elicitation field schema must be an object".into()))?;
        let mut properties = raw.clone();
        let field_type = match raw.get("type") {
            Some(Value::String(kind)) if matches!(kind.as_str(), "string"|"number"|"integer"|"boolean"|"external") => kind.clone(),
            Some(Value::String(kind)) if kind == "array" => "multiselect".into(),
            _ => return Err(RuntimeError::Protocol("unsupported elicitation field type".into())),
        };
        if field_type == "multiselect" {
            let items = raw.get("items").and_then(Value::as_object).ok_or_else(|| RuntimeError::Protocol("multiselect items missing".into()))?;
            if !matches!(items.get("type").and_then(Value::as_str), Some("string"|"number"|"integer")) {
                return Err(RuntimeError::Protocol("unsupported multiselect item type".into()));
            }
            if let Some(enum_values) = items.get("enum").and_then(Value::as_array) {
                let options = enum_values.iter().map(|value| {
                    let text = value.as_str().map(str::to_owned).unwrap_or_else(|| value.to_string());
                    json!({"value":text,"label":text})
                }).collect::<Vec<_>>();
                properties.insert("options".into(), Value::Array(options));
            }
        } else if let Some(enum_values) = raw.get("enum").and_then(Value::as_array) {
            let options = enum_values.iter().map(|value| {
                let text = value.as_str().map(str::to_owned).unwrap_or_else(|| value.to_string());
                json!({"value":text,"label":text})
            }).collect::<Vec<_>>();
            properties.insert("options".into(), Value::Array(options));
        }
        let is_required = required.iter().copied().any(|required_key| required_key == key);
        properties.insert("required".into(), Value::Bool(is_required));
        fields.push(FormField { key: key.clone(), field_type, properties: properties.into_iter().collect::<BTreeMap<_, _>>() });
    }
    let title = params.get("title").and_then(Value::as_str).filter(|title| !title.is_empty()).unwrap_or("Input requested");
    if title.len() > 512 { return Err(RuntimeError::Protocol("elicitation title too large".into())); }
    let metadata = BTreeMap::from([
        ("kind".into(), Value::String("elicitation".into())),
        ("message".into(), Value::String(message.to_owned())),
    ]);
    let form = FormInfo {
        id: FormId::generate(),
        session_id: String::new(),
        title: title.to_owned(),
        metadata: Some(metadata),
        fields,
    }.with_owner(FormOwner::Location { location: location.to_owned() });
    let bytes = serde_json::to_vec(&form).map_err(|error| RuntimeError::Protocol(error.to_string()))?;
    if bytes.len() > MAX_FORM_BYTES { return Err(RuntimeError::Protocol("elicitation form too large".into())); }
    Ok(form)
}

async fn read_frame<R: AsyncBufRead + Unpin>(reader: &mut R) -> Result<Value, RuntimeError> {
    let mut line = Vec::new();
    loop {
        let chunk = reader.fill_buf().await.map_err(|e| RuntimeError::Process(e.to_string()))?;
        if chunk.is_empty() { return Err(RuntimeError::Process("MCP exited".into())); }
        let take = chunk.iter().position(|b| *b == b'\n').map_or(chunk.len(), |i| i + 1);
        if line.len().saturating_add(take) > MAX_FRAME_BYTES { return Err(RuntimeError::Protocol("frame header too large".into())); }
        line.extend_from_slice(&chunk[..take]); reader.consume(take);
        if take > 0 && line.last() == Some(&b'\n') { break; }
    }
    let text = String::from_utf8_lossy(&line).trim().to_owned();
    if text.starts_with('{') { return serde_json::from_str(&text).map_err(|e| RuntimeError::Protocol(e.to_string())); }
    let length = text.strip_prefix("Content-Length:").and_then(|v| v.trim().parse::<usize>().ok()).ok_or_else(|| RuntimeError::Protocol("invalid MCP frame".into()))?;
    if length > MAX_FRAME_BYTES { return Err(RuntimeError::Protocol("frame too large".into())); }
    let mut body = vec![0; length]; reader.read_exact(&mut body).await.map_err(|e| RuntimeError::Process(e.to_string()))?;
    serde_json::from_slice(&body).map_err(|e| RuntimeError::Protocol(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use opencode_rk_contracts::{FormDetail, FormReply};
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;

    #[test]
    fn server_request_frame_is_captured_not_fatal() {
        let frame = json!({"jsonrpc":"2.0","id":42,"method":"elicitation/create","params":{"message":"need input"}});
        match route_frame(&frame, 7).expect("request must route") {
            FrameRoute::ServerRequest(request) => {
                assert_eq!(request.id, 42);
                assert_eq!(request.method, "elicitation/create");
                assert_eq!(request.params, json!({"message":"need input"}));
            }
            other => panic!("expected server request, got {other:?}"),
        }
    }

    #[test]
    fn string_request_id_is_preserved() {
        let frame = json!({"jsonrpc":"2.0","id":"request-alpha","method":"elicitation/create","params":{}});
        assert!(matches!(route_frame(&frame, 1).unwrap(), FrameRoute::ServerRequest(request) if request.id == RequestId::String("request-alpha".into())));
        assert_eq!(answer_frame(RequestId::String("request-alpha".into()), json!({"action":"accept"})), json!({"jsonrpc":"2.0","id":"request-alpha","result":{"action":"accept"}}));
    }

    #[test]
    fn expected_notification_and_foreign_response_route_as_before() {
        assert!(matches!(route_frame(&json!({"jsonrpc":"2.0","id":7,"result":{}}), 7).unwrap(), FrameRoute::Expected));
        assert!(matches!(route_frame(&json!({"jsonrpc":"2.0","method":"notifications/message","params":{}}), 7).unwrap(), FrameRoute::Notification));
        assert!(route_frame(&json!({"jsonrpc":"2.0","id":8,"result":{}}), 7).is_err());
    }

    #[test]
    fn pending_queue_is_bounded_and_ids_stay_unique() {
        let mut queue = Vec::new();
        for id in 0..MAX_PENDING_REQUESTS as u64 {
            queue_request(&mut queue, PendingRequest { id: RequestId::Number(id), method: "elicitation/create".into(), params: Value::Null }).unwrap();
        }
        assert!(queue_request(&mut queue, PendingRequest { id: RequestId::Number(99), method: "elicitation/create".into(), params: Value::Null }).is_err());
        queue.clear();
        queue_request(&mut queue, PendingRequest { id: RequestId::Number(3), method: "elicitation/create".into(), params: Value::Null }).unwrap();
        assert!(queue_request(&mut queue, PendingRequest { id: RequestId::Number(3), method: "elicitation/create".into(), params: Value::Null }).is_err());
    }

    #[test]
    fn answer_and_reject_frames_echo_the_captured_request_id() {
        assert_eq!(answer_frame(42, json!({"action":"accept"})), json!({"jsonrpc":"2.0","id":42,"result":{"action":"accept"}}));
        assert_eq!(reject_frame(42, -32800, "cancelled"), json!({"jsonrpc":"2.0","id":42,"error":{"code":-32800,"message":"cancelled"}}));
    }

    #[test]
    fn handshake_auth_failures_have_distinct_safe_statuses() {
        assert!(matches!(classify_handshake_error("Unauthorized"), RuntimeError::NeedsAuth(_)));
        assert!(matches!(classify_handshake_error("dynamic client registration required"), RuntimeError::NeedsClientRegistration(_)));
        assert!(matches!(classify_handshake_error("bad protocol"), RuntimeError::Protocol(_)));
    }

    #[test]
    fn elicitation_schema_projects_all_native_field_kinds_and_owner() {
        let form = elicitation_form(&json!({
            "title":"MCP input",
            "message":"Choose values",
            "requestedSchema":{
                "type":"object",
                "required":["name"],
                "properties":{
                    "name":{"type":"string","title":"Name","default":"Ada","minLength":2},
                    "amount":{"type":"number","minimum":0},
                    "count":{"type":"integer","default":2},
                    "agree":{"type":"boolean","default":true},
                    "topics":{"type":"array","items":{"type":"string","enum":["a","b"]},"default":["a"]},
                    "approve":{"type":"external","url":"https://example.test/approve"},
                    "hidden":{"type":"string","when":[{"key":"agree","value":true}]}
                }
            }
        }), "/projects/alpha").unwrap();
        assert_eq!(form.owner(), FormOwner::Location { location: "/projects/alpha".into() });
        assert_eq!(form.fields.iter().map(|field| field.field_type.as_str()).collect::<Vec<_>>(), vec!["string","number","integer","boolean","multiselect","external","string"]);
        assert_eq!(form.fields[0].properties.get("default"), Some(&json!("Ada")));
        assert_eq!(form.fields[0].properties.get("required"), Some(&json!(true)));
        assert_eq!(form.fields[4].properties.get("options"), Some(&json!([{"value":"a","label":"a"},{"value":"b","label":"b"}])));
        assert_eq!(form.metadata.as_ref().unwrap().get("message"), Some(&json!("Choose values")));
    }

    fn fake_mcp_fixture(dir: &std::path::Path) -> (String, String) {
        let script = dir.join("fake-elicitation-mcp.sh");
        let capture = dir.join("captured-reply.jsonl");
        let source = r###"#!/bin/sh
set -eu
while IFS= read -r request; do
  id=$(printf '%s' "$request" | sed -n 's/.*"id"[[:space:]]*:[[:space:]]*\([0-9][0-9]*\).*/\1/p')
  case "$request" in
    *'"method":"initialize"'*)
      printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":\"2024-11-05\",\"capabilities\":{\"tools\":{}},\"serverInfo\":{\"name\":\"fake-elicitation\",\"version\":\"1\"}}}"
      ;;
    *'"method":"tools/list"'*)
      printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"tools\":[{\"name\":\"ask\",\"description\":\"ask\",\"inputSchema\":{\"type\":\"object\"}}]}}"
      ;;
    *'"method":"tools/call"'*)
      printf '%s\n' '{"jsonrpc":"2.0","id":"request-alpha","method":"elicitation/create","params":{"title":"MCP input","message":"Choose values","requestedSchema":{"type":"object","required":["name"],"properties":{"name":{"type":"string","title":"Name","default":"Ada"},"amount":{"type":"number"},"count":{"type":"integer"},"agree":{"type":"boolean"},"topics":{"type":"array","items":{"type":"string","enum":["a","b"]}},"approve":{"type":"external","url":"https://example.test/approve"}}}}}'
      IFS= read -r reply
      printf '%s\n' "$reply" >> "$CAPTURE_FILE"
      printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"done\"}]}}"
      ;;
  esac
done
"###;
        std::fs::write(&script, source).unwrap();
        let mut permissions = std::fs::metadata(&script).unwrap().permissions();
        permissions.set_mode(0o700);
        std::fs::set_permissions(&script, permissions).unwrap();
        (script.to_string_lossy().into_owned(), capture.to_string_lossy().into_owned())
    }

    async fn wait_for_form(forms: &FormService, location: &str) -> FormDetail {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(form) = forms.list_location(location).unwrap().into_iter().next() {
                return forms.get_location(location, &form.id).unwrap();
            }
            assert!(Instant::now() < deadline, "fake MCP elicitation was not projected into FormService");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[tokio::test]
    async fn fake_mcp_accept_reply_resolves_original_string_id_exactly_once() {
        let dir = tempfile::tempdir().unwrap();
        let (script, capture) = fake_mcp_fixture(dir.path());
        let forms = FormService::default();
        let events = EventBus::new(8);
        let mut created = events.subscribe(Some(crate::event_bus::EventKind::FormCreated));
        let bridge = FormBridge::new(forms.clone(), events, "/projects/alpha".into()).unwrap();
        let runtime = with_form_bridge(Some(bridge), McpRuntime::connect(LocalConfig {
            command: "/bin/sh".into(), args: vec![script], environment: HashMap::from([("CAPTURE_FILE".into(), capture.clone())]),
        }, dir.path().to_path_buf())).await.unwrap();
        let call_runtime = runtime.clone();
        let call = tokio::spawn(async move { call_runtime.call_tool("ask", json!({})).await });
        let form = wait_for_form(&forms, "/projects/alpha").await;
        assert_eq!(form.form.fields.len(), 6);
        assert_eq!(runtime.pending_requests().await[0].id, RequestId::String("request-alpha".into()));
        let ServerEvent::FormCreated { form: event_form } = created.recv().await.unwrap() else { panic!("wrong event") };
        assert_eq!(event_form.id, form.form.id);
        let reply = FormReply { answer: BTreeMap::from([
            ("name".into(), json!("Ada")), ("amount".into(), json!(2.5)), ("count".into(), json!(2)),
            ("agree".into(), json!(true)), ("topics".into(), json!(["a","b"])), ("approve".into(), json!(true)),
        ]) };
        assert!(forms.reply_location("/projects/alpha", &form.form.id, reply).unwrap());
        call.await.unwrap().unwrap();
        let captured: Value = serde_json::from_str(&std::fs::read_to_string(capture).unwrap().trim()).unwrap();
        assert_eq!(captured, json!({"jsonrpc":"2.0","id":"request-alpha","result":{"action":"accept","content":{"name":"Ada","amount":2.5,"count":2,"agree":true,"topics":["a","b"],"approve":true}}}));
        assert!(runtime.pending_requests().await.is_empty());
        assert_eq!(forms.reply_location("/projects/alpha", &form.form.id, FormReply { answer: BTreeMap::new() }).unwrap_err().status, axum::http::StatusCode::CONFLICT);
        assert!(runtime.answer_request(RequestId::String("request-alpha".into()), json!({})).await.is_err(), "late runtime answer is rejected");
        runtime.disconnect().await.unwrap();
    }

    #[tokio::test]
    async fn fake_mcp_cancel_rejects_original_id_once() {
        let dir = tempfile::tempdir().unwrap();
        let (script, capture) = fake_mcp_fixture(dir.path());
        let forms = FormService::default();
        let bridge = FormBridge::new(forms.clone(), EventBus::new(8), "/projects/alpha".into()).unwrap();
        let runtime = with_form_bridge(Some(bridge), McpRuntime::connect(LocalConfig {
            command: "/bin/sh".into(), args: vec![script], environment: HashMap::from([("CAPTURE_FILE".into(), capture.clone())]),
        }, dir.path().to_path_buf())).await.unwrap();
        let call_runtime = runtime.clone();
        let call = tokio::spawn(async move { call_runtime.call_tool("ask", json!({})).await });
        let form = wait_for_form(&forms, "/projects/alpha").await;
        assert!(forms.cancel_location("/projects/alpha", &form.form.id, Some("escape".into())).unwrap());
        call.await.unwrap().unwrap();
        let captured: Value = serde_json::from_str(&std::fs::read_to_string(capture).unwrap().trim()).unwrap();
        assert_eq!(captured, json!({"jsonrpc":"2.0","id":"request-alpha","error":{"code":-32800,"message":"escape"}}));
        assert_eq!(forms.cancel_location("/projects/alpha", &form.form.id, None).unwrap_err().status, axum::http::StatusCode::CONFLICT);
        runtime.disconnect().await.unwrap();
    }

}
