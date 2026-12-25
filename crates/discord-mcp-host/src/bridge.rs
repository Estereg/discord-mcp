use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::extract::DefaultBodyLimit;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderValue, Method, Request, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, delete, get, post};
use axum::{Json, Router};
use futures_util::stream::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use subtle::ConstantTimeEq;
use tokio::process::Command;
use tokio::sync::{broadcast, oneshot, Mutex, Notify, Semaphore};
use tokio_stream::wrappers::BroadcastStream;
use uuid::Uuid;

use crate::ai_runner::{
    list_installed_providers, load_ai_config, run_ai_task, save_ai_config, AiConfig,
};
use crate::platform::{
    allowed_user_dirs, audio_dir, bridge_port, config_dir, ensure_token, is_snowflake,
    platform_capabilities, validate_path_inside, video_dir, write_secret_file, BRIDGE_VERSION,
    HOST,
};

const MAX_EVENTS: usize = 500;
const MAX_AI_TASKS: usize = 100;
const MAX_OUTBOX: usize = 200;
const MAX_RPC_QUEUE: usize = 200;
const MAX_AI_CONCURRENCY: usize = 4;
const MAX_UPLOAD_BYTES: u64 = 25 * 1024 * 1024;
const MAX_REQUEST_BODY_BYTES: usize = 1024 * 1024;
const MAX_AI_TEXT_BYTES: usize = 256 * 1024;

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
    #[serde(default)]
    kind: String,
    message_id: String,
    channel_id: String,
    #[serde(default)]
    channel_name: Option<String>,
    guild_id: Option<String>,
    #[serde(default)]
    guild_name: Option<String>,
    author_id: Option<String>,
    #[serde(default)]
    message_count: Option<usize>,
    #[serde(default)]
    entities: Option<Value>,
    #[serde(default)]
    original_content: String,
    #[serde(default)]
    prompt: String,
    #[serde(default)]
    label_suffix: String,
    status: String,
    provider: Option<String>,
    result: Option<String>,
    error: Option<String>,
    created_at: u64,
    updated_at: u64,
}

#[derive(Clone, Serialize, Deserialize)]
struct AiChatTurn {
    role: String,
    content: String,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    ts: u64,
}

#[derive(Default)]
struct BridgeInner {
    outbox: VecDeque<Value>,
    rpc_queue: VecDeque<RpcRequestItem>,
    rpc_waiters: HashMap<String, oneshot::Sender<Value>>,
    events: VecDeque<Value>,
    voice_states: HashMap<String, Value>,
    ai_tasks: VecDeque<AiTaskRecord>,
    ai_abort_handles: HashMap<String, tokio::task::AbortHandle>,
    ai_chats: HashMap<String, Vec<AiChatTurn>>,
    plugin_last_poll: Option<Instant>,
    virtual_mic_id: Option<String>,
}

pub struct AppState {
    token: String,
    started_at: Instant,
    inner: Mutex<BridgeInner>,
    outbox_notify: Notify,
    rpc_notify: Notify,
    events_tx: broadcast::Sender<String>,
    ai_slots: Arc<Semaphore>,
    digests_path: Option<PathBuf>,
    chats_path: Option<PathBuf>,
}

const MAX_PERSISTED_DIGESTS: usize = 30;
const MAX_CHAT_SCOPES: usize = 40;
const MAX_CHAT_TURNS_PER_SCOPE: usize = 40;

fn load_persisted_chats(path: &std::path::Path) -> HashMap<String, Vec<AiChatTurn>> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return HashMap::new();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

fn persist_ai_chats(path: Option<&std::path::Path>, chats: &HashMap<String, Vec<AiChatTurn>>) {
    let Some(path) = path else {
        return;
    };
    if let Ok(json) = serde_json::to_string(chats) {
        write_secret_file(path, &json);
    }
}

fn is_valid_chat_scope(scope: &str) -> bool {
    !scope.is_empty()
        && scope.len() <= 64
        && scope
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'-' | b'_'))
}

fn load_persisted_digests(path: &std::path::Path) -> Vec<AiTaskRecord> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(mut items) = serde_json::from_str::<Vec<AiTaskRecord>>(&raw) else {
        return Vec::new();
    };
    let now = now_ms();
    let mut changed = false;
    for item in &mut items {
        if item.kind.is_empty() {
            item.kind = "channel_digest".into();
        }
        if item.status == "running" {
            item.status = "error".into();
            item.error = Some("Interrupted when bridge restarted".into());
            item.updated_at = now;
            changed = true;
        }
    }
    if changed {
        if let Ok(json) = serde_json::to_string(&items) {
            write_secret_file(path, &json);
        }
    }
    items
}

