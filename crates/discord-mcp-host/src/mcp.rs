use std::io::{self, BufRead, Write};
use std::time::Duration;

use reqwest::Method;
use serde_json::{json, Value};

use crate::platform::{bridge_base_url, ensure_token, BRIDGE_VERSION};

pub fn tool_definitions() -> Vec<Value> {
    vec![
        json!({ "name": "discord_health", "description": "Check bridge health and plugin connection status", "inputSchema": { "type": "object", "properties": {} } }),
        json!({ "name": "discord_me", "description": "Get the signed-in Discord user profile", "inputSchema": { "type": "object", "properties": {} } }),
        json!({ "name": "discord_guilds", "description": "List all Discord servers (guilds)", "inputSchema": { "type": "object", "properties": {} } }),
        json!({ "name": "discord_dms", "description": "List all Discord DM and group DM channels", "inputSchema": { "type": "object", "properties": {} } }),
        json!({ "name": "discord_relationships", "description": "List Discord friends and relationships", "inputSchema": { "type": "object", "properties": {} } }),
        json!({ "name": "discord_online_friends", "description": "Get live count of online friends", "inputSchema": { "type": "object", "properties": {} } }),
        json!({ "name": "discord_favorite_gifs", "description": "Get account favorite GIFs", "inputSchema": { "type": "object", "properties": {} } }),
        json!({ "name": "discord_channels", "description": "List channels in a Discord guild", "inputSchema": { "type": "object", "properties": { "guild_id": { "type": "string" } }, "required": ["guild_id"] } }),
        json!({ "name": "discord_roles", "description": "List roles in a Discord guild", "inputSchema": { "type": "object", "properties": { "guild_id": { "type": "string" } }, "required": ["guild_id"] } }),
        json!({ "name": "discord_messages", "description": "Read formatted messages from a channel", "inputSchema": { "type": "object", "properties": { "channel_id": { "type": "string" }, "limit": { "type": "number" } }, "required": ["channel_id"] } }),
        json!({ "name": "discord_send", "description": "Send a message to a Discord channel", "inputSchema": { "type": "object", "properties": { "channel_id": { "type": "string" }, "content": { "type": "string" }, "reply_to": { "type": "string" }, "silent": { "type": "boolean" } }, "required": ["channel_id", "content"] } }),
        json!({ "name": "discord_edit", "description": "Edit a message in a Discord channel", "inputSchema": { "type": "object", "properties": { "channel_id": { "type": "string" }, "message_id": { "type": "string" }, "content": { "type": "string" } }, "required": ["channel_id", "message_id", "content"] } }),
        json!({ "name": "discord_delete", "description": "Delete a message in a Discord channel", "inputSchema": { "type": "object", "properties": { "channel_id": { "type": "string" }, "message_id": { "type": "string" } }, "required": ["channel_id", "message_id"] } }),
        json!({ "name": "discord_react", "description": "Add a reaction emoji to a message", "inputSchema": { "type": "object", "properties": { "channel_id": { "type": "string" }, "message_id": { "type": "string" }, "emoji": { "type": "string" } }, "required": ["channel_id", "message_id", "emoji"] } }),
        json!({ "name": "discord_upload", "description": "Upload a local file to a Discord channel", "inputSchema": { "type": "object", "properties": { "channel_id": { "type": "string" }, "file": { "type": "string" }, "content": { "type": "string" }, "description": { "type": "string" } }, "required": ["channel_id", "file"] } }),
        json!({ "name": "discord_voice_message", "description": "Send an audio file as a native Discord voice message", "inputSchema": { "type": "object", "properties": { "channel_id": { "type": "string" }, "file": { "type": "string" } }, "required": ["channel_id", "file"] } }),
        json!({ "name": "discord_search", "description": "Search messages in a Discord guild", "inputSchema": { "type": "object", "properties": { "guild_id": { "type": "string" }, "content": { "type": "string" }, "author_id": { "type": "string" }, "channel_id": { "type": "string" } }, "required": ["guild_id"] } }),
        json!({ "name": "discord_members_search", "description": "Search members in a Discord guild by username/query", "inputSchema": { "type": "object", "properties": { "guild_id": { "type": "string" }, "query": { "type": "string" }, "limit": { "type": "number" } }, "required": ["guild_id", "query"] } }),
        json!({ "name": "discord_member_edit", "description": "Edit a guild member (nick, mute, deaf, channel_id, timeout)", "inputSchema": { "type": "object", "properties": { "guild_id": { "type": "string" }, "user_id": { "type": "string" }, "patch": { "type": "object" } }, "required": ["guild_id", "user_id", "patch"] } }),
        json!({ "name": "discord_role_set", "description": "Add or remove a role on a guild member", "inputSchema": { "type": "object", "properties": { "guild_id": { "type": "string" }, "user_id": { "type": "string" }, "role_id": { "type": "string" }, "action": { "type": "string", "enum": ["add", "remove"] } }, "required": ["guild_id", "user_id", "role_id"] } }),
        json!({ "name": "discord_profile", "description": "Fetch a Discord user's full profile", "inputSchema": { "type": "object", "properties": { "user_id": { "type": "string" }, "guild_id": { "type": "string" } }, "required": ["user_id"] } }),
        json!({ "name": "discord_sql", "description": "Run a read-only SQL query against Discord Phoenix's local SQLite cache", "inputSchema": { "type": "object", "properties": { "query": { "type": "string" }, "args": { "type": "array", "items": { "type": "string" } } }, "required": ["query"] } }),
        json!({ "name": "discord_events", "description": "Read recent live Discord Gateway events", "inputSchema": { "type": "object", "properties": { "limit": { "type": "number" }, "event": { "type": "string" } } } }),
        json!({ "name": "discord_voice_states", "description": "List live tracked voice states from Gateway events", "inputSchema": { "type": "object", "properties": { "guild_id": { "type": "string" }, "user_id": { "type": "string" } } } }),
        json!({ "name": "discord_ai_tasks", "description": "List AI prompt tasks triggered by hovering a message in Discord", "inputSchema": { "type": "object", "properties": { "status": { "type": "string", "enum": ["pending", "running", "done", "error"] }, "limit": { "type": "number" } } } }),
        json!({ "name": "discord_ai_reply", "description": "Submit an AI translation/answer for a Discord AI task inline below the original message", "inputSchema": { "type": "object", "properties": { "task_id": { "type": "string" }, "result": { "type": "string" }, "label": { "type": "string" } }, "required": ["task_id", "result"] } }),
        json!({ "name": "discord_message_note", "description": "Display a non-destructive inline note below any Discord message", "inputSchema": { "type": "object", "properties": { "message_id": { "type": "string" }, "text": { "type": "string" } }, "required": ["message_id", "text"] } }),
        json!({ "name": "discord_rpc", "description": "Execute any Discord REST or Sunbird plugin RPC call", "inputSchema": { "type": "object", "properties": { "method": { "type": "string" }, "path": { "type": "string" }, "body": {} }, "required": ["method", "path"] } }),
        json!({ "name": "media_audio_devices", "description": "List audio sinks and sources", "inputSchema": { "type": "object", "properties": {} } }),
        json!({ "name": "media_virtual_mic", "description": "Create, inspect, or stop the virtual microphone", "inputSchema": { "type": "object", "properties": { "action": { "type": "string", "enum": ["create", "stop", "status"] } }, "required": ["action"] } }),
        json!({ "name": "media_record_audio", "description": "Record local audio", "inputSchema": { "type": "object", "properties": { "seconds": { "type": "number" }, "target": { "type": "string" }, "format": { "type": "string", "enum": ["wav", "ogg"] } } } }),
        json!({ "name": "media_screenshot", "description": "Capture a desktop screenshot (fullscreen|activewindow|windowundercursor)", "inputSchema": { "type": "object", "properties": { "mode": { "type": "string", "enum": ["fullscreen", "activewindow", "windowundercursor"] } } } }),
        json!({ "name": "media_video_devices", "description": "List local video/camera devices", "inputSchema": { "type": "object", "properties": {} } }),
        json!({ "name": "discord_forward", "description": "Forward an existing message to another channel", "inputSchema": { "type": "object", "properties": { "channel_id": { "type": "string" }, "source_channel_id": { "type": "string" }, "message_id": { "type": "string" }, "source_guild_id": { "type": "string" } }, "required": ["channel_id", "source_channel_id", "message_id"] } }),
        json!({ "name": "discord_poll", "description": "Create a native Discord poll in a channel", "inputSchema": { "type": "object", "properties": { "channel_id": { "type": "string" }, "question": { "type": "string" }, "options": { "type": "array", "items": { "type": "string" } }, "hours": { "type": "number" } }, "required": ["channel_id", "question", "options"] } }),
        json!({ "name": "discord_threads_search", "description": "Search active or archived threads in a channel", "inputSchema": { "type": "object", "properties": { "channel_id": { "type": "string" }, "archived": { "type": "boolean" } }, "required": ["channel_id"] } }),
        json!({ "name": "discord_forum_post", "description": "Create a post in a Discord forum channel", "inputSchema": { "type": "object", "properties": { "channel_id": { "type": "string" }, "name": { "type": "string" }, "content": { "type": "string" } }, "required": ["channel_id", "name", "content"] } }),
        json!({ "name": "discord_mentions", "description": "List recent @mentions of the signed-in user", "inputSchema": { "type": "object", "properties": { "limit": { "type": "number" } } } }),
        json!({ "name": "discord_gif_search", "description": "Search GIFs via Discord's GIF endpoint", "inputSchema": { "type": "object", "properties": { "query": { "type": "string" }, "limit": { "type": "number" } }, "required": ["query"] } }),
        json!({ "name": "discord_sticker_packs", "description": "List available Discord sticker packs", "inputSchema": { "type": "object", "properties": {} } }),
        json!({ "name": "discord_soundboard", "description": "List default or guild soundboard sounds", "inputSchema": { "type": "object", "properties": { "guild_id": { "type": "string" } } } }),
        json!({ "name": "discord_cache_stats", "description": "Get Discord Phoenix local SQLite cache tables", "inputSchema": { "type": "object", "properties": {} } }),
        json!({ "name": "discord_cache_users", "description": "Search users inside Discord Phoenix's local SQLite cache", "inputSchema": { "type": "object", "properties": { "query": { "type": "string" }, "limit": { "type": "number" } } } }),
        json!({ "name": "discord_ui_toast", "description": "Show a native toast inside Discord Phoenix", "inputSchema": { "type": "object", "properties": { "text": { "type": "string" } }, "required": ["text"] } }),
        json!({ "name": "discord_current_place", "description": "Get the currently open guild/channel in Discord Phoenix", "inputSchema": { "type": "object", "properties": {} } }),
        json!({ "name": "discord_scan_guilds", "description": "Search a keyword across all accessible Discord servers in one call", "inputSchema": { "type": "object", "properties": { "query": { "type": "string" }, "limit_per_guild": { "type": "number" }, "max_guilds": { "type": "number" } }, "required": ["query"] } }),
    ]
}

