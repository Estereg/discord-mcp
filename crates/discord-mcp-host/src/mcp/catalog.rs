use std::collections::HashMap;
use std::sync::OnceLock;

use serde_json::{json, Value};

use super::toolsets::compact_tool_schema;
use super::validation::{channel_history_schema, guild_search_schema};

pub(super) struct ToolIndexEntry {
    pub(super) required: Vec<String>,
}

pub(super) struct ToolCatalog {
    pub(super) tools: Vec<Value>,
    pub(super) tools_compact: Vec<Value>,
    pub(super) tools_json: Vec<String>,
    pub(super) tools_compact_json: Vec<String>,
    pub(super) by_name: HashMap<String, ToolIndexEntry>,
}

pub(super) fn catalog() -> &'static ToolCatalog {
    static CATALOG: OnceLock<ToolCatalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let tools = build_tool_definitions();
        let mut by_name = HashMap::with_capacity(tools.len());
        for tool in &tools {
            let name = tool["name"].as_str().unwrap_or("");
            let required = tool
                .get("inputSchema")
                .and_then(|s| s.get("required"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            by_name.insert(name.to_owned(), ToolIndexEntry { required });
        }
        let tools_compact: Vec<Value> = tools.iter().map(compact_tool_schema).collect();
        let serialize_vec = |items: &[Value]| -> Vec<String> {
            items
                .iter()
                .map(|v| serde_json::to_string(v).expect("tool schema serialization is infallible"))
                .collect()
        };
        let tools_json = serialize_vec(&tools);
        let tools_compact_json = serialize_vec(&tools_compact);
        ToolCatalog {
            tools,
            tools_compact,
            tools_json,
            tools_compact_json,
            by_name,
        }
    })
}

pub(super) fn ensure_tool_annotations(mut tool: Value) -> Value {
    if tool.get("annotations").is_none() {
        let name = tool["name"].as_str().unwrap_or("");
        let destructive = matches!(
            name,
            "discord_delete"
                | "discord_rpc"
                | "phoenix_delete_guild_sticker"
                | "phoenix_delete_guild_emoji"
        );
        let read_only = !destructive
            && (name.contains("_list_")
                || name.contains("_search")
                || matches!(
                    name,
                    "discord_health"
                        | "discord_me"
                        | "discord_guilds"
                        | "discord_dms"
                        | "discord_relationships"
                        | "discord_online_friends"
                        | "discord_favorite_gifs"
                        | "discord_channels"
                        | "discord_roles"
                        | "discord_messages"
                        | "discord_profile"
                        | "discord_sql"
                        | "discord_events"
                        | "discord_voice_states"
                        | "discord_ai_tasks"
                        | "discord_mentions"
                        | "discord_sticker_packs"
                        | "discord_soundboard"
                        | "discord_cache_stats"
                        | "discord_cache_users"
                        | "discord_current_place"
                        | "discord_scan_guilds"
                        | "media_audio_devices"
                        | "media_video_devices"
                ));
        tool["annotations"] = json!({
            "readOnlyHint": read_only,
            "destructiveHint": destructive
        });
    }
    tool
}

pub fn tool_definitions() -> &'static [Value] {
    &catalog().tools
}

pub(super) fn tool_definitions_compact() -> &'static [Value] {
    &catalog().tools_compact
}

pub(super) fn tool_json(compact: bool) -> &'static [String] {
    let cat = catalog();
    if compact {
        &cat.tools_compact_json
    } else {
        &cat.tools_json
    }
}

