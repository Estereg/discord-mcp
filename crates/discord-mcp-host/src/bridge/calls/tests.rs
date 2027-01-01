use std::sync::Arc;
use std::time::{Duration, Instant};

use reqwest::Method;
use serde_json::{json, Value};

use super::super::{build_router, AppState};
use super::{observe, overdue, Call, CallPolicy, CallState};
use crate::platform::TestServer;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const AGENT: &str = "100000000000000001";
const FRIEND: &str = "100000000000000002";
const STRANGER: &str = "100000000000000003";
const DM: &str = "100000000000000009";

/// A bridge whose plugin answers as a client signed in to `AGENT`.
struct Fixture {
    state: Arc<AppState>,
    server: TestServer,
    plugin: tokio::task::JoinHandle<()>,
    asked: Asked,
}

type Asked = Arc<std::sync::Mutex<Vec<(String, String, Value)>>>;

/// Polls and answers until it is aborted.
fn plugin(
    state: Arc<AppState>,
    asked: Asked,
    front: &'static str,
    start_call: Value,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            let next = {
                let mut inner = state.inner.lock().await;
                inner.plugin_last_poll = Some(Instant::now());
                inner
                    .rpc_queue
                    .pop_front()
                    .and_then(|item| inner.rpc_waiters.remove(&item.id).map(|tx| (item, tx)))
            };
            let Some((item, tx)) = next else {
                tokio::time::sleep(Duration::from_millis(2)).await;
                continue;
            };
            let answer = match (item.method.as_str(), item.path.as_str()) {
                ("HOST_INFO", _) => json!({"ok": true, "current_user": front}),
                ("POST", "/users/@me/channels") => json!({
                    "status": 200,
                    "body": json!({"id": DM, "type": 1, "recipients": [{"id": FRIEND}]}).to_string(),
                }),
                ("START_CALL", _) => start_call.clone(),
                _ => json!({"ok": true, "status": 204, "body": ""}),
            };
            asked
                .lock()
                .unwrap()
                .push((item.method, item.path, item.body.unwrap_or(Value::Null)));
            let _ = tx.send(answer);
        }
    })
}

impl Fixture {
    async fn new(front: &'static str, start_call: Value) -> Self {
        let state = AppState::new(TOKEN.into());
        state.inner.lock().await.call_policy = CallPolicy {
            account: Some(AGENT.into()),
            recipients: vec![FRIEND.into()],
            cooldown: Duration::from_secs(60),
            ..CallPolicy::default()
        };
        let server = TestServer::spawn(build_router(Arc::clone(&state))).await;
        let asked = Asked::default();
        let plugin = plugin(Arc::clone(&state), Arc::clone(&asked), front, start_call);
        Self {
            state,
            server,
            plugin,
            asked,
        }
    }

    /// A call both sides are in.
    async fn connected() -> Self {
        let fixture = Self::ready().await;
        fixture.start(FRIEND).await;
        fixture.ring().await;
        fixture.voice(AGENT, Some(DM)).await;
        fixture.voice(FRIEND, Some(DM)).await;
        assert_eq!(fixture.status().await["state"], "connected");
        fixture
    }

    /// Stops the plugin, which polled for the last time `ago`.
    async fn lose_plugin(&self, ago: Duration) {
        self.plugin.abort();
        // A poll in progress ends first.
        tokio::time::sleep(Duration::from_millis(20)).await;
        self.state.inner.lock().await.plugin_last_poll = Instant::now().checked_sub(ago);
    }

    fn bring_plugin_back(&mut self) {
        let (state, asked) = (Arc::clone(&self.state), Arc::clone(&self.asked));
        self.plugin = plugin(state, asked, AGENT, json!({"ok": true}));
    }