fn resource_definitions() -> Vec<Value> {
    vec![
        json!({
            "uri": "discord://current-place",
            "name": "Current Discord place",
            "description": "The guild and channel currently open in Discord Phoenix",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "discord://health",
            "name": "Discord bridge health",
            "description": "Bridge, plugin, queue, and runtime health",
            "mimeType": "application/json"
        }),
        json!({
            "uriTemplate": "discord://channels/{channel_id}/messages?limit={limit}",
            "name": "Discord channel messages",
            "description": "Formatted recent messages from an accessible Discord channel",
            "mimeType": "application/json"
        }),
    ]
}

fn prompt_definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "channel_digest",
            "description": "Summarize recent messages from a Discord channel",
            "arguments": [
                { "name": "channel_id", "description": "Discord channel ID", "required": true },
                { "name": "limit", "description": "Number of messages, up to 100", "required": false },
                { "name": "focus", "description": "Optional focus such as decisions, tasks, or links", "required": false },
                { "name": "language", "description": "Optional response language (defaults to English)", "required": false }
            ]
        }),
        json!({
            "name": "message_analysis",
            "description": "Analyze a Discord message for translation, explanation, or summary",
            "arguments": [
                { "name": "message", "description": "Message text to analyze", "required": true },
                { "name": "instruction", "description": "Requested operation", "required": true },
                { "name": "language", "description": "Optional response language (defaults to English)", "required": false }
            ]
        }),
    ]
}

