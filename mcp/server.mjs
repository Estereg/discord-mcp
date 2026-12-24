#!/usr/bin/env node
/**
 * Zero-dependency MCP (Model Context Protocol) JSON-RPC 2.0 stdio server
 * exposing Discord Phoenix (via Sunbird), Media, and Bridge tools to T3 Code and Orca.
 */
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import readline from "node:readline";

function getTokenFile() {
  if (process.env.SUNBIRD_ORCA_CONFIG_DIR) {
    return path.join(path.resolve(process.env.SUNBIRD_ORCA_CONFIG_DIR), "bridge.token");
  }
  if (process.platform === "win32") {
    const appData = process.env.APPDATA || path.join(os.homedir(), "AppData", "Roaming");
    return path.join(appData, "sunbird-orca", "bridge.token");
  }
  const xdg = process.env.XDG_CONFIG_HOME || path.join(os.homedir(), ".config");
  return path.join(xdg, "sunbird-orca", "bridge.token");
}

const BASE = process.env.SUNBIRD_ORCA_BRIDGE || "http://127.0.0.1:7842";
const TOKEN_FILE = getTokenFile();

function getToken() {
  return process.env.ORCA_BRIDGE_TOKEN || fs.readFileSync(TOKEN_FILE, "utf8").trim();
}

async function bridge(method, endpoint, body = null) {
  const headers = { Authorization: `Bearer ${getToken()}` };
  if (body !== null) headers["Content-Type"] = "application/json";
  const res = await fetch(`${BASE}${endpoint}`, {
    method,
    headers,
    body: body !== null ? JSON.stringify(body) : undefined,
  });
  const data = await res.json();
  if (!res.ok || data.ok === false) {
    throw new Error(data.error || `HTTP ${res.status}`);
  }
  return data;
}

function unwrapDiscord(data) {
  const r = data.result;
  if (!r) return data;
  if (typeof r.body === "string") {
    try {
      return { status: r.status, data: JSON.parse(r.body) };
    } catch {
      return { status: r.status, body: r.body };
    }
  }
  return r;
}

