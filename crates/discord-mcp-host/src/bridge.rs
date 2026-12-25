use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderValue, Method, Request, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, delete, get, post};
use axum::{Json, Router};
use base64::Engine;
use futures_util::stream::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use subtle::ConstantTimeEq;
use tokio::process::Command;
use tokio::sync::{broadcast, oneshot, Mutex, Notify};
use tokio_stream::wrappers::BroadcastStream;
use uuid::Uuid;

use crate::ai_runner::{
    list_installed_providers, load_ai_config, run_ai_task, save_ai_config, AiConfig,
};
use crate::platform::{
    allowed_user_dirs, audio_dir, bridge_port, ensure_token, is_snowflake, orca_bin,
    platform_capabilities, validate_path_inside, video_dir, BRIDGE_VERSION, HOST,
};

const MAX_EVENTS: usize = 500;
const MAX_INBOX: usize = 200;
const MAX_AI_TASKS: usize = 100;

const ALLOWED_ORCA_PREFIXES: &[&[&str]] = &[
    &["status"],
    &["diagnostics", "memory"],
    &["agent", "installed"],
    &["agent", "models"],
    &["agent", "list"],
    &["agent", "show"],
    &["agent", "read"],
    &["agent", "send"],
    &["agent", "wait"],
    &["agent", "launch"],
    &["agent", "hooks", "status"],
    &["search"],
    &["worktree", "list"],
    &["worktree", "current"],
    &["worktree", "show"],
    &["worktree", "ps"],
    &["worktree", "activate"],
    &["worktree", "create"],
    &["repo", "list"],
    &["repo", "show"],
    &["repo", "search-refs"],
    &["project", "list"],
    &["project", "setups"],
    &["terminal", "list"],
    &["terminal", "show"],
    &["terminal", "read"],
    &["terminal", "create"],
    &["terminal", "send"],
    &["terminal", "rename"],
    &["terminal", "switch"],
    &["orchestration", "run-list"],
    &["orchestration", "run-current"],
    &["orchestration", "run-show"],
    &["orchestration", "run-create"],
    &["orchestration", "task-list"],
    &["orchestration", "task-create"],
    &["orchestration", "task-update"],
    &["orchestration", "worker-list"],
    &["orchestration", "worker-show"],
    &["orchestration", "worker-read"],
    &["orchestration", "inbox"],
    &["orchestration", "gate-list"],
    &["orchestration", "check"],
    &["automations", "list"],
    &["automations", "show"],
    &["automations", "runs"],
    &["file", "diff"],
    &["file", "open-changed"],
    &["bot", "list"],
    &["bot", "chats"],
    &["bot", "asks"],
    &["bot", "tools"],
    &["bot", "connectors"],
    &["skills", "installed"],
    &["skills", "list"],
    &["skills", "get"],
    &["artifacts", "list"],
    &["reference", "list"],
    &["reference", "find"],
    &["host", "list"],
    &["environment", "list"],
    &["environment", "show"],
    &["environment", "status"],
    &["mcp", "list"],
    &["plugin", "list"],
    &["account", "list"],
    &["ports"],
    &["speech", "openai-key", "status"],
    &["computer", "capabilities"],
    &["computer", "list-apps"],
    &["computer", "list-windows"],
    &["window", "list"],
    &["tab", "list"],
    &["tab", "current"],
];

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Clone, Serialize, Deserialize)]
struct RpcRequestItem {
    id: String,
    method: String,
    path: String,
    body: Option<Value>,
}

#[derive(Clone, Serialize, Deserialize)]
struct AiTaskRecord {
    id: String,
    message_id: String,
    channel_id: String,
    guild_id: Option<String>,
    author_id: Option<String>,
    original_content: String,
    prompt: String,
    label_suffix: String,
    status: String,
    provider: Option<String>,
    result: Option<String>,
    error: Option<String>,
    created_at: u64,
    updated_at: u64,
}

#[derive(Default)]
struct BridgeInner {
    outbox: VecDeque<Value>,
    rpc_queue: VecDeque<RpcRequestItem>,
    rpc_waiters: HashMap<String, oneshot::Sender<Value>>,
    events: VecDeque<Value>,
    inbox: VecDeque<Value>,
    voice_states: HashMap<String, Value>,
    ai_tasks: VecDeque<AiTaskRecord>,
    plugin_last_poll: Option<Instant>,
    virtual_mic_id: Option<String>,
    virtual_cam_pid: Option<u32>,
}

pub struct AppState {
    token: String,
    started_at: Instant,
    inner: Mutex<BridgeInner>,
    outbox_notify: Notify,
    rpc_notify: Notify,
    events_tx: broadcast::Sender<String>,
}

impl AppState {
    fn new(token: String) -> Arc<Self> {
        let (events_tx, _) = broadcast::channel(256);
        Arc::new(Self {
            token,
            started_at: Instant::now(),
            inner: Mutex::new(BridgeInner::default()),
            outbox_notify: Notify::new(),
            rpc_notify: Notify::new(),
            events_tx,
        })
    }