async fn read_resource(client: &reqwest::Client, token: &str, uri: &str) -> Result<Value, String> {
    if uri == "discord://current-place" {
        return Ok(
            bridge_call(client, token, Method::GET, "/discord/current-place", None)
                .await?
                .get("result")
                .cloned()
                .unwrap_or(Value::Null),
        );
    }
    if uri == "discord://health" {
        return bridge_call(client, token, Method::GET, "/health", None).await;
    }
    let prefix = "discord://channels/";
    let Some(rest) = uri.strip_prefix(prefix) else {
        return Err(format!("Unknown resource URI: {uri}"));
    };
    let Some((channel_id, tail)) = rest.split_once("/messages") else {
        return Err("A valid channel message resource URI is required".into());
    };
    if !tail.is_empty() && !tail.starts_with('?') {
        return Err("A valid channel message resource URI is required".into());
    }
    let query = tail.strip_prefix('?').unwrap_or("");
    if !valid_id(channel_id) {
        return Err("A valid channel_id is required".into());
    }
    let limit = query
        .split('&')
        .find_map(|part| part.strip_prefix("limit=")?.parse::<u64>().ok())
        .unwrap_or(50)
        .clamp(1, 100);
    bridge_call(
        client,
        token,
        Method::GET,
        &format!("/discord/format-messages/{channel_id}?limit={limit}"),
        None,
    )
    .await
}

