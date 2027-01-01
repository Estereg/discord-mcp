use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::{broadcast, oneshot, watch, Mutex, Notify, Semaphore};
use uuid::Uuid;

use crate::platform::write_secret_file;

use super::calls::{Call, CallPolicy};
use super::media::run_cmd;

use super::{now_ms, MAX_AI_CONCURRENCY, MAX_RPC_QUEUE};

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct RpcRequestItem {
    pub(super) id: String,
    pub(super) method: String,
    pub(super) path: String,
    pub(super) body: Option<Value>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct AiTaskRecord {
    pub(super) id: String,
    #[serde(default)]
    pub(super) kind: String,
    pub(super) message_id: String,
    pub(super) channel_id: String,
    #[serde(default)]
    pub(super) channel_name: Option<String>,
    pub(super) guild_id: Option<String>,
    #[serde(default)]
    pub(super) guild_name: Option<String>,
    pub(super) author_id: Option<String>,
    #[serde(default)]
    pub(super) message_count: Option<usize>,
    #[serde(default)]
    pub(super) entities: Option<Value>,
    #[serde(default)]
    pub(super) original_content: String,
    #[serde(default)]
    pub(super) prompt: String,
    #[serde(default)]
    pub(super) label_suffix: String,
    pub(super) status: String,
    pub(super) provider: Option<String>,
    pub(super) result: Option<String>,
    pub(super) error: Option<String>,
    pub(super) created_at: u64,
    pub(super) updated_at: u64,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct AiChatTurn {
    pub(super) role: String,
    pub(super) content: String,
    #[serde(default)]
    pub(super) provider: Option<String>,
    #[serde(default)]
    pub(super) ts: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) entities: Option<Value>,
}

#[derive(Default)]
pub(super) struct BridgeInner {
    pub(super) outbox: VecDeque<Value>,
    pub(super) rpc_queue: VecDeque<RpcRequestItem>,
    pub(super) rpc_waiters: HashMap<String, oneshot::Sender<Value>>,
    pub(super) events: VecDeque<Value>,
    pub(super) voice_states: HashMap<String, Value>,
    pub(super) ai_tasks: VecDeque<AiTaskRecord>,
    pub(super) ai_abort_handles: HashMap<String, tokio::task::AbortHandle>,
    pub(super) ai_chats: HashMap<String, Vec<AiChatTurn>>,
    pub(super) plugin_last_poll: Option<Instant>,
    pub(super) virtual_mic_id: Option<String>,
    pub(super) call_policy: CallPolicy,
    pub(super) call: Option<Call>,
    pub(super) last_call_end: Option<Instant>,
}

/// The longest the plugin stays silent while it runs: it polls every 8 seconds.
const PLUGIN_SILENCE: Duration = Duration::from_secs(20);

impl BridgeInner {
    pub(super) fn plugin_connected(&self) -> bool {
        self.plugin_last_poll
            .is_some_and(|poll| poll.elapsed() < PLUGIN_SILENCE)
    }
}

pub struct AppState {
    pub(super) expected_auth: String,
    pub(super) started_at: Instant,
    pub(super) inner: Mutex<BridgeInner>,
    pub(super) outbox_notify: Notify,
    pub(super) rpc_notify: Notify,
    pub(super) events_tx: broadcast::Sender<String>,
    pub(super) shutdown_tx: watch::Sender<bool>,
    pub(super) persist_lock: Arc<Mutex<()>>,
    pub(super) ai_slots: Arc<Semaphore>,
    pub(super) digests_path: Option<PathBuf>,
    pub(super) chats_path: Option<PathBuf>,
}

pub(super) const MAX_PERSISTED_DIGESTS: usize = 30;
pub(super) const MAX_CHAT_SCOPES: usize = 40;
pub(super) const MAX_CHAT_TURNS_PER_SCOPE: usize = 40;

pub(super) fn load_persisted_chats(path: &std::path::Path) -> HashMap<String, Vec<AiChatTurn>> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return HashMap::new();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub(super) fn serialize_ai_chats(
    path: Option<&std::path::Path>,
    chats: &HashMap<String, Vec<AiChatTurn>>,
) -> Option<(PathBuf, String)> {
    let path = path?;
    let json = serde_json::to_string(chats).expect("AiChatTurn serialization is infallible");
    Some((path.to_path_buf(), json))
}

pub(super) fn is_valid_chat_scope(scope: &str) -> bool {
    !scope.is_empty()
        && scope.len() <= 64
        && scope
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'-' | b'_'))
}

pub(super) fn load_persisted_digests(path: &std::path::Path) -> Vec<AiTaskRecord> {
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
        let json = serde_json::to_string(&items).expect("AiTaskRecord serialization is infallible");
        write_secret_file(path, &json);
    }
    items
}

pub(super) fn serialize_channel_digests(
    path: Option<&std::path::Path>,
    tasks: &VecDeque<AiTaskRecord>,
) -> Option<(PathBuf, String)> {
    let path = path?;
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
    let json = serde_json::to_string(&digests).expect("AiTaskRecord serialization is infallible");
    Some((path.to_path_buf(), json))
}

pub(super) async fn persist_snapshot(
    persist_lock: &Arc<Mutex<()>>,
    snapshot: Option<(PathBuf, String)>,
) {
    let Some((path, json)) = snapshot else {
        return;
    };
    let _guard = persist_lock.lock().await;
    let _ = tokio::task::spawn_blocking(move || write_secret_file(&path, &json)).await;
}

pub(super) fn prune_closed_rpc_waiters(inner: &mut BridgeInner) {
    inner.rpc_waiters.retain(|_, tx| !tx.is_closed());
    inner
        .rpc_queue
        .retain(|item| inner.rpc_waiters.contains_key(&item.id));
}

impl AppState {
    #[cfg(test)]
    pub(super) fn new(token: String) -> Arc<Self> {
        Self::new_with_persistence(token, None, None)
    }

    pub(super) fn new_with_persistence(
        token: String,
        digests_path: Option<PathBuf>,
        chats_path: Option<PathBuf>,
    ) -> Arc<Self> {
        let (events_tx, _) = broadcast::channel(256);
        let (shutdown_tx, _) = watch::channel(false);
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
            expected_auth: format!("Bearer {token}"),
            started_at: Instant::now(),
            inner: Mutex::new(inner),
            outbox_notify: Notify::new(),
            rpc_notify: Notify::new(),
            events_tx,
            shutdown_tx,
            persist_lock: Arc::new(Mutex::new(())),
            ai_slots: Arc::new(Semaphore::new(MAX_AI_CONCURRENCY)),
            digests_path,
            chats_path,
        })
    }

    pub(super) async fn trigger_shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
        self.outbox_notify.notify_waiters();
        self.rpc_notify.notify_waiters();
        let (handles, mod_id) = {
            let mut inner = self.inner.lock().await;
            let handles: Vec<_> = inner.ai_abort_handles.drain().map(|(_, h)| h).collect();
            (handles, inner.virtual_mic_id.take())
        };
        for handle in handles {
            handle.abort();
        }
        if let Some(id) = mod_id {
            if id.bytes().all(|b| b.is_ascii_digit()) {
                let _ = run_cmd("pactl", &["unload-module", &id], 5000).await;
            }
        }
    }

    pub(super) async fn call_rpc(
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
            prune_closed_rpc_waiters(&mut inner);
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