    async fn call_rpc(
        self: &Arc<Self>,
        method: &str,
        path: &str,
        body: Option<Value>,
        timeout_ms: u64,
    ) -> Result<Value, (StatusCode, Value)> {
        let id = Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        {
            let mut inner = self.inner.lock().await;
            inner.rpc_waiters.insert(id.clone(), tx);
            inner.rpc_queue.push_back(RpcRequestItem {
                id: id.clone(),
                method: method.to_owned(),
                path: path.to_owned(),
                body,
            });
        }
        self.rpc_notify.notify_waiters();

        match tokio::time::timeout(Duration::from_millis(timeout_ms), rx).await {
            Ok(Ok(res)) => Ok(res),
            Ok(Err(_)) => Err((
                StatusCode::BAD_GATEWAY,
                json!({ "ok": false, "error": "RPC channel closed" }),
            )),
            Err(_) => {
                let mut inner = self.inner.lock().await;
                inner.rpc_waiters.remove(&id);
                Err((
                    StatusCode::GATEWAY_TIMEOUT,
                    json!({ "ok": false, "error": "Timed out waiting for Discord Phoenix plugin RPC response" }),
                ))
            }
        }
    }
}

fn format_ai_note_markdown(label: &str, text: &str) -> String {
    let lines: Vec<String> = text
        .trim()
        .lines()
        .map(|l| format!("> {l}"))
        .collect();
    if lines.is_empty() {
        format!("> **[{label}]**")
    } else {
        format!("> **[{label}]**\n{}", lines.join("\n"))
    }
}

async fn run_cmd(bin: &str, args: &[&str], timeout_ms: u64) -> Result<(String, String), String> {
    let mut cmd = Command::new(bin);
    cmd.args(args);
    let fut = cmd.output();
    let out = tokio::time::timeout(Duration::from_millis(timeout_ms), fut)
        .await
        .map_err(|_| format!("{bin} timed out"))?
        .map_err(|e| format!("{bin}: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
    if out.status.success() {
        Ok((stdout, stderr))
    } else {
        Err(if stderr.is_empty() {
            format!("{bin} exited with {:?}", out.status.code())
        } else {
            stderr
        })
    }
}

async fn run_orca(args: &[String], timeout_ms: u64) -> Result<(String, String), String> {
    let bin = orca_bin();
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_cmd(&bin, &refs, timeout_ms).await
}

fn is_allowed_orca_args(args: &[String]) -> bool {
    if args.is_empty() || args.len() > 32 {
        return false;
    }
    if !args.iter().all(|a| a.len() <= 4096 && !a.contains('\0')) {
        return false;
    }
    ALLOWED_ORCA_PREFIXES.iter().any(|prefix| {
        args.len() >= prefix.len()
            && prefix.iter().enumerate().all(|(i, tok)| args[i] == *tok)
    })
}

async fn security_headers_middleware(req: Request<Body>, next: Next) -> Response {
    let mut res = next.run(req).await;
    let headers = res.headers_mut();
    headers.insert("x-content-type-options", HeaderValue::from_static("nosniff"));
    headers.insert("cache-control", HeaderValue::from_static("no-store"));
    headers.insert("x-frame-options", HeaderValue::from_static("DENY"));
    res
}

async fn auth_middleware(
    State(state): State<Arc<AppState>>,
    req: Request<Body>,
    next: Next,
) -> Response {
    if req.uri().path() == "/health" && req.method() == Method::GET {
        return next.run(req).await;
    }
    let expected = format!("Bearer {}", state.token);
    let provided = req
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let ok = provided.len() == expected.len()
        && bool::from(provided.as_bytes().ct_eq(expected.as_bytes()));
    if !ok {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "ok": false, "error": "Unauthorized" })),
        )
            .into_response();
    }
    next.run(req).await
}

async fn health_handler(State(state): State<Arc<AppState>>) -> Json<Value> {
    let orca_status = match run_orca(&["status".into()], 4000).await {
        Ok((stdout, _)) => stdout,
        Err(e) => format!("unavailable: {e}"),
    };
    let inner = state.inner.lock().await;
    let plugin_connected = inner
        .plugin_last_poll
        .map(|t| t.elapsed() < Duration::from_secs(20))
        .unwrap_or(false);
    Json(json!({
        "ok": true,
        "bridgeVersion": BRIDGE_VERSION,
        "runtime": "rust",
        "uptimeSeconds": state.started_at.elapsed().as_secs(),
        "pluginConnected": plugin_connected,
        "queuedOutbox": inner.outbox.len(),
        "queuedRpc": inner.rpc_queue.len(),
        "eventsBuffered": inner.events.len(),
        "inboxBuffered": inner.inbox.len(),
        "aiTasksBuffered": inner.ai_tasks.len(),
        "orcaStatus": orca_status,
    }))
}