fn persist_channel_digests(path: Option<&std::path::Path>, tasks: &VecDeque<AiTaskRecord>) {
    let Some(path) = path else {
        return;
    };
    let mut digests: Vec<AiTaskRecord> = tasks
        .iter()
        .filter(|t| t.kind == "channel_digest")
        .cloned()
        .map(|mut t| {
            t.original_content.clear();
            t.prompt.clear();
            t
        })
        .collect();
    if digests.len() > MAX_PERSISTED_DIGESTS {
        let drop_n = digests.len() - MAX_PERSISTED_DIGESTS;
        digests.drain(..drop_n);
    }
    if let Ok(json) = serde_json::to_string(&digests) {
        write_secret_file(path, &json);
    }
}

impl AppState {
    #[cfg(test)]
    fn new(token: String) -> Arc<Self> {
        Self::new_with_persistence(token, None, None)
    }

    fn new_with_persistence(
        token: String,
        digests_path: Option<PathBuf>,
        chats_path: Option<PathBuf>,
    ) -> Arc<Self> {
        let (events_tx, _) = broadcast::channel(256);
        let mut inner = BridgeInner::default();
        if let Some(ref path) = digests_path {
            for rec in load_persisted_digests(path) {
                inner.ai_tasks.push_back(rec);
            }
        }
        if let Some(ref path) = chats_path {
            inner.ai_chats = load_persisted_chats(path);
        }
        Arc::new(Self {
            token,
            started_at: Instant::now(),
            inner: Mutex::new(inner),
            outbox_notify: Notify::new(),
            rpc_notify: Notify::new(),
            events_tx,
            ai_slots: Arc::new(Semaphore::new(MAX_AI_CONCURRENCY)),
            digests_path,
            chats_path,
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
            if inner.rpc_queue.len() >= MAX_RPC_QUEUE {
                return Err((
                    StatusCode::TOO_MANY_REQUESTS,
                    json!({ "ok": false, "error": "RPC queue is full" }),
                ));
            }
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
                inner.rpc_queue.retain(|item| item.id != id);
                Err((
                    StatusCode::GATEWAY_TIMEOUT,
                    json!({ "ok": false, "error": "Timed out waiting for Discord Phoenix plugin RPC response" }),
                ))
            }
        }
    }
}

fn format_ai_note_markdown(label: &str, text: &str) -> String {
    let lines: Vec<String> = text.trim().lines().map(|l| format!("> {l}")).collect();
    if lines.is_empty() {
        format!("> **[{label}]**")
    } else {
        format!("> **[{label}]**\n{}", lines.join("\n"))
    }
}

async fn run_cmd(bin: &str, args: &[&str], timeout_ms: u64) -> Result<(String, String), String> {
    let mut cmd = Command::new(bin);
    cmd.args(args).kill_on_drop(true).stdin(Stdio::null());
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

async fn security_headers_middleware(req: Request<Body>, next: Next) -> Response {
    let mut res = next.run(req).await;
    let headers = res.headers_mut();
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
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
        "aiTasksBuffered": inner.ai_tasks.len(),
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
        "namespaces": ["core", "discord", "media"],
    }))
}

#[derive(Deserialize)]
struct WaitQuery {
    wait: Option<u64>,
    limit: Option<usize>,
    event: Option<String>,
    status: Option<String>,
    kind: Option<String>,
    channel_id: Option<String>,
    guild: Option<String>,
    user: Option<String>,
}

async fn get_outbox(State(state): State<Arc<AppState>>, Query(q): Query<WaitQuery>) -> Json<Value> {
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
        while inner.outbox.len() > MAX_OUTBOX {
            inner.outbox.pop_front();
        }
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
        let _ =
            tokio::time::timeout(Duration::from_millis(wait_ms), state.rpc_notify.notified()).await;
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
    let method = body.get("method").and_then(Value::as_str).unwrap_or("GET");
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

async fn get_events(State(state): State<Arc<AppState>>, Query(q): Query<WaitQuery>) -> Json<Value> {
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

async fn post_ai_run(Json(body): Json<Value>) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let prompt = body
        .get("prompt")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_owned();
    let content = body
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    validate_ai_text(&prompt, "prompt")?;
    validate_ai_text(&content, "content")?;
    if prompt.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "Missing prompt" })),
        ));
    }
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
    match run_ai_task(&prompt, &content, overrides).await {
        Ok((provider, result)) => Ok(Json(
            json!({ "ok": true, "provider": provider, "result": result }),
        )),
        Err(e) => Err((
            StatusCode::BAD_GATEWAY,
            Json(json!({ "ok": false, "error": e })),
        )),
    }
}

