mod ai;
mod calls;
mod discord_proxy;
mod media;
mod security;
mod state;
mod transport;

use std::sync::Arc;

use axum::extract::{DefaultBodyLimit, State};
use axum::middleware;
use axum::routing::{any, delete, get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use tokio::sync::oneshot;

use crate::platform::{
    bridge_port, config_dir, ensure_token, platform_capabilities_async, BRIDGE_VERSION, HOST,
};

pub use state::AppState;

use ai::{
    cancel_ai_task, delete_ai_chat, get_ai_chat, get_ai_config, get_ai_providers, get_ai_task,
    get_ai_tasks, get_mcp_tools, post_ai_run, post_ai_task, post_ai_task_result, put_ai_chat,
    put_ai_config,
};
use calls::{call_status, end_call, play_to_call, start_call};
use discord_proxy::{discord_fallback, post_scan_guilds};
use media::{
    audio_devices_handler, audio_record_handler, pick_files_handler, screenshot_handler,
    video_devices_handler, virtual_mic_create, virtual_mic_status, virtual_mic_stop,
};
use security::{auth_middleware, security_headers_middleware};
use transport::{
    delete_message_note, get_events, get_outbox, get_rpc, get_voice_states, post_events,
    post_message_note, post_outbox, post_phoenix_client_action, post_rpc, post_rpc_result,
    stream_events,
};

#[cfg(test)]
use ai::{format_ai_note_markdown, register_running_task, validate_ai_text};
#[cfg(all(test, target_os = "linux"))]
use discord_proxy::{handle_discord_upload, upload_to_storage_and_post, StorageUpload};
#[cfg(test)]
use discord_proxy::{normalize_snippet_for_dedup, rpc_proxy, scan_guilds_with_deadline};
#[cfg(test)]
use media::finish_cmd_checked;
#[cfg(all(test, target_os = "linux"))]
use media::run_cmd;
#[cfg(all(test, target_os = "linux"))]
use media::{list_video_devices_in, pick_files_linux_with_timeout};
#[cfg(test)]
use security::{
    attachment_upload_url, has_valid_host_headers, is_loopback_host_header, is_loopback_origin,
    is_safe_discord_passthrough, is_safe_discord_request, pct_decode, pct_decode_query,
    validate_client_url_payload, validate_sql_payload,
};
#[cfg(test)]
use state::{
    is_valid_chat_scope, load_persisted_chats, load_persisted_digests, persist_snapshot,
    serialize_channel_digests, AiTaskRecord, BridgeInner, RpcRequestItem, MAX_PERSISTED_DIGESTS,
};
#[cfg(all(test, target_os = "linux"))]
use state::{MAX_CHAT_SCOPES, MAX_CHAT_TURNS_PER_SCOPE};
#[cfg(test)]
use transport::build_event_stream;

pub(super) const MAX_EVENTS: usize = 500;
pub(super) const MAX_VOICE_STATES: usize = 2000;
pub(super) const MAX_AI_TASKS: usize = 100;
pub(super) const MAX_OUTBOX: usize = 200;
pub(super) const MAX_RPC_QUEUE: usize = 200;
pub(super) const MAX_AI_CONCURRENCY: usize = 4;
pub(super) const MAX_UPLOAD_BYTES: u64 = 25 * 1024 * 1024;
const MAX_REQUEST_BODY_BYTES: usize = 1024 * 1024;
pub(super) const MAX_AI_TEXT_BYTES: usize = 512 * 1024;
pub(super) const MAX_CMD_OUTPUT_BYTES: usize = 1024 * 1024;

pub(super) fn now_ms() -> u64 {
    crate::platform::unix_now_ms()
}

async fn health_handler(State(state): State<Arc<AppState>>) -> Json<Value> {
    let sunbird_runtime = tokio::task::spawn_blocking(crate::platform::detect_sunbird_runtime)
        .await
        .unwrap_or_else(|_| crate::platform::SunbirdRuntimeInfo {
            variant: "unknown",
            path: None,
            capabilities: crate::platform::SunbirdRuntimeCapabilities::official(),
        });
    let inner = state.inner.lock().await;
    Json(json!({
        "ok": true,
        "bridgeVersion": BRIDGE_VERSION,
        "runtime": "rust",
        "uptimeSeconds": state.started_at.elapsed().as_secs(),
        "pluginConnected": inner.plugin_connected(),
        "sunbirdRuntime": sunbird_runtime,
        "queuedOutbox": inner.outbox.len(),
        "queuedRpc": inner.rpc_queue.len(),
        "eventsBuffered": inner.events.len(),
        "aiTasksBuffered": inner.ai_tasks.len(),
    }))
}

async fn capabilities_handler() -> Json<Value> {
    let (caps, sunbird_runtime) = tokio::join!(
        platform_capabilities_async(),
        tokio::task::spawn_blocking(crate::platform::detect_sunbird_runtime)
    );
    let sunbird_runtime = sunbird_runtime.unwrap_or_else(|_| crate::platform::SunbirdRuntimeInfo {
        variant: "unknown",
        path: None,
        capabilities: crate::platform::SunbirdRuntimeCapabilities::official(),
    });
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
        "sunbirdRuntime": sunbird_runtime,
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
        .route("/discord/mcp-tools", get(get_mcp_tools))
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
        .route("/discord/client/{action}", post(post_phoenix_client_action))
        .route("/discord/calls", post(start_call))
        .route(
            "/discord/calls/{channel}",
            get(call_status).delete(end_call),
        )
        .route("/discord/{*rest}", any(discord_fallback))
        .route("/audio/devices", get(audio_devices_handler))
        .route("/audio/record", post(audio_record_handler))
        .route(
            "/audio/virtual-mic",
            get(virtual_mic_status).delete(virtual_mic_stop),
        )
        .route("/audio/virtual-mic/create", post(virtual_mic_create))
        .route("/audio/play-to-call", post(play_to_call))
        .route("/video/devices", get(video_devices_handler))
        .route("/video/screenshot", post(screenshot_handler))
        .route("/files/pick", post(pick_files_handler))
        .layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            auth_middleware,
        ))
        .layer(middleware::from_fn(security_headers_middleware))
        .layer(DefaultBodyLimit::max(MAX_REQUEST_BODY_BYTES))
        .with_state(state)
}

