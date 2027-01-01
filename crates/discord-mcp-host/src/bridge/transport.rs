use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{Method, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::Json;
use futures_util::stream;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::{broadcast, watch};

use crate::platform::is_snowflake;

use super::security::{
    is_allowed_rpc_method, is_safe_discord_request, validate_rpc_action_payload,
};
use super::state::{prune_closed_rpc_waiters, AppState, RpcRequestItem};
use super::{now_ms, MAX_EVENTS, MAX_OUTBOX, MAX_VOICE_STATES};

#[derive(Deserialize)]
pub(super) struct WaitQuery {
    pub(super) wait: Option<u64>,
    pub(super) limit: Option<usize>,
    pub(super) event: Option<String>,
    pub(super) status: Option<String>,
    pub(super) kind: Option<String>,
    pub(super) channel_id: Option<String>,
    pub(super) guild: Option<String>,
    pub(super) user: Option<String>,
}

pub(super) async fn get_outbox(
    State(state): State<Arc<AppState>>,
    Query(q): Query<WaitQuery>,
) -> Json<Value> {
    let wait_ms = q.wait.unwrap_or(0).min(25_000);
    let mut shutdown_rx = state.shutdown_tx.subscribe();
    let notified = state.outbox_notify.notified();
    tokio::pin!(notified);
    {
        let mut inner = state.inner.lock().await;
        inner.plugin_last_poll = Some(Instant::now());
        if !inner.outbox.is_empty() {
            let items: Vec<Value> = inner.outbox.drain(..).collect();
            return Json(json!({ "ok": true, "items": items }));
        }
        if wait_ms > 0 {
            notified.as_mut().enable();
        }
    }
    if wait_ms > 0 && !*shutdown_rx.borrow() {
        let _ = tokio::time::timeout(Duration::from_millis(wait_ms), async {
            tokio::select! {
                () = notified => {}
                _ = shutdown_rx.changed() => {}
            }
        })
        .await;
    }
    let mut inner = state.inner.lock().await;
    inner.plugin_last_poll = Some(Instant::now());
    let items: Vec<Value> = inner.outbox.drain(..).collect();
    Json(json!({ "ok": true, "items": items }))
}

pub(super) async fn post_outbox(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    if let Some(cid) = body.get("channel_id").and_then(Value::as_str) {
        if !is_snowflake(cid) {
            return Err((
                StatusCode::BAD_REQUEST,
                Json(json!({ "ok": false, "error": "Invalid channel_id in outbox payload" })),
            ));
        }
    } else if let Some(recipient) = body.get("recipient").and_then(Value::as_str) {
        let trimmed = recipient.trim();
        if trimmed.is_empty()
            || trimmed.len() > 128
            || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f)
        {
            return Err((
                StatusCode::BAD_REQUEST,
                Json(json!({ "ok": false, "error": "Invalid recipient in outbox payload" })),
            ));
        }
    }
    {
        let mut inner = state.inner.lock().await;
        inner.outbox.push_back(body);
        while inner.outbox.len() > MAX_OUTBOX {
            inner.outbox.pop_front();
        }
    }
    state.outbox_notify.notify_waiters();
    Ok(Json(json!({ "ok": true })))
}

pub(super) async fn get_rpc(
    State(state): State<Arc<AppState>>,
    Query(q): Query<WaitQuery>,
) -> Json<Value> {
    let wait_ms = q.wait.unwrap_or(0).min(25_000);
    let mut shutdown_rx = state.shutdown_tx.subscribe();
    let notified = state.rpc_notify.notified();
    tokio::pin!(notified);
    {
        let mut inner = state.inner.lock().await;
        inner.plugin_last_poll = Some(Instant::now());
        prune_closed_rpc_waiters(&mut inner);
        if !inner.rpc_queue.is_empty() {
            let items: Vec<RpcRequestItem> = inner.rpc_queue.drain(..).collect();
            return Json(json!({ "ok": true, "items": items }));
        }
        if wait_ms > 0 {
            notified.as_mut().enable();
        }
    }
    if wait_ms > 0 && !*shutdown_rx.borrow() {
        let _ = tokio::time::timeout(Duration::from_millis(wait_ms), async {
            tokio::select! {
                () = notified => {}
                _ = shutdown_rx.changed() => {}
            }
        })
        .await;
    }
    let mut inner = state.inner.lock().await;
    inner.plugin_last_poll = Some(Instant::now());
    prune_closed_rpc_waiters(&mut inner);
    let items: Vec<RpcRequestItem> = inner.rpc_queue.drain(..).collect();
    Json(json!({ "ok": true, "items": items }))
}