fn pct_encode_query(input: &str) -> String {
    let mut out = String::new();
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn validate_ai_text(value: &str, field: &str) -> Result<(), (StatusCode, Json<Value>)> {
    if value.len() > MAX_AI_TEXT_BYTES {
        return Err((
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(json!({
                "ok": false,
                "error": format!("{field} exceeds the {} KiB limit", MAX_AI_TEXT_BYTES / 1024),
            })),
        ));
    }
    Ok(())
}

async fn post_scan_guilds(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let query = body
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_owned();
    if query.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "Missing query" })),
        ));
    }
    let limit_per_guild = body
        .get("limit_per_guild")
        .and_then(Value::as_u64)
        .unwrap_or(5)
        .clamp(1, 25) as usize;
    let max_guilds = body
        .get("max_guilds")
        .and_then(Value::as_u64)
        .unwrap_or(100)
        .clamp(1, 200) as usize;

    let guilds_rpc = state
        .call_rpc("GET", "/users/@me/guilds", None, 20_000)
        .await
        .map_err(|(c, e)| (c, Json(e)))?;
    let guilds_val: Value = guilds_rpc
        .get("body")
        .and_then(Value::as_str)
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or(Value::Null);
    let guilds = guilds_val.as_array().cloned().unwrap_or_default();

    let encoded_q = pct_encode_query(&query);
    let mut seen_norm = std::collections::HashSet::new();
    let mut matches_out = Vec::new();
    let mut scanned = 0usize;
    let mut guilds_with_hits = 0usize;

    for g in guilds.into_iter().take(max_guilds) {
        let Some(gid) = g.get("id").and_then(Value::as_str) else {
            continue;
        };
        let gname = g.get("name").and_then(Value::as_str).unwrap_or(gid);
        scanned += 1;

        let path = format!(
            "/guilds/{gid}/messages/search?content={encoded_q}&sort_by=timestamp&sort_order=desc"
        );
        let mut parsed_body: Option<Value> = None;
        for _ in 0..3 {
            let Ok(res) = state.call_rpc("GET", &path, None, 20_000).await else {
                break;
            };
            let status = res.get("status").and_then(Value::as_u64).unwrap_or(0);
            let parsed: Value = res
                .get("body")
                .and_then(Value::as_str)
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or(Value::Null);
            if status == 202 || status == 429 {
                let wait_s = parsed
                    .get("retry_after")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.5)
                    .clamp(0.5, 4.0);
                tokio::time::sleep(Duration::from_secs_f64(wait_s)).await;
                continue;
            }
            if status == 200 {
                parsed_body = Some(parsed);
            }
            break;
        }

        let Some(pb) = parsed_body else { continue };
        let total = pb.get("total_results").and_then(Value::as_u64).unwrap_or(0);
        let groups = pb
            .get("messages")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if total == 0 || groups.is_empty() {
            tokio::time::sleep(Duration::from_millis(180)).await;
            continue;
        }
        guilds_with_hits += 1;

        let mut added_for_guild = 0usize;
        for grp in groups {
            if added_for_guild >= limit_per_guild {
                break;
            }
            let Some(arr) = grp.as_array() else { continue };
            let msg = arr
                .iter()
                .find(|m| m.get("hit").and_then(Value::as_bool) == Some(true))
                .or_else(|| arr.first());
            let Some(m) = msg else { continue };
            let content = m.get("content").and_then(Value::as_str).unwrap_or("");
            let norm: String = content
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_ascii_lowercase()
                .chars()
                .take(120)
                .collect();
            if !norm.is_empty() && !seen_norm.insert(norm) {
                continue;
            }
            let cid = m.get("channel_id").and_then(Value::as_str).unwrap_or("");
            let mid = m.get("id").and_then(Value::as_str).unwrap_or("");
            let author = m
                .get("author")
                .and_then(|a| {
                    a.get("global_name")
                        .and_then(Value::as_str)
                        .or_else(|| a.get("username").and_then(Value::as_str))
                })
                .unwrap_or("unknown");
            let ts = m.get("timestamp").and_then(Value::as_str).unwrap_or("");
            matches_out.push(json!({
                "guild_id": gid,
                "guild_name": gname,
                "channel_id": cid,
                "message_id": mid,
                "timestamp": ts,
                "author": author,
                "content": content.chars().take(500).collect::<String>(),
                "jump_url": format!("https://discord.com/channels/{gid}/{cid}/{mid}"),
            }));
            added_for_guild += 1;
        }
        tokio::time::sleep(Duration::from_millis(220)).await;
    }

    matches_out.sort_by(|a, b| {
        b.get("timestamp")
            .and_then(Value::as_str)
            .unwrap_or("")
            .cmp(a.get("timestamp").and_then(Value::as_str).unwrap_or(""))
    });

    Ok(Json(json!({
        "ok": true,
        "query": query,
        "scanned_guilds": scanned,
        "guilds_with_hits": guilds_with_hits,
        "deduped_matches": matches_out.len(),
        "matches": matches_out,
    })))
}

