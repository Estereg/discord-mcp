use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderValue, Method, StatusCode, Uri};
use axum::Json;
use serde_json::{json, Value};
use tokio::sync::{broadcast, oneshot, watch};
use uuid::Uuid;

#[cfg(target_os = "linux")]
use crate::platform::audio_dir;

use super::*;

#[test]
fn formats_multiline_blockquote_note() {
    let md = format_ai_note_markdown("Antigravity · English", "Hello\nWorld");
    assert_eq!(md, "> **[Antigravity · English]**\n> Hello\n> World");
    assert_eq!(format_ai_note_markdown("AI", "   "), "> **[AI]**");
    assert_eq!(
        crate::platform::pct_encode("a-b_c.d~e f&g"),
        "a-b_c.d~e%20f%26g"
    );
    assert_eq!(pct_decode("a+b%20", false), "a+b ");
    assert_eq!(pct_decode_query("a+b%20%ZZ%🦀%"), "a b %ZZ%🦀%");
    assert!(!is_valid_chat_scope(""));
    assert!(!is_valid_chat_scope(&"a".repeat(65)));
    assert!(!is_valid_chat_scope("bad space"));
    assert!(is_valid_chat_scope("dm:123_a-b"));
    assert!(is_loopback_origin("http://127.0.0.1:7842"));
    assert!(is_loopback_origin("http://[::1]:7842"));
    assert!(!is_loopback_origin("not-a-url"));
    assert!(!is_loopback_origin("ftp://127.0.0.1/"));
    assert!(!is_loopback_origin("http://user@127.0.0.1/"));
    assert!(!is_loopback_origin("http://:pass@127.0.0.1/"));
    assert!(!is_loopback_origin("http://127.0.0.1/extra"));
    assert!(!is_loopback_origin("http://127.0.0.1/?a=1"));
    assert!(!is_loopback_origin("http://127.0.0.1/#frag"));
    assert!(is_loopback_host_header("127.0.0.1:7842"));
    assert!(is_loopback_host_header("localhost"));
    assert!(is_loopback_host_header("[::1]:7842"));
    assert!(is_loopback_host_header("[::1]"));
    assert!(!is_loopback_host_header("evil.example:7842"));
    assert!(!is_loopback_host_header("127.0.0.1:0"));
    assert!(!is_loopback_host_header("[::1"));
    assert!(!is_loopback_host_header("[::1]extra"));
    assert!(!is_loopback_host_header("[::1]:0"));
}