pub(super) async fn post_rpc(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let method = body
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or("GET")
        .trim()
        .to_ascii_uppercase();
    let path = body.get("path").and_then(Value::as_str).unwrap_or("");
    let payload = body.get("body").cloned().filter(|v| !v.is_null());
    let http_verb = match method.as_str() {
        "GET" => Some(Method::GET),
        "POST" => Some(Method::POST),
        "PUT" => Some(Method::PUT),
        "PATCH" => Some(Method::PATCH),
        "DELETE" => Some(Method::DELETE),
        _ => None,
    };
    if let Some(verb) = http_verb {
        if !is_safe_discord_request(&verb, path) {
            return Err((
                StatusCode::FORBIDDEN,
                Json(
                    json!({ "ok": false, "error": "Discord REST route rejected by bridge policy" }),
                ),
            ));
        }
    } else if !is_allowed_rpc_method(&method) {
        return Err((
            StatusCode::FORBIDDEN,
            Json(
                json!({ "ok": false, "error": "Unsupported RPC method rejected by bridge policy" }),
            ),
        ));
    } else {
        validate_rpc_action_payload(&method, payload.as_ref())?;
    }
    match state.call_rpc(&method, path, payload, 20_000).await {
        Ok(res) => Ok(Json(json!({ "ok": true, "result": res }))),
        Err((code, err)) => Err((code, Json(err))),
    }
}

pub(super) async fn post_rpc_result(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<Value>,
) -> Json<Value> {
    let mut inner = state.inner.lock().await;
    if let Some(tx) = inner.rpc_waiters.remove(&id) {
        let _ = tx.send(body);
    }
    Json(json!({ "ok": true }))
}

pub(super) async fn post_events(
    State(state): State<Arc<AppState>>,
    Json(mut ev): Json<Value>,
) -> Json<Value> {
    if let Some(obj) = ev.as_object_mut() {
        obj.entry("ts").or_insert_with(|| json!(now_ms()));
    }
    let event_name = ev
        .get("event")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let serialized = (state.events_tx.receiver_count() > 0).then(|| ev.to_string());
    {
        let mut inner = state.inner.lock().await;
        if event_name == "VOICE_STATE_UPDATE" {
            if let Some(data) = ev.get("data") {
                if let Some(uid) = data.get("user_id").and_then(Value::as_str) {
                    if data.get("channel_id").and_then(Value::as_str).is_some() {
                        if !inner.voice_states.contains_key(uid)
                            && inner.voice_states.len() >= MAX_VOICE_STATES
                        {
                            if let Some(evict) = inner.voice_states.keys().next().cloned() {
                                inner.voice_states.remove(&evict);
                            }
                        }
                        inner.voice_states.insert(uid.to_owned(), data.clone());
                    } else {
                        inner.voice_states.remove(uid);
                    }
                }
            }
        }
        super::calls::note_event(&mut inner, &event_name, ev.get("data"));
        inner.events.push_back(ev);
        while inner.events.len() > MAX_EVENTS {
            inner.events.pop_front();
        }
    }
    if let Some(payload) = serialized {
        let _ = state.events_tx.send(payload);
    }
    Json(json!({ "ok": true }))
}

pub(super) async fn get_events(
    State(state): State<Arc<AppState>>,
    Query(q): Query<WaitQuery>,
) -> Json<Value> {
    let limit = q.limit.unwrap_or(50).min(MAX_EVENTS);
    let filter = q.event.as_deref();
    let inner = state.inner.lock().await;
    let items: Vec<Value> = inner
        .events
        .iter()
        .rev()
        .filter(|e| filter.is_none_or(|f| e.get("event").and_then(Value::as_str) == Some(f)))
        .take(limit)
        .cloned()
        .collect();
    Json(json!({ "ok": true, "items": items }))
}