async fn post_ai_task(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let show_note = body
        .get("show_note")
        .and_then(Value::as_bool)
        .unwrap_or(true);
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
    if (show_note && !is_snowflake(&message_id)) || prompt.trim().is_empty() {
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
    validate_ai_text(&prompt, "prompt")?;
    validate_ai_text(&original_content, "original_content")?;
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

    let channel_id = body
        .get("channel_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let kind = body
        .get("kind")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            if !show_note && !channel_id.is_empty() {
                "channel_digest".into()
            } else {
                "message_action".into()
            }
        });
    let channel_name = body
        .get("channel_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let guild_name = body
        .get("guild_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let message_count = body
        .get("message_count")
        .and_then(Value::as_u64)
        .map(|n| n as usize);
    let entities = body.get("entities").cloned().filter(|v| !v.is_null());

    let task_id = Uuid::new_v4().to_string();
    let now = now_ms();
    let rec = AiTaskRecord {
        id: task_id.clone(),
        kind: kind.clone(),
        message_id: message_id.clone(),
        channel_id: channel_id.clone(),
        channel_name,
        guild_id: body
            .get("guild_id")
            .and_then(Value::as_str)
            .map(str::to_owned),
        guild_name,
        author_id: body
            .get("author_id")
            .and_then(Value::as_str)
            .map(str::to_owned),
        message_count,
        entities,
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
        if kind == "channel_digest" && !channel_id.is_empty() {
            if let Some(existing) = inner
                .ai_tasks
                .iter()
                .rev()
                .find(|t| {
                    t.kind == "channel_digest"
                        && t.channel_id == channel_id
                        && t.status == "running"
                })
                .cloned()
            {
                return Ok(Json(
                    json!({ "ok": true, "deduplicated": true, "task": existing }),
                ));
            }
        }
        inner.ai_tasks.push_back(rec.clone());
        while inner.ai_tasks.len() > MAX_AI_TASKS {
            inner.ai_tasks.pop_front();
        }
        if kind == "channel_digest" {
            persist_channel_digests(state.digests_path.as_deref(), &inner.ai_tasks);
        }
    }

    let st = Arc::clone(&state);
    let tid = task_id.clone();
    let ai_slots = Arc::clone(&state.ai_slots);
    let is_digest = kind == "channel_digest";
    let handle = tokio::spawn(async move {
        let _slot = ai_slots.acquire_owned().await.ok();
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
        let mut should_notify_note = false;
        {
            let mut inner = st.inner.lock().await;
            inner.ai_abort_handles.remove(&tid);
            if let Some(t) = inner.ai_tasks.iter_mut().find(|t| t.id == tid) {
                if t.status == "running" {
                    t.status = status;
                    t.provider = provider_opt;
                    t.result = text_opt;
                    t.error = err_opt;
                    t.updated_at = now_ms();
                    if is_digest {
                        t.original_content.clear();
                        t.prompt.clear();
                    }
                    should_notify_note = show_note;
                }
            }
            if is_digest {
                persist_channel_digests(st.digests_path.as_deref(), &inner.ai_tasks);
            }
        }
        if should_notify_note {
            let _ = st
                .call_rpc(
                    "SHOW_MESSAGE_NOTE",
                    "/ui/message-note",
                    Some(json!({ "message_id": message_id, "text": note_md })),
                    10_000,
                )
                .await;
        }
    });
    {
        let mut inner = state.inner.lock().await;
        let still_running = inner
            .ai_tasks
            .iter()
            .any(|t| t.id == task_id && t.status == "running");
        if still_running {
            inner
                .ai_abort_handles
                .insert(task_id, handle.abort_handle());
        }
    }

    Ok(Json(json!({ "ok": true, "task": rec })))
}

async fn cancel_ai_task(
    State(state): State<Arc<AppState>>,
    AxumPath(task_id): AxumPath<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let mut inner = state.inner.lock().await;
    if let Some(handle) = inner.ai_abort_handles.remove(&task_id) {
        handle.abort();
    }
    let Some(idx) = inner.ai_tasks.iter().position(|t| t.id == task_id) else {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "ok": false, "error": "Task not found" })),
        ));
    };
    let is_digest = inner.ai_tasks[idx].kind == "channel_digest";
    if inner.ai_tasks[idx].status == "running" {
        inner.ai_tasks[idx].status = "cancelled".into();
        inner.ai_tasks[idx].error = Some("Cancelled by user".into());
        inner.ai_tasks[idx].updated_at = now_ms();
        if is_digest {
            inner.ai_tasks[idx].original_content.clear();
            inner.ai_tasks[idx].prompt.clear();
        }
    }
    let updated = inner.ai_tasks[idx].clone();
    if is_digest {
        persist_channel_digests(state.digests_path.as_deref(), &inner.ai_tasks);
    }
    Ok(Json(json!({ "ok": true, "task": updated })))
}