fn prompt_messages(name: &str, args: &Value) -> Result<Vec<Value>, String> {
    let language = s(args, "language").trim();
    let target_lang = if language.is_empty() {
        "English"
    } else {
        language
    };
    match name {
        "channel_digest" => {
            let channel_id = s(args, "channel_id");
            if channel_id.is_empty() {
                return Err("channel_id is required".into());
            }
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(50)
                .clamp(1, 100);
            let focus = s(args, "focus").trim();
            let focus_line = if focus.is_empty() {
                String::new()
            } else {
                format!("Focus the digest on: {focus}\n")
            };
            Ok(vec![json!({
                "role": "user",
                "content": { "type": "text", "text": format!(
                    "Read the latest {limit} messages from Discord channel {channel_id}, then write a complete, lossless digest in {target_lang}. {focus_line}\
                    Preserve 100% of facts, decisions, action items, dates, numbers, names, caveats, and unresolved questions without omitting details for brevity. \
                    Place every link and media reference inline where it is discussed rather than grouping links at the end. \
                    Organize into clear ## sections and verify every detail against the source without inventing information."
                ) }
            })])
        }
        "message_analysis" => {
            let message = s(args, "message");
            let instruction = s(args, "instruction");
            if message.is_empty() || instruction.is_empty() {
                return Err("message and instruction are required".into());
            }
            Ok(vec![json!({
                "role": "user",
                "content": { "type": "text", "text": format!(
                    "{instruction}\n\nDiscord message:\n{message}\n\n\
                    Answer in {target_lang}. Preserve 100% of original facts, nuances, names, numbers, dates, technical terms, uncertainty, and inline links without omitting or inventing information."
                ) }
            })])
        }
        _ => Err(format!("Unknown prompt: {name}")),
    }
}

fn s<'a>(a: &'a Value, k: &str) -> &'a str {
    a.get(k).and_then(Value::as_str).unwrap_or("")
}

fn pct(input: &str) -> String {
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

fn valid_id(value: &str) -> bool {
    !value.is_empty() && value.len() <= 32 && value.bytes().all(|b| b.is_ascii_digit())
}

async fn bridge_call(
    client: &reqwest::Client,
    token: &str,
    method: Method,
    endpoint: &str,
    body: Option<Value>,
) -> Result<Value, String> {
    let url = format!("{}{endpoint}", bridge_base_url());
    let mut req = client
        .request(method, &url)
        .header("Authorization", format!("Bearer {token}"));
    if let Some(b) = body {
        req = req.json(&b);
    }
    let res = req
        .send()
        .await
        .map_err(|e| format!("Bridge request failed: {e}"))?;
    let status = res.status();
    let data: Value = res
        .json()
        .await
        .map_err(|e| format!("Invalid JSON response: {e}"))?;
    if !status.is_success() || data.get("ok").and_then(Value::as_bool) == Some(false) {
        let err = data
            .get("error")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("HTTP {status}"));
        return Err(err);
    }
    Ok(data)
}