async fn capabilities_handler() -> Json<Value> {
    let caps = platform_capabilities();
    Json(json!({
        "ok": true,
        "platform": caps.platform,
        "arch": caps.arch,
        "bridge_version": caps.bridge_version,
        "runtime": "rust",
        "config_dir": caps.config_dir,
        "audio_dir": caps.audio_dir,
        "video_dir": caps.video_dir,
        "download_dir": caps.download_dir,
        "tools": caps.tools,
    }))
}

async fn schema_handler() -> Json<Value> {
    Json(json!({
        "ok": true,
        "bridgeVersion": BRIDGE_VERSION,
        "runtime": "rust",
        "namespaces": ["core", "discord", "media", "orca"],
    }))
}

#[derive(Deserialize)]
struct WaitQuery {
    wait: Option<u64>,
    limit: Option<usize>,
    event: Option<String>,
    status: Option<String>,
    guild: Option<String>,
    user: Option<String>,
}

async fn get_outbox(
    State(state): State<Arc<AppState>>,
    Query(q): Query<WaitQuery>,
) -> Json<Value> {
    let wait_ms = q.wait.unwrap_or(0).min(25_000);
    {
        let mut inner = state.inner.lock().await;
        inner.plugin_last_poll = Some(Instant::now());
        if !inner.outbox.is_empty() {
            let items: Vec<Value> = inner.outbox.drain(..).collect();
            return Json(json!({ "ok": true, "items": items }));
        }
    }
    if wait_ms > 0 {
        let _ = tokio::time::timeout(
            Duration::from_millis(wait_ms),
            state.outbox_notify.notified(),
        )
        .await;
    }
    let mut inner = state.inner.lock().await;
    inner.plugin_last_poll = Some(Instant::now());
    let items: Vec<Value> = inner.outbox.drain(..).collect();
    Json(json!({ "ok": true, "items": items }))
}