pub async fn run_bridge() -> Result<(), Box<dyn std::error::Error>> {
    run_bridge_until(crate::platform::wait_shutdown_signal()).await
}

async fn run_bridge_until<F: std::future::Future<Output = ()> + Send + 'static>(
    shutdown_signal: F,
) -> Result<(), Box<dyn std::error::Error>> {
    let (tx, rx) = oneshot::channel();
    let signal_task = tokio::spawn(async move {
        shutdown_signal.await;
        let _ = tx.send(());
    });
    let res = serve_bridge(rx).await;
    signal_task.abort();
    res
}

async fn serve_bridge(shutdown: oneshot::Receiver<()>) -> Result<(), Box<dyn std::error::Error>> {
    let token = ensure_token();
    let port = bridge_port();
    let digests_path = config_dir().join("channel_digests.json");
    let chats_path = config_dir().join("ai_chats.json");
    let state = AppState::new_with_persistence(token, Some(digests_path), Some(chats_path));
    state.inner.lock().await.call_policy = calls::CallPolicy::from_env();
    let app = build_router(Arc::clone(&state));
    let listener = tokio::net::TcpListener::bind((HOST, port)).await?;
    println!("discord-mcp bridge v{BRIDGE_VERSION} (Rust) listening on http://{HOST}:{port}");
    let shutdown_state = Arc::clone(&state);
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            let _ = shutdown.await;
            calls::hang_up_for_shutdown(&shutdown_state).await;
            shutdown_state.trigger_shutdown().await;
        })
        .await
        .map_err(Into::into)
}

#[cfg(test)]
mod tests;