#[tokio::test]
async fn auth_middleware_and_security_headers_work_end_to_end() {
    let token = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_owned();
    let state = AppState::new(token.clone());
    let app = build_router(state);
    let srv = crate::platform::TestServer::spawn(app).await;

    let client = crate::platform::shared_local_http_client().clone();
    let health = client
        .get(format!("{}/health", srv.base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(health.status(), StatusCode::OK);
    assert_eq!(
        health.headers().get("x-content-type-options").unwrap(),
        "nosniff"
    );
    assert_eq!(health.headers().get("cache-control").unwrap(), "no-store");
    assert_eq!(health.headers().get("x-frame-options").unwrap(), "DENY");

    // Non-GET /health still requires Bearer authentication
    assert_eq!(
        client
            .post(format!("{}/health", srv.base_url))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );

    let unauth = client
        .get(format!("{}/schema", srv.base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    let wrong = client
        .get(format!("{}/schema", srv.base_url))
        .header("Authorization", "Bearer wrong-token")
        .send()
        .await
        .unwrap();
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);

    let ok = client
        .get(format!("{}/schema", srv.base_url))
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(ok.status(), StatusCode::OK);
    let body: Value = ok.json().await.unwrap();
    assert_eq!(body["ok"], true);
    assert_eq!(body["runtime"], "rust");

    // Pre-cancelled task is aborted instead of started by register_running_task
    let (stx, _srx) = oneshot::channel::<()>();
    let dummy = tokio::spawn(std::future::pending::<()>());
    {
        let mut inner = BridgeInner::default();
        register_running_task(&mut inner, "cancelled-id".into(), dummy.abort_handle(), stx);
        assert!(!inner.ai_abort_handles.contains_key("cancelled-id"));
    }
    let _ = dummy.await;

    drop(client);
    srv.shutdown().await;
}

#[test]
fn attachments_only_upload_to_discord_storage_over_https() {
    assert!(attachment_upload_url(
        "https://discord-attachments-uploads-prd.storage.googleapis.com/sample?signature=fixture"
    )
    .is_some());
    assert!(attachment_upload_url(&"a".repeat(8193)).is_none());
    assert!(attachment_upload_url("://bad-url").is_none());
    assert!(attachment_upload_url(
        "http://discord-attachments-uploads-prd.storage.googleapis.com/sample"
    )
    .is_none());
    assert!(attachment_upload_url(
        "https://discord-attachments-uploads-prd.storage.googleapis.com:8443/sample"
    )
    .is_none());
    assert!(attachment_upload_url(
        "https://user@discord-attachments-uploads-prd.storage.googleapis.com/sample"
    )
    .is_none());
    assert!(attachment_upload_url(
        "https://:pass@discord-attachments-uploads-prd.storage.googleapis.com/sample"
    )
    .is_none());
    assert!(attachment_upload_url(
        "https://discord-attachments-uploads-prd.storage.googleapis.com/sample#frag"
    )
    .is_none());
    assert!(attachment_upload_url("https://127.0.0.1/sample").is_none());
    assert!(attachment_upload_url(
        "https://example.org/discord-attachments-uploads-prd.storage.googleapis.com/sample"
    )
    .is_none());
}

#[test]
fn raw_rpc_checks_the_same_policy_as_rest_passthrough() {
    assert!(is_safe_discord_request(
        &Method::GET,
        "/channels/123/messages?limit=50"
    ));
    assert!(is_safe_discord_request(
        &Method::PUT,
        "/channels/123/messages/321/reactions/%F0%9F%91%8D/@me"
    ));
    assert!(!is_safe_discord_request(&Method::GET, "bad uri spaces"));
    assert!(!is_safe_discord_request(&Method::GET, "example.org:443"));
    assert!(!is_safe_discord_request(&Method::GET, "/channels/123#frag"));
    assert!(!is_safe_discord_request(
        &Method::GET,
        "/channels/%2e%2e/users"
    ));
    assert!(!is_safe_discord_request(&Method::GET, "/auth/session"));
    assert!(!is_safe_discord_request(
        &Method::GET,
        "/users/@me/mfa/settings"
    ));
    assert!(!is_safe_discord_request(
        &Method::GET,
        "https://example.org/channels/123"
    ));
}

#[test]
fn discord_passthrough_blocks_sensitive_routes_and_invalid_paths() {
    assert!(is_safe_discord_passthrough(
        &Method::GET,
        "/channels/123/messages"
    ));
    assert!(is_safe_discord_passthrough(
        &Method::POST,
        "/channels/123/messages"
    ));
    assert!(!is_safe_discord_passthrough(
        &Method::TRACE,
        "/channels/123/messages"
    ));
    assert!(!is_safe_discord_passthrough(&Method::GET, "relative/path"));
    assert!(!is_safe_discord_passthrough(
        &Method::GET,
        &format!("/{}", "a".repeat(520))
    ));
    assert!(!is_safe_discord_passthrough(
        &Method::GET,
        "/channels//messages"
    ));
    assert!(!is_safe_discord_passthrough(
        &Method::GET,
        "/channels/\x01bad"
    ));
    assert!(!is_safe_discord_passthrough(
        &Method::GET,
        "/channels/../users"
    ));
    assert!(!is_safe_discord_passthrough(&Method::GET, "/users/@me/mfa"));
    assert!(!is_safe_discord_passthrough(
        &Method::POST,
        "/oauth2/tokens"
    ));
}

#[tokio::test]
async fn request_body_limit_rejects_oversized_events() {
    let token = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let app = build_router(AppState::new(token.to_owned()));
    let srv = crate::platform::TestServer::spawn(app).await;

    let client = crate::platform::shared_local_http_client().clone();
    let body = serde_json::json!({ "event": "TEST", "data": "x".repeat(MAX_REQUEST_BODY_BYTES) });
    let response = client
        .post(format!("{}/discord/events", srv.base_url))
        .header("Authorization", format!("Bearer {token}"))
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    drop(client);
    srv.shutdown().await;
}

#[tokio::test]
async fn rpc_queue_has_a_hard_bound() {
    let state = AppState::new("token".to_owned());
    let mut receivers = Vec::with_capacity(MAX_RPC_QUEUE);
    {
        let mut inner = state.inner.lock().await;
        for idx in 0..MAX_RPC_QUEUE {
            let id = format!("q-{idx}");
            let (tx, rx) = oneshot::channel();
            inner.rpc_waiters.insert(id.clone(), tx);
            inner.rpc_queue.push_back(RpcRequestItem {
                id,
                method: "GET".into(),
                path: "/test".into(),
                body: None,
            });
            receivers.push(rx);
        }
    }
    let err = state
        .call_rpc("GET", "/overflow", None, 1)
        .await
        .unwrap_err();
    assert_eq!(err.0, StatusCode::TOO_MANY_REQUESTS);

    // Dropping a waiter lets prune_closed_rpc_waiters reclaim the orphaned slot
    receivers.pop();
    let err_timeout = state
        .call_rpc("GET", "/after-prune", None, 1)
        .await
        .unwrap_err();
    assert_eq!(err_timeout.0, StatusCode::GATEWAY_TIMEOUT);
}

#[test]
fn ai_text_limit_is_enforced() {
    assert!(validate_ai_text("ok", "prompt").is_ok());
    assert_eq!(
        validate_ai_text(&"x".repeat(MAX_AI_TEXT_BYTES + 1), "prompt")
            .unwrap_err()
            .0,
        StatusCode::PAYLOAD_TOO_LARGE
    );
}

#[tokio::test]
async fn timed_out_rpc_is_removed_from_queue() {
    let state = AppState::new("token".to_owned());
    let err = state
        .call_rpc("GET", "/timeout", None, 1)
        .await
        .unwrap_err();
    assert_eq!(err.0, StatusCode::GATEWAY_TIMEOUT);
    assert!(state.inner.lock().await.rpc_queue.is_empty());
}

#[tokio::test]
async fn channel_digest_deduplicates_and_cancels_cleanly() {
    let token = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_owned();
    let persist = std::env::temp_dir().join(format!("discord-mcp-digests-{}.json", Uuid::new_v4()));
    let state = AppState::new_with_persistence(token.clone(), Some(persist.clone()), None);
    let app = build_router(Arc::clone(&state));
    let srv = crate::platform::TestServer::spawn(app).await;
    let base = srv.base_url.clone();

    // Pre-seed a running channel digest to test deduplication and cancellation deterministically.
    let seeded_id = Uuid::new_v4().to_string();
    {
        let mut inner = state.inner.lock().await;
        inner.ai_tasks.push_back(AiTaskRecord {
            id: seeded_id.clone(),
            kind: "channel_digest".into(),
            message_id: String::new(),
            channel_id: "123456789012345678".into(),
            channel_name: Some("general".into()),
            guild_id: Some("987654321098765432".into()),
            guild_name: Some("Test Guild".into()),
            author_id: None,
            message_count: Some(25),
            entities: None,
            original_content: String::new(),
            prompt: "Summarize".into(),
            label_suffix: String::new(),
            status: "running".into(),
            provider: None,
            result: None,
            error: None,
            created_at: now_ms(),
            updated_at: now_ms(),
        });
    }

    let client = crate::platform::shared_local_http_client().clone();
    let dup_resp = client
        .post(format!("{base}/discord/ai-tasks"))
        .header("Authorization", format!("Bearer {token}"))
        .json(&json!({
            "kind": "channel_digest",
            "show_note": false,
            "channel_id": "123456789012345678",
            "channel_name": "general",
            "guild_id": "987654321098765432",
            "guild_name": "Test Guild",
            "prompt": "Summarize",
            "original_content": "hello",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(dup_resp.status(), StatusCode::OK);
    let dup_json: Value = dup_resp.json().await.unwrap();
    assert_eq!(dup_json["deduplicated"], true);
    assert_eq!(dup_json["task"]["id"], seeded_id);

    let cancel_resp = client
        .post(format!("{base}/discord/ai-tasks/{seeded_id}/cancel"))
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(cancel_resp.status(), StatusCode::OK);
    let cancel_json: Value = cancel_resp.json().await.unwrap();
    assert_eq!(cancel_json["task"]["status"], "cancelled");

    // Verify persisted recovery, None path, > MAX_PERSISTED_DIGESTS drain, corrupt JSON, empty kind, non-running status, and reload into AppState
    assert!(serialize_channel_digests(None, &VecDeque::new()).is_none());
    persist_snapshot(&state.persist_lock, None).await;
    let snapshot = {
        let mut inner = state.inner.lock().await;
        let mut template = inner.ai_tasks[0].clone();
        template.status = "done".into();
        for i in 0..=MAX_PERSISTED_DIGESTS {
            let mut rec = template.clone();
            rec.id = format!("d-{i}");
            if i == 0 {
                rec.kind = String::new();
            }
            inner.ai_tasks.push_back(rec);
        }
        inner.ai_tasks[0].status = "running".into();
        serialize_channel_digests(Some(&persist), &inner.ai_tasks)
    };
    persist_snapshot(&state.persist_lock, snapshot).await;
    let recovered = load_persisted_digests(&persist);
    assert_eq!(recovered.len(), MAX_PERSISTED_DIGESTS);

    // Reload persisted digests into AppState::new_with_persistence and verify empty kind + running/done recovery
    let mut mixed = vec![recovered[0].clone(), recovered[1].clone()];
    mixed[0].kind = String::new();
    mixed[0].status = "running".into();
    mixed[1].status = "done".into();
    std::fs::write(&persist, serde_json::to_string(&mixed).unwrap()).unwrap();
    let reloaded_state = AppState::new_with_persistence(token.clone(), Some(persist.clone()), None);
    assert_eq!(reloaded_state.inner.lock().await.ai_tasks.len(), 2);
    // Second reload sees changed == false (neither item is running)
    let unchanged = load_persisted_digests(&persist);
    assert_eq!(unchanged[0].kind, "channel_digest");
    assert_eq!(unchanged[0].status, "error");
    assert_eq!(unchanged[1].status, "done");

    std::fs::write(&persist, "{not-valid-json").unwrap();
    assert!(load_persisted_digests(&persist).is_empty());

    let _ = std::fs::remove_file(&persist);
    drop(client);
    srv.shutdown().await;
}

#[tokio::test]
async fn ai_chats_persist_entities_and_mcp_tools_catalog_returns_all_tools() {
    let token = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_owned();
    let persist = std::env::temp_dir().join(format!("discord-mcp-chats-{}.json", Uuid::new_v4()));
    let state = AppState::new_with_persistence(token.clone(), None, Some(persist.clone()));
    let app = build_router(state);
    let srv = crate::platform::TestServer::spawn(app).await;
    let base = srv.base_url.clone();

    let client = crate::platform::shared_local_http_client().clone();
    let payload = json!({
        "messages": [{
            "role": "assistant",
            "content": "Hello <@123456789012345678> [media:1]",
            "provider": "claude",
            "ts": 1700000000u64,
            "entities": {
                "users": [["123456789012345678", "Alice"]],
                "channels": [],
                "roles": [],
                "media": [{"id": 1, "url": "https://cdn.discordapp.com/attachments/1/2/a.png", "label": "a.png", "width": 800, "height": 600, "is_video": false}]
            }
        }]
    });
    let put = client
        .put(format!("{base}/discord/ai-chats/channel:999"))
        .header("Authorization", format!("Bearer {token}"))
        .json(&payload)
        .send()
        .await
        .unwrap();
    assert_eq!(put.status(), StatusCode::OK);

    let get = client
        .get(format!("{base}/discord/ai-chats/channel:999"))
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(get.status(), StatusCode::OK);
    let got: Value = get.json().await.unwrap();
    assert_eq!(
        got["messages"][0]["entities"]["users"][0][1],
        json!("Alice")
    );

    // Reload persisted chats from existing JSON file
    let reloaded = load_persisted_chats(&persist);
    assert_eq!(reloaded.get("channel:999").unwrap().len(), 1);

    let tools_res = client
        .get(format!("{base}/discord/mcp-tools"))
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(tools_res.status(), StatusCode::OK);
    let tools_json: Value = tools_res.json().await.unwrap();
    assert_eq!(tools_json["ok"], true);
    assert!(tools_json["count"].as_u64().unwrap_or(0) >= 46);

    let _ = std::fs::remove_file(&persist);
    drop(client);
    srv.shutdown().await;
}

#[tokio::test]
async fn exercises_bridge_routes_rpc_roundtrip_events_and_discord_passthrough() {
    let _env_guard = crate::platform::ENV_LOCK.lock().await;
    let token = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_owned();
    let state = AppState::new(token.clone());
    let app = build_router(Arc::clone(&state));
    let srv = crate::platform::TestServer::spawn(app).await;

    let client = crate::platform::shared_local_http_client().clone();
    let base = srv.base_url.clone();
    let auth = format!("Bearer {token}");

    // Background simulated Sunbird plugin answering every RPC request
    let (stop_tx, mut stop_rx) = oneshot::channel::<()>();
    let state_poll = Arc::clone(&state);
    let plugin = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut stop_rx => break,
                _ = state_poll.rpc_notify.notified() => {
                    while let Some((req, waiter)) = {
                        let mut inner = state_poll.inner.lock().await;
                        inner.rpc_queue.pop_front().map(|req| {
                            let tx = inner.rpc_waiters.remove(&req.id);
                            (req, tx)
                        })
                    } {
                        let path = req.path.as_str();
                        let body = if path == "/users/@me/guilds" {
                            json!([{"id": "123456789012345678", "name": "TestGuild"}]).to_string()
                        } else if path.contains("/messages/search") {
                            json!({"messages": [[{"id": "1", "content": "found", "author": {"username": "u"}}]]}).to_string()
                        } else if path.contains("/messages") && req.method == "GET" {
                            json!([{"id": "111", "content": "hello", "timestamp": "2026-01-01T00:00:00Z", "author": {"username": "alice", "global_name": "Alice"}}]).to_string()
                        } else {
                            json!({"ok": true, "path": path}).to_string()
                        };
                        let _ = waiter
                            .expect("waiter present")
                            .send(json!({"ok": true, "status": 200, "body": body}));
                    }
                }
            }
        }
    });

    // Exercise /discord/rpc polling + /discord/rpc/{id}/result + unknown id + health pluginConnected=true
    assert_eq!(
        client
            .get(format!("{base}/discord/rpc?wait=5"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    let health: Value = client
        .get(format!("{base}/health"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["pluginConnected"], true);
    assert_eq!(
        client
            .post(format!("{base}/discord/rpc/unknown-rpc-id/result"))
            .header("Authorization", &auth)
            .json(&json!({"ok": true}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    // Direct roundtrip through GET /discord/rpc and POST /discord/rpc/{id}/result
    let direct_state = AppState::new("d-tok".into());
    let direct_app = build_router(Arc::clone(&direct_state));
    let direct_srv = crate::platform::TestServer::spawn(direct_app).await;
    let direct_base = direct_srv.base_url.clone();
    let direct_call = tokio::spawn({
        let st = Arc::clone(&direct_state);
        async move { st.call_rpc("GET", "/direct-check", None, 5_000).await }
    });
    tokio::task::yield_now().await;
    let polled: Value = client
        .get(format!("{direct_base}/discord/rpc?wait=0"))
        .header("Authorization", "Bearer d-tok")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = polled["items"][0]["id"].as_str().unwrap();
    assert_eq!(
        client
            .post(format!("{direct_base}/discord/rpc/{id}/result"))
            .header("Authorization", "Bearer d-tok")
            .json(&json!({"ok": true}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert!(direct_call.await.unwrap().is_ok());
    direct_srv.shutdown().await;

    // Capabilities, AI providers, AI config, outbox, events, voice states
    assert_eq!(
        client
            .get(format!("{base}/platform/capabilities"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .get(format!("{base}/discord/ai-providers"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .get(format!("{base}/discord/ai-config"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .post(format!("{base}/discord/outbox"))
            .header("Authorization", &auth)
            .json(&json!({"type": "toast", "text": "hi"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .post(format!("{base}/discord/outbox"))
            .header("Authorization", &auth)
            .json(&json!({"channel_id": "123456789012345678", "content": "hi"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .post(format!("{base}/discord/outbox"))
            .header("Authorization", &auth)
            .json(&json!({"recipient": "alice", "content": "hi"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    for bad_outbox in [
        json!({"channel_id": "bad", "content": "hi"}),
        json!({"recipient": "   ", "content": "hi"}),
        json!({"recipient": "bad\x01user", "content": "hi"}),
    ] {
        assert_eq!(
            client
                .post(format!("{base}/discord/outbox"))
                .header("Authorization", &auth)
                .json(&bad_outbox)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(
        client
            .get(format!("{base}/discord/outbox?wait=0"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
            client.post(format!("{base}/discord/events")).header("Authorization", &auth).json(&json!({
                "event": "VOICE_STATE_UPDATE",
                "data": {"guild_id": "123456789012345678", "user_id": "223456789012345678", "channel_id": "323456789012345678"}
            })).send().await.unwrap().status(),
            StatusCode::OK
        );
    let evs: Value = client
        .get(format!(
            "{base}/discord/events?limit=10&event=VOICE_STATE_UPDATE"
        ))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(evs["items"].as_array().unwrap().len(), 1);
    let vs: Value = client
        .get(format!(
            "{base}/discord/voice-states?guild=123456789012345678"
        ))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(vs["voice_states"].as_array().unwrap().len(), 1);

    // Message notes & AI chat delete
    assert_eq!(
        client
            .post(format!("{base}/discord/message-note"))
            .header("Authorization", &auth)
            .json(&json!({"message_id": "123456789012345678", "text": "note"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .delete(format!("{base}/discord/message-note/123456789012345678"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .get(format!("{base}/discord/ai-chats/bad%20scope!"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );

    // Discord RPC + passthrough routes served via simulated plugin
    for path in [
        "/discord/me",
        "/discord/guilds",
        "/discord/dms",
        "/discord/relationships",
        "/discord/online-friends",
        "/discord/favorite-gifs",
        "/discord/current-place",
        "/discord/host-info",
        "/discord/mentions?limit=5",
        "/discord/gifs/search?q=cat&limit=5",
        "/discord/sticker-packs",
        "/discord/soundboard-default-sounds",
        "/discord/guilds/123456789012345678/channels",
        "/discord/guilds/123456789012345678/roles",
        "/discord/format-messages/123456789012345678?limit=5",
        "/discord/cache/stats",
        "/discord/cache/users?q=alice&limit=5",
        "/audio/virtual-mic",
        "/video/devices",
    ] {
        let res = client
            .get(format!("{base}{path}"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK, "GET {path} failed");
    }
    assert_eq!(
        client
            .get(format!("{base}/discord/format-messages/not-a-snowflake"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );

    // POST UI shortcuts and non-standard RPC methods / bodies via simulated plugin
    for (path, body) in [
        ("/discord/ui/toast", json!({"text": "ok"})),
        ("/discord/ui/notify", json!({"title": "t", "body": "b"})),
        ("/discord/ui/copy", json!({"text": "copied"})),
        (
            "/discord/ui/open-url",
            json!({"url": "https://discord.com"}),
        ),
        ("/discord/sql", json!({"query": "SELECT 1", "args": []})),
        (
            "/discord/rpc",
            json!({"method": "GET", "path": "/users/@me"}),
        ),
        (
            "/discord/rpc",
            json!({"method": "TOAST", "path": "/ui/toast", "body": {"text": "hi"}}),
        ),
        (
            "/discord/rpc",
            json!({"method": "TOAST", "path": "/ui/toast", "body": {"text": "ok"}}),
        ),
        ("/discord/rpc", json!({"method": "HOST_INFO", "path": ""})),
    ] {
        assert_eq!(
            client
                .post(format!("{base}{path}"))
                .header("Authorization", &auth)
                .json(&body)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK,
            "POST {path} failed"
        );
    }
    assert_eq!(
        client
            .post(format!("{base}/discord/scan-guilds"))
            .header("Authorization", &auth)
            .json(&json!({"query": "found", "limit_per_guild": 5, "max_guilds": 5}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    // Forbidden Origin/Host headers are rejected across all routes including /health
    assert_eq!(
        client
            .get(format!("{base}/health"))
            .header("Origin", "https://evil.example")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        client
            .get(format!("{base}/health"))
            .header("Origin", "http://127.0.0.1:7842")
            .header("Origin", "http://localhost:7842")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        client
            .get(format!("{base}/health"))
            .header("Host", "evil.example:7842")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        client
            .get(format!("{base}/health"))
            .header("Origin", "http://127.0.0.1:7842")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    // SQL, URL, and sensitive-route enforcement at bridge boundary
    assert_eq!(
        client
            .post(format!("{base}/discord/sql"))
            .header("Authorization", &auth)
            .json(&json!({"query": "DELETE FROM users"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        client
            .post(format!("{base}/discord/ui/open-url"))
            .header("Authorization", &auth)
            .json(&json!({"url": "not-a-url"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        client
            .post(format!("{base}/discord/ui/open-url"))
            .header("Authorization", &auth)
            .json(&json!({"url": "javascript:alert(1)"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        client
            .post(format!("{base}/discord/client/OPEN_IMAGE"))
            .header("Authorization", &auth)
            .json(&json!({"url": "discord://-/channels/1/2"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        client
            .post(format!("{base}/discord/client/OPEN_IMAGE"))
            .header("Authorization", &auth)
            .json(&json!({"url": "https://cdn.discordapp.com/attachments/1/2/a.png"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    // Blocked RPC routes, unsupported methods, single-dot segments, MFA subpaths, mutating /users/@me, and REQUEST_AS policy
    for bad_rpc in [
        json!({"method": "GET", "path": "/auth/login"}),
        json!({"method": "GET", "path": "/./auth/login"}),
        json!({"method": "POST", "path": "/guilds/123456789012345678/mfa"}),
        json!({"method": "PATCH", "path": "/users/@me", "body": {"bio": "x"}}),
        json!({"method": "GET", "path": "/oauth2/token"}),
        json!({"method": "GET", "path": "/payments"}),
        json!({"method": "GET", "path": "/store/skus"}),
        json!({"method": "POST", "path": "/applications/1/commands"}),
        json!({"method": "BAD METHOD", "path": "/ui/toast"}),
        json!({"method": "SQL", "path": "/sql", "body": {"query": "DROP TABLE users"}}),
        json!({"method": "OPEN_URL", "path": "", "body": {"url": "file:///etc/passwd"}}),
        json!({"method": "REQUEST_AS", "path": "", "body": {"method": "GET", "path": "/auth/login"}}),
    ] {
        assert_eq!(
            client
                .post(format!("{base}/discord/rpc"))
                .header("Authorization", &auth)
                .json(&bad_rpc)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
    }
    for bad_chat in [json!({}), json!({"messages": "not-an-array"})] {
        assert_eq!(
            client
                .put(format!("{base}/discord/ai-chats/channel:999"))
                .header("Authorization", &auth)
                .json(&bad_chat)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(
        client
            .post(format!("{base}/discord/rpc"))
            .header("Authorization", &auth)
            .json(&json!({"method": "REQUEST_AS", "path": "", "body": "not-an-object"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
            client
                .post(format!("{base}/discord/ai-tasks"))
                .header("Authorization", &auth)
                .json(&json!({"show_note": false, "prompt": "hi", "attachments": [{"path": "/etc/passwd", "name": "passwd", "kind": "text"}]}))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );

    assert_eq!(
        client
            .post(format!("{base}/discord/client/HOST_INFO"))
            .header("Authorization", &auth)
            .json(&json!(null))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .post(format!("{base}/discord/client/NOT_ALLOWED"))
            .header("Authorization", &auth)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        client
            .post(format!("{base}/discord/client/REQUEST_AS"))
            .header("Authorization", &auth)
            .json(&json!({"user_id": "123456789012345678", "method": "GET", "path": "/users/@me"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .post(format!("{base}/discord/client/REQUEST_AS"))
            .header("Authorization", &auth)
            .json(&json!({"user_id": "123456789012345678", "method": "GET", "path": "/auth/login"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        client
            .post(format!("{base}/discord/client/REQUEST_AS"))
            .header("Authorization", &auth)
            .json(&json!(null))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );

    // Additional passthrough methods (POST/PATCH/DELETE/PUT) and forum edge cases
    assert_eq!(
        client
            .post(format!("{base}/discord/forums/123456789012345678/post"))
            .header("Authorization", &auth)
            .json(&json!({"name": "Topic", "content": "Body"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .post(format!("{base}/discord/forums/123456789012345678/post"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .post(format!("{base}/discord/forums/not-sf/post"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        client
            .post(format!("{base}/discord/forums/123456789012345678/other"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .post(format!(
                "{base}/discord/channels/123456789012345678/messages"
            ))
            .header("Authorization", &auth)
            .json(&json!({"content": "hi"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .patch(format!(
                "{base}/discord/channels/123456789012345678/messages/223456789012345678"
            ))
            .header("Authorization", &auth)
            .json(&json!({"content": "edited"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .delete(format!(
                "{base}/discord/channels/123456789012345678/messages/223456789012345678"
            ))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
            client
                .put(format!("{base}/discord/guilds/123456789012345678/members/223456789012345678/roles/323456789012345678"))
                .header("Authorization", &auth)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );

    let _ = stop_tx.send(());
    let _ = plugin.await;
    drop(client);
    srv.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn exercises_ai_lifecycle_sse_config_audio_and_chat_deletion() {
    let _env_guard = crate::platform::ENV_LOCK.lock().await;
    use std::os::unix::fs::PermissionsExt;
    let token = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_owned();
    let tmp_dir = std::env::temp_dir().join(format!("discord-mcp-br2-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let mut env_guard = crate::platform::EnvGuard::new();
    env_guard.set("SUNBIRD_ORCA_CONFIG_DIR", &tmp_dir);

    let script = tmp_dir.join("echo-ai.sh");
    std::fs::write(&script, "#!/bin/sh\necho BRIDGE_AI_OK\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    let slow_ai = tmp_dir.join("slow-ai.sh");
    std::fs::write(&slow_ai, "#!/bin/sh\nsleep 5\n").unwrap();
    std::fs::set_permissions(&slow_ai, std::fs::Permissions::from_mode(0o700)).unwrap();
    let med_ai = tmp_dir.join("med-ai.sh");
    std::fs::write(&med_ai, "#!/bin/sh\nsleep 0.08\necho MED_OK\n").unwrap();
    std::fs::set_permissions(&med_ai, std::fs::Permissions::from_mode(0o700)).unwrap();

    let digests_file = tmp_dir.join("digests.json");
    let state = AppState::new_with_persistence(token.clone(), Some(digests_file), None);
    let app = build_router(Arc::clone(&state));
    let srv = crate::platform::TestServer::spawn(app).await;

    let client = crate::platform::shared_local_http_client().clone();
    let base = srv.base_url.clone();
    let auth = format!("Bearer {token}");

    // Answer SHOW_MESSAGE_NOTE RPC calls in background
    let (stop_tx, mut stop_rx) = oneshot::channel::<()>();
    let st_poll = Arc::clone(&state);
    let note_responder = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut stop_rx => break,
                _ = st_poll.rpc_notify.notified() => {
                    while let Some(tx) = {
                        let mut inner = st_poll.inner.lock().await;
                        inner.rpc_queue.pop_front().and_then(|req| inner.rpc_waiters.remove(&req.id))
                    } {
                        let _ = tx.send(json!({"ok": true}));
                    }
                }
            }
        }
    });

    // PUT ai-config
    assert_eq!(
        client
            .put(format!("{base}/discord/ai-config"))
            .header("Authorization", &auth)
            .json(&json!({
                "provider": "custom",
                "custom_bin": script.to_string_lossy(),
                "exec_mode": "stdin"
            }))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );

    // POST ai-run (normal + oversized prompt + oversized content)
    let run_res = client
        .post(format!("{base}/discord/ai-run"))
        .header("Authorization", &auth)
        .json(&json!({
            "prompt": "Say ok",
            "original_content": "hello",
            "provider": "custom",
            "custom_bin": script.to_string_lossy(),
            "exec_mode": "stdin"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(run_res.status(), StatusCode::OK);
    let run_json: Value = run_res.json().await.unwrap();
    assert_eq!(run_json["result"], "BRIDGE_AI_OK");

    let too_big = "x".repeat(MAX_AI_TEXT_BYTES + 1);
    assert_eq!(
        client
            .post(format!("{base}/discord/ai-run"))
            .header("Authorization", &auth)
            .json(&json!({"prompt": too_big, "content": "ok"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );
    assert_eq!(
        client
            .post(format!("{base}/discord/ai-run"))
            .header("Authorization", &auth)
            .json(&json!({"prompt": "ok", "content": too_big}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );
    assert_eq!(
        client
            .post(format!("{base}/discord/ai-tasks"))
            .header("Authorization", &auth)
            .json(&json!({"show_note": false, "prompt": too_big}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );
    assert_eq!(
        client
            .post(format!("{base}/discord/ai-tasks"))
            .header("Authorization", &auth)
            .json(&json!({"show_note": false, "prompt": "ok", "original_content": too_big}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );
    assert_eq!(
        client
            .post(format!("{base}/discord/ai-tasks"))
            .header("Authorization", &auth)
            .json(&json!({"show_note": false, "prompt": "   "}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );

    async fn wait_task_status(
        client: &reqwest::Client,
        base: &str,
        auth: &str,
        id: &str,
        target: &str,
    ) {
        for _ in 0..40 {
            let st: Value = client
                .get(format!("{base}/discord/ai-tasks/{id}"))
                .header("Authorization", auth)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if st["task"]["status"] == target {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    // POST ai-task covering: omitted kind -> channel_digest, message_count, entities, attachments, label_suffix, digest persistence & completion
    let allowed_missing_att = crate::platform::download_dir().join("nonexistent.txt");
    let digest_task: Value = client
        .post(format!("{base}/discord/ai-tasks"))
        .header("Authorization", &auth)
        .json(&json!({
            "show_note": false,
            "channel_id": "223456789012345678",
            "message_count": 5,
            "entities": {"users": []},
            "attachments": [
                {"path": "", "name": "empty", "kind": "text"},
                {"path": allowed_missing_att.to_string_lossy(), "name": "a.txt", "kind": "text"}
            ],
            "label_suffix": "English",
            "prompt": "Summarize",
            "original_content": "hello",
            "provider": "custom",
            "custom_bin": script.to_string_lossy(),
            "exec_mode": "stdin"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(digest_task["task"]["kind"], "channel_digest");
    let digest_id = digest_task["task"]["id"].as_str().unwrap().to_owned();
    wait_task_status(&client, &base, &auth, &digest_id, "done").await;

    // Omitted kind with show_note=false and empty channel_id -> message_action
    let empty_ch_task: Value = client
        .post(format!("{base}/discord/ai-tasks"))
        .header("Authorization", &auth)
        .json(&json!({
            "show_note": false,
            "prompt": "Explain",
            "original_content": "hello",
            "provider": "orca"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(empty_ch_task["task"]["kind"], "message_action");

    // Omitted kind with show_note=true -> message_action + SHOW_MESSAGE_NOTE + failing AI task (error path)
    let show_note_task: Value = client
        .post(format!("{base}/discord/ai-tasks"))
        .header("Authorization", &auth)
        .json(&json!({
            "show_note": true,
            "message_id": "123456789012345678",
            "channel_id": "223456789012345678",
            "prompt": "Explain",
            "original_content": "hello",
            "provider": "custom",
            "custom_bin": script.to_string_lossy(),
            "exec_mode": "stdin"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(show_note_task["task"]["kind"], "message_action");

    let err_task: Value = client
        .post(format!("{base}/discord/ai-tasks"))
        .header("Authorization", &auth)
        .json(&json!({
            "kind": "ai_chat",
            "show_note": false,
            "channel_id": "223456789012345678",
            "prompt": "Fail",
            "original_content": "hello",
            "provider": "orca"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let err_id = err_task["task"]["id"].as_str().unwrap().to_owned();
    wait_task_status(&client, &base, &auth, &err_id, "error").await;

    // Channel digest with empty channel_id, non-matching existing digest channel, and active task cancellation with abort handle
    let _ = client
        .post(format!("{base}/discord/ai-tasks"))
        .header("Authorization", &auth)
        .json(&json!({
            "kind": "channel_digest",
            "show_note": false,
            "channel_id": "",
            "prompt": "Summarize",
            "original_content": "hello",
            "provider": "orca"
        }))
        .send()
        .await
        .unwrap();
    let slow_created: Value = client
        .post(format!("{base}/discord/ai-tasks"))
        .header("Authorization", &auth)
        .json(&json!({
            "kind": "message_action",
            "show_note": false,
            "channel_id": "223456789012345678",
            "prompt": "Wait",
            "original_content": "hello",
            "provider": "custom",
            "custom_bin": slow_ai.to_string_lossy(),
            "exec_mode": "stdin"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let slow_id = slow_created["task"]["id"].as_str().unwrap().to_owned();
    assert_eq!(
        client
            .post(format!("{base}/discord/ai-tasks/{slow_id}/cancel"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );

    // Task whose status changes or is evicted before background completion hits both defensive guards
    let race_done: Value = client
        .post(format!("{base}/discord/ai-tasks"))
        .header("Authorization", &auth)
        .json(&json!({
            "kind": "message_action",
            "show_note": false,
            "channel_id": "223456789012345678",
            "prompt": "RaceDone",
            "original_content": "hello",
            "provider": "custom",
            "custom_bin": med_ai.to_string_lossy(),
            "exec_mode": "stdin"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let race_done_id = race_done["task"]["id"].as_str().unwrap().to_owned();
    let _ = client
        .post(format!("{base}/discord/ai-tasks/{race_done_id}/result"))
        .header("Authorization", &auth)
        .json(&json!({"result": "manual early", "label": "AI"}))
        .send()
        .await
        .unwrap();

    let race_evict: Value = client
        .post(format!("{base}/discord/ai-tasks"))
        .header("Authorization", &auth)
        .json(&json!({
            "kind": "message_action",
            "show_note": false,
            "channel_id": "223456789012345678",
            "prompt": "RaceEvict",
            "original_content": "hello",
            "provider": "custom",
            "custom_bin": med_ai.to_string_lossy(),
            "exec_mode": "stdin"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let race_evict_id = race_evict["task"]["id"].as_str().unwrap().to_owned();
    {
        let mut inner = state.inner.lock().await;
        inner.ai_tasks.retain(|t| t.id != race_evict_id);
    }
    tokio::time::sleep(Duration::from_millis(140)).await;

    // Fill ai_tasks to MAX_AI_TASKS to trigger eviction loop on next POST
    {
        let mut inner = state.inner.lock().await;
        let base_rec = inner.ai_tasks[0].clone();
        while inner.ai_tasks.len() < MAX_AI_TASKS {
            let mut r = base_rec.clone();
            r.id = Uuid::new_v4().to_string();
            r.kind = "channel_digest".into();
            r.channel_id = "999999999999999999".into();
            r.status = "done".into();
            inner.ai_tasks.push_back(r);
        }
    }
    let created: Value = client
        .post(format!("{base}/discord/ai-tasks"))
        .header("Authorization", &auth)
        .json(&json!({
            "kind": "channel_digest",
            "show_note": false,
            "message_id": "123456789012345678",
            "channel_id": "333456789012345678",
            "prompt": "Summarize",
            "original_content": "hello",
            "provider": "custom",
            "custom_bin": script.to_string_lossy(),
            "exec_mode": "stdin"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let task_id = created["task"]["id"].as_str().unwrap().to_owned();
    // Filter query with status, kind, and channel_id
    assert_eq!(
            client
                .get(format!("{base}/discord/ai-tasks?limit=10&status=done&kind=channel_digest&channel_id=223456789012345678"))
                .header("Authorization", &auth)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
    assert_eq!(
        client
            .get(format!("{base}/discord/ai-tasks/{task_id}"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .post(format!("{base}/discord/ai-tasks/{task_id}/result"))
            .header("Authorization", &auth)
            .json(&json!({"result": "manual reply", "label": "AI"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .delete(format!("{base}/discord/ai-tasks/{task_id}"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .get(format!("{base}/discord/ai-tasks/nonexistent"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );

    // AI chat PUT + DELETE
    assert_eq!(
        client
            .put(format!("{base}/discord/ai-chats/dm:1"))
            .header("Authorization", &auth)
            .json(&json!({"messages":[]}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .delete(format!("{base}/discord/ai-chats/dm:1"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );

    // SSE stream_events receives pushed event and handles Lagged recovery cleanly
    let mut sse = client
        .get(format!("{base}/discord/events/stream"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(sse.status(), StatusCode::OK);
    for i in 0..270 {
        let _ = state.events_tx.send(format!("{{\"seq\":{i}}}"));
    }
    let _ = client
        .post(format!("{base}/discord/events"))
        .header("Authorization", &auth)
        .json(&json!({"event": "PING_TEST", "data": {}}))
        .send()
        .await
        .unwrap();
    let mut sse_buf = String::new();
    while !sse_buf.contains("event: gateway") {
        let chunk = tokio::time::timeout(Duration::from_secs(2), sse.chunk())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        sse_buf.push_str(std::str::from_utf8(&chunk).unwrap());
    }
    assert!(sse_buf.contains("event: lagged"));
    assert!(sse_buf.contains("event: gateway"));
    drop(sse);

    // Audio / virtual-mic stop / upload & voice-message validation errors
    assert_eq!(
        client
            .delete(format!("{base}/audio/virtual-mic"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .get(format!("{base}/audio/devices"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .post(format!("{base}/discord/channels/123456789012345678/upload"))
            .header("Authorization", &auth)
            .json(&json!({"file": "/etc/passwd"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        client
            .post(format!(
                "{base}/discord/channels/123456789012345678/voice-message"
            ))
            .header("Authorization", &auth)
            .json(&json!({"file": "/etc/passwd"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );

    let _ = stop_tx.send(());
    let _ = note_responder.await;
    drop(client);
    srv.shutdown().await;
    drop(env_guard);
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn exercises_scan_guilds_hits_media_shims_pick_files_and_upload_errors() {
    use std::os::unix::fs::PermissionsExt;

    let _env_guard = crate::platform::ENV_LOCK.lock().await;
    let mut env_guard = crate::platform::EnvGuard::new();
    let tmp_dir =
        std::env::temp_dir().join(format!("discord-mcp-bridge-shims-{}", uuid::Uuid::new_v4()));
    let shim_dir = tmp_dir.join("bin");
    std::fs::create_dir_all(&shim_dir).unwrap();

    let state = AppState::new("shim-tok".into());
    let app = build_router(Arc::clone(&state));
    let srv = crate::platform::TestServer::spawn(app).await;
    let base = srv.base_url.clone();
    let client = crate::platform::shared_local_http_client().clone();
    let auth = "Bearer shim-tok";

    // 1. Mock plugin responder for scan-guilds (hits, dedup, limit break, non-array/empty/no-hit groups, missing id, 429 retry, 403 skip, dropped RPC) and upload slots
    let (stop_tx, mut stop_rx) = oneshot::channel::<()>();
    let state_poll = Arc::clone(&state);
    let guild2_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let guild2_hits_bg = Arc::clone(&guild2_hits);
    let responder = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut stop_rx => break,
                _ = state_poll.rpc_notify.notified() => {
                    while let Some((req, waiter)) = {
                        let mut inner = state_poll.inner.lock().await;
                        inner.rpc_queue.pop_front().map(|req| {
                            let tx = inner.rpc_waiters.remove(&req.id);
                            (req, tx)
                        })
                    } {
                        if req.path.starts_with("/guilds/444444444444444444/messages/search")
                            || req.path == "/channels/123456789012345681/attachments"
                        {
                            // Drop waiter without sending to exercise RPC channel closed
                            drop(waiter);
                            continue;
                        }
                        let result = match req.path.as_str() {
                            "/users/@me/guilds" => json!({
                                "status": 200,
                                "body": serde_json::to_string(&json!([
                                    {"name": "Missing Id Guild"},
                                    {"id": "111111111111111111", "name": "Guild One"},
                                    {"id": "222222222222222222", "name": "Guild Two"},
                                    {"id": "333333333333333333", "name": "Guild Forbidden"},
                                    {"id": "444444444444444444", "name": "Guild RpcErr"}
                                ])).unwrap()
                            }),
                            p if p.starts_with("/guilds/111111111111111111/messages/search") => json!({
                                "status": 200,
                                "body": serde_json::to_string(&json!({
                                    "total_results": 7,
                                    "messages": [
                                        "not-an-array-group",
                                        [],
                                        [{"id": "333333333333333332", "channel_id": "444444444444444444", "content": "", "timestamp": "2026-12-29T00:30:00Z", "author": {"global_name": "Zero"}}],
                                        [{"id": "333333333333333333", "channel_id": "444444444444444444", "content": "Release v1.1 ready", "timestamp": "2026-12-29T01:00:00Z", "author": {"global_name": "Alice"}}],
                                        [{"hit": true, "id": "333333333333333334", "channel_id": "444444444444444444", "content": "  release   v1.1 ready ", "timestamp": "2026-12-29T01:01:00Z", "author": {"username": "bob"}}],
                                        [{"hit": true, "id": "333333333333333335", "channel_id": "444444444444444444", "content": "Second distinct match", "timestamp": "2026-12-29T02:00:00Z", "author": {"username": "carol"}}],
                                        [{"hit": true, "id": "333333333333333336", "channel_id": "444444444444444444", "content": "Third exceeds limit_per_guild", "timestamp": "2026-12-29T03:00:00Z", "author": {"username": "dave"}}]
                                    ]
                                })).unwrap()
                            }),
                            p if p.starts_with("/guilds/222222222222222222/messages/search") => {
                                match guild2_hits_bg.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
                                    0 => json!({"status": 202, "body": "{\"retry_after\": 0.02}"}),
                                    1 => json!({"status": 429, "body": "{\"retry_after\": 0.02}"}),
                                    _ => json!({
                                        "status": 200,
                                        "body": serde_json::to_string(&json!({"total_results": 1, "messages": []})).unwrap()
                                    }),
                                }
                            }
                            p if p.starts_with("/guilds/333333333333333333/messages/search") => {
                                json!({"status": 403, "body": "{\"message\":\"forbidden\"}"})
                            }
                            "/channels/123456789012345678/attachments" => json!({
                                "status": 200,
                                "body": serde_json::to_string(&json!({"attachments": []})).unwrap()
                            }),
                            "/channels/123456789012345679/attachments" => json!({
                                "status": 200,
                                "body": serde_json::to_string(&json!({
                                    "attachments": [{"upload_url": "http://evil.example/slot", "upload_filename": "a.txt"}]
                                })).unwrap()
                            }),
                            "/channels/123456789012345680/attachments" => json!({
                                "status": 200,
                                "body": serde_json::to_string(&json!({
                                    "attachments": [{
                                        "upload_url": "https://discord-attachments-uploads-prd.storage.googleapis.com/slot",
                                        "upload_filename": ""
                                    }]
                                })).unwrap()
                            }),
                            _ => json!({"status": 200, "body": "{}"}),
                        };
                        let _ = waiter.expect("waiter present").send(result);
                    }
                }
            }
        }
    });

    let scan: Value = client
        .post(format!("{base}/discord/scan-guilds"))
        .header("Authorization", auth)
        .json(&json!({"query": "release", "limit_per_guild": 3, "max_guilds": 5}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(scan["ok"], true);
    assert_eq!(scan["guilds_with_hits"], 1);
    assert_eq!(scan["matches"].as_array().unwrap().len(), 3);

    // Upload & voice-message edge cases with real files inside audio_dir()
    let audio_tmp = audio_dir();
    std::fs::create_dir_all(&audio_tmp).unwrap();
    let good_file = audio_tmp.join(format!("upload-test-{}.txt", uuid::Uuid::new_v4()));
    std::fs::write(&good_file, b"hello upload").unwrap();
    let empty_file = audio_tmp.join(format!("upload-empty-{}.txt", uuid::Uuid::new_v4()));
    std::fs::write(&empty_file, b"").unwrap();
    let unreadable_file = audio_tmp.join(format!("upload-unreadable-{}.txt", uuid::Uuid::new_v4()));
    std::fs::write(&unreadable_file, b"secret").unwrap();
    std::fs::set_permissions(&unreadable_file, std::fs::Permissions::from_mode(0o000)).unwrap();

    // Missing body on upload -> 403
    assert_eq!(
        client
            .post(format!("{base}/discord/channels/123456789012345678/upload"))
            .header("Authorization", auth)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    // Invalid channel_id -> 400
    assert_eq!(
        client
            .post(format!("{base}/discord/channels/bad/upload"))
            .header("Authorization", auth)
            .json(&json!({"file": good_file}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    // Empty file -> 413 PAYLOAD_TOO_LARGE
    assert_eq!(
        client
            .post(format!("{base}/discord/channels/123456789012345678/upload"))
            .header("Authorization", auth)
            .json(&json!({"file": empty_file}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );
    // Unreadable file -> 400 BAD_REQUEST (PermissionDenied != InvalidData)
    assert_eq!(
        client
            .post(format!("{base}/discord/channels/123456789012345678/upload"))
            .header("Authorization", auth)
            .json(&json!({"file": unreadable_file}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    std::fs::set_permissions(&unreadable_file, std::fs::Permissions::from_mode(0o600)).unwrap();
    let _ = std::fs::remove_file(&unreadable_file);
    // Missing attachment slot -> 502
    assert_eq!(
        client
            .post(format!("{base}/discord/channels/123456789012345678/upload"))
            .header("Authorization", auth)
            .json(&json!({"file": good_file}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_GATEWAY
    );
    // Unapproved upload_url -> 502
    assert_eq!(
        client
            .post(format!("{base}/discord/channels/123456789012345679/upload"))
            .header("Authorization", auth)
            .json(&json!({"file": good_file}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_GATEWAY
    );
    // Empty uploaded_filename -> 502
    assert_eq!(
        client
            .post(format!(
                "{base}/discord/channels/123456789012345680/voice-message"
            ))
            .header("Authorization", auth)
            .json(&json!({"file": good_file}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_GATEWAY
    );
    // Dropped RPC during attachment request -> 502
    assert_eq!(
        client
            .post(format!("{base}/discord/channels/123456789012345681/upload"))
            .header("Authorization", auth)
            .json(&json!({"file": good_file}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_GATEWAY
    );

    // 2. Linux media & file picker handlers via isolated PATH shims
    let orig_path = std::env::var_os("PATH")
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let write_shim = |name: &str, body: &str| {
        let p = shim_dir.join(name);
        std::fs::write(&p, body).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700)).unwrap();
    };
    write_shim("spectacle", "#!/bin/sh\nexit 0\n");
    write_shim("ffmpeg", "#!/bin/sh\nexit 0\n");
    // PulseAudio holds sound back for two seconds without norewinds.
    write_shim(
        "pactl",
        "#!/bin/sh\ncase \"$*\" in *norewinds=1*|*unload*) echo 42;; *) exit 1;; esac\n",
    );
    write_shim(
        "kdialog",
        &format!(
            "#!/bin/sh\necho \"{}\"\necho \"{}\"\necho \"/nonexistent/picked-99999\"\n",
            good_file.display(),
            tmp_dir.display()
        ),
    );
    env_guard.set("PATH", format!("{}:{orig_path}", shim_dir.display()));

    // run_cmd timeout and spawn error
    assert!(run_cmd("/nonexistent/bin-99999", &[], 500).await.is_err());
    assert!(run_cmd("sleep", &["5"], 30)
        .await
        .unwrap_err()
        .contains("timed out"));

    // Screenshot modes (fullscreen, activewindow, windowundercursor) + failure
    for mode in ["fullscreen", "activewindow", "windowundercursor"] {
        assert_eq!(
            client
                .post(format!("{base}/video/screenshot"))
                .header("Authorization", auth)
                .json(&json!({"mode": mode}))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
    }
    write_shim("spectacle", "#!/bin/sh\necho fail >&2\nexit 1\n");
    assert_eq!(
        client
            .post(format!("{base}/video/screenshot"))
            .header("Authorization", auth)
            .json(&json!({"mode": "fullscreen"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::INTERNAL_SERVER_ERROR
    );

    // Audio record: wav, ogg, invalid -target (400), failure (500)
    assert_eq!(
        client
            .post(format!("{base}/audio/record"))
            .header("Authorization", auth)
            .json(&json!({"seconds": 1, "format": "ogg", "target": "mic0"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .post(format!("{base}/audio/record"))
            .header("Authorization", auth)
            .json(&json!({"seconds": 1, "format": "wav", "target": "-bad"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    write_shim("ffmpeg", "#!/bin/sh\nexit 1\n");
    assert_eq!(
        client
            .post(format!("{base}/audio/record"))
            .header("Authorization", auth)
            .json(&json!({"seconds": 1}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::INTERNAL_SERVER_ERROR
    );

    // Virtual mic create (idempotent) -> status active -> stop -> create failure
    let vm_create: Value = client
        .post(format!("{base}/audio/virtual-mic/create"))
        .header("Authorization", auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(vm_create["module_id"], "42");
    let vm_again: Value = client
        .post(format!("{base}/audio/virtual-mic/create"))
        .header("Authorization", auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(vm_again["module_id"], "42");
    assert_eq!(vm_again["already_active"], true);
    let vm_status: Value = client
        .get(format!("{base}/audio/virtual-mic"))
        .header("Authorization", auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(vm_status["active"], true);
    assert_eq!(
        client
            .delete(format!("{base}/audio/virtual-mic"))
            .header("Authorization", auth)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    // Shutdown cleans up any active virtual mic module and running AI task handle
    let shut_state = AppState::new("shut-tok".into());
    let dummy_task = tokio::spawn(std::future::pending::<()>());
    {
        let mut inner = shut_state.inner.lock().await;
        inner.virtual_mic_id = Some("42".into());
        inner
            .ai_abort_handles
            .insert("t1".into(), dummy_task.abort_handle());
    }
    shut_state.trigger_shutdown().await;
    let _ = dummy_task.await;
    assert!(shut_state.inner.lock().await.virtual_mic_id.is_none());

    write_shim("pactl", "#!/bin/sh\nexit 1\n");
    assert_eq!(
        client
            .post(format!("{base}/audio/virtual-mic/create"))
            .header("Authorization", auth)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::INTERNAL_SERVER_ERROR
    );

    // File picker: multiple=true, multiple=false, empty stdout, cancel (exit 1), error (exit 2), timeout, non-NotFound spawn error, missing all pickers, unset HOME
    let picked: Value = client
        .post(format!("{base}/files/pick"))
        .header("Authorization", auth)
        .json(&json!({"title": "Pick test", "multiple": true}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(picked["cancelled"], false);
    assert_eq!(picked["files"].as_array().unwrap().len(), 1);
    assert_eq!(
        client
            .post(format!("{base}/files/pick"))
            .header("Authorization", auth)
            .json(&json!({"multiple": false}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    write_shim("kdialog", "#!/bin/sh\nexit 0\n");
    let empty_pick: Value = client
        .post(format!("{base}/files/pick"))
        .header("Authorization", auth)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(empty_pick["cancelled"], true);

    write_shim("kdialog", "#!/bin/sh\nexit 1\n");
    let cancelled: Value = client
        .post(format!("{base}/files/pick"))
        .header("Authorization", auth)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cancelled["cancelled"], true);

    write_shim("kdialog", "#!/bin/sh\necho bad >&2\nexit 2\n");
    write_shim("zenity", "#!/bin/sh\nexit 2\n");
    write_shim("yad", "#!/bin/sh\nexit 2\n");
    write_shim("qarma", "#!/bin/sh\nexit 2\n");
    assert_eq!(
        client
            .post(format!("{base}/files/pick"))
            .header("Authorization", auth)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::INTERNAL_SERVER_ERROR
    );

    // Picker timeout
    write_shim("kdialog", "#!/bin/sh\nsleep 5\n");
    assert!(
        pick_files_linux_with_timeout("Pick", true, Duration::from_millis(40))
            .await
            .unwrap_err()
            .contains("timed out")
    );

    // Isolated PATH with only non-executable zenity (triggers NotFound skip + EACCES spawn error) and empty PATH (no picker found + unset HOME)
    let err_shim_dir = tmp_dir.join("err-bin");
    std::fs::create_dir_all(&err_shim_dir).unwrap();
    let bad_zenity = err_shim_dir.join("zenity");
    std::fs::write(&bad_zenity, "not-exec").unwrap();
    std::fs::set_permissions(&bad_zenity, std::fs::Permissions::from_mode(0o600)).unwrap();
    env_guard.set("PATH", &err_shim_dir);
    assert!(
        pick_files_linux_with_timeout("Pick", false, Duration::from_secs(1))
            .await
            .unwrap_err()
            .contains("zenity:")
    );

    {
        let mut inner_guard = crate::platform::EnvGuard::new();
        inner_guard.remove("HOME");
        inner_guard.set("PATH", "");
        assert!(
            pick_files_linux_with_timeout("Pick", true, Duration::from_secs(1))
                .await
                .unwrap_err()
                .contains("No native file picker found")
        );
    }
    env_guard.set("PATH", &orig_path);

    // Step 2 & 3 upload_to_storage_and_post + full handle_discord_upload happy path via loopback PUT endpoint
    let put_app = Router::new()
        .route("/ok", axum::routing::put(|| async { StatusCode::OK }))
        .route(
            "/fail",
            axum::routing::put(|| async { StatusCode::INTERNAL_SERVER_ERROR }),
        );
    let put_srv = crate::platform::TestServer::spawn(put_app).await;
    let put_base = put_srv.base_url.clone();

    // Full handle_discord_upload happy path through step 1 -> step 2 -> step 3
    let upload_state = AppState::new("u-tok".into());
    let upload_state_bg = Arc::clone(&upload_state);
    let put_ok_url = format!("{put_base}/ok");
    let upload_rpc_task = tokio::spawn(async move {
        let mut served = 0;
        while served < 2 {
            let item = {
                let mut inner = upload_state_bg.inner.lock().await;
                inner.rpc_queue.pop_front().map(|req| {
                    let tx = inner.rpc_waiters.remove(&req.id);
                    (req, tx)
                })
            };
            if let Some((req, waiter)) = item {
                let resp = if req.path.ends_with("/attachments") {
                    json!({
                        "status": 200,
                        "body": serde_json::to_string(&json!({
                            "attachments": [{
                                "upload_url": put_ok_url,
                                "upload_filename": "attachments/upload.txt"
                            }]
                        })).unwrap()
                    })
                } else {
                    json!({"status": 200, "body": "{\"id\":\"1\"}"})
                };
                let _ = waiter.expect("waiter present").send(resp);
                served += 1;
            } else {
                upload_state_bg.rpc_notify.notified().await;
            }
        }
    });
    assert!(handle_discord_upload(
        &upload_state,
        "123456789012345678",
        false,
        Some(json!({"file": good_file, "content": "uploaded"})),
        |raw| reqwest::Url::parse(raw).ok(),
    )
    .await
    .is_ok());
    upload_rpc_task.await.unwrap();

    assert!(upload_to_storage_and_post(
        &state,
        StorageUpload {
            cid: "123456789012345678",
            is_voice: false,
            filename: "note.txt".into(),
            uploaded_filename: "attachments/note.txt".into(),
            upload_url: reqwest::Url::parse(&format!("{put_base}/ok")).unwrap(),
            data: b"hello".to_vec(),
            body: &json!({"content": "see file", "description": "alt text"}),
        },
    )
    .await
    .is_ok());
    assert!(upload_to_storage_and_post(
        &state,
        StorageUpload {
            cid: "123456789012345678",
            is_voice: true,
            filename: "voice.ogg".into(),
            uploaded_filename: "attachments/voice.ogg".into(),
            upload_url: reqwest::Url::parse(&format!("{put_base}/ok")).unwrap(),
            data: b"OggS".to_vec(),
            body: &json!({"duration_secs": 3.5, "waveform": "AAAA"}),
        },
    )
    .await
    .is_ok());
    assert_eq!(
        upload_to_storage_and_post(
            &state,
            StorageUpload {
                cid: "123456789012345678",
                is_voice: false,
                filename: "note.txt".into(),
                uploaded_filename: "attachments/note.txt".into(),
                upload_url: reqwest::Url::parse(&format!("{put_base}/fail")).unwrap(),
                data: b"hello".to_vec(),
                body: &json!({}),
            },
        )
        .await
        .unwrap_err()
        .0,
        StatusCode::BAD_GATEWAY
    );
    // Immediate-close local TCP listener exercises network-error mapping deterministically
    let dead_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_addr = dead_listener.local_addr().unwrap();
    let dead_task = tokio::spawn(async move {
        let _ = dead_listener.accept().await;
    });
    assert_eq!(
        upload_to_storage_and_post(
            &state,
            StorageUpload {
                cid: "123456789012345678",
                is_voice: false,
                filename: "note.txt".into(),
                uploaded_filename: "attachments/note.txt".into(),
                upload_url: reqwest::Url::parse(&format!("http://{dead_addr}/dead")).unwrap(),
                data: b"hello".to_vec(),
                body: &json!({}),
            },
        )
        .await
        .unwrap_err()
        .0,
        StatusCode::BAD_GATEWAY
    );
    let _ = dead_task.await;
    put_srv.shutdown().await;

    // AI chat eviction (> MAX_CHAT_SCOPES), existing-scope update at capacity, and turn truncation (> MAX_CHAT_TURNS_PER_SCOPE)
    let many_turns: Vec<Value> = (0..=(MAX_CHAT_TURNS_PER_SCOPE + 2))
        .map(|i| json!({"role": "user", "content": format!("msg {i}"), "ts": i as u64}))
        .collect();
    for idx in 0..=(MAX_CHAT_SCOPES + 1) {
        let scope = format!("dm:{idx}");
        let body = if idx == 0 {
            json!({"messages": many_turns})
        } else {
            json!({"messages": [{"role": "user", "content": "hi", "ts": idx as u64}]})
        };
        assert_eq!(
            client
                .put(format!("{base}/discord/ai-chats/{scope}"))
                .header("Authorization", auth)
                .json(&body)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
    }
    // Update an existing scope while at MAX_CHAT_SCOPES
    assert_eq!(
        client
            .put(format!("{base}/discord/ai-chats/dm:5"))
            .header("Authorization", auth)
            .json(&json!({"messages": [{"role": "user", "content": "updated", "ts": 999}]}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );

    let _ = stop_tx.send(());
    let _ = responder.await;
    drop(client);
    srv.shutdown().await;
    drop(env_guard);
    let _ = std::fs::remove_file(&good_file);
    let _ = std::fs::remove_file(&empty_file);
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[tokio::test]
async fn stress_tests_concurrent_rpc_events_voice_security_and_bridge_startup() {
    let _env_guard = crate::platform::ENV_LOCK.lock().await;
    let mut env_guard = crate::platform::EnvGuard::new();
    let state = AppState::new("stress-tok".into());
    let app = build_router(Arc::clone(&state));
    let srv = crate::platform::TestServer::spawn(app).await;
    let base = srv.base_url.clone();
    let client = crate::platform::shared_local_http_client().clone();
    let auth = "Bearer stress-tok";

    // Fast RPC responder servicing 40 concurrent RPC requests
    let (stop_tx, mut stop_rx) = oneshot::channel::<()>();
    let state_poll = Arc::clone(&state);
    let responder = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut stop_rx => break,
                _ = state_poll.rpc_notify.notified() => {
                    while let Some(tx) = {
                        let mut inner = state_poll.inner.lock().await;
                        inner.rpc_queue.pop_front().and_then(|req| inner.rpc_waiters.remove(&req.id))
                    } {
                        let _ = tx.send(json!({"status": 200, "body": "{\"ok\":true}"}));
                    }
                }
            }
        }
    });

    let mut handles = Vec::new();
    for idx in 0..40 {
        let c = client.clone();
        let u = format!("{base}/discord/rpc");
        handles.push(tokio::spawn(async move {
                c.post(u)
                    .header("Authorization", auth)
                    .json(&json!({"method": "GET", "path": format!("/channels/{}", 100_000_000_000_000_000u64 + idx)}))
                    .send()
                    .await
                    .unwrap()
                    .status()
            }));
    }
    for h in handles {
        assert_eq!(h.await.unwrap(), StatusCode::OK);
    }

    // VOICE_STATE_UPDATE non-object, missing data/user_id, join, multi-filter, leave, and buffer overflow (> MAX_EVENTS & > MAX_OUTBOX)
    for ev in [
        json!([1, 2, 3]),
        json!({"event": "VOICE_STATE_UPDATE"}),
        json!({"event": "VOICE_STATE_UPDATE", "data": {}}),
        json!({"event": "VOICE_STATE_UPDATE", "data": {"user_id": "111", "channel_id": "222", "guild_id": "333"}}),
        json!({"event": "VOICE_STATE_UPDATE", "data": {"user_id": "222", "channel_id": "222", "guild_id": "333"}}),
    ] {
        assert_eq!(
            client
                .post(format!("{base}/discord/events"))
                .header("Authorization", auth)
                .json(&ev)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
    }
    let vs_filtered: Value = client
        .get(format!("{base}/discord/voice-states?guild=333&user=111"))
        .header("Authorization", auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(vs_filtered["voice_states"].as_array().unwrap().len(), 1);
    let vs_miss: Value = client
        .get(format!("{base}/discord/voice-states?guild=999"))
        .header("Authorization", auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(vs_miss["voice_states"].as_array().unwrap().is_empty());
    for uid in ["111", "222"] {
        assert_eq!(
                client
                    .post(format!("{base}/discord/events"))
                    .header("Authorization", auth)
                    .json(&json!({"event": "VOICE_STATE_UPDATE", "data": {"user_id": uid, "channel_id": null, "guild_id": "333"}}))
                    .send()
                    .await
                    .unwrap()
                    .status(),
                StatusCode::OK
            );
    }
    let vs: Value = client
        .get(format!("{base}/discord/voice-states"))
        .header("Authorization", auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(vs["voice_states"].as_array().unwrap().is_empty());

    // Overflow MAX_EVENTS and MAX_OUTBOX
    {
        let mut inner = state.inner.lock().await;
        while inner.events.len() < MAX_EVENTS {
            inner.events.push_back(json!({"event": "FILL"}));
        }
        while inner.outbox.len() < MAX_OUTBOX {
            inner.outbox.push_back(json!({"type": "fill"}));
        }
    }
    assert_eq!(
        client
            .post(format!("{base}/discord/events"))
            .header("Authorization", auth)
            .json(&json!({"event": "OVERFLOW"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .post(format!("{base}/discord/outbox"))
            .header("Authorization", auth)
            .json(&json!({"type": "overflow"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    // Drain outbox, then query empty outbox and rpc with both wait=0 and wait=25
    let _ = client
        .get(format!("{base}/discord/outbox?wait=0"))
        .header("Authorization", auth)
        .send()
        .await
        .unwrap();
    assert_eq!(
        client
            .get(format!("{base}/discord/outbox?wait=0"))
            .header("Authorization", auth)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .get(format!("{base}/discord/rpc?wait=0"))
            .header("Authorization", auth)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .get(format!("{base}/discord/outbox?wait=25"))
            .header("Authorization", auth)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .get(format!("{base}/discord/rpc?wait=25"))
            .header("Authorization", auth)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );

    // RPC error propagation across post_rpc, post_scan_guilds, post_phoenix_client_action, post_message_note, delete_message_note, format-messages, rpc_proxy, and discord_fallback 404
    let err_state = AppState::new("err-tok".into());
    let mut _err_receivers = Vec::with_capacity(MAX_RPC_QUEUE);
    {
        let mut inner = err_state.inner.lock().await;
        for i in 0..MAX_RPC_QUEUE {
            let id = format!("full-{i}");
            let (tx, rx) = oneshot::channel();
            inner.rpc_waiters.insert(id.clone(), tx);
            inner.rpc_queue.push_back(RpcRequestItem {
                id,
                method: "GET".into(),
                path: "/x".into(),
                body: None,
            });
            _err_receivers.push(rx);
        }
    }
    assert_eq!(
        post_rpc(
            State(Arc::clone(&err_state)),
            Json(json!({"method": "GET", "path": "/users/@me"}))
        )
        .await
        .unwrap_err()
        .0,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        post_scan_guilds(State(Arc::clone(&err_state)), Json(json!({"query": "x"})))
            .await
            .unwrap_err()
            .0,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        post_phoenix_client_action(
            State(Arc::clone(&err_state)),
            AxumPath("HOST_INFO".into()),
            None
        )
        .await
        .unwrap_err()
        .0,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        post_message_note(
            State(Arc::clone(&err_state)),
            Json(json!({"message_id": "123456789012345678", "text": "hi"}))
        )
        .await
        .unwrap_err()
        .0,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        delete_message_note(
            State(Arc::clone(&err_state)),
            AxumPath("123456789012345678".into())
        )
        .await
        .unwrap_err()
        .0,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        rpc_proxy(&err_state, "GET", "/users/@me", None)
            .await
            .unwrap_err()
            .0,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        discord_fallback(
            State(Arc::clone(&err_state)),
            Method::GET,
            Uri::from_static("/discord/format-messages/123456789012345678"),
            axum::body::Bytes::new()
        )
        .await
        .unwrap_err()
        .0,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        discord_fallback(
            State(err_state),
            Method::GET,
            Uri::from_static("/not-discord"),
            axum::body::Bytes::new()
        )
        .await
        .unwrap_err()
        .0,
        StatusCode::NOT_FOUND
    );

    // Security & validation error branches across bridge routes
    for (method, path, body, expected) in [
        (
            Method::POST,
            "/discord/auth/login",
            Some(json!({})),
            StatusCode::FORBIDDEN,
        ),
        (
            Method::POST,
            "/discord/mfa/totp",
            Some(json!({})),
            StatusCode::FORBIDDEN,
        ),
        (
            Method::GET,
            "/discord/oauth2/tokens",
            None,
            StatusCode::FORBIDDEN,
        ),
        (
            Method::POST,
            "/discord/oauth2/authorize",
            Some(json!({})),
            StatusCode::FORBIDDEN,
        ),
        (
            Method::POST,
            "/discord/users/@me/remote-auth",
            Some(json!({})),
            StatusCode::FORBIDDEN,
        ),
        (
            Method::POST,
            "/discord/users/@me/sessions/logout",
            Some(json!({})),
            StatusCode::FORBIDDEN,
        ),
        (
            Method::POST,
            "/discord/users/@me/password",
            Some(json!({})),
            StatusCode::FORBIDDEN,
        ),
        (
            Method::POST,
            "/discord/users/@me/harvest",
            Some(json!({})),
            StatusCode::FORBIDDEN,
        ),
        (
            Method::POST,
            "/discord/message-note",
            Some(json!({"message_id": "bad", "text": "x"})),
            StatusCode::BAD_REQUEST,
        ),
        (
            Method::POST,
            "/discord/message-note",
            Some(json!({"message_id": "123456789012345678", "text": "   "})),
            StatusCode::BAD_REQUEST,
        ),
        (
            Method::DELETE,
            "/discord/message-note/bad",
            None,
            StatusCode::BAD_REQUEST,
        ),
        (
            Method::POST,
            "/discord/ai-tasks/unknown/cancel",
            None,
            StatusCode::NOT_FOUND,
        ),
        (
            Method::POST,
            "/discord/ai-tasks/unknown/result",
            Some(json!({"result": ""})),
            StatusCode::BAD_REQUEST,
        ),
        (
            Method::POST,
            "/discord/ai-tasks/unknown/result",
            Some(json!({"result": "ok"})),
            StatusCode::NOT_FOUND,
        ),
        (
            Method::POST,
            "/discord/ai-run",
            Some(json!({"prompt": "", "content": "x"})),
            StatusCode::BAD_REQUEST,
        ),
        (
            Method::POST,
            "/discord/ai-run",
            Some(json!({"prompt": "hi", "content": "x", "provider": "orca"})),
            StatusCode::BAD_GATEWAY,
        ),
        (
            Method::PUT,
            "/discord/ai-chats/bad%20scope!",
            Some(json!({"messages": []})),
            StatusCode::BAD_REQUEST,
        ),
        (
            Method::DELETE,
            "/discord/ai-chats/bad%20scope!",
            None,
            StatusCode::BAD_REQUEST,
        ),
        (
            Method::GET,
            "/discord/ai-chats/bad%20scope!",
            None,
            StatusCode::BAD_REQUEST,
        ),
        (
            Method::POST,
            "/discord/scan-guilds",
            Some(json!({"query": ""})),
            StatusCode::BAD_REQUEST,
        ),
        (
            Method::POST,
            "/discord/ai-tasks",
            Some(json!({"message_id": "bad", "instruction": "hi", "original_content": "x"})),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let mut req = client
            .request(method, format!("{base}{path}"))
            .header("Authorization", auth);
        if let Some(b) = body {
            req = req.json(&b);
        }
        assert_eq!(
            req.send().await.unwrap().status(),
            expected,
            "unexpected status for {path}"
        );
    }

    // serve_bridge binds ephemeral port 0 and exits gracefully, while run_bridge surfaces AddrInUse cleanly
    let tmp_cfg =
        std::env::temp_dir().join(format!("discord-mcp-run-bridge-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&tmp_cfg).unwrap();
    env_guard.set("ORCA_BRIDGE_PORT", "0");
    env_guard.set("SUNBIRD_ORCA_CONFIG_DIR", &tmp_cfg);
    let (bridge_tx, bridge_rx) = oneshot::channel();
    let bridge_task = tokio::spawn(async move { serve_bridge(bridge_rx).await.unwrap() });
    tokio::time::sleep(Duration::from_millis(40)).await;
    let _ = bridge_tx.send(());
    bridge_task.await.unwrap();

    let occupied = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let occ_port = occupied.local_addr().unwrap().port();
    env_guard.set("ORCA_BRIDGE_PORT", occ_port.to_string());
    assert!(run_bridge().await.is_err());
    drop(occupied);

    // Shutdown wakes pending long-poll outbox/rpc waiters and terminates SSE streams immediately
    let wait_state = AppState::new("wait-tok".into());
    let wait_app = build_router(Arc::clone(&wait_state));
    let wait_srv = crate::platform::TestServer::spawn(wait_app).await;
    let wait_base = wait_srv.base_url.clone();
    let c1 = client.clone();
    let u1 = format!("{wait_base}/discord/outbox?wait=5000");
    let outbox_waiter = tokio::spawn(async move {
        c1.get(u1)
            .header("Authorization", "Bearer wait-tok")
            .send()
            .await
            .unwrap()
            .status()
    });
    let c2 = client.clone();
    let u2 = format!("{wait_base}/discord/rpc?wait=5000");
    let rpc_waiter = tokio::spawn(async move {
        c2.get(u2)
            .header("Authorization", "Bearer wait-tok")
            .send()
            .await
            .unwrap()
            .status()
    });
    let sse_wait = client
        .get(format!("{wait_base}/discord/events/stream"))
        .header("Authorization", "Bearer wait-tok")
        .send()
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(40)).await;
    wait_state.trigger_shutdown().await;
    assert_eq!(outbox_waiter.await.unwrap(), StatusCode::OK);
    assert_eq!(rpc_waiter.await.unwrap(), StatusCode::OK);
    let _ = sse_wait.text().await;
    // Post-shutdown SSE stream ends immediately without blocking
    let sse_after = client
        .get(format!("{wait_base}/discord/events/stream"))
        .header("Authorization", "Bearer wait-tok")
        .send()
        .await
        .unwrap();
    assert_eq!(sse_after.status(), StatusCode::OK);
    let _ = sse_after.text().await;

    // Post-shutdown outbox/rpc long-poll returns immediately without waiting
    assert_eq!(
        client
            .get(format!("{wait_base}/discord/outbox?wait=5000"))
            .header("Authorization", "Bearer wait-tok")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .get(format!("{wait_base}/discord/rpc?wait=5000"))
            .header("Authorization", "Bearer wait-tok")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    wait_srv.shutdown().await;

    // Notified wakeup for outbox and rpc long-poll waiters (non-shutdown path)
    let wake_state = AppState::new("wake-tok".into());
    let wake_app = build_router(Arc::clone(&wake_state));
    let wake_srv = crate::platform::TestServer::spawn(wake_app).await;
    let wake_base = wake_srv.base_url.clone();
    let wc1 = client.clone();
    let wu1 = format!("{wake_base}/discord/outbox?wait=5000");
    let wake_outbox = tokio::spawn(async move {
        wc1.get(wu1)
            .header("Authorization", "Bearer wake-tok")
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    });
    let wc2 = client.clone();
    let wu2 = format!("{wake_base}/discord/rpc?wait=5000");
    let wake_rpc = tokio::spawn(async move {
        wc2.get(wu2)
            .header("Authorization", "Bearer wake-tok")
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    });
    tokio::time::sleep(Duration::from_millis(40)).await;
    let _ = client
        .post(format!("{wake_base}/discord/outbox"))
        .header("Authorization", "Bearer wake-tok")
        .json(&json!({"channel_id": "123456789012345678", "content": "woke"}))
        .send()
        .await
        .unwrap();
    let rpc_call_state = Arc::clone(&wake_state);
    let rpc_bg = tokio::spawn(async move {
        let _ = rpc_call_state
            .call_rpc("TOAST", "", Some(json!("hi")), 100)
            .await;
    });
    assert_eq!(
        wake_outbox.await.unwrap()["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        wake_rpc.await.unwrap()["items"].as_array().unwrap().len(),
        1
    );
    let _ = rpc_bg.await;

    // Exercise remaining bridge edge cases: finish_cmd_checked, duplicate Host header,
    // outbox long recipient, raw SQL payload, client URL limits/control chars, voice_states eviction,
    // closed event broadcast stream, custom_bin control chars, closed ai_slots, snippet dedup truncation,
    // scan-guilds query limit / deadline / single-guild hit, ai_tasks capacity & eviction with active handle,
    // task completed after cancellation, oversized ai result, pct_decode invalid hex,
    // is_safe_discord_request long/invalid URI, invalid JSON fallback body, video device dir,
    // audio target limits, control-char pick_files title, outbox shutdown wakeup, and non-digit virtual_mic_id.
    assert!(finish_cmd_checked("bin", b"", b"", Err(std::io::Error::other("wait"))).is_err());

    // Duplicate Host header rejected by host header validator
    let mut dup_headers = axum::http::HeaderMap::new();
    dup_headers.append("host", HeaderValue::from_static("127.0.0.1:7842"));
    dup_headers.append("host", HeaderValue::from_static("localhost:7842"));
    assert!(!has_valid_host_headers(&dup_headers));

    // Invalid JSON body on /discord/* passthrough returns 400
    let bad_json_res = client
        .post(format!(
            "{wake_base}/discord/channels/123456789012345678/messages"
        ))
        .header("Authorization", "Bearer wake-tok")
        .body("{not-json")
        .send()
        .await
        .unwrap();
    assert_eq!(bad_json_res.status(), StatusCode::BAD_REQUEST);

    // Outbox recipient > 128 bytes rejected
    assert_eq!(
        client
            .post(format!("{wake_base}/discord/outbox"))
            .header("Authorization", "Bearer wake-tok")
            .json(&json!({"recipient": "a".repeat(129)}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );

    // Raw string SQL payload and client URL length / control char checks
    assert!(validate_sql_payload(Some(&json!("SELECT 1"))).is_ok());
    assert!(validate_client_url_payload(
        "OPEN_URL",
        Some(&json!(format!("https://example.com/{}", "a".repeat(2050))))
    )
    .is_err());
    assert!(
        validate_client_url_payload("OPEN_URL", Some(&json!("https://example.com/\x01"))).is_err()
    );
    assert!(
        validate_client_url_payload("OPEN_URL", Some(&json!("https://example.com/\x7f"))).is_err()
    );

    // Voice states update-existing and eviction at MAX_VOICE_STATES
    {
        let mut inner = wake_state.inner.lock().await;
        for idx in 0..MAX_VOICE_STATES {
            inner.voice_states.insert(
                format!("u{idx:05}"),
                json!({"user_id": format!("u{idx:05}")}),
            );
        }
    }
    let _ = client
            .post(format!("{wake_base}/discord/events"))
            .header("Authorization", "Bearer wake-tok")
            .json(&json!({"event": "VOICE_STATE_UPDATE", "data": {"user_id": "u00000", "channel_id": "123456789012345678"}}))
            .send()
            .await
            .unwrap();
    let _ = client
            .post(format!("{wake_base}/discord/events"))
            .header("Authorization", "Bearer wake-tok")
            .json(&json!({"event": "VOICE_STATE_UPDATE", "data": {"user_id": "u_overflow", "channel_id": "123456789012345678"}}))
            .send()
            .await
            .unwrap();
    assert_eq!(
        wake_state.inner.lock().await.voice_states.len(),
        MAX_VOICE_STATES
    );

    // Closed broadcast receiver terminates event stream cleanly
    let (closed_ev_tx, closed_ev_rx) = broadcast::channel::<String>(1);
    drop(closed_ev_tx);
    let (_s_tx, s_rx) = watch::channel(false);
    let mut ev_stream = Box::pin(build_event_stream(closed_ev_rx, s_rx));
    assert!(futures_util::StreamExt::next(&mut ev_stream)
        .await
        .is_none());

    // custom_bin control characters rejected in post_ai_run & post_ai_task
    for bad_bin in ["/bin/sh\x01", "/bin/sh\x7f"] {
        assert_eq!(
            client
                .post(format!("{wake_base}/discord/ai-run"))
                .header("Authorization", "Bearer wake-tok")
                .json(&json!({"prompt": "hi", "custom_bin": bad_bin}))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            client
                .post(format!("{wake_base}/discord/ai-tasks"))
                .header("Authorization", "Bearer wake-tok")
                .json(&json!({"show_note": false, "prompt": "hi", "custom_bin": bad_bin}))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
    }

    // Closed ai_slots semaphore returns 503 on post_ai_run
    wake_state.ai_slots.close();
    assert_eq!(
        client
            .post(format!("{wake_base}/discord/ai-run"))
            .header("Authorization", "Bearer wake-tok")
            .json(&json!({"prompt": "hi"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );

    // Snippet dedup truncation at word boundary and mid-word
    assert_eq!(
        normalize_snippet_for_dedup(&format!("{} extra", "a".repeat(120))).len(),
        120
    );
    assert_eq!(normalize_snippet_for_dedup(&"b".repeat(130)).len(), 120);

    // scan_guilds query length limit, expired deadline, and single-guild hit (is_last = true)
    assert_eq!(
        client
            .post(format!("{wake_base}/discord/scan-guilds"))
            .header("Authorization", "Bearer wake-tok")
            .json(&json!({"query": "a".repeat(513)}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    let scan_st = AppState::new("scan-tok".into());
    let scan_bg_st = Arc::clone(&scan_st);
    let scan_rpc = tokio::spawn(async move {
        for _ in 0..3 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            let mut inner = scan_bg_st.inner.lock().await;
            let drained: Vec<_> = inner.rpc_queue.drain(..).collect();
            for req in drained {
                let tx = inner.rpc_waiters.remove(&req.id).unwrap();
                let resp = if req.path == "/users/@me/guilds" {
                    json!({"status": 200, "body": r#"[{"id":"123456789012345678","name":"G1"}]"#})
                } else {
                    json!({"status": 200, "body": r#"{"total_results":1,"messages":[[{"id":"111111111111111111","channel_id":"222222222222222222","content":"hit","timestamp":"2026-01-01","author":{"username":"u"},"hit":true}]]}"#})
                };
                let _ = tx.send(resp);
            }
        }
    });
    let expired_scan = scan_guilds_with_deadline(
        Arc::clone(&scan_st),
        json!({"query": "hit"}),
        Instant::now(),
    )
    .await
    .unwrap();
    assert_eq!(expired_scan.0["scanned_guilds"], 0);
    let single_hit = scan_guilds_with_deadline(
        Arc::clone(&scan_st),
        json!({"query": "hit"}),
        Instant::now() + Duration::from_secs(5),
    )
    .await
    .unwrap();
    assert_eq!(single_hit.0["guilds_with_hits"], 1);
    let _ = scan_rpc.await;

    // AI tasks capacity cap (429), eviction with active abort handle, task finished after cancel, and oversized result
    let cap_st = AppState::new("cap-tok".into());
    let cap_app = build_router(Arc::clone(&cap_st));
    let cap_srv = crate::platform::TestServer::spawn(cap_app).await;
    let cap_base = cap_srv.base_url.clone();
    {
        let mut inner = cap_st.inner.lock().await;
        for i in 0..MAX_AI_TASKS {
            let h = tokio::spawn(std::future::pending::<()>());
            inner
                .ai_abort_handles
                .insert(format!("h-{i}"), h.abort_handle());
        }
    }
    assert_eq!(
        client
            .post(format!("{cap_base}/discord/ai-tasks"))
            .header("Authorization", "Bearer cap-tok")
            .json(&json!({"show_note": false, "prompt": "hi"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::TOO_MANY_REQUESTS
    );
    // Clear handles, pre-fill MAX_AI_TASKS tasks with one front abort handle so push evicts & aborts it
    {
        let mut inner = cap_st.inner.lock().await;
        for (_, h) in inner.ai_abort_handles.drain() {
            h.abort();
        }
        for i in 0..MAX_AI_TASKS {
            inner.ai_tasks.push_back(AiTaskRecord {
                id: format!("old-{i}"),
                kind: "message_action".into(),
                message_id: String::new(),
                channel_id: String::new(),
                channel_name: None,
                guild_id: None,
                guild_name: None,
                author_id: None,
                message_count: None,
                entities: None,
                original_content: String::new(),
                prompt: String::new(),
                label_suffix: String::new(),
                status: "done".into(),
                provider: None,
                result: None,
                error: None,
                created_at: 1,
                updated_at: 1,
            });
        }
        let h = tokio::spawn(std::future::pending::<()>());
        inner
            .ai_abort_handles
            .insert("old-0".into(), h.abort_handle());
    }
    // Launch one fast failing task, immediately flip its status to cancelled before worker updates it
    let permit = cap_st
        .ai_slots
        .clone()
        .acquire_many_owned(MAX_AI_CONCURRENCY as u32)
        .await
        .unwrap();
    let created_res = client
            .post(format!("{cap_base}/discord/ai-tasks"))
            .header("Authorization", "Bearer cap-tok")
            .json(&json!({"show_note": false, "prompt": "hi", "provider": "custom", "custom_bin": "/nonexistent/x"}))
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
    let created_tid = created_res["task"]["id"].as_str().unwrap().to_owned();
    {
        let mut inner = cap_st.inner.lock().await;
        inner
            .ai_tasks
            .iter_mut()
            .find(|t| t.id == created_tid)
            .unwrap()
            .status = "cancelled".into();
    }
    drop(permit);
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert_eq!(
        client
            .post(format!("{cap_base}/discord/ai-tasks/{created_tid}/result"))
            .header("Authorization", "Bearer cap-tok")
            .json(&json!({"result": "x".repeat(MAX_AI_TEXT_BYTES + 1)}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );
    // Non-digit virtual_mic_id skipped safely in virtual_mic_stop and trigger_shutdown,
    // and active outbox + rpc long-polls wake immediately on shutdown
    cap_st.inner.lock().await.virtual_mic_id = Some("not-digits".into());
    let _ = virtual_mic_stop(State(Arc::clone(&cap_st))).await;
    let outbox_lp = tokio::spawn(get_outbox(
        State(Arc::clone(&cap_st)),
        Query(serde_json::from_value(json!({"wait": 5000})).unwrap()),
    ));
    let rpc_lp = tokio::spawn(get_rpc(
        State(Arc::clone(&cap_st)),
        Query(serde_json::from_value(json!({"wait": 5000})).unwrap()),
    ));
    tokio::time::sleep(Duration::from_millis(40)).await;
    // Signal shutdown_tx directly first so both long-polls deterministically wake on shutdown_rx.changed()
    let _ = cap_st.shutdown_tx.send(true);
    assert_eq!(outbox_lp.await.unwrap().0["ok"], true);
    assert_eq!(rpc_lp.await.unwrap().0["ok"], true);
    cap_st.inner.lock().await.virtual_mic_id = Some("not-digits".into());
    cap_st.trigger_shutdown().await;
    cap_srv.shutdown().await;

    // pct_decode invalid hex, is_safe_discord_request long & invalid URI, video dir listing,
    // audio target limits, and pick_files control-char title fallback
    assert_eq!(pct_decode("%aZ", false), "%aZ");
    assert!(!is_safe_discord_request(
        &Method::GET,
        &format!("/{}", "a".repeat(2050))
    ));
    assert!(!is_safe_discord_request(&Method::GET, ""));
    #[cfg(target_os = "linux")]
    {
        let fake_dev = tmp_cfg.join("fake-dev");
        std::fs::create_dir_all(&fake_dev).unwrap();
        std::fs::write(fake_dev.join("video0"), "").unwrap();
        std::fs::write(fake_dev.join("null"), "").unwrap();
        assert_eq!(list_video_devices_in(&fake_dev).await, vec!["video0"]);
        assert!(list_video_devices_in(&tmp_cfg.join("missing-dev"))
            .await
            .is_empty());
    }
    for bad_target in ["a".repeat(257), "a\x01b".into(), "a\x7fb".into()] {
        assert_eq!(
            client
                .post(format!("{wake_base}/audio/record"))
                .header("Authorization", "Bearer wake-tok")
                .json(&json!({"target": bad_target}))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
    }
    #[cfg(target_os = "linux")]
    {
        let empty_bin = tmp_cfg.join("empty-bin");
        std::fs::create_dir_all(&empty_bin).unwrap();
        let prev_path = std::env::var_os("PATH").unwrap();
        env_guard.set("PATH", &empty_bin);
        let _ = client
            .post(format!("{wake_base}/files/pick"))
            .header("Authorization", "Bearer wake-tok")
            .json(&json!({"title": "\x01\x02"}))
            .send()
            .await
            .unwrap();
        env_guard.set("PATH", prev_path);
    }
    // Exercise run_bridge_until immediate shutdown signal
    env_guard.set("ORCA_BRIDGE_PORT", "0");
    run_bridge_until(std::future::ready(())).await.unwrap();
    wake_srv.shutdown().await;

    let _ = stop_tx.send(());
    let _ = responder.await;
    drop(client);
    srv.shutdown().await;
    drop(env_guard);
    let _ = std::fs::remove_dir_all(&tmp_cfg);
}
