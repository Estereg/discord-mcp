use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use serde_json::{json, Value};
use tokio::sync::Mutex;

use crate::mcp::McpOptions;
use crate::resource_subscriptions::PHOENIX_URI;

use super::auth::is_loopback_host_header;
use super::rpc::post_mcp;
use super::sse::{delete_mcp, get_mcp};
use super::*;

#[tokio::test]
async fn http_subscriptions_are_session_bound_and_close_on_delete() {
    let _env_guard = crate::platform::ENV_LOCK.lock().await;
    use futures_util::StreamExt;
    let state = Arc::new(HttpState {
        bearer: "test-bearer".into(),
        mcp_options: McpOptions::default(),
        sessions: Mutex::default(),
        updates: resource_subscriptions::Monitor::dummy(),
    });
    let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}});
    let mut init_headers = HeaderMap::new();
    init_headers.insert(
        "authorization",
        HeaderValue::from_static("Bearer test-bearer"),
    );
    let response = post_mcp(
        State(state.clone()),
        init_headers,
        Bytes::from(init.to_string()),
    )
    .await;
    assert_eq!(response.headers()["mcp-protocol-version"], "2025-11-25");
    let mut headers = HeaderMap::new();
    headers.insert(
        "authorization",
        HeaderValue::from_static("Bearer test-bearer"),
    );
    headers.insert(
        "mcp-session-id",
        response.headers()["mcp-session-id"].clone(),
    );
    headers.insert(
        "accept",
        HeaderValue::from_static("application/json, text/event-stream; q=0.9"),
    );
    let subscribe =
        json!({"jsonrpc":"2.0","id":2,"method":"resources/subscribe","params":{"uri":PHOENIX_URI}});
    let missing_session = post_mcp(
        State(state.clone()),
        {
            let mut headers = HeaderMap::new();
            headers.insert(
                "authorization",
                HeaderValue::from_static("Bearer test-bearer"),
            );
            headers
        },
        Bytes::from(subscribe.to_string()),
    )
    .await;
    assert_eq!(missing_session.status(), StatusCode::BAD_REQUEST);
    let accepted = post_mcp(
        State(state.clone()),
        headers.clone(),
        Bytes::from(subscribe.to_string()),
    )
    .await;
    assert_eq!(accepted.status(), StatusCode::OK);
    let stream = get_mcp(State(state.clone()), headers.clone()).await;
    assert_eq!(stream.status(), StatusCode::OK);
    let duplicate = get_mcp(State(state.clone()), headers.clone()).await;
    assert_eq!(duplicate.status(), StatusCode::CONFLICT);

    {
        let sid_str = headers["mcp-session-id"].to_str().unwrap();
        let mut map = state.sessions.lock().await;
        map.get_mut(sid_str).unwrap().0 = Instant::now() - SESSION_IDLE - Duration::from_secs(5);
        retain_sessions(&mut map);
        assert!(map.contains_key(sid_str));
    }

    let mut body = stream.into_body().into_data_stream();
    state.updates.notify_for_test(PHOENIX_URI);
    let next = tokio::time::timeout(Duration::from_secs(1), body.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let next = std::str::from_utf8(&next).unwrap();
    assert!(next.contains("notifications/resources/updated"));
    assert!(next.contains(PHOENIX_URI));

    let del_state = state.clone();
    let del_headers = headers.clone();
    let waiter = tokio::spawn(async move {
        tokio::time::timeout(Duration::from_secs(1), body.next())
            .await
            .unwrap()
    });
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(
        delete_mcp(State(del_state), del_headers).await,
        StatusCode::NO_CONTENT
    );
    assert!(waiter.await.unwrap().is_none());
    assert_eq!(
        get_mcp(State(state.clone()), headers).await.status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn http_enforces_origin_protocol_version_parse_errors_and_notifications() {
    let _env_guard = crate::platform::ENV_LOCK.lock().await;
    let state = Arc::new(HttpState {
        bearer: "test-bearer-token-with-at-least-32-chars".into(),
        mcp_options: McpOptions::default(),
        sessions: Mutex::default(),
        updates: resource_subscriptions::Monitor::dummy(),
    });
    let mut bad_origin = HeaderMap::new();
    bad_origin.insert("origin", HeaderValue::from_static("https://evil.example"));
    bad_origin.insert(
        "authorization",
        HeaderValue::from_static("Bearer test-bearer-token-with-at-least-32-chars"),
    );
    assert_eq!(
        post_mcp(State(state.clone()), bad_origin, Bytes::from("{}"))
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert!(is_loopback_host_header("127.0.0.1:7843"));
    assert!(is_loopback_host_header("localhost:7843"));
    assert!(!is_loopback_host_header("127.0.0.1:0"));
    assert!(!is_loopback_host_header("[::1]:0"));
    assert!(!is_loopback_host_header("evil.example:7843"));

    let mut dup_host = HeaderMap::new();
    dup_host.append("host", HeaderValue::from_static("127.0.0.1:7843"));
    dup_host.append("host", HeaderValue::from_static("localhost:7843"));
    dup_host.insert(
        "authorization",
        HeaderValue::from_static("Bearer test-bearer-token-with-at-least-32-chars"),
    );
    assert_eq!(state.authorize(&dup_host), Err(StatusCode::FORBIDDEN));

    let mut dup_origin = HeaderMap::new();
    dup_origin.append("origin", HeaderValue::from_static("http://127.0.0.1:7843"));
    dup_origin.append("origin", HeaderValue::from_static("http://localhost:7843"));
    dup_origin.insert(
        "authorization",
        HeaderValue::from_static("Bearer test-bearer-token-with-at-least-32-chars"),
    );
    assert_eq!(state.authorize(&dup_origin), Err(StatusCode::FORBIDDEN));

    let mut headers = HeaderMap::new();
    headers.insert(
        "authorization",
        HeaderValue::from_static("Bearer test-bearer-token-with-at-least-32-chars"),
    );
    let bad_json = post_mcp(State(state.clone()), headers.clone(), Bytes::from("{bad")).await;
    assert_eq!(bad_json.status(), StatusCode::BAD_REQUEST);
    let bad_body = axum::body::to_bytes(bad_json.into_body(), 4096)
        .await
        .unwrap();
    let parsed: Value = serde_json::from_slice(&bad_body).unwrap();
    assert_eq!(parsed["error"]["code"], -32700);

    let notif = json!({"jsonrpc":"2.0","method":"notifications/initialized"});
    let accepted = post_mcp(
        State(state.clone()),
        headers.clone(),
        Bytes::from(notif.to_string()),
    )
    .await;
    assert_eq!(accepted.status(), StatusCode::ACCEPTED);

    let list_req = json!({"jsonrpc":"2.0","id":1,"method":"tools/list"});
    let listed = post_mcp(
        State(state.clone()),
        headers,
        Bytes::from(list_req.to_string()),
    )
    .await;
    assert_eq!(listed.status(), StatusCode::OK);
    let body = axum::body::to_bytes(listed.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    let val: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(val["result"]["tools"].as_array().unwrap().len(), 303);
}

#[tokio::test]
async fn serve_mcp_http_validates_config_and_shuts_down_cleanly() {
    let _env_guard = crate::platform::ENV_LOCK.lock().await;
    let mut guard = crate::platform::EnvGuard::new();
    guard.set("MCP_HTTP_HOST", "0.0.0.0");
    guard.set("MCP_HTTP_BEARER_TOKEN", "0123456789abcdef0123456789abcdef");
    let (_tx, rx) = tokio::sync::oneshot::channel();
    assert!(serve_mcp_http(rx, McpOptions::default()).await.is_err());

    guard.set("MCP_HTTP_HOST", "127.0.0.1");
    guard.set("MCP_HTTP_BEARER_TOKEN", "too-short");
    let (_tx2, rx2) = tokio::sync::oneshot::channel();
    assert!(serve_mcp_http(rx2, McpOptions::default()).await.is_err());

    guard.set("MCP_HTTP_PORT", "0");
    guard.set("MCP_HTTP_BEARER_TOKEN", "0123456789abcdef0123456789abcdef");
    let (tx3, rx3) = tokio::sync::oneshot::channel();
    let handle = tokio::spawn(async move {
        serve_mcp_http(rx3, McpOptions::default())
            .await
            .map_err(|e| e.to_string())
    });
    tokio::time::sleep(Duration::from_millis(40)).await;
    let _ = tx3.send(());
    assert!(handle.await.unwrap().is_ok());
}