async fn get_ai_task(
    State(state): State<Arc<AppState>>,
    AxumPath(task_id): AxumPath<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let inner = state.inner.lock().await;
    let Some(task) = inner.ai_tasks.iter().find(|t| t.id == task_id).cloned() else {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "ok": false, "error": "Task not found" })),
        ));
    };
    Ok(Json(json!({ "ok": true, "task": task })))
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
        .filter(|t| q.kind.as_deref().is_none_or(|k| t.kind == k))
        .filter(|t| q.channel_id.as_deref().is_none_or(|c| t.channel_id == c))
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
    Ok(Json(
        json!({ "ok": true, "task_id": task_id, "message_id": message_id }),
    ))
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

fn pct_decode_query(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(b) = u8::from_str_radix(hex, 16) {
                    out.push(b);
                    i += 3;
                    continue;
                }
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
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
        ("GET", "/discord/guilds") => {
            return rpc_proxy(&state, "GET", "/users/@me/guilds", None).await
        }
        ("GET", "/discord/dms") => {
            return rpc_proxy(&state, "GET", "/users/@me/channels", None).await
        }
        ("GET", "/discord/relationships") => {
            return rpc_proxy(&state, "GET", "/users/@me/relationships", None).await
        }
        ("GET", "/discord/online-friends") => {
            return rpc_proxy(&state, "ONLINE_FRIENDS", "/online-friends", None).await
        }
        ("GET", "/discord/favorite-gifs") => {
            return rpc_proxy(&state, "FAVORITE_GIFS", "/favorite-gifs", None).await
        }
        ("GET", "/discord/current-place") => {
            return rpc_proxy(&state, "CURRENT_PLACE", "/current-place", None).await
        }
        ("GET", "/discord/host-info") => {
            return rpc_proxy(&state, "HOST_INFO", "/host-info", None).await
        }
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
        ("POST", "/discord/ui/toast") => {
            return rpc_proxy(&state, "TOAST", "/ui/toast", body).await
        }
        ("POST", "/discord/ui/notify") => {
            return rpc_proxy(&state, "NOTIFY", "/ui/notify", body).await
        }
        ("POST", "/discord/ui/copy") => return rpc_proxy(&state, "COPY", "/ui/copy", body).await,
        ("POST", "/discord/ui/open-url") => {
            return rpc_proxy(&state, "OPEN_URL", "/ui/open-url", body).await
        }
        ("GET", "/discord/cache/stats") => {
            let sql = "SELECT name FROM sqlite_master WHERE type='table' ORDER BY name";
            return rpc_proxy(
                &state,
                "SQL",
                "/sql",
                Some(json!({ "query": sql, "args": [] })),
            )
            .await;
        }
        ("GET", "/discord/cache/users") => {
            let raw_q = uri
                .query()
                .and_then(|qs| qs.split('&').find_map(|p| p.strip_prefix("q=")))
                .unwrap_or("");
            let limit = uri
                .query()
                .and_then(|qs| qs.split('&').find_map(|p| p.strip_prefix("limit=")))
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(25)
                .clamp(1, 100);
            let q = pct_decode_query(raw_q);
            let sql = format!("SELECT k, v FROM users WHERE CAST(v AS TEXT) LIKE ? LIMIT {limit}");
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
                    .call_rpc(
                        "GET",
                        &format!("/channels/{cid}/messages{query}"),
                        None,
                        20_000,
                    )
                    .await
                    .map_err(|(c, e)| (c, Json(e)))?;
                return Ok(Json(
                    json!({ "ok": true, "channel_id": cid, "result": res }),
                ));
            }
        }
    }

    // Upload / voice-message using Discord's 2-step signed attachment flow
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
        let resolved = validate_path_inside(&allowed_user_dirs(), raw_file).map_err(|e| {
            (
                StatusCode::FORBIDDEN,
                Json(json!({ "ok": false, "error": e })),
            )
        })?;
        let meta = tokio::fs::metadata(&resolved).await.map_err(|e| {
            (
                StatusCode::BAD_REQUEST,
                Json(json!({ "ok": false, "error": format!("Cannot stat file: {e}") })),
            )
        })?;
        if meta.len() == 0 || meta.len() > MAX_UPLOAD_BYTES {
            return Err((
                StatusCode::PAYLOAD_TOO_LARGE,
                Json(json!({ "ok": false, "error": "File must be between 1 byte and 25 MiB" })),
            ));
        }
        let data = tokio::fs::read(&resolved).await.map_err(|e| {
            (
                StatusCode::BAD_REQUEST,
                Json(json!({ "ok": false, "error": format!("Cannot read file: {e}") })),
            )
        })?;
        let filename = resolved
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(if is_voice {
                "voice-message.ogg"
            } else {
                "upload.bin"
            })
            .to_owned();

        // Step 1: request signed GCS upload URL from Discord via the active session
        let attach_req = json!({
            "files": [{ "filename": filename, "file_size": data.len(), "id": "1" }]
        });
        let attach_rpc = state
            .call_rpc(
                "POST",
                &format!("/channels/{cid}/attachments"),
                Some(attach_req),
                20_000,
            )
            .await
            .map_err(|(c, e)| (c, Json(e)))?;
        let attach_body: Value = attach_rpc
            .get("body")
            .and_then(Value::as_str)
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or(Value::Null);
        let slot = attach_body
            .get("attachments")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .ok_or_else(|| {
                (
                    StatusCode::BAD_GATEWAY,
                    Json(json!({ "ok": false, "error": "Discord did not return an attachment upload slot", "raw": attach_rpc })),
                )
            })?;
        let upload_url = slot.get("upload_url").and_then(Value::as_str).unwrap_or("");
        let uploaded_filename = slot
            .get("upload_filename")
            .and_then(Value::as_str)
            .unwrap_or("");
        if upload_url.is_empty() || uploaded_filename.is_empty() {
            return Err((
                StatusCode::BAD_GATEWAY,
                Json(
                    json!({ "ok": false, "error": "Invalid attachment upload slot from Discord" }),
                ),
            ));
        }

        // Step 2: PUT raw bytes to the signed upload URL (no Discord token sent)
        let http_client = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "ok": false, "error": e.to_string() })),
                )
            })?;
        let put_res = http_client
            .put(upload_url)
            .header(
                "Content-Type",
                if is_voice {
                    "audio/ogg"
                } else {
                    "application/octet-stream"
                },
            )
            .body(data)
            .send()
            .await
            .map_err(|e| {
                (
                    StatusCode::BAD_GATEWAY,
                    Json(json!({ "ok": false, "error": format!("Upload PUT failed: {e}") })),
                )
            })?;
        if !put_res.status().is_success() {
            return Err((
                StatusCode::BAD_GATEWAY,
                Json(
                    json!({ "ok": false, "error": format!("Attachment upload returned HTTP {}", put_res.status()) }),
                ),
            ));
        }

        // Step 3: post the message referencing the uploaded attachment
        let mut att = json!({
            "id": "0",
            "filename": filename,
            "uploaded_filename": uploaded_filename,
        });
        if let Some(desc) = b
            .get("description")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            att["description"] = json!(desc);
        }
        let msg_payload = if is_voice {
            json!({
                "flags": 8192,
                "attachments": [{
                    "id": "0",
                    "filename": filename,
                    "uploaded_filename": uploaded_filename,
                    "duration_secs": b.get("duration_secs").and_then(Value::as_f64).unwrap_or(5.0),
                    "waveform": b.get("waveform").and_then(Value::as_str).unwrap_or("AAAAAAAA"),
                }]
            })
        } else {
            json!({
                "content": b.get("content").and_then(Value::as_str).unwrap_or(""),
                "attachments": [att],
            })
        };
        return rpc_proxy(
            &state,
            "POST",
            &format!("/channels/{cid}/messages"),
            Some(msg_payload),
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
                    return rpc_proxy(
                        &state,
                        "POST",
                        &format!("/channels/{cid}/threads"),
                        Some(payload),
                    )
                    .await;
                }
            }
        }
    }

    // Generic Discord REST passthrough (explicitly blocks /auth and MFA endpoints)
    if let Some(discord_rest_path) = path.strip_prefix("/discord") {
        let lower = discord_rest_path.to_ascii_lowercase();
        if lower.starts_with("/auth") || lower.contains("/mfa") {
            return Err((
                StatusCode::FORBIDDEN,
                Json(json!({ "ok": false, "error": "Authentication endpoints are blocked" })),
            ));
        }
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
        let sinks = run_cmd("pactl", &["list", "short", "sinks"], 4000)
            .await
            .ok()
            .map(|o| o.0);
        let sources = run_cmd("pactl", &["list", "short", "sources"], 4000)
            .await
            .ok()
            .map(|o| o.0);
        Json(json!({ "ok": true, "platform": "linux", "sinks": sinks, "sources": sources }))
    } else {
        let out = run_cmd(
            "powershell.exe",
            &[
                "-NoProfile",
                "-Command",
                "Get-CimInstance Win32_SoundDevice | Select-Object Name,Status | ConvertTo-Json",
            ],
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

async fn screenshot_handler(
    Json(body): Json<Value>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let mode = body
        .get("mode")
        .and_then(Value::as_str)
        .unwrap_or("fullscreen");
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
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e })),
        )),
    }
}

