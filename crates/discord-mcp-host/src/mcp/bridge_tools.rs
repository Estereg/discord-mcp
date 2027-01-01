use std::time::Duration;

use reqwest::Method;
use serde_json::{json, Value};

use crate::platform::{
    bridge_base_url, pct_encode, read_bounded_http_body, MAX_HTTP_RESPONSE_BYTES,
};

use super::validation::{channel_history_path, guild_search_path, phoenix_message_payload, s};

pub(super) async fn bridge_call(
    client: &reqwest::Client,
    token: &str,
    method: Method,
    endpoint: &str,
    body: Option<Value>,
) -> Result<Value, String> {
    bridge_call_with_timeout(
        client,
        token,
        method,
        endpoint,
        body,
        Duration::from_secs(60),
    )
    .await
}

pub(super) async fn bridge_call_with_timeout(
    client: &reqwest::Client,
    token: &str,
    method: Method,
    endpoint: &str,
    body: Option<Value>,
    timeout: Duration,
) -> Result<Value, String> {
    let url = format!("{}{endpoint}", bridge_base_url());
    let mut req = client
        .request(method, &url)
        .timeout(timeout)
        .header("Authorization", format!("Bearer {token}"));
    if let Some(b) = body {
        req = req.json(&b);
    }
    let res = req
        .send()
        .await
        .map_err(|e| format!("Bridge request failed: {e}"))?;
    let status = res.status();
    let raw = read_bounded_http_body(res, MAX_HTTP_RESPONSE_BYTES).await?;
    let data: Value =
        serde_json::from_slice(&raw).map_err(|e| format!("Invalid JSON response: {e}"))?;
    check_bridge_response(status, &data)?;
    Ok(data)
}

pub(super) fn check_bridge_response(
    status: reqwest::StatusCode,
    data: &Value,
) -> Result<(), String> {
    if !status.is_success() || data["ok"] == false {
        return Err(data["error"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| format!("Bridge HTTP {status}")));
    }
    let result = &data["result"];
    if result["ok"] == false {
        return Err(result["error"]
            .as_str()
            .unwrap_or("Phoenix operation failed")
            .to_owned());
    }
    if let Some(code) = result["status"]
        .as_u64()
        .filter(|code| *code >= 400 || *code == 202)
    {
        let body: Value =
            serde_json::from_str(result["body"].as_str().unwrap_or("")).unwrap_or_default();
        let message = body["message"]
            .as_str()
            .unwrap_or("Discord request did not complete");
        let retry = body["retry_after"]
            .as_f64()
            .map(|seconds| format!(" (retry_after: {seconds}s)"))
            .unwrap_or_default();
        return Err(format!("Discord HTTP {code}: {message}{retry}"));
    }
    Ok(())
}

pub(super) fn unwrap_discord(data: Value) -> Value {
    let Some(r) = data.get("result") else {
        return data;
    };
    if let Some(body_str) = r.get("body").and_then(Value::as_str) {
        if let Ok(parsed) = serde_json::from_str::<Value>(body_str) {
            return json!({ "status": r.get("status"), "data": parsed });
        }
        return json!({ "status": r.get("status"), "body": body_str });
    }
    r.clone()
}

pub(super) enum BridgeWrap {
    Raw,
    ResultField,
    UnwrapDiscord,
}

