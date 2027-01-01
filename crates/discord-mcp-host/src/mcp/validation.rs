use serde_json::{json, Value};

use crate::platform::pct_encode;

use super::catalog::catalog;

pub(super) fn s<'a>(a: &'a Value, k: &str) -> &'a str {
    a.get(k).and_then(Value::as_str).unwrap_or("")
}

pub(crate) fn is_valid_jsonrpc_id(id: &Value) -> bool {
    id.is_i64() || id.is_u64() || id.is_string()
}

pub(super) fn validate_tool_arguments(name: &str, args: &Value) -> Result<(), String> {
    let Some(object) = args.as_object() else {
        return Err("Tool arguments must be a JSON object".into());
    };
    let Some(entry) = catalog().by_name.get(name) else {
        return Err(format!("Unknown tool: {name}"));
    };
    for field in &entry.required {
        if !object.contains_key(field) || object.get(field).is_some_and(Value::is_null) {
            return Err(format!("Missing required argument: {field}"));
        }
    }
    if name == "discord_send" && !payload_has_message(args) {
        return Err("Supply non-empty content or sticker_ids".into());
    }
    if name == "discord_rpc" {
        let method = object.get("method").and_then(Value::as_str).unwrap_or("");
        let path = object.get("path").and_then(Value::as_str).unwrap_or("");
        if !matches!(
            method.to_ascii_uppercase().as_str(),
            "GET" | "POST" | "PUT" | "PATCH" | "DELETE"
        ) {
            return Err("discord_rpc method must be GET, POST, PUT, PATCH, or DELETE".into());
        }
        let lower = path.to_ascii_lowercase();
        let base = path.split('?').next().unwrap_or(path);
        if !path.starts_with('/')
            || path.contains("..")
            || path.contains("//")
            || path.contains(['\\', '#'])
            || lower.contains("%2e")
            || lower.contains("%2f")
            || lower.contains("%5c")
            || base.split('/').any(|seg| seg == ".")
            || path
                .bytes()
                .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
        {
            return Err("discord_rpc path must be an absolute API path without traversal or control characters".into());
        }
        if !method.eq_ignore_ascii_case("GET")
            && args.get("confirm").and_then(Value::as_bool) != Some(true)
        {
            return Err("Mutating discord_rpc calls require confirm=true".into());
        }
    }
    if name == "discord_delete" && args.get("confirm").and_then(Value::as_bool) != Some(true) {
        return Err("This destructive operation requires confirm=true".into());
    }
    if name == "phoenix_start_dm_call" && args.get("confirm").and_then(Value::as_bool) != Some(true)
    {
        return Err("This rings a real person and requires confirm=true".into());
    }
    if name == "discord_poll" {
        let options = object
            .get("options")
            .and_then(Value::as_array)
            .ok_or("discord_poll options must be an array")?;
        if options.len() < 2
            || options.len() > 10
            || options
                .iter()
                .any(|v| v.as_str().map(str::trim).is_none_or(str::is_empty))
        {
            return Err("discord_poll options must contain 2 to 10 non-empty strings".into());
        }
        if let Some(hours) = object.get("hours") {
            if hours
                .as_u64()
                .is_none_or(|value| !(1..=768).contains(&value))
            {
                return Err("discord_poll hours must be an integer from 1 to 768".into());
            }
        }
    }
    if name == "discord_role_set" {
        if let Some(action) = object.get("action").filter(|v| !v.is_null()) {
            if !action
                .as_str()
                .is_some_and(|v| matches!(v, "add" | "remove"))
            {
                return Err("discord_role_set action must be add or remove".into());
            }
        }
    }
    if name == "media_virtual_mic" {
        let action = object.get("action").and_then(Value::as_str).unwrap_or("");
        if !matches!(action, "create" | "stop" | "status") {
            return Err("media_virtual_mic action must be create, stop, or status".into());
        }
    }
    if name == "media_screenshot" {
        if let Some(mode) = object.get("mode").filter(|v| !v.is_null()) {
            if !mode
                .as_str()
                .is_some_and(|v| matches!(v, "fullscreen" | "activewindow" | "windowundercursor"))
            {
                return Err("media_screenshot mode is invalid".into());
            }
        }
    }
    if name == "discord_ai_tasks" {
        if let Some(status) = object.get("status").filter(|v| !v.is_null()) {
            if !status.as_str().is_some_and(|v| {
                matches!(v, "pending" | "running" | "done" | "error" | "cancelled")
            }) {
                return Err("discord_ai_tasks status is invalid".into());
            }
        }
    }
    Ok(())
}

pub(crate) fn channel_history_schema(max: u64, threads: bool) -> Value {
    let mut schema = json!({
        "type":"object","required":["channel_id"],
        "properties":{
            "channel_id":{"type":"string"},
            "before":{"type":"string","description":"ISO 8601 timestamp, or a thread ID when visibility is joined_private"},
            "limit":{"type":"integer","minimum":1,"maximum":max}
        }
    });
    if threads {
        schema["properties"]["visibility"] = json!({"type":"string","enum":["public","private","joined_private"],"default":"public"});
    }
    schema
}