async fn audio_record_handler(
    Json(body): Json<Value>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let seconds = body
        .get("seconds")
        .and_then(Value::as_u64)
        .unwrap_or(3)
        .clamp(1, 30);
    let format = match body.get("format").and_then(Value::as_str).unwrap_or("wav") {
        "ogg" => "ogg",
        _ => "wav",
    };
    let target = body
        .get("target")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if target.starts_with('-') {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "Invalid audio target" })),
        ));
    }
    let dir = audio_dir();
    let _ = tokio::fs::create_dir_all(&dir).await;
    let out_file = dir.join(format!("rec-{}.{format}", now_ms()));
    let out_str = out_file.to_string_lossy().into_owned();
    let secs_str = seconds.to_string();

    let res = if cfg!(target_os = "linux") {
        let input = if target.is_empty() { "default" } else { target };
        let mut args = vec!["-y", "-f", "pulse", "-i", input, "-t", &secs_str];
        if format == "ogg" {
            args.extend(["-c:a", "libopus"]);
        }
        args.push(&out_str);
        run_cmd("ffmpeg", &args, (seconds + 5) * 1000).await
    } else if !target.is_empty() {
        let dshow_input = format!("audio={target}");
        let mut args = vec!["-y", "-f", "dshow", "-i", &dshow_input, "-t", &secs_str];
        if format == "ogg" {
            args.extend(["-c:a", "libopus"]);
        }
        args.push(&out_str);
        run_cmd("ffmpeg", &args, (seconds + 5) * 1000).await
    } else {
        Err("Specify a Windows DirectShow audio device in target".into())
    };
    match res {
        Ok(_) => Ok(Json(
            json!({ "ok": true, "file": out_str, "seconds": seconds, "format": format }),
        )),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e })),
        )),
    }
}

