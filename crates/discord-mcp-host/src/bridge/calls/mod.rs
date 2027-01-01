//! One private voice call at a time, from the account and to the people the
//! environment names. The bridge checks both, follows the call through
//! Discord's own events and hangs up when it ends, runs out of time or the
//! bridge stops.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::Json;
use serde_json::{json, Value};
use tokio::task::AbortHandle;

use crate::platform::{config_dir, is_snowflake, validate_path_inside};
use crate::speech::{speak, Spoken};

use super::media::run_cmd;
use super::now_ms;
use super::state::{AppState, BridgeInner};

/// How long Discord has to report the ringing after it took the call.
const OPENING_LIMIT: Duration = Duration::from_secs(15);
/// How long the recipient has to show up in the call once it stops ringing
/// them. Answering stops the ringing too.
const JOIN_GRACE: Duration = Duration::from_millis(1500);
/// How long hanging up may keep someone waiting. The account goes on leaving
/// after that.
const HANG_UP_LIMIT: Duration = Duration::from_secs(4);
/// How long a plugin that is back has to report what happened meanwhile.
const CATCH_UP: Duration = Duration::from_secs(1);
const TICK: Duration = Duration::from_millis(250);
const RPC_TIMEOUT_MS: u64 = 20_000;
/// What Discord still has to send when a message was played to its end.
const TAIL: Duration = Duration::from_millis(300);
const MAX_SPEECH_CHARS: usize = 2000;

type Refusal = (StatusCode, Json<Value>);

fn refuse(status: StatusCode, error: impl Into<String>) -> Refusal {
    (status, Json(json!({ "ok": false, "error": error.into() })))
}

/// Who may call whom, and for how long.
pub(super) struct CallPolicy {
    /// The only account that places calls.
    pub(super) account: Option<String>,
    pub(super) recipients: Vec<String>,
    /// The pause after a call before the next one.
    pub(super) cooldown: Duration,
    pub(super) max_duration: Duration,
    /// The only folder files are played from.
    pub(super) audio_dir: PathBuf,
    /// The sink behind the microphone Discord records.
    pub(super) sink: String,
    /// A program that reads text on stdin and writes a WAV to its argument.
    pub(super) speech_command: Option<String>,
    pub(super) pactl: String,
    pub(super) paplay: String,
}

impl Default for CallPolicy {
    fn default() -> Self {
        Self {
            account: None,
            recipients: Vec::new(),
            cooldown: Duration::from_secs(60),
            max_duration: Duration::from_secs(600),
            audio_dir: config_dir().join("call-audio"),
            sink: "discord_mcp_mic".into(),
            speech_command: None,
            pactl: "pactl".into(),
            paplay: "paplay".into(),
        }
    }
}

impl CallPolicy {
    /// The policy in the environment. One it cannot read turns calls off.
    pub(super) fn from_env() -> Self {
        Self::read(|name| std::env::var(name).ok()).unwrap_or_else(|error| {
            eprintln!("DM calls are off: {error}");
            Self::default()
        })
    }