async fn post_outbox(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> Json<Value> {
    {
        let mut inner = state.inner.lock().await;
        inner.outbox.push_back(body);
    }
    state.outbox_notify.notify_waiters();
    Json(json!({ "ok": true }))
}

async fn get_rpc(State(state): State<Arc<AppState>>, Query(q): Query<WaitQuery>) -> Json<Value> {
    let wait_ms = q.wait.unwrap_or(0).min(25_000);
    {
        let mut inner = state.inner.lock().await;
        inner.plugin_last_poll = Some(Instant::now());
        if !inner.rpc_queue.is_empty() {
            let items: Vec<RpcRequestItem> = inner.rpc_queue.drain(..).collect();
            return Json(json!({ "ok": true, "items": items }));
        }
    }
    if wait_ms > 0 {
        let _ = tokio::time::timeout(
            Duration::from_millis(wait_ms),
            state.rpc_notify.notified(),
        )
        .await;
    }
    let mut inner = state.inner.lock().await;
    inner.plugin_last_poll = Some(Instant::now());
    let items: Vec<RpcRequestItem> = inner.rpc_queue.drain(..).collect();
    Json(json!({ "ok": true, "items": items }))
}

async fn post_rpc(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let method = body
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or("GET");
    let path = body.get("path").and_then(Value::as_str).unwrap_or("");
    let payload = body.get("body").cloned().filter(|v| !v.is_null());
    match state.call_rpc(method, path, payload, 20_000).await {
        Ok(res) => Ok(Json(json!({ "ok": true, "result": res }))),
        Err((code, err)) => Err((code, Json(err))),
    }
}

async fn post_rpc_result(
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

async fn post_events(State(state): State<Arc<AppState>>, Json(mut ev): Json<Value>) -> Json<Value> {
    if let Some(obj) = ev.as_object_mut() {
        obj.entry("ts").or_insert_with(|| json!(now_ms()));
    }
    let event_name = ev
        .get("event")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let serialized = ev.to_string();
    {
        let mut inner = state.inner.lock().await;
        if event_name == "VOICE_STATE_UPDATE" {
            if let Some(data) = ev.get("data") {
                if let Some(uid) = data.get("user_id").and_then(Value::as_str) {
                    if data.get("channel_id").and_then(Value::as_str).is_some() {
                        inner.voice_states.insert(uid.to_owned(), data.clone());
                    } else {
                        inner.voice_states.remove(uid);
                    }
                }
            }
        }
        inner.events.push_back(ev);
        while inner.events.len() > MAX_EVENTS {
            inner.events.pop_front();
        }
    }
    let _ = state.events_tx.send(serialized);
    Json(json!({ "ok": true }))
}

async fn get_events(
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
        .filter(|e| {
            filter.is_none_or(|f| {
                e.get("event").and_then(Value::as_str) == Some(f)
            })
        })
        .take(limit)
        .cloned()
        .collect();
    Json(json!({ "ok": true, "items": items }))
}

async fn stream_events(
    State(state): State<Arc<AppState>>,
) -> Sse<impl futures_util::Stream<Item = Result<Event, std::convert::Infallible>>> {
    let rx = state.events_tx.subscribe();
    let stream = BroadcastStream::new(rx).filter_map(|msg| async move {
        match msg {
            Ok(data) => Some(Ok(Event::default().event("gateway").data(data))),
            Err(_) => None,
        }
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

async fn get_voice_states(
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

async fn post_inbox(State(state): State<Arc<AppState>>, Json(mut body): Json<Value>) -> Json<Value> {
    if let Some(obj) = body.as_object_mut() {
        obj.entry("id").or_insert_with(|| json!(Uuid::new_v4().to_string()));
        obj.entry("ts").or_insert_with(|| json!(now_ms()));
    }
    let mut inner = state.inner.lock().await;
    inner.inbox.push_back(body);
    while inner.inbox.len() > MAX_INBOX {
        inner.inbox.pop_front();
    }
    Json(json!({ "ok": true }))
}

async fn get_inbox(State(state): State<Arc<AppState>>, Query(q): Query<WaitQuery>) -> Json<Value> {
    let limit = q.limit.unwrap_or(20).min(MAX_INBOX);
    let inner = state.inner.lock().await;
    let items: Vec<Value> = inner.inbox.iter().rev().take(limit).cloned().collect();
    Json(json!({ "ok": true, "items": items }))
}

async fn delete_inbox(State(state): State<Arc<AppState>>) -> Json<Value> {
    let mut inner = state.inner.lock().await;
    inner.inbox.clear();
    Json(json!({ "ok": true }))
}

async fn get_ai_providers() -> Json<Value> {
    Json(json!({
        "ok": true,
        "providers": list_installed_providers(),
        "config": load_ai_config(),
    }))
}

async fn get_ai_config() -> Json<Value> {
    Json(json!({ "ok": true, "config": load_ai_config() }))
}

async fn put_ai_config(Json(cfg): Json<AiConfig>) -> Json<Value> {
    let saved = save_ai_config(&cfg);
    Json(json!({ "ok": true, "config": saved }))
}

async fn post_ai_task(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let message_id = body
        .get("message_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let prompt = body
        .get("prompt")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    if !is_snowflake(&message_id) || prompt.trim().is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "Missing valid message_id or prompt" })),
        ));
    }
    let original_content = body
        .get("original_content")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let label_suffix = body
        .get("label_suffix")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_owned();

    let overrides = AiConfig {
        provider: body
            .get("provider")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned(),
        custom_bin: body
            .get("custom_bin")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned(),
        custom_args: body
            .get("custom_args")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        exec_mode: body
            .get("exec_mode")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned(),
        default_model: body
            .get("default_model")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned(),
    };

    let task_id = Uuid::new_v4().to_string();
    let now = now_ms();
    let rec = AiTaskRecord {
        id: task_id.clone(),
        message_id: message_id.clone(),
        channel_id: body
            .get("channel_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        guild_id: body.get("guild_id").and_then(Value::as_str).map(str::to_owned),
        author_id: body.get("author_id").and_then(Value::as_str).map(str::to_owned),
        original_content: original_content.clone(),
        prompt: prompt.clone(),
        label_suffix: label_suffix.clone(),
        status: "running".into(),
        provider: None,
        result: None,
        error: None,
        created_at: now,
        updated_at: now,
    };

    {
        let mut inner = state.inner.lock().await;
        inner.ai_tasks.push_back(rec.clone());
        while inner.ai_tasks.len() > MAX_AI_TASKS {
            inner.ai_tasks.pop_front();
        }
    }

    let st = Arc::clone(&state);
    let tid = task_id.clone();
    tokio::spawn(async move {
        let res = run_ai_task(&prompt, &original_content, overrides).await;
        let (status, provider_opt, text_opt, err_opt, note_md) = match res {
            Ok((prov, answer)) => {
                let full_label = if label_suffix.is_empty() {
                    prov.clone()
                } else {
                    format!("{prov} · {label_suffix}")
                };
                let md = format_ai_note_markdown(&full_label, &answer);
                ("done".to_owned(), Some(prov), Some(answer), None, md)
            }
            Err(e) => {
                let md = format_ai_note_markdown("AI Error", &e);
                ("error".to_owned(), None, None, Some(e), md)
            }
        };
        {
            let mut inner = st.inner.lock().await;
            if let Some(t) = inner.ai_tasks.iter_mut().find(|t| t.id == tid) {
                t.status = status;
                t.provider = provider_opt;
                t.result = text_opt;
                t.error = err_opt;
                t.updated_at = now_ms();
            }
        }
        let _ = st
            .call_rpc(
                "SHOW_MESSAGE_NOTE",
                "/ui/message-note",
                Some(json!({ "message_id": message_id, "text": note_md })),
                10_000,
            )
            .await;
    });

    Ok(Json(json!({ "ok": true, "task": rec })))
}

async fn get_ai_tasks(
    State(state): State<Arc<AppState>>,
    Query(q): Query<WaitQuery>,
) -> Json<Value> {
    let limit = q.limit.unwrap_or(20).min(MAX_AI_TASKS);
    let inner = state.inner.lock().await;
    let tasks: Vec<AiTaskRecord> = inner
        .ai_tasks
        .iter()
        .rev()
        .filter(|t| q.status.as_deref().is_none_or(|s| t.status == s))
        .take(limit)
        .cloned()
        .collect();
    Json(json!({ "ok": true, "tasks": tasks }))
}

async fn post_ai_task_result(
    State(state): State<Arc<AppState>>,
    AxumPath(task_id): AxumPath<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let result_text = body
        .get("result")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_owned();
    let label = body
        .get("label")
        .and_then(Value::as_str)
        .unwrap_or("AI")
        .trim()
        .to_owned();
    if result_text.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "Missing result" })),
        ));
    }
    let message_id = {
        let mut inner = state.inner.lock().await;
        let Some(task) = inner.ai_tasks.iter_mut().find(|t| t.id == task_id) else {
            return Err((
                StatusCode::NOT_FOUND,
                Json(json!({ "ok": false, "error": "Task not found" })),
            ));
        };
        task.status = "done".into();
        task.provider = Some(label.clone());
        task.result = Some(result_text.clone());
        task.updated_at = now_ms();
        task.message_id.clone()
    };
    let md = format_ai_note_markdown(&label, &result_text);
    let _ = state
        .call_rpc(
            "SHOW_MESSAGE_NOTE",
            "/ui/message-note",
            Some(json!({ "message_id": message_id, "text": md })),
            10_000,
        )
        .await;
    Ok(Json(json!({ "ok": true, "task_id": task_id, "message_id": message_id })))
}

