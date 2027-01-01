use std::sync::Arc;
use std::time::Duration;

use reqwest::Method;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::platform::{shared_local_http_client, MAX_HTTP_RESPONSE_BYTES};

use super::protocol::paginate_tools;
use super::toolsets::tool_matches_toolset;
use super::validation::phoenix_message_payload;
use super::*;

#[test]
fn guild_search_builds_paginated_route() {
    let query = json!({
        "guild_id": "123456789012345678", "content": "cat & dog",
        "author_id":"223456789012345678", "offset":25, "limit":25
    });
    assert_eq!(guild_search_path(&query).unwrap(),
            "/guilds/123456789012345678/messages/search?author_id=223456789012345678&content=cat%20%26%20dog&limit=25&offset=25");
    assert!(guild_search_path(&json!({"guild_id": "123456789012345678", "offset": 9976})).is_err());
    let tool = tool_definitions()
        .iter()
        .find(|tool| tool["name"] == "discord_search")
        .unwrap();
    assert_eq!(tool["inputSchema"]["properties"]["offset"]["maximum"], 9975);
}

#[test]
fn phoenix_uses_discord_message_fields_and_reports_upstream_errors() {
    let payload = phoenix_message_payload(&json!({
        "content":"reply", "reply_to":"123456789012345678", "silent":true
    }))
    .unwrap();
    assert_eq!(
        payload,
        json!({"content":"reply","flags":4096,"message_reference":{"message_id":"123456789012345678"}})
    );
    let status = reqwest::StatusCode::OK;
    for result in [
        json!({"ok": false, "error": "Phoenix failed"}),
        json!({"ok": true, "status": 403, "body": "{\"message\":\"Missing Access\"}"}),
        json!({"ok": true, "status": 202, "body": "{\"retry_after\":2}"}),
    ] {
        assert!(check_bridge_response(status, &json!({"ok":true,"result":result})).is_err());
    }
    assert!(check_bridge_response(status, &json!({"ok":true,"result":{"status":204}})).is_ok());
}

#[test]
fn exposes_all_mcp_tools() {
    let tools = tool_definitions();
    assert_eq!(tools.len(), 303);
    let unique: std::collections::HashSet<_> = tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(unique.len(), tools.len());
    assert!(tools.iter().any(|t| t["name"] == "phoenix_get_guild"));
    assert!(tools
        .iter()
        .any(|t| t["name"] == "phoenix_create_automod_rule"));
    assert!(tools.iter().any(|t| t["name"] == "discord_health"));
    assert!(tools.iter().any(|t| t["name"] == "discord_ai_tasks"));
    assert!(tools.iter().any(|t| t["name"] == "discord_scan_guilds"));
}

#[test]
fn supported_history_routes_preserve_pagination() {
    let id = "123456789012345678";
    assert_eq!(
        channel_history_path(
            &json!({"channel_id":id,"before":"2026-12-01T01:00:00+00:00","limit":25}),
            false
        )
        .unwrap(),
        format!("/channels/{id}/messages/pins?limit=25&before=2026-12-01T01%3A00%3A00%2B00%3A00")
    );
    assert_eq!(
        channel_history_path(
            &json!({"channel_id":id,"visibility":"joined_private","before":id}),
            true
        )
        .unwrap(),
        format!("/channels/{id}/users/@me/threads/archived/private?limit=50&before={id}")
    );
    assert!(channel_history_path(&json!({"channel_id":id,"limit":51}), false).is_err());
    assert!(channel_history_path(
        &json!({"channel_id":id,"visibility":"joined_private","before":"2026"}),
        true
    )
    .is_err());
}

#[test]
fn exposes_resources_and_prompts() {
    let resources = resource_definitions();
    assert_eq!(resources.len(), 3);
    assert!(resources.iter().all(|resource| resource["uri"].is_string()));
    assert_eq!(resource_template_definitions().len(), 1);
    assert_eq!(prompt_definitions().len(), 2);

    let (_, default_digest) = prompt_messages(
        "channel_digest",
        &json!({ "channel_id": "123", "limit": "100" }),
    )
    .unwrap();
    let default_text = default_digest[0]["content"]["text"].as_str().unwrap();
    assert!(default_text.contains("123"));
    assert!(default_text.contains("in English"));

    let (_, custom_digest) = prompt_messages(
        "channel_digest",
        &json!({ "channel_id": "123", "focus": "deadlines", "language": "Spanish", "limit": 25 }),
    )
    .unwrap();
    let custom_text = custom_digest[0]["content"]["text"].as_str().unwrap();
    assert!(custom_text.contains("in Spanish"));
    assert!(custom_text.contains("deadlines"));

    let (_, analysis) = prompt_messages(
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
        "discord://channels/123456789012345678/messages"
    ));
    assert!(uri_is_safe_for_test(
        "discord://channels/123456789012345678/messages?limit=50"
    ));
    assert!(!uri_is_safe_for_test(
        "discord://other/123456789012345678/messages"
    ));
    assert!(!uri_is_safe_for_test(
        "discord://channels/123456789012345678/../../etc"
    ));
    assert!(!uri_is_safe_for_test(
        "discord://channels/123456789012345678/messages/extra"
    ));
    assert!(!uri_is_safe_for_test("discord://channels/abc/messages"));
}

#[test]
fn validates_required_tool_arguments_and_rpc_paths() {
    assert!(validate_tool_arguments("discord_health", &json!({})).is_ok());
    assert!(validate_tool_arguments(
        "discord_send",
        &json!({
            "channel_id": "123"
        })
    )
    .is_err());
    assert!(validate_tool_arguments(
        "discord_rpc",
        &json!({
            "method": "GET",
            "path": "/channels/123"
        })
    )
    .is_ok());
    assert!(validate_tool_arguments(
        "discord_rpc",
        &json!({
            "method": "TRACE",
            "path": "/channels/123"
        })
    )
    .is_err());
    assert!(validate_tool_arguments(
        "discord_delete",
        &json!({"channel_id": "123", "message_id": "456"})
    )
    .is_err());
    assert!(validate_tool_arguments(
        "discord_delete",
        &json!({"channel_id": "123", "message_id": "456", "confirm": true})
    )
    .is_ok());
    assert!(validate_tool_arguments(
        "discord_rpc",
        &json!({
            "method": "GET",
            "path": "/channels/../users"
        })
    )
    .is_err());
    assert!(bridge_tool_request(
            "discord_react",
            &json!({"channel_id": "123456789012345678", "message_id": "123456789012345678", "emoji": "🔥", "type": 2})
        )
        .is_err());
    assert!(bridge_tool_request(
        "discord_threads_search",
        &json!({"channel_id": "123456789012345678", "tag": ["bad"]})
    )
    .is_err());
}

