//! Small HTTP boundary over the native catalog and session services.
#![forbid(unsafe_code)]
pub mod acp_bridge;
pub mod acp_files;
pub mod acp_session;
pub mod admission_bounds;

pub mod builtin_agents;
pub mod agent_loop;
pub mod app_client;
pub use agent_loop::{
    CallOutput, LoopController, MAX_CALLS_PER_ROUND, MAX_TOOL_OUTPUT_CHARS, MAX_TURN_STEPS,
    RequestedCall, TurnStop, function_call_output as loop_function_call_output,
    truncate_tool_output,
};
pub mod app_protocols;
pub mod app_runtime;
pub mod auto_loop;
pub mod auto_compaction;
mod fallback_compaction;
mod compaction_settings;
mod context_http;
mod form_http;
pub mod auto_report;
pub mod auto_window;
mod browser_resume;
pub mod chat_composer;
pub mod clients;
pub mod configured_commands;
pub mod context_accounting;
pub mod context_report;
pub mod control_decode;
pub mod control_plane_errors;
pub mod control_plane_exposure;
pub mod control_plane_inputs;
pub mod daemon;
pub mod daemon_auth;
pub mod discovery_proof;
pub mod desktop_bridge;
pub mod enterprise_link;
pub mod error_translate;
pub mod event_bus;
pub mod event_cursor;
pub mod event_http;
pub mod event_stream;
pub mod permission_rules;
pub mod provider_integration;
pub mod loop_driver;
pub mod mcp_http;
pub mod mcp_context;
mod mcp_context_http;
pub mod origin_check;
pub mod protocol_api;
pub mod rel_stamp;
pub mod rel_verify;
pub mod remote_approvals;
pub mod remote_connector;
pub mod remote_files;
pub mod remote_ledger;
pub mod remote_pty;
pub mod remote_recovery;
pub mod remote_revocation;
pub mod remote_sessions;
pub mod remote_sync;
pub mod remote_turns;
pub mod repo_ops;
pub mod route_table;
pub mod rules_globs;
pub mod rules_loader;
mod todo_http;
mod todo_tool;
mod question_tool;
mod memory_http;
pub mod run_owner;
pub mod shell_registry;
pub mod runtime_wiring;
pub mod sdk_client;
pub mod sdk_spawns;
pub mod sync_log;
mod task_children;
pub mod transcript_lane;
pub mod turn_parts;
pub mod turn_service;
pub mod voice_capture;
pub mod web_artifact;
pub mod web_assets;
pub mod web_attachments;
pub mod web_config;
pub mod web_cors;
pub mod web_entry_probe;
pub mod web_footer;
pub mod web_headers;
pub mod web_host;
pub mod web_route;
pub mod web_suffix;
pub mod web_tool_chooser;
pub mod web_turn_adapter;
pub mod workspace_proxy;
pub mod workspace_sessions;
pub mod usage_limits;
use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, Extension, Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
};
use futures_util::{StreamExt, stream};
use opencode_rk_agents::agent_executor::AgentExecutor;
use opencode_rk_catalog::{Catalog, CatalogQuery};
use opencode_rk_contracts::{
    ArtifactId, ArtifactKind, AttachmentId, Delivery, FileDiffInfo, FileDiffStatus,
    MAX_DRAFT_ATTACHMENT_BYTES, MessageFile, MessageId, MessageRecord, MessageSkill,
    MessageRole, PayloadRef, SessionId, SessionRevert, Timestamp, WIRE_SCHEMA_VERSION,
};
use opencode_rk_providers::custom_provider::{self, CustomProviderConfig};
use opencode_rk_providers::responses::{
    MAX_RESPONSES_INPUT_BYTES, MAX_RESPONSES_INPUT_MESSAGES, OpenAiResponsesClient,
    OpenAiResponsesStream, ResponsesCompactionWindow, ResponsesError, ResponsesItem, ResponsesRole, ResponsesStopReason,
    ResponsesStreamEvent, ResponsesTool,
};
use opencode_rk_security::{Decision, OperationIntent, PermissionBroker, SecurityPolicy};
use opencode_rk_sessions::{
    CompactionCheckpoint, HistoryItem, MessageExecutionInput, SessionError, SessionService,
    ToolCallAdmission, ToolRound,
};
use opencode_rk_tools::executor::ToolExecutor;
use opencode_rk_tools::file_ops::{FileOperation, FileTool};
use opencode_rk_tools::registry::ToolRegistry;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    convert::Infallible,
    path::PathBuf,
    str::FromStr,
    sync::Arc,
    time::{Duration, Instant},
};

use run_owner::{
    ApprovedPermission, PendingPermissionGuard, PermissionReply, PermissionRequest,
    PermissionSource, RunOwner, TurnExecutionPermit,
};

#[derive(Clone)]
pub struct AppState {
    pub sessions: SessionService,
    pub catalog: Arc<Catalog>,
}
pub fn router(state: AppState) -> Router {
    router_with_auth(state, None)
}

/// Authenticated router: `Some(auth)` gates every `/api/*` route with the
/// bearer middleware; `None` is the legacy unauthenticated router used by
/// frozen tests. The serve path always passes `Some`.
pub fn router_with_provider_integration(
    state: AppState, auth: Option<daemon_auth::DaemonAuth>, integration: provider_integration::ProviderIntegrationState,
) -> Router {
    let events = app_runtime::event_bus(); router_with_events_and_integration(state, auth, events, integration)
}

pub fn router_with_auth(state: AppState, auth: Option<daemon_auth::DaemonAuth>) -> Router {
    let events = app_runtime::event_bus();
    // HTTP admission cap is enforced authoritatively inside
    // `router_with_events` (delegation); this constructor no longer owns an
    // out-of-band cap setter that an injected-bus composition could skip.
    router_with_events(state, auth, events)
}

/// Authenticated router with an explicitly owned event bus (`events` is
/// injected into the SSE handler and the durable turn handlers via
/// `Extension`, so two routers build two independent buses and never share
/// streams). `router_with_auth` delegates here with a fresh bus.
pub fn router_with_events(
    state: AppState,
    auth: Option<daemon_auth::DaemonAuth>,
    events: event_bus::EventBus,
) -> Router {
    router_with_events_and_integration(state, auth, events, provider_integration::ProviderIntegrationState::default())
}

pub fn router_with_events_and_integration(
    state: AppState, auth: Option<daemon_auth::DaemonAuth>, events: event_bus::EventBus, integration: provider_integration::ProviderIntegrationState,
) -> Router {
    // Authoritative HTTP admission cap for EVERY router composition,
    // including injected-bus production builds: lower-only (a preconfigured
    // smaller cap is preserved, never widened). Raw `EventBus::subscribe`
    // (SDK/internal callers) stays outside this HTTP-bound cap by design.
    if events.max_subscribers() > event_http::MAX_HTTP_SUBSCRIBERS {
        events.set_max_subscribers(event_http::MAX_HTTP_SUBSCRIBERS);
    }
    // One MCP status registry per router/daemon: constructed here and
    // injected as an `Extension`, so two routers never share entries and
    // there is no static global. Fresh router ⇒ empty registry ⇒ `{}`.
    let mcp_registry = mcp_http::McpStatusRegistry::new();
    let shells = shell_registry::ShellRegistry::default();
    let children = task_children::Children::with_mcp(mcp_registry.clone());
    let forms = children.forms();
    let app = Router::new()
        .route("/health", get(health))
        .route("/discovery-proof", get(discovery_proof))
        .route(
            "/auth/browser-resume",
            post(issue_browser_resume).delete(revoke_browser_resume),
        )
        .route(
            "/auth/browser-resume/exchange",
            post(exchange_browser_resume),
        )
        .route("/api/integration/{integration_id}/connect/oauth", post(provider_integration::connect_oauth))
        .route("/api/integration", get(list_integrations))
        .route("/api/integration/{integration_id}/connect/oauth/{attempt_id}", get(provider_integration::status_oauth).delete(provider_integration::cancel_oauth))
        .route("/api/integration/{integration_id}/connect/oauth/{attempt_id}/complete", post(provider_integration::complete_oauth))
        .route("/api/capabilities", get(web_capabilities))
        .route("/api/workspaces", get(list_workspaces))
        .route("/api/models", get(search_models))
        .route("/api/experimental/usage/limits", get(usage_limits::limits))
        .route("/api/commands", get(list_configured_commands))
        .route("/api/permission-rules",get(list_permission_rules).post(save_permission_rule))
        .route("/api/models/{provider}/{model}", get(get_model))
        .route("/api/providers", get(list_custom_providers))
        .route("/api/providers/{id}", post(save_custom_provider))
        .route(
            "/api/providers/{id}/models",
            get(discover_custom_provider_models),
        )
        // Authenticated MCP status/lifecycle projection. Registered ahead of
        // the SPA asset fallback, so it can never be served by the public
        // fallback, and its `/api/*` prefix puts it under `require_bearer`
        // exactly like `/api/models`.
        .route(
            "/api/mcp",
            get(mcp_http::status)
                .post(mcp_http::add)
                .layer(DefaultBodyLimit::max(mcp_http::MAX_ADD_BODY_BYTES)),
        )
        .route("/api/mcp/{name}/connect", post(mcp_http::connect))
        .route("/api/mcp/{name}/disconnect", post(mcp_http::disconnect))
        .route(
            "/auth/{provider}",
            axum::routing::put(save_provider_auth)
                .layer(axum::extract::DefaultBodyLimit::max(32 * 1024)),
        )
        .route("/api/shell", get(list_shells))
        .route("/api/shell/{id}", get(get_shell))
        .route("/api/shell/{id}/output", get(get_shell_output))
        .route("/api/sessions", get(list_sessions).post(create_session))
        .route("/api/sessions/live", get(list_live_sessions))
        .route(
            "/api/sessions/{id}",
            get(get_session).patch(rename_session).delete(delete_session),
        )
        .route("/api/sessions/{id}/archive", post(archive_session))
        .route("/api/sessions/{id}/inbox", get(list_inbox))
        .route("/api/sessions/{id}/inbox/{inbox_id}", delete(cancel_inbox).patch(set_inbox_delivery))
        .route("/api/sessions/{id}/revert/stage", post(stage_session_revert))
        .route("/api/sessions/{id}/view", post(view_session))
        .route("/api/sessions/{id}/compact", post(compact_session))
        // STATE-003: an authorized caller records a GENUINE retry deadline it
        // observed; the server never computes or invents one. This is the
        // production call site that makes a real `message.retry` part reachable
        // through `/messages` and `/history` and the live event stream.
        .route(
            "/api/sessions/{id}/retry-deadline",
            post(record_retry_deadline).layer(DefaultBodyLimit::max(4 * 1024)),
        )
        .route("/api/sessions/{id}/compaction/settings", get(compaction_settings::get).put(compaction_settings::put).layer(DefaultBodyLimit::max(4096)))
        .route("/api/sessions/{id}/context", get(context_http::get))
        .route("/api/sessions/{id}/context/exclude", post(context_http::exclude).layer(DefaultBodyLimit::max(1024)))
        .route("/api/sessions/{id}/context/include", post(context_http::include).layer(DefaultBodyLimit::max(1024)))
        .route(
            "/api/sessions/{id}/messages",
            get(list_messages).post(append_message),
        )
        .route("/api/sessions/{id}/history", get(list_history_page))
        .route("/api/sessions/{id}/memory", get(memory_http::get))
        .route("/api/sessions/{id}/memory/exclude", post(memory_http::exclude).layer(DefaultBodyLimit::max(8192)))
        .route("/api/sessions/{id}/memory/include", post(memory_http::include).layer(DefaultBodyLimit::max(8192)))
        .route("/api/sessions/{id}/todo", get(todo_http::get).put(todo_http::replace)
            .layer(DefaultBodyLimit::max(512 * 1024)))
        .route("/api/sessions/{id}/command", post(run_configured_command))
        .route(
            "/api/sessions/{id}/attachments",
            get(list_draft_attachments)
                .post(upload_draft_attachment)
                .layer(DefaultBodyLimit::max(MAX_DRAFT_ATTACHMENT_BYTES)),
        )
        .route(
            "/api/sessions/{id}/attachments/{attachment_id}",
            delete(delete_draft_attachment),
        )
        .route("/api/sessions/{id}/activity", get(list_assistant_activity))
        .route("/api/sessions/{id}/artifacts", get(list_artifacts))
        .route(
            "/api/sessions/{id}/messages/{message_id}/artifacts",
            post(create_artifact),
        )
        .route(
            "/api/sessions/{id}/artifacts/{artifact_id}",
            get(get_artifact),
        )
        .route(
            "/api/sessions/{id}/artifacts/{artifact_id}/versions",
            post(append_artifact_version),
        )
        .route(
            "/api/sessions/{id}/messages/{message_id}/branch",
            post(branch_session),
        )
        .route(
            "/api/sessions/{id}/messages/{message_id}/retry-branch",
            post(prepare_retry_branch),
        )
        .route("/api/sessions/{id}/fork", get(get_fork_provenance))
        .route("/api/sessions/{id}/turns", post(create_turn))
        .route("/api/sessions/{id}/turns/stream", post(create_turn_stream))
        .route("/api/sessions/{id}/mcp", get(mcp_context_http::get))
        .route("/api/sessions/{id}/mcp/{name}", axum::routing::put(mcp_context_http::put))
        .route("/api/sessions/{id}/children", get(task_children::list))
        .route("/api/sessions/{id}/children/{child}/stop", post(task_children::stop))
        .route("/api/sessions/{id}/children/{child}/retry", post(task_children::retry))
        .route("/api/sessions/{id}/children/{child}/continue", post(task_children::followup))
        .route("/api/sessions/{id}/shell/stream", post(native_shell_stream))
        .route("/api/session/{id}/interrupt", post(interrupt_session))
        .route("/api/event", get(event_http::handle_events_sse))
        .route("/events", get(event_http::handle_events_sse))
        .route(
            "/api/session/{id}/permission",
            get(list_session_permissions),
        )
        .route(
            "/api/session/{id}/permission/{request_id}/reply",
            post(reply_session_permission),
        )
        .route(
            "/api/session/{id}/form",
            get(form_http::list).post(form_http::create),
        )
        .route(
            "/api/session/{id}/form/{form}",
            get(form_http::get).delete(form_http::cancel),
        )
        .route(
            "/api/session/{id}/form/{form}/reply",
            post(form_http::reply),
        )
        .fallback(web_assets::serve)
        .layer(axum::extract::Extension(shells))
        .layer(axum::extract::Extension(integration))
        .layer(axum::extract::Extension(events))
        .layer(axum::extract::Extension(mcp_registry))
        .layer(axum::extract::Extension(children))
        .layer(axum::extract::Extension(forms))
        .with_state(state);
    match auth {
        Some(credential) => app
            .layer(axum::extract::Extension(credential.clone()))
            .layer(axum::middleware::from_fn_with_state(
                credential,
                daemon_auth::require_bearer,
            )),
        None => app,
    }
}

async fn list_integrations() -> Json<Vec<provider_integration::IntegrationInfo>> {
    Json(provider_integration::IntegrationServer::<provider_integration::VerifiedRuntime>::list())
}

#[derive(Deserialize)]
struct BrowserResumeIssueBody {
    ttl_ms: Option<u64>,
}

async fn issue_browser_resume(
    Extension(auth): Extension<daemon_auth::DaemonAuth>,
    headers: HeaderMap,
    body: Option<Json<BrowserResumeIssueBody>>,
) -> Response {
    let Some(origin) = valid_browser_origin(&headers) else {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"message":"browser origin denied"})),
        )
            .into_response();
    };
    let native = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok());
    if !auth.verify_bearer(native) {
        let status = if native.is_some() {
            StatusCode::FORBIDDEN
        } else {
            StatusCode::UNAUTHORIZED
        };
        return (
            status,
            Json(json!({"message":"trusted native launch required"})),
        )
            .into_response();
    }
    let ttl_ms = body
        .and_then(|Json(value)| value.ttl_ms)
        .unwrap_or(browser_resume::MAX_LEASE_MS);
    match auth.browser_resume().issue(&origin, ttl_ms) {
        Ok((browser_capability, expires_at_unix_ms)) => (StatusCode::CREATED, Json(json!({"browser_capability":browser_capability,"expires_at_unix_ms":expires_at_unix_ms}))).into_response(),
        Err(browser_resume::IssueError::InvalidTtl) => (StatusCode::BAD_REQUEST, Json(json!({"message":"invalid browser resume TTL"}))).into_response(),
        Err(browser_resume::IssueError::Capacity) => (StatusCode::TOO_MANY_REQUESTS, Json(json!({"message":"browser resume capacity reached"}))).into_response(),
        Err(browser_resume::IssueError::Clock | browser_resume::IssueError::Randomness(_)) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"message":"browser resume credential unavailable"}))).into_response(),
    }
}

async fn exchange_browser_resume(
    Extension(registry): Extension<Arc<browser_resume::BrowserResumeRegistry>>,
    headers: HeaderMap,
) -> Response {
    let Some(origin) = valid_browser_origin(&headers) else {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"message":"browser origin denied"})),
        )
            .into_response();
    };
    let Some(capability) = resume_authorization(&headers) else {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"message":"browser resume denied"})),
        )
            .into_response();
    };
    match registry.exchange(capability, &origin) {
        Some((browser_capability, expires_at_unix_ms)) => (StatusCode::OK, Json(json!({"browser_capability":browser_capability,"expires_at_unix_ms":expires_at_unix_ms}))).into_response(),
        None => (StatusCode::FORBIDDEN, Json(json!({"message":"browser resume denied"}))).into_response(),
    }
}

async fn revoke_browser_resume(
    Extension(registry): Extension<Arc<browser_resume::BrowserResumeRegistry>>,
    headers: HeaderMap,
) -> Response {
    let Some(origin) = valid_browser_origin(&headers) else {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"message":"browser origin denied"})),
        )
            .into_response();
    };
    let Some(capability) = resume_authorization(&headers) else {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"message":"browser resume denied"})),
        )
            .into_response();
    };
    if registry.revoke(capability, &origin) {
        StatusCode::NO_CONTENT.into_response()
    } else {
        (
            StatusCode::FORBIDDEN,
            Json(json!({"message":"browser resume denied"})),
        )
            .into_response()
    }
}

fn valid_browser_origin(headers: &HeaderMap) -> Option<String> {
    let origin = headers.get(header::ORIGIN)?.to_str().ok()?;
    if origin.len() > 128 || !origin.starts_with("http://127.0.0.1:") {
        return None;
    }
    let port = origin.strip_prefix("http://127.0.0.1:")?;
    if port.is_empty()
        || port.len() > 5
        || !port.bytes().all(|b| b.is_ascii_digit())
        || (port.len() > 1 && port.starts_with("0"))
    {
        return None;
    }
    (port.parse::<u16>().ok()? != 0).then(|| origin.to_owned())
}

fn resume_authorization(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("BrowserResume ")
}

#[derive(Deserialize)]
struct ProviderAuthBody {
    #[serde(rename = "type")]
    kind: String,
    key: String,
    metadata: Option<std::collections::BTreeMap<String, String>>,
}

async fn save_provider_auth(
    axum::extract::Path(provider): axum::extract::Path<String>,
    Json(body): Json<ProviderAuthBody>,
) -> Result<Json<Value>, ApiFailure> {
    if body.kind != "api"
        || provider.len() > 128
        || body.key.len() > 16 * 1024
        || body.key.trim().is_empty()
    {
        return Err(ApiFailure::bad_request("invalid provider credential"));
    }
    opencode_rk_providers::persisted_auth::save_api_key(provider, body.key, body.metadata)
        .await
        .map_err(ApiFailure::internal)?;
    Ok(Json(json!(true)))
}

#[derive(Deserialize)]
struct CustomProviderBody {
    name: String,
    base_url: String,
    api_key: Option<String>,
    buffered_model_ids: Option<Vec<String>>,
}

async fn list_custom_providers() -> Result<Json<Value>, ApiFailure> {
    let providers = custom_provider::list()
        .await
        .map_err(ApiFailure::internal)?;
    Ok(Json(
        json!({"providers": providers.into_iter().map(|p| json!({"id":p.id,"name":p.name,"base_url":p.base_url,"buffered_model_ids":p.buffered_model_ids})).collect::<Vec<_>>() }),
    ))
}

async fn save_custom_provider(
    Path(id): Path<String>,
    Json(body): Json<CustomProviderBody>,
) -> Result<Json<Value>, ApiFailure> {
    let preserve_buffered = body.buffered_model_ids.is_none();
    let buffered_model_ids = body.buffered_model_ids.unwrap_or_default();
    let config = CustomProviderConfig {
        id,
        name: body.name,
        base_url: body.base_url,
        api_key: body.api_key.filter(|key| !key.trim().is_empty()),
        buffered_model_ids,
    };
    let api_key = config.api_key.clone();
    let provider_id = config.id.clone();
    if preserve_buffered {
        custom_provider::save_preserving_buffered_models(config).await
    } else {
        custom_provider::save(config).await
    }
    .map_err(|e| ApiFailure::bad_request(e.to_string()))?;
    if let Some(key) = api_key {
        opencode_rk_providers::persisted_auth::save_api_key(provider_id, key, None)
            .await
            .map_err(ApiFailure::bad_request)?;
    }
    Ok(Json(json!(true)))
}

async fn responses_client(provider_id: &str) -> Result<OpenAiResponsesClient, ResponsesError> {
    if provider_id == "openai" {
        return OpenAiResponsesClient::from_persisted_env().await;
    }
    let config = custom_provider::load(provider_id)
        .await
        .map_err(|e| ResponsesError::InvalidConfig(e.to_string()))?
        .ok_or_else(|| ResponsesError::InvalidConfig("provider not found".into()))?;
    let provider_config = opencode_rk_providers::config::ProviderConfig {
        provider_id: config.id.clone(),
        base_url: config.base_url,
        api_key_env: format!("{}_API_KEY", config.id.to_uppercase()),
        timeout_secs: 60,
        max_tokens: 4096,
        temperature: 0.7,
    };
    OpenAiResponsesClient::from_config(provider_config, config.api_key)
        .map(|client| client.with_buffered_models(config.buffered_model_ids))
}