pub(crate) fn channel_history_path(args: &Value, threads: bool) -> Result<String, String> {
    let channel_id = s(args, "channel_id");
    if !crate::platform::is_snowflake(channel_id) {
        return Err("channel_id must be a Discord snowflake".into());
    }
    let (path, max) = if threads {
        let visibility = match args.get("visibility") {
            None => "public",
            Some(value) => value.as_str().ok_or("visibility must be a string")?,
        };
        let archive = match visibility {
            "public" => "threads/archived/public",
            "private" => "threads/archived/private",
            "joined_private" => "users/@me/threads/archived/private",
            _ => return Err("Invalid archived thread visibility".into()),
        };
        (archive, 100)
    } else {
        ("messages/pins", 50)
    };
    let limit = match args.get("limit") {
        None => 50,
        Some(value) => value
            .as_u64()
            .filter(|n| (1..=max).contains(n))
            .ok_or("limit out of range")?,
    };
    let mut route = format!("/channels/{channel_id}/{path}?limit={limit}");
    if let Some(before) = args.get("before") {
        let before = before
            .as_str()
            .filter(|value| !value.is_empty() && value.len() <= 50)
            .ok_or("Invalid before cursor")?;
        if threads
            && args["visibility"] == "joined_private"
            && !crate::platform::is_snowflake(before)
        {
            return Err("before must be a thread snowflake for joined_private".into());
        }
        route.push_str("&before=");
        route.push_str(&pct_encode(before));
    }
    Ok(route)
}

pub(crate) fn guild_search_schema() -> Value {
    json!({
        "type":"object", "required":["guild_id"],
        "properties":{
            "guild_id":{"type":"string"},
            "content":{"type":"string","maxLength":1024},
            "author_id":{"type":"string"}, "channel_id":{"type":"string"},
            "min_id":{"type":"string"}, "max_id":{"type":"string"},
            "limit":{"type":"integer","minimum":1,"maximum":25},
            "offset":{"type":"integer","minimum":0,"maximum":9975}
        }
    })
}

pub(crate) fn guild_search_path(args: &Value) -> Result<String, String> {
    let guild = s(args, "guild_id");
    if !crate::platform::is_snowflake(guild) {
        return Err("guild_id must be a Discord snowflake".into());
    }
    let mut query = Vec::new();
    for name in ["author_id", "channel_id", "min_id", "max_id"] {
        if let Some(value) = args.get(name) {
            let id = value
                .as_str()
                .filter(|id| crate::platform::is_snowflake(id))
                .ok_or_else(|| format!("{name} must be a Discord snowflake"))?;
            query.push(format!("{name}={id}"));
        }
    }
    if let Some(value) = args.get("content") {
        let content = value
            .as_str()
            .filter(|text| text.chars().count() <= 1024)
            .ok_or("content must be a string of at most 1024 characters")?;
        query.push(format!("content={}", pct_encode(content)));
    }
    for (name, minimum, maximum) in [("limit", 1, 25), ("offset", 0, 9975)] {
        if let Some(value) = args.get(name) {
            let number = value
                .as_u64()
                .filter(|number| (minimum..=maximum).contains(number))
                .ok_or_else(|| {
                    format!("{name} must be an integer between {minimum} and {maximum}")
                })?;
            query.push(format!("{name}={number}"));
        }
    }
    Ok(format!(
        "/guilds/{guild}/messages/search?{}",
        query.join("&")
    ))
}

pub(super) fn payload_has_message(args: &Value) -> bool {
    !s(args, "content").trim().is_empty()
        || args["sticker_ids"]
            .as_array()
            .is_some_and(|ids| !ids.is_empty())
}

pub(crate) fn copy_sticker_ids(args: &Value, body: &mut Value) -> Result<(), String> {
    if let Some(value) = args.get("sticker_ids") {
        let ids = value
            .as_array()
            .filter(|ids| (1..=3).contains(&ids.len()))
            .ok_or("sticker_ids must contain 1 to 3 IDs")?;
        if !ids
            .iter()
            .all(|id| id.as_str().is_some_and(crate::platform::is_snowflake))
        {
            return Err("sticker_ids must contain Discord snowflakes".into());
        }
        body["sticker_ids"] = value.clone();
    }
    Ok(())
}

pub(super) fn phoenix_message_payload(args: &Value) -> Result<Value, String> {
    let mut payload = json!({});
    if let Some(content) = args.get("content") {
        let content = content.as_str().ok_or("content must be a string")?;
        payload["content"] = json!(content);
    }
    copy_sticker_ids(args, &mut payload)?;
    if let Some(reply) = args.get("reply_to") {
        let id = reply
            .as_str()
            .filter(|id| crate::platform::is_snowflake(id))
            .ok_or("reply_to must be a Discord snowflake")?;
        payload["message_reference"] = json!({"message_id": id});
    }
    if args["silent"].as_bool() == Some(true) {
        payload["flags"] = json!(4096);
    }
    Ok(payload)
}