async fn post_message_note(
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

async fn delete_message_note(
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

async fn rpc_proxy(
    state: &Arc<AppState>,
    method: &str,
    discord_path: &str,
    body: Option<Value>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    match state.call_rpc(method, discord_path, body, 20_000).await {
        Ok(res) => Ok(Json(json!({ "ok": true, "result": res }))),
        Err((c, e)) => Err((c, Json(e))),
    }
}

async fn discord_fallback(
    State(state): State<Arc<AppState>>,
    method: Method,
    uri: Uri,
    body_bytes: axum::body::Bytes,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let path = uri.path();
    let query = uri.query().map(|q| format!("?{q}")).unwrap_or_default();
    let body: Option<Value> = if body_bytes.is_empty() {
        None
    } else {
        serde_json::from_slice(&body_bytes).ok()
    };

    // High-level shortcuts
    match (method.as_str(), path) {
        ("GET", "/discord/me") => return rpc_proxy(&state, "GET", "/users/@me", None).await,
        ("GET", "/discord/guilds") => return rpc_proxy(&state, "GET", "/users/@me/guilds", None).await,
        ("GET", "/discord/dms") => return rpc_proxy(&state, "GET", "/users/@me/channels", None).await,
        ("GET", "/discord/relationships") => return rpc_proxy(&state, "GET", "/users/@me/relationships", None).await,
        ("GET", "/discord/online-friends") => return rpc_proxy(&state, "ONLINE_FRIENDS", "/online-friends", None).await,
        ("GET", "/discord/favorite-gifs") => return rpc_proxy(&state, "FAVORITE_GIFS", "/favorite-gifs", None).await,
        ("GET", "/discord/current-place") => return rpc_proxy(&state, "CURRENT_PLACE", "/current-place", None).await,
        ("GET", "/discord/host-info") => return rpc_proxy(&state, "HOST_INFO", "/host-info", None).await,
        ("GET", "/discord/mentions") => {
            return rpc_proxy(&state, "GET", &format!("/users/@me/mentions{query}"), None).await;
        }
        ("GET", "/discord/sticker-packs") => {
            return rpc_proxy(&state, "GET", "/sticker-packs", None).await;
        }
        ("GET", "/discord/soundboard-default-sounds") => {
            return rpc_proxy(&state, "GET", "/soundboard-default-sounds", None).await;
        }
        ("GET", "/discord/gifs/search") => {
            return rpc_proxy(&state, "GET", &format!("/gifs/search{query}"), None).await;
        }
        ("POST", "/discord/sql") => return rpc_proxy(&state, "SQL", "/sql", body).await,
        ("POST", "/discord/ui/toast") => return rpc_proxy(&state, "TOAST", "/ui/toast", body).await,
        ("POST", "/discord/ui/notify") => return rpc_proxy(&state, "NOTIFY", "/ui/notify", body).await,
        ("POST", "/discord/ui/copy") => return rpc_proxy(&state, "COPY", "/ui/copy", body).await,
        ("POST", "/discord/ui/open-url") => return rpc_proxy(&state, "OPEN_URL", "/ui/open-url", body).await,
        ("GET", "/discord/cache/stats") => {
            let sql = "SELECT name FROM sqlite_master WHERE type='table' ORDER BY name";
            return rpc_proxy(&state, "SQL", "/sql", Some(json!({ "query": sql, "args": [] }))).await;
        }
        ("GET", "/discord/cache/users") => {
            let q = uri
                .query()
                .and_then(|qs| qs.split('&').find_map(|p| p.strip_prefix("q=")))
                .unwrap_or("");
            let sql = "SELECT key, value FROM kv WHERE key LIKE 'user:%' AND value LIKE ? LIMIT 25";
            return rpc_proxy(
                &state,
                "SQL",
                "/sql",
                Some(json!({ "query": sql, "args": [format!("%{q}%")] })),
            )
            .await;
        }
        _ => {}
    }

    // Format messages shortcut
    if method == Method::GET {
        if let Some(cid) = path.strip_prefix("/discord/format-messages/") {
            if is_snowflake(cid) {
                let res = state
                    .call_rpc("GET", &format!("/channels/{cid}/messages{query}"), None, 20_000)
                    .await
                    .map_err(|(c, e)| (c, Json(e)))?;
                return Ok(Json(json!({ "ok": true, "channel_id": cid, "result": res })));
            }
        }
    }

    // Upload / voice-message with strict path validation
    if method == Method::POST && (path.ends_with("/upload") || path.ends_with("/voice-message")) {
        let is_voice = path.ends_with("/voice-message");
        let cid = path
            .strip_prefix("/discord/channels/")
            .and_then(|s| s.split('/').next())
            .unwrap_or("");
        if !is_snowflake(cid) {
            return Err((
                StatusCode::BAD_REQUEST,
                Json(json!({ "ok": false, "error": "Invalid channel_id" })),
            ));
        }
        let b = body.unwrap_or_else(|| json!({}));
        let raw_file = b.get("file").and_then(Value::as_str).unwrap_or("");
        let resolved = validate_path_inside(&allowed_user_dirs(), raw_file)
            .map_err(|e| (StatusCode::FORBIDDEN, Json(json!({ "ok": false, "error": e }))))?;
        let data = tokio::fs::read(&resolved).await.map_err(|e| {
            (
                StatusCode::BAD_REQUEST,
                Json(json!({ "ok": false, "error": format!("Cannot read file: {e}") })),
            )
        })?;
        let b64 = base64::engine::general_purpose::STANDARD.encode(&data);
        let filename = resolved
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("upload.bin");
        let rpc_method = if is_voice { "VOICE_MESSAGE" } else { "UPLOAD" };
        return rpc_proxy(
            &state,
            rpc_method,
            &format!("/channels/{cid}/messages"),
            Some(json!({
                "channel_id": cid,
                "filename": filename,
                "data_base64": b64,
                "content": b.get("content").and_then(Value::as_str).unwrap_or(""),
                "description": b.get("description").and_then(Value::as_str).unwrap_or(""),
            })),
        )
        .await;
    }

    // Forum post shortcut
    if method == Method::POST {
        if let Some(rest) = path.strip_prefix("/discord/forums/") {
            if let Some(cid) = rest.strip_suffix("/post") {
                if is_snowflake(cid) {
                    let b = body.unwrap_or_else(|| json!({}));
                    let payload = json!({
                        "name": b.get("name").and_then(Value::as_str).unwrap_or("New post"),
                        "message": { "content": b.get("content").and_then(Value::as_str).unwrap_or("") },
                    });
                    return rpc_proxy(&state, "POST", &format!("/channels/{cid}/threads"), Some(payload)).await;
                }
            }
        }
    }

    // Generic Discord REST passthrough for /discord/{guilds,channels,users,stickers,invites,stage-instances,webhooks}/*
    if let Some(discord_rest_path) = path.strip_prefix("/discord") {
        let full_path = format!("{discord_rest_path}{query}");
        return rpc_proxy(&state, method.as_str(), &full_path, body).await;
    }

    Err((
        StatusCode::NOT_FOUND,
        Json(json!({ "ok": false, "error": "Not found", "path": path })),
    ))
}

async fn audio_devices_handler() -> Json<Value> {
    if cfg!(target_os = "linux") {
        let sinks = run_cmd("pactl", &["list", "short", "sinks"], 4000).await.ok().map(|o| o.0);
        let sources = run_cmd("pactl", &["list", "short", "sources"], 4000).await.ok().map(|o| o.0);
        Json(json!({ "ok": true, "platform": "linux", "sinks": sinks, "sources": sources }))
    } else {
        let out = run_cmd(
            "powershell.exe",
            &["-NoProfile", "-Command", "Get-CimInstance Win32_SoundDevice | Select-Object Name,Status | ConvertTo-Json"],
            6000,
        )
        .await
        .ok()
        .map(|o| o.0);
        Json(json!({ "ok": true, "platform": "windows", "devices": out }))
    }
}

async fn video_devices_handler() -> Json<Value> {
    if cfg!(target_os = "linux") {
        let devs: Vec<String> = std::fs::read_dir("/dev")
            .ok()
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("video"))
            .collect();
        Json(json!({ "ok": true, "platform": "linux", "v4l2": devs }))
    } else {
        let out = run_cmd(
            "powershell.exe",
            &["-NoProfile", "-Command", "Get-PnpDevice -Class Camera -Status OK | Select-Object FriendlyName | ConvertTo-Json"],
            6000,
        )
        .await
        .ok()
        .map(|o| o.0);
        Json(json!({ "ok": true, "platform": "windows", "cameras": out }))
    }
}

async fn screenshot_handler(Json(body): Json<Value>) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let mode = body.get("mode").and_then(Value::as_str).unwrap_or("fullscreen");
    let dir = video_dir();
    let _ = tokio::fs::create_dir_all(&dir).await;
    let out_file: PathBuf = dir.join(format!("shot-{}.png", now_ms()));
    let out_str = out_file.to_string_lossy().into_owned();

    let res = if cfg!(target_os = "linux") {
        let flag = match mode {
            "activewindow" => "-a",
            "windowundercursor" => "-u",
            _ => "-f",
        };
        run_cmd("spectacle", &["-b", "-n", flag, "-o", &out_str], 10_000).await
    } else {
        let ps = format!(
            "Add-Type -AssemblyName System.Windows.Forms,System.Drawing; \
             $b=[System.Windows.Forms.Screen]::PrimaryScreen.Bounds; \
             $bmp=New-Object System.Drawing.Bitmap($b.Width,$b.Height); \
             $g=[System.Drawing.Graphics]::FromImage($bmp); \
             $g.CopyFromScreen($b.Location,[System.Drawing.Point]::Empty,$b.Size); \
             $bmp.Save('{}',[System.Drawing.Imaging.ImageFormat]::Png);",
            out_str.replace('\'', "''")
        );
        run_cmd("powershell.exe", &["-NoProfile", "-Command", &ps], 10_000).await
    };

    match res {
        Ok(_) => Ok(Json(json!({ "ok": true, "file": out_str, "mode": mode }))),
        Err(e) => Err((StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "ok": false, "error": e })))),
    }
}