#[test]
fn negotiates_supported_legacy_protocol_versions() {
    assert_eq!(
        negotiated_protocol_version(&json!({
            "protocolVersion": "2025-11-25"
        })),
        "2025-11-25"
    );
    assert_eq!(
        negotiated_protocol_version(&json!({
            "protocolVersion": "2025-06-18"
        })),
        "2025-06-18"
    );
    assert_eq!(
        negotiated_protocol_version(&json!({
            "protocolVersion": "2025-03-26"
        })),
        "2025-03-26"
    );
    assert_eq!(
        negotiated_protocol_version(&json!({
            "protocolVersion": "2024-11-05"
        })),
        "2024-11-05"
    );
    assert_eq!(
        negotiated_protocol_version(&json!({
            "protocolVersion": "unsupported"
        })),
        "2025-11-25"
    );
}

fn uri_is_safe_for_test(uri: &str) -> bool {
    let Some(rest) = uri.strip_prefix("discord://channels/") else {
        return false;
    };
    let Some((channel, tail)) = rest.split_once("/messages") else {
        return false;
    };
    (tail.is_empty() || tail.starts_with('?')) && crate::platform::is_snowflake(channel)
}

#[test]
fn phoenix_tool_catalog_exposes_303_annotated_tools() {
    let tools = tool_definitions();
    assert_eq!(tools.len(), 303);
    assert!(tools.iter().any(|t| t["name"] == "discord_health"));
    assert!(tools.iter().any(|t| t["name"] == "media_screenshot"));
    assert!(tools.iter().any(|t| t["name"] == "phoenix_host_info"));
    assert!(!tools.iter().any(|t| t["name"] == "discord_get_guild"));
    assert!(!tools.iter().any(|t| t["name"] == "discord_oauth_authorize"));
    for tool in tools {
        assert!(tool["annotations"]["readOnlyHint"].is_boolean());
        assert!(tool["annotations"]["destructiveHint"].is_boolean());
    }
}

#[test]
fn call_tools_reach_only_their_own_bridge_routes() {
    let id = "123456789012345678";
    let start = json!({
        "recipient_id": id, "confirm": true, "ring_timeout_seconds": 10,
        "text": "hello", "hang_up_after": true,
    });
    for (name, args, method, path, body) in [
        (
            "phoenix_start_dm_call",
            start.clone(),
            Method::POST,
            "/discord/calls".to_owned(),
            Some(start),
        ),
        (
            "phoenix_dm_call_status",
            json!({"channel_id": id}),
            Method::GET,
            format!("/discord/calls/{id}"),
            None,
        ),
        (
            "phoenix_end_dm_call",
            json!({"channel_id": id}),
            Method::DELETE,
            format!("/discord/calls/{id}"),
            None,
        ),
        (
            "media_play_to_call",
            json!({"text": "hello"}),
            Method::POST,
            "/audio/play-to-call".to_owned(),
            Some(json!({"text": "hello"})),
        ),
    ] {
        assert_eq!(validate_tool_arguments(name, &args), Ok(()), "{name}");
        let (got_method, got_path, got_body, _) = bridge_tool_request(name, &args).unwrap();
        assert_eq!((got_method, got_path, got_body), (method, path, body));
    }
}

#[test]
fn call_tools_refuse_bad_arguments_before_the_bridge() {
    let id = "123456789012345678";
    for args in [
        json!({"recipient_id": id}),
        json!({"recipient_id": id, "confirm": false}),
        json!({"recipient_id": id, "confirm": "true"}),
        json!({"confirm": true}),
    ] {
        assert!(
            validate_tool_arguments("phoenix_start_dm_call", &args).is_err(),
            "{args}"
        );
    }
    let bad = json!({"recipient_id": "../rpc", "confirm": true});
    assert!(bridge_tool_request("phoenix_start_dm_call", &bad).is_err());
    for name in ["phoenix_dm_call_status", "phoenix_end_dm_call"] {
        assert!(validate_tool_arguments(name, &json!({})).is_err());
        assert!(bridge_tool_request(name, &json!({"channel_id": "../rpc"})).is_err());
    }
}

#[test]
fn call_tools_say_what_they_change_and_follow_their_toolsets() {
    for (name, read_only, destructive, toolset) in [
        ("phoenix_start_dm_call", false, true, "voice"),
        ("phoenix_dm_call_status", true, false, "voice"),
        ("phoenix_end_dm_call", false, false, "voice"),
        ("media_play_to_call", false, false, "media"),
    ] {
        let tool = tool_definitions()
            .iter()
            .find(|tool| tool["name"] == name)
            .unwrap_or_else(|| panic!("{name} is missing"));
        assert_eq!(tool["annotations"]["readOnlyHint"], read_only, "{name}");
        assert_eq!(
            tool["annotations"]["destructiveHint"], destructive,
            "{name}"
        );
        assert!(tool_matches_toolset(name, toolset), "{name}");
        assert!(!tool_matches_toolset(name, "core"), "{name}");
    }
}

