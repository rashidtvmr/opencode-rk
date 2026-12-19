#![forbid(unsafe_code)]
//! CP26/CP27 authenticated lifecycle contract: exact argv, no tool-broker gate,
//! bounded deletion tombstones, epoch fencing and quota release.

use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use opencode_rk_catalog::Catalog;
use opencode_rk_contracts::TerminalId;
use opencode_rk_server::{
    AppState, daemon_auth::DaemonAuth, router_with_auth,
    shell_registry::{TerminalError, TerminalRegistry, TerminalSpec},
    workspace_sessions::{LifecycleError, SessionLifecycle},
};
use opencode_rk_sessions::SessionService;
use opencode_rk_storage::Storage;
use serde_json::{Value, json};
use tower::ServiceExt;

fn app() -> (axum::Router, SessionService, tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    // The router owns its allocator; point it at this task-owned disposable
    // home before construction so no caller state is read or written.
    std::env::set_var("OPENCODE_RK_HOME", dir.path());
    let sessions = SessionService::new(Arc::new(
        Storage::open_in_memory(dir.path().join("blobs")).unwrap(),
    ));
    let auth = DaemonAuth::mint().unwrap();
    let token = auth.token().to_owned();
    let app = router_with_auth(
        AppState {
            sessions: sessions.clone(),
            catalog: Arc::new(Catalog::default()),
        },
        Some(auth),
    );
    (app, sessions, dir, token)
}

async fn send(
    app: &axum::Router,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json");
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    let bytes = body.map(|value| value.to_string()).unwrap_or_default();
    let response = app
        .clone()
        .oneshot(
            builder
                .header("content-length", bytes.len().to_string())
                .body(Body::from(bytes))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 256 * 1024).await.unwrap();
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, value)
}

async fn session(service: &SessionService, root: &std::path::Path) -> String {
    service
        .create_in_directory("cp26-cp27", Some(root.to_owned()))
        .await
        .unwrap()
        .id
        .to_string()
}

fn direct_spec(session: &str, argv: &[&str], root: &std::path::Path) -> TerminalSpec {
    TerminalSpec {
        session_id: session.to_owned(),
        argv: argv.iter().map(|value| (*value).to_owned()).collect(),
        cwd: root.to_owned(),
        cols: 80,
        rows: 24,
        title: None,
        env: BTreeMap::new(),
    }
}