async fn audio_record_handler(Json(body): Json<Value>) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let seconds = body.get("seconds").and_then(Value::as_u64).unwrap_or(3).clamp(1, 30);
    let dir = audio_dir();
    let _ = tokio::fs::create_dir_all(&dir).await;
    let out_file = dir.join(format!("rec-{}.wav", now_ms()));
    let out_str = out_file.to_string_lossy().into_owned();
    let secs_str = seconds.to_string();

    let res = if cfg!(target_os = "linux") {
        run_cmd("ffmpeg", &["-y", "-f", "pulse", "-i", "default", "-t", &secs_str, &out_str], (seconds + 5) * 1000).await
    } else {
        Err("Specify a Windows DirectShow audio device via ffmpeg".into())
    };
    match res {
        Ok(_) => Ok(Json(json!({ "ok": true, "file": out_str, "seconds": seconds }))),
        Err(e) => Err((StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "ok": false, "error": e })))),
    }
}

async fn virtual_mic_status(State(state): State<Arc<AppState>>) -> Json<Value> {
    let inner = state.inner.lock().await;
    Json(json!({ "ok": true, "active": inner.virtual_mic_id.is_some(), "module_id": inner.virtual_mic_id }))
}

async fn virtual_mic_create(State(state): State<Arc<AppState>>) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    if !cfg!(target_os = "linux") {
        return Err((
            StatusCode::NOT_IMPLEMENTED,
            Json(json!({ "ok": false, "error": "Windows requires a virtual audio cable driver (e.g., VB-Cable)" })),
        ));
    }
    let (id, _) = run_cmd(
        "pactl",
        &["load-module", "module-null-sink", "sink_name=discord_mcp_mic", "sink_properties=device.description=DiscordMCP_VirtualMic"],
        5000,
    )
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "ok": false, "error": e }))))?;
    let mut inner = state.inner.lock().await;
    inner.virtual_mic_id = Some(id.clone());
    Ok(Json(json!({ "ok": true, "module_id": id })))
}