pub(super) fn bridge_tool_request(
    name: &str,
    a: &Value,
) -> Result<(Method, String, Option<Value>, BridgeWrap), String> {
    for key in [
        "guild_id",
        "channel_id",
        "message_id",
        "user_id",
        "role_id",
        "source_channel_id",
        "source_guild_id",
        "recipient_id",
    ] {
        if let Some(val) = a.get(key).filter(|v| !v.is_null()) {
            let Some(id) = val.as_str().filter(|v| crate::platform::is_snowflake(v)) else {
                return Err(format!("{key} must be a Discord snowflake"));
            };
            let _ = id;
        }
    }
    match name {
        "phoenix_list_channel_pins" | "phoenix_list_archived_threads" => {
            let path = channel_history_path(a, name == "phoenix_list_archived_threads")?;
            Ok((
                Method::GET,
                format!("/discord{path}"),
                None,
                BridgeWrap::UnwrapDiscord,
            ))
        }
        "discord_health" => Ok((Method::GET, "/health".into(), None, BridgeWrap::Raw)),
        "discord_me" => Ok((
            Method::GET,
            "/discord/me".into(),
            None,
            BridgeWrap::UnwrapDiscord,
        )),
        "discord_guilds" => Ok((
            Method::GET,
            "/discord/guilds".into(),
            None,
            BridgeWrap::UnwrapDiscord,
        )),
        "discord_dms" => Ok((
            Method::GET,
            "/discord/dms".into(),
            None,
            BridgeWrap::UnwrapDiscord,
        )),
        "discord_relationships" => Ok((
            Method::GET,
            "/discord/relationships".into(),
            None,
            BridgeWrap::UnwrapDiscord,
        )),
        "discord_online_friends" => Ok((
            Method::GET,
            "/discord/online-friends".into(),
            None,
            BridgeWrap::ResultField,
        )),
        "discord_favorite_gifs" => Ok((
            Method::GET,
            "/discord/favorite-gifs".into(),
            None,
            BridgeWrap::ResultField,
        )),
        "discord_channels" => Ok((
            Method::GET,
            format!("/discord/guilds/{}/channels", s(a, "guild_id")),
            None,
            BridgeWrap::UnwrapDiscord,
        )),
        "discord_roles" => Ok((
            Method::GET,
            format!("/discord/guilds/{}/roles", s(a, "guild_id")),
            None,
            BridgeWrap::UnwrapDiscord,
        )),
        "discord_messages" => {
            let limit = a
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(15)
                .clamp(1, 100);
            Ok((
                Method::GET,
                format!(
                    "/discord/format-messages/{}?limit={limit}",
                    s(a, "channel_id")
                ),
                None,
                BridgeWrap::Raw,
            ))
        }
        "discord_send" => Ok((
            Method::POST,
            format!("/discord/channels/{}/messages", s(a, "channel_id")),
            Some(phoenix_message_payload(a)?),
            BridgeWrap::UnwrapDiscord,
        )),
        "discord_edit" => Ok((
            Method::PATCH,
            format!(
                "/discord/channels/{}/messages/{}",
                s(a, "channel_id"),
                s(a, "message_id")
            ),
            Some(json!({ "content": s(a, "content") })),
            BridgeWrap::UnwrapDiscord,
        )),
        "discord_delete" => Ok((
            Method::DELETE,
            format!(
                "/discord/channels/{}/messages/{}",
                s(a, "channel_id"),
                s(a, "message_id")
            ),
            None,
            BridgeWrap::UnwrapDiscord,
        )),
        "discord_react" => {
            let emoji = s(a, "emoji").trim();
            if emoji.is_empty()
                || matches!(emoji, "." | "..")
                || emoji.contains(['/', '\\'])
                || emoji.bytes().any(|b| b.is_ascii_control())
            {
                return Err("emoji contains invalid path characters".into());
            }
            let suffix = match a.get("type").filter(|v| !v.is_null()) {
                Some(v) => {
                    let kind = v
                        .as_u64()
                        .filter(|k| *k <= 1)
                        .ok_or("type must be 0 (normal) or 1 (burst)")?;
                    format!("?type={kind}")
                }
                None => String::new(),
            };
            Ok((
                Method::PUT,
                format!(
                    "/discord/channels/{}/messages/{}/reactions/{}/@me{suffix}",
                    s(a, "channel_id"),
                    s(a, "message_id"),
                    pct_encode(emoji)
                ),
                None,
                BridgeWrap::UnwrapDiscord,
            ))
        }
        "discord_upload" => Ok((
            Method::POST,
            format!("/discord/channels/{}/upload", s(a, "channel_id")),
            Some(
                json!({ "file": s(a, "file"), "content": s(a, "content"), "description": s(a, "description") }),
            ),
            BridgeWrap::Raw,
        )),
        "discord_voice_message" => Ok((
            Method::POST,
            format!("/discord/channels/{}/voice-message", s(a, "channel_id")),
            Some(json!({ "file": s(a, "file") })),
            BridgeWrap::Raw,
        )),
        "discord_search" => Ok((
            Method::GET,
            format!("/discord{}", guild_search_path(a)?),
            None,
            BridgeWrap::UnwrapDiscord,
        )),
        "discord_members_search" => Ok((
            Method::POST,
            format!("/discord/guilds/{}/members-search", s(a, "guild_id")),
            Some(json!({
                "and_query": { "usernames": { "or_query": [s(a, "query")] } },
                "limit": a.get("limit").and_then(Value::as_u64).unwrap_or(10).clamp(1, 1000)
            })),
            BridgeWrap::UnwrapDiscord,
        )),
        "discord_member_edit" => Ok((
            Method::PATCH,
            format!(
                "/discord/guilds/{}/members/{}",
                s(a, "guild_id"),
                s(a, "user_id")
            ),
            a.get("patch").cloned(),
            BridgeWrap::UnwrapDiscord,
        )),
        "discord_role_set" => {
            let m = if s(a, "action") == "remove" {
                Method::DELETE
            } else {
                Method::PUT
            };
            Ok((
                m,
                format!(
                    "/discord/guilds/{}/members/{}/roles/{}",
                    s(a, "guild_id"),
                    s(a, "user_id"),
                    s(a, "role_id")
                ),
                None,
                BridgeWrap::UnwrapDiscord,
            ))
        }
        "discord_profile" => {
            let q = if !s(a, "guild_id").is_empty() {
                format!("?guild_id={}", s(a, "guild_id"))
            } else {
                String::new()
            };
            Ok((
                Method::GET,
                format!("/discord/users/{}/profile{q}", s(a, "user_id")),
                None,
                BridgeWrap::UnwrapDiscord,
            ))
        }
        "discord_sql" => Ok((
            Method::POST,
            "/discord/sql".into(),
            Some(json!({
                "query": s(a, "query"),
                "args": a.get("args").cloned().unwrap_or_else(|| json!([]))
            })),
            BridgeWrap::ResultField,
        )),
        "discord_events" => {
            let mut qs = Vec::new();
            if let Some(l) = a.get("limit").and_then(Value::as_u64) {
                qs.push(format!("limit={}", l.clamp(1, 500)));
            }
            if !s(a, "event").is_empty() {
                qs.push(format!("event={}", pct_encode(s(a, "event"))));
            }
            Ok((
                Method::GET,
                format!("/discord/events?{}", qs.join("&")),
                None,
                BridgeWrap::Raw,
            ))
        }
        "discord_voice_states" => {
            let mut qs = Vec::new();
            if !s(a, "guild_id").is_empty() {
                qs.push(format!("guild={}", s(a, "guild_id")));
            }
            if !s(a, "user_id").is_empty() {
                qs.push(format!("user={}", s(a, "user_id")));
            }
            Ok((
                Method::GET,
                format!("/discord/voice-states?{}", qs.join("&")),
                None,
                BridgeWrap::Raw,
            ))
        }
        "discord_ai_tasks" => {
            let mut qs = Vec::new();
            if !s(a, "status").is_empty() {
                qs.push(format!("status={}", s(a, "status")));
            }
            if let Some(l) = a.get("limit").and_then(Value::as_u64) {
                qs.push(format!("limit={}", l.clamp(1, 200)));
            }
            Ok((
                Method::GET,
                format!("/discord/ai-tasks?{}", qs.join("&")),
                None,
                BridgeWrap::Raw,
            ))
        }
        "discord_ai_reply" => Ok((
            Method::POST,
            format!("/discord/ai-tasks/{}/result", pct_encode(s(a, "task_id"))),
            Some(json!({
                "result": s(a, "result"),
                "label": if s(a, "label").is_empty() { "AI" } else { s(a, "label") }
            })),
            BridgeWrap::Raw,
        )),
        "discord_message_note" => Ok((
            Method::POST,
            "/discord/message-note".into(),
            Some(json!({ "message_id": s(a, "message_id"), "text": s(a, "text") })),
            BridgeWrap::Raw,
        )),
        "discord_rpc" => Ok((
            Method::POST,
            "/discord/rpc".into(),
            Some(json!({
                "method": s(a, "method"),
                "path": s(a, "path"),
                "body": a.get("body").cloned().unwrap_or(Value::Null)
            })),
            BridgeWrap::UnwrapDiscord,
        )),
        "media_audio_devices" => Ok((Method::GET, "/audio/devices".into(), None, BridgeWrap::Raw)),
        "media_virtual_mic" => match s(a, "action") {
            "create" => Ok((
                Method::POST,
                "/audio/virtual-mic/create".into(),
                Some(json!({})),
                BridgeWrap::Raw,
            )),
            "stop" => Ok((
                Method::DELETE,
                "/audio/virtual-mic".into(),
                None,
                BridgeWrap::Raw,
            )),
            _ => Ok((
                Method::GET,
                "/audio/virtual-mic".into(),
                None,
                BridgeWrap::Raw,
            )),
        },
        "media_record_audio" => Ok((
            Method::POST,
            "/audio/record".into(),
            Some(a.clone()),
            BridgeWrap::Raw,
        )),
        "media_play_to_call" => Ok((
            Method::POST,
            "/audio/play-to-call".into(),
            Some(a.clone()),
            BridgeWrap::Raw,
        )),
        "phoenix_start_dm_call" => Ok((
            Method::POST,
            "/discord/calls".into(),
            Some(a.clone()),
            BridgeWrap::Raw,
        )),
        "phoenix_dm_call_status" | "phoenix_end_dm_call" => Ok((
            if name == "phoenix_end_dm_call" {
                Method::DELETE
            } else {
                Method::GET
            },
            format!("/discord/calls/{}", s(a, "channel_id")),
            None,
            BridgeWrap::Raw,
        )),
        "media_screenshot" => Ok((
            Method::POST,
            "/video/screenshot".into(),
            Some(json!({
                "mode": if s(a, "mode").is_empty() { "fullscreen" } else { s(a, "mode") }
            })),
            BridgeWrap::Raw,
        )),
        "media_video_devices" => Ok((Method::GET, "/video/devices".into(), None, BridgeWrap::Raw)),
        "discord_forward" => Ok((
            Method::POST,
            format!("/discord/channels/{}/messages", s(a, "channel_id")),
            Some(json!({
                "message_reference": {
                    "type": 1,
                    "channel_id": s(a, "source_channel_id"),
                    "message_id": s(a, "message_id"),
                    "guild_id": a.get("source_guild_id")
                }
            })),
            BridgeWrap::UnwrapDiscord,
        )),
        "discord_poll" => {
            let answers: Vec<Value> = a
                .get("options")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .enumerate()
                .map(|(i, t)| json!({ "answer_id": i + 1, "poll_media": { "text": t.as_str().unwrap_or("") } }))
                .collect();
            Ok((
                Method::POST,
                format!("/discord/channels/{}/messages", s(a, "channel_id")),
                Some(json!({
                    "poll": {
                        "question": { "text": s(a, "question") },
                        "answers": answers,
                        "duration": a.get("hours").and_then(Value::as_u64).unwrap_or(24),
                        "layout_type": 1
                    }
                })),
                BridgeWrap::UnwrapDiscord,
            ))
        }
        "discord_threads_search" => {
            let mut qs = vec![format!(
                "archived={}",
                a.get("archived").and_then(Value::as_bool).unwrap_or(false)
            )];
            if !s(a, "name").trim().is_empty() {
                qs.push(format!("name={}", pct_encode(s(a, "name").trim())));
            }
            if let Some(sb) = a.get("sort_by").and_then(Value::as_str) {
                if matches!(sb, "last_message_time" | "archive_time" | "creation_time") {
                    qs.push(format!("sort_by={sb}"));
                }
            }
            if let Some(so) = a.get("sort_order").and_then(Value::as_str) {
                if matches!(so, "desc" | "asc") {
                    qs.push(format!("sort_order={so}"));
                }
            }
            if let Some(tags) = a.get("tag").and_then(Value::as_array) {
                for t in tags {
                    let id = t
                        .as_str()
                        .filter(|v| crate::platform::is_snowflake(v))
                        .ok_or("tag must contain Discord snowflakes")?;
                    qs.push(format!("tag={id}"));
                }
            }
            if let Some(lim) = a.get("limit").and_then(Value::as_u64) {
                qs.push(format!("limit={}", lim.clamp(1, 25)));
            }
            if let Some(off) = a.get("offset").and_then(Value::as_u64) {
                qs.push(format!("offset={off}"));
            }
            Ok((
                Method::GET,
                format!(
                    "/discord/channels/{}/threads/search?{}",
                    s(a, "channel_id"),
                    qs.join("&")
                ),
                None,
                BridgeWrap::UnwrapDiscord,
            ))
        }
        "discord_forum_post" => Ok((
            Method::POST,
            format!("/discord/forums/{}/post", s(a, "channel_id")),
            Some(json!({ "name": s(a, "name"), "content": s(a, "content") })),
            BridgeWrap::UnwrapDiscord,
        )),
        "discord_mentions" => Ok((
            Method::GET,
            format!(
                "/discord/mentions?limit={}",
                a.get("limit")
                    .and_then(Value::as_u64)
                    .unwrap_or(20)
                    .clamp(1, 100)
            ),
            None,
            BridgeWrap::UnwrapDiscord,
        )),
        "discord_gif_search" => Ok((
            Method::GET,
            format!(
                "/discord/gifs/search?q={}&limit={}",
                pct_encode(s(a, "query")),
                a.get("limit")
                    .and_then(Value::as_u64)
                    .unwrap_or(20)
                    .clamp(1, 50)
            ),
            None,
            BridgeWrap::UnwrapDiscord,
        )),
        "discord_sticker_packs" => Ok((
            Method::GET,
            "/discord/sticker-packs".into(),
            None,
            BridgeWrap::UnwrapDiscord,
        )),
        "discord_soundboard" => {
            let path = if !s(a, "guild_id").is_empty() {
                format!("/discord/guilds/{}/soundboard-sounds", s(a, "guild_id"))
            } else {
                "/discord/soundboard-default-sounds".into()
            };
            Ok((Method::GET, path, None, BridgeWrap::UnwrapDiscord))
        }
        "discord_cache_stats" => Ok((
            Method::GET,
            "/discord/cache/stats".into(),
            None,
            BridgeWrap::Raw,
        )),
        "discord_cache_users" => {
            let limit = a
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(25)
                .clamp(1, 100);
            Ok((
                Method::GET,
                format!(
                    "/discord/cache/users?q={}&limit={limit}",
                    pct_encode(s(a, "query"))
                ),
                None,
                BridgeWrap::Raw,
            ))
        }
        "discord_ui_toast" => Ok((
            Method::POST,
            "/discord/ui/toast".into(),
            Some(json!({ "text": s(a, "text") })),
            BridgeWrap::Raw,
        )),
        "discord_current_place" => Ok((
            Method::GET,
            "/discord/current-place".into(),
            None,
            BridgeWrap::ResultField,
        )),
        "discord_scan_guilds" => Ok((
            Method::POST,
            "/discord/scan-guilds".into(),
            Some(json!({
                "query": s(a, "query"),
                "limit_per_guild": a.get("limit_per_guild").and_then(Value::as_u64).unwrap_or(5).clamp(1, 25),
                "max_guilds": a.get("max_guilds").and_then(Value::as_u64).unwrap_or(100).clamp(1, 100)
            })),
            BridgeWrap::Raw,
        )),
        other => Err(format!("Unknown tool: {other}")),
    }
}