async fn http_output_until(
    app: &axum::Router,
    token: &str,
    session: &str,
    terminal: &TerminalId,
    needle: &str,
) -> String {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut cursor = 0;
    let mut all = String::new();
    loop {
        let (status, page) = send(
            app,
            "GET",
            &format!(
                "/api/session/{session}/terminal/{terminal}/output?cursor={cursor}&limit=4096"
            ),
            Some(token),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "terminal output: {page}");
        cursor = page["cursor"].as_u64().unwrap();
        all.push_str(page["output"].as_str().unwrap_or_default());
        if all.contains(needle) {
            return all;
        }
        assert!(Instant::now() < deadline, "terminal output missing {needle:?}: {all}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn cp26_v4_lifecycle_create_delete_races() {
    let mut lifecycle = SessionLifecycle::default();
    let create = lifecycle.begin_create("race-session").unwrap();
    let delete = lifecycle.begin_delete("race-session").unwrap();
    assert_eq!(lifecycle.begin_delete("race-session").unwrap(), delete);
    assert_eq!(lifecycle.commit_create(&create), Err(LifecycleError::EpochChanged));
    assert_eq!(
        lifecycle.begin_create("race-session"),
        Err(LifecycleError::DeleteInProgress)
    );
    lifecycle.settle_delete(&delete).unwrap();
    assert_eq!(lifecycle.begin_create("race-session"), Err(LifecycleError::Deleted));
    assert_eq!(lifecycle.begin_delete("race-session").unwrap(), delete);

    let dir = tempfile::tempdir().unwrap();
    let registry = TerminalRegistry::with_capacity(2);
    let first = registry
        .create(direct_spec("race-session", &["/bin/sleep", "30"], dir.path()))
        .await
        .unwrap();
    let second = registry
        .create(direct_spec("race-session", &["/bin/sleep", "30"], dir.path()))
        .await
        .unwrap();
    let (a, b) = tokio::join!(
        registry.delete("race-session", &first.id),
        registry.delete("race-session", &second.id),
    );
    assert!(a.unwrap() && b.unwrap());
    assert!(registry.delete("race-session", &first.id).await.unwrap());
    assert!(registry.delete("race-session", &second.id).await.unwrap());
    let replacement = registry
        .create(direct_spec("race-session", &["/bin/sleep", "30"], dir.path()))
        .await
        .expect("last settled removal must reopen the session epoch");
    assert!(registry.delete("race-session", &replacement.id).await.unwrap());
}

#[tokio::test]
async fn cp26_v4_interactive_create_requires_auth_not_tool_broker() {
    let (app, sessions, dir, token) = app();
    let session = session(&sessions, dir.path()).await;
    let path = format!("/api/session/{session}/terminal");
    let argv = json!(["/bin/sh", "-c", "printf interactive-ok; sleep 30"]);
    let body = json!({"command":argv,"cols":80,"rows":24});

    let (status, _) = send(&app, "POST", &path, None, Some(body.clone())).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = send(&app, "POST", &path, Some("00"), Some(body.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, created) = send(&app, "POST", &path, Some(&token), Some(body)).await;
    assert_eq!(status, StatusCode::OK, "authenticated create: {created}");
    assert_eq!(created["sessionID"], session);
    assert_eq!(created["command"], argv, "launch must preserve exact argv");
    let terminal = TerminalId::parse(created["id"].as_str().unwrap()).unwrap();
    let output = http_output_until(&app, &token, &session, &terminal, "interactive-ok").await;
    assert!(output.contains("interactive-ok"));

    // Interactive terminals are authenticated API resources, not tool calls:
    // no permission request may appear before or during their execution.
    let (status, permissions) = send(
        &app,
        "GET",
        &format!("/api/session/{session}/permission"),
        Some(&token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(permissions["data"].as_array().is_some_and(|rows| rows.is_empty()));
    let (status, _) = send(
        &app,
        "DELETE",
        &format!("/api/session/{session}/terminal/{terminal}"),
        Some(&token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn cp26_v4_invalid_create_input_has_no_side_effect() {
    let (app, sessions, dir, token) = app();
    let session = session(&sessions, dir.path()).await;
    let marker = dir.path().join("must-not-exist");
    let command = json!(["/bin/sh", "-c", format!("printf bad > '{}'", marker.display())]);
    for body in [
        json!({"command":command,"rows":0}),
        json!({"argv":[],"cols":80,"rows":24}),
        json!({"command":["/bin/sh"],"argv":["/bin/cat"]}),
    ] {
        let (status, _) = send(
            &app,
            "POST",
            &format!("/api/session/{session}/terminal"),
            Some(&token),
            Some(body),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    assert!(!marker.exists(), "invalid create executed its command");
    let (status, listing) = send(
        &app,
        "GET",
        &format!("/api/session/{session}/terminal"),
        Some(&token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(listing["terminals"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn cp26_v4_delete_bearer_denial_no_mutation() {
    let (app, sessions, dir, token) = app();
    let session = session(&sessions, dir.path()).await;
    let (status, created) = send(
        &app,
        "POST",
        &format!("/api/session/{session}/terminal"),
        Some(&token),
        Some(json!({"command":["/bin/sleep","30"]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let terminal = created["id"].as_str().unwrap();
    let path = format!("/api/session/{session}/terminal/{terminal}");
    let (status, _) = send(&app, "DELETE", &path, None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = send(&app, "DELETE", &path, Some("00"), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, current) = send(&app, "GET", &path, Some(&token), None).await;
    assert_eq!(status, StatusCode::OK, "denied delete mutated the terminal");
    assert_eq!(current["status"], "running");
    let (status, _) = send(&app, "DELETE", &path, Some(&token), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn cp26_v4_delete_timeout_tombstone_settlement() {
    let dir = tempfile::tempdir().unwrap();
    let registry = TerminalRegistry::with_delete_wait(Duration::ZERO);
    let terminal = registry
        .create(direct_spec(
            "timeout-session",
            &["/bin/sh", "-c", "trap '' TERM; while :; do sleep 1; done"],
            dir.path(),
        ))
        .await
        .unwrap();
    assert!(!registry.delete("timeout-session", &terminal.id).await.unwrap());
    assert!(matches!(
        registry.get("timeout-session", &terminal.id).await,
        Err(TerminalError::NotFound)
    ));
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        if registry.delete("timeout-session", &terminal.id).await.unwrap() {
            break;
        }
        assert!(Instant::now() < deadline, "timeout tombstone never settled");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(registry.delete("timeout-session", &terminal.id).await.unwrap());
    let replacement = registry
        .create(direct_spec("timeout-session", &["/bin/sleep", "30"], dir.path()))
        .await
        .expect("settled tombstone did not release lifecycle");
    assert!(registry.delete("timeout-session", &replacement.id).await.unwrap());
}

#[tokio::test]
async fn cp26_v4_quota_released_after_delete() {
    let dir = tempfile::tempdir().unwrap();
    let registry = TerminalRegistry::with_capacity(1);
    let first = registry
        .create(direct_spec("quota-session", &["/bin/sleep", "30"], dir.path()))
        .await
        .unwrap();
    assert!(matches!(
        registry
            .create(direct_spec("quota-session", &["/bin/sleep", "30"], dir.path()))
            .await,
        Err(TerminalError::Capacity)
    ));
    assert!(registry.delete("quota-session", &first.id).await.unwrap());
    let replacement = registry
        .create(direct_spec("quota-session", &["/bin/sleep", "30"], dir.path()))
        .await
        .expect("delete did not release live-terminal quota");
    assert!(registry.delete("quota-session", &replacement.id).await.unwrap());
}