async fn virtual_mic_stop(State(state): State<Arc<AppState>>) -> Json<Value> {
    let mod_id = { state.inner.lock().await.virtual_mic_id.take() };
    if let Some(id) = mod_id {
        let _ = run_cmd("pactl", &["unload-module", &id], 5000).await;
    }
    Json(json!({ "ok": true }))
}

async fn virtual_cam_status(State(state): State<Arc<AppState>>) -> Json<Value> {
    let inner = state.inner.lock().await;
    Json(json!({ "ok": true, "active": inner.virtual_cam_pid.is_some(), "pid": inner.virtual_cam_pid }))
}

async fn orca_exec_handler(Json(body): Json<Value>) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let args: Vec<String> = body
        .get("args")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    if !is_allowed_orca_args(&args) {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({ "ok": false, "error": "Command prefix not in safe allowlist" })),
        ));
    }
    let timeout_ms = body
        .get("timeoutMs")
        .and_then(Value::as_u64)
        .unwrap_or(15_000)
        .clamp(1000, 30_000);
    match run_orca(&args, timeout_ms).await {
        Ok((stdout, stderr)) => Ok(Json(json!({ "ok": true, "args": args, "stdout": stdout, "stderr": stderr }))),
        Err(e) => Err((StatusCode::BAD_GATEWAY, Json(json!({ "ok": false, "error": e })))),
    }
}