const TOOLS = [
  { name: "discord_health", description: "Check bridge health, plugin version, and Orca runtime readiness", inputSchema: { type: "object", properties: {} } },
  { name: "discord_me", description: "Get the signed-in Discord user profile", inputSchema: { type: "object", properties: {} } },
  { name: "discord_guilds", description: "List all Discord servers (guilds)", inputSchema: { type: "object", properties: {} } },
  { name: "discord_dms", description: "List all Discord DM and group DM channels", inputSchema: { type: "object", properties: {} } },
  { name: "discord_relationships", description: "List Discord friends and relationships", inputSchema: { type: "object", properties: {} } },
  { name: "discord_online_friends", description: "Get live count of online friends", inputSchema: { type: "object", properties: {} } },
  { name: "discord_favorite_gifs", description: "Get account favorite GIFs", inputSchema: { type: "object", properties: {} } },
  { name: "discord_channels", description: "List channels in a Discord guild", inputSchema: { type: "object", properties: { guild_id: { type: "string" } }, required: ["guild_id"] } },
  { name: "discord_roles", description: "List roles in a Discord guild", inputSchema: { type: "object", properties: { guild_id: { type: "string" } }, required: ["guild_id"] } },
  { name: "discord_messages", description: "Read formatted messages (text, stickers, attachments, embeds, reactions, polls) from a channel", inputSchema: { type: "object", properties: { channel_id: { type: "string" }, limit: { type: "number" } }, required: ["channel_id"] } },
  { name: "discord_send", description: "Send a message to a Discord channel (supports reply_to, silent, poll, embeds)", inputSchema: { type: "object", properties: { channel_id: { type: "string" }, content: { type: "string" }, reply_to: { type: "string" }, silent: { type: "boolean" } }, required: ["channel_id", "content"] } },
  { name: "discord_edit", description: "Edit a message in a Discord channel", inputSchema: { type: "object", properties: { channel_id: { type: "string" }, message_id: { type: "string" }, content: { type: "string" } }, required: ["channel_id", "message_id", "content"] } },
  { name: "discord_delete", description: "Delete a message in a Discord channel", inputSchema: { type: "object", properties: { channel_id: { type: "string" }, message_id: { type: "string" } }, required: ["channel_id", "message_id"] } },
  { name: "discord_react", description: "Add a reaction emoji to a message", inputSchema: { type: "object", properties: { channel_id: { type: "string" }, message_id: { type: "string" }, emoji: { type: "string" } }, required: ["channel_id", "message_id", "emoji"] } },
  { name: "discord_upload", description: "Upload a local file (image, video, audio, document) to a Discord channel", inputSchema: { type: "object", properties: { channel_id: { type: "string" }, file: { type: "string" }, content: { type: "string" }, description: { type: "string" } }, required: ["channel_id", "file"] } },
  { name: "discord_voice_message", description: "Send an audio file as a native Discord voice message with waveform", inputSchema: { type: "object", properties: { channel_id: { type: "string" }, file: { type: "string" } }, required: ["channel_id", "file"] } },
  { name: "discord_search", description: "Search messages in a Discord guild", inputSchema: { type: "object", properties: { guild_id: { type: "string" }, content: { type: "string" }, author_id: { type: "string" }, channel_id: { type: "string" } }, required: ["guild_id"] } },
  { name: "discord_members_search", description: "Search members in a Discord guild by username/query", inputSchema: { type: "object", properties: { guild_id: { type: "string" }, query: { type: "string" }, limit: { type: "number" } }, required: ["guild_id", "query"] } },
  { name: "discord_member_edit", description: "Edit a guild member (nick, mute, deaf, channel_id, communication_disabled_until)", inputSchema: { type: "object", properties: { guild_id: { type: "string" }, user_id: { type: "string" }, patch: { type: "object" } }, required: ["guild_id", "user_id", "patch"] } },
  { name: "discord_role_set", description: "Add or remove a role on a guild member", inputSchema: { type: "object", properties: { guild_id: { type: "string" }, user_id: { type: "string" }, role_id: { type: "string" }, action: { type: "string", enum: ["add", "remove"] } }, required: ["guild_id", "user_id", "role_id"] } },
  { name: "discord_profile", description: "Fetch a Discord user's full profile", inputSchema: { type: "object", properties: { user_id: { type: "string" }, guild_id: { type: "string" } }, required: ["user_id"] } },
  { name: "discord_sql", description: "Run a read-only SQL query against Discord Phoenix's local SQLite cache", inputSchema: { type: "object", properties: { query: { type: "string" }, args: { type: "array", items: { type: "string" } } }, required: ["query"] } },
  { name: "discord_events", description: "Read recent live Discord Gateway events", inputSchema: { type: "object", properties: { limit: { type: "number" }, event: { type: "string" } } } },
  { name: "discord_voice_states", description: "List live tracked voice states from Gateway events", inputSchema: { type: "object", properties: { guild_id: { type: "string" }, user_id: { type: "string" } } } },
  { name: "discord_inbox", description: "Read items sent from Discord context menus or /orca here", inputSchema: { type: "object", properties: { limit: { type: "number" } } } },
  { name: "discord_rpc", description: "Execute any Discord REST or Sunbird plugin RPC call", inputSchema: { type: "object", properties: { method: { type: "string" }, path: { type: "string" }, body: {} }, required: ["method", "path"] } },
  { name: "media_audio_devices", description: "List PipeWire/PulseAudio sinks, sources, and Discord audio streams", inputSchema: { type: "object", properties: {} } },
  { name: "media_virtual_mic", description: "Create, inspect, or stop the PipeWire virtual microphone", inputSchema: { type: "object", properties: { action: { type: "string", enum: ["create", "stop", "status"] } }, required: ["action"] } },
  { name: "media_record_audio", description: "Record audio via PipeWire with volume analysis and waveform", inputSchema: { type: "object", properties: { seconds: { type: "number" }, target: { type: "string" }, format: { type: "string", enum: ["wav", "ogg"] } } } },
  { name: "media_virtual_camera", description: "Start, inspect, or stop the PipeWire virtual camera (pattern|text|image|video|screen|window)", inputSchema: { type: "object", properties: { action: { type: "string", enum: ["start", "stop", "status"] }, mode: { type: "string" }, width: { type: "number" }, height: { type: "number" }, fps: { type: "number" }, file: { type: "string" }, text: { type: "string" }, pattern: { type: "string" } }, required: ["action"] } },
  { name: "media_capture_frame", description: "Capture a live PNG frame from the active PipeWire Video/Source", inputSchema: { type: "object", properties: { width: { type: "number" }, height: { type: "number" } } } },
  { name: "media_screenshot", description: "Capture a KDE Wayland screenshot (fullscreen|activewindow|windowundercursor)", inputSchema: { type: "object", properties: { mode: { type: "string", enum: ["fullscreen", "activewindow", "windowundercursor"] } } } },
  { name: "media_video_devices", description: "List V4L2 devices, PipeWire Video/Source nodes, and portal Camera status", inputSchema: { type: "object", properties: {} } },
  { name: "discord_forward", description: "Forward an existing message to another channel", inputSchema: { type: "object", properties: { channel_id: { type: "string" }, source_channel_id: { type: "string" }, message_id: { type: "string" }, source_guild_id: { type: "string" } }, required: ["channel_id", "source_channel_id", "message_id"] } },
  { name: "discord_poll", description: "Create a native Discord poll in a channel", inputSchema: { type: "object", properties: { channel_id: { type: "string" }, question: { type: "string" }, options: { type: "array", items: { type: "string" } }, hours: { type: "number" } }, required: ["channel_id", "question", "options"] } },
  { name: "discord_threads_search", description: "Search active or archived threads in a channel (user-client endpoint)", inputSchema: { type: "object", properties: { channel_id: { type: "string" }, archived: { type: "boolean" } }, required: ["channel_id"] } },
  { name: "discord_forum_post", description: "Create a post in a Discord forum channel", inputSchema: { type: "object", properties: { channel_id: { type: "string" }, name: { type: "string" }, content: { type: "string" } }, required: ["channel_id", "name", "content"] } },
  { name: "discord_mentions", description: "List recent @mentions of the signed-in user", inputSchema: { type: "object", properties: { limit: { type: "number" } } } },
  { name: "discord_gif_search", description: "Search GIFs via Discord's GIF endpoint (min limit 20)", inputSchema: { type: "object", properties: { query: { type: "string" }, limit: { type: "number" } }, required: ["query"] } },
  { name: "discord_sticker_packs", description: "List available Discord sticker packs", inputSchema: { type: "object", properties: {} } },
  { name: "discord_soundboard", description: "List default or guild soundboard sounds", inputSchema: { type: "object", properties: { guild_id: { type: "string" } } } },
  { name: "discord_cache_stats", description: "Get row counts of Discord Phoenix local SQLite cache tables", inputSchema: { type: "object", properties: {} } },
  { name: "discord_cache_users", description: "Search decoded JSON users inside Discord Phoenix's local SQLite cache", inputSchema: { type: "object", properties: { query: { type: "string" }, limit: { type: "number" } } } },
  { name: "discord_ui_toast", description: "Show a native toast inside Discord Phoenix (requires plugin v1.0.0)", inputSchema: { type: "object", properties: { text: { type: "string" } }, required: ["text"] } },
  { name: "discord_current_place", description: "Get the currently open guild/channel in Discord Phoenix (requires plugin v1.0.0)", inputSchema: { type: "object", properties: {} } },
  { name: "media_audio_route", description: "Route a PipeWire source-output or sink-input to a target device", inputSchema: { type: "object", properties: { direction: { type: "string", enum: ["input", "output"] }, streamId: { type: "string" }, device: { type: "string" } }, required: ["direction", "streamId", "device"] } },
  { name: "media_screencast", description: "Inspect, start, or stop Wayland xdg-desktop-portal ScreenCast (60 FPS)", inputSchema: { type: "object", properties: { action: { type: "string", enum: ["start", "stop", "status"] }, sourceType: { type: "string", enum: ["monitor", "window"] } }, required: ["action"] } },
  { name: "orca_exec", description: "Execute an allowlisted Orca CLI command via the local bridge", inputSchema: { type: "object", properties: { args: { type: "array", items: { type: "string" } } }, required: ["args"] } },
];