fn build_tool_definitions() -> Vec<Value> {
    let mut tools = vec![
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
        json!({ "name": "discord_send", "description": "Send a message or stickers to a Discord channel", "inputSchema": { "type": "object", "properties": { "channel_id": { "type": "string" }, "content": { "type": "string" }, "reply_to": { "type": "string" }, "silent": { "type": "boolean" }, "sticker_ids":{"type":"array","minItems":1,"maxItems":3,"items":{"type":"string"}} }, "required": ["channel_id"], "anyOf":[{"required":["content"]},{"required":["sticker_ids"]}] } }),
        json!({ "name": "discord_edit", "description": "Edit a message in a Discord channel", "inputSchema": { "type": "object", "properties": { "channel_id": { "type": "string" }, "message_id": { "type": "string" }, "content": { "type": "string" } }, "required": ["channel_id", "message_id", "content"] } }),
        json!({ "name": "discord_delete", "description": "Delete a message in a Discord channel (requires confirm=true)", "inputSchema": { "type": "object", "properties": { "channel_id": { "type": "string" }, "message_id": { "type": "string" }, "confirm": { "type": "boolean" } }, "required": ["channel_id", "message_id"] } }),
        json!({ "name": "discord_react", "description": "Add a normal (type=0) or burst/super (type=1) reaction emoji to a message", "inputSchema": { "type": "object", "properties": { "channel_id": { "type": "string" }, "message_id": { "type": "string" }, "emoji": { "type": "string" }, "type": { "type": "integer", "enum": [0, 1] } }, "required": ["channel_id", "message_id", "emoji"] } }),
        json!({ "name": "discord_upload", "description": "Upload a local file to a Discord channel", "inputSchema": { "type": "object", "properties": { "channel_id": { "type": "string" }, "file": { "type": "string" }, "content": { "type": "string" }, "description": { "type": "string" } }, "required": ["channel_id", "file"] } }),
        json!({ "name": "discord_voice_message", "description": "Send an audio file as a native Discord voice message", "inputSchema": { "type": "object", "properties": { "channel_id": { "type": "string" }, "file": { "type": "string" } }, "required": ["channel_id", "file"] } }),
        json!({ "name": "discord_search", "description": "Search a page of messages through the Phoenix bridge", "inputSchema": guild_search_schema() }),
        json!({ "name": "discord_members_search", "description": "Search members in a Discord guild by username/query", "inputSchema": { "type": "object", "properties": { "guild_id": { "type": "string" }, "query": { "type": "string" }, "limit": { "type": "number" } }, "required": ["guild_id", "query"] } }),
        json!({ "name": "discord_member_edit", "description": "Edit a guild member (nick, mute, deaf, channel_id, timeout)", "inputSchema": { "type": "object", "properties": { "guild_id": { "type": "string" }, "user_id": { "type": "string" }, "patch": { "type": "object" } }, "required": ["guild_id", "user_id", "patch"] } }),
        json!({ "name": "discord_role_set", "description": "Add or remove a role on a guild member", "inputSchema": { "type": "object", "properties": { "guild_id": { "type": "string" }, "user_id": { "type": "string" }, "role_id": { "type": "string" }, "action": { "type": "string", "enum": ["add", "remove"] } }, "required": ["guild_id", "user_id", "role_id"] } }),
        json!({ "name": "discord_profile", "description": "Fetch a Discord user's full profile", "inputSchema": { "type": "object", "properties": { "user_id": { "type": "string" }, "guild_id": { "type": "string" } }, "required": ["user_id"] } }),
        json!({ "name": "discord_sql", "description": "Run a read-only SQL query against Discord Phoenix's local SQLite cache", "inputSchema": { "type": "object", "properties": { "query": { "type": "string" }, "args": { "type": "array", "items": { "type": "string" } } }, "required": ["query"] } }),
        json!({ "name": "discord_events", "description": "Read recent live Discord Gateway events", "inputSchema": { "type": "object", "properties": { "limit": { "type": "number" }, "event": { "type": "string" } } } }),
        json!({ "name": "discord_voice_states", "description": "List live tracked voice states from Gateway events", "inputSchema": { "type": "object", "properties": { "guild_id": { "type": "string" }, "user_id": { "type": "string" } } } }),
        json!({ "name": "discord_ai_tasks", "description": "List AI prompt tasks triggered by hovering a message in Discord", "inputSchema": { "type": "object", "properties": { "status": { "type": "string", "enum": ["pending", "running", "done", "error", "cancelled"] }, "limit": { "type": "number" } } } }),
        json!({ "name": "discord_ai_reply", "description": "Submit an AI translation/answer for a Discord AI task inline below the original message", "inputSchema": { "type": "object", "properties": { "task_id": { "type": "string" }, "result": { "type": "string" }, "label": { "type": "string" } }, "required": ["task_id", "result"] } }),
        json!({ "name": "discord_message_note", "description": "Display a non-destructive inline note below any Discord message", "inputSchema": { "type": "object", "properties": { "message_id": { "type": "string" }, "text": { "type": "string" } }, "required": ["message_id", "text"] } }),
        json!({ "name": "discord_rpc", "description": "Execute any Discord REST or Sunbird plugin RPC call (mutating methods require confirm=true)", "inputSchema": { "type": "object", "properties": { "method": { "type": "string" }, "path": { "type": "string" }, "body": {}, "confirm": { "type": "boolean" } }, "required": ["method", "path"] } }),
        json!({ "name": "media_audio_devices", "description": "List audio sinks and sources", "inputSchema": { "type": "object", "properties": {} } }),
        json!({ "name": "media_virtual_mic", "description": "Create, inspect, or stop the virtual microphone", "inputSchema": { "type": "object", "properties": { "action": { "type": "string", "enum": ["create", "stop", "status"] } }, "required": ["action"] } }),
        json!({ "name": "media_record_audio", "description": "Record local audio", "inputSchema": { "type": "object", "properties": { "seconds": { "type": "number" }, "target": { "type": "string" }, "format": { "type": "string", "enum": ["wav", "ogg"] } } } }),
        json!({ "name": "media_play_to_call", "description": "Play an audio file or spoken text into the connected DM call (Linux). Answers as soon as playback starts", "inputSchema": { "type": "object", "properties": { "file": { "type": "string", "description": "A wav, ogg or flac file inside the call audio folder. Supply either file or text" }, "text": { "type": "string", "maxLength": 2000, "description": "Words for the configured speech command" } } }, "annotations": { "readOnlyHint": false, "destructiveHint": false } }),
        json!({ "name": "phoenix_start_dm_call", "description": "Ring one allowed person in a private voice call from the configured account. Answers once Discord was told to call; follow it with phoenix_dm_call_status", "inputSchema": { "type": "object", "properties": { "recipient_id": { "type": "string", "pattern": "^[0-9]{15,22}$", "description": "User ID listed in DISCORD_MCP_CALL_RECIPIENTS" }, "confirm": { "type": "boolean", "const": true, "description": "Must be true: this rings a real person" }, "ring_timeout_seconds": { "type": "integer", "minimum": 5, "maximum": 60, "default": 30 }, "text": { "type": "string", "maxLength": 2000, "description": "Words for the configured speech command to say as soon as the person answers (Linux). Nobody is called when they cannot be spoken" }, "file": { "type": "string", "description": "A wav, ogg or flac file inside the call audio folder to play instead of text" }, "hang_up_after": { "type": "boolean", "default": false, "description": "Hang up once the text or file was played" } }, "required": ["recipient_id", "confirm"] }, "annotations": { "readOnlyHint": false, "destructiveHint": true } }),
        json!({ "name": "phoenix_dm_call_status", "description": "Read the call in a DM: idle, opening, ringing, connected, ended, declined, no_answer or failed, with its participants and duration", "inputSchema": { "type": "object", "properties": { "channel_id": { "type": "string", "pattern": "^[0-9]{15,22}$" } }, "required": ["channel_id"] }, "annotations": { "readOnlyHint": true, "destructiveHint": false } }),
        json!({ "name": "phoenix_end_dm_call", "description": "Hang up the call started in a DM, or stop its ringing", "inputSchema": { "type": "object", "properties": { "channel_id": { "type": "string", "pattern": "^[0-9]{15,22}$" } }, "required": ["channel_id"] }, "annotations": { "readOnlyHint": false, "destructiveHint": false } }),
        json!({ "name": "media_screenshot", "description": "Capture a desktop screenshot (fullscreen|activewindow|windowundercursor)", "inputSchema": { "type": "object", "properties": { "mode": { "type": "string", "enum": ["fullscreen", "activewindow", "windowundercursor"] } } } }),
        json!({ "name": "media_video_devices", "description": "List local video/camera devices", "inputSchema": { "type": "object", "properties": {} } }),
        json!({ "name": "discord_forward", "description": "Forward an existing message to another channel", "inputSchema": { "type": "object", "properties": { "channel_id": { "type": "string" }, "source_channel_id": { "type": "string" }, "message_id": { "type": "string" }, "source_guild_id": { "type": "string" } }, "required": ["channel_id", "source_channel_id", "message_id"] } }),
        json!({ "name": "discord_poll", "description": "Create a native Discord poll in a channel", "inputSchema": { "type": "object", "properties": { "channel_id": { "type": "string" }, "question": { "type": "string" }, "options": { "type": "array", "items": { "type": "string" } }, "hours": { "type": "number" } }, "required": ["channel_id", "question", "options"] } }),
        json!({ "name": "discord_threads_search", "description": "Search active or archived threads in a channel or forum", "inputSchema": { "type": "object", "properties": { "channel_id": { "type": "string" }, "archived": { "type": "boolean" }, "name": { "type": "string" }, "sort_by": { "type": "string", "enum": ["last_message_time", "archive_time", "creation_time"] }, "sort_order": { "type": "string", "enum": ["desc", "asc"] }, "tag": { "type": "array", "items": { "type": "string" } }, "limit": { "type": "integer", "minimum": 1, "maximum": 25 }, "offset": { "type": "integer", "minimum": 0 } }, "required": ["channel_id"] } }),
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
    ];
    tools.extend(crate::discord_reads::definitions());
    tools.extend(crate::expressions::definitions());
    tools.extend(crate::phoenix_client::definitions().iter().cloned());
    tools.extend([
        json!({"name":"phoenix_list_channel_pins","description":"Read a page of channel pins through the Phoenix bridge","inputSchema": channel_history_schema(50, false)}),
        json!({"name":"phoenix_list_archived_threads","description":"Read a page of archived threads through the Phoenix bridge","inputSchema": channel_history_schema(100, true)}),
    ]);
    tools.into_iter().map(ensure_tool_annotations).collect()
}