async fn orca_agents_handler() -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    match run_orca(&["agent".into(), "installed".into()], 8000).await {
        Ok((stdout, _)) => Ok(Json(json!({ "ok": true, "raw": stdout }))),
        Err(e) => Err((StatusCode::BAD_GATEWAY, Json(json!({ "ok": false, "error": e })))),
    }
}

pub fn build_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/health", get(health_handler))
        .route("/schema", get(schema_handler))
        .route("/platform/capabilities", get(capabilities_handler))
        .route("/discord/outbox", get(get_outbox).post(post_outbox))
        .route("/discord/rpc", get(get_rpc).post(post_rpc))
        .route("/discord/rpc/{id}/result", post(post_rpc_result))
        .route("/discord/events", get(get_events).post(post_events))
        .route("/discord/events/stream", get(stream_events))
        .route("/discord/voice-states", get(get_voice_states))
        .route("/discord/inbox", get(get_inbox).post(post_inbox).delete(delete_inbox))
        .route("/discord/ai-providers", get(get_ai_providers))
        .route("/discord/ai-config", get(get_ai_config).put(put_ai_config))
        .route("/discord/ai-tasks", get(get_ai_tasks).post(post_ai_task))
        .route("/discord/ai-tasks/{id}/result", post(post_ai_task_result))
        .route("/discord/message-note", post(post_message_note))
        .route("/discord/message-note/{mid}", delete(delete_message_note))
        .route("/discord/{*rest}", any(discord_fallback))
        .route("/audio/devices", get(audio_devices_handler))
        .route("/audio/record", post(audio_record_handler))
        .route("/audio/virtual-mic", get(virtual_mic_status).delete(virtual_mic_stop))
        .route("/audio/virtual-mic/create", post(virtual_mic_create))
        .route("/video/devices", get(video_devices_handler))
        .route("/video/screenshot", post(screenshot_handler))
        .route("/video/virtual-camera", get(virtual_cam_status))
        .route("/agents", get(orca_agents_handler))
        .route("/orca/exec", post(orca_exec_handler))
        .layer(middleware::from_fn_with_state(Arc::clone(&state), auth_middleware))
        .layer(middleware::from_fn(security_headers_middleware))
        .with_state(state)
}

pub async fn run_bridge() -> Result<(), Box<dyn std::error::Error>> {
    let token = ensure_token();
    let port = bridge_port();
    let state = AppState::new(token);
    let app = build_router(state);
    let addr: SocketAddr = format!("{HOST}:{port}").parse()?;
    let listener = tokio::net::TcpListener::bind(addr).await?;
    println!("discord-mcp bridge v{BRIDGE_VERSION} (Rust) listening on http://{HOST}:{port}");
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowlist_blocks_arbitrary_commands() {
        assert!(is_allowed_orca_args(&["status".into()]));
        assert!(is_allowed_orca_args(&["agent".into(), "installed".into()]));
        assert!(!is_allowed_orca_args(&["rm".into(), "-rf".into()]));
        assert!(!is_allowed_orca_args(&[]));
    }

    #[test]
    fn formats_multiline_blockquote_note() {
        let md = format_ai_note_markdown("Antigravity · Spanish", "Hola\nMundo");
        assert_eq!(md, "> **[Antigravity · Spanish]**\n> Hola\n> Mundo");
    }

    #[tokio::test]
    async fn auth_middleware_and_security_headers_work_end_to_end() {
        let token = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_owned();
        let state = AppState::new(token.clone());
        let app = build_router(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = reqwest::Client::new();
        let health = client.get(format!("http://{addr}/health")).send().await.unwrap();
        assert_eq!(health.status(), StatusCode::OK);
        assert_eq!(health.headers().get("x-content-type-options").unwrap(), "nosniff");
        assert_eq!(health.headers().get("cache-control").unwrap(), "no-store");
        assert_eq!(health.headers().get("x-frame-options").unwrap(), "DENY");

        let unauth = client.get(format!("http://{addr}/schema")).send().await.unwrap();
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

        let wrong = client
            .get(format!("http://{addr}/schema"))
            .header("Authorization", "Bearer wrong-token")
            .send()
            .await
            .unwrap();
        assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);

        let ok = client
            .get(format!("http://{addr}/schema"))
            .header("Authorization", format!("Bearer {token}"))
            .send()
            .await
            .unwrap();
        assert_eq!(ok.status(), StatusCode::OK);
        let body: Value = ok.json().await.unwrap();
        assert_eq!(body["ok"], true);
        assert_eq!(body["runtime"], "rust");

        srv.abort();
    }
}