async function runTool(name, a = {}) {
  switch (name) {
    case "discord_health": return await fetch(`${BASE}/health`).then((r) => r.json());
    case "discord_me": return unwrapDiscord(await bridge("GET", "/discord/me"));
    case "discord_guilds": return unwrapDiscord(await bridge("GET", "/discord/guilds"));
    case "discord_dms": return unwrapDiscord(await bridge("GET", "/discord/dms"));
    case "discord_relationships": return unwrapDiscord(await bridge("GET", "/discord/relationships"));
    case "discord_online_friends": return (await bridge("GET", "/discord/online-friends")).result;
    case "discord_favorite_gifs": return (await bridge("GET", "/discord/favorite-gifs")).result;
    case "discord_channels": return unwrapDiscord(await bridge("GET", `/discord/guilds/${a.guild_id}/channels`));
    case "discord_roles": return unwrapDiscord(await bridge("GET", `/discord/guilds/${a.guild_id}/roles`));
    case "discord_messages": return await bridge("GET", `/discord/format-messages/${a.channel_id}?limit=${a.limit || 15}`);
    case "discord_send": return unwrapDiscord(await bridge("POST", `/discord/channels/${a.channel_id}/messages`, { content: a.content, reply_to: a.reply_to, silent: a.silent }));
    case "discord_edit": return unwrapDiscord(await bridge("PATCH", `/discord/channels/${a.channel_id}/messages/${a.message_id}`, { content: a.content }));
    case "discord_delete": return unwrapDiscord(await bridge("DELETE", `/discord/channels/${a.channel_id}/messages/${a.message_id}`));
    case "discord_react": return unwrapDiscord(await bridge("PUT", `/discord/channels/${a.channel_id}/messages/${a.message_id}/reactions/${encodeURIComponent(a.emoji)}`));
    case "discord_upload": return await bridge("POST", `/discord/channels/${a.channel_id}/upload`, { file: a.file, content: a.content, description: a.description });
    case "discord_voice_message": return await bridge("POST", `/discord/channels/${a.channel_id}/voice-message`, { file: a.file });
    case "discord_search": {
      const qs = new URLSearchParams();
      for (const k of ["content", "author_id", "channel_id"]) if (a[k]) qs.set(k, a[k]);
      return unwrapDiscord(await bridge("GET", `/discord/guilds/${a.guild_id}/search?${qs}`));
    }
    case "discord_members_search": return unwrapDiscord(await bridge("POST", `/discord/guilds/${a.guild_id}/members-search`, { and_query: { usernames: { or_query: [a.query] } }, limit: a.limit || 10 }));
    case "discord_member_edit": return unwrapDiscord(await bridge("PATCH", `/discord/guilds/${a.guild_id}/members/${a.user_id}`, a.patch));
    case "discord_role_set": return unwrapDiscord(await bridge(a.action === "remove" ? "DELETE" : "PUT", `/discord/guilds/${a.guild_id}/members/${a.user_id}/roles/${a.role_id}`));
    case "discord_profile": return unwrapDiscord(await bridge("GET", `/discord/users/${a.user_id}/profile${a.guild_id ? `?guild_id=${a.guild_id}` : ""}`));
    case "discord_sql": return (await bridge("POST", "/discord/sql", { query: a.query, args: a.args || [] })).result;
    case "discord_events": {
      const qs = new URLSearchParams();
      if (a.limit) qs.set("limit", String(a.limit));
      if (a.event) qs.set("event", a.event);
      return await bridge("GET", `/discord/events?${qs}`);
    }
    case "discord_voice_states": {
      const qs = new URLSearchParams();
      if (a.guild_id) qs.set("guild", a.guild_id);
      if (a.user_id) qs.set("user", a.user_id);
      return await bridge("GET", `/discord/voice-states?${qs}`);
    }
    case "discord_inbox": return await bridge("GET", `/discord/inbox?limit=${a.limit || 20}`);
    case "discord_rpc": return unwrapDiscord(await bridge("POST", "/discord/rpc", { method: a.method, path: a.path, body: a.body ?? null }));
    case "media_audio_devices": return await bridge("GET", "/audio/devices");
    case "media_virtual_mic":
      if (a.action === "create") return await bridge("POST", "/audio/virtual-mic/create", {});
      if (a.action === "stop") return await bridge("DELETE", "/audio/virtual-mic");
      return await bridge("GET", "/audio/virtual-mic");
    case "media_record_audio": return await bridge("POST", "/audio/record", { seconds: a.seconds || 3, target: a.target, format: a.format || "wav" });
    case "media_virtual_camera":
      if (a.action === "start") return await bridge("POST", "/video/virtual-camera/start", a);
      if (a.action === "stop") return await bridge("DELETE", "/video/virtual-camera");
      return await bridge("GET", "/video/virtual-camera");
    case "media_capture_frame": return await bridge("POST", "/video/capture-frame", { width: a.width, height: a.height });
    case "media_screenshot": return await bridge("POST", "/video/screenshot", { mode: a.mode || "fullscreen" });
    case "media_video_devices": return await bridge("GET", "/video/devices");
    case "discord_forward": return unwrapDiscord(await bridge("POST", `/discord/channels/${a.channel_id}/messages`, { forward_from: { channel_id: a.source_channel_id, message_id: a.message_id, guild_id: a.source_guild_id } }));
    case "discord_poll": return unwrapDiscord(await bridge("POST", `/discord/channels/${a.channel_id}/messages`, { poll: { question: { text: a.question }, answers: (a.options || []).map((t, i) => ({ answer_id: i + 1, poll_media: { text: t } })), duration: a.hours || 24, layout_type: 1 } }));
    case "discord_threads_search": return unwrapDiscord(await bridge("GET", `/discord/channels/${a.channel_id}/threads/search?archived=${a.archived ? "true" : "false"}`));
    case "discord_forum_post": return unwrapDiscord(await bridge("POST", `/discord/forums/${a.channel_id}/post`, { name: a.name, content: a.content }));
    case "discord_mentions": return unwrapDiscord(await bridge("GET", `/discord/mentions?limit=${a.limit || 20}`));
    case "discord_gif_search": return unwrapDiscord(await bridge("GET", `/discord/gifs/search?q=${encodeURIComponent(a.query)}&limit=${a.limit || 20}`));
    case "discord_sticker_packs": return unwrapDiscord(await bridge("GET", "/discord/sticker-packs"));
    case "discord_soundboard": return unwrapDiscord(await bridge("GET", a.guild_id ? `/discord/guilds/${a.guild_id}/soundboard-sounds` : "/discord/soundboard-default-sounds"));
    case "discord_cache_stats": return await bridge("GET", "/discord/cache/stats");
    case "discord_cache_users": return await bridge("GET", `/discord/cache/users?q=${encodeURIComponent(a.query || "")}&limit=${a.limit || 20}`);
    case "discord_ui_toast": return await bridge("POST", "/discord/ui/toast", { text: a.text });
    case "discord_current_place": return (await bridge("GET", "/discord/current-place")).result;
    case "media_audio_route": return await bridge("POST", "/audio/route", a);
    case "media_screencast":
      if (a.action === "start") return await bridge("POST", "/video/screencast/start", { sourceType: a.sourceType || "monitor" });
      if (a.action === "stop") return await bridge("DELETE", "/video/screencast");
      return await bridge("GET", "/video/screencast");
    case "orca_exec": return await bridge("POST", "/orca/exec", { args: a.args });
    default: throw new Error(`Unknown tool: ${name}`);
  }
}