    fn read(var: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let text = |name: &str| {
            var(name)
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        };
        let id = |name: &str, value: &str| {
            is_snowflake(value)
                .then(|| value.to_owned())
                .ok_or(format!("{name} must hold Discord user IDs"))
        };
        let seconds = |name: &str, default: Duration, min: u64| match text(name) {
            None => Ok(default),
            Some(value) => value
                .parse()
                .ok()
                .filter(|seconds| (min..=3600).contains(seconds))
                .map(Duration::from_secs)
                .ok_or(format!("{name} must be {min} to 3600 seconds")),
        };
        let default = Self::default();
        let account = "DISCORD_MCP_CALL_ACCOUNT";
        let recipients = "DISCORD_MCP_CALL_RECIPIENTS";
        Ok(Self {
            account: text(account).map(|value| id(account, &value)).transpose()?,
            recipients: text(recipients)
                .unwrap_or_default()
                .split(',')
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(|value| id(recipients, value))
                .collect::<Result<_, _>>()?,
            cooldown: seconds("DISCORD_MCP_CALL_COOLDOWN_SECONDS", default.cooldown, 0)?,
            max_duration: seconds("DISCORD_MCP_CALL_MAX_SECONDS", default.max_duration, 1)?,
            audio_dir: text("DISCORD_MCP_CALL_AUDIO_DIR").map_or(default.audio_dir, PathBuf::from),
            sink: text("DISCORD_MCP_CALL_SINK").unwrap_or(default.sink),
            speech_command: text("DISCORD_MCP_CALL_SPEECH_COMMAND"),
            ..default
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CallState {
    Opening,
    Ringing,
    Connected,
    Ended,
    Declined,
    NoAnswer,
    Failed,
}

impl CallState {
    const fn name(self) -> &'static str {
        match self {
            Self::Opening => "opening",
            Self::Ringing => "ringing",
            Self::Connected => "connected",
            Self::Ended => "ended",
            Self::Declined => "declined",
            Self::NoAnswer => "no_answer",
            Self::Failed => "failed",
        }
    }

    const fn is_final(self) -> bool {
        !matches!(self, Self::Opening | Self::Ringing | Self::Connected)
    }
}

pub(super) struct Call {
    account_id: String,
    recipient_id: String,
    channel_id: Option<String>,
    state: CallState,
    reason: Option<String>,
    participants: BTreeSet<String>,
    ring_timeout: Duration,
    /// When Discord was asked to call, None while nobody can have been rung.
    dialed: Option<Instant>,
    ringing: Option<Instant>,
    /// When it stopped ringing the recipient.
    silent: Option<Instant>,
    connected: Option<Instant>,
    started_at: u64,
    connected_at: Option<u64>,
    ended_at: Option<u64>,
    /// Whether the account is in another voice channel, which is not ours to
    /// leave.
    moved: bool,
    playback: Option<AbortHandle>,
    playback_error: Option<String>,
    /// What to play as soon as the recipient is there.
    message: Option<Sound>,
    /// Whether the call is over once that was played.
    hang_up_after: bool,
    /// Whether someone is hanging up already.
    released: bool,
    /// Whether that is done, so another call may start.
    clear: bool,
    /// Whether that took too long for whoever asked.
    unconfirmed: bool,
}

impl Call {
    fn new(account_id: String, recipient_id: String, ring_timeout: Duration) -> Self {
        Self {
            account_id,
            recipient_id,
            channel_id: None,
            state: CallState::Opening,
            reason: None,
            participants: BTreeSet::new(),
            ring_timeout,
            dialed: None,
            ringing: None,
            silent: None,
            connected: None,
            started_at: now_ms(),
            connected_at: None,
            ended_at: None,
            moved: false,
            playback: None,
            playback_error: None,
            message: None,
            hang_up_after: false,
            released: false,
            clear: false,
            unconfirmed: false,
        }
    }

    fn end(&mut self, state: CallState, reason: impl Into<String>) {
        if !self.state.is_final() {
            self.state = state;
            self.reason = Some(reason.into());
            self.ended_at = Some(now_ms());
        }
    }

    fn playing(&self) -> bool {
        self.playback
            .as_ref()
            .is_some_and(|play| !play.is_finished())
    }

    fn report(&self) -> Value {
        let duration = self.connected_at.map(|connected| {
            let end = self.ended_at.unwrap_or_else(now_ms);
            end.saturating_sub(connected) / 1000
        });
        let reason = self.reason.as_ref().map(|reason| {
            if self.unconfirmed && !self.clear {
                format!("{reason}, and Discord has not confirmed that the account left the call")
            } else {
                reason.clone()
            }
        });
        json!({
            "ok": true,
            "state": self.state.name(),
            "reason": reason,
            "channel_id": self.channel_id,
            "recipient_id": self.recipient_id,
            "participants": self.participants,
            "started_at": self.started_at,
            "connected_at": self.connected_at,
            "ended_at": self.ended_at,
            "duration_seconds": duration,
            "playing": self.playing(),
            "playback_error": self.playback_error,
        })
    }
}

/// Moves the call on by one of Discord's gateway events. Only the recipient
/// seen in the DM's voice makes it connected.
pub(super) fn observe(call: &mut Call, event: &str, data: &Value, now: Instant) {
    if call.dialed.is_none() {
        return;
    }
    let here = data["channel_id"].as_str() == call.channel_id.as_deref();
    // This counts after the call too, for as long as the account has to leave.
    if event == "VOICE_STATE_UPDATE" && data["user_id"] == *call.account_id {
        call.moved = !here && data["channel_id"].is_string();
    }
    if call.state.is_final() {
        return;
    }
    match event {
        "CALL_CREATE" | "CALL_UPDATE" if here => {
            let Some(ringing) = data["ringing"].as_array() else {
                return;
            };
            if ringing.iter().any(|id| *id == *call.recipient_id) {
                call.silent = None;
                if call.state == CallState::Opening {
                    call.state = CallState::Ringing;
                    call.ringing = Some(now);
                }
            } else if call.state == CallState::Ringing {
                call.silent.get_or_insert(now);
            }
        }
        "CALL_DELETE" if here && call.state != CallState::Opening => {
            call.end(CallState::Ended, "Discord closed the call");
        }
        "VOICE_STATE_UPDATE" => {
            let Some(user) = data["user_id"].as_str() else {
                return;
            };
            let was_here = if here {
                !call.participants.insert(user.to_owned())
            } else {
                call.participants.remove(user)
            };
            if here && user == call.recipient_id && call.state != CallState::Connected {
                call.state = CallState::Connected;
                call.connected = Some(now);
                call.connected_at = Some(now_ms());
            } else if !here && was_here && user == call.recipient_id {
                call.end(CallState::Ended, "the recipient left the call");
            } else if !here && was_here && user == call.account_id {
                call.end(CallState::Ended, "the account left the call");
            }
        }
        _ => {}
    }
}

/// How the call ends at `now` when nothing else ends it first.
fn overdue(call: &Call, max: Duration, now: Instant) -> Option<(CallState, &'static str)> {
    let past = |since: Option<Instant>, limit: Duration| {
        since.is_some_and(|since| now.saturating_duration_since(since) >= limit)
    };
    match call.state {
        CallState::Opening if past(call.dialed, OPENING_LIMIT) => {
            Some((CallState::Failed, "Discord never reported the call ringing"))
        }
        CallState::Ringing if past(call.silent, JOIN_GRACE) => {
            Some((CallState::Declined, "it stopped ringing and nobody joined"))
        }
        CallState::Ringing if past(call.ringing, call.ring_timeout) => {
            Some((CallState::NoAnswer, "nobody answered in time"))
        }
        CallState::Connected if past(call.connected, max) => {
            Some((CallState::Ended, "the maximum duration passed"))
        }
        _ => None,
    }
}

/// [`observe`] for the call in `inner`, if there is one.
pub(super) fn note_event(inner: &mut BridgeInner, event: &str, data: Option<&Value>) {
    if let (Some(call), Some(data)) = (inner.call.as_mut(), data) {
        observe(call, event, data, Instant::now());
    }
}

/// Asks the plugin, and takes `ok: false` or an HTTP error for one.
async fn ask(
    state: &Arc<AppState>,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> Result<Value, String> {
    let answer = state
        .call_rpc(method, path, body, RPC_TIMEOUT_MS)
        .await
        .map_err(|(_, error)| error["error"].as_str().unwrap_or("no answer").to_owned())?;
    if answer["ok"] == false {
        return Err(answer["error"].as_str().unwrap_or("it failed").to_owned());
    }
    if let Some(status) = answer["status"].as_u64().filter(|status| *status >= 400) {
        return Err(format!("Discord HTTP {status}"));
    }
    Ok(answer)
}

pub(super) async fn start_call(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, Refusal> {
    let bad = |error: &str| refuse(StatusCode::BAD_REQUEST, error);
    if body["confirm"] != true {
        return Err(bad("This rings a real person and requires confirm=true"));
    }
    let recipient = body["recipient_id"]
        .as_str()
        .filter(|id| is_snowflake(id))
        .ok_or_else(|| bad("recipient_id must be a Discord user ID"))?;
    let ring_timeout = match &body["ring_timeout_seconds"] {
        Value::Null => 30,
        value => value
            .as_u64()
            .filter(|seconds| (5..=60).contains(seconds))
            .ok_or_else(|| bad("ring_timeout_seconds must be an integer from 5 to 60"))?,
    };
    let message = ["file", "text"].iter().any(|key| !body[key].is_null());
    let hang_up_after = match &body["hang_up_after"] {
        Value::Null => false,
        value => value
            .as_bool()
            .filter(|after| message || !after)
            .ok_or_else(|| bad("hang_up_after must be true or false, and needs file or text"))?,
    };
    {
        let mut inner = state.inner.lock().await;
        let policy = &inner.call_policy;
        let Some(account) = policy.account.clone() else {
            return Err(refuse(
                StatusCode::FORBIDDEN,
                "DM calls are off. Set DISCORD_MCP_CALL_ACCOUNT to the account that may call",
            ));
        };
        if !policy.recipients.iter().any(|id| id == recipient) {
            return Err(refuse(
                StatusCode::FORBIDDEN,
                "recipient_id is not an allowed recipient in DISCORD_MCP_CALL_RECIPIENTS",
            ));
        }
        if let Some(call) = inner.call.as_ref().filter(|call| !call.clear) {
            let error = if call.released {
                "The account has not left the last call yet"
            } else {
                "A call is already running"
            };
            return Err(refuse(StatusCode::CONFLICT, error));
        }
        let paused = inner.last_call_end.map_or(Duration::ZERO, |end| {
            policy.cooldown.saturating_sub(end.elapsed())
        });
        if !paused.is_zero() {
            return Err(refuse(
                StatusCode::TOO_MANY_REQUESTS,
                format!(
                    "The next call may start in {} seconds",
                    paused.as_secs() + 1
                ),
            ));
        }
        let mut call = Call::new(
            account,
            recipient.to_owned(),
            Duration::from_secs(ring_timeout),
        );
        call.hang_up_after = hang_up_after;
        inner.call = Some(call);
    }
    // In a task of its own, so a caller that hangs up the request cannot
    // leave a ringing call without anyone to end it.
    tokio::spawn(async move {
        let called = async {
            if message {
                let sound = sound(&state, &body).await?;
                let mut inner = state.inner.lock().await;
                inner.call.as_mut().expect("the caller reserved it").message = Some(sound);
            }
            dial(&state).await
        };
        if let Err((status, error)) = called.await {
            release(&state, CallState::Failed, &error).await;
            return Err(refuse(status, format!("Nobody was called: {error}")));
        }
        tokio::spawn(supervise(Arc::clone(&state)));
        let inner = state.inner.lock().await;
        Ok(Json(inner.call.as_ref().map_or(Value::Null, Call::report)))
    })
    .await
    .unwrap_or_else(|error| Err(refuse(StatusCode::INTERNAL_SERVER_ERROR, error.to_string())))
}

/// Opens the DM and has the client call it.
async fn dial(state: &Arc<AppState>) -> Result<(), (StatusCode, String)> {
    let bad_gateway = |error: String| (StatusCode::BAD_GATEWAY, error);
    let (account, recipient) = {
        let inner = state.inner.lock().await;
        let call = inner.call.as_ref().expect("the caller reserved it");
        (call.account_id.clone(), call.recipient_id.clone())
    };
    let host = ask(state, "HOST_INFO", "", None)
        .await
        .map_err(bad_gateway)?;
    if host["current_user"].as_str() != Some(&account) {
        return Err((
            StatusCode::CONFLICT,
            "the account in front is not DISCORD_MCP_CALL_ACCOUNT".into(),
        ));
    }
    let body = json!({ "recipient_id": recipient });
    let answer = ask(state, "POST", "/users/@me/channels", Some(body))
        .await
        .map_err(bad_gateway)?;
    let dm: Value =
        serde_json::from_str(answer["body"].as_str().unwrap_or_default()).unwrap_or_default();
    let only = dm["recipients"]
        .as_array()
        .is_some_and(|people| matches!(people.as_slice(), [one] if one["id"] == *recipient));
    let channel = dm["id"].as_str().filter(|id| is_snowflake(id));
    let Some(channel) = channel.filter(|_| dm["type"] == 1 && only) else {
        return Err(bad_gateway(
            "Discord did not return a one-to-one DM with the recipient".into(),
        ));
    };
    {
        let mut inner = state.inner.lock().await;
        let call = inner.call.as_mut().expect("the caller reserved it");
        if call.released {
            return Err((StatusCode::CONFLICT, "the call was ended first".into()));
        }
        call.channel_id = Some(channel.to_owned());
        call.dialed = Some(Instant::now());
    }
    // The plugin checks the account again right before it calls.
    let body = json!({ "channel_id": channel, "account_id": account });
    let answer = state
        .call_rpc("START_CALL", "", Some(body), RPC_TIMEOUT_MS)
        .await;
    match answer {
        Ok(answer) if answer["ok"] == true => Ok(()),
        Ok(answer) => {
            // A refusal means the client called nobody.
            if let Some(call) = state.inner.lock().await.call.as_mut() {
                call.dialed = None;
            }
            let error = answer["error"].as_str().unwrap_or("the client refused");
            Err(bad_gateway(
                if error.starts_with("Unsupported RPC method") {
                    "the Discord MCP plugin has no call support, update it and Sunbird".into()
                } else {
                    error.to_owned()
                },
            ))
        }
        // It may still have called, so this one is hung up.
        Err((_, error)) => Err(bad_gateway(
            error["error"].as_str().unwrap_or("no answer").to_owned(),
        )),
    }
}

/// Hangs up once the call is over, by an event or by time.
async fn supervise(state: Arc<AppState>) {
    loop {
        let ended = {
            let mut inner = state.inner.lock().await;
            say_message(&state, &mut inner);
            let Some(call) = inner.call.as_ref().filter(|call| !call.released) else {
                return;
            };
            if call.state.is_final() {
                Some((call.state, String::new()))
            } else if !inner.plugin_connected() {
                let error = "Discord or its plugin stopped answering";
                Some((CallState::Failed, error.into()))
            } else if let Some(played) = message_played(call) {
                Some(played)
            } else {
                overdue(call, inner.call_policy.max_duration, Instant::now())
                    .map(|(end, reason)| (end, reason.to_owned()))
            }
        };
        if let Some((end, reason)) = ended {
            release(&state, end, &reason).await;
            return;
        }
        tokio::time::sleep(TICK).await;
    }
}

/// Ends the call unless it is over, stops its audio, and waits a while for the
/// account to leave. Does nothing the second time.
async fn release(state: &Arc<AppState>, end: CallState, reason: &str) {
    {
        let mut inner = state.inner.lock().await;
        let Some(call) = inner.call.as_mut().filter(|call| !call.released) else {
            return;
        };
        call.released = true;
        call.end(end, reason);
        call.participants.clear();
        call.message = None;
        if let Some(playback) = call.playback.take() {
            playback.abort();
        }
        if call.dialed.is_none() {
            call.clear = true;
            return;
        }
    }
    let leaving = tokio::spawn(leave(Arc::clone(state)));
    if tokio::time::timeout(HANG_UP_LIMIT, leaving).await.is_err() {
        if let Some(call) = state.inner.lock().await.call.as_mut() {
            call.unconfirmed = true;
        }
    }
}

/// Stops the ringing and the account's voice, once the plugin is there to do
/// it, and lets another call start.
async fn leave(state: Arc<AppState>) {
    let (channel, recipient) = {
        let inner = state.inner.lock().await;
        let call = inner.call.as_ref().expect("a released call");
        (
            call.channel_id.clone().unwrap_or_default(),
            call.recipient_id.clone(),
        )
    };
    wait_for_plugin(&state).await;
    let path = format!("/channels/{channel}/call/stop-ringing");
    let body = json!({ "recipients": [recipient] });
    let _ = ask(&state, "POST", &path, Some(body)).await;
    let mut failure = None;
    let mut tries = 0;
    while tries < 3 {
        wait_for_plugin(&state).await;
        let moved = {
            let inner = state.inner.lock().await;
            inner.call.as_ref().is_some_and(|call| call.moved)
        };
        if moved {
            failure = None;
            break;
        }
        let leave = Some(json!({ "action": "leave" }));
        failure = ask(&state, "VOICE_ACTION", "", leave).await.err();
        if failure.is_none() {
            break;
        }
        // A plugin that went away was no try.
        if state.inner.lock().await.plugin_connected() {
            tries += 1;
        }
        tokio::time::sleep(TICK).await;
    }
    let mut inner = state.inner.lock().await;
    inner.last_call_end = Some(Instant::now());
    if let Some(call) = inner.call.as_mut() {
        call.clear = true;
        if let Some(error) = failure {
            call.reason = Some(format!(
                "{}, and the account could not leave voice: {error}",
                call.reason.as_deref().unwrap_or_default()
            ));
        }
    }
}

/// Returns at once while the plugin is connected.
async fn wait_for_plugin(state: &Arc<AppState>) {
    let connected = || async { state.inner.lock().await.plugin_connected() };
    if connected().await {
        return;
    }
    while !connected().await {
        tokio::time::sleep(TICK).await;
    }
    tokio::time::sleep(CATCH_UP).await;
}

/// Ends a running call while the plugin can still be reached, or lets whoever
/// is ending it finish.
pub(super) async fn hang_up_for_shutdown(state: &Arc<AppState>) {
    let end = async {
        release(state, CallState::Ended, "the bridge stopped").await;
        let busy = || async {
            let inner = state.inner.lock().await;
            inner.call.as_ref().is_some_and(|call| !call.clear)
        };
        while busy().await {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(5), end).await;
}

pub(super) async fn call_status(
    State(state): State<Arc<AppState>>,
    AxumPath(channel): AxumPath<String>,
) -> Json<Value> {
    let inner = state.inner.lock().await;
    Json(
        inner
            .call
            .as_ref()
            .filter(|call| call.channel_id.as_deref() == Some(&channel))
            .map_or_else(
                || json!({ "ok": true, "state": "idle", "channel_id": channel, "participants": [] }),
                Call::report,
            ),
    )
}

pub(super) async fn end_call(
    State(state): State<Arc<AppState>>,
    AxumPath(channel): AxumPath<String>,
) -> Result<Json<Value>, Refusal> {
    let running = state
        .inner
        .lock()
        .await
        .call
        .as_ref()
        .is_some_and(|call| !call.released && call.channel_id.as_deref() == Some(&channel));
    if !running {
        return Err(refuse(
            StatusCode::CONFLICT,
            "No call is running in this channel",
        ));
    }
    let task = Arc::clone(&state);
    let _ = tokio::spawn(async move {
        release(&task, CallState::Ended, "it was ended on request").await;
    })
    .await;
    Ok(call_status(State(state), AxumPath(channel)).await)
}

/// Something to play, and the file to remove afterwards if it was spoken.
struct Sound {
    file: PathBuf,
    _spoken: Option<Spoken>,
}

/// The `file` or `text` in `body`, ready to play into a microphone that is
/// there.
async fn sound(state: &Arc<AppState>, body: &Value) -> Result<Sound, (StatusCode, String)> {
    let bad = |error: String| (StatusCode::BAD_REQUEST, error);
    if !cfg!(target_os = "linux") {
        return Err((
            StatusCode::NOT_IMPLEMENTED,
            "Playing into a call requires Linux PulseAudio or PipeWire".into(),
        ));
    }
    let (dir, sink, speech_command, pactl) = {
        let inner = state.inner.lock().await;
        let policy = &inner.call_policy;
        (
            policy.audio_dir.clone(),
            policy.sink.clone(),
            policy.speech_command.clone(),
            policy.pactl.clone(),
        )
    };
    let given = |key: &str| {
        body[key]
            .as_str()
            .map(str::trim)
            .filter(|text| !text.is_empty())
    };
    let check_sink = async {
        let sinks = run_cmd(&pactl, &["list", "short", "sinks"], 4000)
            .await
            .map_err(|error| (StatusCode::BAD_GATEWAY, error))?
            .0;
        if !sinks
            .lines()
            .any(|line| line.split('\t').nth(1) == Some(&sink))
        {
            return Err((
                StatusCode::CONFLICT,
                format!("The virtual microphone {sink} is missing"),
            ));
        }
        Ok(())
    };
    let sound = match (given("file"), given("text")) {
        (Some(file), None) => {
            // A name alone is one in the folder.
            let path = dir.join(file);
            let file = validate_path_inside(&[dir], &path.to_string_lossy()).map_err(bad)?;
            let known = file
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| matches!(extension, "wav" | "ogg" | "flac"));
            if !known || !file.is_file() {
                return Err(bad("file must be an existing wav, ogg or flac file".into()));
            }
            check_sink.await?;
            Sound {
                file,
                _spoken: None,
            }
        }
        (None, Some(text)) => {
            if text.chars().count() > MAX_SPEECH_CHARS {
                return Err(bad(format!(
                    "text takes up to {MAX_SPEECH_CHARS} characters"
                )));
            }
            let command = speech_command
                .ok_or_else(|| bad("text needs DISCORD_MCP_CALL_SPEECH_COMMAND".into()))?;
            check_sink.await?;
            let spoken = speak(&command, text, dir)
                .await
                .map_err(|error| (StatusCode::BAD_GATEWAY, error))?;
            Sound {
                file: spoken.0.clone(),
                _spoken: Some(spoken),
            }
        }
        _ => return Err(bad("Supply either file or text".into())),
    };
    Ok(sound)
}

/// Starts playing into the call in `inner`. `tail` is how long it still
/// counts as playing afterwards.
fn play(state: &Arc<AppState>, inner: &mut BridgeInner, sound: Sound, tail: Duration) {
    let policy = &inner.call_policy;
    let paplay = policy.paplay.clone();
    let device = format!("--device={}", policy.sink);
    let limit = u64::try_from(policy.max_duration.as_millis()).unwrap_or(u64::MAX);
    let Some(call) = inner.call.as_mut() else {
        return;
    };
    let task = tokio::spawn({
        let state = Arc::clone(state);
        async move {
            // All of it, so a spoken file stays until it was played.
            let sound = sound;
            let file = sound.file.to_string_lossy();
            // Otherwise PipeWire moves the sound to the default speakers when
            // the virtual microphone goes away.
            let pinned = "--property=node.dont-reconnect=true";
            let played = run_cmd(&paplay, &[&device, pinned, "--", &file], limit).await;
            if let Some(call) = state.inner.lock().await.call.as_mut() {
                call.playback_error = played.err();
            }
            tokio::time::sleep(tail).await;
        }
    });
    call.playback = Some(task.abort_handle());
    call.playback_error = None;
}

/// Plays the call's message once the recipient is there to hear it.
fn say_message(state: &Arc<AppState>, inner: &mut BridgeInner) {
    if ready_to_play(inner.call.as_ref()).is_err() {
        return;
    }
    if let Some(message) = inner.call.as_mut().and_then(|call| call.message.take()) {
        play(state, inner, message, TAIL);
    }
}

/// How a call that is only there for its message ends, once it was played.
fn message_played(call: &Call) -> Option<(CallState, String)> {
    let waiting = call.state != CallState::Connected || call.message.is_some() || call.playing();
    if !call.hang_up_after || waiting {
        return None;
    }
    Some(match &call.playback_error {
        None => (CallState::Ended, "the message was played".into()),
        Some(error) => (
            CallState::Failed,
            format!("the message could not be played: {error}"),
        ),
    })
}

pub(super) async fn play_to_call(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, Refusal> {
    if cfg!(target_os = "linux") {
        ready_to_play(state.inner.lock().await.call.as_ref())?;
    }
    let sound = sound(&state, &body)
        .await
        .map_err(|(status, error)| refuse(status, error))?;
    let mut inner = state.inner.lock().await;
    ready_to_play(inner.call.as_ref())?;
    play(&state, &mut inner, sound, Duration::ZERO);
    Ok(Json(inner.call.as_ref().map_or(Value::Null, Call::report)))
}

fn ready_to_play(call: Option<&Call>) -> Result<(), Refusal> {
    match call {
        Some(call) if call.state == CallState::Connected && !call.released => {
            if call.playing() {
                return Err(refuse(StatusCode::CONFLICT, "Audio is already playing"));
            }
            Ok(())
        }
        _ => Err(refuse(StatusCode::CONFLICT, "No call is connected")),
    }
}

#[cfg(test)]
mod tests;