#[tokio::test]
async fn mcp_protocol_methods_cover_lifecycle_logging_completions_and_errors() {
    let _env_guard = crate::platform::ENV_LOCK.lock().await;
    let init = handle_mcp_request(json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": { "protocolVersion": "2025-11-25" }
    }))
    .await;
    assert_eq!(init["result"]["protocolVersion"], "2025-11-25");
    assert!(init["result"]["capabilities"]["logging"].is_object());
    assert!(init["result"]["capabilities"]["completions"].is_object());

    let discover = handle_mcp_request(json!({
        "jsonrpc": "2.0", "id": 2, "method": "server/discover"
    }))
    .await;
    assert_eq!(
        discover["result"]["supportedVersions"]
            .as_array()
            .unwrap()
            .len(),
        4
    );

    let ping = handle_mcp_request(json!({"jsonrpc": "2.0", "id": "p1", "method": "ping"})).await;
    assert_eq!(ping["result"], json!({}));

    let log_ok = handle_mcp_request(json!({
        "jsonrpc": "2.0", "id": 3, "method": "logging/setLevel",
        "params": { "level": "warning" }
    }))
    .await;
    assert_eq!(log_ok["result"], json!({}));

    let log_bad = handle_mcp_request(json!({
        "jsonrpc": "2.0", "id": 4, "method": "logging/setLevel",
        "params": { "level": "verbose" }
    }))
    .await;
    assert_eq!(log_bad["error"]["code"], -32602);

    let comp_prompt = handle_mcp_request(json!({
        "jsonrpc": "2.0", "id": 5, "method": "completion/complete",
        "params": {
            "ref": { "type": "ref/prompt", "name": "channel_digest" },
            "argument": { "name": "language", "value": "sp" }
        }
    }))
    .await;
    assert_eq!(
        comp_prompt["result"]["completion"]["values"],
        json!(["Spanish"])
    );

    let comp_res = handle_mcp_request(json!({
            "jsonrpc": "2.0", "id": 6, "method": "completion/complete",
            "params": {
                "ref": { "type": "ref/resource", "uri": "discord://channels/{channel_id}/messages?limit={limit}" },
                "argument": { "name": "limit", "value": "5" }
            }
        }))
        .await;
    assert_eq!(comp_res["result"]["completion"]["values"], json!(["50"]));

    let bad_cursor = handle_mcp_request(json!({
        "jsonrpc": "2.0", "id": 7, "method": "tools/list",
        "params": { "cursor": "not-a-number" }
    }))
    .await;
    assert_eq!(bad_cursor["error"]["code"], -32602);

    let unknown_method = handle_mcp_request(json!({
        "jsonrpc": "2.0", "id": 8, "method": "does/not/exist"
    }))
    .await;
    assert_eq!(unknown_method["error"]["code"], -32601);

    let invalid_req =
        handle_mcp_request(json!({"jsonrpc": "1.0", "id": 9, "method": "ping"})).await;
    assert_eq!(invalid_req["error"]["code"], -32600);

    let bad_call = handle_mcp_request(json!({
        "jsonrpc": "2.0", "id": 10, "method": "tools/call",
        "params": { "name": "discord_send", "arguments": { "channel_id": "123" } }
    }))
    .await;
    assert_eq!(bad_call["result"]["isError"], true);
}