fn unwrap_discord(data: Value) -> Value {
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

async fn run_tool(
    client: &reqwest::Client,
    token: &str,
    name: &str,
    a: &Value,
) -> Result<Value, String> {
    match name {
        "discord_health" => bridge_call(client, token, Method::GET, "/health", None).await,
        "discord_me" => Ok(unwrap_discord(bridge_call(client, token, Method::GET, "/discord/me", None).await?)),
        "discord_guilds" => Ok(unwrap_discord(bridge_call(client, token, Method::GET, "/discord/guilds", None).await?)),
        "discord_dms" => Ok(unwrap_discord(bridge_call(client, token, Method::GET, "/discord/dms", None).await?)),
        "discord_relationships" => Ok(unwrap_discord(bridge_call(client, token, Method::GET, "/discord/relationships", None).await?)),
        "discord_online_friends" => Ok(bridge_call(client, token, Method::GET, "/discord/online-friends", None).await?.get("result").cloned().unwrap_or(Value::Null)),
        "discord_favorite_gifs" => Ok(bridge_call(client, token, Method::GET, "/discord/favorite-gifs", None).await?.get("result").cloned().unwrap_or(Value::Null)),
        "discord_channels" => Ok(unwrap_discord(bridge_call(client, token, Method::GET, &format!("/discord/guilds/{}/channels", s(a, "guild_id")), None).await?)),
        "discord_roles" => Ok(unwrap_discord(bridge_call(client, token, Method::GET, &format!("/discord/guilds/{}/roles", s(a, "guild_id")), None).await?)),
        "discord_messages" => {
            let limit = a.get("limit").and_then(Value::as_u64).unwrap_or(15);
            bridge_call(client, token, Method::GET, &format!("/discord/format-messages/{}?limit={limit}", s(a, "channel_id")), None).await
        }
        "discord_send" => Ok(unwrap_discord(bridge_call(client, token, Method::POST, &format!("/discord/channels/{}/messages", s(a, "channel_id")), Some(json!({ "content": s(a, "content"), "reply_to": a.get("reply_to"), "silent": a.get("silent") }))).await?)),
        "discord_edit" => Ok(unwrap_discord(bridge_call(client, token, Method::PATCH, &format!("/discord/channels/{}/messages/{}", s(a, "channel_id"), s(a, "message_id")), Some(json!({ "content": s(a, "content") }))).await?)),
        "discord_delete" => Ok(unwrap_discord(bridge_call(client, token, Method::DELETE, &format!("/discord/channels/{}/messages/{}", s(a, "channel_id"), s(a, "message_id")), None).await?)),
        "discord_react" => Ok(unwrap_discord(bridge_call(client, token, Method::PUT, &format!("/discord/channels/{}/messages/{}/reactions/{}/@me", s(a, "channel_id"), s(a, "message_id"), pct(s(a, "emoji"))), None).await?)),
        "discord_upload" => bridge_call(client, token, Method::POST, &format!("/discord/channels/{}/upload", s(a, "channel_id")), Some(json!({ "file": s(a, "file"), "content": s(a, "content"), "description": s(a, "description") }))).await,
        "discord_voice_message" => bridge_call(client, token, Method::POST, &format!("/discord/channels/{}/voice-message", s(a, "channel_id")), Some(json!({ "file": s(a, "file") }))).await,
        "discord_search" => {
            let mut qs = Vec::new();
            for k in ["content", "author_id", "channel_id"] {
                let v = s(a, k);
                if !v.is_empty() { qs.push(format!("{k}={}", pct(v))); }
            }
            Ok(unwrap_discord(bridge_call(client, token, Method::GET, &format!("/discord/guilds/{}/messages/search?{}", s(a, "guild_id"), qs.join("&")), None).await?))
        }
        "discord_members_search" => Ok(unwrap_discord(bridge_call(client, token, Method::POST, &format!("/discord/guilds/{}/members-search", s(a, "guild_id")), Some(json!({ "and_query": { "usernames": { "or_query": [s(a, "query")] } }, "limit": a.get("limit").and_then(Value::as_u64).unwrap_or(10) }))).await?)),
        "discord_member_edit" => Ok(unwrap_discord(bridge_call(client, token, Method::PATCH, &format!("/discord/guilds/{}/members/{}", s(a, "guild_id"), s(a, "user_id")), a.get("patch").cloned()).await?)),
        "discord_role_set" => {
            let m = if s(a, "action") == "remove" { Method::DELETE } else { Method::PUT };
            Ok(unwrap_discord(bridge_call(client, token, m, &format!("/discord/guilds/{}/members/{}/roles/{}", s(a, "guild_id"), s(a, "user_id"), s(a, "role_id")), None).await?))
        }
        "discord_profile" => {
            let q = if !s(a, "guild_id").is_empty() { format!("?guild_id={}", s(a, "guild_id")) } else { String::new() };
            Ok(unwrap_discord(bridge_call(client, token, Method::GET, &format!("/discord/users/{}/profile{q}", s(a, "user_id")), None).await?))
        }
        "discord_sql" => Ok(bridge_call(client, token, Method::POST, "/discord/sql", Some(json!({ "query": s(a, "query"), "args": a.get("args").cloned().unwrap_or_else(|| json!([])) }))).await?.get("result").cloned().unwrap_or(Value::Null)),
        "discord_events" => {
            let mut qs = Vec::new();
            if let Some(l) = a.get("limit").and_then(Value::as_u64) { qs.push(format!("limit={l}")); }
            if !s(a, "event").is_empty() { qs.push(format!("event={}", pct(s(a, "event")))); }
            bridge_call(client, token, Method::GET, &format!("/discord/events?{}", qs.join("&")), None).await
        }
        "discord_voice_states" => {
            let mut qs = Vec::new();
            if !s(a, "guild_id").is_empty() { qs.push(format!("guild={}", s(a, "guild_id"))); }
            if !s(a, "user_id").is_empty() { qs.push(format!("user={}", s(a, "user_id"))); }
            bridge_call(client, token, Method::GET, &format!("/discord/voice-states?{}", qs.join("&")), None).await
        }
        "discord_ai_tasks" => {
            let mut qs = Vec::new();
            if !s(a, "status").is_empty() { qs.push(format!("status={}", s(a, "status"))); }
            if let Some(l) = a.get("limit").and_then(Value::as_u64) { qs.push(format!("limit={l}")); }
            bridge_call(client, token, Method::GET, &format!("/discord/ai-tasks?{}", qs.join("&")), None).await
        }
        "discord_ai_reply" => bridge_call(client, token, Method::POST, &format!("/discord/ai-tasks/{}/result", pct(s(a, "task_id"))), Some(json!({ "result": s(a, "result"), "label": if s(a, "label").is_empty() { "AI" } else { s(a, "label") } }))).await,
        "discord_message_note" => bridge_call(client, token, Method::POST, "/discord/message-note", Some(json!({ "message_id": s(a, "message_id"), "text": s(a, "text") }))).await,
        "discord_rpc" => Ok(unwrap_discord(bridge_call(client, token, Method::POST, "/discord/rpc", Some(json!({ "method": s(a, "method"), "path": s(a, "path"), "body": a.get("body").cloned().unwrap_or(Value::Null) }))).await?)),
        "media_audio_devices" => bridge_call(client, token, Method::GET, "/audio/devices", None).await,
        "media_virtual_mic" => match s(a, "action") {
            "create" => bridge_call(client, token, Method::POST, "/audio/virtual-mic/create", Some(json!({}))).await,
            "stop" => bridge_call(client, token, Method::DELETE, "/audio/virtual-mic", None).await,
            _ => bridge_call(client, token, Method::GET, "/audio/virtual-mic", None).await,
        },
        "media_record_audio" => bridge_call(client, token, Method::POST, "/audio/record", Some(a.clone())).await,
        "media_screenshot" => bridge_call(client, token, Method::POST, "/video/screenshot", Some(json!({ "mode": if s(a, "mode").is_empty() { "fullscreen" } else { s(a, "mode") } }))).await,
        "media_video_devices" => bridge_call(client, token, Method::GET, "/video/devices", None).await,
        "discord_forward" => Ok(unwrap_discord(bridge_call(client, token, Method::POST, &format!("/discord/channels/{}/messages", s(a, "channel_id")), Some(json!({ "message_reference": { "type": 1, "channel_id": s(a, "source_channel_id"), "message_id": s(a, "message_id"), "guild_id": a.get("source_guild_id") } }))).await?)),
        "discord_poll" => {
            let answers: Vec<Value> = a.get("options").and_then(Value::as_array).cloned().unwrap_or_default().into_iter().enumerate().map(|(i, t)| json!({ "answer_id": i + 1, "poll_media": { "text": t.as_str().unwrap_or("") } })).collect();
            Ok(unwrap_discord(bridge_call(client, token, Method::POST, &format!("/discord/channels/{}/messages", s(a, "channel_id")), Some(json!({ "poll": { "question": { "text": s(a, "question") }, "answers": answers, "duration": a.get("hours").and_then(Value::as_u64).unwrap_or(24), "layout_type": 1 } }))).await?))
        }
        "discord_threads_search" => Ok(unwrap_discord(bridge_call(client, token, Method::GET, &format!("/discord/channels/{}/threads/search?archived={}", s(a, "channel_id"), a.get("archived").and_then(Value::as_bool).unwrap_or(false)), None).await?)),
        "discord_forum_post" => Ok(unwrap_discord(bridge_call(client, token, Method::POST, &format!("/discord/forums/{}/post", s(a, "channel_id")), Some(json!({ "name": s(a, "name"), "content": s(a, "content") }))).await?)),
        "discord_mentions" => Ok(unwrap_discord(bridge_call(client, token, Method::GET, &format!("/discord/mentions?limit={}", a.get("limit").and_then(Value::as_u64).unwrap_or(20)), None).await?)),
        "discord_gif_search" => Ok(unwrap_discord(bridge_call(client, token, Method::GET, &format!("/discord/gifs/search?q={}&limit={}", pct(s(a, "query")), a.get("limit").and_then(Value::as_u64).unwrap_or(20)), None).await?)),
        "discord_sticker_packs" => Ok(unwrap_discord(bridge_call(client, token, Method::GET, "/discord/sticker-packs", None).await?)),
        "discord_soundboard" => {
            let path = if !s(a, "guild_id").is_empty() { format!("/discord/guilds/{}/soundboard-sounds", s(a, "guild_id")) } else { "/discord/soundboard-default-sounds".into() };
            Ok(unwrap_discord(bridge_call(client, token, Method::GET, &path, None).await?))
        }
        "discord_cache_stats" => bridge_call(client, token, Method::GET, "/discord/cache/stats", None).await,
        "discord_cache_users" => {
            let limit = a
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(25)
                .clamp(1, 100);
            bridge_call(
                client,
                token,
                Method::GET,
                &format!("/discord/cache/users?q={}&limit={limit}", pct(s(a, "query"))),
                None,
            )
            .await
        }
        "discord_ui_toast" => bridge_call(client, token, Method::POST, "/discord/ui/toast", Some(json!({ "text": s(a, "text") }))).await,
        "discord_current_place" => Ok(bridge_call(client, token, Method::GET, "/discord/current-place", None).await?.get("result").cloned().unwrap_or(Value::Null)),
        "discord_scan_guilds" => bridge_call(client, token, Method::POST, "/discord/scan-guilds", Some(json!({ "query": s(a, "query"), "limit_per_guild": a.get("limit_per_guild").and_then(Value::as_u64).unwrap_or(5), "max_guilds": a.get("max_guilds").and_then(Value::as_u64).unwrap_or(100) }))).await,
        other => Err(format!("Unknown tool: {other}")),
    }
}

pub async fn run_mcp_stdio() -> Result<(), Box<dyn std::error::Error>> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()?;
    let token = ensure_token();
    let stdin = io::stdin();
    let mut stdout = io::stdout();

    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let Some(id) = req.get("id").cloned() else {
            continue; // notification
        };
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

        let resp = match method {
            "initialize" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": { "tools": {}, "resources": { "subscribe": false, "listChanged": false }, "prompts": { "listChanged": false } },
                    "serverInfo": { "name": "discord-mcp", "version": BRIDGE_VERSION },
                }
            }),
            "ping" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {}
            }),
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "tools": tool_definitions() }
            }),
            "resources/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "resources": resource_definitions() }
            }),
            "resources/read" => {
                let uri = params.get("uri").and_then(Value::as_str).unwrap_or("");
                match read_resource(&client, &token, uri).await {
                    Ok(res) => json!({
                        "jsonrpc": "2.0", "id": id,
                        "result": { "contents": [{ "uri": uri, "mimeType": "application/json", "text": serde_json::to_string_pretty(&res).unwrap_or_default() }] }
                    }),
                    Err(e) => {
                        json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32602, "message": e } })
                    }
                }
            }
            "prompts/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "prompts": prompt_definitions() }
            }),
            "prompts/get" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let args = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                match prompt_messages(name, &args) {
                    Ok(messages) => {
                        json!({ "jsonrpc": "2.0", "id": id, "result": { "description": name, "messages": messages } })
                    }
                    Err(e) => {
                        json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32602, "message": e } })
                    }
                }
            }
            "tools/call" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let args = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                match run_tool(&client, &token, name, &args).await {
                    Ok(res) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{ "type": "text", "text": serde_json::to_string_pretty(&res).unwrap_or_default() }]
                        }
                    }),
                    Err(e) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{ "type": "text", "text": format!("Error: {e}") }],
                            "isError": true
                        }
                    }),
                }
            }
            _ => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("Method not found: {method}") }
            }),
        };

        writeln!(stdout, "{}", resp)?;
        stdout.flush()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exposes_all_46_mcp_tools() {
        let tools = tool_definitions();
        assert_eq!(tools.len(), 46);
        assert!(tools.iter().any(|t| t["name"] == "discord_health"));
        assert!(tools.iter().any(|t| t["name"] == "discord_ai_tasks"));
        assert!(tools.iter().any(|t| t["name"] == "discord_scan_guilds"));
    }

    #[test]
    fn exposes_resources_and_prompts() {
        assert_eq!(resource_definitions().len(), 3);
        assert_eq!(prompt_definitions().len(), 2);

        let default_digest = prompt_messages(
            "channel_digest",
            &json!({ "channel_id": "123", "limit": 100 }),
        )
        .unwrap();
        let default_text = default_digest[0]["content"]["text"].as_str().unwrap();
        assert!(default_text.contains("123"));
        assert!(default_text.contains("in English"));

        let custom_digest = prompt_messages(
            "channel_digest",
            &json!({ "channel_id": "123", "focus": "deadlines", "language": "Spanish" }),
        )
        .unwrap();
        let custom_text = custom_digest[0]["content"]["text"].as_str().unwrap();
        assert!(custom_text.contains("in Spanish"));
        assert!(custom_text.contains("deadlines"));

        let analysis = prompt_messages(
            "message_analysis",
            &json!({ "message": "hello", "instruction": "explain", "language": "Japanese" }),
        )
        .unwrap();
        assert!(analysis[0]["content"]["text"]
            .as_str()
            .unwrap()
            .contains("Answer in Japanese"));

        assert!(prompt_messages("channel_digest", &json!({})).is_err());
        assert!(prompt_messages("message_analysis", &json!({ "message": "hi" })).is_err());
    }

    #[test]
    fn validates_resource_uris() {
        assert!(uri_is_safe_for_test(
            "discord://channels/123/messages?limit=50"
        ));
        assert!(!uri_is_safe_for_test("discord://channels/123/../../etc"));
    }

    fn uri_is_safe_for_test(uri: &str) -> bool {
        let Some(rest) = uri.strip_prefix("discord://channels/") else {
            return false;
        };
        let Some((channel, tail)) = rest.split_once("/messages") else {
            return false;
        };
        (tail.is_empty() || tail.starts_with('?')) && valid_id(channel)
    }
}