    /// Waits until the last call no longer keeps another one from starting.
    async fn wait_until_clear(&self) {
        for _ in 0..100 {
            let inner = self.state.inner.lock().await;
            if inner.call.as_ref().is_some_and(|call| call.clear) {
                return;
            }
            drop(inner);
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the call was never cleared");
    }

    async fn ready() -> Self {
        Self::new(AGENT, json!({"ok": true})).await
    }

    async fn ask(&self, method: Method, path: &str, body: Option<Value>) -> (u16, Value) {
        let mut request = crate::platform::shared_local_http_client()
            .request(method, format!("{}{path}", self.server.base_url))
            .header("Authorization", format!("Bearer {TOKEN}"));
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        (
            response.status().as_u16(),
            response.json().await.unwrap_or(Value::Null),
        )
    }

    async fn start(&self, recipient: &str) -> (u16, Value) {
        let body = json!({"recipient_id": recipient, "confirm": true});
        self.ask(Method::POST, "/discord/calls", Some(body)).await
    }

    async fn event(&self, event: &str, data: Value) {
        let body = json!({"event": event, "data": data});
        let (status, _) = self.ask(Method::POST, "/discord/events", Some(body)).await;
        assert_eq!(status, 200);
    }

    async fn ring(&self) {
        let data = json!({"channel_id": DM, "ringing": [FRIEND]});
        self.event("CALL_UPDATE", data).await;
    }

    async fn voice(&self, user: &str, channel: Option<&str>) {
        let data = json!({"user_id": user, "channel_id": channel});
        self.event("VOICE_STATE_UPDATE", data).await;
    }

    async fn status(&self) -> Value {
        let path = format!("/discord/calls/{DM}");
        self.ask(Method::GET, &path, None).await.1
    }

    async fn wait_for(&self, state: &str) -> Value {
        for _ in 0..100 {
            let status = self.status().await;
            if status["state"] == state {
                return status;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("never {state}: {}", self.status().await);
    }

    fn asked(&self, method: &str, path: &str) -> usize {
        let asked = self.asked.lock().unwrap();
        asked
            .iter()
            .filter(|(m, p, _)| m == method && p == path)
            .count()
    }

    fn hung_up(&self) -> bool {
        self.asked("VOICE_ACTION", "") == 1
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.plugin.abort();
    }
}

#[tokio::test]
async fn refuses_before_asking_discord_anything() {
    let fixture = Fixture::ready().await;
    let (status, body) = fixture.start(STRANGER).await;
    assert_eq!(status, 403, "{body}");
    assert!(body["error"].as_str().unwrap().contains("allowed"));
    for body in [
        json!({"recipient_id": FRIEND}),
        json!({"recipient_id": FRIEND, "confirm": "true"}),
        json!({"recipient_id": "me", "confirm": true}),
        json!({"recipient_id": FRIEND, "confirm": true, "ring_timeout_seconds": 4}),
        json!({"recipient_id": FRIEND, "confirm": true, "ring_timeout_seconds": 61}),
        json!({"recipient_id": FRIEND, "confirm": true, "ring_timeout_seconds": "30"}),
    ] {
        let (status, answer) = fixture
            .ask(Method::POST, "/discord/calls", Some(body.clone()))
            .await;
        assert_eq!(status, 400, "{body} {answer}");
    }
    assert!(fixture.asked.lock().unwrap().is_empty());
}

#[tokio::test]
async fn calls_nobody_until_an_account_and_a_recipient_are_set() {
    let fixture = Fixture::ready().await;
    fixture.state.inner.lock().await.call_policy = CallPolicy::default();
    assert_eq!(fixture.start(FRIEND).await.0, 403);
    fixture.state.inner.lock().await.call_policy.recipients = vec![FRIEND.into()];
    assert_eq!(fixture.start(FRIEND).await.0, 403);
    assert!(fixture.asked.lock().unwrap().is_empty());
}

#[tokio::test]
async fn refuses_another_account_in_front() {
    let fixture = Fixture::new(STRANGER, json!({"ok": true})).await;
    let (status, body) = fixture.start(FRIEND).await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(fixture.asked("POST", "/users/@me/channels"), 0);
    assert_eq!(fixture.asked("START_CALL", ""), 0);
}

#[tokio::test]
async fn only_the_call_tool_reaches_start_call() {
    let fixture = Fixture::ready().await;
    let call = json!({"channel_id": DM, "account_id": AGENT});
    let (status, _) = fixture
        .ask(
            Method::POST,
            "/discord/client/START_CALL",
            Some(call.clone()),
        )
        .await;
    assert_eq!(status, 403);
    let rpc = json!({"method": "START_CALL", "path": "", "body": call});
    let (status, _) = fixture.ask(Method::POST, "/discord/rpc", Some(rpc)).await;
    assert_eq!(status, 403);
    assert!(fixture.asked.lock().unwrap().is_empty());
}

#[tokio::test]
async fn follows_an_answered_call_until_the_recipient_leaves() {
    let fixture = Fixture::ready().await;
    assert_eq!(fixture.status().await["state"], "idle");
    let (status, body) = fixture.start(FRIEND).await;
    assert_eq!(status, 200, "{body}");
    // The client took the action, which is no proof that anyone is there.
    assert_eq!(body["state"], "opening");
    assert_eq!(body["channel_id"], DM);
    let started = fixture.asked.lock().unwrap().clone();
    let call = started.iter().find(|(m, _, _)| m == "START_CALL").unwrap();
    assert_eq!(call.2, json!({"channel_id": DM, "account_id": AGENT}));

    fixture.voice(AGENT, Some(DM)).await;
    fixture
        .event("CALL_CREATE", json!({"channel_id": DM, "ringing": []}))
        .await;
    assert_eq!(fixture.status().await["state"], "opening");
    fixture.ring().await;
    let status = fixture.status().await;
    assert_eq!(status["state"], "ringing");
    assert_eq!(status["duration_seconds"], Value::Null);
    fixture.voice(STRANGER, Some(STRANGER)).await;
    assert_eq!(fixture.status().await["state"], "ringing");

    let (status, _) = fixture.start(FRIEND).await;
    assert_eq!(status, 409, "a second call at the same time");

    fixture.voice(FRIEND, Some(DM)).await;
    fixture
        .event("CALL_UPDATE", json!({"channel_id": DM, "ringing": []}))
        .await;
    let status = fixture.status().await;
    assert_eq!(status["state"], "connected");
    assert_eq!(status["participants"], json!([AGENT, FRIEND]));
    assert!(!fixture.hung_up());

    fixture.voice(FRIEND, None).await;
    assert_eq!(fixture.status().await["state"], "ended");
    for _ in 0..40 {
        if fixture.hung_up() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(fixture.hung_up());

    tokio::time::sleep(Duration::from_millis(50)).await;
    let (status, body) = fixture.start(FRIEND).await;
    assert_eq!(status, 429, "the pause between calls: {body}");
}

#[tokio::test]
async fn tells_a_declined_call() {
    let fixture = Fixture::ready().await;
    fixture.start(FRIEND).await;
    fixture.ring().await;
    fixture
        .event("CALL_UPDATE", json!({"channel_id": DM, "ringing": []}))
        .await;
    fixture.wait_for("declined").await;
    for _ in 0..40 {
        if fixture.hung_up() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(fixture.hung_up());
    assert_eq!(fixture.asked("START_CALL", ""), 1);
}

#[tokio::test]
async fn hangs_up_when_asked() {
    let fixture = Fixture::ready().await;
    fixture.start(FRIEND).await;
    fixture.ring().await;
    let other = format!("/discord/calls/{STRANGER}");
    assert_eq!(fixture.ask(Method::DELETE, &other, None).await.0, 409);
    let path = format!("/discord/calls/{DM}");
    fixture.voice(FRIEND, Some(DM)).await;
    assert_eq!(fixture.status().await["participants"], json!([FRIEND]));
    let (status, body) = fixture.ask(Method::DELETE, &path, None).await;
    assert_eq!((status, &body["state"]), (200, &json!("ended")), "{body}");
    assert_eq!(body["participants"], json!([]));
    assert_eq!(body["duration_seconds"], 0);
    let stop = format!("/channels/{DM}/call/stop-ringing");
    assert_eq!(fixture.asked("POST", &stop), 1);
    assert!(fixture.hung_up());
    assert_eq!(fixture.ask(Method::DELETE, &path, None).await.0, 409);
}

#[tokio::test]
async fn a_client_that_did_not_call_has_nothing_to_hang_up() {
    for error in ["DM 1 did not open", "Unsupported RPC method: START_CALL"] {
        let fixture = Fixture::new(AGENT, json!({"ok": false, "error": error})).await;
        let (status, body) = fixture.start(FRIEND).await;
        assert_eq!(status, 502, "{body}");
        assert_eq!(fixture.status().await["state"], "failed");
        assert!(!fixture.hung_up());
        // Nobody was called, so the pause does not apply.
        assert_eq!(fixture.start(FRIEND).await.0, 502);
    }
}

#[tokio::test]
async fn hangs_up_when_the_bridge_stops() {
    let fixture = Fixture::ready().await;
    fixture.start(FRIEND).await;
    fixture.ring().await;
    super::hang_up_for_shutdown(&fixture.state).await;
    assert!(fixture.hung_up());
}

#[tokio::test]
async fn stopping_waits_for_a_hang_up_in_progress() {
    let fixture = Fixture::ready().await;
    fixture.start(FRIEND).await;
    fixture.ring().await;
    let ending = super::release(&fixture.state, CallState::Ended, "asked");
    let stopping = async {
        // The other one goes first and has the client still to answer.
        tokio::task::yield_now().await;
        super::hang_up_for_shutdown(&fixture.state).await;
        assert!(fixture.hung_up());
    };
    tokio::join!(ending, stopping);
}

#[tokio::test]
async fn leaves_an_account_alone_that_moved_to_another_channel() {
    let fixture = Fixture::ready().await;
    fixture.start(FRIEND).await;
    fixture.ring().await;
    fixture.voice(AGENT, Some(DM)).await;
    fixture.voice(FRIEND, Some(DM)).await;
    fixture.voice(AGENT, Some(STRANGER)).await;
    fixture.wait_for("ended").await;
    super::hang_up_for_shutdown(&fixture.state).await;
    assert_eq!(fixture.asked("VOICE_ACTION", ""), 0);
}

#[tokio::test]
async fn a_call_ends_when_the_plugin_is_gone() {
    let mut fixture = Fixture::connected().await;
    fixture.lose_plugin(Duration::from_secs(21)).await;
    let health = fixture.ask(Method::GET, "/health", None).await.1;
    assert_eq!(health["pluginConnected"], false);
    let status = fixture.wait_for("failed").await;
    let reason = status["reason"].as_str().unwrap();
    assert!(reason.contains("plugin stopped answering"), "{reason}");
    assert!(!fixture.hung_up());

    // The account can still be in the call, so it leaves once it can.
    fixture.bring_plugin_back();
    fixture.wait_until_clear().await;
    assert!(fixture.hung_up());
    let reason = fixture.status().await["reason"].clone();
    assert!(!reason.as_str().unwrap().contains("confirmed"), "{reason}");
}

#[tokio::test]
async fn a_call_outlives_a_short_plugin_outage() {
    let mut fixture = Fixture::connected().await;
    fixture.lose_plugin(Duration::from_secs(15)).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(fixture.status().await["state"], "connected");
    fixture.bring_plugin_back();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(fixture.status().await["state"], "connected");
    assert_eq!(fixture.asked("VOICE_ACTION", ""), 0);
}

#[tokio::test]
async fn hanging_up_without_the_plugin_is_quick_and_says_so() {
    // One that just went away, and one known to be gone.
    for ago in [Duration::ZERO, Duration::from_secs(21)] {
        let fixture = Fixture::connected().await;
        fixture.lose_plugin(ago).await;
        let asked = Instant::now();
        let path = format!("/discord/calls/{DM}");
        let (status, body) = fixture.ask(Method::DELETE, &path, None).await;
        assert!(asked.elapsed() < Duration::from_secs(5));
        assert_eq!((status, &body["state"]), (200, &json!("ended")), "{body}");
        let reason = body["reason"].as_str().unwrap();
        assert!(reason.contains("has not confirmed"), "{reason}");
        // The account may still be in there.
        let (status, body) = fixture.start(FRIEND).await;
        assert_eq!(status, 409, "{body}");
        assert!(body["error"].as_str().unwrap().contains("not left"));
    }
}

#[tokio::test]
async fn a_plugin_that_is_back_leaves_no_other_channel() {
    let mut fixture = Fixture::connected().await;
    fixture.lose_plugin(Duration::from_secs(21)).await;
    fixture.wait_for("failed").await;
    fixture.bring_plugin_back();
    // What happened meanwhile can arrive after the first poll.
    fixture.voice(AGENT, Some(STRANGER)).await;
    fixture.wait_until_clear().await;
    assert_eq!(fixture.asked("VOICE_ACTION", ""), 0);
}

#[tokio::test]
async fn plays_only_to_a_connected_call_and_from_the_call_folder() {
    let fixture = Fixture::ready().await;
    let dir = std::env::temp_dir().join(format!("call-audio-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(dir.join("calls")).unwrap();
    std::fs::write(dir.join("outside.wav"), b"RIFF").unwrap();
    std::fs::write(dir.join("calls/notes.txt"), b"text").unwrap();
    fixture.state.inner.lock().await.call_policy.audio_dir = dir.join("calls");
    let play = |body: Value| fixture.ask(Method::POST, "/audio/play-to-call", Some(body));

    let (status, _) = play(json!({"file": "x.wav"})).await;
    assert_eq!(status, if cfg!(target_os = "linux") { 409 } else { 501 });
    if cfg!(target_os = "linux") {
        fixture.start(FRIEND).await;
        fixture.ring().await;
        // Nobody would hear it yet.
        let (status, _) = play(json!({"file": "x.wav"})).await;
        assert_eq!(status, 409);
        fixture.voice(FRIEND, Some(DM)).await;
        let inside = |name: &str| dir.join("calls").join(name).display().to_string();
        for body in [
            json!({}),
            json!({"file": inside("a.wav"), "text": "both"}),
            json!({"file": dir.join("outside.wav").display().to_string()}),
            json!({"file": inside("../outside.wav")}),
            json!({"file": inside("notes.txt")}),
            json!({"file": inside("missing.wav")}),
            json!({"text": "  "}),
            json!({"file": "../outside.wav"}),
            // No speech command is set.
            json!({"text": "hello"}),
        ] {
            let (status, answer) = play(body.clone()).await;
            assert_eq!(status, 400, "{body} {answer}");
        }
        // A name alone is one in the folder: it gets as far as the devices.
        std::fs::write(dir.join("calls/hello.wav"), b"RIFF").unwrap();
        fixture.state.inner.lock().await.call_policy.sink = "no-such-sink".into();
        let (status, answer) = play(json!({"file": "hello.wav"})).await;
        assert!(matches!(status, 409 | 502), "{answer}");
        fixture
            .ask(Method::DELETE, &format!("/discord/calls/{DM}"), None)
            .await;
        let (status, _) = play(json!({"file": "x.wav"})).await;
        assert_eq!(status, 409);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// Stand-ins for the audio programs, which write down when they ran.
#[cfg(target_os = "linux")]
struct Programs(std::path::PathBuf);

#[cfg(target_os = "linux")]
impl Programs {
    async fn install(fixture: &Fixture, play: &str) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("call-message-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("log");
        let log = log.display();
        for (name, script) in [
            ("pactl", "printf '1\\tmic\\tx\\n'".to_owned()),
            (
                "speech",
                format!("echo \"speech $(cat)\" >> {log}; echo RIFF > \"$1\""),
            ),
            (
                "silent",
                format!("echo silent >> {log}; echo 'model missing' >&2; exit 3"),
            ),
            (
                "paplay",
                format!("for f; do :; done; echo \"play $(cat \"$f\")\" >> {log}; {play}"),
            ),
        ] {
            let path = dir.join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let programs = Self(dir);
        let mut inner = fixture.state.inner.lock().await;
        let policy = &mut inner.call_policy;
        policy.sink = "mic".into();
        policy.audio_dir = programs.0.join("audio");
        policy.pactl = programs.path("pactl");
        policy.paplay = programs.path("paplay");
        policy.speech_command = Some(programs.path("speech"));
        drop(inner);
        programs
    }

    fn path(&self, name: &str) -> String {
        self.0.join(name).display().to_string()
    }

    fn log(&self) -> Vec<String> {
        let log = std::fs::read_to_string(self.0.join("log")).unwrap_or_default();
        log.lines().map(str::to_owned).collect()
    }

    /// The audio files that are left.
    fn files(&self) -> usize {
        std::fs::read_dir(self.0.join("audio")).map_or(0, Iterator::count)
    }
}

#[cfg(target_os = "linux")]
impl Drop for Programs {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(target_os = "linux")]
impl Fixture {
    async fn start_with(&self, extra: Value) -> (u16, Value) {
        let mut body = json!({"recipient_id": FRIEND, "confirm": true});
        let extra = extra.as_object().unwrap().clone();
        body.as_object_mut().unwrap().extend(extra);
        self.ask(Method::POST, "/discord/calls", Some(body)).await
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn calls_nobody_with_a_message_it_cannot_play() {
    let fixture = Fixture::ready().await;
    let programs = Programs::install(&fixture, "").await;
    std::fs::write(programs.0.join("outside.wav"), b"RIFF").unwrap();
    for extra in [
        json!({"text": "hi", "file": "a.wav"}),
        json!({"text": 7}),
        json!({"text": " "}),
        json!({"text": "x".repeat(2001)}),
        json!({"file": "missing.wav"}),
        json!({"file": "../outside.wav"}),
        json!({"hang_up_after": true}),
        json!({"text": "hi", "hang_up_after": "yes"}),
    ] {
        let (status, body) = fixture.start_with(extra.clone()).await;
        assert_eq!(status, 400, "{extra} {body}");
    }
    // The speech command fails, and then the microphone is missing.
    let silent = programs.path("silent");
    fixture.state.inner.lock().await.call_policy.speech_command = Some(silent);
    let (status, body) = fixture.start_with(json!({"text": "hi"})).await;
    assert_eq!(status, 502, "{body}");
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .contains("Nobody was called")
            && body["error"].as_str().unwrap().contains("model missing"),
        "{body}"
    );
    let speech = programs.path("speech");
    let mut inner = fixture.state.inner.lock().await;
    inner.call_policy.speech_command = Some(speech);
    inner.call_policy.sink = "other".into();
    drop(inner);
    let (status, body) = fixture.start_with(json!({"text": "hi"})).await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(programs.files(), 0);
    assert_eq!(programs.log(), ["silent"]);
    assert!(fixture.asked.lock().unwrap().is_empty());

    // None of them counts as a call.
    assert_eq!(fixture.start(FRIEND).await.0, 200);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn says_its_message_once_connected_and_hangs_up_after_it() {
    let fixture = Fixture::ready().await;
    let programs = Programs::install(&fixture, "sleep 0.6").await;
    let (status, body) = fixture
        .start_with(json!({"text": "the door is open", "hang_up_after": true}))
        .await;
    assert_eq!(status, 200, "{body}");
    // It was ready before anyone was rung.
    assert_eq!(programs.log(), ["speech the door is open"]);
    fixture.ring().await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(programs.log().len(), 1, "played to nobody");

    fixture.voice(AGENT, Some(DM)).await;
    fixture.voice(FRIEND, Some(DM)).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(programs.log()[1..], ["play RIFF"]);
    let status = fixture.status().await;
    assert_eq!(
        (&status["state"], &status["playing"]),
        (&json!("connected"), &json!(true))
    );
    let status = fixture.wait_for("ended").await;
    assert_eq!(status["reason"], "the message was played");
    fixture.wait_until_clear().await;
    assert!(fixture.hung_up());
    assert_eq!(programs.log().len(), 2);
    assert_eq!(programs.files(), 0);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_message_leaves_the_call_open_unless_told_otherwise() {
    let fixture = Fixture::ready().await;
    let programs = Programs::install(&fixture, "").await;
    std::fs::create_dir_all(programs.0.join("audio")).unwrap();
    std::fs::write(programs.0.join("audio/hello.wav"), b"HELLO").unwrap();
    let (status, body) = fixture.start_with(json!({"file": "hello.wav"})).await;
    assert_eq!(status, 200, "{body}");
    fixture.ring().await;
    fixture.voice(FRIEND, Some(DM)).await;
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert_eq!(programs.log(), ["play HELLO"]);
    assert_eq!(fixture.status().await["state"], "connected");
    // A file is the user's, and stays.
    assert_eq!(programs.files(), 1);
    // More can follow.
    let more = json!({"text": "more"});
    let (status, body) = fixture
        .ask(Method::POST, "/audio/play-to-call", Some(more))
        .await;
    assert_eq!(status, 200, "{body}");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_message_that_breaks_ends_the_call_as_failed() {
    let fixture = Fixture::ready().await;
    let _programs = Programs::install(&fixture, "echo no such device >&2; exit 1").await;
    fixture
        .start_with(json!({"text": "hi", "hang_up_after": true}))
        .await;
    fixture.ring().await;
    fixture.voice(FRIEND, Some(DM)).await;
    let status = fixture.wait_for("failed").await;
    let reason = status["reason"].as_str().unwrap();
    assert!(reason.contains("no such device"), "{reason}");
    fixture.wait_until_clear().await;
    assert!(fixture.hung_up());
}

fn call(now: Instant) -> Call {
    let mut call = Call::new(AGENT.into(), FRIEND.into(), Duration::from_secs(30));
    call.channel_id = Some(DM.into());
    call.dialed = Some(now);
    call
}

#[test]
fn gives_up_on_time() {
    let now = Instant::now();
    let after = |seconds| now + Duration::from_secs(seconds);
    let max = Duration::from_secs(600);

    let mut call = call(now);
    assert!(overdue(&call, max, after(14)).is_none());
    assert_eq!(
        overdue(&call, max, after(16)).unwrap().0,
        CallState::Failed,
        "Discord never said it rings"
    );

    let ringing = json!({"channel_id": DM, "ringing": [FRIEND]});
    observe(&mut call, "CALL_UPDATE", &ringing, now);
    assert!(overdue(&call, max, after(29)).is_none());
    assert_eq!(
        overdue(&call, max, after(31)).unwrap().0,
        CallState::NoAnswer
    );

    let joined = json!({"channel_id": DM, "user_id": FRIEND});
    observe(&mut call, "VOICE_STATE_UPDATE", &joined, now);
    assert!(overdue(&call, max, after(599)).is_none());
    assert_eq!(overdue(&call, max, after(601)).unwrap().0, CallState::Ended);
}

#[test]
fn a_finished_call_stays_finished() {
    let now = Instant::now();
    let mut call = call(now);
    let joined = json!({"channel_id": DM, "user_id": FRIEND});
    observe(&mut call, "VOICE_STATE_UPDATE", &joined, now);
    observe(&mut call, "CALL_DELETE", &json!({"channel_id": DM}), now);
    assert_eq!(call.state, CallState::Ended);
    observe(&mut call, "VOICE_STATE_UPDATE", &joined, now);
    assert_eq!(call.state, CallState::Ended);
}

#[test]
fn reads_the_policy_from_the_environment() {
    let read = |vars: &[(&str, &str)]| {
        CallPolicy::read(|name| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        })
    };
    let policy = read(&[]).unwrap();
    assert!(policy.account.is_none() && policy.recipients.is_empty());
    assert_eq!(policy.max_duration, Duration::from_secs(600));
    let policy = read(&[
        ("DISCORD_MCP_CALL_ACCOUNT", AGENT),
        (
            "DISCORD_MCP_CALL_RECIPIENTS",
            "100000000000000002, 100000000000000003",
        ),
        ("DISCORD_MCP_CALL_COOLDOWN_SECONDS", "5"),
        ("DISCORD_MCP_CALL_MAX_SECONDS", "90"),
    ])
    .unwrap();
    assert_eq!(policy.account.as_deref(), Some(AGENT));
    assert_eq!(policy.recipients, [FRIEND, STRANGER]);
    assert_eq!(policy.cooldown, Duration::from_secs(5));
    assert_eq!(policy.max_duration, Duration::from_secs(90));
    for bad in [
        ("DISCORD_MCP_CALL_ACCOUNT", "me"),
        ("DISCORD_MCP_CALL_RECIPIENTS", "100000000000000002,*"),
        ("DISCORD_MCP_CALL_MAX_SECONDS", "0"),
        ("DISCORD_MCP_CALL_MAX_SECONDS", "3601"),
        ("DISCORD_MCP_CALL_COOLDOWN_SECONDS", "-1"),
    ] {
        assert!(read(&[bad]).is_err(), "{bad:?}");
    }
}