#[tokio::test]
async fn exercises_all_phoenix_tools_resources_prompts_and_pagination_via_mcp() {
    let _env_guard = crate::platform::ENV_LOCK.lock().await;
    use axum::{Json, Router};
    let app = Router::new().fallback(|| async {
        Json(json!({"ok": true, "result": {"status": 200, "body": "{\"ok\":true}"}}))
    });
    let server = crate::platform::TestServer::spawn(app).await;
    let mut env_guard = crate::platform::EnvGuard::new();
    env_guard.set("SUNBIRD_ORCA_BRIDGE", &server.base_url);
    env_guard.set(
        "ORCA_BRIDGE_TOKEN",
        "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    );

    // Pagination via MCP_TOOLS_PAGE_SIZE including final page and out-of-range cursor
    env_guard.set("MCP_TOOLS_PAGE_SIZE", "200");
    let p1 = handle_mcp_request(json!({"jsonrpc":"2.0","id":1,"method":"tools/list"})).await;
    assert_eq!(p1["result"]["tools"].as_array().unwrap().len(), 200);
    let cursor = p1["result"]["nextCursor"].as_str().unwrap().to_owned();
    let p2 = handle_mcp_request(
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{"cursor":cursor}}),
    )
    .await;
    assert_eq!(p2["result"]["tools"].as_array().unwrap().len(), 103);
    assert!(p2["result"].get("nextCursor").is_none());
    let p_oor = handle_mcp_request(
        json!({"jsonrpc":"2.0","id":21,"method":"tools/list","params":{"cursor":"99999"}}),
    )
    .await;
    assert_eq!(p_oor["error"]["code"], -32602);
    env_guard.remove("MCP_TOOLS_PAGE_SIZE");

    // Resources and prompts list/read/get
    assert_eq!(
        handle_mcp_request(json!({"jsonrpc":"2.0","id":3,"method":"resources/list"})).await
            ["result"]["resources"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        handle_mcp_request(json!({"jsonrpc":"2.0","id":4,"method":"resources/templates/list"}))
            .await["result"]["resourceTemplates"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        handle_mcp_request(json!({"jsonrpc":"2.0","id":5,"method":"prompts/list"})).await["result"]
            ["prompts"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    for uri in [
        "discord://current-place",
        "discord://health",
        "discord://phoenix/events",
        "discord://channels/123456789012345678/messages",
        "discord://channels/123456789012345678/messages?foo=bar&limit=bad",
        "discord://channels/123456789012345678/messages?limit=10",
    ] {
        let r = handle_mcp_request(
            json!({"jsonrpc":"2.0","id":6,"method":"resources/read","params":{"uri":uri}}),
        )
        .await;
        assert!(r["result"]["contents"][0]["text"].is_string(), "uri {uri}");
    }
    assert_eq!(
            handle_mcp_request(
                json!({"jsonrpc":"2.0","id":7,"method":"resources/read","params":{"uri":"discord://unknown"}})
            )
            .await["error"]["code"],
            -32002
        );
    assert!(
            handle_mcp_request(
                json!({"jsonrpc":"2.0","id":8,"method":"prompts/get","params":{"name":"channel_digest","arguments":{"channel_id":"123"}}})
            )
            .await["result"]["messages"]
                .is_array()
        );
    assert_eq!(
        handle_mcp_request(
            json!({"jsonrpc":"2.0","id":9,"method":"prompts/get","params":{"name":"missing"}})
        )
        .await["error"]["code"],
        -32602
    );

    // Exercise every Phoenix and media tool through handle_mcp_request
    let gid = "123456789012345678";
    let cid = "223456789012345678";
    let mid = "323456789012345678";
    let uid = "423456789012345678";
    let rid = "523456789012345678";

    let calls: Vec<(&str, Value)> = vec![
        ("discord_health", json!({})),
        ("discord_me", json!({})),
        ("discord_guilds", json!({})),
        ("discord_dms", json!({})),
        ("discord_relationships", json!({})),
        ("discord_online_friends", json!({})),
        ("discord_favorite_gifs", json!({})),
        ("discord_channels", json!({"guild_id": gid})),
        ("discord_roles", json!({"guild_id": gid})),
        ("discord_messages", json!({"channel_id": cid, "limit": 10})),
        ("discord_send", json!({"channel_id": cid, "content": "hi"})),
        (
            "discord_send",
            json!({"channel_id": cid, "sticker_ids": [mid]}),
        ),
        (
            "discord_edit",
            json!({"channel_id": cid, "message_id": mid, "content": "ed"}),
        ),
        (
            "discord_delete",
            json!({"channel_id": cid, "message_id": mid, "confirm": true}),
        ),
        (
            "discord_react",
            json!({"channel_id": cid, "message_id": mid, "emoji": "🔥"}),
        ),
        (
            "discord_upload",
            json!({"channel_id": cid, "file": "/tmp/x.png"}),
        ),
        (
            "discord_voice_message",
            json!({"channel_id": cid, "file": "/tmp/x.ogg"}),
        ),
        (
            "discord_react",
            json!({"channel_id": cid, "message_id": mid, "emoji": "🔥", "type": 1}),
        ),
        (
            "discord_threads_search",
            json!({"channel_id": cid, "archived": true, "name": "bug", "sort_by": "last_message_time", "sort_order": "desc", "tag": [rid], "limit": 10, "offset": 5}),
        ),
        (
            "discord_threads_search",
            json!({"channel_id": cid, "sort_by": "invalid", "sort_order": "invalid"}),
        ),
        (
            "discord_search",
            json!({"guild_id": gid, "content": "test"}),
        ),
        (
            "discord_members_search",
            json!({"guild_id": gid, "query": "alice"}),
        ),
        (
            "discord_member_edit",
            json!({"guild_id": gid, "user_id": uid, "patch": {"nick": "a"}}),
        ),
        (
            "discord_role_set",
            json!({"guild_id": gid, "user_id": uid, "role_id": rid}),
        ),
        (
            "discord_role_set",
            json!({"guild_id": gid, "user_id": uid, "role_id": rid, "action": "add"}),
        ),
        (
            "discord_role_set",
            json!({"guild_id": gid, "user_id": uid, "role_id": rid, "action": "remove"}),
        ),
        ("discord_profile", json!({"user_id": uid, "guild_id": gid})),
        ("discord_profile", json!({"user_id": uid})),
        ("discord_sql", json!({"query": "SELECT 1"})),
        ("discord_events", json!({"limit": 5, "event": "READY"})),
        ("discord_events", json!({})),
        (
            "discord_voice_states",
            json!({"guild_id": gid, "user_id": uid}),
        ),
        ("discord_voice_states", json!({})),
        ("discord_ai_tasks", json!({"status": "done", "limit": 5})),
        ("discord_ai_tasks", json!({})),
        (
            "discord_ai_reply",
            json!({"task_id": "t1", "result": "ok", "label": "AI"}),
        ),
        ("discord_ai_reply", json!({"task_id": "t1", "result": "ok"})),
        (
            "discord_message_note",
            json!({"message_id": mid, "text": "note"}),
        ),
        (
            "discord_rpc",
            json!({"method": "GET", "path": "/users/@me"}),
        ),
        ("media_audio_devices", json!({})),
        ("media_virtual_mic", json!({"action": "create"})),
        ("media_virtual_mic", json!({"action": "status"})),
        ("media_virtual_mic", json!({"action": "stop"})),
        ("media_record_audio", json!({"seconds": 2})),
        (
            "phoenix_start_dm_call",
            json!({"recipient_id": uid, "confirm": true}),
        ),
        ("phoenix_dm_call_status", json!({"channel_id": cid})),
        ("phoenix_end_dm_call", json!({"channel_id": cid})),
        ("media_play_to_call", json!({"file": "hello.wav"})),
        ("media_screenshot", json!({"mode": "fullscreen"})),
        ("media_screenshot", json!({})),
        ("media_video_devices", json!({})),
        (
            "discord_forward",
            json!({"channel_id": cid, "source_channel_id": cid, "message_id": mid}),
        ),
        (
            "discord_poll",
            json!({"channel_id": cid, "question": "Q?", "options": ["A", "B"], "hours": 24}),
        ),
        (
            "discord_poll",
            json!({"channel_id": cid, "question": "Q?", "options": ["A", "B"]}),
        ),
        (
            "discord_threads_search",
            json!({"channel_id": cid, "archived": true}),
        ),
        (
            "discord_forum_post",
            json!({"channel_id": cid, "name": "Post", "content": "Body"}),
        ),
        ("discord_mentions", json!({"limit": 10})),
        ("discord_gif_search", json!({"query": "cat", "limit": 5})),
        ("discord_sticker_packs", json!({})),
        ("discord_soundboard", json!({})),
        ("discord_soundboard", json!({"guild_id": gid})),
        ("discord_cache_stats", json!({})),
        (
            "discord_cache_users",
            json!({"query": "alice", "limit": 10}),
        ),
        ("discord_ui_toast", json!({"text": "hello"})),
        ("discord_current_place", json!({})),
        ("discord_scan_guilds", json!({"query": "hi"})),
        ("phoenix_list_channel_pins", json!({"channel_id": cid})),
        ("phoenix_list_archived_threads", json!({"channel_id": cid})),
        ("phoenix_get_user", json!({"user_id": uid})),
        (
            "phoenix_get_guild_sticker",
            json!({"guild_id": gid, "sticker_id": mid}),
        ),
        ("phoenix_host_info", json!({})),
        ("phoenix_get_guild", json!({"guild_id": gid})),
    ];

    for (name, args) in calls {
        let res = handle_mcp_request(json!({
            "jsonrpc": "2.0", "id": 100, "method": "tools/call",
            "params": { "name": name, "arguments": args }
        }))
        .await;
        assert!(
            res["result"].get("isError") != Some(&json!(true)),
            "tool {name} returned error: {res}"
        );
    }

    // Omitted arguments default to an empty object
    let omitted_args = handle_mcp_request(json!({
        "jsonrpc": "2.0", "id": 102, "method": "tools/call",
        "params": { "name": "discord_health" }
    }))
    .await;
    assert!(omitted_args["result"].get("isError") != Some(&json!(true)));

    // Validation error branches
    for (name, args) in [
        (
            "discord_delete",
            json!({"channel_id": cid, "message_id": mid}),
        ),
        (
            "discord_rpc",
            json!({"method": "DELETE", "path": "/channels/12345678901234567"}),
        ),
        ("discord_channels", json!({"guild_id": null})),
        ("discord_channels", json!({"guild_id": "../bad"})),
        (
            "phoenix_list_channel_pins",
            json!({"channel_id": cid, "limit": 999}),
        ),
        (
            "discord_search",
            json!({"guild_id": gid, "content": "ok", "offset": 99_999}),
        ),
        (
            "discord_send",
            json!({"channel_id": cid, "sticker_ids": []}),
        ),
        ("discord_rpc", json!({"method": "GET", "path": "users/@me"})),
        (
            "discord_rpc",
            json!({"method": "GET", "path": "/users/\nme"}),
        ),
        (
            "discord_delete",
            json!({"channel_id": cid, "message_id": mid, "confirm": false}),
        ),
        (
            "discord_poll",
            json!({"channel_id": cid, "question": "Q?", "options": "not-an-array"}),
        ),
        (
            "discord_poll",
            json!({"channel_id": cid, "question": "Q?", "options": ["only-one"]}),
        ),
        (
            "discord_poll",
            json!({"channel_id": cid, "question": "Q?", "options": ["1","2","3","4","5","6","7","8","9","10","11"]}),
        ),
        (
            "discord_poll",
            json!({"channel_id": cid, "question": "Q?", "options": ["A", "   "]}),
        ),
        (
            "discord_poll",
            json!({"channel_id": cid, "question": "Q?", "options": ["A", "B"], "hours": 9999}),
        ),
        (
            "discord_role_set",
            json!({"guild_id": gid, "user_id": uid, "role_id": rid, "action": "bad"}),
        ),
        ("media_virtual_mic", json!({"action": "bad"})),
        ("phoenix_start_dm_call", json!({"recipient_id": uid})),
        ("media_screenshot", json!({"mode": "bad"})),
        ("media_screenshot", json!({"mode": 123})),
        ("discord_ai_tasks", json!({"status": "bogus"})),
        (
            "discord_react",
            json!({"channel_id": cid, "message_id": mid, "emoji": ".."}),
        ),
        (
            "discord_forward",
            json!({"channel_id": cid, "source_channel_id": cid, "message_id": mid, "source_guild_id": "bad"}),
        ),
        (
            "discord_rpc",
            json!({"method": "GET", "path": "/users/%2e%2e/me"}),
        ),
    ] {
        let res = handle_mcp_request(json!({
            "jsonrpc": "2.0", "id": 101, "method": "tools/call",
            "params": { "name": name, "arguments": args }
        }))
        .await;
        assert_eq!(res["result"]["isError"], true, "expected error for {name}");
    }

    drop(env_guard);
    server.shutdown().await;
}

#[tokio::test]
async fn covers_stdio_loop_and_response_helpers() {
    let _env_guard = crate::platform::ENV_LOCK.lock().await;
    let mut env_guard = crate::platform::EnvGuard::new();

    let tmp_cfg = std::env::temp_dir().join(format!("discord-mcp-stdio-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&tmp_cfg).unwrap();
    env_guard.set("SUNBIRD_ORCA_CONFIG_DIR", &tmp_cfg);

    let listed =
        handle_mcp_request(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})).await;
    assert_eq!(listed["result"]["tools"].as_array().unwrap().len(), 303);

    let bad_cursor_type = handle_mcp_request(
        json!({"jsonrpc": "2.0", "id": 16, "method": "tools/list", "params": {"cursor": 123}}),
    )
    .await;
    assert_eq!(bad_cursor_type["error"]["code"], -32602);

    // unwrap_discord, check_bridge_response, valid_id, and helper validation edge cases
    assert_eq!(
        unwrap_discord(json!({"result": {"status": 200, "body": "plain-text"}})),
        json!({"status": 200, "body": "plain-text"})
    );
    assert_eq!(
        unwrap_discord(json!({"result": {"id": "1"}})),
        json!({"id": "1"})
    );
    assert_eq!(unwrap_discord(json!({"ok": true})), json!({"ok": true}));
    assert!(check_bridge_response(
        reqwest::StatusCode::INTERNAL_SERVER_ERROR,
        &json!({"ok": false})
    )
    .unwrap_err()
    .contains("Bridge HTTP 500"));
    assert!(check_bridge_response(
        reqwest::StatusCode::OK,
        &json!({"ok": false, "error": "nope"})
    )
    .unwrap_err()
    .contains("nope"));
    assert!(check_bridge_response(
        reqwest::StatusCode::OK,
        &json!({"ok": true, "result": {"ok": false, "error": "plugin down"}})
    )
    .unwrap_err()
    .contains("plugin down"));
    assert!(check_bridge_response(
            reqwest::StatusCode::OK,
            &json!({"ok": true, "result": {"status": 429, "body": "{\"message\":\"rate limited\",\"retry_after\":2.5}"}})
        )
        .unwrap_err()
        .contains("retry_after: 2.5s"));

    assert!(!is_valid_jsonrpc_id(&json!(1.5)));
    assert!(!is_valid_jsonrpc_id(&json!(true)));
    assert!(is_valid_jsonrpc_id(&json!(1)));
    assert!(is_valid_jsonrpc_id(&json!("abc")));

    assert!(prompt_messages(
        "message_analysis",
        &json!({"message": "", "instruction": "x"})
    )
    .is_err());

    let id = "123456789012345678";
    assert!(channel_history_path(&json!({"channel_id": "bad"}), false).is_err());
    assert!(channel_history_path(&json!({"channel_id": id, "visibility": 123}), true).is_err());
    assert_eq!(
        channel_history_path(&json!({"channel_id": id, "visibility": "private"}), true).unwrap(),
        format!("/channels/{id}/threads/archived/private?limit=50")
    );
    assert!(channel_history_path(&json!({"channel_id": id, "visibility": "nope"}), true).is_err());
    assert!(channel_history_path(&json!({"channel_id": id, "before": ""}), false).is_err());
    assert!(
        channel_history_path(&json!({"channel_id": id, "before": "a".repeat(51)}), false).is_err()
    );
    assert_eq!(
        channel_history_path(
            &json!({"channel_id": id, "visibility": "public", "before": "2026-01-01"}),
            true
        )
        .unwrap(),
        format!("/channels/{id}/threads/archived/public?limit=50&before=2026-01-01")
    );

    assert!(guild_search_path(&json!({"guild_id": "bad"})).is_err());
    assert!(guild_search_path(&json!({"guild_id": id, "author_id": "bad"})).is_err());
    assert!(guild_search_path(&json!({"guild_id": id, "content": "a".repeat(1025)})).is_err());
    assert!(copy_sticker_ids(&json!({"sticker_ids": []}), &mut json!({})).is_err());
    assert!(phoenix_message_payload(&json!({"content": 123})).is_err());
    assert!(phoenix_message_payload(&json!({"sticker_ids": []})).is_err());
    assert!(phoenix_message_payload(&json!({"reply_to": "bad"})).is_err());

    // Invalid JSON-RPC requests
    assert_eq!(
        handle_mcp_request(json!({"jsonrpc": "2.0", "id": 1, "method": ""})).await["error"]["code"],
        -32600
    );
    assert_eq!(
        handle_mcp_request(json!({"jsonrpc": "2.0", "id": true, "method": "ping"})).await["error"]
            ["code"],
        -32600
    );
    assert_eq!(
        handle_mcp_request(
            json!({"jsonrpc": "2.0", "id": 1, "method": "completion/complete", "params": {}})
        )
        .await["error"]["code"],
        -32602
    );

    // Logging and completion edge cases
    assert!(handle_logging_set_level(&json!({"level": "nope"})).is_err());
    assert!(handle_completion(&json!({})).is_err());
    assert!(handle_completion(&json!({"ref": {}})).is_err());
    assert!(handle_completion(&json!({"ref": {"type": "ref/prompt"}})).is_err());
    assert!(handle_completion(&json!({
        "ref": {"type": "ref/prompt", "name": "channel_digest"},
        "argument": {}
    }))
    .is_err());
    assert!(handle_completion(&json!({
        "ref": {"type": "ref/prompt", "name": "unknown_prompt"},
        "argument": {"name": "x", "value": ""}
    }))
    .is_err());
    assert!(handle_completion(&json!({
        "ref": {"type": "ref/other"},
        "argument": {"name": "x", "value": ""}
    }))
    .is_err());
    assert!(handle_completion(&json!({
        "ref": {"type": "ref/resource", "uri": "discord://unknown"},
        "argument": {"name": "limit", "value": ""}
    }))
    .is_err());
    assert_eq!(
        handle_completion(&json!({
            "ref": {"type": "ref/resource", "uri": "discord://phoenix/events"},
            "argument": {"name": "other", "value": ""}
        }))
        .unwrap()["completion"]["total"],
        0
    );
    assert_eq!(
        handle_completion(&json!({
            "ref": {"type": "ref/prompt", "name": "channel_digest"},
            "argument": {"name": "other", "value": ""}
        }))
        .unwrap()["completion"]["total"],
        0
    );
    assert_eq!(
        handle_completion(&json!({
            "ref": {"type": "ref/prompt", "name": "channel_digest"},
            "argument": {"name": "focus", "value": "dec"}
        }))
        .unwrap()["completion"]["values"][0],
        "decisions"
    );
    assert_eq!(
        handle_completion(&json!({
            "ref": {"type": "ref/prompt", "name": "channel_digest"},
            "argument": {"name": "limit", "value": "5"}
        }))
        .unwrap()["completion"]["values"][0],
        "50"
    );
    assert_eq!(
        handle_completion(&json!({
            "ref": {"type": "ref/prompt", "name": "message_analysis"},
            "argument": {"name": "language", "value": "en"}
        }))
        .unwrap()["completion"]["values"][0],
        "English"
    );
    assert_eq!(
        handle_completion(&json!({
            "ref": {"type": "ref/prompt", "name": "message_analysis"},
            "argument": {"name": "instruction", "value": "sum"}
        }))
        .unwrap()["completion"]["values"][0],
        "summarize"
    );

    // Full in-memory run_mcp_stdio_io loop: blank line, notification skip, non-string method without id, subscribe, live update, lag recovery, oversized line, ping, parse error
    let (mut client_in, server_in) = tokio::io::duplex(4096);
    let (mut server_out, client_out) = tokio::io::duplex(4096);
    let monitor = crate::resource_subscriptions::Monitor::dummy();
    let mon_for_loop = Arc::clone(&monitor);
    let task = tokio::spawn(async move {
        let mut reader = BufReader::new(server_in);
        run_mcp_stdio_io(
            &mut reader,
            &mut server_out,
            mon_for_loop,
            McpOptions::default(),
        )
        .await
        .unwrap();
    });

    let mut out_lines = BufReader::new(client_out).lines();
    client_in
            .write_all(
                b"\r\n{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n{\"jsonrpc\":\"2.0\",\"method\":123}\n{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"resources/subscribe\",\"params\":{\"uri\":\"discord://phoenix/events\"}}\n",
            )
            .await
            .unwrap();
    let bad_method_resp: Value =
        serde_json::from_str(&out_lines.next_line().await.unwrap().unwrap()).unwrap();
    assert_eq!(bad_method_resp["error"]["code"], -32600);
    let sub_resp: Value =
        serde_json::from_str(&out_lines.next_line().await.unwrap().unwrap()).unwrap();
    assert_eq!(sub_resp["id"], 1);
    assert_eq!(sub_resp["result"], json!({}));

    for _ in 0..8 {
        monitor.notify_for_test("discord://events/unsubscribed");
    }
    let lag_notif: Value =
        serde_json::from_str(&out_lines.next_line().await.unwrap().unwrap()).unwrap();
    assert_eq!(lag_notif["method"], "notifications/resources/updated");
    assert_eq!(
        lag_notif["params"]["uri"],
        crate::resource_subscriptions::PHOENIX_URI
    );

    monitor.notify_for_test("discord://events/unsubscribed");
    monitor.notify_for_test(crate::resource_subscriptions::PHOENIX_URI);
    let notif: Value =
        serde_json::from_str(&out_lines.next_line().await.unwrap().unwrap()).unwrap();
    assert_eq!(notif["method"], "notifications/resources/updated");
    assert_eq!(
        notif["params"]["uri"],
        crate::resource_subscriptions::PHOENIX_URI
    );

    // Invalid UTF-8 line returns -32600 cleanly without terminating stdio loop
    client_in.write_all(b"\xff\xfe\n").await.unwrap();
    let bad_utf8_resp: Value =
        serde_json::from_str(&out_lines.next_line().await.unwrap().unwrap()).unwrap();
    assert_eq!(bad_utf8_resp["error"]["code"], -32600);

    // Ping and malformed JSON (-32700)
    client_in
        .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\n{bad-json\n")
        .await
        .unwrap();
    let ping_resp: Value =
        serde_json::from_str(&out_lines.next_line().await.unwrap().unwrap()).unwrap();
    assert_eq!(ping_resp["id"], 2);
    let err_resp: Value =
        serde_json::from_str(&out_lines.next_line().await.unwrap().unwrap()).unwrap();
    assert_eq!(err_resp["error"]["code"], -32700);

    drop(client_in);
    task.await.unwrap();

    // Direct read_bounded_line oversized-line test
    let mut over_reader = BufReader::new(std::io::Cursor::new(b"0123456789abcdef\nnext\n"));
    assert!(read_bounded_line(&mut over_reader, 4)
        .await
        .unwrap()
        .unwrap()
        .is_err());
    assert_eq!(
        read_bounded_line(&mut over_reader, 16)
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
        "next"
    );
    let mut eof_no_nl = BufReader::new(std::io::Cursor::new(b"eof-no-nl"));
    assert_eq!(
        read_bounded_line(&mut eof_no_nl, 32)
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
        "eof-no-nl"
    );

    // Reader, writer, and flush I/O errors propagate cleanly from run_mcp_stdio_io
    struct FailingReader;
    impl tokio::io::AsyncRead for FailingReader {
        fn poll_read(
            self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
            _buf: &mut tokio::io::ReadBuf<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            std::task::Poll::Ready(Err(std::io::Error::other("read failed")))
        }
    }
    struct FailingWriter {
        fail_write: bool,
    }
    impl tokio::io::AsyncWrite for FailingWriter {
        fn poll_write(
            self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
            buf: &[u8],
        ) -> std::task::Poll<std::io::Result<usize>> {
            if self.fail_write {
                std::task::Poll::Ready(Err(std::io::Error::other("write failed")))
            } else {
                std::task::Poll::Ready(Ok(buf.len()))
            }
        }
        fn poll_flush(
            self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            std::task::Poll::Ready(Err(std::io::Error::other("flush failed")))
        }
        fn poll_shutdown(
            self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            std::task::Poll::Ready(Ok(()))
        }
    }
    let mut bad_reader = BufReader::new(FailingReader);
    let mut sink = tokio::io::sink();
    assert!(run_mcp_stdio_io(
        &mut bad_reader,
        &mut sink,
        crate::resource_subscriptions::Monitor::dummy(),
        McpOptions::default()
    )
    .await
    .is_err());
    let mut ping_reader = BufReader::new(std::io::Cursor::new(
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n",
    ));
    let mut write_err = FailingWriter { fail_write: true };
    assert!(run_mcp_stdio_io(
        &mut ping_reader,
        &mut write_err,
        crate::resource_subscriptions::Monitor::dummy(),
        McpOptions::default()
    )
    .await
    .is_err());
    let mut ping_reader2 = BufReader::new(std::io::Cursor::new(
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n",
    ));
    let mut flush_err = FailingWriter { fail_write: false };
    assert!(run_mcp_stdio_io(
        &mut ping_reader2,
        &mut flush_err,
        crate::resource_subscriptions::Monitor::dummy(),
        McpOptions::default()
    )
    .await
    .is_err());
    flush_err.shutdown().await.unwrap();

    // Closed update broadcast channel stops polling updates without dropping stdio requests
    let (closed_tx, closed_rx) = tokio::sync::broadcast::channel::<&'static str>(1);
    drop(closed_tx);
    let mut closed_reader = BufReader::new(std::io::Cursor::new(
            b"{\"jsonrpc\":\"1.0\",\"method\":\"ping\"}\n{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"ping\"}\n",
        ));
    let mut closed_out = Vec::new();
    run_mcp_stdio_with_updates(
        &mut closed_reader,
        &mut closed_out,
        crate::resource_subscriptions::Subscriptions::default(),
        closed_rx,
        McpOptions::default(),
    )
    .await
    .unwrap();
    let closed_str = String::from_utf8(closed_out).unwrap();
    assert!(closed_str.contains("-32600"));
    assert!(closed_str.contains("\"id\":9"));

    // Lagged update write/flush errors and oversized-line write/flush errors
    let (lag_tx, lag_rx) = tokio::sync::broadcast::channel::<&'static str>(1);
    let lag_subs = crate::resource_subscriptions::Subscriptions::default();
    let _ = crate::resource_subscriptions::dispatch(
        &json!({"id":1,"method":"resources/subscribe","params":{"uri":crate::resource_subscriptions::PHOENIX_URI}}),
        &lag_subs,
    )
    .await;
    let _ = lag_tx.send(crate::resource_subscriptions::PHOENIX_URI);
    let _ = lag_tx.send(crate::resource_subscriptions::PHOENIX_URI);
    let mut empty_r1 = BufReader::new(std::io::Cursor::new(b"" as &[u8]));
    assert!(run_mcp_stdio_with_updates(
        &mut empty_r1,
        &mut FailingWriter { fail_write: true },
        lag_subs,
        lag_rx,
        McpOptions::default(),
    )
    .await
    .is_err());

    let (lag_tx2, lag_rx2) = tokio::sync::broadcast::channel::<&'static str>(1);
    let lag_subs2 = crate::resource_subscriptions::Subscriptions::default();
    let _ = crate::resource_subscriptions::dispatch(
        &json!({"id":1,"method":"resources/subscribe","params":{"uri":crate::resource_subscriptions::PHOENIX_URI}}),
        &lag_subs2,
    )
    .await;
    let _ = lag_tx2.send(crate::resource_subscriptions::PHOENIX_URI);
    let _ = lag_tx2.send(crate::resource_subscriptions::PHOENIX_URI);
    let mut empty_r2 = BufReader::new(std::io::Cursor::new(b"" as &[u8]));
    assert!(run_mcp_stdio_with_updates(
        &mut empty_r2,
        &mut FailingWriter { fail_write: false },
        lag_subs2,
        lag_rx2,
        McpOptions::default(),
    )
    .await
    .is_err());

    let invalid_utf8 = b"\xff\xfe\n";
    let mut bad_utf8_r1 = BufReader::new(std::io::Cursor::new(&invalid_utf8[..]));
    assert!(run_mcp_stdio_io(
        &mut bad_utf8_r1,
        &mut FailingWriter { fail_write: true },
        crate::resource_subscriptions::Monitor::dummy(),
        McpOptions::default(),
    )
    .await
    .is_err());
    let mut bad_utf8_r2 = BufReader::new(std::io::Cursor::new(&invalid_utf8[..]));
    assert!(run_mcp_stdio_io(
        &mut bad_utf8_r2,
        &mut FailingWriter { fail_write: false },
        crate::resource_subscriptions::Monitor::dummy(),
        McpOptions::default(),
    )
    .await
    .is_err());

    // Oversized line split across multiple buffer chunks without trailing newline
    let huge_no_nl = vec![b'a'; 20_000];
    let mut huge_r = BufReader::with_capacity(64, std::io::Cursor::new(huge_no_nl));
    assert_eq!(
        read_bounded_line(&mut huge_r, 100).await.unwrap(),
        Some(Err(()))
    );

    // u64::MAX JSON-RPC id, rpc path traversal/encoding checks, emoji validation, extra-only pagination, upstream resource error, and oversized bridge body
    assert!(is_valid_jsonrpc_id(&json!(u64::MAX)));
    for bad_path in ["//a", "/a\\b", "/a%2fb", "/a%5cb", "/a/./b"] {
        assert!(validate_tool_arguments(
            "discord_rpc",
            &json!({"method": "GET", "path": bad_path})
        )
        .is_err());
    }
    for bad_emoji in ["", "a/b", "a\nb"] {
        assert!(bridge_tool_request(
            "discord_react",
            &json!({"channel_id": id, "message_id": id, "emoji": bad_emoji})
        )
        .is_err());
    }
    let empty_page = paginate_tools(
        &json!({"cursor": tool_definitions().len().to_string()}),
        None,
    )
    .unwrap();
    assert!(empty_page["tools"].as_array().unwrap().is_empty());

    let oversized_bridge = crate::platform::TestServer::spawn(
        axum::Router::new().fallback(|| async { vec![b'x'; MAX_HTTP_RESPONSE_BYTES + 16] }),
    )
    .await;
    env_guard.set("SUNBIRD_ORCA_BRIDGE", &oversized_bridge.base_url);
    let up_err = handle_mcp_request(json!({
        "jsonrpc": "2.0",
        "id": 77,
        "method": "resources/read",
        "params": {"uri": "discord://health"}
    }))
    .await;
    assert_eq!(up_err["error"]["code"], -32603);
    oversized_bridge.shutdown().await;

    // Resource URI validation errors, non-JSON bridge response, and bridge/API error propagation
    let http = shared_local_http_client();
    for bad_uri in [
        "discord://channels/bad/messages",
        "discord://channels//messages",
        "discord://channels/123456789012345678/messages/extra",
        "discord://channels/123456789012345678/other",
        "discord://unknown/resource",
    ] {
        assert!(
            read_resource_with_timeout(http, "tok", bad_uri, Duration::from_secs(5))
                .await
                .is_err()
        );
    }
    let non_json_bridge =
        crate::platform::TestServer::spawn(axum::Router::new().fallback(|| async { "not-json" }))
            .await;
    env_guard.set("SUNBIRD_ORCA_BRIDGE", &non_json_bridge.base_url);
    assert!(read_resource_with_timeout(
        http,
        "tok",
        "discord://current-place",
        Duration::from_secs(5)
    )
    .await
    .is_err());
    assert!(run_tool(http, "tok", "discord_health", &json!({}))
        .await
        .is_err());
    assert!(
        run_tool(http, "tok", "phoenix_get_user", &json!({"user_id": id}))
            .await
            .is_err()
    );
    assert!(run_tool(
        http,
        "tok",
        "phoenix_get_guild_sticker",
        &json!({"guild_id": id, "sticker_id": id})
    )
    .await
    .is_err());
    assert!(run_tool(http, "tok", "phoenix_host_info", &json!({}))
        .await
        .is_err());
    assert!(
        run_tool(http, "tok", "phoenix_get_guild", &json!({"guild_id": id}))
            .await
            .is_err()
    );
    assert!(run_tool(http, "tok", "totally_unknown_tool", &json!({}))
        .await
        .is_err());
    assert!(
        run_tool(http, "tok", "phoenix_get_user", &json!({"user_id": "bad"}))
            .await
            .is_err()
    );
    assert!(
        run_tool(http, "tok", "phoenix_get_guild_sticker", &json!({}))
            .await
            .is_err()
    );
    assert!(run_tool(
        http,
        "tok",
        "phoenix_list_channel_pins",
        &json!({"channel_id": "bad"})
    )
    .await
    .is_err());
    assert!(run_tool(
        http,
        "tok",
        "discord_send",
        &json!({"channel_id": id, "reply_to": "bad"})
    )
    .await
    .is_err());
    assert!(
        run_tool(http, "tok", "discord_search", &json!({"guild_id": "bad"}))
            .await
            .is_err()
    );
    non_json_bridge.shutdown().await;

    let ok_false_bridge = crate::platform::TestServer::spawn(
        axum::Router::new()
            .fallback(|| async { axum::Json(json!({"ok": false, "error": "rejected"})) }),
    )
    .await;
    env_guard.set("SUNBIRD_ORCA_BRIDGE", &ok_false_bridge.base_url);
    assert!(bridge_call(http, "tok", Method::GET, "/health", None)
        .await
        .unwrap_err()
        .contains("rejected"));
    ok_false_bridge.shutdown().await;

    let bad_args_call = handle_mcp_request(json!({
        "jsonrpc": "2.0", "id": 10, "method": "tools/call",
        "params": {"name": "discord_health", "arguments": "not-an-object"}
    }))
    .await;
    assert_eq!(bad_args_call["result"]["isError"], true);
    let unknown_call = handle_mcp_request(json!({
        "jsonrpc": "2.0", "id": 11, "method": "tools/call",
        "params": {"name": "totally_unknown_tool", "arguments": {}}
    }))
    .await;
    assert_eq!(unknown_call["result"]["isError"], true);
    let bad_prompt = handle_mcp_request(json!({
        "jsonrpc": "2.0", "id": 12, "method": "prompts/get",
        "params": {"name": "does_not_exist"}
    }))
    .await;
    assert!(bad_prompt.get("error").is_some());
    let bad_res_read = handle_mcp_request(json!({
        "jsonrpc": "2.0", "id": 13, "method": "resources/read",
        "params": {"uri": "discord://channels/bad/messages"}
    }))
    .await;
    assert!(bad_res_read.get("error").is_some());

    // Exercise bridge_call transport error when the bridge closes immediately
    let drop_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let drop_port = drop_listener.local_addr().unwrap().port();
    let drop_task = tokio::spawn(async move {
        let _ = drop_listener.accept().await;
    });
    env_guard.set(
        "SUNBIRD_ORCA_BRIDGE",
        format!("http://127.0.0.1:{drop_port}"),
    );
    let err = bridge_call(
        shared_local_http_client(),
        "0123456789abcdef0123456789abcdef",
        Method::GET,
        "/health",
        None,
    )
    .await
    .unwrap_err();
    assert!(err.starts_with("Bridge request failed:"));
    let _ = drop_task.await;

    drop(env_guard);
    let _ = std::fs::remove_dir_all(&tmp_cfg);
}

#[tokio::test]
async fn concurrent_mcp_requests_and_malformed_fuzz_inputs_never_panic() {
    let _env_guard = crate::platform::ENV_LOCK.lock().await;
    let mut tasks = Vec::new();
    for idx in 0..48 {
        tasks.push(tokio::spawn(async move {
                let req = match idx % 6 {
                    0 => json!({"jsonrpc": "2.0", "id": idx, "method": "ping"}),
                    1 => json!({"jsonrpc": "2.0", "id": idx, "method": "tools/list"}),
                    2 => json!({"jsonrpc": "2.0", "id": idx, "method": "resources/list"}),
                    3 => json!({"jsonrpc": "2.0", "id": idx, "method": "prompts/list"}),
                    4 => json!({"jsonrpc": "2.0", "id": idx, "method": "tools/call", "params": {"name": "phoenix_restart_client", "arguments": {"confirm": false}}}),
                    _ => json!({"jsonrpc": "2.0", "id": idx, "method": "unknown/fuzz", "params": [1, 2, null]}),
                };
                let resp = handle_mcp_request(req).await;
                assert_eq!(resp["jsonrpc"], "2.0");
                assert_eq!(resp["id"], idx);
            }));
    }
    for t in tasks {
        t.await.unwrap();
    }
}