async fn virtual_mic_status(State(state): State<Arc<AppState>>) -> Json<Value> {
    let inner = state.inner.lock().await;
    Json(
        json!({ "ok": true, "active": inner.virtual_mic_id.is_some(), "module_id": inner.virtual_mic_id }),
    )
}

async fn virtual_mic_create(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    if !cfg!(target_os = "linux") {
        return Err((
            StatusCode::NOT_IMPLEMENTED,
            Json(
                json!({ "ok": false, "error": "Windows requires a virtual audio cable driver (e.g., VB-Cable)" }),
            ),
        ));
    }
    let (id, _) = run_cmd(
        "pactl",
        &[
            "load-module",
            "module-null-sink",
            "sink_name=discord_mcp_mic",
            "sink_properties=device.description=DiscordMCP_VirtualMic",
        ],
        5000,
    )
    .await
    .map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e })),
        )
    })?;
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

async fn get_ai_chat(
    State(state): State<Arc<AppState>>,
    AxumPath(scope): AxumPath<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    if !is_valid_chat_scope(&scope) {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "Invalid chat scope" })),
        ));
    }
    let inner = state.inner.lock().await;
    let messages = inner.ai_chats.get(&scope).cloned().unwrap_or_default();
    Ok(Json(
        json!({ "ok": true, "scope": scope, "messages": messages }),
    ))
}

async fn put_ai_chat(
    State(state): State<Arc<AppState>>,
    AxumPath(scope): AxumPath<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    if !is_valid_chat_scope(&scope) {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "Invalid chat scope" })),
        ));
    }
    let mut turns: Vec<AiChatTurn> = body
        .get("messages")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    if turns.len() > MAX_CHAT_TURNS_PER_SCOPE {
        let drop_n = turns.len() - MAX_CHAT_TURNS_PER_SCOPE;
        turns.drain(..drop_n);
    }
    let mut inner = state.inner.lock().await;
    if turns.is_empty() {
        inner.ai_chats.remove(&scope);
    } else {
        if !inner.ai_chats.contains_key(&scope) && inner.ai_chats.len() >= MAX_CHAT_SCOPES {
            if let Some(oldest_key) = inner
                .ai_chats
                .iter()
                .min_by_key(|(_, v)| v.last().map(|t| t.ts).unwrap_or(0))
                .map(|(k, _)| k.clone())
            {
                inner.ai_chats.remove(&oldest_key);
            }
        }
        inner.ai_chats.insert(scope.clone(), turns.clone());
    }
    persist_ai_chats(state.chats_path.as_deref(), &inner.ai_chats);
    Ok(Json(
        json!({ "ok": true, "scope": scope, "count": turns.len() }),
    ))
}

