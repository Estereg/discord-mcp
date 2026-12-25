use std::time::Duration;

use reqwest::Method;
use serde_json::{json, Value};

use crate::platform::{bridge_base_url, ensure_token};

async fn req(method: Method, path: &str, body: Option<Value>) -> Result<Value, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))?;
    let token = ensure_token();
    let url = format!("{}{path}", bridge_base_url());
    let mut r = client
        .request(method, &url)
        .header("Authorization", format!("Bearer {token}"));
    if let Some(b) = body {
        r = r.json(&b);
    }
    let res = r.send().await.map_err(|e| format!("Request failed: {e}"))?;
    let status = res.status();
    let val: Value = res.json().await.map_err(|e| format!("Invalid JSON: {e}"))?;
    if !status.is_success() {
        return Err(format!("HTTP {status}: {val}"));
    }
    Ok(val)
}

pub async fn run_cli(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let cmd = args.first().map(String::as_str).unwrap_or("help");
    let rest = if args.len() > 1 { &args[1..] } else { &[] };

    let out = match cmd {
        "health" => req(Method::GET, "/health", None).await?,
        "capabilities" => req(Method::GET, "/platform/capabilities", None).await?,
        "me" => req(Method::GET, "/discord/me", None).await?,
        "guilds" => req(Method::GET, "/discord/guilds", None).await?,
        "dms" => req(Method::GET, "/discord/dms", None).await?,
        "online-friends" => req(Method::GET, "/discord/online-friends", None).await?,
        "events" => req(Method::GET, "/discord/events?limit=25", None).await?,
        "voice-states" => req(Method::GET, "/discord/voice-states", None).await?,
        "ai-providers" => req(Method::GET, "/discord/ai-providers", None).await?,
        "ai-tasks" => req(Method::GET, "/discord/ai-tasks?limit=20", None).await?,
        "channels" => {
            let gid = rest
                .first()
                .ok_or("Usage: discord-mcp cli channels <guild_id>")?;
            req(
                Method::GET,
                &format!("/discord/guilds/{gid}/channels"),
                None,
            )
            .await?
        }
        "messages" => {
            let cid = rest
                .first()
                .ok_or("Usage: discord-mcp cli messages <channel_id> [limit]")?;
            let limit = rest.get(1).map(String::as_str).unwrap_or("15");
            req(
                Method::GET,
                &format!("/discord/format-messages/{cid}?limit={limit}"),
                None,
            )
            .await?
        }
        "send" => {
            let cid = rest
                .first()
                .ok_or("Usage: discord-mcp cli send <channel_id> <message...>")?;
            let content = rest[1..].join(" ");
            if content.is_empty() {
                return Err("Message content cannot be empty".into());
            }
            req(
                Method::POST,
                &format!("/discord/channels/{cid}/messages"),
                Some(json!({ "content": content })),
            )
            .await?
        }
        "note" => {
            let mid = rest
                .first()
                .ok_or("Usage: discord-mcp cli note <message_id> <text...>")?;
            let text = rest[1..].join(" ");
            req(
                Method::POST,
                "/discord/message-note",
                Some(json!({ "message_id": mid, "text": text })),
            )
            .await?
        }
        "toast" => {
            let text = rest.join(" ");
            req(
                Method::POST,
                "/discord/ui/toast",
                Some(json!({ "text": text })),
            )
            .await?
        }
        "screenshot" => {
            let mode = rest.first().map(String::as_str).unwrap_or("fullscreen");
            req(
                Method::POST,
                "/video/screenshot",
                Some(json!({ "mode": mode })),
            )
            .await?
        }
        "audio-devices" => req(Method::GET, "/audio/devices", None).await?,
        "video-devices" => req(Method::GET, "/video/devices", None).await?,
        "scan" => {
            let query = rest
                .first()
                .ok_or("Usage: discord-mcp cli scan <query> [limit_per_guild]")?;
            let limit: u64 = rest.get(1).and_then(|s| s.parse().ok()).unwrap_or(5);
            req(
                Method::POST,
                "/discord/scan-guilds",
                Some(json!({ "query": query, "limit_per_guild": limit })),
            )
            .await?
        }
        _ => {
            println!("Usage: discord-mcp cli <command> [args]\n");
            println!("Commands:");
            println!("  health | capabilities | me | guilds | dms | online-friends");
            println!("  channels <guild_id> | messages <channel_id> [limit]");
            println!(
                "  send <channel_id> <text...> | note <message_id> <text...> | toast <text...>"
            );
            println!("  events | voice-states | ai-providers | ai-tasks | scan <query> [limit]");
            println!("  screenshot [fullscreen|activewindow|windowundercursor] | audio-devices | video-devices");
            return Ok(());
        }
    };

    println!("{}", serde_json::to_string_pretty(&out)?);
    Ok(())
}