function send(msg) {
  process.stdout.write(JSON.stringify(msg) + "\n");
}

const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
rl.on("line", async (line) => {
  if (!line.trim()) return;
  let req;
  try {
    req = JSON.parse(line);
  } catch {
    return;
  }
  const { id, method, params } = req;
  if (id === undefined) return; // notification
  try {
    if (method === "initialize") {
      return send({
        jsonrpc: "2.0",
        id,
        result: {
          protocolVersion: "2024-11-05",
          capabilities: { tools: {} },
          serverInfo: { name: "sunbird-orca-discord", version: "1.0.0" },
        },
      });
    }
    if (method === "tools/list") {
      return send({ jsonrpc: "2.0", id, result: { tools: TOOLS } });
    }
    if (method === "tools/call") {
      const result = await runTool(params?.name, params?.arguments || {});
      return send({
        jsonrpc: "2.0",
        id,
        result: { content: [{ type: "text", text: JSON.stringify(result, null, 2) }] },
      });
    }
    return send({ jsonrpc: "2.0", id, error: { code: -32601, message: `Method not found: ${method}` } });
  } catch (err) {
    return send({
      jsonrpc: "2.0",
      id,
      result: { content: [{ type: "text", text: `Error: ${err.message}` }], isError: true },
    });
  }
});