async fn delete_ai_chat(
    State(state): State<Arc<AppState>>,
    AxumPath(scope): AxumPath<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    if !is_valid_chat_scope(&scope) {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "Invalid chat scope" })),
        ));
    }
    let mut inner = state.inner.lock().await;
    inner.ai_chats.remove(&scope);
    persist_ai_chats(state.chats_path.as_deref(), &inner.ai_chats);
    Ok(Json(json!({ "ok": true, "scope": scope })))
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
        .route("/discord/ai-providers", get(get_ai_providers))
        .route("/discord/ai-config", get(get_ai_config).put(put_ai_config))
        .route("/discord/ai-run", post(post_ai_run))
        .route("/discord/scan-guilds", post(post_scan_guilds))
        .route("/discord/ai-tasks", get(get_ai_tasks).post(post_ai_task))
        .route(
            "/discord/ai-tasks/{id}",
            get(get_ai_task).delete(cancel_ai_task),
        )
        .route("/discord/ai-tasks/{id}/cancel", post(cancel_ai_task))
        .route("/discord/ai-tasks/{id}/result", post(post_ai_task_result))
        .route(
            "/discord/ai-chats/{scope}",
            get(get_ai_chat).put(put_ai_chat).delete(delete_ai_chat),
        )
        .route("/discord/message-note", post(post_message_note))
        .route("/discord/message-note/{mid}", delete(delete_message_note))
        .route("/discord/{*rest}", any(discord_fallback))
        .route("/audio/devices", get(audio_devices_handler))
        .route("/audio/record", post(audio_record_handler))
        .route(
            "/audio/virtual-mic",
            get(virtual_mic_status).delete(virtual_mic_stop),
        )
        .route("/audio/virtual-mic/create", post(virtual_mic_create))
        .route("/video/devices", get(video_devices_handler))
        .route("/video/screenshot", post(screenshot_handler))
        .layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            auth_middleware,
        ))
        .layer(middleware::from_fn(security_headers_middleware))
        .layer(DefaultBodyLimit::max(MAX_REQUEST_BODY_BYTES))
        .with_state(state)
}

pub async fn run_bridge() -> Result<(), Box<dyn std::error::Error>> {
    let token = ensure_token();
    let port = bridge_port();
    let digests_path = config_dir().join("channel_digests.json");
    let chats_path = config_dir().join("ai_chats.json");
    let state = AppState::new_with_persistence(token, Some(digests_path), Some(chats_path));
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
        let health = client
            .get(format!("http://{addr}/health"))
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

        let unauth = client
            .get(format!("http://{addr}/schema"))
            .send()
            .await
            .unwrap();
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

    #[tokio::test]
    async fn request_body_limit_rejects_oversized_events() {
        let token = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let app = build_router(AppState::new(token.to_owned()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let body =
            serde_json::json!({ "event": "TEST", "data": "x".repeat(MAX_REQUEST_BODY_BYTES) });
        let response = reqwest::Client::new()
            .post(format!("http://{addr}/discord/events"))
            .header("Authorization", format!("Bearer {token}"))
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
        srv.abort();
    }

    #[tokio::test]
    async fn rpc_queue_has_a_hard_bound() {
        let state = AppState::new("token".to_owned());
        let mut pending = Vec::with_capacity(MAX_RPC_QUEUE);
        for _ in 0..MAX_RPC_QUEUE {
            let state = Arc::clone(&state);
            pending.push(tokio::spawn(async move {
                state.call_rpc("GET", "/test", None, 60_000).await
            }));
        }
        while state.inner.lock().await.rpc_queue.len() < MAX_RPC_QUEUE {
            tokio::task::yield_now().await;
        }
        let err = state
            .call_rpc("GET", "/overflow", None, 1)
            .await
            .unwrap_err();
        assert_eq!(err.0, StatusCode::TOO_MANY_REQUESTS);
        for task in pending {
            task.abort();
        }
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
        let persist =
            std::env::temp_dir().join(format!("discord-mcp-digests-{}.json", Uuid::new_v4()));
        let state = AppState::new_with_persistence(token.clone(), Some(persist.clone()), None);
        let app = build_router(Arc::clone(&state));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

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

        let client = reqwest::Client::new();
        let dup_resp = client
            .post(format!("http://{addr}/discord/ai-tasks"))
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
            .post(format!("http://{addr}/discord/ai-tasks/{seeded_id}/cancel"))
            .header("Authorization", format!("Bearer {token}"))
            .send()
            .await
            .unwrap();
        assert_eq!(cancel_resp.status(), StatusCode::OK);
        let cancel_json: Value = cancel_resp.json().await.unwrap();
        assert_eq!(cancel_json["task"]["status"], "cancelled");

        // Verify persisted recovery marks interrupted running tasks as error on restart.
        {
            let mut inner = state.inner.lock().await;
            inner.ai_tasks[0].status = "running".into();
            persist_channel_digests(Some(&persist), &inner.ai_tasks);
        }
        let recovered = load_persisted_digests(&persist);
        assert_eq!(recovered.len(), 1);
        assert_eq!(recovered[0].status, "error");
        let _ = std::fs::remove_file(&persist);
        srv.abort();
    }
}