async fn discover_custom_provider_models(
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiFailure> {
    let config = custom_provider::load(&id)
        .await
        .map_err(ApiFailure::internal)?
        .ok_or_else(|| ApiFailure::not_found("provider not found"))?;
    let models = custom_provider::discover_models_detailed(&config)
        .await
        .map_err(|error| ApiFailure::bad_gateway(error.to_string()))?;
    Ok(Json(
        json!({"models": models.into_iter().map(|model| json!({"id":model.id,"name":model.name,"provider_id":id,"context_window":model.context_window})).collect::<Vec<_>>() }),
    ))
}
async fn interrupt_session(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<StatusCode, ApiFailure> {
    let id = parse_session_id(&id)?;
    state.sessions.get(id).await.map_err(|error| {
        if error.to_string().contains("session not found") {
            ApiFailure::not_found(error.to_string())
        } else {
            ApiFailure::internal(error)
        }
    })?;
    run_owner::cancel_and_wait(id).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Live, process-local projection of every admitted run owner (roots and
/// children). Registered literally before the `/api/sessions/{id}` wildcard
/// so "live" can never be captured as an id; under the shared `/api/` prefix
/// it is gated by `require_bearer` like every other session route. Emits only
/// stable identity and lifecycle booleans; never permission request bodies.
async fn list_live_sessions() -> Json<Value> {
    Json(json!({"data": run_owner::snapshot()}))
}

async fn list_session_permissions(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Extension(children): Extension<task_children::Children>,
) -> Result<Json<Value>, ApiFailure> {
    let id = parse_session_id(&id)?;
    state.sessions.get(id).await.map_err(|error| {
        if error.to_string().contains("session not found") {
            ApiFailure::not_found(error.to_string())
        } else {
            ApiFailure::internal(error)
        }
    })?;
    let mut data = run_owner::active(id)
        .and_then(|owner| owner.pending())
        .into_iter()
        .collect::<Vec<_>>();
    for (_, mut pending) in children.pending(id) {
        // Parent projection is transport-only. Reply resolves the exact owned
        // child and the broker still mints/consumes a child-bound proof.
        pending.session_id = id.to_string();
        pending.action = format!("Subagent: {}", pending.action);
        data.push(pending);
    }
    Ok(Json(json!({"data":data})))
}

/// Pinned upstream request body for `session.permission.reply`:
/// `payload: Schema.Struct({ decision: Permission.Reply, message?: String })`
/// (`packages/protocol/src/groups/permission.ts:142-148`; the generated client
/// posts `{ decision, message }`,
/// `packages/client/src/promise/generated/client.ts:1676-1685`). `scope` is this
/// port's extension — upstream's `Permission.Reply` carries only
/// `once|always|reject` (`packages/schema/src/permission.ts:42`) — and `reply`
/// stays accepted as an alias for in-repo callers that predate the correction.
#[derive(Deserialize)]
struct PermissionReplyBody {
    #[serde(alias = "reply")]
    decision: String,
    scope: Option<String>,
    message: Option<String>,
}

#[derive(Deserialize)]
struct PermissionRuleQuery {session_id:Option<String>}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PermissionRuleBody {tool:String,decision:String,scope:String,session_id:Option<String>}
async fn list_permission_rules(State(state):State<AppState>,Query(query):Query<PermissionRuleQuery>)->Result<Json<Value>,ApiFailure> {
    if let Some(id)=query.session_id.as_deref() {state.sessions.get(parse_session_id(id)?).await.map_err(ApiFailure::internal)?;}
    let rules=tokio::task::spawn_blocking(move||permission_rules::list(query.session_id.as_deref())).await.map_err(ApiFailure::internal)?.map_err(ApiFailure::bad_request)?;
    Ok(Json(json!({"rules":rules})))
}
async fn save_permission_rule(State(state):State<AppState>,Json(body):Json<PermissionRuleBody>)->Result<StatusCode,ApiFailure> {
    if let Some(id)=body.session_id.as_deref() {state.sessions.get(parse_session_id(id)?).await.map_err(ApiFailure::internal)?;}
    let rule=permission_rules::Rule {tool:body.tool,decision:body.decision,scope:body.scope.clone(),
        session_id:if body.scope=="session" {body.session_id} else {None},resource:None,context:None};
    tokio::task::spawn_blocking(move||permission_rules::upsert(rule)).await.map_err(ApiFailure::internal)?.map_err(ApiFailure::bad_request)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn reply_session_permission(
    Path((id, request_id)): Path<(String, String)>,
    State(state): State<AppState>,
    Extension(children): Extension<task_children::Children>,
    Json(body): Json<PermissionReplyBody>,
) -> Result<StatusCode, ApiFailure> {
    let id = parse_session_id(&id)?;
    state.sessions.get(id).await.map_err(|error| {
        if error.to_string().contains("session not found") {
            ApiFailure::not_found(error.to_string())
        } else {
            ApiFailure::internal(error)
        }
    })?;
    let Some(owner) = run_owner::active(id).filter(|owner| owner.pending().is_some_and(|p| p.id == request_id))
        .or_else(|| children.permission_owner(id, &request_id)) else {
        return Err(ApiFailure::not_found("permission request not found"));
    };
    let Some(pending) = owner.pending() else {
        return Err(ApiFailure::not_found("permission request not found"));
    };
    if pending.id != request_id || pending.session_id != owner.session_id.to_string() {
        return Err(ApiFailure::not_found("permission request not found"));
    }
    let allow=match body.decision.as_str() {"once"|"always"=>true,"reject"=>false,_=>return Err(ApiFailure::bad_request("invalid permission reply"))};
    let scope=body.scope.as_deref().unwrap_or(if body.decision=="always" {"always"} else {"once"});
    let scope=if scope=="turn" {"once"} else {scope};
    if !matches!(scope,"once"|"session"|"always") || body.decision=="once"&&scope!="once" {return Err(ApiFailure::bad_request("invalid permission scope"));}
    if !owner.reply_scoped_with_message(&request_id,allow,scope,body.message.as_deref()).map_err(ApiFailure::bad_request)? {return Err(ApiFailure::not_found("permission request not found"));}
    Ok(StatusCode::NO_CONTENT)
}

async fn health() -> Json<Value> {
    Json(json!({"schema_version":WIRE_SCHEMA_VERSION,"status":"ok","runtime":"native-rust"}))
}
#[derive(Deserialize)]
struct DiscoveryQuery { nonce: String }
async fn discovery_proof(
    Extension(auth): Extension<daemon_auth::DaemonAuth>,
    Query(query): Query<DiscoveryQuery>,
) -> Response {
    let Some((origin, pid)) = auth.discovery_identity() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let Some(nonce) = hex_decode_nonce(&query.nonce) else { return StatusCode::BAD_REQUEST.into_response(); };
    let Some(mac) = discovery_proof::mac(auth.token(), &nonce, origin, WIRE_SCHEMA_VERSION, pid) else { return StatusCode::SERVICE_UNAVAILABLE.into_response(); };
    Json(json!({"schema_version": WIRE_SCHEMA_VERSION, "pid": pid, "http_origin": origin, "nonce": query.nonce, "mac": mac})).into_response()
}
fn hex_decode_nonce(s: &str) -> Option<Vec<u8>> {
    if s.len() != discovery_proof::NONCE_BYTES * 2 { return None; }
    let bytes = s.as_bytes();
    if !bytes.iter().all(u8::is_ascii) { return None; }
    bytes.chunks_exact(2)
        .map(|pair| {
            let high = match pair[0] { b'0'..=b'9' => pair[0] - b'0', b'a'..=b'f' => pair[0] - b'a' + 10, b'A'..=b'F' => pair[0] - b'A' + 10, _ => return None };
            let low = match pair[1] { b'0'..=b'9' => pair[1] - b'0', b'a'..=b'f' => pair[1] - b'a' + 10, b'A'..=b'F' => pair[1] - b'A' + 10, _ => return None };
            Some((high << 4) | low)
        })
        .collect()
}
async fn web_capabilities() -> Json<Value> {
    let registry = ToolRegistry::new();
    let mut tools = registry
        .list()
        .into_iter()
        .map(|tool| {
            // Honest capability report: a tool is turn-executable exactly when
            // the operator's allowlist (OPENCODE_RK_TURN_TOOLS) admits it.
            let turn_enabled = turn_tool_config().contains(&tool.id);
            json!({
                "id": tool.id,
                "name": tool.name,
                "description": tool.description,
                "enabled": tool.enabled,
                "type": tool.tool_type,
                "tags": tool.tags,
                "available_for_web_turn": turn_enabled,
                "reason": if turn_enabled {
                    format!(
                        "executable by the turn adapter; configured via OPENCODE_RK_TURN_TOOLS ({})",
                        tool.id
                    )
                } else {
                    "not executable by the turn adapter; add it to OPENCODE_RK_TURN_TOOLS to enable".to_owned()
                },
            })
        })
        .collect::<Vec<_>>();
    tools.sort_by(|left, right| {
        left["id"]
            .as_str()
            .unwrap_or_default()
            .cmp(right["id"].as_str().unwrap_or_default())
    });
    Json(json!({
        "schema_version": WIRE_SCHEMA_VERSION,
        "tools": tools,
        "plugins": {
            "available_for_web_turn": false,
            "reason": "the web daemon does not yet own a plugin host or turn adapter"
        },
        "approvals": {
            "available_for_web_turn": false,
            "reason": "approval records exist natively but the web turn path has no execution-owned approval flow"
        },
        "attachments": {
            "draft_ingest": true,
            "available_for_web_turn": false,
            "reason": "draft files are persisted but the provider attachment adapter is unavailable"
        },
        "search": {
            "available": false,
            "reason": "local grep is not a web-search adapter"
        },
        "deep_research": {
            "available": false,
            "reason": "no native research execution and citation adapter is installed"
        },
        "voice": {
            "available": false,
            "reason": "no native transcription or realtime audio adapter is installed"
        },
        "artifacts": {
            "available": true,
            "editing_available": true,
            "run_available": false,
            "apply_available": false,
            "reason": "durable editing and versioning are available; run/apply require a safe native execution and approval bridge"
        }
    }))
}
async fn list_workspaces(State(state): State<AppState>) -> Result<Json<Value>, ApiFailure> {
    let Some(workspaces) = state
        .sessions
        .list_workspaces(500)
        .await
        .map_err(ApiFailure::internal)?
    else {
        return Ok(Json(json!({
            "schema_version": WIRE_SCHEMA_VERSION,
            "available": false,
            "workspaces": [],
            "session_scope_available": false,
            "memory_available": false,
            "reason": "the native workspace catalog is not configured for this server"
        })));
    };
    let workspaces = workspaces
        .into_iter()
        .map(|workspace| {
            let id = workspace
                .id
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>();
            json!({
                "id": id,
                "label": workspace.label,
                "project_root": workspace.project_root,
                "status": workspace.status,
                "created_at_us": workspace.created_at_us,
            })
        })
        .collect::<Vec<_>>();
    Ok(Json(json!({
        "schema_version": WIRE_SCHEMA_VERSION,
        "available": true,
        "workspaces": workspaces,
        "session_scope_available": false,
        "memory_available": false,
        "reason": "workspace registry metadata is available; session membership and memory/context authority are not implemented"
    })))
}
#[derive(Debug, Deserialize)]
struct ModelSearchParams {
    q: Option<String>,
    provider: Option<String>,
    reasoning: Option<bool>,
    tools: Option<bool>,
    attachments: Option<bool>,
    structured_output: Option<bool>,
    limit: Option<usize>,
}
async fn search_models(
    State(state): State<AppState>,
    Query(p): Query<ModelSearchParams>,
) -> Result<Json<Value>, ApiFailure> {
    let models = state
        .catalog
        .search(&CatalogQuery {
            text: p.q,
            provider: p.provider,
            reasoning: p.reasoning,
            tools: p.tools,
            attachments: p.attachments,
            structured_output: p.structured_output,
            limit: p.limit.unwrap_or(100).clamp(1, 500),
        })
        .map_err(ApiFailure::internal)?;
    Ok(Json(
        json!({"schema_version":WIRE_SCHEMA_VERSION,"source":"models.dev","count":models.len(),"models":models}),
    ))
}
async fn get_model(
    State(state): State<AppState>,
    Path((provider, model)): Path<(String, String)>,
) -> Result<Json<Value>, ApiFailure> {
    let model = state
        .catalog
        .model(&provider, &model)
        .map_err(|e| ApiFailure::not_found(e.to_string()))?;
    Ok(Json(
        json!({"schema_version":WIRE_SCHEMA_VERSION,"source":"models.dev","model":model}),
    ))
}
#[derive(Debug, Deserialize)]
struct SessionListParams {
    all: Option<bool>,
}
async fn list_sessions(
    State(state): State<AppState>,
    Query(p): Query<SessionListParams>,
) -> Result<Json<Value>, ApiFailure> {
    let sessions = state
        .sessions
        .list(p.all.unwrap_or(false))
        .await
        .map_err(ApiFailure::internal)?;
    let mut rows = Vec::with_capacity(sessions.len());
    for session in sessions {
        let directory = state
            .sessions
            .directory(session.id)
            .await
            .map_err(ApiFailure::internal)?;
        let mut value = serde_json::to_value(session).map_err(ApiFailure::internal)?;
        if let Some(directory) = directory {
            value["directory"] = json!(directory);
        }
        rows.push(value);
    }
    Ok(Json(json!({"sessions":rows})))
}
#[derive(Debug, Deserialize)]
struct CreateSessionBody {
    title: String,
    directory: Option<String>,
}

#[derive(Debug, Deserialize)]
struct NativeShellBody {
    command: String,
    workdir: Option<String>,
}

struct NativeShellReceiver {
    receiver: tokio::sync::mpsc::Receiver<Result<Bytes, Infallible>>,
    owner: Arc<RunOwner>,
}
impl Drop for NativeShellReceiver {
    fn drop(&mut self) {
        self.owner.cancel();
    }
}

#[derive(Debug, Deserialize)]
struct ShellOutputQuery { cursor: Option<u64>, limit: Option<usize> }

async fn list_shells(
    Extension(shells): Extension<shell_registry::ShellRegistry>,
) -> Json<Value> {
    Json(json!({"shells": shells.list()}))
}

async fn get_shell(
    Extension(shells): Extension<shell_registry::ShellRegistry>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiFailure> {
    shells.get(&id).map(|shell| Json(json!(shell))).map_err(|_| ApiFailure::not_found(format!("Shell command not found: {id}")))
}

async fn get_shell_output(
    Extension(shells): Extension<shell_registry::ShellRegistry>,
    Path(id): Path<String>,
    Query(query): Query<ShellOutputQuery>,
) -> Result<Json<Value>, ApiFailure> {
    let limit = query.limit.unwrap_or(1024 * 1024);
    if limit == 0 || limit > 1024 * 1024 {
        return Err(ApiFailure::bad_request("shell output limit must be between 1 and 1048576"));
    }
    shells.output(&id, query.cursor.unwrap_or(0), limit).map(|chunk| Json(json!(chunk))).map_err(|_| ApiFailure::not_found(format!("Shell command not found: {id}")))
}

async fn native_shell_stream(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Extension(shells): Extension<shell_registry::ShellRegistry>,
    Extension(events): Extension<event_bus::EventBus>,
    Json(body): Json<NativeShellBody>,
) -> Result<Response, ApiFailure> {
    let id = parse_session_id(&id)?;
    let permit = TurnExecutionPermit::acquire(id).map_err(turn_admission_failure)?;
    let owner = permit.owner();
    state.sessions.get(id).await.map_err(ApiFailure::internal)?;
    if body.command.trim().is_empty()
        || body.command.len() > 32 * 1024
        || body.command.contains('\0')
    {
        return Err(ApiFailure::bad_request("invalid shell command"));
    }
    let cwd = session_workdir(&state.sessions, id, body.workdir.as_deref()).await?;
    let shell_id = format!("sh-{}", MessageId::new());
    shells.start(shell_id.clone(), id.to_string(), body.command.clone(), cwd.to_string_lossy().into_owned());
    let broker = PermissionBroker::new(SecurityPolicy::lean_default(cwd.clone()));
    let sink_registry = shells.clone();
    let sink_id = shell_id.clone();
    let executor = ToolExecutor::new()
        .with_cwd(cwd.clone())
        .with_broker(broker.clone())
        .with_shell_sink(std::sync::Arc::new(move |chunk: &str| {
            sink_registry.append(&sink_id, chunk);
        }));
    let user = state
        .sessions
        .append_text(id, MessageRole::User, format!("!{}", body.command))
        .await
        .map_err(ApiFailure::internal)?;
    let message_id = MessageId::new();
    let call_id = format!("shell-{message_id}");
    let arguments = json!({"command":body.command,"workdir":cwd});
    let round = ToolRound {
        round_id: format!("round-{}-0", user.id),
        session_id: id,
        turn_message_id: user.id,
        round_ordinal: 0,
        expected_pairs: 1,
    };
    state
        .sessions
        .admit_tool_round(
            round.clone(),
            vec![ToolCallAdmission {
                call_id: call_id.clone(),
                name: "bash".to_owned(),
                arguments: arguments.to_string(),
                message: MessageRecord {
                    id: message_id,
                    session_id: id,
                    role: MessageRole::Tool,
                    body: PayloadRef::inline("[bash] pending").map_err(ApiFailure::internal)?,
                    created_at: Timestamp::now(),
                    files: Vec::new(),
                    skills: Vec::new(),
                },
            }],
        )
        .await
        .map_err(ApiFailure::internal)?;
    let (sender, receiver) = tokio::sync::mpsc::channel::<Result<Bytes, Infallible>>(16);
    let receiving_owner = Arc::clone(&owner);
    tokio::spawn(async move {
        let _permit = permit;
        let _ = events.publish(event_bus::ServerEvent::MessageStored {
            session: id,
            message_id: user.id,
        });
        let _ = sender
            .send(Ok(ndjson(json!({"type":"user_message","message":user}))))
            .await;
        let _=sender.send(Ok(ndjson(json!({"type":"tool_call","call_id":call_id,"name":"bash","arguments":arguments.to_string()})))).await;
        let outcome = execute_native_tool(
            opencode_rk_tools::executor::ToolCall::new(&call_id, "bash", arguments),
            &executor,
            &broker,
            &owner,
            user.id,
        )
        .await;
        let (output, payload) = native_result_payload(&outcome.output, Some(outcome.success));
        shells.complete(&shell_id, &output, outcome.success);
        if let Err(error) = state
            .sessions
            .persist_tool_output(round, 0, payload, message_id)
            .await
        {
            let _ = sender
                .send(Ok(stream_error("internal_error", error.to_string())))
                .await;
            return;
        }
        let _ = events.publish(event_bus::ServerEvent::MessageStored {
            session: id,
            message_id,
        });
        let _=sender.send(Ok(ndjson(json!({"type":"tool_output","call_id":call_id,"name":"bash","output":output,"success":outcome.success,"is_error":!outcome.success})))).await;
        match state
            .sessions
            .append_text(id, MessageRole::Assistant, String::new())
            .await
        {
            Ok(message) => {
                let _ = events.publish(event_bus::ServerEvent::MessageStored {
                    session: id,
                    message_id: message.id,
                });
                let _=sender.send(Ok(ndjson(json!({"type":"assistant_message","message":message,"stop_reason":"completed"})))).await;
            }
            Err(error) => {
                let _ = sender
                    .send(Ok(stream_error("internal_error", error.to_string())))
                    .await;
            }
        }
    });
    let response_stream = stream::unfold(
        NativeShellReceiver {
            receiver,
            owner: receiving_owner,
        },
        |mut state| async move { state.receiver.recv().await.map(|event| (event, state)) },
    );
    Ok((
        [
            (header::CONTENT_TYPE, "application/x-ndjson"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        Body::from_stream(response_stream),
    )
        .into_response())
}
async fn create_session(
    State(state): State<AppState>,
    Extension(events): Extension<event_bus::EventBus>,
    Json(body): Json<CreateSessionBody>,
) -> Result<(StatusCode, Json<Value>), ApiFailure> {
    let directory = match body.directory.as_deref() {
        Some(path) => Some(validate_directory(path, None).await?),
        None => None,
    };
    let session = state
        .sessions
        .create_in_directory(body.title, directory.clone())
        .await
        .map_err(ApiFailure::internal)?;
    // Publish only after the durable create succeeded; the bus allocates the
    // shared publication identity (all SSE subscribers observe the same id).
    let _ = events.publish(event_bus::ServerEvent::SessionCreated(session.id));
    let mut value = serde_json::to_value(session).map_err(ApiFailure::internal)?;
    if let Some(directory) = directory {
        value["directory"] = json!(directory);
    }
    Ok((StatusCode::CREATED, Json(json!({"session":value}))))
}
async fn get_session(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiFailure> {
    let id = parse_session_id(&id)?;
    let session = state.sessions.get(id).await.map_err(|e| {
        if e.to_string().contains("session not found") {
            ApiFailure::not_found(e.to_string())
        } else {
            ApiFailure::internal(e)
        }
    })?;
    let mut value = serde_json::to_value(session).map_err(ApiFailure::internal)?;
    if let Some(directory) = state
        .sessions
        .directory(id)
        .await
        .map_err(ApiFailure::internal)?
    {
        value["directory"] = json!(directory);
    }
    Ok(Json(json!({"session":value})))
}
/// Upstream `core/src/session/title.ts:20` `MAX_LENGTH`; the generated-title budget.
const GENERATED_TITLE_MAX_LENGTH: usize = 100;

/// `title.ts:32` `truncate(value)`: unchanged under the cap, else the first
/// `MAX_LENGTH - 3` chars plus an ellipsis. Char-boundary safe (upstream counts
/// UTF-16 units; char count is the closest native analog).
fn truncate_generated_title(value: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    if chars.len() <= GENERATED_TITLE_MAX_LENGTH {
        return value.to_owned();
    }
    let head: String = chars[..GENERATED_TITLE_MAX_LENGTH - 3].iter().collect();
    format!("{head}...")
}

/// Smallest source-faithful port of the deterministic core of
/// `SessionTitle.generate` (`core/src/session/title.ts:105-155`): upstream
/// derives the title from the conversation's first user message
/// (`SessionHistory.firstUserMessage`, `title.ts:108`). oc2 has no LLM-backed
/// title service, so this projects the first non-empty line of that first user
/// message into a bounded title. `None` means no title can be generated (no user
/// message), matching the upstream early return `if (!firstUser) return`
/// (`title.ts:109`).
fn derived_session_title(first_user_text: &str) -> Option<String> {
    let line = first_user_text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?;
    Some(truncate_generated_title(line))
}

/// Reads the session's first user message and projects the generated title
/// (`handlers/session.ts:239-240` `SessionTitle.generate`).
async fn generate_session_title(
    state: &AppState,
    id: SessionId,
) -> Result<Option<String>, ApiFailure> {
    let messages = state
        .sessions
        .messages(id, 100)
        .await
        .map_err(ApiFailure::internal)?;
    Ok(messages
        .iter()
        .find(|message| message.role == MessageRole::User)
        .and_then(|message| match &message.body {
            PayloadRef::Inline { text } => derived_session_title(text),
            _ => None,
        }))
}

#[cfg(test)]
mod generated_title_tests {
    use super::{derived_session_title, truncate_generated_title};

    #[test]
    fn tab_24_derived_title_uses_first_non_empty_line_and_caps_at_upstream_max() {
        assert_eq!(
            derived_session_title("  \n  fix the login bug\nsecond line"),
            Some("fix the login bug".to_owned())
        );
        assert_eq!(derived_session_title("   \n \n"), None);
        let long = "a".repeat(150);
        let capped = derived_session_title(&long).expect("a non-empty line yields a title");
        assert_eq!(capped.chars().count(), 100);
        assert!(capped.ends_with("..."));
        assert_eq!(truncate_generated_title("short"), "short");
    }
}

#[derive(Debug, Deserialize)]
struct RenameSessionBody {
    title: String,
}
async fn rename_session(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<RenameSessionBody>,
) -> Result<Json<Value>, ApiFailure> {
    let id = parse_session_id(&id)?;
    // `handlers/session.ts:234-244`: a truthy title renames; an EMPTY title
    // takes the generated-title branch (`SessionTitle.generate`).
    let title = if body.title.is_empty() {
        match generate_session_title(&state, id).await? {
            Some(title) => title,
            None => {
                let session = state.sessions.get(id).await.map_err(ApiFailure::internal)?;
                return Ok(Json(json!({"session":session})));
            }
        }
    } else {
        body.title
    };
    state
        .sessions
        .rename(id, title)
        .await
        .map_err(ApiFailure::internal)?;
    let session = state.sessions.get(id).await.map_err(ApiFailure::internal)?;
    Ok(Json(json!({"session":session})))
}
async fn archive_session(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiFailure> {
    let id = parse_session_id(&id)?;
    state
        .sessions
        .archive(id)
        .await
        .map_err(ApiFailure::internal)?;
    let session = state.sessions.get(id).await.map_err(ApiFailure::internal)?;
    Ok(Json(json!({"session":session})))
}

async fn list_inbox(State(state): State<AppState>, Path(id): Path<String>) -> Result<Json<Value>, ApiFailure> {
    let id = parse_session_id(&id)?;
    // Upstream `Session.inbox` resolves the session first (`session/session.ts:135`
    // `yield* get(sessionID)`), so an unknown session is a 404, not an empty list.
    state.sessions.get(id).await.map_err(session_api_error)?;
    let data = state.sessions.list_inbox(id).await.map_err(session_api_error)?;
    Ok(Json(json!({"data": data})))
}

async fn cancel_inbox(
    State(state): State<AppState>,
    Extension(events): Extension<event_bus::EventBus>,
    Path((id, inbox_id)): Path<(String, String)>,
) -> Result<StatusCode, ApiFailure> {
    let id = parse_session_id(&id)?;
    // Upstream `session.inbox.cancel` (`handlers/session.ts:525-533`) resolves the
    // session (404 when missing) and swallows `InboxConflictError`, so an unknown
    // item is still a 204 no-op.
    state.sessions.get(id).await.map_err(session_api_error)?;
    // Upstream `projectCancelled` (`inbox.ts:365-382`) only emits
    // `InboxCancelled` when the row was actually deleted; a repeat/unknown
    // cancel still returns 204 but publishes nothing.
    let deleted = state.sessions.cancel_inbox(id, inbox_id.clone()).await.map_err(session_api_error)?;
    if deleted {
        let _ = events.publish(event_bus::ServerEvent::InboxCancelled { session: id, inbox_id });
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
struct InboxDeliveryBody { delivery: Delivery }

async fn set_inbox_delivery(
    State(state): State<AppState>,
    Extension(events): Extension<event_bus::EventBus>,
    Path((id, inbox_id)): Path<(String, String)>,
    Json(body): Json<InboxDeliveryBody>,
) -> Result<StatusCode, ApiFailure> {
    let id = parse_session_id(&id)?;
    // Upstream `Session.steerInbox`/`queueInbox` (`session/session.ts:144-155`) are
    // unconditional `publishMutation`s: there is no single-steer rule, so changing
    // delivery is always allowed. `mutatePending` maps a missing row to
    // `InboxConflictError` → 409, and a missing session to 404.
    state.sessions.get(id).await.map_err(session_api_error)?;
    let changed = state.sessions.set_inbox_delivery(id, inbox_id.clone(), body.delivery).await.map_err(session_api_error)?;
    if !changed {
        return Err(ApiFailure::conflict(format!("pending input not found: {inbox_id}")));
    }
    let _ = events.publish(event_bus::ServerEvent::InboxDeliveryChanged { session: id, inbox_id, delivery: body.delivery });
    Ok(StatusCode::NO_CONTENT)
}

fn session_api_error(error: SessionError) -> ApiFailure {
    match error {
        SessionError::NotFound(id) | SessionError::Storage(opencode_rk_sessions::StorageError::SessionNotFound(id)) => ApiFailure::not_found(format!("session not found: {id}")),
        other => ApiFailure::internal(other),
    }
}

/// DIALOG-13: `DELETE /api/session/:sessionID` (`packages/protocol/src/groups/session.ts:236`
/// `session.remove`, success `NoContent`). Mirrors upstream `Session.remove`
/// (`packages/core/src/session.ts:374`): the storage/service delete removes the
/// session and its dependent rows (the schema declares `ON DELETE CASCADE` from
/// every child table to `sessions`, and `PRAGMA foreign_keys=ON` is set per
/// connection), then the `SessionDeleted` event is published on the bus.
/// Unknown ids return 404 (`SessionNotFoundError`).
async fn delete_session(
    State(state): State<AppState>,
    Extension(events): Extension<event_bus::EventBus>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiFailure> {
    let id = parse_session_id(&id)?;
    state.sessions.delete(id).await.map_err(|error| match error {
        SessionError::NotFound(_) => ApiFailure::not_found(format!("session not found: {id}")),
        other => ApiFailure::internal(other),
    })?;
    let _ = events.publish(event_bus::ServerEvent::SessionDeleted(id));
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
struct StageRevertBody {
    #[serde(rename = "messageID")]
    message_id: MessageId,
}

/// Upstream `POST /api/session/:sessionID/revert/stage`
/// (`packages/protocol/src/groups/session.ts:465-480`) resolves the revert
/// boundary in `SessionRevert.stage` (`packages/core/src/session/revert.ts:22-56`)
/// and returns `Session.Revert`. The full algorithm needs `Snapshot.Service`
/// (`revert.ts:32`) to capture, restore and diff files; oc2 has no snapshot
/// service, so this route records the boundary fact (`messageID`) through
/// `Storage::set_session_revert` and returns the updated session, which get()
/// serializes with `revert.messageID`. The optional `files` payload field is
/// accepted by serde's default (unknown fields ignored) but no file changes are
/// applied.
async fn stage_session_revert(
    State(state): State<AppState>,
    Extension(events): Extension<event_bus::EventBus>,
    Path(id): Path<String>,
    Json(body): Json<StageRevertBody>,
) -> Result<Json<Value>, ApiFailure> {
    let id = parse_session_id(&id)?;
    // MSG-009: compute the real facts the TUI revert card paints — the count of
    // user messages from the boundary onward (`index.tsx:1561`) and the file
    // changes from the durable typed tool history in that same range
    // (`index.tsx:1562`, `revert.files`). No snapshot restore is performed, so
    // `snapshot` stays `None` and no filesystem mutation occurs.
    let messages = state
        .sessions
        .messages(id, 500)
        .await
        .map_err(ApiFailure::internal)?;
    let count = revert_user_count(&messages, body.message_id);
    let tools = state
        .sessions
        .display_tool_history(id, 500)
        .await
        .map_err(ApiFailure::internal)?;
    let tool_facts: Vec<RevertToolFact<'_>> = tools
        .iter()
        .map(|tool| RevertToolFact {
            kind: &tool.kind,
            name: &tool.name,
            payload: &tool.payload,
            message_id: tool.message_id,
        })
        .collect();
    let files = revert_files_from_tool_history(&tool_facts, &messages, body.message_id);
    let revert = SessionRevert {
        message_id: body.message_id,
        part_id: None,
        snapshot: None,
        files: (!files.is_empty()).then_some(files),
        count: Some(count),
    };
    state
        .sessions
        .set_revert(id, Some(revert))
        .await
        .map_err(ApiFailure::internal)?;
    // A staged revert changes the effective todo list: upstream derives it as
    // the latest completed `todowrite` input sliced at the boundary
    // (`packages/tui/src/util/todo.ts:32-43`). Recompute from typed tool
    // history and persist it, so the stored list and the `todo.updated`
    // publication both reflect the reverted state.
    let todos = state
        .sessions
        .todos_at_boundary(id)
        .await
        .map_err(ApiFailure::internal)?;
    state
        .sessions
        .replace_todos(id, todos.clone())
        .await
        .map_err(ApiFailure::internal)?;
    let _ = events.publish(event_bus::ServerEvent::TodoUpdated {
        session: id,
        todos,
    });
    let session = state.sessions.get(id).await.map_err(ApiFailure::internal)?;
    Ok(Json(json!({"session":session})))
}

/// Count user-role messages from the revert boundary (inclusive) onward,
/// matching upstream `messagesFromRevert().filter(type === "user").length`
/// (`index.tsx:186-190`, `:1561`). A boundary id absent from the window yields
/// `0` rather than fabricating a count.
fn revert_user_count(messages: &[MessageRecord], boundary: MessageId) -> u32 {
    let Some(index) = messages.iter().position(|message| message.id == boundary) else {
        return 0;
    };
    messages[index..]
        .iter()
        .filter(|message| message.role == MessageRole::User)
        .count()
        .try_into()
        .unwrap_or(u32::MAX)
}

/// One durable typed-tool fact the revert projection needs. Kept local so the
/// server does not name the storage crate's `ToolHistoryItem` (it is only a
/// dev-dependency) while still reading the real persisted fields.
struct RevertToolFact<'a> {
    kind: &'a str,
    name: &'a str,
    payload: &'a str,
    message_id: MessageId,
}

/// Real file changes for the revert card, projected from the durable typed
/// tool history in the boundary range. A `write`/`edit` output is the
/// `opencode.file-edit.v1` envelope (`tools/src/executor.rs:253`) carrying the
/// written `path` and unified `diff`; `apply_patch` `metadata.files` are
/// carried on the call arguments. Only real facts are surfaced: a record with
/// no parseable patch contributes no file row.
fn revert_files_from_tool_history(
    tools: &[RevertToolFact<'_>],
    messages: &[MessageRecord],
    boundary: MessageId,
) -> Vec<FileDiffInfo> {
    let in_range = |message_id: MessageId| {
        messages
            .iter()
            .position(|message| message.id == boundary)
            .is_some_and(|index| messages[index..].iter().any(|message| message.id == message_id))
    };
    let mut files: Vec<FileDiffInfo> = Vec::new();
    let mut seen: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut add = |file: String, patch: String, status: FileDiffStatus| {
        if file.is_empty() || !seen.insert(file.clone()) {
            return;
        }
        let (additions, deletions) = count_diff_lines(&patch);
        files.push(FileDiffInfo { file, patch, additions, deletions, status });
    };
    for tool in tools {
        if !in_range(tool.message_id) {
            continue;
        }
        if tool.kind == "output" {
            let Ok(value) = serde_json::from_str::<Value>(&tool.payload) else {
                continue;
            };
            if value["format"] == "opencode.file-edit.v1" {
                if let (Some(path), Some(diff)) = (value["path"].as_str(), value["diff"].as_str()) {
                    add(path.to_owned(), diff.to_owned(), FileDiffStatus::Modified);
                }
            }
        } else if tool.kind == "call" && tool.name == "apply_patch" {
            let Ok(value) = serde_json::from_str::<Value>(&tool.payload) else {
                continue;
            };
            for entry in value["files"].as_array().into_iter().flatten() {
                let Some(path) = entry["file"].as_str().or_else(|| entry["filePath"].as_str())
                else {
                    continue;
                };
                let status = match entry["type"].as_str() {
                    Some("add") | Some("added") => FileDiffStatus::Added,
                    Some("delete") | Some("deleted") => FileDiffStatus::Deleted,
                    _ => FileDiffStatus::Modified,
                };
                add(
                    path.to_owned(),
                    entry["patch"].as_str().unwrap_or("").to_owned(),
                    status,
                );
            }
        }
    }
    files
}

/// Count `+`/`-` content lines in a unified diff, ignoring the `+++`/`---`
/// file headers, matching `FileDiff.Info.additions/deletions`.
fn count_diff_lines(patch: &str) -> (u32, u32) {
    let mut additions = 0u32;
    let mut deletions = 0u32;
    for line in patch.lines() {
        if line.starts_with("+++") || line.starts_with("---") {
            continue;
        }
        if line.starts_with('+') {
            additions = additions.saturating_add(1);
        } else if line.starts_with('-') {
            deletions = deletions.saturating_add(1);
        }
    }
    (additions, deletions)
}

#[derive(Debug, Deserialize)]
struct ViewSessionBody {
    /// `DateTimeUtcFromMillis` on the wire (`packages/protocol/src/groups/
    /// session.ts:805-815`): the idle transition (epoch millis) the viewer
    /// observed.
    idle: i64,
}

/// Upstream `POST /api/session/:sessionID/view`
/// (`packages/protocol/src/groups/session.ts:805-817`; `Session.view`
/// `packages/core/src/session/session.ts:61-69`) records the idle transition the
/// viewer observed and returns `204 No Content`. The persisted fact is the
/// monotone watermark `time_viewed = max(idle, coalesce(time_viewed, idle))`
/// (`projector.ts:619`); `SessionService::set_viewed` applies that clamp and
/// get() serializes the result as `viewedAt`.
async fn view_session(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ViewSessionBody>,
) -> Result<StatusCode, ApiFailure> {
    let id = parse_session_id(&id)?;
    let idle = Timestamp::from_epoch_millis(body.idle)
        .ok_or_else(|| ApiFailure::bad_request("invalid idle timestamp"))?;
    state
        .sessions
        .set_viewed(id, idle)
        .await
        .map_err(ApiFailure::internal)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
struct MessageListParams {
    limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct HistoryPageParams {
    limit: Option<usize>,
    before: Option<String>,
}

async fn list_messages(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<MessageListParams>,
) -> Result<Json<Value>, ApiFailure> {
    let id = parse_session_id(&id)?;
    let limit = params.limit.unwrap_or(100).clamp(1, 500);
    let messages = state
        .sessions
        .messages(id, limit)
        .await
        .map_err(ApiFailure::internal)?;
    let tools = state
        .sessions
        .display_tool_history(id, limit)
        .await
        .map_err(ApiFailure::internal)?;
    let activities = state
        .sessions
        .assistant_activity(id, limit)
        .await
        .map_err(ApiFailure::internal)?;
    let mut rows = Vec::with_capacity(messages.len());
    for message in &messages {
        let message_id = message.id;
        let mut value = serde_json::to_value(message).map_err(ApiFailure::internal)?;
        let mut parts = Vec::new();
        if message.role == MessageRole::Compaction {
            if let PayloadRef::Inline { text } = &message.body {
                // STATE-002/003: the local marker role carries both compaction
                // and retry markers, discriminated by body `kind`. The two
                // projections are mutually exclusive (compaction requires a
                // `status`, retry requires `kind:"retry"`), so at most one part
                // is emitted per marker row.
                if let Some(part) = compaction_wire_part(text) {
                    parts.push(part);
                }
                if let Some(part) = retry_wire_part(text) {
                    parts.push(part);
                }
            }
        }
        for tool in tools.iter().filter(|tool| tool.message_id == message_id) {
            if tool.kind == "call" {
                // Match the live event projection: write content remains in
                // typed storage for provider replay, never public transcript parts.
                let arguments = if tool.name == "write" {
                    json!({})
                } else {
                    serde_json::from_str::<Value>(&tool.payload).unwrap_or_else(|_| json!({}))
                };
                parts.push(json!({"type":"tool_call","call_id":tool.call_id,"name":tool.name,
                    "arguments":arguments,
                    "status":if tools.iter().any(|output|output.kind=="output" && output.call_id==tool.call_id && output.round_id==tool.round_id){"completed"}else{"pending"}}));
            } else if tool.kind == "output" {
                let envelope = serde_json::from_str::<Value>(&tool.payload)
                    .ok()
                    .filter(|value| value["format"] == "opencode.tool-result.v1");
                let output = envelope
                    .as_ref()
                    .and_then(|value| value["output"].as_str())
                    .unwrap_or(&tool.payload);
                let success = envelope
                    .as_ref()
                    .and_then(|value| value["success"].as_bool());
                parts.push(json!({"type":"tool_output","call_id":tool.call_id,"name":tool.name,"output":output,
                    "success":success,"is_error":success.map(|success|!success),
                    "error":if success==Some(false){Some(output)}else{None}}));
            }
        }
        // Assistant activity is already durable and bounded independently of the display body.
        for activity in &activities {
            if activity.message_id == message_id {
                value["reasoning_summary"] = json!(activity.reasoning_summary);
            }
        }
        if !parts.is_empty() {
            value["parts"] = json!(parts);
        }
        rows.push(value);
    }
    attach_execution(&state.sessions, &messages, &mut rows).await?;
    Ok(Json(json!({"messages":rows})))
}

/// Extract the real compaction summary from a provider's canonical compact
/// window: the assistant `output_text` the `response.compaction` carries. This
/// is provider output, never a fabricated placeholder. Ordered and bounded so
/// a hostile/oversized window cannot smuggle unbounded text into the transcript
/// (payload validation still applies on append).
#[must_use]
fn compaction_summary_text(output: &[Value]) -> Option<String> {
    const MAX_SUMMARY_CHARS: usize = 8_192;
    let mut text = String::new();
    for item in output {
        if item.get("type").and_then(Value::as_str) != Some("message")
            || item.get("role").and_then(Value::as_str) != Some("assistant")
        {
            continue;
        }
        for content in item.get("content").and_then(Value::as_array).into_iter().flatten() {
            if content.get("type").and_then(Value::as_str) != Some("output_text") {
                continue;
            }
            if let Some(chunk) = content.get("text").and_then(Value::as_str) {
                let room = MAX_SUMMARY_CHARS.saturating_sub(text.chars().count());
                if room == 0 {
                    break;
                }
                text.extend(chunk.chars().take(room));
            }
        }
    }
    (!text.trim().is_empty()).then_some(text)
}

/// STATE-002 live producer: build the typed compaction transcript `parts`
/// entry for one status transition (`queued`/`running`/`completed`/`failed`/
/// `cancelled`). This is the server-side producer the CLI projection and
/// painter consume; it never fabricates facts — `summary` is the (possibly
/// partial) compaction summary only when the producer has one, `cancelled`
/// marks an aborted failure, and `usage` is the compaction REQUEST's own totals
/// (never the resulting context size, `index.tsx:2182-2190`).
#[must_use]
fn compaction_live_part(
    status: &str,
    summary: Option<&str>,
    provider_native: bool,
    cancelled: bool,
    usage: Option<&Value>,
) -> Value {
    // Upstream `CompactionMessage` (`index.tsx:2182-2190`) shows the compaction
    // request's own usage, never the resulting context size. The provider's
    // reported totals are already inclusive (`auto_compaction.rs:102`: input is
    // inclusive of cached; output is inclusive of reasoning), so `input`/
    // `output` are the authoritative measured totals. Both the wire form
    // (`input_tokens`/`output_tokens`) and the already-reduced form are read.
    let usage = usage.and_then(|usage| {
        let input = usage
            .get("input_tokens")
            .or_else(|| usage.get("input"))
            .and_then(Value::as_u64);
        let output = usage
            .get("output_tokens")
            .or_else(|| usage.get("output"))
            .and_then(Value::as_u64);
        (input.is_some() || output.is_some()).then(|| {
            json!({"input": input.unwrap_or(0), "output": output.unwrap_or(0)})
        })
    });
    json!({
        "type": "compaction",
        "status": status,
        "providerNative": provider_native,
        "reason": summary.unwrap_or(""),
        "cancelled": cancelled,
        "usage": usage,
    })
}

/// STATE-003 durable retry marker body. `deadline_unix_ms` is a REAL absolute
/// Unix-millisecond deadline supplied by the caller (a provider/failover retry
/// fact); the server never invents one. When there is no genuine deadline the
/// body omits `at_ms`, and [`retry_wire_part`] accordingly publishes no part so
/// an ordinary error line is never suppressed by a fabricated countdown
/// (`native_progress.rs:318-328`).
#[must_use]
fn retry_marker_body(attempt: u64, message: &str, deadline_unix_ms: Option<u64>) -> String {
    let mut body = serde_json::Map::new();
    body.insert("kind".into(), json!("retry"));
    body.insert("attempt".into(), json!(attempt));
    body.insert("message".into(), json!(message));
    if let Some(at_ms) = deadline_unix_ms {
        body.insert("at_ms".into(), json!(at_ms));
    }
    Value::Object(body).to_string()
}

/// Bound and flatten untrusted retry text before it reaches any `/messages`
/// consumer. The CLI repeats this sanitisation on ingestion, but hardening the
/// server boundary means a raw control sequence can never be published in the
/// typed part to begin with.
#[must_use]
fn sanitize_retry_message(raw: &str) -> String {
    const MAX_RETRY_MESSAGE_CHARS: usize = 200;
    let flat: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    flat.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_RETRY_MESSAGE_CHARS)
        .collect()
}

/// STATE-003 live producer: parse a durable retry marker body into the typed
/// `message.retry` transcript part the CLI footer consumes. Returns `None` for
/// a non-retry marker or a marker with no genuine deadline — publishing a
/// fabricated `now + n` would suppress the real error/free-limit line. The
/// Unix-ms `at_ms` is translated to the footer's clock domain by the CLI when
/// it ingests the part (`tui_entry::retry_deadline_elapsed`).
#[must_use]
fn retry_wire_part(body: &str) -> Option<Value> {
    let parsed: Value = serde_json::from_str(body).ok()?;
    if parsed.get("kind").and_then(Value::as_str) != Some("retry") {
        return None;
    }
    let at_ms = parsed.get("at_ms").and_then(Value::as_u64)?;
    if at_ms == 0 {
        return None;
    }
    let attempt = parsed.get("attempt").and_then(Value::as_u64).unwrap_or(1);
    let message = parsed.get("message").and_then(Value::as_str).unwrap_or("");
    Some(json!({
        "type": "retry",
        "attempt": attempt,
        "message": sanitize_retry_message(message),
        "at_ms": at_ms,
    }))
}

/// Provider codes that represent a genuine transient retry, never an ordinary
/// error. Only these may own a live retry countdown; an ordinary/free-limit
/// error must keep its real error line (`native_progress.rs:318-328`).
#[must_use]
fn retryable_stream_code(code: &str) -> bool {
    matches!(code, "rate_limited" | "service_unavailable" | "timeout")
}

/// Current wall-clock instant in Unix milliseconds (fails closed to 0).
#[must_use]
fn unix_now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
}

/// Read one numeric retry token (`key=<digits>` or `key:<digits>`) from an
/// untrusted error message. Bounded and allocation-light; a missing/invalid
/// token yields `None`, never a guessed value.
fn retry_time_token(message: &str, key: &str) -> Option<u64> {
    let mut offset = 0usize;
    loop {
        let tail = message.get(offset..)?;
        let Some(relative) = tail.find(key) else { break };
        let after_key = offset + relative + key.len();
        let after = message.get(after_key..)?;
        let trimmed = after.trim_start_matches(|c: char| c == '=' || c == ':' || c.is_whitespace());
        let digit_count = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
        let digits = &trimmed[..digit_count];
        // Reject a digit run that is part of a longer token (e.g. `9_000`
        // must not be read as `9`), and a missing/zero value.
        let continues = trimmed[digit_count..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        if !continues {
            if let Ok(value) = digits.parse::<u64>() {
                if value != 0 {
                    return Some(value);
                }
            }
        }
        offset = after_key;
        if offset >= message.len() {
            break;
        }
    }
    None
}

/// Extract a GENUINE retry deadline carried by a retryable provider error.
/// Upstream/failover code surfaces the deadline it actually observed as either
/// an absolute `retry_at_ms=<unix-ms>` token or an HTTP `Retry-After`-style
/// relative `retry_after_ms=<ms>` token. A relative delay is anchored to the
/// observation time supplied by the caller — it is a real schedule, not an
/// invented countdown. A bare error carries neither token and yields `None`,
/// so no `message.retry` part is published and the real error line stays
/// visible (`native_progress.rs:318-328`).
#[must_use]
fn retry_deadline_from_error(message: &str, now_unix_ms: u64) -> Option<u64> {
    retry_time_token(message, "retry_at_ms")
        .or_else(|| retry_time_token(message, "retry_at"))
        .or_else(|| {
            retry_time_token(message, "retry_after_ms")
                .and_then(|delay| now_unix_ms.checked_add(delay))
        })
        .filter(|deadline| *deadline != 0)
}

/// STATE-003 real producer: append a durable retry marker and publish its
/// `MessageStored` event so `/messages` serialization emits a `message.retry`
/// part and live subscribers are notified. No deadline is fabricated: the
/// caller must supply the genuine Unix-ms deadline it observed.
async fn append_retry_message(
    state: &AppState,
    events: &event_bus::EventBus,
    id: SessionId,
    attempt: u64,
    message: &str,
    deadline_unix_ms: u64,
) -> Result<(), ApiFailure> {
    let body = retry_marker_body(attempt, message, Some(deadline_unix_ms));
    let record = state
        .sessions
        .append_text(id, MessageRole::Compaction, body)
        .await
        .map_err(ApiFailure::internal)?;
    let _ = events.publish(event_bus::ServerEvent::MessageStored {
        session: id,
        message_id: record.id,
    });
    Ok(())
}

/// STATE-003 real producer endpoint. An authorized caller records a GENUINE
/// retry deadline it observed; the server never computes or invents one. This
/// is the production call site that makes `message.retry` parts reachable
/// through `/messages` and the live event stream; with no recording, no retry
/// part exists and the ordinary error/free-limit line stays visible.
#[derive(Debug, Deserialize)]
struct RetryDeadlineBody {
    attempt: u64,
    message: String,
    /// Absolute Unix-millisecond deadline from the caller. Never synthesised.
    at_ms: u64,
}

async fn record_retry_deadline(
    State(state): State<AppState>,
    Path(raw_id): Path<String>,
    Extension(events): Extension<event_bus::EventBus>,
    Json(body): Json<RetryDeadlineBody>,
) -> Result<Json<Value>, ApiFailure> {
    let id = parse_session_id(&raw_id)?;
    state.sessions.get(id).await.map_err(|error| {
        if error.to_string().contains("session not found") {
            ApiFailure::not_found(error.to_string())
        } else {
            ApiFailure::internal(error)
        }
    })?;
    // Bound the untrusted message; a zero deadline is not a real instant.
    if body.message.is_empty() || body.message.len() > 512 {
        return Err(ApiFailure::bad_request("retry message must be 1..512 bytes"));
    }
    if body.at_ms == 0 {
        return Err(ApiFailure::bad_request("retry deadline must be a real timestamp"));
    }
    append_retry_message(&state, &events, id, body.attempt, &body.message, body.at_ms).await?;
    Ok(Json(json!({"recorded": true})))
}

/// Parse a durable compaction marker body into a public transcript `parts`
/// entry. Returns `None` for non-compaction or unparseable bodies so callers
/// omit (never fake) the row. Pure: no DB or state access.
#[must_use]
fn compaction_wire_part(body: &str) -> Option<Value> {
    let parsed: Value = serde_json::from_str(body).ok()?;
    let status = parsed.get("status").and_then(Value::as_str)?;
    Some(compaction_live_part(
        status,
        parsed.get("summary").and_then(Value::as_str),
        parsed.get("providerNative").and_then(Value::as_bool).unwrap_or(false),
        parsed.get("cancelled").and_then(Value::as_bool).unwrap_or(false),
        parsed.get("usage"),
    ))
}

#[cfg(test)]
mod compaction_wire_part_tests {
    use super::*;

    #[test]
    fn parses_durable_body_into_parts_entry() {
        let part = compaction_wire_part(
            r#"{"status":"completed","summary":"kept the last turns","providerNative":true,"usage":{"input_tokens":120,"output_tokens":30}}"#,
        )
        .expect("valid compaction body");
        assert_eq!(part["type"], "compaction");
        assert_eq!(part["status"], "completed");
        assert_eq!(part["providerNative"], true);
        assert_eq!(part["reason"], "kept the last turns");
        assert_eq!(part["usage"]["input"], 120);
        assert_eq!(part["usage"]["output"], 30);
    }

    #[test]
    fn omits_unparseable_and_missing_status() {
        assert!(compaction_wire_part("not json").is_none());
        assert!(compaction_wire_part(r#"{"providerNative":true}"#).is_none());
    }

    #[test]
    fn missing_facts_default_but_never_fabricate() {
        let part = compaction_wire_part(r#"{"status":"completed"}"#).expect("valid body");
        assert_eq!(part["providerNative"], false);
        assert_eq!(part["reason"], "");
        // No usage => no usage object, never a fabricated zero pair.
        assert!(part["usage"].is_null());
    }

    #[test]
    fn running_status_keeps_usage_but_render_gates_it() {
        // The wire part carries the measured tokens; the *renderer* is what
        // suppresses usage while running (`index.tsx:2182`).
        let part = compaction_wire_part(
            r#"{"status":"running","usage":{"input_tokens":5,"output_tokens":0}}"#,
        )
        .expect("valid body");
        assert_eq!(part["status"], "running");
        assert_eq!(part["usage"]["input"], 5);
    }
}

#[cfg(test)]
mod compaction_live_part_tests {
    use super::*;

    #[test]
    fn compaction_part_live_statuses_carry_partial_summary_and_cancelled() {
        // STATE-002 live producer: every status the route can publish is a
        // typed part carrying the producer's own (possibly partial) summary,
        // cancellation flag and request usage. Nothing is fabricated: absent
        // summary/usage stay empty/null rather than invented zeros.
        for status in ["queued", "running", "completed", "failed", "cancelled"] {
            let part = compaction_live_part(
                status,
                Some("partial summary"),
                true,
                status == "cancelled",
                Some(&json!({"input_tokens": 5, "output_tokens": 2})),
            );
            assert_eq!(part["type"], "compaction");
            assert_eq!(part["status"], status);
            assert_eq!(part["reason"], "partial summary");
            assert_eq!(part["providerNative"], true);
            assert_eq!(part["cancelled"], status == "cancelled");
            assert_eq!(part["usage"]["input"], 5);
            assert_eq!(part["usage"]["output"], 2);
        }
        let bare = compaction_live_part("queued", None, false, false, None);
        assert_eq!(bare["reason"], "");
        assert!(bare["usage"].is_null());
        assert_eq!(bare["cancelled"], false);
    }

    #[test]
    fn compaction_part_cancelled_survives_durable_round_trip() {
        // The producer records cancellation in the durable body; the wire
        // projection must carry it through to `ChatPart::Compaction.cancelled`.
        let body = json!({
            "status": "cancelled",
            "summary": "",
            "providerNative": false,
            "cancelled": true,
            "usage": null,
        })
        .to_string();
        let part = compaction_wire_part(&body).expect("valid cancelled body");
        assert_eq!(part["status"], "cancelled");
        assert_eq!(part["cancelled"], true);
    }

    #[test]
    fn compaction_part_summary_comes_from_real_provider_output() {
        // STATE-002: the completed marker carries the provider's real summary,
        // extracted from the canonical window's assistant output_text — never a
        // fabricated placeholder. Non-message items and empty text are ignored.
        let output = json!([
            {"type":"compaction","id":"c1","encrypted_content":"opaque"},
            {"type":"message","role":"assistant","content":[
                {"type":"output_text","text":"Objective: keep the build green."},
                {"type":"output_text","text":" Work State: done."}
            ]},
            {"type":"message","role":"user","content":[{"type":"input_text","text":"ignore me"}]}
        ]);
        let summary = compaction_summary_text(output.as_array().expect("array"))
            .expect("real summary");
        assert_eq!(summary, "Objective: keep the build green. Work State: done.");
        assert!(compaction_summary_text(&[]).is_none());
        assert!(compaction_summary_text(&[json!({"type":"compaction"})]).is_none());
    }

    #[test]
    fn compaction_part_aborted_statuses_never_invent_a_summary() {
        // STATE-002 truthfulness: queued/running/failed/cancelled have no
        // provider summary (nor request usage) yet. The live producer carries
        // an empty reason and null usage rather than fabricating one; only a
        // completed compaction supplies the real assistant output_text.
        for status in ["queued", "running", "failed", "cancelled"] {
            let part = compaction_live_part(status, None, true, status == "cancelled", None);
            assert_eq!(part["status"], status);
            assert_eq!(part["reason"], "");
            assert!(part["usage"].is_null());
            assert_eq!(part["cancelled"], status == "cancelled");
        }
    }
}

#[cfg(test)]
mod retry_producer_tests {
    use super::*;

    #[test]
    fn retry_part_requires_a_real_deadline() {
        // STATE-003: no deadline -> no part. A fabricated countdown would
        // suppress the real error/free-limit line in the TUI footer.
        assert!(retry_wire_part(&retry_marker_body(2, "boom", None)).is_none());
        let part = retry_wire_part(&retry_marker_body(3, "boom", Some(10_000)))
            .expect("real deadline");
        assert_eq!(part["type"], "retry");
        assert_eq!(part["at_ms"], 10_000);
        assert_eq!(part["attempt"], 3);
        assert_eq!(part["message"], "boom");
    }

    #[test]
    fn retry_marker_round_trips_through_the_wire_projection() {
        // The durable producer body must project to the exact typed part the
        // CLI scans out of `/messages` — this is the production wiring, not a
        // hand-crafted JSON fixture.
        let body = retry_marker_body(4, "rate limited", Some(1_700_000_000_123));
        let part = retry_wire_part(&body).expect("produced retry marker");
        assert_eq!(part["type"], "retry");
        assert_eq!(part["at_ms"], 1_700_000_000_123u64);
        assert_eq!(part["attempt"], 4);
        assert_eq!(part["message"], "rate limited");
        // A compaction marker is never mistaken for a retry part and vice versa.
        assert!(retry_wire_part(r#"{"status":"completed"}"#).is_none());
        assert!(compaction_wire_part(&body).is_none());
    }

    #[test]
    fn retry_deadline_comes_only_from_a_real_token() {
        // STATE-003: a bare retryable error never yields a deadline — publishing
        // one would suppress the real error/free-limit line. Only genuine
        // absolute or Retry-After-relative deadlines are honoured.
        assert_eq!(retry_deadline_from_error("rate limited", 1_000), None);
        assert_eq!(retry_deadline_from_error("retry_at_ms=0", 1_000), None);
        assert_eq!(
            retry_deadline_from_error("rate limited retry_at_ms=9_000", 1_000),
            None,
            "underscores are not digits; only real numeric tokens count"
        );
        assert_eq!(
            retry_deadline_from_error("rate limited retry_at_ms=9000", 1_000),
            Some(9_000)
        );
        assert_eq!(
            retry_deadline_from_error("rate limited retry_at: 8000", 1_000),
            Some(8_000)
        );
        let relative = retry_deadline_from_error("retry_after_ms=5000", 1_000);
        assert_eq!(relative, Some(6_000));
        assert!(retryable_stream_code("rate_limited"));
        assert!(retryable_stream_code("service_unavailable"));
        assert!(retryable_stream_code("timeout"));
        assert!(!retryable_stream_code("bad_request"));
        assert!(!retryable_stream_code("provider.error"));
    }

    #[test]
    fn retry_message_is_sanitized_at_the_server_boundary() {
        // Untrusted retry text is flattened and bounded before it reaches ANY
        // /messages consumer, not just the CLI footer.
        let part = retry_wire_part(&retry_marker_body(
            2,
            "\u{1b}[31mred\u{1b}[0m\nnext\u{7}bell",
            Some(10_000),
        ))
        .expect("real deadline");
        let message = part["message"].as_str().expect("message");
        assert!(!message.contains('\u{1b}'), "{message:?}");
        assert!(!message.contains('\n'), "{message:?}");
        assert!(!message.contains('\u{7}'), "{message:?}");
        assert!(message.contains("red") && message.contains("next"), "{message:?}");
        let long = retry_marker_body(1, &"x".repeat(5_000), Some(10_000));
        assert!(retry_wire_part(&long).expect("deadline")["message"]
            .as_str()
            .expect("message")
            .len()
            <= 200);
    }

    /// STATE-003 end-to-end producer contract: the genuine absolute deadline a
    /// retryable provider failure actually carries must flow, unchanged, from
    /// `retry_deadline_from_error` through the durable marker body *this server
    /// writes* to the typed `message.retry` part the live CLI footer consumes.
    /// An ordinary failure (no real token) must produce no part at all so the
    /// real error line is never hidden by a fabricated countdown.
    #[test]
    fn genuine_provider_deadline_flows_end_to_end_to_the_retry_wire_part() {
        let now = 1_000u64;
        let deadline = retry_deadline_from_error("rate limited retry_at_ms=20000", now)
            .expect("a genuine absolute deadline on the error");
        assert_eq!(deadline, 20_000);

        let body = retry_marker_body(2, "rate limited", Some(deadline));
        let part = retry_wire_part(&body).expect("real deadline publishes a part");
        assert_eq!(part["type"], "retry");
        assert_eq!(part["at_ms"], 20_000, "deadline is never rewritten");
        assert_eq!(part["attempt"], 2);
        assert_eq!(part["message"], "rate limited");

        // No genuine token => no deadline => no marker part => no fabricated
        // countdown that could suppress the real error line.
        assert_eq!(retry_deadline_from_error("boom", now), None);
        assert!(retry_wire_part(&retry_marker_body(2, "boom", None)).is_none());
    }
}

/// STATE-002 wiring: the real producer (`append_compaction_message`, called by
/// every `compact_session` transition) must durably append each typed status
/// and publish a `MessageStored` event.
#[cfg(test)]
mod compaction_live_producer_wiring_tests {
    use super::*;

    fn part_for<'a>(parts: &'a [Value], status: &str) -> &'a Value {
        parts
            .iter()
            .find(|part| part["status"] == status)
            .unwrap_or_else(|| panic!("missing compaction status {status}"))
    }

    #[tokio::test]
    async fn compaction_part_append_publishes_every_typed_status() {
        let directory = tempfile::tempdir().expect("temporary server fixture");
        let sessions = SessionService::new(Arc::new(
            opencode_rk_storage::Storage::open_in_memory(directory.path().join("blobs"))
                .expect("storage fixture"),
        ));
        let state = AppState {
            sessions: sessions.clone(),
            catalog: Arc::new(Catalog::default()),
        };
        let events = app_runtime::event_bus();
        let mut subscription = events.subscribe(None);
        let session = sessions.create("compaction producer").await.unwrap();

        for (status, summary) in [
            ("queued", None),
            ("running", Some("partial")),
            ("completed", Some("done")),
            ("failed", None),
            ("cancelled", None),
        ] {
            append_compaction_message(&state, &events, session.id, status, summary, true, None)
                .await
                .expect("compaction marker");
            let published = subscription.try_recv().expect("MessageStored event");
            assert!(
                matches!(published, event_bus::ServerEvent::MessageStored { session: id, .. } if id == session.id),
                "each transition publishes its durable identity: {published:?}"
            );
        }

        let parts: Vec<Value> = sessions
            .messages(session.id, 100)
            .await
            .unwrap()
            .into_iter()
            .filter(|message| message.role == MessageRole::Compaction)
            .filter_map(|message| match &message.body {
                PayloadRef::Inline { text } => compaction_wire_part(text),
                _ => None,
            })
            .collect();
        assert_eq!(parts.len(), 5, "all five statuses are durably typed");
        assert_eq!(part_for(&parts, "running")["reason"], "partial");
        assert_eq!(part_for(&parts, "completed")["reason"], "done");
        assert_eq!(part_for(&parts, "cancelled")["cancelled"], true);
        assert_eq!(part_for(&parts, "queued")["cancelled"], false);
        assert_eq!(part_for(&parts, "queued")["status"], "queued");
    }

    /// STATE-002: the producer's own (possibly partial) summary and the
    /// compaction request's measured usage must survive the durable marker ->
    /// wire part round trip unchanged. A wire drift (e.g. dropping `summary`
    /// or emitting fabricated zero tokens) breaks the CLI projection, so this
    /// locks the contract at the real producer seam.
    #[tokio::test]
    async fn compaction_part_live_usage_and_partial_summary_round_trip() {
        let directory = tempfile::tempdir().expect("temporary server fixture");
        let sessions = SessionService::new(Arc::new(
            opencode_rk_storage::Storage::open_in_memory(directory.path().join("blobs"))
                .expect("storage fixture"),
        ));
        let state = AppState {
            sessions: sessions.clone(),
            catalog: Arc::new(Catalog::default()),
        };
        let events = app_runtime::event_bus();
        let session = sessions.create("compaction usage round trip").await.unwrap();

        let usage = json!({"input_tokens": 420, "output_tokens": 17});
        append_compaction_message(
            &state,
            &events,
            session.id,
            "completed",
            Some("partial summary"),
            true,
            Some(usage),
        )
        .await
        .expect("compaction marker");

        let part = sessions
            .messages(session.id, 10)
            .await
            .unwrap()
            .into_iter()
            .filter(|message| message.role == MessageRole::Compaction)
            .filter_map(|message| match &message.body {
                PayloadRef::Inline { text } => compaction_wire_part(text),
                _ => None,
            })
            .next()
            .expect("typed compaction part");
        assert_eq!(part["status"], "completed");
        assert_eq!(part["reason"], "partial summary");
        assert_eq!(part["providerNative"], true);
        assert_eq!(part["cancelled"], false);
        assert_eq!(part["usage"]["input"], 420);
        assert_eq!(part["usage"]["output"], 17);
    }
}

/// STATE-003 wiring: POST the real production endpoint, then assert the
/// `message.retry` part appears in `/messages` with the caller's genuine
/// deadline. This drives the full producer chain (route -> durable append ->
/// `MessageStored` -> `/messages` serialization), not a pure helper.
#[cfg(test)]
mod retry_endpoint_wiring_tests {
    use super::*;
    use axum::{body::to_bytes, http::Request};
    use tower::ServiceExt;

    async fn json_body(response: axum::response::Response) -> Value {
        let bytes = to_bytes(response.into_body(), 128 * 1024)
            .await
            .expect("bounded response body");
        serde_json::from_slice(&bytes).expect("json response")
    }

    fn fixture_app(dir: &std::path::Path) -> axum::Router {
        let storage = opencode_rk_storage::Storage::open_in_memory(dir.join("blobs"))
            .expect("storage fixture");
        router(AppState {
            sessions: SessionService::new(Arc::new(storage)),
            catalog: Arc::new(Catalog::default()),
        })
    }

    async fn create_session(app: &axum::Router) -> String {
        let created = json_body(
            app.clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/sessions")
                        .header("content-type", "application/json")
                        .body(Body::from(json!({"title":"retry wiring"}).to_string()))
                        .unwrap(),
                )
                .await
                .unwrap(),
        )
        .await;
        created["session"]["id"].as_str().expect("session id").to_owned()
    }

    #[tokio::test]
    async fn retry_deadline_endpoint_publishes_a_real_message_retry_part() {
        let dir = tempfile::tempdir().expect("temporary server fixture");
        let app = fixture_app(dir.path());
        let session_id = create_session(&app).await;

        let deadline = 1_700_000_123_456u64;
        let recorded = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/sessions/{session_id}/retry-deadline"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"attempt":2,"message":"rate limited","at_ms":deadline}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(recorded.status(), StatusCode::OK);
        assert_eq!(json_body(recorded).await["recorded"], true);

        let messages = json_body(
            app.clone()
                .oneshot(
                    Request::builder()
                        .uri(format!("/api/sessions/{session_id}/messages?limit=50"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap(),
        )
        .await;
        let rows = messages["messages"].as_array().expect("messages array");
        let retry_part = rows
            .iter()
            .flat_map(|row| row["parts"].as_array().into_iter().flatten())
            .find(|part| part["type"] == "retry")
            .expect("message.retry part published to /messages");
        assert_eq!(retry_part["at_ms"], deadline);
        assert_eq!(retry_part["attempt"], 2);
        assert_eq!(retry_part["message"], "rate limited");
    }

    #[tokio::test]
    async fn retry_deadline_endpoint_rejects_a_fabricated_zero_deadline() {
        let dir = tempfile::tempdir().expect("temporary server fixture");
        let app = fixture_app(dir.path());
        let session_id = create_session(&app).await;
        let rejected = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/sessions/{session_id}/retry-deadline"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"attempt":1,"message":"boom","at_ms":0}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(rejected.status(), StatusCode::BAD_REQUEST);
    }

    /// The live CLI footer scans `/history` (`raw_history`), not `/messages`,
    /// for a `message.retry` part. Lock that exact consumption path: a real
    /// recorded deadline must reach `/history` too, otherwise the countdown
    /// could never be observed in the running TUI even though `/messages`
    /// carries it. No deadline is fabricated here — the caller supplies the
    /// genuine `at_ms`.
    #[tokio::test]
    async fn retry_deadline_endpoint_publishes_a_real_part_to_history() {
        let dir = tempfile::tempdir().expect("temporary server fixture");
        let app = fixture_app(dir.path());
        let session_id = create_session(&app).await;

        let deadline = 1_700_000_222_333u64;
        let recorded = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/sessions/{session_id}/retry-deadline"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"attempt":4,"message":"rate limited","at_ms":deadline}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(recorded.status(), StatusCode::OK);

        let history = json_body(
            app.oneshot(
                Request::builder()
                    .uri(format!("/api/sessions/{session_id}/history?limit=50"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
        )
        .await;
        let rows = history["messages"].as_array().expect("messages array");
        let retry_part = rows
            .iter()
            .flat_map(|row| row["parts"].as_array().into_iter().flatten())
            .find(|part| part["type"] == "retry")
            .expect("message.retry part published to /history");
        assert_eq!(retry_part["at_ms"], deadline);
        assert_eq!(retry_part["attempt"], 4);
        assert_eq!(retry_part["message"], "rate limited");
    }
}

async fn list_history_page(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<HistoryPageParams>,
    Extension(children): Extension<task_children::Children>,
) -> Result<Json<Value>, ApiFailure> {
    let id = parse_session_id(&id)?;
    let before = params.before.as_deref().map(parse_message_id).transpose()?;
    let (messages, next_before) = state
        .sessions
        .history_page(id, before, params.limit.unwrap_or(50).clamp(1, 100))
        .await
        .map_err(|error| match error {
            SessionError::HistoryCursorNotFound(_) | SessionError::NotFound(_) => {
                ApiFailure::not_found(error.to_string())
            }
            other => ApiFailure::internal(other),
        })?;
    // Raw history records carry no typed parts, so a client that reloads a
    // transcript cannot tell whether this parent ever delegated. The count of
    // children registered in this daemon lifetime is the same fact the
    // `/children` route reports, surfaced here so the footer count needs no
    // extra startup route.
    let mut rows = messages
        .iter()
        .map(|message| {
            let mut value = serde_json::to_value(message).map_err(ApiFailure::internal)?;
            // STATE-002/003: the CLI transcript reads `/history`, so both
            // durable marker kinds (compaction and retry) surface their typed
            // part here too (the same shape `/messages` emits). `role`
            // serializes as `"compaction"`.
            if message.role == MessageRole::Compaction {
                if let PayloadRef::Inline { text } = &message.body {
                    let mut marker_parts = Vec::new();
                    if let Some(part) = compaction_wire_part(text) {
                        marker_parts.push(part);
                    }
                    if let Some(part) = retry_wire_part(text) {
                        marker_parts.push(part);
                    }
                    if !marker_parts.is_empty() {
                        value["parts"] = json!(marker_parts);
                    }
                }
            }
            Ok(value)
        })
        .collect::<Result<Vec<_>, _>>()?;
    attach_execution(&state.sessions, &messages, &mut rows).await?;
    Ok(Json(json!({
        "messages": rows,
        "next_before": next_before,
        "children": children.count(id),
    })))
}

async fn list_assistant_activity(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<MessageListParams>,
) -> Result<Json<Value>, ApiFailure> {
    let id = parse_session_id(&id)?;
    state.sessions.get(id).await.map_err(ApiFailure::internal)?;
    let activity = state
        .sessions
        .assistant_activity(id, params.limit.unwrap_or(100).clamp(1, 500))
        .await
        .map_err(ApiFailure::internal)?;
    Ok(Json(json!({"activity": activity})))
}

#[derive(Debug, Deserialize)]
struct AppendMessageBody {
    text: String,
}

async fn append_message(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Extension(events): Extension<event_bus::EventBus>,
    Json(body): Json<AppendMessageBody>,
) -> Result<(StatusCode, Json<Value>), ApiFailure> {
    let id = parse_session_id(&id)?;
    let message = state
        .sessions
        .append_text(id, MessageRole::User, body.text)
        .await
        .map_err(ApiFailure::internal)?;
    // Publish ONLY after the durable append succeeded: the payload carries the
    // actual persisted `MessageRecord.id` (UUID), so consumers can fetch
    // history by identity. A failed append publishes nothing.
    let _ = events.publish(event_bus::ServerEvent::MessageStored {
        session: id,
        message_id: message.id,
    });
    Ok((StatusCode::CREATED, Json(json!({"message":message}))))
}

#[derive(Debug, Deserialize)]
struct UploadAttachmentParams {
    name: String,
}

async fn upload_draft_attachment(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<UploadAttachmentParams>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<(StatusCode, Json<Value>), ApiFailure> {
    let id = parse_session_id(&id)?;
    if body.is_empty() || body.len() > MAX_DRAFT_ATTACHMENT_BYTES {
        return Err(ApiFailure::unprocessable(
            "attachment exceeds the supported size bound",
        ));
    }
    let mime = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("application/octet-stream")
        .to_owned();
    let attachment = state
        .sessions
        .create_draft_attachment(id, params.name, mime, body.to_vec())
        .await
        .map_err(attachment_failure)?;
    Ok((StatusCode::CREATED, Json(json!({"attachment":attachment}))))
}

async fn list_draft_attachments(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiFailure> {
    let id = parse_session_id(&id)?;
    match state.sessions.draft_attachments(id).await {
        Ok(attachments) => Ok(Json(json!({
            "attachments":attachments,
            "available":true,
        }))),
        Err(SessionError::DraftAttachmentUnavailable) => Ok(Json(json!({
            "attachments":[],
            "available":false,
            "reason":"draft attachments are unavailable for this format-2 branch session until blob stores are unified",
        }))),
        Err(error) => Err(attachment_failure(error)),
    }
}

async fn delete_draft_attachment(
    State(state): State<AppState>,
    Path((id, attachment_id)): Path<(String, String)>,
) -> Result<StatusCode, ApiFailure> {
    let id = parse_session_id(&id)?;
    let attachment_id = parse_attachment_id(&attachment_id)?;
    state
        .sessions
        .delete_draft_attachment(id, attachment_id)
        .await
        .map_err(attachment_failure)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
struct CreateArtifactBody {
    kind: ArtifactKind,
    title: String,
    language: Option<String>,
    content: String,
}

#[derive(Debug, Deserialize)]
struct AppendArtifactVersionBody {
    content: String,
}

async fn list_artifacts(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiFailure> {
    let id = parse_session_id(&id)?;
    let artifacts = state
        .sessions
        .artifacts(id, 32)
        .await
        .map_err(artifact_failure)?;
    Ok(Json(json!({
        "available": true,
        "artifacts": artifacts,
        "run_available": false,
        "apply_available": false,
    })))
}

async fn create_artifact(
    State(state): State<AppState>,
    Path((id, message_id)): Path<(String, String)>,
    Json(body): Json<CreateArtifactBody>,
) -> Result<(StatusCode, Json<Value>), ApiFailure> {
    let id = parse_session_id(&id)?;
    let message_id = parse_message_id(&message_id)?;
    let artifact = state
        .sessions
        .create_artifact(
            id,
            message_id,
            body.kind,
            body.title,
            body.language,
            body.content,
        )
        .await
        .map_err(artifact_failure)?;
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "artifact": artifact,
            "run_available": false,
            "apply_available": false,
        })),
    ))
}

async fn get_artifact(
    State(state): State<AppState>,
    Path((id, artifact_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiFailure> {
    let id = parse_session_id(&id)?;
    let artifact_id = parse_artifact_id(&artifact_id)?;
    let artifact = state
        .sessions
        .artifact(id, artifact_id)
        .await
        .map_err(artifact_failure)?;
    Ok(Json(json!({
        "artifact": artifact,
        "run_available": false,
        "apply_available": false,
    })))
}

async fn append_artifact_version(
    State(state): State<AppState>,
    Path((id, artifact_id)): Path<(String, String)>,
    Json(body): Json<AppendArtifactVersionBody>,
) -> Result<(StatusCode, Json<Value>), ApiFailure> {
    let id = parse_session_id(&id)?;
    let artifact_id = parse_artifact_id(&artifact_id)?;
    let artifact = state
        .sessions
        .append_artifact_version(id, artifact_id, body.content)
        .await
        .map_err(artifact_failure)?;
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "artifact": artifact,
            "run_available": false,
            "apply_available": false,
        })),
    ))
}

async fn branch_session(
    State(state): State<AppState>,
    Path((id, message_id)): Path<(String, String)>,
) -> Result<(StatusCode, Json<Value>), ApiFailure> {
    let id = parse_session_id(&id)?;
    let message_id = parse_message_id(&message_id)?;
    let (session, fork) = state
        .sessions
        .branch_from_message(id, message_id)
        .await
        .map_err(branch_failure)?;
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "session": session,
            "fork": {
                "parent_session_id": fork.parent_session_id,
                "fork_message_seq": fork.fork_message_seq,
                "boundary_message_id": message_id,
            }
        })),
    ))
}

async fn prepare_retry_branch(
    State(state): State<AppState>,
    Path((id, message_id)): Path<(String, String)>,
) -> Result<(StatusCode, Json<Value>), ApiFailure> {
    let id = parse_session_id(&id)?;
    let message_id = parse_message_id(&message_id)?;
    let (session, fork, request_text) = state
        .sessions
        .prepare_retry_branch(id, message_id)
        .await
        .map_err(branch_failure)?;
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "session": session,
            "fork": {
                "parent_session_id": fork.parent_session_id,
                "fork_message_seq": fork.fork_message_seq,
                "boundary_message_id": fork.boundary_message_id,
            },
            "request_text": request_text,
            "trigger_message_id": message_id,
        })),
    ))
}

async fn get_fork_provenance(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiFailure> {
    let id = parse_session_id(&id)?;
    state.sessions.get(id).await.map_err(|error| {
        if error.to_string().contains("session not found") {
            ApiFailure::not_found(error.to_string())
        } else {
            ApiFailure::internal(error)
        }
    })?;
    let fork = state
        .sessions
        .fork_provenance(id)
        .await
        .map_err(ApiFailure::internal)?;
    Ok(Json(json!({"fork": fork.map(|fork| json!({
        "parent_session_id": fork.parent_session_id,
        "fork_message_seq": fork.fork_message_seq,
        "boundary_message_id": fork.boundary_message_id,
    }))})))
}

/// MSG-005: one skill chip reference on a create-turn request. Upstream
/// `Prompt.SkillAttachment` (`packages/schema/src/prompt.ts:62-69`) carries
/// `{id, name}`; only those two facts ride the record.
#[derive(Clone, Debug, Deserialize)]
struct CreateTurnSkill {
    id: String,
    name: String,
}

#[derive(Clone, Debug, Deserialize)]
struct CreateTurnBody {
    text: String,
    model: String,
    #[serde(default)]
    reasoning_effort: String,
    workdir: Option<String>,
    /// MSG-005: draft-attachment ids staged in the composer, resolved to
    /// message-level file chips (`Session.Message.User.files`). An unknown id
    /// is a client error, never a fabricated chip.
    #[serde(default)]
    files: Vec<String>,
    /// MSG-005: skill chips (`Session.Message.User.skills`).
    #[serde(default)]
    skills: Vec<CreateTurnSkill>,
    #[serde(skip)]
    agent_prompt: Option<String>,
    #[serde(skip)]
    read_only: bool,
    #[serde(skip)]
    replay_requires_no_tools: bool,
}

/// MSG-005: resolve a create-turn request's chip references into the
/// message-level chips stored with the user prompt. File ids must name a
/// durable draft attachment on this session (`draft_attachments`); skills are
/// deduped by id (`packages/core/src/session/prompt.ts`). An unknown attachment
/// id is a client error, never a fabricated chip.
async fn resolve_turn_chips(
    state: &AppState,
    id: SessionId,
    body: &CreateTurnBody,
) -> Result<(Vec<MessageFile>, Vec<MessageSkill>), ApiFailure> {
    let mut files: Vec<MessageFile> = Vec::new();
    if !body.files.is_empty() {
        let attachments = state
            .sessions
            .draft_attachments(id)
            .await
            .map_err(ApiFailure::internal)?;
        for raw in &body.files {
            let attachment_id = parse_attachment_id(raw)?;
            let attachment = attachments
                .iter()
                .find(|attachment| attachment.id == attachment_id)
                .ok_or_else(|| ApiFailure::bad_request("unknown attachment id"))?;
            files.push(MessageFile {
                name: attachment.name.clone(),
                mime: attachment.mime.clone(),
                hash: Some(attachment.hash.clone()),
            });
        }
    }
    let mut skills: Vec<MessageSkill> = Vec::new();
    for skill in &body.skills {
        if skill.id.is_empty() || skill.name.is_empty() {
            continue;
        }
        if skills.iter().any(|existing| existing.id == skill.id) {
            continue;
        }
        skills.push(MessageSkill {
            id: skill.id.clone(),
            name: skill.name.clone(),
        });
    }
    Ok((files, skills))
}

fn background_request_context(body: &CreateTurnBody) -> auto_compaction::BackgroundRequestContext { auto_compaction::request_context(body.agent_prompt.as_deref(), &body.reasoning_effort) }

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CompactBody {
    model: String,
    #[serde(default = "default_compact_strategy")]
    strategy: String,
}

fn default_compact_strategy() -> String { "auto".into() }

async fn compact_session(
    State(state): State<AppState>,
    Path(raw_id): Path<String>,
    Extension(events): Extension<event_bus::EventBus>,
    Json(body): Json<CompactBody>,
) -> Result<Json<Value>, ApiFailure> {
    let id = parse_session_id(&raw_id)?;
    let permit = TurnExecutionPermit::acquire(id).map_err(turn_admission_failure)?;
    let owner = permit.owner();
    state.sessions.get(id).await.map_err(|error| {
        if error.to_string().contains("session not found") { ApiFailure::not_found(error.to_string()) } else { ApiFailure::internal(error) }
    })?;
    // Resolve strategy and fallback retention from one policy snapshot. A
    // concurrent preference change applies to the next compaction operation.
    let (strategy, keep_recent_turns) = match body.strategy.as_str() {
        "native" => ("native", 20), // Native retention is provider-owned.
        "fallback" | "auto" => {
            let policy = auto_compaction::settings(&state.sessions, id).await?;
            let strategy = if body.strategy == "auto" && policy.strategy == opencode_rk_sessions::CompactionStrategy::Native {
                "native"
            } else { "fallback" };
            (strategy, policy.keep_recent_turns)
        }
        _ => return Err(ApiFailure::bad_request("compact strategy must be native, fallback or auto")),
    };
    let (provider_id, model_id) = body.model.split_once('/').filter(|(p,m)| !p.is_empty() && !m.is_empty())
        .ok_or_else(|| ApiFailure::bad_request("model must use provider/model format"))?;
    if strategy == "fallback" {
        let client = responses_client(provider_id).await.map_err(provider_failure)?;
        fallback_compaction::compact(&state.sessions, &client, &owner, provider_id, model_id, keep_recent_turns).await?;
        append_compaction_message(&state, &events, id, "completed", None, false, None).await?;
        // TAB-21: a completed compaction is a terminal execution; record idle.
        let _ = state.sessions.mark_idle(id, Timestamp::now()).await;
        return Ok(Json(json!({"compacted":true,"strategy":"fallback"})));
    }
    // Capture the actual durable head before loading input. The transactional
    // save rejects concurrent appends instead of compacting unseen messages.
    let boundary = state.sessions.history_page(id, None, 1).await
        .map_err(ApiFailure::internal)?.0.into_iter().last()
        .ok_or_else(|| ApiFailure::unprocessable("cannot compact an empty session"))?;
    // STATE-002: publish the real production `queued` transition as a live
    // `MessageStored` event. Emitted after the durable head is captured so the
    // marker can never become the compaction boundary or enter provider replay
    // (the `Compaction` role is filtered there). Marker failure never fails the
    // compaction itself.
    let _ = append_compaction_message(&state, &events, id, "queued", None, true, None).await;
    let (history, previous_window) = checkpoint_provider_history(
        &state.sessions, id, &body.model, MAX_RESPONSES_INPUT_MESSAGES, MAX_RESPONSES_INPUT_BYTES,
    ).await?;
    let client = responses_client(provider_id).await.map_err(provider_failure)?;
    // STATE-002: the request is now in flight — a real `running` transition.
    // No partial summary is fabricated: `compact` does not stream an interim
    // summary, so `summary` stays absent here; the completed transition below
    // carries the real returned summary.
    let _ = append_compaction_message(&state, &events, id, "running", None, true, None).await;
    let mut cancelled = owner.cancellation_receiver();
    let window = tokio::select! {
        biased;
        _ = cancelled.changed() => {
            // STATE-002: publish a live typed `cancelled` marker so subscribers
            // see the aborted compaction, not just a bare gateway error. No
            // summary/usage is fabricated for an aborted request.
            let _ = append_compaction_message(&state, &events, id, "cancelled", None, false, None).await;
            return Err(ApiFailure::bad_gateway("compaction cancelled"));
        },
        result = async {
            match previous_window.as_ref() {
                Some(window) => client.compact_with_compaction_window(model_id, window, &history).await,
                None => client.compact(model_id, &history).await,
            }
        } => match result {
            Ok(window) => window,
            Err(error) => {
                // STATE-002: publish a live typed `failed` marker on provider
                // failure; the summary stays absent (never invented).
                let _ = append_compaction_message(&state, &events, id, "failed", None, strategy == "native", None).await;
                return Err(provider_failure(error));
            }
        },
    };
    if owner.is_cancelled() {
        let _ = append_compaction_message(&state, &events, id, "cancelled", None, false, None).await;
        return Err(ApiFailure::bad_gateway("compaction cancelled"));
    }
    let window_json = serde_json::to_string(&json!({"id": window.id.clone(), "object":"response.compaction", "created_at":window.created_at, "usage":window.usage.clone(), "output":window.output.clone()}))
        .map_err(ApiFailure::internal)?;
    commit_compaction_checkpoint(state.sessions.clone(), owner.clone(), CompactionCheckpoint {
        boundary_message_id: boundary.id, provider_id: provider_id.to_owned(), model_id: model_id.to_owned(), window_json: window_json.clone(),
    }).await?;
    // STATE-002: the completed marker carries the REAL compaction summary the
    // provider returned (the assistant `output_text` in the canonical window)
    // and the compaction request's own usage. Nothing is invented: an absent
    // summary stays absent rather than becoming a fabricated placeholder.
    let summary = compaction_summary_text(&window.output);
    append_compaction_message(
        &state,
        &events,
        id,
        "completed",
        summary.as_deref(),
        true,
        window.usage.clone(),
    )
    .await?;
    // TAB-21: a completed compaction is a terminal execution; record idle.
    let _ = state.sessions.mark_idle(id, Timestamp::now()).await;
    Ok(Json(json!({"compacted":true,"strategy":"native"})))
}

/// Append a durable compaction marker row and publish it so live transcript
/// subscribers render the compaction. Local extension: the role never enters
/// provider history (`history_item_to_responses_item` rejects it).
async fn append_compaction_message(
    state: &AppState,
    events: &event_bus::EventBus,
    id: SessionId,
    status: &str,
    summary: Option<&str>,
    provider_native: bool,
    usage: Option<Value>,
) -> Result<(), ApiFailure> {
    // STATE-002: persist the compaction request's OWN provider usage object
    // (never the resulting context size). The transcript part derives the
    // `input`/`output` totals from it (`index.tsx:2182-2190`).
    let part = json!({
        "status": status,
        "summary": summary,
        "providerNative": provider_native,
        // STATE-002: an aborted failure is recorded by the producer, never
        // inferred by the renderer from text. The CLI projects this to
        // `ChatPart::Compaction.cancelled` and paints `· cancelled`.
        "cancelled": status == "cancelled",
        "usage": usage,
    });
    let message = state
        .sessions
        .append_text(id, MessageRole::Compaction, part.to_string())
        .await
        .map_err(ApiFailure::internal)?;
    let _ = events.publish(event_bus::ServerEvent::MessageStored {
        session: id,
        message_id: message.id,
    });
    Ok(())
}

async fn commit_compaction_checkpoint(
    sessions: SessionService,
    owner: Arc<run_owner::RunOwner>,
    checkpoint: CompactionCheckpoint,
) -> Result<(), ApiFailure> {
    tokio::task::spawn_blocking(move || {
        let Some(_effect) = owner.begin_effect() else {
            return Err(ApiFailure::bad_gateway("compaction cancelled"));
        };
        sessions.save_compaction_checkpoint_blocking(owner.session_id, &checkpoint).map_err(ApiFailure::internal)
    }).await.map_err(|_| ApiFailure::internal("compaction commit worker failed"))?
}

#[cfg(test)]
mod compaction_commit_tests {
    use super::*;
    use std::{future::Future, task::Poll};

    struct Release(Option<std::sync::mpsc::Sender<()>>);
    impl Drop for Release {
        fn drop(&mut self) { if let Some(sender) = self.0.take() { let _ = sender.send(()); } }
    }

    #[test]
    fn cancelled_queued_checkpoint_does_not_change_effective_context() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all()
            .max_blocking_threads(1).build().unwrap();
        runtime.block_on(async {
            let directory = tempfile::tempdir().unwrap();
            let sessions = SessionService::new(Arc::new(opencode_rk_storage::Storage::open_in_memory(directory.path().join("blobs")).unwrap()));
            let session = sessions.create("Cancelled compaction").await.unwrap();
            let boundary = sessions.append_text(session.id, MessageRole::Assistant, "preserved history").await.unwrap();
            let permit = TurnExecutionPermit::acquire(session.id).unwrap();
            let owner = permit.owner();
            let (started_tx, started_rx) = tokio::sync::oneshot::channel();
            let (release_tx, release_rx) = std::sync::mpsc::channel();
            let release = Release(Some(release_tx));
            let blocker = tokio::task::spawn_blocking(move || {
                let _ = started_tx.send(());
                let _ = release_rx.recv();
            });
            started_rx.await.unwrap();
            let work = commit_compaction_checkpoint(sessions.clone(), owner.clone(), CompactionCheckpoint {
                boundary_message_id: boundary.id, provider_id:"openai".into(), model_id:"fixture".into(),
                window_json:r#"{"id":"must-not-commit"}"#.into(),
            });
            tokio::pin!(work);
            std::future::poll_fn(|cx| {
                assert!(work.as_mut().poll(cx).is_pending());
                Poll::Ready(())
            }).await;
            owner.cancel();
            drop(release);
            blocker.await.unwrap();
            assert!(work.await.is_err(), "cancellation must prevent queued checkpoint mutation");
            assert!(sessions.compaction_checkpoint(session.id).await.unwrap().is_none());
            assert_eq!(sessions.messages(session.id, 10).await.unwrap().len(), 1);
        });
    }
}

/// Internal-only context for a provider retry. This is never deserialized from
/// HTTP: a retry reuses the already durable user message instead of appending
/// another copy of the prompt.
#[derive(Clone, Copy)]
struct RetryTurnContext {
    user_message_id: MessageId,
    child_id: SessionId,
    generation: u32,
}

async fn command_inventory(root: PathBuf) -> Result<configured_commands::Inventory, ApiFailure> {
    static SCANS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
    let permit = SCANS.try_acquire().map_err(|_| ApiFailure::too_many_requests("command inventory is busy"))?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        configured_commands::load(&root)
    })
        .await.map_err(|_| ApiFailure::internal("command configuration worker failed"))?
        .map_err(ApiFailure::bad_request)
}

async fn list_configured_commands() -> Result<Json<Value>, ApiFailure> {
    let root = std::env::current_dir().map_err(ApiFailure::internal)?;
    let inventory = command_inventory(root).await?;
    let agents = inventory.mention_agents();
    Ok(Json(json!({"agents":agents,"commands": inventory.commands.into_iter().map(|(name, command)|
        json!({"name":name,"description":command.description,"agent":command.agent,"model":command.model})
    ).collect::<Vec<_>>()})))
}

#[derive(Deserialize)]
struct ConfiguredCommandBody {
    command: String,
    #[serde(default)]
    arguments: String,
    model: Option<String>,
    agent: Option<String>,
}

async fn run_configured_command(
    State(state): State<AppState>,
    Path(raw_id): Path<String>,
    Extension(events): Extension<event_bus::EventBus>,
    Extension(children): Extension<task_children::Children>,
    Json(body): Json<ConfiguredCommandBody>,
) -> Result<Response, ApiFailure> {
    if body.command.is_empty() || body.command.len() > 128 || body.command.chars().any(|ch| ch.is_whitespace() || ch.is_control()) {
        return Err(ApiFailure::bad_request("invalid command name"));
    }
    let id = parse_session_id(&raw_id)?;
    state.sessions.get(id).await.map_err(ApiFailure::internal)?;
    let root = session_workdir(&state.sessions, id, None).await?;
    let inventory = command_inventory(root).await?;
    let command = inventory.commands.get(&body.command)
        .ok_or_else(|| ApiFailure::not_found("configured command not found"))?;
    let agent_name = command.agent.as_deref().or(body.agent.as_deref()).unwrap_or("build");
    if agent_name.is_empty() || agent_name.len() > 128 || agent_name.chars().any(|ch| ch.is_whitespace() || ch.is_control()) {
        return Err(ApiFailure::bad_request("invalid configured command agent name"));
    }
    let agent = inventory.agents.get(agent_name);
    if !matches!(agent_name, "build" | "plan") && agent.is_none() {
        return Err(ApiFailure::bad_request("configured command agent not found"));
    }
    if agent.is_some_and(|value| value.get("disable").and_then(Value::as_bool) == Some(true)
        || value.get("disabled").and_then(Value::as_bool) == Some(true)) {
        return Err(ApiFailure::bad_request("configured command agent is disabled"));
    }
    if agent.is_some_and(|value| value.get("permissions").is_some() || value.get("permission").is_some()) {
        return Err(ApiFailure::bad_request("command agent-specific permission rules are not available"));
    }
    if command.subagent.or(command.subtask).unwrap_or(false)
        || agent.and_then(|value| value.get("mode")).and_then(Value::as_str) == Some("subagent") {
        return Err(ApiFailure::bad_request("background command execution is not available"));
    }
    let configured_model = command.model.as_deref()
        .or_else(|| agent.and_then(|value| value.get("model")).and_then(Value::as_str))
        .or(body.model.as_deref())
        .ok_or_else(|| ApiFailure::bad_request("command requires a model"))?;
    let (model, mut reasoning_effort) = configured_model.rsplit_once('#')
        .map(|(model, variant)| (model.to_owned(), variant.to_owned()))
        .unwrap_or_else(|| (configured_model.to_owned(), "high".into()));
    if let Some(variant) = command.variant.as_ref() { reasoning_effort = variant.clone(); }
    let text = configured_commands::expand(&command.template, &body.arguments).map_err(ApiFailure::bad_request)?;
    let prompt = agent.and_then(|value| value.get("prompt")).and_then(Value::as_str).unwrap_or("");
    if prompt.len() > 32 * 1024 { return Err(ApiFailure::bad_request("agent prompt exceeds limit")); }
    let read_only = agent_name == "plan"
        || agent.and_then(|value| value.get("read_only")).and_then(Value::as_bool).unwrap_or(false)
        || builtin_agents::resolve(agent_name).is_some_and(|role| role.read_only);
    let agent_prompt = Some(format!("Agent: {agent_name}\n{prompt}"));
    create_turn_stream(State(state), Path(raw_id), Extension(events), Extension(children), Json(CreateTurnBody {
        text, model, reasoning_effort, workdir: None, files: Vec::new(), skills: Vec::new(),
        agent_prompt, read_only, replay_requires_no_tools:false,
    })).await
}

fn turn_admission_failure(error: run_owner::AdmissionError) -> ApiFailure {
    match error {
        run_owner::AdmissionError::Capacity | run_owner::AdmissionError::SessionActive => {
            ApiFailure::too_many_requests(match error {
                run_owner::AdmissionError::SessionActive => "session already has an active turn",
                run_owner::AdmissionError::Capacity => "too many active turns",
                run_owner::AdmissionError::RegistryUnavailable => {
                    "turn ownership registry unavailable"
                }
            })
        }
        run_owner::AdmissionError::RegistryUnavailable => {
            ApiFailure::internal("turn ownership registry unavailable")
        }
    }
}

async fn validate_directory(
    raw: &str,
    base: Option<&std::path::Path>,
) -> Result<PathBuf, ApiFailure> {
    if raw.is_empty() || raw.len() > 4096 || raw.contains('\0') {
        return Err(ApiFailure::bad_request("invalid working directory"));
    }
    let path = PathBuf::from(raw);
    let path = if path.is_absolute() {
        path
    } else {
        base.ok_or_else(|| ApiFailure::bad_request("working directory must be absolute"))?
            .join(path)
    };
    let path = tokio::fs::canonicalize(path)
        .await
        .map_err(|_| ApiFailure::bad_request("working directory does not exist"))?;
    if !tokio::fs::metadata(&path)
        .await
        .map_err(ApiFailure::internal)?
        .is_dir()
    {
        return Err(ApiFailure::bad_request(
            "working directory is not a directory",
        ));
    }
    Ok(path)
}

async fn session_workdir(
    sessions: &SessionService,
    id: SessionId,
    requested: Option<&str>,
) -> Result<PathBuf, ApiFailure> {
    let base = sessions
        .directory(id)
        .await
        .map_err(ApiFailure::internal)?
        .unwrap_or(std::env::current_dir().map_err(ApiFailure::internal)?);
    match requested {
        Some(path) => validate_directory(path, Some(&base)).await,
        None => Ok(base),
    }
}

struct NativeToolOutcome {
    output: String,
    success: bool,
    stop_after_outputs: bool,
}

/// Bound encoded durable bytes, including JSON escapes, while retaining valid
/// typed edit previews. A sliced JSON string is not a replayable tool result.
fn native_result_payload(raw: &str, success: Option<bool>) -> (String, String) {
    let encode = |output: &str| match success {
        Some(success) => {
            json!({"format":"opencode.tool-result.v1","output":output,"success":success})
                .to_string()
        }
        None => output.to_owned(),
    };
    let shorten = |text: &str| {
        let mut end = text.len() / 2;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text[..end].to_owned()
    };
    if let Ok(mut edit) = serde_json::from_str::<Value>(raw) {
        if edit["format"] == "opencode.file-edit.v1" && edit["diff"].is_string() {
            edit["output"] = json!("Edit applied");
            for field in ["diff", "path"] {
                loop {
                    let output = edit.to_string();
                    let payload = encode(&output);
                    if output.len() <= MAX_TOOL_OUTPUT_CHARS
                        && payload.len() <= opencode_rk_contracts::MAX_INLINE_PAYLOAD_BYTES
                    {
                        return (output, payload);
                    }
                    let Some(text) = edit[field].as_str().filter(|text| text.len() > 64) else {
                        break;
                    };
                    edit[field] = json!(shorten(text));
                    edit[format!("{field}_truncated")] = json!(true);
                }
            }
        }
    }
    let mut output = truncate_tool_output(raw);
    loop {
        let payload = encode(&output);
        if payload.len() <= opencode_rk_contracts::MAX_INLINE_PAYLOAD_BYTES {
            return (output, payload);
        }
        output = format!("{}\n[truncated]", shorten(&output));
    }
}

/// Permission and actual execution share the executor's exact normalized intent.
async fn execute_native_tool(
    call: opencode_rk_tools::executor::ToolCall,
    executor: &ToolExecutor,
    broker: &PermissionBroker,
    owner: &Arc<RunOwner>,
    message_id: MessageId,
) -> NativeToolOutcome {
    let failed = |message: String, stop| NativeToolOutcome {
        output: message,
        success: false,
        stop_after_outputs: stop,
    };
    let intent = match executor.intent(&call) {
        Ok(intent) => intent,
        Err(error) => return failed(format!("error: {error}"), false),
    };
    let resource = match serde_json::to_string(&intent) {
        Ok(resource) => resource,
        Err(_) => return failed("error: invalid tool intent".to_owned(), false),
    };
    if permission_rules::denied(&call.name,&owner.session_id.to_string(),&intent,broker) {
        return failed("error: denied by saved/session permission rule".into(),false);
    }
    let approval = match broker.authorize(&intent) {
        Decision::Allow => None,
        Decision::Deny { reason } => {
            return failed(format!("error: {} denied: {reason}", call.name), false);
        }
        Decision::RequireHuman { .. } => {
            let request = PermissionRequest {
                id: format!("per_{}", opencode_rk_contracts::ApprovalId::new()),
                session_id: owner.session_id.to_string(),
                action: call.name.clone(),
                resources: vec![resource],
                source: PermissionSource {
                    kind: "tool",
                    message_id: message_id.to_string(),
                    call_id: call.tool_id.clone(),
                },
            };
            let request_id = request.id.clone();
            let receiver = match owner.install_pending(request, intent.clone(), broker) {
                Ok(receiver) => receiver,
                Err(_) => return failed("error: permission request unavailable".to_owned(), true),
            };
            let _pending = PendingPermissionGuard::new(Arc::clone(owner), request_id);
            let mut cancelled = owner.cancellation_receiver();
            let reply = tokio::select! {
                biased;
                _=cancelled.changed()=>ApprovedPermission{reply:PermissionReply::Cancelled,capability:None,message:None},
                reply=receiver=>reply.unwrap_or(ApprovedPermission{reply:PermissionReply::Cancelled,capability:None,message:None}),
            };
            match reply.reply {
                PermissionReply::Reject => {
                    // F002-R2: a non-empty reason is a *correction* -> the
                    // feedback is the reason and the model continues
                    // (`packages/core/src/permission.ts:260-283`); an empty
                    // reason declines and concludes the step.
                    return match reply.message.filter(|m| !m.is_empty()) {
                        Some(feedback) => failed(feedback, false),
                        None => failed(format!("{} rejected", call.name), true),
                    };
                }
                PermissionReply::Cancelled => {
                    return failed(format!("{} cancelled", call.name), true);
                }
                PermissionReply::Once | PermissionReply::Always => match reply.capability {
                    Some(capability) => Some(capability),
                    None => return failed("error: permission proof missing".to_owned(), true),
                },
            }
        }
    };
    if matches!(call.name.as_str(), "read" | "write" | "edit") {
        let executor = executor.clone();
        let owner = Arc::clone(owner);
        let result = tokio::task::spawn_blocking(move || {
            let Some(_effect) = owner.begin_effect() else {
                return None;
            };
            let identity = call.tool_id.clone();
            let approval =
                approval.map(|proof| (proof, owner.session_id.to_string(), owner.run_id, identity));
            Some(executor.execute_file_operation(call, approval))
        })
        .await;
        return match result {
            Ok(Some(result)) => NativeToolOutcome {
                output: if result.success {
                    result.output
                } else {
                    format!(
                        "error: {}",
                        result.error.unwrap_or_else(|| "tool failed".to_owned())
                    )
                },
                success: result.success,
                stop_after_outputs: false,
            },
            Ok(None) => failed("tool cancelled".to_owned(), true),
            Err(_) => failed("tool execution worker failed".to_owned(), true),
        };
    }
    let Some(_effect) = owner.begin_effect() else {
        return failed("tool cancelled".to_owned(), true);
    };
    // Admission is linearized before cancellation, but a blocking mutex guard
    // must never cross an async process wait. The biased cancellation branch
    // below prevents polling an execution cancelled before it starts.
    drop(_effect);
    let call_id = call.tool_id.clone();
    let executor = executor
        .clone()
        .with_cancellation(owner.cancellation_receiver());
    let execution = async {
        match approval {
            Some(approval) => {
                executor
                    .execute_human_approved(
                        call,
                        approval,
                        &owner.session_id.to_string(),
                        owner.run_id,
                        &call_id,
                    )
                    .await
            }
            None => executor.execute(call).await,
        }
    };
    // The process executor observes cancellation and kills/awaits its owned
    // process group. Dropping its future here would skip that cleanup receipt.
    let result = execution.await;
    NativeToolOutcome {
        output: if result.success {
            result.output
        } else {
            format!(
                "error: {}",
                result.error.unwrap_or_else(|| "tool failed".to_owned())
            )
        },
        success: result.success,
        stop_after_outputs: false,
    }
}

async fn create_turn(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Extension(events): Extension<event_bus::EventBus>,
    Json(body): Json<CreateTurnBody>,
) -> Result<(StatusCode, Json<Value>), ApiFailure> {
    let id = parse_session_id(&id)?;
    let permit = TurnExecutionPermit::acquire(id).map_err(turn_admission_failure)?;
    let owner = permit.owner();
    state.sessions.get(id).await.map_err(ApiFailure::internal)?;

    if body.text.trim().is_empty() {
        return Err(ApiFailure::bad_request("turn text must not be empty"));
    }
    let (provider_id, model_id) = body
        .model
        .split_once('/')
        .filter(|(provider, model)| !provider.is_empty() && !model.is_empty())
        .ok_or_else(|| ApiFailure::bad_request("model must use provider/model format"))?;
    if !body.reasoning_effort.is_empty()
        && !matches!(
            body.reasoning_effort.as_str(),
            "none" | "minimal" | "low" | "medium" | "high" | "xhigh"
        )
    {
        return Err(ApiFailure::bad_request("unsupported reasoning effort"));
    }

    let provider = responses_client(provider_id).await.map_err(provider_failure)?;
    let request_context = auto_compaction::request_context(None, &body.reasoning_effort);
    auto_compaction::before_user_append(&state.sessions, &provider, &owner, id, provider_id, model_id, &request_context, &body.text).await?;
    let (turn_files, turn_skills) = resolve_turn_chips(&state, id, &body).await?;
    let user_message = state
        .sessions
        .append_user_prompt(id, body.text, turn_files, turn_skills)
        .await
        .map_err(ApiFailure::internal)?;
    // Durable user append -> publish persisted identity (shared id allocated
    // once by the bus, actual MessageRecord.id in the payload).
    let _ = events.publish(event_bus::ServerEvent::MessageStored {
        session: id,
        message_id: user_message.id,
    });
    let (mut input, checkpoint) = checkpoint_provider_history(
        &state.sessions, id, &body.model, MAX_RESPONSES_INPUT_MESSAGES, MAX_RESPONSES_INPUT_BYTES,
    ).await?;
    let memory_usage = memory_http::prepend_with_usage(&state, id, model_id, &mut input).await?;
    let capacity_tokens = state.catalog.model(provider_id, model_id).ok().and_then(|model| model.context_window);
    let usage_input = context_accounting::capture_assembled_request(
        &body.model,
        capacity_tokens,
        &input,
        &[],
        !memory_usage.paths.is_empty(),
        &[],
        &memory_usage.paths,
        memory_usage.paths_truncated,
        checkpoint.is_some(),
    );
    context_accounting::publish_usage_report(id, &usage_input, None);
    let mut cancelled = owner.cancellation_receiver();
    let completed = tokio::select! {
        biased;
        _ = cancelled.changed() => return Err(ApiFailure::bad_gateway("turn cancelled")),
        result = async {
            match checkpoint.as_ref() {
                Some(window) => provider.create_with_compaction_window_and_usage(model_id, &body.reasoning_effort, window, &input).await,
                None => provider.create_with_items_and_usage(model_id, &body.reasoning_effort, &input).await,
            }
        } => {
            result.map_err(provider_failure)?
        },
    };
    if owner.is_cancelled() { return Err(ApiFailure { status: StatusCode::BAD_GATEWAY, code: "cancelled", message: "turn cancelled".into() }); }
    let assistant_text = completed.text;
    let usage = completed.usage;
    context_accounting::publish_usage_report(
        id,
        &usage_input,
        usage.as_ref().map(|usage| usage.input_tokens),
    );
    let assistant_message = state
        .sessions
        .append_text(id, MessageRole::Assistant, assistant_text)
        .await
        .map_err(ApiFailure::internal)?;
    let _ = events.publish(event_bus::ServerEvent::MessageStored {
        session: id,
        message_id: assistant_message.id,
    });
    // The non-stream response reports usage but no stop reason, so only what
    // the provider actually returned is recorded.
    let _ = state
        .sessions
        .record_message_execution(assistant_message.id, turn_execution(&body.model, None, usage, None))
        .await;
    auto_compaction::schedule_after_successful_turn(&state.sessions, &provider, &owner, id, provider_id, model_id, usage, &request_context).await;
    // TAB-21: a terminal turn records the session's idle transition
    // (`time_idle`, `projector.ts:423-447`), which drives the unread predicate.
    let _ = state.sessions.mark_idle(id, Timestamp::now()).await;

    Ok((
        StatusCode::CREATED,
        Json(json!({
            "user_message": user_message,
            "assistant_message": assistant_message
        })),
    ))
}

struct TurnStreamState {
    app: AppState,
    children: task_children::Children,
    qualified_model: String,
    client: OpenAiResponsesClient,
    provider: OpenAiResponsesStream,
    sessions: SessionService,
    session_id: SessionId,
    user_message: Option<MessageRecord>,
    /// User message ID preserved after user_message.take() for round linkage.
    turn_message_id: MessageId,
    assistant_text: String,
    delta_seq: u64,
    reasoning_summary: String,
    stage: TurnStreamStage,
    _permit: TurnExecutionPermit,
    owner: Arc<RunOwner>,
    /// Router-owned event bus for durable append publication.
    events: event_bus::EventBus,
    /// Session form registry shared with the HTTP form routes.
    forms: form_http::FormService,
    /// Agentic loop state: provider tool schema + step budget + typed history.
    tools: Vec<ResponsesTool>,
    enabled_tools: Vec<String>,
    /// Permission broker consulted before every tool execution.
    broker: PermissionBroker,
    /// File capability rooted at the turn's captured project directory.
    file_tool: FileTool,
    history_items: Vec<ResponsesItem>,
    usage_input: context_accounting::AssembledUsageInput,
    compaction_window: Option<ResponsesCompactionWindow>,
    agent_prompt: Option<String>,
    loop_control: LoopController,
    pending_calls: Vec<RequestedCall>,
    executed_outputs: Vec<CallOutputItem>,
    emit_cursor: usize,
    model: String,
    reasoning_effort: String,
    /// Set when the loop must finalize with this stop reason (step cap hit).
    forced_stop: Option<TurnStop>,
    /// A human rejection/cancellation settles the admitted tool output but
    /// must not start another provider round.
    stop_after_outputs: bool,
    /// Agents-crate executor: mirror of the real agent loop plan (CONVERGENCE AGENTS).
    _agent_plan: AgentExecutor,
    /// Ordinal of the current tool round within this turn.
    round_ordinal: u32,
    mcp_registry: mcp_http::McpStatusRegistry,
    read_only: bool,
    /// MSG-008 throughput accumulator (see [`StreamTiming`]).
    stream_timing: StreamTiming,
}

/// MSG-008 provider-active stream timing, accumulated per provider round
/// (upstream "step"). Each round records when its provider call started and when
/// its first streamed delta arrived; the turn sums `first_delta - round_start`
/// across rounds, matching upstream `time.streamed - time.created`
/// (`routes/session/rows.ts:451-453`). Tool time is never included because a new
/// round resets the pair.
#[derive(Default)]
struct StreamTiming {
    round_started_at: Option<Instant>,
    round_first_delta: Option<Instant>,
    streamed_total: Duration,
    /// Provider rounds that completed without ever streaming a delta. Upstream
    /// `turnTokensPerSecond` returns nothing unless EVERY assistant step has a
    /// `time.streamed` (`rows.ts:453-454`), so a single unstreamed round makes
    /// the whole throughput absent rather than partial.
    rounds_unstreamed: u32,
}

impl StreamTiming {
    /// Begin a turn: the first provider round starts now.
    fn started(now: Instant) -> Self {
        Self {
            round_started_at: Some(now),
            ..Self::default()
        }
    }

    /// Record the first streamed delta of the current provider round. Upstream
    /// stamps `time.streamed` on the first `session.step.streamed` event; later
    /// deltas in the same round never move it.
    fn note_streamed(&mut self, now: Instant) {
        if self.round_first_delta.is_none() {
            self.round_first_delta = Some(now);
        }
    }

    /// Close the current provider round, adding its `streamed - created` span to
    /// the turn aggregate. Upstream `turnTokensPerSecond` sums the per-step
    /// `time.streamed - time.created` spans (`rows.ts:451-453`), so tool time
    /// between rounds is excluded.
    fn close_round(&mut self) {
        if let (Some(started), Some(first)) = (self.round_started_at, self.round_first_delta) {
            self.streamed_total = self
                .streamed_total
                .saturating_add(first.saturating_duration_since(started));
        } else if self.round_started_at.is_some() {
            // A round that ran but never streamed: upstream requires every step
            // to carry `time.streamed`, so this makes throughput absent.
            self.rounds_unstreamed = self.rounds_unstreamed.saturating_add(1);
        }
        self.round_started_at = None;
        self.round_first_delta = None;
    }

    /// Open a fresh provider round so the next `note_streamed` starts a new span.
    fn open_round(&mut self, now: Instant) {
        self.round_started_at = Some(now);
        self.round_first_delta = None;
    }

    /// Provider-active streamed time observed for this turn, in milliseconds.
    /// `None` when any round never streamed or no round streamed at all, so
    /// throughput stays absent rather than fabricated as zero.
    fn streamed_ms(&self) -> Option<u64> {
        if self.rounds_unstreamed > 0 {
            return None;
        }
        let millis = self.streamed_total.as_millis();
        (millis > 0).then(|| u64::try_from(millis).unwrap_or(u64::MAX))
    }
}

/// Turn-tool allowlist from OPENCODE_RK_TURN_TOOLS (comma-separated tool ids).
/// Advertise working native tools by default, matching the interactive product.
/// Every effect still crosses the broker; an explicit environment list narrows
/// the available tool set but never grants permissions.
fn turn_tool_config() -> Vec<String> {
    std::env::var("OPENCODE_RK_TURN_TOOLS")
        .unwrap_or_else(|_| "bash,shell,read,write,edit,grep,glob,websearch,webfetch,task,todowrite,question".to_owned())
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .filter(|name| {
            matches!(
                *name,
                "bash" | "shell" | "read" | "write" | "edit" | "grep" | "glob" | "websearch" | "webfetch" | "task" | "todowrite" | "question"
            )
        })
        .map(str::to_owned)
        .collect()
}

/// One executed (or explicitly denied) tool output awaiting persistence.
#[derive(Clone)]
struct CallOutputItem {
    call_id: String,
    name: String,
    output: String,
    success: Option<bool>,
}

const MAX_FILE_WRITE_ARGUMENT_BYTES: usize = 1024 * 1024;
const MAX_PENDING_TURN_CALLS: usize = (MAX_RESPONSES_INPUT_MESSAGES - 1) / 2;

/// Parse a provider write request without touching the filesystem.
fn file_write_operation(arguments: &str) -> Result<FileOperation, String> {
    if arguments.len() > MAX_FILE_WRITE_ARGUMENT_BYTES {
        return Err("write arguments exceed size limit".to_owned());
    }
    let parsed: Value = serde_json::from_str(arguments)
        .map_err(|_| "write arguments are not valid JSON".to_owned())?;
    let path = parsed
        .get("path")
        .and_then(Value::as_str)
        .filter(|path| !path.is_empty())
        .ok_or_else(|| "write arguments require a non-empty string path".to_owned())?;
    let content = parsed
        .get("content")
        .and_then(Value::as_str)
        .ok_or_else(|| "write arguments require string content".to_owned())?;
    let append = match parsed.get("append") {
        None => false,
        Some(value) => value
            .as_bool()
            .ok_or_else(|| "write arguments require a boolean append flag".to_owned())?,
    };
    if path.len() > 4096 || content.len() > MAX_FILE_WRITE_ARGUMENT_BYTES {
        return Err("write path or content exceeds size limit".to_owned());
    }
    Ok(FileOperation::Write {
        path: PathBuf::from(path),
        content: content.to_owned(),
        append,
    })
}

/// Dispatch the builtin write only through the file capability broker.
///
/// The public/provider result deliberately contains no path or file payload.
struct WriteOutcome {
    output: String,
    stop_after_outputs: bool,
}

async fn execute_write(
    arguments: &str,
    broker: &PermissionBroker,
    file_tool: &FileTool,
    owner: &Arc<RunOwner>,
    message_id: MessageId,
    call_id: &str,
    continue_on_rejection: bool,
) -> WriteOutcome {
    let outcome = |output: String, stop_after_outputs: bool| WriteOutcome {
        output,
        stop_after_outputs,
    };
    let operation = match file_write_operation(arguments) {
        Ok(operation) => operation,
        Err(error) => return outcome(format!("error: {error}"), false),
    };
    let FileOperation::Write { ref path, .. } = operation else {
        return outcome("write denied".to_owned(), false);
    };
    let resource = file_tool
        .project_root_path()
        .filter(|_| !path.is_absolute())
        .map(|root| root.join(path))
        .unwrap_or_else(|| path.clone())
        .to_string_lossy()
        .into_owned();
    let intent = OperationIntent::File {
        action: opencode_rk_security::FileAction::Write,
        path: PathBuf::from(&resource),
    };
    if permission_rules::denied("write",&owner.session_id.to_string(),&intent,broker) {
        return outcome("error: write denied by permission rule".into(),false);
    }
    let decision = broker.authorize(&intent);
    let approved = match decision {
        Decision::Allow => None,
        Decision::Deny { .. } => return outcome("write denied".to_owned(), false),
        Decision::RequireHuman { .. }
            if run_owner::has_always_grant(
                owner.session_id,
                "write",
                &resource,
                &broker.policy_context(),
            ) =>
        {
            match broker.approve_human(
                &intent,
                owner.session_id.to_string(),
                owner.run_id,
                call_id.to_owned(),
            ) {
                Some(capability) => Some(capability),
                None => return outcome("write requires human approval".to_owned(), false),
            }
        }
        Decision::RequireHuman { .. } => {
            let request = PermissionRequest {
                id: format!("per_{}", opencode_rk_contracts::ApprovalId::new()),
                session_id: owner.session_id.to_string(),
                action: "write".to_owned(),
                resources: vec![resource.clone()],
                source: PermissionSource {
                    kind: "tool",
                    message_id: message_id.to_string(),
                    call_id: call_id.to_owned(),
                },
            };
            let request_id = request.id.clone();
            let receiver = match owner.install_pending(request, intent.clone(), broker) {
                Ok(receiver) => receiver,
                Err(_) => return outcome("write requires human approval".to_owned(), false),
            };
            let _pending_guard = PendingPermissionGuard::new(Arc::clone(owner), request_id);
            let mut cancelled = owner.cancellation_receiver();
            let approved = tokio::select! {
                biased;
                _ = cancelled.changed() => ApprovedPermission { reply: PermissionReply::Cancelled, capability: None, message: None },
                result = receiver => result.unwrap_or(ApprovedPermission { reply: PermissionReply::Cancelled, capability: None, message: None }),
            };
            match approved.reply {
                PermissionReply::Once | PermissionReply::Always => approved.capability,
                // Child HITL must return the denied result to its provider;
                // this never grants the effect. Cancellation still stops.
                PermissionReply::Reject => return match approved.message.filter(|m| !m.is_empty()) {
                    Some(feedback) => outcome(feedback, false),
                    None => outcome("write rejected".to_owned(), !continue_on_rejection),
                },
                PermissionReply::Cancelled => return outcome("write cancelled".to_owned(), true),
            }
        }
    };
    let Some(_effect_guard) = owner.begin_effect() else {
        return outcome("write cancelled".to_owned(), true);
    };
    let result = match approved {
        Some(approval) => file_tool.execute_human_approved(
            operation,
            broker,
            approval,
            &owner.session_id.to_string(),
            owner.run_id,
            call_id,
        ),
        None => file_tool.execute_authorized(operation, broker),
    };
    match result {
        Ok(result) if result.success => outcome("write success".to_owned(), false),
        Ok(result) => {
            let error = result.error.unwrap_or_default();
            if error.contains("requires human approval") {
                outcome("write requires human approval".to_owned(), false)
            } else if error.contains("denied") {
                outcome("write denied".to_owned(), false)
            } else {
                outcome("write failed".to_owned(), false)
            }
        }
        Err(_) => outcome("write failed".to_owned(), false),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum TurnStreamStage {
    User,
    Provider,
    /// Dispatch accumulated [`TurnStreamState::pending_calls`] now.
    Executing,
    /// Emit one `tool_output` NDJSON event per executed call.
    EmitOutputs,
    /// Reload durable outputs and start the next provider round (or finalize).
    NextRound,
    Done,
}

fn create_turn_stream(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Extension(events): Extension<event_bus::EventBus>,
    Extension(children): Extension<task_children::Children>,
    Json(body): Json<CreateTurnBody>,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Response, ApiFailure>> + Send>> {
    Box::pin(async move {
        let (response, _, _) = create_turn_stream_with_message(State(state), Path(id), Extension(events), Extension(children), Json(body), None, None).await?;
        Ok(response)
    })
}

pub(crate) fn create_turn_stream_retry(
    state: AppState,
    id: SessionId,
    events: event_bus::EventBus,
    children: task_children::Children,
    body: CreateTurnBody,
    user_message_id: MessageId,
    generation: u32,
    stopped: tokio::sync::watch::Receiver<bool>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(Response, MessageId, Arc<RunOwner>), ApiFailure>> + Send>> {
    Box::pin(async move {
        children.validate_retry_context(id, generation, user_message_id)?;
        create_turn_stream_with_message(State(state), Path(id.to_string()), Extension(events), Extension(children), Json(body), Some(RetryTurnContext { user_message_id, child_id: id, generation }), Some(stopped)).await
    })
}

pub(crate) fn create_turn_stream_initial(
    state: AppState,
    id: SessionId,
    events: event_bus::EventBus,
    children: task_children::Children,
    body: CreateTurnBody,
    stopped: tokio::sync::watch::Receiver<bool>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(Response, MessageId, Arc<RunOwner>), ApiFailure>> + Send>> {
    create_turn_stream_with_message(State(state), Path(id.to_string()), Extension(events), Extension(children), Json(body), None, Some(stopped))
}

pub(crate) fn create_turn_stream_with_message(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Extension(events): Extension<event_bus::EventBus>,
    Extension(children): Extension<task_children::Children>,
    Json(body): Json<CreateTurnBody>,
    retry: Option<RetryTurnContext>,
    child_stop: Option<tokio::sync::watch::Receiver<bool>>,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(Response, MessageId, Arc<RunOwner>), ApiFailure>> + Send>> {
    Box::pin(async move {
    let id = parse_session_id(&id)?;
    // Child-lane admission only for trusted child sessions (the child
    // registry treats unknown/poisoned lookups as non-child); legacy create_turn
    // and shell call sites stay on the root lane.
    let permit = if children.is_child(id) {
        TurnExecutionPermit::acquire_child(id).map_err(turn_admission_failure)?
    } else {
        TurnExecutionPermit::acquire(id).map_err(turn_admission_failure)?
    };
    let owner = permit.owner();
    // Hold this session's exclusive permit across the durable replay check
    // and prompt admission; another client cannot insert an effect between.
    if body.replay_requires_no_tools
        && state.sessions.has_tool_admissions(id).await.map_err(ApiFailure::internal)? {
        return Err(ApiFailure::bad_request("retry refused: child session has tool admissions"));
    }
    let project_root = session_workdir(&state.sessions, id, body.workdir.as_deref()).await?;
    let file_tool = FileTool::with_project_root(project_root.clone());
    let broker = PermissionBroker::new(SecurityPolicy::lean_default(project_root));
    state.sessions.get(id).await.map_err(ApiFailure::internal)?;

    if body.text.trim().is_empty() {
        return Err(ApiFailure::bad_request("turn text must not be empty"));
    }
    let (provider_id, model_id) = body
        .model
        .split_once('/')
        .filter(|(provider, model)| !provider.is_empty() && !model.is_empty())
        .ok_or_else(|| ApiFailure::bad_request("model must use provider/model format"))?;
    if !body.reasoning_effort.is_empty()
        && !matches!(
            body.reasoning_effort.as_str(),
            "none" | "minimal" | "low" | "medium" | "high" | "xhigh"
        )
    {
        return Err(ApiFailure::bad_request("unsupported reasoning effort"));
    }

    let client = responses_client(provider_id).await.map_err(provider_failure)?;
    let request_context = background_request_context(&body);
    // A provider retry already has a durable prompt.  Do not compact across
    // that prompt before replay: the retry path must preserve its exact
    // durable boundary and must never manufacture a second prompt.
    if retry.is_none() {
        auto_compaction::before_user_append(&state.sessions, &client, &owner, id,
            provider_id, model_id, &request_context, &body.text).await?;
    }
    let user_message = if let Some(retry) = retry {
        if retry.child_id != id || retry.generation == 0 || state.sessions.has_tool_admissions(id).await.map_err(ApiFailure::internal)? {
            return Err(ApiFailure::bad_request("retry refused: child session has tool admissions"));
        }
        let message = state.sessions.messages(id, MAX_RESPONSES_INPUT_MESSAGES).await
            .map_err(ApiFailure::internal)?
            .into_iter()
            .find(|message| message.id == retry.user_message_id)
            .ok_or_else(|| ApiFailure::bad_request("retry message is not a durable session message"))?;
        if message.role != MessageRole::User {
            return Err(ApiFailure::bad_request("retry message is not a user message"));
        }
        let PayloadRef::Inline { text } = &message.body else {
            return Err(ApiFailure::bad_request("retry message payload is not inline"));
        };
        if text.as_str() != body.text.as_str() {
            return Err(ApiFailure::bad_request("retry prompt does not match durable user message"));
        }
        message
    } else {
        let (turn_files, turn_skills) = resolve_turn_chips(&state, id, &body).await?;
        let message = state.sessions.append_user_prompt(id, body.text, turn_files, turn_skills).await.map_err(ApiFailure::internal)?;
        let _ = events.publish(event_bus::ServerEvent::MessageStored { session: id, message_id: message.id });
        message
    };
    let user_message_id = user_message.id;
    let (mut input, compaction_window) = checkpoint_provider_history(
        &state.sessions,
        id,
        &body.model,
        MAX_RESPONSES_INPUT_MESSAGES - usize::from(body.agent_prompt.is_some()),
        MAX_RESPONSES_INPUT_BYTES.saturating_sub(body.agent_prompt.as_ref().map_or(0, String::len)),
    )
    .await
    ?;
    if let Some(prompt) = body.agent_prompt.as_ref() {
        input.insert(0, ResponsesItem::Text { role: ResponsesRole::System, content: prompt.clone() });
    }
    let memory_usage = memory_http::prepend_with_usage(&state, id, model_id, &mut input).await?;

    // Agentic loop setup: advertise tools only when turn-tool execution is
    // explicitly enabled (OPENCODE_RK_TURN_TOOLS). The list is deny-by-default:
    // an advertised tool is executable, an unadvertised one is not.
    let mut turn_tools = turn_tool_config();
    if children.is_child(id) { turn_tools.retain(|name| name != "task"); }
    if body.read_only {
        turn_tools.retain(|name| matches!(name.as_str(), "read" | "grep" | "glob" | "websearch" | "webfetch"));
    }
    let mcp_registry = children.mcp_registry();
    let mcp_defs = if body.read_only { Vec::new() } else {
        mcp_context::effective_tools(&mcp_registry, id, &state.sessions).await.map_err(ApiFailure::internal)?
    };
    let registry = ToolRegistry::new();
    let mut tools: Vec<ResponsesTool> = registry
        .list()
        .into_iter()
        .filter(|tool| turn_tools.contains(&tool.id))
        .map(|tool| {
            ResponsesTool::function(
                tool.id.clone(),
                tool.description.clone(),
                tool.input_schema.clone(),
            )
        })
        .collect();
    if turn_tools.iter().any(|name| name == "task") { tools.push(task_children::schema()); }
    if turn_tools.iter().any(|name| name == "todowrite") { tools.push(todo_tool::schema()); }
    if turn_tools.iter().any(|name| name == "question") { tools.push(question_tool::schema()); }
    for tool in &mcp_defs {
        tools.push(ResponsesTool::function(tool.name.clone(), tool.description.clone(), tool.input_schema.clone()));
        turn_tools.push(tool.name.clone());
    }
    let max_steps = std::env::var("OPENCODE_RK_TURN_MAX_STEPS")
        .ok()
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|steps| *steps > 0)
        .unwrap_or(MAX_TURN_STEPS);
    let history_items = input;
    let mcp_names: Vec<String> = mcp_defs.iter().map(|tool| tool.name.clone()).collect();
    let capacity_tokens = state.catalog.model(provider_id, model_id).ok().and_then(|model| model.context_window);
    let usage_input = context_accounting::capture_assembled_request(
        &body.model, capacity_tokens, &history_items, &tools,
        !memory_usage.paths.is_empty(), &mcp_names, &memory_usage.paths,
        memory_usage.paths_truncated, compaction_window.is_some());
    context_accounting::publish_usage_report(id, &usage_input, None);

    let mut child_stop = child_stop;
    let mut owner_cancelled = owner.cancellation_receiver();
    if child_stop.as_mut().is_some_and(|stop| *stop.borrow_and_update())
        || *owner_cancelled.borrow_and_update()
    {
        return Err(ApiFailure { status: StatusCode::BAD_GATEWAY, code: "cancelled", message: "turn cancelled".into() });
    }
    let provider_client = client.clone();
    let provider_result = tokio::select! {
        biased;
        _ = async { if let Some(stop) = child_stop.as_mut() { let _ = stop.changed().await; } else { std::future::pending::<()>().await; } } => return Err(ApiFailure { status: StatusCode::BAD_GATEWAY, code: "cancelled", message: "turn cancelled".into() }),
        _ = owner_cancelled.changed() => return Err(ApiFailure { status: StatusCode::BAD_GATEWAY, code: "cancelled", message: "turn cancelled".into() }),
        result = async {
            match compaction_window.as_ref() {
                Some(window) => provider_client.stream_with_compaction_window(model_id, &body.reasoning_effort, window, &history_items, &tools).await,
                None => provider_client.stream_with_tools(model_id, &body.reasoning_effort, &history_items, &tools).await,
            }
        } => result,
    };
    let provider = provider_result.map_err(provider_failure)?;

    let turn_forms = children.forms();
    let stream = stream::unfold(
        TurnStreamState {
            app: state.clone(),
            children,
            qualified_model: body.model.clone(),
            client,
            provider,
            sessions: state.sessions,
            session_id: id,
            user_message: Some(user_message),
            turn_message_id: user_message_id,
            assistant_text: String::new(),
            delta_seq: 0,
            reasoning_summary: String::new(),
            stage: TurnStreamStage::User,
            _permit: permit,
            owner: Arc::clone(&owner),
            events,
            forms: turn_forms,
            tools,
            enabled_tools: turn_tools,
            broker,
            file_tool,
            history_items,
            usage_input,
            compaction_window,
            agent_prompt: body.agent_prompt,
            loop_control: LoopController::with_cap(max_steps),
            pending_calls: Vec::new(),
            executed_outputs: Vec::new(),
            emit_cursor: 0,
            model: model_id.to_owned(),
            reasoning_effort: body.reasoning_effort.clone(),
            forced_stop: None,
            stop_after_outputs: false,
            _agent_plan: AgentExecutor::new(vec![
                opencode_rk_agents::agent_executor::LoopStep::ProviderCall,
                opencode_rk_agents::agent_executor::LoopStep::ToolDispatch,
                opencode_rk_agents::agent_executor::LoopStep::PolicyCheck,
                opencode_rk_agents::agent_executor::LoopStep::Settle,
            ])
            .expect("fixed 4-step turn plan fits agent executor capacity"),
            round_ordinal: 0,
            mcp_registry,
            read_only: body.read_only,
            stream_timing: StreamTiming::started(Instant::now()),
        },
        |mut state| async move {
            loop {
                match state.stage {
                    TurnStreamStage::User => {
                        state.stage = TurnStreamStage::Provider;
                        let message = state
                            .user_message
                            .take()
                            .expect("stream user message is emitted once");
                        return Some((
                            Ok::<Bytes, Infallible>(ndjson(json!({
                                "type": "user_message",
                                "message": message,
                            }))),
                            state,
                        ));
                    }
                    TurnStreamStage::Provider => {
                        if state.owner.is_cancelled() {
                            return None;
                        }
                        let mut cancelled = state.owner.cancellation_receiver();
                        let event = tokio::select! {
                            biased;
                            _ = cancelled.changed() => {
                                return None;
                            }
                            event = state.provider.next_event() => event,
                        };
                        match event {
                            Ok(Some(ResponsesStreamEvent::OutputTextDelta(delta))) => {
                                state.stream_timing.note_streamed(Instant::now());
                                state.assistant_text.push_str(&delta);
                                state.delta_seq += 1;
                                return Some((
                                    Ok::<Bytes, Infallible>(ndjson(json!({
                                        "type": "assistant_delta",
                                        "delta": delta,
                                        "seq": state.delta_seq,
                                    }))),
                                    state,
                                ));
                            }
                            Ok(Some(ResponsesStreamEvent::ReasoningSummaryDelta(delta))) => {
                                state.stream_timing.note_streamed(Instant::now());
                                state.reasoning_summary.push_str(&delta);
                                return Some((
                                    Ok::<Bytes, Infallible>(ndjson(json!({
                                        "type": "reasoning_summary_delta",
                                        "delta": delta,
                                    }))),
                                    state,
                                ));
                            }
                            Ok(Some(ResponsesStreamEvent::FunctionCall {
                                call_id,
                                name,
                                arguments,
                            })) => {
                                state.stream_timing.note_streamed(Instant::now());
                                if state.pending_calls.len() >= MAX_PENDING_TURN_CALLS {
                                    state.stage = TurnStreamStage::Done;
                                    return Some((
                                        Ok::<Bytes, Infallible>(stream_error(
                                            "bad_gateway",
                                            "provider tool batch exceeds the replay bound",
                                        )),
                                        state,
                                    ));
                                }
                                state.pending_calls.push(RequestedCall {
                                    call_id: call_id.clone(),
                                    name: name.clone(),
                                    arguments: arguments.clone(),
                                });
                                return Some((
                                    Ok::<Bytes, Infallible>(ndjson(json!({
                                        "type": "tool_call",
                                        "call_id": call_id,
                                        "name": name,
                                        "arguments": if name == "write" { "{}" } else { arguments.as_str() },
                                    }))),
                                    state,
                                ));
                            }
                            Ok(Some(ResponsesStreamEvent::Completed { stop_reason })) => {
                                state.stream_timing.close_round();
                                context_accounting::publish_usage_report(
                                    state.session_id,
                                    &state.usage_input,
                                    state.provider.usage().map(|usage| usage.input_tokens),
                                );
                                // Terminal provider event: either the turn ends
                                // here or the accumulated tool calls execute and
                                // the loop continues with the next round.
                                if !state.pending_calls.is_empty() {
                                    if !state.loop_control.can_start_next_round() {
                                        let stop = TurnStop::MaxSteps {
                                            steps: state.loop_control.max_steps(),
                                        };
                                        state.stage = TurnStreamStage::NextRound;
                                        state.forced_stop = Some(stop);
                                        continue;
                                    }
                                    state.stage = TurnStreamStage::Executing;
                                    continue;
                                }
                                let stop = match stop_reason {
                                    ResponsesStopReason::Completed => TurnStop::Completed,
                                    ResponsesStopReason::Incomplete { reason } => {
                                        TurnStop::Incomplete { reason }
                                    }
                                };
                                let assistant_text = std::mem::take(&mut state.assistant_text);
                                let reasoning_summary =
                                    std::mem::take(&mut state.reasoning_summary);
                                let stop_reason = stop.as_str();
                                let persisted_summary =
                                    (!reasoning_summary.is_empty()).then_some(reasoning_summary);
                                let streamed_ms = state.stream_timing.streamed_ms();
                                match state
                                    .sessions
                                    .append_assistant_with_reasoning_and_execution(
                                        state.session_id,
                                        assistant_text,
                                        persisted_summary.clone(),
                                        Some(turn_execution(
                                            &state.qualified_model,
                                            Some(stop_reason.as_str()),
                                            state.provider.usage(),
                                            streamed_ms,
                                        )),
                                    )
                                    .await
                                {
                                    Ok(message) => {
                                        let _ = state.events.publish(
                                            event_bus::ServerEvent::MessageStored {
                                                session: state.session_id,
                                                message_id: message.id,
                                            },
                                        );
                                        state.stage = TurnStreamStage::Done;
                                        if stop == TurnStop::Completed {
                                            let request_context = auto_compaction::request_context(
                                                state.agent_prompt.as_deref(),
                                                &state.reasoning_effort,
                                            );
                                            auto_compaction::schedule_after_successful_turn(
                                                &state.sessions,
                                                &state.client,
                                                &state.owner,
                                                state.session_id,
                                                state.qualified_model.split_once('/').map_or("", |(p, _)| p),
                                                &state.model,
                                                state.provider.usage(),
                                                &request_context,
                                            )
                                            .await;
                                        }
                                        return Some((
                                            Ok::<Bytes, Infallible>(ndjson(json!({
                                                "type": "assistant_message",
                                                "message": message,
                                                // The producing model of this turn travels with its usage so the
                                                // UI resolves the denominator from the turn's own identity
                                                // (`packages/tui/src/util/session.ts:46-66`), never from the
                                                // currently selected model. An unqualified model yields `null`.
                                                "model": state.qualified_model.split_once('/').map(|(provider, model_id)| json!({
                                                    "id": model_id,
                                                    "providerID": provider,
                                                })),
                                                "reasoning_summary": persisted_summary,
                                                "usage": state.provider.usage(),
                                                "stop_reason": stop_reason,
                                                "streamed_ms": streamed_ms,
                                            }))),
                                            state,
                                        ));
                                    }
                                    Err(error) => {
                                        state.stage = TurnStreamStage::Done;
                                        return Some((
                                            Ok::<Bytes, Infallible>(stream_error(
                                                "internal_error",
                                                error.to_string(),
                                            )),
                                            state,
                                        ));
                                    }
                                }
                            }
                            Ok(None) => {
                                state.stage = TurnStreamStage::Done;
                                return Some((
                                    Ok::<Bytes, Infallible>(stream_error(
                                        "bad_gateway",
                                        "provider stream ended before completion",
                                    )),
                                    state,
                                ));
                            }
                            Err(error) => {
                                    let code = provider_stream_code(&error);
                                    let failure = provider_failure(error);
                                // STATE-003 real producer: when a retryable
                                // provider failure carries a GENUINE deadline,
                                // record a durable `message.retry` and publish
                                // `MessageStored` so `/messages` and live
                                // subscribers see it. No deadline is invented:
                                // a bare error yields None and keeps its real
                                // error line. The marker role is filtered from
                                // provider replay, so the next round is clean.
                                if retryable_stream_code(code) {
                                    if let Some(deadline) =
                                        retry_deadline_from_error(&failure.message, unix_now_ms())
                                    {
                                        let attempt = state.round_ordinal.saturating_add(1) as u64;
                                        let _ = append_retry_message(
                                            &state.app,
                                            &state.events,
                                            state.session_id,
                                            attempt,
                                            &failure.message,
                                            deadline,
                                        )
                                        .await;
                                    }
                                }
                                state.stage = TurnStreamStage::Done;
                                return Some((
                                    Ok::<Bytes, Infallible>(stream_error(
                                        code,
                                        failure.message,
                                    )),
                                    state,
                                ));
                            }
                        }
                    }
                    TurnStreamStage::Executing => {
                        // One round = one provider stream + at most one
                        // tool dispatch batch. The budget was checked at
                        // the completed event; consume it here.
                        let _ = state.loop_control.begin_round();
                        let executor = ToolExecutor::new()
                            .with_cwd(
                                state
                                    .file_tool
                                    .project_root_path()
                                    .expect("turn file capability is rooted"),
                            )
                            .with_broker(state.broker.clone());
                        let batch = std::mem::take(&mut state.pending_calls);
                        let admissions: Result<Vec<_>, SessionError> = batch
                            .iter()
                            .map(|call| {
                                let body = PayloadRef::inline(format!("[{}] pending", call.name))
                                    .map_err(|error| {
                                    SessionError::Contract(error.to_string())
                                })?;
                                Ok(ToolCallAdmission {
                                    call_id: call.call_id.clone(),
                                    name: call.name.clone(),
                                    arguments: call.arguments.clone(),
                                    message: MessageRecord {
                                        id: MessageId::new(),
                                        session_id: state.session_id,
                                        role: MessageRole::Tool,
                                        body,
                                        created_at: Timestamp::now(),
                                        files: Vec::new(),
                                        skills: Vec::new(),
                                    },
                                })
                            })
                            .collect();
                        let admissions = match admissions {
                            Ok(calls) => calls,
                            Err(error) => {
                                state.stage = TurnStreamStage::Done;
                                return Some((
                                    Ok::<Bytes, Infallible>(stream_error(
                                        "internal_error",
                                        error.to_string(),
                                    )),
                                    state,
                                ));
                            }
                        };
                        let message_ids: Vec<_> =
                            admissions.iter().map(|call| call.message.id).collect();
                        let round = ToolRound {
                            round_id: format!(
                                "round-{}-{}",
                                state.turn_message_id, state.round_ordinal
                            ),
                            session_id: state.session_id,
                            turn_message_id: state.turn_message_id,
                            round_ordinal: state.round_ordinal,
                            // The pending-call byte/count gate bounds this conversion.
                            expected_pairs: batch.len() as u32,
                        };
                        // Admission is one transaction for ALL calls, including
                        // denied/overflow outputs. No tool runs before it commits.
                        if let Err(error) = state
                            .sessions
                            .admit_tool_round(round.clone(), admissions)
                            .await
                        {
                            state.stage = TurnStreamStage::Done;
                            return Some((
                                Ok::<Bytes, Infallible>(stream_error(
                                    "internal_error",
                                    format!("failed to admit tool round: {error}"),
                                )),
                                state,
                            ));
                        }
                        state.round_ordinal = state.round_ordinal.saturating_add(1);
                        let mut round_outputs: Vec<CallOutputItem> = Vec::new();
                        for (index, (call, message_id)) in
                            batch.into_iter().zip(message_ids).enumerate()
                        {
                            let permitted = state.enabled_tools.contains(&call.name);
                            let mut stop_after_output = false;
                            let mut explicit_success = None;
                            let raw_output = if state.owner.is_cancelled() {
                                "error: call not executed because turn was cancelled".to_owned()
                            } else if state.stop_after_outputs {
                                "error: call not executed after an earlier permission rejection"
                                    .to_owned()
                            } else if index >= MAX_CALLS_PER_ROUND {
                                format!(
                                    "error: step budget per round exceeded (max {MAX_CALLS_PER_ROUND} calls); call not executed"
                                )
                            } else if permitted {
                                if call.name.starts_with("mcp_") {
                                    match serde_json::from_str::<Value>(&call.arguments) {
                                        Ok(arguments) => match mcp_context::execute(&state.mcp_registry, &state.sessions, state.session_id, &state.owner, &state.broker, state.turn_message_id, &call.call_id, &call.name, arguments).await {
                                            Ok((output, success)) => { explicit_success = Some(success); output }
                                            Err(_) => { explicit_success = Some(false); "error: MCP call unavailable".to_owned() }
                                        },
                                        Err(_) => { explicit_success = Some(false); "error: invalid tool JSON arguments".to_owned() }
                                    }
                                } else if call.name == "task" {
                                    let outcome = task_children::execute(
                                        state.app.clone(), state.children.clone(), state.events.clone(),
                                        &state.owner, &state.broker, state.turn_message_id, &call,
                                        &state.qualified_model,
                                        state.file_tool.project_root_path().expect("turn file capability is rooted"),
                                    ).await;
                                    stop_after_output = outcome.stop_after_outputs;
                                    explicit_success = Some(outcome.success);
                                    outcome.output
                                } else if call.name == "todowrite" {
                                    let outcome = todo_tool::execute(&state.app, &state.events, &state.owner,
                                        &state.broker, state.turn_message_id, &call.call_id, &call.arguments).await;
                                    stop_after_output = outcome.stop_after_outputs;
                                    explicit_success = Some(outcome.success);
                                    outcome.output
                                } else if call.name == "question" {
                                    let outcome = question_tool::execute(&state.events, &state.forms,
                                        &state.owner, &state.broker, state.turn_message_id, &call.call_id, &call.arguments).await;
                                    stop_after_output = outcome.stop_after_outputs;
                                    explicit_success = Some(outcome.success);
                                    outcome.output
                                } else if call.name == "write" {
                                    let outcome = execute_write(
                                        &call.arguments,
                                        &state.broker,
                                        &state.file_tool,
                                        &state.owner,
                                        state.turn_message_id,
                                        &call.call_id,
                                        state.children.can_continue_after_write_rejection(state.session_id),
                                    )
                                    .await;
                                    stop_after_output = outcome.stop_after_outputs;
                                    outcome.output
                                } else {
                                    match serde_json::from_str::<Value>(&call.arguments) {
                                        Ok(arguments) => {
                                            let outcome = execute_native_tool(
                                                opencode_rk_tools::executor::ToolCall::new(
                                                    &call.call_id,
                                                    &call.name,
                                                    arguments,
                                                ),
                                                &executor,
                                                &state.broker,
                                                &state.owner,
                                                state.turn_message_id,
                                            )
                                            .await;
                                            stop_after_output = outcome.stop_after_outputs;
                                            explicit_success = Some(outcome.success);
                                            outcome.output
                                        }
                                        Err(_) => {
                                            explicit_success = Some(false);
                                            "error: invalid tool JSON arguments".to_owned()
                                        }
                                    }
                                }
                            } else {
                                format!(
                                    "error: tool '{}' is not permitted by turn policy (enable via OPENCODE_RK_TURN_TOOLS)",
                                    call.name
                                )
                            };
                            let (bounded, persisted) =
                                native_result_payload(&raw_output, explicit_success);
                            // Persist the real output before exposing its event:
                            // a disconnected reader cannot discard a completed pair.
                            if let Err(error) = state
                                .sessions
                                .persist_tool_output(
                                    round.clone(),
                                    index as u64,
                                    persisted,
                                    message_id,
                                )
                                .await
                            {
                                state.stage = TurnStreamStage::Done;
                                return Some((
                                    Ok::<Bytes, Infallible>(stream_error(
                                        "internal_error",
                                        format!("failed to persist tool output: {error}"),
                                    )),
                                    state,
                                ));
                            }
                            if !state.owner.is_cancelled() && !state.stop_after_outputs {
                                round_outputs.push(CallOutputItem {
                                    call_id: call.call_id.clone(),
                                    name: call.name,
                                    output: bounded,
                                    success: explicit_success,
                                });
                            }
                            if stop_after_output {
                                state.stop_after_outputs = true;
                            }
                        }
                        if state.owner.is_cancelled() {
                            return None;
                        }
                        state.executed_outputs = round_outputs;
                        state.stage = TurnStreamStage::EmitOutputs;
                        continue;
                    }
                    TurnStreamStage::EmitOutputs => {
                        if state.emit_cursor < state.executed_outputs.len() {
                            let item = state.executed_outputs[state.emit_cursor].clone();
                            state.emit_cursor += 1;
                            return Some((
                                Ok::<Bytes, Infallible>(ndjson(json!({
                                    "type": "tool_output",
                                    "call_id": item.call_id,
                                    "name": item.name,
                                     "output": item.output,
                                     "success": item.success,
                                     "is_error": item.success.map(|success|!success),
                                }))),
                                state,
                            ));
                        }
                        state.emit_cursor = 0;
                        if state.stop_after_outputs {
                            state.stop_after_outputs = false;
                            state.forced_stop = Some(TurnStop::Completed);
                        }
                        state.stage = TurnStreamStage::NextRound;
                        continue;
                    }
                    TurnStreamStage::NextRound => {
                        state.executed_outputs.clear();
                        if let Some(stop) = state.forced_stop.take() {
                            let assistant_text = std::mem::take(&mut state.assistant_text);
                            let reasoning_summary = std::mem::take(&mut state.reasoning_summary);
                            let persisted_summary =
                                (!reasoning_summary.is_empty()).then_some(reasoning_summary);
                            let streamed_ms = state.stream_timing.streamed_ms();
                            match state
                                .sessions
                                .append_assistant_with_reasoning_and_execution(
                                    state.session_id,
                                    assistant_text,
                                    persisted_summary.clone(),
                                    // This frame carries no `usage` (it mirrors the
                                    // round's terminal stop), so only the stop is
                                    // recorded as a fact.
                                    Some(turn_execution(
                                        &state.qualified_model,
                                        Some(stop.as_str().as_str()),
                                        None,
                                        streamed_ms,
                                    )),
                                )
                                .await
                            {
                                Ok(message) => {
                                    state.stage = TurnStreamStage::Done;
                                    return Some((
                                        Ok::<Bytes, Infallible>(ndjson(json!({
                                            "type": "assistant_message",
                                            "message": message,
                                            "reasoning_summary": persisted_summary,
                                            "stop_reason": stop.as_str(),
                                            "streamed_ms": streamed_ms,
                                        }))),
                                        state,
                                    ));
                                }
                                Err(error) => {
                                    state.stage = TurnStreamStage::Done;
                                    return Some((
                                        Ok::<Bytes, Infallible>(stream_error(
                                            "internal_error",
                                            error.to_string(),
                                        )),
                                        state,
                                    ));
                                }
                            }
                        }
                        // Next provider round: reload typed history from storage
                        // to ensure accurate replay across restarts.
                        let (mut history_items, compaction_window) = match checkpoint_provider_history(
                            &state.sessions,
                            state.session_id,
                            &state.qualified_model,
                            MAX_RESPONSES_INPUT_MESSAGES - usize::from(state.agent_prompt.is_some()),
                            MAX_RESPONSES_INPUT_BYTES.saturating_sub(state.agent_prompt.as_ref().map_or(0, String::len)),
                        )
                        .await
                        {
                            Ok(items) => items,
                            Err(error) => {
                                state.stage = TurnStreamStage::Done;
                                return Some((
                                    Ok::<Bytes, Infallible>(stream_error(
                                        error.code,
                                        format!("failed to reload typed history: {}", error.message),
                                    )),
                                    state,
                                ));
                            }
                        };
                        if let Some(prompt) = state.agent_prompt.as_ref() {
                            history_items.insert(0, ResponsesItem::Text { role: ResponsesRole::System, content: prompt.clone() });
                        }
                        let memory_usage = match memory_http::prepend_with_usage(
                            &state.app, state.session_id, &state.model, &mut history_items,
                        ).await {
                            Ok(usage) => usage,
                            Err(error) => {
                                state.stage = TurnStreamStage::Done;
                                return Some((Ok::<Bytes, Infallible>(stream_error(error.code, error.message)), state));
                            }
                        };
                        state.history_items = history_items;
                        state.compaction_window = compaction_window;
                        // Re-project and replace MCP definitions before both capture and dispatch.
                        let mut mcp_names = Vec::new();
                        if !state.read_only {
                            let defs = match mcp_context::effective_tools(&state.mcp_registry, state.session_id, &state.sessions).await {
                                Ok(defs) => defs,
                                Err(_) => { state.stage = TurnStreamStage::Done; return None; }
                            };
                            mcp_names = defs.iter().map(|def| def.name.clone()).collect();
                            state.tools.retain(|tool| !tool.name.starts_with("mcp_"));
                            state.enabled_tools.retain(|name| !name.starts_with("mcp_"));
                            for def in defs {
                                state.tools.push(ResponsesTool::function(
                                    def.name.clone(), def.description, def.input_schema,
                                ));
                                state.enabled_tools.push(def.name);
                            }
                        }
                        let (provider_id, model_id) = state.qualified_model.split_once('/').unwrap_or(("", ""));
                        let capacity_tokens = state.app.catalog.model(provider_id, model_id).ok().and_then(|model| model.context_window);
                        state.usage_input = context_accounting::capture_assembled_request(
                            &state.qualified_model, capacity_tokens, &state.history_items, &state.tools,
                            !memory_usage.paths.is_empty(), &mcp_names, &memory_usage.paths,
                            memory_usage.paths_truncated, state.compaction_window.is_some());
                        context_accounting::publish_usage_report(state.session_id, &state.usage_input, None);
                        // A disconnected child response is still drained by the
                        // owned producer, but explicit cancellation must also
                        // interrupt a provider request between tool rounds.
                        // Otherwise task_children::stop waits forever for this
                        // producer to release its TurnExecutionPermit.
                        // Create the receiver BEFORE the is_cancelled check: a
                        // new watch receiver sees only subsequent changes, so
                        // a cancellation arriving in the TOCTOU gap between a
                        // separate is_cancelled() call and receiver creation
                        // would otherwise start stream_with_tools unguarded.
                        let mut cancelled = state.owner.cancellation_receiver();
                        if *cancelled.borrow_and_update() {
                            state.stage = TurnStreamStage::Done;
                            return None;
                        }
                        let next_provider = tokio::select! {
                            biased;
                            _ = cancelled.changed() => None,
                            result = async {
                                match state.compaction_window.as_ref() {
                                    Some(window) => state.client.stream_with_compaction_window(
                                        &state.model, &state.reasoning_effort, window, &state.history_items, &state.tools,
                                    ).await,
                                    None => state.client.stream_with_tools(
                                        &state.model, &state.reasoning_effort, &state.history_items, &state.tools,
                                    ).await,
                                }
                            } => Some(result),
                        };
                        let Some(next_provider) = next_provider else {
                            state.stage = TurnStreamStage::Done;
                            return None;
                        };
                        match next_provider {
                            Ok(next_stream) => {
                                if *cancelled.borrow_and_update() {
                                    return None;
                                }
                                state.provider = next_stream;
                                state.stream_timing.open_round(Instant::now());
                                state.stage = TurnStreamStage::Provider;
                                continue;
                            }
                            Err(error) => {
                                state.stage = TurnStreamStage::Done;
                                let code = provider_stream_code(&error);
                                let failure = provider_failure(error);
                                // STATE-003: same genuine-deadline-only retry
                                // producer as the parallel provider-round error
                                // branch. A bare error records nothing.
                                if retryable_stream_code(code) {
                                    if let Some(deadline) =
                                        retry_deadline_from_error(&failure.message, unix_now_ms())
                                    {
                                        let attempt = state.round_ordinal.saturating_add(1) as u64;
                                        let _ = append_retry_message(
                                            &state.app,
                                            &state.events,
                                            state.session_id,
                                            attempt,
                                            &failure.message,
                                            deadline,
                                        )
                                        .await;
                                    }
                                }
                                return Some((
                                    Ok::<Bytes, Infallible>(stream_error(
                                        code,
                                        failure.message,
                                    )),
                                    state,
                                ));
                            }
                        }
                    }
                    TurnStreamStage::Done => {
                        // TAB-21: the streamed turn's terminal point records
                        // the idle transition (`projector.ts:423-447`).
                        let _ = state
                            .sessions
                            .mark_idle(state.session_id, Timestamp::now())
                            .await;
                        return None;
                    }
                }
            }
        },
    );

    // Keep execution/settlement owned by a bounded producer rather than by the
    // HTTP response body. A disconnected client stops receiving events but
    // cannot cancel a tool output persistence future midway through a typed
    // admission batch. The task exits only after the stream has durably settled
    // its admitted calls and dropped the turn permit.
    let (event_tx, event_rx) = tokio::sync::mpsc::channel::<Result<Bytes, Infallible>>(16);
    tokio::spawn(async move {
        let mut stream = Box::pin(stream);
        while let Some(event) = stream.next().await {
            if event_tx.send(event).await.is_err() {
                while stream.next().await.is_some() {}
                break;
            }
        }
    });
    let response_stream = stream::unfold(event_rx, |mut receiver| async move {
        receiver.recv().await.map(|event| (event, receiver))
    });

    let response = (
        StatusCode::CREATED,
        [
            (header::CONTENT_TYPE, "application/x-ndjson"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        Body::from_stream(response_stream),
    )
        .into_response();
    Ok((response, user_message_id, owner))
    })
}

fn ndjson(value: Value) -> Bytes {
    let mut bytes = serde_json::to_vec(&value).expect("stream event serialization");
    bytes.push(b'\n');
    Bytes::from(bytes)
}

fn stream_error(code: &'static str, message: impl Into<String>) -> Bytes {
    ndjson(json!({
        "type": "error",
        "code": code,
        "message": message.into(),
    }))
}

/// Convert a `HistoryItem` from typed storage into a `ResponsesItem` for
/// provider requests. Reconstructs function_call and function_call_output
/// items from typed tool records, and plain text items from message rows.
fn history_item_to_responses_item(item: HistoryItem) -> Result<ResponsesItem, SessionError> {
    match item {
        HistoryItem::Message(message) => {
            let role = match message.role {
                MessageRole::System => ResponsesRole::System,
                MessageRole::User => ResponsesRole::User,
                MessageRole::Assistant => ResponsesRole::Assistant,
                MessageRole::Tool => {
                    return Err(SessionError::Contract("unlinked tool history".to_owned()));
                }
                MessageRole::Compaction => {
                    return Err(SessionError::Contract(
                        "compaction marker cannot enter provider history".to_owned(),
                    ));
                }
            };
            let PayloadRef::Inline { text } = &message.body else {
                return Err(SessionError::Contract("unresolved blob history".to_owned()));
            };
            Ok(ResponsesItem::Text {
                role,
                content: text.clone(),
            })
        }
        HistoryItem::Tool(typed) => {
            if typed.kind == "call" {
                Ok(ResponsesItem::FunctionCall {
                    call_id: typed.call_id,
                    name: typed.name,
                    arguments: typed.payload,
                })
            } else if typed.kind == "output" {
                Ok(ResponsesItem::FunctionCallOutput {
                    call_id: typed.call_id,
                    output: typed.payload,
                })
            } else {
                Err(SessionError::Contract(
                    "invalid typed tool record kind".to_owned(),
                ))
            }
        }
    }
}

/// Load bounded typed history from storage for provider continuation/restart.
/// Returns `ResponsesItem` entries reconstructed from both regular messages
/// and typed tool records, ordered by insertion order.
async fn checkpoint_provider_history(
    sessions: &SessionService,
    session_id: SessionId,
    qualified_model: &str,
    max_items: usize,
    max_bytes: usize,
) -> Result<(Vec<ResponsesItem>, Option<ResponsesCompactionWindow>), ApiFailure> {
    let checkpoint = sessions.compaction_checkpoint(session_id).await.map_err(ApiFailure::internal)?;
    let Some(checkpoint) = checkpoint else {
        return bounded_typed_history(sessions, session_id, max_items, max_bytes).await
            .map(|items| (items, None)).map_err(ApiFailure::internal);
    };
    let selection = sessions.context_selection(session_id).await.map_err(ApiFailure::internal)?;
    if selection.checkpoints.contains(&checkpoint.boundary_message_id) {
        let input = sessions.bounded_context_history(session_id, Some(checkpoint.boundary_message_id), max_items, max_bytes)
            .await.map_err(ApiFailure::internal)?.into_iter().map(history_item_to_responses_item)
            .collect::<Result<Vec<_>,_>>().map_err(ApiFailure::internal)?;
        return Ok((input, None));
    }
    let (provider, model) = qualified_model.split_once('/')
        .ok_or_else(|| ApiFailure::bad_request("model must use provider/model format"))?;
    if checkpoint.provider_id != provider || checkpoint.model_id != model {
        return Err(ApiFailure::unprocessable("compaction checkpoint belongs to a different provider/model"));
    }
    let input = sessions.bounded_context_history(session_id, Some(checkpoint.boundary_message_id), max_items, max_bytes)
        .await.map_err(ApiFailure::internal)?.into_iter().map(history_item_to_responses_item)
        .collect::<Result<Vec<_>, _>>().map_err(ApiFailure::internal)?;
    let value: Value = serde_json::from_str(&checkpoint.window_json).map_err(ApiFailure::internal)?;
    if fallback_compaction::is_checkpoint(&value) {
        let mut restored = fallback_compaction::restore(value)?;
        restored.extend(input);
        opencode_rk_providers::responses::responses_request_payload(model, "", &restored, &[], false)
            .map_err(provider_failure)?;
        return Ok((restored, None));
    }
    let window = ResponsesCompactionWindow {
        id: value["id"].as_str().ok_or_else(|| ApiFailure::internal("invalid compaction checkpoint"))?.to_owned(),
        created_at: value["created_at"].as_u64().ok_or_else(|| ApiFailure::internal("invalid compaction checkpoint"))?,
        usage: value.get("usage").filter(|v| !v.is_null()).cloned(),
        output: value["output"].as_array().ok_or_else(|| ApiFailure::internal("invalid compaction checkpoint"))?.clone(),
    };
    Ok((input, Some(window)))
}

async fn bounded_typed_history(
    sessions: &SessionService,
    session_id: SessionId,
    max_items: usize,
    max_bytes: usize,
) -> Result<Vec<ResponsesItem>, SessionError> {
    let items = sessions
        .bounded_context_history(session_id, None, max_items, max_bytes)
        .await?;
    items
        .into_iter()
        .map(history_item_to_responses_item)
        .collect()
}

fn provider_failure(error: ResponsesError) -> ApiFailure {
    match error {
        ResponsesError::MissingCredential(_)
        | ResponsesError::InvalidConfig(_)
        | ResponsesError::UnsupportedProtocol(_) => {
            ApiFailure::service_unavailable(error.to_string())
        }
        ResponsesError::OAuthRefresh(_) => {
            ApiFailure::service_unavailable("provider authentication unavailable")
        }
        ResponsesError::EmptyModel
        | ResponsesError::UnsupportedReasoningEffort(_)
        | ResponsesError::TooManyMessages { .. }
        | ResponsesError::InputTooLarge { .. } => ApiFailure::bad_request(error.to_string()),
        ResponsesError::Request(_)
        | ResponsesError::Upstream { .. }
        | ResponsesError::ResponseTooLarge { .. }
        | ResponsesError::InvalidJson(_)
        | ResponsesError::EmptyOutput
        | ResponsesError::OutputTooLarge { .. }
        | ResponsesError::ReasoningSummaryTooLarge { .. }
        | ResponsesError::UnsupportedStreamEvent(_)
        | ResponsesError::StreamFailed { .. }
        | ResponsesError::UnexpectedStreamEnd => ApiFailure::bad_gateway(error.to_string()),
    }
}

#[cfg(test)]
mod provider_failure_tests {
    use super::*;

    #[test]
    fn oauth_and_protocol_admission_failures_are_service_unavailable_without_secret_body() {
        for error in [
            ResponsesError::OAuthRefresh("refresh-secret-must-not-escape".into()),
            ResponsesError::UnsupportedProtocol("unsupported-protocol".into()),
        ] {
            let failure = provider_failure(error);
            assert_eq!(failure.status, StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(failure.code, "service_unavailable");
            assert!(!failure.message.contains("refresh-secret-must-not-escape"));
        }
    }
}

fn provider_stream_code(error: &ResponsesError) -> &'static str {
    match error {
        ResponsesError::StreamFailed { code, .. } if code == "bad_gateway" => "bad_gateway",
        ResponsesError::StreamFailed { code, .. } if code == "service_unavailable" => "service_unavailable",
        ResponsesError::StreamFailed { code, .. } if code == "timeout" => "timeout",
        ResponsesError::StreamFailed { code, .. } if code == "rate_limit" || code == "rate_limited" => "rate_limited",
        ResponsesError::StreamFailed { code, .. } if code == "bad_request" => "bad_request",
        ResponsesError::StreamFailed { code, .. } if code == "unknown" => "bad_gateway",
        ResponsesError::StreamFailed { .. } => "provider_stream_failed",
        ResponsesError::UnexpectedStreamEnd => "bad_gateway",
        _ => "bad_gateway",
    }
}
fn parse_session_id(value: &str) -> Result<SessionId, ApiFailure> {
    SessionId::from_str(value).map_err(|_| ApiFailure::bad_request("invalid session id"))
}
fn parse_message_id(value: &str) -> Result<MessageId, ApiFailure> {
    MessageId::from_str(value).map_err(|_| ApiFailure::bad_request("invalid message id"))
}
fn parse_attachment_id(value: &str) -> Result<AttachmentId, ApiFailure> {
    AttachmentId::from_str(value).map_err(|_| ApiFailure::bad_request("invalid attachment id"))
}
fn parse_artifact_id(value: &str) -> Result<ArtifactId, ApiFailure> {
    ArtifactId::from_str(value).map_err(|_| ApiFailure::bad_request("invalid artifact id"))
}

/// Execution facts one completed turn actually reported. `qualified_model` is
/// the turn-scope `provider/model` string; a model without a provider prefix
/// leaves `provider_id` absent rather than inventing one.
fn turn_execution(
    qualified_model: &str,
    stop_reason: Option<&str>,
    usage: Option<opencode_rk_providers::responses::ReportedUsage>,
    streamed_ms: Option<u64>,
) -> MessageExecutionInput {
    let (provider_id, model_id) = match qualified_model.split_once('/') {
        Some((provider, model)) if !provider.is_empty() && !model.is_empty() => {
            (Some(provider.to_owned()), Some(model.to_owned()))
        }
        _ if !qualified_model.is_empty() => (None, Some(qualified_model.to_owned())),
        _ => (None, None),
    };
    MessageExecutionInput {
        provider_id,
        model_id,
        stop_reason: stop_reason.map(str::to_owned),
        input_tokens: usage.map(|usage| usage.input_tokens),
        output_tokens: usage.map(|usage| usage.output_tokens),
        cached_tokens: usage.and_then(|usage| usage.cached_tokens),
        reasoning_tokens: usage.and_then(|usage| usage.reasoning_tokens),
        streamed_ms,
    }
}

/// Wire shape of one stored [`MessageExecution`]: only the fields the producer
/// recorded, so an absent fact stays absent instead of becoming `null`/zero.
fn execution_json(fact: &opencode_rk_contracts::MessageExecution) -> Option<Value> {
    let mut object = serde_json::Map::new();
    if let Some(value) = &fact.provider_id {
        object.insert("provider_id".into(), json!(value));
    }
    if let Some(value) = &fact.model_id {
        object.insert("model_id".into(), json!(value));
    }
    if let Some(value) = &fact.stop_reason {
        object.insert("stop_reason".into(), json!(value));
    }
    if let Some(value) = fact.streamed_ms {
        object.insert("streamed_ms".into(), json!(value));
    }
    let mut usage = serde_json::Map::new();
    for (key, value) in [
        ("input_tokens", fact.input_tokens),
        ("output_tokens", fact.output_tokens),
        ("cached_tokens", fact.cached_tokens),
        ("reasoning_tokens", fact.reasoning_tokens),
    ] {
        if let Some(value) = value {
            usage.insert(key.into(), json!(value));
        }
    }
    if !usage.is_empty() {
        object.insert("usage".into(), Value::Object(usage));
    }
    (!object.is_empty()).then(|| Value::Object(object))
}

/// Attach the stored execution facts to already-serialized message rows. Rows
/// without stored facts keep no `execution` key.
async fn attach_execution(
    sessions: &SessionService,
    records: &[opencode_rk_contracts::MessageRecord],
    rows: &mut [Value],
) -> Result<(), ApiFailure> {
    if rows.is_empty() {
        return Ok(());
    }
    let facts = sessions
        .message_execution(records.iter().map(|record| record.id).collect())
        .await
        .map_err(ApiFailure::internal)?;
    if facts.is_empty() {
        return Ok(());
    }
    let by_message: std::collections::HashMap<_, _> = facts
        .iter()
        .map(|fact| (fact.message_id, fact))
        .collect();
    for row in rows.iter_mut() {
        let Some(id) = row.get("id").and_then(Value::as_str) else {
            continue;
        };
        let Ok(message_id) = parse_message_id(id) else {
            continue;
        };
        if let Some(fact) = by_message.get(&message_id).and_then(|fact| execution_json(fact)) {
            row["execution"] = fact;
        }
    }
    Ok(())
}
fn attachment_failure(error: SessionError) -> ApiFailure {
    match error {
        SessionError::NotFound(_) | SessionError::DraftAttachmentNotFound(_) => {
            ApiFailure::not_found(error.to_string())
        }
        SessionError::DraftAttachmentUnavailable
        | SessionError::DraftAttachmentTooLarge
        | SessionError::InvalidDraftAttachment => ApiFailure::unprocessable(error.to_string()),
        other => ApiFailure::internal(other),
    }
}
fn branch_failure(error: SessionError) -> ApiFailure {
    match error {
        SessionError::BranchMessageNotFound(_) => ApiFailure::not_found(error.to_string()),
        SessionError::InvalidBranchBoundary
        | SessionError::ForkHistoryTooLarge
        | SessionError::ForkDepthExceeded
        | SessionError::BranchPayloadUnsupported => ApiFailure::unprocessable(error.to_string()),
        SessionError::BranchingUnavailable => ApiFailure::service_unavailable(error.to_string()),
        other => ApiFailure::internal(other),
    }
}
fn artifact_failure(error: SessionError) -> ApiFailure {
    match error {
        SessionError::NotFound(_) | SessionError::ArtifactNotFound(_) => {
            ApiFailure::not_found(error.to_string())
        }
        SessionError::ArtifactSourceInvalid(_)
        | SessionError::ArtifactContentTooLarge
        | SessionError::ArtifactLimitExceeded
        | SessionError::InvalidArtifact => ApiFailure::unprocessable(error.to_string()),
        other => ApiFailure::internal(other),
    }
}
#[derive(Debug)]
struct ApiFailure {
    status: StatusCode,
    code: &'static str,
    message: String,
}
impl ApiFailure {
    fn bad_request(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code: "bad_request",
            message: message.into(),
        }
    }
    fn not_found(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            code: "not_found",
            message: message.into(),
        }
    }
    fn conflict(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            code: "conflict",
            message: message.into(),
        }
    }
    fn unprocessable(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            code: "unprocessable_entity",
            message: message.into(),
        }
    }
    fn too_many_requests(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::TOO_MANY_REQUESTS,
            code: "too_many_requests",
            message: message.into(),
        }
    }
    fn service_unavailable(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            code: "service_unavailable",
            message: message.into(),
        }
    }
    fn bad_gateway(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_GATEWAY,
            code: "bad_gateway",
            message: message.into(),
        }
    }
    fn internal(error: impl std::fmt::Display) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            code: "internal_error",
            message: error.to_string(),
        }
    }
}
#[derive(Serialize)]
struct ErrorBody<'a> {
    code: &'a str,
    message: &'a str,
}
impl IntoResponse for ApiFailure {
    fn into_response(self) -> Response {
        let body = ErrorBody {
            code: self.code,
            message: &self.message,
        };
        (self.status, Json(body)).into_response()
    }
}

#[cfg(test)]
mod broker_gate_tests {
    use super::*;

    #[test]
    fn tool_intent_deny_produces_denial_output_without_execute() {
        let broker = PermissionBroker::new(SecurityPolicy::lean_default("/work/project"))
            .with_permissions(opencode_rk_security::PermissionSet::new(vec![
                opencode_rk_security::PermissionRule::new(
                    "blocked-tool",
                    opencode_rk_security::RuleEffect::Deny,
                ),
            ]));
        let allowed = broker.authorize(&OperationIntent::Tool {
            name: "allowed-tool".to_owned(),
            description: "turn tool call".to_owned(),
        });
        assert_eq!(allowed, Decision::Allow);
        let denied = broker.authorize(&OperationIntent::Tool {
            name: "blocked-tool".to_owned(),
            description: "turn tool call".to_owned(),
        });
        assert!(matches!(denied, Decision::Deny { .. }));
    }
}

#[cfg(test)]
mod stream_timing_tests {
    use super::*;

    fn at(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    #[test]
    fn msg008_sums_provider_active_spans_across_rounds() {
        let base = Instant::now();
        let mut timing = StreamTiming::started(at(base, 0));
        // Round 1: provider call starts at 0ms, first delta at 300ms.
        timing.note_streamed(at(base, 300));
        timing.close_round();
        // Tool time elapses here and is excluded; round 2 opens at 5000ms.
        timing.open_round(at(base, 5_000));
        timing.note_streamed(at(base, 5_200));
        timing.close_round();
        // 300 + 200 = 500ms of provider-active time (`rows.ts:451-453`).
        assert_eq!(timing.streamed_ms(), Some(500));
    }

    #[test]
    fn msg008_later_deltas_do_not_move_the_first_stamp() {
        let base = Instant::now();
        let mut timing = StreamTiming::started(at(base, 0));
        timing.note_streamed(at(base, 100));
        timing.note_streamed(at(base, 900));
        timing.close_round();
        assert_eq!(timing.streamed_ms(), Some(100));
    }

    #[test]
    fn msg008_any_unstreamed_round_makes_throughput_absent() {
        // Upstream requires EVERY assistant step to carry `time.streamed`
        // (`rows.ts:453-454`), so one unstreamed round hides the whole rate.
        let base = Instant::now();
        let mut timing = StreamTiming::started(at(base, 0));
        timing.note_streamed(at(base, 200));
        timing.close_round();
        timing.open_round(at(base, 1_000));
        timing.close_round();
        assert_eq!(timing.streamed_ms(), None);
    }

    #[test]
    fn msg008_no_streamed_round_stays_absent() {
        let base = Instant::now();
        let mut timing = StreamTiming::started(at(base, 0));
        timing.close_round();
        assert_eq!(timing.streamed_ms(), None);
    }
}