pub(super) fn build_event_stream(
    rx: broadcast::Receiver<String>,
    shutdown_rx: watch::Receiver<bool>,
) -> impl futures_util::Stream<Item = Result<Event, std::convert::Infallible>> {
    stream::unfold((rx, shutdown_rx), |(mut rx, mut shutdown)| async move {
        if *shutdown.borrow() {
            return None;
        }
        tokio::select! {
            _ = shutdown.changed() => None,
            msg = rx.recv() => match msg {
                Ok(data) => Some((Ok(Event::default().event("gateway").data(data)), (rx, shutdown))),
                Err(broadcast::error::RecvError::Lagged(dropped)) => Some((
                    Ok(Event::default()
                        .event("lagged")
                        .data(json!({ "dropped": dropped }).to_string())),
                    (rx, shutdown),
                )),
                Err(broadcast::error::RecvError::Closed) => None,
            }
        }
    })
}

pub(super) async fn stream_events(
    State(state): State<Arc<AppState>>,
) -> Sse<impl futures_util::Stream<Item = Result<Event, std::convert::Infallible>>> {
    let rx = state.events_tx.subscribe();
    let shutdown_rx = state.shutdown_tx.subscribe();
    Sse::new(build_event_stream(rx, shutdown_rx)).keep_alive(KeepAlive::default())
}

pub(super) async fn get_voice_states(
    State(state): State<Arc<AppState>>,
    Query(q): Query<WaitQuery>,
) -> Json<Value> {
    let inner = state.inner.lock().await;
    let states: Vec<Value> = inner
        .voice_states
        .values()
        .filter(|v| {
            let g_ok = q
                .guild
                .as_deref()
                .is_none_or(|g| v.get("guild_id").and_then(Value::as_str) == Some(g));
            let u_ok = q
                .user
                .as_deref()
                .is_none_or(|u| v.get("user_id").and_then(Value::as_str) == Some(u));
            g_ok && u_ok
        })
        .cloned()
        .collect();
    Json(json!({ "ok": true, "voice_states": states }))
}

pub(super) async fn post_phoenix_client_action(
    State(state): State<Arc<AppState>>,
    AxumPath(action): AxumPath<String>,
    body: Option<Json<Value>>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    if !crate::phoenix_client::is_allowed_client_action(&action) {
        return Err((
            StatusCode::FORBIDDEN,
            Json(
                json!({ "ok": false, "error": format!("Unsupported Phoenix client action: {action}") }),
            ),
        ));
    }
    let payload = body.map(|Json(v)| v).filter(|v| !v.is_null());
    validate_rpc_action_payload(&action, payload.as_ref())?;
    let result = state
        .call_rpc(&action, "", payload, 20_000)
        .await
        .map_err(|(s, v)| (s, Json(v)))?;
    Ok(Json(json!({ "ok": true, "result": result })))
}

pub(super) async fn post_message_note(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let mid = body.get("message_id").and_then(Value::as_str).unwrap_or("");
    let text = body.get("text").and_then(Value::as_str).unwrap_or("");
    if !is_snowflake(mid) || text.trim().is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "Missing valid message_id or text" })),
        ));
    }
    match state
        .call_rpc(
            "SHOW_MESSAGE_NOTE",
            "/ui/message-note",
            Some(json!({ "message_id": mid, "text": text })),
            10_000,
        )
        .await
    {
        Ok(res) => Ok(Json(json!({ "ok": true, "result": res }))),
        Err((c, e)) => Err((c, Json(e))),
    }
}

pub(super) async fn delete_message_note(
    State(state): State<Arc<AppState>>,
    AxumPath(mid): AxumPath<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    if !is_snowflake(&mid) {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "Invalid message_id" })),
        ));
    }
    match state
        .call_rpc(
            "CLEAR_MESSAGE_NOTE",
            "/ui/message-note",
            Some(json!({ "message_id": mid })),
            10_000,
        )
        .await
    {
        Ok(res) => Ok(Json(json!({ "ok": true, "result": res }))),
        Err((c, e)) => Err((c, Json(e))),
    }
}
